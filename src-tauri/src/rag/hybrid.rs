// SPDX-License-Identifier: GPL-3.0-or-later
//! Turns a query into ranked, cited hits. Vector KNN and keyword search are fused (as the query's
//! profile says), then reranked, capped per document, and given snippets. Calls block; run them in
//! `spawn_blocking` or a worker.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::{Duration, Instant};

use serde::Serialize;
use unicode_segmentation::UnicodeSegmentation;

use super::embedder::Embedder;
use super::error::RagError;
use super::query_parser::QueryFilter;
use super::query_profile::QueryProfile;
use super::reranker::{DEEP_N, TOP_N};
use super::revisions;
use super::synthesizer::{AnswerSentence, Gate};
use super::vector_store::{ChunkDetail, ExpandedContext, SearchFilter};
use crate::security::error::SecurityError;
use crate::security::pii_guard::{self, PiiMatch};
use crate::storage::analyzer::{analyze, hangul_stems, query_terms, words};
use crate::storage::db::{ChunkId, Db};
use crate::storage::references::RefKind;

/// Candidates fetched from each retriever.
const POOL: usize = 50;
const PER_DOC: usize = 3;
const SNIPPET_CHARS: usize = 300;
/// Passages a search adds because a top candidate names them.
const MAX_REFERENCED: usize = 5;
/// A typed search shows the fused order rather than wait longer than this for the reranker.
pub const RERANK_DEADLINE: Duration = Duration::from_millis(300);
/// Carries the deeper order of a typed search (`SearchService::refine`) to the window that typed it.
pub const RERANKED_EVENT: &str = "search://reranked";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SearchMode {
    /// KNN only; exists for eval comparison.
    VectorOnly,
    /// bm25 only; exists for eval comparison.
    KeywordOnly,
    #[default]
    Hybrid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum MatchKind {
    Vector,
    Keyword,
    Both,
}

/// The passage whose reference brought a hit into the results, which the hit shows as its reason.
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct ReferencedBy {
    pub kind: RefKind,
    #[cfg_attr(test, ts(type = "number"))]
    pub chunk_id: i64,
    #[cfg_attr(test, ts(type = "number"))]
    pub doc_id: i64,
    pub file_name: String,
    pub page: Option<u32>,
    pub section_path: Option<String>,
}

/// One cited result. Paths are relative to the folder; no absolute path is ever included.
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    #[cfg_attr(test, ts(type = "number"))]
    pub chunk_id: i64,
    #[cfg_attr(test, ts(type = "number"))]
    pub doc_id: i64,
    pub file_name: String,
    pub rel_path: String,
    pub folder_label: String,
    pub page: Option<u32>,
    pub section_path: Option<String>,
    pub snippet: String,
    /// `[start, end)` of query-term matches in `snippet`, in UTF-16 code units.
    pub highlights: Vec<(usize, usize)>,
    /// Fusion score in Hybrid mode (not comparable across queries); cosine
    /// similarity in VectorOnly mode; negated bm25 in KeywordOnly mode. With a reranker on,
    /// the reranked top candidates carry its relevance logit instead.
    pub score: f32,
    pub match_kind: MatchKind,
    /// `score` is a reranker's relevance logit, not a fusion value.
    pub reranked: bool,
    /// File mtime in milliseconds since the Unix epoch.
    #[cfg_attr(test, ts(type = "number | null"))]
    pub modified: Option<i64>,
    /// Doc id of the best-ranked hit's document this one is a version of; its own doc id when
    /// it is no other document's version (`revisions::group`).
    #[cfg_attr(test, ts(type = "number"))]
    pub version_group: i64,
    /// Set when a reference from a higher hit added this one.
    pub referenced_by: Option<ReferencedBy>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct SearchResults {
    pub hits: Vec<SearchHit>,
    /// Best cosine similarity among the KNN candidates; 0.0 when there are none.
    pub top_score: f32,
    /// Cosine similarities of all KNN candidates, descending. The relevance signal for an
    /// insufficient-evidence check; fusion scores cannot serve it.
    pub scores: Vec<f32>,
    /// No embedding model is installed, so only keyword search ran (ADR-092).
    pub keyword_only: bool,
    /// Operators parsed from the query, for the read-only chips. Set by the `search` command.
    pub filters: Vec<QueryFilter>,
    /// The gate of the reranker whose relevance logit the top hit carries: a reranker ran, did
    /// not fail, and was not stopped. None when the top scores are fusion values.
    #[serde(skip)]
    pub gate: Option<Gate>,
}

/// How Hybrid mode merges the vector and keyword lists (ADR-041); `QueryProfile::fusion` picks one
/// per query (ADR-065). Each list is best first.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fusion {
    /// Sum of `weight / (k + rank)` per list, rank 1-based; the keyword weight is 1.
    Rrf { k: f32, vector_weight: f32 },
    /// `alpha * vector + (1 - alpha) * keyword`, each min-max normalized within its list.
    Convex { alpha: f32 },
    /// Qdrant's distribution-based score fusion: each list scaled from mean - 3σ to mean + 3σ,
    /// then summed.
    Dbsf,
}

impl Default for Fusion {
    fn default() -> Self {
        Fusion::Rrf {
            k: 60.0,
            vector_weight: 1.0,
        }
    }
}

pub struct Candidate {
    pub chunk_id: ChunkId,
    pub score: f32,
    pub match_kind: MatchKind,
    pub detail: ChunkDetail,
    /// Set by a reranker that gave `score` a relevance logit, comparable across queries.
    pub reranked: bool,
    /// Set when a reference from a higher candidate added this one.
    pub referenced_by: Option<ReferencedBy>,
}

pub trait Reranker: Send + Sync {
    /// Reorders, rescores, or drops the first `top_n` of `candidates` in place; best first. A
    /// candidate already `reranked` keeps its score. Returns `RagError::RerankStopped`, with
    /// `candidates` untouched, once `stop` says so.
    fn rerank(
        &self,
        query: &str,
        candidates: &mut Vec<Candidate>,
        top_n: usize,
        stop: &dyn Fn() -> bool,
    ) -> Result<(), RagError>;

    /// Where its logits cut the evidence levels.
    fn gate(&self) -> Gate {
        Gate::DEFAULT
    }
}

/// Keeps the fused order.
pub struct NoopReranker;

impl Reranker for NoopReranker {
    fn rerank(
        &self,
        _: &str,
        _: &mut Vec<Candidate>,
        _: usize,
        _: &dyn Fn() -> bool,
    ) -> Result<(), RagError> {
        Ok(())
    }
}

/// What a typed search leaves for `SearchService::refine`: its candidates with the logits it
/// already has, so the deeper pass neither searches again nor scores a pair twice.
pub struct Refinement {
    query: String,
    limit: usize,
    candidates: Vec<Candidate>,
    reranker: Arc<dyn Reranker>,
    /// The search's turn in `SearchService::turn`.
    turn: u64,
}

pub struct SearchService {
    embedder: Arc<dyn Embedder>,
    /// Swapped by the Settings switch without a relaunch.
    reranker: RwLock<Arc<dyn Reranker>>,
    /// Overrides the fusion of each query's profile.
    fusion: Option<Fusion>,
    top_n: usize,
    /// Bumped by each search and `stop_reranks`, so an older typed one still reranking stops.
    turn: AtomicU64,
}

impl SearchService {
    pub fn new(embedder: Arc<dyn Embedder>, reranker: Box<dyn Reranker>) -> Self {
        Self {
            embedder,
            reranker: RwLock::new(Arc::from(reranker)),
            fusion: None,
            top_n: TOP_N,
            turn: AtomicU64::new(0),
        }
    }

    /// One fusion for every query, for the eval's comparisons.
    pub fn with_fusion(mut self, fusion: Fusion) -> Self {
        self.fusion = Some(fusion);
        self
    }

    /// For the eval's comparisons.
    pub fn with_top_n(mut self, top_n: usize) -> Self {
        self.top_n = top_n;
        self
    }

    /// Searches that start after this call use `reranker`.
    pub fn set_reranker(&self, reranker: Box<dyn Reranker>) {
        *self
            .reranker
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Arc::from(reranker);
    }

    pub fn search(
        &self,
        db: &Db,
        query: &str,
        mode: SearchMode,
        filter: &SearchFilter,
        limit: usize,
    ) -> Result<SearchResults, RagError> {
        self.next_turn();
        let follow = mode == SearchMode::Hybrid;
        let (results, _) = self.search_until(db, query, mode, filter, limit, follow, &|| false)?;
        Ok(results)
    }

    /// Whether an embedding model is in. Without one, search is by keyword only.
    pub fn has_model(&self) -> bool {
        self.embedder.ready()
    }

    /// Stops the reranking of every typed search so far; the shown order stays.
    pub fn stop_reranks(&self) {
        self.next_turn();
    }

    fn next_turn(&self) -> u64 {
        self.turn.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// A search as the user types: its reranking stops, leaving the fused order, past
    /// `RERANK_DEADLINE` or once a newer search starts, so results never wait on it. Pass the
    /// `Refinement` to `refine` for the order of a deeper rerank.
    pub fn search_typed(
        &self,
        db: &Db,
        query: &str,
        filter: &SearchFilter,
        limit: usize,
    ) -> Result<(SearchResults, Refinement), RagError> {
        let mine = self.next_turn();
        // The deadline counts from the reranker's first check, not from the embedding before it.
        let started = std::cell::OnceCell::new();
        let stop = || {
            let t = started.get_or_init(Instant::now);
            self.turn.load(Ordering::Relaxed) != mine || t.elapsed() > RERANK_DEADLINE
        };
        let (results, mut refinement) =
            self.search_until(db, query, SearchMode::Hybrid, filter, limit, false, &stop)?;
        refinement.turn = mine;
        Ok((results, refinement))
    }

    /// The hits of a typed search after reranking its top `DEEP_N`, however long that takes.
    /// None when a newer search or `stop_reranks` stopped it, no reranker is on, or no candidate
    /// was left to score.
    pub fn refine(&self, db: &Db, mut r: Refinement) -> Result<Option<Vec<SearchHit>>, RagError> {
        let scored = |c: &[Candidate]| c.iter().filter(|c| c.reranked).count();
        let before = scored(&r.candidates);
        let stop = || self.turn.load(Ordering::Relaxed) != r.turn;
        match r
            .reranker
            .rerank(&r.query, &mut r.candidates, DEEP_N, &stop)
        {
            Ok(()) if scored(&r.candidates) > before => {
                hits(db, &r.candidates, &Needles::of(&r.query), r.limit).map(Some)
            }
            Ok(()) | Err(RagError::RerankStopped) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// `follow`: add the passages the top candidates name, before the rerank.
    #[allow(clippy::too_many_arguments)]
    fn search_until(
        &self,
        db: &Db,
        query: &str,
        mode: SearchMode,
        filter: &SearchFilter,
        limit: usize,
        follow: bool,
        stop: &dyn Fn() -> bool,
    ) -> Result<(SearchResults, Refinement), RagError> {
        let mut refinement = Refinement {
            query: query.to_string(),
            limit,
            candidates: Vec::new(),
            reranker: self
                .reranker
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
            turn: 0,
        };
        if query.trim().is_empty() || limit == 0 {
            return Ok((SearchResults::default(), refinement));
        }
        let needles = Needles::of(query);
        let qv = self.embedder.embed_query(query)?;
        let knn = if qv.is_empty() {
            Vec::new()
        } else {
            db.knn(&qv, POOL, filter)?
        };
        let mut scores: Vec<f32> = knn.iter().map(|&(_, d)| cosine(d)).collect();
        scores.sort_by(|a, b| b.total_cmp(a));
        let ranked = match mode {
            SearchMode::VectorOnly => knn
                .iter()
                .map(|&(id, d)| (id, cosine(d), MatchKind::Vector))
                .collect(),
            SearchMode::KeywordOnly => db
                .keyword(query, POOL, filter)?
                .into_iter()
                .map(|(id, bm25)| (id, -bm25 as f32, MatchKind::Keyword))
                .collect(),
            SearchMode::Hybrid => {
                let vector: Vec<_> = knn.iter().map(|&(id, d)| (id, cosine(d))).collect();
                let keyword: Vec<_> = db
                    .keyword(query, POOL, filter)?
                    .into_iter()
                    .map(|(id, bm25)| (id, -bm25 as f32))
                    .collect();
                let fusion = self.fusion.unwrap_or_else(|| {
                    QueryProfile::of(query, !filter.phrases.is_empty()).fusion()
                });
                fuse(fusion, &vector, &keyword)
            }
        };
        let ids: Vec<ChunkId> = ranked.iter().map(|r| r.0).collect();
        let mut details = db.chunk_details(&ids)?;
        refinement.candidates = ranked
            .into_iter()
            .filter_map(|(chunk_id, score, match_kind)| {
                Some(Candidate {
                    chunk_id,
                    score,
                    match_kind,
                    detail: details.remove(&chunk_id)?,
                    reranked: false,
                    referenced_by: None,
                })
            })
            .collect();
        let added = if follow {
            add_references(db, &qv, filter, &mut refinement.candidates, self.top_n)?
        } else {
            0
        };
        match refinement.reranker.rerank(
            query,
            &mut refinement.candidates,
            self.top_n + added,
            stop,
        ) {
            Ok(()) => {}
            Err(RagError::RerankStopped) => {
                tracing::debug!("rerank stopped; keeping the fused order")
            }
            // A failed reranker leaves the fused order, so search still answers.
            Err(e) => tracing::warn!(error = %e, "rerank failed; keeping the fused order"),
        }
        let candidates = &refinement.candidates;
        let results = SearchResults {
            hits: hits(db, candidates, &needles, limit)?,
            top_score: scores.first().copied().unwrap_or(0.0),
            scores,
            keyword_only: qv.is_empty(),
            filters: Vec::new(),
            gate: candidates
                .first()
                .is_some_and(|c| c.reranked)
                .then(|| refinement.reranker.gate()),
        };
        Ok((results, refinement))
    }
}

/// Puts up to `MAX_REFERENCED` passages that the first `top_n` candidates name right after the
/// candidate that names them, with its score and match kind, so the rerank weighs them too. A
/// file reference adds that file's passage nearest the query. A target already in the first
/// `top_n` is left where it is; one further down moves up. Returns how many were placed.
fn add_references(
    db: &Db,
    query: &[f32],
    filter: &SearchFilter,
    candidates: &mut Vec<Candidate>,
    top_n: usize,
) -> Result<usize, RagError> {
    let window: Vec<ChunkId> = candidates.iter().take(top_n).map(|c| c.chunk_id).collect();
    let mut picked: Vec<(ChunkId, ChunkId, RefKind)> = Vec::new();
    for r in db.references(&window, filter)? {
        if picked.len() == MAX_REFERENCED {
            break;
        }
        let target = match r.target {
            Some(t) => t,
            None => {
                let only = SearchFilter {
                    docs: Some(vec![r.target_doc.0]),
                    ..filter.clone()
                };
                match db.knn(query, 1, &only)?.first() {
                    Some(&(t, _)) => t,
                    None => continue,
                }
            }
        };
        if !window.contains(&target) && !picked.iter().any(|p| p.1 == target) {
            picked.push((r.from, target, r.kind));
        }
    }
    let fetch: Vec<ChunkId> = picked
        .iter()
        .map(|p| p.1)
        .filter(|t| !candidates.iter().any(|c| c.chunk_id == *t))
        .collect();
    let mut details = db.chunk_details(&fetch)?;
    let mut added = 0;
    for (from, target, kind) in picked {
        let moved = candidates.iter().position(|c| c.chunk_id == target);
        let mut c = match moved {
            Some(i) => candidates.remove(i),
            None => match details.remove(&target) {
                Some(detail) => Candidate {
                    chunk_id: target,
                    score: 0.0,
                    match_kind: MatchKind::Vector,
                    detail,
                    reranked: false,
                    referenced_by: None,
                },
                None => continue,
            },
        };
        let Some(at) = candidates.iter().position(|c| c.chunk_id == from) else {
            continue;
        };
        let source = &candidates[at];
        c.score = source.score;
        c.match_kind = source.match_kind;
        c.referenced_by = Some(ReferencedBy {
            kind,
            chunk_id: from.0,
            doc_id: source.detail.doc_id.0,
            file_name: file_name(&source.detail.rel_path).to_owned(),
            page: source.detail.page,
            section_path: source.detail.section_path.clone(),
        });
        // After the source and any passage it already brought in, in the order they were named.
        let mut to = at + 1;
        while candidates
            .get(to)
            .and_then(|c| c.referenced_by.as_ref())
            .is_some_and(|r| r.chunk_id == from.0)
        {
            to += 1;
        }
        candidates.insert(to, c);
        added += 1;
    }
    Ok(added)
}

/// The first `limit` candidates as hits, at most `PER_DOC` per document.
fn hits(
    db: &Db,
    candidates: &[Candidate],
    needles: &Needles,
    limit: usize,
) -> Result<Vec<SearchHit>, RagError> {
    let mut per_doc: HashMap<i64, usize> = HashMap::new();
    let mut hits: Vec<SearchHit> = candidates
        .iter()
        .filter(|c| {
            let n = per_doc.entry(c.detail.doc_id.0).or_insert(0);
            *n += 1;
            *n <= PER_DOC
        })
        .take(limit)
        .map(|c| hit(c, needles))
        .collect();
    revisions::group(&mut hits, |d| db.doc_vector(d))?;
    Ok(hits)
}

/// Vectors are L2-normalized, so |a - b|² = 2 - 2cos.
fn cosine(l2: f32) -> f32 {
    1.0 - l2 * l2 / 2.0
}

/// Merges two best-first `(id, score)` lists, higher score better. A candidate missing from
/// one list scores 0 there. Best first; ties by id.
fn fuse(
    fusion: Fusion,
    vector: &[(ChunkId, f32)],
    keyword: &[(ChunkId, f32)],
) -> Vec<(ChunkId, f32, MatchKind)> {
    let (v, k) = match fusion {
        Fusion::Rrf { k, vector_weight } => (rrf(vector, k, vector_weight), rrf(keyword, k, 1.0)),
        Fusion::Convex { alpha } => (
            min_max(vector).map(|s| alpha * s).collect(),
            min_max(keyword).map(|s| (1.0 - alpha) * s).collect(),
        ),
        Fusion::Dbsf => (dbsf(vector), dbsf(keyword)),
    };
    let mut fused: HashMap<ChunkId, (f32, bool, bool)> = HashMap::new();
    for (id, s) in vector.iter().map(|c| c.0).zip(v) {
        let e = fused.entry(id).or_default();
        e.0 += s;
        e.1 = true;
    }
    for (id, s) in keyword.iter().map(|c| c.0).zip(k) {
        let e = fused.entry(id).or_default();
        e.0 += s;
        e.2 = true;
    }
    let mut out: Vec<_> = fused
        .into_iter()
        .map(|(id, (score, v, k))| {
            let kind = match (v, k) {
                (true, true) => MatchKind::Both,
                (true, false) => MatchKind::Vector,
                _ => MatchKind::Keyword,
            };
            (id, score, kind)
        })
        .collect();
    out.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0 .0.cmp(&b.0 .0)));
    out
}

fn rrf(list: &[(ChunkId, f32)], k: f32, weight: f32) -> Vec<f32> {
    (0..list.len())
        .map(|rank| weight / (k + rank as f32 + 1.0))
        .collect()
}

/// 1 for the best, 0 for the worst; all 1 when every score is equal.
fn min_max(list: &[(ChunkId, f32)]) -> impl Iterator<Item = f32> + '_ {
    let (lo, hi) = list
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), c| {
            (lo.min(c.1), hi.max(c.1))
        });
    list.iter()
        .map(move |c| if hi > lo { (c.1 - lo) / (hi - lo) } else { 1.0 })
}

fn dbsf(list: &[(ChunkId, f32)]) -> Vec<f32> {
    let n = list.len().max(1) as f32;
    let mean = list.iter().map(|c| c.1).sum::<f32>() / n;
    let sd = (list.iter().map(|c| (c.1 - mean).powi(2)).sum::<f32>() / n).sqrt();
    list.iter()
        .map(|c| {
            if sd > 0.0 {
                ((c.1 - mean + 3.0 * sd) / (6.0 * sd)).clamp(0.0, 1.0)
            } else {
                0.5
            }
        })
        .collect()
}

fn hit(c: &Candidate, needles: &Needles) -> SearchHit {
    let d = &c.detail;
    let (snippet, highlights) = snippet(&d.text, needles);
    SearchHit {
        chunk_id: c.chunk_id.0,
        doc_id: d.doc_id.0,
        file_name: file_name(&d.rel_path).to_string(),
        rel_path: d.rel_path.clone(),
        folder_label: d.folder_label.clone(),
        page: d.page,
        section_path: d.section_path.clone(),
        snippet,
        highlights,
        score: c.score,
        match_kind: c.match_kind,
        reranked: c.reranked,
        modified: d.mtime.map(|ns| ns / 1_000_000),
        version_group: d.doc_id.0,
        referenced_by: c.referenced_by.clone(),
    }
}

fn file_name(rel_path: &str) -> &str {
    rel_path.rsplit('/').next().unwrap_or_default()
}

/// Text to copy, and the byte ranges of it that are scanned for PII: excerpts, answer sentences,
/// and the section path in a citation head, which is the document's own heading text. The file
/// name and page in a head are copied as they are, so the copy still leads to its source.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CopyText {
    pub text: String,
    pub scanned: Vec<Range<usize>>,
}

impl CopyText {
    /// PII in the scanned ranges, as byte ranges of `text`, sorted and never overlapping.
    pub fn scan(&self) -> Result<Vec<PiiMatch>, SecurityError> {
        let mut out = Vec::new();
        for r in &self.scanned {
            out.extend(
                pii_guard::scan(&self.text[r.clone()])?
                    .into_iter()
                    .map(|m| PiiMatch {
                        kind: m.kind,
                        range: m.range.start + r.start..m.range.end + r.start,
                    }),
            );
        }
        Ok(out)
    }

    fn push(&mut self, s: &str, scanned: bool) {
        let start = self.text.len();
        self.text.push_str(s);
        if scanned {
            self.scanned.push(start..self.text.len());
        }
    }

    /// `[file name, p.X]`, or `[file name, section path]` without a page.
    fn push_head(&mut self, d: &ChunkDetail, first: Option<u32>, last: Option<u32>) {
        let name = file_name(&d.rel_path);
        match (first, last, &d.section_path) {
            (Some(a), Some(b), _) if a != b => self.push(&format!("[{name}, p.{a}–{b}]"), false),
            (Some(p), _, _) => self.push(&format!("[{name}, p.{p}]"), false),
            (None, _, Some(s)) => {
                self.push(&format!("[{name}, "), false);
                self.push(s, true);
                self.push("]", false);
            }
            (None, _, None) => self.push(&format!("[{name}]"), false),
        }
    }
}

/// `[head] "excerpt"`.
fn quote(d: &ChunkDetail, first: Option<u32>, last: Option<u32>, excerpt: &str) -> CopyText {
    let mut out = CopyText::default();
    out.push_head(d, first, last);
    out.push(" \"", false);
    out.push(excerpt, true);
    out.push("\"", false);
    out
}

/// `[file name, p.X] "excerpt"`, with the section path in place of a missing page. The excerpt is
/// the chunk's start, whitespace collapsed, cut at `SNIPPET_CHARS` chars. A PII value across the
/// cut is kept whole, so the copy guard sees and masks all of it; the excerpt can then run past
/// `SNIPPET_CHARS` by the rest of that value.
pub fn citation(d: &ChunkDetail) -> CopyText {
    let text = collapse(&d.text);
    let cut = text.char_indices().nth(SNIPPET_CHARS).map(|(cut, _)| {
        // A failed scan only loses the widened cut; `CopyText::scan` then fails the copy.
        pii_guard::scan(&text)
            .unwrap_or_default()
            .into_iter()
            .find(|m| m.range.start < cut && cut < m.range.end)
            .map_or(cut, |m| m.range.end)
    });
    let excerpt = match cut {
        Some(cut) if cut < text.len() => format!("{}…", text[..cut].trim_end()),
        _ => text,
    };
    quote(d, d.page, d.page, &excerpt)
}

/// Each [`citation`] on its own line as `[n] [file name, p.X] "excerpt"`, numbered from 1 in the
/// given order, so a compare's copy matches the numbers on screen.
pub fn numbered_citations(details: &[&ChunkDetail]) -> CopyText {
    let mut out = CopyText::default();
    for (i, d) in details.iter().enumerate() {
        if i > 0 {
            out.text.push('\n');
        }
        out.text.push_str(&format!("[{}] ", i + 1));
        let c = citation(d);
        let at = out.text.len();
        out.scanned
            .extend(c.scanned.into_iter().map(|r| r.start + at..r.end + at));
        out.text.push_str(&c.text);
    }
    out
}

/// As [`citation`] for the hit with its expanded context: the whole text, uncut, and the pages
/// it spans (`p.3–4`).
pub fn context_citation(d: &ChunkDetail, ctx: &ExpandedContext) -> CopyText {
    let last = ctx.page_breaks.last().map_or(ctx.start_page, |b| b.page);
    quote(d, ctx.start_page, last, &collapse(&ctx.text))
}

/// Each sentence followed by its citations as `[name, p.X]`, sentences joined by a space.
/// Citations whose chunk no longer resolves are left out.
pub fn answer_citation(
    sentences: &[AnswerSentence],
    details: &HashMap<ChunkId, ChunkDetail>,
) -> CopyText {
    let mut out = CopyText::default();
    for s in sentences {
        if !out.text.is_empty() {
            out.push(" ", false);
        }
        out.push(&s.text, true);
        for d in s
            .citations
            .iter()
            .filter_map(|id| details.get(&ChunkId(*id)))
        {
            out.push(" ", false);
            out.push_head(d, d.page, d.page);
        }
    }
    out
}

fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What a snippet looks for.
struct Needles {
    terms: Vec<String>,
    /// Hangul words, found anywhere in a word, as keyword search finds them (ADR-091).
    stems: Vec<String>,
}

impl Needles {
    fn of(query: &str) -> Self {
        let mut stems = hangul_stems(query);
        // As written too: the dictionary takes the end of some nouns for a particle, and the mark
        // would stop short of it ("경력기술" in "경력기술서").
        let written = words(query).into_iter().map(|(a, b)| &query[a..b]);
        let written: Vec<String> = written
            .filter(|w| stems.iter().any(|s| w.starts_with(s)))
            .map(str::to_string)
            .collect();
        stems.extend(written);
        Self {
            terms: query_terms(query),
            stems,
        }
    }
}

/// Byte ranges in `s` of the query's terms and Hangul words, in order, with what matched.
fn matches(s: &str, needles: &Needles) -> Vec<(usize, usize, String)> {
    let mut found: Vec<_> = analyze(s)
        .into_iter()
        .filter(|t| needles.terms.contains(&t.text))
        .map(|t| (t.start, t.end, t.text))
        .collect();
    for stem in &needles.stems {
        found.extend(
            s.match_indices(stem)
                .map(|(i, _)| (i, i + stem.len(), stem.clone())),
        );
    }
    found.sort_by_key(|m| m.0);
    found
}

/// At most `SNIPPET_CHARS` chars centered on the sentence with the most distinct query terms
/// (earliest on ties), plus UTF-16 ranges of the term matches inside it.
fn snippet(text: &str, needles: &Needles) -> (String, Vec<(usize, usize)>) {
    let mut best: Option<(usize, std::ops::Range<usize>)> = None;
    let mut pos = 0;
    for s in text.split_sentence_bounds() {
        let range = pos..pos + s.len();
        pos += s.len();
        let found: HashSet<String> = matches(s, needles).into_iter().map(|m| m.2).collect();
        if best.as_ref().is_none_or(|(n, _)| found.len() > *n) {
            best = Some((found.len(), range));
        }
    }
    let sentence = best.map_or(0..0, |b| b.1);
    // The byte offset of each char index, with the end as the last entry.
    let bounds: Vec<usize> = text
        .char_indices()
        .map(|(i, _)| i)
        .chain([text.len()])
        .collect();
    let char_at = |byte: usize| bounds.partition_point(|&b| b < byte);
    let total = bounds.len() - 1;
    let (mut fs, mut fe) = (char_at(sentence.start), char_at(sentence.end));
    if fe - fs > SNIPPET_CHARS {
        // Too long to show whole, so center on its first term match instead.
        let s = &text[sentence.clone()];
        if let Some((a, b, _)) = matches(s, needles).into_iter().next() {
            (fs, fe) = (char_at(sentence.start + a), char_at(sentence.start + b));
        } else {
            fe = fs;
        }
    }
    let mid = (fs + fe) / 2;
    let start = mid
        .saturating_sub(SNIPPET_CHARS / 2)
        .min(total.saturating_sub(SNIPPET_CHARS));
    let end = (start + SNIPPET_CHARS).min(total);
    let snippet = text[bounds[start]..bounds[end]].trim().to_string();
    let utf16 = |byte: usize| snippet[..byte].encode_utf16().count();
    let mut highlights: Vec<(usize, usize)> = Vec::new();
    for (a, b, _) in matches(&snippet, needles) {
        let (a, b) = (utf16(a), utf16(b));
        match highlights.last_mut() {
            // A word and its parts share one span.
            Some(last) if a < last.1 => last.1 = last.1.max(b),
            _ => highlights.push((a, b)),
        }
    }
    (snippet, highlights)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::ingest::chunker::{CharApprox, Chunk, ChunkerConfig};
    use crate::ingest::parser::ParserRegistry;
    use crate::ingest::pipeline::index_folder_once;
    use crate::rag::embedder::FakeEmbedder;
    use crate::rag::vector_store::{PageBreak, DIM};
    use crate::storage::db::tests::temp_db;
    use crate::storage::db::DocId;

    fn detail(page: Option<u32>, section: Option<&str>, text: &str) -> ChunkDetail {
        ChunkDetail {
            doc_id: DocId(1),
            text: text.into(),
            page,
            section_path: section.map(Into::into),
            rel_path: "legal/terms.pdf".into(),
            folder_label: "Contracts".into(),
            mtime: None,
        }
    }

    #[test]
    fn citation_names_the_file_and_page_or_section() {
        let text = "Either party may\n  terminate.";
        assert_eq!(
            citation(&detail(Some(3), Some("Termination"), text)).text,
            "[terms.pdf, p.3] \"Either party may terminate.\""
        );
        assert_eq!(
            citation(&detail(None, Some("Termination > Notice"), text)).text,
            "[terms.pdf, Termination > Notice] \"Either party may terminate.\""
        );
        assert_eq!(
            citation(&detail(None, None, text)).text,
            "[terms.pdf] \"Either party may terminate.\""
        );
    }

    #[test]
    fn a_context_citation_keeps_the_whole_text_and_names_the_page_range() {
        let long = "가".repeat(SNIPPET_CHARS + 5);
        let ctx = |breaks: Vec<PageBreak>| ExpandedContext {
            text: format!("{long}\n  next"),
            hit: (0, 1),
            start_page: Some(3),
            page_breaks: breaks,
            before: 0,
            after: 1,
        };
        let d = detail(Some(3), None, "x");
        assert_eq!(
            context_citation(
                &d,
                &ctx(vec![PageBreak {
                    at: 5,
                    page: Some(4)
                }])
            )
            .text,
            format!("[terms.pdf, p.3–4] \"{long} next\"")
        );
        assert_eq!(
            context_citation(&d, &ctx(Vec::new())).text,
            format!("[terms.pdf, p.3] \"{long} next\"")
        );
    }

    #[test]
    fn citation_cuts_a_long_excerpt_at_a_char_boundary() {
        let c = citation(&detail(Some(1), None, &"가".repeat(SNIPPET_CHARS + 5))).text;
        assert_eq!(
            c,
            format!("[terms.pdf, p.1] \"{}…\"", "가".repeat(SNIPPET_CHARS))
        );
    }

    #[test]
    fn a_value_across_the_excerpt_cut_is_copied_whole_and_masked() {
        use crate::security::pii_guard::{mask, MaskStyle};
        // Each pad leaves the value starting 11–13 chars before the cut.
        for (pad, value) in [
            (SNIPPET_CHARS - 12, "4111 1111 1111 1111"),
            (SNIPPET_CHARS - 14, "jane.doe@example.com"),
            (SNIPPET_CHARS - 12, "010-1234-5678"),
        ] {
            let text = format!("{} {value} end", "a".repeat(pad));
            let c = citation(&detail(Some(3), None, &text));
            let out = mask(&c.text, &c.scan().unwrap(), MaskStyle::Label);
            let excerpt = out
                .strip_prefix("[terms.pdf, p.3] \"")
                .unwrap_or_else(|| panic!("head lost: {out}"));
            assert!(
                !excerpt.contains(|ch: char| ch.is_ascii_digit()) && !excerpt.contains("jane"),
                "{value} leaked: {excerpt}"
            );
        }
    }

    fn scanned(c: &CopyText) -> Vec<&str> {
        c.scanned.iter().map(|r| &c.text[r.clone()]).collect()
    }

    #[test]
    fn a_citation_scans_its_excerpt_and_section_path_but_not_its_file_name() {
        let c = citation(&detail(Some(3), None, "Mail 가 a@b.io"));
        assert_eq!(c.text, "[terms.pdf, p.3] \"Mail 가 a@b.io\"");
        assert_eq!(scanned(&c), ["Mail 가 a@b.io"]);
        let ctx = ExpandedContext {
            text: "one\n two".into(),
            hit: (0, 1),
            start_page: None,
            page_breaks: Vec::new(),
            before: 0,
            after: 1,
        };
        let c = context_citation(&detail(None, Some("Intro"), "x"), &ctx);
        assert_eq!(scanned(&c), ["Intro", "one two"]);
    }

    #[test]
    fn an_answer_cites_each_sentence_and_skips_missing_chunks() {
        let details = HashMap::from([
            (ChunkId(1), detail(Some(2), None, "x")),
            (ChunkId(2), detail(None, Some("Notice"), "y")),
        ]);
        let s = |text: &str, citations: Vec<i64>| AnswerSentence {
            text: text.into(),
            citations,
        };
        let c = answer_citation(
            &[s("First.", vec![1, 99]), s("Second.", vec![2, 1])],
            &details,
        );
        assert_eq!(
            c.text,
            "First. [terms.pdf, p.2] Second. [terms.pdf, Notice] [terms.pdf, p.2]"
        );
        assert_eq!(scanned(&c), ["First.", "Second.", "Notice"]);
        assert_eq!(answer_citation(&[], &details).text, "");
    }

    #[test]
    fn numbered_citations_go_one_a_line_and_mask_excerpts_and_sections() {
        let a = detail(Some(2), None, "Notice is 30 days.");
        let b = detail(None, Some("Notice"), "Mail jane.doe@example.com.");
        let c = numbered_citations(&[&a, &b]);
        assert_eq!(
            c.text,
            "[1] [terms.pdf, p.2] \"Notice is 30 days.\"\n\
             [2] [terms.pdf, Notice] \"Mail jane.doe@example.com.\""
        );
        assert_eq!(
            scanned(&c),
            ["Notice is 30 days.", "Notice", "Mail jane.doe@example.com."]
        );
        let masked = pii_guard::mask(&c.text, &c.scan().unwrap(), pii_guard::MaskStyle::Label);
        assert!(masked.ends_with("\"Mail [REDACTED:EMAIL].\""), "{masked}");
    }

    #[test]
    fn pii_in_a_section_heading_is_masked_on_copy() {
        let d = detail(None, Some("Contact ops@example.com"), "Notice is 30 days.");
        for c in [
            citation(&d),
            answer_citation(
                &[AnswerSentence {
                    text: "Notice is 30 days.".into(),
                    citations: vec![1],
                }],
                &HashMap::from([(ChunkId(1), d.clone())]),
            ),
        ] {
            let masked = pii_guard::mask(&c.text, &c.scan().unwrap(), pii_guard::MaskStyle::Label);
            assert!(
                masked.contains("[terms.pdf, Contact [REDACTED:"),
                "{masked}"
            );
            assert!(!masked.contains("ops@example.com"), "{masked}");
        }
    }

    #[test]
    fn pii_in_a_file_name_is_never_masked() {
        let mut d = detail(Some(1), None, "Write to jane.doe@example.com today.");
        d.rel_path = "inbox/ops@example.com.txt".into();
        let c = citation(&d);
        let found = c.scan().unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(&c.text[found[0].range.clone()], "jane.doe@example.com");
        let masked = pii_guard::mask(&c.text, &found, pii_guard::MaskStyle::Label);
        assert!(masked.starts_with("[ops@example.com.txt, p.1] \"Write to [REDACTED:"));
        assert!(!masked.contains("jane.doe"));

        let details = HashMap::from([(ChunkId(1), d)]);
        let sentence = AnswerSentence {
            text: "Ask jane.doe@example.com.".into(),
            citations: vec![1],
        };
        let c = answer_citation(&[sentence], &details);
        let found = c.scan().unwrap();
        assert_eq!(found.len(), 1);
        assert!(c.text.ends_with(" [ops@example.com.txt, p.1]"));
    }

    fn service(e: impl Embedder + 'static) -> SearchService {
        SearchService::new(Arc::new(e), Box::new(NoopReranker))
    }

    pub(crate) fn add_doc(
        db: &Db,
        folder: i64,
        rel: &str,
        texts: &[&str],
        e: &dyn Embedder,
    ) -> DocId {
        let d = db.insert_pending_document(folder, rel, "txt").unwrap();
        let chunks: Vec<Chunk> = texts
            .iter()
            .enumerate()
            .map(|(i, t)| Chunk {
                doc_id: d,
                chunk_index: i as u32,
                page: None,
                section_path: None,
                start_offset: 0,
                end_offset: t.chars().count() as u32,
                bbox: None,
                text: (*t).to_string(),
                sha256: [0; 32],
            })
            .collect();
        db.upsert_document_chunks(d, &chunks, &e.embed_passages(texts).unwrap())
            .unwrap();
        d
    }

    fn search(
        s: &SearchService,
        db: &Db,
        q: &str,
        mode: SearchMode,
        limit: usize,
    ) -> SearchResults {
        s.search(db, q, mode, &SearchFilter::default(), limit)
            .unwrap()
    }

    /// Queries embed to axis 0; passages containing "rareword" to axis 1, others to axis 0.
    struct Stub;

    impl Stub {
        fn axis(i: usize) -> Vec<f32> {
            let mut v = vec![0.0; DIM];
            v[i] = 1.0;
            v
        }
    }

    impl Embedder for Stub {
        fn dim(&self) -> usize {
            DIM
        }
        fn model_id(&self) -> &str {
            "stub"
        }
        fn embed_passages(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, RagError> {
            Ok(texts
                .iter()
                .map(|t| Self::axis(usize::from(t.contains("rareword"))))
                .collect())
        }
        fn embed_query(&self, _: &str) -> Result<Vec<f32>, RagError> {
            Ok(Self::axis(0))
        }
    }

    #[test]
    fn rrf_orders_by_fused_rank_and_tags_match_kind() {
        let ids = |v: &[i64]| v.iter().map(|&i| (ChunkId(i), 0.0)).collect::<Vec<_>>();
        let fused = fuse(Fusion::default(), &ids(&[1, 2, 3]), &ids(&[3, 4]));
        let order: Vec<(i64, MatchKind)> = fused.iter().map(|f| (f.0 .0, f.2)).collect();
        assert_eq!(
            order,
            [
                (3, MatchKind::Both),
                (1, MatchKind::Vector),
                (2, MatchKind::Vector),
                (4, MatchKind::Keyword),
            ]
        );
        assert!((fused[0].1 - (1.0 / 63.0 + 1.0 / 61.0)).abs() < 1e-6);
        assert!((fused[1].1 - 1.0 / 61.0).abs() < 1e-6);
    }

    #[test]
    fn score_fusions_weigh_how_far_ahead_a_hit_is_not_only_its_rank() {
        let vector = [(ChunkId(1), 0.90), (ChunkId(2), 0.89), (ChunkId(3), 0.10)];
        let keyword = [(ChunkId(3), 10.0), (ChunkId(4), 1.0)];
        let order = |f| -> Vec<i64> { fuse(f, &vector, &keyword).iter().map(|c| c.0 .0).collect() };
        assert_eq!(order(Fusion::default()), [3, 1, 2, 4]);
        // Chunk 3 is far behind on vector similarity, so a vector-heavy mix drops it.
        assert_eq!(order(Fusion::Convex { alpha: 0.7 }), [1, 2, 3, 4]);
        assert_eq!(order(Fusion::Dbsf), [3, 1, 2, 4]);
        let top = fuse(Fusion::Convex { alpha: 0.7 }, &vector, &keyword)[0].1;
        assert!((top - 0.7).abs() < 1e-6);
        // One candidate per list: every normalization still gives a finite score.
        let one = fuse(Fusion::Dbsf, &vector[..1], &[]);
        assert_eq!(one[0].1, 0.5);
    }

    #[test]
    fn hybrid_marks_both_and_reports_cosine_scores() {
        let (_dir, db) = temp_db();
        let f = db.upsert_folder("/f", "f").unwrap();
        add_doc(&db, f, "a.txt", &["apple banana"], &FakeEmbedder);
        add_doc(&db, f, "b.txt", &["engine piston"], &FakeEmbedder);
        let s = service(FakeEmbedder);
        let r = search(&s, &db, "apple banana", SearchMode::Hybrid, 10);
        assert_eq!(r.hits[0].rel_path, "a.txt");
        assert_eq!(r.hits[0].match_kind, MatchKind::Both);
        assert_eq!(r.hits[1].match_kind, MatchKind::Vector);
        assert!((r.top_score - 1.0).abs() < 1e-4);
        assert_eq!(r.scores.len(), 2);
        assert!(r.scores[0] >= r.scores[1]);
        let v = search(&s, &db, "apple banana", SearchMode::VectorOnly, 10);
        assert!((v.hits[0].score - 1.0).abs() < 1e-4);
        let empty = search(&s, &db, "  ", SearchMode::Hybrid, 10);
        assert!(empty.hits.is_empty() && empty.scores.is_empty() && empty.top_score == 0.0);
    }

    #[test]
    fn the_query_profile_picks_the_fusion_unless_one_is_set() {
        let (_dir, db) = temp_db();
        let f = db.upsert_folder("/f", "f").unwrap();
        add_doc(&db, f, "a.txt", &["apple 사과 banana"], &FakeEmbedder);
        let top = |s: &SearchService, q: &str, filter: &SearchFilter| {
            s.search(&db, q, SearchMode::Hybrid, filter, 10)
                .unwrap()
                .hits[0]
                .score
        };
        let (any, rrf) = (SearchFilter::default(), 2.0 / 61.0);
        let s = service(FakeEmbedder);
        // The only candidate tops both lists: 1 in a convex mix, 1/61 from each list in RRF.
        assert!((top(&s, "apple", &any) - 1.0).abs() < 1e-6);
        assert!((top(&s, "사과", &any) - rrf).abs() < 1e-6);
        let quoted = SearchFilter {
            phrases: vec!["apple".into()],
            ..SearchFilter::default()
        };
        assert!((top(&s, "apple", &quoted) - rrf).abs() < 1e-6);
        let fixed = service(FakeEmbedder).with_fusion(Fusion::default());
        assert!((top(&fixed, "apple", &any) - rrf).abs() < 1e-6);
    }

    /// Reverses the order of the top n, or fails.
    struct Reverse(bool);

    impl Reranker for Reverse {
        fn rerank(
            &self,
            _: &str,
            c: &mut Vec<Candidate>,
            n: usize,
            stop: &dyn Fn() -> bool,
        ) -> Result<(), RagError> {
            if self.0 {
                return Err(RagError::Tokenizer);
            }
            if stop() {
                return Err(RagError::RerankStopped);
            }
            let n = n.min(c.len());
            c[..n].reverse();
            c[..n].iter_mut().for_each(|c| c.reranked = true);
            Ok(())
        }
    }

    /// Reverses the order after `delay`, checking `stop` every millisecond as a cross-encoder
    /// checks it between pairs.
    struct Slow(std::time::Duration);

    impl Reranker for Slow {
        fn rerank(
            &self,
            q: &str,
            c: &mut Vec<Candidate>,
            n: usize,
            stop: &dyn Fn() -> bool,
        ) -> Result<(), RagError> {
            let end = Instant::now() + self.0;
            while Instant::now() < end {
                if stop() {
                    return Err(RagError::RerankStopped);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            Reverse(false).rerank(q, c, n, &|| false)
        }
    }

    /// Holds the first search in the reranker until it is stopped, after sending on `entered`.
    /// Later searches rerank at once.
    struct HoldFirst(std::sync::Mutex<Option<std::sync::mpsc::Sender<()>>>);

    impl Reranker for HoldFirst {
        fn rerank(
            &self,
            q: &str,
            c: &mut Vec<Candidate>,
            n: usize,
            stop: &dyn Fn() -> bool,
        ) -> Result<(), RagError> {
            let Some(entered) = self.0.lock().unwrap().take() else {
                return Reverse(false).rerank(q, c, n, &|| false);
            };
            entered.send(()).unwrap();
            while !stop() {
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(RagError::RerankStopped)
        }
    }

    #[test]
    fn a_typed_search_shows_the_fused_order_past_the_deadline_and_waits_otherwise() {
        let (_dir, db) = temp_db();
        let f = db.upsert_folder("/f", "f").unwrap();
        add_doc(&db, f, "a.txt", &["apple banana"], &FakeEmbedder);
        add_doc(&db, f, "b.txt", &["engine piston"], &FakeEmbedder);
        let s = service(FakeEmbedder);
        let typed = |s: &SearchService| {
            s.search_typed(&db, "apple banana", &SearchFilter::default(), 10)
                .unwrap()
                .0
        };
        s.set_reranker(Box::new(Slow(Duration::from_millis(20))));
        let r = typed(&s);
        assert_eq!(r.hits[0].rel_path, "b.txt");
        assert!(r.gate.is_some() && r.hits.iter().all(|h| h.reranked));

        s.set_reranker(Box::new(Slow(RERANK_DEADLINE * 10)));
        let t = Instant::now();
        let r = typed(&s);
        assert!(t.elapsed() < RERANK_DEADLINE * 3, "{:?}", t.elapsed());
        assert_eq!(r.hits[0].rel_path, "a.txt");
        assert!(r.gate.is_none() && r.hits.iter().all(|h| !h.reranked));
        // Ask and Compare wait for the reranker: the evidence gate needs its logits.
        let r = search(&s, &db, "apple banana", SearchMode::Hybrid, 10);
        assert!(r.gate.is_some());
    }

    #[test]
    fn a_newer_typed_search_stops_the_older_ones_rerank() {
        let (_dir, db) = temp_db();
        let f = db.upsert_folder("/f", "f").unwrap();
        add_doc(&db, f, "a.txt", &["apple banana"], &FakeEmbedder);
        add_doc(&db, f, "b.txt", &["engine piston"], &FakeEmbedder);
        let s = service(FakeEmbedder);
        let (entered, in_rerank) = std::sync::mpsc::channel();
        s.set_reranker(Box::new(HoldFirst(std::sync::Mutex::new(Some(entered)))));
        let (old, new) = std::thread::scope(|sc| {
            let old = sc.spawn(|| {
                let t = Instant::now();
                let r = s
                    .search_typed(&db, "apple banana", &SearchFilter::default(), 10)
                    .unwrap();
                (r.0, t.elapsed())
            });
            // Not a sleep: on a busy machine the newer search could take its turn first.
            in_rerank.recv().unwrap();
            let new = s
                .search_typed(&db, "apple banana", &SearchFilter::default(), 10)
                .unwrap()
                .0;
            (old.join().unwrap(), new)
        });
        assert!(
            old.0.gate.is_none(),
            "the superseded search keeps the fused order"
        );
        // Stopped by the deadline, it would have taken at least RERANK_DEADLINE.
        assert!(old.1 < RERANK_DEADLINE, "{:?}", old.1);
        assert!(new.gate.is_some());
    }

    /// Scores the file `best` above the rest, as a cross-encoder does, and counts scored pairs.
    struct Prefers {
        best: String,
        pairs: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl Reranker for Prefers {
        fn rerank(
            &self,
            _: &str,
            c: &mut Vec<Candidate>,
            n: usize,
            stop: &dyn Fn() -> bool,
        ) -> Result<(), RagError> {
            if stop() {
                return Err(RagError::RerankStopped);
            }
            let n = n.min(c.len());
            for c in c[..n].iter_mut().filter(|c| !c.reranked) {
                self.pairs.fetch_add(1, Ordering::Relaxed);
                c.score = f32::from(c.detail.rel_path == self.best);
                c.reranked = true;
            }
            c[..n].sort_by(|a, b| b.score.total_cmp(&a.score));
            Ok(())
        }
    }

    fn eight_docs() -> (tempfile::TempDir, Db) {
        let (dir, db) = temp_db();
        let f = db.upsert_folder("/f", "f").unwrap();
        for i in 0..8 {
            let text = format!("apple banana {}", "filler ".repeat(i));
            add_doc(&db, f, &format!("{i}.txt"), &[&text], &FakeEmbedder);
        }
        (dir, db)
    }

    #[test]
    fn refine_lifts_a_hit_past_the_typed_depth_and_scores_each_pair_once() {
        let (_dir, db) = eight_docs();
        let s = service(FakeEmbedder);
        let typed = || {
            s.search_typed(&db, "apple banana", &SearchFilter::default(), 10)
                .unwrap()
        };
        let (fused, rest) = typed();
        assert_eq!(fused.hits.len(), 8);
        assert!(
            s.refine(&db, rest).unwrap().is_none(),
            "no reranker, no new order"
        );

        let best = fused.hits[7].rel_path.clone();
        let pairs = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        s.set_reranker(Box::new(Prefers {
            best: best.clone(),
            pairs: pairs.clone(),
        }));
        let (shown, rest) = typed();
        assert_eq!(pairs.load(Ordering::Relaxed), TOP_N);
        assert_ne!(shown.hits[0].rel_path, best);
        let hits = s.refine(&db, rest).unwrap().expect("a deeper order");
        assert_eq!(hits[0].rel_path, best);
        assert!(hits.iter().all(|h| h.reranked));
        assert_eq!(hits.len(), 8);
        assert_eq!(pairs.load(Ordering::Relaxed), 8);

        s.set_reranker(Box::new(Reverse(true)));
        let (_, rest) = typed();
        assert!(s.refine(&db, rest).is_err());
    }

    #[test]
    fn a_newer_search_or_a_stop_ends_a_refine() {
        let (_dir, db) = eight_docs();
        let s = service(FakeEmbedder);
        let filter = SearchFilter::default();
        s.set_reranker(Box::new(Prefers {
            best: String::new(),
            pairs: Arc::default(),
        }));
        let typed = || s.search_typed(&db, "apple banana", &filter, 10).unwrap().1;
        let old = typed();
        let new = typed();
        assert!(s.refine(&db, old).unwrap().is_none());
        assert!(s.refine(&db, new).unwrap().is_some());
        // A question needs the processor too.
        let old = typed();
        search(&s, &db, "apple banana", SearchMode::Hybrid, 10);
        assert!(s.refine(&db, old).unwrap().is_none());
        let old = typed();
        s.stop_reranks();
        assert!(s.refine(&db, old).unwrap().is_none());
    }

    #[test]
    fn a_swapped_in_reranker_reorders_and_a_failing_one_keeps_the_fused_order() {
        let (_dir, db) = temp_db();
        let f = db.upsert_folder("/f", "f").unwrap();
        add_doc(&db, f, "a.txt", &["apple banana"], &FakeEmbedder);
        add_doc(&db, f, "b.txt", &["engine piston"], &FakeEmbedder);
        let s = service(FakeEmbedder);
        let order = |s: &SearchService| {
            search(s, &db, "apple banana", SearchMode::Hybrid, 10)
                .hits
                .into_iter()
                .map(|h| h.rel_path)
                .collect::<Vec<_>>()
        };
        let gate = |s: &SearchService| search(s, &db, "apple banana", SearchMode::Hybrid, 10).gate;
        let reranked = |s: &SearchService| gate(s).is_some();
        assert_eq!(order(&s), ["a.txt", "b.txt"]);
        assert!(!reranked(&s), "the no-op reranker leaves fusion scores");
        s.set_reranker(Box::new(Reverse(false)));
        assert_eq!(order(&s), ["b.txt", "a.txt"]);
        assert_eq!(gate(&s), Some(Gate::DEFAULT));
        // The gate is the one of the reranker that scored the hits.
        struct Wide;
        impl Reranker for Wide {
            fn rerank(
                &self,
                q: &str,
                c: &mut Vec<Candidate>,
                n: usize,
                stop: &dyn Fn() -> bool,
            ) -> Result<(), RagError> {
                Reverse(false).rerank(q, c, n, stop)
            }
            fn gate(&self) -> Gate {
                Gate::of("Qwen3-Reranker-0.6B")
            }
        }
        s.set_reranker(Box::new(Wide));
        assert_eq!(gate(&s), Some(Gate::of("Qwen3-Reranker-0.6B")));
        s.set_reranker(Box::new(Reverse(true)));
        assert_eq!(order(&s), ["a.txt", "b.txt"]);
        assert!(
            !reranked(&s),
            "a failed rerank leaves fusion scores, which the gate must not read"
        );
    }

    #[test]
    fn caps_hits_per_document() {
        let (_dir, db) = temp_db();
        let f = db.upsert_folder("/f", "f").unwrap();
        let texts: Vec<String> = (0..6).map(|i| format!("alpha beta n{i}")).collect();
        let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
        add_doc(&db, f, "many.txt", &refs, &FakeEmbedder);
        add_doc(&db, f, "one.txt", &["alpha gamma"], &FakeEmbedder);
        let s = service(FakeEmbedder);
        for mode in [SearchMode::Hybrid, SearchMode::VectorOnly] {
            let r = search(&s, &db, "alpha beta", mode, 10);
            let many = r.hits.iter().filter(|h| h.rel_path == "many.txt").count();
            assert_eq!(many, PER_DOC);
            assert_eq!(r.hits.len(), PER_DOC + 1);
        }
        assert_eq!(
            search(&s, &db, "alpha beta", SearchMode::Hybrid, 2)
                .hits
                .len(),
            2
        );
    }

    /// a.txt's first chunk names its article 5 and b.txt; both sit far from the query, behind
    /// 60 filler chunks on its axis.
    fn referencing_library() -> (tempfile::TempDir, Db, DocId, DocId) {
        let (dir, db) = temp_db();
        let f = db.upsert_folder("/f", "f").unwrap();
        let a = add_doc(
            &db,
            f,
            "a.txt",
            &[
                "apple banana 제5조와 b.txt 참조",
                "제5조(기간) rareword one",
            ],
            &Stub,
        );
        let fill: Vec<String> = (0..60).map(|i| format!("filler n{i}")).collect();
        let fill: Vec<&str> = fill.iter().map(String::as_str).collect();
        add_doc(&db, f, "fill.txt", &fill, &Stub);
        let b = add_doc(&db, f, "b.txt", &["rareword two"], &Stub);
        // add_doc leaves the documents pending, which the stale refresh skips.
        assert!(db.refresh_refs(a).unwrap() && db.refresh_refs(b).unwrap());
        (dir, db, a, b)
    }

    #[test]
    fn search_adds_what_a_top_hit_names_and_the_rerank_weighs_it() {
        let (_dir, db, a, b) = referencing_library();
        let s = service(Stub).with_top_n(1);
        let r = search(&s, &db, "apple banana", SearchMode::Hybrid, 3);
        let got: Vec<(&str, Option<RefKind>)> = r
            .hits
            .iter()
            .map(|h| (h.snippet.as_str(), h.referenced_by.as_ref().map(|r| r.kind)))
            .collect();
        assert_eq!(
            got,
            [
                ("apple banana 제5조와 b.txt 참조", None),
                ("제5조(기간) rareword one", Some(RefKind::Section)),
                ("rareword two", Some(RefKind::File)),
            ]
        );
        let by = r.hits[2].referenced_by.as_ref().unwrap();
        assert_eq!((by.chunk_id, by.doc_id), (r.hits[0].chunk_id, a.0));
        assert_eq!(by.file_name, "a.txt");
        assert_eq!(r.hits[2].doc_id, b.0);
        assert_eq!(r.hits[1].score, r.hits[0].score);
        // The evidence signal is the KNN's alone.
        assert_eq!(r.scores.len(), POOL);
        assert!((r.top_score - 1.0).abs() < 1e-6);

        // Both added passages are inside the reranked window.
        s.set_reranker(Box::new(Reverse(false)));
        let r = search(&s, &db, "apple banana", SearchMode::Hybrid, 3);
        assert!(r.hits.iter().all(|h| h.reranked));
        assert_eq!(r.hits[0].snippet, "rareword two");
    }

    #[test]
    fn references_respect_the_filter_and_typed_search_never_follows_them() {
        let (_dir, db, a, b) = referencing_library();
        let s = service(Stub).with_top_n(1);
        // A compare column: only a.txt, so b.txt is never added.
        let only_a = SearchFilter {
            docs: Some(vec![a.0]),
            ..Default::default()
        };
        let r = s
            .search(&db, "apple banana", SearchMode::Hybrid, &only_a, 10)
            .unwrap();
        assert!(r.hits.iter().all(|h| h.doc_id == a.0));
        assert_eq!(
            r.hits[1].referenced_by.as_ref().map(|r| r.kind),
            Some(RefKind::Section)
        );

        let filter = SearchFilter::default();
        let (typed, _) = s.search_typed(&db, "apple banana", &filter, 10).unwrap();
        s.next_turn();
        let (plain, _) = s
            .search_until(
                &db,
                "apple banana",
                SearchMode::Hybrid,
                &filter,
                10,
                false,
                &|| false,
            )
            .unwrap();
        let ids = |r: &SearchResults| r.hits.iter().map(|h| h.chunk_id).collect::<Vec<_>>();
        assert_eq!(ids(&typed), ids(&plain));
        assert!(typed
            .hits
            .iter()
            .all(|h| h.referenced_by.is_none() && h.doc_id != b.0));
        let vector = search(&s, &db, "apple banana", SearchMode::VectorOnly, 10);
        assert!(vector.hits.iter().all(|h| h.referenced_by.is_none()));
    }

    #[test]
    fn keyword_only_match_surfaces_in_hybrid_only() {
        let (_dir, db) = temp_db();
        let f = db.upsert_folder("/f", "f").unwrap();
        // More than POOL chunks sit on the query's axis, so KNN never reaches the rare one.
        for i in 0..20 {
            add_doc(
                &db,
                f,
                &format!("{i}.txt"),
                &["common words", "common text", "common more"],
                &Stub,
            );
        }
        add_doc(&db, f, "rare.txt", &["the rareword is here"], &Stub);
        let s = service(Stub);
        let hybrid = search(&s, &db, "rareword", SearchMode::Hybrid, 50);
        let rare = hybrid
            .hits
            .iter()
            .find(|h| h.rel_path == "rare.txt")
            .unwrap();
        assert_eq!(rare.match_kind, MatchKind::Keyword);
        let vector = search(&s, &db, "rareword", SearchMode::VectorOnly, 50);
        assert!(vector.hits.iter().all(|h| h.rel_path != "rare.txt"));
        let keyword = search(&s, &db, "rareword", SearchMode::KeywordOnly, 50);
        let paths: Vec<_> = keyword.hits.iter().map(|h| h.rel_path.as_str()).collect();
        assert_eq!(paths, ["rare.txt"]);
        assert_eq!(keyword.hits[0].match_kind, MatchKind::Keyword);
    }

    #[test]
    fn snippet_picks_the_best_sentence() {
        let terms = Needles::of("What is the apache license warranty?");
        assert_eq!(terms.terms, ["apach", "licens", "warranti"]);
        let text = "The license is short. Apache gives no warranty under this license. Bye.";
        let (s, h) = snippet(text, &terms);
        assert_eq!(s, text);
        let long = format!(
            "{} The license is short. {} Apache gives no warranty under this license. {}",
            "filler words here. ".repeat(40),
            "more filler text. ".repeat(40),
            "tail sentence. ".repeat(40)
        );
        let (s, h2) = snippet(&long, &terms);
        assert!(s.chars().count() <= SNIPPET_CHARS);
        assert!(s.contains("Apache gives no warranty under this license."));
        assert_eq!(s, s.trim());
        let marked: Vec<String> = h2
            .iter()
            .map(|&(a, b)| String::from_utf16(&s.encode_utf16().collect::<Vec<_>>()[a..b]).unwrap())
            .collect();
        assert!(marked.iter().any(|m| m == "Apache"));
        // Highlights mark words as written, not their stems.
        let words = ["apache", "license", "warranty"];
        assert!(marked
            .iter()
            .all(|m| words.contains(&m.to_lowercase().as_str())));
        assert!(!h.is_empty());
        // One huge sentence: the window centers on the first term.
        let huge = format!("{}needle{}", "x ".repeat(400), " y".repeat(400));
        let (s, _) = snippet(&huge, &Needles::of("needle"));
        assert!(s.contains("needle") && s.chars().count() <= SNIPPET_CHARS);
    }

    #[test]
    fn a_hangul_word_is_marked_whole_inside_a_longer_one() {
        let (s, h) = snippet(
            "새 저장소와 쿠버네티스는 경력기술서와 다르다",
            &Needles::of("저장소 버네티스 경력기술서"),
        );
        let units: Vec<u16> = s.encode_utf16().collect();
        let marked: Vec<String> = h
            .iter()
            .map(|&(a, b)| String::from_utf16(&units[a..b]).unwrap())
            .collect();
        assert_eq!(marked, ["저장소", "버네티스", "경력기술서"]);
    }

    #[test]
    fn highlights_are_utf16_offsets() {
        let text = "Über 😀 straße: the Café note.";
        let (s, h) = snippet(text, &Needles::of("straße café"));
        let units: Vec<u16> = s.encode_utf16().collect();
        let marked: Vec<String> = h
            .iter()
            .map(|&(a, b)| String::from_utf16(&units[a..b]).unwrap())
            .collect();
        assert_eq!(marked, ["straße", "Café"]);
        // 😀 is two UTF-16 units, so the byte and char offsets would both be wrong here.
        assert_eq!(h[0], (8, 14));
    }

    #[test]
    fn hits_never_carry_the_absolute_folder_path() {
        let (_dir, db) = temp_db();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Research");
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(
            root.join("sub/notes.txt"),
            "Quarterly revenue grew. Costs fell.",
        )
        .unwrap();
        index_folder_once(
            &db,
            &ParserRegistry::new(),
            &root,
            &ChunkerConfig::default(),
            &CharApprox,
            &FakeEmbedder,
        )
        .unwrap();
        let r = search(
            &service(FakeEmbedder),
            &db,
            "revenue",
            SearchMode::Hybrid,
            10,
        );
        let h = &r.hits[0];
        assert_eq!(
            (
                h.rel_path.as_str(),
                h.file_name.as_str(),
                h.folder_label.as_str()
            ),
            ("sub/notes.txt", "notes.txt", "Research")
        );
        assert!(h.modified.is_some_and(|ms| ms > 1_000_000_000_000));
        let json = serde_json::to_string(&r).unwrap();
        let abs = root.canonicalize().unwrap();
        assert!(!json.contains(abs.to_str().unwrap()));
        assert!(!json.contains(dir.path().to_str().unwrap()));
    }

    /// docs/offline-install.md step 4 without the GUI: the real kit, an empty models folder, and
    /// (run under `sandbox-exec` with network denied) no network.
    #[test]
    #[ignore = "needs LOCITE_MODELS_KIT=path/to/models-kit-VERSION.zip"]
    fn a_real_models_kit_alone_is_enough_to_index_and_search() {
        let kit = std::path::PathBuf::from(std::env::var_os("LOCITE_MODELS_KIT").unwrap());
        let models = tempfile::tempdir().unwrap();
        let mgr = crate::rag::models::ModelManager::new(models.path().into());
        let got = mgr.import(&kit).unwrap();
        let id = crate::rag::embedder::MODELS[0].id;
        assert!(mgr.is_installed(id), "{got:?}");
        let e = crate::rag::embedder::CandleEmbedder::load(models.path(), id).unwrap();

        let (_db_dir, db) = temp_db();
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("lease.txt"),
            "Either party may end this agreement with thirty days written notice.",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("garden.txt"),
            "Tomatoes need full sun and regular watering in summer.",
        )
        .unwrap();
        let r = index_folder_once(
            &db,
            &ParserRegistry::new(),
            dir.path(),
            &ChunkerConfig::default(),
            &e,
            &e,
        )
        .unwrap();
        assert_eq!((r.new, r.failed), (2, 0));
        // No word in common with lease.txt, so only the embedding can find it.
        let r = search(
            &service(e),
            &db,
            "contract termination",
            SearchMode::VectorOnly,
            2,
        );
        assert_eq!(r.hits[0].file_name, "lease.txt");
    }
}
