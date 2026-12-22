// SPDX-License-Identifier: GPL-3.0-or-later
//! Per-document profiles for related documents (ADR-055): the top TF-IDF terms and the mean
//! chunk vector, one `doc_terms` row per document. Indexing writes the row after the chunks; a
//! background thread fills in rows that are missing or whose IDF was computed against a library
//! less than half its current size. All calls block.

use std::collections::HashMap;

use rusqlite::{params, OptionalExtension};

use super::analyzer::{analyze, STOPWORDS};
use super::db::{ChunkId, Db, DocId};
use super::error::StorageError;
use crate::storage::vector_store::{mean_vector, to_blob};

pub const TOP_TERMS: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyTerm {
    /// The analyzer term ("indemn"), compared across documents.
    pub term: String,
    /// What a person reads: the first occurrence as written, lowercased, for a Latin word
    /// ("indemnities"); the term itself otherwise.
    pub shown: String,
}

#[derive(Debug, Clone)]
pub struct DocProfile {
    pub doc_id: DocId,
    /// The document's first chunk, which opening it starts at.
    pub chunk_id: ChunkId,
    pub file_name: String,
    pub folder_id: i64,
    /// The parent of `rel_path`, "" at the folder root.
    pub dir: String,
    pub mtime_ns: Option<i64>,
    pub terms: Vec<KeyTerm>,
    pub embedding: Option<Vec<f32>>,
}

/// Term frequency and shown form of each term of a document.
type Tally = HashMap<String, (u32, String)>;

/// Latin script, as the analyzer stems it.
fn latin(s: &str) -> bool {
    s.chars().all(|c| c < '\u{0250}')
}

/// Whole-word analyzer terms of `texts` worth a keyword: no stopwords, at least one letter, two
/// chars or more, and three or more for a Latin word.
pub(crate) fn tally(texts: &[&str]) -> Tally {
    let mut out = Tally::new();
    for text in texts {
        for t in analyze(text) {
            let surface = text[t.start..t.end].to_lowercase();
            let len = t.text.chars().count();
            if t.part
                || STOPWORDS.contains(&surface.as_str())
                || !t.text.chars().any(char::is_alphabetic)
                || len < 2
                || (len < 3 && latin(&t.text))
            {
                continue;
            }
            let shown = if latin(&surface) && surface.chars().all(char::is_alphabetic) {
                surface
            } else {
                t.text.clone()
            };
            out.entry(t.text).or_insert((0, shown)).0 += 1;
        }
    }
    out
}

/// The `TOP_TERMS` terms of `tally` by (1 + ln tf) × ln(1 + corpus / df), best first, ties by
/// term. `df` is the number of chunks holding a term, out of `corpus` chunks.
pub(crate) fn top_terms(tally: Tally, df: impl Fn(&str) -> u64, corpus: u64) -> Vec<KeyTerm> {
    let mut weighted: Vec<(f64, String, String)> = tally
        .into_iter()
        .map(|(term, (tf, shown))| {
            let idf = (1.0 + corpus as f64 / df(&term).max(1) as f64).ln();
            ((1.0 + f64::from(tf).ln()) * idf, term, shown)
        })
        .collect();
    weighted.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    weighted
        .into_iter()
        .take(TOP_TERMS)
        .map(|(_, term, shown)| KeyTerm { term, shown })
        .collect()
}

/// What a refresh read, and the state its write checks is unchanged.
pub(crate) struct Snapshot {
    sha256: Option<Vec<u8>>,
    /// Each chunk's id and hash: OCR can replace a page's chunks without changing the file hash.
    chunks_key: String,
    texts: Vec<String>,
    vectors: Vec<Vec<u8>>,
    corpus: i64,
}

pub(crate) const CHUNKS_KEY: &str =
    "(SELECT coalesce(group_concat(id || '.' || stale_vector || hex(sha256), ','), '')
     FROM (SELECT id, sha256, stale_vector FROM chunks WHERE doc_id = ?1 ORDER BY id))";

const PROFILES_SQL: &str = "SELECT d.id,
        (SELECT c.id FROM chunks c WHERE c.doc_id = d.id ORDER BY c.chunk_index LIMIT 1),
        d.rel_path, d.folder_id, d.mtime, t.terms, t.embedding
     FROM doc_terms t
     JOIN documents d ON d.id = t.doc_id
     JOIN folders f ON f.id = d.folder_id
     WHERE f.enabled = 1 AND d.status = 'indexed'";

fn profile(r: &rusqlite::Row) -> rusqlite::Result<Option<DocProfile>> {
    let Some(chunk) = r.get::<_, Option<i64>>(1)? else {
        return Ok(None);
    };
    let rel_path: String = r.get(2)?;
    let terms: String = r.get(5)?;
    let terms: Vec<(String, String)> = serde_json::from_str(&terms).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(5, rusqlite::types::Type::Text, e.into())
    })?;
    let blob: Option<Vec<u8>> = r.get(6)?;
    let (dir, file_name) = rel_path.rsplit_once('/').unwrap_or(("", &rel_path));
    Ok(Some(DocProfile {
        doc_id: DocId(r.get(0)?),
        chunk_id: ChunkId(chunk),
        file_name: file_name.to_owned(),
        folder_id: r.get(3)?,
        dir: dir.to_owned(),
        mtime_ns: r.get(4)?,
        terms: terms
            .into_iter()
            .map(|(term, shown)| KeyTerm { term, shown })
            .collect(),
        embedding: blob.map(|b| {
            b.as_chunks::<4>()
                .0
                .iter()
                .map(|x| f32::from_le_bytes(*x))
                .collect()
        }),
    }))
}

impl Db {
    /// Recomputes `doc`'s row. Reads, then computes with no connection held, then writes only
    /// if the document and its chunks are what was read. False when they changed or the
    /// document is gone, with nothing written.
    pub fn refresh_doc_terms(&self, doc: DocId) -> Result<bool, StorageError> {
        let Some(snap) = self.doc_terms_snapshot(doc)? else {
            return Ok(false);
        };
        let texts: Vec<&str> = snap.texts.iter().map(String::as_str).collect();
        let tally = tally(&texts);
        let df: HashMap<String, u64> = self.read(|c| {
            let mut q = c.prepare_cached("SELECT doc FROM chunks_terms_vocab WHERE term = ?1")?;
            tally
                .keys()
                .map(|t| {
                    let n: Option<i64> = q.query_row([t], |r| r.get(0)).optional()?;
                    Ok((t.clone(), n.map_or(0, |n| n.unsigned_abs())))
                })
                .collect()
        })?;
        let corpus = snap.corpus.unsigned_abs();
        let terms = top_terms(tally, |t| df.get(t).copied().unwrap_or(0), corpus);
        let embedding = mean_vector(&snap.vectors)?;
        self.store_doc_terms(doc, &snap, &terms, embedding.as_deref())
    }

    pub(crate) fn doc_terms_snapshot(&self, doc: DocId) -> Result<Option<Snapshot>, StorageError> {
        self.read(|c| {
            let head = c
                .query_row(
                    &format!("SELECT sha256, {CHUNKS_KEY}, (SELECT count(*) FROM chunks) FROM documents WHERE id = ?1"),
                    [doc.0],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            let Some((sha256, chunks_key, corpus)) = head else {
                return Ok(None);
            };
            let mut texts = Vec::new();
            let mut vectors = Vec::new();
            let mut q = c.prepare_cached(
                "SELECT c.text, v.embedding FROM chunks c
                 LEFT JOIN vec_chunks v ON v.chunk_id = c.id
                 WHERE c.doc_id = ?1 ORDER BY c.chunk_index",
            )?;
            let mut rows = q.query([doc.0])?;
            while let Some(r) = rows.next()? {
                texts.push(r.get(0)?);
                if let Some(v) = r.get::<_, Option<Vec<u8>>>(1)? {
                    vectors.push(v);
                }
            }
            Ok(Some(Snapshot {
                sha256,
                chunks_key,
                texts,
                vectors,
                corpus,
            }))
        })
    }

    /// Upserts the row in one statement, only while the document's hash and chunks match `snap`.
    pub(crate) fn store_doc_terms(
        &self,
        doc: DocId,
        snap: &Snapshot,
        terms: &[KeyTerm],
        embedding: Option<&[f32]>,
    ) -> Result<bool, StorageError> {
        let json = serde_json::to_string(
            &terms
                .iter()
                .map(|t| (&t.term, &t.shown))
                .collect::<Vec<_>>(),
        )
        .map_err(|e| StorageError::Sqlite(rusqlite::Error::ToSqlConversionFailure(e.into())))?;
        let written = self.write(|c| {
            c.execute(
                &format!(
                    "INSERT INTO doc_terms(doc_id, terms, corpus, embedding)
                     SELECT ?1, ?2, ?3, ?4 FROM documents
                     WHERE id = ?1 AND sha256 IS ?5 AND {CHUNKS_KEY} = ?6
                     ON CONFLICT(doc_id) DO UPDATE SET terms = excluded.terms,
                         corpus = excluded.corpus, embedding = excluded.embedding"
                ),
                params![
                    doc.0,
                    json,
                    snap.corpus,
                    embedding.map(to_blob),
                    snap.sha256,
                    snap.chunks_key
                ],
            )
        })?;
        Ok(written == 1)
    }

    /// Refreshes up to `limit` indexed documents with no row, or whose IDF was computed against
    /// fewer than half of today's chunks. Returns how many rows were written; a document whose
    /// refresh fails is logged by id and skipped, and the next call retries it.
    pub fn refresh_stale_doc_terms(&self, limit: usize) -> Result<usize, StorageError> {
        let stale: Vec<i64> = self.read(|c| {
            c.prepare_cached(
                "SELECT d.id FROM documents d LEFT JOIN doc_terms t ON t.doc_id = d.id
                 WHERE d.status = 'indexed'
                   AND (t.doc_id IS NULL OR t.corpus * 2 < (SELECT count(*) FROM chunks))
                 ORDER BY d.id LIMIT ?1",
            )?
            .query_map([i64::try_from(limit).unwrap_or(i64::MAX)], |r| r.get(0))?
            .collect()
        })?;
        let mut written = 0;
        for id in stale {
            // One document that keeps failing must not hold back the rest of the batch.
            match self.refresh_doc_terms(DocId(id)) {
                Ok(w) => written += usize::from(w),
                Err(e) => tracing::warn!(doc_id = id, error = %e, "document profile not refreshed"),
            }
        }
        Ok(written)
    }

    /// Every indexed document with a row and at least one chunk, in enabled folders.
    pub fn doc_profiles(&self) -> Result<Vec<DocProfile>, StorageError> {
        let rows: Vec<Option<DocProfile>> = self.read(|c| {
            c.prepare_cached(PROFILES_SQL)?
                .query_map([], profile)?
                .collect()
        })?;
        Ok(rows.into_iter().flatten().collect())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::ingest::chunker::Chunk;
    use crate::ingest::hash::{FileStat, FileState};
    use crate::storage::db::tests::temp_db;
    use crate::storage::vector_store::DIM;
    use sha2::{Digest, Sha256};

    pub(crate) fn folder(db: &Db, path: &str) -> i64 {
        db.upsert_folder(path, "f").unwrap()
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
                sha256: Sha256::digest(t.as_bytes()).into(),
            })
            .collect()
    }

    /// Unit vector along axis `axis`.
    fn axis(axis: usize) -> Vec<f32> {
        let mut v = vec![0.0; DIM];
        v[axis % DIM] = 1.0;
        v
    }

    /// Indexes `texts` as `rel` through `replace_chunks`, chunk i's vector along axis `i + base`.
    fn index(db: &Db, folder: i64, rel: &str, texts: &[&str], base: usize) -> DocId {
        let doc = db.insert_pending_document(folder, rel, "txt").unwrap();
        reindex(db, doc, texts, base, 1);
        doc
    }

    fn reindex(db: &Db, doc: DocId, texts: &[&str], base: usize, sha: u8) {
        let vectors: Vec<Vec<f32>> = (0..texts.len()).map(|i| axis(base + i)).collect();
        let state = FileState {
            stat: FileStat {
                size: 1,
                mtime_ns: 1,
            },
            sha256: [sha; 32],
        };
        db.replace_chunks(doc, &state, &[], &chunks(doc, texts), &vectors)
            .unwrap();
    }

    fn rows(db: &Db) -> i64 {
        db.read(|c| c.query_row("SELECT count(*) FROM doc_terms", [], |r| r.get(0)))
            .unwrap()
    }

    fn terms_of(db: &Db, doc: DocId) -> Vec<String> {
        db.doc_profiles()
            .unwrap()
            .into_iter()
            .find(|p| p.doc_id == doc)
            .unwrap()
            .terms
            .into_iter()
            .map(|t| t.shown)
            .collect()
    }

    fn top(texts: &[&str], df: impl Fn(&str) -> u64, corpus: u64) -> Vec<KeyTerm> {
        top_terms(tally(texts), df, corpus)
    }

    #[test]
    fn top_terms_drop_stopwords_and_short_words_and_keep_stems() {
        let terms = top(
            &["The indemnities and the indemnity of a v2 GPL 60 계약서를"],
            |_| 1,
            10,
        );
        let words: Vec<(&str, &str)> = terms
            .iter()
            .map(|t| (t.term.as_str(), t.shown.as_str()))
            .collect();
        // Two occurrences of one stem rank first; the first shows. "계약서" keeps its whole word
        // without its parts "계약" and "서".
        assert_eq!(
            words,
            [
                ("indemn", "indemnities"),
                ("gpl", "gpl"),
                ("계약서", "계약서")
            ]
        );
    }

    #[test]
    fn a_term_in_every_chunk_ranks_below_a_rare_one() {
        let df = |t: &str| if t == "budget" { 100 } else { 1 };
        let terms = top(&["budget budget budget schedule"], df, 100);
        assert_eq!(terms[0].term, "schedul");
        assert_eq!(terms[0].shown, "schedule");
        assert_eq!(terms[1].term, "budget");
    }

    #[test]
    fn top_terms_keep_twenty_with_ties_by_term() {
        let text: String = (0..30).map(|i| format!("word{i:02}x ")).collect();
        let terms = top(&[&text], |_| 1, 10);
        assert_eq!(terms.len(), TOP_TERMS);
        assert_eq!(terms[0].term, "word00x");
        assert_eq!(terms[19].term, "word19x");
    }

    #[test]
    fn refresh_writes_terms_vector_and_corpus() {
        let (_dir, db) = temp_db();
        let f = folder(&db, "/f");
        let a = index(
            &db,
            f,
            "Legal/a.txt",
            &["indemnity schedule", "indemnity clause"],
            0,
        );
        index(&db, f, "b.txt", &["budget schedule"], 5);
        assert!(db.refresh_doc_terms(a).unwrap());
        let p = db.doc_profiles().unwrap().remove(0);
        assert_eq!((p.file_name.as_str(), p.dir.as_str()), ("a.txt", "Legal"));
        assert_eq!(p.terms[0].shown, "indemnity");
        let v = p.embedding.unwrap();
        assert_eq!((v[0], v[1], v[2]), (0.5, 0.5, 0.0));
        let corpus: i64 = db
            .read(|c| c.query_row("SELECT corpus FROM doc_terms", [], |r| r.get(0)))
            .unwrap();
        assert_eq!(corpus, 3);
    }

    #[test]
    fn a_doc_changed_mid_refresh_gets_no_row() {
        let (_dir, db) = temp_db();
        let f = folder(&db, "/f");
        let d = index(&db, f, "a.txt", &["alpha"], 0);
        let snap = db.doc_terms_snapshot(d).unwrap().unwrap();
        // Same file hash and chunk count, other chunks: an OCR'd page does this.
        reindex(&db, d, &["bravo"], 0, 1);
        assert!(!db.store_doc_terms(d, &snap, &[], None).unwrap());
        assert_eq!(rows(&db), 0);
        // A new hash with the same chunks is a change too.
        let snap = db.doc_terms_snapshot(d).unwrap().unwrap();
        db.write(|c| c.execute("UPDATE documents SET sha256 = x'01'", []))
            .unwrap();
        assert!(!db.store_doc_terms(d, &snap, &[], None).unwrap());
        assert_eq!(rows(&db), 0);
        assert!(!db.refresh_doc_terms(DocId(999)).unwrap());
    }

    #[test]
    fn stale_refresh_converges_and_redoes_idf_as_the_library_grows() {
        let (_dir, db) = temp_db();
        let f = folder(&db, "/f");
        let first = index(&db, f, "a.txt", &["alpha"], 0);
        let empty = index(&db, f, "empty.txt", &[], 0);
        assert_eq!(db.refresh_stale_doc_terms(16).unwrap(), 2);
        assert_eq!(db.refresh_stale_doc_terms(16).unwrap(), 0);
        // The chunkless document has a row, but no profile: there is nothing to open.
        assert_eq!(rows(&db), 2);
        assert!(db.doc_profiles().unwrap().iter().all(|p| p.doc_id != empty));
        // Three chunks against a corpus of one: the first document's IDF is redone.
        index(&db, f, "b.txt", &["bravo", "charlie"], 1);
        assert_eq!(db.refresh_stale_doc_terms(1).unwrap(), 1);
        let corpus = |d: DocId| -> i64 {
            db.read(|c| {
                c.query_row(
                    "SELECT corpus FROM doc_terms WHERE doc_id = ?1",
                    [d.0],
                    |r| r.get(0),
                )
            })
            .unwrap()
        };
        assert_eq!(corpus(first), 3);
        assert_eq!(db.refresh_stale_doc_terms(16).unwrap(), 2);
        assert_eq!(db.refresh_stale_doc_terms(16).unwrap(), 0);
    }

    #[test]
    fn the_row_goes_with_new_chunks_and_with_the_document() {
        let (_dir, db) = temp_db();
        let f = folder(&db, "/f");
        let d = index(&db, f, "a.txt", &["alpha"], 0);
        assert!(db.refresh_doc_terms(d).unwrap());
        assert_eq!(terms_of(&db, d), ["alpha"]);
        reindex(&db, d, &["bravo"], 0, 2);
        assert_eq!(rows(&db), 0);
        assert!(db.refresh_doc_terms(d).unwrap());
        assert_eq!(terms_of(&db, d), ["bravo"]);
        db.delete_document(d).unwrap();
        assert_eq!(rows(&db), 0);
    }

    #[test]
    fn profiles_leave_out_disabled_folders() {
        let (_dir, db) = temp_db();
        let on = folder(&db, "/on");
        let off = folder(&db, "/off");
        let a = index(&db, on, "a.txt", &["alpha"], 0);
        index(&db, off, "b.txt", &["bravo"], 1);
        db.refresh_stale_doc_terms(16).unwrap();
        db.set_folder_enabled(off, false).unwrap();
        let ids: Vec<DocId> = db
            .doc_profiles()
            .unwrap()
            .iter()
            .map(|p| p.doc_id)
            .collect();
        assert_eq!(ids, [a]);
    }
}
