// SPDX-License-Identifier: GPL-3.0-or-later
//! Turns watched folders into index jobs. One actor thread owns the file watcher and the folder map;
//! its event handler and the IPC side only send it messages. ADR-015.
//!
//! Every event path is handled by what is on disk now, not by the event kind: a file is
//! reindexed (the pipeline skips unchanged hashes), a directory is rescanned, a missing
//! path deletes its documents, a path on disk under another spelling (letter case, Unicode
//! form) rescans the folder. A missing root, such as an unplugged drive, only marks the
//! folder unavailable and keeps its documents.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use serde::Serialize;

use super::error::WatchError;
use super::pipeline;
use super::queue::{IndexJob, IndexQueue, Reason};
use super::scanner::{self, Listing};
use crate::storage::db::Db;
use crate::storage::documents::{FolderInfo, FolderStatus};

/// Events are handled together once none has come for this long, so both paths of a rename are
/// in one batch.
pub const DEBOUNCE: Duration = Duration::from_millis(1500);
/// A batch waits no longer than this, so a folder that never goes quiet is still indexed.
const MAX_WAIT: Duration = Duration::from_secs(6);
/// Mount points. A recursive watch on a volume's folder gets nothing when the volume
/// unmounts; a watch on this directory does.
const VOLUMES: &str = "/Volumes";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum FolderWarning {
    /// `/`, a top-level directory, the home folder, or one of its ancestors. Added anyway.
    BroadPath,
}

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct AddedFolder {
    pub folder: FolderInfo,
    pub warning: Option<FolderWarning>,
    /// Files its first scan will index, up to [`ESTIMATE_CAP`]. None if the walk failed.
    pub files: Option<u32>,
}

/// Counting stops here, so a huge folder is still added quickly; the UI shows "100,000+".
pub const ESTIMATE_CAP: u32 = 100_000;

enum Msg {
    Event(notify::Result<Event>),
    Add {
        id: i64,
        root: Arc<Path>,
    },
    /// Acknowledged once the actor has forgotten the folder, so it submits no more jobs.
    Remove(i64, Sender<()>),
    Stop,
}

pub struct FolderWatcher {
    tx: Sender<Msg>,
    thread: Option<JoinHandle<()>>,
}

impl FolderWatcher {
    /// Watches `/Volumes` (when present) and every enabled folder, bringing each
    /// folder's status in line with the disk and rescanning the ones that are present.
    pub fn start(db: Arc<Db>, queue: Arc<IndexQueue>) -> Result<Self, WatchError> {
        let (tx, rx) = channel();
        let events = tx.clone();
        let mut watcher = notify::recommended_watcher(move |r| {
            let _ = events.send(Msg::Event(r));
        })
        .map_err(WatchError::Notify)?;
        if Path::new(VOLUMES).is_dir() {
            watcher
                .watch(Path::new(VOLUMES), RecursiveMode::NonRecursive)
                .map_err(WatchError::Notify)?;
        }
        let folders = db
            .folders()?
            .into_iter()
            .filter(|f| f.enabled)
            .map(|f| {
                let root = Folder {
                    root: PathBuf::from(f.path).into(),
                    status: f.status,
                };
                (f.id, root)
            })
            .collect();
        let actor = Actor {
            db,
            queue,
            watcher,
            folders,
        };
        let thread = std::thread::Builder::new()
            .name("folder-watcher".into())
            .spawn(move || actor.run(rx))
            .map_err(|e| WatchError::Pipeline(super::error::PipelineError::Io(e)))?;
        Ok(Self {
            tx,
            thread: Some(thread),
        })
    }

    /// Starts watching a registered folder and scans it.
    pub fn add(&self, id: i64, root: &Path) {
        let _ = self.tx.send(Msg::Add {
            id,
            root: root.into(),
        });
    }

    /// Stops watching the folder. Returns once no more of its jobs will be submitted.
    pub fn remove(&self, id: i64) {
        let (done, wait) = channel();
        if self.tx.send(Msg::Remove(id, done)).is_ok() {
            let _ = wait.recv();
        }
    }
}

impl Drop for FolderWatcher {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Stop);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct Folder {
    /// Canonical.
    root: Arc<Path>,
    status: FolderStatus,
}

struct Actor {
    db: Arc<Db>,
    queue: Arc<IndexQueue>,
    watcher: RecommendedWatcher,
    folders: HashMap<i64, Folder>,
}

impl Actor {
    fn run(mut self, rx: Receiver<Msg>) {
        let ids: Vec<i64> = self.folders.keys().copied().collect();
        for id in ids {
            self.reconcile(id, true);
        }
        let mut batch = Vec::new();
        // When the first and the last event of `batch` came.
        let (mut first, mut last) = (Instant::now(), Instant::now());
        loop {
            let wait = if batch.is_empty() {
                Duration::MAX
            } else {
                (last + DEBOUNCE)
                    .min(first + MAX_WAIT)
                    .saturating_duration_since(Instant::now())
            };
            if wait.is_zero() {
                self.on_events(&std::mem::take(&mut batch));
                continue;
            }
            let msg = match rx.recv_timeout(wait) {
                Ok(msg) => msg,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            match msg {
                Msg::Event(Ok(event)) => {
                    last = Instant::now();
                    if batch.is_empty() {
                        first = last;
                    }
                    batch.push(event);
                }
                // A notify error can carry paths, so nothing of it is logged.
                Msg::Event(Err(_)) => tracing::warn!("file watcher reported an error"),
                Msg::Add { id, root } => {
                    let status = FolderStatus::Active;
                    self.folders.insert(id, Folder { root, status });
                    self.reconcile(id, true);
                }
                Msg::Remove(id, done) => {
                    if let Some(f) = self.folders.remove(&id) {
                        let _ = self.watcher.unwatch(&f.root);
                    }
                    let _ = done.send(());
                }
                Msg::Stop => return,
            }
        }
    }

    /// Converges the folder's status and watch to the disk. A present root that was
    /// unavailable (or every root when `force`) gets a fresh watch and a rescan.
    fn reconcile(&mut self, id: i64, force: bool) {
        let Some(f) = self.folders.get_mut(&id) else {
            return;
        };
        let present = f.root.is_dir();
        let status = if present {
            FolderStatus::Active
        } else {
            FolderStatus::Unavailable
        };
        if f.status == status && !force {
            return;
        }
        f.status = status;
        let root = f.root.clone();
        if let Err(e) = self.db.set_folder_status(id, status) {
            tracing::warn!(folder_id = id, error = %e, "folder status not saved");
        }
        tracing::info!(folder_id = id, ?status, "folder status");
        if present {
            // A remounted volume needs a new watch; the old one may be dead.
            let _ = self.watcher.unwatch(&root);
            if self.watcher.watch(&root, RecursiveMode::Recursive).is_err() {
                tracing::warn!(folder_id = id, "folder watch failed");
            }
            self.rescan(id);
        } else {
            self.queue.recount_pages();
        }
    }

    fn rescan(&self, id: i64) {
        let Some(f) = self.folders.get(&id) else {
            return;
        };
        if f.status == FolderStatus::Active {
            if let Err(e) = self.queue.rescan(id, &f.root) {
                tracing::warn!(folder_id = id, error = %e, "folder rescan failed");
            }
        }
    }

    fn on_events(&mut self, events: &[Event]) {
        let mut reconcile = BTreeSet::new();
        let mut rescan = BTreeSet::new();
        let mut touched: BTreeMap<i64, BTreeSet<&Path>> = BTreeMap::new();
        for ev in events {
            for (&id, f) in &self.folders {
                let related = |p: &PathBuf| p.starts_with(&f.root) || f.root.starts_with(p);
                if ev.need_rescan() && (ev.paths.is_empty() || ev.paths.iter().any(related)) {
                    rescan.insert(id);
                }
                for p in &ev.paths {
                    if f.root.starts_with(p) {
                        // The root itself or an ancestor, such as `/Volumes/Drive`.
                        reconcile.insert(id);
                    } else if p.starts_with(&f.root) {
                        match f.status {
                            // It may be back; reconcile rescans it.
                            FolderStatus::Unavailable => reconcile.insert(id),
                            FolderStatus::Active => touched.entry(id).or_default().insert(p),
                        };
                    }
                }
            }
        }
        for id in reconcile {
            self.reconcile(id, false);
        }
        for id in rescan {
            self.rescan(id);
        }
        // Deletes go last, so a file moved between folders takes over its document first.
        let mut deletes = Vec::new();
        for (id, paths) in touched {
            self.apply(id, &paths, &mut deletes);
        }
        for job in deletes {
            self.queue.submit(job);
        }
    }

    /// Turns changed paths inside an active folder into jobs, by what is on disk now. Delete
    /// jobs go to `deletes` for the caller to submit after every other job.
    fn apply(&mut self, id: i64, paths: &BTreeSet<&Path>, deletes: &mut Vec<IndexJob>) {
        let Some(f) = self.folders.get(&id) else {
            return;
        };
        let root = f.root.clone();
        if f.status != FolderStatus::Active {
            return;
        }
        if !root.is_dir() {
            self.reconcile(id, false);
            return;
        }
        let filter = match scanner::filter(&self.db, &root) {
            Ok(filter) => filter,
            Err(e) => {
                tracing::warn!(folder_id = id, error = %e, "exclude rules not read");
                return;
            }
        };
        let job = |rel: &str, reason| IndexJob {
            folder_id: id,
            root: root.clone(),
            rel_path: rel.to_owned(),
            reason,
        };
        let known: Vec<String> = match self.db.folder_documents(id) {
            Ok(docs) => docs.into_iter().map(|(_, rel, _)| rel).collect(),
            Err(e) => {
                tracing::warn!(folder_id = id, error = %e, "documents not read");
                return;
            }
        };
        // New files in a directory the last scan called a dataset stay skipped.
        let datasets: BTreeSet<String> = match self.db.dataset_dirs(id) {
            Ok(dirs) => dirs.into_iter().collect(),
            Err(e) => {
                tracing::warn!(folder_id = id, error = %e, "skipped files not read");
                return;
            }
        };
        let in_dataset = |rel: &str| datasets.contains(rel.rsplit_once('/').map_or("", |(d, _)| d));
        let missing = |p: &Path| matches!(std::fs::symlink_metadata(p), Err(e) if e.kind() == std::io::ErrorKind::NotFound);
        let mut dirs = BTreeSet::new();
        let mut rescan = false;
        let mut listings = scanner::Listings::default();
        for &p in paths {
            let Some(rel) = p.strip_prefix(&root).ok().and_then(|r| r.to_str()) else {
                continue;
            };
            dirs.extend(p.parent());
            let gone = match std::fs::symlink_metadata(p) {
                // Renamed only in case or Unicode form: the scan finds the new name.
                Ok(_) if !listings.has(&root, rel) => {
                    rescan = true;
                    continue;
                }
                // A moved-in directory brings no per-file events.
                Ok(md) if md.is_dir() => {
                    rescan |= filter.admits_dir(&root, p);
                    continue;
                }
                Ok(md) if md.is_file() => {
                    let listing =
                        filter.file(self.queue.registry(), &root, p, &md, in_dataset(rel));
                    // Its skip row, as a scan would leave it now.
                    let stored = match listing {
                        Listing::Skip(reason) => {
                            self.db
                                .record_skipped(id, &[(rel.to_owned(), reason)], false)
                        }
                        Listing::Index | Listing::Unlisted => self.db.forget_skipped(id, rel),
                    };
                    if let Err(e) = stored {
                        tracing::warn!(folder_id = id, error = %e, "skipped file not stored");
                    }
                    if listing == Listing::Index {
                        self.queue.submit(job(rel, Reason::Reindex));
                        continue;
                    }
                    // Skipped now: drop what was indexed there.
                    false
                }
                // A symlink or other non-file: drop what was indexed there.
                Ok(_) => false,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    if let Err(e) = self.db.forget_skipped(id, rel) {
                        tracing::warn!(folder_id = id, error = %e, "skipped file not forgotten");
                    }
                    true
                }
                // Unreadable right now; the next scan decides.
                Err(_) => continue,
            };
            for doc in &known {
                // A file at `rel` keeps only its own document; a missing dir drops all below it.
                let under = gone && doc.strip_prefix(rel).is_some_and(|r| r.starts_with('/'));
                if doc == rel || under {
                    deletes.push(job(doc, Reason::Delete));
                }
            }
        }
        // FSEvents keeps a recent file's "created" flag, so a rename can be reported
        // as a create at the new path only. Drop vanished documents next to every touched path.
        for doc in &known {
            let path = root.join(doc);
            if path.parent().is_some_and(|d| dirs.contains(d)) {
                if missing(&path) {
                    deletes.push(job(doc, Reason::Delete));
                } else if !listings.has(&root, doc) {
                    rescan = true;
                }
            }
        }
        if rescan {
            self.rescan(id);
        }
    }
}

/// Rejects a folder that equals, contains, or is inside a registered one (by path
/// component, so `/a/b` and `/a/bc` do not overlap). Warns about a broad folder: `/`, a
/// top-level directory, the home folder, or an ancestor of it.
pub fn check_new_folder(
    existing: &[PathBuf],
    new: &Path,
    home: Option<&Path>,
) -> Result<Option<FolderWarning>, WatchError> {
    if existing
        .iter()
        .any(|e| e.starts_with(new) || new.starts_with(e))
    {
        return Err(WatchError::Overlap);
    }
    // `/` plus at most one name.
    let broad = new.components().count() <= 2 || home.is_some_and(|h| h.starts_with(new));
    Ok(broad.then_some(FolderWarning::BroadPath))
}

/// Registers a folder the user picked and starts watching it. Without a running watcher
/// (the model is not loaded yet) it is scanned at the next launch.
pub fn add_folder(
    db: &Db,
    watcher: Option<&FolderWatcher>,
    path: &Path,
) -> Result<AddedFolder, WatchError> {
    let root = path.canonicalize().map_err(|_| WatchError::Unreadable)?;
    if !root.is_dir() {
        return Err(WatchError::Unreadable);
    }
    let existing: Vec<PathBuf> = db.folders()?.into_iter().map(|f| f.path.into()).collect();
    let home = std::env::home_dir().and_then(|h| h.canonicalize().ok());
    let warning = check_new_folder(&existing, &root, home.as_deref())?;
    let indexed = |e: &str| crate::ingest::parser::INDEXED_EXTENSIONS.contains(&e);
    let files = scanner::count(db, &root, indexed, ESTIMATE_CAP)
        .inspect_err(|e| tracing::warn!(error = %e, "folder not counted"))
        .ok();
    let (id, root) = pipeline::register_folder(db, &root)?;
    if let Some(w) = watcher {
        w.add(id, &root);
    }
    let folder = db.folder(id)?.ok_or(WatchError::NotFound)?;
    Ok(AddedFolder {
        folder,
        warning,
        files,
    })
}

/// Stops watching the folder, drops its queued jobs, then deletes it and its documents.
pub fn remove_folder(
    db: &Db,
    watcher: Option<&FolderWatcher>,
    queue: Option<&IndexQueue>,
    id: i64,
) -> Result<(), WatchError> {
    if db.folder(id)?.is_none() {
        return Err(WatchError::NotFound);
    }
    if let Some(w) = watcher {
        w.remove(id);
    }
    if let Some(q) = queue {
        q.forget_folder(id);
    }
    db.delete_folder(id)?;
    if let Some(q) = queue {
        q.recount_pages();
    }
    Ok(())
}

/// Stops or resumes watching and indexing a folder. Its documents stay either way; search
/// leaves out a disabled folder's documents.
pub fn set_folder_enabled(
    db: &Db,
    watcher: Option<&FolderWatcher>,
    queue: Option<&IndexQueue>,
    id: i64,
    enabled: bool,
) -> Result<(), WatchError> {
    let folder = db.folder(id)?.ok_or(WatchError::NotFound)?;
    db.set_folder_enabled(id, enabled)?;
    if enabled {
        if let Some(w) = watcher {
            w.add(id, Path::new(&folder.path));
        }
        return Ok(());
    }
    if let Some(w) = watcher {
        w.remove(id);
    }
    if let Some(q) = queue {
        q.forget_folder(id);
    }
    Ok(())
}

/// Rescans every enabled folder, so a changed exclude pattern takes effect.
pub fn rescan_enabled(db: &Db, watcher: Option<&FolderWatcher>) -> Result<(), WatchError> {
    let Some(w) = watcher else {
        return Ok(());
    };
    for f in db.folders()?.into_iter().filter(|f| f.enabled) {
        w.add(f.id, Path::new(&f.path));
    }
    Ok(())
}

/// Rescans one enabled folder now. A disabled folder is left alone.
pub fn rescan_folder(db: &Db, watcher: Option<&FolderWatcher>, id: i64) -> Result<(), WatchError> {
    let folder = db.folder(id)?.ok_or(WatchError::NotFound)?;
    if let (true, Some(w)) = (folder.enabled, watcher) {
        w.add(id, Path::new(&folder.path));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ingest::chunker::{CharApprox, ChunkerConfig};
    use crate::ingest::parser::ParserRegistry;
    use crate::ingest::queue::{QueueConfig, Services};
    use crate::ingest::scanner::tests::ignores_case;
    use crate::rag::embedder::{FakeEmbedder, RecordingEmbedder};
    use crate::rag::hybrid::{NoopReranker, SearchMode, SearchService};
    use crate::storage::db::tests::temp_db;
    use crate::storage::db::DocId;
    use crate::storage::vector_store::SearchFilter;
    use tokio_util::sync::CancellationToken;

    const TIMEOUT: Duration = Duration::from_secs(10);

    fn wait_until(what: &str, mut f: impl FnMut() -> bool) {
        let end = Instant::now() + TIMEOUT;
        while !f() {
            assert!(Instant::now() < end, "timed out waiting until {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn check_new_folder_table() {
        let existing = [PathBuf::from("/a/b"), PathBuf::from("/x/y/z")];
        let home = Path::new("/Users/me");
        let check = |p: &str| check_new_folder(&existing, Path::new(p), Some(home));
        for overlap in ["/a/b", "/a/b/c", "/a", "/x/y", "/x/y/z/deep", "/"] {
            assert!(
                matches!(check(overlap), Err(WatchError::Overlap)),
                "{overlap}"
            );
        }
        for (path, warning) in [
            ("/a/bc", None),
            ("/x/yz", None),
            ("/Users/me/Documents", None),
            ("/Users", Some(FolderWarning::BroadPath)),
            ("/Volumes", Some(FolderWarning::BroadPath)),
            ("/Users/me", Some(FolderWarning::BroadPath)),
        ] {
            assert_eq!(check(path).unwrap(), warning, "{path}");
        }
        assert_eq!(
            check_new_folder(&[], Path::new("/"), None).unwrap(),
            Some(FolderWarning::BroadPath)
        );
        assert_eq!(
            check_new_folder(&[], Path::new("/Users/me"), None).unwrap(),
            None
        );
    }

    struct Env {
        _db_dir: tempfile::TempDir,
        db: Arc<Db>,
        search: SearchService,
        /// What the queue embedded.
        embedded: Arc<RecordingEmbedder>,
        // Dropped before the queue it holds.
        watcher: FolderWatcher,
        queue: Arc<IndexQueue>,
    }

    fn env() -> Env {
        let (db_dir, db) = temp_db();
        let db = Arc::new(db);
        let embedded = Arc::new(RecordingEmbedder::default());
        let svc = Services {
            db: db.clone(),
            registry: ParserRegistry::new(),
            chunker: ChunkerConfig::default(),
            counter: Arc::new(CharApprox),
            embedder: embedded.clone(),
        };
        let queue = Arc::new(
            IndexQueue::start(
                svc,
                QueueConfig::default(),
                CancellationToken::new(),
                |_| {},
            )
            .unwrap(),
        );
        let watcher = FolderWatcher::start(db.clone(), queue.clone()).unwrap();
        Env {
            _db_dir: db_dir,
            search: SearchService::new(Arc::new(FakeEmbedder), Box::new(NoopReranker)),
            embedded,
            db,
            watcher,
            queue,
        }
    }

    impl Env {
        fn add(&self, root: &Path) -> FolderInfo {
            add_folder(&self.db, Some(&self.watcher), root)
                .unwrap()
                .folder
        }

        /// Relative paths of hits whose snippet contains `word`, as a user would see them.
        fn found(&self, word: &str) -> Vec<String> {
            let res = self
                .search
                .search(
                    &self.db,
                    word,
                    SearchMode::Hybrid,
                    &SearchFilter::default(),
                    10,
                )
                .unwrap();
            let mut paths: Vec<String> = res
                .hits
                .into_iter()
                .filter(|h| h.snippet.contains(word))
                .map(|h| h.rel_path)
                .collect();
            paths.sort();
            paths
        }

        fn status(&self, id: i64) -> FolderStatus {
            self.db.folder(id).unwrap().unwrap().status
        }

        fn doc(&self, folder: i64, rel: &str) -> Option<DocId> {
            self.db.document_state(folder, rel).unwrap().map(|(d, _)| d)
        }

        /// Waits until `word` is found only at `rel` in `folder` and the queue is idle, then
        /// checks that `doc` is still the document there. Returns the passages embedded since
        /// `before`.
        fn kept(
            &self,
            what: &str,
            word: &str,
            folder: i64,
            rel: &str,
            doc: DocId,
            before: usize,
        ) -> Vec<String> {
            wait_until(what, || {
                self.found(word) == [rel] && self.doc(folder, rel).is_some()
            });
            assert!(self.queue.wait_idle(TIMEOUT));
            assert_eq!(self.found(word), [rel], "{what}: the old path is gone");
            assert_eq!(self.doc(folder, rel), Some(doc), "{what}: same document");
            self.embedded.0.lock().unwrap()[before..].to_vec()
        }
    }

    /// Indexes `a.txt` ("the apricot harvest") in a new folder `Notes` with a `sub` directory.
    fn notes(e: &Env, dir: &Path) -> (PathBuf, i64, DocId, usize) {
        let root = dir.join("Notes");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("a.txt"), "the apricot harvest").unwrap();
        let id = e.add(&root).id;
        wait_until("indexed", || e.found("apricot") == ["a.txt"]);
        assert!(e.queue.wait_idle(TIMEOUT));
        let doc = e.doc(id, "a.txt").unwrap();
        (root.canonicalize().unwrap(), id, doc, e.embedded.passages())
    }

    /// A rename embeds the one chunk again under its new name, and nothing else; a move that
    /// keeps the name embeds nothing.
    #[test]
    fn a_renamed_or_moved_file_keeps_its_document() {
        let e = env();
        let dir = tempfile::tempdir().unwrap();
        let (root, id, doc, before) = notes(&e, dir.path());

        std::fs::rename(root.join("a.txt"), root.join("b.txt")).unwrap();
        let again = e.kept("renamed", "apricot", id, "b.txt", doc, before);
        assert_eq!(again, ["b\nthe apricot harvest"]);

        let before = e.embedded.passages();
        std::fs::rename(root.join("b.txt"), root.join("sub/b.txt")).unwrap();
        let again = e.kept(
            "moved within the folder",
            "apricot",
            id,
            "sub/b.txt",
            doc,
            before,
        );
        assert!(again.is_empty(), "{again:?}");

        let other = dir.path().join("Other");
        std::fs::create_dir(&other).unwrap();
        let to = e.add(&other).id;
        assert!(e.queue.wait_idle(TIMEOUT));
        let other = other.canonicalize().unwrap();
        let before = e.embedded.passages();
        std::fs::rename(root.join("sub/b.txt"), other.join("c.txt")).unwrap();
        let again = e.kept(
            "moved to another folder",
            "apricot",
            to,
            "c.txt",
            doc,
            before,
        );
        assert_eq!(again, ["c\nthe apricot harvest"]);
    }

    #[test]
    fn a_just_created_file_renamed_keeps_its_document() {
        let e = env();
        let dir = tempfile::tempdir().unwrap();
        let (root, id, _, _) = notes(&e, dir.path());
        // FSEvents still carries the "created" flag, so only the new path may be reported.
        std::fs::write(root.join("new.txt"), "a quince jam").unwrap();
        wait_until("indexed", || e.found("quince") == ["new.txt"]);
        assert!(e.queue.wait_idle(TIMEOUT));
        let (doc, before) = (e.doc(id, "new.txt").unwrap(), e.embedded.passages());
        std::fs::rename(root.join("new.txt"), root.join("renamed.txt")).unwrap();
        let again = e.kept("renamed", "quince", id, "renamed.txt", doc, before);
        assert_eq!(again, ["renamed\na quince jam"]);
    }

    #[test]
    fn a_name_respelled_keeps_its_document() {
        let e = env();
        let dir = tempfile::tempdir().unwrap();
        if !ignores_case(dir.path()) {
            return;
        }
        let (root, id, doc, _) = notes(&e, dir.path());
        for (from, to, rel) in [
            ("a.txt", "A.txt", "A.txt"),
            ("A.txt", "sub/caf\u{e9}.txt", "sub/caf\u{e9}.txt"),
            (
                "sub/caf\u{e9}.txt",
                "sub/cafe\u{301}.txt",
                "sub/cafe\u{301}.txt",
            ),
            ("sub", "Sub", "Sub/cafe\u{301}.txt"),
        ] {
            let before = e.embedded.passages();
            std::fs::rename(root.join(from), root.join(to)).unwrap();
            e.kept(to, "apricot", id, rel, doc, before);
        }
    }

    /// Drives the actor by hand, because FSEvents does not always report both names.
    #[test]
    fn a_respelled_name_reported_by_one_path_keeps_its_document() {
        for (from, to, rel) in [("a.txt", "A.txt", "A.txt"), ("sub", "SUB", "SUB/b.txt")] {
            for reported in [from, to] {
                let e = env();
                let dir = tempfile::tempdir().unwrap();
                if !ignores_case(dir.path()) {
                    return;
                }
                let root = dir.path();
                std::fs::create_dir(root.join("sub")).unwrap();
                std::fs::write(root.join("a.txt"), "a quince jam").unwrap();
                std::fs::write(root.join("sub/b.txt"), "the apricot harvest").unwrap();
                // Registered without a watcher, so only the actor below sees the rename.
                let id = add_folder(&e.db, None, root).unwrap().folder.id;
                let root: Arc<Path> = root.canonicalize().unwrap().into();
                e.queue.rescan(id, &root).unwrap();
                assert!(e.queue.wait_idle(TIMEOUT));
                let old = if from == "sub" { "sub/b.txt" } else { from };
                let doc = e.doc(id, old).unwrap();
                let status = FolderStatus::Active;
                let folder = Folder {
                    root: root.clone(),
                    status,
                };
                let mut actor = Actor {
                    db: e.db.clone(),
                    queue: e.queue.clone(),
                    watcher: notify::recommended_watcher(|_| {}).unwrap(),
                    folders: HashMap::from([(id, folder)]),
                };

                std::fs::rename(root.join(from), root.join(to)).unwrap();
                let event = Event::new(notify::EventKind::Any).add_path(root.join(reported));
                actor.on_events(&[event]);

                assert!(e.queue.wait_idle(TIMEOUT));
                assert_eq!(e.doc(id, rel), Some(doc), "{from} to {to}, {reported}");
                assert_eq!(e.doc(id, old), None, "{from} to {to}, {reported}");
            }
        }
    }

    #[test]
    fn a_copy_is_a_new_document() {
        let e = env();
        let dir = tempfile::tempdir().unwrap();
        let (root, id, doc, before) = notes(&e, dir.path());
        std::fs::copy(root.join("a.txt"), root.join("copy.txt")).unwrap();
        wait_until("copied", || e.found("apricot") == ["a.txt", "copy.txt"]);
        assert!(e.queue.wait_idle(TIMEOUT));
        assert_eq!(e.doc(id, "a.txt"), Some(doc));
        assert_ne!(e.doc(id, "copy.txt"), Some(doc));
        assert!(e.embedded.passages() > before);
    }

    #[test]
    fn create_modify_rename_and_delete_reach_search() {
        let e = env();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Notes");
        std::fs::create_dir_all(&root).unwrap();
        e.add(&root);

        std::fs::write(root.join("a.txt"), "the apricot harvest").unwrap();
        wait_until("created", || e.found("apricot") == ["a.txt"]);

        std::fs::write(root.join("a.txt"), "the blueberry harvest").unwrap();
        wait_until("modified", || {
            e.found("blueberry") == ["a.txt"] && e.found("apricot").is_empty()
        });

        std::fs::rename(root.join("a.txt"), root.join("b.txt")).unwrap();
        wait_until("renamed", || e.found("blueberry") == ["b.txt"]);

        std::fs::create_dir(root.join("sub")).unwrap();
        std::fs::write(root.join("sub/c.txt"), "a cherry tree").unwrap();
        wait_until("created in a new dir", || {
            e.found("cherry") == ["sub/c.txt"]
        });

        // A moved-in directory brings no per-file events, and a moved-out one brings none either.
        let outside = dir.path().join("Outside");
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(outside.join("d.txt"), "a date palm").unwrap();
        std::fs::rename(&outside, root.join("moved")).unwrap();
        wait_until("moved in", || e.found("date") == ["moved/d.txt"]);
        std::fs::rename(root.join("moved"), &outside).unwrap();
        wait_until("moved out", || e.found("date").is_empty());

        std::fs::remove_file(root.join("b.txt")).unwrap();
        std::fs::remove_dir_all(root.join("sub")).unwrap();
        wait_until("deleted", || {
            e.found("blueberry").is_empty() && e.found("cherry").is_empty()
        });
    }

    #[test]
    fn a_folder_that_never_goes_quiet_is_still_indexed() {
        let e = env();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Notes");
        std::fs::create_dir_all(&root).unwrap();
        e.add(&root);
        assert!(e.queue.wait_idle(TIMEOUT));

        std::fs::write(root.join("a.txt"), "the apricot harvest").unwrap();
        let mut n = 0;
        wait_until("indexed while another file keeps changing", || {
            n += 1;
            std::fs::write(root.join("busy.tmp"), n.to_string()).unwrap();
            e.found("apricot") == ["a.txt"]
        });
    }

    #[test]
    fn a_new_file_the_scan_would_skip_gets_its_row_at_once() {
        use crate::ingest::parser::MAX_FILE_BYTES;
        use crate::storage::documents::SkipReason::{TooLarge, Unsupported};
        let e = env();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Notes");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.txt"), "the apricot harvest").unwrap();
        let id = e.add(&root).id;
        let rows = |reason| e.db.skipped_files(id, reason).unwrap();
        // The first scan is done, so only the watcher can record what follows.
        wait_until("scanned", || e.found("apricot") == ["a.txt"]);

        std::fs::write(root.join("notes.bin"), "x").unwrap();
        // Sparse, so the test writes no 200 MB.
        std::fs::File::create(root.join("huge.txt"))
            .unwrap()
            .set_len(MAX_FILE_BYTES + 1)
            .unwrap();
        wait_until("recorded", || {
            rows(Unsupported) == ["notes.bin"] && rows(TooLarge) == ["huge.txt"]
        });

        // Shrunk below the limit, it indexes and its row goes.
        std::fs::write(root.join("huge.txt"), "a fig orchard").unwrap();
        wait_until("indexed", || {
            e.found("fig") == ["huge.txt"] && rows(TooLarge).is_empty()
        });
        assert_eq!(e.db.folder(id).unwrap().unwrap().skipped, 1);
    }

    #[test]
    fn a_moved_away_root_keeps_its_documents_and_comes_back() {
        let e = env();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Notes");
        let away = dir.path().join("Away");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.txt"), "the apricot harvest").unwrap();
        let folder = e.add(&root);
        wait_until("indexed", || e.found("apricot") == ["a.txt"]);

        std::fs::rename(&root, &away).unwrap();
        wait_until("unavailable", || {
            e.status(folder.id) == FolderStatus::Unavailable
        });
        assert!(e.queue.wait_idle(TIMEOUT));
        assert_eq!(e.found("apricot"), ["a.txt"], "documents are kept");

        std::fs::write(away.join("b.txt"), "a blueberry pie").unwrap();
        std::fs::rename(&away, &root).unwrap();
        wait_until("back and rescanned", || {
            e.status(folder.id) == FolderStatus::Active && e.found("blueberry") == ["b.txt"]
        });
        assert_eq!(e.found("apricot"), ["a.txt"]);
    }

    /// A real move brings the root's own event first, so this drives the actor by hand.
    #[test]
    fn an_event_inside_an_unavailable_folder_brings_it_back() {
        let e = env();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Notes");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.txt"), "the apricot harvest").unwrap();
        // Registered without a watcher, so only the actor below can scan it.
        let id = add_folder(&e.db, None, &root).unwrap().folder.id;
        let root: Arc<Path> = root.canonicalize().unwrap().into();
        e.db.set_folder_status(id, FolderStatus::Unavailable)
            .unwrap();
        let status = FolderStatus::Unavailable;
        let mut actor = Actor {
            db: e.db.clone(),
            queue: e.queue.clone(),
            watcher: notify::recommended_watcher(|_| {}).unwrap(),
            folders: HashMap::from([(
                id,
                Folder {
                    root: root.clone(),
                    status,
                },
            )]),
        };

        actor.on_events(&[Event::new(notify::EventKind::Any).add_path(root.join("a.txt"))]);

        assert_eq!(e.status(id), FolderStatus::Active);
        wait_until("rescanned", || e.found("apricot") == ["a.txt"]);
    }

    #[test]
    fn an_added_folder_says_how_many_files_it_will_index() {
        let (_db_dir, db) = temp_db();
        let dir = tempfile::tempdir().unwrap();
        for f in ["a.txt", "b.pdf", "scan.JPG", "sheet.xlsx", ".notes.md"] {
            std::fs::write(dir.path().join(f), "x").unwrap();
        }
        let added = add_folder(&db, None, dir.path()).unwrap();
        assert_eq!(added.files, Some(3));
    }

    #[test]
    fn remove_folder_stops_watching_and_deletes_its_documents() {
        let e = env();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Notes");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.txt"), "the apricot harvest").unwrap();
        let folder = e.add(&root);
        assert!(matches!(
            add_folder(&e.db, Some(&e.watcher), &root.join(".")),
            Err(WatchError::Overlap)
        ));
        wait_until("indexed", || e.found("apricot") == ["a.txt"]);

        remove_folder(&e.db, Some(&e.watcher), Some(&e.queue), folder.id).unwrap();
        assert!(e.db.folders().unwrap().is_empty());
        assert!(e.found("apricot").is_empty());
        assert!(matches!(
            remove_folder(&e.db, Some(&e.watcher), Some(&e.queue), folder.id),
            Err(WatchError::NotFound)
        ));
        std::fs::write(root.join("b.txt"), "a blueberry pie").unwrap();
        // Wait two debounce windows. Nothing may come back for the removed folder.
        std::thread::sleep(DEBOUNCE * 2);
        assert!(e.queue.wait_idle(TIMEOUT));
        assert!(e.found("blueberry").is_empty());
        assert_eq!(
            e.queue.progress().failed,
            0,
            "no job ran for the removed folder"
        );
    }

    fn hdiutil(args: &[&str]) -> String {
        let out = std::process::Command::new("hdiutil")
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "hdiutil {args:?} failed");
        String::from_utf8(out.stdout).unwrap()
    }

    fn attach(image: &Path) -> PathBuf {
        let out = hdiutil(&["attach", "-nobrowse", image.to_str().unwrap()]);
        out.lines()
            .find_map(|l| l.split('\t').next_back().filter(|m| m.starts_with(VOLUMES)))
            .map(|m| PathBuf::from(m.trim()))
            .expect("mount point")
    }

    #[test]
    #[ignore = "mounts a disk image with hdiutil (macOS)"]
    fn an_unplugged_volume_keeps_its_documents_and_comes_back() {
        let e = env();
        let dir = tempfile::tempdir().unwrap();
        let image = dir.path().join("vol.dmg");
        let name = format!("LociteWatch{}", std::process::id());
        hdiutil(&[
            "create",
            "-size",
            "2m",
            "-fs",
            "HFS+",
            "-volname",
            &name,
            image.to_str().unwrap(),
        ]);
        let mount = attach(&image);
        let root = mount.join("Docs");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("a.txt"), "the apricot harvest").unwrap();
        let folder = e.add(&root);
        wait_until("indexed", || e.found("apricot") == ["a.txt"]);

        hdiutil(&["detach", mount.to_str().unwrap()]);
        wait_until("unavailable", || {
            e.status(folder.id) == FolderStatus::Unavailable
        });
        assert!(e.queue.wait_idle(TIMEOUT));
        assert_eq!(e.found("apricot"), ["a.txt"], "documents are kept");

        assert_eq!(attach(&image), mount);
        wait_until("active", || e.status(folder.id) == FolderStatus::Active);
        std::fs::write(root.join("b.txt"), "a blueberry pie").unwrap();
        wait_until("watched again", || e.found("blueberry") == ["b.txt"]);
        assert_eq!(e.found("apricot"), ["a.txt"]);
        hdiutil(&["detach", mount.to_str().unwrap()]);
    }

    #[test]
    #[ignore = "mounts a disk image with hdiutil (macOS)"]
    fn a_file_moved_to_another_volume_keeps_its_document() {
        let e = env();
        let dir = tempfile::tempdir().unwrap();
        let (root, _, doc, before) = notes(&e, dir.path());
        let image = dir.path().join("vol.dmg");
        let name = format!("LociteMove{}", std::process::id());
        hdiutil(&[
            "create",
            "-size",
            "2m",
            "-fs",
            "HFS+",
            "-volname",
            &name,
            image.to_str().unwrap(),
        ]);
        let mount = attach(&image);
        let to_root = mount.join("Docs");
        std::fs::create_dir(&to_root).unwrap();
        let to = e.add(&to_root).id;
        assert!(e.queue.wait_idle(TIMEOUT));

        // What `mv` does across volumes: copy, then delete. The identity changes; the hash does not.
        std::fs::copy(root.join("a.txt"), to_root.join("a.txt")).unwrap();
        std::fs::remove_file(root.join("a.txt")).unwrap();
        let again = e.kept("moved across volumes", "apricot", to, "a.txt", doc, before);
        assert!(again.is_empty(), "{again:?}");
        hdiutil(&["detach", mount.to_str().unwrap()]);
    }
}
