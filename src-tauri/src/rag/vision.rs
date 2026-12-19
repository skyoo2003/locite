// SPDX-License-Identifier: GPL-3.0-or-later
//! Reads a page image with a vision-language model through llama.cpp's `mtmd` (ADR-082), in
//! place of Apple Vision OCR when the user picks one. Calls block; the index queue runs them on
//! its workers.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use llama_cpp_2::mtmd::{MtmdBitmap, MtmdContext, MtmdContextParams, MtmdInputText};

use super::embedder::{IdleSlot, MODEL_IDLE};
use super::error::RagError;
use super::models::{CatalogFile, CatalogModel, ModelKind};
use super::synthesizer::{backend, gemma4_prompt, llm_err, verify_pin};
use crate::ingest::error::OcrError;
use crate::ingest::layout::Arranged;
use crate::ingest::ocr::{OcrEngine, OcrLang, OcrLine};
use crate::ingest::parser::Span;
use crate::security::paths::ScopedPath;

/// Ends a page that never stops, such as a model repeating a line.
const MAX_PAGE_TOKENS: usize = 3072;
/// The visual token budget per page. More reads smaller print and takes longer.
const IMAGE_MAX_TOKENS: i32 = 1024;
const PROMPT: &str = "Transcribe all text in this image exactly as written, in reading order, \
one line of output per line of text. Only where the image shows a table, write that table as a \
Markdown table. Do not add, explain, summarize, or translate anything. If the image has no text, \
reply with nothing.";
/// A vision model gives no reliable line positions, so every span points at the whole page.
const PAGE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

/// `mtmd` is declared first so it drops before the model it points into.
struct Loaded {
    mtmd: Mutex<MtmdContext>,
    model: llama_cpp_2::model::LlamaModel,
}

pub struct VisionReader {
    entry: &'static CatalogModel,
    files: [(PathBuf, &'static CatalogFile); 2],
    loaded: IdleSlot<Loaded>,
    /// One page at a time: a second context would double the GPU memory.
    reading: Mutex<()>,
}

impl VisionReader {
    /// The catalog's vision model `id`: its language model GGUF and its `mmproj` GGUF.
    pub fn new(models_dir: &Path, id: &str) -> Result<Self, RagError> {
        let entry = super::models::find(id)
            .filter(|m| m.kind == ModelKind::Vision)
            .ok_or(RagError::UnknownModel)?;
        let [a, b] = entry.files.as_slice() else {
            return Err(RagError::UnknownModel);
        };
        let (projector, language) = if a.name.contains("mmproj") {
            (a, b)
        } else {
            (b, a)
        };
        let path = |f: &CatalogFile| {
            ScopedPath::new(models_dir, &super::models::file_path(f))
                .map(|p| p.as_path().to_owned())
        };
        Ok(Self {
            entry,
            files: [(path(language)?, language), (path(projector)?, projector)],
            loaded: IdleSlot::new(MODEL_IDLE),
            reading: Mutex::new(()),
        })
    }

    pub fn id(&self) -> &'static str {
        &self.entry.id
    }

    fn load(&self) -> Result<Loaded, RagError> {
        let [(language, language_pin), (projector, projector_pin)] = &self.files;
        verify_pin(language, language_pin)?;
        verify_pin(projector, projector_pin)?;
        let params = llama_cpp_2::model::params::LlamaModelParams::default().with_n_gpu_layers(999);
        let model = llama_cpp_2::model::LlamaModel::load_from_file(backend()?, language, &params)
            .map_err(llm_err)?;
        let params = MtmdContextParams {
            image_max_tokens: IMAGE_MAX_TOKENS,
            ..MtmdContextParams::default()
        };
        let mtmd =
            MtmdContext::init_from_file(projector.to_str().ok_or(RagError::Llm)?, &model, &params)
                .map_err(llm_err)?;
        Ok(Loaded {
            mtmd: Mutex::new(mtmd),
            model,
        })
    }

    /// The page's text as the model writes it, or `""` for a page without text.
    pub fn read(&self, image: &image::RgbaImage) -> Result<String, RagError> {
        use llama_cpp_2::context::params::LlamaContextParams;
        use llama_cpp_2::llama_batch::LlamaBatch;
        use llama_cpp_2::model::LlamaChatMessage;
        use llama_cpp_2::sampling::LlamaSampler;

        let _one = self.reading.lock().unwrap_or_else(PoisonError::into_inner);
        let loaded = self.loaded.get(|| self.load())?;
        let model = &loaded.model;
        let mut mtmd = loaded.mtmd.lock().unwrap_or_else(PoisonError::into_inner);
        let rgb = image::DynamicImage::ImageRgba8(image.clone()).into_rgb8();
        let bitmap = MtmdBitmap::from_image_data(rgb.width(), rgb.height(), rgb.as_raw())
            .map_err(llm_err)?;
        let template = model.chat_template(None).map_err(llm_err)?;
        let marker = llama_cpp_2::mtmd::mtmd_default_marker();
        let user = format!("{marker}{PROMPT}");
        let prompt = match gemma4_prompt(&template, "", &user) {
            Some(p) => p,
            None => {
                let chat = [LlamaChatMessage::new("user".into(), user).map_err(llm_err)?];
                model
                    .apply_chat_template(&template, &chat, true)
                    .map_err(llm_err)?
            }
        };
        let chunks = mtmd
            .tokenize(
                MtmdInputText {
                    text: prompt,
                    add_special: true,
                    parse_special: true,
                },
                &[&bitmap],
            )
            .map_err(llm_err)?;
        const N_BATCH: i32 = 512;
        // Not `total_positions`: Qwen3-VL gives a 1,000-token image about 100 positions, and the
        // page then fails once the reply fills the context.
        let n_ctx = u32::try_from(chunks.total_tokens() + MAX_PAGE_TOKENS + 8).map_err(llm_err)?;
        let params = LlamaContextParams::default()
            .with_n_ctx(std::num::NonZeroU32::new(n_ctx))
            .with_n_batch(N_BATCH as u32);
        let mut ctx = model.new_context(backend()?, params).map_err(llm_err)?;
        let start = chunks
            .eval_chunks(&mut mtmd, &mut ctx, 0, 0, N_BATCH, true)
            .map_err(llm_err)?;
        let vocab = model.vocab();
        let mut sampler = LlamaSampler::greedy();
        let mut batch = LlamaBatch::new(1, 1);
        let mut bytes = Vec::new();
        for pos in (start..).take(MAX_PAGE_TOKENS) {
            let token = sampler.sample(&ctx, -1);
            if vocab.is_eog(token) {
                break;
            }
            bytes.extend(vocab.token_to_piece(token, false, None));
            batch.clear();
            batch.add(token, pos, &[0], true).map_err(llm_err)?;
            ctx.decode(&mut batch).map_err(llm_err)?;
        }
        Ok(unfence(&String::from_utf8_lossy(&bytes)).to_owned())
    }
}

/// Drops a code fence the model sometimes wraps its whole reply in.
fn unfence(reply: &str) -> &str {
    let t = reply.trim();
    let Some(inner) = t.strip_prefix("```").and_then(|r| r.strip_suffix("```")) else {
        return t;
    };
    // The fence's language tag ("markdown") runs to the first newline.
    inner
        .split_once('\n')
        .map_or(inner, |(_, body)| body)
        .trim()
}

/// One span per non-blank line, all pointing at the whole page; `has_table` when a Markdown
/// table's separator row appears.
fn arranged(text: String) -> Arranged {
    let mut spans = Vec::new();
    let mut n = 0u32;
    let mut has_table = false;
    for line in text.split('\n') {
        let len = line.chars().count() as u32;
        let t = line.trim();
        if !t.is_empty() {
            spans.push(Span {
                char_start: n,
                char_end: n + len,
                bbox: PAGE,
            });
        }
        has_table |= t.starts_with('|') && t.contains("---");
        n += len + 1;
    }
    Arranged {
        text,
        spans,
        has_table,
    }
}

impl OcrEngine for VisionReader {
    fn recognize(&self, image: &image::RgbaImage, _: &[OcrLang]) -> Result<Vec<OcrLine>, OcrError> {
        Ok(self
            .read_page(image, &[])?
            .text
            .lines()
            .map(|l| OcrLine {
                text: l.to_owned(),
                bbox: PAGE,
            })
            .collect())
    }

    /// The model reads in its own order and writes tables itself, so `layout::arrange`, which
    /// works from line positions, is skipped.
    fn read_page(&self, image: &image::RgbaImage, _: &[OcrLang]) -> Result<Arranged, OcrError> {
        self.read(image)
            .map(arranged)
            .map_err(|_| OcrError::Engine("vision model failed"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fenced_reply_is_unwrapped() {
        assert_eq!(unfence("```markdown\n| a | b |\n```"), "| a | b |");
        assert_eq!(unfence("```\nplain\n```"), "plain");
        assert_eq!(unfence("  no fence \n"), "no fence");
    }

    #[test]
    fn every_line_gets_a_page_span_and_a_markdown_table_is_noticed() {
        let a = arranged("Title\n\n| a | b |\n|---|---|\n| 1 | 2 |".into());
        assert_eq!(a.spans.len(), 4);
        assert!(a.spans.iter().all(|s| s.bbox == PAGE));
        let chars: Vec<char> = a.text.chars().collect();
        let first: String = chars[a.spans[0].char_start as usize..a.spans[0].char_end as usize]
            .iter()
            .collect();
        assert_eq!(first, "Title");
        assert!(a.has_table);
        assert!(!arranged("no table | here".into()).has_table);
    }

    /// `LOCITE_MODELS_DIR`, or `<repo>/models`.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "needs model weights: scripts/fetch-models.sh"]
    fn real_vision_models_read_rendered_text() {
        let dir = std::env::var_os("LOCITE_MODELS_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../models"));
        let image = crate::ingest::pdf::tests::hello_image();
        for id in super::super::models::ids(ModelKind::Vision) {
            let entry = super::super::models::find(id).unwrap();
            if !entry
                .files
                .iter()
                .all(|f| dir.join(super::super::models::file_path(f)).is_file())
            {
                continue;
            }
            let r = VisionReader::new(&dir, id).unwrap();
            let started = std::time::Instant::now();
            let text = r.read(&image).unwrap();
            eprintln!("{id}: {:?} {:?}", started.elapsed(), text);
            assert!(
                text.contains(&crate::ingest::pdf::tests::hello_text()),
                "{id}"
            );
            assert!(!arranged(text).has_table, "{id}: one line is not a table");

            let page = crate::ingest::pdf::tests::page_image(&[
                (72.0, 760.0, "Lease Summary", 20.0),
                (
                    72.0,
                    720.0,
                    "Either party may end this lease with sixty days written notice.",
                    11.0,
                ),
                (
                    72.0,
                    704.0,
                    "Rent is due on the first business day of each month.",
                    11.0,
                ),
                (72.0, 660.0, "Item", 11.0),
                (220.0, 660.0, "Amount", 11.0),
                (360.0, 660.0, "Due", 11.0),
                (72.0, 640.0, "Deposit", 11.0),
                (220.0, 640.0, "4,800", 11.0),
                (360.0, 640.0, "2027-01-15", 11.0),
                (72.0, 620.0, "Monthly rent", 11.0),
                (220.0, 620.0, "2,400", 11.0),
                (360.0, 620.0, "2027-02-01", 11.0),
                (
                    72.0,
                    590.0,
                    "Small print: a late fee of 50 applies after the fifth day.",
                    8.0,
                ),
            ]);
            let started = std::time::Instant::now();
            let a = arranged(r.read(&page).unwrap());
            eprintln!("{id} page: {:?}\n{}", started.elapsed(), a.text);
            for want in [
                "sixty days written notice",
                "first business day",
                "4,800",
                "2027-02-01",
                "late fee of 50 applies after the fifth day",
            ] {
                assert!(a.text.contains(want), "{id}: {want}");
            }
        }
    }
}
