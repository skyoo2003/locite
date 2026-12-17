// SPDX-License-Identifier: GPL-3.0-or-later
//! The trap set: files that break indexers in practice, one folder per trap (docs/benchmarks.md,
//! "Trap set"). A folder's name starts with the trap's ID, such as `t06-docx-ole`, which is all the
//! bench prints about it. Text is shuffled sentences from the public texts in `evals/corpus`.
//! Deterministic: the same bytes on every run with the same PDFium build.

use std::error::Error;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use image::codecs::jpeg::JpegEncoder;
use image::ImageEncoder;
use locite_lib::ingest::pdf::pdfium;
use pdfium_render::prelude::*;

pub type R<T> = Result<T, Box<dyn Error>>;

pub const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/..");

/// The file `stress_bench traps` moves between its two scans: (from, to).
pub const MOVE: (&str, &str) = ("t15-move/a/minutes.txt", "t15-move/b/minutes.txt");
/// The file `stress_bench traps` renames between its two scans: (from, to).
pub const RENAME: (&str, &str) = ("t16-rename/draft.txt", "t16-rename/final.txt");

/// T18's bytes contain this. The bench's parse helper aborts on it, as PDFium would crash on a
/// hostile PDF; the app's helper has no such marker.
pub const CRASH_MARKER: &[u8] = b"LOCITE-TRAP-CRASH";

/// Article 1 of the Universal Declaration of Human Rights, one entry per drawn line. The garbled
/// PDFs draw these lines as an image (`tests/fixtures/udhr1-*.jpg`) under a broken text layer.
pub const KO_LINES: &[&str] = &[
    "모든 인간은 태어날 때부터 자유로우며",
    "그 존엄과 권리에 있어 동등하다.",
    "인간은 천부적으로 이성과 양심을 부여받았으며",
    "서로 형제애의 정신으로 행동하여야 한다.",
];
pub const AR_LINES: &[&str] = &[
    "يولد جميع الناس أحرارا متساوين في الكرامة والحقوق.",
    "وقد وهبوا عقلا وضميرا وعليهم أن يعامل",
    "بعضهم بعضا بروح الإخاء.",
];

/// Where `scripts/fetch-pdfium.sh` puts PDFium for this platform.
pub fn library() -> PathBuf {
    Pdfium::pdfium_platform_library_name_at_path(&format!(
        "{}/vendor/pdfium/lib/",
        env!("CARGO_MANIFEST_DIR")
    ))
}

/// Writes the trap set into `out`, replacing it. Without `full`, the `FULL_ONLY` traps are left out.
pub fn write(out: &Path, full: bool) -> R<()> {
    if out.exists() {
        fs::remove_dir_all(out)?;
    }
    let mut text = Text::new()?;
    let put = |rel: &str, bytes: &[u8]| -> R<()> {
        let p = out.join(rel);
        fs::create_dir_all(p.parent().ok_or("no parent")?)?;
        fs::write(p, bytes)?;
        Ok(())
    };

    // T01–T04: names. U+202F as macOS writes before "PM" in screenshot names; NFD Hangul as some
    // tools and older macOS write it; RTL letters and an RTL override; leading dashes.
    let shot = "Screenshot 2026-12-08 at 9.41.07\u{202F}PM";
    put(&format!("t01-nnbsp/{shot}.txt"), text.body(1500).as_bytes())?;
    put(
        &format!("t01-nnbsp/{shot}.png"),
        &screenshot(&text.body(600), Format::Png)?,
    )?;
    let nfd = "\u{1112}\u{116c}\u{110b}\u{1174}\u{1105}\u{1169}\u{11a8}"; // 회의록, decomposed
    put(
        &format!("t02-nfd-hangul/{nfd}.txt"),
        text.body(1500).as_bytes(),
    )?;
    put("t03-rtl/تقرير.txt", text.body(1500).as_bytes())?;
    put("t03-rtl/invoice\u{202E}fdp.txt", text.body(1500).as_bytes())?;
    put("t04-leading-dash/-rf.txt", text.body(1500).as_bytes())?;
    put("t04-leading-dash/--help.md", text.body(1500).as_bytes())?;

    put(
        "t05a-docx-claims-2g/claims.docx",
        &claims_2g(&text.body(1000))?,
    )?;
    put("t05b-docx-bomb/bomb.docx", &bomb()?)?;
    put("t06-docx-ole/encrypted.docx", &ole())?;
    let whole = docx(&text.body(3000))?;
    let cd = find(&whole, b"PK\x01\x02").ok_or("no central directory")?;
    put("t07-zip-truncated/truncated.docx", &whole[..cd])?;

    put("t08-pdf-2000/long.pdf", &text_pdf(&mut text, 2000))?;
    if full {
        put("t09-pdf-5000/longer.pdf", &text_pdf(&mut text, 5000))?;
    }

    // T10–T11: right image, wrong text layer.
    put(
        "t10-pdf-garbled-hangul/hangul.pdf",
        &garbled(KO_LINES, "ko", hangul_jamo)?,
    )?;
    put(
        "t11-pdf-garbled-arabic/arabic.pdf",
        &garbled(AR_LINES, "ar", arabic_lossy)?,
    )?;

    // T12: 5 GB with a document extension, sparse so it costs no disk.
    if full {
        fs::create_dir_all(out.join("t12-sparse-5g"))?;
        fs::File::create(out.join("t12-sparse-5g/archive.txt"))?.set_len(5 << 30)?;
    }

    // T13–T14: 600 machine-named snippets beside 24 screenshots of text.
    for i in 0..600 {
        put(
            &format!("t13-clips/clip_{i:06}.txt"),
            text.body(120).as_bytes(),
        )?;
    }
    for i in 1..=24 {
        put(
            &format!("t14-screens/IMG_{i:04}.jpg"),
            &screenshot(&text.body(600), Format::Jpeg)?,
        )?;
    }

    // T15–T16: the bench moves and renames these between its two scans.
    put(MOVE.0, text.body(1500).as_bytes())?;
    put(RENAME.0, text.body(1500).as_bytes())?;

    // T18: a PDF that crashes the parse helper (ADR-084).
    put(
        "t18-parser-crash/crash.pdf",
        &[b"%PDF-1.7\n".as_slice(), CRASH_MARKER].concat(),
    )?;
    Ok(())
}

/// Shuffled sentences from the public texts in `evals/corpus`, the same for every run.
pub struct Text {
    sentences: Vec<String>,
    x: u64,
}

impl Text {
    pub fn new() -> R<Self> {
        let mut files: Vec<_> = fs::read_dir(Path::new(ROOT).join("evals/corpus"))?
            .map(|e| e.map(|e| e.path()))
            .collect::<Result<_, _>>()?;
        files.sort();
        let mut sentences = Vec::new();
        for f in files {
            for s in fs::read_to_string(f)?.split(". ") {
                let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
                if s.chars().count() > 40 {
                    sentences.push(s);
                }
            }
        }
        Ok(Self {
            sentences,
            x: 0x9E37_79B9_7F4A_7C15,
        })
    }

    pub fn body(&mut self, bytes: usize) -> String {
        let mut b = String::new();
        while b.len() < bytes {
            self.x = self
                .x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            b += &self.sentences[(self.x >> 33) as usize % self.sentences.len()];
            b += ". ";
        }
        b
    }
}

pub const A4: (f32, f32) = (595.0, 842.0);
pub const FONT_SIZE: f32 = 18.0;

/// Where the garbled PDFs and their fixture images draw line `i`, in points from the bottom left.
pub fn line_origin(i: usize) -> (f32, f32) {
    (60.0, 760.0 - 32.0 * i as f32)
}

/// A PDF with `objects` as 3 0 obj onward, so `resources` can name them, then one page per content
/// stream. Written by hand: no dates or IDs, so the bytes never change.
pub fn pdf(objects: &[Vec<u8>], resources: &str, pages: &[Vec<u8>], size: (f32, f32)) -> Vec<u8> {
    let mut out = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets = Vec::new();
    let mut obj = |out: &mut Vec<u8>, body: &[u8]| {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n", offsets.len()).as_bytes());
        out.extend(body);
        out.extend(b"\nendobj\n");
    };
    let first_page = 3 + objects.len();
    let kids: Vec<String> = (0..pages.len())
        .map(|i| format!("{} 0 R", first_page + 2 * i))
        .collect();
    obj(&mut out, b"<< /Type /Catalog /Pages 2 0 R >>");
    obj(
        &mut out,
        format!(
            "<< /Type /Pages /Count {} /Kids [{}] >>",
            pages.len(),
            kids.join(" ")
        )
        .as_bytes(),
    );
    for o in objects {
        obj(&mut out, o);
    }
    for (i, content) in pages.iter().enumerate() {
        let page = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] /Resources << {resources} >> /Contents {} 0 R >>",
            size.0,
            size.1,
            first_page + 2 * i + 1
        );
        obj(&mut out, page.as_bytes());
        obj(&mut out, &stream("", content));
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).as_bytes());
    for o in &offsets {
        out.extend(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            offsets.len() + 1
        )
        .as_bytes(),
    );
    out
}

pub fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
    let mut s = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
    s.extend(data);
    s.extend(b"\nendstream");
    s
}

pub const HELVETICA: &[u8] =
    b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>";

/// `text` as Helvetica lines of at most `width` chars, from (x, y) down, `lead` apart. ASCII only.
pub fn text_lines(text: &str, x: f32, y: f32, size: f32, lead: f32, width: usize) -> Vec<u8> {
    let mut s = format!("BT /F1 {size} Tf {lead} TL {x} {y} Td\n");
    let mut line = String::new();
    let mut flush = |line: &mut String| {
        let esc = line
            .replace('\\', "\\\\")
            .replace('(', "\\(")
            .replace(')', "\\)");
        s += &format!("({esc}) Tj T*\n");
        line.clear();
    };
    for w in text.split_whitespace() {
        let w: String = w.chars().filter(|c| c.is_ascii_graphic()).collect();
        if !line.is_empty() && line.len() + 1 + w.len() > width {
            flush(&mut line);
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line += &w;
    }
    if !line.is_empty() {
        flush(&mut line);
    }
    s += "ET";
    s.into_bytes()
}

/// A text PDF of `pages` A4 pages, about 1.5 KB of text each.
fn text_pdf(text: &mut Text, pages: usize) -> Vec<u8> {
    let content: Vec<_> = (0..pages)
        .map(|_| text_lines(&text.body(1500), 50.0, 790.0, 11.0, 14.0, 95))
        .collect();
    pdf(&[HELVETICA.to_vec()], "/Font << /F1 3 0 R >>", &content, A4)
}

/// One A4 page: the committed image of `lines` (`tests/fixtures/udhr1-<name>.jpg`), under an
/// invisible text layer in which byte code N stands for the Nth distinct char of `lines` and the
/// /ToUnicode map sends it to `map(char, N)`. Garbled text with a right picture, as PDFs from broken
/// converters and OCR tools come.
fn garbled(lines: &[&str], name: &str, map: fn(char, usize) -> Vec<char>) -> R<Vec<u8>> {
    let jpg = fs::read(Path::new(ROOT).join(format!("tests/fixtures/udhr1-{name}.jpg")))?;
    let img = image::load_from_memory(&jpg)?;
    let mut codes: Vec<char> = Vec::new();
    let mut content = format!(
        "q {} 0 0 {} 0 0 cm /Im1 Do Q\nBT 3 Tr /F1 {FONT_SIZE} Tf\n",
        A4.0, A4.1
    );
    for (i, line) in lines.iter().enumerate() {
        let (x, y) = line_origin(i);
        let mut hex = String::new();
        for c in line.chars() {
            let code = match c {
                ' ' => 0x20,
                c => {
                    let n = codes.iter().position(|&k| k == c).unwrap_or_else(|| {
                        codes.push(c);
                        codes.len() - 1
                    });
                    0x21 + n
                }
            };
            hex += &format!("{code:02X}");
        }
        content += &format!("1 0 0 1 {x} {y} Tm <{hex}> Tj\n");
    }
    content += "ET";
    if codes.len() > 0xFF - 0x21 {
        return Err("too many distinct chars for one-byte codes".into());
    }
    let mut cmap = String::from(
        "/CIDInit /ProcSet findresource begin 12 dict begin begincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Adobe-Identity-UCS def /CMapType 2 def\n\
         1 begincodespacerange <00> <FF> endcodespacerange\n",
    );
    let mut entries = vec![(0x20, vec![' '])];
    entries.extend(
        codes
            .iter()
            .enumerate()
            .map(|(n, &c)| (0x21 + n, map(c, n))),
    );
    for block in entries.chunks(100) {
        cmap += &format!("{} beginbfchar\n", block.len());
        for (code, to) in block {
            let utf16: String = to
                .iter()
                .flat_map(|c| c.encode_utf16(&mut [0; 2]).to_vec())
                .map(|u| format!("{u:04X}"))
                .collect();
            cmap += &format!("<{code:02X}> <{utf16}>\n");
        }
        cmap += "endbfchar\n";
    }
    cmap += "endcmap CMapName currentdict /CMap defineresource pop end end";
    let font = b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /ToUnicode 4 0 R >>".to_vec();
    let image = stream(
        &format!(
            "/Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /DCTDecode",
            img.width(),
            img.height()
        ),
        &jpg,
    );
    Ok(pdf(
        &[font, stream("", cmap.as_bytes()), image],
        "/Font << /F1 3 0 R >> /XObject << /Im1 5 0 R >>",
        &[content.into_bytes()],
        A4,
    ))
}

/// A Hangul syllable as conjoining jamo (NFD), with initial and vowel swapped for every third
/// distinct syllable, so NFC repairs some text and only the picture holds the rest.
fn hangul_jamo(c: char, n: usize) -> Vec<char> {
    let s = c as u32;
    if !(0xAC00..=0xD7A3).contains(&s) {
        return vec![c];
    }
    let i = s - 0xAC00;
    let (l, v, t) = (0x1100 + i / 588, 0x1161 + i % 588 / 28, i % 28);
    let mut out = if n % 3 == 2 { vec![v, l] } else { vec![l, v] };
    if t > 0 {
        out.push(0x11A7 + t);
    }
    out.into_iter().filter_map(char::from_u32).collect()
}

/// Some Arabic letters come out as '?' and some as U+FFFD, as from fonts with a broken encoding.
fn arabic_lossy(c: char, n: usize) -> Vec<char> {
    match n % 4 {
        1 => vec!['?'],
        3 => vec!['\u{FFFD}'],
        _ => vec![c],
    }
}

enum Format {
    Png,
    Jpeg,
}

/// A 1280x800 screenshot of `text` in black Helvetica on white, rendered by PDFium.
fn screenshot(text: &str, format: Format) -> R<Vec<u8>> {
    let size = (1280.0, 800.0);
    let bytes = pdf(
        &[HELVETICA.to_vec()],
        "/Font << /F1 3 0 R >>",
        &[text_lines(text, 40.0, 750.0, 22.0, 30.0, 90)],
        size,
    );
    let pdfium = pdfium(&library())?;
    let doc = pdfium.load_pdf_from_byte_slice(&bytes, None)?;
    let img = doc
        .pages()
        .get(0)?
        .render_with_config(&PdfRenderConfig::new().set_target_width(1280))?
        .as_image()?
        .to_rgb8();
    let mut out = Vec::new();
    match format {
        Format::Png => image::codecs::png::PngEncoder::new(&mut out).write_image(
            img.as_raw(),
            img.width(),
            img.height(),
            image::ExtendedColorType::Rgb8,
        )?,
        Format::Jpeg => JpegEncoder::new_with_quality(&mut out, 85).write_image(
            img.as_raw(),
            img.width(),
            img.height(),
            image::ExtendedColorType::Rgb8,
        )?,
    }
    Ok(out)
}

const DOC_HEAD: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>"#;
const DOC_TAIL: &str = "</w:t></w:r></w:p></w:body></w:document>";

/// A minimal DOCX with `text` as one paragraph, `word/document.xml` first.
pub fn docx(text: &str) -> R<Vec<u8>> {
    let esc = text
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .last_modified_time(zip::DateTime::default());
    for (name, body) in [
        ("word/document.xml", format!("{DOC_HEAD}{esc}{DOC_TAIL}")),
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#.to_owned(),
        ),
        (
            "_rels/.rels",
            r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#.to_owned(),
        ),
    ] {
        zip.start_file(name, opts)?;
        zip.write_all(body.as_bytes())?;
    }
    Ok(zip.finish()?.into_inner())
}

/// A DOCX whose `word/document.xml` claims 2 GiB uncompressed in both zip headers but holds a
/// short paragraph.
fn claims_2g(text: &str) -> R<Vec<u8>> {
    let mut d = docx(text)?;
    let central = find(&d, b"PK\x01\x02").ok_or("no central directory")?;
    // The first entry's uncompressed size: offset 22 in its local header, 24 in its central entry.
    for at in [22, central + 24] {
        d[at..at + 4].copy_from_slice(&(1u32 << 31).to_le_bytes());
    }
    Ok(d)
}

/// A one-entry DOCX whose `word/document.xml` really inflates to 2 GiB of spaces, from about 2 MB.
fn bomb() -> R<Vec<u8>> {
    // 1 MiB of spaces, sync-flushed so it ends byte-aligned and refers to nothing before it: 2,048
    // copies of it in a row inflate to 2 GiB.
    let mib = vec![b' '; 1 << 20];
    let mut enc = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
    enc.write_all(&mib)?;
    enc.flush()?;
    let segment = enc.get_ref().clone();
    let mut piece = flate2::Crc::new();
    piece.update(&mib);
    let mut crc = flate2::Crc::new();
    let mut data = Vec::with_capacity(segment.len() * 2048 + 2);
    for _ in 0..2048 {
        data.extend(&segment);
        crc.combine(&piece);
    }
    data.extend([0x03, 0x00]); // An empty final block with fixed codes.
    Ok(zip_one("word/document.xml", &data, crc.sum(), 1 << 31))
}

/// A zip with one deflated entry, written by hand to hold data no writer would make.
fn zip_one(name: &str, data: &[u8], crc: u32, size: u32) -> Vec<u8> {
    let (n, len) = (name.len() as u16, data.len() as u32);
    // Version 20, no flags, deflate, DOS time and date of 1980-01-01 00:00.
    let common = |out: &mut Vec<u8>| {
        for v in [20u16, 0, 8, 0, 0x21] {
            out.extend(v.to_le_bytes());
        }
        for v in [crc, len, size] {
            out.extend(v.to_le_bytes());
        }
        out.extend(n.to_le_bytes());
        out.extend(0u16.to_le_bytes());
    };
    let mut out = b"PK\x03\x04".to_vec();
    common(&mut out);
    out.extend(name.as_bytes());
    out.extend(data);
    let cd = out.len() as u32;
    out.extend(b"PK\x01\x02");
    out.extend(20u16.to_le_bytes());
    common(&mut out);
    out.extend([0u8; 10]); // comment length, disk, internal and external attributes
    out.extend(0u32.to_le_bytes()); // local header offset
    out.extend(name.as_bytes());
    let cd_len = out.len() as u32 - cd;
    out.extend(b"PK\x05\x06");
    out.extend([0u8; 4]);
    out.extend(1u16.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(cd_len.to_le_bytes());
    out.extend(cd.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out
}

/// The header of an OLE compound file, as an encrypted Office document starts, and empty sectors.
fn ole() -> Vec<u8> {
    let mut d = vec![0u8; 4096];
    d[..8].copy_from_slice(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]);
    // Minor version 0x3E, major version 3, little-endian byte order mark, 512-byte sectors.
    d[24..32].copy_from_slice(&[0x3E, 0x00, 0x03, 0x00, 0xFE, 0xFF, 0x09, 0x00]);
    d
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}
