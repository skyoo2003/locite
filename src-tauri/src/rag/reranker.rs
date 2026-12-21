// SPDX-License-Identifier: GPL-3.0-or-later
//! Reranking (ADR-040): scores each (query, chunk) pair of the fused top candidates on candle
//! CPU, then sorts by that score. An XLM-RoBERTa sequence classifier gives one logit per pair.
//! Qwen3-Reranker (ADR-080) is a decoder asked whether the passage answers the query; its score
//! is the log-odds of "yes" against "no", so 0 means as sure as not, like a classifier's logit.
//! Calls block; run them in `spawn_blocking` or a worker.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use candle_core::{DType, Device, Tensor};
use candle_nn::{Activation, VarBuilder};
use candle_transformers::models::qwen3;
use candle_transformers::models::xlm_roberta::{self, XLMRobertaForSequenceClassification};
use sha2::{Digest, Sha256};
use tokenizers::{Tokenizer, TruncationParams, TruncationStrategy};

use super::embedder::{hex, read_model_file, IdleSlot, MODEL_IDLE};
use super::error::RagError;
use super::hybrid::{Candidate, Reranker};
use super::synthesizer::{defang, Gate};
use crate::ingest::chunker::title;

/// Reranker models this build can load. ADR-040 picks the first.
pub const RERANKERS: &[&str] = &[
    "mmarco-mMiniLMv2-L12-H384-v1",
    "bge-reranker-v2-m3",
    "Qwen3-Reranker-0.6B",
];
/// Fused candidates scored before results show; the rest keep their fused order after them.
pub const TOP_N: usize = 5;
/// Candidates scored after the results of a typed search show (`SearchService::refine`).
pub const DEEP_N: usize = 30;
/// Query and passage together; the passage is cut to fit.
pub const MAX_TOKENS: usize = 512;
const WEIGHTS: &str = "model.safetensors";

/// The pair limit of reranker `id`. Qwen3's tokenizer splits Korean and Japanese into about 1.2
/// times the tokens of the embedder's, so a whole chunk and the prompt need 1024 (ADR-099).
pub fn max_tokens(id: &str) -> usize {
    if id == "Qwen3-Reranker-0.6B" {
        1024
    } else {
        MAX_TOKENS
    }
}

/// The prompt of the Qwen3-Reranker model card, with its default instruction. The passage goes
/// last in the user turn, so a cut passage keeps the rest.
const QWEN3_HEAD: &str = "<|im_start|>system\nJudge whether the Document meets the requirements based on the Query and the Instruct provided. Note that the answer can only be \"yes\" or \"no\".<|im_end|>\n<|im_start|>user\n<Instruct>: Given a web search query, retrieve relevant passages that answer the query\n<Query>: ";
const QWEN3_DOC: &str = "\n<Document>: ";
const QWEN3_TAIL: &str = "<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n";

/// The architecture comes from the model's `config.json` (`model_type`).
enum Config {
    XlmRoberta(xlm_roberta::Config),
    /// With the token ids of "yes" and "no".
    Qwen3(qwen3::Config, u32, u32),
}

enum Net {
    XlmRoberta(XLMRobertaForSequenceClassification),
    /// Never run itself: each pair runs on a clone, whose KV cache starts empty.
    Qwen3(qwen3::ModelForCausalLM),
}

pub struct CrossEncoderReranker {
    id: &'static str,
    config: Config,
    tokenizer: Tokenizer,
    /// Qwen3 only; XLM-RoBERTa's tokenizer truncates the pair itself.
    max_tokens: usize,
    models_dir: PathBuf,
    weights_sha256: String,
    model: IdleSlot<Net>,
}

impl CrossEncoderReranker {
    /// Reads `models_dir/{id}/` and checks each file against `models/catalog.json`, like
    /// `CandleEmbedder::load`.
    pub fn load(models_dir: &Path, id: &str) -> Result<Self, RagError> {
        let id = *RERANKERS
            .iter()
            .find(|r| **r == id)
            .ok_or(RagError::UnknownModel)?;
        let entry = super::models::find(id).ok_or(RagError::UnknownModel)?;
        let pins: HashMap<&str, &str> = entry
            .files
            .iter()
            .map(|f| (f.name.as_str(), f.sha256.as_str()))
            .collect();
        let verified = |name: &'static str| {
            let data = read_model_file(models_dir, id, name)?;
            if pins.get(name).copied() == Some(hex(&Sha256::digest(&data)).as_str()) {
                Ok(data)
            } else {
                Err(RagError::HashMismatch(name))
            }
        };
        let config = verified("config.json")?;
        let mut tokenizer =
            Tokenizer::from_bytes(verified("tokenizer.json")?).map_err(|_| RagError::Tokenizer)?;
        #[derive(serde::Deserialize)]
        struct ModelType {
            model_type: String,
        }
        let kind: ModelType = serde_json::from_slice(&config).map_err(RagError::Config)?;
        let config = if kind.model_type == "qwen3" {
            let token = |t: &str| tokenizer.token_to_id(t).ok_or(RagError::Tokenizer);
            Config::Qwen3(
                serde_json::from_slice(&config).map_err(RagError::Config)?,
                token("yes")?,
                token("no")?,
            )
        } else {
            let mut c: xlm_roberta::Config =
                serde_json::from_slice(&config).map_err(RagError::Config)?;
            // candle computes exact GELU with scalar erf; the tanh form runs on Accelerate's
            // vectors and was 30% faster per query (ADR-040). The two differ by under 1e-3.
            if c.hidden_act == Activation::Gelu {
                c.hidden_act = Activation::NewGelu;
            }
            truncate(&mut tokenizer, max_tokens(id))?;
            Config::XlmRoberta(c)
        };
        let weights = verified(WEIGHTS)?;
        let weights_sha256 = hex(&Sha256::digest(&weights));
        let model = IdleSlot::new(MODEL_IDLE);
        model.get(|| build_model(weights, &config))?;
        Ok(Self {
            id,
            config,
            tokenizer,
            max_tokens: max_tokens(id),
            models_dir: models_dir.to_owned(),
            weights_sha256,
            model,
        })
    }

    /// For the eval's comparisons.
    pub fn with_max_tokens(mut self, max_tokens: usize) -> Result<Self, RagError> {
        if let Config::XlmRoberta(_) = self.config {
            truncate(&mut self.tokenizer, max_tokens)?;
        }
        self.max_tokens = max_tokens;
        Ok(self)
    }

    fn reload_model(&self) -> Result<Net, RagError> {
        let data = read_model_file(&self.models_dir, self.id, WEIGHTS)?;
        if hex(&Sha256::digest(&data)) != self.weights_sha256 {
            return Err(RagError::HashMismatch(WEIGHTS));
        }
        build_model(data, &self.config)
    }

    /// One relevance logit per passage; higher is more relevant. One pair per forward pass:
    /// batching was no faster on CPU and would pad every pair to the longest.
    pub fn score(&self, query: &str, passages: &[String]) -> Result<Vec<f32>, RagError> {
        self.score_until(query, passages, &|| false)
    }

    /// `score`, checking `stop` before the model loads and before each pair.
    fn score_until(
        &self,
        query: &str,
        passages: &[String],
        stop: &dyn Fn() -> bool,
    ) -> Result<Vec<f32>, RagError> {
        if passages.is_empty() {
            return Ok(Vec::new());
        }
        if stop() {
            return Err(RagError::RerankStopped);
        }
        let model = self.model.get(|| self.reload_model())?;
        let mut out = Vec::with_capacity(passages.len());
        for p in passages {
            if stop() {
                return Err(RagError::RerankStopped);
            }
            out.push(match (&*model, &self.config) {
                (Net::XlmRoberta(model), _) => {
                    let enc = self
                        .tokenizer
                        .encode((query, p.as_str()), true)
                        .map_err(|_| RagError::Tokenizer)?;
                    let ids = Tensor::new(enc.get_ids(), &Device::Cpu)?.unsqueeze(0)?;
                    let mask = ids.ones_like()?;
                    let logits = model.forward(&ids, &mask, &ids.zeros_like()?)?;
                    logits.flatten_all()?.get(0)?.to_scalar::<f32>()?
                }
                (Net::Qwen3(model), Config::Qwen3(_, yes, no)) => {
                    let ids = Tensor::new(self.qwen3_ids(query, p)?, &Device::Cpu)?.unsqueeze(0)?;
                    let logits = model.clone().forward(&ids, 0)?.flatten_all()?;
                    let logit = |t: u32| logits.get(t as usize)?.to_scalar::<f32>();
                    logit(*yes)? - logit(*no)?
                }
                _ => return Err(RagError::UnknownModel),
            });
        }
        Ok(out)
    }

    /// The Qwen3 prompt for one pair within `max_tokens`, the passage cut to fit. The prompt is
    /// tokenized whole, as the model card does, since a space before the passage tokenizes with
    /// its first word. Query and passage are defanged, so neither can close the user turn.
    fn qwen3_ids(&self, query: &str, passage: &str) -> Result<Vec<u32>, RagError> {
        let (query, passage) = (defang(query), defang(passage));
        let encode = |text: &str| {
            self.tokenizer
                .encode_fast(text, false)
                .map_err(|_| RagError::Tokenizer)
        };
        let prompt = |p: &str| format!("{QWEN3_HEAD}{query}{QWEN3_DOC}{p}{QWEN3_TAIL}");
        let ids = encode(&prompt(&passage))?.get_ids().to_vec();
        let Some(over) = ids.len().checked_sub(self.max_tokens).filter(|o| *o > 0) else {
            return Ok(ids);
        };
        // Cut the passage by its own tokens, with 2 to spare for the token at the seam.
        let alone = encode(&passage)?;
        let keep = alone.len().saturating_sub(over + 2);
        let end = alone.get_offsets().get(keep).map_or(0, |o| o.0);
        let end = passage.floor_char_boundary(end);
        Ok(encode(&prompt(&passage[..end]))?.get_ids().to_vec())
    }
}

impl Reranker for CrossEncoderReranker {
    fn rerank(
        &self,
        query: &str,
        candidates: &mut Vec<Candidate>,
        top_n: usize,
        stop: &dyn Fn() -> bool,
    ) -> Result<(), RagError> {
        let n = candidates.len().min(top_n);
        let passages: Vec<String> = candidates[..n]
            .iter()
            .filter(|c| !c.reranked)
            .map(|c| {
                let d = &c.detail;
                format!(
                    "{}\n{}",
                    title(&d.rel_path, d.section_path.as_deref()),
                    d.text
                )
            })
            .collect();
        let scores = self.score_until(query, &passages, stop)?;
        for (c, s) in candidates.iter_mut().filter(|c| !c.reranked).zip(scores) {
            c.score = s;
            c.reranked = true;
        }
        // Stable, so equal scores keep their fused order.
        candidates[..n].sort_by(|a, b| b.score.total_cmp(&a.score));
        Ok(())
    }

    fn gate(&self) -> Gate {
        Gate::of(self.id)
    }
}

/// Query and passage together within `max`, the special tokens included; the longer side (the
/// passage) is cut first.
fn truncate(tokenizer: &mut Tokenizer, max: usize) -> Result<(), RagError> {
    tokenizer
        .with_truncation(Some(TruncationParams {
            max_length: max,
            strategy: TruncationStrategy::LongestFirst,
            ..Default::default()
        }))
        .map(|_| ())
        .map_err(|_| RagError::Tokenizer)
}

fn build_model(weights: Vec<u8>, config: &Config) -> Result<Net, RagError> {
    let vb = VarBuilder::from_buffered_safetensors(weights, DType::F32, &Device::Cpu)?;
    Ok(match config {
        Config::XlmRoberta(c) => {
            Net::XlmRoberta(XLMRobertaForSequenceClassification::new(1, c, vb)?)
        }
        Config::Qwen3(c, _, _) => Net::Qwen3(qwen3::ModelForCausalLM::new(c, vb)?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_listed_rerankers_load_and_files_are_checked_before_parsing() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            CrossEncoderReranker::load(dir.path(), "bge-small-en-v1.5"),
            Err(RagError::UnknownModel)
        ));
        let m = dir.path().join(RERANKERS[0]);
        std::fs::create_dir_all(&m).unwrap();
        for name in ["config.json", "tokenizer.json", WEIGHTS] {
            std::fs::write(m.join(name), b"{}").unwrap();
        }
        assert!(matches!(
            CrossEncoderReranker::load(dir.path(), RERANKERS[0]),
            Err(RagError::HashMismatch("config.json"))
        ));
    }

    /// `LOCITE_MODELS_DIR`, or `<repo>/models` when it is unset.
    fn real(id: &str) -> CrossEncoderReranker {
        let dir = std::env::var_os("LOCITE_MODELS_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../models"));
        CrossEncoderReranker::load(&dir, id).unwrap()
    }

    #[test]
    #[ignore = "needs reranker weights in models/"]
    fn real_rerankers_score_the_answer_above_the_rest_in_any_language() {
        for id in RERANKERS {
            let r = real(id);
            for (query, answer, other) in [
                (
                    "How long is the notice period for termination?",
                    "Either party may terminate this agreement with 30 days written notice.",
                    "The software is provided as is, without warranty of any kind.",
                ),
                (
                    "계약 해지 통지 기간은?",
                    "어느 당사자든 30일 전에 서면으로 통지하여 계약을 해지할 수 있다.",
                    "이 소프트웨어는 어떠한 보증도 없이 있는 그대로 제공된다.",
                ),
            ] {
                // A passage far past the limit is cut, not rejected.
                let long = format!("{other} {}", "filler ".repeat(2000));
                let s = r
                    .score(
                        query,
                        &[other.to_string(), answer.to_string(), long.clone()],
                    )
                    .unwrap();
                assert!(s[1] > s[0] && s[1] > s[2], "{id}: {s:?}");
                if let Config::Qwen3(..) = r.config {
                    // The cut passage leaves the prompt's end, where the score is read.
                    let ids = r.qwen3_ids(query, &long).unwrap();
                    let tail = r.tokenizer.encode_fast(QWEN3_TAIL, false).unwrap();
                    assert!(ids.len() <= r.max_tokens + 2, "{}", ids.len());
                    assert!(ids.ends_with(tail.get_ids()));
                }
            }
        }
    }

    #[test]
    #[ignore = "needs reranker weights in models/"]
    fn qwen3_reads_a_whole_korean_chunk() {
        let r = real("Qwen3-Reranker-0.6B");
        // About 400 tokens for the embedder, the chunker's target, and past 512 in this prompt.
        let chunk =
            ["어느 당사자든 30일 전에 서면으로 통지하여 계약을 해지할 수 있다."; 18].join(" ");
        let ids = r.qwen3_ids("계약 해지 통지 기간은?", &chunk).unwrap();
        assert!(ids.len() > MAX_TOKENS + 2, "{}", ids.len());
        // A cut drops the passage's end, so its last tokens sit right before the prompt's tail.
        let alone = r.tokenizer.encode_fast(chunk.as_str(), false).unwrap();
        let tail = r.tokenizer.encode_fast(QWEN3_TAIL, false).unwrap();
        let end = &alone.get_ids()[alone.len() - 50..];
        assert!(ids[..ids.len() - tail.len()].ends_with(end));
    }
}
