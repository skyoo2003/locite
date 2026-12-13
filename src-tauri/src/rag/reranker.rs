// SPDX-License-Identifier: GPL-3.0-or-later
//! Cross-encoder reranking (ADR-040): scores each (query, chunk) pair of the fused top
//! candidates with an XLM-RoBERTa sequence classifier on candle CPU, then sorts by that score.
//! Calls block; run them in `spawn_blocking` or a worker.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use candle_core::{DType, Device, Tensor};
use candle_nn::{Activation, VarBuilder};
use candle_transformers::models::xlm_roberta::{Config, XLMRobertaForSequenceClassification};
use sha2::{Digest, Sha256};
use tokenizers::{Tokenizer, TruncationParams, TruncationStrategy};

use super::embedder::{hex, read_model_file, IdleSlot, MODEL_IDLE};
use super::error::RagError;
use super::hybrid::{Candidate, Reranker};
use crate::ingest::chunker::title;

/// Reranker models this build can load. ADR-040 picks the first.
pub const RERANKERS: &[&str] = &["mmarco-mMiniLMv2-L12-H384-v1", "bge-reranker-v2-m3"];
/// Fused candidates scored before results show; the rest keep their fused order after them.
pub const TOP_N: usize = 5;
/// Candidates scored after the results of a typed search show (`SearchService::refine`).
pub const DEEP_N: usize = 30;
/// Query and passage together; the passage is cut to fit.
pub const MAX_TOKENS: usize = 512;
const WEIGHTS: &str = "model.safetensors";

pub struct CrossEncoderReranker {
    id: &'static str,
    config: Config,
    tokenizer: Tokenizer,
    models_dir: PathBuf,
    weights_sha256: String,
    model: IdleSlot<XLMRobertaForSequenceClassification>,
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
        let mut config: Config =
            serde_json::from_slice(&verified("config.json")?).map_err(RagError::Config)?;
        // candle computes exact GELU with scalar erf; the tanh form runs on Accelerate's vectors
        // and was 30% faster per query (ADR-040). The two differ by under 1e-3.
        if config.hidden_act == Activation::Gelu {
            config.hidden_act = Activation::NewGelu;
        }
        let mut tokenizer =
            Tokenizer::from_bytes(verified("tokenizer.json")?).map_err(|_| RagError::Tokenizer)?;
        truncate(&mut tokenizer, MAX_TOKENS)?;
        let weights = verified(WEIGHTS)?;
        let weights_sha256 = hex(&Sha256::digest(&weights));
        let model = IdleSlot::new(MODEL_IDLE);
        model.get(|| build_model(weights, &config))?;
        Ok(Self {
            id,
            config,
            tokenizer,
            models_dir: models_dir.to_owned(),
            weights_sha256,
            model,
        })
    }

    /// For the eval's comparisons.
    pub fn with_max_tokens(mut self, max_tokens: usize) -> Result<Self, RagError> {
        truncate(&mut self.tokenizer, max_tokens)?;
        Ok(self)
    }

    fn reload_model(&self) -> Result<XLMRobertaForSequenceClassification, RagError> {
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
            let enc = self
                .tokenizer
                .encode((query, p.as_str()), true)
                .map_err(|_| RagError::Tokenizer)?;
            let ids = Tensor::new(enc.get_ids(), &Device::Cpu)?.unsqueeze(0)?;
            let mask = ids.ones_like()?;
            let logits = model.forward(&ids, &mask, &ids.zeros_like()?)?;
            out.push(logits.flatten_all()?.get(0)?.to_scalar::<f32>()?);
        }
        Ok(out)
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

fn build_model(
    weights: Vec<u8>,
    config: &Config,
) -> Result<XLMRobertaForSequenceClassification, RagError> {
    let vb = VarBuilder::from_buffered_safetensors(weights, DType::F32, &Device::Cpu)?;
    Ok(XLMRobertaForSequenceClassification::new(1, config, vb)?)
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
                // A passage far past MAX_TOKENS is cut, not rejected.
                let long = format!("{other} {}", "filler ".repeat(2000));
                let s = r
                    .score(query, &[other.to_string(), answer.to_string(), long])
                    .unwrap();
                assert!(s[1] > s[0] && s[1] > s[2], "{id}: {s:?}");
            }
        }
    }
}
