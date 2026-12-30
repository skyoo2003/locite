// SPDX-License-Identifier: GPL-3.0-or-later
//! Frames between the app and a parse helper: a little-endian `u32` length, then the payload.
//! The parent decodes what a helper sends as untrusted input: every length is checked against
//! the bytes left, and a malformed frame is an error, never a panic.

use std::io::{self, Read, Write};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::ingest::error::{OcrError, ParseError};
use crate::ingest::image::MAX_IMAGE_SIDE;
use crate::ingest::parser::{
    DocKind, DocMeta, Locator, PageImage, PageInfo, PageOcr, ParsedDocument, Span, TextUnit,
    MAX_FILE_BYTES,
};

/// Largest frame either side accepts. A request carries at most one `MAX_FILE_BYTES` file.
pub const MAX_FRAME: u32 = 1 << 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Pdf,
    Png,
    Jpeg,
}

impl Kind {
    /// `ext` is lower-cased, without the dot.
    pub fn supports(self, ext: &str) -> bool {
        match self {
            Self::Pdf => ext == "pdf",
            Self::Png => ext == "png",
            Self::Jpeg => matches!(ext, "jpg" | "jpeg"),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Png => "png",
            Self::Jpeg => "jpeg",
        }
    }
}

// No Debug: the bytes are a document.
#[derive(Clone, PartialEq)]
pub enum Request {
    Parse {
        kind: Kind,
        bytes: Vec<u8>,
    },
    OcrPage {
        kind: Kind,
        page: u32,
        bytes: Vec<u8>,
    },
    /// Draw the page for a reader in the parent, which runs no PDFium and no decoder.
    RenderPage {
        kind: Kind,
        page: u32,
        bytes: Vec<u8>,
    },
}

impl Request {
    pub fn kind(&self) -> Kind {
        match self {
            Self::Parse { kind, .. }
            | Self::OcrPage { kind, .. }
            | Self::RenderPage { kind, .. } => *kind,
        }
    }

    pub fn bytes(&self) -> &[u8] {
        match self {
            Self::Parse { bytes, .. }
            | Self::OcrPage { bytes, .. }
            | Self::RenderPage { bytes, .. } => bytes,
        }
    }
}

pub enum Response {
    Parsed(ParsedDocument),
    Page(PageOcr),
    Image(PageImage),
    Failed(ParseError),
}

#[derive(Debug, thiserror::Error)]
pub enum WireError {
    #[error("pipe failed")]
    Io(#[from] io::Error),
    #[error("malformed frame")]
    Malformed,
}

pub fn write_request(w: &mut impl Write, req: &Request) -> io::Result<()> {
    let mut head = Vec::with_capacity(16);
    match req {
        Request::Parse { kind, .. } => {
            head.push(0);
            head.push(kind_tag(*kind));
        }
        Request::OcrPage { kind, page, .. } => {
            head.push(1);
            head.push(kind_tag(*kind));
            head.extend_from_slice(&page.to_le_bytes());
        }
        Request::RenderPage { kind, page, .. } => {
            head.push(2);
            head.push(kind_tag(*kind));
            head.extend_from_slice(&page.to_le_bytes());
        }
    }
    let bytes = req.bytes();
    // The file goes out unbuffered after its header, so it is never copied into a frame.
    write_len(w, head.len() + bytes.len())?;
    w.write_all(&head)?;
    w.write_all(bytes)?;
    w.flush()
}

/// `None` at a clean end of input, between frames.
pub fn read_request(r: &mut impl Read) -> Result<Option<Request>, WireError> {
    let Some(mut payload) = read_frame(r)? else {
        return Ok(None);
    };
    let mut d = Decoder::new(&payload);
    let tag = d.u8()?;
    let kind = d.kind()?;
    let page = if tag > 0 { d.u32()? } else { 0 };
    let head = d.pos;
    if tag > 2 || (payload.len() - head) as u64 > MAX_FILE_BYTES {
        return Err(WireError::Malformed);
    }
    // Moved down in place: a copy would be a second buffer of the file's size.
    payload.drain(..head);
    let bytes = payload;
    Ok(Some(match tag {
        0 => Request::Parse { kind, bytes },
        1 => Request::OcrPage { kind, page, bytes },
        _ => Request::RenderPage { kind, page, bytes },
    }))
}

pub fn write_response(w: &mut impl Write, resp: &Response) -> io::Result<()> {
    let mut e = Vec::new();
    match resp {
        Response::Parsed(doc) => {
            e.push(0);
            put_doc(&mut e, doc);
        }
        Response::Page(page) => {
            e.push(1);
            put_unit_opt(&mut e, page.unit.as_ref());
            e.push(u8::from(page.has_tables));
        }
        Response::Failed(err) => {
            e.push(2);
            e.push(error_code(err));
        }
        Response::Image(p) => {
            e.push(3);
            put_u32(&mut e, p.image.width());
            put_u32(&mut e, p.image.height());
            put_u32(&mut e, p.layer_chars);
            e.push(u8::from(p.grid));
            // The pixels go out unbuffered after their header, as a request's file does.
            write_len(w, e.len() + p.image.as_raw().len())?;
            w.write_all(&e)?;
            w.write_all(p.image.as_raw())?;
            return w.flush();
        }
    }
    write_len(w, e.len())?;
    w.write_all(&e)?;
    w.flush()
}

pub fn read_response(r: &mut impl Read) -> Result<Response, WireError> {
    let payload = read_frame(r)?.ok_or(WireError::Malformed)?;
    let mut d = Decoder::new(&payload);
    let resp = match d.u8()? {
        0 => Response::Parsed(d.doc()?),
        1 => Response::Page(PageOcr {
            unit: d.unit_opt()?,
            has_tables: d.bool()?,
        }),
        2 => Response::Failed(error_from(d.u8()?)),
        3 => Response::Image(d.page_image()?),
        _ => return Err(WireError::Malformed),
    };
    if d.pos != payload.len() {
        return Err(WireError::Malformed);
    }
    Ok(resp)
}

fn write_len(w: &mut impl Write, len: usize) -> io::Result<()> {
    let len = u32::try_from(len)
        .ok()
        .filter(|l| *l <= MAX_FRAME)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "frame too large"))?;
    w.write_all(&len.to_le_bytes())
}

fn read_frame(r: &mut impl Read) -> Result<Option<Vec<u8>>, WireError> {
    let mut len = [0u8; 4];
    let mut got = 0;
    while got < 4 {
        match r.read(&mut len[got..]) {
            Ok(0) if got == 0 => return Ok(None),
            Ok(0) => return Err(WireError::Malformed),
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e.into()),
        }
    }
    let len = u32::from_le_bytes(len);
    if len > MAX_FRAME {
        return Err(WireError::Malformed);
    }
    // The whole size at once. A buffer that grows leaves freed blocks of every size behind, which
    // malloc keeps: a helper reading a long scan reached 1 GB that way.
    let mut buf = Vec::new();
    buf.try_reserve_exact(len as usize)
        .map_err(|_| WireError::Malformed)?;
    r.take(u64::from(len)).read_to_end(&mut buf)?;
    if buf.len() != len as usize {
        return Err(WireError::Malformed);
    }
    Ok(Some(buf))
}

fn kind_tag(k: Kind) -> u8 {
    match k {
        Kind::Pdf => 0,
        Kind::Png => 1,
        Kind::Jpeg => 2,
    }
}

/// The failure a helper reports, reduced to what `pipeline::fail_reason` and retries tell apart.
fn error_code(e: &ParseError) -> u8 {
    match e {
        ParseError::UnsupportedType => 0,
        ParseError::MagicMismatch => 1,
        ParseError::TooLarge | ParseError::DecompressedTooLarge => 2,
        ParseError::Encrypted => 3,
        ParseError::PdfiumUnavailable => 4,
        ParseError::Pdfium(_) => 5,
        ParseError::Image => 6,
        ParseError::Ocr(OcrError::BadImage) => 7,
        ParseError::Ocr(OcrError::Engine(_)) => 8,
        ParseError::OldFormat => 10,
        _ => 9,
    }
}

fn error_from(code: u8) -> ParseError {
    match code {
        0 => ParseError::UnsupportedType,
        1 => ParseError::MagicMismatch,
        2 => ParseError::TooLarge,
        3 => ParseError::Encrypted,
        4 => ParseError::PdfiumUnavailable,
        5 => ParseError::Pdfium("operation failed"),
        6 => ParseError::Image,
        7 => ParseError::Ocr(OcrError::BadImage),
        8 => ParseError::Ocr(OcrError::Engine("in the parse helper")),
        10 => ParseError::OldFormat,
        _ => ParseError::Corrupt("malformed document"),
    }
}

fn put_u32(e: &mut Vec<u8>, v: u32) {
    e.extend_from_slice(&v.to_le_bytes());
}

fn put_len(e: &mut Vec<u8>, n: usize) {
    put_u32(e, u32::try_from(n).unwrap_or(u32::MAX));
}

fn put_str(e: &mut Vec<u8>, s: &str) {
    put_len(e, s.len());
    e.extend_from_slice(s.as_bytes());
}

fn put_time(e: &mut Vec<u8>, t: Option<SystemTime>) {
    match t.and_then(|t| t.duration_since(UNIX_EPOCH).ok()) {
        Some(d) => {
            e.push(1);
            e.extend_from_slice(&d.as_secs().to_le_bytes());
            put_u32(e, d.subsec_nanos());
        }
        None => e.push(0),
    }
}

fn put_doc(e: &mut Vec<u8>, doc: &ParsedDocument) {
    match doc.kind {
        DocKind::Txt => e.push(0),
        DocKind::Markdown => e.push(1),
        DocKind::Docx { has_tables } => {
            e.push(2);
            e.push(u8::from(has_tables));
        }
        DocKind::Pdf => e.push(3),
        DocKind::Image => e.push(4),
    }
    put_len(e, doc.units.len());
    for u in &doc.units {
        put_unit(e, u);
    }
    match &doc.meta.title {
        Some(t) => {
            e.push(1);
            put_str(e, t);
        }
        None => e.push(0),
    }
    put_time(e, doc.meta.created);
    put_time(e, doc.meta.modified);
    put_len(e, doc.pages.len());
    for p in &doc.pages {
        put_u32(e, p.number);
        e.push(u8::from(p.needs_ocr));
        e.push(u8::from(p.has_tables));
    }
}

fn put_unit_opt(e: &mut Vec<u8>, u: Option<&TextUnit>) {
    match u {
        Some(u) => {
            e.push(1);
            put_unit(e, u);
        }
        None => e.push(0),
    }
}

fn put_unit(e: &mut Vec<u8>, u: &TextUnit) {
    match &u.locator {
        Locator::Page(n) => {
            e.push(0);
            put_u32(e, *n);
        }
        Locator::Section { heading_path } => {
            e.push(1);
            put_len(e, heading_path.len());
            for h in heading_path {
                put_str(e, h);
            }
        }
        Locator::Line(n) => {
            e.push(2);
            put_u32(e, *n);
        }
        Locator::Image => e.push(3),
    }
    put_str(e, &u.text);
    put_len(e, u.spans.len());
    for s in &u.spans {
        put_u32(e, s.char_start);
        put_u32(e, s.char_end);
        for v in s.bbox {
            e.extend_from_slice(&v.to_le_bytes());
        }
    }
}

struct Decoder<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Decoder<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], WireError> {
        let end = self.pos.checked_add(n).ok_or(WireError::Malformed)?;
        let s = self.buf.get(self.pos..end).ok_or(WireError::Malformed)?;
        self.pos = end;
        Ok(s)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], WireError> {
        self.take(N)?.try_into().map_err(|_| WireError::Malformed)
    }

    fn u8(&mut self) -> Result<u8, WireError> {
        Ok(self.array::<1>()?[0])
    }

    fn bool(&mut self) -> Result<bool, WireError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(WireError::Malformed),
        }
    }

    fn u32(&mut self) -> Result<u32, WireError> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    fn f32(&mut self) -> Result<f32, WireError> {
        Ok(f32::from_le_bytes(self.array()?))
    }

    /// A count of items that take at least `min` bytes each, so a forged count cannot make
    /// the parent reserve more than the frame holds.
    fn count(&mut self, min: usize) -> Result<usize, WireError> {
        let n = self.u32()? as usize;
        if n.saturating_mul(min) > self.buf.len() - self.pos {
            return Err(WireError::Malformed);
        }
        Ok(n)
    }

    fn str(&mut self) -> Result<String, WireError> {
        let n = self.u32()? as usize;
        String::from_utf8(self.take(n)?.to_vec()).map_err(|_| WireError::Malformed)
    }

    fn kind(&mut self) -> Result<Kind, WireError> {
        match self.u8()? {
            0 => Ok(Kind::Pdf),
            1 => Ok(Kind::Png),
            2 => Ok(Kind::Jpeg),
            _ => Err(WireError::Malformed),
        }
    }

    fn time(&mut self) -> Result<Option<SystemTime>, WireError> {
        if !self.bool()? {
            return Ok(None);
        }
        let secs = u64::from_le_bytes(self.array()?);
        let nanos = self.u32()?;
        if nanos >= 1_000_000_000 {
            return Err(WireError::Malformed);
        }
        UNIX_EPOCH
            .checked_add(Duration::new(secs, nanos))
            .map(Some)
            .ok_or(WireError::Malformed)
    }

    fn doc(&mut self) -> Result<ParsedDocument, WireError> {
        let kind = match self.u8()? {
            0 => DocKind::Txt,
            1 => DocKind::Markdown,
            2 => DocKind::Docx {
                has_tables: self.bool()?,
            },
            3 => DocKind::Pdf,
            4 => DocKind::Image,
            _ => return Err(WireError::Malformed),
        };
        let n = self.count(9)?;
        let units = (0..n).map(|_| self.unit()).collect::<Result<_, _>>()?;
        let title = if self.bool()? {
            Some(self.str()?)
        } else {
            None
        };
        let meta = DocMeta {
            title,
            created: self.time()?,
            modified: self.time()?,
        };
        let n = self.count(6)?;
        let pages = (0..n)
            .map(|_| {
                Ok(PageInfo {
                    number: self.u32()?,
                    needs_ocr: self.bool()?,
                    has_tables: self.bool()?,
                })
            })
            .collect::<Result<_, WireError>>()?;
        Ok(ParsedDocument {
            kind,
            units,
            meta,
            pages,
        })
    }

    fn page_image(&mut self) -> Result<PageImage, WireError> {
        let (w, h) = (self.u32()?, self.u32()?);
        let (layer_chars, grid) = (self.u32()?, self.bool()?);
        if w == 0 || h == 0 || w > MAX_IMAGE_SIDE || h > MAX_IMAGE_SIDE {
            return Err(WireError::Malformed);
        }
        // At most 8192 x 8192 x 4 bytes, so the product fits in usize.
        let pixels = self.take(w as usize * h as usize * 4)?;
        let image =
            image::RgbaImage::from_raw(w, h, pixels.to_vec()).ok_or(WireError::Malformed)?;
        Ok(PageImage {
            image,
            layer_chars,
            grid,
        })
    }

    fn unit_opt(&mut self) -> Result<Option<TextUnit>, WireError> {
        if self.bool()? {
            self.unit().map(Some)
        } else {
            Ok(None)
        }
    }

    fn unit(&mut self) -> Result<TextUnit, WireError> {
        let locator = match self.u8()? {
            0 => Locator::Page(self.u32()?),
            1 => {
                let n = self.count(4)?;
                Locator::Section {
                    heading_path: (0..n).map(|_| self.str()).collect::<Result<_, _>>()?,
                }
            }
            2 => Locator::Line(self.u32()?),
            3 => Locator::Image,
            _ => return Err(WireError::Malformed),
        };
        let text = self.str()?;
        let n = self.count(24)?;
        let spans = (0..n)
            .map(|_| {
                Ok(Span {
                    char_start: self.u32()?,
                    char_end: self.u32()?,
                    bbox: [self.f32()?, self.f32()?, self.f32()?, self.f32()?],
                })
            })
            .collect::<Result<_, WireError>>()?;
        Ok(TextUnit {
            locator,
            text,
            spans,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn unit(locator: Locator, text: &str) -> TextUnit {
        TextUnit {
            locator,
            text: text.into(),
            spans: vec![Span {
                char_start: 0,
                char_end: 3,
                bbox: [0.1, 0.2, 0.3, 0.4],
            }],
        }
    }

    fn doc() -> ParsedDocument {
        ParsedDocument {
            kind: DocKind::Docx { has_tables: true },
            units: vec![
                unit(Locator::Page(2), "가나다 page"),
                unit(
                    Locator::Section {
                        heading_path: vec!["A".into(), "B 절".into()],
                    },
                    "section",
                ),
                unit(Locator::Line(7), "line"),
                unit(Locator::Image, ""),
            ],
            meta: DocMeta {
                title: Some("Title".into()),
                created: Some(UNIX_EPOCH + Duration::new(1_700_000_000, 123)),
                modified: None,
            },
            pages: vec![
                PageInfo {
                    number: 1,
                    needs_ocr: true,
                    has_tables: false,
                },
                PageInfo {
                    number: 2,
                    needs_ocr: false,
                    has_tables: true,
                },
            ],
        }
    }

    fn round_trip(resp: &Response) -> Response {
        let mut buf = Vec::new();
        write_response(&mut buf, resp).unwrap();
        read_response(&mut buf.as_slice()).unwrap()
    }

    #[test]
    fn requests_round_trip_and_end_cleanly_between_frames() {
        let reqs = [
            Request::Parse {
                kind: Kind::Pdf,
                bytes: b"%PDF-1.7 body".to_vec(),
            },
            Request::OcrPage {
                kind: Kind::Jpeg,
                page: 3,
                bytes: vec![0xFF, 0xD8, 0xFF, 0],
            },
            Request::Parse {
                kind: Kind::Png,
                bytes: Vec::new(),
            },
            Request::RenderPage {
                kind: Kind::Pdf,
                page: 7,
                bytes: b"%PDF-1.7 scan".to_vec(),
            },
        ];
        let mut buf = Vec::new();
        for r in &reqs {
            write_request(&mut buf, r).unwrap();
        }
        let mut input = buf.as_slice();
        for r in &reqs {
            assert!(read_request(&mut input).unwrap().as_ref() == Some(r));
        }
        assert!(read_request(&mut input).unwrap().is_none());
    }

    #[test]
    fn responses_round_trip() {
        assert!(matches!(round_trip(&Response::Parsed(doc())), Response::Parsed(d) if d == doc()));
        let page = PageOcr {
            unit: Some(unit(Locator::Page(4), "ocr")),
            has_tables: true,
        };
        match round_trip(&Response::Page(page)) {
            Response::Page(p) => {
                assert!(p.unit == Some(unit(Locator::Page(4), "ocr")));
                assert!(p.has_tables);
            }
            _ => panic!("not a page"),
        }
        let empty = PageOcr {
            unit: None,
            has_tables: false,
        };
        assert!(
            matches!(round_trip(&Response::Page(empty)), Response::Page(p) if p.unit.is_none())
        );
        for (sent, back) in [
            (ParseError::Encrypted, "document is password-protected"),
            (ParseError::OldFormat, "document is in the old Word format"),
            (
                ParseError::DecompressedTooLarge,
                "file exceeds the size limit",
            ),
            (ParseError::Ocr(OcrError::BadImage), "OCR failed"),
            (
                ParseError::Corrupt("x"),
                "corrupt document: malformed document",
            ),
        ] {
            match round_trip(&Response::Failed(sent)) {
                Response::Failed(e) => assert_eq!(e.to_string(), back),
                _ => panic!("not a failure"),
            }
        }
    }

    #[test]
    fn a_rendered_page_round_trips_with_its_pixels() {
        let image = image::RgbaImage::from_fn(3, 2, |x, y| image::Rgba([x as u8, y as u8, 7, 255]));
        let sent = PageImage {
            image: image.clone(),
            layer_chars: 42,
            grid: true,
        };
        match round_trip(&Response::Image(sent)) {
            Response::Image(p) => {
                assert_eq!(p.image, image);
                assert_eq!(p.layer_chars, 42);
                assert!(p.grid);
            }
            _ => panic!("not an image"),
        }
    }

    #[test]
    fn an_image_whose_size_and_pixels_disagree_is_malformed() {
        let frame = |w: u32, h: u32, pixels: usize| {
            let mut e = vec![3];
            put_u32(&mut e, w);
            put_u32(&mut e, h);
            put_u32(&mut e, 0);
            e.push(0);
            e.resize(e.len() + pixels, 0);
            let mut buf = Vec::new();
            write_len(&mut buf, e.len()).unwrap();
            buf.extend_from_slice(&e);
            read_response(&mut buf.as_slice())
        };
        assert!(frame(2, 2, 16).is_ok());
        for (w, h, pixels) in [
            (2, 2, 15),
            (2, 2, 17),
            (0, 2, 0),
            (MAX_IMAGE_SIDE + 1, 1, 0),
        ] {
            assert!(
                matches!(frame(w, h, pixels), Err(WireError::Malformed)),
                "{w}x{h}"
            );
        }
    }

    #[test]
    fn a_truncated_or_padded_frame_is_malformed() {
        let mut buf = Vec::new();
        write_response(&mut buf, &Response::Parsed(doc())).unwrap();
        let cut = &buf[..buf.len() - 1];
        assert!(matches!(
            read_response(&mut &cut[..]),
            Err(WireError::Malformed)
        ));
        let mut padded = buf.clone();
        padded.push(0);
        let len = u32::from_le_bytes(padded[..4].try_into().unwrap()) + 1;
        padded[..4].copy_from_slice(&len.to_le_bytes());
        assert!(matches!(
            read_response(&mut padded.as_slice()),
            Err(WireError::Malformed)
        ));
        let huge = (MAX_FRAME + 1).to_le_bytes();
        assert!(matches!(
            read_response(&mut &huge[..]),
            Err(WireError::Malformed)
        ));
    }

    proptest! {
        // What a compromised helper sends must never panic the parent or make it over-allocate.
        #[test]
        fn any_bytes_decode_without_panicking(body in proptest::collection::vec(any::<u8>(), 0..512)) {
            let mut frame = (body.len() as u32).to_le_bytes().to_vec();
            frame.extend_from_slice(&body);
            let _ = read_response(&mut frame.as_slice());
            let _ = read_request(&mut frame.as_slice());
        }
    }
}
