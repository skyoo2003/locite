// SPDX-License-Identifier: GPL-3.0-or-later
//! Turns a query into ranked, cited hits. The candidates of vector KNN and keyword search
//! are ordered by one weighted sum of signals (`ranking`), reranked, ordered again with the
//! reranker's word, capped per document, and given snippets. Calls block; run them in
//! `spawn_blocking` or a worker.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio_util::sync::CancellationToken;
use unicode_segmentation::UnicodeSegmentation;

use super::embedder::Embedder;
use super::error::RagError;
use super::query_parser::QueryFilter;
use super::ranking::{min_max, over_max, quality, recency, sigmoid, Signals, Weights};
use super::reranker::{DEEP_N, TOP_N};
use super::revisions;
use super::synthesizer::{self, near_share, AnswerSentence, EvidenceLevel, Gate, Source};
use crate::ingest::chunker::title;
use crate::security::error::SecurityError;
use crate::security::pii_guard::{self, PiiMatch};
use crate::storage::analyzer::{analyze, hangul_stems, query_readings, query_terms, words};
use crate::storage::db::{ChunkId, Db};
use crate::storage::references::RefKind;
use crate::storage::vector_store::{ChunkDetail, ExpandedContext, SearchFilter};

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
    /// The weighted sum of `ranking` in Hybrid mode (not comparable across queries); cosine
    /// similarity in VectorOnly mode; negated bm25 in KeywordOnly mode. With a reranker on,
    /// the reranked top candidates carry its relevance logit instead, which is one part of what
    /// orders them, so the first hit need not have the highest.
    pub score: f32,
    pub match_kind: MatchKind,
    /// `score` is a reranker's relevance logit, not the weighted sum.
    pub reranked: bool,
    /// File mtime in milliseconds since the Unix epoch.
    #[cfg_attr(test, ts(type = "number | null"))]
    pub modified: Option<i64>,
    /// The same for every version of a document: the doc id of one of them, or its own doc id when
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
    /// insufficient-evidence check; the weighted sum cannot serve it.
    pub scores: Vec<f32>,
    /// No embedding model is installed, so only keyword search ran (ADR-092).
    pub keyword_only: bool,
    /// Operators parsed from the query, for the read-only chips. Set by the `search` command.
    pub filters: Vec<QueryFilter>,
    /// The gate of the reranker whose relevance logit the top hit carries: a reranker ran, did
    /// not fail, and was not stopped. None when the top scores are weighted sums.
    #[serde(skip)]
    pub gate: Option<Gate>,
}

pub struct Candidate {
    pub chunk_id: ChunkId,
    pub score: f32,
    pub match_kind: MatchKind,
    /// What Hybrid mode orders by.
    pub signals: Signals,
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
    /// See `take_copies`.
    copies: Vec<Copy>,
    reranker: Arc<dyn Reranker>,
    /// The search's turn in `SearchService::turn`.
    turn: u64,
}

/// What a question is answered from (`SearchService::ground`).
pub struct Grounding {
    /// The hits in their final order. The rest is that of the top `TOP_N` search.
    pub results: SearchResults,
    /// The hits' sources, untrimmed, best first.
    pub sources: Vec<Source>,
    /// Judged on the top `TOP_N` search, which the gates are calibrated for (ADR-085).
    pub evidence: EvidenceLevel,
}

pub struct SearchService {
    embedder: Arc<dyn Embedder>,
    /// Swapped by the Settings switch without a relaunch.
    reranker: RwLock<Arc<dyn Reranker>>,
    weights: Weights,
    top_n: usize,
    /// Candidates to score before the answer model reads the sources (ADR-097).
    ask_depth: usize,
    /// Off only in the eval.
    follow_references: bool,
    /// Bumped by each search and `stop_reranks`, so an older typed one still reranking stops.
    turn: AtomicU64,
}

impl SearchService {
    pub fn new(embedder: Arc<dyn Embedder>, reranker: Box<dyn Reranker>) -> Self {
        Self {
            embedder,
            reranker: RwLock::new(Arc::from(reranker)),
            weights: Weights::DEFAULT,
            top_n: TOP_N,
            ask_depth: TOP_N,
            follow_references: true,
            turn: AtomicU64::new(0),
        }
    }

    /// For the eval's comparisons.
    pub fn with_weights(mut self, weights: Weights) -> Self {
        self.weights = weights;
        self
    }

    /// For the eval's comparisons.
    pub fn with_top_n(mut self, top_n: usize) -> Self {
        self.top_n = top_n;
        self
    }

    /// For the eval's comparisons.
    pub fn with_ask_depth(mut self, depth: usize) -> Self {
        self.ask_depth = depth;
        self
    }

    /// For the eval's comparisons: `search` and `ground` no longer follow references.
    pub fn without_references(mut self) -> Self {
        self.follow_references = false;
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
        let follow = self.follow_references && mode == SearchMode::Hybrid;
        let (results, _) = self.search_until(db, query, mode, filter, limit, follow, &|| false)?;
        Ok(results)
    }

    /// Searches for a question. With an `ask_depth` deeper than that search's, which only the eval
    /// sets, and evidence that lets the answer model be asked, candidates down to it are scored
    /// too, and the sources come from that order. Only `cancel` stops this, not a typed search in
    /// another window. A failed deeper rerank leaves the order it had.
    pub fn ground(
        &self,
        db: &Db,
        query: &str,
        filter: &SearchFilter,
        limit: usize,
        anyway: bool,
        cancel: &CancellationToken,
    ) -> Result<Grounding, RagError> {
        self.next_turn();
        let mode = SearchMode::Hybrid;
        let follow = self.follow_references;
        let (mut results, rest) =
            self.search_until(db, query, mode, filter, limit, follow, &|| false)?;
        let mut sources = synthesizer::distinct_sources(db, &results.hits)?;
        let evidence = EvidenceLevel::of(query, &results.hits, results.gate, &sources);
        if self.ask_depth > self.top_n && evidence.asks(anyway) {
            match self.refine_until(db, rest, self.ask_depth, &|| cancel.is_cancelled()) {
                Ok(Some(hits)) => {
                    sources = synthesizer::distinct_sources(db, &hits)?;
                    results.hits = hits;
                }
                Ok(None) => {}
                Err(e) => tracing::warn!(error = %e, "deep rerank failed; keeping the top sources"),
            }
            if cancel.is_cancelled() {
                return Err(RagError::Cancelled);
            }
        }
        Ok(Grounding {
            results,
            sources,
            evidence,
        })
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
    pub fn refine(&self, db: &Db, r: Refinement) -> Result<Option<Vec<SearchHit>>, RagError> {
        let turn = r.turn;
        let stop = || self.turn.load(Ordering::Relaxed) != turn;
        self.refine_until(db, r, DEEP_N, &stop)
    }

    fn refine_until(
        &self,
        db: &Db,
        mut r: Refinement,
        depth: usize,
        stop: &dyn Fn() -> bool,
    ) -> Result<Option<Vec<SearchHit>>, RagError> {
        let scored = |c: &[Candidate]| c.iter().filter(|c| c.reranked).count();
        let before = scored(&r.candidates);
        match r.reranker.rerank(&r.query, &mut r.candidates, depth, stop) {
            Ok(()) if scored(&r.candidates) > before => {
                order_reranked(&self.weights, &mut r.candidates);
                hits(
                    db,
                    &r.candidates,
                    &r.copies,
                    &Needles::of(&r.query),
                    r.limit,
                )
                .map(Some)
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
            copies: Vec::new(),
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
        let candidate = |chunk_id, score, match_kind, detail| Candidate {
            chunk_id,
            score,
            match_kind,
            signals: Signals::default(),
            detail,
            reranked: false,
            referenced_by: None,
        };
        let one_list = |list: Vec<(ChunkId, f32)>, kind| -> Result<Vec<Candidate>, RagError> {
            let mut details = db.chunk_details(&list.iter().map(|r| r.0).collect::<Vec<_>>())?;
            Ok(list
                .into_iter()
                .filter_map(|(id, s)| Some(candidate(id, s, kind, details.remove(&id)?)))
                .collect())
        };
        refinement.candidates = match mode {
            SearchMode::VectorOnly => one_list(
                knn.iter().map(|&(id, d)| (id, cosine(d))).collect(),
                MatchKind::Vector,
            )?,
            SearchMode::KeywordOnly => one_list(
                db.keyword(query, POOL, filter)?
                    .into_iter()
                    .map(|(id, bm25)| (id, -bm25 as f32))
                    .collect(),
                MatchKind::Keyword,
            )?,
            SearchMode::Hybrid => {
                let keyword = db.keyword_parts(query, POOL, filter)?;
                let ids: Vec<ChunkId> = knn
                    .iter()
                    .map(|r| r.0)
                    .chain(keyword.iter().map(|r| r.0))
                    .collect();
                let mut details = db.chunk_details(&ids)?;
                // (cosine, terms, grams), 0 in a list that does not have the candidate.
                let mut found: HashMap<ChunkId, (f32, f32, f32, MatchKind)> = HashMap::new();
                let cosines: Vec<f32> = knn.iter().map(|&(_, d)| cosine(d)).collect();
                for (&(id, _), s) in knn.iter().zip(min_max(&cosines)) {
                    found.insert(id, (s, 0.0, 0.0, MatchKind::Vector));
                }
                let part = |of: fn(&(ChunkId, f64, f64)) -> f64| {
                    over_max(&keyword.iter().map(|r| -of(r) as f32).collect::<Vec<_>>())
                };
                for ((&(id, ..), t), g) in keyword.iter().zip(part(|r| r.1)).zip(part(|r| r.2)) {
                    let kind = match found.get(&id) {
                        Some(_) => MatchKind::Both,
                        None => MatchKind::Keyword,
                    };
                    let e = found.entry(id).or_insert((0.0, 0.0, 0.0, kind));
                    *e = (e.0, t, g, kind);
                }
                let mut rows: Vec<_> = found
                    .into_iter()
                    .filter_map(|(id, f)| Some((id, f, details.remove(&id)?)))
                    .collect();
                rows.sort_by_key(|r| r.0 .0);
                let recent = recency(&rows.iter().map(|r| r.2.mtime).collect::<Vec<_>>());
                // Only several terms can stand together.
                let readings: Vec<Vec<String>> = query_readings(query)
                    .into_iter()
                    .filter(|r| r.len() > 1)
                    .collect();
                let mut out: Vec<Candidate> = rows
                    .into_iter()
                    .zip(recent)
                    .map(|((id, (similarity, bm25, gram, kind), detail), recency)| {
                        let about = title(&detail.rel_path, detail.section_path.as_deref());
                        // No term in it, so nothing to read the text for.
                        let proximity = if bm25 > 0.0 {
                            near_share(&readings, &about, &detail.text)
                        } else {
                            0.0
                        };
                        let signals = Signals {
                            relevance: 0.0,
                            similarity,
                            bm25,
                            gram,
                            proximity,
                            quality: quality(&detail.text),
                            recency,
                        };
                        Candidate {
                            signals,
                            ..candidate(id, self.weights.score(&signals), kind, detail)
                        }
                    })
                    .collect();
                out.sort_by(|a, b| b.score.total_cmp(&a.score));
                out
            }
        };
        refinement.copies = take_copies(db, &mut refinement.candidates)?;
        let added = if follow {
            let Refinement {
                candidates, copies, ..
            } = &mut refinement;
            add_references(db, &qv, filter, candidates, copies, self.top_n)?
        } else {
            0
        };
        match refinement.reranker.rerank(
            query,
            &mut refinement.candidates,
            self.top_n + added,
            stop,
        ) {
            Ok(()) if mode == SearchMode::Hybrid => {
                order_reranked(&self.weights, &mut refinement.candidates)
            }
            Ok(()) => {}
            Err(RagError::RerankStopped) => {
                tracing::debug!("rerank stopped; keeping the fused order")
            }
            // A failed reranker leaves the fused order, so search still answers.
            Err(e) => tracing::warn!(error = %e, "rerank failed; keeping the fused order"),
        }
        let candidates = &refinement.candidates;
        let results = SearchResults {
            hits: hits(db, candidates, &refinement.copies, &needles, limit)?,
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

/// A candidate set aside because `of`, a better one, already says what it says.
struct Copy {
    of: ChunkId,
    candidate: Candidate,
}

/// The share of the shorter text's `GRAM`-character pieces that make two versions of a document
/// say the same. Of 0.5, 0.7, and 0.85 on the evals, 0.5 cites an older version first least often
/// (ADR-116).
pub(super) const SAME_SHARE: f32 = 0.5;
const GRAM: usize = 5;

/// Takes out the candidates that a better one stands for: those with its text, such as the
/// passages of a copied file, and those of another version of its document with nearly its text.
/// Scored beside its original, a copy would leave the best passage no lead over the next, which
/// the evidence gate reads as doubt. `hits` puts them back behind their originals.
fn take_copies(db: &Db, candidates: &mut Vec<Candidate>) -> Result<Vec<Copy>, RagError> {
    let groups = revisions::groups(
        candidates
            .iter()
            .map(|c| (c.detail.doc_id.0, file_name(&c.detail.rel_path))),
        |d| Ok(db.doc_vector(d)?),
    )?;
    let group = |c: &Candidate| groups.get(&c.detail.doc_id.0).copied();
    // Only a document with other versions among the candidates is compared piece by piece.
    let mut docs: HashMap<i64, usize> = HashMap::new();
    for g in groups.values() {
        *docs.entry(*g).or_default() += 1;
    }
    let mut texts: HashMap<String, ChunkId> = HashMap::new();
    let mut kept: Vec<(i64, &Candidate, Vec<[char; GRAM]>)> = Vec::new();
    let mut copy_of: Vec<Option<ChunkId>> = Vec::with_capacity(candidates.len());
    for c in candidates.iter() {
        if let Some(&of) = texts.get(&c.detail.text) {
            copy_of.push(Some(of));
            continue;
        }
        let versioned = group(c).filter(|g| docs.get(g).is_some_and(|&n| n > 1));
        let mut same = None;
        if let Some(g) = versioned {
            let own = pieces(&c.detail.text);
            same = kept
                .iter()
                .filter(|(of, k, _)| *of == g && k.detail.doc_id != c.detail.doc_id)
                .find(|(_, _, theirs)| shared(&own, theirs) >= SAME_SHARE)
                .map(|(_, k, _)| k.chunk_id);
            if same.is_none() {
                kept.push((g, c, own));
            }
        }
        // A further copy of a copy's text stands behind the same passage.
        texts.insert(c.detail.text.clone(), same.unwrap_or(c.chunk_id));
        copy_of.push(same);
    }
    let mut copies = Vec::new();
    for (candidate, of) in std::mem::take(candidates).into_iter().zip(copy_of) {
        match of {
            Some(of) => copies.push(Copy { of, candidate }),
            None => candidates.push(candidate),
        }
    }
    Ok(copies)
}

/// Each run of `GRAM` characters in `text` without its spaces, sorted, once.
pub(super) fn pieces(text: &str) -> Vec<[char; GRAM]> {
    let chars: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
    let mut out: Vec<[char; GRAM]> = chars
        .windows(GRAM)
        .filter_map(|w| w.try_into().ok())
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// The share of the shorter list's pieces that both sorted lists have.
pub(super) fn shared(a: &[[char; GRAM]], b: &[[char; GRAM]]) -> f32 {
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    let both = short
        .iter()
        .filter(|p| long.binary_search(p).is_ok())
        .count();
    both as f32 / short.len().max(1) as f32
}

/// Puts up to `MAX_REFERENCED` passages that the first `top_n` candidates name right after the
/// candidate that names them, with its score and match kind, so the rerank weighs them too. A
/// file reference adds that file's passage nearest the query. A target already in the first
/// `top_n` is left where it is; one further down moves up. A candidate with the target's text
/// stands for it. Returns how many were placed.
fn add_references(
    db: &Db,
    query: &[f32],
    filter: &SearchFilter,
    candidates: &mut Vec<Candidate>,
    copies: &[Copy],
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
        // A passage that was set aside is stood for by its original.
        let target = copies
            .iter()
            .find(|c| c.candidate.chunk_id == target)
            .map_or(target, |c| c.of);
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
        let text = details.get(&target).map(|d| d.text.as_str());
        let moved = candidates
            .iter()
            .position(|c| c.chunk_id == target || Some(c.detail.text.as_str()) == text);
        if moved.is_some_and(|i| {
            let c = &candidates[i];
            window.contains(&c.chunk_id) || c.referenced_by.is_some()
        }) {
            continue;
        }
        let mut c = match moved {
            Some(i) => candidates.remove(i),
            None => match details.remove(&target) {
                Some(detail) => Candidate {
                    chunk_id: target,
                    score: 0.0,
                    match_kind: MatchKind::Vector,
                    signals: Signals::default(),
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

/// The first `limit` passages as hits, at most `PER_DOC` per document. Each is followed by its
/// `copies`, up to `limit` in all, which take no other passage's place. Of a passage's versions,
/// the most recently modified leads.
fn hits(
    db: &Db,
    candidates: &[Candidate],
    copies: &[Copy],
    needles: &Needles,
    limit: usize,
) -> Result<Vec<SearchHit>, RagError> {
    let mut per_doc: HashMap<i64, usize> = HashMap::new();
    let mut hits: Vec<SearchHit> = Vec::new();
    let (mut passages, mut extra) = (0, 0);
    let mut runs: Vec<Range<usize>> = Vec::new();
    for candidate in candidates {
        if passages == limit {
            break;
        }
        let same = copies
            .iter()
            .filter(|c| c.of == candidate.chunk_id)
            .map(|c| &c.candidate);
        let mut shown = false;
        let start = hits.len();
        for c in std::iter::once(candidate).chain(same) {
            let n = per_doc.entry(c.detail.doc_id.0).or_insert(0);
            if *n == PER_DOC || (shown && extra == limit) {
                continue;
            }
            *n += 1;
            if shown {
                extra += 1;
            } else {
                passages += 1;
                shown = true;
            }
            hits.push(hit(c, needles));
        }
        runs.push(start..hits.len());
    }
    revisions::group(&mut hits, |d| Ok(db.doc_vector(d)?))?;
    for run in runs {
        lead_with_newest(&mut hits[run]);
    }
    Ok(hits)
}

/// `run` is a passage and its copies. The newest version of the passage's document takes its place
/// and its rank, so what it says is cited from there. A file that is no version of it may only share a
/// standard clause, so it stays a copy.
fn lead_with_newest(run: &mut [SearchHit]) {
    let Some(group) = run.first().map(|h| h.version_group) else {
        return;
    };
    let mut newest = 0;
    for (i, h) in run.iter().enumerate() {
        if h.version_group == group && h.modified > run[newest].modified {
            newest = i;
        }
    }
    if newest == 0 {
        return;
    }
    let (first, rest) = run.split_at_mut(1);
    let (old, new) = (&mut first[0], &mut rest[newest - 1]);
    std::mem::swap(old, new);
    // The rank belongs to the passage, not to the file.
    std::mem::swap(&mut old.score, &mut new.score);
    std::mem::swap(&mut old.reranked, &mut new.reranked);
    std::mem::swap(&mut old.match_kind, &mut new.match_kind);
    std::mem::swap(&mut old.referenced_by, &mut new.referenced_by);
}

/// Vectors are L2-normalized, so |a - b|² = 2 - 2cos.
fn cosine(l2: f32) -> f32 {
    1.0 - l2 * l2 / 2.0
}

/// Orders the reranked candidates, which come first, by the weighted sum with the reranker's
/// probability as the relevance. `score` keeps the logit, which the evidence gate reads.
fn order_reranked(weights: &Weights, candidates: &mut [Candidate]) {
    let n = candidates.iter().take_while(|c| c.reranked).count();
    let top = &mut candidates[..n];
    for c in top.iter_mut() {
        c.signals.relevance = sigmoid(c.score);
        c.signals.similarity = 0.0;
    }
    // Stable, so equal sums keep the reranker's order.
    top.sort_by(|a, b| {
        weights
            .score(&b.signals)
            .total_cmp(&weights.score(&a.signals))
    });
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
    use crate::ingest::hash::FileStat;
    use crate::ingest::parser::ParserRegistry;
    use crate::ingest::pipeline::index_folder_once;
    use crate::rag::embedder::FakeEmbedder;
    use crate::storage::db::tests::temp_db;
    use crate::storage::db::DocId;
    use crate::storage::vector_store::{PageBreak, DIM};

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
    fn a_strong_keyword_match_outweighs_a_small_lead_in_relevance() {
        let candidate = |id, logit, bm25| Candidate {
            chunk_id: ChunkId(id),
            score: logit,
            match_kind: MatchKind::Both,
            signals: Signals {
                bm25,
                ..Signals::default()
            },
            detail: detail(None, None, "x"),
            reranked: true,
            referenced_by: None,
        };
        let order = |mut c: Vec<Candidate>| -> Vec<i64> {
            order_reranked(&Weights::DEFAULT, &mut c);
            c.iter().map(|c| c.chunk_id.0).collect()
        };
        assert_eq!(
            order(vec![candidate(1, 2.0, 0.0), candidate(2, 1.8, 1.0)]),
            [2, 1]
        );
        // A passage the reranker rules out stays below one it is sure of.
        assert_eq!(
            order(vec![candidate(1, 6.0, 0.5), candidate(2, -6.0, 1.0)]),
            [1, 2]
        );
        // Candidates the reranker did not read stay behind those it did.
        let mut unread = candidate(3, 0.0, 1.0);
        unread.reranked = false;
        assert_eq!(order(vec![candidate(1, -6.0, 0.0), unread]), [1, 3]);
    }

    /// Reverses the order of the top n with logits far enough apart to decide it, or fails.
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
            for (i, c) in c[..n].iter_mut().enumerate() {
                c.score = if i == 0 { 8.0 } else { -8.0 - i as f32 };
                c.reranked = true;
            }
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
                c.score = if c.detail.rel_path == self.best {
                    8.0
                } else {
                    -8.0
                };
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

    /// Gives the file `best` a logit of 8 and the rest `rest`. `on_deep` runs when the pass to
    /// `DEEP_N` starts and says what it returns.
    struct Deep {
        best: String,
        rest: f32,
        pairs: Arc<std::sync::atomic::AtomicUsize>,
        on_deep: Box<dyn Fn() -> Result<(), RagError> + Send + Sync>,
    }

    impl Reranker for Deep {
        fn rerank(
            &self,
            q: &str,
            c: &mut Vec<Candidate>,
            n: usize,
            stop: &dyn Fn() -> bool,
        ) -> Result<(), RagError> {
            if n == DEEP_N {
                (self.on_deep)()?;
            }
            let scorer = Prefers {
                best: self.best.clone(),
                pairs: self.pairs.clone(),
            };
            scorer.rerank(q, c, n, stop)?;
            for c in c.iter_mut().filter(|c| c.reranked && c.score < 0.0) {
                c.score = self.rest;
            }
            Ok(())
        }
    }

    /// What `ground` gives for "apple banana" over `eight_docs`, whose last file only the deeper
    /// pass scores, and the pairs scored. `rest` is every other file's logit.
    fn grounded(
        depth: usize,
        rest: f32,
        anyway: bool,
        cancel: &CancellationToken,
        on_deep: impl Fn(&SearchService) -> Result<(), RagError> + Send + Sync + 'static,
    ) -> (Result<Grounding, RagError>, usize) {
        let (_dir, db) = eight_docs();
        let s = Arc::new(service(FakeEmbedder).with_ask_depth(depth));
        let fused = search(&s, &db, "apple banana", SearchMode::Hybrid, 10);
        let pairs = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let weak = Arc::downgrade(&s);
        s.set_reranker(Box::new(Deep {
            best: fused.hits[7].rel_path.clone(),
            rest,
            pairs: pairs.clone(),
            on_deep: Box::new(move || on_deep(&weak.upgrade().unwrap())),
        }));
        let filter = SearchFilter::default();
        let g = s.ground(&db, "apple banana", &filter, 10, anyway, cancel);
        (g, pairs.load(Ordering::Relaxed))
    }

    #[test]
    fn a_question_takes_its_sources_from_the_deeper_order_and_its_evidence_from_the_first() {
        // Equal logits leave no lead, so the first pass is Weak. The best file's 8 would be Strong.
        let (g, pairs) = grounded(DEEP_N, 1.0, true, &CancellationToken::new(), |_| Ok(()));
        let g = g.unwrap();
        assert_eq!(pairs, 8, "each pair once");
        assert_eq!(g.evidence, EvidenceLevel::Weak);
        assert_eq!(g.results.hits[0].score, 8.0);
        let cards: Vec<i64> = g.results.hits.iter().map(|h| h.chunk_id).collect();
        let sources: Vec<i64> = g.sources.iter().map(|s| s.chunk_id.0).collect();
        assert_eq!(sources, cards[..sources.len()], "one order for both");
    }

    #[test]
    fn a_question_the_model_is_not_asked_gets_no_deeper_rerank() {
        for (rest, anyway, level) in [
            (1.0, false, EvidenceLevel::Weak),
            (-8.0, false, EvidenceLevel::None),
            (-8.0, true, EvidenceLevel::None),
        ] {
            let (g, pairs) = grounded(DEEP_N, rest, anyway, &CancellationToken::new(), |_| {
                panic!("a deeper rerank ran")
            });
            let g = g.unwrap();
            assert_eq!((g.evidence, pairs), (level, TOP_N));
            assert!(!g.results.hits.is_empty() && !g.sources.is_empty());
        }
    }

    #[test]
    fn the_app_asks_from_the_top_search() {
        let depth = service(FakeEmbedder).ask_depth;
        let (g, pairs) = grounded(depth, 1.0, true, &CancellationToken::new(), |_| {
            panic!("a deeper rerank ran")
        });
        assert_eq!((g.unwrap().results.hits[0].score, pairs), (1.0, TOP_N));
    }

    #[test]
    fn a_failed_deeper_rerank_answers_from_the_first_sources() {
        let (g, pairs) = grounded(DEEP_N, 1.0, true, &CancellationToken::new(), |_| {
            Err(RagError::Tokenizer)
        });
        let g = g.unwrap();
        assert_eq!(pairs, TOP_N);
        assert_eq!(g.results.hits[0].score, 1.0);
        assert_eq!(g.sources[0].chunk_id.0, g.results.hits[0].chunk_id);
    }

    #[test]
    fn cancelling_the_question_stops_its_deeper_rerank_and_a_typed_search_does_not() {
        let cancel = CancellationToken::new();
        let c = cancel.clone();
        let (g, pairs) = grounded(DEEP_N, 1.0, true, &cancel, move |_| {
            c.cancel();
            Ok(())
        });
        assert!(matches!(g, Err(RagError::Cancelled)));
        assert_eq!(pairs, TOP_N);

        // What a keystroke and the search after it do to `turn`.
        let (g, pairs) = grounded(DEEP_N, 1.0, true, &CancellationToken::new(), |s| {
            s.stop_reranks();
            Ok(())
        });
        assert_eq!(g.unwrap().results.hits[0].score, 8.0);
        assert_eq!(pairs, 8);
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
    fn a_copied_file_is_listed_but_scored_and_cited_once() {
        let (_dir, db) = temp_db();
        let f = db.upsert_folder("/f", "f").unwrap();
        for name in ["a.txt", "a (1).txt", "sub/a.txt"] {
            add_doc(&db, f, name, &["apple banana"], &FakeEmbedder);
        }
        add_doc(&db, f, "b.txt", &["apple engine"], &FakeEmbedder);
        let s = service(FakeEmbedder);
        s.set_reranker(Box::new(Reverse(false)));
        let ask = |limit| {
            let (filter, cancel) = (SearchFilter::default(), CancellationToken::new());
            s.ground(&db, "apple banana", &filter, limit, false, &cancel)
                .unwrap()
        };
        let g = ask(10);
        let hits = &g.results.hits;
        assert_eq!(hits.len(), 4, "every file stays in the list");
        assert_eq!(hits.iter().filter(|h| h.reranked).count(), 2);
        assert_eq!(g.sources.len(), 2);
        // The copies follow their original.
        let at = hits.iter().position(|h| h.file_name != "b.txt").unwrap();
        assert!(hits[at].reranked);
        assert!(hits[at + 1..at + 3]
            .iter()
            .all(|h| h.file_name != "b.txt" && !h.reranked));
        // Copies leave the other passage its place, and are capped themselves.
        let g = ask(2);
        assert_eq!((g.results.hits.len(), g.sources.len()), (4, 2));

        let filter = SearchFilter::default();
        let (_, rest) = s.search_typed(&db, "apple banana", &filter, 10).unwrap();
        assert_eq!(rest.candidates.len(), 2);
        assert_eq!(rest.copies.len(), 2);

        s.set_reranker(Box::new(NoopReranker));
        let first = search(&s, &db, "apple banana", SearchMode::Hybrid, 1).hits;
        assert_eq!(first.len(), 2, "one passage and one copy of it");
    }

    #[test]
    fn an_edited_passage_is_scored_once_and_what_only_one_version_says_still_counts() {
        let (_dir, db) = temp_db();
        let f = db.upsert_folder("/f", "f").unwrap();
        let notice = "The tenant gives the landlord written notice of 30 days before moving out.";
        let edited = notice.replace("30", "60");
        let dropped = "Pets are welcome in the garden and on the ground floor.";
        let add = |name: &str, texts: &[&str], day: i64| {
            let d = add_doc(&db, f, name, texts, &FakeEmbedder);
            let stat = FileStat {
                size: 1,
                mtime_ns: day * 86_400_000_000_000,
            };
            db.update_stat(d, stat).unwrap();
        };
        add("lease_v1.txt", &[notice, dropped], 1);
        add("lease.txt", &[&edited, dropped], 2);
        // The same words in a document that is no version of the lease.
        add("letter.txt", &[&notice.replace("30", "90")], 3);

        let s = service(FakeEmbedder);
        let filter = SearchFilter::default();
        let (_, rest) = s
            .search_typed(&db, "tenant notice pets garden", &filter, 10)
            .unwrap();
        assert_eq!(rest.copies.len(), 2, "one of each pair of passages");
        assert_eq!(rest.candidates.len(), 3);
        assert!(rest
            .candidates
            .iter()
            .any(|c| c.detail.rel_path == "letter.txt"));

        let hits = search(&s, &db, "tenant notice", SearchMode::Hybrid, 10).hits;
        let at = |name| hits.iter().position(|h| h.file_name == name).unwrap();
        assert!(at("lease.txt") < at("lease_v1.txt"), "the newest is cited");

        assert!(shared(&pieces(notice), &pieces(&edited)) >= SAME_SHARE);
        assert!(shared(&pieces(notice), &pieces(dropped)) < SAME_SHARE);
        assert_eq!(shared(&pieces("a"), &pieces(notice)), 0.0);
    }

    #[test]
    fn a_text_that_versions_share_is_cited_from_the_newest() {
        let (_dir, db) = temp_db();
        let f = db.upsert_folder("/f", "f").unwrap();
        let day = 86_400_000_000_000;
        // Another document with the same clause, newer than both versions.
        for (name, days) in [("plan_v1.txt", 1), ("plan.txt", 2), ("other.txt", 3)] {
            let d = add_doc(&db, f, name, &["apple banana"], &FakeEmbedder);
            let stat = FileStat {
                size: 1,
                mtime_ns: days * day,
            };
            db.update_stat(d, stat).unwrap();
        }
        let hit = |name: &str, i: i64, days: i64| SearchHit {
            chunk_id: i,
            doc_id: i,
            file_name: name.into(),
            rel_path: name.into(),
            folder_label: String::new(),
            page: None,
            section_path: None,
            snippet: String::new(),
            highlights: Vec::new(),
            score: 0.0,
            match_kind: MatchKind::Keyword,
            reranked: false,
            modified: Some(days),
            version_group: if name == "other.txt" { i } else { 1 },
            referenced_by: None,
        };
        let first = SearchHit {
            score: 5.0,
            reranked: true,
            ..hit("plan_v1.txt", 1, 1)
        };
        let mut run = [first, hit("other.txt", 2, 3), hit("plan.txt", 3, 2)];
        lead_with_newest(&mut run);
        let shown = run
            .each_ref()
            .map(|h| (h.file_name.as_str(), h.score, h.reranked));
        assert_eq!(
            shown,
            [
                ("plan.txt", 5.0, true),
                ("other.txt", 0.0, false),
                ("plan_v1.txt", 0.0, false)
            ]
        );

        let hits = search(
            &service(FakeEmbedder),
            &db,
            "apple banana",
            SearchMode::Hybrid,
            10,
        )
        .hits;
        let at = |name| hits.iter().position(|h| h.file_name == name).unwrap();
        assert!(at("plan.txt") < at("plan_v1.txt"));
    }

    #[test]
    fn a_clause_two_files_name_and_share_is_added_once() {
        let (_dir, db, ..) = referencing_library();
        let f = db.upsert_folder("/f", "f").unwrap();
        let texts = ["apple banana 제5조 참조", "제5조(기간) rareword one"];
        let c = add_doc(&db, f, "c.txt", &texts, &Stub);
        assert!(db.refresh_refs(c).unwrap());
        let s = service(Stub).with_top_n(2);
        let r = search(&s, &db, "apple banana", SearchMode::Hybrid, 10);
        let named = |h: &&SearchHit| h.referenced_by.is_some() && h.snippet.starts_with("제5조");
        assert_eq!(r.hits.iter().filter(named).count(), 1);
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
        let off = service(Stub).with_top_n(1).without_references();
        let r = search(&off, &db, "apple banana", SearchMode::Hybrid, 10);
        assert_eq!(ids(&r), ids(&plain));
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
