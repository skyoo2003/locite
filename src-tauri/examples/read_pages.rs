// SPDX-License-Identifier: GPL-3.0-or-later
//! Reads JPEG images and one-page scanned PDFs as indexing does, and writes each page's text to
//! `<out dir>/<file stem>.txt`. Prints one JSON line per page with the seconds it took.
//! `cargo run --release --example read_pages -- <apple | vision model id> <out dir> <file>...`
//! A vision model needs `scripts/fetch-models.sh <id>`, and PDFs need `scripts/fetch-pdfium.sh`.

use std::error::Error;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use locite_lib::ingest::image::ImageParser;
use locite_lib::ingest::ocr::{self, OcrEngine};
use locite_lib::ingest::pdf::PdfParser;
use locite_lib::rag::vision::VisionReader;

const PDFIUM: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/vendor/pdfium/lib/libpdfium.dylib"
);
const MODELS_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../models");

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [reader, out, files @ ..] = args.as_slice() else {
        return Err("usage: read_pages <apple | vision model id> <out dir> <file>...".into());
    };
    let engine: Arc<dyn OcrEngine> = if reader == "apple" {
        Arc::from(ocr::default_engine())
    } else {
        Arc::new(VisionReader::new(Path::new(MODELS_DIR), reader)?)
    };
    let image = ImageParser::jpeg(engine.clone());
    let pdf = PdfParser::new(Path::new(PDFIUM), engine)?;
    std::fs::create_dir_all(out)?;
    for file in files.iter().map(Path::new) {
        let stem = file.file_stem().ok_or("no file name")?.to_string_lossy();
        let bytes = std::fs::read(file)?;
        let started = Instant::now();
        let page = if file.extension().is_some_and(|e| e == "pdf") {
            pdf.ocr_bytes(bytes, 1)?
        } else {
            image.ocr_bytes(bytes)?
        };
        let seconds = started.elapsed().as_secs_f64();
        let text = page.unit.map(|u| u.text).unwrap_or_default();
        println!(
            "{}",
            serde_json::json!({"page": stem, "seconds": seconds, "chars": text.chars().count()})
        );
        std::fs::write(Path::new(out).join(format!("{stem}.txt")), text)?;
    }
    Ok(())
}
