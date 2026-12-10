// SPDX-License-Identifier: GPL-3.0-or-later
//! The 2,000-file beta stress set (docs/benchmarks.md, "Beta stress set"). Text is shuffled
//! sentences from the public texts in `evals/corpus`, so the set holds no private content.
//! Deterministic: the same bytes on every run with the same PDFium build.

use std::fs;
use std::path::Path;

use image::codecs::jpeg::JpegEncoder;
use image::ImageEncoder;
use locite_lib::ingest::pdf::pdfium;
use pdfium_render::prelude::*;

use crate::traps::{self, docx, pdf, stream, text_lines, Text, A4, HELVETICA, R};

pub const FILES: usize = 2000;
const SCANNED: usize = 200;
const BOOK_PAGES: [usize; 2] = [520, 610];
const LOCKED: usize = 10;
/// Two 0-byte files of each.
const EMPTY: [&str; 5] = ["txt", "md", "pdf", "docx", "png"];
const BROKEN_DOCX: usize = 10;
const DOCX: usize = 300;
const TEXT_PDF: usize = 400;
const MD: usize = 368;
const TXT: usize = FILES
    - SCANNED
    - BOOK_PAGES.len()
    - LOCKED
    - 2 * EMPTY.len()
    - BROKEN_DOCX
    - DOCX
    - TEXT_PDF
    - MD;

/// Writes the set into `out`, replacing it.
pub fn write(out: &Path) -> R<()> {
    if out.exists() {
        fs::remove_dir_all(out)?;
    }
    fs::create_dir_all(out)?;
    let put = |name: String, bytes: &[u8]| fs::write(out.join(name), bytes);
    let mut text = Text::new()?;
    let pdfium = pdfium(&traps::library())?;

    for i in 0..TXT {
        put(format!("note{i:04}.txt"), text.body(3000).as_bytes())?;
    }
    for i in 0..MD {
        let md = format!("# Section {i}\n\n{}", text.body(3000));
        put(format!("page{i:04}.md"), md.as_bytes())?;
    }
    for i in 0..TEXT_PDF {
        put(format!("report{i:04}.pdf"), &text_pdf(&mut text, 1 + i % 3))?;
    }
    for i in 0..SCANNED {
        put(
            format!("scan{i:04}.pdf"),
            &scanned(pdfium, &mut text, 1 + i % 2)?,
        )?;
    }
    for (i, pages) in BOOK_PAGES.into_iter().enumerate() {
        put(format!("book{i}.pdf"), &text_pdf(&mut text, pages))?;
    }
    for i in 0..LOCKED {
        put(format!("locked{i:02}.pdf"), &locked(&mut text)?)?;
    }
    for (i, ext) in EMPTY.iter().enumerate() {
        for j in 0..2 {
            put(format!("empty{i}{j}.{ext}"), b"")?;
        }
    }
    for i in 0..DOCX {
        put(format!("memo{i:04}.docx"), &docx(&text.body(3000))?)?;
    }
    // Broken DOCX: half are truncated zips, half are text with a .docx name.
    for i in DOCX..DOCX + BROKEN_DOCX {
        let bytes = if i % 2 == 0 {
            let whole = docx(&text.body(3000))?;
            whole[..whole.len() / 2].to_vec()
        } else {
            text.body(500).into_bytes()
        };
        put(format!("memo{i:04}.docx"), &bytes)?;
    }

    let n = fs::read_dir(out)?.count();
    println!("make_corpus: {n} files in {}", out.display());
    if n != FILES {
        return Err(format!("expected {FILES} files, wrote {n}").into());
    }
    Ok(())
}

/// A text PDF of `pages` full A4 pages of Helvetica 11, about 4 KB of text each.
fn text_pdf(text: &mut Text, pages: usize) -> Vec<u8> {
    let content: Vec<_> = (0..pages)
        .map(|_| text_lines(&text.body(4000), 50.0, 790.0, 11.0, 14.0, 95))
        .collect();
    pdf(&[HELVETICA.to_vec()], "/Font << /F1 3 0 R >>", &content, A4)
}

/// A PDF whose pages are only grayscale 150 dpi pictures of text, as a scanner makes: no text layer.
fn scanned(pdfium: &Pdfium, text: &mut Text, pages: usize) -> R<Vec<u8>> {
    let source = text_pdf(text, pages);
    let doc = pdfium.load_pdf_from_byte_slice(&source, None)?;
    let (mut images, mut content) = (Vec::new(), Vec::new());
    for (i, page) in doc.pages().iter().enumerate() {
        let width = (A4.0 * 150.0 / 72.0) as i32;
        let img = page
            .render_with_config(&PdfRenderConfig::new().set_target_width(width))?
            .as_image()?
            .to_luma8();
        let mut jpg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpg, 85).write_image(
            img.as_raw(),
            img.width(),
            img.height(),
            image::ExtendedColorType::L8,
        )?;
        images.push(stream(
            &format!(
                "/Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /DCTDecode",
                img.width(),
                img.height()
            ),
            &jpg,
        ));
        content.push(format!("q {} 0 0 {} 0 0 cm /Im{i} Do Q", A4.0, A4.1).into_bytes());
    }
    let names: String = (0..images.len())
        .map(|i| format!("/Im{i} {} 0 R ", 3 + i))
        .collect();
    Ok(pdf(
        &images,
        &format!("/XObject << {names}>>"),
        &content,
        A4,
    ))
}

/// A one-page text PDF behind the standard security handler, so a reader asks for a password and
/// opening it without one fails as encrypted.
// shortcut: /O and /U match no password and the streams stay plain, so nothing opens it; derive
// them with MD5 and RC4 if a bench ever needs to open it with a password.
fn locked(text: &mut Text) -> R<Vec<u8>> {
    let key = "AB".repeat(32);
    let encrypt =
        format!("<< /Filter /Standard /V 1 /R 2 /Length 40 /P -4 /O <{key}> /U <{key}> >>");
    let page = text_lines(&text.body(4000), 50.0, 790.0, 11.0, 14.0, 95);
    let mut bytes = pdf(
        &[HELVETICA.to_vec(), encrypt.into_bytes()],
        "/Font << /F1 3 0 R >>",
        &[page],
        A4,
    );
    // The trailer comes after the xref table, so growing it moves no object offset.
    let root = b"/Root 1 0 R >>";
    let at = bytes
        .windows(root.len())
        .rposition(|w| w == root)
        .ok_or("no trailer")?;
    let id = "00".repeat(16);
    bytes.splice(
        at..at + root.len(),
        format!("/Root 1 0 R /Encrypt 4 0 R /ID [<{id}> <{id}>] >>").into_bytes(),
    );
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pdfium() -> &'static Pdfium {
        locite_lib::ingest::pdf::pdfium(&traps::library()).unwrap()
    }

    #[test]
    fn locked_pdf_asks_for_a_password() {
        let bytes = locked(&mut Text::new().unwrap()).unwrap();
        let err = pdfium().load_pdf_from_byte_slice(&bytes, None).err();
        assert!(
            matches!(
                err,
                Some(PdfiumError::PdfiumLibraryInternalError(
                    PdfiumInternalError::PasswordError
                ))
            ),
            "{err:?}"
        );
    }

    #[test]
    fn scanned_pdf_has_pictures_and_no_text() {
        let pdfium = pdfium();
        let bytes = scanned(pdfium, &mut Text::new().unwrap(), 2).unwrap();
        let doc = pdfium.load_pdf_from_byte_slice(&bytes, None).unwrap();
        assert_eq!(doc.pages().len(), 2);
        for page in doc.pages().iter() {
            assert_eq!(page.text().unwrap().all().trim(), "");
            assert_eq!(page.objects().len(), 1);
        }
    }

    #[test]
    fn text_pdf_holds_its_text_on_each_page() {
        let pdfium = pdfium();
        let bytes = text_pdf(&mut Text::new().unwrap(), 3);
        let doc = pdfium.load_pdf_from_byte_slice(&bytes, None).unwrap();
        assert_eq!(doc.pages().len(), 3);
        for page in doc.pages().iter() {
            assert!(page.text().unwrap().all().len() > 3000);
        }
    }
}
