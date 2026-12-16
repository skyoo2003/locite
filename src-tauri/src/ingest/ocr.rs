// SPDX-License-Identifier: GPL-3.0-or-later
//! OCR engines behind one trait: Apple Vision on macOS, a no-op elsewhere.
//! Synchronous on purpose, because callers run it in `spawn_blocking`.

use super::error::OcrError;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::VisionOcr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OcrLang {
    EnUs,
    KoKr,
}

impl OcrLang {
    pub fn bcp47(self) -> &'static str {
        match self {
            Self::EnUs => "en-US",
            Self::KoKr => "ko-KR",
        }
    }
}

/// One recognized line. No Debug, because it holds document text.
#[derive(Clone, PartialEq)]
pub struct OcrLine {
    pub text: String,
    /// Same convention as `Span::bbox`: `[x0, y0, x1, y1]`, 0..1, top-left origin.
    pub bbox: [f32; 4],
}

pub trait OcrEngine: Send + Sync {
    fn recognize(
        &self,
        image: &image::RgbaImage,
        langs: &[OcrLang],
    ) -> Result<Vec<OcrLine>, OcrError>;

    /// The page's text in reading order. An engine that reads whole pages (ADR-081) writes it
    /// itself; one that finds lines leaves it to `layout::arrange`.
    fn read_page(
        &self,
        image: &image::RgbaImage,
        langs: &[OcrLang],
    ) -> Result<super::layout::Arranged, OcrError> {
        Ok(super::layout::arrange(self.recognize(image, langs)?))
    }
}

/// Recognizes nothing. For platforms without an engine, and for tests.
pub struct NoopOcr;

impl OcrEngine for NoopOcr {
    fn recognize(&self, _: &image::RgbaImage, _: &[OcrLang]) -> Result<Vec<OcrLine>, OcrError> {
        Ok(Vec::new())
    }
}

pub fn default_engine() -> Box<dyn OcrEngine> {
    #[cfg(target_os = "macos")]
    return Box::new(VisionOcr);
    #[cfg(not(target_os = "macos"))]
    return Box::new(NoopOcr);
}
