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
        #[cfg_attr(test, ts(type = "number"))]
        doc_id: i64,
        file_name: String,
        page: u32,
        rects: Vec<[f32; 4]>,
        /// Hex SHA-256 of the file the chunks were made from; empty when unknown. The webview
        /// hashes the bytes it fetches and shows no rects when they differ.
        sha256: String,
    },
    /// `rects` are normalized to the image's stored pixels, before any EXIF orientation.
    Image {
        #[cfg_attr(test, ts(type = "number"))]
        doc_id: i64,
        file_name: String,
        rects: Vec<[f32; 4]>,
        sha256: String,
    },
    Text {
        #[cfg_attr(test, ts(type = "number"))]
        doc_id: i64,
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
            doc_id: src.doc_id,
            file_name,
            page: src.page.unwrap_or(1),
            rects: src.rects.clone(),
            sha256,
        },
        ViewKind::Image => SourceView::Image {
            doc_id: src.doc_id,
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
                doc_id: src.doc_id,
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
    use crate::ingest::parser::tests::{
        document, fixture, item, numbered_docx, p, rich_docx, table, zip_bytes, RICH_MD,
    };
    use crate::storage::documents::DocFile;

    fn chunk_of(path: &ScopedPath, cited: &str, section: Option<&str>) -> ChunkSource {
        let text = doc_text(&ParserRegistry::new().parse(path).unwrap());
        let start = text[..text.find(cited).unwrap()].chars().count();
        let name = path.as_path().file_name().unwrap().to_str().unwrap();
        ChunkSource {
            doc_id: 1,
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
    fn a_citation_points_at_the_block_after_a_tight_items_text() {
        let v = text_view("t.md", "- one\n  - two\n- three\n  ***\n  four", "two");
        assert_eq!(
            drawn(v),
            ["-• p one", "--• p [two]", "-• p three", "- p four"]
        );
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

    fn docx(body: &str) -> Vec<u8> {
        zip_bytes(&[("word/document.xml", &document(body))])
    }

    /// A run with the given `w:rPr` content.
    fn r(props: &str, text: &str) -> String {
        format!(r#"<w:r><w:rPr>{props}</w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#)
    }

    #[test]
    fn docx_sections_keep_their_structure() {
        let body = [
            p(Some("Heading1"), "제1장"),
            p(None, "하나 😀"),
            table(&[&["a", "b"], &["c", "d"]]),
        ]
        .concat();
        let v = text_view("d.docx", docx(&body), "b\nc");
        assert_eq!(
            drawn(v),
            [" h1 제1장", " p 하나 😀", " table false a;[b];;[c];d"]
        );
    }

    #[test]
    fn docx_shapes_are_drawn_with_the_citation() {
        let v = text_view("s.docx", rich_docx(), "위 item\na\tb\nc\n<d>\nou");
        assert_eq!(
            drawn(v),
            [
                " h1 Terms |/one",
                "- p 상위 😀",
                "-- p *하|*[위 ]|[item]",
                " p [a\tb\nc\n<d>]",
                " p [ou]|t |*after",
                "- p /box",
                " p two",
                " table true wide;;값;;one |*two;in n1  n2   n3;x\ty;;;last;",
                " p end",
            ]
        );
        let from_cell = text_view("s.docx", rich_docx(), "wo; wide: in n1  n");
        assert_eq!(
            drawn(from_cell)[7],
            " table true wide;;값;;one |*t|*[wo];[in n1  n]|2   n3;x\ty;;;last;"
        );
    }

    #[test]
    fn docx_citation_marks_only_the_rows_own_cells() {
        // The second row repeats "one two", which is drawn in the row above.
        let v = text_view("s.docx", rich_docx(), "wide: one two; wide: last");
        assert_eq!(
            drawn(v)[7],
            " table true wide;;값;;one |*two;in n1  n2   n3;x\ty;;;[last];"
        );
    }

    #[test]
    fn docx_indexed_before_the_column_names_is_stale() {
        let (_dir, path) = fixture(&rich_docx(), "s.docx");
        // The text of the row as it was, for the same file.
        let old = ChunkSource {
            text: "one two\tin n1  n2   n3  \tx\ty".to_owned(),
            ..chunk_of(&path, "wide: one two; wide: in n1  n2", None)
        };
        let not_read_again = ChunkSource {
            sha256: None,
            ..chunk_of(&path, "last", None)
        };
        for src in [old, not_read_again] {
            let v = view(&path, &src).unwrap();
            assert!(matches!(v, SourceView::Text { stale: true, .. }));
            assert!(!drawn(v).concat().contains('['));
        }
    }

    #[test]
    fn docx_emphasis_is_the_runs_own_and_current() {
        let off = |v: &str| format!(r#"<w:b w:val="{v}"/><w:i w:val="{v}"/>"#);
        let body = format!(
            "<w:p><w:pPr><w:rPr><w:b/></w:rPr><w:pPrChange><w:pPr><w:rPr><w:i/></w:rPr></w:pPr></w:pPrChange></w:pPr>{}</w:p>",
            [
                r("", "mark "),
                r("<w:b/>", "b "),
                r(r#"<w:b w:val="1"/><w:i w:val="true"/>"#, "both "),
                r(&off("0"), "0 "),
                r(&off("false"), "false "),
                r(&off("off"), "off "),
                r("<w:i></w:i>", "i "),
                r("<w:b w:val=0/>", "malformed "),
                r("<w:rPrChange><w:rPr><w:b/><w:i/></w:rPr></w:rPrChange>", "old"),
            ]
            .concat()
        );
        let v = text_view("e.docx", docx(&body), "old");
        assert_eq!(
            drawn(v),
            [" p mark |*b |*/both |0 false off |/i |*malformed |[old]"]
        );
    }

    #[test]
    fn docx_list_depth_is_the_paragraphs_own_and_current() {
        let item = |ppr: &str| format!("<w:p><w:pPr>{ppr}</w:pPr><w:r><w:t>x</w:t></w:r></w:p>");
        let num = |level: &str, id: &str| {
            format!(r#"<w:numPr><w:ilvl w:val="{level}"/><w:numId w:val="{id}"/></w:numPr>"#)
        };
        let body = [
            item(&num("2", "7")),
            item(r#"<w:numPr><w:numId w:val="7"/></w:numPr>"#),
            item(&num("4294967295", "7")),
            item(&num("1", "0")),
            item(r#"<w:numPr><w:ilvl w:val="1"/></w:numPr>"#),
            item(&format!(
                "<w:pPrChange><w:pPr>{}</w:pPr></w:pPrChange>",
                num("1", "7")
            )),
        ]
        .concat();
        let v = text_view("l.docx", docx(&body), "x\nx");
        assert_eq!(
            drawn(v),
            [
                "--- p [x]",
                "- p [x]",
                "--------- p x",
                " p x",
                " p x",
                " p x"
            ]
        );
    }

    #[test]
    fn docx_table_header_and_spans() {
        let row = |trpr: &str, cells: &[(&str, &str)]| {
            let cells: String = cells
                .iter()
                .map(|(tcpr, text)| {
                    format!("<w:tc><w:tcPr>{tcpr}</w:tcPr>{}</w:tc>", p(None, text))
                })
                .collect();
            format!("<w:tr><w:trPr>{trpr}</w:trPr>{cells}</w:tr>")
        };
        let drawn_rows = |rows: &[String]| {
            let body = format!("<w:tbl>{}</w:tbl>", rows.concat());
            drawn(text_view("t.docx", docx(&body), "a"))
        };
        let (on, one) = ("<w:tblHeader/>", [("", "a")]);
        assert_eq!(
            drawn_rows(&[row(on, &one), row(on, &[("", "b")])]),
            [" table true [a];;b"]
        );
        assert_eq!(
            drawn_rows(&[row("", &one), row(on, &[("", "b")])]),
            [" table false [a];;b"]
        );
        assert_eq!(
            drawn_rows(&[row(r#"<w:tblHeader w:val="false"/>"#, &one)]),
            [" table false [a]"]
        );
        let old = "<w:trPrChange><w:trPr><w:tblHeader/></w:trPr></w:trPrChange>";
        assert_eq!(drawn_rows(&[row(old, &one)]), [" table false [a]"]);

        let span = |n: &str| format!(r#"<w:gridSpan w:val="{n}"/>"#);
        assert_eq!(
            drawn_rows(&[row(
                "",
                &[(&span("3"), "a"), (&span("0"), "b"), (&span("x"), "c")]
            )]),
            [" table false [a];;;b;c"]
        );
        assert_eq!(
            drawn_rows(&[row("", &[(&span("4000000000"), "a"), ("", "b")])]),
            [format!(" table false [a]{}b", ";".repeat(63))]
        );
        let before = r#"<w:gridBefore w:val="1"/>"#;
        assert_eq!(
            drawn_rows(&[row("", &[("", "a"), ("", "b")]), row(before, &[("", "c")])]),
            [" table false [a];b;;;c"]
        );
    }

    #[test]
    fn a_docx_table_in_a_text_box_shows_once() {
        let body = format!(
            "<w:p><w:r><w:t>out</w:t><w:txbxContent>{}</w:txbxContent></w:r></w:p>",
            table(&[&["a", "b"]])
        );
        let v = text_view("x.docx", docx(&body), "a");
        assert_eq!(drawn(v), [" p out", " table false [a];b"]);
    }

    #[test]
    fn a_docx_style_boundary_inside_a_syllable_gives_it_to_the_later_run() {
        let jamo = [
            r("", "\u{1100}"),
            r("<w:b/>", "\u{1161}\u{11a8}"),
            r("", " 끝 😀"),
        ]
        .concat();
        let body =
            format!("<w:p>{jamo}</w:p><w:tbl><w:tr><w:tc><w:p>{jamo}</w:p></w:tc></w:tr></w:tbl>");
        let v = text_view("n.docx", docx(&body), "끝 😀\n각");
        assert_eq!(drawn(v), [" p *각| |[끝 😀]", " table false *[각]| 끝 😀"]);
    }

    #[test]
    fn txt_units_are_paragraphs() {
        let v = text_view("a.txt", "하나 😀\n둘\n\n\n  셋 넷\n", "둘\n  셋");
        assert_eq!(drawn(v), [" p 하나 😀\n|[둘]", " p [  셋]| 넷"]);
    }

    #[test]
    fn a_stale_view_goes_to_the_section_with_the_same_full_path() {
        let md = "# A\n\none\n\n## Same\n\ntwo\n\n# B\n\n## Same\n\nthree\n";
        let docx = docx(
            &[
                p(Some("Heading1"), "A"),
                p(None, "one"),
                p(Some("Heading2"), " Same "),
                p(None, "two"),
                p(Some("Heading1"), "B"),
                p(Some("Heading2"), "Same"),
                p(None, "three"),
            ]
            .concat(),
        );
        for (name, file) in [("s.md", md.as_bytes()), ("s.docx", &docx)] {
            let (_dir, path) = fixture(file, name);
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
    }

    #[test]
    fn a_citation_with_automatic_numbers_marks_the_text_and_finds_its_section() {
        let body = [
            p(Some("Heading1"), "Terms"),
            item(1, "one"),
            p(Some("Heading1"), "Fees"),
            item(1, "two"),
            item(1, "three"),
        ]
        .concat();
        let (_dir, path) = fixture(&numbered_docx(&body), "n.docx");
        let mut src = chunk_of(&path, "2. two\n3. three", Some("제2조 Fees"));
        assert_eq!(
            drawn(view(&path, &src).unwrap()),
            [
                "제1조 h1 Terms",
                "-1. p one",
                "제2조 h1 Fees",
                "-2. p [two]",
                "-3. p [three]"
            ]
        );
        src.sha256 = None;
        let SourceView::Text { scroll_to, .. } = view(&path, &src).unwrap() else {
            unreachable!("a text file")
        };
        assert_eq!(scroll_to, Some(2));
        // The path that the index stores is the one that the viewer looks for.
        let (doc, layout) = ParserRegistry::new().parse_blocks(&path).unwrap();
        let stored = doc.units.iter().map(|u| match &u.locator {
            crate::ingest::parser::Locator::Section { heading_path } => heading_path,
            _ => unreachable!("a DOCX has sections"),
        });
        assert!(stored.eq(layout.headings.iter().map(|(_, path)| path)));
    }

    #[test]
    fn kinds_follow_the_extension() {
        assert_eq!(kind_of("PDF"), ViewKind::Pdf);
        assert_eq!(kind_of("jpeg"), ViewKind::Image);
        assert_eq!(kind_of("docx"), ViewKind::Text);
    }
}
