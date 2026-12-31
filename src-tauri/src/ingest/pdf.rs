// SPDX-License-Identifier: GPL-3.0-or-later
//! Turns a PDF into a `ParsedDocument` through PDFium, with per-word spans, scan detection,
//! and table pages in layout order; OCRs one scanned page at a time for the OCR queue.
//! Synchronous on purpose, because callers run it on worker threads.

use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use pdfium_render::prelude::*;

use super::error::ParseError;
use super::layout;
use super::ocr::{OcrEngine, OcrLang};
use super::parser::{
    non_ws, read_capped, DocKind, DocMeta, Locator, PageImage, PageInfo, PageOcr, ParsedDocument,
    Parser, Span, TextUnit,
};
use crate::security::paths::ScopedPath;

pub const PDF_MAGIC: &[u8] = b"%PDF-";

/// A page with fewer non-whitespace chars than this is treated as a scan.
pub const MIN_TEXT_CHARS: usize = 30;
/// A 40-char line of 8 pt text covers about 0.15% of an A4 page; below 0.1% only a footer-sized string remains.
pub const MIN_TEXT_AREA_RATIO: f32 = 0.001;
/// Share of unreadable characters from which a page's text layer is broken. In 2,170 pages of
/// public PDFs, the highest share on a mostly readable page was 16% (ADR-114).
const MIN_UNREADABLE_SHARE: f32 = 0.2;
/// A table needs at least this many horizontal and this many vertical rules.
pub const MIN_GRID_LINES: usize = 3;
/// A rule must span this fraction of the page width (horizontal) or height (vertical).
const MIN_RULE_FRACTION: f32 = 0.05;
/// Pages are rendered this wide for OCR...
const OCR_TARGET_WIDTH: f32 = 2000.0;
/// ...but never with more pixels than this (a 2000 px A4 page is about 5.7 MP).
const OCR_MAX_PIXELS: f32 = 12_000_000.0;

// PDFium's bindings are process-global. A second bind fails, so every parser shares one.
static PDFIUM: OnceLock<Pdfium> = OnceLock::new();
static BIND: Mutex<()> = Mutex::new(());

pub struct PdfParser {
    pdfium: &'static Pdfium,
    ocr: Arc<dyn OcrEngine>,
    pub langs: Vec<OcrLang>,
}

/// The process-wide PDFium, bound from `library` on first use; later calls ignore `library`.
pub fn pdfium(library: &Path) -> Result<&'static Pdfium, ParseError> {
    if let Some(p) = PDFIUM.get() {
        return Ok(p);
    }
    let _guard = BIND.lock().map_err(|_| ParseError::PdfiumUnavailable)?;
    match PDFIUM.get() {
        Some(p) => Ok(p),
        None => {
            let bindings = Pdfium::bind_to_library(library)?;
            Ok(PDFIUM.get_or_init(|| Pdfium::new(bindings)))
        }
    }
}

impl PdfParser {
    /// Binds PDFium from `library` on first use; later calls reuse that binding and ignore `library`.
    pub fn new(library: &Path, ocr: Arc<dyn OcrEngine>) -> Result<Self, ParseError> {
        let pdfium = pdfium(library)?;
        Ok(Self {
            pdfium,
            ocr,
            langs: vec![OcrLang::KoKr, OcrLang::EnUs],
        })
    }
}

impl Parser for PdfParser {
    fn supports(&self, ext: &str) -> bool {
        ext == "pdf"
    }

    fn parse(&self, path: &ScopedPath) -> Result<ParsedDocument, ParseError> {
        let (bytes, meta) = read_capped(path)?;
        let mut doc = self.parse_bytes(bytes)?;
        doc.meta.created = meta.created;
        doc.meta.modified = meta.modified;
        Ok(doc)
    }

    fn ocr_page(&self, path: &ScopedPath, number: u32) -> Result<PageOcr, ParseError> {
        self.ocr_bytes(read_capped(path)?.0, number)
    }
}

impl PdfParser {
    /// Everything but OCR, from the file's bytes. The dates in `meta` are left empty.
    pub fn parse_bytes(&self, bytes: Vec<u8>) -> Result<ParsedDocument, ParseError> {
        let doc = self.pdfium.load_pdf_from_byte_vec(bytes, None)?;
        let mut meta = DocMeta {
            title: None,
            created: None,
            modified: None,
        };
        meta.title = doc
            .metadata()
            .get(PdfDocumentMetadataTagType::Title)
            .map(|t| t.value().trim().to_owned())
            .filter(|t| !t.is_empty());

        let mut units = Vec::new();
        let mut pages = Vec::new();
        for (i, page) in doc.pages().iter().enumerate() {
            let number = u32::try_from(i + 1).unwrap_or(u32::MAX);
            let (w, h) = (page.width().value, page.height().value);
            let (mut text, mut spans) = text_layer(&page)?;
            let needs_ocr = needs_ocr(&text, &spans);
            let has_tables = has_grid(&page, w, h);
            if has_tables && !needs_ocr {
                let a = layout::arrange(layout::words_to_lines(&text, &spans));
                (text, spans) = (a.text, a.spans);
            }
            pages.push(PageInfo {
                number,
                needs_ocr,
                has_tables,
            });
            if !text.trim().is_empty() {
                units.push(TextUnit {
                    locator: Locator::Page(number),
                    text,
                    spans,
                });
            }
        }
        Ok(ParsedDocument {
            kind: DocKind::Pdf,
            units,
            meta,
            pages,
        })
    }

    /// OCR of one page, 1-based.
    pub fn ocr_bytes(&self, bytes: Vec<u8>, number: u32) -> Result<PageOcr, ParseError> {
        self.render_bytes(bytes, number)?
            .read(&*self.ocr, &self.langs, Locator::Page(number))
    }

    /// One page, 1-based, drawn for OCR.
    // shortcut: takes the whole PDF for each page, 4 to 10% of a page's time on a 114 MB scan; keep the bytes in the helper if OCR gets several times faster (ADR-142).
    pub fn render_bytes(&self, bytes: Vec<u8>, number: u32) -> Result<PageImage, ParseError> {
        let doc = self.pdfium.load_pdf_from_byte_vec(bytes, None)?;
        let index = number
            .checked_sub(1)
            .and_then(|i| PdfPageIndex::try_from(i).ok())
            .ok_or(ParseError::Corrupt("PDF page out of range"))?;
        let page = doc.pages().get(index)?;
        let (w, h) = (page.width().value, page.height().value);
        let (text, _) = text_layer(&page)?;
        Ok(PageImage {
            image: render(&page, w, h)?,
            // Any text that OCR finds is better than a broken layer, however long.
            layer_chars: if broken(&text) {
                0
            } else {
                u32::try_from(non_ws(&text)).unwrap_or(u32::MAX)
            },
            grid: has_grid(&page, w, h),
        })
    }
}

fn needs_ocr(text: &str, spans: &[Span]) -> bool {
    let area: f32 = spans
        .iter()
        .map(|s| (s.bbox[2] - s.bbox[0]) * (s.bbox[3] - s.bbox[1]))
        .sum();
    non_ws(text) < MIN_TEXT_CHARS || area < MIN_TEXT_AREA_RATIO || broken(text)
}

/// The page's font maps its glyphs to no real characters, though the page itself looks right.
/// PDFium's own mapping-error flag is no sign of it: fonts whose text reads fine set it on every
/// character. Neither are private-use characters, which symbol fonts give on readable pages.
fn broken(text: &str) -> bool {
    // U+0002 is PDFium's hyphen at the end of a line.
    let unreadable = |c: &char| {
        (c.is_control() && !c.is_whitespace() && *c != '\u{2}') || *c == char::REPLACEMENT_CHARACTER
    };
    let n = text.chars().filter(unreadable).count();
    n > 0 && n as f32 >= MIN_UNREADABLE_SHARE * non_ws(text) as f32
}

/// The page as displayed: its crop box in PDF user space and its /Rotate.
#[derive(Clone, Copy)]
struct Frame {
    left: f32,
    bottom: f32,
    right: f32,
    top: f32,
    rotation: PdfPageRenderRotation,
}

impl Frame {
    /// The crop box, else the media box, else `(0, 0)` with the page's unrotated size.
    fn of(page: &PdfPage) -> Self {
        let rotation = page.rotation().unwrap_or(PdfPageRenderRotation::None);
        let b = page.boundaries();
        let r = b.crop().or_else(|_| b.media()).map(|x| x.bounds);
        let (left, bottom, right, top) = match r {
            Ok(r) => (
                r.left().value,
                r.bottom().value,
                r.right().value,
                r.top().value,
            ),
            Err(_) => {
                let (w, h) = (page.width().value, page.height().value);
                match rotation {
                    PdfPageRenderRotation::Degrees90 | PdfPageRenderRotation::Degrees270 => {
                        (0.0, 0.0, h, w)
                    }
                    _ => (0.0, 0.0, w, h),
                }
            }
        };
        Self {
            left,
            bottom,
            right,
            top,
            rotation,
        }
    }
}

/// Converts a rect in PDF user space (bottom-left origin) to `[x0, y0, x1, y1]` normalized to
/// the page as displayed: crop-box relative, top-left origin, /Rotate applied clockwise.
/// OCR boxes come from a render of the displayed page, so both land in the same frame.
fn normalize(r: &PdfRect, f: &Frame) -> [f32; 4] {
    let (w, h) = (
        (f.right - f.left).max(f32::MIN_POSITIVE),
        (f.top - f.bottom).max(f32::MIN_POSITIVE),
    );
    let u = [
        (r.left().value - f.left) / w,
        (r.right().value - f.left) / w,
    ];
    let v = [(f.top - r.top().value) / h, (f.top - r.bottom().value) / h];
    let (x, y) = match f.rotation {
        PdfPageRenderRotation::None => (u, v),
        PdfPageRenderRotation::Degrees90 => ([1.0 - v[1], 1.0 - v[0]], u),
        PdfPageRenderRotation::Degrees180 => ([1.0 - u[1], 1.0 - u[0]], [1.0 - v[1], 1.0 - v[0]]),
        PdfPageRenderRotation::Degrees270 => (v, [1.0 - u[1], 1.0 - u[0]]),
    };
    [x[0], y[0], x[1], y[1]].map(|v| v.clamp(0.0, 1.0))
}

/// The page's text with `\r\n` folded to `\n`, and one span per maximal non-whitespace run.
fn text_layer(page: &PdfPage) -> Result<(String, Vec<Span>), ParseError> {
    let frame = Frame::of(page);
    let page_text = page.text()?;
    let page_chars = page_text.chars();
    let chars: Vec<_> = page_chars
        .iter()
        .filter_map(|c| Some((c.unicode_char()?, c)))
        .collect();

    let mut text = String::new();
    let mut spans = Vec::new();
    let mut n = 0u32;
    let mut word: Option<(u32, Option<[f32; 4]>)> = None;
    let mut close = |word: &mut Option<(u32, Option<[f32; 4]>)>, end: u32| {
        if let Some((start, Some(bbox))) = word.take() {
            spans.push(Span {
                char_start: start,
                char_end: end,
                bbox,
            });
        }
    };
    for (i, (ch, c)) in chars.iter().enumerate() {
        let ch = match ch {
            '\r' if chars.get(i + 1).is_some_and(|(next, _)| *next == '\n') => continue,
            '\r' => '\n',
            ch => *ch,
        };
        if ch.is_whitespace() {
            close(&mut word, n);
        } else {
            let start = word.get_or_insert((n, None));
            if let Ok(r) = c.tight_bounds() {
                let b = normalize(&r, &frame);
                start.1 = Some(match start.1 {
                    Some(a) => [
                        a[0].min(b[0]),
                        a[1].min(b[1]),
                        a[2].max(b[2]),
                        a[3].max(b[3]),
                    ],
                    None => b,
                });
            }
        }
        text.push(ch);
        n += 1;
    }
    close(&mut word, n);
    Ok((text, spans))
}

/// At least `MIN_GRID_LINES` long horizontal and vertical rules among the page's path objects.
// shortcut: skips form XObjects, which mostly hold figures, so a ruled table inside one is missed; walk them once `arrange` leaves two-column text alone (ADR-143).
fn has_grid(page: &PdfPage, w: f32, h: f32) -> bool {
    let (mut horizontal, mut vertical) = (0, 0);
    for object in page.objects().iter() {
        let Some(path) = object.as_path_object() else {
            continue;
        };
        let segments = match path.matrix() {
            Ok(m) => path.segments().transform(m),
            Err(_) => path.segments(),
        };
        let mut start = (0.0, 0.0);
        let mut prev = (0.0, 0.0);
        let mut rule = |a: (f32, f32), b: (f32, f32)| {
            let (dx, dy) = ((b.0 - a.0).abs(), (b.1 - a.1).abs());
            if dy < 1.0 && dx > w * MIN_RULE_FRACTION {
                horizontal += 1;
            } else if dx < 1.0 && dy > h * MIN_RULE_FRACTION {
                vertical += 1;
            }
        };
        for seg in segments.iter() {
            let p = (seg.x().value, seg.y().value);
            match seg.segment_type() {
                PdfPathSegmentType::MoveTo => start = p,
                PdfPathSegmentType::LineTo => rule(prev, p),
                _ => {}
            }
            if seg.is_close() {
                rule(p, start);
            }
            prev = p;
        }
    }
    horizontal >= MIN_GRID_LINES && vertical >= MIN_GRID_LINES
}

/// Renders the page into memory, about `OCR_TARGET_WIDTH` wide and at most `OCR_MAX_PIXELS`.
fn render(page: &PdfPage, w: f32, h: f32) -> Result<image::RgbaImage, ParseError> {
    if !(w > 0.0 && h > 0.0) {
        return Err(ParseError::Corrupt("PDF page has no size"));
    }
    let (mut pw, mut ph) = (OCR_TARGET_WIDTH, OCR_TARGET_WIDTH * h / w);
    if pw * ph > OCR_MAX_PIXELS {
        let k = (OCR_MAX_PIXELS / (pw * ph)).sqrt();
        (pw, ph) = (pw * k, ph * k);
    }
    let config = PdfRenderConfig::new().set_target_size(pw.max(1.0) as i32, ph.max(1.0) as i32);
    Ok(page.render_with_config(&config)?.as_image()?.into_rgba8())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::ingest::ocr::NoopOcr;
    use crate::ingest::parser::tests::fixture;
    use crate::ingest::parser::ParserRegistry;

    pub(crate) const DYLIB: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/vendor/pdfium/lib/libpdfium.dylib"
    );
    const LINE: &str = "The quick brown fox jumps over the lazy dog";

    pub(crate) fn parser(ocr: Arc<dyn OcrEngine>) -> PdfParser {
        assert!(Path::new(DYLIB).exists(), "run scripts/fetch-pdfium.sh");
        PdfParser::new(Path::new(DYLIB), ocr).unwrap()
    }

    fn pt(v: f32) -> PdfPoints {
        PdfPoints::new(v)
    }

    pub(crate) type PageFn<'a> = dyn Fn(&mut PdfDocument, &mut PdfPage) + 'a;

    /// One A4 page per closure call; returns the saved PDF bytes.
    pub(crate) fn build(pages: &[&PageFn]) -> Vec<u8> {
        let pdfium = parser(Arc::new(NoopOcr)).pdfium;
        let mut doc = pdfium.create_new_pdf().unwrap();
        for f in pages {
            let mut page = doc
                .pages_mut()
                .create_page_at_end(PdfPagePaperSize::a4())
                .unwrap();
            f(&mut doc, &mut page);
        }
        doc.save_to_bytes().unwrap()
    }

    pub(crate) fn text(
        doc: &mut PdfDocument,
        page: &mut PdfPage,
        x: f32,
        y: f32,
        s: &str,
        size: f32,
    ) {
        let font = doc.fonts_mut().helvetica();
        page.objects_mut()
            .create_text_object(pt(x), pt(y), s, font, pt(size))
            .unwrap();
    }

    fn three_pages() -> Vec<u8> {
        build(&[
            &|d, p| text(d, p, 72.0, 760.0, &format!("Page one. {LINE}"), 12.0),
            &|d, p| {
                text(d, p, 72.0, 760.0, &format!("Page two. {LINE}"), 12.0);
                text(d, p, 100.0, 600.0, "Quartz", 24.0);
            },
            // One 40-char line of 10 pt text must not look like a scan.
            &|d, p| text(d, p, 72.0, 760.0, &LINE[..40], 10.0),
        ])
    }

    fn parse_with(bytes: &[u8], ocr: Arc<dyn OcrEngine>) -> ParsedDocument {
        let (_d, path) = fixture(bytes, "doc.pdf");
        ParserRegistry::new()
            .with_parser(Some(PDF_MAGIC), parser(ocr))
            .parse(&path)
            .unwrap()
    }

    fn slice(text: &str, s: &Span) -> String {
        text.chars()
            .skip(s.char_start as usize)
            .take((s.char_end - s.char_start) as usize)
            .collect()
    }

    #[test]
    fn pdf_text_layer_pages_and_word_spans() {
        let doc = parse_with(&three_pages(), Arc::new(NoopOcr));
        assert!(doc.kind == DocKind::Pdf);
        let locators: Vec<_> = doc.units.iter().map(|u| u.locator.clone()).collect();
        assert!(locators == [Locator::Page(1), Locator::Page(2), Locator::Page(3)]);
        assert!(doc.units[0].text.contains("Page one. The quick brown fox"));
        assert_eq!(doc.pages.len(), 3);
        assert!(doc.pages.iter().all(|p| !p.needs_ocr && !p.has_tables));
        assert_eq!(doc.pages[1].number, 2);

        let unit = &doc.units[1];
        assert!(!unit.text.contains('\r'));
        let word: Vec<_> = unit
            .spans
            .iter()
            .filter(|s| slice(&unit.text, s) == "Quartz")
            .collect();
        assert_eq!(word.len(), 1);
        // Placed at x = 100 pt, baseline y = 600 pt, 24 pt Helvetica (about 72 pt wide), on 595 x 842 pt.
        let [x0, y0, x1, y1] = word[0].bbox;
        assert!((0.16..0.18).contains(&x0), "x0 {x0}");
        assert!((0.27..0.31).contains(&x1), "x1 {x1}");
        assert!((0.26..0.29).contains(&y1), "y1 {y1}");
        assert!((0.24..y1).contains(&y0), "y0 {y0}");
        for unit in &doc.units {
            assert!(unit
                .spans
                .iter()
                .all(|s| s.char_end <= unit.text.chars().count() as u32));
        }
    }

    #[test]
    fn normalize_maps_user_space_to_the_displayed_page() {
        // A 100 x 200 pt crop box at (50, 20); the rect covers u 0.1..0.3, v 0.25..0.5 unrotated.
        let r = PdfRect::new_from_values(120.0, 60.0, 170.0, 80.0);
        let at = |rotation| {
            let f = Frame {
                left: 50.0,
                bottom: 20.0,
                right: 150.0,
                top: 220.0,
                rotation,
            };
            normalize(&r, &f).map(|v| (v * 100.0).round() / 100.0)
        };
        use PdfPageRenderRotation as R;
        assert_eq!(at(R::None), [0.1, 0.25, 0.3, 0.5]);
        assert_eq!(at(R::Degrees90), [0.5, 0.1, 0.75, 0.3]);
        assert_eq!(at(R::Degrees180), [0.7, 0.5, 0.9, 0.75]);
        assert_eq!(at(R::Degrees270), [0.25, 0.7, 0.5, 0.9]);
        let outside = PdfRect::new_from_values(0.0, 0.0, 500.0, 500.0);
        let f = Frame {
            left: 50.0,
            bottom: 20.0,
            right: 150.0,
            top: 220.0,
            rotation: R::None,
        };
        assert_eq!(normalize(&outside, &f), [0.0, 0.0, 1.0, 1.0]);
    }

    /// Bounding box of the dark pixels, normalized to the image.
    fn ink(img: &image::RgbaImage) -> [f32; 4] {
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
        for (x, y, p) in img.enumerate_pixels() {
            if p[0] < 128 {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
            }
        }
        let (w, h) = (img.width() as f32, img.height() as f32);
        [x0 as f32 / w, y0 as f32 / h, x1 as f32 / w, y1 as f32 / h]
    }

    #[test]
    fn text_spans_sit_where_pdfium_draws_them_on_rotated_and_cropped_pages() {
        use PdfPageRenderRotation as R;
        for rotation in [R::None, R::Degrees90, R::Degrees180, R::Degrees270] {
            for crop in [
                None,
                Some(PdfRect::new_from_values(300.0, 40.0, 820.0, 500.0)),
            ] {
                let bytes = build(&[&|d, p| {
                    text(d, p, 100.0, 600.0, "Quartz", 24.0);
                    if let Some(c) = crop {
                        p.boundaries_mut().set_crop(c).unwrap();
                    }
                    p.set_rotation(rotation);
                }]);
                let doc = parse_with(&bytes, Arc::new(NoopOcr));
                let b = doc.units[0].spans[0].bbox;
                let pdfium = parser(Arc::new(NoopOcr)).pdfium;
                let pdf = pdfium.load_pdf_from_byte_vec(bytes, None).unwrap();
                let page = pdf.pages().get(0).unwrap();
                let drawn = ink(&render(&page, page.width().value, page.height().value).unwrap());
                for i in 0..4 {
                    assert!(
                        (b[i] - drawn[i]).abs() < 0.01,
                        "{rotation:?} crop {crop:?}: span {b:?} drawn {drawn:?}"
                    );
                }
            }
        }
    }

    /// Page 1 of the synthetic contract: a title and eight numbered clauses, pre-wrapped.
    pub(crate) const CONTRACT_PAGE_1: &[&[&str]] = &[
        &["SERVICE AGREEMENT"],
        &[
            "1. Parties. This agreement is made between Alder Systems Ltd. (the Provider) and",
            "Birch Media Co. (the Client), each a party and together the parties, as of the",
            "effective date written on the signature page of this agreement.",
        ],
        &[
            "2. Services. The Provider will host, monitor, and maintain the archive platform",
            "described in Schedule A, apply security patches within ten business days of their",
            "release, and keep a written record of every change made to the production systems",
            "for the whole term of this agreement and twelve months after it ends.",
        ],
        &[
            "3. Fees and Payment. The Client will pay the monthly fee in Schedule A within",
            "thirty days of each invoice. Late amounts carry interest at one percent per month",
            "from the due date until paid. Fees are fixed for the first year and may then rise",
            "by no more than the published consumer price index for the previous year.",
        ],
        &[
            "4. Term. This agreement starts on the effective date and runs for two years. It",
            "renews for further one-year terms unless either party gives written notice at",
            "least ninety days before the end of the current term.",
        ],
        &[
            "5. Confidentiality. Each party will keep the other party's confidential records",
            "secret, use them only to perform this agreement, and share them only with staff",
            "and advisers who need them and are bound by duties of confidence at least as",
            "strict as these. This clause survives the end of the agreement by five years.",
        ],
        &[
            "6. Liability. Neither party is liable for indirect or consequential loss. Each",
            "party's total liability in any contract year is capped at the fees paid in that",
            "year, except for breach of confidentiality, fraud, or death or personal injury",
            "caused by negligence, which are not limited by this agreement in any way.",
        ],
        &[
            "7. Termination. Either party may end this agreement with sixty days written",
            "notice if the other party commits a material breach and fails to cure it within",
            "thirty days of receiving notice describing the breach in reasonable detail.",
        ],
        &[
            "8. Governing Law. This agreement is governed by the laws of the place where the",
            "Provider is registered, and its courts have exclusive jurisdiction over disputes.",
        ],
    ];

    /// Page 2, landscape, scanned sideways and stored with /Rotate 90.
    pub(crate) const CONTRACT_PAGE_2: &[&[&str]] = &[
        &["SCHEDULE A - PAYMENT TERMS"],
        &[
            "A1. Monthly fee. The fee for the archive platform is fixed per calendar month and is",
            "invoiced on the first business day of each month, in advance, by electronic mail.",
        ],
        &[
            "A2. Service credits. If availability in a month falls below the agreed level, the",
            "Provider credits five percent of that month's fee for each full hour of shortfall.",
        ],
    ];

    /// Draws `paras` from the top left of `page`: a 16 pt title, then 10 pt lines.
    fn draw_paragraphs(d: &mut PdfDocument, p: &mut PdfPage, paras: &[&[&str]]) {
        let mut y = p.height().value - 70.0;
        for (i, para) in paras.iter().enumerate() {
            let size = if i == 0 { 16.0 } else { 10.0 };
            for line in *para {
                text(d, p, 60.0, y, line, size);
                y -= size * 1.45;
            }
            y -= 9.0;
        }
    }

    /// Renders `page` of a one-page `bytes` at `px` wide, like a 200 dpi scanner would.
    fn scan(bytes: Vec<u8>, px: u16) -> image::RgbaImage {
        let pdfium = parser(Arc::new(NoopOcr)).pdfium;
        let doc = pdfium.load_pdf_from_byte_vec(bytes, None).unwrap();
        let page = doc.pages().get(0).unwrap();
        let config = PdfRenderConfig::new().set_target_width(px.into());
        let img = page
            .render_with_config(&config)
            .unwrap()
            .as_image()
            .unwrap()
            .into_rgba8();
        img
    }

    /// The text lines of a one-page `bytes` with their boxes, normalized to the page.
    fn drawn_lines(bytes: &[u8]) -> Vec<crate::ingest::ocr::OcrLine> {
        let doc = parse_with(bytes, Arc::new(NoopOcr));
        let unit = &doc.units[0];
        // words_to_lines splits a row at a wide gap after a clause number; a drawn line is the row.
        let mut rows: Vec<crate::ingest::ocr::OcrLine> = Vec::new();
        for l in layout::words_to_lines(&unit.text, &unit.spans) {
            let cy = (l.bbox[1] + l.bbox[3]) / 2.0;
            match rows.iter_mut().find(|r| r.bbox[1] <= cy && cy <= r.bbox[3]) {
                Some(r) => {
                    r.text = format!("{} {}", r.text, l.text);
                    r.bbox = [
                        r.bbox[0].min(l.bbox[0]),
                        r.bbox[1].min(l.bbox[1]),
                        r.bbox[2].max(l.bbox[2]),
                        r.bbox[3].max(l.bbox[3]),
                    ];
                }
                None => rows.push(l),
            }
        }
        rows
    }

    /// A two-page image-only contract, the way a scanner makes one, and per page the lines
    /// as drawn on the page as displayed. Page 2 is a landscape page stored portrait with
    /// /Rotate 90, so its image is turned a quarter counter-clockwise.
    pub(crate) fn scanned_contract() -> (Vec<u8>, [Vec<crate::ingest::ocr::OcrLine>; 2]) {
        let page = |paras: &'static [&'static [&'static str]], landscape: bool| {
            let pdfium = parser(Arc::new(NoopOcr)).pdfium;
            let mut doc = pdfium.create_new_pdf().unwrap();
            let size = PdfPagePaperSize::a4();
            let size = if landscape { size.landscape() } else { size };
            let mut p = doc.pages_mut().create_page_at_end(size).unwrap();
            draw_paragraphs(&mut doc, &mut p, paras);
            drop(p);
            doc.save_to_bytes().unwrap()
        };
        let (one, two) = (page(CONTRACT_PAGE_1, false), page(CONTRACT_PAGE_2, true));
        let lines = [drawn_lines(&one), drawn_lines(&two)];
        let images = [
            scan(one, 1654),
            image::imageops::rotate270(&scan(two, 2339)),
        ];
        let pdfium = parser(Arc::new(NoopOcr)).pdfium;
        let mut doc = pdfium.create_new_pdf().unwrap();
        for (i, img) in images.iter().enumerate() {
            let mut p = doc
                .pages_mut()
                .create_page_at_end(PdfPagePaperSize::a4())
                .unwrap();
            let dynamic = image::DynamicImage::ImageRgba8(img.clone());
            let (w, h) = (p.width(), p.height());
            p.objects_mut()
                .create_image_object(pt(0.0), pt(0.0), &dynamic, Some(w), Some(h))
                .unwrap();
            if i == 1 {
                p.set_rotation(PdfPageRenderRotation::Degrees90);
            }
        }
        (doc.save_to_bytes().unwrap(), lines)
    }

    pub(crate) fn image_page(page: &mut PdfPage, img: &image::RgbaImage) {
        let dynamic = image::DynamicImage::ImageRgba8(img.clone());
        let w = page.width().value - 40.0;
        let h = w * img.height() as f32 / img.width() as f32;
        page.objects_mut()
            .create_image_object(pt(20.0), pt(500.0), &dynamic, Some(pt(w)), Some(pt(h)))
            .unwrap();
    }

    #[test]
    fn pdf_scanned_page_needs_ocr() {
        let gray = image::RgbaImage::from_pixel(200, 100, image::Rgba([180, 180, 180, 255]));
        let bytes = build(&[&|_, p| image_page(p, &gray)]);
        let doc = parse_with(&bytes, Arc::new(NoopOcr));
        assert!(doc.units.is_empty());
        assert!(
            doc.pages
                == [PageInfo {
                    number: 1,
                    needs_ocr: true,
                    has_tables: false
                }]
        );
    }

    struct FailingOcr;
    impl OcrEngine for FailingOcr {
        fn recognize(
            &self,
            _: &image::RgbaImage,
            _: &[OcrLang],
        ) -> Result<Vec<crate::ingest::ocr::OcrLine>, crate::ingest::error::OcrError> {
            Err(crate::ingest::error::OcrError::Engine("test"))
        }
    }

    #[test]
    fn pdf_parse_never_runs_ocr_and_a_page_failure_is_that_page_only() {
        let gray = image::RgbaImage::from_pixel(200, 100, image::Rgba([180, 180, 180, 255]));
        let bytes = build(&[&|_, p| image_page(p, &gray)]);
        let doc = parse_with(&bytes, Arc::new(FailingOcr));
        assert!(doc.units.is_empty());
        assert!(doc.pages.len() == 1 && doc.pages[0].needs_ocr);
        let (_d, path) = fixture(&bytes, "doc.pdf");
        let p = parser(Arc::new(FailingOcr));
        assert!(matches!(p.ocr_page(&path, 1), Err(ParseError::Ocr(_))));
        assert!(matches!(p.ocr_page(&path, 2), Err(ParseError::Pdfium(_))));
        assert!(matches!(p.ocr_page(&path, 0), Err(ParseError::Corrupt(_))));
    }

    #[test]
    fn pdf_grid_lines_set_has_tables() {
        let bytes = build(&[&|d, p| {
            text(
                d,
                p,
                80.0,
                760.0,
                "Quarterly figures by region and product",
                12.0,
            );
            for i in 0..5 {
                let o = 100.0 * i as f32;
                let black = PdfColor::BLACK;
                let objs = p.objects_mut();
                objs.create_path_object_line(
                    pt(80.0),
                    pt(700.0 - o),
                    pt(480.0),
                    pt(700.0 - o),
                    black,
                    pt(1.0),
                )
                .unwrap();
                objs.create_path_object_line(
                    pt(80.0 + o),
                    pt(300.0),
                    pt(80.0 + o),
                    pt(700.0),
                    black,
                    pt(1.0),
                )
                .unwrap();
            }
            cells(d, p, 90.0, 640.0, 100.0, 100.0, 12.0);
        }]);
        let doc = parse_with(&bytes, Arc::new(NoopOcr));
        assert!(doc.pages[0].has_tables && !doc.pages[0].needs_ocr);
        let text = &doc.units[0].text;
        assert!(text.starts_with("Quarterly figures by region and product\n"));
        assert!(text.contains("\nRegion: North; Spring: 120; Summer: 135; Total: 255\n"));
        assert!(text.ends_with("\nRegion: South; Spring: 98; Summer: 110; Total: 208"));
    }

    const CELLS: [[&str; 4]; 3] = [
        ["Region", "Spring", "Summer", "Total"],
        ["North", "120", "135", "255"],
        ["South", "98", "110", "208"],
    ];

    /// `CELLS` with its first cell at (x, y) points, columns `dx` and rows `dy` apart.
    fn cells(d: &mut PdfDocument, p: &mut PdfPage, x: f32, y: f32, dx: f32, dy: f32, size: f32) {
        for (r, row) in CELLS.iter().enumerate() {
            for (c, cell) in row.iter().enumerate() {
                text(d, p, x + dx * c as f32, y - dy * r as f32, cell, size);
            }
        }
    }

    #[test]
    fn pdf_garbage_is_an_error() {
        let (_d, path) = fixture(b"%PDF-1.7\n garbage", "g.pdf");
        assert!(parser(Arc::new(NoopOcr)).parse(&path).is_err());
        let (_d, path) = fixture(b"not a pdf", "n.pdf");
        let registry =
            ParserRegistry::new().with_parser(Some(PDF_MAGIC), parser(Arc::new(NoopOcr)));
        assert!(matches!(
            registry.parse(&path),
            Err(ParseError::MagicMismatch)
        ));
    }

    /// "Hello <APP_NAME> 2026" in 48 pt Helvetica, rendered by PDFium.
    pub(crate) fn hello_text() -> String {
        format!("Hello {} 2026", crate::brand::APP_NAME)
    }

    /// One A4 page of `(x, y, text, size)` items, rendered as OCR renders it.
    pub(crate) fn page_image(items: &[(f32, f32, &str, f32)]) -> image::RgbaImage {
        let bytes = build(&[&|d, p| {
            for (x, y, s, size) in items {
                text(d, p, *x, *y, s, *size);
            }
        }]);
        let pdfium = parser(Arc::new(NoopOcr)).pdfium;
        let doc = pdfium.load_pdf_from_byte_vec(bytes, None).unwrap();
        let page = doc.pages().get(0).unwrap();
        render(&page, page.width().value, page.height().value).unwrap()
    }

    pub(crate) fn hello_image() -> image::RgbaImage {
        let bytes = build(&[&|d, p| text(d, p, 40.0, 700.0, &hello_text(), 48.0)]);
        let pdfium = parser(Arc::new(NoopOcr)).pdfium;
        let doc = pdfium.load_pdf_from_byte_vec(bytes, None).unwrap();
        let page = doc.pages().get(0).unwrap();
        let full = render(&page, page.width().value, page.height().value).unwrap();
        // The text's band only, so the image stays small.
        image::imageops::crop_imm(&full, 0, 280, full.width(), 300).to_image()
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn vision_recognizes_rendered_text() {
        use crate::ingest::ocr::VisionOcr;
        let lines = VisionOcr
            .recognize(&hello_image(), &[OcrLang::EnUs])
            .unwrap();
        assert!(crate::ingest::layout::arrange(lines.clone())
            .text
            .contains(&hello_text()));
        for l in &lines {
            let [x0, y0, x1, y1] = l.bbox;
            assert!(l.bbox.iter().all(|v| (0.0..=1.0).contains(v)));
            assert!(x0 < x1 && y0 < y1);
        }
    }

    /// One page that shows `shown` in Helvetica, whose ToUnicode map turns `from..=to` into control
    /// characters.
    fn mapped_to_controls(shown: &str, from: char, to: char) -> Vec<u8> {
        let cmap = format!(
            "/CIDInit /ProcSet findresource begin 12 dict begin begincmap\n\
             1 begincodespacerange <00> <FF> endcodespacerange\n\
             1 beginbfrange <{:02X}> <{:02X}> <0003> endbfrange\n\
             endcmap end end",
            from as u32, to as u32
        );
        let content = format!("BT /F1 18 Tf 40 700 Td ({shown}) Tj ET");
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R \
             /Resources << /Font << /F1 5 0 R >> >> >>"
                .to_owned(),
            format!(
                "<< /Length {} >>\nstream\n{content}\nendstream",
                content.len()
            ),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /ToUnicode 6 0 R >>".to_owned(),
            format!("<< /Length {} >>\nstream\n{cmap}\nendstream", cmap.len()),
        ];
        let mut pdf = "%PDF-1.4\n".to_owned();
        let mut at = Vec::new();
        for (i, o) in objects.iter().enumerate() {
            at.push(pdf.len());
            pdf += &format!("{} 0 obj\n{o}\nendobj\n", i + 1);
        }
        let xref = pdf.len();
        pdf += "xref\n0 7\n0000000000 65535 f \n";
        for a in at {
            pdf += &format!("{a:010} 00000 n \n");
        }
        pdf += &format!("trailer << /Size 7 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n");
        pdf.into_bytes()
    }

    #[test]
    fn only_a_page_with_a_broken_text_layer_needs_ocr() {
        let shown = "Quarterly figures by region and product";
        let layer = |from, to| {
            let doc = parse_with(&mapped_to_controls(shown, from, to), Arc::new(NoopOcr));
            (doc.units[0].text.clone(), doc.pages[0].needs_ocr)
        };
        let (text, needs_ocr) = layer('a', 'k');
        assert!(needs_ocr, "{text:?}");
        // One letter in 34 is lost, as on a page with a stray symbol.
        let (text, needs_ocr) = layer('Q', 'Q');
        assert!(text.contains("\u{3}uarterly") && !needs_ocr, "{text:?}");

        assert!(!broken(
            "a line that breaks in the mid\u{2}\ndle of ev\u{2}\nery wo\u{2}\nrd"
        ));
        assert!(!broken("vectors \u{f02b} \u{f02b} \u{f03d}"));
        assert!(!broken(""));
        assert!(broken("\u{fffd}\u{fffd} \u{fffd} report"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_broken_text_layer_gives_way_to_what_vision_reads() {
        use crate::ingest::ocr::VisionOcr;
        let shown = "Quarterly figures by region and product";
        let (_d, path) = fixture(&mapped_to_controls(shown, 'a', 'k'), "doc.pdf");
        let page = parser(Arc::new(VisionOcr)).ocr_page(&path, 1).unwrap();
        assert!(page.unit.unwrap().text.contains("Quarterly figures"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn pdf_scanned_page_falls_back_to_vision() {
        use crate::ingest::ocr::VisionOcr;
        let hello = hello_image();
        let bytes = build(&[&|_, p| image_page(p, &hello)]);
        assert!(parse_with(&bytes, Arc::new(VisionOcr)).pages[0].needs_ocr);
        let (_d, path) = fixture(&bytes, "doc.pdf");
        let unit = parser(Arc::new(VisionOcr))
            .ocr_page(&path, 1)
            .unwrap()
            .unit
            .unwrap();
        assert!(unit.locator == Locator::Page(1));
        assert!(unit.text.contains(crate::brand::APP_NAME));
        assert!(!unit.spans.is_empty());
    }

    /// A synthetic scan: the A4 page rendered, cropped to the band from `top` down to
    /// `bottom` (PDF points from the bottom edge) to keep Vision's work small, then laid out.
    #[cfg(target_os = "macos")]
    fn vision_band_text(page: &PageFn, top: f32, bottom: f32) -> String {
        use crate::ingest::ocr::VisionOcr;
        let pdfium = parser(Arc::new(NoopOcr)).pdfium;
        let doc = pdfium.load_pdf_from_byte_vec(build(&[page]), None).unwrap();
        let page = doc.pages().get(0).unwrap();
        let (w, h) = (page.width().value, page.height().value);
        let full = render(&page, w, h).unwrap();
        let k = full.height() as f32 / h;
        let (y0, y1) = (((h - top) * k) as u32, ((h - bottom) * k) as u32);
        let band = image::imageops::crop_imm(&full, 0, y0, full.width(), y1 - y0).to_image();
        let lines = VisionOcr.recognize(&band, &[OcrLang::EnUs]).unwrap();
        layout::arrange(lines).text
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn vision_two_column_scan_reads_column_by_column() {
        const WORDS: [&str; 5] = ["one", "two", "three", "four", "five"];
        let page: &PageFn = &|d, p| {
            text(d, p, 230.0, 780.0, "Annual Report", 16.0);
            for (i, w) in WORDS.iter().enumerate() {
                let y = 720.0 - 22.0 * i as f32;
                text(
                    d,
                    p,
                    40.0,
                    y,
                    &format!("Left {w} column text fills this whole line wide"),
                    11.0,
                );
                text(
                    d,
                    p,
                    310.0,
                    y,
                    &format!("Right {w} column text fills this whole line wide"),
                    11.0,
                );
            }
        };
        let read = vision_band_text(page, 810.0, 610.0);
        let at = |s: &str| {
            read.find(s)
                .unwrap_or_else(|| panic!("{s:?} not in {read:?}"))
        };
        assert!(at("Annual Report") < at("Left one"));
        for pair in WORDS.windows(2) {
            assert!(at(&format!("Left {}", pair[0])) < at(&format!("Left {}", pair[1])));
            assert!(at(&format!("Right {}", pair[0])) < at(&format!("Right {}", pair[1])));
        }
        assert!(at("Left five") < at("Right one"), "{read:?}");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn vision_table_scan_extracts_cell_values() {
        let page: &PageFn = &|d, p| {
            text(
                d,
                p,
                60.0,
                780.0,
                "Sales by region in thousands of units",
                14.0,
            );
            cells(d, p, 60.0, 700.0, 130.0, 40.0, 14.0);
        };
        let read = vision_band_text(page, 810.0, 600.0);
        assert!(
            read.contains("Region: North; Spring: 120; Summer: 135; Total: 255"),
            "{read:?}"
        );
        assert!(
            read.contains("Region: South; Spring: 98; Summer: 110; Total: 208"),
            "{read:?}"
        );
    }
}
