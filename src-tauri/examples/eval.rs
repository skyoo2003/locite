// SPDX-License-Identifier: GPL-3.0-or-later
//! Retrieval eval:
//! `cargo run --example eval -- [--model <id>] [--rerank <id>[:<top n>[:<max tokens>]]]...
//! [--fusion <spec>]... [--save <out.json>] [--baseline <in.json>] [<queries.jsonl> <corpus_dir>...]`.
//! Defaults to `eval/queries.jsonl` over `eval/corpus` and the first catalog embedding model
//! (run `scripts/fetch-models.sh` first). Indexes every corpus dir into a throwaway encrypted
//! DB, then prints nDCG@10, Recall@5, MRR@10 and p50/p95 latency per search mode and the
//! top_score split for no-answer queries. `--save` writes per-query nDCG@10; `--baseline`
//! compares against such a file and prints the Loss Rate (share of queries that got worse).
//! Each `--rerank` adds a Hybrid run through that cross-encoder over the same index, compared
//! against the baseline's Hybrid run. Each `--fusion rrf:<k>:<vector weight>|convex:<alpha>|dbsf`
//! adds Hybrid runs with that fusion, without and with each `--rerank`, named `Hybrid@<spec>`
//! and compared against the baseline's run of the same name without `@<spec>`.

use std::collections::BTreeMap;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use locite_lib::ingest::chunker::ChunkerConfig;
use locite_lib::ingest::parser::ParserRegistry;
use locite_lib::ingest::pipeline::index_folder_once;
use locite_lib::rag::embedder::{CandleEmbedder, MODELS};
use locite_lib::rag::hybrid::{Fusion, NoopReranker, SearchMode, SearchResults, SearchService};
use locite_lib::rag::reranker::{CrossEncoderReranker, MAX_TOKENS, TOP_N};
use locite_lib::rag::vector_store::SearchFilter;
use locite_lib::storage::db::Db;
use locite_lib::storage::keychain::DbKey;

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
const LIMIT: usize = 10;
const MODES: [SearchMode; 3] = [
    SearchMode::VectorOnly,
    SearchMode::KeywordOnly,
    SearchMode::Hybrid,
];

#[derive(serde::Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
#[serde(rename_all = "snake_case")]
enum Kind {
    ProperNoun,
    Clause,
    Numeric,
    Concept,
    NoAnswer,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Relevant {
    file: String,
    anchor: String,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Query {
    id: String,
    query: String,
    kind: Kind,
    relevant: Vec<Relevant>,
}

/// Per-query nDCG@10 by mode name, as `--save` writes and `--baseline` reads.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    model: String,
    modes: BTreeMap<String, BTreeMap<String, f64>>,
}

struct Run<'a> {
    name: String,
    mode: SearchMode,
    fusion: Fusion,
    rerank: Option<&'a Rerank>,
}

/// One `--rerank` run.
struct Rerank {
    id: String,
    top_n: usize,
    max_tokens: usize,
}

struct Args {
    model: String,
    rerank: Vec<Rerank>,
    fusion: Vec<(String, Fusion)>,
    save: Option<PathBuf>,
    baseline: Option<PathBuf>,
    queries: PathBuf,
    corpora: Vec<PathBuf>,
}

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

fn parse_args() -> Result<Args, Box<dyn Error>> {
    const USAGE: &str = "usage: eval [--model <id>] [--rerank <id>[:<top n>[:<max tokens>]]]... \
                         [--fusion rrf:<k>:<vector weight>|convex:<alpha>|dbsf]... [--save <out.json>] [--baseline <in.json>] [<queries.jsonl> <corpus_dir>...]";
    let mut a = Args {
        model: MODELS[0].id.to_string(),
        rerank: Vec::new(),
        fusion: Vec::new(),
        save: None,
        baseline: None,
        queries: Path::new(ROOT).join("eval/queries.jsonl"),
        corpora: vec![Path::new(ROOT).join("eval/corpus")],
    };
    let mut rest = Vec::new();
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = || it.next().ok_or(USAGE);
        match arg.as_str() {
            "--model" => a.model = value()?,
            "--rerank" => {
                let v = value()?;
                let mut parts = v.split(':');
                let id = parts.next().unwrap_or_default().to_string();
                let top_n = parts.next().map_or(Ok(TOP_N), str::parse)?;
                let max_tokens = parts.next().map_or(Ok(MAX_TOKENS), str::parse)?;
                a.rerank.push(Rerank {
                    id,
                    top_n,
                    max_tokens,
                });
            }
            "--fusion" => {
                let v = value()?;
                let parts: Vec<&str> = v.split(':').collect();
                let f = match parts[..] {
                    ["rrf", k, w] => Fusion::Rrf {
                        k: k.parse()?,
                        vector_weight: w.parse()?,
                    },
                    ["convex", alpha] => Fusion::Convex {
                        alpha: alpha.parse()?,
                    },
                    ["dbsf"] => Fusion::Dbsf,
                    _ => return Err(USAGE.into()),
                };
                a.fusion.push((v, f));
            }
            "--save" => a.save = Some(value()?.into()),
            "--baseline" => a.baseline = Some(value()?.into()),
            _ if arg.starts_with("--") => return Err(USAGE.into()),
            _ => rest.push(PathBuf::from(arg)),
        }
    }
    match rest.len() {
        0 => {}
        1 => return Err(USAGE.into()),
        _ => {
            a.queries = rest.remove(0);
            a.corpora = rest;
        }
    }
    Ok(a)
}

fn norm(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn load_queries(path: &Path, corpora: &[PathBuf]) -> Result<Vec<Query>, Box<dyn Error>> {
    let mut out = Vec::new();
    for (i, line) in std::fs::read_to_string(path)?.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let q: Query =
            serde_json::from_str(line).map_err(|e| format!("queries line {}: {e}", i + 1))?;
        if (q.kind == Kind::NoAnswer) != q.relevant.is_empty() {
            return Err(format!("{}: relevant must be empty iff kind is no_answer", q.id).into());
        }
        if let Some(r) = q
            .relevant
            .iter()
            .find(|r| !corpora.iter().any(|c| c.join(&r.file).is_file()))
        {
            return Err(format!("{}: {} is not in the corpus", q.id, r.file).into());
        }
        if out.iter().any(|o: &Query| o.id == q.id) {
            return Err(format!("{}: duplicate id", q.id).into());
        }
        out.push(q);
    }
    if out.is_empty() {
        return Err("no queries".into());
    }
    Ok(out)
}

struct Scores {
    /// Share of `relevant` found in the top 5.
    recall5: f64,
    /// 1/rank of the first relevant hit within the top 10.
    rr: f64,
    /// Binary-gain nDCG@10: a hit gains 1 when it covers a relevant entry no earlier hit
    /// covered, so one entry never counts twice.
    ndcg10: f64,
}

fn score(db: &Db, q: &Query, r: &SearchResults) -> Result<Scores, Box<dyn Error>> {
    let mut covered = vec![false; q.relevant.len()];
    let mut in5 = vec![false; q.relevant.len()];
    let (mut rr, mut dcg) = (0.0, 0.0);
    for (rank, hit) in r.hits.iter().take(LIMIT).enumerate() {
        let text: String = db.read(|c| {
            c.query_row(
                "SELECT text FROM chunks WHERE id = ?1",
                [hit.chunk_id],
                |r| r.get(0),
            )
        })?;
        let text = norm(&text);
        let mut gained = false;
        for (i, rel) in q.relevant.iter().enumerate() {
            if hit.rel_path != rel.file || !text.contains(&norm(&rel.anchor)) {
                continue;
            }
            if rr == 0.0 {
                rr = 1.0 / (rank + 1) as f64;
            }
            in5[i] |= rank < 5;
            if !covered[i] && !gained {
                covered[i] = true;
                gained = true;
                dcg += 1.0 / (rank as f64 + 2.0).log2();
            }
        }
    }
    let ideal: f64 = (0..q.relevant.len().min(LIMIT))
        .map(|i| 1.0 / (i as f64 + 2.0).log2())
        .sum();
    Ok(Scores {
        recall5: in5.iter().filter(|f| **f).count() as f64 / in5.len() as f64,
        rr,
        ndcg10: dcg / ideal,
    })
}

/// An anchor that no chunk of its file contains (split by a chunk boundary, or changed by the
/// parser) would score as a miss in every mode, so it is an error.
fn check_anchors(db: &Db, queries: &[Query]) -> Result<(), Box<dyn Error>> {
    let mut bad = Vec::new();
    for q in queries {
        for rel in &q.relevant {
            let texts: Vec<String> = db.read(|c| {
                c.prepare(
                    "SELECT c.text FROM chunks c JOIN documents d ON d.id = c.doc_id
                     WHERE d.rel_path = ?1",
                )?
                .query_map([&rel.file], |r| r.get(0))?
                .collect()
            })?;
            let anchor = norm(&rel.anchor);
            if !texts.iter().any(|t| norm(t).contains(&anchor)) {
                bad.push(format!(
                    "{}: no chunk of {} contains its anchor",
                    q.id, rel.file
                ));
            }
        }
    }
    if bad.is_empty() {
        Ok(())
    } else {
        Err(bad.join("\n").into())
    }
}

fn dist(name: &str, v: &mut [f32]) {
    if v.is_empty() {
        println!("  {name}: none");
        return;
    }
    v.sort_by(f32::total_cmp);
    let list: Vec<String> = v.iter().map(|s| format!("{s:.3}")).collect();
    println!(
        "  {name} (n={}): min {:.3}  p50 {:.3}  max {:.3}\n    [{}]",
        v.len(),
        v[0],
        v[v.len() / 2],
        v[v.len() - 1],
        list.join(", ")
    );
}

/// Nearest-rank percentile of an unsorted sample.
fn percentile(v: &mut [f64], p: f64) -> f64 {
    v.sort_by(f64::total_cmp);
    let rank = ((p * v.len() as f64).ceil() as usize).clamp(1, v.len());
    v[rank - 1]
}

fn run() -> Result<(), Box<dyn Error>> {
    let args = parse_args()?;
    let queries = load_queries(&args.queries, &args.corpora)?;
    let baseline: Option<Saved> = match &args.baseline {
        Some(p) => Some(serde_json::from_str(&std::fs::read_to_string(p)?)?),
        None => None,
    };

    let tmp = tempfile::tempdir()?;
    let db = Db::open(&tmp.path().join("eval.db"), &DbKey::generate()?)?;
    let embedder = Arc::new(CandleEmbedder::load(
        &Path::new(ROOT).join("models"),
        &args.model,
    )?);
    println!("model: {}", args.model);
    for corpus in &args.corpora {
        let t = Instant::now();
        let report = index_folder_once(
            &db,
            &ParserRegistry::new(),
            corpus,
            &ChunkerConfig::default(),
            &*embedder,
            &*embedder,
        )?;
        println!(
            "indexed {} in {:.1} s: {report:?}",
            corpus.display(),
            t.elapsed().as_secs_f64()
        );
        if report.failed > 0 {
            return Err("some corpus files failed to index".into());
        }
    }
    let chunks: i64 = db.read(|c| c.query_row("SELECT count(*) FROM chunks", [], |r| r.get(0)))?;
    println!("chunks: {chunks}");
    check_anchors(&db, &queries)?;
    let mut runs: Vec<Run> = MODES
        .iter()
        .map(|m| Run {
            name: format!("{m:?}"),
            mode: *m,
            fusion: Fusion::default(),
            rerank: None,
        })
        .collect();
    let fusions = std::iter::once((String::new(), Fusion::default()))
        .chain(args.fusion.iter().map(|(spec, f)| (format!("@{spec}"), *f)));
    for (i, (suffix, fusion)) in fusions.enumerate() {
        let reranks = args.rerank.iter().map(Some);
        let reranks: Vec<Option<&Rerank>> = if i == 0 {
            reranks.collect()
        } else {
            std::iter::once(None).chain(reranks).collect()
        };
        for rerank in reranks {
            let tail = rerank.map_or(String::new(), |r| {
                format!("+{}:{}:{}", r.id, r.top_n, r.max_tokens)
            });
            runs.push(Run {
                name: format!("Hybrid{suffix}{tail}"),
                mode: SearchMode::Hybrid,
                fusion,
                rerank,
            });
        }
    }
    if let Some(b) = &baseline {
        println!("baseline model: {}", b.model);
    }

    let answerable = queries.iter().filter(|q| q.kind != Kind::NoAnswer).count();
    let mut saved = Saved {
        model: args.model.clone(),
        modes: BTreeMap::new(),
    };
    for Run {
        name,
        mode,
        fusion,
        rerank,
    } in runs
    {
        let service =
            SearchService::new(embedder.clone(), Box::new(NoopReranker)).with_fusion(fusion);
        if let Some(r) = rerank {
            let r = CrossEncoderReranker::load(&Path::new(ROOT).join("models"), &r.id)?
                .with_limits(r.top_n, r.max_tokens)?;
            service.set_reranker(Box::new(r));
        }
        let (mut recall, mut mrr, mut ndcg) = (0.0, 0.0, 0.0);
        let mut by_kind: BTreeMap<Kind, (f64, f64, usize)> = BTreeMap::new();
        let (mut top_none, mut top_ans) = (Vec::new(), Vec::new());
        let mut misses = Vec::new();
        let mut per_query = BTreeMap::new();
        let mut ms = Vec::new();
        for q in &queries {
            let t = Instant::now();
            let r = service.search(&db, &q.query, mode, &SearchFilter::default(), LIMIT)?;
            ms.push(t.elapsed().as_secs_f64() * 1000.0);
            // A reranked run shows the cross-encoder's top logit: the candidate no-answer signal.
            let top = match rerank {
                Some(_) => r.hits.first().map_or(f32::NEG_INFINITY, |h| h.score),
                None => r.top_score,
            };
            if q.kind == Kind::NoAnswer {
                top_none.push(top);
                continue;
            }
            top_ans.push(top);
            let s = score(&db, q, &r)?;
            recall += s.recall5;
            mrr += s.rr;
            ndcg += s.ndcg10;
            per_query.insert(q.id.clone(), s.ndcg10);
            let k = by_kind.entry(q.kind).or_default();
            k.0 += s.ndcg10;
            k.1 += s.recall5;
            k.2 += 1;
            if s.recall5 < 1.0 {
                let first = if s.rr > 0.0 {
                    format!("first relevant at rank {}", (1.0 / s.rr).round())
                } else {
                    "no relevant hit in top 10".into()
                };
                misses.push(format!(
                    "  {} {mode:?}: recall@5 {:.2}, {first}",
                    q.id, s.recall5
                ));
            }
        }
        let n = answerable.max(1) as f64;
        println!("\n== {name} ==");
        println!(
            "nDCG@10 {:.3}  Recall@5 {:.3}  MRR@10 {:.3}  (answerable n={answerable})",
            ndcg / n,
            recall / n,
            mrr / n
        );
        println!(
            "latency ms: p50 {:.1}  p95 {:.1}  (n={})",
            percentile(&mut ms, 0.5),
            percentile(&mut ms, 0.95),
            ms.len()
        );
        for (kind, (nd, rc, count)) in &by_kind {
            let c = *count as f64;
            println!(
                "  {kind:?}: nDCG@10 {:.3}  Recall@5 {:.3} (n={count})",
                nd / c,
                rc / c
            );
        }
        if misses.is_empty() {
            println!("misses: none");
        } else {
            println!("misses:\n{}", misses.join("\n"));
        }
        if mode == SearchMode::Hybrid {
            println!(
                "{}:",
                if rerank.is_some() {
                    "top hit score"
                } else {
                    "top_score"
                }
            );
            dist("no_answer", &mut top_none);
            dist("answerable", &mut top_ans);
        }
        // `Hybrid@spec+rerank` falls back to `Hybrid+rerank`, then to `Hybrid`.
        let plain = match name.split_once('@') {
            Some((head, rest)) => format!("{head}{}", rest.find('+').map_or("", |i| &rest[i..])),
            None => name.clone(),
        };
        let base = baseline.as_ref().and_then(|b| {
            b.modes
                .get(&name)
                .or_else(|| b.modes.get(&plain))
                .or_else(|| b.modes.get("Hybrid").filter(|_| rerank.is_some()))
        });
        if let Some(old) = base {
            compare(old, &per_query);
        }
        saved.modes.insert(name, per_query);
    }
    if let Some(p) = &args.save {
        std::fs::write(p, serde_json::to_string_pretty(&saved)? + "\n")?;
        println!("\nsaved per-query nDCG@10 to {}", p.display());
    }
    Ok(())
}

/// Loss Rate: the share of queries in both runs whose nDCG@10 dropped, with the drops listed.
fn compare(old: &BTreeMap<String, f64>, new: &BTreeMap<String, f64>) {
    const EPS: f64 = 1e-9;
    let mut drops: Vec<(&String, f64, f64)> = new
        .iter()
        .filter_map(|(id, &n)| old.get(id).map(|&o| (id, o, n)))
        .collect();
    let shared = drops.len();
    let gains = drops.iter().filter(|(_, o, n)| *n > o + EPS).count();
    drops.retain(|(_, o, n)| *n < o - EPS);
    drops.sort_by(|a, b| (a.2 - a.1).total_cmp(&(b.2 - b.1)));
    println!(
        "vs baseline: Loss Rate {:.3} ({} of {shared} worse, {gains} better)",
        drops.len() as f64 / shared.max(1) as f64,
        drops.len()
    );
    for (id, o, n) in drops {
        println!("  {id}: {o:.3} -> {n:.3} ({:+.3})", n - o);
    }
}
