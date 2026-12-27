// SPDX-License-Identifier: GPL-3.0-or-later
//! Documents related to one document (ADR-055): a weighted sum of mean-vector similarity, same
//! directory, modified-date proximity, and shared TF-IDF keywords, over the `doc_terms`
//! profiles, plus a fixed weight for a document the selected one names by file. Scoring is pure;
//! `related_docs` reads the profiles and references and scores them.

use serde::Serialize;

use super::error::RagError;
use super::hybrid::ReferencedBy;
use crate::storage::db::{ChunkId, Db, DocId};
use crate::storage::doc_terms::{DocProfile, KeyTerm};
use crate::storage::references::RefKind;
use crate::storage::vector_store::SearchFilter;

pub const DEFAULT_K: usize = 8;
pub const MAX_K: usize = 50;

const VECTOR_WEIGHT: f32 = 0.6;
const FOLDER_WEIGHT: f32 = 0.15;
const DATE_WEIGHT: f32 = 0.1;
const KEYWORD_WEIGHT: f32 = 0.15;
/// Added for a document the selected one names by file.
const REFERENCE_WEIGHT: f32 = 0.5;
const DATE_WINDOW_NS: i64 = 30 * 86_400 * 1_000_000_000;
/// Shared keywords a result's reason shows.
const SHOWN_TERMS: usize = 3;

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct RelatedDoc {
    #[cfg_attr(test, ts(type = "number"))]
    pub doc_id: i64,
    /// The document's first chunk, which opening it starts at.
    #[cfg_attr(test, ts(type = "number"))]
    pub chunk_id: i64,
    pub file_name: String,
    /// File mtime in milliseconds since the Unix epoch.
    #[cfg_attr(test, ts(type = "number | null"))]
    pub modified: Option<i64>,
    pub score: f32,
    /// In the same directory of the same folder.
    pub same_folder: bool,
    /// Up to 3 keywords both documents rank in their top 20, as this document writes them, in
    /// the selected document's order.
    pub shared_terms: Vec<String>,
    /// The selected document's passage that names this document by file.
    pub referenced_by: Option<ReferencedBy>,
}

/// Cosine similarity clamped to [0, 1]; 0 when either vector is empty, zero, or of another length.
pub fn vector_score(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() {
        return 0.0;
    }
    let (mut dot, mut na, mut nb) = (0f32, 0f32, 0f32);
    for (x, y) in a.iter().zip(b) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    if na == 0.0 || nb == 0.0 {
        return 0.0;
    }
    (dot / (na.sqrt() * nb.sqrt())).clamp(0.0, 1.0)
}

/// 1 for the same directory of the same folder, else 0.
pub fn folder_score(a: &DocProfile, b: &DocProfile) -> f32 {
    f32::from(u8::from(a.folder_id == b.folder_id && a.dir == b.dir))
}

/// 1 at the same modification time, falling linearly to 0 at 30 days apart; 0 if either is unknown.
pub fn date_score(a_ns: Option<i64>, b_ns: Option<i64>) -> f32 {
    let (Some(a), Some(b)) = (a_ns, b_ns) else {
        return 0.0;
    };
    (1.0 - a.abs_diff(b) as f64 / DATE_WINDOW_NS as f64).max(0.0) as f32
}

/// Jaccard similarity of the two term sets; 0 when both are empty.
pub fn keyword_score(a: &[KeyTerm], b: &[KeyTerm]) -> f32 {
    let shared = b
        .iter()
        .filter(|t| a.iter().any(|s| s.term == t.term))
        .count();
    let union = a.len() + b.len() - shared;
    if union == 0 {
        return 0.0;
    }
    shared as f32 / union as f32
}

/// The `k` best-scoring documents of `all` other than `subject`, best first, ties by doc id.
/// A document in `named`, which the subject names, scores `REFERENCE_WEIGHT` more and carries
/// the naming passage. A document that scores 0 is not related.
// shortcut: brute force over every profile, ~10 ms of scoring for 2,000 documents in a debug
// build; past ~50,000 prefilter candidates with a vec0 KNN on the mean vector.
pub fn related(
    subject: &DocProfile,
    all: &[DocProfile],
    named: &[(DocId, ReferencedBy)],
    k: usize,
) -> Vec<RelatedDoc> {
    let reference = |p: &DocProfile| named.iter().find(|n| n.0 == p.doc_id).map(|n| &n.1);
    let vector = |p: &DocProfile| match (&subject.embedding, &p.embedding) {
        (Some(a), Some(b)) => vector_score(a, b),
        _ => 0.0,
    };
    let mut scored: Vec<(f32, &DocProfile)> = all
        .iter()
        .filter(|p| p.doc_id != subject.doc_id)
        .map(|p| {
            let score = VECTOR_WEIGHT * vector(p)
                + FOLDER_WEIGHT * folder_score(subject, p)
                + DATE_WEIGHT * date_score(subject.mtime_ns, p.mtime_ns)
                + KEYWORD_WEIGHT * keyword_score(&subject.terms, &p.terms)
                + reference(p).map_or(0.0, |_| REFERENCE_WEIGHT);
            (score, p)
        })
        .filter(|(score, _)| *score > 0.0)
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.doc_id.0.cmp(&b.1.doc_id.0)));
    scored
        .into_iter()
        .take(k)
        .map(|(score, p)| RelatedDoc {
            doc_id: p.doc_id.0,
            chunk_id: p.chunk_id.0,
            file_name: p.file_name.clone(),
            modified: p.mtime_ns.map(|ns| ns / 1_000_000),
            score,
            same_folder: folder_score(subject, p) > 0.0,
            shared_terms: subject
                .terms
                .iter()
                .filter_map(|s| p.terms.iter().find(|t| t.term == s.term))
                .take(SHOWN_TERMS)
                .map(|t| t.shown.clone())
                .collect(),
            referenced_by: reference(p).cloned(),
        })
        .collect()
}

/// Each document `doc`'s chunks name by file, once, with the first passage that names it.
fn named_documents(db: &Db, doc: DocId) -> Result<Named, RagError> {
    let chunks = db.chunk_ids(doc)?;
    let refs: Vec<_> = db
        .references(&chunks, &SearchFilter::default())?
        .into_iter()
        .filter(|r| r.kind == RefKind::File)
        .collect();
    let from: Vec<ChunkId> = refs.iter().map(|r| r.from).collect();
    let details = db.chunk_details(&from)?;
    Ok(refs
        .into_iter()
        .filter_map(|r| {
            let d = details.get(&r.from)?;
            Some((
                r.target_doc,
                ReferencedBy {
                    kind: r.kind,
                    chunk_id: r.from.0,
                    doc_id: doc.0,
                    file_name: d.rel_path.rsplit('/').next().unwrap_or_default().to_owned(),
                    page: d.page,
                    section_path: d.section_path.clone(),
                },
            ))
        })
        .collect())
}

/// The documents one document names by file, each with the passage that names it.
pub(super) type Named = Vec<(DocId, ReferencedBy)>;

/// Every profile, and what each of `docs` names. A document indexed before its profile was
/// written, one of `docs` or one they name, gets it now.
pub(super) fn profiles_and_names(
    db: &Db,
    docs: &[DocId],
) -> Result<(Vec<DocProfile>, Vec<Named>), RagError> {
    let named = docs
        .iter()
        .map(|doc| named_documents(db, *doc))
        .collect::<Result<Vec<_>, _>>()?;
    let mut all = db.doc_profiles()?;
    let mut profiled = false;
    for doc in docs.iter().chain(named.iter().flatten().map(|(d, _)| d)) {
        if !all.iter().any(|p| p.doc_id == *doc) {
            profiled |= db.refresh_doc_terms(*doc)?;
        }
    }
    if profiled {
        all = db.doc_profiles()?;
    }
    Ok((all, named))
}

/// Up to `k` documents related to `doc`. `None` when `doc` is gone, chunkless, or in a
/// disabled folder.
pub fn related_docs(db: &Db, doc: DocId, k: usize) -> Result<Option<Vec<RelatedDoc>>, RagError> {
    let (all, named) = profiles_and_names(db, &[doc])?;
    Ok(all
        .iter()
        .find(|p| p.doc_id == doc)
        .map(|subject| related(subject, &all, &named[0], k)))
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::storage::db::ChunkId;

    fn terms(ts: &[&str]) -> Vec<KeyTerm> {
        ts.iter()
            .map(|t| KeyTerm {
                term: (*t).to_owned(),
                shown: format!("{t}s"),
            })
            .collect()
    }

    fn profile(
        id: i64,
        dir: &str,
        mtime_ns: Option<i64>,
        ts: &[&str],
        v: Option<Vec<f32>>,
    ) -> DocProfile {
        DocProfile {
            doc_id: DocId(id),
            chunk_id: ChunkId(id * 10),
            file_name: format!("{id}.txt"),
            folder_id: 1,
            dir: dir.to_owned(),
            mtime_ns,
            terms: terms(ts),
            embedding: v,
        }
    }

    const DAY: i64 = 86_400 * 1_000_000_000;

    #[test]
    fn vector_score_is_clamped_cosine() {
        let close = |a: f32, b: f32| (a - b).abs() < 1e-6;
        assert!(close(vector_score(&[1.0, 2.0], &[2.0, 4.0]), 1.0));
        assert!(close(vector_score(&[1.0, 0.0], &[0.0, 3.0]), 0.0));
        assert!(close(vector_score(&[1.0, 0.0], &[-1.0, 0.0]), 0.0));
        assert!(close(
            vector_score(&[1.0, 1.0], &[1.0, 0.0]),
            std::f32::consts::FRAC_1_SQRT_2
        ));
        assert_eq!(vector_score(&[0.0, 0.0], &[1.0, 0.0]), 0.0);
        assert_eq!(vector_score(&[], &[]), 0.0);
        assert_eq!(vector_score(&[1.0], &[1.0, 0.0]), 0.0);
        // A missing vector scores 0 inside `related`.
        let a = profile(1, "", None, &[], Some(vec![1.0, 0.0]));
        let b = profile(2, "x", None, &[], None);
        assert!(related(&a, &[a.clone(), b], &[], 8).is_empty());
    }

    #[test]
    fn folder_score_needs_the_same_folder_and_directory() {
        let a = profile(1, "Legal", None, &[], None);
        assert_eq!(folder_score(&a, &profile(2, "Legal", None, &[], None)), 1.0);
        assert_eq!(
            folder_score(&a, &profile(2, "Legal/Old", None, &[], None)),
            0.0
        );
        assert_eq!(folder_score(&a, &profile(2, "", None, &[], None)), 0.0);
        let other_folder = DocProfile {
            folder_id: 2,
            ..profile(2, "Legal", None, &[], None)
        };
        assert_eq!(folder_score(&a, &other_folder), 0.0);
    }

    #[test]
    fn date_score_falls_to_zero_at_thirty_days() {
        let t = 1_700_000_000 * 1_000_000_000;
        assert_eq!(date_score(Some(t), Some(t)), 1.0);
        assert!((date_score(Some(t), Some(t + 15 * DAY)) - 0.5).abs() < 1e-6);
        assert!((date_score(Some(t + 15 * DAY), Some(t)) - 0.5).abs() < 1e-6);
        assert_eq!(date_score(Some(t), Some(t + 30 * DAY)), 0.0);
        assert_eq!(date_score(Some(t), Some(t + 400 * DAY)), 0.0);
        assert_eq!(date_score(None, Some(t)), 0.0);
        assert_eq!(date_score(Some(i64::MIN), Some(i64::MAX)), 0.0);
    }

    #[test]
    fn keyword_score_is_jaccard() {
        assert_eq!(keyword_score(&terms(&["a", "b"]), &terms(&["c", "d"])), 0.0);
        assert_eq!(
            keyword_score(&terms(&["a", "b", "c"]), &terms(&["b", "c", "d"])),
            0.5
        );
        assert_eq!(keyword_score(&terms(&["a", "b"]), &terms(&["b", "a"])), 1.0);
        assert_eq!(keyword_score(&terms(&[]), &terms(&[])), 0.0);
        assert_eq!(keyword_score(&terms(&["a"]), &terms(&[])), 0.0);
    }

    #[test]
    fn related_ranks_others_and_explains_why() {
        let v = |x: f32, y: f32| Some(vec![x, y]);
        let subject = profile(
            1,
            "Legal",
            Some(0),
            &["indemn", "schedul", "claus", "term"],
            v(1.0, 0.0),
        );
        let all = [
            subject.clone(),
            // Same vector only.
            profile(2, "Other", None, &[], v(1.0, 0.0)),
            // Same directory, close date, four shared keywords, orthogonal vector.
            profile(
                3,
                "Legal",
                Some(DAY),
                &["term", "claus", "schedul", "indemn", "x"],
                v(0.0, 1.0),
            ),
            // Ties with 2 on score, after it by doc id.
            profile(4, "Other", None, &[], v(2.0, 0.0)),
            // Nothing in common.
            profile(5, "Other", None, &[], v(0.0, 1.0)),
        ];
        let got = related(&subject, &all, &[], 8);
        let ids: Vec<i64> = got.iter().map(|r| r.doc_id).collect();
        assert_eq!(ids, [2, 4, 3]);
        let r = &got[2];
        assert!(r.same_folder);
        // The candidate's shown forms, in the subject's order, three at most.
        assert_eq!(r.shared_terms, ["indemns", "scheduls", "clauss"]);
        assert_eq!((r.chunk_id, r.modified), (30, Some(DAY / 1_000_000)));
        let expected = FOLDER_WEIGHT + DATE_WEIGHT * (29.0 / 30.0) + KEYWORD_WEIGHT * 0.8;
        assert!((r.score - expected).abs() < 1e-5, "{}", r.score);
        assert!(!got[0].same_folder && got[0].shared_terms.is_empty());
        assert_eq!(related(&subject, &all, &[], 1).len(), 1);
    }

    #[test]
    fn a_document_the_subject_names_is_related_with_the_naming_passage_as_reason() {
        use crate::storage::doc_terms::tests::folder;
        use crate::storage::references::tests::index;
        let (_dir, db) = crate::storage::db::tests::temp_db();
        let f = folder(&db, "/f");
        let a = index(
            &db,
            f,
            "a.txt",
            &[(None, "budget plan"), (None, "see b.txt")],
            1,
        );
        let b = index(&db, f, "Other/b.txt", &[(None, "unrelated words")], 2);
        assert!(db.refresh_refs(a).unwrap());
        assert!(db.refresh_refs(b).unwrap());
        // b.txt has no profile yet; naming it is enough to list it.
        assert!(db.refresh_doc_terms(a).unwrap());
        let got = related_docs(&db, a, DEFAULT_K).unwrap().unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].doc_id, b.0);
        let by = got[0].referenced_by.as_ref().unwrap();
        assert_eq!(
            (by.kind, by.doc_id, by.file_name.as_str()),
            (RefKind::File, a.0, "a.txt")
        );
        let second: i64 = db
            .read(|c| {
                c.query_row(
                    "SELECT id FROM chunks WHERE doc_id = ?1 AND chunk_index = 1",
                    [a.0],
                    |r| r.get(0),
                )
            })
            .unwrap();
        assert_eq!(by.chunk_id, second);
        // Zero vectors, other directory, same date: the date and the reference.
        assert!((got[0].score - (DATE_WEIGHT + REFERENCE_WEIGHT)).abs() < 1e-5);
        // The other way round, nothing names a.txt.
        let back = related_docs(&db, b, DEFAULT_K).unwrap().unwrap();
        assert!(back.iter().all(|r| r.referenced_by.is_none()));
    }

    /// 2,000 documents with profiles, as direct SQL: one chunk each, a pseudo-random unit
    /// vector, 20 terms out of a 400-word vocabulary, and dates across a year.
    pub fn seed(db: &Db, n: i64) {
        use crate::storage::vector_store::{to_blob, DIM};
        let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        db.write(|c| {
            let tx = c.transaction()?;
            tx.execute(
                "INSERT INTO folders(path, added_at, status) VALUES ('/f', 0, 'active')",
                [],
            )?;
            for id in 1..=n {
                tx.execute(
                    "INSERT INTO documents(id, folder_id, rel_path, ext, mtime, status)
                     VALUES (?1, 1, 'd' || (?1 % 10) || '/' || ?1 || '.txt', 'txt', ?2, 'indexed')",
                    rusqlite::params![id, (next() % 365) as i64 * DAY],
                )?;
                tx.execute(
                    "INSERT INTO chunks(doc_id, chunk_index, start_offset, end_offset, text)
                     VALUES (?1, 0, 0, 1, 'x')",
                    [id],
                )?;
                let v: Vec<f32> = (0..DIM).map(|_| (next() % 2001) as f32 / 1000.0 - 1.0).collect();
                let terms: Vec<(String, String)> = (0..20)
                    .map(|_| {
                        let w = format!("term{}", next() % 400);
                        (w.clone(), w)
                    })
                    .collect();
                tx.execute(
                    "INSERT INTO doc_terms(doc_id, terms, corpus, embedding) VALUES (?1, ?2, ?3, ?4)",
                    rusqlite::params![id, serde_json::to_string(&terms).unwrap(), n, to_blob(&v)],
                )?;
            }
            tx.commit()
        })
        .unwrap();
    }

    #[test]
    #[ignore = "timing; run in release"]
    fn related_docs_for_two_thousand_documents_takes_under_100_ms() {
        use std::time::{Duration, Instant};
        let (_dir, db) = crate::storage::db::tests::temp_db();
        seed(&db, 2_000);
        let mut runs: Vec<Duration> = (0..5)
            .map(|i| {
                let t = Instant::now();
                let got = related_docs(&db, DocId(1 + i * 397), DEFAULT_K)
                    .unwrap()
                    .unwrap();
                let took = t.elapsed();
                assert_eq!(got.len(), DEFAULT_K);
                took
            })
            .collect();
        runs.sort();
        let t = Instant::now();
        let all = db.doc_profiles().unwrap();
        let read = t.elapsed();
        let t = Instant::now();
        related(&all[0], &all, &[], DEFAULT_K);
        let scoring = t.elapsed();
        println!(
            "related_docs over 2,000 docs: runs {runs:?}; once: read {read:?}, scoring {scoring:?}"
        );
        assert!(runs[2] < Duration::from_millis(100), "median {:?}", runs[2]);
    }
}
