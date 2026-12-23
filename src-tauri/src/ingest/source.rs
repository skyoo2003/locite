// SPDX-License-Identifier: GPL-3.0-or-later
//! What the in-app viewer shows for a chunk: where to look in a PDF or image, whose bytes the
//! webview fetches with `read_source_bytes`, or the blocks of a TXT, Markdown, or DOCX file as it
//! is now, with the chunk's runs marked. Synchronous; callers run it in `spawn_blocking`.

use std::ops::Range;

use serde::Serialize;
use sha2::{Digest, Sha256};

use super::blocks::{Block, Layout, Run, RunAt};
use super::chunker::{doc_text, section_path};
use super::error::ParseError;
use super::parser::{read_capped, ParsedDocument, ParserRegistry};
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
        /// The whole file as it is now. No run is cited when stale.
        blocks: Vec<Block>,
        /// The heading of the chunk's section, as an index in `blocks`. Only when stale, and
        /// only if the file still has that section.
        scroll_to: Option<u32>,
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
            let (doc, layout) = ParserRegistry::new().parse_blocks(path)?;
            let text = doc_text(&doc);
            let chunk = src.start_offset as usize..src.end_offset as usize;
            // The text check also catches a file that changed between the hash and the parse.
            let mut at_chunk = TextReader::new(&text);
            at_chunk.read_to(chunk.start);
            let stale = !same_file || at_chunk.read_to(chunk.end) != src.text;
            let scroll_to = layout
                .headings
                .iter()
                .find(|(_, path)| section_path(path) == src.section_path)
                .filter(|_| stale)
                .and_then(|(block, _)| u32::try_from(*block).ok());
            SourceView::Text {
                file_name,
                blocks: cite(&doc, &text, layout, if stale { 0..0 } else { chunk }),
                scroll_to,
                stale,
            }
        }
    })
}

/// The file's bytes, at most `MAX_FILE_BYTES`.
pub fn read_bytes(path: &ScopedPath) -> Result<Vec<u8>, ParseError> {
    Ok(read_capped(path)?.0)
}

/// Reads a text front to back by `char` index, so many reads cost one pass.
struct TextReader<'a> {
    rest: &'a str,
    at: usize,
}

impl<'a> TextReader<'a> {
    fn new(text: &'a str) -> Self {
        Self { rest: text, at: 0 }
    }

    fn read_to(&mut self, to: usize) -> &'a str {
        let chars = to.saturating_sub(self.at);
        let byte = self.rest.char_indices().nth(chars);
        let (read, rest) = self.rest.split_at(byte.map_or(self.rest.len(), |(i, _)| i));
        (self.rest, self.at) = (rest, self.at + chars);
        read
    }
}

/// The blocks with their text, each run split where `chunk` (a `char` range of `text`, the doc
/// text) starts and ends.
fn cite(doc: &ParsedDocument, text: &str, layout: Layout, chunk: Range<usize>) -> Vec<Block> {
    let unit_starts: Vec<usize> = doc
        .units
        .iter()
        .scan(0, |next, u| {
            let start = *next;
            *next += u.text.chars().count() + 1;
            Some(start)
        })
        .collect();
    let mut reader = TextReader::new(text);
    let mut cut = |r: RunAt| {
        let (start, end) = (unit_starts[r.unit] + r.start, unit_starts[r.unit] + r.end);
        reader.read_to(start);
        [
            (chunk.start.clamp(start, end), false),
            (chunk.end.clamp(start, end), true),
            (end, false),
        ]
        .map(|(to, cited)| Run::new(reader.read_to(to).to_owned(), r.style, cited))
        .into_iter()
        .filter(|run| !run.text.is_empty())
    };
    let blocks = layout.blocks.into_iter();
    blocks.map(|b| b.map_runs(&mut cut)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ingest::blocks::BlockBody;
    use crate::ingest::parser::tests::{document, fixture, p, table, zip_bytes, RICH_MD};
    use crate::storage::documents::DocFile;

    fn chunk_of(path: &ScopedPath, cited: &str, section: Option<&str>) -> ChunkSource {
        let text = doc_text(&ParserRegistry::new().parse(path).unwrap());
        let start = text[..text.find(cited).unwrap()].chars().count();
        let name = path.as_path().file_name().unwrap().to_str().unwrap();
        ChunkSource {
            file: DocFile {
                folder_id: 1,
                root: String::new(),
                rel_path: name.to_owned(),
                enabled: true,
                mtime: None,
            },
            ext: name.rsplit('.').next().unwrap().to_owned(),
            page: None,
            section_path: section.map(str::to_owned),
            start_offset: start as u32,
            end_offset: (start + cited.chars().count()) as u32,
            rects: Vec::new(),
            text: cited.to_owned(),
            sha256: Some(Sha256::digest(read_bytes(path).unwrap()).into()),
        }
    }

    fn text_view(name: &str, file: impl AsRef<[u8]>, cited: &str) -> SourceView {
        let (_dir, path) = fixture(file.as_ref(), name);
        view(&path, &chunk_of(&path, cited, None)).unwrap()
    }

    /// One line per block: quotes as `>`, list depth as `-`, the marker, the kind, then its runs
    /// between `|`, with `*` bold, `/` italic, `` ` `` code, and `[]` around cited text. Cells end
    /// in `;` and rows in `;;`.
    fn drawn(view: SourceView) -> Vec<String> {
        let SourceView::Text { blocks, .. } = view else {
            unreachable!("a text file")
        };
        let run = |r: &Run| {
            let mark = |on: bool, m: &str| if on { m.to_owned() } else { String::new() };
            let style = mark(r.bold, "*") + &mark(r.italic, "/") + &mark(r.code, "`");
            if r.cited {
                format!("{style}[{}]", r.text)
            } else {
                format!("{style}{}", r.text)
            }
        };
        let runs = |rs: &Vec<Run>| rs.iter().map(run).collect::<Vec<_>>().join("|");
        let draw = |b: &Block| {
            let body = match &b.body {
                BlockBody::Heading { level, runs: rs } => format!("h{level} {}", runs(rs)),
                BlockBody::Paragraph { runs: rs } => format!("p {}", runs(rs)),
                BlockBody::Code { runs: rs } => format!("code {}", runs(rs)),
                BlockBody::Html { text } => format!("html {text}"),
                BlockBody::Table { header, rows } => {
                    let row = |cells: &Vec<Vec<Run>>| cells.iter().map(runs).collect::<Vec<_>>();
                    let rows: Vec<String> = rows.iter().map(|r| row(r).join(";")).collect();
                    format!("table {header} {}", rows.join(";;"))
                }
            };
            let (quote, indent) = (">".repeat(b.quote.into()), "-".repeat(b.indent.into()));
            let marker = b.marker.as_deref().unwrap_or_default();
            format!("{quote}{indent}{marker} {body}")
        };
        blocks.iter().map(draw).collect()
    }

    fn cited(name: &str, file: &str, chunk: &str) -> String {
        let SourceView::Text { blocks, stale, .. } = text_view(name, file, chunk) else {
            unreachable!("a text file")
        };
        assert!(!stale);
        let mut out = String::new();
        for block in blocks {
            block.map_runs(|r| {
                if r.cited {
                    out.push_str(&r.text);
                }
                None::<Run>
            });
        }
        out
    }

    #[test]
    fn markdown_keeps_its_structure() {
        let v = text_view("r.md", RICH_MD, "hard line 😀 inline & 한.");
        assert_eq!(drawn(v), [" p Intro with |*bold|, |/em|, |*/both|, |`code|, a link and alt text. Soft line,\n|[hard line 😀 inline & 한.]", " h1 Guide |/one", "-• p 상위", "--• p 하위 more", "-• p second", "- p Its second paragraph.", "- code run  --now\n\n  indented\n", "-• p [ ] task", "-• p ", "-3. p three", "-4. p four", "-• p 부모", "--• p 자식", "> p quoted |*text", ">> p deeper", ">-• p in quote", " h2 Same", " table true Name;값;;*a;*각;;;`x| 🚀", " html <div>\n  raw <i>html</i>\n</div>", " h1 Other", " h2 Same", " code first code\nlast code\n", " p ~~struck~~ note[^1]", " p [^1]: a footnote", " p "]);
    }

    #[test]
    fn a_citation_may_start_inside_a_list_or_a_table() {
        let from_list = "second paragraph.\nrun  --now\n\n  indented\n\n\n[ ] ta";
        assert_eq!(
            cited("r.md", RICH_MD, from_list),
            "second paragraph.run  --now\n\n  indented\n[ ] ta"
        );
        assert_eq!(
            cited("r.md", RICH_MD, "값\na\t각\n\tx 🚀\nfirst"),
            "값a각x 🚀first"
        );
    }

    #[test]
    fn a_style_boundary_inside_a_syllable_gives_it_to_the_later_run() {
        let md = "\u{1100}**\u{1161}\u{11a8}** 끝 \u{1112}\u{1161}*\u{11ab}*";
        let v = text_view("n.md", md, "각 끝");
        assert_eq!(drawn(v), [" p *[각]|[ 끝]| |/한"]);
    }

    #[test]
    fn docx_sections_are_paragraphs() {
        let body = [
            p(Some("Heading1"), "제1장"),
            p(None, "하나 😀"),
            table(&[&["a", "b"], &["c", "d"]]),
        ]
        .concat();
        let file = zip_bytes(&[("word/document.xml", &document(&body))]);
        let v = text_view("d.docx", file, "b\nc");
        assert_eq!(drawn(v), [" p 하나 😀\na\t|[b\nc]|\td"]);
    }

    #[test]
    fn txt_units_are_paragraphs() {
        let v = text_view("a.txt", "하나 😀\n둘\n\n\n  셋 넷\n", "둘\n  셋");
        assert_eq!(drawn(v), [" p 하나 😀\n|[둘]", " p [  셋]| 넷"]);
    }

    #[test]
    fn a_stale_view_goes_to_the_section_with_the_same_full_path() {
        let md = "# A\n\none\n\n## Same\n\ntwo\n\n# B\n\n## Same\n\nthree\n";
        let (_dir, path) = fixture(md.as_bytes(), "s.md");
        let at = |section: Option<&str>| {
            let src = ChunkSource {
                sha256: Some([0; 32]),
                ..chunk_of(&path, "one", section)
            };
            let SourceView::Text {
                scroll_to, stale, ..
            } = view(&path, &src).unwrap()
            else {
                unreachable!("a text file")
            };
            assert!(stale);
            scroll_to
        };
        // Blocks: 0 A, 1 one, 2 Same, 3 two, 4 B, 5 Same, 6 three.
        assert_eq!(at(Some("B > Same")), Some(5));
        assert_eq!(at(Some("A > Same")), Some(2));
        assert_eq!(at(Some("Same")), None);
        assert_eq!(at(None), None);
    }

    #[test]
    fn kinds_follow_the_extension() {
        assert_eq!(kind_of("PDF"), ViewKind::Pdf);
        assert_eq!(kind_of("jpeg"), ViewKind::Image);
        assert_eq!(kind_of("docx"), ViewKind::Text);
    }
}
