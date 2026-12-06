// SPDX-License-Identifier: GPL-3.0-or-later
//! Eval-only English cross-encoders compared in ADR-051: BERT (`ms-marco-MiniLM-L6-v2`) and
//! JinaBERT (`jina-reranker-v1-tiny-en`), each with its pooler and one-logit classifier. Not in
//! the app: files in `models/{id}/` are read without catalog pins.

use std::error::Error;
use std::path::Path;

use candle_core::{DType, Device, IndexOp, Module, Tensor};
use candle_nn::{linear, Linear, VarBuilder};
use candle_transformers::models::{bert, jina_bert};
use locite_lib::ingest::chunker::title;
use locite_lib::rag::error::RagError;
use locite_lib::rag::hybrid::{Candidate, Reranker};
use tokenizers::{Tokenizer, TruncationParams, TruncationStrategy};

pub const IDS: &[&str] = &["ms-marco-MiniLM-L6-v2", "jina-reranker-v1-tiny-en"];
const WORDS: &str = "bert.embeddings.word_embeddings.weight";

enum Encoder {
    Bert(bert::BertModel),
    /// candle's JinaBERT adds token type 0 to every token. The word table is doubled with
    /// type 1 folded into the second half, so a passage token `id` becomes `id + vocab`.
    Jina(jina_bert::BertModel, u32),
}

pub struct BertReranker {
    encoder: Encoder,
    pooler: Linear,
    classifier: Linear,
    tokenizer: Tokenizer,
    top_n: usize,
}

impl BertReranker {
    pub fn load(
        models: &Path,
        id: &str,
        top_n: usize,
        max_tokens: usize,
    ) -> Result<Self, Box<dyn Error>> {
        let dir = models.join(id);
        let config = std::fs::read(dir.join("config.json"))?;
        let mut tokenizer =
            Tokenizer::from_file(dir.join("tokenizer.json")).map_err(|e| e.to_string())?;
        tokenizer.with_padding(None);
        tokenizer
            .with_truncation(Some(TruncationParams {
                max_length: max_tokens,
                strategy: TruncationStrategy::LongestFirst,
                ..Default::default()
            }))
            .map_err(|e| e.to_string())?;
        let mut tensors =
            candle_core::safetensors::load(dir.join("model.safetensors"), &Device::Cpu)?;
        let encoder = if id.starts_with("jina") {
            let mut cfg: jina_bert::Config = serde_json::from_slice(&config)?;
            // The tanh GELU, as the app's reranker uses (ADR-040).
            cfg.hidden_act = candle_nn::Activation::NewGelu;
            // ALiBi biases are built for every position up to this; 8192 would take 3 GB.
            cfg.max_position_embeddings = max_tokens;
            let w = tensors[WORDS].to_dtype(DType::F32)?;
            let t = tensors["bert.embeddings.token_type_embeddings.weight"].to_dtype(DType::F32)?;
            let shift = (t.get(1)? - t.get(0)?)?;
            tensors.insert(
                WORDS.into(),
                Tensor::cat(&[&w, &w.broadcast_add(&shift)?], 0)?,
            );
            let vocab = cfg.vocab_size;
            cfg.vocab_size *= 2;
            let vb = VarBuilder::from_tensors(tensors.clone(), DType::F32, &Device::Cpu);
            Encoder::Jina(
                jina_bert::BertModel::new(vb.pp("bert"), &cfg)?,
                vocab as u32,
            )
        } else {
            let mut cfg: bert::Config = serde_json::from_slice(&config)?;
            cfg.hidden_act = bert::HiddenAct::GeluApproximate;
            let vb = VarBuilder::from_tensors(tensors.clone(), DType::F32, &Device::Cpu);
            Encoder::Bert(bert::BertModel::load(vb.pp("bert"), &cfg)?)
        };
        let vb = VarBuilder::from_tensors(tensors, DType::F32, &Device::Cpu);
        let hidden = vb
            .get_unchecked_dtype("classifier.weight", DType::F32)?
            .dim(1)?;
        Ok(Self {
            encoder,
            pooler: linear(hidden, hidden, vb.pp("bert.pooler.dense"))?,
            classifier: linear(hidden, 1, vb.pp("classifier"))?,
            tokenizer,
            top_n,
        })
    }

    #[allow(dead_code)] // the eval reranks; only rerank_bench scores directly
    pub fn score(&self, query: &str, passages: &[String]) -> Result<Vec<f32>, Box<dyn Error>> {
        passages.iter().map(|p| self.one(query, p)).collect()
    }

    fn one(&self, query: &str, passage: &str) -> Result<f32, Box<dyn Error>> {
        let enc = self
            .tokenizer
            .encode((query, passage), true)
            .map_err(|e| e.to_string())?;
        let out = match &self.encoder {
            Encoder::Bert(m) => {
                let ids = Tensor::new(enc.get_ids(), &Device::Cpu)?.unsqueeze(0)?;
                let types = Tensor::new(enc.get_type_ids(), &Device::Cpu)?.unsqueeze(0)?;
                m.forward(&ids, &types, None)?
            }
            Encoder::Jina(m, vocab) => {
                let ids: Vec<u32> = enc
                    .get_ids()
                    .iter()
                    .zip(enc.get_type_ids())
                    .map(|(id, ty)| id + vocab * ty)
                    .collect();
                m.forward(&Tensor::new(ids, &Device::Cpu)?.unsqueeze(0)?)?
            }
        };
        let cls = out.i((.., 0))?;
        let logit = self
            .classifier
            .forward(&self.pooler.forward(&cls)?.tanh()?)?;
        Ok(logit.flatten_all()?.get(0)?.to_scalar::<f32>()?)
    }
}

impl Reranker for BertReranker {
    fn rerank(
        &self,
        query: &str,
        candidates: &mut Vec<Candidate>,
        stop: &dyn Fn() -> bool,
    ) -> Result<(), RagError> {
        let n = candidates.len().min(self.top_n);
        let mut scores = Vec::with_capacity(n);
        for c in &candidates[..n] {
            if stop() {
                return Err(RagError::RerankStopped);
            }
            let d = &c.detail;
            let passage = format!(
                "{}\n{}",
                title(&d.rel_path, d.section_path.as_deref()),
                d.text
            );
            scores.push(self.one(query, &passage).map_err(|_| RagError::Tokenizer)?);
        }
        for (c, s) in candidates.iter_mut().zip(scores) {
            c.score = s;
            c.reranked = true;
        }
        candidates[..n].sort_by(|a, b| b.score.total_cmp(&a.score));
        Ok(())
    }
}
