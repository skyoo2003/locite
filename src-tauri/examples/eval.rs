// SPDX-License-Identifier: GPL-3.0-or-later
//! Retrieval eval:
//! `cargo run --example eval -- [--model <id>] [--rerank <id>[:<top n>[:<max tokens>]]]...
//! [--trial cpu:<batch>|metal:<batch>] [--during-generation]
//! [--weights <spec>]... [--save <out.json>] [--baseline <in.json>] [--report <out.md>]
//! [<queries.jsonl> <corpus_dir>...]`.
//! Defaults to `evals/queries.jsonl` over `evals/corpus` and the first catalog embedding model
//! (run `scripts/fetch-models.sh` first). Indexes every corpus dir into a throwaway encrypted
//! DB, then prints nDCG@10, Recall@5, Precision@5, MRR@10 and p50/p95 latency per search mode and the
//! top_score split and EvidenceGuard levels for no-answer queries (`EVAL_SIGNALS=1` lists each
//! query's signals). `--save` writes the per-query scores, the latency, and where they were
//! measured; `--baseline` compares against such a file and prints the Loss Rate (share of queries
//! that got worse). `--report` writes the run and that comparison as Markdown for a pull request,
//! with no query, reply, file name, or path in it.
//! Each `--rerank` adds a Hybrid run through that cross-encoder over the same index, compared
//! against the baseline's Hybrid run. Each
//! `--weights <relevance>,<similarity>,<bm25>,<gram>,<proximity>,<quality>,<recency>` adds Hybrid
//! runs with those ranking weights, without and with each `--rerank`, named `Hybrid@<spec>` and
//! compared against the baseline's run of the same name without `@<spec>`. Every other Hybrid run
//! uses the app's weights (ADR-095).
//! `--renamed` indexes a copy of each corpus under names like `doc_0001.txt`, then renames every
//! file back and rescans: the files keep their vectors, embedded with the neutral names, and only
//! the keyword title follows the real name (ADR-059). Compare it against a run without it.
//! `--typed` adds, for each `--rerank`, the path of a search as the user types: `search_typed`,
//! then `refine`. Its scores are those of the final order. It prints the latency of both steps,
//! and of a typed search after a pause, without and with a `refine` that a keystroke stopped.
//! `--trial` runs the example-only batched scorer and requires exact per-query agreement
//! when a baseline is supplied. `--during-generation` adds idle and busy typed latencies.
//! `--answer` also asks the local answer model (`--llm <id>`, default `models/Phi-4-mini-instruct/`) every query
//! over Hybrid search with the first `--rerank`, as the app does, and prints how often it
//! answers (in its own words, or by copying or listing sources), cites a relevant file, or
//! refuses, with latency. `--seed <n>` samples the answers
//! from another seed, to see how much of a difference between two runs is the sampling.
//! `--neighbors` widens each answer source with the chunks before and after it in its document,
//! to test how the model cites longer sources (ADR-060).
//! `--source-tokens <n>` trims the sources to `n` tokens instead of the app's `ANSWER_TOKENS`.
//! `--max-sources <n>` keeps the first `n` sources instead of the app's `MAX_SOURCES`; the
//! evidence level is still that of all of them.
//! `--supply missing|only` gives the model the expected passages, to tell an answer lost in the
//! search from one lost to the other sources or to the model (ADR-110). `missing` puts those that
//! the search did not find in place of the lowest other sources, `only` leaves out every other
//! source. The model is asked whatever the evidence level.
//! `--ask-depth <n>` scores that many candidates before an answer instead of the app's 5
//! (ADR-097).
//! `--no-references` searches without following references (ADR-075), to compare against a run
//! that follows them.
//! `--answer` scores the shown answers against the key facts in `facts.jsonl`, the file beside
//! the queries (ADR-071). `--save-answers <out.jsonl>` writes each question's score.
//! `--check` runs only the checks of the queries and their `facts.jsonl`: every anchor and fact is
//! in the corpus, and no neighbor of an expected passage holds all the key facts too. It stops
//! before any search. `--answer` runs the same checks first.
//! `--near <file>[:<chunk>]` prints the 4 nearest passages of a chunk, or of every chunk of the
//! file, as JSON lines and stops before any search: 2 by its stored vector, then 2 by keyword,
//! without its own article. Every positional argument is then a corpus dir, and it takes no
//! question, so nobody sees a question's rank while writing it. The lines hold corpus text by
//! design, so use it on the public corpora only.

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

#[path = "shared/answer_score.rs"]
mod answer_score;
#[path = "shared/bert_reranker.rs"]
mod bert_reranker;
#[path = "shared/during_generation.rs"]
mod during_generation;
#[path = "shared/eval_report.rs"]
mod eval_report;
#[path = "shared/rerank_trial.rs"]
mod rerank_trial;
use answer_score::{Answers, Fact, KeyFacts, Need, Outcome, Share};
use eval_report::{
    AnswerReport, BaselineInfo, Changes, Comparison, KindReport, Latency, ModeReport, Origin,
    Report, Saved, Scores, TopScores, TypedReport,
};
use rerank_trial::{Trial, TrialReranker};

use locite_lib::ingest::chunker::ChunkerConfig;
use locite_lib::ingest::parser::ParserRegistry;
use locite_lib::ingest::pipeline::index_folder_once;
use locite_lib::rag::embedder::{CandleEmbedder, MODELS};
use locite_lib::rag::hybrid::{
    Grounding, NoopReranker, Reranker, SearchHit, SearchMode, SearchResults, SearchService,
};
use locite_lib::rag::ranking::Weights;
use locite_lib::rag::reranker::{max_tokens, CrossEncoderReranker, TOP_N};
use locite_lib::rag::synthesizer::{self, AnswerStatus, Evidence, EvidenceLevel, Gate, Llama, Llm};
use locite_lib::storage::db::{ChunkId, Db};
use locite_lib::storage::keychain::DbKey;
use locite_lib::storage::vector_store::SearchFilter;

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
    /// A Korean compound typed as one word, or spaced unlike the document.
    Compound,
    /// A word newer than the Korean dictionary.
    NewWord,
    /// A Korean word whose prefix sets it apart from its stem.
    Prefix,
    /// A Korean verb or adjective in another form than the document's.
    Predicate,
    /// Needs two or more documents. Only `--answer` asks these, so the nDCG baselines stay
    /// comparable.
    MultiDoc,
    /// The answer sits in a passage that the matching passage only names (ADR-104). `relevant` is
    /// the named passage. Only `--answer` asks these too.
    Reference,
    NoAnswer,
}

impl Kind {
    fn answer_only(self) -> bool {
        matches!(self, Kind::MultiDoc | Kind::Reference)
    }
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

struct Run<'a> {
    name: String,
    mode: SearchMode,
    /// None for the app's.
    weights: Option<Weights>,
    rerank: Option<&'a Rerank>,
    typed: bool,
}

/// One `--rerank` run.
struct Rerank {
    id: String,
    top_n: usize,
    max_tokens: usize,
}

/// Which sources join the expected passages that `--supply` gives the model.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Supply {
    /// Those of the search.
    Missing,
    /// None.
    Only,
}

struct Args {
    model: String,
    rerank: Vec<Rerank>,
    trial: Option<Trial>,
    during_generation: bool,
    weights: Vec<(String, Weights)>,
    save: Option<PathBuf>,
    baseline: Option<PathBuf>,
    report: Option<PathBuf>,
    answer: bool,
    save_answers: Option<PathBuf>,
    seed: Option<u32>,
    llm: String,
    neighbors: bool,
    source_tokens: usize,
    max_sources: usize,
    supply: Option<Supply>,
    ask_depth: usize,
    no_references: bool,
    renamed: bool,
    typed: bool,
    check: bool,
    near: Vec<String>,
    queries: PathBuf,
    corpora: Vec<PathBuf>,
}

/// The app's cross-encoders, or an eval-only English one (ADR-051).
fn load_reranker(r: &Rerank) -> Result<Box<dyn Reranker>, Box<dyn Error>> {
    let models = Path::new(ROOT).join("models");
    Ok(if bert_reranker::IDS.contains(&r.id.as_str()) {
        Box::new(bert_reranker::BertReranker::load(
            &models,
            &r.id,
            r.max_tokens,
        )?)
    } else {
        Box::new(CrossEncoderReranker::load(&models, &r.id)?.with_max_tokens(r.max_tokens)?)
    })
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn parse_args(mut it: impl Iterator<Item = String>) -> Result<Args, Box<dyn Error>> {
    const USAGE: &str = "usage: eval [--model <id>] [--rerank <id>[:<top n>[:<max tokens>]]]... \
                         [--trial cpu:1|metal:8] [--during-generation] [--weights <relevance>,<similarity>,<bm25>,<gram>,<proximity>,<quality>,<recency>]... [--save <out.json>] [--baseline <in.json>] [--report <out.md>] [--answer] [--save-answers <out.jsonl>] [--seed <n>] [--llm <id>] [--neighbors] [--source-tokens <n>] [--max-sources <n>] [--supply missing|only] [--ask-depth <n>] [--no-references] [--renamed] [--typed] [--check] [<queries.jsonl> <corpus_dir>...]\n       eval --near <file>[:<chunk>]... [--model <id>] [<corpus_dir>...]";
    let mut a = Args {
        model: MODELS[0].id.to_string(),
        rerank: Vec::new(),
        trial: None,
        during_generation: false,
        weights: Vec::new(),
        save: None,
        baseline: None,
        report: None,
        answer: false,
        save_answers: None,
        seed: None,
        llm: synthesizer::DEFAULT_LLM.to_owned(),
        neighbors: false,
        source_tokens: synthesizer::ANSWER_TOKENS,
        max_sources: synthesizer::MAX_SOURCES,
        supply: None,
        ask_depth: TOP_N,
        no_references: false,
        renamed: false,
        typed: false,
        check: false,
        near: Vec::new(),
        queries: Path::new(ROOT).join("evals/queries.jsonl"),
        corpora: vec![Path::new(ROOT).join("evals/corpus")],
    };
    let mut rest = Vec::new();
    while let Some(arg) = it.next() {
        let mut value = || it.next().ok_or(USAGE);
        match arg.as_str() {
            "--model" => a.model = value()?,
            "--trial" => a.trial = Some(value()?.parse()?),
            "--during-generation" => a.during_generation = true,
            "--rerank" => {
                let v = value()?;
                let mut parts = v.split(':');
                let id = parts.next().unwrap_or_default().to_string();
                let top_n = parts.next().map_or(Ok(TOP_N), str::parse)?;
                let max_tokens = parts.next().map_or(Ok(max_tokens(&id)), str::parse)?;
                a.rerank.push(Rerank {
                    id,
                    top_n,
                    max_tokens,
                });
            }
            "--weights" => {
                let v = value()?;
                let w = v
                    .split(',')
                    .map(str::parse)
                    .collect::<Result<Vec<f32>, _>>()?;
                let [relevance, similarity, bm25, gram, proximity, quality, recency] = w[..] else {
                    return Err(USAGE.into());
                };
                let w = Weights {
                    relevance,
                    similarity,
                    bm25,
                    gram,
                    proximity,
                    quality,
                    recency,
                };
                a.weights.push((v, w));
            }
            "--save" => a.save = Some(value()?.into()),
            "--baseline" => a.baseline = Some(value()?.into()),
            "--report" => a.report = Some(value()?.into()),
            "--answer" => a.answer = true,
            "--save-answers" => a.save_answers = Some(value()?.into()),
            "--seed" => a.seed = Some(value()?.parse()?),
            "--llm" => a.llm = value()?,
            "--neighbors" => a.neighbors = true,
            "--source-tokens" => a.source_tokens = value()?.parse()?,
            "--max-sources" => a.max_sources = value()?.parse()?,
            "--supply" => {
                a.supply = Some(match value()?.as_str() {
                    "missing" => Supply::Missing,
                    "only" => Supply::Only,
                    _ => return Err(USAGE.into()),
                })
            }
            "--ask-depth" => a.ask_depth = value()?.parse()?,
            "--no-references" => a.no_references = true,
            "--renamed" => a.renamed = true,
            "--typed" => a.typed = true,
            "--check" => a.check = true,
            "--near" => a.near.push(value()?),
            _ if arg.starts_with("--") => return Err(USAGE.into()),
            _ => rest.push(PathBuf::from(arg)),
        }
    }
    if a.during_generation && a.trial.is_none() {
        return Err("--during-generation requires --trial".into());
    }
    if a.save_answers.is_some() && !a.answer {
        return Err("--save-answers requires --answer".into());
    }
    if a.trial.is_some() && a.typed {
        return Err("--trial cannot be combined with --typed".into());
    }
    if a.trial.is_some() && a.report.is_some() {
        return Err("--trial cannot be combined with --report".into());
    }
    if a.trial.is_some() && (a.rerank.is_empty() || a.answer || !a.weights.is_empty()) {
        return Err("--trial requires --rerank without --answer or --weights".into());
    }
    if !a.near.is_empty() {
        if a.answer
            || a.check
            || !a.rerank.is_empty()
            || a.save.is_some()
            || a.baseline.is_some()
            || a.report.is_some()
        {
            return Err("--near cannot be combined with --answer, --check, --rerank, --save, --baseline, or --report".into());
        }
        if !rest.is_empty() {
            a.corpora = rest;
        }
        return Ok(a);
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
        if q.kind == Kind::MultiDoc && q.relevant.iter().all(|r| r.file == q.relevant[0].file) {
            return Err(format!("{}: multi_doc needs two or more files", q.id).into());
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

fn score(db: &Db, q: &Query, r: &SearchResults) -> Result<Scores, Box<dyn Error>> {
    let mut covered = vec![false; q.relevant.len()];
    let mut in5 = vec![false; q.relevant.len()];
    let (mut rr, mut dcg, mut relevant5) = (0.0, 0.0, 0);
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
        let mut relevant = false;
        for (i, rel) in q.relevant.iter().enumerate() {
            if hit.rel_path != rel.file || !text.contains(&norm(&rel.anchor)) {
                continue;
            }
            if rr == 0.0 {
                rr = 1.0 / (rank + 1) as f64;
            }
            relevant = true;
            in5[i] |= rank < 5;
            if !covered[i] && !gained {
                covered[i] = true;
                gained = true;
                dcg += 1.0 / (rank as f64 + 2.0).log2();
            }
        }
        relevant5 += usize::from(relevant && rank < 5);
    }
    let ideal: f64 = (0..q.relevant.len().min(LIMIT))
        .map(|i| 1.0 / (i as f64 + 2.0).log2())
        .sum();
    Ok(Scores {
        recall5: in5.iter().filter(|f| **f).count() as f64 / in5.len() as f64,
        precision5: relevant5 as f64 / 5.0,
        rr,
        ndcg10: dcg / ideal,
    })
}

/// The chunks of the relevant file that contain its anchor, by ID and in document order.
fn anchored(db: &Db, rel: &Relevant) -> Result<Vec<(i64, String)>, Box<dyn Error>> {
    let mut chunks: Vec<(i64, String)> = db.read(|c| {
        c.prepare(
            "SELECT c.id, c.text FROM chunks c JOIN documents d ON d.id = c.doc_id
             WHERE d.rel_path = ?1 ORDER BY c.chunk_index",
        )?
        .query_map([&rel.file], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect()
    })?;
    let anchor = norm(&rel.anchor);
    chunks.retain(|(_, text)| norm(text).contains(&anchor));
    Ok(chunks)
}

/// An anchor that no chunk of its file contains (split by a chunk boundary, or changed by the
/// parser) would score as a miss in every mode, so it is an error.
fn check_anchors(db: &Db, queries: &[&Query]) -> Result<(), Box<dyn Error>> {
    let mut bad = Vec::new();
    for q in queries {
        for rel in &q.relevant {
            if anchored(db, rel)?.is_empty() {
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

/// The key facts beside the queries. Every answerable question has some, each fact is in an
/// expected chunk, and each document that a question needs holds one, so a right answer can
/// always score in full.
fn load_facts(
    db: &Db,
    path: &Path,
    queries: &[&Query],
) -> Result<BTreeMap<String, Vec<Fact>>, Box<dyn Error>> {
    let facts = answer_score::parse_facts(&std::fs::read_to_string(path)?)?;
    let mut bad = Vec::new();
    for id in facts.keys() {
        if !queries.iter().any(|q| q.id == *id) {
            bad.push(format!("{id}: facts without a question"));
        }
    }
    for q in queries {
        let facts = facts.get(&q.id).map_or(&[][..], Vec::as_slice);
        if facts.is_empty() != (q.kind == Kind::NoAnswer) {
            bad.push(format!(
                "{}: facts must be empty iff kind is no_answer",
                q.id
            ));
        }
        let mut found = vec![false; facts.len()];
        for rel in &q.relevant {
            let chunks = anchored(db, rel)?;
            let mut here = false;
            for (i, fact) in facts.iter().enumerate() {
                if chunks.iter().any(|(_, text)| fact.in_text(text)) {
                    found[i] = true;
                    here = true;
                }
            }
            if q.kind == Kind::MultiDoc && !here {
                bad.push(format!("{}: no fact from {}", q.id, rel.file));
            }
        }
        for (i, _) in found.iter().enumerate().filter(|(_, f)| !**f) {
            bad.push(format!("{}: fact {} is in no expected chunk", q.id, i + 1));
        }
    }
    if bad.is_empty() {
        Ok(facts)
    } else {
        Err(bad.join("\n").into())
    }
}

/// One chunk of the index, with the articles it holds.
struct Passage {
    id: i64,
    file: String,
    chunk: i64,
    section: Option<String>,
    text: String,
    articles: BTreeSet<String>,
}

/// The articles of each chunk of one document, given in chunk order as its section path and its
/// `ref_anchors` keys in text order. `sec:` keys count only in a document without `art:` keys: 第N節
/// of a statute is not an article. Only the first chunk that shows a heading has its key, and
/// chunks overlap, so a chunk also holds the last article of the chunk before it in its section.
fn articles(chunks: &[(Option<&str>, Vec<&str>)]) -> Vec<BTreeSet<String>> {
    let has_art = chunks
        .iter()
        .flat_map(|c| &c.1)
        .any(|k| k.starts_with("art:"));
    let prefix = if has_art { "art:" } else { "sec:" };
    let mut last: Option<&str> = None;
    let mut before: Option<&str> = None;
    chunks
        .iter()
        .map(|(section, keys)| {
            if *section != before {
                last = None;
            }
            before = *section;
            let mut own = keys.iter().copied().filter(|k| k.starts_with(prefix));
            let held = last
                .into_iter()
                .chain(own.clone())
                .map(str::to_owned)
                .collect();
            last = own.next_back().or(last);
            held
        })
        .collect()
}

/// Whether two chunks hold parts of the same article. Without articles to compare, chunks next to
/// each other count as one, because they overlap.
fn own_article(a: &Passage, b: &Passage) -> bool {
    if a.file != b.file {
        return false;
    }
    if a.articles.is_empty() || b.articles.is_empty() {
        return a.chunk.abs_diff(b.chunk) <= 1;
    }
    a.chunk == b.chunk || a.section == b.section && !a.articles.is_disjoint(&b.articles)
}

/// Every chunk of the index, by document and in chunk order.
fn load_passages(db: &Db) -> Result<Vec<Passage>, Box<dyn Error>> {
    let mut passages: Vec<Passage> = db.read(|c| {
        c.prepare(
            "SELECT c.id, d.rel_path, c.chunk_index, c.section_path, c.text
             FROM chunks c JOIN documents d ON d.id = c.doc_id ORDER BY c.doc_id, c.chunk_index",
        )?
        .query_map([], |r| {
            Ok(Passage {
                id: r.get(0)?,
                file: r.get(1)?,
                chunk: r.get(2)?,
                section: r.get(3)?,
                text: r.get(4)?,
                articles: BTreeSet::new(),
            })
        })?
        .collect()
    })?;
    let rows: Vec<(i64, String)> = db.read(|c| {
        c.prepare("SELECT chunk_id, key FROM ref_anchors ORDER BY rowid")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect()
    })?;
    let mut keys: BTreeMap<i64, Vec<&str>> = BTreeMap::new();
    for (id, key) in &rows {
        keys.entry(*id).or_default().push(key);
    }
    for doc in passages.chunk_by_mut(|a, b| a.file == b.file) {
        let chunks: Vec<_> = doc
            .iter()
            .map(|p| (p.section.as_deref(), keys.remove(&p.id).unwrap_or_default()))
            .collect();
        let held = articles(&chunks);
        for (p, held) in doc.iter_mut().zip(held) {
            p.articles = held;
        }
    }
    Ok(passages)
}

/// The 2 best of `vector`, then the 2 best of `keyword` that are not among them.
fn pick(vector: &[i64], keyword: &[i64]) -> Vec<(&'static str, i64)> {
    let by_vector = &vector[..vector.len().min(2)];
    let by_keyword = keyword.iter().filter(|id| !by_vector.contains(id)).take(2);
    let by_vector = by_vector.iter().map(|id| ("vector", *id));
    by_vector
        .chain(by_keyword.map(|id| ("keyword", *id)))
        .collect()
}

/// The passages nearest to `of` outside its own article, each with the search that found it.
fn neighbors<'a>(
    db: &Db,
    passages: &'a [Passage],
    of: &Passage,
) -> Result<Vec<(&'static str, &'a Passage)>, Box<dyn Error>> {
    let blob: Vec<u8> = db.read(|c| {
        c.query_row(
            "SELECT embedding FROM vec_chunks WHERE chunk_id = ?1",
            [of.id],
            |r| r.get(0),
        )
    })?;
    let vector: Vec<f32> = blob
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    let others: BTreeMap<i64, &Passage> = passages
        .iter()
        .filter(|p| !own_article(of, p))
        .map(|p| (p.id, p))
        .collect();
    let filter = SearchFilter::default();
    let mut by_vector: Vec<i64> = db
        .knn(&vector, passages.len(), &filter)?
        .into_iter()
        .map(|(id, _)| id.0)
        .collect();
    by_vector.retain(|id| others.contains_key(id));
    let mut by_keyword: Vec<i64> = db
        .keyword(&of.text, passages.len(), &filter)?
        .into_iter()
        .map(|(id, _)| id.0)
        .collect();
    by_keyword.retain(|id| others.contains_key(id));
    Ok(pick(&by_vector, &by_keyword)
        .into_iter()
        .map(|(by, id)| (by, others[&id]))
        .collect())
}

/// The chunks that a `--near` value names.
fn named<'a>(passages: &'a [Passage], near: &str) -> Result<Vec<&'a Passage>, Box<dyn Error>> {
    let numbered = near
        .rsplit_once(':')
        .and_then(|(file, n)| Some((file, n.parse::<i64>().ok()?)));
    let (file, chunk) = numbered.map_or((near, None), |(file, n)| (file, Some(n)));
    let found: Vec<&Passage> = passages
        .iter()
        .filter(|p| p.file == file && chunk.is_none_or(|n| p.chunk == n))
        .collect();
    if found.is_empty() {
        return Err(format!("--near {near}: no such file or chunk in the corpus").into());
    }
    Ok(found)
}

/// One expected passage of a question: the chunks that hold it, and their neighbors.
struct Expected<'a> {
    chunks: Vec<(i64, String)>,
    near: Vec<(i64, &'a str)>,
}

/// Whether a neighbor could answer the question as well as an expected passage: it holds all the
/// key facts, or, `per_document`, all those that the expected passage next to it holds.
fn has_rival(per_document: bool, facts: &[Fact], expected: &[Expected]) -> bool {
    let is_expected = |id: i64| expected.iter().any(|e| e.chunks.iter().any(|c| c.0 == id));
    expected.iter().any(|e| {
        let needed: Vec<&Fact> = facts
            .iter()
            .filter(|f| !per_document || e.chunks.iter().any(|(_, text)| f.in_text(text)))
            .collect();
        !needed.is_empty()
            && e.near
                .iter()
                .any(|(id, text)| !is_expected(*id) && needed.iter().all(|f| f.in_text(text)))
    })
}

/// The last question of each language written before [`check_rivals`]. Their wording is fixed,
/// because the baselines rest on it.
const LAST_UNCHECKED: [(&str, u32); 4] = [("q", 142), ("k", 149), ("j", 124), ("z", 124)];

fn predates_rival_check(id: &str) -> bool {
    let (prefix, n) = id.split_at(id.find(|c: char| c.is_ascii_digit()).unwrap_or(id.len()));
    LAST_UNCHECKED
        .iter()
        .any(|(p, last)| *p == prefix && n.parse::<u32>().is_ok_and(|n| n <= *last))
}

/// A question that a neighbor of its expected passage answers too would score a right hit as a
/// miss, so it is an error. Questions older than this check are only listed.
fn check_rivals(
    db: &Db,
    passages: &[Passage],
    queries: &[&Query],
    facts: &BTreeMap<String, Vec<Fact>>,
) -> Result<(), Box<dyn Error>> {
    let (mut old, mut new) = (Vec::new(), Vec::new());
    for q in queries {
        let Some(facts) = facts.get(&q.id) else {
            continue;
        };
        let mut expected = Vec::new();
        for rel in &q.relevant {
            let chunks = anchored(db, rel)?;
            let mut near = Vec::new();
            for p in passages
                .iter()
                .filter(|p| chunks.iter().any(|c| c.0 == p.id))
            {
                let found = neighbors(db, passages, p)?;
                near.extend(found.into_iter().map(|(_, n)| (n.id, n.text.as_str())));
            }
            expected.push(Expected { chunks, near });
        }
        if has_rival(q.kind == Kind::MultiDoc, facts, &expected) {
            let list = if predates_rival_check(&q.id) {
                &mut old
            } else {
                &mut new
            };
            list.push(q.id.as_str());
        }
    }
    if !old.is_empty() {
        println!(
            "older questions that a neighbor answers too ({}): {}",
            old.len(),
            old.join(", ")
        );
    }
    if new.is_empty() {
        Ok(())
    } else {
        Err(format!("a neighbor answers these questions too: {}", new.join(", ")).into())
    }
}

/// The IDs of the questions that expect a passage of each document, by document. The label is the
/// file name, or a number when `private`. A question that names two documents is in both.
fn by_document<'a>(queries: &[&'a Query], private: bool) -> Vec<(String, BTreeSet<&'a str>)> {
    let mut ids: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for q in queries {
        for rel in &q.relevant {
            ids.entry(&rel.file).or_default().insert(&q.id);
        }
    }
    ids.into_iter()
        .enumerate()
        .map(|(i, (file, ids))| {
            let label = if private {
                format!("document {}", i + 1)
            } else {
                file.to_owned()
            };
            (label, ids)
        })
        .collect()
}

/// One line per document with a scored question: mean nDCG@10, and the mean change from `old`
/// over the questions that both runs scored.
fn document_lines(
    documents: &[(String, BTreeSet<&str>)],
    scores: &BTreeMap<String, f64>,
    old: Option<&BTreeMap<String, f64>>,
) -> Vec<String> {
    let mut lines = Vec::new();
    for (label, ids) in documents {
        let mut here = scores.clone();
        here.retain(|id, _| ids.contains(id.as_str()));
        if here.is_empty() {
            continue;
        }
        let mean = here.values().sum::<f64>() / here.len() as f64;
        let change = old
            .map(|old| Changes::of(old, &here))
            .filter(|c| c.shared > 0)
            .map_or(String::new(), |c| {
                let sum: f64 = c.dropped.iter().chain(&c.rose).map(|(_, o, n)| n - o).sum();
                format!(" ({:+.3} vs baseline)", sum / c.shared as f64)
            });
        lines.push(format!(
            "  {label}: {} questions, nDCG@10 {mean:.3}{change}",
            here.len()
        ));
    }
    lines
}

/// The answer baseline beside `x/ko.json` is `x/ko-answers.jsonl`. None when there is none.
fn load_answer_baseline(baseline: &Path) -> Result<Option<KeyFacts>, Box<dyn Error>> {
    let mut name = baseline.file_stem().unwrap_or_default().to_owned();
    name.push("-answers.jsonl");
    match std::fs::read_to_string(baseline.with_file_name(name)) {
        Ok(jsonl) => Ok(Some(KeyFacts::of(&answer_score::parse_outcomes(&jsonl)?))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn run() -> Result<ExitCode, Box<dyn Error>> {
    let args = parse_args(std::env::args().skip(1))?;
    if let Some(dir) = args.report.as_deref().and_then(Path::parent) {
        if !dir.as_os_str().is_empty() && !dir.is_dir() {
            return Err("the folder of --report does not exist".into());
        }
    }
    let near = !args.near.is_empty();
    let loaded = if near {
        Vec::new()
    } else {
        load_queries(&args.queries, &args.corpora)?
    };
    let (answer_only, queries): (Vec<Query>, Vec<Query>) =
        loaded.into_iter().partition(|q| q.kind.answer_only());
    let asked: Vec<&Query> = queries.iter().chain(&answer_only).collect();
    let set = eval_report::set_name(&Path::new(ROOT).join("evals"), &args.queries);
    let documents = by_document(&asked, set == "custom");
    let baseline: Option<Saved> = match &args.baseline {
        Some(p) => Some(serde_json::from_str(&std::fs::read_to_string(p)?)?),
        None => None,
    };
    let answer_baseline = match &args.baseline {
        Some(p) if args.answer && args.report.is_some() => load_answer_baseline(p)?,
        _ => None,
    };
    let origin = Origin::here(Path::new(ROOT));

    if let Some(trial) = args.trial {
        println!("reranker trial: {trial:?}");
        if baseline.as_ref().is_some_and(|b| b.model != args.model) {
            return Err("trial and baseline use different embedding models".into());
        }
    }
    let tmp = tempfile::tempdir()?;
    let db = Db::open(&tmp.path().join("eval.db"), &DbKey::generate()?)?;
    let embedder = Arc::new(CandleEmbedder::load(
        &Path::new(ROOT).join("models"),
        &args.model,
    )?);
    // With `--near`, stdout holds only its JSON lines.
    let note = |line: String| {
        if near {
            eprintln!("{line}");
        } else {
            println!("{line}");
        }
    };
    note(format!("model: {}", args.model));
    let index = |dir: &Path| -> Result<(), Box<dyn Error>> {
        let t = Instant::now();
        let report = index_folder_once(
            &db,
            &ParserRegistry::new(),
            dir,
            &ChunkerConfig::default(),
            &*embedder,
            &*embedder,
        )?;
        note(format!(
            "indexed a corpus in {:.1} s: {report:?}",
            t.elapsed().as_secs_f64()
        ));
        if report.failed > 0 {
            return Err("some corpus files failed to index".into());
        }
        Ok(())
    };
    for (i, corpus) in args.corpora.iter().enumerate() {
        if !args.renamed {
            index(corpus)?;
            continue;
        }
        let copy = tmp.path().join(format!("corpus{i}"));
        std::fs::create_dir(&copy)?;
        let mut names = Vec::new();
        for (n, entry) in std::fs::read_dir(corpus)?.enumerate() {
            let name = entry?.file_name();
            let ext = Path::new(&name)
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("");
            let neutral = format!("doc_{n:04}.{ext}");
            std::fs::copy(corpus.join(&name), copy.join(&neutral))?;
            names.push((neutral, name));
        }
        index(&copy)?;
        for (neutral, name) in &names {
            std::fs::rename(copy.join(neutral), copy.join(name))?;
        }
        index(&copy)?;
    }
    let chunks: i64 = db.read(|c| c.query_row("SELECT count(*) FROM chunks", [], |r| r.get(0)))?;
    note(format!("chunks: {chunks}"));
    if near {
        let passages = load_passages(&db)?;
        let mut of = Vec::new();
        for name in &args.near {
            of.extend(named(&passages, name)?);
        }
        for p in of {
            let near: Vec<_> = neighbors(&db, &passages, p)?
                .into_iter()
                .map(|(by, n)| {
                    serde_json::json!({
                        "by": by,
                        "file": n.file,
                        "chunk": n.chunk,
                        "section": n.section,
                        "text": n.text,
                    })
                })
                .collect();
            println!(
                "{}",
                serde_json::json!({
                    "file": p.file,
                    "chunk": p.chunk,
                    "section": p.section,
                    "text": p.text,
                    "near": near,
                })
            );
        }
        return Ok(ExitCode::SUCCESS);
    }
    check_anchors(&db, &asked)?;
    let facts = if args.answer || args.check {
        let facts = load_facts(&db, &args.queries.with_file_name("facts.jsonl"), &asked)?;
        check_rivals(&db, &load_passages(&db)?, &asked, &facts)?;
        facts
    } else {
        BTreeMap::new()
    };
    if args.check {
        println!("the checks passed: {} questions", asked.len());
        return Ok(ExitCode::SUCCESS);
    }
    let mut runs: Vec<Run> = MODES
        .iter()
        .map(|m| Run {
            name: format!("{m:?}"),
            mode: *m,
            weights: None,
            rerank: None,
            typed: false,
        })
        .collect();
    let weights = std::iter::once((String::new(), None)).chain(
        args.weights
            .iter()
            .map(|(spec, w)| (format!("@{spec}"), Some(*w))),
    );
    for (i, (suffix, weights)) in weights.enumerate() {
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
                weights,
                rerank,
                typed: false,
            });
        }
    }
    for r in args.rerank.iter().filter(|_| args.typed) {
        runs.push(Run {
            name: format!("Typed+{}:{}:{}", r.id, r.top_n, r.max_tokens),
            mode: SearchMode::Hybrid,
            weights: None,
            rerank: Some(r),
            typed: true,
        });
    }
    if let Some(b) = &baseline {
        println!("baseline model: {}", b.model);
    }

    let answerable = queries.iter().filter(|q| q.kind != Kind::NoAnswer).count();
    let mut saved = Saved {
        model: args.model.clone(),
        origin: Some(origin.clone()),
        ..Saved::default()
    };
    let mut modes = Vec::new();
    let mut changes = 0;
    for Run {
        name,
        mode,
        weights,
        rerank,
        typed,
    } in runs
    {
        let mut service = SearchService::new(embedder.clone(), Box::new(NoopReranker))
            .with_top_n(rerank.map_or(TOP_N, |r| r.top_n));
        if let Some(w) = weights {
            service = service.with_weights(w);
        }
        if args.no_references {
            service = service.without_references();
        }
        if let Some(r) = rerank {
            match args.trial {
                Some(trial) => service.set_reranker(Box::new(TrialReranker::load(
                    &Path::new(ROOT).join("models"),
                    &r.id,
                    trial,
                    r.max_tokens,
                )?)),
                None => service.set_reranker(load_reranker(r)?),
            }
        }
        let mut total = Scores::default();
        let mut by_kind: BTreeMap<Kind, (Scores, usize)> = BTreeMap::new();
        let (mut top_none, mut top_ans) = (Vec::new(), Vec::new());
        let mut misses = Vec::new();
        let mut levels: BTreeMap<(bool, String), usize> = BTreeMap::new();
        let mut signals = Vec::new();
        let (mut per_query, mut recall5, mut rr) =
            (BTreeMap::new(), BTreeMap::new(), BTreeMap::new());
        let mut ms = Vec::new();
        let mut refine_ms = Vec::new();
        let mut reordered = 0;
        for q in &queries {
            let filter = SearchFilter::default();
            let t = Instant::now();
            let r = if typed {
                let (mut r, refinement) = service.search_typed(&db, &q.query, &filter, LIMIT)?;
                ms.push(t.elapsed().as_secs_f64() * 1000.0);
                let t = Instant::now();
                if let Some(hits) = service.refine(&db, refinement)? {
                    refine_ms.push(t.elapsed().as_secs_f64() * 1000.0);
                    let ids = |h: &[SearchHit]| h.iter().map(|h| h.chunk_id).collect::<Vec<_>>();
                    reordered += usize::from(ids(&hits) != ids(&r.hits));
                    r.gate = rerank
                        .filter(|_| hits.first().is_some_and(|h| h.reranked))
                        .map(|x| Gate::of(&x.id));
                    r.hits = hits;
                }
                r
            } else {
                let r = service.search(&db, &q.query, mode, &filter, LIMIT)?;
                ms.push(t.elapsed().as_secs_f64() * 1000.0);
                r
            };
            if args.trial.is_some() && rerank.is_some() && r.gate.is_none() && !r.hits.is_empty() {
                return Err("trial failed and fell back to fusion".into());
            }
            // A reranked run shows the cross-encoder's best logit: the candidate no-answer signal.
            let top = match rerank {
                Some(_) => r
                    .hits
                    .iter()
                    .filter(|h| h.reranked)
                    .map(|h| h.score)
                    .fold(f32::NEG_INFINITY, f32::max),
                None => r.top_score,
            };
            if mode == SearchMode::Hybrid {
                let sources = synthesizer::distinct_sources(&db, &r.hits)?;
                let e = Evidence::of(&q.query, &r.hits, r.gate, &sources);
                let level = e.map_or(EvidenceLevel::None, |e| e.level());
                let none = q.kind == Kind::NoAnswer;
                *levels.entry((none, format!("{level:?}"))).or_default() += 1;
                let rerank = e.and_then(|e| e.rerank);
                signals.push(format!(
                    "  {} {:<10} top {:>6} gap {:>6} terms {:.2} {level:?}",
                    q.id,
                    if none { "no_answer" } else { "answerable" },
                    rerank.map_or("-".into(), |(t, ..)| format!("{t:.2}")),
                    rerank.map_or("-".into(), |(_, g, _)| format!("{g:.2}")),
                    e.map_or(0.0, |e| e.term_ratio),
                ));
            }
            if q.kind == Kind::NoAnswer {
                top_none.push(top);
                continue;
            }
            top_ans.push(top);
            let s = score(&db, q, &r)?;
            total.add(&s);
            per_query.insert(q.id.clone(), s.ndcg10);
            recall5.insert(q.id.clone(), s.recall5);
            rr.insert(q.id.clone(), s.rr);
            let (sum, count) = by_kind.entry(q.kind).or_default();
            sum.add(&s);
            *count += 1;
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
        let typed = if typed {
            let (mut idle, mut after_refine) = typing_on_ms(&db, &service, &queries)?;
            Some(TypedReport {
                refine: Latency::of(&mut refine_ms),
                reordered,
                idle: Latency::of(&mut idle),
                after_refine: Latency::of(&mut after_refine),
            })
        } else {
            None
        };
        top_none.sort_by(f32::total_cmp);
        top_ans.sort_by(f32::total_cmp);
        let mut report = ModeReport {
            name: name.clone(),
            answerable,
            mean: total.mean(answerable),
            latency: Latency::of(&mut ms),
            typed,
            kinds: by_kind
                .iter()
                .filter_map(|(kind, (sum, n))| {
                    Some(KindReport {
                        kind: format!("{kind:?}"),
                        mean: sum.mean(*n)?,
                        n: *n,
                    })
                })
                .collect(),
            misses,
            top_scores: (mode == SearchMode::Hybrid).then_some(TopScores {
                reranked: rerank.is_some(),
                no_answer: top_none,
                answerable: top_ans,
                levels,
            }),
            comparison: None,
        };
        println!("{}", report.console());
        if mode == SearchMode::Hybrid && std::env::var_os("EVAL_SIGNALS").is_some() {
            println!("{}", signals.join("\n"));
        }
        // `Hybrid@spec+rerank` falls back to `Hybrid+rerank`, then to `Hybrid`.
        let plain = match name.split_once('@') {
            Some((head, rest)) => format!("{head}{}", rest.find('+').map_or("", |i| &rest[i..])),
            None => name.clone(),
        };
        let trial = args.trial.is_some() && rerank.is_some();
        if trial {
            if let Some(b) = &baseline {
                changes += check_trial(b, &name, &per_query)?;
            }
            if args.during_generation {
                typed_latency(&service, &db, &queries)?;
            }
        }
        saved.modes.insert(name.clone(), per_query);
        saved.recall5.insert(name.clone(), recall5);
        saved.rr.insert(name.clone(), rr);
        if let Some(latency) = report.latency {
            saved.latency.insert(name.clone(), latency);
        }
        if let Some(b) = baseline.as_ref().filter(|_| !trial) {
            let old = [name.as_str(), plain.as_str()]
                .into_iter()
                .chain(rerank.map(|_| "Hybrid"))
                .find(|m| b.modes.contains_key(*m));
            report.comparison = old.and_then(|old| Comparison::of(b, old, &saved, &name));
        }
        if let Some(c) = &report.comparison {
            println!("{}", c.console());
        }
        let old = report.comparison.as_ref().zip(baseline.as_ref());
        let old = old.and_then(|(c, b)| b.modes.get(&c.mode));
        println!("by expected document:");
        for line in document_lines(&documents, &saved.modes[&name], old) {
            println!("{line}");
        }
        modes.push(report);
    }
    let answers = if args.answer {
        let rerank = args.rerank.first();
        let mut answers = answer_eval(&db, &embedder, rerank, &asked, &facts, &documents, &args)?;
        answers.baseline = answer_baseline;
        Some(answers)
    } else {
        None
    };
    if let Some(p) = &args.save {
        std::fs::write(p, serde_json::to_string_pretty(&saved)? + "\n")?;
        println!("\nsaved per-query nDCG@10 to {}", p.display());
    }
    if let Some(p) = &args.report {
        let report = Report {
            set,
            model: args.model,
            origin,
            baseline: baseline.map(|b| BaselineInfo {
                model: b.model,
                origin: b.origin,
            }),
            answerable,
            modes,
            answers,
        };
        std::fs::write(p, report.markdown())?;
        println!("\nwrote the report to {}", p.display());
    }
    // bench-rerank.sh continues with other languages only for completed measurements.
    if changes > 0 {
        eprintln!("trial completed, changed nDCG@10 scores: {changes}");
        return Ok(ExitCode::from(3));
    }
    Ok(ExitCode::SUCCESS)
}

/// Times each query's typed search 300 ms after the one before it returned, the UI's 200 ms pause
/// included. Returns the times with nothing in between, then with a `refine` that a keystroke
/// stopped 100 ms in. The first is the control: a processor that idled is slower either way.
fn typing_on_ms(
    db: &Db,
    service: &SearchService,
    queries: &[Query],
) -> Result<(Vec<f64>, Vec<f64>), Box<dyn Error>> {
    let pause = |ms| std::thread::sleep(std::time::Duration::from_millis(ms));
    let typed = |q: &Query| service.search_typed(db, &q.query, &SearchFilter::default(), LIMIT);
    let (mut idle, mut after_refine) = (Vec::new(), Vec::new());
    for pair in queries.windows(2) {
        for refines in [false, true] {
            let (_, refinement) = typed(&pair[0])?;
            std::thread::scope(|s| -> Result<(), Box<dyn Error>> {
                let refine = refines.then(|| s.spawn(|| service.refine(db, refinement)));
                pause(100);
                service.stop_reranks();
                pause(200);
                let t = Instant::now();
                typed(&pair[1])?;
                let ms = t.elapsed().as_secs_f64() * 1000.0;
                let Some(refine) = refine else {
                    idle.push(ms);
                    return Ok(());
                };
                after_refine.push(ms);
                if refine.join().map_err(|_| "refine panicked")??.is_some() {
                    return Err("the keystroke did not stop the refine".into());
                }
                Ok(())
            })?;
        }
    }
    Ok((idle, after_refine))
}

// Do not let the ordinary eval's fallback to plain Hybrid hide a missing reference run.
fn check_trial(
    b: &Saved,
    name: &str,
    scores: &BTreeMap<String, f64>,
) -> Result<usize, &'static str> {
    let old = b
        .modes
        .get(name)
        .ok_or("missing exact trial mode in baseline")?;
    if old.is_empty() || !old.keys().eq(scores.keys()) {
        return Err("trial changed query coverage");
    }
    let changes = Changes::of(old, scores);
    println!("{}", changes.console());
    let changed = changes.dropped.iter().chain(&changes.rose);
    for (id, o, n) in changed.clone() {
        println!("  {id}: {o:.10} -> {n:.10} ({:+.10})", n - o);
    }
    Ok(changed.count())
}

/// The production deadline can keep the fused order. Report those separately so a
/// fast timeout never counts as a successful deep rerank.
fn typed_latency(
    service: &SearchService,
    db: &Db,
    queries: &[Query],
) -> Result<(), Box<dyn Error>> {
    let llm = Llama::new(&Path::new(ROOT).join("models"), synthesizer::DEFAULT_LLM)?;
    llm.count_tokens("warm up")?;
    // The ordinary Hybrid run already times a full search with no deadline on an idle Mac.
    for (label, busy, deadline) in [
        ("typed idle", false, true),
        ("typed during generation", true, true),
        ("full search during generation", true, false),
    ] {
        let mut ms = Vec::new();
        let (mut reranked, mut tokens) = (0, 0);
        for q in queries {
            let filter = SearchFilter::default();
            let search = || {
                if deadline {
                    let typed = service.search_typed(db, &q.query, &filter, LIMIT);
                    typed.map(|(r, _)| r)
                } else {
                    service.search(db, &q.query, SearchMode::Hybrid, &filter, LIMIT)
                }
            };
            let (result, elapsed, generated) = if busy {
                during_generation::measure(&llm, search)?
            } else {
                let start = Instant::now();
                (search(), start.elapsed().as_secs_f64() * 1000.0, 0)
            };
            reranked += usize::from(result?.gate.is_some());
            tokens += generated;
            ms.push(elapsed);
        }
        let Some(Latency { p50, p95, n }) = Latency::of(&mut ms) else {
            continue;
        };
        println!("{label}: p50 {p50:.1} ms p95 {p95:.1} ms reranked {reranked}/{n}");
        if busy {
            println!(
                "approximate overlapping decode tokens/s: {:.1}",
                1000. * tokens as f64 / ms.iter().sum::<f64>()
            );
        }
    }
    Ok(())
}

/// `Llama` plus what the app does not keep: when the first token came and the raw reply. With
/// `replay`, the reply is that text instead of the model's, so a guard change reruns in seconds.
struct Recorded<'a> {
    llm: &'a Llama,
    replay: Option<&'a str>,
    start: Instant,
    first_token: std::sync::Mutex<Option<f64>>,
    raw: std::sync::Mutex<String>,
    /// Tokens of the user message the model read.
    prompt_tokens: std::sync::Mutex<Option<usize>>,
    /// Time the support check took (ADR-074). It always asks the model, also in a replay.
    check_ms: std::sync::Mutex<Option<f64>>,
}

impl Llm for Recorded<'_> {
    fn count_tokens(&self, text: &str) -> Result<usize, locite_lib::rag::error::RagError> {
        self.llm.count_tokens(text)
    }
    fn generate(
        &self,
        system: &str,
        user: &str,
        cancel: &tokio_util::sync::CancellationToken,
        on_text: &mut dyn FnMut(&str) -> std::ops::ControlFlow<()>,
    ) -> Result<(), locite_lib::rag::error::RagError> {
        if system == synthesizer::SUPPORT_PROMPT {
            let t = Instant::now();
            let r = self.llm.generate(system, user, cancel, on_text);
            *self.check_ms.lock().unwrap() = Some(t.elapsed().as_secs_f64() * 1000.0);
            return r;
        }
        *self.prompt_tokens.lock().unwrap() = Some(self.llm.count_tokens(user)?);
        let mut record = |t: &str| {
            let at = self.start.elapsed().as_secs_f64() * 1000.0;
            self.first_token.lock().unwrap().get_or_insert(at);
            self.raw.lock().unwrap().push_str(t);
            on_text(t)
        };
        let Some(reply) = self.replay else {
            return self.llm.generate(system, user, cancel, &mut record);
        };
        let chars: Vec<char> = reply.chars().collect();
        for piece in chars.chunks(4) {
            if record(&piece.iter().collect::<String>()).is_break() {
                break;
            }
        }
        Ok(())
    }
}

/// Each source's text with the chunk before and after it in the same document. Chunk ids run in
/// document order in the eval's fresh DB.
fn widen(db: &Db, sources: &mut [synthesizer::Source]) -> Result<(), Box<dyn Error>> {
    for s in sources {
        let id = s.chunk_id.0;
        let near = db.chunk_details(&[ChunkId(id - 1), ChunkId(id), ChunkId(id + 1)])?;
        let doc = near.get(&s.chunk_id).map(|d| d.doc_id);
        let text = |i: i64| {
            near.get(&ChunkId(i))
                .filter(|d| Some(d.doc_id) == doc)
                .map_or("", |d| d.text.as_str())
        };
        s.text = [text(id - 1), &s.text, text(id + 1)]
            .iter()
            .filter(|t| !t.is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join("\n");
    }
    Ok(())
}

/// The chunks the model reads with `--supply`. `found` is the search's, best first. Each entry of
/// `expected` lists the chunks that hold one expected passage, in document order. A passage that
/// no source holds comes in by its first chunk: at the end while there are fewer than `max`
/// sources, else in place of the lowest one that holds no expected passage.
fn supplied(found: &[i64], expected: &[Vec<i64>], max: usize, supply: Supply) -> Vec<i64> {
    let holds = |id: &i64| expected.iter().flatten().any(|e| e == id);
    let mut out = found.to_vec();
    for chunks in expected {
        let Some(&first) = chunks.first() else {
            continue;
        };
        if chunks.iter().any(|c| out.contains(c)) {
            continue;
        }
        if out.len() < max {
            out.push(first);
        } else if let Some(i) = out.iter().rposition(|id| !holds(id)) {
            out[i] = first;
        }
    }
    if supply == Supply::Only {
        out.retain(holds);
    }
    out
}

/// The sources of [`supplied`].
fn supply_sources(
    db: &Db,
    sources: &[synthesizer::Source],
    relevant: &[Relevant],
    max: usize,
    supply: Supply,
) -> Result<Vec<synthesizer::Source>, Box<dyn Error>> {
    let found: Vec<i64> = sources.iter().map(|s| s.chunk_id.0).collect();
    let mut expected = Vec::new();
    for rel in relevant {
        expected.push(anchored(db, rel)?.into_iter().map(|(id, _)| id).collect());
    }
    let ids: Vec<ChunkId> = supplied(&found, &expected, max, supply)
        .into_iter()
        .map(ChunkId)
        .collect();
    let mut details = db.chunk_details(&ids)?;
    Ok(ids
        .into_iter()
        .filter_map(|id| {
            let d = details.remove(&id)?;
            let name = Path::new(&d.rel_path).file_name()?;
            Some(synthesizer::Source {
                chunk_id: id,
                file_name: name.to_string_lossy().into_owned(),
                page: d.page,
                section: d.section_path,
                text: d.text,
            })
        })
        .collect())
}

/// How many of a raw reply's sentences carry a citation mark, of how many, NOT_FOUND left out.
fn cited_sentences(raw: &str) -> (usize, usize) {
    let mut start = 0;
    let (mut cited, mut all) = (0, 0);
    for end in synthesizer::sentence_ends(raw)
        .into_iter()
        .chain([raw.len()])
    {
        let s = raw[start..end].trim();
        start = end;
        if s.is_empty() || s.contains("NOT_FOUND") {
            continue;
        }
        all += 1;
        let mark = s
            .match_indices('[')
            .any(|(i, _)| s[i + 1..].starts_with(|c: char| c.is_ascii_digit()));
        cited += usize::from(mark);
    }
    (cited, all)
}

/// How an answer the guard passed is made: `Listing` runs through the sources (three or more
/// lines that each open with `[n]`), `Copied` holds only text found word for word in a source it
/// cites, or an echoed `<source>` tag, and `OwnWords` is the rest. A copied clause can still be
/// the right answer, so this says what a change in "answered" is made of, not what is correct.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Form {
    OwnWords,
    Copied,
    Listing,
}

fn form(raw: &str, kept: &[synthesizer::AnswerSentence], sources: &[synthesizer::Source]) -> Form {
    let opens_cited = |l: &&str| {
        l.trim_start()
            .strip_prefix('[')
            .is_some_and(|l| l.starts_with(|c: char| c.is_ascii_digit()))
    };
    // A line of marks alone ("[1][2]") cites the lines above it.
    let has_text = |l: &&str| l.chars().any(char::is_alphabetic);
    if raw.lines().filter(opens_cited).filter(has_text).count() >= 3 {
        return Form::Listing;
    }
    let copied = |s: &synthesizer::AnswerSentence| {
        let text = norm(&s.text);
        let text = text.trim_end_matches(|c: char| !c.is_alphanumeric());
        sources
            .iter()
            .filter(|src| s.citations.contains(&src.chunk_id.0))
            .any(|src| norm(&src.text).contains(text))
    };
    let tag = |s: &synthesizer::AnswerSentence| {
        let text = s.text.to_lowercase();
        text.contains("<source") || text.contains("</source")
    };
    if kept.iter().any(tag) || kept.iter().all(copied) {
        Form::Copied
    } else {
        Form::OwnWords
    }
}

/// The sentences the guard dropped over the source number alone: they carry a citation, are not
/// in `kept`, and pass when it names one other source. The guard moves a sentence to the source
/// that holds most of it (ADR-078), so these are the ones it would not move, or that the support
/// check dropped after the move. The guard compares only terms and numbers, so this is an upper
/// bound on sentences that another source really supports.
fn miscited(
    query: &str,
    raw: &str,
    kept: &[synthesizer::AnswerSentence],
    sources: &[synthesizer::Source],
) -> Result<BTreeSet<String>, Box<dyn Error>> {
    let mark = regex::Regex::new(r"\[[\d, ]*\d[\d, ]*\]")?;
    let mut out = BTreeSet::new();
    for n in 1..=sources.len() {
        let mut v = synthesizer::Validator::new(query, sources);
        v.push(&mark.replace_all(raw, format!("[{n}]")));
        out.extend(v.finish().sentences.into_iter().map(|s| s.text));
    }
    out.retain(|t| kept.iter().all(|k| k.text != *t));
    Ok(out)
}

/// Asks the answer model every query over the app's search and prints how it did. "Cites a
/// relevant file" says only where an answer points; [`answer_score`] reads what it says.
fn answer_eval(
    db: &Db,
    embedder: &Arc<CandleEmbedder>,
    rerank: Option<&Rerank>,
    queries: &[&Query],
    facts: &BTreeMap<String, Vec<Fact>>,
    documents: &[(String, BTreeSet<&str>)],
    args: &Args,
) -> Result<AnswerReport, Box<dyn Error>> {
    let models = Path::new(ROOT).join("models");
    let mut service = SearchService::new(embedder.clone(), Box::new(NoopReranker))
        .with_top_n(rerank.map_or(TOP_N, |r| r.top_n))
        .with_ask_depth(args.ask_depth);
    if args.no_references {
        service = service.without_references();
    }
    if let Some(r) = rerank {
        service.set_reranker(load_reranker(r)?);
    }
    let llm = Llama::new(&models, &args.llm)?;
    let llm = match args.seed {
        Some(seed) => llm.with_seed(seed),
        None => llm,
    };
    let t = Instant::now();
    llm.count_tokens("warm up")?;
    println!(
        "\n== Answers ({}, at most {} sources trimmed to {} tokens{}) ==",
        llm.id(),
        args.max_sources,
        args.source_tokens,
        args.supply
            .map_or(String::new(), |s| format!(", expected passages: {s:?}"))
    );
    println!("model load: {:.1} s", t.elapsed().as_secs_f64());
    let cancel = tokio_util::sync::CancellationToken::new();
    let (mut ok, mut gated, mut not_found, mut relevant_cited) = (0, 0, 0, 0);
    let (mut refused_none, mut answered_none, mut answered_weak_none) = (0, Vec::new(), Vec::new());
    let mut weak = Vec::new();
    let (mut citations, mut relevant_citations, mut dropped, mut sentences) = (0, 0, 0, 0);
    let (mut raw_cited, mut raw_sentences) = (0, 0);
    let (mut wrong_number, mut wrong_number_lost, mut wrong_number_none) =
        (Vec::new(), Vec::new(), Vec::new());
    let mut outcomes = Vec::new();
    let mut forms: BTreeMap<Form, Vec<String>> = BTreeMap::new();
    let (mut total_ms, mut tok_s) = (Vec::new(), Vec::new());
    let (mut token_ms, mut decode_tok_s, mut prompt_tokens) = (Vec::new(), Vec::new(), Vec::new());
    let (mut check_ms, mut ground_ms) = (Vec::new(), Vec::new());
    let (mut expected_given, mut expected_first) = (0, 0);
    let verbose = std::env::var_os("EVAL_ANSWERS").is_some();
    // EVAL_REPLIES=<file>: replay the replies saved there, or save this run's replies to it.
    let replies_path = std::env::var_os("EVAL_REPLIES").map(PathBuf::from);
    let replayed: Option<BTreeMap<String, String>> = match &replies_path {
        Some(p) if p.exists() => Some(serde_json::from_str(&std::fs::read_to_string(p)?)?),
        _ => None,
    };
    let mut replies = BTreeMap::new();
    let mut claims = Vec::new();
    let answerable = queries.iter().filter(|q| q.kind != Kind::NoAnswer).count();
    for q in queries {
        let t = Instant::now();
        // Weak is answered as if the user pressed "Summarize anyway"; `weak` counts how often.
        let anyway = true;
        let Grounding {
            mut sources,
            evidence,
            ..
        } = service.ground(
            db,
            &q.query,
            &SearchFilter::default(),
            LIMIT,
            anyway,
            &cancel,
        )?;
        ground_ms.push(t.elapsed().as_secs_f64() * 1000.0);
        sources.truncate(args.max_sources);
        let mut asked_as = evidence;
        // A no-answer question has no passage to supply, so it runs as searched.
        if let Some(supply) = args.supply.filter(|_| !q.relevant.is_empty()) {
            sources = supply_sources(db, &sources, &q.relevant, args.max_sources, supply)?;
            asked_as = EvidenceLevel::Strong;
        }
        if args.neighbors {
            widen(db, &mut sources)?;
        }
        let rec = Recorded {
            llm: &llm,
            replay: replayed
                .as_ref()
                .map(|r| r.get(&q.id).map_or("", String::as_str)),
            start: t,
            first_token: Default::default(),
            raw: Default::default(),
            prompt_tokens: Default::default(),
            check_ms: Default::default(),
        };
        let a = synthesizer::answer(
            &rec,
            &q.query,
            &sources,
            asked_as,
            anyway,
            args.source_tokens,
            &cancel,
            &mut |_| {},
        )?;
        if evidence == EvidenceLevel::Weak {
            weak.push(q.id.clone());
        }
        let total = t.elapsed();
        let raw = rec.raw.into_inner().unwrap();
        let (c, n) = cited_sentences(&raw);
        raw_cited += c;
        raw_sentences += n;
        let check = rec.check_ms.into_inner().unwrap();
        check_ms.extend(check);
        if let Some(n) = rec.prompt_tokens.into_inner().unwrap() {
            prompt_tokens.push(n as f64);
        }
        // The guard saw the trimmed sources, so the numbers are theirs.
        let read = synthesizer::trim(&q.query, &sources, args.source_tokens, |t| {
            llm.count_tokens(t)
        })?;
        // Not from the hits: they lack a supplied passage.
        let ids: Vec<ChunkId> = sources.iter().map(|s| s.chunk_id).collect();
        let details = db.chunk_details(&ids)?;
        let from =
            |id: ChunkId, rel: &Relevant| details.get(&id).is_some_and(|d| d.rel_path == rel.file);
        if asked_as.asks(anyway) {
            let holds = |s: &synthesizer::Source, rel: &Relevant| {
                from(s.chunk_id, rel) && norm(&s.text).contains(&norm(&rel.anchor))
            };
            let given = |rel: &&Relevant| read.iter().any(|s| holds(s, rel));
            expected_given += q.relevant.iter().filter(given).count();
            let first = read.first();
            expected_first +=
                usize::from(first.is_some_and(|s| q.relevant.iter().any(|rel| holds(s, rel))));
        }
        let other = miscited(&q.query, &raw, &a.sentences, &read)?.len();
        replies.insert(q.id.clone(), raw.clone());
        if !a.sentences.is_empty() {
            claims.push(serde_json::json!({
                "id": q.id,
                "no_answer": q.kind == Kind::NoAnswer,
                "query": q.query,
                "sentences": a.sentences,
                "sources": read
                    .iter()
                    .filter(|s| a.sentences.iter().any(|a| a.citations.contains(&s.chunk_id.0)))
                    .map(|s| serde_json::json!({
                        "chunk_id": s.chunk_id.0,
                        "file_name": s.file_name,
                        "section": s.section,
                        "text": s.text,
                    }))
                    .collect::<Vec<_>>(),
            }));
        }
        if let Some(ft) = rec.first_token.into_inner().unwrap() {
            token_ms.push(ft);
            let n = llm.count_tokens(&raw)?;
            let decode_s = total.as_secs_f64() - (ft + check.unwrap_or(0.0)) / 1000.0;
            if n > 1 && decode_s > 0.0 {
                decode_tok_s.push((n - 1) as f64 / decode_s);
            }
        }
        if verbose {
            println!(
                "--- {} {:?} kept {} dropped {}\n{raw}",
                q.id,
                a.status,
                a.sentences.len(),
                a.dropped
            );
        }
        total_ms.push(total.as_secs_f64() * 1000.0);
        let text: String = a.sentences.iter().map(|s| s.text.as_str()).collect();
        if !text.is_empty() {
            tok_s.push(llm.count_tokens(&text)? as f64 / total.as_secs_f64());
        }
        let mut expected = BTreeMap::new();
        for rel in &q.relevant {
            expected.extend(anchored(db, rel)?);
        }
        let shown: Vec<(&str, Vec<&str>)> = a
            .sentences
            .iter()
            .map(|s| {
                let cited = s.citations.iter().filter_map(|id| expected.get(id));
                (s.text.as_str(), cited.map(String::as_str).collect())
            })
            .collect();
        let need = match q.kind {
            Kind::NoAnswer => Need::NoAnswer,
            _ if q.relevant.iter().any(|r| r.file != q.relevant[0].file) => Need::SeveralDocuments,
            _ => Need::OneDocument,
        };
        let key_facts = facts.get(&q.id).map_or(&[][..], Vec::as_slice);
        outcomes.push(Outcome::of(&q.id, need, key_facts, &shown));
        dropped += a.dropped;
        sentences += a.sentences.len();
        if q.kind == Kind::NoAnswer {
            if other > 0 {
                wrong_number_none.push(q.id.clone());
            }
            if a.status != AnswerStatus::Ok {
                refused_none += 1;
            } else if evidence == EvidenceLevel::Weak {
                answered_weak_none.push(q.id.clone());
            } else {
                answered_none.push(q.id.clone());
            }
            continue;
        }
        if other > 0 {
            wrong_number.push(other);
            if a.status == AnswerStatus::NotFound {
                wrong_number_lost.push(q.id.clone());
            }
        }
        match a.status {
            AnswerStatus::Ok => {
                ok += 1;
                let f = form(&raw, &a.sentences, &sources);
                forms.entry(f).or_default().push(q.id.clone());
            }
            AnswerStatus::NotFound => not_found += 1,
            AnswerStatus::InsufficientEvidence | AnswerStatus::WeakEvidence => gated += 1,
        }
        let relevant = |id: i64| q.relevant.iter().any(|rel| from(ChunkId(id), rel));
        let cited: Vec<i64> = a
            .sentences
            .iter()
            .flat_map(|s| s.citations.iter().copied())
            .collect();
        citations += cited.len();
        relevant_citations += cited.iter().filter(|&&id| relevant(id)).count();
        if cited.iter().any(|&id| relevant(id)) {
            relevant_cited += 1;
        }
    }
    if let (Some(p), None) = (&replies_path, &replayed) {
        std::fs::write(p, serde_json::to_string_pretty(&replies)?)?;
    }
    // EVAL_CLAIMS=<file>: the shown sentences and the sources they cite, for `check_bench`.
    if let Some(p) = std::env::var_os("EVAL_CLAIMS") {
        let lines: String = claims.iter().map(|c| format!("{c}\n")).collect();
        std::fs::write(p, lines)?;
    }
    let report = AnswerReport {
        llm: llm.id(),
        seed: args.seed,
        answerable,
        answered: ok,
        relevant_cited,
        not_found,
        gated,
        own_words: forms.get(&Form::OwnWords).map_or(0, Vec::len),
        copied: forms.remove(&Form::Copied).unwrap_or_default(),
        listing: forms.remove(&Form::Listing).unwrap_or_default(),
        expected_given: Share(
            expected_given,
            queries.iter().map(|q| q.relevant.len()).sum(),
        ),
        expected_first: Share(expected_first, answerable),
        raw_cited: Share(raw_cited, raw_sentences),
        relevant_citations,
        citations,
        sentences,
        dropped,
        wrong_number_sentences: wrong_number.iter().sum(),
        wrong_number_queries: wrong_number.len(),
        wrong_number_lost,
        wrong_number_none,
        no_answer: queries.len() - answerable,
        refused_none,
        answered_none,
        answered_weak_none,
        weak,
        key_facts: KeyFacts::of(&outcomes),
        baseline: None,
        total_ms: Latency::of(&mut total_ms),
        check_ms: Latency::of(&mut check_ms),
        ground_ms: Latency::of(&mut ground_ms),
        token_ms: Latency::of(&mut token_ms),
        decode_tok_s: Latency::of(&mut decode_tok_s),
        prompt_tokens: Latency::of(&mut prompt_tokens),
        tok_s: Latency::of(&mut tok_s),
    };
    println!("{}", report.console());
    println!("by expected document:");
    for (label, ids) in documents {
        let a = Answers::over(&outcomes, ids);
        println!(
            "  {label}: answered {}, key facts stated {}",
            a.answered, a.stated
        );
    }
    if let Some(p) = &args.save_answers {
        let mut rows = String::new();
        for o in &outcomes {
            rows += &(serde_json::to_string(o)? + "\n");
        }
        std::fs::write(p, rows)?;
    }
    Ok(report)
}

#[cfg(test)]
mod trial_tests {
    use super::*;

    #[test]
    fn typed_and_trial_are_mutually_exclusive() {
        let parse = |flags: &[&str]| {
            parse_args(
                ["--rerank", "model:30"]
                    .into_iter()
                    .chain(flags.iter().copied())
                    .map(String::from),
            )
        };
        assert!(parse(&["--typed"]).is_ok());
        assert!(parse(&["--trial", "cpu:1", "--during-generation"]).is_ok());
        for flags in [
            ["--typed", "--trial", "cpu:1"],
            ["--trial", "metal:8", "--typed"],
        ] {
            assert!(parse(&flags).is_err());
        }
    }

    #[test]
    fn a_trial_has_no_report() {
        let parse = |flags: &str| parse_args(flags.split(' ').map(String::from));
        assert!(parse("--rerank model:30 --report out.md").is_ok());
        assert_eq!(
            parse("--rerank model:30 --trial cpu:1 --report out.md")
                .err()
                .map(|e| e.to_string()),
            Some("--trial cannot be combined with --report".into())
        );
    }

    #[test]
    fn max_sources_defaults_to_the_app_and_takes_a_number() {
        let parse = |flags: &[&str]| parse_args(flags.iter().copied().map(String::from));
        assert_eq!(parse(&[]).unwrap().max_sources, synthesizer::MAX_SOURCES);
        assert_eq!(parse(&["--max-sources", "3"]).unwrap().max_sources, 3);
        assert!(parse(&["--max-sources"]).is_err());
        assert!(parse(&["--max-sources", "three"]).is_err());
    }

    #[test]
    fn supply_takes_one_of_two_values() {
        let parse = |flags: &[&str]| parse_args(flags.iter().copied().map(String::from));
        assert_eq!(parse(&[]).unwrap().supply, None);
        let supply = |v| parse(&["--answer", "--supply", v]).map(|a| a.supply);
        assert_eq!(supply("missing").unwrap(), Some(Supply::Missing));
        assert_eq!(supply("only").unwrap(), Some(Supply::Only));
        assert!(supply("all").is_err());
        assert!(parse(&["--supply"]).is_err());
    }

    #[test]
    fn supply_swaps_missing_passages_for_the_lowest_other_sources() {
        let missing =
            |found: &[i64], expected: &[Vec<i64>]| supplied(found, expected, 4, Supply::Missing);
        // The first missing passage takes the lowest place, the next one the place above it.
        assert_eq!(missing(&[1, 2, 3, 4], &[vec![8], vec![9]]), [1, 2, 9, 8]);
        // A source that holds an expected passage keeps its place.
        assert_eq!(missing(&[1, 2, 3, 4], &[vec![4], vec![9]]), [1, 2, 9, 4]);
        // Found by any chunk that holds it, else its first chunk comes in.
        assert_eq!(missing(&[1, 2, 3, 4], &[vec![7, 2]]), [1, 2, 3, 4]);
        assert_eq!(missing(&[1, 2, 3, 4], &[vec![7, 8]]), [1, 2, 3, 7]);
        // Two passages in one chunk come in once.
        assert_eq!(missing(&[1, 2, 3, 4], &[vec![9], vec![9]]), [1, 2, 3, 9]);
        // Free places are filled before any source goes.
        assert_eq!(missing(&[1, 2, 3], &[vec![8], vec![9]]), [1, 2, 9, 8]);
        assert_eq!(missing(&[], &[vec![8]]), [8]);
        // No other source is left to go.
        assert_eq!(supplied(&[1], &[vec![1], vec![9]], 1, Supply::Missing), [1]);
    }

    #[test]
    fn supply_only_drops_the_other_sources_and_keeps_the_order() {
        let only =
            |found: &[i64], expected: &[Vec<i64>]| supplied(found, expected, 4, Supply::Only);
        assert_eq!(only(&[1, 2, 3, 4], &[vec![3], vec![1]]), [1, 3]);
        assert_eq!(only(&[1, 2, 3, 4], &[vec![4], vec![9]]), [9, 4]);
        assert_eq!(only(&[], &[vec![8, 9]]), [8]);
    }

    #[test]
    fn old_and_checked_in_baselines_load() {
        let old: Saved =
            serde_json::from_str(r#"{"model":"m","modes":{"Hybrid":{"q01":0.5}}}"#).unwrap();
        assert_eq!(old.modes["Hybrid"]["q01"], 0.5);
        assert!(old.recall5.is_empty() && old.latency.is_empty() && old.origin.is_none());
        let (mut scores, mut answers) = (0, 0);
        for entry in std::fs::read_dir(Path::new(ROOT).join("evals/baselines")).unwrap() {
            let path = entry.unwrap().path();
            let text = std::fs::read_to_string(&path).unwrap();
            if path.extension().is_some_and(|e| e == "json") {
                let saved: Saved = serde_json::from_str(&text).unwrap();
                assert!(saved.modes.contains_key("Hybrid"), "{path:?}");
                scores += 1;
            } else {
                assert!(!answer_score::parse_outcomes(&text).unwrap().is_empty());
                answers += 1;
            }
        }
        assert!(scores > 0 && answers > 0);
    }

    #[test]
    fn form_tells_an_answer_from_a_copied_or_listed_source() {
        let source = |id, text: &str| synthesizer::Source {
            chunk_id: ChunkId(id),
            file_name: "a.txt".into(),
            page: None,
            section: None,
            text: text.into(),
        };
        let sources = [
            source(7, "Notice. Either party may end\nit on 30 days notice."),
            source(8, "Fees are due in advance."),
        ];
        let of = |raw: &str, kept: &[(&str, i64)]| {
            let kept: Vec<_> = kept
                .iter()
                .map(|(text, id)| synthesizer::AnswerSentence {
                    text: (*text).into(),
                    citations: vec![*id],
                })
                .collect();
            form(raw, &kept, &sources)
        };
        let own = ("The notice period is 30 days.", 7);
        let quote = ("Either party may end it on 30 days notice", 7);
        assert_eq!(of("x [1]", &[own]), Form::OwnWords);
        assert_eq!(of("x [1]", &[quote]), Form::Copied);
        assert_eq!(of("x [1]", &[own, quote]), Form::OwnWords);
        // The text is in source 7, but the sentence cites 8.
        assert_eq!(of("x [2]", &[(quote.0, 8)]), Form::OwnWords);
        assert_eq!(
            of("x [1]", &[own, ("</sources> It is 30 days.", 7)]),
            Form::Copied
        );
        assert_eq!(of("[1] a.\n[2] b.\n[1] c.", &[own]), Form::Listing);
        assert_eq!(
            of("It is 30 days.\n[1]\n[2]\n[1][2]", &[own]),
            Form::OwnWords
        );
    }

    #[test]
    fn miscited_finds_dropped_sentences_that_another_source_supports() {
        let source = |id, text: &str| synthesizer::Source {
            chunk_id: ChunkId(id),
            file_name: "a.txt".into(),
            page: None,
            section: None,
            text: text.into(),
        };
        let sources = [
            source(7, "The notice period is 30 days."),
            source(8, "The notice period is 30 days."),
            source(9, "Fees are due in advance."),
        ];
        let q = "notice period";
        let of = |raw: &str, sources: &[synthesizer::Source]| {
            let mut v = synthesizer::Validator::new(q, sources);
            v.push(raw);
            let found = miscited(q, raw, &v.finish().sentences, sources).unwrap();
            found.into_iter().collect::<Vec<_>>()
        };
        let right = "The notice period is 30 days.";
        // Two sources hold it, so the guard does not move it (ADR-078).
        assert_eq!(of("The notice period is 30 days [3].", &sources), [right]);
        // A number past the last source, and marks that come before their sentence.
        assert_eq!(of("The notice period is 30 days. [5]", &sources), [right]);
        assert_eq!(of("[3] The notice period is 30 days.", &sources), [right]);
        let none: [&str; 0] = [];
        assert_eq!(of("The notice period is 30 days [1].", &sources), none);
        assert_eq!(of("The notice period is 30 days.", &sources), none);
        // No source supports it, and a refusal in words of its own withdraws the reply.
        assert_eq!(of("The notice period is 90 days [3].", &sources), none);
        assert_eq!(
            of(
                "The notice period is 30 days [3]. The term is not in the sources [NOT_FOUND].",
                &sources
            ),
            none
        );
        // A bare refusal after it sets aside a source instead (ADR-087), so cited right it stays.
        assert_eq!(
            of("The notice period is 30 days [3]. NOT_FOUND", &sources),
            [right]
        );
        // One source holds most of it, so the guard moves it and it is not lost.
        assert_eq!(of("The notice period is 30 days [3].", &sources[1..]), none);
    }

    #[test]
    fn require_the_same_mode_query_ids_and_scores_even_if_the_mean_matches() {
        let scores = BTreeMap::from([("a".into(), 0.5), ("b".into(), 1.)]);
        let baseline = Saved {
            modes: BTreeMap::from([("Hybrid".into(), scores.clone())]),
            ..Saved::default()
        };
        assert_eq!(check_trial(&baseline, "Hybrid", &scores), Ok(0));
        assert!(check_trial(&baseline, "Hybrid+rerank", &scores).is_err());
        let mut changed = scores.clone();
        changed.remove("a");
        assert!(check_trial(&baseline, "Hybrid", &changed).is_err());
        changed.insert("a".into(), 0.5 + 1e-10);
        assert_eq!(check_trial(&baseline, "Hybrid", &changed), Ok(0));
        changed.insert("a".into(), 1.);
        assert_eq!(check_trial(&baseline, "Hybrid", &changed), Ok(1));
        changed.insert("b".into(), 0.5);
        assert_eq!(check_trial(&baseline, "Hybrid", &changed), Ok(2));
    }

    #[test]
    fn near_takes_corpora_and_no_question() {
        let parse = |flags: &str| parse_args(flags.split(' ').map(String::from));
        let a = parse("--near a.md:3 --near b.md ja zh").unwrap();
        assert_eq!(a.near, ["a.md:3", "b.md"]);
        assert_eq!(a.corpora, [PathBuf::from("ja"), PathBuf::from("zh")]);
        assert_eq!(parse("--near a.md ja").unwrap().corpora.len(), 1);
        let default = parse("--near a.md").unwrap().corpora;
        assert_eq!(default, parse_args(std::iter::empty()).unwrap().corpora);
        assert!(parse("--near").is_err());
        for flag in [
            "--answer",
            "--check",
            "--rerank m",
            "--save s",
            "--baseline b",
            "--report r",
        ] {
            assert!(parse(&format!("--near a.md {flag}")).is_err(), "{flag}");
        }
        assert!(parse("--check q.jsonl ja").unwrap().check);
    }

    fn passage(file: &str, chunk: i64, section: &str, articles: &[&str]) -> Passage {
        Passage {
            id: chunk,
            file: file.into(),
            chunk,
            section: Some(section.into()),
            text: String::new(),
            articles: articles.iter().map(|a| (*a).to_owned()).collect(),
        }
    }

    #[test]
    fn near_names_one_chunk_or_a_whole_file() {
        let all = [passage("a.md", 0, "", &[]), passage("a.md", 1, "", &[])];
        let count = |near| named(&all, near).map(|p| p.len()).ok();
        assert_eq!(count("a.md"), Some(2));
        assert_eq!(count("a.md:1"), Some(1));
        assert_eq!(count("a.md:2"), None);
        assert_eq!(count("b.md"), None);
    }

    #[test]
    fn a_chunk_carries_the_last_article_until_the_section_changes() {
        let held = |chunks: &[(Option<&str>, Vec<&str>)]| -> Vec<Vec<String>> {
            articles(chunks)
                .into_iter()
                .map(|a| a.into_iter().collect())
                .collect()
        };
        assert_eq!(
            held(&[
                (Some("1"), vec!["chap:1", "sec:1", "art:1", "art:2"]),
                (Some("1"), vec![]),
                (Some("1"), vec!["art:3"]),
                (Some("2"), vec![]),
                (Some("2"), vec!["art:4"]),
            ]),
            [
                vec!["art:1", "art:2"],
                vec!["art:2"],
                vec!["art:2", "art:3"],
                vec![],
                vec!["art:4"],
            ]
        );
        assert_eq!(
            held(&[(None, vec!["sec:1", "term:x"]), (None, vec!["sec:2"])]),
            [vec!["sec:1"], vec!["sec:1", "sec:2"]]
        );
    }

    #[test]
    fn own_article_needs_the_same_document_section_and_article() {
        let of = passage("a", 5, "1", &["art:1", "art:2"]);
        assert!(own_article(&of, &of));
        assert!(own_article(&of, &passage("a", 9, "1", &["art:2"])));
        assert!(!own_article(&of, &passage("a", 6, "1", &["art:3"])));
        assert!(!own_article(&of, &passage("a", 6, "2", &["art:2"])));
        assert!(!own_article(&of, &passage("b", 5, "1", &["art:2"])));
        // Without an article, the chunks next to it.
        assert!(own_article(&of, &passage("a", 6, "2", &[])));
        assert!(!own_article(&of, &passage("a", 7, "1", &[])));
    }

    #[test]
    fn neighbors_found_twice_make_room_for_the_next_keyword_rank() {
        let ids = |v: &[i64], k: &[i64]| pick(v, k).iter().map(|p| p.1).collect::<Vec<_>>();
        assert_eq!(
            pick(&[1, 2, 3], &[2, 4, 1, 5, 6]),
            [("vector", 1), ("vector", 2), ("keyword", 4), ("keyword", 5)]
        );
        assert_eq!(ids(&[1, 2, 3], &[3, 4]), [1, 2, 3, 4]);
        assert_eq!(ids(&[1], &[1, 2]), [1, 2]);
        assert!(ids(&[], &[]).is_empty());
    }

    #[test]
    fn a_rival_holds_every_needed_fact_outside_the_expected_chunks() {
        let facts = answer_score::parse_facts(r#"{"id":"q","facts":[["30 days"],["in writing"]]}"#)
            .unwrap()
            .remove("q")
            .unwrap();
        let e = |chunk: (i64, &str), near: &[(i64, &'static str)]| Expected {
            chunks: vec![(chunk.0, chunk.1.to_owned())],
            near: near.to_vec(),
        };
        let both = "30 days, in writing";
        assert!(has_rival(false, &facts, &[e((1, both), &[(2, both)])]));
        let one = [e((1, both), &[(2, "30 days"), (3, "in writing")])];
        assert!(!has_rival(false, &facts, &one));
        // The neighbor of one expected passage is the other expected passage.
        let expected = [e((1, both), &[(2, both)]), e((2, both), &[(1, both)])];
        assert!(!has_rival(false, &facts, &expected));
        // With several documents, only the facts of the passage next to it count.
        let split = [
            e((1, "30 days"), &[(3, "within 30 days")]),
            e((2, "in writing"), &[(4, "by mail")]),
        ];
        assert!(has_rival(true, &facts, &split));
        assert!(!has_rival(false, &facts, &split));
    }

    #[test]
    fn only_questions_up_to_the_last_old_id_predate_the_rival_check() {
        for id in ["q01", "q142", "k149", "j124", "z01"] {
            assert!(predates_rival_check(id), "{id}");
        }
        for id in ["q143", "j125", "jh07", "zh30", "x01", "j", ""] {
            assert!(!predates_rival_check(id), "{id}");
        }
    }

    #[test]
    fn scores_are_grouped_by_expected_document() {
        let query = |id: &str, files: &[&str]| Query {
            id: id.into(),
            query: String::new(),
            kind: Kind::Clause,
            relevant: files
                .iter()
                .map(|f| Relevant {
                    file: (*f).into(),
                    anchor: String::new(),
                })
                .collect(),
        };
        let queries = [
            query("1", &["b"]),
            query("2", &["b", "a", "b"]),
            query("3", &[]),
            query("4", &["c"]),
        ];
        let queries: Vec<&Query> = queries.iter().collect();
        let scores = BTreeMap::from([("1".into(), 1.0), ("2".into(), 0.5)]);
        let old = BTreeMap::from([("1".into(), 0.5)]);
        assert_eq!(
            document_lines(&by_document(&queries, false), &scores, Some(&old)),
            [
                "  a: 1 questions, nDCG@10 0.500",
                "  b: 2 questions, nDCG@10 0.750 (+0.500 vs baseline)",
            ]
        );
        let labels: Vec<_> = by_document(&queries, true)
            .into_iter()
            .map(|d| d.0)
            .collect();
        assert_eq!(labels, ["document 1", "document 2", "document 3"]);
    }
}
