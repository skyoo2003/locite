// SPDX-License-Identifier: GPL-3.0-or-later
//! Builds stress corpora for `examples/stress_bench.rs` (docs/benchmarks.md).
//!
//! - `make_corpus <out> --traps [--full]`: the trap set in `<out>/traps`. `--full` adds the
//!   5,000-page PDF and the 5 GB sparse file.
//! - `make_corpus fixtures <hangul.ttf> <arabic.ttf>`: re-renders the committed images in
//!   `tests/fixtures` that the garbled-PDF traps use (tests/fixtures/README.md).
//!
//! The 2,000-file beta set is still `swift scripts/make-stress-corpus.swift <dir>` until it moves
//! here (macOS only until then).

#[path = "shared/traps.rs"]
mod traps;

use std::fs;
use std::path::Path;

use image::codecs::jpeg::JpegEncoder;
use image::ImageEncoder;
use locite_lib::ingest::pdf::pdfium;
use pdfium_render::prelude::*;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let r = match args[..] {
        ["fixtures", ko, ar] => render_fixtures(Path::new(ko), Path::new(ar)),
        [out, "--traps"] => traps::write(&Path::new(out).join("traps"), false),
        [out, "--traps", "--full"] => traps::write(&Path::new(out).join("traps"), true),
        _ => Err("usage: make_corpus <out> --traps [--full] | make_corpus fixtures <hangul.ttf> <arabic.ttf>\n\
                  The 2,000-file set: swift scripts/make-stress-corpus.swift <out>".into()),
    };
    if let Err(e) = r {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

/// Renders the UDHR lines with system fonts into the committed JPEGs in `tests/fixtures`. A one-off:
/// rerun only to change the fixtures (tests/fixtures/README.md).
fn render_fixtures(hangul_font: &Path, arabic_font: &Path) -> traps::R<()> {
    let dir = Path::new(traps::ROOT).join("tests/fixtures");
    // PDFium lays code points out left to right with no bidi, so Arabic is reversed to read right
    // to left.
    let ar: Vec<String> = traps::AR_LINES
        .iter()
        .map(|l| l.chars().rev().collect())
        .collect();
    let ar: Vec<&str> = ar.iter().map(String::as_str).collect();
    for (lines, font, name) in [
        (traps::KO_LINES, hangul_font, "ko"),
        (&ar[..], arabic_font, "ar"),
    ] {
        let pdfium = pdfium(&traps::library())?;
        let mut doc = pdfium.create_new_pdf()?;
        let font = doc.fonts_mut().load_true_type_from_file(font, true)?;
        let mut page = doc.pages_mut().create_page_at_end(PdfPagePaperSize::a4())?;
        for (i, line) in lines.iter().enumerate() {
            let (x, y) = traps::line_origin(i);
            page.objects_mut().create_text_object(
                PdfPoints::new(x),
                PdfPoints::new(y),
                line,
                font,
                PdfPoints::new(traps::FONT_SIZE),
            )?;
        }
        let img = page
            .render_with_config(&PdfRenderConfig::new().set_target_width(1240))?
            .as_image()?
            .to_luma8();
        let mut jpg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpg, 80).write_image(
            img.as_raw(),
            img.width(),
            img.height(),
            image::ExtendedColorType::L8,
        )?;
        fs::write(dir.join(format!("udhr1-{name}.jpg")), jpg)?;
    }
    Ok(())
}
