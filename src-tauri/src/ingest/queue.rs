// SPDX-License-Identifier: GPL-3.0-or-later
//! Index jobs, deduplicated by path, run by `parse_workers` threads (stat, hash, parse,
//! chunk) feeding one embed-and-commit thread through a bounded channel. Each path is in
//! the queue or in flight at most once. A job submitted while its path runs is held and
//! runs after it. With no file job due, a worker takes the next page from the OCR queue
//! (`ocr_pages`, in `Db::next_ocr_pages` order), so OCR shares the concurrency budget and
//! each page is searchable once its own commit lands.

use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::task::{Context, Wake, Waker};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

use super::chunker::{ChunkerConfig, TokenCounter};
use super::error::PipelineError;
use super::parser::ParserRegistry;
use super::pipeline::{self, Commit, Parsed, ParsedPage, Prepared, PreparedPage};
use super::scanner::{self, ScanPlan};
use crate::rag::embedder::Embedder;
use crate::security::error::SecurityError;
use crate::storage::db::{Db, DocId};
use crate::storage::documents::{OcrPage, StaleVectors};

pub const PROGRESS_EVENT: &str = "index://progress";
const PROGRESS_INTERVAL: Duration = Duration::from_millis(250);
/// The OCR queue is counted at most this often.
const PAGE_COUNT_INTERVAL: Duration = Duration::from_secs(1);
const MAX_RETRIES: u32 = 3;
/// The wait for a file that keeps changing stops doubling here: 256 s with the default backoff.
const MAX_CHANGED_DOUBLINGS: u32 = 8;
/// Documents modified this recently go first in the OCR queue.
const RECENT_FOR_OCR: Duration = Duration::from_secs(7 * 24 * 60 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    New,
    Reindex,
    Delete,
}

/// `root` is the folder's canonical path; `rel_path` is checked by `ScopedPath` when used.
#[derive(Clone)]
pub struct IndexJob {
    pub folder_id: i64,
    pub root: Arc<Path>,
    pub rel_path: String,
    pub reason: Reason,
}

type Key = (i64, String);

impl IndexJob {
    fn key(&self) -> Key {
        (self.folder_id, self.rel_path.clone())
    }
}

/// Counts only, never paths or names.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct IndexProgress {
    pub queued: u32,
    /// Files, never OCR pages.
    pub running: u32,
    pub done: u32,
    pub failed: u32,
    /// Scanned pages that wait for OCR or are in it. Up to a second old.
    pub ocr_pages: u32,
    /// Scanned pages set aside after their retries, until a rescan, a restart, or `retry_pages`.
    pub ocr_failed: u32,
    pub paused: bool,
    /// What the running jobs are doing; None when nothing runs.
    pub phase: Option<IndexPhase>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum IndexPhase {
    /// A parse worker is reading a file (text, PDF, or a scan through OCR).
    Reading,
    /// Every running job is parsed and waits for, or is in, the embedder.
    AddingToSearch,
}

/// How many parse workers may run at once, from 0 (none) to the number spawned.
pub struct ConcurrencyBudget {
    limit: AtomicUsize,
    max: usize,
}

impl ConcurrencyBudget {
    pub fn get(&self) -> usize {
        self.limit.load(Ordering::Relaxed)
    }

    pub fn max(&self) -> usize {
        self.max
    }
}

pub struct QueueConfig {
    pub parse_workers: usize,
    /// Retry n waits `retry_backoff * 2^n`.
    pub retry_backoff: Duration,
}

impl Default for QueueConfig {
    fn default() -> Self {
        let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
        Self {
            parse_workers: (cores / 2).max(1),
            retry_backoff: Duration::from_secs(1),
        }
    }
}

pub struct Services {
    pub db: Arc<Db>,
    pub registry: ParserRegistry,
    pub chunker: ChunkerConfig,
    pub counter: Arc<dyn TokenCounter>,
    pub embedder: Arc<dyn Embedder>,
}

/// Why a job was queued again, and how often.
#[derive(Clone, Copy, Default)]
struct Tries {
    failed: u32,
    /// Runs in a row that ended because the file had changed under them.
    changed: u32,
}

struct Entry {
    job: IndexJob,
    tries: Tries,
    due: Instant,
}

enum Slot {
    Queued(Entry),
    /// A job submitted for the same path while this one runs; it runs next.
    Running {
        rerun: Option<IndexJob>,
    },
}

/// Which worker settles a job.
#[derive(PartialEq, Eq)]
enum Stage {
    Parse,
    Embed,
}

struct PageRetry {
    attempts: u32,
    /// None once the retries are used up: the page waits for the next rescan or app start.
    due: Option<Instant>,
}

struct State {
    order: VecDeque<Key>,
    /// Retries waiting for their backoff.
    delayed: Vec<Key>,
    slots: HashMap<Key, Slot>,
    /// Jobs a worker holds, OCR pages included.
    running: u32,
    /// Running jobs handed to the embed worker: parsed, waiting for or in the embedder.
    embedding: u32,
    /// New and Reindex jobs inside `pipeline::prepare`, where a moved file takes over its
    /// document. A Delete at the front waits for them, so it cannot drop that document first.
    preparing: u32,
    done: u32,
    failed: u32,
    /// The last count of the OCR queue, plus the pages stored since. Pages set aside are in it.
    ocr_pages: u32,
    /// Queued pages set aside, as of the last look that found no page to read.
    ocr_failed: u32,
    /// Goes up before and after the embed worker stores a document, so it is odd in between.
    stores: u64,
    paused: bool,
    /// Parsed documents wait for the embedder while this is set.
    embed_paused: bool,
    /// OCR pages taken by a worker, until their commit or drop.
    ocr_running: HashSet<(DocId, u32)>,
    /// Documents whose folder root or file went missing; their pages wait for `unblock_pages`.
    ocr_blocked: HashSet<DocId>,
    /// Counts `unblock_pages`, so a page that began before the last one is not blocked after it.
    ocr_unblocks: u64,
    /// Pages that failed for a reason outside the page. They stay queued in the database.
    ocr_retries: HashMap<OcrPage, PageRetry>,
    /// The OCR queue may hold a page no worker has; false after a look found none.
    ocr_maybe: bool,
    /// A moved document may have chunks whose vectors carry its old name.
    stale_maybe: bool,
    /// A batch of those chunks is being embedded again; one at a time.
    stale_running: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            order: VecDeque::new(),
            delayed: Vec::new(),
            slots: HashMap::new(),
            running: 0,
            embedding: 0,
            preparing: 0,
            done: 0,
            failed: 0,
            ocr_pages: 0,
            ocr_failed: 0,
            stores: 0,
            paused: false,
            embed_paused: false,
            ocr_running: HashSet::new(),
            ocr_blocked: HashSet::new(),
            ocr_unblocks: 0,
            ocr_retries: HashMap::new(),
            // Pages queued by an earlier run wait in the database.
            ocr_maybe: true,
            stale_maybe: true,
            stale_running: false,
        }
    }
}

impl State {
    fn enqueue(&mut self, key: Key, entry: Entry) {
        if entry.due > Instant::now() {
            self.delayed.push(key.clone());
        } else {
            self.order.push_back(key.clone());
        }
        self.slots.insert(key, Slot::Queued(entry));
    }

    fn promote_due(&mut self, now: Instant) -> Option<Instant> {
        let mut next = None;
        let slots = &self.slots;
        let order = &mut self.order;
        self.delayed.retain(|k| match slots.get(k) {
            Some(Slot::Queued(e)) if e.due > now => {
                next = Some(next.map_or(e.due, |n: Instant| n.min(e.due)));
                true
            }
            _ => {
                order.push_back(k.clone());
                false
            }
        });
        next
    }

    /// Lets the pages of missing files run again: their file may have moved or come back.
    fn unblock_pages(&mut self) {
        self.ocr_blocked.clear();
        self.ocr_unblocks += 1;
        self.ocr_maybe = true;
    }

    /// Lets every waiting page run again, those set aside too.
    fn retry_pages(&mut self) {
        self.unblock_pages();
        self.ocr_retries.clear();
        self.ocr_failed = 0;
    }

    fn progress(&self) -> IndexProgress {
        // The count can be newer, after a folder was removed.
        let ocr_failed = self.ocr_failed.min(self.ocr_pages);
        IndexProgress {
            queued: u32::try_from(self.order.len() + self.delayed.len()).unwrap_or(u32::MAX),
            running: self
                .running
                .saturating_sub(u32::try_from(self.ocr_running.len()).unwrap_or(u32::MAX)),
            done: self.done,
            failed: self.failed,
            ocr_pages: self.ocr_pages - ocr_failed,
            ocr_failed,
            paused: self.paused,
            phase: match (self.running, self.embedding) {
                (0, _) => None,
                (r, e) if r > e => Some(IndexPhase::Reading),
                _ => Some(IndexPhase::AddingToSearch),
            },
        }
    }
}

/// What a parse worker takes next.
enum Task {
    File(IndexJob, Tries),
    Page(OcrPage),
    Stale(StaleVectors),
}

/// How an OCR page ended. A page whose OCR failed leaves the queue and keeps its text layer.
enum PageEnd {
    Done,
    /// The folder root or the file is missing; the page stays queued. Holds
    /// `State::ocr_unblocks` from before the look.
    Blocked(u64),
    /// Cancelled; the page stays queued for the next run.
    Dropped,
}

/// How a job ended, before retries are applied.
enum Settle {
    Done,
    /// The file changed under the worker; index it again after a wait.
    Requeue,
    /// Cancelled: nothing was committed.
    Dropped,
}

struct Shared {
    svc: Services,
    state: Mutex<State>,
    wake: Condvar,
    budget: ConcurrencyBudget,
    cancel: CancellationToken,
    dirty: AtomicBool,
    retry_backoff: Duration,
}

pub struct IndexQueue {
    shared: Arc<Shared>,
    threads: Vec<JoinHandle<()>>,
    /// Polled once with `CancelWaker`; kept alive so an outside cancel still wakes it.
    _on_cancel: Pin<Box<WaitForCancellationFutureOwned>>,
}

/// Wakes the blocked threads when the token is cancelled from outside the queue.
struct CancelWaker(Weak<Shared>);

impl Wake for CancelWaker {
    fn wake(self: Arc<Self>) {
        if let Some(s) = self.0.upgrade() {
            // Taking the lock orders this after any thread's cancel check, so none misses it.
            let st = s.lock();
            s.changed(st);
        }
    }
}

enum Work {
    File(IndexJob, Tries, Parsed),
    Page(ParsedPage),
    Stale(StaleVectors),
}

impl IndexQueue {
    /// Spawns the workers and the progress thread. `emit` is called at most every 250 ms,
    /// and only when something changed. Cancelling `cancel` stops the queue for good.
    pub fn start(
        svc: Services,
        cfg: QueueConfig,
        cancel: CancellationToken,
        emit: impl Fn(IndexProgress) + Send + 'static,
    ) -> Result<Self, PipelineError> {
        let workers = cfg.parse_workers.max(1);
        let shared = Arc::new(Shared {
            svc,
            state: Mutex::new(State::default()),
            wake: Condvar::new(),
            budget: ConcurrencyBudget {
                limit: AtomicUsize::new(workers),
                max: workers,
            },
            cancel,
            dirty: AtomicBool::new(false),
            retry_backoff: cfg.retry_backoff,
        });
        shared.count_pages();
        // One parsed document per parse worker waits for the embedder; then parsers block.
        let (tx, rx) = sync_channel::<Work>(workers);
        let mut threads = Vec::with_capacity(workers + 2);
        let spawn = |name: &str, f: Box<dyn FnOnce() + Send>| {
            std::thread::Builder::new()
                .name(name.into())
                .spawn(f)
                .map_err(PipelineError::Io)
        };
        for i in 0..workers {
            let (s, tx) = (shared.clone(), tx.clone());
            threads.push(spawn("index-parse", Box::new(move || s.parse_loop(i, tx)))?);
        }
        drop(tx);
        let s = shared.clone();
        threads.push(spawn("index-embed", Box::new(move || s.embed_loop(rx)))?);
        let s = shared.clone();
        threads.push(spawn(
            "index-progress",
            Box::new(move || s.progress_loop(emit)),
        )?);
        let mut on_cancel = Box::pin(shared.cancel.clone().cancelled_owned());
        let waker = Waker::from(Arc::new(CancelWaker(Arc::downgrade(&shared))));
        // Registers the waker; a token cancelled already is seen by every thread's own check.
        let _ = on_cancel.as_mut().poll(&mut Context::from_waker(&waker));
        Ok(Self {
            shared,
            threads,
            _on_cancel: on_cancel,
        })
    }

    /// Adds a job, or merges it into the one already queued for its path (the newer reason
    /// wins). A path that is running gets this job once it finishes. A waiting path keeps its wait,
    /// unless its file is gone.
    pub fn submit(&self, job: IndexJob) {
        if self.shared.cancel.is_cancelled() {
            return;
        }
        let mut st = self.shared.lock();
        let key = job.key();
        match st.slots.get_mut(&key) {
            Some(Slot::Queued(e)) => {
                e.job.reason = job.reason;
                if job.reason == Reason::Delete {
                    e.due = Instant::now();
                }
            }
            Some(Slot::Running { rerun }) => *rerun = Some(job),
            None => {
                let due = Instant::now();
                st.enqueue(
                    key,
                    Entry {
                        job,
                        tries: Tries::default(),
                        due,
                    },
                );
            }
        }
        self.shared.changed(st);
    }

    /// Scans the folder and submits its plan. Run it off the async runtime.
    pub fn rescan(&self, folder_id: i64, root: &Path) -> Result<ScanPlan, PipelineError> {
        let plan = scanner::scan(
            &self.shared.svc.db,
            &self.shared.svc.registry,
            folder_id,
            root,
        )?;
        {
            // A rescan follows a root coming back; every waiting page may run again.
            let mut st = self.shared.lock();
            st.retry_pages();
            self.shared.changed(st);
        }
        let root: Arc<Path> = root.into();
        let jobs = [
            (&plan.new, Reason::New),
            (&plan.reindex, Reason::Reindex),
            (&plan.delete, Reason::Delete),
        ];
        for (paths, reason) in jobs {
            for rel in paths {
                self.submit(IndexJob {
                    folder_id,
                    root: root.clone(),
                    rel_path: rel.clone(),
                    reason,
                });
            }
        }
        Ok(plan)
    }

    /// Drops the folder's queued and delayed jobs and the reruns waiting on its running
    /// jobs. A job already running finishes.
    pub fn forget_folder(&self, folder_id: i64) {
        let mut st = self.shared.lock();
        st.order.retain(|k| k.0 != folder_id);
        st.delayed.retain(|k| k.0 != folder_id);
        st.slots.retain(|k, slot| match slot {
            _ if k.0 != folder_id => true,
            Slot::Queued(_) => false,
            Slot::Running { rerun } => {
                *rerun = None;
                true
            }
        });
        self.shared.changed(st);
    }

    /// Tries the pages set aside after their retries again.
    pub fn retry_pages(&self) {
        let mut st = self.shared.lock();
        st.retry_pages();
        self.shared.changed(st);
    }

    /// Counts the OCR queue again. Call it after a change to documents or folders that brings no job.
    pub fn recount_pages(&self) {
        self.shared.changed(self.shared.lock());
    }

    /// Workers finish the job they hold; no new job starts until `resume`.
    pub fn pause(&self) {
        let mut st = self.shared.lock();
        st.paused = true;
        self.shared.changed(st);
    }

    pub fn resume(&self) {
        let mut st = self.shared.lock();
        st.paused = false;
        self.shared.changed(st);
    }

    /// Stops the queue. A document in flight is dropped before its commit.
    pub fn cancel(&self) {
        self.shared.cancel.cancel();
        let st = self.shared.lock();
        self.shared.changed(st);
    }

    /// When off, parsed documents wait before embedding, so a search has the CPU to itself.
    pub fn set_embedding(&self, on: bool) {
        let mut st = self.shared.lock();
        st.embed_paused = !on;
        self.shared.changed(st);
    }

    pub fn budget(&self) -> &ConcurrencyBudget {
        &self.shared.budget
    }

    /// Sets how many parse workers may run, clamped to the number spawned.
    pub fn set_concurrency(&self, n: usize) {
        let b = &self.shared.budget;
        b.limit.store(n.min(b.max), Ordering::Relaxed);
        let st = self.shared.lock();
        self.shared.changed(st);
    }

    /// Embeds the chunks indexed while no model was installed. Call it once there is one.
    pub fn embedder_ready(&self) {
        let mut st = self.shared.lock();
        st.stale_maybe = !self.shared.cancel.is_cancelled();
        self.shared.changed(st);
    }

    pub fn progress(&self) -> IndexProgress {
        self.shared.lock().progress()
    }

    /// The parsers this queue indexes with; the watcher admits only files they support.
    pub fn registry(&self) -> &ParserRegistry {
        &self.shared.svc.registry
    }

    /// Waits until nothing is queued or running, OCR pages included. Returns false on timeout.
    pub fn wait_idle(&self, timeout: Duration) -> bool {
        let end = Instant::now() + timeout;
        let mut st = self.shared.lock();
        loop {
            if st.slots.is_empty()
                && st.ocr_running.is_empty()
                && !st.ocr_maybe
                && !st.stale_maybe
                && !st.stale_running
            {
                return true;
            }
            let now = Instant::now();
            if now >= end {
                return false;
            }
            st = self
                .shared
                .wake
                .wait_timeout(st, end - now)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
}

impl Drop for IndexQueue {
    fn drop(&mut self) {
        self.cancel();
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        // A worker that panicked mid-update leaves counts, not torn data; keep going.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn changed(&self, st: MutexGuard<'_, State>) {
        // Set under the lock, so the progress thread cannot check it and then miss the wake.
        self.dirty.store(true, Ordering::Relaxed);
        drop(st);
        self.wake.notify_all();
    }

    /// The next due job for parse worker `i`, then the next OCR page; `None` once cancelled.
    fn next(&self, i: usize) -> Option<Task> {
        let mut st = self.lock();
        loop {
            if self.cancel.is_cancelled() {
                st.order.clear();
                st.delayed.clear();
                st.slots.retain(|_, s| matches!(s, Slot::Running { .. }));
                // Queued pages and stale chunks stay in the database for the next run.
                st.ocr_maybe = false;
                st.stale_maybe = false;
                self.changed(st);
                return None;
            }
            let now = Instant::now();
            let mut next_due = st.promote_due(now);
            if !st.paused && i < self.budget.get() {
                let delete_waits = st.preparing > 0
                    && st.order.front().is_some_and(|k| {
                        matches!(st.slots.get(k), Some(Slot::Queued(e)) if e.job.reason == Reason::Delete)
                    });
                let key = if delete_waits {
                    None
                } else {
                    st.order.pop_front()
                };
                if let Some(key) = key {
                    let slot = st.slots.insert(key, Slot::Running { rerun: None });
                    if let Some(Slot::Queued(e)) = slot {
                        st.running += 1;
                        if e.job.reason != Reason::Delete {
                            st.preparing += 1;
                        }
                        self.changed(st);
                        return Some(Task::File(e.job, e.tries));
                    }
                    continue;
                }
                if st.stale_maybe && !st.stale_running {
                    // With no model the chunks wait for `embedder_ready`.
                    let ready = self.svc.embedder.ready();
                    match ready.then(|| self.claim_stale()).flatten() {
                        Some(batch) => {
                            st.stale_running = true;
                            st.running += 1;
                            self.changed(st);
                            return Some(Task::Stale(batch));
                        }
                        None => {
                            st.stale_maybe = false;
                            self.wake.notify_all();
                        }
                    }
                }
                if st.ocr_maybe {
                    match self.claim_page(&mut st, now) {
                        Some(page) => {
                            st.ocr_running.insert((page.doc_id, page.page));
                            st.running += 1;
                            self.changed(st);
                            return Some(Task::Page(page));
                        }
                        None => {
                            let retry = st.ocr_retries.values().filter_map(|r| r.due);
                            let retry = retry.filter(|&d| d > now).min();
                            next_due = next_due.into_iter().chain(retry).min();
                            st.ocr_maybe = retry.is_some();
                            if !st.ocr_maybe {
                                // `wait_idle` waits for this.
                                self.wake.notify_all();
                            }
                        }
                    }
                }
            }
            // Nothing is delayed, so block until a submit, resume, budget change, or cancel.
            st = match next_due {
                Some(d) => {
                    self.wake
                        .wait_timeout(st, d - now)
                        .unwrap_or_else(|e| e.into_inner())
                        .0
                }
                None => self.wake.wait(st).unwrap_or_else(|e| e.into_inner()),
            };
        }
    }

    /// The next chunks a move left with old-name vectors. Cheaper than OCR, so they go first.
    // shortcut: queries the database under the state lock, as claim_page does.
    fn claim_stale(&self) -> Option<StaleVectors> {
        match self.svc.db.stale_vectors(pipeline::STALE_BATCH) {
            Ok(batch) => batch,
            Err(e) => {
                tracing::warn!(error = %e, "stale vector read failed");
                None
            }
        }
    }

    /// The first queued OCR page that no worker holds, whose file is not missing, and that does
    /// not wait for a retry. Without one, counts the pages set aside.
    // shortcut: queries the database under the state lock; move it out if the queue lock shows up in profiles.
    fn claim_page(&self, st: &mut State, now: Instant) -> Option<OcrPage> {
        let recent = SystemTime::now()
            .checked_sub(RECENT_FOR_OCR)
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| i64::try_from(d.as_nanos()).unwrap_or(i64::MAX));
        // A blocked document may have any number of pages before the first free one.
        let limit = match st.ocr_blocked.is_empty() {
            true => st.ocr_running.len() + st.ocr_retries.len() + 1,
            false => usize::MAX,
        };
        match self.svc.db.next_ocr_pages(limit, recent) {
            Ok(pages) => {
                let next = pages.iter().find(|p| {
                    !st.ocr_running.contains(&(p.doc_id, p.page))
                        && !st.ocr_blocked.contains(&p.doc_id)
                        && st
                            .ocr_retries
                            .get(p)
                            .is_none_or(|r| r.due.is_some_and(|d| d <= now))
                });
                if next.is_none() {
                    // `limit` leaves room for a free page, so these are all the pages there are.
                    let aside =
                        |p: &&OcrPage| st.ocr_retries.get(p).is_some_and(|r| r.due.is_none());
                    let failed = pages.iter().filter(aside).count();
                    let failed = u32::try_from(failed).unwrap_or(u32::MAX);
                    if st.ocr_failed != failed {
                        st.ocr_failed = failed;
                        self.dirty.store(true, Ordering::Relaxed);
                        self.wake.notify_all();
                    }
                }
                next.copied()
            }
            Err(e) => {
                tracing::warn!(error = %e, "OCR queue read failed");
                None
            }
        }
    }

    fn parse_loop(&self, i: usize, tx: SyncSender<Work>) {
        while let Some(task) = self.next(i) {
            let (job, tries) = match task {
                Task::File(job, tries) => (job, tries),
                Task::Page(page) => {
                    self.ocr(page, &tx);
                    continue;
                }
                Task::Stale(batch) => {
                    let mut st = self.lock();
                    st.embedding += 1;
                    self.changed(st);
                    let _ = tx.send(Work::Stale(batch));
                    continue;
                }
            };
            let svc = &self.svc;
            let result = match job.reason {
                Reason::Delete => self.delete(&job).map(|()| Settle::Done),
                Reason::New | Reason::Reindex => match self.prepared(pipeline::prepare(
                    &svc.db,
                    &svc.registry,
                    job.folder_id,
                    &job.root,
                    &job.rel_path,
                    &svc.chunker,
                    svc.counter.as_ref(),
                )) {
                    Ok(Prepared::Skip(_)) => Ok(Settle::Done),
                    Err(PipelineError::CloudOnly) => Ok(Settle::Done),
                    Ok(Prepared::Ready(parsed)) => {
                        let mut st = self.lock();
                        st.embedding += 1;
                        self.changed(st);
                        // The embed worker settles it. It only exits after every sender
                        // is gone, so a send never fails.
                        let _ = tx.send(Work::File(job, tries, parsed));
                        continue;
                    }
                    Err(
                        PipelineError::Io(e) | PipelineError::Scope(SecurityError::Unresolvable(e)),
                    ) if e.kind() == std::io::ErrorKind::NotFound => {
                        self.delete(&job).map(|()| Settle::Done)
                    }
                    Err(e) => Err(e),
                },
            };
            self.settle(job, tries, result, Stage::Parse);
        }
    }

    /// OCRs one page and hands it to the embed worker, or settles it here.
    fn ocr(&self, page: OcrPage, tx: &SyncSender<Work>) {
        let svc = &self.svc;
        let unblocks = self.lock().ocr_unblocks;
        let result = match pipeline::prepare_page(
            &svc.db,
            &svc.registry,
            page,
            &svc.chunker,
            svc.counter.as_ref(),
        ) {
            Ok(PreparedPage::Ready(parsed)) => {
                let mut st = self.lock();
                st.embedding += 1;
                self.changed(st);
                let _ = tx.send(Work::Page(parsed));
                return;
            }
            Ok(PreparedPage::Gone) => Ok(PageEnd::Done),
            Ok(PreparedPage::Unavailable) => Ok(PageEnd::Blocked(unblocks)),
            Err(e) => Err(e),
        };
        self.settle_page(page, result, Stage::Parse);
    }

    fn embed_loop(&self, rx: Receiver<Work>) {
        for work in rx {
            let mut st = self.lock();
            while st.embed_paused && !self.cancel.is_cancelled() {
                st = self.wake.wait(st).unwrap_or_else(|e| e.into_inner());
            }
            drop(st);
            let cancelled = self.cancel.is_cancelled();
            match work {
                Work::File(job, tries, parsed) => {
                    let result = match cancelled {
                        true => Ok(Settle::Dropped),
                        false => self.embed_and_commit(parsed),
                    };
                    self.settle(job, tries, result, Stage::Embed);
                }
                Work::Page(parsed) => {
                    let page = *parsed.page();
                    let result = match cancelled {
                        true => Ok(PageEnd::Dropped),
                        false => self.embed_and_finish(&parsed),
                    };
                    self.settle_page(page, result, Stage::Embed);
                }
                Work::Stale(batch) => {
                    let result = match cancelled {
                        true => Ok(()),
                        false => self.refresh(&batch),
                    };
                    self.settle_stale(result);
                }
            }
        }
    }

    fn embed_and_finish(&self, parsed: &ParsedPage) -> Result<PageEnd, PipelineError> {
        let embeddings = pipeline::embed_page(parsed, self.svc.embedder.as_ref())?;
        if self.cancel.is_cancelled() {
            return Ok(PageEnd::Dropped);
        }
        // False means the document was reindexed meanwhile, which queued its pages again.
        pipeline::finish_page(&self.svc.db, parsed, &embeddings)?;
        Ok(PageEnd::Done)
    }

    fn settle_page(&self, page: OcrPage, result: Result<PageEnd, PipelineError>, stage: Stage) {
        let retry = match &result {
            // PipelineError messages carry no paths or content.
            Err(e) if e.is_page_failure() => {
                tracing::warn!(
                    error = %e,
                    doc_id = page.doc_id.0,
                    page = page.page,
                    "OCR page failed; keeping its text layer"
                );
                pipeline::drop_page(&self.svc.db, &page)
                    .inspect_err(
                        |e| tracing::warn!(error = %e, "OCR page could not leave the queue"),
                    )
                    .is_err()
            }
            Err(e) => {
                tracing::warn!(
                    error = %e,
                    doc_id = page.doc_id.0,
                    page = page.page,
                    "OCR page not stored; it stays queued"
                );
                true
            }
            Ok(_) => false,
        };
        let mut st = self.lock();
        st.running -= 1;
        if stage == Stage::Embed {
            st.embedding -= 1;
        }
        st.ocr_running.remove(&(page.doc_id, page.page));
        if matches!(result, Ok(PageEnd::Blocked(since)) if since == st.ocr_unblocks) {
            st.ocr_blocked.insert(page.doc_id);
        }
        let attempts = st.ocr_retries.remove(&page).map_or(0, |r| r.attempts);
        if retry {
            let due = (attempts < MAX_RETRIES)
                .then(|| Instant::now() + self.retry_backoff * 2u32.pow(attempts));
            let attempts = attempts + 1;
            st.ocr_retries.insert(page, PageRetry { attempts, due });
        }
        st.ocr_maybe = !self.cancel.is_cancelled();
        // A model may have come in after the page was embedded without one.
        st.stale_maybe = st.ocr_maybe;
        self.changed(st);
    }

    fn refresh(&self, batch: &StaleVectors) -> Result<(), PipelineError> {
        let embeddings = pipeline::embed_stale(batch, self.svc.embedder.as_ref())?;
        if !self.cancel.is_cancelled() {
            // False means it moved again; the next look reads it under the newer name.
            self.svc.db.refresh_vectors(batch, &embeddings)?;
        }
        Ok(())
    }

    fn settle_stale(&self, result: Result<(), PipelineError>) {
        let mut st = self.lock();
        st.running -= 1;
        st.embedding -= 1;
        st.stale_running = false;
        st.stale_maybe = match result {
            Ok(()) => !self.cancel.is_cancelled(),
            Err(e) => {
                // Old-name vectors still find the document; try again after the next job.
                tracing::warn!(error = %e, "re-embedding a moved document failed");
                false
            }
        };
        self.changed(st);
    }

    fn embed_and_commit(&self, parsed: Parsed) -> Result<Settle, PipelineError> {
        let embeddings = pipeline::embed(&self.svc.db, &parsed, self.svc.embedder.as_ref())?;
        // The last check before the write; the commit itself is one transaction.
        if self.cancel.is_cancelled() {
            return Ok(Settle::Dropped);
        }
        let pages = parsed.ocr_pages();
        self.lock().stores += 1;
        let commit = pipeline::commit(&self.svc.db, parsed, &embeddings);
        let mut st = self.lock();
        st.stores += 1;
        if matches!(commit, Ok(Commit::Done(_))) {
            // Added before the job settles, so the progress never reads "up to date" between.
            st.ocr_pages = st.ocr_pages.saturating_add(pages);
        }
        drop(st);
        Ok(match commit? {
            Commit::Done(_) | Commit::Gone(_) | Commit::Unavailable => Settle::Done,
            Commit::Changed => Settle::Requeue,
        })
    }

    /// Counts a New or Reindex job out of `prepare`; a Delete waiting on it may run.
    fn prepared<T>(&self, result: T) -> T {
        let mut st = self.lock();
        st.preparing -= 1;
        self.changed(st);
        result
    }

    fn delete(&self, job: &IndexJob) -> Result<(), PipelineError> {
        // An unplugged drive looks like every file vanished; its documents must stay.
        if !job.root.exists() {
            return Ok(());
        }
        if let Some((doc, _)) = self.svc.db.document_state(job.folder_id, &job.rel_path)? {
            self.svc.db.delete_document(doc)?;
        }
        Ok(())
    }

    fn settle(
        &self,
        job: IndexJob,
        tries: Tries,
        result: Result<Settle, PipelineError>,
        stage: Stage,
    ) {
        let mut st = self.lock();
        st.running -= 1;
        if stage == Stage::Embed {
            st.embedding -= 1;
        }
        // The job may have moved a document whose pages wait, or queued new ones.
        if !self.cancel.is_cancelled() {
            st.unblock_pages();
        }
        // The job may have moved a document.
        st.stale_maybe = !self.cancel.is_cancelled();
        let key = job.key();
        let rerun = match st.slots.remove(&key) {
            Some(Slot::Running { rerun }) => rerun,
            _ => None,
        };
        let now = Instant::now();
        let changed = matches!(result, Ok(Settle::Requeue));
        let next = match result {
            Ok(Settle::Done) => {
                st.done += 1;
                None
            }
            Ok(Settle::Dropped) => None,
            Ok(Settle::Requeue) => Some(Entry {
                job: IndexJob {
                    reason: Reason::Reindex,
                    ..job
                },
                tries: Tries {
                    failed: 0,
                    changed: tries.changed + 1,
                },
                due: now + self.retry_backoff * 2u32.pow(tries.changed.min(MAX_CHANGED_DOUBLINGS)),
            }),
            Err(e) if tries.failed < MAX_RETRIES && e.is_retryable() => {
                // PipelineError messages carry no paths or content.
                tracing::warn!(error = %e, attempt = tries.failed + 1, "index job failed; retrying");
                Some(Entry {
                    job,
                    tries: Tries {
                        failed: tries.failed + 1,
                        ..tries
                    },
                    due: now + self.retry_backoff * 2u32.pow(tries.failed),
                })
            }
            Err(e) => {
                tracing::warn!(error = %e, "index job failed; giving up");
                st.failed += 1;
                None
            }
        };
        let next = match (rerun, next) {
            // The event of the change that ended this run; it must not cut the wait short.
            (Some(job), Some(e)) if changed && job.reason != Reason::Delete => {
                Some(Entry { job, ..e })
            }
            // A job submitted during the run is newer than any retry, so it replaces it.
            (Some(job), _) => Some(Entry {
                job,
                tries: Tries::default(),
                due: now,
            }),
            (None, next) => next,
        };
        if let Some(entry) = next {
            if !self.cancel.is_cancelled() {
                st.enqueue(key, entry);
            }
        }
        self.changed(st);
    }

    /// Counts the OCR queue, outside the state lock. False when a document was being stored: the
    /// count may or may not hold its pages, which the store adds itself, so it is not used.
    fn count_pages(&self) -> bool {
        let stores = self.lock().stores;
        if stores % 2 == 1 {
            return false;
        }
        match self.svc.db.count_ocr_pages() {
            Ok(n) => {
                let mut st = self.lock();
                if st.stores != stores {
                    return false;
                }
                st.ocr_pages = n;
            }
            Err(e) => tracing::warn!(error = %e, "OCR queue count failed"),
        }
        true
    }

    /// Blocks until something changed or a count is due, emits, then sleeps out the interval.
    fn progress_loop(&self, emit: impl Fn(IndexProgress)) {
        let mut counted = Instant::now();
        let mut recount = false;
        let mut last = None;
        loop {
            let mut st = self.lock();
            while !self.dirty.load(Ordering::Relaxed) && !self.cancel.is_cancelled() {
                let wait = PAGE_COUNT_INTERVAL.saturating_sub(counted.elapsed());
                st = match recount {
                    true if wait.is_zero() => break,
                    true => {
                        self.wake
                            .wait_timeout(st, wait)
                            .unwrap_or_else(|e| e.into_inner())
                            .0
                    }
                    false => self.wake.wait(st).unwrap_or_else(|e| e.into_inner()),
                };
            }
            let stop = self.cancel.is_cancelled();
            let changed = self.dirty.swap(false, Ordering::Relaxed);
            drop(st);
            recount |= changed;
            if recount && !stop && counted.elapsed() >= PAGE_COUNT_INTERVAL {
                recount = !self.count_pages();
                counted = Instant::now();
            }
            let progress = self.lock().progress();
            if changed || last != Some(progress) {
                emit(progress);
                last = Some(progress);
            }
            if stop {
                return;
            }
            std::thread::sleep(PROGRESS_INTERVAL);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ingest::chunker::CharApprox;
    use crate::ingest::error::{OcrError, ParseError};
    use crate::ingest::parser::{
        DocKind, DocMeta, Locator, PageInfo, PageOcr, ParsedDocument, Parser, TextUnit,
    };
    use crate::ingest::pipeline::register_folder;
    use crate::rag::embedder::FakeEmbedder;
    use crate::rag::error::RagError;
    use crate::security::paths::ScopedPath;
    use crate::storage::db::tests::temp_db;
    use crate::storage::documents::FailReason;

    const WAIT: Duration = Duration::from_secs(20);

    type Hook = Box<dyn FnOnce() + Send>;

    /// FakeEmbedder that counts calls and runs `hook` once, inside the first call.
    #[derive(Default)]
    struct HookEmbedder {
        calls: AtomicUsize,
        hook: Mutex<Option<Hook>>,
    }

    impl HookEmbedder {
        fn with(hook: impl FnOnce() + Send + 'static) -> Self {
            Self {
                hook: Mutex::new(Some(Box::new(hook))),
                ..Self::default()
            }
        }
    }

    impl Embedder for HookEmbedder {
        fn dim(&self) -> usize {
            FakeEmbedder.dim()
        }
        fn model_id(&self) -> &str {
            FakeEmbedder.model_id()
        }
        fn embed_passages(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, RagError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if let Some(hook) = self.hook.lock().unwrap().take() {
                hook();
            }
            FakeEmbedder.embed_passages(texts)
        }
        fn embed_query(&self, text: &str) -> Result<Vec<f32>, RagError> {
            FakeEmbedder.embed_query(text)
        }
    }

    struct Fixture {
        _db_dir: tempfile::TempDir,
        _dir: tempfile::TempDir,
        db: Arc<Db>,
        folder: i64,
        root: std::path::PathBuf,
    }

    fn fixture(files: &[(&str, &str)]) -> Fixture {
        let (db_dir, db) = temp_db();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Notes");
        std::fs::create_dir_all(&root).unwrap();
        for (name, body) in files {
            std::fs::write(root.join(name), body).unwrap();
        }
        let (folder, root) = register_folder(&db, &root).unwrap();
        Fixture {
            _db_dir: db_dir,
            _dir: dir,
            db: Arc::new(db),
            folder,
            root,
        }
    }

    fn start(
        f: &Fixture,
        embedder: Arc<dyn Embedder>,
        cancel: CancellationToken,
        emit: impl Fn(IndexProgress) + Send + 'static,
    ) -> IndexQueue {
        start_with_backoff(f, embedder, Duration::from_millis(1), cancel, emit)
    }

    fn start_with_backoff(
        f: &Fixture,
        embedder: Arc<dyn Embedder>,
        retry_backoff: Duration,
        cancel: CancellationToken,
        emit: impl Fn(IndexProgress) + Send + 'static,
    ) -> IndexQueue {
        let svc = Services {
            db: f.db.clone(),
            registry: ParserRegistry::new(),
            chunker: ChunkerConfig::default(),
            counter: Arc::new(CharApprox),
            embedder,
        };
        let cfg = QueueConfig {
            parse_workers: 4,
            retry_backoff,
        };
        IndexQueue::start(svc, cfg, cancel, emit).unwrap()
    }

    fn count(db: &Db, sql: &str) -> i64 {
        db.read(|c| c.query_row(sql, [], |r| r.get(0))).unwrap()
    }

    fn job(f: &Fixture, rel: &str, reason: Reason) -> IndexJob {
        IndexJob {
            folder_id: f.folder,
            root: f.root.as_path().into(),
            rel_path: rel.into(),
            reason,
        }
    }

    /// `FakeEmbedder` as a model that is installed later.
    struct Installed;

    impl Embedder for Installed {
        fn dim(&self) -> usize {
            FakeEmbedder.dim()
        }
        fn model_id(&self) -> &str {
            "installed"
        }
        fn embed_passages(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, RagError> {
            FakeEmbedder.embed_passages(texts)
        }
        fn embed_query(&self, text: &str) -> Result<Vec<f32>, RagError> {
            FakeEmbedder.embed_query(text)
        }
    }

    impl TokenCounter for Installed {
        fn count(&self, text: &str) -> usize {
            CharApprox.count(text)
        }
    }

    #[test]
    fn without_a_model_files_are_found_by_keyword_and_the_first_model_adds_the_vectors() {
        use crate::rag::embedder::EmbedderSlot;
        use crate::rag::hybrid::{NoopReranker, SearchMode, SearchService};
        use crate::storage::vector_store::SearchFilter;
        let f = fixture(&[("a.txt", "quarterly budget"), ("b.txt", "holiday plan")]);
        f.db.start_without_model().unwrap();
        let slot = Arc::new(EmbedderSlot::default());
        let q = start(&f, slot.clone(), CancellationToken::new(), |_| {});
        for n in ["a.txt", "b.txt"] {
            q.submit(job(&f, n, Reason::New));
        }
        assert!(
            q.wait_idle(WAIT),
            "chunks without a vector are not work yet"
        );
        let vectors = || count(&f.db, "SELECT count(*) FROM vec_chunks");
        assert_eq!(vectors(), 0);

        let service = SearchService::new(slot.clone(), Box::new(NoopReranker));
        let search = || {
            let all = SearchFilter::default();
            service
                .search(&f.db, "budget", SearchMode::Hybrid, &all, 10)
                .unwrap()
        };
        let r = search();
        assert!(r.keyword_only && !service.has_model());
        assert_eq!(r.hits.len(), 1);
        assert_eq!(r.hits[0].rel_path, "a.txt");

        f.db.sync_embedding_model("installed", FakeEmbedder.dim())
            .unwrap();
        slot.set(Installed);
        q.embedder_ready();
        assert!(q.wait_idle(WAIT));
        assert_eq!(vectors(), count(&f.db, "SELECT count(*) FROM chunks"));
        let reread = "SELECT count(*) FROM documents WHERE sha256 IS NULL";
        assert_eq!(count(&f.db, reread), 0, "no file is read again");
        let r = search();
        assert!(!r.keyword_only && service.has_model());
        assert_eq!(r.hits.len(), 2, "by meaning, every passage has a distance");
    }

    #[test]
    fn a_model_removed_and_another_installed_reads_every_file_again() {
        let f = fixture(&[("a.txt", "quarterly budget")]);
        let q = start(&f, Arc::new(FakeEmbedder), CancellationToken::new(), |_| {});
        f.db.sync_embedding_model("first", 384).unwrap();
        q.submit(job(&f, "a.txt", Reason::New));
        assert!(q.wait_idle(WAIT));
        f.db.start_without_model().unwrap();
        assert!(!f.db.sync_embedding_model("first", 384).unwrap());
        assert!(f.db.sync_embedding_model("second", 384).unwrap());
        let reread = "SELECT count(*) FROM documents WHERE sha256 IS NULL";
        assert_eq!(count(&f.db, reread), 1);
    }

    #[test]
    fn a_delete_waits_for_the_jobs_before_it_to_take_over_their_documents() {
        let names: Vec<String> = (0..40).map(|i| format!("f{i:02}.txt")).collect();
        let files: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), n.as_str())).collect();
        let f = fixture(&files);
        let embedder = Arc::new(HookEmbedder::default());
        let q = start(&f, embedder.clone(), CancellationToken::new(), |_| {});
        for n in &names {
            q.submit(job(&f, n, Reason::New));
        }
        assert!(q.wait_idle(WAIT));
        let ids = |prefix: &str| -> Vec<Option<DocId>> {
            names
                .iter()
                .map(|n| {
                    f.db.document_state(f.folder, &format!("{prefix}{n}"))
                        .unwrap()
                })
                .map(|r| r.map(|(d, _)| d))
                .collect()
        };
        let before = ids("");
        let calls = embedder.calls.load(Ordering::SeqCst);

        // As the watcher submits a batch of moves: every new path, then every old path's delete.
        // Each keeps its name, so its vectors stay fresh and any embed call is an index again.
        std::fs::create_dir(f.root.join("moved")).unwrap();
        for n in &names {
            std::fs::rename(f.root.join(n), f.root.join(format!("moved/{n}"))).unwrap();
        }
        for n in &names {
            q.submit(job(&f, &format!("moved/{n}"), Reason::Reindex));
        }
        for n in &names {
            q.submit(job(&f, n, Reason::Delete));
        }
        assert!(q.wait_idle(WAIT));
        assert_eq!(ids("moved/"), before);
        assert_eq!(embedder.calls.load(Ordering::SeqCst), calls);
    }

    #[test]
    fn indexes_100_files_and_throttles_progress() {
        let names: Vec<String> = (0..100).map(|i| format!("f{i:03}.txt")).collect();
        let files: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), "alpha beta")).collect();
        let f = fixture(&files);
        let emits = Arc::new(Mutex::new(Vec::new()));
        let sink = emits.clone();
        let started = Instant::now();
        let q = start(
            &f,
            Arc::new(FakeEmbedder),
            CancellationToken::new(),
            move |p| sink.lock().unwrap().push((Instant::now(), p)),
        );
        let plan = q.rescan(f.folder, &f.root).unwrap();
        assert_eq!(plan.new.len(), 100);
        assert!(q.wait_idle(WAIT));
        let elapsed = started.elapsed();
        assert_eq!(q.progress().done, 100);
        assert_eq!(
            count(
                &f.db,
                "SELECT count(*) FROM documents WHERE status = 'indexed'"
            ),
            100
        );
        assert_eq!(
            count(&f.db, "SELECT count(*) FROM chunks"),
            count(&f.db, "SELECT count(*) FROM vec_chunks")
        );

        std::thread::sleep(PROGRESS_INTERVAL * 2);
        let emits = emits.lock().unwrap();
        assert_eq!(
            emits.last().unwrap().1.done,
            100,
            "the final state is emitted"
        );
        for w in emits.windows(2) {
            assert!(w[1].0 - w[0].0 >= PROGRESS_INTERVAL - Duration::from_millis(5));
        }
        let secs = (elapsed + PROGRESS_INTERVAL * 2).as_secs_f64();
        assert!(emits.len() as f64 <= 4.0 * secs + 1.0);
        drop(emits);

        // A second scan finds nothing to do.
        let plan = q.rescan(f.folder, &f.root).unwrap();
        assert_eq!((plan.new.len(), plan.unchanged), (0, 100));
    }

    #[test]
    fn duplicate_jobs_merge_into_one() {
        let f = fixture(&[("a.txt", "alpha")]);
        let embedder = Arc::new(HookEmbedder::default());
        let q = start(&f, embedder.clone(), CancellationToken::new(), |_| {});
        q.pause();
        for reason in [Reason::New, Reason::Reindex, Reason::Delete, Reason::New] {
            q.submit(job(&f, "a.txt", reason));
        }
        assert_eq!(q.progress().queued, 1);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(q.progress().done, 0, "paused");
        q.resume();
        assert!(q.wait_idle(WAIT));
        assert_eq!(embedder.calls.load(Ordering::SeqCst), 1);
        assert_eq!(q.progress().done, 1);
        assert_eq!(count(&f.db, "SELECT count(*) FROM doc_versions"), 1);
    }

    /// One line per call; the second call waits until `release` sends.
    struct GatedOcr {
        calls: AtomicUsize,
        release: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
    }

    impl crate::ingest::ocr::OcrEngine for GatedOcr {
        fn recognize(
            &self,
            _: &image::RgbaImage,
            _: &[crate::ingest::ocr::OcrLang],
        ) -> Result<Vec<crate::ingest::ocr::OcrLine>, crate::ingest::error::OcrError> {
            let n = self.calls.fetch_add(1, Ordering::SeqCst);
            if n == 1 {
                if let Some(rx) = self.release.lock().unwrap().take() {
                    let _ = rx.recv();
                }
            }
            let word = ["saffron", "cobalt"][n.min(1)];
            Ok(vec![crate::ingest::ocr::OcrLine {
                text: format!("{word} ledger on a scanned page"),
                bbox: [0.1, 0.1, 0.9, 0.15],
            }])
        }
    }

    #[test]
    fn an_ocr_page_is_searchable_before_the_rest_of_its_document() {
        use crate::ingest::pdf::tests::{build, image_page, parser};
        use crate::storage::vector_store::SearchFilter;
        let gray = image::RgbaImage::from_pixel(200, 100, image::Rgba([180, 180, 180, 255]));
        let scan: &crate::ingest::pdf::tests::PageFn = &|_, p| image_page(p, &gray);
        let f = fixture(&[]);
        std::fs::write(f.root.join("scan.pdf"), build(&[scan, scan])).unwrap();
        let (release, rx) = std::sync::mpsc::channel();
        let ocr = Arc::new(GatedOcr {
            calls: AtomicUsize::new(0),
            release: Mutex::new(Some(rx)),
        });
        let svc = Services {
            db: f.db.clone(),
            registry: ParserRegistry::new()
                .with_parser(Some(crate::ingest::pdf::PDF_MAGIC), parser(ocr)),
            chunker: ChunkerConfig::default(),
            counter: Arc::new(CharApprox),
            embedder: Arc::new(FakeEmbedder),
        };
        let cfg = QueueConfig {
            parse_workers: 1,
            retry_backoff: Duration::from_millis(1),
        };
        let q = IndexQueue::start(svc, cfg, CancellationToken::new(), |_| {}).unwrap();
        q.rescan(f.folder, &f.root).unwrap();
        let hits = |w: &str| f.db.keyword(w, 10, &SearchFilter::default()).unwrap().len();
        let end = Instant::now() + WAIT;
        while hits("saffron") == 0 {
            assert!(Instant::now() < end, "page 1 never became searchable");
            std::thread::sleep(Duration::from_millis(10));
        }
        // Page 2 is inside OCR now, and still queued.
        assert_eq!(hits("cobalt"), 0);
        assert_eq!(
            count(&f.db, "SELECT count(*) FROM ocr_pages WHERE page = 2"),
            1
        );
        assert_eq!(count(&f.db, "SELECT needs_ocr FROM documents"), 1);

        release.send(()).unwrap();
        assert!(q.wait_idle(WAIT));
        assert_eq!(hits("cobalt"), 1);
        assert_eq!(count(&f.db, "SELECT count(*) FROM ocr_pages"), 0);
        assert_eq!(count(&f.db, "SELECT needs_ocr FROM documents"), 0);
        assert_eq!(count(&f.db, "SELECT page_count FROM documents"), 2);
        let order: Vec<(i64, i64, i64)> =
            f.db.read(|c| {
                c.prepare(
                    "SELECT chunk_index, page, start_offset FROM chunks ORDER BY chunk_index",
                )?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect()
            })
            .unwrap();
        assert_eq!(
            order.iter().map(|o| (o.0, o.1)).collect::<Vec<_>>(),
            [(0, 1), (1, 2)]
        );
        assert!(order[0].2 < order[1].2);
    }

    type PageHook = Box<dyn Fn(u32) -> Result<(), ParseError> + Send + Sync>;

    /// Reads "word n" files as n scanned pages whose OCR text is "word pageN". `hook` runs
    /// before each page is read.
    struct Scan {
        hook: PageHook,
        reads: Arc<AtomicUsize>,
    }

    impl Parser for Scan {
        fn supports(&self, ext: &str) -> bool {
            ext == "scan"
        }
        fn parse(&self, path: &ScopedPath) -> Result<ParsedDocument, ParseError> {
            let body = std::fs::read_to_string(path.as_path()).map_err(ParseError::Io)?;
            let pages = body.split_once(' ').unwrap().1.parse().unwrap();
            Ok(ParsedDocument {
                kind: DocKind::Pdf,
                units: Vec::new(),
                meta: DocMeta {
                    title: None,
                    created: None,
                    modified: None,
                },
                pages: (1..=pages)
                    .map(|number| PageInfo {
                        number,
                        needs_ocr: true,
                        has_tables: false,
                    })
                    .collect(),
            })
        }
        fn ocr_page(&self, path: &ScopedPath, page: u32) -> Result<PageOcr, ParseError> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            (self.hook)(page)?;
            let body = std::fs::read_to_string(path.as_path()).map_err(ParseError::Io)?;
            let word = body.split_once(' ').unwrap().0;
            Ok(PageOcr {
                unit: Some(TextUnit {
                    locator: Locator::Page(page),
                    text: format!("{word} page{page}"),
                    spans: Vec::new(),
                }),
                has_tables: false,
            })
        }
    }

    /// `FakeEmbedder` that fails `left` times on a passage that holds `text`.
    struct FailOn {
        text: &'static str,
        left: AtomicUsize,
    }

    impl FailOn {
        fn times(text: &'static str, left: usize) -> Arc<Self> {
            let left = AtomicUsize::new(left);
            Arc::new(Self { text, left })
        }
    }

    impl Embedder for FailOn {
        fn dim(&self) -> usize {
            FakeEmbedder.dim()
        }
        fn model_id(&self) -> &str {
            FakeEmbedder.model_id()
        }
        fn embed_passages(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, RagError> {
            let take = |n: usize| n.checked_sub(1);
            if texts.iter().any(|t| t.contains(self.text))
                && self
                    .left
                    .fetch_update(Ordering::SeqCst, Ordering::SeqCst, take)
                    .is_ok()
            {
                return Err(RagError::Tokenizer);
            }
            FakeEmbedder.embed_passages(texts)
        }
        fn embed_query(&self, text: &str) -> Result<Vec<f32>, RagError> {
            FakeEmbedder.embed_query(text)
        }
    }

    /// A registry with only `Scan`, and how many times a page was read.
    fn scans(
        hook: impl Fn(u32) -> Result<(), ParseError> + Send + Sync + 'static,
    ) -> (ParserRegistry, Arc<AtomicUsize>) {
        let reads = Arc::new(AtomicUsize::new(0));
        let scan = Scan {
            hook: Box::new(hook),
            reads: reads.clone(),
        };
        (ParserRegistry::new().with_parser(None, scan), reads)
    }

    /// A queue over `scans`, and its count of reads.
    fn start_scans(
        f: &Fixture,
        parse_workers: usize,
        embedder: Arc<dyn Embedder>,
        hook: impl Fn(u32) -> Result<(), ParseError> + Send + Sync + 'static,
    ) -> (IndexQueue, Arc<AtomicUsize>) {
        let (registry, reads) = scans(hook);
        let svc = Services {
            db: f.db.clone(),
            registry,
            chunker: ChunkerConfig::default(),
            counter: Arc::new(CharApprox),
            embedder,
        };
        let cfg = QueueConfig {
            parse_workers,
            retry_backoff: Duration::from_millis(1),
        };
        let q = IndexQueue::start(svc, cfg, CancellationToken::new(), |_| {}).unwrap();
        (q, reads)
    }

    /// (pages of `word` a search finds, pages still queued in the library)
    fn found_and_queued(f: &Fixture, word: &str) -> (usize, i64) {
        let all = crate::storage::vector_store::SearchFilter::default();
        (
            f.db.keyword(word, 50, &all).unwrap().len(),
            count(&f.db, "SELECT count(*) FROM ocr_pages"),
        )
    }

    #[test]
    fn a_scan_renamed_between_two_ocr_pages_keeps_every_page() {
        let f = fixture(&[("a.scan", "saffron 4")]);
        let (from, to) = (f.root.join("a.scan"), f.root.join("b.scan"));
        let (old, new) = (from.clone(), to.clone());
        let (q, _) = start_scans(&f, 1, Arc::new(FakeEmbedder), move |page| {
            if page == 2 && old.exists() {
                std::fs::rename(&old, &new).unwrap();
            }
            Ok(())
        });
        q.rescan(f.folder, &f.root).unwrap();
        assert!(q.wait_idle(WAIT), "pages of a missing file are not work");
        assert_eq!(found_and_queued(&f, "saffron"), (1, 3));

        // What the watcher submits once its batch closes.
        q.submit(job(&f, "b.scan", Reason::Reindex));
        q.submit(job(&f, "a.scan", Reason::Delete));
        assert!(q.wait_idle(WAIT));
        assert!(to.exists() && !from.exists());
        assert_eq!(found_and_queued(&f, "saffron"), (4, 0));
        assert_eq!(count(&f.db, "SELECT needs_ocr FROM documents"), 0);
    }

    #[test]
    fn a_page_that_missed_a_move_settled_before_it_runs_again() {
        let f = fixture(&[("a.scan", "saffron 2")]);
        let (entered_tx, entered) = std::sync::mpsc::channel();
        let (release, gate) = std::sync::mpsc::channel::<()>();
        let gate = Mutex::new(Some(gate));
        let (q, _) = start_scans(&f, 2, Arc::new(FakeEmbedder), move |page| {
            if page == 1 {
                if let Some(gate) = gate.lock().unwrap().take() {
                    entered_tx.send(()).unwrap();
                    gate.recv().unwrap();
                }
            }
            Ok(())
        });
        q.rescan(f.folder, &f.root).unwrap();
        entered.recv_timeout(WAIT).unwrap();
        let done = q.progress().done;
        std::fs::rename(f.root.join("a.scan"), f.root.join("b.scan")).unwrap();
        q.submit(job(&f, "b.scan", Reason::Reindex));
        let end = Instant::now() + WAIT;
        while q.progress().done == done {
            assert!(Instant::now() < end, "the move never settled");
            std::thread::sleep(Duration::from_millis(5));
        }
        // Page 1 now looks for the old path, after the job that could have unblocked it.
        release.send(()).unwrap();
        assert!(q.wait_idle(WAIT));
        assert_eq!(found_and_queued(&f, "saffron"), (2, 0));
    }

    #[test]
    fn pages_of_a_deleted_scan_wait_for_its_delete_and_hold_up_no_other() {
        // The shorter scan is first in the queue.
        let f = fixture(&[("a.scan", "saffron 4"), ("b.scan", "cobalt 6")]);
        let (registry, _) = scans(|_| Ok(()));
        for name in ["a.scan", "b.scan"] {
            let cfg = ChunkerConfig::default();
            let (root, e) = (f.root.as_path(), &FakeEmbedder);
            pipeline::process_file(&f.db, &registry, f.folder, root, name, &cfg, &CharApprox, e)
                .unwrap();
        }
        std::fs::remove_file(f.root.join("a.scan")).unwrap();
        let (q, reads) = start_scans(&f, 1, Arc::new(FakeEmbedder), |_| Ok(()));
        assert!(q.wait_idle(WAIT));
        assert_eq!(found_and_queued(&f, "cobalt"), (6, 4));
        assert_eq!(reads.load(Ordering::SeqCst), 6);

        q.submit(job(&f, "a.scan", Reason::Delete));
        assert!(q.wait_idle(WAIT));
        assert_eq!(found_and_queued(&f, "saffron"), (0, 0));
        assert_eq!(count(&f.db, "SELECT count(*) FROM documents"), 1);
    }

    #[test]
    fn a_page_whose_embedding_or_read_fails_once_is_tried_again() {
        let f = fixture(&[("a.scan", "saffron 3")]);
        let failed = std::sync::atomic::AtomicBool::new(false);
        let (q, _) = start_scans(&f, 1, FailOn::times("page1", 1), move |page| {
            if page == 2 && !failed.swap(true, Ordering::SeqCst) {
                return Err(ParseError::Io(std::io::ErrorKind::PermissionDenied.into()));
            }
            Ok(())
        });
        q.rescan(f.folder, &f.root).unwrap();
        assert!(q.wait_idle(WAIT));
        assert_eq!(found_and_queued(&f, "saffron"), (3, 0));
    }

    #[test]
    fn a_page_that_never_embeds_stays_queued_until_a_rescan_and_holds_up_no_other() {
        let f = fixture(&[("a.scan", "saffron 2"), ("b.scan", "cobalt 3")]);
        let embedder = FailOn::times("saffron page1", usize::MAX);
        let (q, reads) = start_scans(&f, 2, embedder.clone(), |_| Ok(()));
        q.rescan(f.folder, &f.root).unwrap();
        assert!(q.wait_idle(WAIT));
        assert_eq!(found_and_queued(&f, "cobalt"), (3, 1));
        assert_eq!(found_and_queued(&f, "saffron"), (1, 1));
        assert_eq!(
            reads.load(Ordering::SeqCst),
            4 + 4,
            "one try, three retries"
        );
        assert_eq!(count(&f.db, "SELECT sum(needs_ocr) FROM documents"), 1);

        embedder.left.store(0, Ordering::SeqCst);
        q.rescan(f.folder, &f.root).unwrap();
        assert!(q.wait_idle(WAIT));
        assert_eq!(found_and_queued(&f, "saffron"), (2, 0));
    }

    #[test]
    fn a_page_whose_ocr_fails_leaves_the_queue() {
        let f = fixture(&[("a.scan", "saffron 2")]);
        let (q, reads) = start_scans(&f, 1, Arc::new(FakeEmbedder), |page| match page {
            1 => Err(ParseError::Ocr(OcrError::Engine("test"))),
            _ => Ok(()),
        });
        q.rescan(f.folder, &f.root).unwrap();
        assert!(q.wait_idle(WAIT));
        assert_eq!(found_and_queued(&f, "saffron"), (1, 0));
        assert_eq!(reads.load(Ordering::SeqCst), 2);
        assert_eq!(count(&f.db, "SELECT needs_ocr FROM documents"), 0);
    }

    /// Waits for the once-a-second count to say `want`.
    fn wait_pages(q: &IndexQueue, want: u32) {
        let end = Instant::now() + WAIT;
        while q.progress().ocr_pages != want {
            assert!(
                Instant::now() < end,
                "{} pages, not {want}",
                q.progress().ocr_pages
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// A read hook that lets one page through for each message sent.
    fn gated() -> (
        std::sync::mpsc::Sender<()>,
        impl Fn(u32) -> Result<(), ParseError> + Send + Sync,
    ) {
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let rx = Mutex::new(rx);
        let hook = move |_| {
            let _ = rx.lock().unwrap().recv();
            Ok(())
        };
        (tx, hook)
    }

    fn wait_done(q: &IndexQueue, done: u32) {
        let end = Instant::now() + WAIT;
        while q.progress().done < done {
            assert!(Instant::now() < end, "files never finished");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn progress_counts_pages_apart_from_files_until_the_last_is_read() {
        let f = fixture(&[("a.scan", "saffron 3")]);
        let (release, hook) = gated();
        let (q, _) = start_scans(&f, 2, Arc::new(FakeEmbedder), hook);
        q.rescan(f.folder, &f.root).unwrap();
        wait_done(&q, 1);
        // Right after the file settles, before any count of the table.
        let p = q.progress();
        assert_eq!((p.queued, p.running, p.done, p.ocr_pages), (0, 0, 1, 3));

        release.send(()).unwrap();
        wait_pages(&q, 2);
        q.pause();
        let p = q.progress();
        assert_eq!((p.paused, p.running, p.ocr_pages), (true, 0, 2));
        q.resume();
        drop(release);
        assert!(q.wait_idle(WAIT));
        wait_pages(&q, 0);
    }

    #[test]
    fn counting_while_documents_are_stored_never_shows_more_pages_than_there_are() {
        let names: Vec<String> = (0..60).map(|i| format!("{i}.scan")).collect();
        let files: Vec<(&str, &str)> = names.iter().map(|n| (n.as_str(), "saffron 3")).collect();
        let f = fixture(&files);
        let (release, hook) = gated();
        let (q, _) = start_scans(&f, 2, Arc::new(FakeEmbedder), hook);
        q.rescan(f.folder, &f.root).unwrap();
        let mut most = 0;
        while q.progress().done < 60 {
            let _ = q.shared.count_pages();
            most = most.max(q.progress().ocr_pages);
        }
        wait_pages(&q, 180);
        // First, or a failed assert would leave the queue waiting for the hook.
        drop(release);
        assert!(most <= 180, "{most} pages shown, 180 in the library");
    }

    #[test]
    fn a_page_that_fails_ocr_leaves_the_count_and_one_that_never_embeds_stays() {
        let f = fixture(&[("a.scan", "saffron 3")]);
        let embedder = FailOn::times("page2", usize::MAX);
        let (q, _) = start_scans(&f, 1, embedder, |page| match page {
            1 => Err(ParseError::Ocr(OcrError::Engine("test"))),
            _ => Ok(()),
        });
        q.rescan(f.folder, &f.root).unwrap();
        assert!(q.wait_idle(WAIT));
        wait_pages(&q, 0);
        assert_eq!(q.progress().ocr_failed, 1, "set aside, not waiting");
        assert_eq!(found_and_queued(&f, "saffron"), (1, 1));

        f.db.delete_folder(f.folder).unwrap();
        q.recount_pages();
        let end = Instant::now() + WAIT;
        while q.progress().ocr_failed != 0 {
            assert!(
                Instant::now() < end,
                "a removed page still counts as failed"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn pages_set_aside_are_read_when_the_user_asks() {
        let f = fixture(&[("a.scan", "saffron 3")]);
        // The first try and three retries fail.
        let embedder = FailOn::times("page2", 1 + MAX_RETRIES as usize);
        let (q, _) = start_scans(&f, 1, embedder, |_| Ok(()));
        q.rescan(f.folder, &f.root).unwrap();
        assert!(q.wait_idle(WAIT));
        wait_pages(&q, 0);
        assert_eq!(q.progress().ocr_failed, 1);

        q.retry_pages();
        assert_eq!(q.progress().ocr_failed, 0);
        assert!(q.wait_idle(WAIT));
        wait_pages(&q, 0);
        assert_eq!(q.progress().ocr_failed, 0);
        assert_eq!(found_and_queued(&f, "saffron"), (3, 0));
    }

    #[test]
    fn a_restart_counts_the_pages_left_and_deletes_and_reindexing_change_the_count() {
        let f = fixture(&[
            ("a.scan", "saffron 4"),
            ("b.scan", "cobalt 6"),
            ("c.scan", "umber 5"),
        ]);
        let (registry, _) = scans(|_| Ok(()));
        for name in ["a.scan", "b.scan", "c.scan"] {
            let cfg = ChunkerConfig::default();
            let (root, e) = (f.root.as_path(), &FakeEmbedder);
            pipeline::process_file(&f.db, &registry, f.folder, root, name, &cfg, &CharApprox, e)
                .unwrap();
        }
        let (release, hook) = gated();
        let (q, reads) = start_scans(&f, 1, Arc::new(FakeEmbedder), hook);
        assert_eq!(q.progress().ocr_pages, 15, "counted before the first event");

        // One worker is free for files while the other holds a page.
        while reads.load(Ordering::SeqCst) == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
        q.pause();
        release.send(()).unwrap();
        wait_pages(&q, 14);
        std::fs::remove_file(f.root.join("c.scan")).unwrap();
        std::fs::write(f.root.join("b.scan"), "cobalt 2").unwrap();
        // The worker holds nothing now, so both files run before the next page.
        q.submit(job(&f, "c.scan", Reason::Delete));
        q.submit(job(&f, "b.scan", Reason::Reindex));
        q.resume();
        wait_pages(&q, 3 + 2);

        f.db.delete_folder(f.folder).unwrap();
        q.recount_pages();
        wait_pages(&q, 0);
        drop(release);
    }

    fn failures(f: &Fixture) -> Vec<(String, FailReason)> {
        let failed = f.db.failed_documents(f.folder).unwrap();
        failed.into_iter().map(|d| (d.rel_path, d.reason)).collect()
    }

    /// Panics on a text that holds "boom", as a failed string slice would, quoting the text.
    fn panics_on_boom() -> Arc<EachEmbed<impl Fn(&[&str]) + Send + Sync>> {
        Arc::new(EachEmbed {
            calls: AtomicUsize::new(0),
            on_embed: |texts: &[&str]| {
                if let Some(t) = texts.iter().find(|t| t.contains("boom")) {
                    panic!("{t}");
                }
            },
        })
    }

    #[test]
    fn a_panic_in_a_parser_fails_that_file_and_the_queue_goes_on() {
        let f = fixture(&[("a.scan", "saffron 1"), ("b.scan", "cobalt 1")]);
        let (q, _) = start_scans(&f, 1, Arc::new(FakeEmbedder), |_| Ok(()));
        q.rescan(f.folder, &f.root).unwrap();
        assert!(q.wait_idle(WAIT));

        // `Scan` panics on a file without a page count. The delete waits for that job.
        std::fs::write(f.root.join("a.scan"), "broken").unwrap();
        std::fs::remove_file(f.root.join("b.scan")).unwrap();
        q.rescan(f.folder, &f.root).unwrap();
        assert!(q.wait_idle(WAIT));
        assert_eq!(found_and_queued(&f, "cobalt"), (0, 0));
        assert_eq!(found_and_queued(&f, "saffron"), (1, 0), "old text is kept");
        let crashed = [("a.scan".to_owned(), FailReason::Crashed)];
        assert_eq!(failures(&f), crashed);
        let p = q.progress();
        assert_eq!((p.queued, p.running, p.failed), (0, 0, 1));

        // The same content is not read again, and the error stays.
        q.rescan(f.folder, &f.root).unwrap();
        q.submit(job(&f, "a.scan", Reason::Reindex));
        assert!(q.wait_idle(WAIT));
        assert_eq!(q.progress().failed, 1);
        assert_eq!(failures(&f), crashed);

        std::fs::write(f.root.join("a.scan"), "indigo 2").unwrap();
        q.rescan(f.folder, &f.root).unwrap();
        assert!(q.wait_idle(WAIT));
        assert_eq!(found_and_queued(&f, "indigo"), (2, 0));
        assert_eq!(failures(&f), []);
    }

    #[test]
    fn a_panic_in_the_embedder_fails_that_file_and_the_queue_goes_on() {
        let f = fixture(&[("a.txt", "boom"), ("b.txt", "beta")]);
        let embedder = panics_on_boom();
        let q = start(&f, embedder.clone(), CancellationToken::new(), |_| {});
        q.rescan(f.folder, &f.root).unwrap();
        assert!(q.wait_idle(WAIT));
        assert_eq!(failures(&f), [("a.txt".to_owned(), FailReason::Crashed)]);
        let p = q.progress();
        assert_eq!((p.queued, p.running, p.done, p.failed), (0, 0, 1, 1));
        let calls = embedder.calls.load(Ordering::SeqCst);
        q.rescan(f.folder, &f.root).unwrap();
        assert!(q.wait_idle(WAIT));
        assert_eq!(embedder.calls.load(Ordering::SeqCst), calls, "not again");

        // A moved file is embedded again under its new name.
        std::fs::rename(f.root.join("b.txt"), f.root.join("boom.txt")).unwrap();
        q.rescan(f.folder, &f.root).unwrap();
        assert!(q.wait_idle(WAIT));
        assert_eq!(q.progress().running, 0);
        std::fs::write(f.root.join("c.txt"), "gamma").unwrap();
        q.rescan(f.folder, &f.root).unwrap();
        assert!(q.wait_idle(WAIT));
        assert_eq!(found_and_queued(&f, "beta").0, 1);
        assert_eq!(found_and_queued(&f, "gamma").0, 1);
    }

    #[test]
    fn a_page_that_panics_leaves_the_queue_and_the_others_go_on() {
        let f = fixture(&[("a.scan", "saffron 2"), ("b.scan", "boom 1")]);
        let (q, reads) = start_scans(&f, 1, panics_on_boom(), |page| match page {
            2 => panic!("the text of page 2"),
            _ => Ok(()),
        });
        q.rescan(f.folder, &f.root).unwrap();
        assert!(q.wait_idle(WAIT));
        assert_eq!(found_and_queued(&f, "saffron"), (1, 0));
        assert_eq!(found_and_queued(&f, "boom"), (0, 0));
        assert_eq!(reads.load(Ordering::SeqCst), 3);
        let p = q.progress();
        assert_eq!((p.queued, p.running, p.phase), (0, 0, None));
    }

    #[test]
    fn a_page_the_database_cannot_settle_stays_queued_without_a_loop() {
        let f = fixture(&[("a.scan", "saffron 2")]);
        // Stands in for a full disk: neither the text nor the drop can be written.
        let full = "CREATE TRIGGER full BEFORE DELETE ON ocr_pages
                    BEGIN SELECT RAISE(ABORT, 'full'); END";
        f.db.write(|c| c.execute_batch(full)).unwrap();
        let (q, reads) = start_scans(&f, 1, Arc::new(FakeEmbedder), |page| match page {
            1 => Err(ParseError::Ocr(OcrError::Engine("test"))),
            _ => Ok(()),
        });
        q.rescan(f.folder, &f.root).unwrap();
        assert!(q.wait_idle(WAIT));
        assert_eq!(found_and_queued(&f, "saffron"), (0, 2));
        assert_eq!(reads.load(Ordering::SeqCst), 2 * 4);

        f.db.write(|c| c.execute_batch("DROP TRIGGER full"))
            .unwrap();
        q.rescan(f.folder, &f.root).unwrap();
        assert!(q.wait_idle(WAIT));
        assert_eq!(found_and_queued(&f, "saffron"), (1, 0));
    }

    #[test]
    fn index_folder_once_leaves_a_page_that_did_not_embed_for_the_next_run() {
        let f = fixture(&[("a.scan", "saffron 2")]);
        let (registry, _) = scans(|_| Ok(()));
        let embedder = FailOn::times("page1", 1);
        let run = || {
            let cfg = ChunkerConfig::default();
            let e = embedder.as_ref();
            pipeline::index_folder_once(&f.db, &registry, &f.root, &cfg, &CharApprox, e).unwrap()
        };
        run();
        assert_eq!(found_and_queued(&f, "saffron"), (1, 1));
        run();
        assert_eq!(found_and_queued(&f, "saffron"), (2, 0));
    }

    #[test]
    fn cancel_never_commits_the_document_in_flight() {
        let f = fixture(&[("a.txt", "alpha beta")]);
        let cancel = CancellationToken::new();
        let token = cancel.clone();
        let q = start(
            &f,
            Arc::new(HookEmbedder::with(move || token.cancel())),
            cancel,
            |_| {},
        );
        q.submit(job(&f, "a.txt", Reason::New));
        assert!(q.wait_idle(WAIT));
        assert_eq!(q.progress().done, 0);
        assert_eq!(count(&f.db, "SELECT count(*) FROM chunks"), 0);
        assert_eq!(count(&f.db, "SELECT count(*) FROM vec_chunks"), 0);
        assert_eq!(count(&f.db, "SELECT count(*) FROM doc_versions"), 0);
        assert_eq!(
            count(
                &f.db,
                "SELECT count(*) FROM documents WHERE sha256 IS NOT NULL"
            ),
            0
        );
        // A cancelled queue takes no new work.
        q.submit(job(&f, "a.txt", Reason::New));
        assert_eq!(q.progress().queued, 0);
    }

    #[test]
    fn a_file_overwritten_during_indexing_is_reindexed() {
        let f = fixture(&[("a.txt", "alpha beta")]);
        let path = f.root.join("a.txt");
        let hook = move || std::fs::write(&path, "gamma delta epsilon").unwrap();
        let embedder = Arc::new(HookEmbedder::with(hook));
        let q = start(&f, embedder.clone(), CancellationToken::new(), |_| {});
        q.submit(job(&f, "a.txt", Reason::New));
        assert!(q.wait_idle(WAIT));
        assert_eq!(embedder.calls.load(Ordering::SeqCst), 2);
        // The stale parse was dropped, so only the new content was ever committed.
        assert_eq!(count(&f.db, "SELECT count(*) FROM doc_versions"), 1);
        let text: String =
            f.db.read(|c| c.query_row("SELECT text FROM chunks", [], |r| r.get(0)))
                .unwrap();
        assert!(text.contains("gamma"));
    }

    /// `FakeEmbedder` that runs `on_embed` in every call and counts the calls.
    struct EachEmbed<F> {
        calls: AtomicUsize,
        on_embed: F,
    }

    impl<F: Fn(&[&str]) + Send + Sync> Embedder for EachEmbed<F> {
        fn dim(&self) -> usize {
            FakeEmbedder.dim()
        }
        fn model_id(&self) -> &str {
            FakeEmbedder.model_id()
        }
        fn embed_passages(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, RagError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            (self.on_embed)(texts);
            FakeEmbedder.embed_passages(texts)
        }
        fn embed_query(&self, text: &str) -> Result<Vec<f32>, RagError> {
            FakeEmbedder.embed_query(text)
        }
    }

    /// A queue over `a.txt`, which grows by a word in every embed until the flag is cleared. The
    /// watcher's event for each write comes while the file is still being embedded.
    fn start_busy(
        f: &Fixture,
        backoff: Duration,
    ) -> (Arc<IndexQueue>, Arc<AtomicBool>, impl Fn() -> usize) {
        use std::io::Write;
        let busy = Arc::new(AtomicBool::new(true));
        let queue = Arc::new(std::sync::OnceLock::<Weak<IndexQueue>>::new());
        let (flag, q, path) = (busy.clone(), queue.clone(), f.root.join("a.txt"));
        let event = job(f, "a.txt", Reason::Reindex);
        let embedder = Arc::new(EachEmbed {
            calls: AtomicUsize::new(0),
            on_embed: move |_: &[&str]| {
                if flag.load(Ordering::SeqCst) {
                    let mut log = std::fs::File::options().append(true).open(&path).unwrap();
                    log.write_all(b" more").unwrap();
                    q.get()
                        .and_then(Weak::upgrade)
                        .unwrap()
                        .submit(event.clone());
                }
            },
        });
        let e = embedder.clone();
        let q = start_with_backoff(f, embedder, backoff, CancellationToken::new(), |_| {});
        let q = Arc::new(q);
        let _ = queue.set(Arc::downgrade(&q));
        (q, busy, move || e.calls.load(Ordering::SeqCst))
    }

    #[test]
    fn a_file_that_keeps_changing_backs_off_and_is_indexed_once_quiet() {
        let f = fixture(&[("a.txt", "alpha"), ("b.txt", "beta")]);
        let first = start(&f, Arc::new(FakeEmbedder), CancellationToken::new(), |_| {});
        first.submit(job(&f, "a.txt", Reason::New));
        assert!(first.wait_idle(WAIT));
        drop(first);
        std::fs::write(f.root.join("a.txt"), "alpha again").unwrap();

        let (q, busy, embeds) = start_busy(&f, Duration::from_millis(10));
        q.submit(job(&f, "a.txt", Reason::Reindex));
        assert!(!q.wait_idle(Duration::from_secs(1)), "still to be indexed");
        // Waits of 10, 20, 40, ... ms: the eighth embed starts after 1.27 s.
        assert!(embeds() <= 7, "{} embeds in a second", embeds());
        assert_eq!(q.progress().queued + q.progress().running, 1);
        assert_eq!((q.progress().done, q.progress().failed), (0, 0));
        let stored = || -> String {
            f.db.read(|c| {
                c.query_row(
                    "SELECT c.text FROM chunks c JOIN documents d ON d.id = c.doc_id
                     WHERE d.rel_path = 'a.txt'",
                    [],
                    |r| r.get(0),
                )
            })
            .unwrap()
        };
        assert_eq!(stored(), "alpha", "the old text is found until then");

        busy.store(false, Ordering::SeqCst);
        // Other files do not wait for it.
        q.submit(job(&f, "b.txt", Reason::New));
        assert!(q.wait_idle(WAIT));
        assert_eq!(q.progress().done, 2);
        let text = std::fs::read_to_string(f.root.join("a.txt")).unwrap();
        assert_eq!(stored(), text);
        assert!(q.rescan(f.folder, &f.root).unwrap().reindex.is_empty());
    }

    #[test]
    fn a_deleted_file_does_not_wait_out_its_backoff() {
        let f = fixture(&[("a.txt", "alpha")]);
        let (q, _busy, embeds) = start_busy(&f, Duration::from_secs(3600));
        q.submit(job(&f, "a.txt", Reason::New));
        assert!(!q.wait_idle(Duration::from_millis(500)));
        assert_eq!(embeds(), 1);
        std::fs::remove_file(f.root.join("a.txt")).unwrap();
        q.submit(job(&f, "a.txt", Reason::Delete));
        assert!(q.wait_idle(WAIT));
        assert_eq!(count(&f.db, "SELECT count(*) FROM documents"), 0);
    }

    #[test]
    fn a_file_deleted_during_indexing_is_removed() {
        let f = fixture(&[("a.txt", "alpha beta")]);
        let path = f.root.join("a.txt");
        let hook = move || std::fs::remove_file(&path).unwrap();
        let q = start(
            &f,
            Arc::new(HookEmbedder::with(hook)),
            CancellationToken::new(),
            |_| {},
        );
        q.submit(job(&f, "a.txt", Reason::New));
        assert!(q.wait_idle(WAIT));
        assert_eq!(count(&f.db, "SELECT count(*) FROM documents"), 0);
        assert_eq!(count(&f.db, "SELECT count(*) FROM chunks"), 0);
    }

    #[test]
    fn a_root_unplugged_during_indexing_keeps_the_document() {
        let f = fixture(&[("a.txt", "alpha beta")]);
        let first = start(&f, Arc::new(FakeEmbedder), CancellationToken::new(), |_| {});
        first.rescan(f.folder, &f.root).unwrap();
        assert!(first.wait_idle(WAIT));
        drop(first);
        std::fs::write(f.root.join("a.txt"), "gamma delta").unwrap();
        let (root, gone) = (f.root.clone(), f.root.with_file_name("Unplugged"));
        let hook = move || std::fs::rename(&root, &gone).unwrap();
        let q = start(
            &f,
            Arc::new(HookEmbedder::with(hook)),
            CancellationToken::new(),
            |_| {},
        );
        q.submit(job(&f, "a.txt", Reason::Reindex));
        assert!(q.wait_idle(WAIT));
        assert_eq!(count(&f.db, "SELECT count(*) FROM documents"), 1);
        assert_eq!(count(&f.db, "SELECT count(*) FROM chunks"), 1);
    }

    #[test]
    fn deleted_files_are_removed_on_rescan() {
        let f = fixture(&[("a.txt", "alpha"), ("b.txt", "beta")]);
        let q = start(&f, Arc::new(FakeEmbedder), CancellationToken::new(), |_| {});
        q.rescan(f.folder, &f.root).unwrap();
        assert!(q.wait_idle(WAIT));
        std::fs::remove_file(f.root.join("a.txt")).unwrap();
        assert_eq!(q.rescan(f.folder, &f.root).unwrap().delete, ["a.txt"]);
        assert!(q.wait_idle(WAIT));
        assert_eq!(count(&f.db, "SELECT count(*) FROM documents"), 1);
    }

    struct FailEmbedder(AtomicUsize);

    impl Embedder for FailEmbedder {
        fn dim(&self) -> usize {
            FakeEmbedder.dim()
        }
        fn model_id(&self) -> &str {
            "fail"
        }
        fn embed_passages(&self, _: &[&str]) -> Result<Vec<Vec<f32>>, RagError> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Err(RagError::Tokenizer)
        }
        fn embed_query(&self, _: &str) -> Result<Vec<f32>, RagError> {
            Err(RagError::Tokenizer)
        }
    }

    #[test]
    fn a_corrupt_file_fails_once_without_retries() {
        struct Corrupt(Arc<AtomicUsize>);
        impl crate::ingest::parser::Parser for Corrupt {
            fn supports(&self, ext: &str) -> bool {
                ext == "bad"
            }
            fn parse(
                &self,
                _: &crate::security::paths::ScopedPath,
            ) -> Result<crate::ingest::parser::ParsedDocument, crate::ingest::error::ParseError>
            {
                self.0.fetch_add(1, Ordering::SeqCst);
                Err(crate::ingest::error::ParseError::Corrupt("test"))
            }
        }
        let f = fixture(&[("a.bad", "x")]);
        let parses = Arc::new(AtomicUsize::new(0));
        let svc = Services {
            db: f.db.clone(),
            registry: ParserRegistry::new().with_parser(None, Corrupt(parses.clone())),
            chunker: ChunkerConfig::default(),
            counter: Arc::new(CharApprox),
            embedder: Arc::new(FakeEmbedder),
        };
        let cfg = QueueConfig {
            parse_workers: 2,
            retry_backoff: Duration::from_millis(1),
        };
        let q = IndexQueue::start(svc, cfg, CancellationToken::new(), |_| {}).unwrap();
        q.submit(job(&f, "a.bad", Reason::New));
        assert!(q.wait_idle(WAIT));
        assert_eq!(parses.load(Ordering::SeqCst), 1);
        assert_eq!((q.progress().done, q.progress().failed), (0, 1));
        assert_eq!(
            count(
                &f.db,
                "SELECT count(*) FROM documents WHERE status = 'error' AND error_code = 'corrupted'"
            ),
            1
        );
    }

    #[test]
    fn failures_store_an_error_code_and_retry_three_times() {
        let f = fixture(&[("a.txt", "alpha")]);
        let embedder = Arc::new(FailEmbedder(AtomicUsize::new(0)));
        let q = start(&f, embedder.clone(), CancellationToken::new(), |_| {});
        q.submit(job(&f, "a.txt", Reason::New));
        assert!(q.wait_idle(WAIT));
        assert_eq!(
            embedder.0.load(Ordering::SeqCst),
            4,
            "one try and three retries"
        );
        assert_eq!((q.progress().done, q.progress().failed), (0, 1));
        assert_eq!(
            count(
                &f.db,
                "SELECT count(*) FROM documents WHERE status = 'error' AND error_code = 'embed_failed'"
            ),
            1
        );
        assert_eq!(count(&f.db, "SELECT count(*) FROM chunks"), 0);
    }

    #[test]
    fn a_delete_under_a_missing_root_deletes_nothing() {
        let f = fixture(&[("a.txt", "alpha")]);
        let q = start(&f, Arc::new(FakeEmbedder), CancellationToken::new(), |_| {});
        q.rescan(f.folder, &f.root).unwrap();
        assert!(q.wait_idle(WAIT));
        // What an unplugged drive looks like: the root itself is gone.
        let unplugged = IndexJob {
            root: f.root.join("missing").as_path().into(),
            ..job(&f, "a.txt", Reason::Delete)
        };
        q.submit(unplugged.clone());
        q.submit(IndexJob {
            reason: Reason::Reindex,
            ..unplugged
        });
        assert!(q.wait_idle(WAIT));
        assert_eq!(count(&f.db, "SELECT count(*) FROM documents"), 1);
        assert_eq!(count(&f.db, "SELECT count(*) FROM chunks"), 1);
    }

    #[test]
    fn a_reindex_of_a_vanished_file_deletes_its_document() {
        let f = fixture(&[("a.txt", "alpha")]);
        let q = start(&f, Arc::new(FakeEmbedder), CancellationToken::new(), |_| {});
        q.rescan(f.folder, &f.root).unwrap();
        assert!(q.wait_idle(WAIT));
        std::fs::remove_file(f.root.join("a.txt")).unwrap();

        q.submit(job(&f, "a.txt", Reason::Reindex));
        assert!(q.wait_idle(WAIT));

        assert_eq!(count(&f.db, "SELECT count(*) FROM documents"), 0);
        assert_eq!(q.progress().failed, 0);
    }

    #[test]
    fn forget_folder_drops_only_that_folders_jobs() {
        let f = fixture(&[("a.txt", "alpha")]);
        let other = tempfile::tempdir().unwrap();
        let (other, other_root) = register_folder(&f.db, other.path()).unwrap();
        let q = start(&f, Arc::new(FakeEmbedder), CancellationToken::new(), |_| {});
        q.pause();
        q.submit(job(&f, "a.txt", Reason::New));
        q.submit(job(&f, "b.txt", Reason::New));
        q.submit(IndexJob {
            folder_id: other,
            root: other_root.as_path().into(),
            rel_path: "c.txt".into(),
            reason: Reason::New,
        });
        assert_eq!(q.progress().queued, 3);
        q.forget_folder(f.folder);
        assert_eq!(q.progress().queued, 1);
    }

    #[test]
    fn an_outside_cancel_wakes_idle_threads() {
        let f = fixture(&[]);
        let cancel = CancellationToken::new();
        let q = start(&f, Arc::new(FakeEmbedder), cancel.clone(), |_| {});
        assert!(q.wait_idle(WAIT));
        cancel.cancel();
        let end = Instant::now() + Duration::from_secs(2);
        while !q.threads.iter().all(JoinHandle::is_finished) {
            assert!(Instant::now() < end, "threads still blocked after cancel");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn a_zero_budget_holds_work_until_raised() {
        let f = fixture(&[("a.txt", "alpha")]);
        let q = start(&f, Arc::new(FakeEmbedder), CancellationToken::new(), |_| {});
        q.set_concurrency(0);
        assert_eq!(q.budget().get(), 0);
        q.submit(job(&f, "a.txt", Reason::New));
        assert!(!q.wait_idle(Duration::from_millis(200)));
        q.set_concurrency(usize::MAX);
        assert_eq!(q.budget().get(), q.budget().max());
        assert!(q.wait_idle(WAIT));
        assert_eq!(q.progress().done, 1);
    }

    #[test]
    fn embedding_off_parses_but_holds_the_embedder() {
        let f = fixture(&[("a.txt", "alpha"), ("b.txt", "beta")]);
        let embedder = Arc::new(HookEmbedder::default());
        let q = start(&f, embedder.clone(), CancellationToken::new(), |_| {});
        q.set_embedding(false);
        q.rescan(f.folder, &f.root).unwrap();
        assert!(!q.wait_idle(Duration::from_millis(300)));
        assert_eq!(embedder.calls.load(Ordering::SeqCst), 0);
        assert_eq!(q.progress().running, 2, "both parsed, waiting to embed");
        assert_eq!(q.progress().phase, Some(IndexPhase::AddingToSearch));
        q.set_embedding(true);
        assert!(q.wait_idle(WAIT));
        assert_eq!(q.progress().done, 2);
        assert_eq!(q.progress().phase, None);
    }

    #[test]
    fn phase_is_reading_while_any_running_job_is_unparsed() {
        let st = |running, embedding| State {
            running,
            embedding,
            ..State::default()
        };
        assert_eq!(st(0, 0).progress().phase, None);
        assert_eq!(st(3, 1).progress().phase, Some(IndexPhase::Reading));
        assert_eq!(st(2, 2).progress().phase, Some(IndexPhase::AddingToSearch));
    }

    #[test]
    fn cancel_wakes_an_embedder_held_by_embedding_off() {
        let f = fixture(&[("a.txt", "alpha")]);
        let q = start(&f, Arc::new(FakeEmbedder), CancellationToken::new(), |_| {});
        q.set_embedding(false);
        q.submit(job(&f, "a.txt", Reason::New));
        assert!(!q.wait_idle(Duration::from_millis(200)));
        // Drop cancels and joins every thread; a missed wake hangs here.
        drop(q);
        assert_eq!(count(&f.db, "SELECT count(*) FROM chunks"), 0);
    }
}
