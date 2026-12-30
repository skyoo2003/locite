// SPDX-License-Identifier: GPL-3.0-or-later
//! Turns one file into stored chunks: scope, stat, hash, parse, chunk, embed, write.
//! Synchronous on purpose, because callers run it in `spawn_blocking` or a worker thread.
//! This is the one ingest file that calls storage. `prepare`, `embed`, and `commit` are the
//! stages the queue runs on separate workers; `process_file` runs them in a row. Pages that
//! need OCR wait in the OCR queue and go through `prepare_page`, `embed_page`, `finish_page`.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;

use super::chunker::{self, Chunk, ChunkerConfig, TokenCounter};
use super::error::{ParseError, PipelineError};
use super::hash::{self, Decision, FileId, FileState};
use super::parser::{DocKind, DocMeta, PageInfo, ParsedDocument, ParserRegistry};
use super::scanner;
use crate::rag::embedder::Embedder;
use crate::security::error::SecurityError;
use crate::security::paths::ScopedPath;
use crate::storage::db::{Db, DocId};
use crate::storage::documents::{FailReason, MoveCandidate, OcrPage, SkipReason, StaleVectors};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Skip,
    /// A document whose file is gone took over this path, chunks and vectors as they were.
    Moved,
    Reindex,
    New,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Outcome {
    pub doc_id: DocId,
    pub change: Change,
    /// Chunks written by this call; 0 on Skip.
    pub chunks: usize,
}

/// A parsed and chunked file, waiting for its embeddings and commit.
pub struct Parsed {
    root: std::path::PathBuf,
    folder_id: i64,
    rel_path: String,
    path: ScopedPath,
    doc_id: DocId,
    state: FileState,
    change: Change,
    chunks: Vec<Chunk>,
    pages: Vec<PageInfo>,
}

impl Parsed {
    /// How many pages the commit puts in the OCR queue.
    pub fn ocr_pages(&self) -> u32 {
        let pages = self.pages.iter().filter(|p| p.needs_ocr).count();
        u32::try_from(pages).unwrap_or(u32::MAX)
    }
}

pub enum Prepared {
    Skip(Outcome),
    Ready(Parsed),
}

pub enum Commit {
    Done(Outcome),
    /// The file's stat changed after it was hashed; nothing was written.
    Changed,
    /// The file is gone; its document row was deleted.
    Gone(DocId),
    /// The folder root is gone (an unplugged drive); nothing was written or deleted.
    Unavailable,
}

/// Runs code that works on document text. A panic there is a crash on that text, so it must not
/// take down the queue's thread. Its message can quote the text, so it is dropped; the panic hook
/// has saved a report without it.
fn caught<T>(f: impl FnOnce() -> T) -> Result<T, ParseError> {
    catch_unwind(AssertUnwindSafe(f)).map_err(|_| ParseError::Crashed)
}

/// `caught` for a parsed file: a panic marks it crashed, so it waits for a change (ADR-084).
fn caught_on<T>(db: &Db, parsed: &Parsed, f: impl FnOnce() -> T) -> Result<T, PipelineError> {
    match caught(f) {
        Ok(v) => Ok(v),
        Err(e) => {
            tracing::warn!(doc_id = parsed.doc_id.0, "indexing stopped on a file");
            db.mark_failed(parsed.doc_id, fail_reason(&e), Some(parsed.state.stat))?;
            Err(e.into())
        }
    }
}

/// Stat, hash, parse, and chunk. Creates a pending row for a new file. Idempotent. A crash
/// or cancel after the pending row leaves its sha256 NULL, so the next run treats the file
/// as new.
pub fn prepare(
    db: &Db,
    registry: &ParserRegistry,
    folder_id: i64,
    root: &Path,
    rel_path: &str,
    cfg: &ChunkerConfig,
    counter: &dyn TokenCounter,
) -> Result<Prepared, PipelineError> {
    let path = ScopedPath::new(root, Path::new(rel_path))?;
    let md = std::fs::metadata(path.as_path()).map_err(PipelineError::Io)?;
    let stat = hash::stat_of(&md).map_err(PipelineError::Io)?;
    let row = db.document_state(folder_id, rel_path)?;
    // Hashing or parsing it would download it. An indexed file keeps its chunks.
    if scanner::is_cloud_only(&md) {
        return match row {
            Some((doc_id, Some(_))) => Ok(Prepared::Skip(Outcome {
                doc_id,
                change: Change::Skip,
                chunks: 0,
            })),
            _ => {
                let skip = [(rel_path.to_owned(), SkipReason::CloudOnly)];
                db.record_skipped(folder_id, &skip, false)?;
                Err(PipelineError::CloudOnly)
            }
        };
    }
    let ext = Path::new(rel_path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let file_id = hash::file_id(path.as_path(), &md);
    let skip = |doc_id, change| {
        Ok(Prepared::Skip(Outcome {
            doc_id,
            change,
            chunks: 0,
        }))
    };
    let (doc_id, state, change) = match row {
        // It crashed or hung a parser: try again only once the file changes.
        Some((doc_id, None)) if db.failed_stat(doc_id)? == Some(stat) => {
            return skip(doc_id, Change::Skip);
        }
        Some((doc_id, prev)) => {
            db.set_file_id(doc_id, file_id)?;
            match hash::decide(prev.as_ref(), stat, || hash::sha256_file(&path)) {
                Ok(Decision::Skip) => {
                    if prev.is_some_and(|p| p.stat != stat) {
                        db.update_stat(doc_id, stat)?;
                    }
                    return skip(doc_id, Change::Skip);
                }
                Ok(Decision::Reindex(s)) => (doc_id, s, Change::Reindex),
                Ok(Decision::New(s)) => (doc_id, s, Change::New),
                Err(e) => {
                    db.mark_error(doc_id, FailReason::ReadFailed)?;
                    return Err(PipelineError::Io(e));
                }
            }
        }
        None => {
            let sha256 = match hash::sha256_file(&path) {
                Ok(s) => s,
                Err(e) => {
                    let doc_id = db.insert_pending_document(folder_id, rel_path, &ext)?;
                    db.mark_error(doc_id, FailReason::ReadFailed)?;
                    return Err(PipelineError::Io(e));
                }
            };
            let state = FileState { stat, sha256 };
            match take_over(db, folder_id, rel_path, file_id, &sha256, &ext)? {
                Some(moved) if moved.sha256 == sha256 => {
                    db.update_stat(moved.doc_id, stat)?;
                    return skip(moved.doc_id, Change::Moved);
                }
                // Edited as well as moved: same document, new content.
                Some(moved) => (moved.doc_id, state, Change::Reindex),
                None => {
                    let doc_id = db.insert_pending_document(folder_id, rel_path, &ext)?;
                    db.set_file_id(doc_id, file_id)?;
                    (doc_id, state, Change::New)
                }
            }
        }
    };
    let read = caught(|| {
        let doc = registry.parse(&path)?;
        let chunks = chunker::chunk(doc_id, &doc, cfg, counter);
        Ok::<_, ParseError>((chunks, doc.pages))
    });
    let (chunks, pages) = match read.flatten() {
        Ok(r) => r,
        Err(e) => {
            let reason = fail_reason(&e);
            let stopped = matches!(e, ParseError::Crashed | ParseError::TimedOut);
            if stopped {
                tracing::warn!(
                    doc_id = doc_id.0,
                    kind = %ext,
                    reason = reason.as_str(),
                    "parser stopped on a file"
                );
            }
            db.mark_failed(doc_id, reason, stopped.then_some(stat))?;
            return Err(e.into());
        }
    };
    Ok(Prepared::Ready(Parsed {
        chunks,
        pages,
        root: root.to_path_buf(),
        folder_id,
        rel_path: rel_path.to_owned(),
        path,
        doc_id,
        state,
        change,
    }))
}

/// Moves the first indexed document with this identity or content (and extension) whose file
/// is gone from a root that is still there to `rel_path`. A copy leaves the original in place,
/// so it is never taken; a missing root may be an unplugged drive, so its documents stay put.
// shortcut: lists the directory again for each respelled file; share the listings if case renames of thousands of files in one directory are slow.
fn take_over(
    db: &Db,
    folder_id: i64,
    rel_path: &str,
    file_id: Option<FileId>,
    sha256: &[u8; 32],
    ext: &str,
) -> Result<Option<MoveCandidate>, PipelineError> {
    for c in db.move_candidates(file_id, sha256, ext)? {
        let root = Path::new(&c.root);
        let old = root.join(&c.rel_path);
        let gone = root.is_dir()
            && match std::fs::symlink_metadata(&old) {
                // The same file: a hard link if its name is listed, else this one respelled.
                Ok(md) => {
                    hash::file_id(&old, &md) == file_id
                        && !scanner::Listings::default().has(root, &c.rel_path)
                }
                Err(e) => e.kind() == std::io::ErrorKind::NotFound,
            };
        // False when another job took it first.
        if gone && db.relink_document(&c, folder_id, rel_path, file_id)? {
            return Ok(Some(c));
        }
    }
    Ok(None)
}

fn fail_reason(e: &ParseError) -> FailReason {
    match e {
        ParseError::Encrypted => FailReason::Encrypted,
        ParseError::OldFormat => FailReason::OldFormat,
        ParseError::TooLarge | ParseError::DecompressedTooLarge => FailReason::TooLarge,
        ParseError::Ocr(_) => FailReason::OcrFailed,
        ParseError::MagicMismatch
        | ParseError::Corrupt(_)
        | ParseError::Zip(_)
        | ParseError::Xml(_)
        | ParseError::Image
        | ParseError::Pdfium(_) => FailReason::Corrupted,
        ParseError::Io(_) => FailReason::ReadFailed,
        ParseError::Crashed => FailReason::Crashed,
        ParseError::TimedOut => FailReason::TimedOut,
        ParseError::UnsupportedType
        | ParseError::PdfiumUnavailable
        | ParseError::HelperUnavailable(_) => FailReason::ParseFailed,
    }
}

pub fn embed(
    db: &Db,
    parsed: &Parsed,
    embedder: &dyn Embedder,
) -> Result<Vec<Vec<f32>>, PipelineError> {
    caught_on(db, parsed, || {
        embed_chunks(&parsed.path, &parsed.chunks, embedder)
    })?
    .map_err(
        |e| match db.mark_error(parsed.doc_id, FailReason::EmbedFailed) {
            Ok(()) => PipelineError::Embed(e),
            Err(s) => s.into(),
        },
    )
}

fn embed_chunks(
    path: &ScopedPath,
    chunks: &[Chunk],
    embedder: &dyn Embedder,
) -> Result<Vec<Vec<f32>>, crate::rag::error::RagError> {
    // The title leads, so a chunk that never names its file or section still embeds near them.
    // shortcut: the chunker sizes chunks without the title, so a chunk near max_tokens with a long
    // title loses its tail to truncation (the next chunk's overlap repeats it); budget the title in
    // the chunker if titles grow.
    let path = path.as_path().to_string_lossy();
    let inputs: Vec<String> = chunks
        .iter()
        .map(|c| passage(&c.title(&path), &c.text))
        .collect();
    let texts: Vec<&str> = inputs.iter().map(String::as_str).collect();
    embedder.embed_passages(&texts)
}

/// Chunks per re-embed batch, so a large renamed document does not hold the embedder for long.
pub const STALE_BATCH: usize = 64;

fn passage(title: &str, text: &str) -> String {
    format!("{title}\n{text}")
}

/// Embeds a moved document's stale chunks under its current name, as a first index would.
pub fn embed_stale(
    batch: &StaleVectors,
    embedder: &dyn Embedder,
) -> Result<Vec<Vec<f32>>, PipelineError> {
    let inputs: Vec<String> = batch
        .chunks
        .iter()
        .map(|c| {
            let title = chunker::title(&batch.rel_path, c.section_path.as_deref());
            passage(&title, &c.text)
        })
        .collect();
    let texts: Vec<&str> = inputs.iter().map(String::as_str).collect();
    caught(|| embedder.embed_passages(&texts))?.map_err(PipelineError::Embed)
}

/// One OCR'd page, chunked, waiting for its embeddings and `finish_page`. Empty `chunks`
/// keep the page's text layer.
pub struct ParsedPage {
    page: OcrPage,
    path: ScopedPath,
    chunks: Vec<Chunk>,
    has_tables: bool,
}

impl ParsedPage {
    pub fn page(&self) -> &OcrPage {
        &self.page
    }
}

pub enum PreparedPage {
    Ready(ParsedPage),
    /// The document row is gone; so is its queued page.
    Gone,
    /// The folder root (an unplugged drive) or the file (moved or deleted) is missing, or the
    /// file is only in the cloud; the page stays queued.
    Unavailable,
}

/// OCRs one queued page and chunks its text. Reads nothing when the root or file is missing.
pub fn prepare_page(
    db: &Db,
    registry: &ParserRegistry,
    page: OcrPage,
    cfg: &ChunkerConfig,
    counter: &dyn TokenCounter,
) -> Result<PreparedPage, PipelineError> {
    let Some(file) = db.document_file(page.doc_id)? else {
        return Ok(PreparedPage::Gone);
    };
    let root = Path::new(&file.root);
    if !root.exists() {
        return Ok(PreparedPage::Unavailable);
    }
    let path = match ScopedPath::new(root, Path::new(&file.rel_path)) {
        Err(SecurityError::Unresolvable(e)) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(PreparedPage::Unavailable);
        }
        path => path?,
    };
    // Evicted since it was indexed: OCR would download it, so the page waits.
    if std::fs::metadata(path.as_path()).is_ok_and(|md| scanner::is_cloud_only(&md)) {
        return Ok(PreparedPage::Unavailable);
    }
    let ocr = match caught(|| registry.ocr_page(&path, page.page)).flatten() {
        Err(ParseError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(PreparedPage::Unavailable);
        }
        ocr => ocr?,
    };
    let doc = ParsedDocument {
        // The chunker reads only the units.
        kind: DocKind::Pdf,
        units: ocr.unit.into_iter().collect(),
        meta: DocMeta {
            title: None,
            created: None,
            modified: None,
        },
        pages: Vec::new(),
    };
    Ok(PreparedPage::Ready(ParsedPage {
        chunks: caught(|| chunker::chunk(page.doc_id, &doc, cfg, counter))?,
        page,
        path,
        has_tables: ocr.has_tables,
    }))
}

pub fn embed_page(
    parsed: &ParsedPage,
    embedder: &dyn Embedder,
) -> Result<Vec<Vec<f32>>, PipelineError> {
    if parsed.chunks.is_empty() {
        return Ok(Vec::new());
    }
    caught(|| embed_chunks(&parsed.path, &parsed.chunks, embedder))?.map_err(PipelineError::Embed)
}

/// Stores the page and takes it off the OCR queue; false when the document changed since.
pub fn finish_page(
    db: &Db,
    parsed: &ParsedPage,
    embeddings: &[Vec<f32>],
) -> Result<bool, PipelineError> {
    // Storing splits the text into keywords.
    let stored = caught(|| {
        db.finish_ocr_page(&parsed.page, &parsed.chunks, embeddings, parsed.has_tables)
    })??;
    if stored && !parsed.chunks.is_empty() {
        refresh_terms(db, parsed.page.doc_id);
    }
    Ok(stored)
}

/// Rewrites the document's related-documents profile and its reference edges. A failure leaves
/// the row missing, which the background backfill retries, so indexing goes on.
fn refresh_terms(db: &Db, doc: DocId) {
    let ran = caught(|| {
        if let Err(e) = db.refresh_doc_terms(doc) {
            tracing::warn!(doc_id = doc.0, error = %e, "document profile not refreshed");
        }
        if let Err(e) = db.refresh_refs(doc) {
            tracing::warn!(doc_id = doc.0, error = %e, "references not refreshed");
        }
    });
    if ran.is_err() {
        tracing::warn!(doc_id = doc.0, "document profile or references crashed");
    }
}

/// Takes a page whose OCR failed off the queue; the page keeps its text layer.
pub fn drop_page(db: &Db, page: &OcrPage) -> Result<(), PipelineError> {
    db.finish_ocr_page(page, &[], &[], false)?;
    Ok(())
}

/// Re-stats the file, then writes the chunks in one transaction only if the stat still
/// matches the one that was hashed. The parser read the file after hashing, so a changed
/// stat means the chunks may not match the stored hash.
pub fn commit(db: &Db, parsed: Parsed, embeddings: &[Vec<f32>]) -> Result<Commit, PipelineError> {
    match hash::stat(&parsed.path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !parsed.root.exists() => {
            return Ok(Commit::Unavailable);
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // A move may have taken the document to another path meanwhile; that one stays.
            if db
                .document_state(parsed.folder_id, &parsed.rel_path)?
                .is_some_and(|(doc, _)| doc == parsed.doc_id)
            {
                db.delete_document(parsed.doc_id)?;
            }
            return Ok(Commit::Gone(parsed.doc_id));
        }
        Err(e) => return Err(PipelineError::Io(e)),
        Ok(s) if s != parsed.state.stat => return Ok(Commit::Changed),
        Ok(_) => {}
    }
    // Storing splits the text into keywords.
    caught_on(db, &parsed, || {
        db.replace_chunks(
            parsed.doc_id,
            &parsed.state,
            &parsed.pages,
            &parsed.chunks,
            embeddings,
        )
    })??;
    refresh_terms(db, parsed.doc_id);
    Ok(Commit::Done(Outcome {
        doc_id: parsed.doc_id,
        change: parsed.change,
        chunks: parsed.chunks.len(),
    }))
}

/// How many times `process_file` restarts a file that changed while it was indexed.
const MAX_RESTARTS: usize = 3;

/// `prepare`, `embed`, and `commit` in a row. A file that changes during indexing is
/// restarted; a file that vanishes returns `Io(NotFound)` after its row is deleted.
#[allow(clippy::too_many_arguments)]
pub fn process_file(
    db: &Db,
    registry: &ParserRegistry,
    folder_id: i64,
    root: &Path,
    rel_path: &str,
    cfg: &ChunkerConfig,
    counter: &dyn TokenCounter,
    embedder: &dyn Embedder,
) -> Result<Outcome, PipelineError> {
    for _ in 0..MAX_RESTARTS {
        let parsed = match prepare(db, registry, folder_id, root, rel_path, cfg, counter)? {
            Prepared::Skip(o) => return Ok(o),
            Prepared::Ready(p) => p,
        };
        let embeddings = embed(db, &parsed, embedder)?;
        match commit(db, parsed, &embeddings)? {
            Commit::Done(o) => return Ok(o),
            Commit::Changed => continue,
            Commit::Gone(_) | Commit::Unavailable => {
                return Err(PipelineError::Io(std::io::ErrorKind::NotFound.into()))
            }
        }
    }
    Err(PipelineError::Unstable)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexReport {
    pub folder_id: i64,
    pub new: usize,
    pub reindexed: usize,
    /// New paths that took over the document of a file moved there.
    pub moved: usize,
    pub skipped: usize,
    /// Files whose `process_file` failed, plus entries that could not be read.
    pub failed: usize,
    /// Documents deleted because their file is gone, hidden, excluded, or no longer supported.
    pub removed: usize,
}

/// Registers `root`, canonicalized. Returns the folder id and the canonical root.
pub fn register_folder(db: &Db, root: &Path) -> Result<(i64, std::path::PathBuf), PipelineError> {
    let root = root.canonicalize().map_err(PipelineError::Io)?;
    let path = root
        .to_str()
        .ok_or_else(|| PipelineError::Io(std::io::ErrorKind::InvalidData.into()))?;
    let label = root.file_name().and_then(|n| n.to_str()).unwrap_or(path);
    Ok((db.upsert_folder(path, label)?, root))
}

/// Registers `root` and indexes it once, in this thread, from a `scanner::scan` plan.
/// Per-file errors are counted, not returned. A changed embedding model reindexes every
/// document. The app uses `queue::IndexQueue`; this is for tools and tests.
pub fn index_folder_once(
    db: &Db,
    registry: &ParserRegistry,
    root: &Path,
    cfg: &ChunkerConfig,
    counter: &dyn TokenCounter,
    embedder: &dyn Embedder,
) -> Result<IndexReport, PipelineError> {
    db.sync_embedding_model(embedder.model_id(), embedder.dim())?;
    db.sync_layout_version(super::layout::LAYOUT_VERSION)?;
    let (folder_id, root) = register_folder(db, root)?;
    let plan = scanner::scan(db, registry, folder_id, &root)?;
    let mut report = IndexReport {
        folder_id,
        new: 0,
        reindexed: 0,
        moved: 0,
        skipped: plan.unchanged,
        failed: plan.failed,
        removed: 0,
    };
    for rel in plan.new.iter().chain(&plan.reindex) {
        match process_file(db, registry, folder_id, &root, rel, cfg, counter, embedder) {
            Ok(o) => match o.change {
                Change::New => report.new += 1,
                Change::Reindex => report.reindexed += 1,
                Change::Moved => report.moved += 1,
                Change::Skip => report.skipped += 1,
            },
            Err(_) => report.failed += 1,
        }
    }
    for rel in &plan.delete {
        if let Some((doc, _)) = db.document_state(folder_id, rel)? {
            db.delete_document(doc)?;
            report.removed += 1;
        }
    }
    // Each queued OCR page once. A page whose OCR fails keeps its text layer; after any other
    // error it waits for the next run.
    for page in db.next_ocr_pages(usize::MAX, 0)? {
        let done = match prepare_page(db, registry, page, cfg, counter) {
            Ok(PreparedPage::Ready(p)) => {
                embed_page(&p, embedder).and_then(|e| finish_page(db, &p, &e).map(drop))
            }
            Ok(PreparedPage::Gone | PreparedPage::Unavailable) => Ok(()),
            Err(e) => Err(e),
        };
        if done.is_err_and(|e| e.is_page_failure()) {
            drop_page(db, &page)?;
        }
    }
    // Moved documents' old-name vectors; on an embed error they keep them until the next run.
    while let Some(batch) = db.stale_vectors(STALE_BATCH)? {
        let Ok(e) = embed_stale(&batch, embedder) else {
            break;
        };
        db.refresh_vectors(&batch, &e)?;
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ingest::chunker::CharApprox;
    use crate::ingest::scanner::tests::ignores_case;
    use crate::rag::embedder::{FakeEmbedder, RecordingEmbedder};
    use crate::storage::db::tests::temp_db;
    use std::fs::File;
    use std::time::{Duration, SystemTime};

    const BODY: &str = "First paragraph about alpha.\n\nSecond paragraph about beta.\n";

    fn folder(db: &Db) -> i64 {
        db.write(|c| {
            c.execute(
                "INSERT INTO folders(path, added_at, status) VALUES ('/f', 0, 'active')",
                [],
            )?;
            Ok(c.last_insert_rowid())
        })
        .unwrap()
    }

    fn count(db: &Db, sql: &str) -> i64 {
        db.read(|c| c.query_row(sql, [], |r| r.get(0))).unwrap()
    }

    fn set_mtime(path: &Path, secs: u64) {
        let t = SystemTime::UNIX_EPOCH + Duration::from_secs(secs);
        File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(t)
            .unwrap();
    }

    #[test]
    fn new_skip_and_reindex() {
        let (_db_dir, db) = temp_db();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        std::fs::write(&file, BODY).unwrap();
        set_mtime(&file, 1_000);
        let folder = folder(&db);
        let reg = ParserRegistry::new();
        let cfg = ChunkerConfig::default();
        let run = || {
            process_file(
                &db,
                &reg,
                folder,
                dir.path(),
                "a.txt",
                &cfg,
                &CharApprox,
                &FakeEmbedder,
            )
            .unwrap()
        };

        let first = run();
        assert_eq!(first.change, Change::New);
        assert!(first.chunks > 0);
        assert_eq!(count(&db, "SELECT count(*) FROM doc_versions"), 1);
        assert_eq!(
            count(&db, "SELECT count(*) FROM chunks"),
            first.chunks as i64
        );
        assert_eq!(
            count(&db, "SELECT count(*) FROM chunks WHERE length(sha256) = 32"),
            first.chunks as i64
        );
        assert_eq!(
            count(&db, "SELECT count(*) FROM vec_chunks"),
            first.chunks as i64
        );
        assert_eq!(
            count(
                &db,
                "SELECT count(*) FROM documents WHERE status = 'indexed'"
            ),
            1
        );
        // The related-documents profile and the reference edges are written with the chunks.
        assert_eq!(count(&db, "SELECT count(*) FROM doc_terms"), 1);
        assert_eq!(count(&db, "SELECT count(*) FROM doc_refs"), 1);

        // Only the mtime changes. The file is skipped, and the new stat is stored so the next
        // run skips hashing.
        set_mtime(&file, 2_000);
        assert_eq!(run().change, Change::Skip);
        assert_eq!(count(&db, "SELECT count(*) FROM doc_versions"), 1);
        let path = ScopedPath::new(dir.path(), Path::new("a.txt")).unwrap();
        let stored = db
            .document_state(folder, "a.txt")
            .unwrap()
            .unwrap()
            .1
            .unwrap();
        assert_eq!(stored.stat, hash::stat(&path).unwrap());
        assert_eq!(
            hash::decide(Some(&stored), stored.stat, || panic!("rehashed")).unwrap(),
            Decision::Skip
        );

        // One byte changes, same size, new mtime.
        std::fs::write(&file, BODY.replace("alpha", "alphA")).unwrap();
        set_mtime(&file, 3_000);
        let third = run();
        assert_eq!(
            (third.change, third.doc_id),
            (Change::Reindex, first.doc_id)
        );
        assert_eq!(count(&db, "SELECT count(*) FROM doc_versions"), 2);
        assert_eq!(
            count(&db, "SELECT count(*) FROM chunks"),
            third.chunks as i64
        );
        assert_eq!(
            count(&db, "SELECT count(*) FROM vec_chunks"),
            third.chunks as i64
        );
        let text: String = db
            .read(|c| {
                c.query_row("SELECT text FROM chunks ORDER BY chunk_index", [], |r| {
                    r.get(0)
                })
            })
            .unwrap();
        assert!(text.contains("alphA"));
    }

    #[test]
    fn parse_failure_marks_error_and_retries_as_new() {
        let (_db_dir, db) = temp_db();
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.docx"), "not a zip").unwrap();
        let folder = folder(&db);
        let reg = ParserRegistry::new();
        let cfg = ChunkerConfig::default();
        let run = || {
            process_file(
                &db,
                &reg,
                folder,
                dir.path(),
                "a.docx",
                &cfg,
                &CharApprox,
                &FakeEmbedder,
            )
        };
        assert!(matches!(run(), Err(PipelineError::Parse(_))));
        assert_eq!(
            count(&db, "SELECT count(*) FROM documents WHERE status = 'error' AND error_code = 'corrupted'"),
            1
        );
        // No hash was stored, so the next run still tries, on the same row.
        assert!(matches!(run(), Err(PipelineError::Parse(_))));
        assert_eq!(count(&db, "SELECT count(*) FROM documents"), 1);
    }

    #[test]
    fn the_next_scan_corrects_the_reason_of_an_unchanged_old_word_file() {
        let (_db_dir, db) = temp_db();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("old.docx");
        std::fs::write(
            &file,
            crate::ingest::parser::tests::ole_file("WordDocument"),
        )
        .unwrap();
        let reg = ParserRegistry::new();
        let cfg = ChunkerConfig::default();
        let run =
            || index_folder_once(&db, &reg, dir.path(), &cfg, &CharApprox, &FakeEmbedder).unwrap();
        let reasons = |folder| -> Vec<FailReason> {
            let failed = db.failed_documents(folder).unwrap();
            failed.into_iter().map(|d| d.reason).collect()
        };
        let folder = run().folder_id;
        assert_eq!(reasons(folder), [FailReason::OldFormat]);

        // As an older version left it, with the stat of the file as it still is.
        let path = ScopedPath::new(dir.path(), Path::new("old.docx")).unwrap();
        let stat = hash::stat(&path).unwrap();
        db.write(|c| {
            c.execute(
                "UPDATE documents SET error_code = 'encrypted', sha256 = x'00', size = ?1, mtime = ?2",
                [stat.size as i64, stat.mtime_ns],
            )
        })
        .unwrap();
        assert_eq!(reasons(folder), [FailReason::Encrypted]);
        run();
        assert_eq!(reasons(folder), [FailReason::OldFormat]);
    }

    #[test]
    fn a_file_that_crashes_its_parser_fails_alone_and_waits_for_a_change() {
        use crate::ingest::isolate::tests::{fast_limits, test_command, CRASH};
        use crate::ingest::isolate::{HelperPool, IsolatedParser, Kind};
        let (_db_dir, db) = temp_db();
        let dir = tempfile::tempdir().unwrap();
        let crash = [b"%PDF-1.7 ".as_slice(), CRASH].concat();
        std::fs::write(dir.path().join("a.pdf"), b"%PDF-1.7 alpha").unwrap();
        std::fs::write(dir.path().join("crash.pdf"), &crash).unwrap();
        std::fs::write(dir.path().join("b.pdf"), b"%PDF-1.7 beta").unwrap();
        let pool = HelperPool::new(test_command(), fast_limits());
        let reg = ParserRegistry::new().with_parser(
            Some(crate::ingest::pdf::PDF_MAGIC),
            IsolatedParser::new(Kind::Pdf, pool, None),
        );
        let cfg = ChunkerConfig::default();
        let run =
            || index_folder_once(&db, &reg, dir.path(), &cfg, &CharApprox, &FakeEmbedder).unwrap();
        let first = run();
        assert_eq!((first.new, first.failed), (2, 1));
        assert_eq!(
            count(
                &db,
                "SELECT count(*) FROM documents WHERE status = 'error' AND error_code = 'crashed'"
            ),
            1
        );
        assert_eq!(
            count(
                &db,
                "SELECT count(*) FROM documents WHERE status = 'indexed'"
            ),
            2
        );
        // Unchanged, so it is not sent to a parser again.
        assert_eq!(run().failed, 0);
        set_mtime(&dir.path().join("crash.pdf"), 1_000);
        assert_eq!(run().failed, 1);
        assert_eq!(count(&db, "SELECT count(*) FROM documents"), 3);
    }

    #[cfg(unix)]
    #[test]
    fn a_read_error_clears_once_the_same_content_is_read_again() {
        use std::os::unix::fs::PermissionsExt;
        let (_db_dir, db) = temp_db();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        std::fs::write(&file, BODY).unwrap();
        set_mtime(&file, 1_000);
        let mode = |m| std::fs::set_permissions(&file, PermissionsExt::from_mode(m)).unwrap();
        let (reg, cfg) = (ParserRegistry::new(), ChunkerConfig::default());
        let rescan =
            || index_folder_once(&db, &reg, dir.path(), &cfg, &CharApprox, &FakeEmbedder).unwrap();
        let folder = rescan().folder_id;
        // What the Retry button's job does.
        let retry = || {
            let (root, e) = (dir.path(), &FakeEmbedder);
            process_file(&db, &reg, folder, root, "a.txt", &cfg, &CharApprox, e).unwrap()
        };
        // Read again as it was at the failure, and with the mtime of the last good read.
        for (touched, back, by_retry) in [
            (2_000, 2_000, false),
            (3_000, 2_000, false),
            (3_000, 2_000, true),
        ] {
            set_mtime(&file, touched);
            mode(0o000);
            assert_eq!(rescan().failed, 1);
            let listed = db.failed_documents(folder).unwrap();
            assert_eq!(listed[0].reason, FailReason::ReadFailed);
            mode(0o644);
            set_mtime(&file, back);
            if by_retry {
                assert_eq!(retry().change, Change::Skip);
            } else {
                assert_eq!(rescan().failed, 0);
            }
            assert!(
                db.failed_documents(folder).unwrap().is_empty(),
                "touched at {touched}, back at {back}, by_retry {by_retry}"
            );
        }
        assert_eq!(count(&db, "SELECT count(*) FROM doc_versions"), 1);
    }

    struct FailEmbedder;

    impl Embedder for FailEmbedder {
        fn dim(&self) -> usize {
            384
        }
        fn model_id(&self) -> &str {
            "fail"
        }
        fn embed_passages(&self, _: &[&str]) -> Result<Vec<Vec<f32>>, crate::rag::error::RagError> {
            Err(crate::rag::error::RagError::Tokenizer)
        }
        fn embed_query(&self, _: &str) -> Result<Vec<f32>, crate::rag::error::RagError> {
            Err(crate::rag::error::RagError::Tokenizer)
        }
    }

    #[test]
    fn passages_embed_with_file_name_and_section() {
        let (_db_dir, db) = temp_db();
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("lease.md"),
            "# Termination\n\nEither party may end it.\n",
        )
        .unwrap();
        let e = RecordingEmbedder::default();
        process_file(
            &db,
            &ParserRegistry::new(),
            folder(&db),
            dir.path(),
            "lease.md",
            &ChunkerConfig::default(),
            &CharApprox,
            &e,
        )
        .unwrap();
        let inputs = e.0.lock().unwrap();
        assert!(!inputs.is_empty());
        for i in inputs.iter() {
            assert!(i.starts_with("lease Termination\n"), "{i}");
        }
    }

    #[test]
    fn embed_failure_marks_error_and_writes_nothing() {
        let (_db_dir, db) = temp_db();
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), BODY).unwrap();
        let r = process_file(
            &db,
            &ParserRegistry::new(),
            folder(&db),
            dir.path(),
            "a.txt",
            &ChunkerConfig::default(),
            &CharApprox,
            &FailEmbedder,
        );
        assert!(matches!(r, Err(PipelineError::Embed(_))));
        assert_eq!(
            count(&db, "SELECT count(*) FROM documents WHERE status = 'error' AND error_code = 'embed_failed'"),
            1
        );
        assert_eq!(count(&db, "SELECT count(*) FROM chunks"), 0);
        assert_eq!(count(&db, "SELECT count(*) FROM vec_chunks"), 0);
    }

    /// Indexes a real folder, such as an iCloud Drive folder with evicted files, through the
    /// real cloud-only probe. Check the files' `dataless` flag (`ls -lO`) before and after:
    /// `LOCITE_CLOUD_DIR=<dir> cargo test real_cloud_folder -- --ignored --nocapture`.
    #[test]
    #[ignore = "needs LOCITE_CLOUD_DIR, a folder with cloud-only files"]
    fn real_cloud_folder_indexes_without_downloading() {
        let dir = std::env::var("LOCITE_CLOUD_DIR").expect("LOCITE_CLOUD_DIR");
        let (_db_dir, db) = temp_db();
        let report = index_folder_once(
            &db,
            &ParserRegistry::new(),
            Path::new(&dir),
            &ChunkerConfig::default(),
            &CharApprox,
            &FakeEmbedder,
        )
        .unwrap();
        let skips = db.folder_skips(report.folder_id).unwrap();
        println!("{report:?}\n{skips:?}");
        assert_eq!(report.failed, 0);
        assert!(skips.iter().any(|s| s.reason == SkipReason::CloudOnly));
    }

    #[test]
    fn index_folder_once_indexes_supported_visible_files() {
        let (_db_dir, db) = temp_db();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret.txt"), "secret words").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Notes");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::create_dir_all(root.join(".hidden")).unwrap();
        std::fs::write(root.join("a.txt"), BODY).unwrap();
        std::fs::write(root.join("sub/b.md"), "# Title\n\nGamma text.\n").unwrap();
        std::fs::write(root.join(".hidden/c.txt"), BODY).unwrap();
        std::fs::write(root.join(".DS_Store"), [0u8, 1, 2]).unwrap();
        std::fs::write(root.join("x.bin"), [0u8, 1, 2]).unwrap();
        std::fs::write(root.join("bad.docx"), "not a zip").unwrap();
        std::os::unix::fs::symlink(outside.path(), root.join("link")).unwrap();
        std::os::unix::fs::symlink(outside.path().join("secret.txt"), root.join("l.txt")).unwrap();
        let reg = ParserRegistry::new();
        let cfg = ChunkerConfig::default();
        let run = || index_folder_once(&db, &reg, &root, &cfg, &CharApprox, &FakeEmbedder).unwrap();

        let first = run();
        assert_eq!(
            (first.new, first.reindexed, first.skipped, first.failed),
            (2, 0, 0, 1)
        );
        let second = run();
        assert_eq!(second.folder_id, first.folder_id);
        assert_eq!(
            (second.new, second.reindexed, second.skipped, second.failed),
            (0, 0, 2, 1)
        );
        assert_eq!(count(&db, "SELECT count(*) FROM folders"), 1);
        assert_eq!(
            count(&db, "SELECT count(*) FROM folders WHERE label = 'Notes'"),
            1
        );
        let rels: Vec<String> = db
            .read(|c| {
                c.prepare("SELECT rel_path FROM documents ORDER BY rel_path")?
                    .query_map([], |r| r.get(0))?
                    .collect()
            })
            .unwrap();
        assert_eq!(rels, ["a.txt", "bad.docx", "sub/b.md"]);
        assert_eq!(
            count(&db, "SELECT count(*) FROM chunks"),
            count(&db, "SELECT count(*) FROM vec_chunks")
        );
    }

    fn rel_paths(db: &Db) -> Vec<String> {
        db.read(|c| {
            c.prepare("SELECT rel_path FROM documents ORDER BY rel_path")?
                .query_map([], |r| r.get(0))?
                .collect()
        })
        .unwrap()
    }

    #[test]
    fn index_folder_once_removes_vanished_files_after_a_complete_walk() {
        let (_db_dir, db) = temp_db();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Notes");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("a.txt"), BODY).unwrap();
        std::fs::write(root.join("b.txt"), BODY).unwrap();
        std::fs::write(root.join("sub/c.txt"), BODY).unwrap();
        let reg = ParserRegistry::new();
        let cfg = ChunkerConfig::default();
        let run = || index_folder_once(&db, &reg, &root, &cfg, &CharApprox, &FakeEmbedder).unwrap();
        assert_eq!(run().new, 3);

        std::fs::remove_file(root.join("a.txt")).unwrap();
        std::fs::rename(root.join("b.txt"), root.join(".b.txt")).unwrap();
        let report = run();
        assert_eq!((report.skipped, report.removed), (1, 2));
        assert_eq!(rel_paths(&db), ["sub/c.txt"]);
        assert_eq!(
            count(&db, "SELECT count(*) FROM chunks"),
            count(&db, "SELECT count(*) FROM vec_chunks")
        );

        // An unreadable subfolder is a walk error, so its documents stay.
        let sub = root.join("sub");
        let mode = |m| {
            std::fs::set_permissions(&sub, std::os::unix::fs::PermissionsExt::from_mode(m)).unwrap()
        };
        mode(0o000);
        let report = run();
        mode(0o755);
        assert_eq!((report.failed, report.removed), (1, 0));
        assert_eq!(rel_paths(&db), ["sub/c.txt"]);
    }

    #[test]
    fn a_changed_embedding_model_reindexes_every_document() {
        let (_db_dir, db) = temp_db();
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), BODY).unwrap();
        let reg = ParserRegistry::new();
        let cfg = ChunkerConfig::default();
        let run =
            || index_folder_once(&db, &reg, dir.path(), &cfg, &CharApprox, &FakeEmbedder).unwrap();
        assert_eq!(run().new, 1);
        assert_eq!(run().skipped, 1);

        let chunks = count(&db, "SELECT count(*) FROM chunks");
        assert!(db.sync_embedding_model("other-model", 384).unwrap());
        assert!(!db.sync_embedding_model("other-model", 384).unwrap());
        // Old vectors go at once, so a new query vector never meets them; keywords stay.
        assert_eq!(count(&db, "SELECT count(*) FROM vec_chunks"), 0);
        assert_eq!(count(&db, "SELECT count(*) FROM chunks_fts"), chunks);

        // The same model at another width rebuilds the table at that width.
        assert!(db.sync_embedding_model("other-model", 1024).unwrap());
        let insert = |dim: usize| {
            db.write(|c| {
                c.execute(
                    "INSERT OR REPLACE INTO vec_chunks(chunk_id, embedding) VALUES (1, ?1)",
                    [crate::storage::vector_store::to_blob(&vec![0.5; dim])],
                )
            })
        };
        assert!(insert(1024).is_ok());
        assert!(insert(384).is_err());
        let report = run();
        assert_eq!((report.new, report.skipped), (1, 0));
        assert_eq!(
            db.setting("embedding_model_id").unwrap().as_deref(),
            Some("fake")
        );
        assert_eq!(count(&db, "SELECT count(*) FROM doc_versions"), 2);
        assert_eq!(run().skipped, 1);
    }

    #[test]
    fn path_outside_root_is_rejected() {
        let (_db_dir, db) = temp_db();
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("root")).unwrap();
        std::fs::write(dir.path().join("x.txt"), "x").unwrap();
        let r = process_file(
            &db,
            &ParserRegistry::new(),
            folder(&db),
            &dir.path().join("root"),
            "../x.txt",
            &ChunkerConfig::default(),
            &CharApprox,
            &FakeEmbedder,
        );
        assert!(matches!(r, Err(PipelineError::Scope(_))));
    }

    /// A registered temp folder holding `kiwi.txt`, indexed once.
    fn indexed(db: &Db) -> (tempfile::TempDir, i64, std::path::PathBuf, DocId) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("kiwi.txt"), BODY).unwrap();
        let (folder, root) = register_folder(db, dir.path()).unwrap();
        let doc = index(db, folder, &root, "kiwi.txt", &FakeEmbedder).doc_id;
        (dir, folder, root, doc)
    }

    fn index(db: &Db, folder: i64, root: &Path, rel: &str, e: &dyn Embedder) -> Outcome {
        let cfg = ChunkerConfig::default();
        let reg = ParserRegistry::new();
        process_file(db, &reg, folder, root, rel, &cfg, &CharApprox, e).unwrap()
    }

    fn title_hits(db: &Db, word: &str) -> i64 {
        let q = format!("title:{}", crate::storage::analyzer::index_text(word));
        db.read(|c| {
            c.query_row(
                "SELECT count(*) FROM chunks_terms WHERE chunks_terms MATCH ?1",
                [q],
                |r| r.get(0),
            )
        })
        .unwrap()
    }

    #[test]
    fn a_renamed_file_keeps_its_document_and_gets_its_new_title() {
        let (_db_dir, db) = temp_db();
        let (_dir, folder, root, doc) = indexed(&db);
        let chunks = count(&db, "SELECT count(*) FROM chunks");
        std::fs::rename(root.join("kiwi.txt"), root.join("zebra.txt")).unwrap();

        let e = RecordingEmbedder::default();
        let o = index(&db, folder, &root, "zebra.txt", &e);
        assert_eq!((o.doc_id, o.change, e.passages()), (doc, Change::Moved, 0));
        assert_eq!(count(&db, "SELECT count(*) FROM documents"), 1);
        assert_eq!(count(&db, "SELECT count(*) FROM chunks"), chunks);
        assert_eq!(count(&db, "SELECT count(*) FROM vec_chunks"), chunks);
        assert_eq!(
            (title_hits(&db, "kiwi"), title_hits(&db, "zebra")),
            (0, chunks)
        );
        // The old path's delete finds nothing to drop.
        assert!(db.document_state(folder, "kiwi.txt").unwrap().is_none());
    }

    #[test]
    fn a_renamed_files_vectors_are_embedded_again_under_its_latest_name() {
        let (_db_dir, db) = temp_db();
        let (_dir, folder, root, doc) = indexed(&db);
        let chunks = usize::try_from(count(&db, "SELECT count(*) FROM chunks")).unwrap();
        std::fs::rename(root.join("kiwi.txt"), root.join("zebra.txt")).unwrap();
        index(&db, folder, &root, "zebra.txt", &FakeEmbedder);
        let read = db.stale_vectors(usize::MAX).unwrap().unwrap();
        assert_eq!((read.doc_id, read.chunks.len()), (doc, chunks));

        // Renamed again while that batch was embedding: its write is refused.
        std::fs::rename(root.join("zebra.txt"), root.join("fig.txt")).unwrap();
        index(&db, folder, &root, "fig.txt", &FakeEmbedder);
        let e = RecordingEmbedder::default();
        let old = embed_stale(&read, &e).unwrap();
        assert!(!db.refresh_vectors(&read, &old).unwrap());

        let read = db.stale_vectors(usize::MAX).unwrap().unwrap();
        let fresh = embed_stale(&read, &e).unwrap();
        assert!(db.refresh_vectors(&read, &fresh).unwrap());
        assert!(db.stale_vectors(usize::MAX).unwrap().is_none());
        let stored: Vec<Vec<u8>> = db
            .read(|c| {
                c.prepare("SELECT v.embedding FROM chunks c JOIN vec_chunks v ON v.chunk_id = c.id ORDER BY c.id")?
                    .query_map([], |r| r.get(0))?
                    .collect()
            })
            .unwrap();
        let want: Vec<Vec<u8>> = fresh
            .iter()
            .map(|v| crate::storage::vector_store::to_blob(v))
            .collect();
        assert_eq!(stored, want);
        assert!(e.0.lock().unwrap()[chunks..]
            .iter()
            .all(|p| p.starts_with("fig\n")));
    }

    #[test]
    fn a_move_that_keeps_the_name_leaves_the_vectors_fresh() {
        let (_db_dir, db) = temp_db();
        let (_dir, folder, root, _) = indexed(&db);
        std::fs::create_dir(root.join("sub")).unwrap();
        std::fs::rename(root.join("kiwi.txt"), root.join("sub/kiwi.txt")).unwrap();
        index(&db, folder, &root, "sub/kiwi.txt", &FakeEmbedder);
        assert!(db.stale_vectors(usize::MAX).unwrap().is_none());
    }

    #[test]
    fn a_file_moved_to_another_folder_keeps_its_document() {
        let (_db_dir, db) = temp_db();
        let (_dir, _, root, doc) = indexed(&db);
        let other = tempfile::tempdir().unwrap();
        let (to, to_root) = register_folder(&db, other.path()).unwrap();
        std::fs::create_dir(to_root.join("sub")).unwrap();
        std::fs::rename(root.join("kiwi.txt"), to_root.join("sub/kiwi.txt")).unwrap();

        let e = RecordingEmbedder::default();
        let o = index(&db, to, &to_root, "sub/kiwi.txt", &e);
        assert_eq!((o.doc_id, o.change, e.passages()), (doc, Change::Moved, 0));
        let file = db.document_file(doc).unwrap().unwrap();
        assert_eq!(
            (file.folder_id, file.rel_path.as_str()),
            (to, "sub/kiwi.txt")
        );
    }

    #[test]
    fn a_document_without_a_stored_identity_moves_by_its_hash() {
        let (_db_dir, db) = temp_db();
        let (_dir, folder, root, doc) = indexed(&db);
        db.write(|c| {
            c.execute(
                "UPDATE documents SET file_volume = NULL, file_index = NULL",
                [],
            )
        })
        .unwrap();
        // A copy and a delete, as a move across volumes does: the identity changes.
        std::fs::copy(root.join("kiwi.txt"), root.join("zebra.txt")).unwrap();
        std::fs::remove_file(root.join("kiwi.txt")).unwrap();

        let e = RecordingEmbedder::default();
        let o = index(&db, folder, &root, "zebra.txt", &e);
        assert_eq!((o.doc_id, o.change, e.passages()), (doc, Change::Moved, 0));
    }

    #[test]
    fn a_copy_an_extension_change_or_a_missing_root_makes_a_new_document() {
        let (_db_dir, db) = temp_db();
        let (dir, folder, root, doc) = indexed(&db);
        std::fs::copy(root.join("kiwi.txt"), root.join("copy.txt")).unwrap();
        let o = index(&db, folder, &root, "copy.txt", &FakeEmbedder);
        assert_eq!(o.change, Change::New);
        assert_ne!(o.doc_id, doc);

        // Another parser may chunk it differently.
        std::fs::rename(root.join("copy.txt"), root.join("copy.md")).unwrap();
        assert_eq!(
            index(&db, folder, &root, "copy.md", &FakeEmbedder).change,
            Change::New
        );

        // An unplugged drive looks like a moved-away file; its documents stay where they are.
        let other = tempfile::tempdir().unwrap();
        let (to, to_root) = register_folder(&db, other.path()).unwrap();
        std::fs::copy(root.join("kiwi.txt"), to_root.join("kiwi.txt")).unwrap();
        drop(dir);
        let o = index(&db, to, &to_root, "kiwi.txt", &FakeEmbedder);
        assert_eq!(o.change, Change::New);
        assert_eq!(db.document_file(doc).unwrap().unwrap().folder_id, folder);
    }

    /// Renames that some volumes, such as the macOS default, resolve to the same file: letter
    /// case, a directory's letter case, and Unicode form.
    const RESPELLED: [(&str, &str, &str, &str); 3] = [
        ("kiwi.txt", "KIWI.txt", "kiwi.txt", "KIWI.txt"),
        ("Docs", "docs", "Docs/kiwi.txt", "docs/kiwi.txt"),
        (
            "caf\u{e9}.txt",
            "cafe\u{301}.txt",
            "caf\u{e9}.txt",
            "cafe\u{301}.txt",
        ),
    ];

    #[test]
    fn a_name_respelled_keeps_its_document() {
        for (from, to, old, new) in RESPELLED {
            let (_db_dir, db) = temp_db();
            let dir = tempfile::tempdir().unwrap();
            if !ignores_case(dir.path()) {
                return;
            }
            std::fs::create_dir(dir.path().join("Docs")).unwrap();
            std::fs::write(dir.path().join(old), BODY).unwrap();
            let (folder, root) = register_folder(&db, dir.path()).unwrap();
            let doc = index(&db, folder, &root, old, &FakeEmbedder).doc_id;

            std::fs::rename(root.join(from), root.join(to)).unwrap();
            let o = index(&db, folder, &root, new, &FakeEmbedder);
            assert_eq!((o.doc_id, o.change), (doc, Change::Moved), "{new}");
            assert_eq!(rel_paths(&db), [new]);
        }
    }

    #[test]
    fn a_rescan_after_a_respelled_name_keeps_the_document_and_its_history() {
        let reg = ParserRegistry::new();
        let cfg = ChunkerConfig::default();
        for (from, to, old, new) in RESPELLED {
            let (_db_dir, db) = temp_db();
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            if !ignores_case(root) {
                return;
            }
            let run =
                || index_folder_once(&db, &reg, root, &cfg, &CharApprox, &FakeEmbedder).unwrap();
            std::fs::create_dir(root.join("Docs")).unwrap();
            std::fs::write(root.join(old), BODY).unwrap();
            assert_eq!(run().new, 1);

            std::fs::rename(root.join(from), root.join(to)).unwrap();
            let report = run();
            assert_eq!((report.moved, report.new, report.removed), (1, 0, 0));
            assert_eq!(rel_paths(&db), [new]);
            // Its first index and the move.
            assert_eq!(count(&db, "SELECT count(*) FROM doc_versions"), 2);
        }
    }

    #[test]
    fn a_duplicate_left_by_an_earlier_case_rename_goes_at_the_next_scan() {
        let (_db_dir, db) = temp_db();
        let (_dir, folder, root, _) = indexed(&db);
        if !ignores_case(&root) {
            return;
        }
        std::fs::rename(root.join("kiwi.txt"), root.join("KIWI.txt")).unwrap();
        db.insert_pending_document(folder, "KIWI.txt", "txt")
            .unwrap();
        index(&db, folder, &root, "KIWI.txt", &FakeEmbedder);
        assert_eq!(rel_paths(&db), ["KIWI.txt", "kiwi.txt"]);

        let cfg = ChunkerConfig::default();
        let reg = ParserRegistry::new();
        index_folder_once(&db, &reg, &root, &cfg, &CharApprox, &FakeEmbedder).unwrap();
        assert_eq!(rel_paths(&db), ["KIWI.txt"]);
    }

    /// Needs a case-sensitive volume: Linux, or TMPDIR on such a disk image.
    #[test]
    fn names_that_differ_only_in_case_are_two_documents_where_they_are_two_files() {
        let (_db_dir, db) = temp_db();
        let (_dir, folder, root, doc) = indexed(&db);
        if ignores_case(&root) {
            println!("skipped: this volume ignores letter case");
            return;
        }
        std::fs::hard_link(root.join("kiwi.txt"), root.join("KIWI.txt")).unwrap();
        std::fs::copy(root.join("kiwi.txt"), root.join("Kiwi.txt")).unwrap();
        for rel in ["KIWI.txt", "Kiwi.txt"] {
            let o = index(&db, folder, &root, rel, &FakeEmbedder);
            assert_eq!(o.change, Change::New, "{rel}");
        }
        assert_eq!(rel_paths(&db), ["KIWI.txt", "Kiwi.txt", "kiwi.txt"]);
        assert_eq!(db.document_file(doc).unwrap().unwrap().rel_path, "kiwi.txt");
    }

    #[test]
    fn a_file_edited_and_moved_keeps_its_document_and_reindexes() {
        let (_db_dir, db) = temp_db();
        let (_dir, folder, root, doc) = indexed(&db);
        std::fs::rename(root.join("kiwi.txt"), root.join("zebra.txt")).unwrap();
        std::fs::write(root.join("zebra.txt"), "Something else entirely.\n").unwrap();

        let e = RecordingEmbedder::default();
        let o = index(&db, folder, &root, "zebra.txt", &e);
        assert_eq!((o.doc_id, o.change), (doc, Change::Reindex));
        assert!(e.passages() > 0);
    }

    #[test]
    fn a_commit_for_a_path_moved_away_keeps_the_moved_document() {
        let (_db_dir, db) = temp_db();
        let (_dir, folder, root, doc) = indexed(&db);
        std::fs::write(root.join("kiwi.txt"), "An edit.\n").unwrap();
        let cfg = ChunkerConfig::default();
        let reg = ParserRegistry::new();
        let Prepared::Ready(stale) =
            prepare(&db, &reg, folder, &root, "kiwi.txt", &cfg, &CharApprox).unwrap()
        else {
            panic!("not parsed");
        };
        std::fs::rename(root.join("kiwi.txt"), root.join("zebra.txt")).unwrap();
        assert_eq!(
            index(&db, folder, &root, "zebra.txt", &FakeEmbedder).doc_id,
            doc
        );

        let e = FakeEmbedder.embed_passages(&["x"]).unwrap();
        let commit = commit(&db, stale, &e).unwrap();
        assert!(matches!(commit, Commit::Gone(d) if d == doc));
        assert!(db.document_file(doc).unwrap().is_some());
    }

    #[test]
    fn decomposed_hangul_in_a_file_and_its_name_is_found_as_typed() {
        use unicode_normalization::UnicodeNormalization;
        let (_db_dir, db) = temp_db();
        let dir = tempfile::tempdir().unwrap();
        let name: String = "계약서.txt".nfd().collect();
        let body: String = "임대인은 보증금을 반환한다.".nfd().collect();
        std::fs::write(dir.path().join(&name), body).unwrap();
        let (folder, root) = register_folder(&db, dir.path()).unwrap();
        let doc = index(&db, folder, &root, &name, &FakeEmbedder).doc_id;
        let found = |q: &str| {
            let hits = db.keyword(q, 5, &Default::default()).unwrap();
            hits.len()
        };
        assert_eq!((found("보증금"), found("계약서")), (1, 1));
        // The path keeps the file system's spelling, so the file still opens.
        assert_eq!(db.document_file(doc).unwrap().unwrap().rel_path, name);
    }

    #[test]
    fn v17_repairs_names_in_the_queue_and_rereads_only_decomposed_text() {
        use unicode_normalization::UnicodeNormalization;
        let nfd = |s: &str| s.nfd().collect::<String>();
        let (_db_dir, db) = temp_db();
        let dir = tempfile::tempdir().unwrap();
        let (named, inside) = (nfd("계약서.txt"), format!("{}/plain.txt", nfd("폴더")));
        std::fs::create_dir(dir.path().join(nfd("폴더"))).unwrap();
        for rel in [named.as_str(), inside.as_str(), "body.txt"] {
            std::fs::write(dir.path().join(rel), format!("{BODY}{rel}")).unwrap();
        }
        let (folder, root) = register_folder(&db, dir.path()).unwrap();
        let [by_name, _, by_text] = [named.as_str(), inside.as_str(), "body.txt"]
            .map(|rel| index(&db, folder, &root, rel, &FakeEmbedder).doc_id);
        // What v16 held: jamo in one document's text, and no title terms for an NFD name.
        db.write(|c| {
            c.execute(
                "UPDATE chunks SET text = ?2 WHERE doc_id = ?1",
                rusqlite::params![by_text.0, nfd("보증금")],
            )?;
            c.execute("DELETE FROM chunks_terms", [])?;
            c.execute_batch(include_str!("../storage/migrations/0017_nfc_text.sql"))
        })
        .unwrap();

        let reread: Vec<i64> = db
            .read(|c| {
                c.prepare("SELECT id FROM documents WHERE sha256 IS NULL")?
                    .query_map([], |r| r.get(0))?
                    .collect()
            })
            .unwrap();
        assert_eq!(reread, [by_text.0]);

        let batch = db.stale_vectors(usize::MAX).unwrap().unwrap();
        assert_eq!(batch.doc_id, by_name);
        let vectors = embed_stale(&batch, &FakeEmbedder).unwrap();
        assert!(db.refresh_vectors(&batch, &vectors).unwrap());
        assert_eq!(title_hits(&db, "계약서"), batch.chunks.len() as i64);
        // A folder's name is not in the title, so its document was left alone.
        assert!(db.stale_vectors(usize::MAX).unwrap().is_none());
    }

    #[test]
    fn a_file_read_again_after_v21_is_not_listed_as_changed() {
        let (_d, db) = temp_db();
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.md"), "- one\n  - two").unwrap();
        let (folder, root) = register_folder(&db, dir.path()).unwrap();
        index(&db, folder, &root, "a.md", &FakeEmbedder);
        db.write(|c| {
            c.execute_batch("UPDATE doc_versions SET seen_at = seen_at - 3600")?;
            c.execute_batch(include_str!(
                "../storage/migrations/0021_text_extraction.sql"
            ))
        })
        .unwrap();

        let since = crate::storage::documents::now() - 60;
        let again = index(&db, folder, &root, "a.md", &FakeEmbedder);
        assert!(again.change != Change::Skip);
        assert_eq!(db.changes_since(since, None).unwrap(), []);
    }
}
