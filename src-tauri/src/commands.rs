// SPDX-License-Identifier: GPL-3.0-or-later
//! IPC entry points. Order inside each command: service call, then AppError mapping.
//! Which window may call which command is decided by `capabilities/*.json` (Tauri ACL).

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, Runtime, State};

use tauri_plugin_dialog::DialogExt;
use tokio_util::sync::CancellationToken;

use crate::appearance::{Accent, Appearance, TextSize, Theme};
use crate::brand;
use crate::desktop::{self, ShortcutError};
use crate::error::{AppError, ErrorCode};
use crate::ingest::error::{ParseError, WatchError};
use crate::ingest::queue::{IndexJob, IndexProgress, IndexQueue, Reason};
use crate::ingest::scanner::{invalid_exclude_line, EXCLUDES_SETTING};
use crate::ingest::scheduler::{self, ScheduleSettings, ScheduleStatus, Scheduler};
use crate::ingest::source::{self, SourceView, ViewKind};
use crate::ingest::watcher::{self, AddedFolder, FolderWatcher};
use crate::net;
use crate::rag::compare::{self, CompareResult};
use crate::rag::conversation::{self, Sessions, Turn};
use crate::rag::error::{ModelError, PackError, RagError};
use crate::rag::hybrid::{self, CopyText, Grounding, SearchHit, SearchResults, SearchService};
use crate::rag::models::{self, ImportedFile, ModelInfo, ModelKind, ModelManager};
use crate::rag::pack::{self, Pack, PackItem};
use crate::rag::query_parser;
use crate::rag::query_parser::{FilterChip, FilterSuggestion};
use crate::rag::related::{self, RelatedDoc};
use crate::rag::revisions;
use crate::rag::suggested::{self, SuggestedDoc};
use crate::rag::synthesizer::{self, Answer, AnswerSentence, AnswerStatus, EvidenceLevel};
use crate::security::error::SecurityError;
use crate::security::paths::ScopedPath;
use crate::security::pii_guard::{self, MaskStyle, PiiKind};
use crate::sponsor::{self, SponsorLink};
use crate::storage::db::{ChunkId, Db, DocId};
use crate::storage::documents::{
    now, ChunkSource, DocFile, FailedDocument, FolderInfo, SkipCount, SkipReason,
};
use crate::storage::favorites::FavoriteDoc;
use crate::storage::history::{ChangeKind, DocChange, Snapshot};
use crate::storage::open_history::RecentDoc;
use crate::storage::vector_store::{ExpandedContext, SearchFilter};
use crate::update::{self, error::UpdateError, AvailableUpdate};

// Quick-search window set.

/// How long a search waits for an installed model that is still loading at startup.
const MODEL_LOAD_WAIT: Duration = Duration::from_secs(30);

/// `ready()` once it is Some, polling while `pending()` holds, up to `limit`.
fn wait_while<T>(
    pending: impl Fn() -> bool,
    limit: Duration,
    mut ready: impl FnMut() -> Option<T>,
) -> Option<T> {
    let start = Instant::now();
    loop {
        if let Some(t) = ready() {
            return Some(t);
        }
        if !pending() || start.elapsed() >= limit {
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

const DEFAULT_LIMIT: u32 = 10;
const MAX_LIMIT: u32 = 50;

/// The hits of search `search_id` after its deeper rerank, on `hybrid::RERANKED_EVENT`.
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct RerankedEvent {
    pub search_id: u32,
    pub hits: Vec<SearchHit>,
}

/// Returns as soon as a typed search does. With `search_id`, the window's number for this
/// search, a deeper rerank runs on and sends `RerankedEvent` to the same window; the next
/// search or `cancel_rerank` stops it.
#[tauri::command]
pub async fn search<R: Runtime>(
    app: AppHandle<R>,
    window: tauri::WebviewWindow<R>,
    query: String,
    limit: Option<u32>,
    utc_offset_minutes: Option<i32>,
    search_id: Option<u32>,
) -> Result<SearchResults, AppError> {
    let limit = limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT) as usize;
    // Each search means the user is typing; the indexer yields while they do.
    if let Some(s) = app.try_state::<Arc<Scheduler>>() {
        s.searched();
    }
    let task = app.clone();
    let (results, refinement) = tauri::async_runtime::spawn_blocking(move || {
        let Parsed {
            service,
            db,
            query: parsed,
            filter,
        } = parse_query(&task, &query, utc_offset_minutes, false)?;
        let (mut results, refinement) = match filter {
            Some(filter) => service
                .search_typed(&db, &parsed.text, &filter, limit)
                .map(|(results, r)| (results, Some(r)))
                .map_err(search_error)?,
            None => (SearchResults::default(), None),
        };
        results.filters = parsed.filters;
        if !parsed.text.trim().is_empty() {
            if let Err(e) = db.increment_search_count() {
                tracing::warn!(error = %e, "search count not saved");
            }
        }
        Ok::<_, AppError>((results, refinement))
    })
    .await
    .map_err(|_| AppError::internal("search task failed"))??;
    if let (Some(search_id), Some(refinement)) = (search_id, refinement) {
        tauri::async_runtime::spawn_blocking(move || {
            let (Some(service), Some(db)) =
                (app.try_state::<SearchService>(), app.try_state::<Arc<Db>>())
            else {
                return;
            };
            match service.refine(&db, refinement) {
                Ok(Some(hits)) => {
                    let event = RerankedEvent { search_id, hits };
                    let _ = app.emit_to(window.label(), hybrid::RERANKED_EVENT, event);
                }
                Ok(None) => {}
                Err(e) => tracing::warn!(error = %e, "deep rerank failed; keeping the shown order"),
            }
        });
    }
    Ok(results)
}

/// Stops the deeper rerank of the last search. The next search would stop it too, but a keystroke
/// comes 200 ms sooner, so the pair being scored ends before that search needs the processor.
#[tauri::command]
pub fn cancel_rerank<R: Runtime>(app: AppHandle<R>) {
    if let Some(service) = app.try_state::<SearchService>() {
        service.stop_reranks();
    }
}

/// `SearchService::ground` with the query's operators applied; also returns the query without
/// them. Blocks: waits for the reranker and for an embedding model still loading.
fn ground<R: Runtime>(
    app: &AppHandle<R>,
    query: &str,
    utc_offset_minutes: Option<i32>,
    anyway: bool,
    cancel: &CancellationToken,
) -> Result<(Grounding, String), AppError> {
    let Parsed {
        service,
        db,
        query: parsed,
        filter,
    } = parse_query(app, query, utc_offset_minutes, true)?;
    let mut g = match filter {
        Some(filter) => service
            .ground(
                &db,
                &parsed.text,
                &filter,
                DEFAULT_LIMIT as usize,
                anyway,
                cancel,
            )
            .map_err(|e| match e {
                RagError::Cancelled => answer_error(e),
                e => search_error(e),
            })?,
        None => Grounding {
            results: SearchResults::default(),
            sources: Vec::new(),
            evidence: EvidenceLevel::None,
        },
    };
    g.results.filters = parsed.filters;
    Ok((g, parsed.text))
}

/// What a search needs: the service, the DB, the parsed query, and its filter (None when an
/// operator matches nothing).
struct Parsed<'a> {
    service: State<'a, SearchService>,
    db: State<'a, Arc<Db>>,
    query: query_parser::ParsedQuery,
    filter: Option<SearchFilter>,
}

/// Blocks: waits for an embedding model that is still loading. `needs_model`: fail without one
/// instead of searching by keyword only. Answers do, since the evidence gate reads vector scores.
fn parse_query<'a, R: Runtime>(
    app: &'a AppHandle<R>,
    query: &str,
    utc_offset_minutes: Option<i32>,
    needs_model: bool,
) -> Result<Parsed<'a>, AppError> {
    let loading = || {
        app.try_state::<ModelManager>()
            .is_some_and(|m| m.embedder_load_claimed())
    };
    let service = wait_while(loading, MODEL_LOAD_WAIT, || {
        app.try_state::<SearchService>()
            .filter(|s| !needs_model || s.has_model())
    })
    .ok_or_else(AppError::model_missing)?;
    let db = app
        .try_state::<Arc<Db>>()
        .ok_or_else(|| AppError::internal("storage is not open"))?;
    let parsed = query_parser::parse(query);
    let folders = db
        .folders()
        .map_err(|_| AppError::internal("folders could not be read"))?;
    let read_failed = |_| AppError::internal("change history could not be read");
    let changed = match parsed.changed_since(&db.snapshots().map_err(read_failed)?, unix_now()) {
        Some(since) => Some(
            db.changes_since(since, None)
                .map_err(read_failed)?
                .into_iter()
                .filter(|c| c.kind != ChangeKind::Deleted)
                .map(|c| c.doc_id)
                .collect(),
        ),
        None => None,
    };
    let filter = parsed
        .filter(&folders, utc_offset_minutes.unwrap_or(0))
        .map(|f| SearchFilter { docs: changed, ..f });
    Ok(Parsed {
        service,
        db,
        query: parsed,
        filter,
    })
}

fn search_error(e: RagError) -> AppError {
    // RagError messages are fixed and carry no query text.
    tracing::warn!(error = %e, "search failed");
    AppError {
        code: ErrorCode::SearchFailed,
        message: "search failed".into(),
    }
}

/// What `query` finds in each of `doc_ids` (2–5, no repeats), or in the top 3–5 documents
/// when None, side by side. `filter` holds the filter chips' tokens (`folder:x ext:pdf`), parsed
/// like a search's. Summaries and difference notes come only when the answer model is installed,
/// and for a document with `Weak` evidence only with `summarize_anyway`. `ask_id` comes from the
/// same count as the window's questions, and `cancel_ask` stops either.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn compare<R: Runtime>(
    app: AppHandle<R>,
    webview: tauri::Webview<R>,
    asks: State<'_, Asks>,
    ask_id: u32,
    query: String,
    doc_ids: Option<Vec<i64>>,
    filter: Option<String>,
    utc_offset_minutes: Option<i32>,
    summarize_anyway: bool,
) -> Result<CompareResult, AppError> {
    if let Some(ids) = &doc_ids {
        let unique: std::collections::HashSet<_> = ids.iter().collect();
        if !(compare::MIN_DOCS..=compare::MAX_DOCS).contains(&ids.len())
            || unique.len() != ids.len()
        {
            return Err(AppError {
                code: ErrorCode::CompareDocsInvalid,
                message: "compare needs 2 to 5 different documents".into(),
            });
        }
    }
    let cancel = asks.start(webview.label(), ask_id);
    let scheduler = app.try_state::<Arc<Scheduler>>().map(|s| s.inner().clone());
    if let Some(s) = &scheduler {
        s.set_answering(true);
    }
    let result = tauri::async_runtime::spawn_blocking(move || {
        let full = format!("{} {query}", filter.unwrap_or_default());
        let Parsed {
            service,
            db,
            query: parsed,
            filter,
        } = parse_query(&app, &full, utc_offset_minutes, true)?;
        // An operator that matches nothing leaves every document nothing to match.
        let filter = filter.unwrap_or(SearchFilter {
            docs: Some(Vec::new()),
            ..SearchFilter::default()
        });
        let llm = match (app.try_state::<ModelManager>(), app.try_state::<Asks>()) {
            (Some(m), Some(asks)) if crate::active_llm(&m, &db).is_some() => {
                Some(asks.llm(&m, &db)?)
            }
            _ => None,
        };
        compare::compare(
            &service,
            &db,
            &parsed.text,
            doc_ids.as_deref(),
            &filter,
            llm.as_deref().map(|l| l as &dyn synthesizer::Llm),
            summarize_anyway,
            &cancel,
        )
        .map_err(|e| match e {
            RagError::DocumentGone => source_not_found(),
            RagError::Llm | RagError::Cancelled => answer_error(e),
            e => search_error(e),
        })
    })
    .await;
    if asks.end(webview.label(), ask_id) {
        if let Some(s) = &scheduler {
            s.set_answering(false);
        }
    }
    result.map_err(|_| AppError::internal("compare task failed"))?
}

/// The answer model, created on the first question that needs it and again after the user picks
/// another, and the running question with the label of the window that asked it. A compare counts
/// as a question here. One question runs at a time; a new one cancels the last.
#[derive(Default)]
pub struct Asks {
    llm: Mutex<Option<Arc<synthesizer::Llama>>>,
    running: Mutex<Option<(String, u32, CancellationToken)>>,
}

impl Asks {
    fn llm(&self, models: &ModelManager, db: &Db) -> Result<Arc<synthesizer::Llama>, AppError> {
        let id = crate::active_llm(models, db).ok_or_else(AppError::llm_missing)?;
        let mut llm = self.llm.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(l) = llm.as_ref().filter(|l| l.id() == id) {
            return Ok(l.clone());
        }
        // A question still running keeps the model it started with until it ends.
        let l = synthesizer::Llama::new(models.dir(), id)
            .map(Arc::new)
            .map_err(|_| AppError::llm_missing())?;
        *llm = Some(l.clone());
        Ok(l)
    }

    /// Registers window `label`'s question `id` and cancels the one running. Two questions'
    /// threads can start in either order, so a question older than the same window's running one
    /// is cancelled instead. Each window numbers its own questions.
    fn start(&self, label: &str, id: u32) -> CancellationToken {
        let token = CancellationToken::new();
        let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        match running.as_ref() {
            Some((l, r, _)) if l == label && *r > id => token.cancel(),
            _ => {
                if let Some((_, _, old)) = running.replace((label.to_owned(), id, token.clone())) {
                    old.cancel();
                }
            }
        }
        token
    }

    /// True when no newer question took over, so nothing is running now.
    fn end(&self, label: &str, id: u32) -> bool {
        let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        let last = running
            .as_ref()
            .is_some_and(|(l, r, _)| l == label && *r == id);
        if last {
            *running = None;
        }
        last
    }

    /// True if window `label`'s question `id` was running.
    fn cancel(&self, label: &str, id: u32) -> bool {
        let running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        match running.as_ref() {
            Some((l, r, token)) if l == label && *r == id => {
                token.cancel();
                true
            }
            _ => false,
        }
    }

    /// Cancels window `label`'s question, if one is running.
    pub fn cancel_window(&self, label: &str) {
        let running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, _, token)) = running.as_ref().filter(|(l, _, _)| l == label) {
            token.cancel();
        }
    }
}

/// The search results question `ask_id` is answered from, on `synthesizer::RESULTS_EVENT` to the
/// window that asked, sent before the model runs. Every cited chunk has a hit here.
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct AnswerResultsEvent {
    pub ask_id: u32,
    pub results: SearchResults,
    /// The standalone query a follow-up was rewritten to and searched; None when not rewritten.
    pub searched: Option<String>,
}

/// A sentence of question `ask_id`'s answer that passed the citation check, on
/// `synthesizer::SENTENCE_EVENT` to the window that asked, while the model still writes. It is
/// provisional: the answer `ask` returns replaces it and may lack it (ADR-086).
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct AnswerSentenceEvent {
    pub ask_id: u32,
    pub sentence: AnswerSentence,
}

/// Which turn of an Ask tab conversation a question is. Turn 0 starts session `session_id`;
/// turn n follows the n answered before it.
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct AskTurn {
    pub session_id: String,
    pub turn: u32,
}

/// What `ask_turn` searched: the parsed question text, its sources, and their evidence.
struct Searched {
    text: String,
    sources: Vec<synthesizer::Source>,
    evidence: EvidenceLevel,
}

/// Answers `question`. With `history`, the question is first rewritten into a standalone query,
/// and `search` gets that text and `true`; otherwise the question and `false`. Checked sentences
/// go to `on_sentence` as the model writes them.
fn ask_turn(
    llm: &dyn synthesizer::Llm,
    history: &[Turn],
    question: &str,
    summarize_anyway: bool,
    cancel: &CancellationToken,
    search: impl FnOnce(&str, bool) -> Result<Searched, AppError>,
    on_sentence: &mut dyn FnMut(&AnswerSentence),
) -> Result<Answer, AppError> {
    let s = if history.is_empty() {
        search(question, false)?
    } else {
        // Filters and quoted phrases are the user's constraints, so they skip the model: it
        // rewrites only the free text and may drop anything else.
        let parsed = query_parser::parse(question);
        let rewritten = synthesizer::standalone_query(llm, history, &parsed.text, cancel)
            .map_err(answer_error)?;
        let q = parsed
            .filters
            .iter()
            .map(ToString::to_string)
            .chain(parsed.phrases.iter().map(|p| format!("\"{p}\"")))
            .chain([rewritten])
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        search(&q, q != question)?
    };
    synthesizer::answer(
        llm,
        &s.text,
        &s.sources,
        s.evidence,
        summarize_anyway,
        synthesizer::ANSWER_TOKENS,
        cancel,
        on_sentence,
    )
    .map_err(answer_error)
}

/// Answers `query` from its top search hits with the local answer model. The results go out on
/// `answer://results` to the asking window first, then each sentence that passes the citation
/// check on `answer://sentence`, provisional; the checked answer, returned once the model stops,
/// replaces them and may withdraw some (ADR-086). With `turn`, the question is part of an Ask
/// tab conversation, kept in memory only. Questions, rewrites, and answers are never stored or
/// logged.
#[tauri::command]
pub async fn ask<R: Runtime>(
    app: AppHandle<R>,
    webview: tauri::Webview<R>,
    ask_id: u32,
    query: String,
    utc_offset_minutes: Option<i32>,
    summarize_anyway: bool,
    turn: Option<AskTurn>,
) -> Result<Answer, AppError> {
    let label = webview.label().to_owned();
    tauri::async_runtime::spawn_blocking(move || {
        let (Some(models), Some(asks), Some(db), Some(sessions)) = (
            app.try_state::<ModelManager>(),
            app.try_state::<Asks>(),
            app.try_state::<Arc<Db>>(),
            app.try_state::<Sessions>(),
        ) else {
            return Err(AppError::internal("app is not ready"));
        };
        let llm = asks.llm(&models, &db)?;
        let history = match &turn {
            Some(t) => sessions
                .history(&label, &t.session_id, t.turn, Instant::now())
                .map_err(session_error)?,
            None => Vec::new(),
        };
        let cancel = asks.start(&label, ask_id);
        let scheduler = app.try_state::<Arc<Scheduler>>();
        if let Some(s) = &scheduler {
            s.set_answering(true);
        }
        let mut hits = Vec::new();
        let mut r = ask_turn(
            llm.as_ref(),
            &history,
            &query,
            summarize_anyway,
            &cancel,
            |searched, rewritten| {
                let (g, text) = ground(
                    &app,
                    searched,
                    utc_offset_minutes,
                    summarize_anyway,
                    &cancel,
                )?;
                let searched = rewritten.then(|| searched.to_owned());
                hits.clone_from(&g.results.hits);
                let _ = app.emit_to(
                    label.as_str(),
                    synthesizer::RESULTS_EVENT,
                    AnswerResultsEvent {
                        ask_id,
                        results: g.results,
                        searched,
                    },
                );
                Ok(Searched {
                    text,
                    sources: g.sources,
                    evidence: g.evidence,
                })
            },
            &mut |sentence| {
                let _ = app.emit_to(
                    label.as_str(),
                    synthesizer::SENTENCE_EVENT,
                    AnswerSentenceEvent {
                        ask_id,
                        sentence: sentence.clone(),
                    },
                );
            },
        );
        if let Ok(answer) = &mut r {
            match revisions::version_values(&db, &hits, &answer.sentences) {
                Ok(values) => answer.version_values = values,
                // The answer stands without the note.
                Err(e) => tracing::warn!(error = %e, "comparing versions failed"),
            }
        }
        if asks.end(&label, ask_id) {
            if let Some(s) = &scheduler {
                s.set_answering(false);
            }
        }
        if let (Ok(answer), Some(t)) = (&r, turn) {
            if answer.status != AnswerStatus::WeakEvidence {
                let text: Vec<&str> = answer.sentences.iter().map(|s| s.text.as_str()).collect();
                let recorded = Turn {
                    question: query,
                    answer: text.join(" "),
                };
                sessions.record(&label, &t.session_id, t.turn, recorded, Instant::now());
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(conversation::IDLE + Duration::from_secs(1)).await;
                    if let Some(s) = app.try_state::<Sessions>() {
                        s.purge_expired(Instant::now());
                    }
                });
            }
        }
        r
    })
    .await
    .map_err(|_| AppError::internal("answer task failed"))?
}

fn session_error(e: RagError) -> AppError {
    match e {
        RagError::SessionEnded => AppError {
            code: ErrorCode::AskSessionEnded,
            message: e.to_string(),
        },
        e => answer_error(e),
    }
}

fn answer_error(e: RagError) -> AppError {
    let code = match e {
        RagError::Cancelled => ErrorCode::AnswerCancelled,
        _ => {
            // RagError messages are fixed and carry no query or document text.
            tracing::warn!(error = %e, "answer failed");
            ErrorCode::AnswerFailed
        }
    };
    AppError {
        code,
        message: e.to_string(),
    }
}

/// True if this window's question or compare `ask_id` was running.
#[tauri::command]
pub fn cancel_ask<R: Runtime>(
    webview: tauri::Webview<R>,
    ask_id: u32,
    asks: State<'_, Asks>,
) -> bool {
    asks.cancel(webview.label(), ask_id)
}

/// Forgets this window's Ask conversation `session_id` (New Chat).
#[tauri::command]
pub fn end_ask_session<R: Runtime>(
    webview: tauri::Webview<R>,
    session_id: String,
    sessions: State<'_, Sessions>,
) {
    sessions.end(webview.label(), &session_id);
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum OpenMode {
    /// In the file type's default app.
    Open,
    /// Selected in Finder.
    Reveal,
    /// In the library window's viewer, at the chunk.
    InApp,
}

impl OpenMode {
    /// Whether the open history keeps it: Reveal shows the file without opening it.
    fn opens(self) -> bool {
        !matches!(self, Self::Reveal)
    }
}

/// What the library's viewer opens: a chunk, and the query's terms to mark in it.
// No Debug, because the terms come from a query.
#[derive(Clone, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct ViewerRequest {
    #[cfg_attr(test, ts(type = "number"))]
    pub chunk_id: i64,
    pub terms: Vec<String>,
}

/// Must match `VIEWER_EVENT` in src/windows/library/MainWindow.tsx.
const VIEWER_EVENT: &str = "viewer://open";

/// Opens the file behind a search hit. The webview passes only the chunk id; the path comes
/// from the DB and is checked again by `ScopedPath`, so a row pointing outside its folder is
/// rejected. A missing file is queued for reindexing, which drops its document.
/// `InApp` shows the library window and sends it a `ViewerRequest` with `terms`. A document that
/// opened goes into the open history, and with `query`, the search text its hit was opened from,
/// into the search history if that is on; `terms` go into neither.
#[tauri::command]
pub async fn open_source<R: Runtime>(
    app: AppHandle<R>,
    chunk_id: i64,
    mode: OpenMode,
    terms: Option<Vec<String>>,
    query: Option<String>,
) -> Result<(), AppError> {
    tauri::async_runtime::spawn_blocking(move || {
        let db = app
            .try_state::<Arc<Db>>()
            .ok_or_else(|| AppError::internal("storage is not open"))?;
        show_source(&app, &db, chunk_id, mode, terms)?;
        if mode.opens() {
            if let Err(e) = db.record_open(ChunkId(chunk_id), now()) {
                tracing::warn!(chunk_id, error = %e, "open not recorded");
            }
            if let Some(query) = query {
                if let Err(e) = db.record_query_open(&query, ChunkId(chunk_id), now()) {
                    tracing::warn!(chunk_id, error = %e, "search not recorded");
                }
            }
        }
        Ok(())
    })
    .await
    .map_err(|_| AppError::internal("open source task failed"))?
}

fn show_source<R: Runtime>(
    app: &AppHandle<R>,
    db: &Db,
    chunk_id: i64,
    mode: OpenMode,
    terms: Option<Vec<String>>,
) -> Result<(), AppError> {
    let file = db
        .chunk_file(ChunkId(chunk_id))
        .map_err(|_| AppError::internal("source could not be read"))?
        .ok_or_else(source_not_found)?;
    let path = scoped_source(app, chunk_id, &file)?;
    if let OpenMode::InApp = mode {
        desktop::show_main(app);
        let request = ViewerRequest {
            chunk_id,
            terms: terms.unwrap_or_default(),
        };
        return app
            .emit_to(desktop::MAIN, VIEWER_EVENT, request)
            .map_err(|_| AppError::internal("viewer could not be opened"));
    }
    let mut open = Command::new("/usr/bin/open");
    if let OpenMode::Reveal = mode {
        open.arg("-R");
    }
    // The path is canonical and absolute, so `open` cannot read it as a flag.
    let ok = open.arg(path.as_path()).status().is_ok_and(|s| s.success());
    if ok {
        Ok(())
    } else {
        Err(AppError::internal("source could not be opened"))
    }
}

/// `file` checked against its folder. A missing file is queued for reindexing.
fn scoped_source<R: Runtime>(
    app: &AppHandle<R>,
    chunk_id: i64,
    file: &DocFile,
) -> Result<ScopedPath, AppError> {
    match ScopedPath::new(Path::new(&file.root), Path::new(&file.rel_path)) {
        Ok(path) => Ok(path),
        Err(SecurityError::Unresolvable(e)) if e.kind() == std::io::ErrorKind::NotFound => {
            if let Some(queue) = app.try_state::<Arc<IndexQueue>>() {
                queue.submit(IndexJob {
                    folder_id: file.folder_id,
                    root: Path::new(&file.root).into(),
                    rel_path: file.rel_path.clone(),
                    reason: Reason::Reindex,
                });
            }
            Err(source_not_found())
        }
        Err(e) => {
            tracing::warn!(chunk_id, error = %e, "source rejected");
            Err(source_not_found())
        }
    }
}

/// The chunk's place in its file and the file's checked path.
fn chunk_source<R: Runtime>(
    app: &AppHandle<R>,
    chunk_id: i64,
) -> Result<(ScopedPath, ChunkSource), AppError> {
    let db = app
        .try_state::<Arc<Db>>()
        .ok_or_else(|| AppError::internal("storage is not open"))?;
    let src = db
        .chunk_source(ChunkId(chunk_id))
        .map_err(|_| AppError::internal("source could not be read"))?
        .ok_or_else(source_not_found)?;
    Ok((scoped_source(app, chunk_id, &src.file)?, src))
}

fn source_error(e: ParseError) -> AppError {
    match e {
        ParseError::TooLarge => AppError {
            code: ErrorCode::SourceTooLarge,
            message: "source file is too large to show".into(),
        },
        ParseError::Io(e) if e.kind() == std::io::ErrorKind::NotFound => source_not_found(),
        _ => AppError::internal("source could not be read"),
    }
}

/// Where the viewer shows a chunk. Text files are read and parsed again here.
#[tauri::command]
pub async fn source_view<R: Runtime>(
    app: AppHandle<R>,
    chunk_id: i64,
) -> Result<SourceView, AppError> {
    tauri::async_runtime::spawn_blocking(move || {
        let (path, src) = chunk_source(&app, chunk_id)?;
        source::view(&path, &src).map_err(source_error)
    })
    .await
    .map_err(|_| AppError::internal("source view task failed"))?
}

/// The bytes of a PDF or image result, for the viewer to draw. The path comes from the DB and
/// is checked by `ScopedPath`, never from the webview, and the asset protocol stays closed.
#[tauri::command]
pub async fn read_source_bytes<R: Runtime>(
    app: AppHandle<R>,
    chunk_id: i64,
) -> Result<tauri::ipc::Response, AppError> {
    tauri::async_runtime::spawn_blocking(move || {
        let (path, src) = chunk_source(&app, chunk_id)?;
        if source::kind_of(&src.ext) == ViewKind::Text {
            return Err(AppError::internal("source is not a PDF or image"));
        }
        source::read_bytes(&path)
            .map(tauri::ipc::Response::new)
            .map_err(source_error)
    })
    .await
    .map_err(|_| AppError::internal("source read task failed"))?
}

/// What a copy puts on the clipboard. A citation is built from the chunk in Rust; an answer's
/// sentences come from the webview (Rust keeps no answers), and only their citations are rebuilt.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum CopySource {
    /// `[file name, p.X] "excerpt"`; with `before` or `after` set, the hit with that much
    /// context, uncut.
    Citation {
        #[cfg_attr(test, ts(type = "number"))]
        chunk_id: i64,
        before: u32,
        after: u32,
    },
    /// Each sentence followed by its citations.
    Answer { sentences: Vec<AnswerSentence> },
    /// Each hit's citation on its own line, numbered `[1]`.. in this order (Compare's copy).
    Citations {
        #[cfg_attr(test, ts(type = "number[]"))]
        chunk_ids: Vec<i64>,
    },
}

/// One PII finding, as UTF-16 `[start, end)` in the preview's text.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct PiiSpan {
    pub kind: PiiKind,
    pub start: u32,
    pub end: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct CopyPreview {
    pub text: String,
    pub matches: Vec<PiiSpan>,
    /// Settings › Privacy › Warn before copying sensitive details.
    pub warn: bool,
}

fn copy_text(db: &Db, source: &CopySource) -> Result<CopyText, AppError> {
    let read_failed = |_| AppError::internal("source could not be read");
    match source {
        CopySource::Citation {
            chunk_id,
            before,
            after,
        } => {
            let id = ChunkId(*chunk_id);
            let detail = db
                .chunk_details(&[id])
                .map_err(read_failed)?
                .remove(&id)
                .ok_or_else(source_not_found)?;
            if *before == 0 && *after == 0 {
                return Ok(hybrid::citation(&detail));
            }
            let ctx = db
                .expand_context(id, *before, *after)
                .map_err(read_failed)?
                .ok_or_else(source_not_found)?;
            Ok(hybrid::context_citation(&detail, &ctx))
        }
        CopySource::Answer { sentences } => {
            let ids: Vec<ChunkId> = sentences
                .iter()
                .flat_map(|s| s.citations.iter().map(|&id| ChunkId(id)))
                .collect();
            let details = db.chunk_details(&ids).map_err(read_failed)?;
            // Rule 7 holds on the clipboard too: a sentence whose sources are all gone or
            // disabled, or that the webview sent uncited, is never copied.
            let cited = |s: &AnswerSentence| {
                s.citations
                    .iter()
                    .any(|&id| details.contains_key(&ChunkId(id)))
            };
            if !sentences.iter().all(cited) {
                return Err(source_not_found());
            }
            Ok(hybrid::answer_citation(sentences, &details))
        }
        CopySource::Citations { chunk_ids } => {
            let ids: Vec<ChunkId> = chunk_ids.iter().map(|&id| ChunkId(id)).collect();
            let details = db.chunk_details(&ids).map_err(read_failed)?;
            // Every citation or none, so the numbers never shift against the ones on screen.
            let shown = ids
                .iter()
                .map(|id| details.get(id))
                .collect::<Option<Vec<_>>>()
                .filter(|d| !d.is_empty())
                .ok_or_else(source_not_found)?;
            Ok(hybrid::numbered_citations(&shown))
        }
    }
}

/// The text a copy would put on the clipboard and the PII found in its excerpts, for the
/// preview that asks what to mask.
#[tauri::command]
pub async fn preview_copy<R: Runtime>(
    app: AppHandle<R>,
    source: CopySource,
) -> Result<CopyPreview, AppError> {
    tauri::async_runtime::spawn_blocking(move || {
        let db = app
            .try_state::<Arc<Db>>()
            .ok_or_else(|| AppError::internal("storage is not open"))?;
        let copy = copy_text(&db, &source)?;
        let utf16 = |byte: usize| copy.text[..byte].encode_utf16().count() as u32;
        let matches = copy
            .scan()
            .map_err(|_| AppError::internal("sensitive details could not be checked"))?
            .into_iter()
            .map(|m| PiiSpan {
                kind: m.kind,
                start: utf16(m.range.start),
                end: utf16(m.range.end),
            })
            .collect();
        Ok(CopyPreview {
            matches,
            warn: !flag(&db, PII_WARNING_OFF_SETTING),
            text: copy.text,
        })
    })
    .await
    .map_err(|_| AppError::internal("copy preview task failed"))?
}

/// Builds the text again from `source`, masks every PII kind not in `keep` when `masked`, and
/// puts it on the clipboard. Returns how many details were masked.
#[tauri::command]
pub async fn commit_copy<R: Runtime>(
    app: AppHandle<R>,
    source: CopySource,
    masked: bool,
    keep: Vec<PiiKind>,
) -> Result<u32, AppError> {
    tauri::async_runtime::spawn_blocking(move || {
        let db = app
            .try_state::<Arc<Db>>()
            .ok_or_else(|| AppError::internal("storage is not open"))?;
        let copy = copy_text(&db, &source)?;
        let mut found = copy
            .scan()
            .map_err(|_| AppError::internal("sensitive details could not be checked"))?;
        found.retain(|m| masked && !keep.contains(&m.kind));
        let text = pii_guard::mask(&copy.text, &found, MaskStyle::Label);
        pbcopy(&text).map_err(|_| AppError {
            code: ErrorCode::ClipboardFailed,
            message: "citation could not be copied".into(),
        })?;
        Ok(found.len() as u32)
    })
    .await
    .map_err(|_| AppError::internal("copy task failed"))?
}

/// Up to `k` documents related to `doc_id` (8 by default, 50 at most), best first, for the
/// library's Related documents panel.
#[tauri::command]
pub async fn related_docs<R: Runtime>(
    app: AppHandle<R>,
    doc_id: i64,
    k: Option<u32>,
) -> Result<Vec<RelatedDoc>, AppError> {
    let k = k.map_or(related::DEFAULT_K, |k| {
        (k as usize).clamp(1, related::MAX_K)
    });
    tauri::async_runtime::spawn_blocking(move || {
        let db = app
            .try_state::<Arc<Db>>()
            .ok_or_else(|| AppError::internal("storage is not open"))?;
        related::related_docs(&db, DocId(doc_id), k)
            .map_err(|e| {
                tracing::warn!(doc_id, error = %e, "related documents failed");
                AppError::internal("related documents could not be read")
            })?
            .ok_or_else(source_not_found)
    })
    .await
    .map_err(|_| AppError::internal("related documents task failed"))?
}

/// The documents opened last, newest first, for the library's empty Search page.
#[tauri::command]
pub async fn recent_docs<R: Runtime>(app: AppHandle<R>) -> Result<Vec<RecentDoc>, AppError> {
    tauri::async_runtime::spawn_blocking(move || {
        app.try_state::<Arc<Db>>()
            .ok_or_else(|| AppError::internal("storage is not open"))?
            .recent_docs(now())
            .map_err(|e| {
                tracing::warn!(error = %e, "recent documents failed");
                AppError::internal("recent documents could not be read")
            })
    })
    .await
    .map_err(|_| AppError::internal("recent documents task failed"))?
}

/// Documents similar to those opened last and to the favorites, for the library's empty Search
/// page.
#[tauri::command]
pub async fn suggested_docs<R: Runtime>(app: AppHandle<R>) -> Result<Vec<SuggestedDoc>, AppError> {
    tauri::async_runtime::spawn_blocking(move || {
        let db = app
            .try_state::<Arc<Db>>()
            .ok_or_else(|| AppError::internal("storage is not open"))?;
        suggested::suggested_docs(&db, now()).map_err(|e| {
            tracing::warn!(error = %e, "similar documents failed");
            AppError::internal("similar documents could not be read")
        })
    })
    .await
    .map_err(|_| AppError::internal("similar documents task failed"))?
}

/// The documents opened from a search for `query` before, newest first; none while search history
/// is off.
#[tauri::command]
pub async fn opened_before<R: Runtime>(
    app: AppHandle<R>,
    query: String,
) -> Result<Vec<RecentDoc>, AppError> {
    tauri::async_runtime::spawn_blocking(move || {
        app.try_state::<Arc<Db>>()
            .ok_or_else(|| AppError::internal("storage is not open"))?
            .opened_before(&query, now())
            .map_err(|e| {
                tracing::warn!(error = %e, "documents opened before failed");
                AppError::internal("documents opened before could not be read")
            })
    })
    .await
    .map_err(|_| AppError::internal("documents opened before task failed"))?
}

/// The documents the user marked as favorites, newest first, for the library's empty Search page
/// and its star buttons.
#[tauri::command]
pub async fn favorites<R: Runtime>(app: AppHandle<R>) -> Result<Vec<FavoriteDoc>, AppError> {
    tauri::async_runtime::spawn_blocking(move || {
        app.try_state::<Arc<Db>>()
            .ok_or_else(|| AppError::internal("storage is not open"))?
            .favorites()
            .map_err(|e| {
                tracing::warn!(error = %e, "favorites failed");
                AppError::internal("favorites could not be read")
            })
    })
    .await
    .map_err(|_| AppError::internal("favorites task failed"))?
}

#[tauri::command]
pub async fn set_favorite<R: Runtime>(
    app: AppHandle<R>,
    doc_id: i64,
    on: bool,
) -> Result<(), AppError> {
    tauri::async_runtime::spawn_blocking(move || {
        app.try_state::<Arc<Db>>()
            .ok_or_else(|| AppError::internal("storage is not open"))?
            .set_favorite(DocId(doc_id), on, now())
            .map_err(|e| {
                tracing::warn!(doc_id, error = %e, "favorite not saved");
                AppError::internal("favorite could not be saved")
            })?
            .then_some(())
            .ok_or_else(source_not_found)
    })
    .await
    .map_err(|_| AppError::internal("favorite task failed"))?
}

/// A hit's chunk joined with up to `before` and `after` neighbors (3 at most), for a preview.
#[tauri::command]
pub async fn expand_context<R: Runtime>(
    app: AppHandle<R>,
    chunk_id: i64,
    before: u32,
    after: u32,
) -> Result<ExpandedContext, AppError> {
    tauri::async_runtime::spawn_blocking(move || {
        let db = app
            .try_state::<Arc<Db>>()
            .ok_or_else(|| AppError::internal("storage is not open"))?;
        db.expand_context(ChunkId(chunk_id), before, after)
            .map_err(|_| AppError::internal("source could not be read"))?
            .ok_or_else(source_not_found)
    })
    .await
    .map_err(|_| AppError::internal("expand context task failed"))?
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// Documents new, changed, renamed, or deleted since `since` (Unix seconds), in every enabled
/// folder or only `folder_id`, newest first. Deleted ones carry no path.
#[tauri::command]
pub fn changes_since(
    since: i64,
    folder_id: Option<i64>,
    db: State<'_, Arc<Db>>,
) -> Result<Vec<DocChange>, AppError> {
    db.changes_since(since, folder_id)
        .map_err(|_| AppError::internal("change history could not be read"))
}

#[tauri::command]
pub fn list_snapshots(db: State<'_, Arc<Db>>) -> Result<Vec<Snapshot>, AppError> {
    db.snapshots()
        .map_err(|_| AppError::internal("snapshots could not be read"))
}

const MAX_SNAPSHOT_NAME: usize = 80;

/// "Mark this point": saves the current time as `name`, or moves an existing snapshot of that
/// name to now. A name must survive as a `changed:` chip, so it has no quotes.
#[tauri::command]
pub fn mark_snapshot(name: String, db: State<'_, Arc<Db>>) -> Result<Snapshot, AppError> {
    let name = name.trim();
    if name.is_empty()
        || name.chars().count() > MAX_SNAPSHOT_NAME
        || name
            .chars()
            .any(|c| c.is_control() || matches!(c, '"' | '\u{201C}' | '\u{201D}'))
    {
        return Err(AppError {
            code: ErrorCode::SnapshotNameInvalid,
            message: "snapshot name is empty, too long, or has quotes".into(),
        });
    }
    db.mark_snapshot(name)
        .map_err(|_| AppError::internal("snapshot could not be saved"))
}

/// The chip for a token the user typed or a chip value they edited; None when it is not one
/// valid operator.
#[tauri::command]
pub fn parse_filter(token: String) -> Option<FilterChip> {
    query_parser::parse_filter(&token)
}

/// Autocomplete for the search field's operators: folder labels, extensions with document
/// counts, and date presets for today in the caller's time zone.
#[tauri::command]
pub fn suggest_filters(
    utc_offset_minutes: Option<i32>,
    db: State<'_, Arc<Db>>,
) -> Result<Vec<FilterSuggestion>, AppError> {
    let read_failed = |_| AppError::internal("filters could not be read");
    let folders = db.folders().map_err(read_failed)?;
    let exts = db.ext_counts().map_err(read_failed)?;
    let snapshots = db.snapshots().map_err(read_failed)?;
    Ok(query_parser::suggestions(
        &folders,
        &exts,
        &snapshots,
        unix_now(),
        utc_offset_minutes.unwrap_or(0),
    ))
}

/// A quick-search "/" command. Each does what its menu, tray, or Settings control does, so the
/// popup needs no wider permission than this one command. The popup renders document text, so
/// it can turn Air-Gap on but not off; turning it off happens in Settings.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PaletteCommand {
    AddFolder,
    PauseIndexing,
    AirGapOn,
    /// Settings › Privacy, where the Air-Gap switch is.
    AirGapSettings,
    /// Opens the library's Compare view and runs `request` there; an empty request only opens it.
    Compare(CompareRequest),
}

/// A compare for the library to run: quick search's marked documents, or `/compare <question>`.
/// The library passes it to [`compare`], which checks `doc_ids`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct CompareRequest {
    pub query: String,
    /// The filter chips' tokens, as `compare`'s `filter`.
    pub filter: String,
    #[cfg_attr(test, ts(type = "number[] | null"))]
    pub doc_ids: Option<Vec<i64>>,
}

/// Must match `COMPARE_EVENT` in src/windows/library/MainWindow.tsx.
const COMPARE_EVENT: &str = "compare://request";

#[tauri::command]
pub fn run_palette_command<R: Runtime>(
    app: AppHandle<R>,
    command: PaletteCommand,
    db: State<'_, Arc<Db>>,
    net: State<'_, net::Client>,
) -> Result<(), AppError> {
    use desktop::menu::{emit_main, MenuAction, Section};
    match command {
        PaletteCommand::AddFolder => emit_main(&app, MenuAction::AddFolder),
        PaletteCommand::PauseIndexing => desktop::toggle_pause(&app),
        PaletteCommand::AirGapOn => return apply_air_gap(&app, &db, &net, true),
        PaletteCommand::AirGapSettings => {
            desktop::show_settings(&app, Some(desktop::SettingsPane::Privacy))
        }
        PaletteCommand::Compare(request) => {
            emit_main(
                &app,
                MenuAction::Navigate {
                    section: Section::Compare,
                },
            );
            if let Err(e) = app.emit_to(desktop::MAIN, COMPARE_EVENT, request) {
                tracing::warn!(error = %e, "compare request not sent");
            }
        }
    }
    Ok(())
}

/// Air-Gap on or off, for windows that may not read the other settings.
#[tauri::command]
pub fn get_air_gap(net: State<'_, net::Client>) -> bool {
    net.guard().is_enabled()
}

fn pbcopy(text: &str) -> std::io::Result<()> {
    // pbcopy reads stdin in the locale's encoding; an app bundle has no LANG, so set UTF-8.
    let mut child = Command::new("/usr/bin/pbcopy")
        .env("LANG", "en_US.UTF-8")
        .stdin(Stdio::piped())
        .spawn()?;
    let written = child
        .stdin
        .take()
        .map(|mut stdin| stdin.write_all(text.as_bytes()))
        .unwrap_or(Ok(()));
    let status = child.wait()?;
    written?;
    if status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other("pbcopy failed"))
    }
}

fn source_not_found() -> AppError {
    AppError {
        code: ErrorCode::SourceNotFound,
        message: "source file not found".into(),
    }
}

/// Hides the quick-search window, whichever window calls it (the ACL allows only that one).
#[tauri::command]
pub fn hide_window<R: Runtime>(app: AppHandle<R>) {
    desktop::hide_quick_search(&app);
}

// Main window set.

#[tauri::command]
pub fn list_folders(db: State<'_, Arc<Db>>) -> Result<Vec<FolderInfo>, AppError> {
    db.folders()
        .map_err(|_| AppError::internal("folders could not be read"))
}

/// Opens the native folder picker; the webview never passes a path. `None` when cancelled.
#[tauri::command]
pub async fn add_watched_folder<R: Runtime>(
    app: AppHandle<R>,
) -> Result<Option<AddedFolder>, AppError> {
    tauri::async_runtime::spawn_blocking(move || {
        let Some(picked) = app.dialog().file().blocking_pick_folder() else {
            return Ok(None);
        };
        let path = picked
            .into_path()
            .map_err(|_| folder_error(WatchError::Unreadable))?;
        add_folder_at(&app, &path).map(Some)
    })
    .await
    .map_err(|_| AppError::internal("add folder task failed"))?
}

fn add_folder_at<R: Runtime>(app: &AppHandle<R>, path: &Path) -> Result<AddedFolder, AppError> {
    let db = app
        .try_state::<Arc<Db>>()
        .ok_or_else(|| AppError::internal("storage is not open"))?;
    let watcher = app.try_state::<FolderWatcher>();
    let added = watcher::add_folder(&db, watcher.as_deref(), path).map_err(folder_error)?;
    folders_changed(app);
    Ok(added)
}

/// No payload. Sent after a folder is added, removed, or turned on or off, so every window that
/// lists folders re-reads them, whichever window made the change.
pub const FOLDERS_EVENT: &str = "folders://changed";

fn folders_changed<R: Runtime>(app: &AppHandle<R>) {
    let _ = app.emit(FOLDERS_EVENT, ());
}

/// Payload [`FolderDrop`], to the onboarding window after a drop on it.
pub const FOLDER_DROP_EVENT: &str = "onboarding://folder";

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FolderDrop {
    Added { added: AddedFolder },
    Failed { error: AppError },
}

/// A folder dropped on the onboarding window. The path comes from AppKit's drop, never from
/// the page; a file or nothing is `folder_unreadable`. The path is never logged.
pub(crate) fn add_dropped_folder<R: Runtime>(app: AppHandle<R>, path: Option<std::path::PathBuf>) {
    tauri::async_runtime::spawn_blocking(move || {
        let result = path
            .ok_or_else(|| folder_error(WatchError::Unreadable))
            .and_then(|p| add_folder_at(&app, &p));
        let payload = match result {
            Ok(added) => {
                tracing::info!(folder_id = added.folder.id, "folder added by drop");
                FolderDrop::Added { added }
            }
            Err(error) => FolderDrop::Failed { error },
        };
        let _ = app.emit_to("onboarding", FOLDER_DROP_EVENT, payload);
    });
}

#[tauri::command]
pub async fn remove_watched_folder<R: Runtime>(app: AppHandle<R>, id: i64) -> Result<(), AppError> {
    tauri::async_runtime::spawn_blocking(move || {
        let db = app
            .try_state::<Arc<Db>>()
            .ok_or_else(|| AppError::internal("storage is not open"))?;
        let watcher = app.try_state::<FolderWatcher>();
        let queue = app.try_state::<Arc<IndexQueue>>();
        watcher::remove_folder(&db, watcher.as_deref(), queue.as_deref().map(|q| &**q), id)
            .map_err(folder_error)?;
        folders_changed(&app);
        Ok(())
    })
    .await
    .map_err(|_| AppError::internal("remove folder task failed"))?
}

/// Stops or resumes watching and indexing a folder; its documents stay but leave search.
#[tauri::command]
pub async fn set_folder_enabled<R: Runtime>(
    app: AppHandle<R>,
    id: i64,
    enabled: bool,
) -> Result<(), AppError> {
    tauri::async_runtime::spawn_blocking(move || {
        let db = app
            .try_state::<Arc<Db>>()
            .ok_or_else(|| AppError::internal("storage is not open"))?;
        let watcher = app.try_state::<FolderWatcher>();
        let queue = app.try_state::<Arc<IndexQueue>>();
        watcher::set_folder_enabled(
            &db,
            watcher.as_deref(),
            queue.as_deref().map(|q| &**q),
            id,
            enabled,
        )
        .map_err(folder_error)?;
        folders_changed(&app);
        Ok(())
    })
    .await
    .map_err(|_| AppError::internal("folder toggle task failed"))?
}

#[tauri::command]
pub fn list_failed_documents(
    db: State<'_, Arc<Db>>,
    folder_id: i64,
) -> Result<Vec<FailedDocument>, AppError> {
    db.failed_documents(folder_id)
        .map_err(|_| AppError::internal("documents could not be read"))
}

/// The folder's files that were not read, counted by reason, for Settings › Folders.
#[tauri::command]
pub fn folder_skips(db: State<'_, Arc<Db>>, folder_id: i64) -> Result<Vec<SkipCount>, AppError> {
    db.folder_skips(folder_id)
        .map_err(|_| AppError::internal("skipped files could not be read"))
}

/// Up to `SKIPPED_LIST_CAP` paths skipped for `reason`, shown in the window on request only.
#[tauri::command]
pub fn folder_skipped_files(
    db: State<'_, Arc<Db>>,
    folder_id: i64,
    reason: SkipReason,
) -> Result<Vec<String>, AppError> {
    db.skipped_files(folder_id, reason)
        .map_err(|_| AppError::internal("skipped files could not be read"))
}

/// Turns the machine-named dataset rule off (`enabled`) or on for one folder, then rescans it.
#[tauri::command]
pub fn set_folder_index_datasets<R: Runtime>(
    app: AppHandle<R>,
    db: State<'_, Arc<Db>>,
    folder_id: i64,
    enabled: bool,
) -> Result<(), AppError> {
    db.set_folder_index_datasets(folder_id, enabled)
        .map_err(|_| AppError::internal("failed to save setting"))?;
    let watcher = app.try_state::<FolderWatcher>();
    watcher::rescan_folder(&db, watcher.as_deref(), folder_id).map_err(folder_error)
}

/// Queues a failed document again. Does nothing for a disabled folder.
#[tauri::command]
pub fn retry_document<R: Runtime>(
    app: AppHandle<R>,
    db: State<'_, Arc<Db>>,
    doc_id: i64,
) -> Result<(), AppError> {
    let queue = app
        .try_state::<Arc<IndexQueue>>()
        .ok_or_else(AppError::model_missing)?;
    let file = db
        .document_file(DocId(doc_id))
        .map_err(|_| AppError::internal("document could not be read"))?
        .ok_or_else(source_not_found)?;
    if file.enabled {
        // A file that stopped a parser waits for a change; asking is one.
        db.forget_failed_stat(DocId(doc_id))
            .map_err(|_| AppError::internal("document could not be read"))?;
        // The worker checks the path with `ScopedPath` before reading it.
        queue.submit(IndexJob {
            folder_id: file.folder_id,
            root: Path::new(&file.root).into(),
            rel_path: file.rel_path,
            reason: Reason::Reindex,
        });
    }
    Ok(())
}

/// Reads the scanned pages again that were set aside after their retries.
#[tauri::command]
pub fn retry_scans<R: Runtime>(app: AppHandle<R>) -> Result<(), AppError> {
    app.try_state::<Arc<IndexQueue>>()
        .ok_or_else(AppError::model_missing)?
        .retry_pages();
    Ok(())
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct IndexStatus {
    /// False until the queue starts, after the embedding model loads if one is installed.
    pub indexing: bool,
    pub progress: IndexProgress,
}

#[tauri::command]
pub fn get_index_status<R: Runtime>(app: AppHandle<R>) -> IndexStatus {
    let queue = app.try_state::<Arc<IndexQueue>>();
    IndexStatus {
        indexing: queue.is_some(),
        progress: queue.map(|q| q.progress()).unwrap_or_default(),
    }
}

#[tauri::command]
pub fn get_schedule<R: Runtime>(app: AppHandle<R>, db: State<'_, Arc<Db>>) -> ScheduleStatus {
    match app.try_state::<Arc<Scheduler>>() {
        Some(s) => ScheduleStatus {
            settings: s.settings(),
            current: Some(s.current()),
        },
        None => ScheduleStatus {
            settings: scheduler::load(&db),
            current: None,
        },
    }
}

/// Saves the schedule and applies it at once. `index://schedule` reports the new state.
#[tauri::command]
pub fn set_schedule<R: Runtime>(
    app: AppHandle<R>,
    settings: ScheduleSettings,
    db: State<'_, Arc<Db>>,
) -> Result<ScheduleStatus, AppError> {
    if !settings.is_valid() {
        return Err(AppError {
            code: ErrorCode::ScheduleInvalid,
            message: "allowed hours must be two different times of day".into(),
        });
    }
    let saved = match app.try_state::<Arc<Scheduler>>() {
        Some(s) => s.change(&db, settings),
        None => scheduler::save(&db, &settings),
    };
    saved.map_err(|_| AppError::internal("failed to save setting"))?;
    Ok(get_schedule(app, db))
}

/// WatchError messages are fixed and carry no paths.
fn folder_error(e: WatchError) -> AppError {
    let code = match e {
        WatchError::Overlap => ErrorCode::FolderOverlap,
        WatchError::NotFound => ErrorCode::FolderNotFound,
        WatchError::Unreadable => ErrorCode::FolderUnreadable,
        _ => {
            tracing::warn!(error = %e, "folder operation failed");
            return AppError::internal("folder operation failed");
        }
    };
    AppError {
        code,
        message: e.to_string(),
    }
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub air_gap: bool,
    /// Quick-search shortcut in global-hotkey syntax, such as `alt+Space`.
    pub shortcut: String,
    /// False when another app holds the shortcut, so it does nothing.
    pub shortcut_registered: bool,
    /// gitignore lines, one per line, applied to every folder. Saving rejects a line that does
    /// not parse.
    pub exclude_patterns: String,
    /// Every theme is selectable by everyone.
    pub theme: Theme,
    pub accent: Accent,
    pub text_size: TextSize,
    /// Show the one-time milestone banner. True after 100 searches or 100 indexed documents,
    /// until the user dismisses it.
    pub sponsor_banner: bool,
    pub onboarding: desktop::OnboardingStep,
    /// Preview a copy that holds personal details or secrets, and ask what to mask.
    pub pii_warning: bool,
    /// Keep when each document was last opened, for the library's Recently opened and Similar
    /// documents lists.
    pub open_history: bool,
    /// Keep the text of a search a document was opened from, for the library's "Opened before
    /// from this search". Off by default.
    pub query_history: bool,
    /// Where Enter opens a result; ⌥Enter uses the other one.
    pub open_method: OpenMethod,
}

/// Where a result opens by default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum OpenMethod {
    /// The library window's viewer, at the chunk.
    #[default]
    Viewer,
    /// The file type's default app.
    App,
}

const THEME_SETTING: &str = "theme";
const ACCENT_SETTING: &str = "accent";
const TEXT_SIZE_SETTING: &str = "text_size";
const BANNER_DISMISSED_SETTING: &str = "sponsor_banner_dismissed";
const PII_WARNING_OFF_SETTING: &str = "pii_warning_off";
const OPEN_METHOD_SETTING: &str = "open_method";
const MILESTONE: i64 = 100;

fn flag(db: &Db, key: &str) -> bool {
    db.setting(key)
        .inspect_err(|e| tracing::warn!(error = %e, key, "setting not read"))
        .ok()
        .flatten()
        .is_some_and(|v| v == "1")
}

/// A JSON setting, or its default when unset or unreadable.
fn saved<T: serde::de::DeserializeOwned + Default>(db: &Db, key: &str) -> T {
    db.setting(key)
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_str(&v).ok())
        .unwrap_or_default()
}

fn sponsor_banner(db: &Db) -> bool {
    if flag(db, BANNER_DISMISSED_SETTING) {
        return false;
    }
    db.milestone_counts()
        .inspect_err(|e| tracing::warn!(error = %e, "milestone counts not read"))
        .is_ok_and(|(searches, docs)| searches >= MILESTONE || docs >= MILESTONE)
}

#[tauri::command]
pub fn get_settings<R: Runtime>(
    app: AppHandle<R>,
    db: State<'_, Arc<Db>>,
    net: State<'_, net::Client>,
) -> Settings {
    let shortcut = desktop::saved_shortcut(&db);
    let exclude_patterns = db.setting(EXCLUDES_SETTING).unwrap_or_else(|e| {
        tracing::warn!(error = %e, "exclude patterns not read");
        None
    });
    Settings {
        exclude_patterns: exclude_patterns.unwrap_or_default(),
        theme: saved(&db, THEME_SETTING),
        accent: saved(&db, ACCENT_SETTING),
        text_size: saved(&db, TEXT_SIZE_SETTING),
        sponsor_banner: sponsor_banner(&db),
        air_gap: net.guard().is_enabled(),
        onboarding: desktop::onboarding_step(&db),
        pii_warning: !flag(&db, PII_WARNING_OFF_SETTING),
        open_history: db.open_history_on().unwrap_or_else(|e| {
            tracing::warn!(error = %e, "open history setting not read");
            false
        }),
        query_history: db.query_history_on().unwrap_or_else(|e| {
            tracing::warn!(error = %e, "search history setting not read");
            false
        }),
        open_method: saved(&db, OPEN_METHOD_SETTING),
        shortcut_registered: desktop::is_registered(&app, &shortcut),
        shortcut,
    }
}

/// Saves the first-run step; `done` closes the window and shows the library.
#[tauri::command]
pub fn set_onboarding<R: Runtime>(
    app: AppHandle<R>,
    step: desktop::OnboardingStep,
    db: State<'_, Arc<Db>>,
) -> Result<(), AppError> {
    desktop::set_onboarding(&app, &db, step)
        .map_err(|_| AppError::internal("failed to save setting"))
}

/// The guide to checking Air-Gap yourself (as Help › How to Verify Air-Gap): in the browser, or
/// with Air-Gap on, its QR code and nothing opened.
#[tauri::command]
pub fn open_airgap_guide<R: Runtime>(app: AppHandle<R>) -> Option<SponsorLink> {
    sponsor::open_or_qr(
        &desktop::airgap_guide_url(),
        desktop::air_gap_on(&app),
        sponsor::open_in_browser,
    )
}

#[tauri::command]
pub fn set_air_gap<R: Runtime>(
    app: AppHandle<R>,
    enabled: bool,
    db: State<'_, Arc<Db>>,
    net: State<'_, net::Client>,
) -> Result<(), AppError> {
    apply_air_gap(&app, &db, &net, enabled)
}

fn apply_air_gap<R: Runtime>(
    app: &AppHandle<R>,
    db: &Db,
    net: &net::Client,
    on: bool,
) -> Result<(), AppError> {
    net.guard()
        .set_enabled(db, on)
        .map_err(|_| AppError::internal("failed to save setting"))?;
    desktop::set_tray_air_gap(app, on);
    Ok(())
}

/// Replaces the quick-search shortcut. On failure the old one stays active and saved.
#[tauri::command]
pub fn set_shortcut<R: Runtime>(
    app: AppHandle<R>,
    shortcut: String,
    db: State<'_, Arc<Db>>,
    net: State<'_, net::Client>,
) -> Result<Settings, AppError> {
    desktop::set_shortcut(&app, &db, &shortcut).map_err(|e| match e {
        ShortcutError::Invalid => AppError {
            code: ErrorCode::ShortcutInvalid,
            message: e.to_string(),
        },
        ShortcutError::Unavailable => AppError {
            code: ErrorCode::ShortcutUnavailable,
            message: e.to_string(),
        },
        ShortcutError::Storage(_) => AppError::internal("failed to save setting"),
    })?;
    Ok(get_settings(app, db, net))
}

/// Saves the exclude patterns and rescans every enabled folder, which drops newly excluded
/// documents and indexes newly included files. Nothing is saved when a line is not a gitignore
/// pattern.
#[tauri::command]
pub fn set_exclude_patterns<R: Runtime>(
    app: AppHandle<R>,
    patterns: String,
    db: State<'_, Arc<Db>>,
    net: State<'_, net::Client>,
) -> Result<Settings, AppError> {
    if let Some(line) = invalid_exclude_line(&patterns) {
        return Err(AppError {
            code: ErrorCode::ExcludePatternInvalid,
            message: format!("line {line} is not a gitignore pattern"),
        });
    }
    db.set_setting(EXCLUDES_SETTING, &patterns)
        .map_err(|_| AppError::internal("failed to save setting"))?;
    let watcher = app.try_state::<FolderWatcher>();
    watcher::rescan_enabled(&db, watcher.as_deref()).map_err(folder_error)?;
    Ok(get_settings(app, db, net))
}

fn save(db: &Db, key: &str, value: &str) -> Result<(), AppError> {
    db.set_setting(key, value)
        .map_err(|_| AppError::internal("failed to save setting"))
}

#[tauri::command]
pub fn set_theme<R: Runtime>(
    app: AppHandle<R>,
    theme: Theme,
    db: State<'_, Arc<Db>>,
    net: State<'_, net::Client>,
) -> Result<Settings, AppError> {
    let value = serde_json::to_string(&theme).map_err(|e| AppError::internal(&e.to_string()))?;
    save(&db, THEME_SETTING, &value)?;
    theme.apply_native(&app);
    let s = get_settings(app.clone(), db, net);
    Appearance::new(s.theme, s.accent, s.text_size).emit(&app);
    Ok(s)
}

#[tauri::command]
pub fn set_pii_warning<R: Runtime>(
    app: AppHandle<R>,
    on: bool,
    db: State<'_, Arc<Db>>,
    net: State<'_, net::Client>,
) -> Result<Settings, AppError> {
    save(&db, PII_WARNING_OFF_SETTING, if on { "0" } else { "1" })?;
    Ok(get_settings(app, db, net))
}

/// Turning it off deletes the history.
#[tauri::command]
pub fn set_open_history<R: Runtime>(
    app: AppHandle<R>,
    on: bool,
    db: State<'_, Arc<Db>>,
    net: State<'_, net::Client>,
) -> Result<Settings, AppError> {
    db.set_open_history(on)
        .map_err(|_| AppError::internal("failed to save setting"))?;
    Ok(get_settings(app, db, net))
}

/// Turning it off deletes the searches.
#[tauri::command]
pub fn set_query_history<R: Runtime>(
    app: AppHandle<R>,
    on: bool,
    db: State<'_, Arc<Db>>,
    net: State<'_, net::Client>,
) -> Result<Settings, AppError> {
    db.set_query_history(on)
        .map_err(|_| AppError::internal("failed to save setting"))?;
    Ok(get_settings(app, db, net))
}

/// Clears the open history and the search history.
#[tauri::command]
pub fn clear_history(db: State<'_, Arc<Db>>) -> Result<(), AppError> {
    db.clear_history()
        .map_err(|_| AppError::internal("history could not be cleared"))
}

#[tauri::command]
pub fn set_open_method<R: Runtime>(
    app: AppHandle<R>,
    method: OpenMethod,
    db: State<'_, Arc<Db>>,
    net: State<'_, net::Client>,
) -> Result<Settings, AppError> {
    let value = serde_json::to_string(&method).map_err(|e| AppError::internal(&e.to_string()))?;
    save(&db, OPEN_METHOD_SETTING, &value)?;
    Ok(get_settings(app, db, net))
}

/// The open method, for quick search, which may not read the other settings.
#[tauri::command]
pub fn get_open_method(db: State<'_, Arc<Db>>) -> OpenMethod {
    saved(&db, OPEN_METHOD_SETTING)
}

#[tauri::command]
pub fn set_accent<R: Runtime>(
    app: AppHandle<R>,
    accent: Accent,
    db: State<'_, Arc<Db>>,
    net: State<'_, net::Client>,
) -> Result<Settings, AppError> {
    let value = serde_json::to_string(&accent).map_err(|e| AppError::internal(&e.to_string()))?;
    save(&db, ACCENT_SETTING, &value)?;
    let s = get_settings(app.clone(), db, net);
    Appearance::new(s.theme, s.accent, s.text_size).emit(&app);
    Ok(s)
}

#[tauri::command]
pub fn set_text_size<R: Runtime>(
    app: AppHandle<R>,
    size: TextSize,
    db: State<'_, Arc<Db>>,
    net: State<'_, net::Client>,
) -> Result<Settings, AppError> {
    let value = serde_json::to_string(&size).map_err(|e| AppError::internal(&e.to_string()))?;
    save(&db, TEXT_SIZE_SETTING, &value)?;
    let s = get_settings(app.clone(), db, net);
    Appearance::new(s.theme, s.accent, s.text_size).emit(&app);
    Ok(s)
}

/// Theme, accent, and text size for every window; the quick-search window cannot read the other
/// settings.
#[tauri::command]
pub fn get_appearance(db: State<'_, Arc<Db>>) -> Appearance {
    Appearance::new(
        saved(&db, THEME_SETTING),
        saved(&db, ACCENT_SETTING),
        saved(&db, TEXT_SIZE_SETTING),
    )
}

#[tauri::command]
pub fn dismiss_sponsor_banner<R: Runtime>(
    app: AppHandle<R>,
    db: State<'_, Arc<Db>>,
    net: State<'_, net::Client>,
) -> Result<Settings, AppError> {
    save(&db, BANNER_DISMISSED_SETTING, "1")?;
    Ok(get_settings(app, db, net))
}

/// Opens sponsor channel `channel` in the external browser, or with Air-Gap on returns its QR
/// code and opens nothing. No request is made either way.
#[tauri::command]
pub fn open_sponsor<R: Runtime>(
    app: AppHandle<R>,
    channel: usize,
) -> Result<SponsorLink, AppError> {
    sponsor::link(channel, desktop::air_gap_on(&app), sponsor::open_in_browser)
        .ok_or_else(|| AppError::internal("unknown sponsor channel"))
}

#[tauri::command]
pub fn list_models(models: State<'_, ModelManager>, db: State<'_, Arc<Db>>) -> Vec<ModelInfo> {
    let active = [
        crate::active_embedding(&models, &db).map(|s| s.id),
        crate::active_reranker(&models, &db),
        crate::active_llm(&models, &db),
        crate::active_vision(&models, &db),
    ];
    let mut list = models.list();
    for m in &mut list {
        m.active = active.contains(&Some(m.id.as_str()));
    }
    list
}

fn is_reranker(id: &str) -> bool {
    models::find(id).is_some_and(|m| m.kind == ModelKind::Reranker)
}

/// After a reranker install; a failure leaves search in fused order, which the log notes.
fn reload_reranker<R: Runtime>(app: &AppHandle<R>) {
    if let Err(e) = crate::load_reranker(app) {
        tracing::warn!(error = %e, "reranker not loaded; results keep the fused order");
    }
}

/// Makes the installed model `id` the one its role uses (ADR-079). An embedding model relaunches
/// the app, because the loaded model, the index queue, and search all hold the old one, and the
/// relaunch reindexes every document (`Db::sync_embedding_model`). A reranker takes effect from
/// the next search, and `None` turns reranking off. An answer model loads on the next question.
/// A vision model relaunches too, and the relaunch reads every PDF and image again with it
/// (ADR-082); `None` goes back to the system OCR.
#[tauri::command]
pub async fn set_model<R: Runtime>(
    app: AppHandle<R>,
    kind: ModelKind,
    id: Option<String>,
) -> Result<(), AppError> {
    tauri::async_runtime::spawn_blocking(move || {
        let (Some(db), Some(models)) =
            (app.try_state::<Arc<Db>>(), app.try_state::<ModelManager>())
        else {
            return Err(AppError::internal("app is not ready"));
        };
        let value = match (&id, kind) {
            (None, ModelKind::Reranker) => crate::RERANKER_OFF,
            (None, ModelKind::Vision) => crate::VISION_SYSTEM,
            (Some(id), _) if models.is_installed(id) && models::ids(kind).any(|m| m == id) => {
                id.as_str()
            }
            _ => return Err(model_error(ModelError::NotInCatalog)),
        };
        save(&db, crate::choice_setting(kind), value)?;
        match kind {
            ModelKind::Embedding | ModelKind::Vision => {
                tracing::info!("embedding or vision model changed; relaunching");
                app.restart()
            }
            ModelKind::Reranker => crate::load_reranker(&app).map_err(|e| {
                // RagError messages carry no paths.
                tracing::warn!(error = %e, "reranker not loaded");
                AppError::internal("the ranking model could not be loaded")
            }),
            ModelKind::Llm => Ok(()),
        }
    })
    .await
    .map_err(|_| AppError::internal("model task failed"))?
}

fn model_error(e: ModelError) -> AppError {
    let code = match e {
        ModelError::AirGapEnabled => ErrorCode::AirGapEnabled,
        ModelError::HashMismatch => ErrorCode::HashMismatch,
        ModelError::NotInCatalog | ModelError::UnknownModel => ErrorCode::NotInCatalog,
        ModelError::Cancelled => ErrorCode::DownloadCancelled,
        _ => {
            // ModelError messages carry no paths, URLs, or hosts.
            tracing::warn!(error = %e, "model install failed");
            ErrorCode::DownloadFailed
        }
    };
    AppError {
        code,
        message: e.to_string(),
    }
}

/// Runs one network action the user clicked with Air-Gap lifted in memory (see
/// [`AirGapGuard::lift`](crate::security::airgap::AirGapGuard::lift)), and shows the lift in the
/// tray and every window while it lasts. Call it on a blocking thread: the end of the lift may
/// wait for in-flight requests to drain.
fn lifted<R: Runtime, T>(
    app: &AppHandle<R>,
    db: &Db,
    net: &net::Client,
    f: impl FnOnce() -> T,
) -> T {
    let lift = net.guard().lift(db);
    desktop::set_tray_air_gap(app, false);
    let r = f();
    drop(lift);
    desktop::set_tray_air_gap(app, net.guard().is_enabled());
    r
}

/// Downloads a catalog model; progress goes to `models::PROGRESS_EVENT`. Only the user's click
/// sends it, so Air-Gap is lifted for the download whatever its saved mode.
#[tauri::command]
pub async fn download_model<R: Runtime>(app: AppHandle<R>, id: String) -> Result<(), AppError> {
    tauri::async_runtime::spawn_blocking(move || {
        let (Some(db), Some(net), Some(models)) = (
            app.try_state::<Arc<Db>>(),
            app.try_state::<net::Client>(),
            app.try_state::<ModelManager>(),
        ) else {
            return Err(AppError::internal("app is not ready"));
        };
        // A dedicated blocking thread drives the download, so its file writes never block the runtime.
        lifted(&app, &db, &net, || {
            tauri::async_runtime::block_on(models.download(&net, &id, |p| {
                let _ = app.emit(models::PROGRESS_EVENT, p);
            }))
        })
        .map_err(model_error)?;
        crate::load_model(&app);
        if is_reranker(&id) {
            reload_reranker(&app);
        }
        Ok(())
    })
    .await
    .map_err(|_| AppError::internal("download task failed"))?
}

/// True if a download of `id` was running. Its partial files stay for the next download.
#[tauri::command]
pub fn cancel_model_download(id: String, models: State<'_, ModelManager>) -> bool {
    models.cancel(&id)
}

/// Opens the native file picker from Rust, so no path comes from the webview, then installs the
/// picked file, or each file of a picked models kit, if its sha256 is in the catalog. None if the
/// user cancelled the picker.
#[tauri::command]
pub async fn import_model_file<R: Runtime>(
    app: AppHandle<R>,
) -> Result<Option<Vec<ImportedFile>>, AppError> {
    tauri::async_runtime::spawn_blocking(move || {
        let Some(picked) = app.dialog().file().blocking_pick_file() else {
            return Ok(None);
        };
        let path = picked
            .into_path()
            .map_err(|_| model_error(ModelError::NotInCatalog))?;
        let models = app
            .try_state::<ModelManager>()
            .ok_or_else(|| AppError::internal("app is not ready"))?;
        let imported = models.import(&path).map_err(model_error)?;
        if imported.iter().any(|f| f.model_installed) {
            crate::load_model(&app);
        }
        if imported
            .iter()
            .any(|f| f.model_installed && is_reranker(&f.id))
        {
            reload_reranker(&app);
        }
        Ok(Some(imported))
    })
    .await
    .map_err(|_| AppError::internal("import task failed"))?
}

fn update_error(e: UpdateError) -> AppError {
    let code = match e {
        UpdateError::NotConfigured => ErrorCode::UpdaterNotConfigured,
        UpdateError::AirGapEnabled => ErrorCode::AirGapEnabled,
        UpdateError::Signature => ErrorCode::UpdateSignatureInvalid,
        _ => {
            // UpdateError messages carry no paths, URLs, or hosts.
            tracing::warn!(error = %e, "update failed");
            ErrorCode::UpdateFailed
        }
    };
    AppError {
        code,
        message: e.to_string(),
    }
}

/// Checks the latest release's signed manifest with Air-Gap lifted for the check. Only a click
/// runs it; nothing checks on its own. None means this is the latest version.
#[tauri::command]
pub async fn check_for_update<R: Runtime>(
    app: AppHandle<R>,
) -> Result<Option<AvailableUpdate>, AppError> {
    let updater = update::updater(&app).map_err(update_error)?;
    tauri::async_runtime::spawn_blocking(move || {
        let (Some(db), Some(net), Some(pending)) = (
            app.try_state::<Arc<Db>>(),
            app.try_state::<net::Client>(),
            app.try_state::<update::Pending>(),
        ) else {
            return Err(AppError::internal("app is not ready"));
        };
        lifted(&app, &db, &net, || {
            tauri::async_runtime::block_on(update::check(
                &net,
                brand::UPDATE_MANIFEST_URL,
                &updater,
                &pending,
            ))
        })
        .map_err(update_error)
    })
    .await
    .map_err(|_| AppError::internal("update task failed"))?
}

/// Downloads and installs the update the last check found once its signature verifies, with
/// Air-Gap lifted for the download, then relaunches the app.
#[tauri::command]
pub async fn install_update<R: Runtime>(app: AppHandle<R>) -> Result<(), AppError> {
    let a = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (Some(db), Some(net), Some(pending)) = (
            a.try_state::<Arc<Db>>(),
            a.try_state::<net::Client>(),
            a.try_state::<update::Pending>(),
        ) else {
            return Err(AppError::internal("app is not ready"));
        };
        // A dedicated blocking thread, because extracting the archive writes files.
        lifted(&a, &db, &net, || {
            tauri::async_runtime::block_on(update::install(&net, &pending))
        })
        .map_err(update_error)
    })
    .await
    .map_err(|_| AppError::internal("update task failed"))??;
    app.restart()
}

/// Shows the settings window at `pane`.
#[tauri::command]
pub fn open_settings<R: Runtime>(app: AppHandle<R>, pane: desktop::SettingsPane) {
    desktop::show_settings(&app, Some(pane));
}

/// The main window reports what it shows, so the menu bar enables the right items.
#[tauri::command]
pub fn set_menu_context<R: Runtime>(app: AppHandle<R>, context: desktop::menu::MenuContext) {
    desktop::menu::update(&app, move |c| c.page = Some(context));
}

/// What goes into a pack: cited chunks in citation order, and the export choices.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct PackRequest {
    #[cfg_attr(test, ts(type = "number[]"))]
    pub chunk_ids: Vec<i64>,
    pub title: String,
    pub note: String,
    pub mask_pii: bool,
    pub include_file_names: bool,
}

const MAX_PACK_TITLE_CHARS: usize = 120;
const MAX_PACK_NOTE_CHARS: usize = 2000;

fn pack_error(e: PackError) -> AppError {
    let code = match e {
        PackError::TooManyItems => ErrorCode::PackRequestInvalid,
        PackError::Pii => ErrorCode::Internal,
    };
    AppError {
        code,
        message: e.to_string(),
    }
}

/// 1 to `MAX_ITEMS` chunks; checked before anything is read.
fn check_pack_ids(chunk_ids: &[i64]) -> Result<(), AppError> {
    if (1..=pack::MAX_ITEMS).contains(&chunk_ids.len()) {
        Ok(())
    } else {
        Err(AppError {
            code: ErrorCode::PackRequestInvalid,
            message: "a pack holds 1 to 100 items".into(),
        })
    }
}

fn check_pack_request(r: &PackRequest) -> Result<(), AppError> {
    check_pack_ids(&r.chunk_ids)?;
    if r.title.chars().count() > MAX_PACK_TITLE_CHARS
        || r.note.chars().count() > MAX_PACK_NOTE_CHARS
    {
        return Err(AppError {
            code: ErrorCode::PackRequestInvalid,
            message: "pack title or note is too long".into(),
        });
    }
    Ok(())
}

/// Pack items for `chunk_ids`, in that order. Every id must resolve, as in
/// `CopySource::Citations`, so the numbers never shift against the ones on screen.
fn pack_items(
    db: &Db,
    chunk_ids: &[i64],
    mask_pii: bool,
    include_file_names: bool,
) -> Result<Vec<PackItem>, AppError> {
    check_pack_ids(chunk_ids)?;
    let ids: Vec<ChunkId> = chunk_ids.iter().map(|&id| ChunkId(id)).collect();
    let details = db
        .chunk_details(&ids)
        .map_err(|_| AppError::internal("source could not be read"))?;
    let shown = ids
        .iter()
        .map(|id| details.get(id))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(source_not_found)?;
    pack::items(&shown, mask_pii, include_file_names).map_err(pack_error)
}

/// The items a pack of `chunk_ids` would hold, for the export sheet's preview.
#[tauri::command]
pub async fn pack_preview<R: Runtime>(
    app: AppHandle<R>,
    chunk_ids: Vec<i64>,
    mask_pii: bool,
    include_file_names: bool,
) -> Result<Vec<PackItem>, AppError> {
    tauri::async_runtime::spawn_blocking(move || {
        let db = app
            .try_state::<Arc<Db>>()
            .ok_or_else(|| AppError::internal("storage is not open"))?;
        pack_items(&db, &chunk_ids, mask_pii, include_file_names)
    })
    .await
    .map_err(|_| AppError::internal("pack preview task failed"))?
}

/// Saves the cited chunks as unencrypted Markdown (ADR-070). The save panel opens in Rust, so the
/// webview never sees the path, and the bytes go straight to the picked file. False when cancelled.
#[tauri::command]
pub async fn export_pack_markdown<R: Runtime>(
    app: AppHandle<R>,
    request: PackRequest,
) -> Result<bool, AppError> {
    tauri::async_runtime::spawn_blocking(move || {
        check_pack_request(&request)?;
        let db = app
            .try_state::<Arc<Db>>()
            .ok_or_else(|| AppError::internal("storage is not open"))?;
        let pack = Pack {
            items: pack_items(
                &db,
                &request.chunk_ids,
                request.mask_pii,
                request.include_file_names,
            )?,
            title: request.title,
            note: request.note,
            created_at: unix_now(),
        };
        let Some(picked) = app
            .dialog()
            .file()
            .set_file_name(format!("{}.md", brand::APP_SLUG))
            .add_filter(brand::APP_NAME, &["md"])
            .blocking_save_file()
        else {
            return Ok(false);
        };
        let failed = || AppError::internal("pack could not be saved");
        let dest = picked.into_path().map_err(|_| failed())?;
        std::fs::write(dest, pack::to_markdown(&pack)).map_err(|_| failed())?;
        // Counts only (rule 5).
        tracing::info!(items = pack.items.len(), "pack exported");
        Ok(true)
    })
    .await
    .map_err(|_| AppError::internal("pack export task failed"))?
}

/// Saves a diagnostics zip where the user picks (see `diagnostics::export`). Nothing is sent.
/// False when the save dialog was cancelled.
#[tauri::command]
pub async fn export_diagnostics<R: Runtime>(app: AppHandle<R>) -> Result<bool, AppError> {
    tauri::async_runtime::spawn_blocking(move || {
        let name = format!("{}-diagnostics.zip", brand::APP_SLUG);
        let Some(picked) = app.dialog().file().set_file_name(name).blocking_save_file() else {
            return Ok(false);
        };
        let failed = || AppError {
            code: ErrorCode::DiagnosticsFailed,
            message: "diagnostics could not be saved".into(),
        };
        let dest = picked.into_path().map_err(|_| failed())?;
        let log_dir = app.path().app_log_dir().map_err(|_| failed())?;
        let db = app.try_state::<Arc<Db>>();
        let models = app.try_state::<ModelManager>();
        let state = crate::diagnostics::AppState {
            db: db.as_deref().map(|d| &**d),
            air_gap: app
                .try_state::<net::Client>()
                .is_none_or(|n| n.guard().is_enabled()),
            installed_models: crate::rag::embedder::MODELS
                .iter()
                .filter(|m| models.as_ref().is_some_and(|mm| mm.is_installed(m.id)))
                .map(|m| m.id)
                .collect(),
        };
        crate::diagnostics::export(&dest, &log_dir, &state).map_err(|e| {
            tracing::warn!(error = %e, "diagnostics export failed");
            failed()
        })?;
        Ok(true)
    })
    .await
    .map_err(|_| AppError::internal("diagnostics task failed"))?
}

/// Deletes the index DB (folders, indexed text, vectors, keyword index, change history, open
/// and search history, favorites, and settings) and its keychain key, then restarts into an empty index.
/// Source files, models, and logs stay.
#[tauri::command]
pub async fn delete_all_indexes<R: Runtime>(app: AppHandle<R>) -> Result<(), AppError> {
    let failed = || AppError {
        code: ErrorCode::DeleteFailed,
        message: "indexes could not be deleted".into(),
    };
    let dir = app.path().app_data_dir().map_err(|_| failed())?;
    if let Some(q) = app.try_state::<Arc<IndexQueue>>() {
        q.cancel();
    }
    tauri::async_runtime::spawn_blocking(move || {
        crate::storage::db::destroy(
            &crate::storage::db::db_path(&dir),
            &crate::storage::keychain::KeychainKeyProvider,
        )
    })
    .await
    .map_err(|_| failed())?
    .map_err(|e| {
        tracing::warn!(error = %e, "delete all indexes failed");
        failed()
    })?;
    tracing::info!("all indexes deleted; restarting");
    app.restart()
}

#[tauri::command]
pub fn get_about() -> crate::about::About {
    crate::about::about()
}

#[tauri::command]
pub fn read_legal_text(which: crate::about::LegalText) -> &'static str {
    crate::about::legal_text(which)
}

#[cfg(test)]
mod tests {
    use super::{wait_while, OpenMode};
    use std::cell::Cell;
    use std::time::{Duration, Instant};

    #[test]
    fn open_history_keeps_opens_and_not_reveals() {
        assert!(OpenMode::Open.opens());
        assert!(OpenMode::InApp.opens());
        assert!(!OpenMode::Reveal.opens());
    }

    #[test]
    fn a_search_waits_for_a_loading_model_and_not_for_a_missing_one() {
        // Loading: the service appears on the third look.
        let looks = Cell::new(0);
        let got = wait_while(
            || true,
            Duration::from_secs(5),
            || {
                looks.set(looks.get() + 1);
                (looks.get() == 3).then_some("service")
            },
        );
        assert_eq!(got, Some("service"));

        // No load running: no wait at all.
        let start = Instant::now();
        assert_eq!(
            wait_while(|| false, Duration::from_secs(5), || None::<()>),
            None
        );
        assert!(start.elapsed() < Duration::from_millis(40));

        // A load that never finishes gives up at the limit.
        let start = Instant::now();
        assert_eq!(
            wait_while(|| true, Duration::from_millis(120), || None::<()>),
            None
        );
        assert!(start.elapsed() >= Duration::from_millis(120));
    }

    use super::*;

    /// Overwrites the clipboard, so it runs only on request.
    #[test]
    fn a_palette_compare_carries_its_request() {
        let c: PaletteCommand = serde_json::from_value(serde_json::json!({
            "kind": "compare",
            "query": "termination notice period",
            "filter": "ext:txt",
            "docIds": [1, 2],
        }))
        .unwrap();
        assert_eq!(
            c,
            PaletteCommand::Compare(CompareRequest {
                query: "termination notice period".into(),
                filter: "ext:txt".into(),
                doc_ids: Some(vec![1, 2]),
            })
        );
        let empty: PaletteCommand = serde_json::from_value(
            serde_json::json!({"kind": "compare", "query": "", "filter": "", "docIds": null}),
        )
        .unwrap();
        assert!(matches!(empty, PaletteCommand::Compare(r) if r.doc_ids.is_none()));
    }

    #[test]
    #[ignore]
    fn pbcopy_round_trips_utf8() {
        let text = "\u{bb38}\u{c11c} \u{2014} p. 3";
        pbcopy(text).unwrap();
        let out = Command::new("/usr/bin/pbpaste")
            .env("LANG", "en_US.UTF-8")
            .output()
            .unwrap();
        assert_eq!(String::from_utf8(out.stdout).unwrap(), text);
    }

    fn pack_request(chunk_ids: Vec<i64>, title: &str, note: &str) -> PackRequest {
        PackRequest {
            chunk_ids,
            title: title.into(),
            note: note.into(),
            mask_pii: true,
            include_file_names: false,
        }
    }

    #[test]
    fn a_pack_request_needs_1_to_100_chunks_and_short_text() {
        let code = |r: PackRequest| check_pack_request(&r).err().map(|e| e.code);
        assert_eq!(code(pack_request(vec![1], "", "")), None);
        assert_eq!(
            code(pack_request(
                vec![1; 100],
                &"t".repeat(120),
                &"한".repeat(2000)
            )),
            None
        );
        for bad in [
            pack_request(vec![], "", ""),
            pack_request(vec![1; 101], "", ""),
            pack_request(vec![1], &"t".repeat(121), ""),
            pack_request(vec![1], "", &"n".repeat(2001)),
        ] {
            assert_eq!(code(bad), Some(ErrorCode::PackRequestInvalid));
        }
    }

    #[test]
    fn pack_items_follow_the_given_order_and_need_every_chunk() {
        use crate::rag::embedder::FakeEmbedder;
        use crate::rag::hybrid::tests::add_doc;
        let (_dir, db) = crate::storage::db::tests::temp_db();
        let f = db.upsert_folder("/zq-root", "zq-root").unwrap();
        add_doc(&db, f, "a.txt", &["Synthetic alpha."], &FakeEmbedder);
        add_doc(
            &db,
            f,
            "b.txt",
            &["Synthetic beta zq@example.com."],
            &FakeEmbedder,
        );
        let ids: Vec<i64> = db
            .read(|c| {
                c.prepare("SELECT id FROM chunks ORDER BY id")?
                    .query_map([], |r| r.get(0))?
                    .collect()
            })
            .unwrap();
        let items = pack_items(&db, &[ids[1], ids[0]], true, false).unwrap();
        assert_eq!(
            items
                .iter()
                .map(|i| (i.cite_no, i.file_label.as_str(), i.masked))
                .collect::<Vec<_>>(),
            [(1, "Document A", true), (2, "Document B", false)]
        );
        let err = pack_items(&db, &[ids[0], 9999], true, false).unwrap_err();
        assert_eq!(err.code, ErrorCode::SourceNotFound);
        let err = pack_items(&db, &[], true, false).unwrap_err();
        assert_eq!(err.code, ErrorCode::PackRequestInvalid);
    }

    #[test]
    fn a_new_question_cancels_the_last_and_an_older_one_never_cancels_a_newer() {
        let asks = Asks::default();
        let first = asks.start("quick-search", 1);
        let second = asks.start("quick-search", 2);
        assert!(first.is_cancelled() && !second.is_cancelled());
        // Question 1's thread registering after question 2's.
        let late = asks.start("quick-search", 1);
        assert!(late.is_cancelled() && !second.is_cancelled());
        assert!(!asks.end("quick-search", 1));
        assert!(asks.end("quick-search", 2));
        // Nothing running: an id below the last one (the panel's counter restarted) still runs.
        assert!(!asks.start("quick-search", 0).is_cancelled());
    }

    #[test]
    fn questions_are_told_apart_by_window() {
        let asks = Asks::default();
        let quick = asks.start("quick-search", 5);
        // The library's question 1 is not older than quick search's 5: it runs, and replaces it.
        let main = asks.start("main", 1);
        assert!(quick.is_cancelled() && !main.is_cancelled());
        assert!(!asks.cancel("quick-search", 1), "another window's question");
        assert!(!asks.end("quick-search", 1));
        assert!(!main.is_cancelled());
        assert!(asks.cancel("main", 1));
        assert!(main.is_cancelled());
        assert!(asks.end("main", 1));
    }

    /// Answers the answer and support-check passes, and counts the rewrite passes it answers.
    struct Fake {
        calls: Mutex<u32>,
    }

    impl synthesizer::Llm for Fake {
        fn count_tokens(&self, text: &str) -> Result<usize, RagError> {
            Ok(text.len() / 4)
        }
        fn generate(
            &self,
            system: &str,
            _: &str,
            _: &CancellationToken,
            on_text: &mut dyn FnMut(&str) -> std::ops::ControlFlow<()>,
        ) -> Result<(), RagError> {
            let reply = if system == synthesizer::SYSTEM_PROMPT {
                "Annual plans refund within 30 days [1]."
            } else if system == synthesizer::SUPPORT_PROMPT {
                synthesizer::ALL_SUPPORTED
            } else {
                *self.calls.lock().unwrap() += 1;
                "annual plan refund window\n"
            };
            let _ = on_text(reply);
            Ok(())
        }
    }

    fn fake_source(text: &str) -> synthesizer::Source {
        synthesizer::Source {
            chunk_id: ChunkId(4),
            file_name: "terms.md".into(),
            page: None,
            section: None,
            text: text.into(),
        }
    }

    /// Runs `ask_turn` and returns the answer, what search was given, and the rewrite passes.
    fn turn_with(history: &[Turn], question: &str) -> (Answer, Vec<(String, bool)>, u32) {
        let llm = Fake {
            calls: Mutex::new(0),
        };
        let mut searched = Vec::new();
        let answer = ask_turn(
            &llm,
            history,
            question,
            false,
            &CancellationToken::new(),
            |text, rewritten| {
                searched.push((text.to_owned(), rewritten));
                Ok(Searched {
                    text: text.into(),
                    sources: vec![fake_source(
                        "Annual plans refund within 30 days of the annual plan refund window.",
                    )],
                    evidence: EvidenceLevel::Strong,
                })
            },
            &mut |_| {},
        )
        .unwrap();
        let calls = *llm.calls.lock().unwrap();
        (answer, searched, calls)
    }

    #[test]
    fn a_first_question_is_searched_as_asked_and_a_follow_up_as_rewritten() {
        let (answer, searched, calls) = turn_with(&[], "refund window for monthly plans");
        assert_eq!(
            searched,
            [("refund window for monthly plans".into(), false)]
        );
        assert_eq!(calls, 0, "no rewrite pass");
        assert_eq!(answer.status, AnswerStatus::Ok);

        let history = [Turn {
            question: "refund window for monthly plans".into(),
            answer: "Monthly plans refund within 14 days.".into(),
        }];
        let (answer, searched, calls) = turn_with(&history, "and annual?");
        assert_eq!(searched, [("annual plan refund window".into(), true)]);
        assert_eq!(calls, 1, "one rewrite pass");
        assert_eq!(answer.sentences.len(), 1);
    }

    #[test]
    fn a_follow_up_keeps_its_filters_and_phrases_whatever_the_rewrite_returns() {
        let history = [Turn {
            question: "refund window for monthly plans".into(),
            answer: "Monthly plans refund within 14 days.".into(),
        }];
        // The fake rewrite drops everything but its own words, as a real model may.
        let (_, searched, _) = turn_with(&history, "folder:Contracts \"net 30\" and annual?");
        assert_eq!(
            searched,
            [(
                "folder:Contracts \"net 30\" annual plan refund window".into(),
                true
            )]
        );
    }
}
