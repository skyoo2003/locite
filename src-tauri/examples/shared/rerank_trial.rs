// SPDX-License-Identifier: GPL-3.0-or-later
//! Example-only XLM-R cross-encoder for the device and batch comparisons in ADR-064.

use std::error::Error;
use std::num::NonZeroUsize;
use std::path::Path;
use std::str::FromStr;

use candle_core::{DType, Device, Tensor};
use candle_nn::{Activation, VarBuilder};
use candle_transformers::models::xlm_roberta::{Config, XLMRobertaForSequenceClassification};
use locite_lib::ingest::chunker::title;
use locite_lib::rag::error::RagError;
use locite_lib::rag::hybrid::{Candidate, Reranker};
use locite_lib::rag::models;
use locite_lib::rag::reranker::{MAX_TOKENS, RERANKERS};
use locite_lib::security::paths::ScopedPath;
use sha2::{Digest, Sha256};
use tokenizers::{PaddingParams, Tokenizer, TruncationParams};

#[derive(Clone, Copy, Debug)]
pub struct Trial {
    metal: bool,
    batch: NonZeroUsize,
}

impl FromStr for Trial {
    type Err = &'static str;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        const USAGE: &str =
            "expected --trial cpu:<batch> or metal:<batch> with a positive batch size";
        let (device, batch) = s.split_once(':').ok_or(USAGE)?;
        let metal = match device {
            "cpu" => false,
            "metal" => true,
            _ => return Err(USAGE),
        };
        Ok(Self {
            metal,
            batch: batch.parse().map_err(|_| USAGE)?,
        })
    }
}

pub struct TrialReranker {
    device: Device,
    model: XLMRobertaForSequenceClassification,
    pub tokenizer: Tokenizer,
    batch: NonZeroUsize,
}

impl TrialReranker {
    pub fn load(
        root: &Path,
        id: &str,
        trial: Trial,
        max_tokens: usize,
    ) -> Result<Self, Box<dyn Error>> {
        // mmarco and bge, the two XLM-R classifiers.
        if !RERANKERS[..2].contains(&id) || !(8..=MAX_TOKENS).contains(&max_tokens) {
            return Err("trials require mmarco or bge and 8..=512 tokens".into());
        }
        let device = if trial.metal {
            if !cfg!(feature = "bench-metal") {
                return Err("Metal requires --features bench-metal on macOS".into());
            }
            Device::new_metal(0)?
        } else {
            Device::Cpu
        };
        // As in CrossEncoderReranker, parse only the same bytes we hashed.
        let entry = models::find(id).ok_or(RagError::UnknownModel)?;
        let verified = |name: &'static str| -> Result<Vec<u8>, RagError> {
            let pin = entry
                .files
                .iter()
                .find(|f| f.name == name)
                .ok_or(RagError::UnknownModel)?;
            let path = ScopedPath::new(root, &Path::new(id).join(name))?;
            let data = std::fs::read(path.as_path()).map_err(RagError::Io)?;
            let digest: String = Sha256::digest(&data)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            if digest != pin.sha256 {
                return Err(RagError::HashMismatch(name));
            }
            Ok(data)
        };
        let mut cfg: Config = serde_json::from_slice(&verified("config.json")?)?;
        if cfg.hidden_act == Activation::Gelu {
            cfg.hidden_act = Activation::NewGelu;
        }
        let mut tokenizer =
            Tokenizer::from_bytes(verified("tokenizer.json")?).map_err(|_| RagError::Tokenizer)?;
        tokenizer
            .with_truncation(Some(TruncationParams {
                max_length: max_tokens,
                ..Default::default()
            }))
            .map_err(|_| RagError::Tokenizer)?;
        tokenizer.with_padding(Some(PaddingParams {
            pad_id: cfg.pad_token_id,
            ..Default::default()
        }));
        let vb = VarBuilder::from_buffered_safetensors(
            verified("model.safetensors")?,
            DType::F32,
            &device,
        )?;
        let model = XLMRobertaForSequenceClassification::new(1, &cfg, vb)?;
        device.synchronize()?;
        Ok(Self {
            device,
            model,
            tokenizer,
            batch: trial.batch,
        })
    }

    pub fn score(
        &self,
        query: &str,
        passages: &[String],
        stop: &dyn Fn() -> bool,
    ) -> Result<Vec<f32>, RagError> {
        let mut out = Vec::with_capacity(passages.len());
        for chunk in passages.chunks(self.batch.get()) {
            if stop() {
                return Err(RagError::RerankStopped);
            }
            let pairs = chunk.iter().map(|p| (query, p.as_str())).collect();
            let rows = self
                .tokenizer
                .encode_batch(pairs, true)
                .map_err(|_| RagError::Tokenizer)?;
            let shape = (rows.len(), rows[0].len());
            let tensor = |data: Vec<u32>| Tensor::from_vec(data, shape, &self.device);
            let ids = tensor(rows.iter().flat_map(|r| r.get_ids()).copied().collect())?;
            let mask = tensor(
                rows.iter()
                    .flat_map(|r| r.get_attention_mask())
                    .copied()
                    .collect(),
            )?;
            let logits = self.model.forward(&ids, &mask, &ids.zeros_like()?)?;
            // Read every logit back before stopping the clock, including on Metal.
            let scores = logits.flatten_all()?.to_vec1::<f32>()?;
            if scores.len() != chunk.len() || scores.iter().any(|x| !x.is_finite()) {
                return Err(candle_core::Error::Msg("invalid reranker logits".into()).into());
            }
            out.extend(scores);
        }
        Ok(out)
    }
}

impl Reranker for TrialReranker {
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
        let scores = self.score(query, &passages, stop)?;
        // A deadline that expired during the last (possibly large) batch is still a miss.
        if stop() {
            return Err(RagError::RerankStopped);
        }
        for (c, score) in candidates.iter_mut().filter(|c| !c.reranked).zip(scores) {
            c.score = score;
            c.reranked = true;
        }
        candidates[..n].sort_by(|a, b| b.score.total_cmp(&a.score));
        Ok(())
    }
}
