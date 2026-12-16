// SPDX-License-Identifier: GPL-3.0-or-later
//! EmbeddingGemma 2's text tower (ADR-080), after `modeling_embedding_gemma2.py` in transformers
//! 5.27.1. candle has no model for it: Gemma 4 there lacks the per-layer inputs (PLE). An encoder:
//! every layer attends both ways, and no KV state is kept. The vision and audio towers in the
//! same file are never loaded.

use std::collections::HashMap;

use candle_core::{Module, Result, Tensor, D};
use candle_nn::{linear_no_bias, Activation, Embedding, Linear, VarBuilder};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct Config {
    pub text_config: TextConfig,
}

#[derive(Debug, Deserialize)]
pub struct TextConfig {
    pub vocab_size: usize,
    pub hidden_size: usize,
    pub embedding_dim: usize,
    pub hidden_size_per_layer_input: usize,
    pub intermediate_size: usize,
    pub num_hidden_layers: usize,
    pub num_attention_heads: usize,
    pub num_key_value_heads: usize,
    pub head_dim: usize,
    /// Keyed by layer index ("05"); full-attention layers use wider heads.
    #[serde(default)]
    pub per_layer_config: HashMap<String, LayerShape>,
    pub layer_types: Vec<String>,
    pub rope_parameters: HashMap<String, RopeParameters>,
    pub sliding_window: usize,
    pub rms_norm_eps: f64,
    pub hidden_activation: Activation,
}

#[derive(Debug, Deserialize)]
pub struct LayerShape {
    pub head_dim: usize,
    pub num_key_value_heads: usize,
}

#[derive(Debug, Deserialize)]
pub struct RopeParameters {
    pub rope_theta: f64,
}

/// `x * (mean(x²) + eps)^-0.5 * w`, with `w` all ones for the unscaled value norm.
struct Norm {
    weight: Tensor,
    eps: f32,
}

impl Norm {
    fn new(size: usize, eps: f64, vb: VarBuilder) -> Result<Self> {
        Ok(Self {
            weight: vb.get(size, "weight")?,
            eps: eps as f32,
        })
    }

    fn unscaled(size: usize, eps: f64, vb: &VarBuilder) -> Result<Self> {
        Ok(Self {
            weight: Tensor::ones(size, vb.dtype(), vb.device())?,
            eps: eps as f32,
        })
    }

    fn forward(&self, x: &Tensor) -> Result<Tensor> {
        candle_nn::ops::rms_norm(&x.contiguous()?, &self.weight, self.eps)
    }
}

struct Attention {
    q: Linear,
    k: Linear,
    v: Linear,
    o: Linear,
    q_norm: Norm,
    k_norm: Norm,
    v_norm: Norm,
    heads: usize,
    kv_heads: usize,
    head_dim: usize,
    inv_freq: Tensor,
}

impl Attention {
    fn new(cfg: &TextConfig, idx: usize, vb: VarBuilder) -> Result<Self> {
        let shape = cfg.per_layer_config.iter().find_map(|(k, s)| {
            (k.parse::<usize>().ok() == Some(idx)).then_some((s.head_dim, s.num_key_value_heads))
        });
        let (head_dim, kv_heads) = shape.unwrap_or((cfg.head_dim, cfg.num_key_value_heads));
        let heads = cfg.num_attention_heads;
        let h = cfg.hidden_size;
        let theta = cfg
            .rope_parameters
            .get(&cfg.layer_types[idx])
            .ok_or_else(|| candle_core::Error::Msg("no rope parameters for a layer type".into()))?
            .rope_theta;
        let inv_freq: Vec<f32> = (0..head_dim / 2)
            .map(|i| 1.0 / theta.powf(2.0 * i as f64 / head_dim as f64) as f32)
            .collect();
        let eps = cfg.rms_norm_eps;
        Ok(Self {
            q: linear_no_bias(h, heads * head_dim, vb.pp("q_proj"))?,
            k: linear_no_bias(h, kv_heads * head_dim, vb.pp("k_proj"))?,
            v: linear_no_bias(h, kv_heads * head_dim, vb.pp("v_proj"))?,
            o: linear_no_bias(heads * head_dim, h, vb.pp("o_proj"))?,
            q_norm: Norm::new(head_dim, eps, vb.pp("q_norm"))?,
            k_norm: Norm::new(head_dim, eps, vb.pp("k_norm"))?,
            v_norm: Norm::unscaled(head_dim, eps, &vb)?,
            heads,
            kv_heads,
            head_dim,
            inv_freq: Tensor::new(inv_freq, vb.device())?,
        })
    }

    fn forward(&self, x: &Tensor) -> Result<Tensor> {
        let (b, t, _) = x.dims3()?;
        let split = |l: &Linear, n: usize| -> Result<Tensor> {
            l.forward(x)?
                .reshape((b, t, n, self.head_dim))?
                .transpose(1, 2)
        };
        let positions = Tensor::arange(0u32, t as u32, x.device())?.to_dtype(x.dtype())?;
        let freqs = positions
            .unsqueeze(1)?
            .broadcast_mul(&self.inv_freq.unsqueeze(0)?)?;
        let (cos, sin) = (freqs.cos()?, freqs.sin()?);
        let rope = |x: Tensor| candle_nn::rotary_emb::rope(&x.contiguous()?, &cos, &sin);
        let q = rope(self.q_norm.forward(&split(&self.q, self.heads)?)?)?;
        let k = rope(self.k_norm.forward(&split(&self.k, self.kv_heads)?)?)?;
        let v = self.v_norm.forward(&split(&self.v, self.kv_heads)?)?;
        let repeat =
            |x: Tensor| candle_transformers::utils::repeat_kv(x, self.heads / self.kv_heads);
        let (k, v) = (repeat(k)?.contiguous()?, repeat(v)?.contiguous()?);
        // Scale 1.0: q and k are already normed. No mask: one unpadded text per pass, and the
        // embedder cuts texts at 512 tokens, inside the 512-token sliding window.
        let weights = candle_nn::ops::softmax_last_dim(&q.matmul(&k.t()?)?)?;
        let out =
            weights
                .matmul(&v)?
                .transpose(1, 2)?
                .reshape((b, t, self.heads * self.head_dim))?;
        self.o.forward(&out)
    }
}

struct Layer {
    attn: Attention,
    gate: Linear,
    up: Linear,
    down: Linear,
    ple_gate: Linear,
    ple_projection: Linear,
    input_norm: Norm,
    post_attention_norm: Norm,
    pre_feedforward_norm: Norm,
    post_feedforward_norm: Norm,
    post_ple_norm: Norm,
    scalar: Tensor,
    act: Activation,
}

impl Layer {
    fn new(cfg: &TextConfig, idx: usize, vb: VarBuilder) -> Result<Self> {
        let (h, i, p, eps) = (
            cfg.hidden_size,
            cfg.intermediate_size,
            cfg.hidden_size_per_layer_input,
            cfg.rms_norm_eps,
        );
        let mlp = vb.pp("mlp");
        let ple = vb.pp("ple_block");
        Ok(Self {
            attn: Attention::new(cfg, idx, vb.pp("self_attn"))?,
            gate: linear_no_bias(h, i, mlp.pp("gate_proj"))?,
            up: linear_no_bias(h, i, mlp.pp("up_proj"))?,
            down: linear_no_bias(i, h, mlp.pp("down_proj"))?,
            ple_gate: linear_no_bias(h, p, ple.pp("per_layer_input_gate"))?,
            ple_projection: linear_no_bias(p, h, ple.pp("per_layer_projection"))?,
            input_norm: Norm::new(h, eps, vb.pp("input_layernorm"))?,
            post_attention_norm: Norm::new(h, eps, vb.pp("post_attention_layernorm"))?,
            pre_feedforward_norm: Norm::new(h, eps, vb.pp("pre_feedforward_layernorm"))?,
            post_feedforward_norm: Norm::new(h, eps, vb.pp("post_feedforward_layernorm"))?,
            post_ple_norm: Norm::new(h, eps, ple.pp("post_per_layer_input_norm"))?,
            scalar: vb.get(1, "layer_scalar")?,
            act: cfg.hidden_activation,
        })
    }

    fn forward(&self, x: &Tensor, per_layer_input: &Tensor) -> Result<Tensor> {
        let h = self.attn.forward(&self.input_norm.forward(x)?)?;
        let x = (x + self.post_attention_norm.forward(&h)?)?;
        let h = self.pre_feedforward_norm.forward(&x)?;
        let h = self
            .down
            .forward(&(self.act.forward(&self.gate.forward(&h)?)? * self.up.forward(&h)?)?)?;
        let x = (&x + self.post_feedforward_norm.forward(&h)?)?;
        let h = (self.act.forward(&self.ple_gate.forward(&x)?)? * per_layer_input)?;
        let h = self
            .post_ple_norm
            .forward(&self.ple_projection.forward(&h)?)?;
        (x + h)?.broadcast_mul(&self.scalar)
    }
}

pub struct Model {
    embed: Embedding,
    embed_scale: f64,
    ple_projection: Linear,
    ple_scale: f64,
    ple_norm: Norm,
    layers: Vec<Layer>,
    norm: Norm,
    projection: Linear,
    per_layer: usize,
}

impl Model {
    pub fn new(cfg: &TextConfig, vb: VarBuilder) -> Result<Self> {
        let (h, n, p) = (
            cfg.hidden_size,
            cfg.num_hidden_layers,
            cfg.hidden_size_per_layer_input,
        );
        let ple = vb.pp("ple");
        Ok(Self {
            embed: candle_nn::embedding(cfg.vocab_size, h, vb.pp("embed_tokens"))?,
            embed_scale: (h as f64).sqrt(),
            ple_projection: linear_no_bias(h, n * p, ple.pp("per_layer_model_projection"))?,
            ple_scale: (h as f64).powf(-0.5),
            ple_norm: Norm::new(p, cfg.rms_norm_eps, ple.pp("per_layer_projection_norm"))?,
            layers: (0..n)
                .map(|i| Layer::new(cfg, i, vb.pp(format!("layers.{i}"))))
                .collect::<Result<_>>()?,
            norm: Norm::new(h, cfg.rms_norm_eps, vb.pp("norm"))?,
            projection: linear_no_bias(h, cfg.embedding_dim, vb.pp("embedding_projection"))?,
            per_layer: p,
        })
    }

    /// Mean of the projected token states over `ids` (batch 1, no padding), not yet normalized.
    pub fn forward(&self, ids: &Tensor) -> Result<Tensor> {
        let (b, t) = ids.dims2()?;
        let x = (self.embed.forward(ids)? * self.embed_scale)?;
        let ple = (self.ple_projection.forward(&x)? * self.ple_scale)?.reshape((
            b,
            t,
            self.layers.len(),
            self.per_layer,
        ))?;
        let ple = self.ple_norm.forward(&ple)?;
        let mut x = x;
        for (i, layer) in self.layers.iter().enumerate() {
            x = layer.forward(&x, &ple.narrow(2, i, 1)?.squeeze(2)?)?;
        }
        self.projection
            .forward(&self.norm.forward(&x)?)?
            .mean(D::Minus2)
    }
}
