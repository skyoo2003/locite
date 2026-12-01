// SPDX-License-Identifier: GPL-3.0-or-later
//! Times `CrossEncoderReranker::score` for passage counts and lengths:
//! `cargo run --release --example rerank_bench -- <reranker id>`.

use std::path::Path;
use std::time::Instant;

use locite_lib::rag::reranker::CrossEncoderReranker;

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/..");

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let id = std::env::args().nth(1).ok_or("usage: rerank_bench <id>")?;
    let r = CrossEncoderReranker::load(&Path::new(ROOT).join("models"), &id)?;
    let text = std::fs::read_to_string(Path::new(ROOT).join("eval/corpus/gpl-3.0.txt"))?;
    let words: Vec<&str> = text.split_whitespace().collect();
    let query = "Can I distribute modified versions of the program?";
    r.score(query, &["warm up".to_string()])?;
    for words_per in [50, 150, 300] {
        for n in [10, 20, 30] {
            let passages: Vec<String> = (0..n)
                .map(|i| words[i * 40..i * 40 + words_per].join(" "))
                .collect();
            let mut ms = Vec::new();
            for _ in 0..3 {
                let t = Instant::now();
                r.score(query, &passages)?;
                ms.push(t.elapsed().as_secs_f64() * 1000.0);
            }
            ms.sort_by(f64::total_cmp);
            println!("{words_per} words x {n}: median {:.0} ms", ms[1]);
        }
    }
    Ok(())
}
