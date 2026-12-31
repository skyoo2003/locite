# Test fixtures

Tests build their inputs in code and write them to temporary directories:

- PDF tests in `src-tauri/src/ingest/pdf.rs` create PDFs with PDFium (`build`) using synthetic text.
- Image and OCR tests in `src-tauri/src/ingest/image.rs` encode synthetic images with the `image` crate.
- Ingestion, watcher, and search tests write short made-up text files into a `tempfile` directory.

The retrieval eval corpus lives in `evals/corpus/`, and the source and license of each file are listed in [evals/README.md](../../evals/README.md).

## Adding a fixture

Prefer generating the input in the test. When a file must be checked in:

1. Make it yourself from invented text, or take it from a public source whose license allows redistribution in a GPL-3.0-or-later project.
2. Never use a real private document, a real query, a real file path, or a key, even if it seems harmless.
3. Add a row to the table below in the same change.

| File | Source | License |
| --- | --- | --- |
| `udhr1-ko.jpg` | Article 1 of the Universal Declaration of Human Rights (UN, 1948), Korean text, in four lines | The UN lets the Declaration and its translations be reproduced freely |
| `udhr1-ar.jpg` | The same article in Arabic, in three lines, with the tanween marks dropped | Same |
| `ocr-ko.jpg` | Ten characters of 개인정보 보호법, from `evals/ko/corpus` | A statute, not protected by copyright ([evals/README.md](../../evals/README.md)) |
| `ocr-ja.jpg` | Ten characters of 個人情報の保護に関する法律, from `evals/ja/corpus` | Same |
| `ocr-zh.jpg` | Ten characters of a Chinese statute, from `evals/zh/corpus` | Same |

### The UDHR images

The garbled-PDF traps T10 and T11 (`src-tauri/examples/shared/traps.rs`, docs/benchmarks.md) draw these images under a text layer that extracts wrong, so OCR can still recover the real text. They are 1240x1754 grayscale JPEGs, an A4 page at 150 dpi, with the lines in `KO_LINES` and `AR_LINES` at 18 pt. They were made once on macOS with:

```sh
cd src-tauri
cargo run --release --example make_corpus -- fixtures \
  /System/Library/Fonts/Supplemental/AppleGothic.ttf /System/Library/Fonts/SFArabic.ttf
```

PDFium draws the text with those system fonts and renders it to pixels. The images hold no font data. PDFium lays code points out left to right with no bidi, so each Arabic line is reversed before drawing, and its letter joins may differ from properly shaped text. Rerun the command only to change the text, and commit the new images with it.

### The OCR images

`src-tauri/src/ingest/ocr.rs` reads these with Apple Vision to check that each page is read in its own language (ADR-145). They are 700x160 grayscale JPEGs, one line at 30 px in the macOS system font of the language.
