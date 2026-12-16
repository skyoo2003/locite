// SPDX-License-Identifier: GPL-3.0-or-later
//! Runs the answer support check (ADR-074) over saved claims:
//! `cargo run --release --example check_bench -- <claims.jsonl>`.
//! `eval --answer` writes the claims with `EVAL_CLAIMS=<file>`: each question with the sentences
//! the citation guard passed and the sources they cite. Prints one JSON line per question with the
//! verdicts and the time the check took.

use std::error::Error;
use std::path::Path;
use std::time::Instant;

use locite_lib::rag::synthesizer::{self, AnswerSentence, Llama, Llm, Source};
use locite_lib::storage::db::ChunkId;
use tokio_util::sync::CancellationToken;

#[derive(serde::Deserialize)]
struct Claims {
    id: String,
    query: String,
    sentences: Vec<AnswerSentence>,
    sources: Vec<ClaimSource>,
}

#[derive(serde::Deserialize)]
struct ClaimSource {
    chunk_id: i64,
    file_name: String,
    section: Option<String>,
    text: String,
}

fn main() -> Result<(), Box<dyn Error>> {
    let Some(path) = std::env::args().nth(1) else {
        return Err("usage: check_bench <claims.jsonl>".into());
    };
    let llm = Llama::new(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../models"),
        locite_lib::rag::synthesizer::DEFAULT_LLM,
    )?;
    llm.count_tokens("warm up")?;
    for line in std::fs::read_to_string(path)?.lines() {
        let c: Claims = serde_json::from_str(line)?;
        let sources: Vec<Source> = c
            .sources
            .into_iter()
            .map(|s| Source {
                chunk_id: ChunkId(s.chunk_id),
                file_name: s.file_name,
                page: None,
                section: s.section,
                text: s.text,
            })
            .collect();
        let t = Instant::now();
        let verdicts = synthesizer::support(
            &llm,
            &c.query,
            &c.sentences,
            &sources,
            &CancellationToken::new(),
        )?;
        println!(
            "{}",
            serde_json::json!({
                "id": c.id,
                "verdicts": verdicts.iter().map(|v| format!("{v:?}")).collect::<Vec<_>>(),
                "ms": t.elapsed().as_millis(),
            })
        );
    }
    Ok(())
}
