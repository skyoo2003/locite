// SPDX-License-Identifier: GPL-3.0-or-later
//! Turns a file into a `ParsedDocument`. Holds the registry and the TXT, Markdown, and DOCX
//! parsers. Synchronous on purpose, because callers run it in `spawn_blocking`.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Cursor, Read, Seek};
use std::mem::take;
use std::time::SystemTime;

use encoding_rs::{Encoding, UTF_16BE, UTF_16LE};
use pulldown_cmark::{Event as MdEvent, HeadingLevel, Options, Tag, TagEnd};
use quick_xml::events::{BytesStart, Event as XmlEvent};
use quick_xml::{Reader, XmlVersion};
use unicode_normalization::{is_nfc, UnicodeNormalization};
use unicode_segmentation::UnicodeSegmentation;
use zip::result::ZipError;
use zip::ZipArchive;

use super::blocks::{
    own_runs, Block, BlockBody, Layout, MdBlocks, OpenRun, RunAt, Style, StyledText,
};
use super::encoding::legacy_encoding;
use super::error::ParseError;
use super::numbering::{Counters, Marker, NoteNumbers, Numbering};
use super::omml::read_math;
use super::table::{header_rows, is_number, write_pairs, Piece};
use crate::security::paths::ScopedPath;

/// Largest file any parser reads.
pub const MAX_FILE_BYTES: u64 = 200 * 1024 * 1024;
const ZIP_MAGIC: &[u8] = b"PK\x03\x04";
/// An OLE compound file. Office wraps a password-protected DOCX in one.
const OLE_MAGIC: &[u8] = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocKind {
    Txt,
    Markdown,
    Docx { has_tables: bool },
    Pdf,
    Image,
}

// No Debug on types that hold document text, because it must not reach logs.
#[derive(Clone, PartialEq)]
pub struct ParsedDocument {
    pub kind: DocKind,
    pub units: Vec<TextUnit>,
    pub meta: DocMeta,
    /// One per PDF page, including pages that yield no unit; one for an image. Empty for other kinds.
    pub pages: Vec<PageInfo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageInfo {
    /// 1-based.
    pub number: u32,
    pub needs_ocr: bool,
    pub has_tables: bool,
}

#[derive(Clone, PartialEq)]
pub struct DocMeta {
    pub title: Option<String>,
    pub created: Option<SystemTime>,
    pub modified: Option<SystemTime>,
}

#[derive(Clone, PartialEq)]
pub struct TextUnit {
    pub locator: Locator,
    pub text: String,
    /// Empty for TXT/MD/DOCX. PDF: one per word. Image and OCR'd pages: one per line.
    pub spans: Vec<Span>,
}

/// `char_start..char_end` are Unicode scalar (`char`) indices into `TextUnit::text`, not byte offsets.
/// `bbox` is `[x0, y0, x1, y1]` normalized 0..1 of the page or image, origin at the top left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    pub char_start: u32,
    pub char_end: u32,
    pub bbox: [f32; 4],
}

#[derive(Clone, PartialEq)]
pub enum Locator {
    Page(u32),
    Section { heading_path: Vec<String> },
    Line(u32),
    Image,
}

/// One page's OCR result. No Debug, because it holds document text.
pub struct PageOcr {
    /// The page's text when OCR read more than its text layer; `None` keeps the text layer.
    pub unit: Option<TextUnit>,
    pub has_tables: bool,
}

/// A page drawn for OCR, with what the reader's text is weighed against. No Debug: it shows
/// a document.
pub struct PageImage {
    pub image: image::RgbaImage,
    /// Non-space characters in the page's own text layer; OCR text replaces it only when longer.
    pub layer_chars: u32,
    /// The page draws a ruled grid, so it has a table whatever OCR finds.
    pub grid: bool,
}

impl PageImage {
    /// Reads the page with `ocr`, keeping the text layer when OCR finds no more.
    pub fn read(
        &self,
        ocr: &dyn super::ocr::OcrEngine,
        locator: Locator,
    ) -> Result<PageOcr, ParseError> {
        let a = ocr.read_page(&self.image)?;
        let better = non_ws(&a.text) > self.layer_chars as usize;
        Ok(PageOcr {
            has_tables: self.grid || (better && a.has_table),
            unit: better.then_some(TextUnit {
                locator,
                text: a.text,
                spans: a.spans,
            }),
        })
    }
}

/// The unit in NFC. macOS tools often write Hangul as separate jamo (NFD), which no dictionary,
/// phrase filter, or typed query matches. A span that starts or ends inside a character that
/// composes covers the whole composed one.
fn composed(unit: TextUnit) -> TextUnit {
    compose(unit).0
}

/// [`composed`], and for each old char index, where a span that starts there and one that ends
/// there now point. No indices when the text was in NFC already.
fn compose(mut unit: TextUnit) -> (TextUnit, Vec<(u32, u32)>) {
    if let Locator::Section { heading_path } = &mut unit.locator {
        for h in heading_path {
            *h = h.nfc().collect();
        }
    }
    if is_nfc(&unit.text) {
        return (unit, Vec::new());
    }
    let mut text = String::with_capacity(unit.text.len());
    let mut at = Vec::new();
    let mut len = 0u32;
    for cluster in unit.text.graphemes(true) {
        let start = len;
        for c in cluster.nfc() {
            text.push(c);
            len += 1;
        }
        at.push((start, start));
        at.extend(cluster.chars().skip(1).map(|_| (start, len)));
    }
    at.push((len, len));
    let get = |i: u32| at.get(i as usize).copied().unwrap_or((len, len));
    for s in &mut unit.spans {
        (s.char_start, s.char_end) = (get(s.char_start).0, get(s.char_end).1);
    }
    unit.text = text;
    (unit, at)
}

pub(crate) fn non_ws(s: &str) -> usize {
    s.chars().filter(|c| !c.is_whitespace()).count()
}

pub trait Parser: Send + Sync {
    /// `ext` is lower-cased, without the dot.
    fn supports(&self, ext: &str) -> bool;
    /// Everything but OCR: pages that need it come back with `PageInfo::needs_ocr`.
    fn parse(&self, path: &ScopedPath) -> Result<ParsedDocument, ParseError>;
    /// `parse`, with the blocks the viewer draws the file with.
    fn parse_blocks(&self, path: &ScopedPath) -> Result<(ParsedDocument, Layout), ParseError> {
        let doc = self.parse(path)?;
        let paragraph = |(unit, u): (usize, &TextUnit)| {
            Block::plain(BlockBody::Paragraph {
                runs: vec![RunAt {
                    unit,
                    start: 0,
                    end: u.text.chars().count(),
                    style: Style::default(),
                }],
            })
        };
        let blocks = doc.units.iter().enumerate().map(paragraph).collect();
        let headings = Vec::new();
        Ok((doc, Layout { blocks, headings }))
    }
    /// OCR of one page that `parse` marked `needs_ocr`, 1-based.
    fn ocr_page(&self, _path: &ScopedPath, _page: u32) -> Result<PageOcr, ParseError> {
        Err(ParseError::UnsupportedType)
    }
}

/// A parser and the magic prefix its files must start with, if any.
type Entry = (Option<&'static [u8]>, Box<dyn Parser>);

/// Lowercase extensions that [`ParserRegistry::full`] indexes, for counting a folder before any
/// registry exists (the first-run estimate). A test keeps the two in step.
pub const INDEXED_EXTENSIONS: &[&str] =
    &["txt", "md", "markdown", "docx", "png", "jpg", "jpeg", "pdf"];

pub struct ParserRegistry {
    parsers: Vec<Entry>,
}

impl Default for ParserRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl ParserRegistry {
    pub fn new() -> Self {
        Self {
            parsers: vec![
                (None, Box::new(TxtParser)),
                (None, Box::new(MarkdownParser)),
                (Some(ZIP_MAGIC), Box::new(DocxParser::default())),
            ],
        }
    }

    /// Every parser the app ships: text, Markdown, and DOCX in this process; PNG, JPEG, and PDF
    /// (when the PDFium library is there) in parse helpers that `helper` starts (ADR-084).
    /// A `reader` (a vision model) reads pages here from bitmaps the helpers render; without
    /// one, the helpers read them with the system OCR.
    pub fn full(
        pdfium: &std::path::Path,
        helper: super::isolate::HelperCommand,
        reader: Option<std::sync::Arc<dyn super::ocr::OcrEngine>>,
    ) -> Self {
        use super::image::{JPEG_MAGIC, PNG_MAGIC};
        use super::isolate::{HelperPool, IsolatedParser, Kind, Limits};
        use super::pdf::PDF_MAGIC;
        let pool = HelperPool::new(helper, Limits::default());
        let isolated = |kind| IsolatedParser::new(kind, pool.clone(), reader.clone());
        let registry = Self::new()
            .with_parser(Some(PNG_MAGIC), isolated(Kind::Png))
            .with_parser(Some(JPEG_MAGIC), isolated(Kind::Jpeg));
        if pdfium.is_file() {
            registry.with_parser(Some(PDF_MAGIC), isolated(Kind::Pdf))
        } else {
            tracing::warn!("PDF support is off");
            registry
        }
    }

    /// Adds a parser that needs outside resources (a PDF library, an OCR engine).
    pub fn with_parser(
        mut self,
        magic: Option<&'static [u8]>,
        parser: impl Parser + 'static,
    ) -> Self {
        self.parsers.push((magic, Box::new(parser)));
        self
    }

    /// `ext` is lower-cased, without the dot.
    pub fn supports(&self, ext: &str) -> bool {
        self.parsers.iter().any(|(_, p)| p.supports(ext))
    }

    /// The text is in NFC, whatever form the file uses.
    pub fn parse(&self, path: &ScopedPath) -> Result<ParsedDocument, ParseError> {
        let mut doc = self.parser_for(path)?.parse(path)?;
        doc.units = doc.units.into_iter().map(composed).collect();
        Ok(doc)
    }

    pub fn parse_blocks(&self, path: &ScopedPath) -> Result<(ParsedDocument, Layout), ParseError> {
        let (mut doc, mut layout) = self.parser_for(path)?.parse_blocks(path)?;
        let (units, moved): (Vec<_>, Vec<_>) = doc.units.into_iter().map(compose).unzip();
        doc.units = units;
        // Both ends go where a span would start. A syllable with a style boundary inside it then
        // belongs to the later run alone.
        let now =
            |unit: usize, i: usize| moved[unit].get(i).map_or(i, |&(start, _)| start as usize);
        let run = |r: RunAt| {
            let (start, end) = (now(r.unit, r.start), now(r.unit, r.end));
            (start < end).then_some(RunAt { start, end, ..r })
        };
        layout.blocks = layout.blocks.into_iter().map(|b| b.map_runs(run)).collect();
        for h in layout.headings.iter_mut().flat_map(|(_, path)| path) {
            *h = h.nfc().collect();
        }
        Ok((doc, layout))
    }

    pub fn ocr_page(&self, path: &ScopedPath, page: u32) -> Result<PageOcr, ParseError> {
        let mut ocr = self.parser_for(path)?.ocr_page(path, page)?;
        ocr.unit = ocr.unit.map(composed);
        Ok(ocr)
    }

    /// The parser for the path's extension, once the file starts with its magic.
    fn parser_for(&self, path: &ScopedPath) -> Result<&dyn Parser, ParseError> {
        let ext = path
            .as_path()
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .ok_or(ParseError::UnsupportedType)?;
        let (magic, parser) = self
            .parsers
            .iter()
            .find(|(_, p)| p.supports(&ext))
            .ok_or(ParseError::UnsupportedType)?;
        if let Some(magic) = magic {
            let mut head = Vec::new();
            let file = File::open(path.as_path()).map_err(ParseError::Io)?;
            file.take(magic.len().max(OLE_MAGIC.len()) as u64)
                .read_to_end(&mut head)
                .map_err(ParseError::Io)?;
            if !head.starts_with(magic) {
                if *magic != ZIP_MAGIC || head != OLE_MAGIC {
                    return Err(ParseError::MagicMismatch);
                }
                return Err(if is_old_word(&read_capped(path)?.0) {
                    ParseError::OldFormat
                } else {
                    ParseError::Encrypted
                });
            }
        }
        Ok(parser.as_ref())
    }
}

/// Whether an OLE file has the `WordDocument` stream of a Word 97-2004 file. Its directory entries
/// are 128 bytes each, at multiples of 128 (MS-CFB 2.2 and 2.6), so no sector chain is followed.
fn is_old_word(ole: &[u8]) -> bool {
    let name: Vec<u8> = "WordDocument\0"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let name_len = (name.len() as u16).to_le_bytes();
    ole.as_chunks::<128>()
        .0
        .iter()
        .any(|entry| entry.starts_with(&name) && entry[64..66] == name_len)
}

/// Reads the whole file, at most `MAX_FILE_BYTES`, plus its fs dates.
pub(super) fn read_capped(path: &ScopedPath) -> Result<(Vec<u8>, DocMeta), ParseError> {
    let file = File::open(path.as_path()).map_err(ParseError::Io)?;
    let md = file.metadata().map_err(ParseError::Io)?;
    if md.len() > MAX_FILE_BYTES {
        return Err(ParseError::TooLarge);
    }
    let mut bytes = Vec::new();
    // The take also catches a file that grew after the stat.
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(ParseError::Io)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(ParseError::TooLarge);
    }
    let meta = DocMeta {
        title: None,
        created: md.created().ok(),
        modified: md.modified().ok(),
    };
    Ok((bytes, meta))
}

/// BOM, then UTF-16 by NUL bytes, then UTF-8, then UTF-8 with a few broken bytes, then the older
/// encoding that fits best. `\r\n` becomes `\n`.
fn decode_text(bytes: &[u8]) -> String {
    let text = if let Some((enc, bom_len)) = Encoding::for_bom(bytes) {
        enc.decode_without_bom_handling(&bytes[bom_len..]).0
    } else if let Some(enc) = utf16_by_nuls(bytes) {
        // Before the UTF-8 check: ASCII-only UTF-16 is also valid UTF-8 full of NULs.
        enc.decode_without_bom_handling(bytes).0
    } else if let Ok(s) = std::str::from_utf8(bytes) {
        s.into()
    } else if is_broken_utf8(bytes) {
        String::from_utf8_lossy(bytes)
    } else {
        legacy_encoding(bytes).decode_without_bom_handling(bytes).0
    };
    text.trim_start_matches('\u{feff}').replace("\r\n", "\n")
}

/// Legacy text forms valid UTF-8 sequences by accident, but none measured had more than five valid
/// continuation bytes for each broken part (ADR-121).
fn is_broken_utf8(bytes: &[u8]) -> bool {
    let (mut valid, mut broken) = (0, 0);
    for chunk in bytes.utf8_chunks() {
        valid += chunk.valid().len() - chunk.valid().chars().count();
        broken += usize::from(!chunk.invalid().is_empty());
    }
    valid >= 8 * broken
}

// shortcut: only text that is mostly ASCII is detected as BOM-less UTF-16; Hangul-only UTF-16 without a BOM falls through to CP949/1252.
fn utf16_by_nuls(bytes: &[u8]) -> Option<&'static Encoding> {
    let pairs = bytes.len() / 2;
    if pairs == 0 {
        return None;
    }
    let even = bytes
        .iter()
        .step_by(2)
        .take(pairs)
        .filter(|b| **b == 0)
        .count();
    let odd = bytes.iter().skip(1).step_by(2).filter(|b| **b == 0).count();
    if even * 2 > pairs {
        Some(UTF_16BE)
    } else if odd * 2 > pairs {
        Some(UTF_16LE)
    } else {
        None
    }
}

pub struct TxtParser;

impl Parser for TxtParser {
    fn supports(&self, ext: &str) -> bool {
        ext == "txt"
    }

    fn parse(&self, path: &ScopedPath) -> Result<ParsedDocument, ParseError> {
        let (bytes, meta) = read_capped(path)?;
        Ok(ParsedDocument {
            kind: DocKind::Txt,
            units: txt_units(&decode_text(&bytes)),
            meta,
            pages: Vec::new(),
        })
    }
}

/// One unit per blank-line-separated paragraph, located by its first line (1-based).
fn txt_units(text: &str) -> Vec<TextUnit> {
    let mut units = Vec::new();
    let mut lines: Vec<&str> = Vec::new();
    let mut start = 0;
    let mut flush = |start: usize, lines: &mut Vec<&str>| {
        let joined = lines.join("\n");
        let body = joined.trim_end();
        if !body.is_empty() {
            units.push(TextUnit {
                locator: Locator::Line(u32::try_from(start).unwrap_or(u32::MAX)),
                text: body.to_owned(),
                spans: Vec::new(),
            });
        }
        lines.clear();
    };
    for (i, line) in text.split('\n').enumerate() {
        if line.trim().is_empty() {
            flush(start, &mut lines);
        } else {
            if lines.is_empty() {
                start = i + 1;
            }
            lines.push(line);
        }
    }
    flush(start, &mut lines);
    units
}

/// Splits text into units at headings, shared by Markdown and DOCX.
#[derive(Default)]
struct Sections {
    stack: Vec<(u8, String)>,
    body: String,
    units: Vec<TextUnit>,
    /// The blocks of `body`, which is not a unit yet.
    open: Vec<Block<OpenRun>>,
    layout: Layout,
}

impl Sections {
    fn path(&self) -> Vec<String> {
        self.stack.iter().map(|(_, t)| t.clone()).collect()
    }

    fn flush(&mut self) {
        let text = self.body.trim();
        let lead = self.body.len() - self.body.trim_start().len();
        // Runs are in text order, so one walk counts every char once.
        let (mut byte, mut chars) = (0, 0);
        let mut char_at = |body_byte: usize| {
            let to = body_byte.saturating_sub(lead).min(text.len());
            chars += text[byte..to].chars().count();
            byte = to;
            chars
        };
        let unit = self.units.len();
        for block in self.open.drain(..) {
            self.layout.blocks.push(block.map_runs(|(at, style)| {
                let (start, end) = (char_at(at.start), char_at(at.end));
                (start < end).then_some(RunAt {
                    unit,
                    start,
                    end,
                    style,
                })
            }));
        }
        if !text.is_empty() {
            self.units.push(TextUnit {
                locator: Locator::Section {
                    heading_path: self.path(),
                },
                text: text.to_owned(),
                spans: Vec::new(),
            });
        }
        self.body.clear();
    }

    /// Starts a section, unless the heading is empty. Its block, if any, comes next in `layout`.
    fn heading(&mut self, level: u8, text: &str) -> bool {
        let text = text.trim();
        if text.is_empty() {
            return false;
        }
        self.flush();
        while self.stack.last().is_some_and(|(l, _)| *l >= level) {
            self.stack.pop();
        }
        self.stack.push((level, text.to_owned()));
        self.layout
            .headings
            .push((self.layout.blocks.len(), self.path()));
        true
    }

    fn docx(&mut self, block: DocxBlock) {
        match block {
            DocxBlock::Heading {
                level,
                marker,
                text,
            } => {
                let text = text.trimmed();
                let number = indexed_number(&marker, &text);
                if self.heading(level, &(number + text.text())) {
                    let runs = own_runs(text.text(), text.runs_at(0));
                    let mut heading = Block::plain(BlockBody::Heading { level, runs });
                    heading.marker = marker.map(|m| m.text);
                    self.layout.blocks.push(heading);
                }
            }
            DocxBlock::Paragraph {
                indent,
                marker,
                text,
            } => {
                // No run covers the number, as the viewer shows it as the marker.
                self.body.push_str(&indexed_number(&marker, &text));
                // Word also numbers an empty paragraph.
                if !text.text().trim().is_empty() || marker.is_some() {
                    let runs = text.runs_at(self.body.len());
                    let mut block = Block::plain(BlockBody::Paragraph { runs });
                    block.indent = indent;
                    block.marker = marker.map(|m| m.text);
                    self.open.push(block);
                }
                self.body.push_str(text.text());
                self.body.push('\n');
            }
            DocxBlock::Table(table) => {
                if let Some(body) = table.write(&mut self.body) {
                    self.open.push(Block::plain(body));
                }
            }
        }
    }

    fn finish(mut self) -> (Vec<TextUnit>, Layout) {
        self.flush();
        (self.units, self.layout)
    }
}

pub struct MarkdownParser;

impl Parser for MarkdownParser {
    fn supports(&self, ext: &str) -> bool {
        matches!(ext, "md" | "markdown")
    }

    fn parse(&self, path: &ScopedPath) -> Result<ParsedDocument, ParseError> {
        Ok(self.parse_blocks(path)?.0)
    }

    fn parse_blocks(&self, path: &ScopedPath) -> Result<(ParsedDocument, Layout), ParseError> {
        let (bytes, mut meta) = read_capped(path)?;
        let (units, layout, title) = md_units(&decode_text(&bytes));
        meta.title = title;
        let doc = ParsedDocument {
            kind: DocKind::Markdown,
            units,
            meta,
            pages: Vec::new(),
        };
        Ok((doc, layout))
    }
}

/// Units per heading section, their blocks, and the first H1 as the title.
fn md_units(text: &str) -> (Vec<TextUnit>, Layout, Option<String>) {
    let mut s = Sections::default();
    let mut blocks = MdBlocks::default();
    let mut title = None;
    let mut heading: Option<(u8, String)> = None;
    for event in pulldown_cmark::Parser::new_ext(text, Options::ENABLE_TABLES) {
        // A tight list item's text has no end event, so the block after it starts the new line.
        if matches!(
            event,
            MdEvent::Rule
                | MdEvent::Start(
                    Tag::List(_)
                        | Tag::BlockQuote(_)
                        | Tag::CodeBlock(_)
                        | Tag::HtmlBlock
                        | Tag::Table(_)
                        | Tag::Heading { .. }
                )
        ) && !s.body.is_empty()
            && !s.body.ends_with('\n')
        {
            s.body.push('\n');
        }
        let out = match &mut heading {
            Some((_, h)) => h,
            None => &mut s.body,
        };
        blocks.event(&event, out.len(), &mut s.open);
        match event {
            MdEvent::Start(Tag::Heading { level, .. }) => {
                heading = Some((level as u8, String::new()));
            }
            MdEvent::End(TagEnd::Heading(level)) => {
                if let Some((_, h)) = heading.take() {
                    if level == HeadingLevel::H1 && title.is_none() && !h.trim().is_empty() {
                        title = Some(h.trim().to_owned());
                    }
                    let (level, runs) = (level as u8, blocks.heading_runs(&h));
                    if s.heading(level, &h) {
                        let heading = blocks.block(BlockBody::Heading { level, runs });
                        s.layout.blocks.push(heading);
                    }
                }
            }
            MdEvent::Text(t) | MdEvent::Code(t) => out.push_str(&t),
            MdEvent::SoftBreak => out.push(' '),
            MdEvent::HardBreak
            | MdEvent::End(TagEnd::Paragraph | TagEnd::Item | TagEnd::CodeBlock) => out.push('\n'),
            MdEvent::End(TagEnd::TableCell) => out.push('\t'),
            MdEvent::End(TagEnd::TableHead | TagEnd::TableRow) => {
                if out.ends_with('\t') {
                    out.pop();
                }
                out.push('\n');
            }
            _ => {}
        }
    }
    let (units, layout) = s.finish();
    (units, layout, title)
}

pub struct DocxParser {
    /// Total decompressed bytes read from all parts; declared sizes are never trusted.
    pub max_unzipped_bytes: u64,
    /// The same for `word/document.xml` and its notes, which are held in memory whole.
    pub max_document_bytes: u64,
}

impl Default for DocxParser {
    fn default() -> Self {
        Self {
            max_unzipped_bytes: 512 * 1024 * 1024,
            // Twice the largest one found, 61 MB for over 5,000 pages (ADR-132).
            max_document_bytes: 128 * 1024 * 1024,
        }
    }
}

impl Parser for DocxParser {
    fn supports(&self, ext: &str) -> bool {
        ext == "docx"
    }

    fn parse(&self, path: &ScopedPath) -> Result<ParsedDocument, ParseError> {
        Ok(self.parse_blocks(path)?.0)
    }

    fn parse_blocks(&self, path: &ScopedPath) -> Result<(ParsedDocument, Layout), ParseError> {
        // shortcut: DOCX docProps/core.xml dates are ignored; created/modified come from the file system.
        let (bytes, mut meta) = read_capped(path)?;
        let mut zip = ZipArchive::new(Cursor::new(bytes))?;
        let mut budget = self.max_unzipped_bytes;
        let doc = read_entry(
            &mut zip,
            "word/document.xml",
            self.max_document_bytes,
            &mut budget,
        )?
        .ok_or(ParseError::Corrupt("missing word/document.xml"))?;
        let styles =
            read_entry(&mut zip, "word/styles.xml", u64::MAX, &mut budget)?.unwrap_or_default();
        let headings = heading_styles(&styles)?;
        if let Some(core) = read_entry(&mut zip, "docProps/core.xml", u64::MAX, &mut budget)? {
            meta.title = core_title(&core)?;
        }
        // A file whose lists cannot be read is still indexed, without their numbers.
        let lists = read_entry(
            &mut zip,
            "word/numbering.xml",
            MAX_NUMBERING_BYTES,
            &mut budget,
        );
        let numbering = lists
            .and_then(|xml| Numbering::parse(&xml.unwrap_or_default(), &styles))
            .unwrap_or_default();
        // The notes share the limit of the text they belong to, as all of it is held at once.
        let mut left = self.max_document_bytes - doc.len() as u64;
        let mut notes = Vec::new();
        for kind in ["footnote", "endnote"] {
            let part = format!("word/{kind}s.xml");
            let xml = read_entry(&mut zip, &part, left, &mut budget)?.unwrap_or_default();
            left -= xml.len() as u64;
            notes.push((kind, xml));
        }
        // As with the lists, only the numbers depend on this part.
        let settings = read_entry(
            &mut zip,
            "word/settings.xml",
            MAX_NUMBERING_BYTES,
            &mut budget,
        )
        .ok()
        .flatten()
        .unwrap_or_default();
        let (units, layout, has_tables) =
            docx_units(&doc, &headings, &numbering, &notes, &settings)?;
        let doc = ParsedDocument {
            kind: DocKind::Docx { has_tables },
            units,
            meta,
            pages: Vec::new(),
        };
        Ok((doc, layout))
    }
}

/// The limit of `word/numbering.xml`, whose lists take more memory than their XML, and of
/// `word/settings.xml`.
const MAX_NUMBERING_BYTES: u64 = 16 * 1024 * 1024;

/// Reads one part of at most `max` bytes against the remaining decompressed budget. `None` if the
/// part is absent.
fn read_entry<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    name: &str,
    max: u64,
    budget: &mut u64,
) -> Result<Option<String>, ParseError> {
    let entry = match zip.by_name(name) {
        Ok(e) => e,
        Err(ZipError::FileNotFound) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let max = max.min(*budget);
    let mut buf = Vec::new();
    entry
        .take(max.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(ParseError::Io)?;
    let len = buf.len() as u64;
    if len > max {
        return Err(ParseError::DecompressedTooLarge);
    }
    *budget -= len;
    // shortcut: XML parts must be UTF-8 (what Word writes); UTF-16 parts are rejected as Corrupt.
    let mut xml =
        String::from_utf8(buf).map_err(|_| ParseError::Corrupt("XML part is not UTF-8"))?;
    let bom = xml.len() - xml.trim_start_matches('\u{feff}').len();
    xml.drain(..bom);
    Ok(Some(xml))
}

pub(super) fn attr(e: &BytesStart, local: &str) -> Result<Option<String>, ParseError> {
    for a in e.attributes() {
        let a = a.map_err(|_| ParseError::Corrupt("malformed XML attribute"))?;
        if a.key.local_name().as_ref() == local {
            return Ok(Some(
                a.normalized_value(XmlVersion::Implicit1_0)?.into_owned(),
            ));
        }
    }
    Ok(None)
}

/// Maps "heading 1", "Heading1", or "HEADING 2" to its level.
fn heading_level(name: &str) -> Option<u8> {
    let n: u8 = name
        .trim()
        .to_ascii_lowercase()
        .strip_prefix("heading")?
        .trim()
        .parse()
        .ok()?;
    (1..=9).contains(&n).then_some(n)
}

/// Maps each styleId to its heading level, from each `w:style` whose `w:name` is "heading N".
fn heading_styles(xml: &str) -> Result<Vec<(String, u8)>, ParseError> {
    let mut out = Vec::new();
    let mut id: Option<String> = None;
    let mut r = Reader::from_str(xml);
    loop {
        match r.read_event()? {
            XmlEvent::Eof => break,
            XmlEvent::Start(e) | XmlEvent::Empty(e) => match e.local_name().as_ref() {
                "style" => id = attr(&e, "styleId")?,
                "name" => {
                    let level = attr(&e, "val")?.as_deref().and_then(heading_level);
                    if let (Some(id), Some(level)) = (&id, level) {
                        out.push((id.clone(), level));
                    }
                }
                _ => {}
            },
            XmlEvent::End(e) if e.local_name().as_ref() == "style" => id = None,
            _ => {}
        }
    }
    Ok(out)
}

/// `dc:title`, if present and non-empty.
fn core_title(xml: &str) -> Result<Option<String>, ParseError> {
    let mut r = Reader::from_str(xml);
    let mut title: Option<String> = None;
    loop {
        match r.read_event()? {
            XmlEvent::Eof => break,
            XmlEvent::Start(e) if e.local_name().as_ref() == "title" => title = Some(String::new()),
            XmlEvent::Text(t) => {
                if let Some(s) = &mut title {
                    s.push_str(&t.xml10_content());
                }
            }
            XmlEvent::GeneralRef(g) => {
                if let Some(s) = &mut title {
                    push_ref(s, &g)?;
                }
            }
            XmlEvent::End(e) if e.local_name().as_ref() == "title" => break,
            _ => {}
        }
    }
    Ok(title.map(|t| t.trim().to_owned()).filter(|t| !t.is_empty()))
}

pub(super) fn push_ref(
    out: &mut String,
    g: &quick_xml::events::BytesRef,
) -> Result<(), ParseError> {
    if let Some(c) = g.resolve_char_ref()? {
        out.push(c);
        return Ok(());
    }
    let name = g.xml10_content();
    let s = quick_xml::escape::resolve_predefined_entity(&name)
        .ok_or(ParseError::Corrupt("unknown XML entity"))?;
    out.push_str(s);
    Ok(())
}

/// The elements that say whose property a property is.
#[derive(Clone, Copy)]
enum Tagged {
    P,
    PPr,
    NumPr,
    R,
    RPr,
    Tr,
    TrPr,
    Tc,
    TcPr,
    Other,
}

/// The properties the blocks show, each read only in its own place: the old ones of a tracked
/// change and those of a paragraph mark sit elsewhere.
#[derive(Default)]
struct DocxProps {
    /// The open elements.
    path: Vec<Tagged>,
    /// The style of each open run.
    styles: Vec<Style>,
    /// The `w:numPr` of the paragraph. A `num_id` of 0 is for no list.
    num_id: Option<u32>,
    list_level: Option<u8>,
    /// The paragraph's mark was deleted by a tracked change, so it runs on into the next one.
    mark_deleted: bool,
    /// `w:caps` of the paragraph's mark.
    mark_caps: Option<bool>,
    /// The paragraph is counted, but shows no number: its mark is hidden, or it is a page break.
    unnumbered: bool,
    page_break: bool,
    /// The paragraph is nothing but the end of a section.
    only_section: bool,
    /// The paragraph ends a section.
    section_end: bool,
    header_row: bool,
    /// Columns the row leaves empty before its first cell.
    grid_before: usize,
    grid_span: usize,
    merge: Merge,
    /// The row was deleted by a tracked change.
    row_deleted: bool,
}

impl DocxProps {
    /// `para_depth` and `tbl_depth` are those around `e`.
    fn read(&mut self, e: &BytesStart, para_depth: u32, tbl_depth: u32) {
        use Tagged::*;
        // A malformed attribute counts as absent, so it cannot stop the file from being indexed.
        let val = || attr(e, "val").ok().flatten();
        let on = || !matches!(val().as_deref(), Some("0" | "false" | "off"));
        let number = || val().and_then(|v| v.parse::<u32>().ok());
        match (self.path.as_slice(), e.local_name().as_ref()) {
            ([.., R, RPr], "b") => {
                if let Some(style) = self.styles.last_mut() {
                    style.bold = on();
                }
            }
            ([.., R, RPr], "i") => {
                if let Some(style) = self.styles.last_mut() {
                    style.italic = on();
                }
            }
            ([.., P, PPr, NumPr], "numId") if para_depth == 1 => {
                self.num_id = number();
            }
            // Word has nine list levels.
            ([.., P, PPr, NumPr], "ilvl") if para_depth == 1 => {
                self.list_level = number().map(|n| n.min(8) as u8);
            }
            ([.., P, PPr, RPr], "del" | "moveFrom") if para_depth == 1 => self.mark_deleted = true,
            ([.., P, PPr, RPr], "vanish") if para_depth == 1 => self.unnumbered = on(),
            ([.., P, PPr, RPr], "caps") if para_depth == 1 => self.mark_caps = Some(on()),
            ([.., P, PPr], "sectPr") if para_depth == 1 => self.section_end = true,
            // Not hidden: a style separator, which puts the next paragraph on the same line.
            ([.., P, PPr, RPr], "specVanish") if para_depth == 1 => self.unnumbered = false,
            ([.., Tr, TrPr], "tblHeader") if tbl_depth == 1 => self.header_row = on(),
            // Word allows 63 columns.
            ([.., Tr, TrPr], "gridBefore") if tbl_depth == 1 => {
                self.grid_before = number().map_or(0, |n| n.min(63) as usize);
            }
            ([.., Tc, TcPr], "gridSpan") if tbl_depth == 1 => {
                self.grid_span = number().map_or(1, |n| n.min(63) as usize);
            }
            ([.., Tc, TcPr], "vMerge") if tbl_depth == 1 => {
                self.merge = match val().as_deref() {
                    Some("restart") => Merge::Restart,
                    _ => Merge::Continue,
                };
            }
            ([.., Tr, TrPr], "del") if tbl_depth == 1 => self.row_deleted = true,
            _ => {}
        }
    }

    fn open(&mut self, e: &BytesStart) {
        self.path.push(match e.local_name().as_ref() {
            "p" => Tagged::P,
            "pPr" => Tagged::PPr,
            "numPr" => Tagged::NumPr,
            "r" => Tagged::R,
            "rPr" => Tagged::RPr,
            "tr" => Tagged::Tr,
            "trPr" => Tagged::TrPr,
            "tc" => Tagged::Tc,
            "tcPr" => Tagged::TcPr,
            _ => Tagged::Other,
        });
    }

    fn style(&self) -> Style {
        self.styles.last().copied().unwrap_or_default()
    }
}

/// Whether a cell is merged with the ones above or below it (`w:vMerge`).
#[derive(Clone, Copy, Default, PartialEq)]
enum Merge {
    #[default]
    None,
    Restart,
    Continue,
}

struct DocxCell {
    text: StyledText,
    /// The first grid column it covers, and how many.
    col: usize,
    span: usize,
    merge: Merge,
}

struct DocxRow {
    cells: Vec<DocxCell>,
    /// Marked to repeat on every page (`w:tblHeader`).
    header: bool,
}

impl DocxRow {
    /// The texts of its cells that are not empty.
    fn texts(&self) -> impl Iterator<Item = &str> {
        let texts = self.cells.iter().map(|c| c.text.text());
        texts.filter(|t| !t.is_empty())
    }
}

/// How the rows below a table's header are written.
enum RowForm {
    /// `column name: value; column name: value`.
    Named(Vec<String>),
    /// Every other column, from the first, has the labels: `label: value; label: value`.
    Labeled,
    /// No names are known: values between tabs.
    Plain,
}

/// A table, read whole because its header can depend on a later row (ADR-132).
#[derive(Default)]
struct DocxTable {
    rows: Vec<DocxRow>,
}

/// Table cells one file may have, counting each column that a merged one covers. A cell takes
/// more memory than the few bytes of XML that make one.
const MAX_TABLE_CELLS: usize = 2_000_000;
/// A column name or merged value with more characters is not repeated, which limits how much
/// longer than its XML a table's text can get.
const MAX_REPEATED_CHARS: usize = 100;

fn repeatable(text: &str) -> bool {
    text.chars().nth(MAX_REPEATED_CHARS).is_none()
}

impl DocxTable {
    /// How many rows are the header, and how the others are written.
    fn form(&self) -> (usize, RowForm) {
        let ends = self.rows.iter().filter_map(|r| r.cells.last());
        let width = ends.map(|c| c.col + c.span).max().unwrap_or(0);
        let marked = self.rows.iter().take_while(|r| r.header).count();
        if marked == 0 && width == 2 {
            return (0, RowForm::Labeled);
        }
        let head = match marked {
            0 => match header_rows(self.rows.iter().map(DocxRow::texts)) {
                Some(row) if width >= 4 && width % 2 == 0 && self.may_be_pairs(row) => {
                    return match self.has_bold_labels(width) {
                        true => (0, RowForm::Labeled),
                        false => (0, RowForm::Plain),
                    };
                }
                row => row.unwrap_or(0),
            },
            n => n,
        };
        let mut names = vec![String::new(); width];
        for cell in self.rows[..head].iter().flat_map(|r| &r.cells) {
            for name in &mut names[cell.col..cell.col + cell.span] {
                for word in cell.text.text().split_whitespace() {
                    // Copies no more of a long text than shows that it is too long.
                    if !repeatable(name) {
                        break;
                    }
                    if !name.is_empty() {
                        name.push(' ');
                    }
                    name.extend(word.chars().take(MAX_REPEATED_CHARS + 1));
                }
            }
        }
        for name in names.iter_mut().filter(|n| !repeatable(n)) {
            name.clear();
        }
        match names.iter().all(String::is_empty) {
            true => (head, RowForm::Plain),
            false => (head, RowForm::Named(names)),
        }
    }

    /// Whether the first row of numbers, `row`, has none where a form of label and value pairs has
    /// its labels. An ordinary table can look the same, and a wrong name is worse than none, as
    /// every row repeats it (ADR-135).
    fn may_be_pairs(&self, row: usize) -> bool {
        let mut labels = self.rows[row].cells.iter().step_by(2);
        labels.all(|c| !is_number(c.text.text()))
    }

    /// Whether bold sets the label columns apart: every label is bold, and no value column is bold
    /// throughout. A cell that starts in a label column and covers more is a title.
    fn has_bold_labels(&self, width: usize) -> bool {
        // Per column, whether all its cells with text are bold. `None` without any.
        let mut bold: Vec<Option<bool>> = vec![None; width];
        for c in self.rows.iter().flat_map(|r| &r.cells) {
            let title = c.col % 2 == 0 && c.span > 1;
            if !title && !c.text.text().is_empty() {
                let all = bold[c.col].unwrap_or(true) && c.text.is_bold();
                bold[c.col] = Some(all);
            }
        }
        let labels = || bold.iter().step_by(2).flatten();
        let mut values = bold.iter().skip(1).step_by(2).flatten();
        labels().next().is_some() && labels().all(|&b| b) && !values.any(|&b| b)
    }

    /// Adds the rows to `body`. In the block, each cell has the runs of its own text only: a
    /// repeated name or merged value is in the index text and in no run. `None` for a table
    /// without text, such as one below `MAX_BOX_DEPTH`, whose text is in the paragraph around it.
    fn write(&self, body: &mut String) -> Option<BlockBody<OpenRun>> {
        self.rows.iter().flat_map(DocxRow::texts).next()?;
        let (head, form) = self.form();
        // The value of the merged cell that each column is in.
        let mut merged: Vec<&str> = Vec::new();
        let mut rows = Vec::with_capacity(self.rows.len());
        for (i, row) in self.rows.iter().enumerate() {
            if i == head {
                merged.clear();
            }
            let width = row.cells.last().map_or(0, |c| c.col + c.span);
            if merged.len() < width {
                merged.resize(width, "");
            }
            let mut drawn = vec![Vec::new(); width];
            // Each cell, and the value it repeats when it has no text of its own.
            let mut cells: Vec<(&DocxCell, &str)> = Vec::with_capacity(row.cells.len());
            for cell in &row.cells {
                let own = cell.text.text();
                let above = match cell.merge {
                    Merge::Continue => merged[cell.col],
                    Merge::Restart if repeatable(own) => own,
                    Merge::Restart | Merge::None => "",
                };
                merged[cell.col..cell.col + cell.span].fill(above);
                let repeats = own.is_empty() && i >= head;
                cells.push((cell, if repeats { above } else { "" }));
            }
            let mut value = |body: &mut String, (cell, above): (&DocxCell, &str)| {
                drawn[cell.col] = cell.text.runs_at(body.len());
                body.push_str(cell.text.text());
                body.push_str(above);
            };
            let blank =
                |(cell, above): &(&DocxCell, &str)| cell.text.text().is_empty() && above.is_empty();
            let separator = match &form {
                RowForm::Named(names) if i >= head => {
                    let named = cells.iter().filter(|c| !blank(c)).map(|&c| {
                        // A cell across columns has no one name.
                        let name = if c.0.span == 1 { &*names[c.0.col] } else { "" };
                        (name, c)
                    });
                    write_pairs(named, |piece| match piece {
                        Piece::Added(text) => body.push_str(text),
                        Piece::Value(c) => value(body, c),
                    });
                    None
                }
                RowForm::Labeled => {
                    cells.retain(|c| !blank(c));
                    Some("; ")
                }
                _ => Some("\t"),
            };
            if let Some(separator) = separator {
                let labeled = matches!(form, RowForm::Labeled);
                let mut last_col = None;
                for c in cells {
                    let col = c.0.col;
                    if let Some(last) = last_col {
                        let pair = labeled && col % 2 == 1 && last + 1 == col;
                        body.push_str(if pair { ": " } else { separator });
                    }
                    value(body, c);
                    last_col = Some(col);
                }
            }
            body.push('\n');
            rows.push(drawn);
        }
        let header = head > 0;
        Some(BlockBody::Table { header, rows })
    }
}

/// A paragraph or table of the body or of a text box, read whole.
enum DocxBlock {
    Heading {
        level: u8,
        marker: Option<Marker>,
        text: StyledText,
    },
    Paragraph {
        indent: u8,
        marker: Option<Marker>,
        text: StyledText,
    },
    Table(DocxTable),
}

/// The number of a paragraph as the index text and the section path have it before `text`. Empty for
/// a bullet, and for a paragraph without text.
fn indexed_number(marker: &Option<Marker>, text: &StyledText) -> String {
    match marker {
        Some(m) if m.counted && !text.text().trim().is_empty() => format!("{} ", m.text),
        _ => String::new(),
    }
}

/// Text boxes read inside one another. The text of a deeper one stays in the paragraph around it.
const MAX_BOX_DEPTH: usize = 4;

/// The footnotes or the endnotes that no reference has taken yet.
struct Notes {
    /// "footnote" or "endnote".
    kind: &'static str,
    /// The blocks of each by its id. One with no text has none.
    blocks: HashMap<String, Vec<DocxBlock>>,
    numbers: NoteNumbers,
}

/// Text of `word/document.xml` and of its notes as heading sections, their blocks, and whether it
/// has any table. `notes`: the kind and the part of the footnotes and of the endnotes.
fn docx_units(
    xml: &str,
    styles: &[(String, u8)],
    numbering: &Numbering,
    notes: &[(&'static str, String)],
    settings: &str,
) -> Result<(Vec<TextUnit>, Layout, bool), ParseError> {
    let mut s = Sections::default();
    // How Word counts the lists in notes was not compared, so they show no numbers.
    let no_lists = Numbering::default();
    let mut reader = DocxReader {
        r: Reader::from_str(""),
        styles: &[],
        numbering: &no_lists,
        counters: [no_lists.counters(), no_lists.counters()],
        notes: Vec::new(),
        has_tables: false,
        cells: 0,
        texts: 0,
    };
    let mut read = Vec::new();
    for (kind, part) in notes {
        reader.r = Reader::from_str(part);
        read.push(Notes {
            kind,
            blocks: reader.read_notes(kind)?,
            numbers: NoteNumbers::parse(kind, xml, settings).unwrap_or_default(),
        });
    }
    let mut reader = DocxReader {
        r: Reader::from_str(xml),
        styles,
        numbering,
        counters: [numbering.counters(), numbering.counters()],
        notes: read,
        ..reader
    };
    reader.read(0, &mut |block| s.docx(block))?;
    let (units, layout) = s.finish();
    Ok((units, layout, reader.has_tables))
}

/// Reads `word/document.xml` or a part with notes, with what is counted over the whole file.
struct DocxReader<'a> {
    r: Reader<&'a [u8]>,
    /// The heading level of each style that has one.
    styles: &'a [(String, u8)],
    numbering: &'a Numbering,
    /// The counts of the body, and of all text boxes. Word counts the two on their own.
    counters: [Counters<'a>; 2],
    /// Empty while the notes themselves are read.
    notes: Vec<Notes>,
    has_tables: bool,
    /// Table cells read so far.
    cells: usize,
    /// Pieces of text read so far.
    texts: usize,
}

impl DocxReader<'_> {
    fn level_of(&self, id: &str) -> Option<u8> {
        let style = self.styles.iter().find(|(s, _)| s == id);
        style.map(|(_, l)| *l).or_else(|| heading_level(id))
    }

    /// Counts the paragraph of `props` in its list. Returns its indent and its number, if known.
    fn count(
        &mut self,
        props: &DocxProps,
        style: Option<&str>,
        boxed: bool,
    ) -> (u8, Option<Marker>) {
        let place = self.numbering.place(style, props.num_id, props.list_level);
        let Some((list, level)) = place else {
            return (0, None);
        };
        let gone = props.mark_deleted || props.row_deleted || props.only_section;
        let counters = &mut self.counters[usize::from(boxed)];
        let number = (!gone).then(|| counters.next(list, level)).flatten();
        // The number has the capitals of its paragraph. The text is shown without them, so a
        // number that they would change is left out.
        let caps = props
            .mark_caps
            .unwrap_or_else(|| self.numbering.caps(style));
        let shown = |n: &Marker| !props.unnumbered && !(caps && n.text.to_uppercase() != n.text);
        (level + 1, number.filter(shown))
    }

    /// The blocks of each footnote or endnote by its id, without the lines that Word draws between
    /// the text and the notes.
    fn read_notes(&mut self, kind: &str) -> Result<HashMap<String, Vec<DocxBlock>>, ParseError> {
        let mut notes = HashMap::new();
        loop {
            match self.r.read_event()? {
                XmlEvent::Eof => return Ok(notes),
                XmlEvent::Start(e) if e.local_name().as_ref() == kind => {
                    if attr(&e, "type")?.is_some_and(|t| t != "normal") {
                        self.r.read_to_end(e.name())?;
                        continue;
                    }
                    let mut blocks = Vec::new();
                    // As in a text box, a heading in a note starts no section.
                    self.read(1, &mut |block| match block {
                        DocxBlock::Paragraph { text, .. } => {
                            let text = text.trimmed();
                            if !text.text().is_empty() {
                                blocks.push(DocxBlock::Paragraph {
                                    indent: 1,
                                    marker: None,
                                    text,
                                });
                            }
                        }
                        DocxBlock::Table(table) if table.rows.is_empty() => {}
                        block => blocks.push(block),
                    })?;
                    notes.insert(attr(&e, "id")?.unwrap_or_default(), blocks);
                }
                _ => {}
            }
        }
    }

    /// The blocks of the note that `e` refers to, if `e` is a reference, and the first one to that
    /// note. `boxed`: it is in a text box, where it is not known in which order Word counts it.
    fn take_note(
        &mut self,
        e: &BytesStart,
        deleted: bool,
        boxed: bool,
    ) -> Result<Vec<DocxBlock>, ParseError> {
        let name = e.local_name();
        let kind = name.as_ref().strip_suffix("Reference");
        let Some(notes) = self.notes.iter_mut().find(|n| Some(n.kind) == kind) else {
            return Ok(Vec::new());
        };
        let id = attr(e, "id")?.unwrap_or_default();
        let blocks = (!deleted).then(|| notes.blocks.remove(&id)).flatten();
        if boxed || blocks.is_none() {
            notes.numbers.stop();
        }
        let mut blocks = blocks.unwrap_or_default();
        // The author's own mark is text, and Word does not count it.
        let own_mark = attr(e, "customMarkFollows")?;
        if !matches!(own_mark.as_deref(), Some("1" | "true" | "on")) {
            let number = notes.numbers.next();
            if let Some(DocxBlock::Paragraph { marker, .. }) = blocks.first_mut() {
                *marker = number;
            }
        }
        Ok(blocks)
    }

    /// Word still counts the references in a tracked deletion, but not after it is accepted.
    fn skip_notes(&mut self, deleted: &[u8]) {
        let deleted = std::str::from_utf8(deleted).unwrap_or_default();
        for notes in &mut self.notes {
            if deleted.contains(&format!("{}Reference", notes.kind)) {
                notes.numbers.stop();
            }
        }
    }

    /// Hands over the blocks of the body, or of a text box inside `depth - 1` others, up to its
    /// end. The blocks of a text box or note come right after the paragraph that holds it or
    /// refers to it, in the order of the file, or after the table around that (ADR-136, ADR-141).
    fn read(&mut self, depth: usize, out: &mut dyn FnMut(DocxBlock)) -> Result<(), ParseError> {
        let mut props = DocxProps::default();
        let mut para = StyledText::default();
        let mut para_style: Option<String> = None;
        // The paragraph before runs on into this one, so Word shows this one's number before both.
        let mut runs_on = false;
        // Paragraphs nest in text boxes that are not read on their own: those in a table cell, and
        // those below `MAX_BOX_DEPTH`. The nested ones merge into the outer paragraph.
        let mut para_depth = 0u32;
        // What the text boxes and notes of the open paragraph or table hold.
        let mut held: Vec<DocxBlock> = Vec::new();
        let (mut in_run, mut in_t) = (false, false);
        let mut tbl_depth = 0u32;
        let mut table = DocxTable::default();
        let mut row: Vec<DocxCell> = Vec::new();
        let mut cell = StyledText::default();
        // How many pieces of text there were at each open mc:AlternateContent.
        let mut alternates: Vec<usize> = Vec::new();

        loop {
            match self.r.read_event()? {
                XmlEvent::Eof => break,
                XmlEvent::Start(e) if e.local_name().as_ref() == "oMath" => {
                    let text = read_math(&mut self.r)?;
                    self.texts += usize::from(!text.trim().is_empty());
                    para.push(&text, props.style());
                }
                XmlEvent::Start(e) => {
                    props.read(&e, para_depth, tbl_depth);
                    let skipped = match e.local_name().as_ref() {
                        // Tracked changes are read as accepted: w:ins and w:moveTo hold the new text.
                        "del" | "moveFrom" => true,
                        // The branches are forms of one object, so the first with text is enough.
                        "Choice" | "Fallback" => {
                            alternates.last().is_some_and(|before| self.texts > *before)
                        }
                        _ => false,
                    };
                    if skipped {
                        let before = *self.r.get_ref();
                        self.r.read_to_end(e.name())?;
                        if matches!(e.local_name().as_ref(), "del" | "moveFrom") {
                            let skipped = &before[..before.len() - self.r.get_ref().len()];
                            self.skip_notes(skipped);
                        }
                        continue;
                    }
                    // Its elements are not in `props.path`, as `read` reads the end tag too.
                    if e.local_name().as_ref() == "txbxContent"
                        && para_depth > 0
                        && tbl_depth == 0
                        && depth < MAX_BOX_DEPTH
                    {
                        self.read(depth + 1, &mut |block| held.push(block))?;
                        continue;
                    }
                    props.open(&e);
                    let boxed = depth > 0 || para_depth > 1;
                    held.extend(self.take_note(&e, props.row_deleted, boxed)?);
                    match e.local_name().as_ref() {
                        "p" => {
                            if para_depth == 0 {
                                para = StyledText::default();
                                para_style = None;
                                (props.num_id, props.list_level) = (None, None);
                                (props.mark_deleted, props.mark_caps) = (false, None);
                                (props.section_end, props.only_section) = (false, false);
                                (props.unnumbered, props.page_break) = (false, false);
                            }
                            para_depth += 1;
                        }
                        "pStyle" if para_depth == 1 => {
                            para_style = attr(&e, "val")?;
                        }
                        "r" => {
                            in_run = true;
                            props.styles.push(Style::default());
                        }
                        "t" => in_t = true,
                        "AlternateContent" => alternates.push(self.texts),
                        "tbl" => {
                            tbl_depth += 1;
                            self.has_tables = true;
                        }
                        _ => {}
                    }
                }
                XmlEvent::Empty(e) => {
                    props.read(&e, para_depth, tbl_depth);
                    let boxed = depth > 0 || para_depth > 1;
                    held.extend(self.take_note(&e, props.row_deleted, boxed)?);
                    match e.local_name().as_ref() {
                        "pStyle" if para_depth == 1 => {
                            para_style = attr(&e, "val")?;
                        }
                        // w:tab also defines tab stops in w:pPr; only a run's tab is text.
                        "tab" if in_run => para.push("\t", props.style()),
                        "br" | "cr" if in_run => {
                            let kind = attr(&e, "type")?;
                            props.page_break |= matches!(kind.as_deref(), Some("page" | "column"));
                            para.push("\n", props.style());
                        }
                        _ => {}
                    }
                }
                XmlEvent::Text(t) if in_t => {
                    let text = t.xml10_content();
                    self.texts += usize::from(!text.trim().is_empty());
                    para.push(&text, props.style());
                }
                XmlEvent::GeneralRef(g) if in_t => {
                    let mut text = String::new();
                    push_ref(&mut text, &g)?;
                    self.texts += 1;
                    para.push(&text, props.style());
                }
                XmlEvent::End(e) => {
                    // The end of the text box that this call reads.
                    if props.path.pop().is_none() {
                        break;
                    }
                    match e.local_name().as_ref() {
                        "t" => in_t = false,
                        "AlternateContent" => {
                            alternates.pop();
                        }
                        "r" => {
                            in_run = false;
                            props.styles.pop();
                        }
                        "p" => {
                            para_depth = para_depth.saturating_sub(1);
                            if para_depth > 0 {
                                para.push(" ", Style::default());
                                continue;
                            }
                            let empty = para.text().trim().is_empty();
                            // Word does not count a paragraph that is only a section break. One that
                            // is only a page break is counted, but shows no number.
                            props.only_section = props.section_end && empty && !props.page_break;
                            props.unnumbered |= empty && props.page_break;
                            let style = para_style.as_deref();
                            let (indent, number) = self.count(&props, style, depth > 0);
                            let marker = number.filter(|_| !runs_on);
                            runs_on = props.mark_deleted && (runs_on || !empty);
                            if tbl_depth > 0 {
                                let text = para.trimmed();
                                if !text.text().is_empty() {
                                    if !cell.text().is_empty() {
                                        cell.push(" ", Style::default());
                                    }
                                    cell.append(&text);
                                }
                            } else {
                                let text = take(&mut para);
                                // In a text box, a heading starts no section: the text after the
                                // box is not under it.
                                let level = para_style.as_deref().and_then(|id| self.level_of(id));
                                out(match level.filter(|_| depth == 0) {
                                    Some(level) => DocxBlock::Heading {
                                        level,
                                        marker,
                                        text,
                                    },
                                    None => DocxBlock::Paragraph {
                                        indent,
                                        marker,
                                        text,
                                    },
                                });
                                held.drain(..).for_each(&mut *out);
                            }
                        }
                        "tc" if tbl_depth == 1 => {
                            let (before, span) =
                                (take(&mut props.grid_before), take(&mut props.grid_span));
                            self.cells += before + span.max(1);
                            if self.cells > MAX_TABLE_CELLS {
                                return Err(ParseError::DecompressedTooLarge);
                            }
                            let col = row.last().map_or(before, |c| c.col + c.span);
                            row.push(DocxCell {
                                text: take(&mut cell).trimmed(),
                                col,
                                span: span.max(1),
                                merge: take(&mut props.merge),
                            });
                        }
                        // A nested table is flattened into the enclosing cell.
                        "tc" | "tr" if tbl_depth > 1 => cell.push(" ", Style::default()),
                        "tr" if tbl_depth == 1 => {
                            props.grid_before = 0;
                            let row = DocxRow {
                                cells: take(&mut row),
                                header: take(&mut props.header_row),
                            };
                            if !take(&mut props.row_deleted) {
                                table.rows.push(row);
                            }
                        }
                        "tbl" => {
                            tbl_depth = tbl_depth.saturating_sub(1);
                            if tbl_depth == 0 {
                                out(DocxBlock::Table(take(&mut table)));
                                // A paragraph around the table hands them over at its own end.
                                if para_depth == 0 {
                                    held.drain(..).for_each(&mut *out);
                                }
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        // The rows of a table that the file never closes.
        out(DocxBlock::Table(table));
        held.drain(..).for_each(out);
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use encoding_rs::{EUC_KR, WINDOWS_1252};
    use std::io::Write;
    use std::path::Path;

    pub(crate) fn fixture(bytes: &[u8], name: &str) -> (tempfile::TempDir, ScopedPath) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(name), bytes).unwrap();
        let p = ScopedPath::new(dir.path(), Path::new(name)).unwrap();
        (dir, p)
    }

    #[test]
    fn text_is_composed_and_spans_follow_it() {
        let span = |char_start, char_end| Span {
            char_start,
            char_end,
            bbox: [0.0; 4],
        };
        // "계약 é" as jamo and a combining accent: 2 + 3 + 1 + 2 chars, 4 once composed.
        let text: String = "계약 é".nfd().collect();
        assert_eq!(text.chars().count(), 8);
        let unit = composed(TextUnit {
            locator: Locator::Section {
                heading_path: vec!["제1장".nfd().collect()],
            },
            text,
            // Both words, the first syllable, a lone jamo in the second, and the end.
            spans: vec![span(0, 5), span(6, 8), span(0, 2), span(3, 4), span(8, 8)],
        });
        assert_eq!(unit.text, "계약 é");
        let spans: Vec<_> = unit
            .spans
            .iter()
            .map(|s| (s.char_start, s.char_end))
            .collect();
        assert_eq!(spans, [(0, 2), (3, 4), (0, 1), (1, 2), (4, 4)]);
        assert!(
            matches!(unit.locator, Locator::Section { heading_path } if heading_path == ["제1장"])
        );
    }

    #[test]
    fn indexed_extensions_are_the_full_registrys() {
        let pdfium =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("vendor/pdfium/lib/libpdfium.dylib");
        let full = ParserRegistry::full(
            &pdfium,
            crate::ingest::isolate::HelperCommand::app(&pdfium),
            None,
        );
        for ext in INDEXED_EXTENSIONS {
            assert!(full.supports(ext), "{ext} has no parser");
        }
        for ext in ["xlsx", "pptx", "rtf", "html", "gif", "heic", "doc"] {
            assert!(
                !full.supports(ext),
                "{ext} has a parser: add it to INDEXED_EXTENSIONS"
            );
        }
    }

    fn parse(bytes: &[u8], name: &str) -> Result<ParsedDocument, ParseError> {
        let (_d, p) = fixture(bytes, name);
        ParserRegistry::new().parse(&p)
    }

    fn line(n: u32, text: &str) -> (Locator, String) {
        (Locator::Line(n), text.to_owned())
    }

    fn sec(path: &[&str], text: &str) -> (Locator, String) {
        let heading_path = path.iter().map(|s| s.to_string()).collect();
        (Locator::Section { heading_path }, text.to_owned())
    }

    fn units(doc: &ParsedDocument) -> Vec<(Locator, String)> {
        assert!(doc.units.iter().all(|u| u.spans.is_empty()));
        doc.units
            .iter()
            .map(|u| (u.locator.clone(), u.text.clone()))
            .collect()
    }

    pub(crate) fn zip_bytes(files: &[(&str, &str)]) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, body) in files {
            w.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            w.write_all(body.as_bytes()).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;

    pub(crate) fn document(body: &str) -> String {
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><w:document {W}><w:body>{body}</w:body></w:document>"#
        )
    }

    pub(crate) fn p(style: Option<&str>, text: &str) -> String {
        let ppr = style
            .map(|s| format!(r#"<w:pPr><w:pStyle w:val="{s}"/><w:tabs><w:tab w:val="left" w:pos="720"/></w:tabs></w:pPr>"#))
            .unwrap_or_default();
        format!("<w:p>{ppr}<w:r><w:t>{text}</w:t></w:r></w:p>")
    }

    pub(crate) fn table(rows: &[&[&str]]) -> String {
        let rows: String = rows
            .iter()
            .map(|cells| {
                let tcs: String = cells
                    .iter()
                    .map(|c| format!("<w:tc>{}</w:tc>", p(None, c)))
                    .collect();
                format!("<w:tr>{tcs}</w:tr>")
            })
            .collect();
        format!("<w:tbl>{rows}</w:tbl>")
    }

    /// Every kind of block and inline style. "한" and "각" are separate jamo, the
    /// second with a style boundary inside the syllable.
    pub(crate) const RICH_MD: &str = "\n\n  Intro with **bold**, *em*, ***both***, `code`, [a link](http://x.y) and ![alt text](i.png).\nSoft line,  \nhard line 😀 <b>inline</b> &amp; \u{1112}\u{1161}\u{11ab}.\n\n# Guide *one*\n\n- 상위\n  - 하위\n    more\n- second\n\n  Its second paragraph.\n\n  ```sh\n  run  --now\n\n    indented\n  ```\n- [ ] task\n-\n\n3. three\n4. four\n\n* 부모\n  * 자식\n\n> quoted **text**\n>\n> > deeper\n>\n> - in quote\n\n## Same\n\n| Name | 값 |\n|---|:-:|\n| **a** | \u{1100}**\u{1161}\u{11a8}** |\n|  | `x` 🚀 |\n\n<div>\n  raw <i>html</i>\n</div>\n\n#\n\n***\n\n# Other\n\n## Same\n\n    first code\n    last code\n\n~~struck~~ note[^1]\n\n[^1]: a footnote\n\n &nbsp; \n";

    #[test]
    fn txt_utf8_bom_mixed_korean_english() {
        let text = "\u{feff}안녕하세요 Hello\r\n둘째 줄 second\r\n\r\n\r\n셋째 Third  \r\n";
        let doc = parse(text.as_bytes(), "a.txt").unwrap();
        assert!(doc.kind == DocKind::Txt);
        assert!(doc.meta.title.is_none() && doc.meta.modified.is_some());
        assert!(
            units(&doc)
                == vec![
                    line(1, "안녕하세요 Hello\n둘째 줄 second"),
                    line(5, "셋째 Third"),
                ]
        );
    }

    #[test]
    fn txt_cp949_is_decoded() {
        let original = "한글 문서입니다. 똠방각하";
        let (bytes, _, unmappable) = EUC_KR.encode(original);
        assert!(!unmappable && std::str::from_utf8(&bytes).is_err());
        let doc = parse(&bytes, "k.txt").unwrap();
        assert!(units(&doc) == vec![line(1, original)]);
    }

    #[test]
    fn older_japanese_and_chinese_files_are_decoded() {
        let ja = "この法律において「個人情報」とは、生存する個人に関する情報をいう。";
        let zh = "为了规范数据处理活动，保障数据安全，保护个人、组织的合法权益，制定本法。";
        for (enc, text) in [
            (encoding_rs::SHIFT_JIS, ja),
            (encoding_rs::EUC_JP, ja),
            (encoding_rs::GB18030, zh),
        ] {
            let bytes = enc.encode(text).0;
            for name in ["old.txt", "old.md"] {
                assert_eq!(index_text(&parse(&bytes, name).unwrap()).0, text, "{name}");
            }
        }
    }

    #[test]
    fn broken_utf8_is_still_read_as_utf8() {
        let korean = "계약 기간은 2년으로 한다.";
        let cut = &korean.as_bytes()[..korean.find('다').unwrap() + 2];
        let english = b"The caf\xc3\xa9\xe2\x80\x99s fa\xc3\xa7ade \xe2\x80\x94 it\xe2\x80\x99s new \xe2\x80\x94 and a \xff.";
        for (bytes, want) in [
            (cut, "계약 기간은 2년으로 한\u{fffd}"),
            (
                &english[..],
                "The café’s façade — it’s new — and a \u{fffd}.",
            ),
        ] {
            for name in ["b.txt", "b.md"] {
                let text = index_text(&parse(bytes, name).unwrap()).0;
                assert_eq!(text, want, "{name}");
            }
        }
    }

    // "카트", "크", "처", and "É»" are also valid UTF-8 sequences in these encodings.
    #[test]
    fn legacy_text_with_accidental_utf8_is_not_read_as_utf8() {
        for text in [
            "카트 한 대",
            "Section 4. Payment\nSee 크기 and 처리.",
            "가",
            "카트카트 상자",
        ] {
            let (bytes, _, unmappable) = EUC_KR.encode(text);
            assert!(!unmappable && std::str::from_utf8(&bytes).is_err());
            assert_eq!(index_text(&parse(&bytes, "k.txt").unwrap()).0, text);
        }
        for text in ["«L’ÉTÉ» au café", "“CAFÉ” – déjà vu"] {
            let bytes = WINDOWS_1252.encode(text).0;
            assert!(std::str::from_utf8(&bytes).is_err());
            assert_eq!(index_text(&parse(&bytes, "w.txt").unwrap()).0, text);
        }
    }

    #[test]
    fn txt_utf16le_bom_is_decoded() {
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend(
            "유니코드 UTF-16\r\nline two"
                .encode_utf16()
                .flat_map(u16::to_le_bytes),
        );
        let doc = parse(&bytes, "u.txt").unwrap();
        assert!(units(&doc) == vec![line(1, "유니코드 UTF-16\nline two")]);
    }

    #[test]
    fn txt_utf16le_without_bom_is_detected() {
        let bytes: Vec<u8> = "plain ascii"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let doc = parse(&bytes, "u.txt").unwrap();
        assert!(units(&doc) == vec![line(1, "plain ascii")]);
    }

    #[test]
    fn md_heading_paths() {
        let md = "intro before\n\n# A\n\nbody a\n\n## B\n\nbody b *em* `code`\nsoft\n\n### C\n\n- one\n- two\n\n## D\n\n| h1 | h2 |\n|---|---|\n| x | y |\n";
        let doc = parse(md.as_bytes(), "n.md").unwrap();
        assert!(doc.kind == DocKind::Markdown);
        assert!(doc.meta.title.as_deref() == Some("A"));
        assert!(
            units(&doc)
                == vec![
                    sec(&[], "intro before"),
                    sec(&["A"], "body a"),
                    sec(&["A", "B"], "body b em code soft"),
                    sec(&["A", "B", "C"], "one\ntwo"),
                    sec(&["A", "D"], "h1\th2\nx\ty"),
                ]
        );
    }

    #[test]
    fn docx_headings_and_table() {
        let body = [
            p(Some("Heading1"), "Intro"),
            p(None, "Hello &amp; world"),
            p(Some("Heading2"), "Details"),
            "<w:p><w:r><w:t>a</w:t><w:tab/><w:t>b</w:t><w:br/><w:t>c</w:t></w:r></w:p>".into(),
            table(&[&["r1c1", "r1c2"], &["r2c1", "r2c2"]]),
            p(Some("Heading1"), "Next"),
            p(None, "last"),
        ]
        .concat();
        let core = r#"<cp:coreProperties xmlns:cp="c" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>My Title</dc:title></cp:coreProperties>"#;
        let bytes = zip_bytes(&[
            ("word/document.xml", &document(&body)),
            ("docProps/core.xml", core),
        ]);
        let doc = parse(&bytes, "d.docx").unwrap();
        assert!(doc.kind == DocKind::Docx { has_tables: true });
        assert!(doc.meta.title.as_deref() == Some("My Title"));
        assert!(
            units(&doc)
                == vec![
                    sec(&["Intro"], "Hello & world"),
                    sec(&["Intro", "Details"], "a\tb\nc\nr1c1: r1c2\nr2c1: r2c2"),
                    sec(&["Next"], "last"),
                ]
        );
    }

    #[test]
    fn docx_localized_heading_style_ids() {
        let styles = format!(
            r#"<w:styles {W}><w:style w:type="paragraph" w:styleId="1"><w:name w:val="heading 1"/></w:style><w:style w:type="paragraph" w:styleId="2"><w:name w:val="heading 2"/></w:style><w:style w:type="paragraph" w:styleId="a"><w:name w:val="Normal"/></w:style></w:styles>"#
        );
        let body = [
            p(Some("1"), "제목"),
            p(Some("a"), "본문"),
            p(Some("2"), "소제목"),
            p(None, "내용"),
        ]
        .concat();
        let bytes = zip_bytes(&[
            ("word/document.xml", &document(&body)),
            ("word/styles.xml", &styles),
        ]);
        let doc = parse(&bytes, "k.DOCX").unwrap();
        assert!(doc.kind == DocKind::Docx { has_tables: false });
        assert!(doc.meta.title.is_none());
        assert!(units(&doc) == vec![sec(&["제목"], "본문"), sec(&["제목", "소제목"], "내용")]);
    }

    fn index_text(doc: &ParsedDocument) -> (String, Vec<String>) {
        let places = doc.units.iter().map(|u| match &u.locator {
            Locator::Section { heading_path } => heading_path.join(" > "),
            Locator::Line(n) => n.to_string(),
            _ => unreachable!("text files only"),
        });
        (crate::ingest::chunker::doc_text(doc), places.collect())
    }

    // Stored offsets point into this text, so a change here needs a reindex of every library.
    #[test]
    fn md_index_text_is_frozen() {
        let doc = parse(RICH_MD.as_bytes(), "r.md").unwrap();
        let (text, places) = index_text(&doc);
        assert_eq!(text, "Intro with bold, em, both, code, a link and alt text. Soft line,\nhard line 😀 inline & 한.\n상위\n하위 more\n\nsecond\nIts second paragraph.\nrun  --now\n\n  indented\n\n\n[ ] task\n\n\nthree\nfour\n부모\n자식\n\nquoted text\ndeeper\nin quote\nName\t값\na\t각\n\tx 🚀\nfirst code\nlast code\n\n~~struck~~ note[^1]\n[^1]: a footnote");
        assert_eq!(
            places,
            ["", "Guide one", "Guide one > Same", "Other > Same"]
        );
    }

    #[test]
    fn md_block_after_a_tight_items_text_starts_a_line() {
        for (md, want) in [
            (
                "- one\n  - two\n    1. three\n- four",
                "one\ntwo\nthree\n\n\nfour",
            ),
            ("- one\n  > two", "one\ntwo"),
            ("- one\n  ```\n  two\n  ```", "one\ntwo"),
            (
                "- one\n  | two | b |\n  |---|---|\n  | c | d |",
                "one\ntwo\tb\nc\td",
            ),
            ("- one\n  <!-- x -->\n  two", "one\ntwo"),
            ("- one\n  ***\n  two", "one\ntwo"),
            ("- one\n  #\n  two", "one\ntwo"),
        ] {
            assert_eq!(index_text(&parse(md.as_bytes(), "t.md").unwrap()).0, want);
        }
    }

    #[test]
    fn txt_index_text_is_frozen() {
        let txt = "\n\n  앞 공백  \n둘째 줄\t끝\n \t \n\n\u{1100}\u{1161}\u{11a8} 😀\r\n# not a heading\n\n\n- item  \n\n";
        let (text, places) = index_text(&parse(txt.as_bytes(), "r.txt").unwrap());
        assert_eq!(
            text,
            "  앞 공백  \n둘째 줄\t끝\n각 😀\n# not a heading\n- item"
        );
        assert_eq!(places, ["3", "7", "11"]);
    }

    #[test]
    fn docx_index_text_is_frozen() {
        let body = [
            p(None, "  before  "),
            p(Some("Heading1"), " \u{110c}\u{1166}1장 "),
            p(None, ""),
            p(Some("ListParagraph"), "item 😀"),
            "<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>\u{1100}</w:t></w:r><w:r><w:t>\u{1161} b</w:t><w:br/><w:t>c</w:t></w:r></w:p>".into(),
            table(&[&["a", "b"], &["", "d"]]),
            p(None, "   "),
            p(Some("Heading2"), "Same"),
            p(None, "one"),
            p(Some("Heading1"), "Next"),
            p(Some("Heading2"), "Same"),
            p(None, "two "),
        ]
        .concat();
        let bytes = zip_bytes(&[("word/document.xml", &document(&body))]);
        let (text, places) = index_text(&parse(&bytes, "r.docx").unwrap());
        assert_eq!(text, "before\nitem 😀\n가 b\nc\na: b\nd\none\ntwo");
        assert_eq!(places, ["", "제1장", "제1장 > Same", "Next > Same"]);
    }

    fn docx_text(body: &str) -> String {
        let bytes = zip_bytes(&[("word/document.xml", &document(body))]);
        index_text(&parse(&bytes, "t.docx").unwrap()).0
    }

    #[test]
    fn docx_alternate_content_is_read_once() {
        let new = |text: &str| {
            format!(
                "<w:drawing><wps:txbx><w:txbxContent>{text}</w:txbxContent></wps:txbx></w:drawing>"
            )
        };
        let old = |text: &str| format!("<w:pict><w:txbxContent>{text}</w:txbxContent></w:pict>");
        let either = |branches: &[String]| {
            let inner: String = branches
                .iter()
                .enumerate()
                .map(|(i, b)| match i + 1 == branches.len() {
                    true => format!("<mc:Fallback>{b}</mc:Fallback>"),
                    false => format!(r#"<mc:Choice Requires="wps">{b}</mc:Choice>"#),
                })
                .collect();
            format!("<w:r><mc:AlternateContent>{inner}</mc:AlternateContent></w:r>")
        };
        let bx = p(None, "box");
        let priced = priced();
        let nested = p(None, "outer") + &format!("<w:p>{}</w:p>", either(&[new(&bx), old(&bx)]));
        for (shape, want) in [
            (either(&[new(&bx), old(&bx)]), "a b\nbox"),
            // A drawing without text, whose fallback has some.
            (either(&[new("<w:p/>"), old(&bx)]), "a b\nbox"),
            (either(&[new(&p(None, " ")), old(&bx)]), "a b\n \nbox"),
            (either(&[new(&bx), new(&bx), old(&bx)]), "a b\nbox"),
            (either(&[new(&nested), old(&nested)]), "a b\nouter\n\nbox"),
            (
                format!(
                    "<w:r><mc:AlternateContent><mc:Choice/><mc:Fallback/></mc:AlternateContent><mc:AlternateContent/></w:r>{}",
                    either(&[new(&bx), old(&bx)])
                ),
                "a b\nbox",
            ),
            (
                either(&[new(&priced), old(&priced)]),
                "a b\nItem\tPrice\nItem: Pen; Price: 3",
            ),
        ] {
            let body = format!(
                r#"<w:p><w:r><w:t xml:space="preserve">a </w:t></w:r>{shape}<w:r><w:t>b</w:t></w:r></w:p>"#
            );
            assert_eq!(docx_text(&body), want);
        }
    }

    #[test]
    fn docx_moved_text_is_read_at_its_new_place() {
        let run = "<w:r><w:t>moved</w:t></w:r>";
        let body = [
            p(None, "first"),
            format!(
                r#"<w:p><w:pPr><w:rPr><w:moveFrom w:id="1"/></w:rPr></w:pPr><w:moveFromRangeStart w:id="2"/><w:moveFrom w:id="3">{run}</w:moveFrom><w:moveFromRangeEnd w:id="2"/></w:p>"#
            ),
            p(None, "second"),
            format!(r#"<w:p><w:moveTo w:id="4">{run}</w:moveTo></w:p>"#),
            p(None, "last"),
        ]
        .concat();
        assert_eq!(docx_text(&body), "first\n\nsecond\nmoved\nlast");
    }

    /// Cells of a row, each its `w:tcPr` and text; `tr_pr` goes in `w:trPr`.
    fn tr(tr_pr: &str, cells: &[(&str, &str)]) -> String {
        let cells: String = cells
            .iter()
            .map(|(pr, text)| format!("<w:tc><w:tcPr>{pr}</w:tcPr>{}</w:tc>", p(None, text)))
            .collect();
        format!("<w:tr><w:trPr>{tr_pr}</w:trPr>{cells}</w:tr>")
    }

    fn tbl_text(rows: &[String]) -> String {
        docx_text(&format!("<w:tbl>{}</w:tbl>", rows.concat()))
    }

    const HEADER: &str = "<w:tblHeader/>";
    const SPAN2: &str = r#"<w:gridSpan w:val="2"/>"#;
    const RESTART: &str = r#"<w:vMerge w:val="restart"/>"#;
    const CONTINUE: &str = "<w:vMerge/>";

    #[test]
    fn docx_table_rows_have_their_column_names() {
        let marked = [
            tr(HEADER, &[("", "Branch"), ("", "Lease ends"), ("", "Note")]),
            tr("", &[("", "Eugene"), ("", "31 October"), ("", "")]),
        ];
        assert_eq!(
            tbl_text(&marked),
            "Branch\tLease ends\tNote\nBranch: Eugene; Lease ends: 31 October"
        );
        // No mark: the header is above the first row of numbers.
        assert_eq!(
            docx_text(&table(&[
                &["Item", "Price", "Stock"],
                &["Pen", "3", "40"],
                &["Ink", "", "ml"]
            ])),
            "Item\tPrice\tStock\nItem: Pen; Price: 3; Stock: 40\nItem: Ink; Stock: ml"
        );
        // Neither: only words, or numbers from the first row.
        for rows in [
            [["a", "b", "c"], ["d", "", "f"]],
            [["1", "2", "3"], ["4", "", "6"]],
        ] {
            let [first, second] = rows.each_ref().map(|r| r.join("\t"));
            assert_eq!(
                docx_text(&table(&[&rows[0], &rows[1]])),
                format!("{first}\n{second}")
            );
        }
    }

    #[test]
    fn docx_header_rows_and_merged_columns_name_each_column() {
        let rows = [
            tr(
                HEADER,
                &[(RESTART, "Zone"), (SPAN2, "Daily rate"), ("", "Note")],
            ),
            tr(
                HEADER,
                &[(CONTINUE, ""), ("", "Hotel"), ("", "Meals"), ("", "")],
            ),
            tr("", &[("", "A"), ("", "120"), ("", "45"), ("", "x")]),
            // A value across two columns has no one name.
            tr("", &[("", "B"), (SPAN2, "none"), ("", "y")]),
            tr(r#"<w:gridBefore w:val="1"/>"#, &[("", "90"), ("", "30")]),
        ];
        assert_eq!(
            tbl_text(&rows),
            "Zone\tDaily rate\tNote\n\tHotel\tMeals\t\n\
             Zone: A; Daily rate Hotel: 120; Daily rate Meals: 45; Note: x\n\
             Zone: B; none; Note: y\n\
             Daily rate Hotel: 90; Daily rate Meals: 30"
        );
    }

    #[test]
    fn docx_merged_rows_repeat_their_value() {
        let named = [
            tr(HEADER, &[("", "Region"), ("", "Site"), ("", "Staff")]),
            tr("", &[(RESTART, "North"), ("", "Pier"), ("", "4")]),
            tr("", &[(CONTINUE, ""), ("", "Mill"), ("", "7")]),
            tr("", &[(RESTART, "South"), ("", "Dock"), ("", "9")]),
            tr("", &[("", ""), ("", "Yard"), ("", "2")]),
            tr("", &[(CONTINUE, ""), ("", "Gate"), ("", "1")]),
        ];
        assert_eq!(
            tbl_text(&named),
            "Region\tSite\tStaff\nRegion: North; Site: Pier; Staff: 4\n\
             Region: North; Site: Mill; Staff: 7\nRegion: South; Site: Dock; Staff: 9\n\
             Site: Yard; Staff: 2\nSite: Gate; Staff: 1"
        );
        let plain = [
            tr("", &[(RESTART, "a"), ("", "b"), ("", "c")]),
            tr("", &[(CONTINUE, ""), ("", "d"), ("", "e")]),
        ];
        assert_eq!(tbl_text(&plain), "a\tb\tc\na\td\te");
        // Its own text wins, as in a file that Word did not write.
        let own = [
            tr("", &[(RESTART, "a"), ("", "b"), ("", "c")]),
            tr("", &[(CONTINUE, "z"), ("", "d"), ("", "e")]),
        ];
        assert_eq!(tbl_text(&own), "a\tb\tc\nz\td\te");
    }

    #[test]
    fn docx_two_column_table_is_a_form() {
        let form = [
            tr("", &[(SPAN2, "Supplier")]),
            tr("", &[("", "Name"), ("", "Hanbit")]),
            tr("", &[("", "Fee"), ("", "300")]),
            tr("", &[(RESTART, "Contact"), ("", "Kim")]),
            tr("", &[(CONTINUE, ""), ("", "555-0100")]),
            tr("", &[("", "Fax"), ("", "")]),
        ];
        assert_eq!(
            tbl_text(&form),
            "Supplier\nName: Hanbit\nFee: 300\nContact: Kim\nContact: 555-0100\nFax"
        );
        let marked = [
            tr(HEADER, &[("", "Year"), ("", "Sales")]),
            tr("", &[("", "2020"), ("", "5")]),
        ];
        assert_eq!(tbl_text(&marked), "Year\tSales\nYear: 2020; Sales: 5");
    }

    /// A table whose cells at `bold` positions of each row (0-based) are bold.
    fn styled(rows: &[&[(&str, &str)]], bold: &[usize]) -> String {
        let cell = |(i, (props, text)): (usize, &(&str, &str))| {
            let b = if bold.contains(&i) { "<w:b/>" } else { "" };
            format!("<w:tc><w:tcPr>{props}</w:tcPr><w:p><w:r><w:rPr>{b}</w:rPr><w:t>{text}</w:t></w:r></w:p></w:tc>")
        };
        let row = |cells: &&[(&str, &str)]| {
            let cells: String = cells.iter().enumerate().map(cell).collect();
            format!("<w:tr>{cells}</w:tr>")
        };
        let rows: String = rows.iter().map(row).collect();
        format!("<w:tbl>{rows}</w:tbl>")
    }

    #[test]
    fn docx_label_value_pairs_never_become_column_names() {
        let form: &[&[(&str, &str)]] = &[
            &[("", "Name"), ("", "Kim"), ("", "Team"), ("", "Sales")],
            &[("", "Fee"), ("", "300"), ("", "Days"), ("", "20")],
        ];
        let tabs = "Name\tKim\tTeam\tSales\nFee\t300\tDays\t20";
        let pairs = "Name: Kim; Team: Sales\nFee: 300; Days: 20";
        assert_eq!(docx_text(&styled(form, &[])), tabs);
        assert_eq!(docx_text(&styled(form, &[0, 2])), pairs);
        // Bold that does not set every label apart from the values shows nothing.
        for bold in [&[0][..], &[0, 1, 2, 3], &[1, 3]] {
            assert_eq!(docx_text(&styled(form, bold)), tabs);
        }
        // Numbers from the first row on.
        assert_eq!(
            docx_text(&styled(&form[1..], &[0, 2])),
            "Fee: 300; Days: 20"
        );
        // Without a row of numbers, a table of words keeps its tabs.
        assert_eq!(
            docx_text(&styled(&form[..1], &[0, 2])),
            "Name\tKim\tTeam\tSales"
        );
        // An ordinary table of the same shape loses its names too: nothing tells it from a form.
        assert_eq!(
            docx_text(&table(&[
                &["Item", "Price", "Region", "Qty"],
                &["Pen", "3", "Seoul", "5"],
            ])),
            "Item\tPrice\tRegion\tQty\nPen\t3\tSeoul\t5"
        );
        // Unless its header is marked, or a number is where a form has a label.
        let marked = [
            tr(
                HEADER,
                &[("", "Item"), ("", "Price"), ("", "Region"), ("", "Qty")],
            ),
            tr("", &[("", "Pen"), ("", "3"), ("", "Seoul"), ("", "5")]),
        ];
        assert_eq!(
            tbl_text(&marked),
            "Item\tPrice\tRegion\tQty\nItem: Pen; Price: 3; Region: Seoul; Qty: 5"
        );
        assert_eq!(
            docx_text(&table(&[
                &["Item", "Price", "Qty", "Region"],
                &["Pen", "3", "5", "Seoul"],
            ])),
            "Item\tPrice\tQty\tRegion\nItem: Pen; Price: 3; Qty: 5; Region: Seoul"
        );
    }

    #[test]
    fn docx_wide_and_merged_forms() {
        const SPAN3: &str = r#"<w:gridSpan w:val="3"/>"#;
        const SPAN6: &str = r#"<w:gridSpan w:val="6"/>"#;
        let form: &[&[(&str, &str)]] = &[
            &[(SPAN6, "Contract")],
            &[
                ("", "Name"),
                ("", "Kim"),
                ("", "Team"),
                ("", "Sales"),
                ("", "Grade"),
                ("", "B"),
            ],
            &[
                ("", "Fee"),
                ("", "300"),
                ("", "Days"),
                ("", "20"),
                ("", ""),
                ("", ""),
            ],
            // A value across the columns of other pairs, and a label without a value.
            &[
                ("", "Address"),
                (SPAN3, "1 Pier Road"),
                ("", "Fax"),
                ("", ""),
            ],
        ];
        // The title is no label, so it does not have to be bold.
        let mut xml = styled(&form[1..], &[0, 2, 4]);
        // In the last row, the labels are the first and the third cell.
        xml = xml.replace("<w:tbl>", &format!("<w:tbl>{}", tr("", form[0])));
        assert_eq!(
            docx_text(&xml),
            "Contract\nName: Kim; Team: Sales; Grade: B\nFee: 300; Days: 20\n\
             Address: 1 Pier Road; Fax"
        );
        assert_eq!(
            docx_text(&styled(form, &[])),
            "Contract\nName\tKim\tTeam\tSales\tGrade\tB\nFee\t300\tDays\t20\t\t\n\
             Address\t1 Pier Road\tFax"
        );
        // The viewer shows each label once, in its own cell.
        let file = zip_bytes(&[("word/document.xml", &document(&xml))]);
        let (added, shown) = added_and_shown(&file);
        assert!(added.is_empty(), "{added:?}");
        assert_eq!(
            shown,
            "ContractNameKimTeamSalesGradeBFee300Days20Address1PierRoadFax"
        );
        // A merged label names the value of each row it spans.
        let merged = styled(
            &[
                &[(RESTART, "Tel"), ("", "555"), ("", "Days"), ("", "20")],
                &[(CONTINUE, ""), ("", "556"), ("", "Fee"), ("", "300")],
            ],
            &[0, 2],
        );
        assert_eq!(docx_text(&merged), "Tel: 555; Days: 20\nTel: 556; Fee: 300");
    }

    #[test]
    fn docx_long_names_and_merged_values_are_not_repeated() {
        let (fits, long) = ("n".repeat(100), "n".repeat(101));
        for (text, repeats) in [(&fits, true), (&long, false)] {
            let name = [
                tr(HEADER, &[("", text), ("", "B")]),
                tr("", &[("", "x"), ("", "y")]),
            ];
            assert_eq!(
                tbl_text(&name).matches(&**text).count(),
                1 + usize::from(repeats)
            );
            let merged = [
                tr("", &[(RESTART, text), ("", "a"), ("", "b")]),
                tr("", &[(CONTINUE, ""), ("", "c"), ("", "d")]),
            ];
            assert_eq!(
                tbl_text(&merged).matches(&**text).count(),
                1 + usize::from(repeats)
            );
        }
    }

    #[test]
    fn docx_nested_and_text_box_tables() {
        let inner = table(&[&["Item", "Price"], &["Pen", "3"]]);
        let nested = format!(
            "<w:tbl>{}<w:tr><w:tc>{}</w:tc><w:tc>{inner}<w:p/></w:tc></w:tr></w:tbl>",
            tr(HEADER, &[("", "Shop"), ("", "List")]),
            p(None, "Mill"),
        );
        let text = docx_text(&nested);
        let flat: Vec<&str> = text.split_whitespace().collect();
        assert_eq!(
            flat.join(" "),
            "Shop List Shop: Mill; List: Item Price Pen 3"
        );
        // A table in a text box is read as one in the body, below the paragraph around the box.
        assert_eq!(
            docx_text(&(anchor(&priced()) + &p(None, "next"))),
            "ab\nItem\tPrice\nItem: Pen; Price: 3\nnext"
        );
        assert_eq!(docx_text(&anchor(&inner)), "ab\nItem: Price\nPen: 3");
        // Its form is read by ADR-135's rule.
        let form = table(&[
            &["Name", "Kim", "Team", "Sales"],
            &["Fee", "300", "Days", "20"],
        ]);
        assert_eq!(
            docx_text(&anchor(&form)),
            "ab\nName\tKim\tTeam\tSales\nFee\t300\tDays\t20"
        );
        // The paragraphs and tables of a box, and of two boxes in one paragraph, keep their order.
        let mixed = p(None, "one") + &priced() + &p(None, "two");
        let two = format!("<w:p>{}{}</w:p>", boxed(&mixed), boxed(&p(None, "three")));
        assert_eq!(
            docx_text(&two),
            "one\nItem\tPrice\nItem: Pen; Price: 3\ntwo\nthree"
        );
    }

    /// A table of two columns with a marked header.
    fn priced() -> String {
        let rows = [
            tr(HEADER, &[("", "Item"), ("", "Price")]),
            tr("", &[("", "Pen"), ("", "3")]),
        ];
        format!("<w:tbl>{}</w:tbl>", rows.concat())
    }

    /// A run with a text box.
    fn boxed(inner: &str) -> String {
        format!("<w:r><w:pict><w:txbxContent>{inner}</w:txbxContent></w:pict></w:r>")
    }

    /// The paragraph "ab" with a text box in its middle.
    fn anchor(inner: &str) -> String {
        format!(
            "<w:p><w:r><w:t>a</w:t></w:r>{}<w:r><w:t>b</w:t></w:r></w:p>",
            boxed(inner)
        )
    }

    #[test]
    fn docx_text_box_in_a_cell_is_text_of_the_cell() {
        let cell = |inner: &str| format!("<w:tbl><w:tr><w:tc>{inner}</w:tc></w:tr></w:tbl>");
        let words = |body: &str| {
            let text = docx_text(body);
            text.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        let boxed_in_cell = cell(&anchor(&priced()));
        assert_eq!(words(&boxed_in_cell), "aItem Price Pen 3 b");
        // Also when the cell is in a text box itself.
        assert_eq!(words(&anchor(&boxed_in_cell)), "ab aItem Price Pen 3 b");
    }

    #[test]
    fn docx_text_boxes_nest_up_to_a_limit() {
        let nested = |boxes: usize| {
            let body = (1..=boxes).rev().fold(priced(), |inner, i| {
                format!("<w:p><w:r><w:t>{i}.</w:t></w:r>{}</w:p>", boxed(&inner))
            });
            docx_text(&body)
        };
        assert_eq!(
            nested(MAX_BOX_DEPTH),
            "1.\n2.\n3.\n4.\nItem\tPrice\nItem: Pen; Price: 3"
        );
        // A deeper box is text of the paragraph around it.
        assert_eq!(
            nested(MAX_BOX_DEPTH + 1),
            "1.\n2.\n3.\n4.\n5.Item Price Pen 3"
        );
        let deep = nested(5_000);
        assert_eq!(deep.lines().count(), 5);
        assert_eq!(deep.matches("Pen").count(), 1);
    }

    #[test]
    fn docx_heading_in_a_text_box_starts_no_section() {
        let body = [
            p(Some("Heading1"), "Terms"),
            anchor(&p(Some("Heading2"), "Note")),
            p(None, "after"),
        ];
        let bytes = zip_bytes(&[("word/document.xml", &document(&body.concat()))]);
        let (text, places) = index_text(&parse(&bytes, "h.docx").unwrap());
        assert_eq!((&*text, places), ("ab\nNote\nafter", vec!["Terms".into()]));
    }

    #[test]
    fn docx_equations_are_in_their_sentence() {
        let run = |text: &str| format!("<m:r><m:t>{text}</m:t></m:r>");
        let half = format!(
            "<m:oMath><m:f><m:num>{}</m:num><m:den>{}</m:den></m:f></m:oMath>",
            run("a+b"),
            run("c")
        );
        let body = format!(
            r#"<w:p><w:r><w:t xml:space="preserve">So </w:t></w:r>{half}<w:r><w:t xml:space="preserve"> holds.</w:t></w:r></w:p><w:p><m:oMathPara>{half}</m:oMathPara></w:p>"#
        );
        assert_eq!(docx_text(&body), "So (a+b)/c holds.\n(a+b)/c");
        let broken = document("<w:p><m:oMath><m:f></m:oMath></w:p>");
        let bytes = zip_bytes(&[("word/document.xml", &broken)]);
        assert!(matches!(parse(&bytes, "x.docx"), Err(ParseError::Xml(_))));
    }

    #[test]
    fn docx_tracked_changes_are_read_as_accepted() {
        let run = |text: &str| format!(r#"<w:r><w:t xml:space="preserve">{text}</w:t></w:r>"#);
        let body = format!(
            r#"<w:p>{}<w:ins w:id="1">{}</w:ins><w:del w:id="2"><w:r><w:delText>gone</w:delText></w:r><m:oMath><m:r><m:t>x+y</m:t></m:r></m:oMath></w:del>{}</w:p>"#,
            run("Pay "),
            run("40"),
            run(" now"),
        );
        assert_eq!(docx_text(&body), "Pay 40 now");
        let deleted = r#"<w:del w:id="3" w:author="a"></w:del>"#;
        let rows = [
            tr("", &[("", "a"), ("", "1")]),
            tr(deleted, &[("", "b"), ("", "2")]),
            tr(r#"<w:ins w:id="4"/>"#, &[("", "c"), ("", "3")]),
        ];
        assert_eq!(tbl_text(&rows), "a: 1\nc: 3");
        // A field's code stays out and its result stays in.
        let field = format!(
            r#"<w:p>{}<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> PAGEREF x </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>{}<w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
            run("page "),
            run("12"),
        );
        assert_eq!(docx_text(&field), "page 12");
    }

    /// Each block's indent, marker, and text; a table as "table".
    fn numbered(parts: &[(&str, &str)]) -> Vec<(u8, String, String)> {
        let (_d, path) = fixture(&zip_bytes(parts), "n.docx");
        let (doc, layout) = ParserRegistry::new().parse_blocks(&path).unwrap();
        let blocks = layout.blocks.into_iter().map(|mut block| {
            let marker = block.marker.take().unwrap_or_default();
            let mut text = String::new();
            match &block.body {
                BlockBody::Heading { runs, .. } => runs.iter().for_each(|r| text += &r.text),
                BlockBody::Table { .. } => return (0, marker, "table".into()),
                _ => {}
            }
            let indent = block.indent;
            block.map_runs(|r| {
                let chars = doc.units[r.unit].text.chars();
                text.extend(chars.skip(r.start).take(r.end - r.start));
                None::<RunAt>
            });
            (indent, marker, text)
        });
        blocks.collect()
    }

    /// List 1 counts "1.", list 2 is the articles 제1조 of the style Heading1, list 3 has bullets,
    /// and list 4 counts articles too.
    const NUMBERING: &str = r#"<w:numbering><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum><w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:pStyle w:val="Heading1"/><w:lvlText w:val="제%1조"/></w:lvl></w:abstractNum><w:abstractNum w:abstractNumId="2"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/><w:lvlText w:val="•"/></w:lvl></w:abstractNum><w:abstractNum w:abstractNumId="3"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:lvlText w:val="제%1조"/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num><w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num><w:num w:numId="3"><w:abstractNumId w:val="2"/></w:num><w:num w:numId="4"><w:abstractNumId w:val="3"/></w:num></w:numbering>"#;
    const NUMBERED_STYLES: &str = r#"<w:styles><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:pPr><w:numPr><w:numId w:val="2"/></w:numPr></w:pPr></w:style></w:styles>"#;

    /// A DOCX with the lists above.
    pub(crate) fn numbered_docx(body: &str) -> Vec<u8> {
        zip_bytes(&[
            ("word/document.xml", &document(body)),
            ("word/styles.xml", NUMBERED_STYLES),
            ("word/numbering.xml", NUMBERING),
        ])
    }

    /// A paragraph on the first level of a list.
    pub(crate) fn item(list: u32, text: &str) -> String {
        format!(
            r#"<w:p><w:pPr><w:numPr><w:numId w:val="{list}"/></w:numPr></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
        )
    }

    #[test]
    fn docx_numbers_are_shown_and_indexed_before_the_text() {
        let item = |ppr: &str, inner: &str| {
            format!(
                r#"<w:p><w:pPr><w:numPr><w:numId w:val="1"/></w:numPr>{ppr}</w:pPr>{inner}</w:p>"#
            )
        };
        let t = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
        let mark = |tag: &str| format!("<w:rPr><w:{tag}/></w:rPr>");
        let row =
            |pr: &str, cell: &str| format!("<w:tr><w:trPr>{pr}</w:trPr><w:tc>{cell}</w:tc></w:tr>");
        let body = [
            p(Some("Heading1"), "Terms"),
            p(Some("Heading1"), "Fees"),
            item("", &t("a")),
            item("", ""),
            // Counted, but Word shows no number.
            item(&mark("vanish"), &t("hidden")),
            item("", r#"<w:r><w:br w:type="page"/></w:r>"#),
            item(&mark("caps"), &t("caps")),
            // Not counted.
            item(
                &mark("del"),
                "<w:del><w:r><w:delText>x</w:delText></w:r></w:del>",
            ),
            item("<w:sectPr/>", ""),
            item("<w:sectPr/>", &t("b")),
            // This one runs on into the next.
            item(&mark("del"), &t("c")),
            item("", &t("d")),
            format!(
                "<w:tbl>{}{}{}</w:tbl>",
                row("", &item("", &t("e"))),
                row("<w:del/>", &item("", &t("gone"))),
                row("", &(item("", &t("f")) + &item("", ""))),
            ),
            item(
                "",
                &(t("g") + &format!("<w:r>{}</w:r>", boxed(&item("", &t("h"))))),
            ),
            item("", &t("i")),
            super::tests::item(3, "bullet"),
        ]
        .concat();
        let document = document(&body);
        let parts = [
            ("word/document.xml", document.as_str()),
            ("word/styles.xml", NUMBERED_STYLES),
            ("word/numbering.xml", NUMBERING),
        ];
        let shown = numbered(&parts);
        let shown: Vec<_> = shown.iter().map(|(i, m, t)| (*i, &**m, &**t)).collect();
        assert_eq!(
            shown,
            [
                (0, "제1조", "Terms"),
                (0, "제2조", "Fees"),
                (1, "1.", "a"),
                (1, "2.", ""),
                (1, "", "hidden"),
                (1, "5.", "caps"),
                (1, "6.", "b"),
                (1, "", "c"),
                (1, "", "d"),
                (0, "", "table"),
                (1, "11.", "g"),
                // Text boxes have counts of their own.
                (1, "1.", "h"),
                (1, "12.", "i"),
                (1, "•", "bullet"),
            ]
        );
        let text = |numbering: Option<&str>| {
            let mut parts = parts[..2].to_vec();
            parts.extend(numbering.map(|n| ("word/numbering.xml", n)));
            index_text(&parse(&zip_bytes(&parts), "n.docx").unwrap())
        };
        // Not the bullet, the number of an empty paragraph, or those in table cells, which the
        // viewer does not show.
        let (index, places) = text(Some(NUMBERING));
        assert_eq!(
            index,
            "1. a\n\nhidden\n\n\n5. caps\n\n\n6. b\nc\nd\ne\nf\n11. g\n1. h\n12. i\nbullet"
        );
        assert_eq!(places, ["제2조 Fees"]);
        // A broken list part costs the numbers only.
        assert_eq!(text(Some("<w:numbering><broken")), text(None));
        assert_eq!(text(None).1, ["Fees"]);
    }

    /// The viewer shows a number once: the index has it, and no run covers it.
    #[test]
    fn docx_numbers_are_in_no_run() {
        let body = p(Some("Heading1"), "Terms") + &item(1, " one ") + &item(3, "two");
        let (added, shown) = added_and_shown(&numbered_docx(&body));
        assert_eq!(added, ["1."]);
        assert_eq!(shown, "onetwo");
    }

    /// A reference to a footnote.
    fn refer(id: &str) -> String {
        format!(r#"<w:r><w:footnoteReference w:id="{id}"/></w:r>"#)
    }

    /// The paragraph "ab" with something in its middle.
    fn around(inner: &str) -> String {
        format!("<w:p><w:r><w:t>a</w:t></w:r>{inner}<w:r><w:t>b</w:t></w:r></w:p>")
    }

    /// A footnote or endnote as Word writes it: its number, a space, and the text.
    fn note(kind: &str, id: &str, text: &str) -> String {
        format!(
            r#"<w:{kind} w:id="{id}"><w:p><w:r><w:{kind}Ref/></w:r><w:r><w:t xml:space="preserve"> {text}</w:t></w:r></w:p></w:{kind}>"#
        )
    }

    fn noted_docx(body: &str, footnotes: &str, endnotes: &str, settings: &str) -> Vec<u8> {
        zip_bytes(&[
            ("word/document.xml", &document(body)),
            (
                "word/footnotes.xml",
                &format!("<w:footnotes>{footnotes}</w:footnotes>"),
            ),
            (
                "word/endnotes.xml",
                &format!("<w:endnotes>{endnotes}</w:endnotes>"),
            ),
            (
                "word/settings.xml",
                &format!("<w:settings>{settings}</w:settings>"),
            ),
        ])
    }

    /// The index text of a body with the footnotes 1 "one", 2 "two", and 3 "three".
    fn noted(body: &str) -> String {
        let notes =
            [("1", "one"), ("2", "two"), ("3", "three")].map(|(i, t)| note("footnote", i, t));
        let bytes = noted_docx(body, &notes.concat(), "", "");
        index_text(&parse(&bytes, "n.docx").unwrap()).0
    }

    #[test]
    fn docx_notes_come_once_right_after_their_paragraph() {
        assert_eq!(
            noted(&(around(&(refer("2") + &refer("1"))) + &p(None, "next"))),
            "ab\ntwo\none\nnext"
        );
        // The second reference to a note adds nothing, and note 3 has none.
        let twice = around(&refer("1")) + &around(&refer("1")) + &around(&refer("2"));
        assert_eq!(noted(&twice), "ab\none\nab\nab\ntwo");
        let missing = around(&refer("9")) + &around("<w:r><w:footnoteReference/></w:r>");
        assert_eq!(noted(&missing), "ab\nab");
        assert_eq!(docx_text(&around(&refer("1"))), "ab", "no part with notes");
    }

    #[test]
    fn docx_notes_of_a_table_come_after_it() {
        let cell = |inner: &str| format!("<w:tc>{inner}</w:tc>");
        let row = |inner: &str| format!("<w:tr>{}{}</w:tr>", cell(inner), cell(&p(None, "x")));
        let table = |rows: &[String]| format!("<w:tbl>{}</w:tbl>", rows.concat());
        let two = table(&[row(&around(&refer("1"))), row(&around(&refer("2")))]);
        assert_eq!(
            noted(&(two.clone() + &p(None, "next"))),
            "ab: x\nab: x\none\ntwo\nnext"
        );
        let nested = table(&[row(&(two + &p(None, "")))]);
        assert_eq!(
            noted(&(nested + &p(None, "next"))).matches("one").count(),
            1
        );
        let deleted = format!(
            r#"<w:tr><w:trPr><w:del w:id="1"/></w:trPr>{}</w:tr>"#,
            cell(&around(&refer("1")))
        );
        assert_eq!(noted(&table(&[row(&around("")), deleted])), "ab: x");
    }

    #[test]
    fn docx_notes_and_text_boxes_keep_the_order_of_the_file() {
        let body = around(&(refer("1") + &boxed(&around(&refer("2"))) + &refer("3")));
        assert_eq!(noted(&body), "ab\none\nab\ntwo\nthree");
    }

    /// A note is in the section of its reference and in the same unit, so it makes no new chunk
    /// boundary.
    #[test]
    fn docx_notes_start_no_section() {
        let body = [
            format!(
                r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Terms</w:t></w:r>{}</w:p>"#,
                refer("1")
            ),
            p(None, "after"),
        ];
        let notes = r#"<w:footnote w:id="1"><w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr><w:r><w:t>note</w:t></w:r></w:p></w:footnote>"#;
        let doc = parse(&noted_docx(&body.concat(), notes, "", ""), "h.docx").unwrap();
        let (text, places) = index_text(&doc);
        assert_eq!((&*text, places), ("note\nafter", vec!["Terms".into()]));
    }

    #[test]
    fn docx_notes_are_read_as_the_body_is() {
        let notes = [
            r#"<w:footnote w:type="separator" w:id="1"><w:p><w:r><w:t>line</w:t></w:r></w:p></w:footnote>"#,
            r#"<w:footnote w:type="continuationSeparator" w:id="2"><w:p><w:r><w:t>line</w:t></w:r></w:p></w:footnote>"#,
            r#"<w:footnote w:type="continuationNotice" w:id="3"><w:p><w:r><w:t>more</w:t></w:r></w:p></w:footnote>"#,
            r#"<w:footnote w:type="normal" w:id="4"><w:p><w:del><w:r><w:t>old</w:t></w:r></w:del><w:ins><w:r><w:t>new </w:t></w:r></w:ins><m:oMath><m:f><m:num><m:r><m:t>1</m:t></m:r></m:num><m:den><m:r><m:t>2</m:t></m:r></m:den></m:f></m:oMath></w:p><w:p/>"#,
            &priced(),
            "</w:footnote>",
        ];
        let body = around(&["1", "2", "3", "4"].map(refer).concat());
        let bytes = noted_docx(&body, &notes.concat(), "", "");
        assert_eq!(
            index_text(&parse(&bytes, "r.docx").unwrap()).0,
            "ab\nnew 1/2\nItem\tPrice\nItem: Pen; Price: 3"
        );
    }

    /// The numbers that the notes `ids` have in the viewer.
    fn note_numbers(kind: &str, body: &str, ids: &[&str], settings: &str) -> String {
        let notes: String = ids.iter().map(|i| note(kind, i, "note")).collect();
        let (foot, end) = if kind == "footnote" {
            (&*notes, "")
        } else {
            ("", &*notes)
        };
        let (_d, path) = fixture(&noted_docx(body, foot, end, settings), "n.docx");
        let (doc, layout) = ParserRegistry::new().parse_blocks(&path).unwrap();
        assert!(
            doc.units[0].text.contains("\nnote"),
            "no number in the index"
        );
        let notes = layout.blocks.into_iter().filter(|b| b.indent == 1);
        let numbers: Vec<_> = notes.map(|b| b.marker.unwrap_or("-".into())).collect();
        numbers.join(" ")
    }

    /// The expected numbers are those of Word's web viewer, or none (ADR-141).
    #[test]
    fn docx_notes_show_the_number_of_word() {
        let refs = |kind: &str, ids: &[&str]| -> String {
            let one = |i: &&str| around(&format!(r#"<w:r><w:{kind}Reference w:id="{i}"/></w:r>"#));
            ids.iter().map(one).collect()
        };
        let foot = refs("footnote", &["5", "6"]);
        let show =
            |body: &str, settings: &str| note_numbers("footnote", body, &["5", "6", "7"], settings);
        assert_eq!(show(&foot, ""), "1 2");
        let end = refs("endnote", &["5", "6"]);
        assert_eq!(note_numbers("endnote", &end, &["5", "6"], ""), "i ii");

        let pr = |inner: &str| format!("<w:footnotePr>{inner}</w:footnotePr>");
        let section =
            |inner: &str| format!("<w:p><w:pPr><w:sectPr>{inner}</w:sectPr></w:pPr></w:p>");
        let letters = pr(r#"<w:numFmt w:val="upperLetter"/>"#);
        let by_section = pr(r#"<w:numRestart w:val="eachSect"/>"#);
        assert_eq!(show(&foot, &letters), "A B");
        assert_eq!(show(&(foot.clone() + &section(&letters)), ""), "A B");
        assert_eq!(show(&(foot.clone() + &section("")), &by_section), "1 2");
        for unknown in [
            pr(r#"<w:numRestart w:val="eachPage"/>"#),
            pr(r#"<w:numStart w:val="3"/>"#),
            pr(r#"<w:numFmt w:val="chicago"/>"#),
        ] {
            assert_eq!(show(&foot, &unknown), "- -");
        }
        let two = |a: &str, b: &str| foot.clone() + &section(a) + &section(b);
        assert_eq!(show(&two("", ""), ""), "1 2");
        assert_eq!(show(&two("", ""), &by_section), "- -");
        assert_eq!(show(&two(&letters, ""), ""), "- -");

        // The author's own mark is not counted.
        let own =
            r#"<w:r><w:footnoteReference w:customMarkFollows="1" w:id="7"/><w:t>*</w:t></w:r>"#;
        assert_eq!(show(&(around(own) + &foot), ""), "- 1 2");
        // Nothing is known after a reference in a deletion or a text box, or to a missing note.
        let gone = format!("<w:del>{}</w:del>", refer("7"));
        for (odd, shown) in [
            (around(&gone), "- -"),
            (around(&refer("9")), "- -"),
            (around(&boxed(&around(&refer("7")))), "- - -"),
        ] {
            assert_eq!(show(&(odd + &foot), ""), shown);
        }
    }

    #[test]
    fn docx_notes_share_the_limit_of_the_text() {
        let big = note("footnote", "1", &"z".repeat(64 * 1024));
        let bytes = noted_docx(&around(&refer("1")), &big, "", "");
        assert!((bytes.len() as u64) < 4096, "fixture should compress well");
        let (_d, path) = fixture(&bytes, "b.docx");
        let read = |max_document_bytes| {
            let parser = DocxParser {
                max_document_bytes,
                ..DocxParser::default()
            };
            parser.parse(&path)
        };
        assert!(matches!(
            read(64 * 1024),
            Err(ParseError::DecompressedTooLarge)
        ));
        assert!(read(128 * 1024).is_ok());
    }

    #[test]
    fn docx_table_cells_are_limited() {
        let row = tr("", &[(r#"<w:gridSpan w:val="63"/>"#, "")]);
        let rows = row.repeat(MAX_TABLE_CELLS / 63 + 1);
        let bytes = zip_bytes(&[(
            "word/document.xml",
            &document(&format!("<w:tbl>{rows}</w:tbl>")),
        )]);
        assert!(matches!(
            parse(&bytes, "c.docx"),
            Err(ParseError::DecompressedTooLarge)
        ));
    }

    /// The DOCX shapes the viewer draws: numbering, run formatting, a text box in a paragraph, and
    /// merged, many-paragraph, and nested-table cells.
    pub(crate) fn rich_docx() -> Vec<u8> {
        let body = r#"
<w:p><w:pPr><w:pStyle w:val="Heading1"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t xml:space="preserve"> Terms </w:t></w:r><w:r><w:rPr><w:i/></w:rPr><w:t>one</w:t></w:r></w:p>
<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>상위 😀</w:t></w:r></w:p>
<w:p><w:pPr><w:numPr><w:ilvl w:val="1"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">하위 </w:t></w:r><w:r><w:t>item</w:t></w:r></w:p>
<w:p><w:r><w:t>a</w:t><w:tab/><w:t>b</w:t><w:br/><w:t>c</w:t><w:cr/><w:t>&lt;d&gt;</w:t></w:r></w:p>
<w:p/>
<w:p><w:r><w:t xml:space="preserve">out </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:pict><w:txbxContent><w:p><w:pPr><w:numPr><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:rPr><w:i/></w:rPr><w:t>box</w:t></w:r></w:p><w:p><w:r><w:t>two</w:t></w:r></w:p></w:txbxContent></w:pict><w:t>after</w:t></w:r></w:p>
<w:tbl>
<w:tr><w:trPr><w:tblHeader/></w:trPr><w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr><w:p><w:r><w:t>wide</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>값</w:t></w:r></w:p></w:tc></w:tr>
<w:tr><w:tc><w:tcPr><w:vMerge w:val="restart"/></w:tcPr><w:p><w:r><w:t xml:space="preserve"> one </w:t></w:r></w:p><w:p/><w:p><w:r><w:t> </w:t></w:r></w:p><w:p><w:r><w:rPr><w:b/></w:rPr><w:t>two</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>in</w:t></w:r></w:p><w:tbl><w:tr><w:tc><w:p><w:r><w:t>n1</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>n2</w:t></w:r></w:p></w:tc></w:tr><w:tr><w:tc><w:p><w:r><w:t>n3</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/></w:tc><w:tc><w:p><w:r><w:t>x</w:t><w:tab/><w:t>y</w:t></w:r></w:p></w:tc></w:tr>
<w:tr><w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc><w:tc><w:p><w:r><w:t>last</w:t></w:r></w:p></w:tc><w:tc><w:p/></w:tc></w:tr>
</w:tbl>
<w:p><w:r><w:t>end</w:t></w:r></w:p>"#;
        zip_bytes(&[("word/document.xml", &document(body))])
    }

    #[test]
    fn rich_docx_index_text_is_frozen() {
        let (text, places) = index_text(&parse(&rich_docx(), "s.docx").unwrap());
        assert_eq!(text, "상위 😀\n하위 item\na\tb\nc\n<d>\nout after\nbox\ntwo\nwide\t값\nwide: one two; wide: in n1  n2   n3; 값: x\ty\nwide: one two; wide: last\nend");
        assert_eq!(places, ["Terms one"]);
    }

    proptest::proptest! {
        #[test]
        fn md_blocks_cover_the_index_text(parts in proptest::collection::vec(
            proptest::sample::select(vec![
                "\n", "\n\n", "  ", "    ", "# ", "## ", "- ", "3. ", "> ", "| a | b |\n|---|---|\n",
                "|", "**", "*", "`", "```\n", "<div>\n", "<b>", "![", "](x)", "[", "&nbsp;", "---\n",
                "  \n", "word", "가", "\u{1100}", "\u{1161}", "\u{11a8}", "😀", "e\u{301}",
            ]),
            0..60,
        )) {
            let (index, shown) = index_and_shown(parts.concat().as_bytes(), "p.md");
            proptest::prop_assert!(shown == index);
        }

        #[test]
        fn docx_blocks_cover_the_index_text(parts in proptest::collection::vec(
            (proptest::sample::select(vec![
                "", "", "", "w:p", "w:p", "w:r", "w:r", "w:tbl", "w:tr", "w:tc", "w:txbxContent",
                "/", "/", "/", "/",
            ]), proptest::sample::select(vec![
                "", " ", "word", " a ", "가", "\u{1100}", "\u{1161}", "\u{11a8}", "😀", "e\u{301}",
                "\u{3000}", "&amp;", "</w:t><w:tab/><w:t>", "</w:t><w:br/><w:t>",
                "</w:t><w:rPr><w:b/></w:rPr><w:t>", "</w:t><w:rPr><w:i w:val=\"0\"/></w:rPr><w:t>",
                "</w:t><w:pPr><w:pStyle w:val=\"Heading2\"/></w:pPr><w:t>",
                "</w:t><w:pPr><w:numPr><w:numId w:val=\"1\"/></w:numPr></w:pPr><w:t>",
                "</w:t><w:tcPr><w:gridSpan w:val=\"3\"/></w:tcPr><w:t>",
                "</w:t><w:footnoteReference w:id=\"1\"/><w:t>",
                "</w:t><w:footnoteReference w:id=\"2\"/><w:t>",
                "</w:t><w:txbxContent><w:tbl><w:tr><w:trPr><w:tblHeader/></w:trPr><w:tc><w:p><w:r><w:t>name</w:t></w:r></w:p></w:tc></w:tr><w:tr><w:tc><w:p><w:r><w:t>값</w:t></w:r></w:p></w:tc></w:tr></w:tbl></w:txbxContent><w:t>",
            ])),
            0..60,
        ), closed in proptest::bool::ANY) {
            let (mut xml, mut open) = (String::new(), Vec::new());
            for (tag, text) in parts {
                match tag {
                    "" => {}
                    "/" => xml.extend(open.pop().map(|t| format!("</{t}>"))),
                    _ => {
                        open.push(tag);
                        xml += &format!("<{tag}>");
                    }
                }
                xml += &format!("<w:t>{text}</w:t>");
            }
            if closed {
                xml.extend(open.iter().rev().map(|t| format!("</{t}>")));
                xml = document(&xml);
            }
            let notes = note("footnote", "1", "half\u{1100}") + &note("footnote", "2", "\u{1161}");
            let notes = format!("<w:footnotes>{notes}</w:footnotes>");
            let (added, shown) = added_and_shown(&zip_bytes(&[
                ("word/document.xml", &xml),
                ("word/footnotes.xml", &notes),
            ]));
            for word in added {
                proptest::prop_assert!(shown.contains(&word));
            }
        }

        /// Cells of a table: a text, the columns it covers, and its `w:vMerge`.
        #[test]
        fn docx_table_blocks_show_each_cell_once(
            rows in proptest::collection::vec((proptest::collection::vec((
                proptest::sample::select(vec!["", "가", "label", "7", "10 cm", "e\u{301}", "😀 x"]),
                1..3usize,
                proptest::sample::select(vec!["", "", "<w:vMerge/>", r#"<w:vMerge w:val="restart"/>"#]),
            ), 0..5), proptest::bool::ANY), 0..7),
            marked in 0..3usize,
            in_box in proptest::bool::ANY,
        ) {
            let mut own = String::new();
            let mut xml = String::new();
            for (i, (cells, deleted)) in rows.iter().enumerate() {
                let deleted = *deleted && i > 2;
                xml += "<w:tr><w:trPr>";
                xml += if i < marked { "<w:tblHeader/>" } else { "" };
                xml += if deleted { r#"<w:del w:id="1"/>"# } else { "" };
                xml += "</w:trPr>";
                for (text, span, merge) in cells {
                    xml += &format!(
                        r#"<w:tc><w:tcPr><w:gridSpan w:val="{span}"/>{merge}</w:tcPr>{}</w:tc>"#,
                        p(None, text),
                    );
                    if !deleted {
                        own.extend(text.nfc().filter(|c| !c.is_whitespace()));
                    }
                }
                xml += "</w:tr>";
            }
            let mut xml = format!("<w:tbl>{xml}</w:tbl>");
            if in_box {
                xml = anchor(&xml);
                own.insert_str(0, "ab");
            }
            let xml = document(&xml);
            let (added, shown) = added_and_shown(&zip_bytes(&[("word/document.xml", &xml)]));
            proptest::prop_assert_eq!(&shown, &own);
            for word in added {
                proptest::prop_assert!(shown.contains(&word));
            }
        }
    }

    /// The words of a DOCX's index text that no run covers, and the text of the runs without
    /// whitespace. The words are column names and merged values, which the blocks show in the cell
    /// they come from. Panics when runs overlap or are out of order.
    fn added_and_shown(file: &[u8]) -> (Vec<String>, String) {
        let (_d, path) = fixture(file, "p.docx");
        let (doc, layout) = ParserRegistry::new().parse_blocks(&path).unwrap();
        let units: Vec<Vec<char>> = doc.units.iter().map(|u| u.text.chars().collect()).collect();
        let mut runs = Vec::new();
        for block in layout.blocks {
            block.map_runs(|r| {
                runs.push((r.unit, r.start, r.end));
                None::<RunAt>
            });
        }
        let (mut shown, mut added) = (String::new(), Vec::new());
        for (unit, text) in units.iter().enumerate() {
            let mut at = 0;
            for &(_, start, end) in runs.iter().filter(|r| r.0 == unit) {
                assert!(at <= start && start < end, "runs in text order");
                added.push(text[at..start].iter().collect::<String>());
                shown.extend(&text[start..end]);
                at = end;
            }
            added.push(text[at..].iter().collect());
        }
        assert!(runs.is_sorted_by_key(|r| r.0));
        let solid = |s: &str| s.split_whitespace().collect::<String>();
        let word = |c: char| !c.is_whitespace() && !matches!(c, ';' | ':');
        let words = added.iter().flat_map(|a| a.split(|c| !word(c)));
        let words = words.filter(|w| !w.is_empty()).map(str::to_owned).collect();
        (words, solid(&shown))
    }

    /// The index text and the text of the blocks' runs, without whitespace.
    fn index_and_shown(file: &[u8], name: &str) -> (String, String) {
        let (_d, path) = fixture(file, name);
        let (doc, layout) = ParserRegistry::new().parse_blocks(&path).unwrap();
        let units: Vec<Vec<char>> = doc.units.iter().map(|u| u.text.chars().collect()).collect();
        let mut shown = String::new();
        for block in layout.blocks {
            block.map_runs(|r| {
                shown.extend(&units[r.unit][r.start..r.end]);
                None::<RunAt>
            });
        }
        let solid = |s: &str| s.split_whitespace().collect::<String>();
        (solid(&index_text(&doc).0), solid(&shown))
    }

    #[test]
    fn docx_corrupt_is_an_error() {
        let mut garbage = ZIP_MAGIC.to_vec();
        garbage.extend_from_slice(&[0xAB; 300]);
        assert!(parse(&garbage, "g.docx").is_err());

        let valid = zip_bytes(&[("word/document.xml", &document(&p(None, "x")))]);
        for cut in [valid.len() / 2, valid.len() - 10] {
            assert!(parse(&valid[..cut], "t.docx").is_err());
        }

        let bad_xml = zip_bytes(&[("word/document.xml", "<w:document><w:body></w:p>")]);
        assert!(matches!(parse(&bad_xml, "x.docx"), Err(ParseError::Xml(_))));

        let missing = zip_bytes(&[("other.xml", "<a/>")]);
        assert!(matches!(
            parse(&missing, "m.docx"),
            Err(ParseError::Corrupt(_))
        ));
    }

    #[test]
    fn docx_zip_bomb_is_rejected() {
        let big = document(&p(None, &"z".repeat(64 * 1024)));
        let bytes = zip_bytes(&[("word/document.xml", &big)]);
        assert!((bytes.len() as u64) < 4096, "fixture should compress well");
        let (_d, path) = fixture(&bytes, "b.docx");
        let parser = DocxParser {
            max_document_bytes: 4096,
            ..DocxParser::default()
        };
        assert!(matches!(
            parser.parse(&path),
            Err(ParseError::DecompressedTooLarge)
        ));
        let roomy = DocxParser {
            max_document_bytes: 1024 * 1024,
            ..DocxParser::default()
        };
        assert!(roomy.parse(&path).is_ok());
        assert_eq!(DocxParser::default().max_document_bytes, 128 << 20);
    }

    /// Counts the bytes read from a zip.
    struct Counted<'a>(Cursor<&'a [u8]>, &'a std::cell::Cell<usize>);

    impl Read for Counted<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = self.0.read(buf)?;
            self.1.set(self.1.get() + n);
            Ok(n)
        }
    }

    impl Seek for Counted<'_> {
        fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
            self.0.seek(to)
        }
    }

    #[test]
    fn docx_zip_bomb_is_not_inflated_past_the_limit() {
        // 8 MiB that the limit cuts at 64 KiB.
        let bytes = zip_bytes(&[("word/document.xml", &"z".repeat(8 << 20))]);
        let read = std::cell::Cell::new(0);
        let mut zip = ZipArchive::new(Counted(Cursor::new(&bytes), &read)).unwrap();
        read.set(0);
        let mut budget = u64::MAX;
        let result = read_entry(&mut zip, "word/document.xml", 64 << 10, &mut budget);
        assert!(matches!(result, Err(ParseError::DecompressedTooLarge)));
        // The zip crate reads through a buffer, which may hold the whole of a smaller file.
        assert!(
            read.get() < bytes.len(),
            "{} of {}",
            read.get(),
            bytes.len()
        );
    }

    #[test]
    fn file_over_cap_is_too_large() {
        let (_d, path) = fixture(b"", "huge.txt");
        File::options()
            .write(true)
            .open(path.as_path())
            .unwrap()
            .set_len(MAX_FILE_BYTES + 1)
            .unwrap();
        assert!(matches!(
            ParserRegistry::new().parse(&path),
            Err(ParseError::TooLarge)
        ));
    }

    /// An OLE file with one stream entry in its directory, in the third 512-byte sector.
    pub(crate) fn ole_file(stream: &str) -> Vec<u8> {
        let mut bytes = vec![0; 2048];
        bytes[..8].copy_from_slice(OLE_MAGIC);
        for (at, name) in [(1024, "Root Entry"), (1024 + 128, stream)] {
            let name: Vec<u8> = name
                .encode_utf16()
                .chain([0])
                .flat_map(u16::to_le_bytes)
                .collect();
            bytes[at..at + name.len()].copy_from_slice(&name);
            bytes[at + 64] = name.len() as u8;
        }
        bytes
    }

    #[test]
    fn an_old_word_file_named_docx_is_not_called_encrypted() {
        let old = ole_file("WordDocument");
        assert!(matches!(
            parse(&old, "old.docx"),
            Err(ParseError::OldFormat)
        ));
        let mut wrong_length = old.clone();
        wrong_length[1024 + 128 + 64] = 24;
        for (what, bytes) in [
            ("encrypted", ole_file("EncryptedPackage")),
            ("a longer name", ole_file("WordDocument2")),
            ("another old format", ole_file("Workbook")),
            ("cut inside the entry", old[..1024 + 128 + 64].to_vec()),
            ("cut before the directory", old[..1024].to_vec()),
            ("header alone", old[..512].to_vec()),
            ("wrong length field", wrong_length),
        ] {
            assert!(
                matches!(parse(&bytes, "a.docx"), Err(ParseError::Encrypted)),
                "{what}"
            );
        }
    }

    #[test]
    fn registry_dispatch() {
        assert!(matches!(
            parse(b"plain text", "fake.docx"),
            Err(ParseError::MagicMismatch)
        ));
        let ole = [OLE_MAGIC, &[0; 64]].concat();
        assert!(matches!(
            parse(&ole, "locked.docx"),
            Err(ParseError::Encrypted)
        ));
        assert!(matches!(
            parse(OLE_MAGIC, "bare.docx"),
            Err(ParseError::Encrypted)
        ));
        assert!(matches!(
            parse(b"PK", "short.docx"),
            Err(ParseError::MagicMismatch)
        ));
        assert!(matches!(
            parse(b"x", "a.pdfx"),
            Err(ParseError::UnsupportedType)
        ));
        assert!(matches!(
            parse(b"x", "noext"),
            Err(ParseError::UnsupportedType)
        ));
        let doc = parse(b"upper", "UP.TXT").unwrap();
        assert!(units(&doc) == vec![line(1, "upper")]);
    }
}
