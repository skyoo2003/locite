// SPDX-License-Identifier: GPL-3.0-or-later
// Prevents an extra console window on Windows in release.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() == Some(locite_lib::ingest::isolate::HELPER_ARG.as_ref()) {
        let pdfium = std::path::PathBuf::from(args.next().unwrap_or_default());
        locite_lib::ingest::isolate::serve_parsers(&pdfium);
    }
    locite_lib::run();
}
