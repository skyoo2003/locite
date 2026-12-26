// SPDX-License-Identifier: GPL-3.0-or-later
//! Chunk vectors (vec_chunks) and keyword search (chunks_fts) with one shared metadata filter.
//! Calls block; run them in `spawn_blocking` or a worker.

use std::collections::HashMap;
use std::path::Path;

use rusqlite::types::ToSql;

use crate::ingest::chunker::Chunk;
use crate::storage::analyzer::{grams, hangul_stems, query_terms};
use crate::storage::db::{ChunkId, Db, DocId};
use crate::storage::documents::insert_chunks;
use crate::storage::error::StorageError;
use crate::storage::references::RefKind;

/// The width migration 0001 gives `vec_chunks`, which the test embedders keep. The live width is
/// the active model's, set by `Db::sync_embedding_model` (ADR-077).
#[cfg(test)]
pub const DIM: usize = 384;
/// sqlite-vec's largest accepted `k` (SQLITE_VEC_VEC0_K_MAX).
const MAX_K: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "lowercase")]
pub enum KindFilter {
    Text,
    Pdf,
    #[serde(rename = "doc")]
    Docx,
    Image,
}

impl KindFilter {
    /// Stored `documents.ext` values for this kind; matches the parsers' `supports`.
    pub fn exts(self) -> &'static [&'static str] {
        match self {
            Self::Text => &["txt", "md", "markdown"],
            Self::Pdf => &["pdf"],
            Self::Docx => &["docx"],
            Self::Image => &["png", "jpg", "jpeg"],
        }
    }
}

/// Metadata constraints shared by `knn` and `keyword`. The query-operator parser and the
/// filter-chip UI convert into this. An empty vec or `None` means no constraint; fields are
/// ANDed. `exts` are lowercase without a dot, as stored in `documents.ext`. `modified_*`
/// compare `documents.mtime` (ns). After is inclusive, and before is exclusive.
#[derive(Debug, Default, Clone)]
pub struct SearchFilter {
    pub folders: Vec<i64>,
    pub exts: Vec<String>,
    pub kinds: Vec<KindFilter>,
    pub modified_after: Option<i64>,
    pub modified_before: Option<i64>,
    /// Phrases a chunk must contain, each matched as an FTS5 phrase (same tokens, in order).
    pub phrases: Vec<String>,
    /// Only these documents, such as those `changed:` keeps. Unlike the lists above, an empty
    /// vec matches nothing.
    pub docs: Option<Vec<i64>>,
}

/// Shared WHERE fragment over `documents d`. Values are bound, never spliced in.
macro_rules! filter_sql {
    () => {
        "d.folder_id IN (SELECT id FROM folders WHERE enabled = 1)
         AND (:folders IS NULL OR d.folder_id IN (SELECT value FROM json_each(:folders)))
         AND (:exts IS NULL OR d.ext IN (SELECT value FROM json_each(:exts)))
         AND (:kind_exts IS NULL OR d.ext IN (SELECT value FROM json_each(:kind_exts)))
         AND (:after IS NULL OR d.mtime >= :after)
         AND (:before IS NULL OR d.mtime < :before)
         AND (:docs IS NULL OR d.id IN (SELECT value FROM json_each(:docs)))
         AND (:phrases IS NULL OR c.id IN (SELECT rowid FROM chunks_fts WHERE chunks_fts MATCH :phrases))"
    };
}

const KNN_SQL: &str = concat!(
    "WITH knn AS (SELECT chunk_id, distance FROM vec_chunks WHERE embedding MATCH :q AND k = :fetch)
     SELECT knn.chunk_id, knn.distance FROM knn
     JOIN chunks c ON c.id = knn.chunk_id
     JOIN documents d ON d.id = c.doc_id
     WHERE ",
    filter_sql!(),
    " ORDER BY knn.distance LIMIT :k"
);

/// A reference target passes the search filter; a document target runs it with no `:phrases`.
const CHUNK_FILTER_SQL: &str = concat!(
    "SELECT 1 FROM chunks c JOIN documents d ON d.id = c.doc_id WHERE c.id = :id AND ",
    filter_sql!()
);
const DOC_FILTER_SQL: &str = concat!(
    "SELECT 1 FROM documents d JOIN chunks c ON c.doc_id = d.id WHERE d.id = :id AND ",
    filter_sql!()
);

/// A passage or document that a chunk names (migration 0014, `storage::references`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reference {
    /// The chunk that names the target.
    pub from: ChunkId,
    pub kind: RefKind,
    pub target_doc: DocId,
    /// None: the whole document, a file reference.
    pub target: Option<ChunkId>,
}

/// bm25 weight of a file-name or section-path match against one in the chunk text.
const TITLE_WEIGHT: f64 = 5.0;
macro_rules! keyword_sql {
    ($table:literal) => {
        concat!(
            "SELECT k.rowid, bm25(",
            $table,
            ", :title_weight, 1.0) AS s FROM ",
            $table,
            " k JOIN chunks c ON c.id = k.rowid
             JOIN documents d ON d.id = c.doc_id
             WHERE ",
            $table,
            " MATCH :q AND ",
            filter_sql!()
        )
    };
}
const TERMS_SQL: &str = keyword_sql!("chunks_terms");
const GRAMS_SQL: &str = keyword_sql!("chunks_grams");
const TOP_TERMS_SQL: &str = concat!(keyword_sql!("chunks_terms"), " ORDER BY s LIMIT :k");

/// What a search result shows about one chunk. Carries no absolute path.
#[derive(Debug, Clone)]
pub struct ChunkDetail {
    pub doc_id: DocId,
    pub text: String,
    pub page: Option<u32>,
    pub section_path: Option<String>,
    pub rel_path: String,
    /// The folder's label, else the last component of its path.
    pub folder_label: String,
    /// `documents.mtime` in ns.
    pub mtime: Option<i64>,
}

struct FilterParams {
    folders: Option<String>,
    exts: Option<String>,
    kind_exts: Option<String>,
    after: Option<i64>,
    before: Option<i64>,
    phrases: Option<String>,
    docs: Option<String>,
}

fn json_list<T: serde::Serialize>(v: &[T]) -> rusqlite::Result<Option<String>> {
    if v.is_empty() {
        return Ok(None);
    }
    serde_json::to_string(v)
        .map(Some)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))
}

impl FilterParams {
    fn new(f: &SearchFilter) -> rusqlite::Result<Self> {
        let kind_exts: Vec<&str> = f.kinds.iter().flat_map(|k| k.exts()).copied().collect();
        Ok(Self {
            folders: json_list(&f.folders)?,
            exts: json_list(&f.exts)?,
            kind_exts: json_list(&kind_exts)?,
            after: f.modified_after,
            before: f.modified_before,
            phrases: phrase_query(&f.phrases),
            docs: match &f.docs {
                Some(d) => Some(
                    serde_json::to_string(d)
                        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?,
                ),
                None => None,
            },
        })
    }

    fn named(&self) -> Vec<(&'static str, &dyn ToSql)> {
        vec![
            (":folders", &self.folders),
            (":exts", &self.exts),
            (":kind_exts", &self.kind_exts),
            (":after", &self.after),
            (":before", &self.before),
            (":phrases", &self.phrases),
            (":docs", &self.docs),
        ]
    }
}

/// One vector per chunk. vec0 rejects a vector whose width is not the table's.
pub(crate) fn shape_ok(chunks: &[Chunk], embeddings: &[Vec<f32>]) -> bool {
    embeddings.len() == chunks.len()
}

pub(crate) fn to_blob(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// Plain mean of equally wide vector blobs; `None` when there are none.
pub(crate) fn mean_vector(blobs: &[Vec<u8>]) -> Result<Option<Vec<f32>>, StorageError> {
    let Some(first) = blobs.first() else {
        return Ok(None);
    };
    let mut sum = vec![0f32; first.len() / 4];
    for b in blobs {
        if b.len() != sum.len() * 4 {
            return Err(StorageError::EmbeddingShape);
        }
        for (s, x) in sum.iter_mut().zip(b.as_chunks::<4>().0) {
            *s += f32::from_le_bytes(*x);
        }
    }
    let n = blobs.len() as f32;
    Ok(Some(sum.into_iter().map(|s| s / n).collect()))
}

fn sql_int(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// Each whitespace token as a quoted FTS5 string, so operators and syntax match literally.
/// Tokens are ORed so bm25 ranks partial matches (eval: Hybrid Recall@5 rose from 0.88 to 0.92). Tokens without an alphanumeric char are dropped.
fn fts_query(query: &str) -> String {
    query_terms(query)
        .iter()
        .map(|t| format!("\"{}\"", t.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" OR ")
}

/// Each Hangul word that the dictionary splits as the phrase of its bigrams, ORed. A word that is
/// a term as it stands would count twice and push the other words of the query down.
fn gram_query(query: &str) -> String {
    let terms = query_terms(query);
    hangul_stems(query)
        .iter()
        .filter(|s| !terms.contains(s))
        .map(|s| format!("\"{}\"", grams(s)))
        .collect::<Vec<_>>()
        .join(" OR ")
}

/// Each phrase as a quoted FTS5 string, ANDed. Phrases without an alphanumeric char are dropped.
fn phrase_query(phrases: &[String]) -> Option<String> {
    let q = phrases
        .iter()
        .filter(|p| p.chars().any(char::is_alphanumeric))
        .map(|p| format!("\"{}\"", p.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" AND ");
    (!q.is_empty()).then_some(q)
}

impl Db {
    /// Replaces the doc's chunks and their vectors in one transaction; any error rolls it back.
    pub fn upsert_document_chunks(
        &self,
        doc: DocId,
        chunks: &[Chunk],
        embeddings: &[Vec<f32>],
    ) -> Result<(), StorageError> {
        if !shape_ok(chunks, embeddings) {
            return Err(StorageError::EmbeddingShape);
        }
        self.write(|c| {
            let tx = c.transaction()?;
            // The chunks_ad trigger clears the matching fts and vec rows.
            tx.execute("DELETE FROM chunks WHERE doc_id = ?1", [doc.0])?;
            tx.execute("DELETE FROM doc_terms WHERE doc_id = ?1", [doc.0])?;
            tx.execute("DELETE FROM doc_refs WHERE doc_id = ?1", [doc.0])?;
            insert_chunks(&tx, doc, chunks, embeddings)?;
            tx.commit()
        })?;
        Ok(())
    }

    /// Up to `k` nearest chunks by L2 distance (lower is closer) that pass `filter`.
    pub fn knn(
        &self,
        query: &[f32],
        k: usize,
        filter: &SearchFilter,
    ) -> Result<Vec<(ChunkId, f32)>, StorageError> {
        if k == 0 {
            return Ok(Vec::new());
        }
        let q = to_blob(query);
        let k_sql = sql_int(k);
        // shortcut: the filter runs after a raw KNN of at most MAX_K rows, so a filter that keeps
        // fewer than k of the MAX_K nearest returns short; upgrade to vec0 partition/metadata
        // columns (new migration) if narrow filters on large libraries come back short.
        let mut fetch = k.saturating_mul(4).min(MAX_K);
        let mut total: Option<usize> = None;
        self.read(|c| {
            let fp = FilterParams::new(filter)?;
            let mut stmt = c.prepare_cached(KNN_SQL)?;
            loop {
                let fetch_sql = sql_int(fetch);
                let mut p = fp.named();
                p.extend([
                    (":q", &q as &dyn ToSql),
                    (":fetch", &fetch_sql),
                    (":k", &k_sql),
                ]);
                let rows = stmt
                    .query_map(p.as_slice(), |r| {
                        Ok((ChunkId(r.get(0)?), r.get::<_, f64>(1)? as f32))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                if rows.len() >= k || fetch >= MAX_K {
                    return Ok(rows);
                }
                // chunks bounds vec_chunks (one vector per chunk), and its count is cheap.
                let total = match total {
                    Some(t) => t,
                    None => {
                        let n: i64 =
                            c.query_row("SELECT count(*) FROM chunks", [], |r| r.get(0))?;
                        *total.insert(usize::try_from(n).unwrap_or(usize::MAX))
                    }
                };
                if fetch >= total {
                    return Ok(rows);
                }
                fetch = fetch.saturating_mul(4).min(MAX_K);
            }
        })
    }

    /// Up to `k` chunks matching any analyzer term of `query` (stopwords dropped), or holding one
    /// of its Hangul words inside a longer word, by bm25
    /// over the file name, section path, and text (lower is better). FTS syntax in `query` is
    /// never interpreted.
    pub fn keyword(
        &self,
        query: &str,
        k: usize,
        filter: &SearchFilter,
    ) -> Result<Vec<(ChunkId, f64)>, StorageError> {
        let rows = self.keyword_parts(query, k, filter)?;
        Ok(rows.into_iter().map(|(id, t, g)| (id, t + g)).collect())
    }

    /// `keyword` with its two bm25 parts apart: the terms, and the words inside longer ones.
    pub fn keyword_parts(
        &self,
        query: &str,
        k: usize,
        filter: &SearchFilter,
    ) -> Result<Vec<(ChunkId, f64, f64)>, StorageError> {
        let (terms, grams) = (fts_query(query), gram_query(query));
        if k == 0 {
            return Ok(Vec::new());
        }
        self.read(|c| {
            let fp = FilterParams::new(filter)?;
            let run = |sql: &str, q: &str, k: Option<i64>| -> rusqlite::Result<Vec<_>> {
                if q.is_empty() {
                    return Ok(Vec::new());
                }
                let mut p = fp.named();
                p.extend([(":q", &q as &dyn ToSql), (":title_weight", &TITLE_WEIGHT)]);
                p.extend(k.as_ref().map(|k| (":k", k as &dyn ToSql)));
                c.prepare_cached(sql)?
                    .query_map(p.as_slice(), |r| Ok((ChunkId(r.get(0)?), r.get(1)?)))?
                    .collect()
            };
            if grams.is_empty() {
                let rows: Vec<(ChunkId, f64)> = run(TOP_TERMS_SQL, &terms, Some(sql_int(k)))?;
                return Ok(rows.into_iter().map(|(id, s)| (id, s, 0.0)).collect());
            }
            // Added up here: grouping or sorting every match in SQL took p95 from 61 to about 180 ms
            // over 50,000 chunks.
            let mut scores: HashMap<ChunkId, (f64, f64)> = HashMap::new();
            for (id, s) in run(TERMS_SQL, &terms, None)? {
                scores.entry(id).or_default().0 = s;
            }
            for (id, s) in run(GRAMS_SQL, &grams, None)? {
                scores.entry(id).or_default().1 = s;
            }
            let mut rows: Vec<_> = scores.into_iter().map(|(id, (t, g))| (id, t, g)).collect();
            rows.sort_by(|a, b| {
                (a.1 + a.2)
                    .total_cmp(&(b.1 + b.2))
                    .then(a.0 .0.cmp(&b.0 .0))
            });
            rows.truncate(k);
            Ok(rows)
        })
    }

    /// Details for `ids` in one query. Ids with no chunk row, or whose folder is disabled, are
    /// absent from the map, as they are from search.
    pub fn chunk_details(
        &self,
        ids: &[ChunkId],
    ) -> Result<HashMap<ChunkId, ChunkDetail>, StorageError> {
        let raw: Vec<i64> = ids.iter().map(|c| c.0).collect();
        let rows = self.read(|c| {
            let ids = json_list(&raw)?;
            c.prepare_cached(
                "SELECT c.id, c.doc_id, c.text, c.page, c.section_path, d.rel_path, f.label,
                        f.path, d.mtime
                 FROM chunks c
                 JOIN documents d ON d.id = c.doc_id
                 JOIN folders f ON f.id = d.folder_id
                 WHERE c.id IN (SELECT value FROM json_each(?1)) AND f.enabled = 1",
            )?
            .query_map([ids], |r| {
                let label: Option<String> = r.get(6)?;
                let path: String = r.get(7)?;
                let folder_label = label.unwrap_or_else(|| {
                    Path::new(&path)
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                });
                Ok((
                    ChunkId(r.get(0)?),
                    ChunkDetail {
                        doc_id: DocId(r.get(1)?),
                        text: r.get(2)?,
                        page: r.get(3)?,
                        section_path: r.get(4)?,
                        rel_path: r.get(5)?,
                        folder_label,
                        mtime: r.get(8)?,
                    },
                ))
            })?
            .collect::<rusqlite::Result<HashMap<_, _>>>()
        })?;
        Ok(rows)
    }

    /// What the chunks `from` name, in the order of `from` then where in the chunk. A key
    /// resolves only when it is unambiguous: a section, table, or term to the one anchor with
    /// that key in the scope document (the source's own, or the one document whose name the
    /// scope is); a file to the one document of that name other than the source's. Targets
    /// that are their own source chunk, repeat an earlier target, or fail `filter` are left out.
    pub fn references(
        &self,
        from: &[ChunkId],
        filter: &SearchFilter,
    ) -> Result<Vec<Reference>, StorageError> {
        if from.is_empty() {
            return Ok(Vec::new());
        }
        let raw: Vec<i64> = from.iter().map(|c| c.0).collect();
        self.read(|c| {
            let mut mentions: Vec<(i64, i64, String, String, Option<String>)> = c
                .prepare_cached(
                    "SELECT chunk_id, doc_id, kind, key, scope FROM chunk_refs
                     WHERE chunk_id IN (SELECT value FROM json_each(?1)) ORDER BY start_offset",
                )?
                .query_map([json_list(&raw)?], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })?
                .collect::<rusqlite::Result<_>>()?;
            mentions.sort_by_key(|m| raw.iter().position(|&id| id == m.0));
            let fp = FilterParams::new(filter)?;
            let doc_fp = FilterParams {
                phrases: None,
                ..FilterParams::new(filter)?
            };
            let mut named =
                c.prepare_cached("SELECT doc_id FROM doc_refs WHERE name_key = ?1 LIMIT 2")?;
            let mut anchor = c.prepare_cached(
                "SELECT chunk_id FROM ref_anchors WHERE doc_id = ?1 AND key = ?2 LIMIT 2",
            )?;
            let mut chunk_ok = c.prepare_cached(CHUNK_FILTER_SQL)?;
            let mut doc_ok = c.prepare_cached(DOC_FILTER_SQL)?;
            /// The one row, None for none or several.
            fn one(rows: rusqlite::Result<Vec<i64>>) -> rusqlite::Result<Option<i64>> {
                rows.map(|r| if let [x] = r[..] { Some(x) } else { None })
            }
            let mut seen = std::collections::HashSet::new();
            let mut out = Vec::new();
            for (chunk, doc, kind, key, scope) in mentions {
                let Some(kind) = RefKind::parse(&kind) else {
                    continue;
                };
                let mut doc_named = |k: &str| one(named.query_map([k], |r| r.get(0))?.collect());
                let (target_doc, target) = if kind == RefKind::File {
                    match doc_named(&key)? {
                        Some(d) if d != doc => (d, None),
                        _ => continue,
                    }
                } else {
                    let scoped = match &scope {
                        None => doc,
                        Some(s) => match doc_named(s)? {
                            Some(d) => d,
                            None => continue,
                        },
                    };
                    let rows = anchor.query_map(rusqlite::params![scoped, key], |r| r.get(0))?;
                    match one(rows.collect())? {
                        Some(t) if t != chunk => (scoped, Some(t)),
                        _ => continue,
                    }
                };
                if !seen.insert((target_doc, target)) {
                    continue;
                }
                let passes = match target {
                    Some(t) => {
                        let mut p = fp.named();
                        p.push((":id", &t));
                        chunk_ok.exists(p.as_slice())?
                    }
                    None => {
                        let mut p = doc_fp.named();
                        p.push((":id", &target_doc));
                        doc_ok.exists(p.as_slice())?
                    }
                };
                if passes {
                    out.push(Reference {
                        from: ChunkId(chunk),
                        kind,
                        target_doc: DocId(target_doc),
                        target: target.map(ChunkId),
                    });
                }
            }
            Ok(out)
        })
    }

    /// Mean of the doc's chunk vectors, scaled to unit length so cosine scores match chunk
    /// scale (a zero mean stays zero); `None` when it has none.
    pub fn doc_vector(&self, doc: DocId) -> Result<Option<Vec<f32>>, StorageError> {
        let blobs: Vec<Vec<u8>> = self.read(|c| {
            c.prepare(
                "SELECT v.embedding FROM chunks c JOIN vec_chunks v ON v.chunk_id = c.id
                 WHERE c.doc_id = ?1",
            )?
            .query_map([doc.0], |r| r.get(0))?
            .collect()
        })?;
        let mean = mean_vector(&blobs)?;
        Ok(mean.map(|v| {
            let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
            if norm == 0.0 {
                v
            } else {
                v.into_iter().map(|x| x / norm).collect()
            }
        }))
    }

    /// The chunk joined with up to `before` and `after` neighbors of its document (at most
    /// [`MAX_CONTEXT_CHUNKS`] each), for a preview. None if gone, or if its folder is disabled,
    /// as search leaves those out.
    pub fn expand_context(
        &self,
        id: ChunkId,
        before: u32,
        after: u32,
    ) -> Result<Option<ExpandedContext>, StorageError> {
        let rows: Vec<ContextChunk> = self.read(|c| {
            c.prepare_cached(
                "SELECT n.start_offset, n.end_offset, n.page, n.text, n.id = c.id
                 FROM chunks c
                 JOIN documents d ON d.id = c.doc_id
                 JOIN chunks n ON n.doc_id = c.doc_id
                  AND n.chunk_index BETWEEN c.chunk_index - ?2 AND c.chunk_index + ?3
                 WHERE c.id = ?1
                   AND d.folder_id IN (SELECT id FROM folders WHERE enabled = 1)
                 ORDER BY n.chunk_index",
            )?
            .query_map(
                rusqlite::params![
                    id.0,
                    before.min(MAX_CONTEXT_CHUNKS),
                    after.min(MAX_CONTEXT_CHUNKS)
                ],
                |r| {
                    Ok(ContextChunk {
                        start: r.get(0)?,
                        end: r.get(1)?,
                        page: r.get(2)?,
                        text: r.get(3)?,
                        hit: r.get(4)?,
                    })
                },
            )?
            .collect()
        })?;
        Ok(join_chunks(&rows))
    }
}

/// Neighbors `expand_context` joins on each side at most.
pub const MAX_CONTEXT_CHUNKS: u32 = 3;

struct ContextChunk {
    /// `char` offsets into the document text, as the chunker set them.
    start: i64,
    end: i64,
    page: Option<u32>,
    text: String,
    hit: bool,
}

/// Joins chunks in document order. Each overlap is kept once, so the text reads as the
/// document did; a gap between chunks (only whitespace, which no chunk holds) becomes one `\n`.
fn join_chunks(parts: &[ContextChunk]) -> Option<ExpandedContext> {
    let hit_at = parts.iter().position(|p| p.hit)?;
    let utf16 = |s: &str| s.encode_utf16().count() as u32;
    let mut out = ExpandedContext {
        text: String::new(),
        hit: (0, 0),
        start_page: parts[0].page,
        page_breaks: Vec::new(),
        before: hit_at as u32,
        after: (parts.len() - hit_at - 1) as u32,
    };
    let mut len = 0;
    let mut page = parts[0].page;
    let mut emitted_to: Option<i64> = None;
    for (i, p) in parts.iter().enumerate() {
        let chars = p.text.chars().count();
        let skip = match emitted_to {
            Some(end) if p.start > end => {
                out.text.push('\n');
                len += 1;
                0
            }
            Some(end) => (end - p.start).clamp(0, chars as i64) as usize,
            None => 0,
        };
        if p.page != page {
            out.page_breaks.push(PageBreak {
                at: len,
                page: p.page,
            });
            page = p.page;
        }
        let (overlap, rest) = p.text.split_at(
            p.text
                .char_indices()
                .nth(skip)
                .map_or(p.text.len(), |(b, _)| b),
        );
        if i == hit_at {
            // The overlap is the end of the text already out, so the chunk starts there.
            out.hit.0 = len - utf16(overlap);
        }
        out.text.push_str(rest);
        len += utf16(rest);
        if i == hit_at {
            out.hit.1 = len;
        }
        emitted_to = Some(emitted_to.map_or(p.end, |e| e.max(p.end)));
    }
    Some(out)
}

/// A hit's chunk joined with its neighbors' text, for the preview and a copy with context.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct ExpandedContext {
    pub text: String,
    /// `[start, end)` of the hit's own chunk in `text`, in UTF-16 code units.
    pub hit: (u32, u32),
    /// The page `text` starts on; None for a document without pages.
    pub start_page: Option<u32>,
    /// Where `text` moves to another page, in order.
    pub page_breaks: Vec<PageBreak>,
    /// Neighbors joined on each side; fewer than asked at the document's start or end.
    pub before: u32,
    pub after: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct PageBreak {
    /// UTF-16 offset in `text` where the page starts.
    pub at: u32,
    pub page: Option<u32>,
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use rusqlite::params;

    use super::*;
    use crate::rag::embedder::{Embedder, FakeEmbedder};
    use crate::storage::db::tests::temp_db;

    fn folder(db: &Db, path: &str) -> i64 {
        db.write(|c| {
            c.execute(
                "INSERT INTO folders(path, added_at, status) VALUES (?1, 0, 'active')",
                [path],
            )?;
            Ok(c.last_insert_rowid())
        })
        .unwrap()
    }

    fn doc(db: &Db, folder: i64, rel: &str, ext: &str, mtime: i64) -> DocId {
        db.write(|c| {
            c.execute(
                "INSERT INTO documents(folder_id, rel_path, ext, mtime, status)
                 VALUES (?1, ?2, ?3, ?4, 'indexed')",
                params![folder, rel, ext, mtime],
            )?;
            Ok(DocId(c.last_insert_rowid()))
        })
        .unwrap()
    }

    fn chunks(doc: DocId, texts: &[&str]) -> Vec<Chunk> {
        texts
            .iter()
            .enumerate()
            .map(|(i, t)| Chunk {
                doc_id: doc,
                chunk_index: i as u32,
                page: None,
                section_path: None,
                start_offset: 0,
                end_offset: t.chars().count() as u32,
                bbox: None,
                text: (*t).to_string(),
                sha256: [0; 32],
            })
            .collect()
    }

    fn embed(texts: &[&str]) -> Vec<Vec<f32>> {
        FakeEmbedder.embed_passages(texts).unwrap()
    }

    fn upsert(db: &Db, d: DocId, texts: &[&str]) {
        db.upsert_document_chunks(d, &chunks(d, texts), &embed(texts))
            .unwrap();
    }

    fn count(db: &Db, sql: &str) -> i64 {
        db.read(|c| c.query_row(sql, [], |r| r.get(0))).unwrap()
    }

    /// (chunks, vec_chunks, chunks_fts) row counts.
    fn counts(db: &Db) -> (i64, i64, i64) {
        (
            count(db, "SELECT count(*) FROM chunks"),
            count(db, "SELECT count(*) FROM vec_chunks"),
            count(db, "SELECT count(*) FROM chunks_fts"),
        )
    }

    fn fts_hits(db: &Db, q: &str) -> i64 {
        db.read(|c| {
            c.query_row(
                "SELECT count(*) FROM chunks_fts WHERE chunks_fts MATCH ?1",
                [q],
                |r| r.get(0),
            )
        })
        .unwrap()
    }

    fn doc_of(db: &Db, id: ChunkId) -> DocId {
        DocId(
            db.read(|c| {
                c.query_row("SELECT doc_id FROM chunks WHERE id = ?1", [id.0], |r| {
                    r.get(0)
                })
            })
            .unwrap(),
        )
    }

    fn query(text: &str) -> Vec<f32> {
        FakeEmbedder.embed_query(text).unwrap()
    }

    fn part(start: i64, text: &str, page: Option<u32>, hit: bool) -> ContextChunk {
        ContextChunk {
            start,
            end: start + text.chars().count() as i64,
            page,
            text: text.into(),
            hit,
        }
    }

    #[test]
    fn join_keeps_each_overlap_once_and_marks_the_hit_in_utf16() {
        // Document "가나 😀다 라마 바사": chunks overlap by one word.
        let parts = [
            part(0, "가나 😀다", None, false),
            part(3, "😀다 라마", None, true),
            part(6, "라마 바사", None, false),
        ];
        let ctx = join_chunks(&parts).unwrap();
        assert_eq!(ctx.text, "가나 😀다 라마 바사");
        // "가나 " is 3 code units; "😀다 라마" is 6 (the emoji takes two).
        assert_eq!(ctx.hit, (3, 9));
        let units: Vec<u16> = ctx.text.encode_utf16().collect();
        assert_eq!(String::from_utf16_lossy(&units[3..9]), "😀다 라마");
        assert_eq!((ctx.before, ctx.after, ctx.page_breaks.len()), (1, 1, 0));
    }

    #[test]
    fn join_at_the_documents_first_and_last_chunk() {
        let first = join_chunks(&[
            part(0, "aaaa bbbb", None, true),
            part(5, "bbbb cccc", None, false),
        ])
        .unwrap();
        assert_eq!((first.text.as_str(), first.hit), ("aaaa bbbb cccc", (0, 9)));
        assert_eq!((first.before, first.after), (0, 1));
        let last = join_chunks(&[
            part(0, "aaaa bbbb", None, false),
            part(5, "bbbb cccc", None, true),
        ])
        .unwrap();
        assert_eq!((last.text.as_str(), last.hit), ("aaaa bbbb cccc", (5, 14)));
        assert_eq!((last.before, last.after), (1, 0));
        let alone = join_chunks(&[part(0, "only", Some(1), true)]).unwrap();
        assert_eq!(
            (alone.text.as_str(), alone.hit, alone.start_page),
            ("only", (0, 4), Some(1))
        );
        assert_eq!(join_chunks(&[part(0, "no hit", None, false)]), None);
    }

    #[test]
    fn a_page_change_is_a_break_after_the_gap() {
        let ctx = join_chunks(&[
            part(0, "end of one.", Some(1), false),
            part(12, "start of two", Some(2), true),
        ])
        .unwrap();
        assert_eq!(ctx.text, "end of one.\nstart of two");
        assert_eq!(
            ctx.page_breaks,
            vec![PageBreak {
                at: 12,
                page: Some(2)
            }]
        );
        assert_eq!((ctx.start_page, ctx.hit), (Some(1), (12, 24)));
    }

    /// A PDF-like document: two long pages and a short one, chunked as the app chunks it.
    fn chunked_doc(db: &Db, d: DocId) -> (String, Vec<ChunkId>) {
        use crate::ingest::chunker::{chunk, doc_text, CharApprox, ChunkerConfig};
        use crate::ingest::parser::{DocKind, DocMeta, Locator, ParsedDocument, TextUnit};
        let page = |n: u32, words: usize| TextUnit {
            locator: Locator::Page(n),
            text: (0..words)
                .map(|i| format!("Clause {n}.{i} binds the 계약 parties."))
                .collect::<Vec<_>>()
                .join(" "),
            spans: Vec::new(),
        };
        let parsed = ParsedDocument {
            kind: DocKind::Pdf,
            units: vec![page(1, 80), page(2, 80), page(3, 4)],
            meta: DocMeta {
                title: None,
                created: None,
                modified: None,
            },
            pages: Vec::new(),
        };
        let cs = chunk(d, &parsed, &ChunkerConfig::default(), &CharApprox);
        let texts: Vec<&str> = cs.iter().map(|c| c.text.as_str()).collect();
        db.upsert_document_chunks(d, &cs, &embed(&texts)).unwrap();
        let ids = db
            .read(|c| {
                c.prepare("SELECT id FROM chunks WHERE doc_id = ?1 ORDER BY chunk_index")?
                    .query_map([d.0], |r| r.get(0).map(ChunkId))?
                    .collect()
            })
            .unwrap();
        (doc_text(&parsed), ids)
    }

    #[test]
    fn expanded_text_matches_the_original_document() {
        let (_dir, db) = temp_db();
        let f = folder(&db, "/f");
        let d = doc(&db, f, "a.pdf", "pdf", 1);
        let (original, ids) = chunked_doc(&db, d);
        let n = ids.len();
        assert!((5..=7).contains(&n), "{n} chunks");

        // Three on each side of the middle chunk cover the whole document.
        let mid = db.expand_context(ids[n / 2], 3, 3).unwrap().unwrap();
        assert_eq!(mid.text, original);
        assert_eq!(mid.start_page, Some(1));
        let pages: Vec<Option<u32>> = mid.page_breaks.iter().map(|b| b.page).collect();
        assert_eq!(pages, vec![Some(2), Some(3)]);
        for b in &mid.page_breaks {
            let units: Vec<u16> = mid.text.encode_utf16().collect();
            let rest = String::from_utf16(&units[b.at as usize..]).unwrap();
            assert!(rest.starts_with(&format!("Clause {}.0 ", b.page.unwrap())));
        }

        // Every chunk's own range is its exact text, and nothing reaches past the document.
        for (i, &id) in ids.iter().enumerate() {
            let ctx = db.expand_context(id, 9, 9).unwrap().unwrap();
            let own: String = db
                .read(|c| {
                    c.query_row("SELECT text FROM chunks WHERE id = ?1", [id.0], |r| {
                        r.get(0)
                    })
                })
                .unwrap();
            let units: Vec<u16> = ctx.text.encode_utf16().collect();
            assert_eq!(
                String::from_utf16(&units[ctx.hit.0 as usize..ctx.hit.1 as usize]).unwrap(),
                own
            );
            assert_eq!(ctx.before as usize, i.min(3), "chunk {i}");
            assert_eq!(ctx.after as usize, (n - 1 - i).min(3), "chunk {i}");
            assert!(original.contains(&ctx.text), "chunk {i}");
        }
        let first = db.expand_context(ids[0], 1, 1).unwrap().unwrap();
        assert!(original.starts_with(&first.text));
        let last = db.expand_context(ids[n - 1], 1, 1).unwrap().unwrap();
        assert!(original.ends_with(&last.text));
        assert_eq!(
            (last.after, last.hit.1 as usize),
            (0, last.text.encode_utf16().count())
        );

        assert_eq!(db.expand_context(ChunkId(9999), 1, 1).unwrap(), None);
        db.set_folder_enabled(f, false).unwrap();
        assert_eq!(db.expand_context(ids[0], 1, 1).unwrap(), None);
    }

    #[test]
    fn reupsert_leaves_exactly_the_new_chunks() {
        let (_dir, db) = temp_db();
        let f = folder(&db, "/f");
        let d = doc(&db, f, "a.txt", "txt", 1);
        let other = doc(&db, f, "b.txt", "txt", 1);
        upsert(&db, other, &["otherdoc"]);

        upsert(&db, d, &["alpha one", "alpha two", "alpha three"]);
        upsert(&db, d, &["alpha one", "alpha two", "alpha three"]);
        assert_eq!(counts(&db), (4, 4, 4));
        assert_eq!(fts_hits(&db, "alpha"), 3);

        upsert(&db, d, &["bravo one", "bravo two"]);
        assert_eq!(counts(&db), (3, 3, 3));
        assert_eq!(fts_hits(&db, "alpha"), 0);
        assert_eq!(fts_hits(&db, "bravo"), 2);
        assert_eq!(fts_hits(&db, "otherdoc"), 1);
        assert_eq!(
            count(
                &db,
                "SELECT count(*) FROM vec_chunks v JOIN chunks c ON c.id = v.chunk_id"
            ),
            3
        );
        db.write(|c| {
            c.execute(
                "INSERT INTO chunks_fts(chunks_fts, rank) VALUES ('integrity-check', 1)",
                [],
            )
        })
        .unwrap();
    }

    #[test]
    fn delete_document_and_empty_upsert_clear_all_three_tables() {
        let (_dir, db) = temp_db();
        let f = folder(&db, "/f");
        let d = doc(&db, f, "a.txt", "txt", 1);
        upsert(&db, d, &["alpha one", "alpha two"]);
        db.upsert_document_chunks(d, &[], &[]).unwrap();
        assert_eq!(counts(&db), (0, 0, 0));
        assert_eq!(fts_hits(&db, "alpha"), 0);

        upsert(&db, d, &["alpha one", "alpha two"]);
        db.delete_document(d).unwrap();
        assert_eq!(counts(&db), (0, 0, 0));
        assert_eq!(fts_hits(&db, "alpha"), 0);
    }

    #[test]
    fn failed_upsert_rolls_back() {
        let (_dir, db) = temp_db();
        let f = folder(&db, "/f");
        let d = doc(&db, f, "a.txt", "txt", 1);
        upsert(&db, d, &["alpha one", "alpha two"]);

        let mut dup = chunks(d, &["bravo one", "bravo two"]);
        dup[1].chunk_index = 0;
        assert!(matches!(
            db.upsert_document_chunks(d, &dup, &embed(&["bravo one", "bravo two"])),
            Err(StorageError::Sqlite(_))
        ));
        let wrong_count = db.upsert_document_chunks(d, &chunks(d, &["x"]), &[]);
        assert!(matches!(wrong_count, Err(StorageError::EmbeddingShape)));
        let wrong_dim = db.upsert_document_chunks(d, &chunks(d, &["x"]), &[vec![0.0; 3]]);
        assert!(matches!(wrong_dim, Err(StorageError::Sqlite(_))));

        assert_eq!(counts(&db), (2, 2, 2));
        assert_eq!(fts_hits(&db, "alpha"), 2);
        assert_eq!(fts_hits(&db, "bravo"), 0);
        assert_eq!(
            db.knn(&query("alpha one"), 5, &SearchFilter::default())
                .unwrap()
                .len(),
            2
        );
    }

    #[test]
    fn keyword_treats_fts_syntax_literally() {
        let (_dir, db) = temp_db();
        let f = folder(&db, "/f");
        let d = doc(&db, f, "a.txt", "txt", 1);
        upsert(&db, d, &["we met near the river", "word list here"]);
        let all = SearchFilter::default();
        for q in [
            "\"",
            "*",
            "NEAR",
            "-",
            ":",
            "NEAR(a b)",
            "foo:bar",
            "\"unbalanced",
            "a - b",
            "***",
        ] {
            assert!(db.keyword(q, 5, &all).is_ok(), "query {q:?} failed");
        }
        assert!(db.keyword("***", 5, &all).unwrap().is_empty());
        let near = db.keyword("NEAR", 5, &all).unwrap();
        assert_eq!(near.len(), 1);
        let near_text: String = db
            .read(|c| {
                c.query_row(
                    "SELECT text FROM chunks WHERE id = ?1",
                    [near[0].0 .0],
                    |r| r.get(0),
                )
            })
            .unwrap();
        assert!(near_text.contains("near"));
        // `-word` is a literal token, not an exclusion.
        assert_eq!(db.keyword("here -word", 5, &all).unwrap().len(), 1);
        assert_eq!(db.keyword("met river", 5, &all).unwrap().len(), 1);
        assert_eq!(db.keyword("met list", 5, &all).unwrap().len(), 2);
        assert!(db.keyword("absent zzz", 5, &all).unwrap().is_empty());
        assert!(db.keyword("river", 0, &all).unwrap().is_empty());
    }

    #[test]
    fn keyword_matches_korean_morphemes_and_file_names() {
        let (_dir, db) = temp_db();
        let f = folder(&db, "/f");
        let d = doc(&db, f, "근로기준법.md", "md", 1);
        upsert(&db, d, &["계약서를 해지할 수 있다", "무관한 문장"]);
        let other = doc(&db, f, "other.md", "md", 1);
        upsert(&db, other, &["계약 없음"]);
        let all = SearchFilter::default();
        let hit = db.keyword("계약서", 5, &all).unwrap();
        assert_eq!(
            hit.len(),
            1,
            "the particle in 계약서를 must not block a match"
        );
        // A file-name match ranks every chunk of that file above a text-only match elsewhere.
        let by_title = db.keyword("근로기준법 계약", 5, &all).unwrap();
        assert_eq!(by_title.len(), 3);
        let ids: Vec<_> = by_title.iter().map(|h| h.0).collect();
        let doc_of = |id: ChunkId| -> i64 {
            db.read(|c| {
                c.query_row("SELECT doc_id FROM chunks WHERE id = ?1", [id.0], |r| {
                    r.get(0)
                })
            })
            .unwrap()
        };
        assert_eq!(doc_of(ids[2]), other.0);
        db.write(|c| c.execute("DELETE FROM documents WHERE id = ?1", [d.0]))
            .unwrap();
        assert!(db.keyword("근로기준법", 5, &all).unwrap().is_empty());
        assert_eq!(
            count(
                &db,
                "SELECT count(*) FROM chunks_terms WHERE chunks_terms MATCH '해지'"
            ),
            0
        );
    }

    #[test]
    fn keyword_finds_a_korean_word_inside_a_longer_one() {
        let (_dir, db) = temp_db();
        let f = folder(&db, "/f");
        let inside = doc(&db, f, "a.md", "md", 1);
        upsert(
            &db,
            inside,
            &["고객만족도조사결과를 냈다", "쿠버네티스를 쓴다"],
        );
        let other = doc(&db, f, "출장비정산서.md", "md", 1);
        upsert(&db, other, &["네 명이 쿠션 두 개를 샀다"]);
        let all = SearchFilter::default();
        let hits = |q: &str, f: &SearchFilter| -> Vec<DocId> {
            let hits = db.keyword(q, 5, f).unwrap();
            hits.into_iter().map(|(c, _)| doc_of(&db, c)).collect()
        };
        assert_eq!(hits("만족도조사", &all), [inside]);
        assert_eq!(hits("버네티스", &all)[0], inside);
        assert_eq!(hits("비정산서", &all)[0], other, "in a file name");
        let elsewhere = SearchFilter {
            docs: Some(vec![other.0]),
            ..SearchFilter::default()
        };
        assert!(hits("만족도조사", &elsewhere).is_empty(), "filters apply");
        db.write(|c| c.execute("DELETE FROM documents WHERE id = ?1", [inside.0]))
            .unwrap();
        assert!(hits("만족도조사", &all).is_empty());
    }

    #[test]
    fn v18_backfills_bigrams_in_batches_under_the_current_name() {
        let (_dir, db) = temp_db();
        let f = folder(&db, "/f");
        let old = doc(&db, f, "새이름보고서.md", "md", 1);
        upsert(&db, old, &["만족도조사결과 하나", "둘", "셋"]);
        // What v17 held: no bigrams, and every chunk there still to do.
        db.write(|c| {
            c.execute_batch(
                "DELETE FROM chunks_grams; UPDATE grams_backfill SET upto = (SELECT MAX(id) FROM chunks)",
            )
        })
        .unwrap();
        // Indexed since, so already complete.
        let new = doc(&db, f, "b.md", "md", 1);
        upsert(&db, new, &["만족도조사결과 넷"]);
        let all = SearchFilter::default();
        let rows = || count(&db, "SELECT count(*) FROM chunks_grams");
        assert_eq!(rows(), 1);

        assert_eq!(db.backfill_grams(2).unwrap(), 2);
        assert_eq!(rows(), 3, "a batch is committed on its own");
        assert_eq!(db.backfill_grams(2).unwrap(), 1);
        assert_eq!(db.backfill_grams(2).unwrap(), 0);
        assert_eq!(rows(), 4);
        assert_eq!(db.keyword("족도조사", 5, &all).unwrap().len(), 2);
        assert_eq!(db.keyword("름보고", 5, &all).unwrap().len(), 3);
        assert_eq!(count(&db, "SELECT upto FROM grams_backfill"), 0);
    }

    #[test]
    fn filters_apply_to_knn_and_keyword() {
        let (_dir, db) = temp_db();
        let (f1, f2) = (folder(&db, "/f1"), folder(&db, "/f2"));
        let d1 = doc(&db, f1, "1.txt", "txt", 100);
        let d2 = doc(&db, f1, "2.pdf", "pdf", 200);
        let d3 = doc(&db, f2, "3.md", "md", 300);
        let d4 = doc(&db, f2, "4.txt", "txt", 400);
        for (d, w) in [(d1, "one"), (d2, "two"), (d3, "three"), (d4, "four")] {
            upsert(&db, d, &[&format!("shared {w}")]);
        }
        let q = query("shared");
        let docs = |f: SearchFilter| -> BTreeSet<i64> {
            let by_knn: BTreeSet<i64> = db
                .knn(&q, 10, &f)
                .unwrap()
                .into_iter()
                .map(|(c, _)| doc_of(&db, c).0)
                .collect();
            let by_kw: BTreeSet<i64> = db
                .keyword("shared", 10, &f)
                .unwrap()
                .into_iter()
                .map(|(c, _)| doc_of(&db, c).0)
                .collect();
            assert_eq!(by_knn, by_kw);
            by_knn
        };
        let set = |ds: &[DocId]| ds.iter().map(|d| d.0).collect::<BTreeSet<_>>();
        let exts = |e: &[&str]| e.iter().map(|s| s.to_string()).collect::<Vec<_>>();

        assert_eq!(docs(SearchFilter::default()), set(&[d1, d2, d3, d4]));
        assert_eq!(
            docs(SearchFilter {
                docs: Some(vec![d2.0, d4.0]),
                ..Default::default()
            }),
            set(&[d2, d4])
        );
        assert_eq!(
            docs(SearchFilter {
                docs: Some(Vec::new()),
                ..Default::default()
            }),
            set(&[])
        );
        assert_eq!(
            docs(SearchFilter {
                folders: vec![f1],
                ..Default::default()
            }),
            set(&[d1, d2])
        );
        assert_eq!(
            docs(SearchFilter {
                exts: exts(&["txt"]),
                ..Default::default()
            }),
            set(&[d1, d4])
        );
        assert_eq!(
            docs(SearchFilter {
                kinds: vec![KindFilter::Text],
                ..Default::default()
            }),
            set(&[d1, d3, d4])
        );
        assert_eq!(
            docs(SearchFilter {
                exts: exts(&["md"]),
                kinds: vec![KindFilter::Pdf],
                ..Default::default()
            }),
            set(&[])
        );
        assert_eq!(
            docs(SearchFilter {
                exts: exts(&["txt", "pdf"]),
                kinds: vec![KindFilter::Text],
                ..Default::default()
            }),
            set(&[d1, d4])
        );
        assert_eq!(
            docs(SearchFilter {
                modified_after: Some(200),
                modified_before: Some(400),
                ..Default::default()
            }),
            set(&[d2, d3])
        );
        assert_eq!(
            docs(SearchFilter {
                folders: vec![f2],
                exts: exts(&["txt", "md"]),
                kinds: vec![KindFilter::Text],
                modified_after: Some(300),
                modified_before: Some(400),
                phrases: vec!["Shared  THREE".into()],
                docs: Some(vec![d3.0, d4.0]),
            }),
            set(&[d3])
        );
        let phrases = |p: &[&str]| SearchFilter {
            phrases: exts(p),
            ..Default::default()
        };
        assert_eq!(docs(phrases(&["shared two"])), set(&[d2]));
        assert_eq!(docs(phrases(&["two shared"])), set(&[]));
        assert_eq!(docs(phrases(&["shared", "four"])), set(&[d4]));
        // FTS syntax inside a phrase is literal, and a phrase of only symbols adds no constraint.
        assert_eq!(docs(phrases(&["shared\" OR \"one"])), set(&[]));
        assert_eq!(docs(phrases(&["*"])), set(&[d1, d2, d3, d4]));
    }

    #[test]
    fn knn_widens_until_the_filter_has_k_rows() {
        let (_dir, db) = temp_db();
        let (f1, f2) = (folder(&db, "/f1"), folder(&db, "/f2"));
        let near = doc(&db, f1, "near.txt", "txt", 1);
        let far = doc(&db, f2, "far.txt", "txt", 1);
        let texts: Vec<String> = (0..30).map(|i| format!("alpha beta n{i}")).collect();
        let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
        upsert(&db, near, &refs);
        upsert(&db, far, &["zulu yankee xray"]);

        let q = query("alpha beta");
        let only_far = SearchFilter {
            folders: vec![f2],
            ..Default::default()
        };
        let hits = db.knn(&q, 1, &only_far).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(doc_of(&db, hits[0].0), far);
        // The far chunk is not among the first fetch of 4.
        let unfiltered = db.knn(&q, 4, &SearchFilter::default()).unwrap();
        assert!(unfiltered.iter().all(|(c, _)| doc_of(&db, *c) == near));
        assert!(db.knn(&q, 0, &only_far).unwrap().is_empty());
        assert!(matches!(
            db.knn(&[0.0; 3], 1, &only_far),
            Err(StorageError::Sqlite(_))
        ));
    }

    #[test]
    fn a_filter_finds_its_chunks_behind_5000_nearer_ones() {
        let (_dir, db) = temp_db();
        let (crowd, small) = (folder(&db, "/crowd"), folder(&db, "/small"));
        let texts: Vec<String> = (0..5000).map(|i| format!("alpha beta n{i}")).collect();
        let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
        upsert(&db, doc(&db, crowd, "near.txt", "txt", 1), &refs);
        let far = doc(&db, small, "far.txt", "txt", 1);
        // The farther passage has the lower id, so id order is not distance order.
        upsert(&db, far, &["zulu yankee xray", "alpha yankee xray"]);
        let indexes = |f: SearchFilter| -> Vec<i64> {
            db.knn(&query("alpha beta"), 10, &f)
                .unwrap()
                .iter()
                .map(|(id, _)| {
                    db.read(|c| {
                        c.query_row(
                            "SELECT chunk_index FROM chunks WHERE id = ?1 AND doc_id = ?2",
                            [id.0, far.0],
                            |r| r.get(0),
                        )
                    })
                    .expect("a chunk of far.txt")
                })
                .collect()
        };
        let by_doc = indexes(SearchFilter {
            docs: Some(vec![far.0]),
            ..Default::default()
        });
        let by_folder = indexes(SearchFilter {
            folders: vec![small],
            ..Default::default()
        });
        db.write(|c| c.execute("UPDATE folders SET enabled = 0 WHERE id = ?1", [crowd]))
            .unwrap();
        let crowd_disabled = indexes(SearchFilter::default());
        assert_eq!(
            [by_doc, by_folder, crowd_disabled],
            [vec![1, 0], vec![1, 0], vec![1, 0]]
        );
    }

    #[test]
    fn sqlite_vec_max_k_is_4096() {
        let (_dir, db) = temp_db();
        let f = folder(&db, "/f");
        upsert(&db, doc(&db, f, "a.txt", "txt", 1), &["alpha"]);
        let raw = |k: usize| {
            db.read(|c| {
                c.query_row(
                    "SELECT count(*) FROM vec_chunks WHERE embedding MATCH ?1 AND k = ?2",
                    params![to_blob(&query("alpha")), sql_int(k)],
                    |r| r.get::<_, i64>(0),
                )
            })
        };
        assert_eq!(raw(MAX_K).unwrap(), 1);
        assert!(raw(MAX_K + 1).is_err());
    }

    #[test]
    fn doc_vector_ranks_its_own_doc_first() {
        let (_dir, db) = temp_db();
        let f = folder(&db, "/f");
        let docs = [
            ("a.txt", ["apple banana cherry", "banana smoothie recipe"]),
            ("b.txt", ["engine piston crankshaft", "piston ring wear"]),
            (
                "c.txt",
                ["violin cello orchestra", "orchestra concert hall"],
            ),
        ];
        let ids: Vec<DocId> = docs
            .iter()
            .map(|(rel, texts)| {
                let d = doc(&db, f, rel, "txt", 1);
                upsert(&db, d, texts);
                d
            })
            .collect();
        for d in ids {
            let v = db.doc_vector(d).unwrap().unwrap();
            let top = db.knn(&v, 1, &SearchFilter::default()).unwrap();
            assert_eq!(doc_of(&db, top[0].0), d);
        }
        assert!(db.doc_vector(DocId(9999)).unwrap().is_none());
    }

    #[test]
    fn doc_vector_has_unit_norm() {
        let (_dir, db) = temp_db();
        let f = folder(&db, "/f");
        let d = doc(&db, f, "a.txt", "txt", 1);
        upsert(&db, d, &["apple banana cherry", "engine piston crankshaft"]);
        let v = db.doc_vector(d).unwrap().unwrap();
        let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        assert!((norm - 1.0).abs() < 1e-5, "norm {norm}");
    }
}
