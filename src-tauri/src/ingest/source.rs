// SPDX-License-Identifier: GPL-3.0-or-later
//! What the in-app viewer shows for a chunk: where to look in a PDF or image, whose bytes the
//! webview fetches with `read_source_bytes`, or the current text of a TXT, Markdown, or DOCX
//! file with the chunk's range in it. Synchronous; callers run it in `spawn_blocking`.

use serde::Serialize;
use sha2::{Digest, Sha256};

use super::chunker::doc_text;
use super::error::ParseError;
use super::parser::{read_capped, ParserRegistry};
use crate::security::paths::ScopedPath;
use crate::storage::documents::ChunkSource;

// No Debug, because `Text` holds the document.
#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SourceView {
    /// `rects` are normalized to the page as displayed (crop box, /Rotate applied).
    Pdf {
        file_name: String,
        page: u32,
        rects: Vec<[f32; 4]>,
        /// Hex SHA-256 of the file the chunks were made from; empty when unknown. The webview
        /// hashes the bytes it fetches and shows no rects when they differ.
        sha256: String,
    },
    /// `rects` are normalized to the image's stored pixels, before any EXIF orientation.
    Image {
        file_name: String,
        rects: Vec<[f32; 4]>,
        sha256: String,
    },
    Text {
        file_name: String,
        /// The whole text of the file as it is now.
        text: String,
        /// The chunk's UTF-16 range in `text`; `None` when stale.
        range: Option<[u32; 2]>,
        section: Option<String>,
        /// The file changed after it was indexed.
        stale: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewKind {
    Pdf,
    Image,
    Text,
}

/// By extension, as the parsers admit them.
pub fn kind_of(ext: &str) -> ViewKind {
    match ext.to_ascii_lowercase().as_str() {
        "pdf" => ViewKind::Pdf,
        "png" | "jpg" | "jpeg" => ViewKind::Image,
        _ => ViewKind::Text,
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The view of `src`, whose file is `path`. Only TXT, Markdown, and DOCX are read here.
pub fn view(path: &ScopedPath, src: &ChunkSource) -> Result<SourceView, ParseError> {
    let file_name = std::path::Path::new(&src.file.rel_path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let sha256 = src.sha256.map(|s| hex(&s)).unwrap_or_default();
    Ok(match kind_of(&src.ext) {
        ViewKind::Pdf => SourceView::Pdf {
            file_name,
            page: src.page.unwrap_or(1),
            rects: src.rects.clone(),
            sha256,
        },
        ViewKind::Image => SourceView::Image {
            file_name,
            rects: src.rects.clone(),
            sha256,
        },
        ViewKind::Text => {
            let (bytes, _) = read_capped(path)?;
            let same_file = src.sha256 == Some(Sha256::digest(&bytes).into());
            let text = doc_text(&ParserRegistry::new().parse(path)?);
            // The slice check also catches a file that changed between the hash and the parse.
            let range = utf16_range(&text, src.start_offset, src.end_offset)
                .filter(|_| same_file)
                .filter(|&[a, b]| {
                    let units: Vec<u16> = text.encode_utf16().collect();
                    String::from_utf16_lossy(&units[a as usize..b as usize]) == src.text
                });
            SourceView::Text {
                file_name,
                stale: range.is_none(),
                text,
                range,
                section: src.section_path.clone(),
            }
        }
    })
}

/// The file's bytes, at most `MAX_FILE_BYTES`.
pub fn read_bytes(path: &ScopedPath) -> Result<Vec<u8>, ParseError> {
    Ok(read_capped(path)?.0)
}

/// `char` range `start..end` of `text` in UTF-16 units; `None` when out of bounds.
fn utf16_range(text: &str, start: u32, end: u32) -> Option<[u32; 2]> {
    let (mut units, mut chars) = (0u32, 0u32);
    let mut a = None;
    for c in text.chars().chain(std::iter::once('\0')) {
        if chars == start {
            a = Some(units);
        }
        if chars == end {
            return a.map(|a| [a, units]);
        }
        units += c.len_utf16() as u32;
        chars += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_range_counts_hangul_and_emoji() {
        let t = "가😀b";
        assert_eq!(utf16_range(t, 0, 1), Some([0, 1]));
        assert_eq!(utf16_range(t, 1, 3), Some([1, 4]));
        assert_eq!(utf16_range(t, 3, 3), Some([4, 4]));
        assert_eq!(utf16_range(t, 2, 4), None);
        assert_eq!(utf16_range(t, 2, 1), None);
    }

    #[test]
    fn kinds_follow_the_extension() {
        assert_eq!(kind_of("PDF"), ViewKind::Pdf);
        assert_eq!(kind_of("jpeg"), ViewKind::Image);
        assert_eq!(kind_of("docx"), ViewKind::Text);
    }
}
