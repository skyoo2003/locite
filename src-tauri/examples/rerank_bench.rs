// SPDX-License-Identifier: GPL-3.0-or-later
//! Times `CrossEncoderReranker::score` for passage counts and lengths:
//! `cargo run --release --example rerank_bench -- <reranker id>`. Also times the eval-only
//! English rerankers of ADR-051. Add `--trial cpu:1` or `--trial metal:8` for one
//! fixed-token experiment per process (ADR-064). See evals/README.md.

#[path = "shared/bert_reranker.rs"]
mod bert_reranker;
#[path = "shared/rerank_trial.rs"]
mod rerank_trial;

use rerank_trial::{Trial, TrialReranker};

use std::path::Path;
use std::time::Instant;

use locite_lib::rag::reranker::{CrossEncoderReranker, MAX_TOKENS};

type Score = dyn Fn(&str, &[String]) -> Result<Vec<f32>, Box<dyn std::error::Error>>;

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/..");

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let id = args.next().ok_or("usage: rerank_bench <id>")?;
    if args.len() > 0 {
        return experiment(&id, Options::parse(args)?);
    }
    let models = Path::new(ROOT).join("models");
    let score: Box<Score> = if bert_reranker::IDS.contains(&id.as_str()) {
        let r = bert_reranker::BertReranker::load(&models, &id, MAX_TOKENS)?;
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

struct Options {
    trial: Trial,
    pairs: usize,
    tokens: usize,
    runs: usize,
    check: bool,
}

impl Options {
    fn parse(mut args: impl Iterator<Item = String>) -> Result<Self, Box<dyn std::error::Error>> {
        const USAGE: &str = "expected --trial cpu:1|metal:8 [--pairs 5|30] [--tokens 64|128|256|512] [--runs N] [--check]";
        let mut trial = None;
        let (mut pairs, mut tokens, mut runs, mut check) = (30, MAX_TOKENS, 30, false);
        while let Some(flag) = args.next() {
            let mut value = || args.next().ok_or(USAGE);
            match flag.as_str() {
                "--trial" => trial = Some(value()?.parse()?),
                "--pairs" => pairs = value()?.parse()?,
                "--tokens" => tokens = value()?.parse()?,
                "--runs" => runs = value()?.parse()?,
                "--check" => check = true,
                _ => return Err(USAGE.into()),
            }
        }
        if !matches!(pairs, 5 | 30) || !matches!(tokens, 64 | 128 | 256 | 512) || runs < 20 {
            return Err(
                "expected 5 or 30 pairs, 64/128/256/512 tokens and at least 20 runs".into(),
            );
        }
        Ok(Self {
            trial: trial.ok_or(USAGE)?,
            pairs,
            tokens,
            runs,
            check,
        })
    }
}

fn experiment(id: &str, o: Options) -> Result<(), Box<dyn std::error::Error>> {
    let models = Path::new(ROOT).join("models");
    let t = Instant::now();
    let r = TrialReranker::load(&models, id, o.trial, o.tokens)?;
    let load_ms = t.elapsed().as_secs_f64() * 1000.0;
    let query = "Can I distribute modified versions of the program?";
    let words: Vec<_> = include_str!("../../evals/corpus/gpl-3.0.txt")
        .split_whitespace()
        .collect();
    let passages: Vec<_> = (0..o.pairs)
        .map(|i| words[i * 40..i * 40 + o.tokens].join(" "))
        .collect();
    // Check actual lengths after pair tokenization and truncation, outside the samples.
    for p in &passages {
        let row = r
            .tokenizer
            .encode((query, p.as_str()), true)
            .map_err(|_| "tokenization failed")?;
        if row.len() != o.tokens {
            return Err("benchmark pair does not fill the requested token budget".into());
        }
    }
    println!(
        "trial={:?} pairs={} tokens={} load_ms={load_ms:.1}",
        o.trial, o.pairs, o.tokens
    );
    if o.check {
        // Include short rows and a partial batch. Keep the CPU reference out of the timed process.
        let full = r.score(query, &passages, &|| false)?;
        let mut mixed = passages.clone();
        for (i, p) in mixed.iter_mut().enumerate().step_by(2) {
            *p = words[i..i + 5].join(" ");
        }
        let padded = r.score(query, &mixed, &|| false)?;
        drop(r);
        let reference = CrossEncoderReranker::load(&models, id)?.with_max_tokens(o.tokens)?;
        for (label, input, scores) in [("full", &passages, full), ("mixed", &mixed, padded)] {
            let cpu = reference.score(query, input)?;
            let delta = max_delta(&cpu, &scores)?;
            println!(
                "{label} max_abs_logit_delta={delta:.7} same_order={}",
                order(&cpu) == order(&scores)
            );
        }
        return Ok(());
    }
    r.score(query, &passages, &|| false)?;
    let mut ms = Vec::new();
    for _ in 0..o.runs {
        let start = Instant::now();
        r.score(query, &passages, &|| false)?;
        ms.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    ms.sort_by(f64::total_cmp);
    println!(
        "n={} p50_ms={:.1} p95_ms={:.1}",
        ms.len(),
        percentile(&ms, 50),
        percentile(&ms, 95)
    );
    Ok(())
}

fn percentile(sorted: &[f64], p: usize) -> f64 {
    sorted[(sorted.len() * p).div_ceil(100) - 1]
}

fn max_delta(cpu: &[f32], trial: &[f32]) -> Result<f32, &'static str> {
    if cpu.is_empty() || cpu.len() != trial.len() || !cpu.iter().chain(trial).all(|x| x.is_finite())
    {
        return Err("invalid logit comparison");
    }
    Ok(cpu
        .iter()
        .zip(trial)
        .map(|(a, b)| (a - b).abs())
        .fold(0., f32::max))
}

fn order(scores: &[f32]) -> Vec<usize> {
    let mut indices: Vec<_> = (0..scores.len()).collect();
    indices.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]));
    indices
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_misleading_trials() {
        let parse = |s: &str| Options::parse(s.split_whitespace().map(String::from));
        assert!(parse("--trial cpu:1 --pairs 5 --tokens 64 --runs 20").is_ok());
        assert!(parse("--trial metal:8 --check").is_ok());
        for invalid in [
            "--trial metal:0",
            "--trial gpu:1",
            "--trial cpu:1 --runs 3",
            "--trial cpu:1 --tokens 513",
            "--trial cpu:1 --pairs 0",
            "--runs 30",
        ] {
            assert!(parse(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn nearest_rank_latency_and_stable_logit_order() {
        let sorted: Vec<_> = (1..=30).map(f64::from).collect();
        assert_eq!(percentile(&sorted, 50), 15.);
        assert_eq!(percentile(&sorted, 95), 29.);
        assert_eq!(order(&[0., 1., 1.]), [1, 2, 0]);
        assert_eq!(max_delta(&[1., 2.], &[1.5, 1.]).unwrap(), 1.);
        assert!(max_delta(&[0.], &[]).is_err());
        assert!(max_delta(&[0.], &[f32::NAN]).is_err());
    }
}

#[cfg(test)]
mod scoring_tests {
    use super::*;
    use locite_lib::rag::{error::RagError, reranker::RERANKERS};

    #[cfg(not(feature = "bench-metal"))]
    #[test]
    fn metal_never_falls_back_to_cpu() {
        let trial = "metal:1".parse().unwrap();
        let result = TrialReranker::load(Path::new(ROOT), RERANKERS[0], trial, 512);
        assert!(result.err().unwrap().to_string().contains("bench-metal"));
    }

    #[test]
    fn checks_catalog_before_parsing() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join(RERANKERS[0]);
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("config.json"), b"{}").unwrap();
        let trial = "cpu:1".parse().unwrap();
        let err = TrialReranker::load(dir.path(), RERANKERS[0], trial, 512)
            .err()
            .unwrap();
        assert!(matches!(
            err.downcast_ref::<RagError>(),
            Some(RagError::HashMismatch("config.json"))
        ));
    }

    #[test]
    #[ignore = "needs the catalog-pinned mmarco model"]
    fn padding_and_partial_batches_match_the_app_and_respect_cancellation() {
        let models = Path::new(ROOT).join("models");
        let id = RERANKERS[0];
        let r = TrialReranker::load(&models, id, "cpu:2".parse().unwrap(), 64).unwrap();
        let query = "How long is the notice period?";
        let passages = [
            "Thirty days.".to_string(),
            "filler ".repeat(150),
            "Thirty days.".to_string(),
        ];
        let scores = r.score(query, &passages, &|| false).unwrap();
        let app = CrossEncoderReranker::load(&models, id)
            .unwrap()
            .with_max_tokens(64)
            .unwrap();
        let reference = app.score(query, &passages).unwrap();
        assert!(max_delta(&reference, &scores).unwrap() < 1e-3);
        assert!(r.score(query, &[], &|| false).unwrap().is_empty());
        let calls = std::cell::Cell::new(0);
        assert!(matches!(
            r.score(query, &passages, &|| {
                calls.set(calls.get() + 1);
                calls.get() > 1
            }),
            Err(RagError::RerankStopped)
        ));
        assert_eq!(calls.get(), 2);
    }
}
