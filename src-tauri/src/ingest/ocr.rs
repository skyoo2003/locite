// SPDX-License-Identifier: GPL-3.0-or-later
//! OCR engines behind one trait: Apple Vision on macOS, a no-op elsewhere.
//! Synchronous on purpose, because callers run it in `spawn_blocking`.

use super::error::OcrError;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::VisionOcr;

/// One recognized line. No Debug, because it holds document text.
#[derive(Clone, PartialEq)]
pub struct OcrLine {
    pub text: String,
    /// Same convention as `Span::bbox`: `[x0, y0, x1, y1]`, 0..1, top-left origin.
    pub bbox: [f32; 4],
}

pub trait OcrEngine: Send + Sync {
    fn recognize(&self, image: &image::RgbaImage) -> Result<Vec<OcrLine>, OcrError>;

    /// The page's text in reading order. An engine that reads whole pages (ADR-082) writes it
    /// itself; one that finds lines leaves it to `layout::arrange`.
    fn read_page(&self, image: &image::RgbaImage) -> Result<super::layout::Arranged, OcrError> {
        Ok(super::layout::arrange(self.recognize(image)?))
    }
}

/// Recognizes nothing. For platforms without an engine, and for tests.
pub struct NoopOcr;

impl OcrEngine for NoopOcr {
    fn recognize(&self, _: &image::RgbaImage) -> Result<Vec<OcrLine>, OcrError> {
        Ok(Vec::new())
    }
}

pub fn default_engine() -> Box<dyn OcrEngine> {
    #[cfg(target_os = "macos")]
    return Box::new(VisionOcr);
    #[cfg(not(target_os = "macos"))]
    return Box::new(NoopOcr);
}

/// What `Db::sync_page_reader` records for the system OCR. The name differs where Vision detects the
/// language of a page, so scans are read again after the update, or macOS upgrade, that brings it.
pub fn system_reader() -> &'static str {
    #[cfg(target_os = "macos")]
    if macos::detects_language() {
        return "system-auto";
    }
    "system"
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn vision_reads_each_page_in_its_own_language() {
        assert_eq!(system_reader(), "system-auto", "the tests need macOS 13");
        for (page, want) in [
            (
                &include_bytes!("../../../tests/fixtures/ocr-ko.jpg")[..],
                "인공지능기술",
            ),
            (
                include_bytes!("../../../tests/fixtures/ocr-ja.jpg"),
                "に掲げる者が行う当該",
            ),
            (
                include_bytes!("../../../tests/fixtures/ocr-zh.jpg"),
                "国缔结或者参加的国际",
            ),
        ] {
            let image = image::load_from_memory(page).unwrap().to_rgba8();
            let text = VisionOcr.read_page(&image).unwrap().text;
            let letters: String = text.chars().filter(|c| c.is_alphabetic()).collect();
            assert!(letters.contains(want), "{text}");
        }
    }
}
