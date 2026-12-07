// SPDX-License-Identifier: GPL-3.0-or-later
//! Times `CrossEncoderReranker::score` for passage counts and lengths:
//! `cargo run --release --example rerank_bench -- <reranker id>`. Also times the eval-only
//! English rerankers of ADR-051.

#[path = "shared/bert_reranker.rs"]
mod bert_reranker;

use std::path::Path;
use std::time::Instant;

use locite_lib::rag::reranker::{CrossEncoderReranker, MAX_TOKENS};

type Score = dyn Fn(&str, &[String]) -> Result<Vec<f32>, Box<dyn std::error::Error>>;

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/..");

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let id = std::env::args().nth(1).ok_or("usage: rerank_bench <id>")?;
    let models = Path::new(ROOT).join("models");
    let score: Box<Score> = if bert_reranker::IDS.contains(&id.as_str()) {
        let r = bert_reranker::BertReranker::load(&models, &id, 30, MAX_TOKENS)?;
        Box::new(move |q, p| r.score(q, p))
    } else {
        let r = CrossEncoderReranker::load(&models, &id)?;
        Box::new(move |q, p| Ok(r.score(q, p)?))
    };
    let text = std::fs::read_to_string(Path::new(ROOT).join("evals/corpus/gpl-3.0.txt"))?;
    let words: Vec<&str> = text.split_whitespace().collect();
    let query = "Can I distribute modified versions of the program?";
    score(query, &["warm up".to_string()])?;
    for words_per in [50, 150, 300] {
        for n in [10, 20, 30] {
            let passages: Vec<String> = (0..n)
                .map(|i| words[i * 40..i * 40 + words_per].join(" "))
                .collect();
            let mut ms = Vec::new();
            for _ in 0..3 {
                let t = Instant::now();
                score(query, &passages)?;
                ms.push(t.elapsed().as_secs_f64() * 1000.0);
            }
            ms.sort_by(f64::total_cmp);
            println!("{words_per} words x {n}: median {:.0} ms", ms[1]);
        }
    }
    Ok(())
}
