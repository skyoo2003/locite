// SPDX-License-Identifier: GPL-3.0-or-later
//! Turns text into L2-normalized vectors with a BERT (ADR-013), Qwen3 (ADR-042), or
//! EmbeddingGemma 2 (ADR-081) model on
//! candle CPU (Accelerate on macOS).
//! Calls block; run them in `spawn_blocking` or a worker.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use candle_core::{DType, Device, Tensor, D};
use candle_nn::VarBuilder;
use candle_transformers::models::{bert, qwen3};
use sha2::{Digest, Sha256};
use tokenizers::{PaddingParams, Tokenizer, TruncationParams};

use super::embedding_gemma2;
use super::error::RagError;
use crate::ingest::chunker::TokenCounter;
use crate::security::paths::ScopedPath;

/// Passages per forward pass. Attention memory grows with batch size times 512 tokens.
/// Indexing a 610-page PDF peaked at 4.4 GB RSS with 32 and 1.9 GB with 8, at the same speed
/// (docs/benchmarks.md).
pub const BATCH: usize = 8;
const MAX_TOKENS: usize = 512;
/// The model's weights are dropped after this long without an embed, and reloaded on the next.
pub const MODEL_IDLE: Duration = Duration::from_secs(10 * 60);
const WEIGHTS: &str = "model.safetensors";

pub trait Embedder: Send + Sync {
    fn dim(&self) -> usize;
    fn model_id(&self) -> &str;
    fn embed_passages(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, RagError>;
    fn embed_query(&self, text: &str) -> Result<Vec<f32>, RagError>;
    /// False while no model is installed: every vector is then empty, which search and storage
    /// read as "no vector" (ADR-092).
    fn ready(&self) -> bool {
        true
    }
}

/// The embedding model that search and indexing share. Empty until one is installed; then both go
/// on with it, without a restart. A model once set stays until the app quits.
#[derive(Default)]
pub struct EmbedderSlot(OnceLock<Box<dyn EmbeddingModel>>);

/// An embedder that also counts its own tokens.
pub trait EmbeddingModel: Embedder + TokenCounter {}
impl<T: Embedder + TokenCounter> EmbeddingModel for T {}

impl EmbedderSlot {
    /// Keeps the model there if it has one.
    pub fn set(&self, model: impl EmbeddingModel + 'static) {
        let _ = self.0.set(Box::new(model));
    }
}

impl Embedder for EmbedderSlot {
    fn dim(&self) -> usize {
        self.0.get().map_or(0, |m| m.dim())
    }
    fn model_id(&self) -> &str {
        self.0.get().map_or("", |m| m.model_id())
    }
    fn embed_passages(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, RagError> {
        match self.0.get() {
            Some(m) => m.embed_passages(texts),
            None => Ok(vec![Vec::new(); texts.len()]),
        }
    }
    fn embed_query(&self, text: &str) -> Result<Vec<f32>, RagError> {
        self.0.get().map_or(Ok(Vec::new()), |m| m.embed_query(text))
    }
    fn ready(&self) -> bool {
        self.0.get().is_some()
    }
}

/// Without a model's tokenizer, an estimate meant to run high, so a chunk still fits the model
/// that embeds it later: a token per three ASCII chars and per other char, and the special tokens.
impl TokenCounter for EmbedderSlot {
    fn count(&self, text: &str) -> usize {
        self.0.get().map_or_else(
            || {
                let ascii = text.chars().filter(char::is_ascii).count();
                ascii.div_ceil(3) + (text.chars().count() - ascii) + 2
            },
            |m| m.count(text),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arch {
    Bert(Pooling),
    /// A decoder, pooled from the hidden state of the EOS the tokenizer appends. One text per
    /// forward pass, since candle's CPU path has no padding mask.
    Qwen3,
    /// An encoder, mean-pooled and projected. One text per forward pass, for the same reason.
    EmbeddingGemma2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pooling {
    Cls,
    Mean,
}

#[derive(Debug)]
pub struct ModelSpec {
    pub id: &'static str,
    pub arch: Arch,
    pub query_prefix: &'static str,
    pub passage_prefix: &'static str,
}

/// Embedding models this build can load. ADR-013 picks the first.
pub const MODELS: &[ModelSpec] = &[
    ModelSpec {
        id: "bge-small-en-v1.5",
        arch: Arch::Bert(Pooling::Cls),
        query_prefix: "Represent this sentence for searching relevant passages: ",
        passage_prefix: "",
    },
    ModelSpec {
        id: "multilingual-e5-small",
        arch: Arch::Bert(Pooling::Mean),
        query_prefix: "query: ",
        passage_prefix: "passage: ",
    },
    ModelSpec {
        id: "Qwen3-Embedding-0.6B",
        arch: Arch::Qwen3,
        query_prefix:
            "Instruct: Given a web search query, retrieve relevant passages that answer the query\nQuery:",
        passage_prefix: "",
    },
    ModelSpec {
        id: "embeddinggemma-2",
        arch: Arch::EmbeddingGemma2,
        query_prefix: "task: search result | query: ",
        passage_prefix: "title: none | text: ",
    },
];

enum Config {
    Bert(bert::Config, Pooling),
    Qwen3(qwen3::Config),
    EmbeddingGemma2(embedding_gemma2::TextConfig),
}

impl Config {
    /// The vector width: the model's whole output, never cut (ADR-077).
    fn width(&self) -> usize {
        match self {
            Self::Bert(c, _) => c.hidden_size,
            Self::Qwen3(c) => c.hidden_size,
            Self::EmbeddingGemma2(c) => c.embedding_dim,
        }
    }
}

enum Net {
    Bert(bert::BertModel, Pooling),
    /// Never run itself: each text runs on a clone, whose KV cache starts empty.
    Qwen3(qwen3::Model),
    EmbeddingGemma2(embedding_gemma2::Model),
}

/// The tokenizer stays loaded (the chunker counts tokens with it); the model idles out.
pub struct CandleEmbedder {
    spec: &'static ModelSpec,
    config: Config,
    tokenizer: Tokenizer,
    models_dir: PathBuf,
    /// From the catalog at load time; a reload must match it.
    weights_sha256: String,
    model: IdleSlot<Net>,
    query_first: QueryFirst,
}

pub(super) fn read_model_file(
    models_dir: &Path,
    id: &str,
    name: &str,
) -> Result<Vec<u8>, RagError> {
    let p = ScopedPath::new(models_dir, &Path::new(id).join(name))?;
    std::fs::read(p.as_path()).map_err(RagError::Io)
}

impl CandleEmbedder {
    /// Reads `models_dir/{id}/`, checks every file against its sha256 in `models/catalog.json`,
    /// then builds the model from the bytes that were hashed, so a file swapped after the check
    /// is never loaded.
    pub fn load(models_dir: &Path, id: &str) -> Result<Self, RagError> {
        let entry = super::models::find(id).ok_or(RagError::UnknownModel)?;
        let pins = entry
            .files
            .iter()
            .map(|f| (f.name.clone(), f.sha256.clone()))
            .collect();
        Self::load_pinned(models_dir, id, &pins)
    }

    /// `pins`: lowercase hex sha256 per file name.
    fn load_pinned(
        models_dir: &Path,
        id: &str,
        pins: &HashMap<String, String>,
    ) -> Result<Self, RagError> {
        let spec = MODELS
            .iter()
            .find(|s| s.id == id)
            .ok_or(RagError::UnknownModel)?;
        let read = |name: &str| read_model_file(models_dir, spec.id, name);
        let verified = |name: &'static str| {
            let data = read(name)?;
            if pins.get(name).map(String::as_str) == Some(hex(&Sha256::digest(&data)).as_str()) {
                Ok(data)
            } else {
                Err(RagError::HashMismatch(name))
            }
        };
        let config = verified("config.json")?;
        let tokenizer = verified("tokenizer.json")?;
        let weights = verified(WEIGHTS)?;
        let weights_sha256 = hex(&Sha256::digest(&weights));

        let config = match spec.arch {
            Arch::Bert(pooling) => Config::Bert(
                serde_json::from_slice(&config).map_err(RagError::Config)?,
                pooling,
            ),
            Arch::Qwen3 => {
                Config::Qwen3(serde_json::from_slice(&config).map_err(RagError::Config)?)
            }
            Arch::EmbeddingGemma2 => {
                let c: embedding_gemma2::Config =
                    serde_json::from_slice(&config).map_err(RagError::Config)?;
                // Its forward pass has no mask, so every text must fit the sliding window.
                if c.text_config.sliding_window < MAX_TOKENS {
                    return Err(RagError::EmbeddingShape);
                }
                Config::EmbeddingGemma2(c.text_config)
            }
        };
        let mut tokenizer = Tokenizer::from_bytes(tokenizer).map_err(|_| RagError::Tokenizer)?;
        let model = IdleSlot::new(MODEL_IDLE);
        model.get(|| build_model(weights, &config))?;
        // The decoders run one text per pass, unpadded: a pad token would be pooled.
        if matches!(spec.arch, Arch::Bert(_)) {
            tokenizer.with_padding(Some(PaddingParams::default()));
        }
        tokenizer
            .with_truncation(Some(TruncationParams {
                max_length: MAX_TOKENS,
                ..Default::default()
            }))
            .map_err(|_| RagError::Tokenizer)?;
        Ok(Self {
            spec,
            config,
            tokenizer,
            models_dir: models_dir.to_owned(),
            weights_sha256,
            model,
            query_first: QueryFirst::default(),
        })
    }

    /// Re-reads the weights through `ScopedPath` and checks them against the load-time hash.
    fn reload_model(&self) -> Result<Net, RagError> {
        let data = read_model_file(&self.models_dir, self.spec.id, WEIGHTS)?;
        if hex(&Sha256::digest(&data)) != self.weights_sha256 {
            return Err(RagError::HashMismatch(WEIGHTS));
        }
        build_model(data, &self.config)
    }

    fn embed(&self, texts: Vec<String>, passages: bool) -> Result<Vec<Vec<f32>>, RagError> {
        let model = self.model.get(|| self.reload_model())?;
        let mut out = Vec::with_capacity(texts.len());
        for batch in texts.chunks(BATCH) {
            if passages {
                self.query_first.wait_for_queries();
            }
            let enc = self
                .tokenizer
                .encode_batch(batch.to_vec(), true)
                .map_err(|_| RagError::Tokenizer)?;
            let pooled = match &*model {
                Net::Bert(model, pooling) => {
                    let ids: Vec<Vec<u32>> = enc.iter().map(|e| e.get_ids().to_vec()).collect();
                    let mask: Vec<Vec<u32>> = enc
                        .iter()
                        .map(|e| e.get_attention_mask().to_vec())
                        .collect();
                    let ids = Tensor::new(ids, &Device::Cpu)?;
                    let mask = Tensor::new(mask, &Device::Cpu)?;
                    let hidden = model.forward(&ids, &ids.zeros_like()?, Some(&mask))?;
                    match pooling {
                        Pooling::Cls => hidden.narrow(1, 0, 1)?.squeeze(1)?,
                        Pooling::Mean => {
                            let m = mask.to_dtype(DType::F32)?.unsqueeze(2)?;
                            hidden
                                .broadcast_mul(&m)?
                                .sum(1)?
                                .broadcast_div(&m.sum(1)?)?
                        }
                    }
                }
                Net::Qwen3(model) => {
                    let rows = enc
                        .iter()
                        .map(|e| {
                            let ids = Tensor::new(e.get_ids(), &Device::Cpu)?.unsqueeze(0)?;
                            let hidden = model.clone().forward(&ids, 0)?;
                            hidden.narrow(1, hidden.dim(1)? - 1, 1)?.squeeze(1)
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    Tensor::cat(&rows, 0)?
                }
                Net::EmbeddingGemma2(model) => {
                    let rows = enc
                        .iter()
                        .map(|e| {
                            model.forward(&Tensor::new(e.get_ids(), &Device::Cpu)?.unsqueeze(0)?)
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    Tensor::cat(&rows, 0)?
                }
            };
            let norm = pooled.sqr()?.sum_keepdim(D::Minus1)?.sqrt()?;
            out.extend(pooled.broadcast_div(&norm)?.to_vec2::<f32>()?);
        }
        Ok(out)
    }
}

impl Embedder for CandleEmbedder {
    fn dim(&self) -> usize {
        self.config.width()
    }

    fn model_id(&self) -> &str {
        self.spec.id
    }

    fn embed_passages(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, RagError> {
        let p = self.spec.passage_prefix;
        self.embed(texts.iter().map(|t| format!("{p}{t}")).collect(), true)
    }

    fn embed_query(&self, text: &str) -> Result<Vec<f32>, RagError> {
        let q = format!("{}{text}", self.spec.query_prefix);
        let _turn = self.query_first.query();
        Ok(self.embed(vec![q], false)?.pop().unwrap_or_default())
    }
}

/// Counts what `embed_passages` feeds the model: prefix, text, and special tokens. So a chunk
/// within the chunker's `max_tokens` (512) is never truncated.
impl TokenCounter for CandleEmbedder {
    fn count(&self, text: &str) -> usize {
        let t = format!("{}{text}", self.spec.passage_prefix);
        // shortcut: a tokenizer error counts as over any limit, so the chunker splits further; surface it if one ever shows up.
        self.tokenizer
            .encode_fast(t, true)
            .map_or(usize::MAX, |e| e.len())
    }
}

fn build_model(weights: Vec<u8>, config: &Config) -> Result<Net, RagError> {
    let vb = VarBuilder::from_buffered_safetensors(weights, DType::F32, &Device::Cpu)?;
    Ok(match config {
        Config::Bert(c, pooling) => Net::Bert(bert::BertModel::load(vb, c)?, *pooling),
        // The embedding repo saves the decoder without candle's `model.` prefix.
        Config::Qwen3(c) => Net::Qwen3(qwen3::Model::new(
            c,
            vb.rename_f(|n| n.strip_prefix("model.").unwrap_or(n).to_string()),
        )?),
        Config::EmbeddingGemma2(c) => {
            Net::EmbeddingGemma2(embedding_gemma2::Model::new(c, vb.pp("language_model"))?)
        }
    })
}

/// A value loaded on demand and dropped after `idle` without a `get`. One thread per slot
/// waits on a condvar for the deadline; it never polls.
pub(super) struct IdleSlot<T> {
    shared: Arc<SlotShared<T>>,
    thread: Option<JoinHandle<()>>,
}

struct SlotShared<T> {
    state: Mutex<SlotState<T>>,
    wake: Condvar,
    idle: Duration,
}

struct SlotState<T> {
    value: Option<Arc<T>>,
    last_use: Instant,
    stop: bool,
}

impl<T: Send + Sync + 'static> IdleSlot<T> {
    pub(super) fn new(idle: Duration) -> Self {
        let shared = Arc::new(SlotShared {
            state: Mutex::new(SlotState {
                value: None,
                last_use: Instant::now(),
                stop: false,
            }),
            wake: Condvar::new(),
            idle,
        });
        let s = shared.clone();
        // shortcut: no thread means the value never idles out; spawn only fails when the OS is out of threads.
        let thread = std::thread::Builder::new()
            .name("model-idle".into())
            .spawn(move || s.evict_loop())
            .ok();
        Self { shared, thread }
    }

    /// The value, loaded by `load` if it was dropped. Callers use the `Arc` without the lock.
    pub(super) fn get<E>(&self, load: impl FnOnce() -> Result<T, E>) -> Result<Arc<T>, E> {
        let mut st = self.shared.lock();
        st.last_use = Instant::now();
        if let Some(v) = &st.value {
            return Ok(v.clone());
        }
        // Loads under the lock, so concurrent callers never load twice.
        let v = Arc::new(load()?);
        st.value = Some(v.clone());
        drop(st);
        self.shared.wake.notify_all();
        Ok(v)
    }

    #[cfg(test)]
    fn is_loaded(&self) -> bool {
        self.shared.lock().value.is_some()
    }
}

impl<T> SlotShared<T> {
    fn lock(&self) -> MutexGuard<'_, SlotState<T>> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn evict_loop(&self) {
        let mut st = self.lock();
        while !st.stop {
            st = match st.value {
                None => self.wake.wait(st).unwrap_or_else(|e| e.into_inner()),
                Some(_) => {
                    let due = st.last_use + self.idle;
                    let now = Instant::now();
                    if now >= due {
                        st.value = None;
                        continue;
                    }
                    self.wake
                        .wait_timeout(st, due - now)
                        .unwrap_or_else(|e| e.into_inner())
                        .0
                }
            };
        }
    }
}

impl<T> Drop for IdleSlot<T> {
    fn drop(&mut self) {
        self.shared.lock().stop = true;
        self.shared.wake.notify_all();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Passage batches wait while any query embeds, so a search never queues behind indexing.
/// A batch already running finishes first.
#[derive(Default)]
struct QueryFirst {
    queries: Mutex<usize>,
    none: Condvar,
}

/// Held while a query embeds.
struct QueryTurn<'a>(&'a QueryFirst);

impl QueryFirst {
    fn lock(&self) -> MutexGuard<'_, usize> {
        self.queries.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn query(&self) -> QueryTurn<'_> {
        *self.lock() += 1;
        QueryTurn(self)
    }

    fn wait_for_queries(&self) {
        let mut n = self.lock();
        while *n > 0 {
            n = self.none.wait(n).unwrap_or_else(|e| e.into_inner());
        }
    }
}

impl Drop for QueryTurn<'_> {
    fn drop(&mut self) {
        let mut n = self.0.lock();
        *n -= 1;
        if *n == 0 {
            self.0.none.notify_all();
        }
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Deterministic stand-in for CI: each lowercase word adds +1 or -1 to one of 384 buckets chosen
/// by its sha256, then the vector is L2-normalized. Texts that share words come out similar.
pub struct FakeEmbedder;

impl FakeEmbedder {
    fn vector(text: &str) -> Vec<f32> {
        let mut v = vec![0f32; 384];
        for w in text
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
        {
            let h = Sha256::digest(w.to_lowercase().as_bytes());
            let i = usize::from(u16::from_le_bytes([h[0], h[1]])) % v.len();
            v[i] += if h[2] & 1 == 0 { 1.0 } else { -1.0 };
        }
        let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        if norm == 0.0 {
            v[0] = 1.0;
            return v;
        }
        v.iter().map(|x| x / norm).collect()
    }
}

impl Embedder for FakeEmbedder {
    fn dim(&self) -> usize {
        384
    }

    fn model_id(&self) -> &str {
        "fake"
    }

    fn embed_passages(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, RagError> {
        Ok(texts.iter().map(|t| Self::vector(t)).collect())
    }

    fn embed_query(&self, text: &str) -> Result<Vec<f32>, RagError> {
        Ok(Self::vector(text))
    }
}

/// `FakeEmbedder` that keeps every passage it embedded, for tests that count embed work.
#[cfg(test)]
#[derive(Default)]
pub struct RecordingEmbedder(pub std::sync::Mutex<Vec<String>>);

#[cfg(test)]
impl RecordingEmbedder {
    pub fn passages(&self) -> usize {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}

#[cfg(test)]
impl Embedder for RecordingEmbedder {
    fn dim(&self) -> usize {
        FakeEmbedder.dim()
    }

    fn model_id(&self) -> &str {
        FakeEmbedder.model_id()
    }

    fn embed_passages(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, RagError> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .extend(texts.iter().map(|t| t.to_string()));
        FakeEmbedder.embed_passages(texts)
    }

    fn embed_query(&self, text: &str) -> Result<Vec<f32>, RagError> {
        FakeEmbedder.embed_query(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const QUERY: &str = "contract termination clause";
    const RELATED: &str = "Either party may end this agreement with thirty days written notice if the other party materially breaches the contract.";
    const UNRELATED: &str =
        "Hold the small button on the back of the router for ten seconds until the lights blink.";

    #[test]
    fn passages_wait_until_every_query_finishes() {
        let gate = Arc::new(QueryFirst::default());
        let (a, b) = (gate.query(), gate.query());
        let passed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let waiter = {
            let (gate, passed) = (gate.clone(), passed.clone());
            std::thread::spawn(move || {
                gate.wait_for_queries();
                passed.store(true, std::sync::atomic::Ordering::SeqCst);
            })
        };
        std::thread::sleep(Duration::from_millis(100));
        drop(a);
        std::thread::sleep(Duration::from_millis(100));
        assert!(!passed.load(std::sync::atomic::Ordering::SeqCst));
        drop(b);
        waiter.join().unwrap();
        assert!(passed.load(std::sync::atomic::Ordering::SeqCst));
        gate.wait_for_queries();
    }

    fn dot(a: &[f32], b: &[f32]) -> f32 {
        a.iter().zip(b).map(|(x, y)| x * y).sum()
    }

    fn norm(v: &[f32]) -> f32 {
        dot(v, v).sqrt()
    }

    #[test]
    fn fake_vectors_are_unit_deterministic_and_word_based() {
        let e = FakeEmbedder;
        let texts = [
            "Contract termination",
            "",
            "!!!",
            "termination of the contract",
        ];
        let a = e.embed_passages(&texts).unwrap();
        assert_eq!(a, e.embed_passages(&texts).unwrap());
        for v in &a {
            assert_eq!(v.len(), e.dim());
            assert!((norm(v) - 1.0).abs() < 1e-5);
        }
        assert_eq!(a[0], e.embed_query("contract TERMINATION").unwrap());
        let q = e.embed_query(QUERY).unwrap();
        let p = e.embed_passages(&[texts[3], UNRELATED]).unwrap();
        assert!(dot(&q, &p[0]) > dot(&q, &p[1]));
    }

    /// Writes `{dir}/{id}/` with the given files, pins their real hashes, then applies `tamper`.
    fn model_dir(
        id: &str,
        files: &[(&str, &[u8])],
        tamper: impl FnOnce(&Path),
    ) -> (tempfile::TempDir, HashMap<String, String>) {
        let dir = tempfile::tempdir().unwrap();
        let m = dir.path().join(id);
        std::fs::create_dir_all(&m).unwrap();
        let mut hashes = HashMap::new();
        for (name, data) in files {
            std::fs::write(m.join(name), data).unwrap();
            hashes.insert(name.to_string(), hex(&Sha256::digest(data)));
        }
        tamper(&m);
        (dir, hashes)
    }

    const JUNK: &[(&str, &[u8])] = &[
        ("config.json", b"{}"),
        ("tokenizer.json", b"{}"),
        ("model.safetensors", b"not weights"),
    ];

    #[test]
    fn idle_slot_drops_the_value_and_reloads_it() {
        let loads = std::sync::atomic::AtomicUsize::new(0);
        let load = || {
            loads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok::<_, ()>(vec![1u8; 16])
        };
        let slot = IdleSlot::new(Duration::from_millis(50));
        assert!(!slot.is_loaded());
        let held = slot.get(load).unwrap();
        assert!(slot.get(load).is_ok());
        assert_eq!(loads.load(std::sync::atomic::Ordering::SeqCst), 1);
        let end = Instant::now() + Duration::from_secs(5);
        while slot.is_loaded() {
            assert!(Instant::now() < end, "value never dropped");
            std::thread::sleep(Duration::from_millis(10));
        }
        // A caller that still holds it keeps using it.
        assert_eq!(held.len(), 16);
        assert!(slot.get(load).is_ok());
        assert_eq!(loads.load(std::sync::atomic::Ordering::SeqCst), 2);
        assert!(
            slot.get(|| Err::<Vec<u8>, _>("no")).is_ok(),
            "loaded, so not called"
        );
        let started = Instant::now();
        drop(slot);
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "drop stops the thread"
        );
    }

    #[test]
    fn unknown_model_is_rejected() {
        let (d, pins) = model_dir("x", JUNK, |_| {});
        assert!(matches!(
            CandleEmbedder::load_pinned(d.path(), "x", &pins),
            Err(RagError::UnknownModel)
        ));
    }

    #[test]
    fn a_file_that_differs_from_its_pin_is_never_parsed() {
        let id = MODELS[0].id;
        let (d, pins) = model_dir(id, JUNK, |m| {
            std::fs::write(m.join("model.safetensors"), b"swapped").unwrap()
        });
        assert!(matches!(
            CandleEmbedder::load_pinned(d.path(), id, &pins),
            Err(RagError::HashMismatch("model.safetensors"))
        ));
        // Same junk with matching hashes gets past the check and fails in parsing instead.
        let (d, pins) = model_dir(id, JUNK, |_| {});
        assert!(!matches!(
            CandleEmbedder::load_pinned(d.path(), id, &pins),
            Err(RagError::HashMismatch(_))
        ));
    }

    #[test]
    fn an_unpinned_file_is_a_mismatch() {
        let id = MODELS[0].id;
        let (d, pins) = model_dir(id, &JUNK[..2], |m| {
            std::fs::write(m.join("model.safetensors"), b"x").unwrap()
        });
        assert!(matches!(
            CandleEmbedder::load_pinned(d.path(), id, &pins),
            Err(RagError::HashMismatch("model.safetensors"))
        ));
    }

    /// `LOCITE_MODELS_DIR`, or `<repo>/models` when it is unset.
    fn real(id: &str) -> CandleEmbedder {
        let dir = std::env::var_os("LOCITE_MODELS_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../models"));
        CandleEmbedder::load(&dir, id).unwrap()
    }

    #[test]
    #[ignore = "needs model weights: scripts/fetch-models.sh"]
    fn real_models_rank_related_text_above_unrelated() {
        for spec in MODELS {
            let e = real(spec.id);
            let q = e.embed_query(QUERY).unwrap();
            let p = e.embed_passages(&[RELATED, UNRELATED]).unwrap();
            assert_eq!(q.len(), e.dim());
            assert!((norm(&q) - 1.0).abs() < 1e-4);
            assert!(dot(&q, &p[0]) > dot(&q, &p[1]), "{}", spec.id);
        }
    }

    /// First 4 values from transformers 5.27.1 (`EmbeddingGemma2Model.language_model`, f32,
    /// mean-pooled and normalized) for the same prompts.
    #[test]
    #[ignore = "needs model weights: scripts/fetch-models.sh"]
    fn real_embeddinggemma_2_matches_the_transformers_reference() {
        let e = real("embeddinggemma-2");
        assert_eq!(e.dim(), 768);
        let q = e
            .embed_query("What is the notice period for ending the lease?")
            .unwrap();
        let p = e
            .embed_passages(&[
                "Either party may end the lease with two months' written notice.",
                "The cafeteria opens at 8 a.m. on weekdays.",
            ])
            .unwrap();
        let ko = e.embed_query("임대차 계약 해지 통보 기간은?").unwrap();
        let reference: [(&[f32], [f32; 4]); 4] = [
            (&q, [-0.00639, -0.01016, 0.02506, -0.00967]),
            (&p[0], [0.0019, -0.05479, 0.02777, 0.00196]),
            (&p[1], [0.04433, -0.0339, -0.00786, -0.06877]),
            (&ko, [-0.02256, -0.00929, -0.0205, -0.03186]),
        ];
        for (i, (v, want)) in reference.iter().enumerate() {
            for (got, want) in v.iter().zip(want) {
                assert!((got - want).abs() < 1e-4, "text {i}: {got} vs {want}");
            }
        }
        assert!(dot(&q, &p[0]) > dot(&q, &p[1]));
        assert!(dot(&ko, &p[0]) > dot(&ko, &p[1]));
    }

    #[test]
    #[ignore = "needs model weights: scripts/fetch-models.sh"]
    fn real_batches_match_single_embeddings_and_counts_fit() {
        // Lengths differ, so a batch pads all but the longest.
        let texts: Vec<String> = (0..BATCH + 3)
            .map(|i| format!("{UNRELATED} {}", "more ".repeat(i)))
            .collect();
        let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
        for spec in MODELS {
            let e = real(spec.id);
            let all = e.embed_passages(&refs).unwrap();
            assert_eq!(all.len(), texts.len());
            // The shortest of its batch, so the batch padded it.
            let alone = e.embed_passages(&refs[BATCH..BATCH + 1]).unwrap();
            assert!(dot(&all[BATCH], &alone[0]) > 0.9999, "{}", spec.id);
        }
        // [CLS], 2 words, and [SEP].
        assert_eq!(real(MODELS[0].id).count("hello world"), 4);
        // 2 words and the EOS that last-token pooling reads.
        assert_eq!(real("Qwen3-Embedding-0.6B").count("hello world"), 3);
    }
}
