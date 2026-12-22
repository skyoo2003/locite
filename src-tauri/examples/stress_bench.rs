// SPDX-License-Identifier: GPL-3.0-or-later
//! Stress run and crash test over the beta set from `make_corpus <dir> --beta`.
//!
//! `cargo run --release --example stress_bench -- <corpus> <work> [mode]`, under `/usr/bin/time -l`
//! for peak RSS. Needs the default embedding model in `models/` (`scripts/fetch-models.sh`).
//!
//! - `full` (default): fresh DB in `<work>`, index the corpus, print time, outcomes, DB size,
//!   integrity_check, and search latency.
//! - `crash <seconds>`: start `full` as a child, SIGKILL it after `<seconds>`, then `resume`.
//! - `check`: integrity_check and the FTS5 content check on the DB in `<work>`.
//! - `resume`: reopen the DB in `<work>`, run integrity_check, count unfinished documents, rescan,
//!   and fail unless every document ends indexed or failed with a reason and integrity_check passes.
//! - `traps [--full] [--fake-embedder]`: write the trap set (`examples/shared/traps.rs`) to
//!   `<corpus>/traps`, index it, move one file and rename another, rescan, and print each file's
//!   outcome by trap ID, kind, and doc_id, never by name, since this output goes into issues.
//!   `--full` adds the 5,000-page PDF and the 5 GB sparse file; `--fake-embedder` needs no model.
//!
//! The DB key lives in `<work>/key` for this run only. It is a bench key, never the keychain.

#[path = "shared/traps.rs"]
mod traps;

use std::collections::{BTreeMap, HashMap};
use std::error::Error;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use locite_lib::ingest::chunker::{ChunkerConfig, TokenCounter};
use locite_lib::ingest::isolate::{self, HelperCommand};
use locite_lib::ingest::parser::{ParserRegistry, INDEXED_EXTENSIONS};
use locite_lib::ingest::pipeline::register_folder;
use locite_lib::ingest::queue::{IndexQueue, QueueConfig, Services};
use locite_lib::rag::embedder::{CandleEmbedder, Embedder, FakeEmbedder, MODELS};
use locite_lib::rag::hybrid::{NoopReranker, SearchMode, SearchService};
use locite_lib::storage::db::Db;
use locite_lib::storage::keychain::DbKey;
use locite_lib::storage::vector_store::SearchFilter;
use tokio_util::sync::CancellationToken;

type R<T> = Result<T, Box<dyn Error>>;
/// What embeds the chunks and what counts their tokens.
type Models = (Arc<dyn Embedder>, Arc<dyn TokenCounter>);

/// Tokens as `ceil(chars / 4)`, beside `FakeEmbedder` when no model is fetched.
struct CharApprox;

impl TokenCounter for CharApprox {
    fn count(&self, text: &str) -> usize {
        text.chars().count().div_ceil(4)
    }
}

/// Counts the passages the inner embedder is given.
struct Counting {
    inner: Arc<dyn Embedder>,
    passages: AtomicUsize,
}

impl Embedder for Counting {
    fn dim(&self) -> usize {
        self.inner.dim()
    }
    fn model_id(&self) -> &str {
        self.inner.model_id()
    }
    fn embed_passages(
        &self,
        texts: &[&str],
    ) -> Result<Vec<Vec<f32>>, locite_lib::rag::error::RagError> {
        self.passages.fetch_add(texts.len(), Ordering::Relaxed);
        self.inner.embed_passages(texts)
    }
    fn embed_query(&self, text: &str) -> Result<Vec<f32>, locite_lib::rag::error::RagError> {
        self.inner.embed_query(text)
    }
}

const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
const QUERIES: &[&str] = &[
    "warranty disclaimer",
    "patent license grant",
    "redistribution of source code",
    "liability for damages",
    "attribution notice requirements",
    "termination of rights",
    "personal data processing obligations",
    "service level credits",
    "confidential information disclosure",
    "open source code reuse across agencies",
];
const SEARCHES: usize = 300;

fn main() {
    if std::env::args().nth(1).as_deref() == Some(isolate::HELPER_ARG) {
        serve_helper();
    }
    if let Err(e) = run() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

fn run() -> R<()> {
    let args: Vec<String> = std::env::args().collect();
    let (corpus, work) = match (args.get(1), args.get(2)) {
        (Some(c), Some(w)) => (PathBuf::from(c), PathBuf::from(w)),
        _ => {
            return Err(
                "usage: stress_bench <corpus> <work> [full|crash <s>|resume|check|traps [--full] [--fake-embedder]]"
                    .into(),
            )
        }
    };
    match args.get(3).map(String::as_str).unwrap_or("full") {
        "full" => full(&corpus, &work),
        "resume" => resume(&work),
        "check" => integrity(&*open(&work, false)?),
        "crash" => {
            let secs: u64 = args.get(4).ok_or("crash needs <seconds>")?.parse()?;
            crash(&corpus, &work, secs)
        }
        "traps" => {
            let flag = |f: &str| args[4..].iter().any(|a| a == f);
            let models: Models = if flag("--fake-embedder") {
                (Arc::new(FakeEmbedder), Arc::new(CharApprox))
            } else {
                let e = embedder()?;
                (e.clone(), e)
            };
            run_traps(&corpus.join("traps"), &work, flag("--full"), &models).map(|_| ())
        }
        m => Err(format!("unknown mode {m}").into()),
    }
}

/// The app's parse helper, plus an abort on T18's marker in place of a real PDFium crash.
fn serve_helper() -> ! {
    let parsers = isolate::Parsers::load(&traps::library());
    isolate::serve(move |req| {
        if req
            .bytes()
            .windows(traps::CRASH_MARKER.len())
            .any(|w| w == traps::CRASH_MARKER)
        {
            std::process::abort();
        }
        parsers.handle(req)
    })
}

/// This binary as the parse helper. Under `cargo test` the test harness stands in, through
/// `tests::helper_entry`.
fn helper() -> HelperCommand {
    let program = std::env::current_exe().unwrap_or_default();
    if cfg!(test) {
        return HelperCommand {
            program,
            args: [
                "tests::helper_entry",
                "--exact",
                "--nocapture",
                "--test-threads=1",
            ]
            .map(Into::into)
            .to_vec(),
            envs: vec![("STRESS_BENCH_HELPER".into(), "1".into())],
        };
    }
    HelperCommand {
        program,
        args: vec![isolate::HELPER_ARG.into()],
        envs: Vec::new(),
    }
}

fn open(work: &Path, fresh: bool) -> R<Arc<Db>> {
    let key_file = work.join("key");
    let key = if fresh {
        if work.exists() {
            std::fs::remove_dir_all(work)?;
        }
        std::fs::create_dir_all(work)?;
        let k = DbKey::generate()?;
        std::fs::write(&key_file, k.as_bytes())?;
        k
    } else {
        DbKey::from_slice(&std::fs::read(&key_file)?)?
    };
    Ok(Arc::new(Db::open(&work.join("stress.db"), &key)?))
}

fn start(db: &Arc<Db>, (embedder, counter): &Models) -> R<IndexQueue> {
    Ok(IndexQueue::start(
        Services {
            db: db.clone(),
            registry: ParserRegistry::full(&traps::library(), helper(), None),
            chunker: ChunkerConfig::default(),
            counter: counter.clone(),
            embedder: embedder.clone(),
        },
        QueueConfig::default(),
        CancellationToken::new(),
        |_| {},
    )?)
}

fn embedder() -> R<Arc<CandleEmbedder>> {
    Ok(Arc::new(CandleEmbedder::load(
        &Path::new(ROOT).join("models"),
        MODELS[0].id,
    )?))
}

fn index(db: &Arc<Db>, emb: &Models, id: i64, root: &Path) -> R<f64> {
    let q = start(db, emb)?;
    let t = Instant::now();
    q.rescan(id, root)?;
    if !q.wait_idle(Duration::from_secs(4 * 3600)) {
        return Err("indexing timed out".into());
    }
    Ok(t.elapsed().as_secs_f64())
}

fn full(corpus: &Path, work: &Path) -> R<()> {
    let db = open(work, true)?;
    let emb = embedder()?;
    let (id, root) = register_folder(&db, corpus)?;
    println!("indexing {} files", std::fs::read_dir(corpus)?.count());
    let secs = index(&db, &(emb.clone(), emb.clone()), id, &root)?;
    println!("indexing: {secs:.1} s");
    report(&db)?;
    integrity(&db)?;
    db.write(|c| c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(())))?;
    let size: u64 = std::fs::read_dir(work)?
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().starts_with("stress.db"))
        .map(|e| e.metadata().map(|m| m.len()).unwrap_or(0))
        .sum();
    println!("db size: {:.1} MB", size as f64 / 1e6);
    latency(&db, &emb)
}

fn report(db: &Db) -> R<()> {
    let rows: Vec<(String, Option<String>, i64)> = db.read(|c| {
        let mut s = c.prepare(
            "SELECT status, error_code, count(*) FROM documents GROUP BY 1, 2 ORDER BY 1, 2",
        )?;
        let rows = s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        rows.collect()
    })?;
    for (status, code, n) in rows {
        println!("documents {status} {}: {n}", code.unwrap_or_default());
    }
    let chunks: i64 = db.read(|c| c.query_row("SELECT count(*) FROM chunks", [], |r| r.get(0)))?;
    println!("chunks: {chunks}");
    Ok(())
}

fn integrity(db: &Db) -> R<()> {
    // Run it on the writer, because a reader whose only FTS5 use was an earlier integrity_check
    // reports "fts5: corruption found" after other connections write, though the data is intact
    // and a fresh connection or a MATCH on that reader sees it whole (docs/benchmarks.md).
    let r: String = db.write(|c| c.query_row("PRAGMA integrity_check", [], |r| r.get(0)))?;
    println!("integrity_check: {r}");
    // FTS5's own check with rank 1 also compares the index with the `chunks` content.
    let fts = db
        .write(|c| {
            c.execute(
                "INSERT INTO chunks_fts(chunks_fts, rank) VALUES ('integrity-check', 1)",
                [],
            )
        })
        .map(|_| "ok".to_owned())
        .unwrap_or_else(|e| e.to_string());
    println!("fts5 integrity-check: {fts}");
    if r != "ok" || fts != "ok" {
        return Err("integrity_check failed".into());
    }
    Ok(())
}

/// Documents a crash left half done: a pending row, or a row with no hash yet.
fn unfinished(db: &Db) -> R<i64> {
    Ok(db.read(|c| {
        c.query_row(
            "SELECT count(*) FROM documents WHERE status = 'pending' OR (status = 'indexed' AND sha256 IS NULL)",
            [],
            |r| r.get(0),
        )
    })?)
}

fn latency(db: &Db, emb: &Arc<CandleEmbedder>) -> R<()> {
    let search = SearchService::new(emb.clone(), Box::new(NoopReranker));
    for q in &QUERIES[..3] {
        search.search(db, q, SearchMode::Hybrid, &SearchFilter::default(), 10)?;
    }
    let mut lat = Vec::with_capacity(SEARCHES);
    for i in 0..SEARCHES {
        let s = Instant::now();
        search.search(
            db,
            QUERIES[i % QUERIES.len()],
            SearchMode::Hybrid,
            &SearchFilter::default(),
            10,
        )?;
        lat.push(s.elapsed());
    }
    lat.sort();
    let pct = |p: f64| {
        let i = ((lat.len() as f64 * p).ceil() as usize).clamp(1, lat.len()) - 1;
        lat[i].as_secs_f64() * 1000.0
    };
    println!(
        "search ({SEARCHES}, idle): p50 {:.0} ms, p95 {:.0} ms, p99 {:.0} ms, max {:.0} ms",
        pct(0.5),
        pct(0.95),
        pct(0.99),
        pct(1.0)
    );
    Ok(())
}

fn crash(corpus: &Path, work: &Path, secs: u64) -> R<()> {
    let mut child = std::process::Command::new(std::env::current_exe()?)
        .arg(corpus)
        .arg(work)
        .arg("full")
        .spawn()?;
    std::thread::sleep(Duration::from_secs(secs));
    if child.try_wait()?.is_some() {
        return Err("indexing finished before the kill; use fewer seconds".into());
    }
    child.kill()?; // SIGKILL: no destructor, no checkpoint, no clean close.
    child.wait()?;
    println!("killed indexing after {secs} s");
    resume(work)
}

fn resume(work: &Path) -> R<()> {
    let db = open(work, false)?;
    integrity(&db)?;
    let (id, root): (i64, String) = db.read(|c| {
        c.query_row("SELECT id, path FROM folders", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
    })?;
    println!("after the crash:");
    report(&db)?;
    println!("unfinished: {}", unfinished(&db)?);
    let emb = embedder()?;
    let secs = index(&db, &(emb.clone(), emb.clone()), id, Path::new(&root))?;
    println!("resumed indexing: {secs:.1} s");
    report(&db)?;
    let left = unfinished(&db)?;
    println!("unfinished after resume: {left}");
    integrity(&db)?;
    let orphans: i64 = db.read(|c| {
        c.query_row(
            "SELECT (SELECT count(*) FROM chunks WHERE doc_id NOT IN (SELECT id FROM documents))
                  + (SELECT count(*) FROM documents d WHERE d.status = 'indexed' AND d.size > 0
                     AND NOT EXISTS (SELECT 1 FROM chunks WHERE doc_id = d.id))",
            [],
            |r| r.get(0),
        )
    })?;
    println!("orphan chunks + indexed documents without chunks: {orphans}");
    if left != 0 || orphans != 0 {
        return Err("resume left unfinished or inconsistent documents".into());
    }
    Ok(())
}

/// One file's result: its trap ID, its kind (lowercase extension), its doc_id if it has a row, and
/// `indexed`, `failed <reason>`, `pending`, or `skipped <reason>`.
#[derive(Debug)]
struct Outcome {
    trap: String,
    kind: String,
    doc_id: Option<i64>,
    outcome: String,
    chunks: i64,
}

/// The second scan, after the move and the rename. Only the CI test reads it.
#[cfg_attr(not(test), allow(dead_code))]
struct Second {
    outcomes: Vec<Outcome>,
    /// Passages embedded. The move keeps the file name and the rename changes it, so when both
    /// kept their documents, exactly the renamed file's chunks, under its new name (ADR-059).
    passages: usize,
    /// Chunks of the renamed file.
    renamed_chunks: usize,
    /// Of the moved and the renamed file, how many kept their doc_id.
    kept: usize,
}

fn run_traps(root: &Path, work: &Path, full: bool, models: &Models) -> R<Second> {
    let counting = Arc::new(Counting {
        inner: models.0.clone(),
        passages: AtomicUsize::new(0),
    });
    let models: &Models = &(counting.clone(), models.1.clone());
    traps::write(root, full)?;
    let db = open(work, true)?;
    let (id, root) = register_folder(&db, root)?;
    let first = files(&root)?;
    println!("indexing {} trap files", first.len());
    println!("first scan: {:.1} s", index(&db, models, id, &root)?);
    let before = outcomes(&db, id, &root, &first)?;
    print_outcomes(&before);

    let ids = |db: &Db, rel: &str| outcomes(db, id, &root, &[rel.to_owned()]).map(|o| o[0].doc_id);
    let old = [ids(&db, traps::MOVE.0)?, ids(&db, traps::RENAME.0)?];
    std::fs::create_dir_all(root.join(traps::MOVE.1).parent().ok_or("no parent")?)?;
    std::fs::rename(root.join(traps::MOVE.0), root.join(traps::MOVE.1))?;
    std::fs::rename(root.join(traps::RENAME.0), root.join(traps::RENAME.1))?;
    let first_passages = counting.passages.load(Ordering::Relaxed);
    println!(
        "second scan, after a move and a rename: {:.1} s",
        index(&db, models, id, &root)?
    );
    let passages = counting.passages.load(Ordering::Relaxed) - first_passages;
    println!("second scan embedded {passages} passages");
    let after = outcomes(&db, id, &root, &files(&root)?)?;
    let mut kept = 0;
    let mut renamed_chunks = 0;
    for ((what, (from, to)), old) in [("moved", traps::MOVE), ("renamed", traps::RENAME)]
        .into_iter()
        .zip(old)
    {
        let o = after
            .iter()
            .find(|o| o.doc_id.is_some() && o.trap == trap_id(to))
            .ok_or("no row")?;
        let gone = ids(&db, from)?.is_none();
        let new = o.doc_id;
        kept += usize::from(old == new);
        let chunks: i64 = db.read(|c| {
            c.query_row(
                "SELECT count(*) FROM chunks WHERE doc_id = ?1",
                [new],
                |r| r.get(0),
            )
        })?;
        if what == "renamed" {
            renamed_chunks = usize::try_from(chunks)?;
        }
        println!(
            "{} {} {what}: doc_id {} -> {} ({}), old row {}: {}",
            o.trap,
            o.kind,
            fmt_id(old),
            fmt_id(new),
            if old == new { "kept" } else { "new id" },
            if gone { "removed" } else { "still there" },
            o.outcome
        );
    }
    println!("the renamed file holds {renamed_chunks} chunks");
    report(&db)?;
    integrity(&db)?;
    Ok(Second {
        outcomes: after,
        passages,
        renamed_chunks,
        kept,
    })
}

/// Every file under `root`, relative with `/`, sorted. Every trap name is valid UTF-8.
fn files(root: &Path) -> R<Vec<String>> {
    let mut out = Vec::new();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(d)? {
            let p = e?.path();
            if p.is_dir() {
                dirs.push(p);
            } else {
                let rel = p.strip_prefix(root)?.to_str().ok_or("name is not UTF-8")?;
                out.push(rel.replace(std::path::MAIN_SEPARATOR, "/"));
            }
        }
    }
    out.sort();
    Ok(out)
}

/// `t05a-docx-claims-2g/claims.docx` is trap `T05a`.
fn trap_id(rel: &str) -> String {
    let dir = rel.split('/').next().unwrap_or_default();
    format!(
        "T{}",
        dir.split('-')
            .next()
            .unwrap_or_default()
            .trim_start_matches('t')
    )
}

fn outcomes(db: &Db, folder: i64, root: &Path, rels: &[String]) -> R<Vec<Outcome>> {
    let rows: HashMap<String, (i64, String, Option<String>, i64)> = db.read(|c| {
        let mut s = c.prepare(
            "SELECT rel_path, id, status, error_code,
                    (SELECT count(*) FROM chunks WHERE chunks.doc_id = documents.id)
             FROM documents WHERE folder_id = ?1",
        )?;
        let rows = s.query_map([folder], |r| {
            Ok((r.get(0)?, (r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
        })?;
        rows.collect()
    })?;
    Ok(rels
        .iter()
        .map(|rel| {
            let kind = Path::new(rel)
                .extension()
                .and_then(|e| e.to_str())
                .map_or("-".to_owned(), str::to_ascii_lowercase);
            let (doc_id, outcome) = match rows.get(rel) {
                Some((id, status, _, _)) if status == "indexed" => {
                    (Some(*id), "indexed".to_owned())
                }
                Some((id, status, code, _)) if status == "error" => (
                    Some(*id),
                    format!("failed {}", code.as_deref().unwrap_or("-")),
                ),
                Some((id, status, _, _)) => (Some(*id), status.clone()),
                None if !root.join(rel).exists() => (None, "gone".to_owned()),
                None if !INDEXED_EXTENSIONS.contains(&kind.as_str()) => {
                    (None, "skipped unsupported_type".to_owned())
                }
                None => (None, "skipped not_admitted".to_owned()),
            };
            Outcome {
                trap: trap_id(rel),
                kind,
                doc_id,
                outcome,
                chunks: rows.get(rel).map_or(0, |r| r.3),
            }
        })
        .collect())
}

/// One line per trap, kind, and outcome, with the file count and doc_ids as ranges.
fn print_outcomes(all: &[Outcome]) {
    // Per trap, kind, and outcome: the doc_ids and their chunks.
    type Group = (Vec<Option<i64>>, i64);
    let mut groups: BTreeMap<(&str, &str, &str), Group> = BTreeMap::new();
    for o in all {
        let g = groups.entry((&o.trap, &o.kind, &o.outcome)).or_default();
        g.0.push(o.doc_id);
        g.1 += o.chunks;
    }
    for ((trap, kind, outcome), (ids, chunks)) in groups {
        let n = ids.len();
        let mut ids: Vec<i64> = ids.into_iter().flatten().collect();
        ids.sort();
        let mut ranges: Vec<String> = Vec::new();
        let mut i = 0;
        while i < ids.len() {
            let mut j = i;
            while j + 1 < ids.len() && ids[j + 1] == ids[j] + 1 {
                j += 1;
            }
            ranges.push(if i == j {
                ids[i].to_string()
            } else {
                format!("{}..{}", ids[i], ids[j])
            });
            i = j + 1;
        }
        let ids = if ranges.is_empty() {
            "-".to_owned()
        } else {
            ranges.join(",")
        };
        println!("{trap:<5} {kind:<5} {outcome:<26} {n:>4}  {chunks:>5} chunks  doc_id {ids}");
    }
}

fn fmt_id(id: Option<i64>) -> String {
    id.map_or("-".to_owned(), |i| i.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(root: &Path) -> Vec<(String, Vec<u8>)> {
        files(root)
            .unwrap()
            .into_iter()
            .map(|rel| {
                let b = std::fs::read(root.join(&rel)).unwrap();
                (rel, b)
            })
            .collect()
    }

    /// Runs only as the parse helper that `helper()` starts.
    #[test]
    fn helper_entry() {
        if std::env::var_os("STRESS_BENCH_HELPER").is_some() {
            serve_helper();
        }
    }

    #[test]
    fn the_trap_set_is_the_same_bytes_every_run() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        traps::write(a.path(), false).unwrap();
        traps::write(b.path(), false).unwrap();
        let (a, b) = (bytes(a.path()), bytes(b.path()));
        assert!(a.len() > 600);
        assert!(a == b, "two runs wrote different files");
    }

    /// The small set end to end, with the CI PDFium and no model: every file ends with an outcome,
    /// the moved and renamed files keep their documents at their new paths with nothing embedded
    /// again, and the DB passes its checks.
    #[test]
    fn traps_mode_runs_on_the_small_set() {
        let dir = tempfile::tempdir().unwrap();
        let models: Models = (Arc::new(FakeEmbedder), Arc::new(CharApprox));
        let second = run_traps(
            &dir.path().join("traps"),
            &dir.path().join("work"),
            false,
            &models,
        )
        .unwrap();
        assert_eq!(second.kept, 2);
        assert!(second.renamed_chunks > 0);
        assert_eq!(second.passages, second.renamed_chunks);
        let out = second.outcomes;
        assert!(out.iter().all(|o| o.outcome != "pending"));
        let traps: std::collections::BTreeSet<&str> = out.iter().map(|o| o.trap.as_str()).collect();
        assert_eq!(traps.len(), 16, "{traps:?}"); // T01–T16 and T18 with T05a and T05b, less the full-only T09 and T12
        let crash: Vec<&str> = out
            .iter()
            .filter(|o| o.trap == "T18")
            .map(|o| o.outcome.as_str())
            .collect();
        assert_eq!(crash, ["failed crashed"]);
        // OCR runs in the sandboxed helper; a cold Core ML cache it cannot write yields no text.
        #[cfg(target_os = "macos")]
        assert!(out.iter().filter(|o| o.trap == "T14").all(|o| o.chunks > 0));
        let moved: Vec<&str> = out
            .iter()
            .filter(|o| o.trap == "T15" || o.trap == "T16")
            .map(|o| o.outcome.as_str())
            .collect();
        assert_eq!(moved, ["indexed", "indexed"]);
    }
}
