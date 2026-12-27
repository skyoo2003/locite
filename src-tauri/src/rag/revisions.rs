// SPDX-License-Identifier: GPL-3.0-or-later
//! Revision grouping: `report_v2.docx`, `Report final.pdf`, and `report (1) 2025-03-04.docx` are
//! versions of one document when their normalized names match and their document vectors are
//! at least `MIN_COSINE` alike. Search folds a group's documents under its best-ranked one.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;
use unicode_normalization::UnicodeNormalization;

use super::error::RagError;
use super::hybrid::{pieces, shared, SearchHit, SAME_SHARE};
use super::synthesizer::{self, AnswerSentence};
use crate::storage::db::{Db, DocId};

/// Below this, two same-named files are different documents (a template filled in twice).
pub const MIN_COSINE: f32 = 0.92;

/// Version markers: `(1)`, dates (`2025-03-04`, `20250304`, `250304`), `v2`/`v1.3`, `rev2`, `final`,
/// `copy`/`copy 2`, and the Korean words for final, revised, and copy. A longer word goes before its part.
static MARKERS: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"(?x)
        \(\d+\)
        | \b(?:19|20)\d{2}[-.\ ]?(?:0?[1-9]|1[0-2])[-.\ ]?(?:0?[1-9]|[12]\d|3[01])\b
        | \b\d{2}(?:0[1-9]|1[0-2])(?:0[1-9]|[12]\d|3[01])\b
        | \bv\d+(?:\.\d+)*\b
        | \brev\d*\b
        | \bfinal\b
        | \bcopy(?:\ \d+)?\b
        | 진짜\ ?최종본? | 최종본? | 수정본 | 복사본(?:\ \d+)?
        | 사본\b",
    )
    .ok()
});

static SEPARATORS: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"[^\p{L}\p{N}]+").ok());

/// The file name without its extension, case, version markers, and punctuation. A name that is
/// nothing but markers (`final.pdf`) keeps its lowercase stem, so it groups only with itself.
pub fn normalized_name(file_name: &str) -> String {
    let stem = match file_name.rsplit_once('.') {
        Some((stem, ext))
            if !stem.is_empty()
                && (1..=5).contains(&ext.len())
                && ext.chars().all(char::is_alphanumeric) =>
        {
            stem
        }
        _ => file_name,
    };
    // `_` is a word character, so `report_v2` would hide `v2` from `\b`.
    let lower = stem
        .nfc()
        .collect::<String>()
        .to_lowercase()
        .replace('_', " ");
    let (Some(markers), Some(seps)) = (MARKERS.as_ref(), SEPARATORS.as_ref()) else {
        return lower;
    };
    let stripped = markers.replace_all(&lower, " ");
    let name = seps.replace_all(&stripped, " ").trim().to_string();
    if name.is_empty() {
        lower
    } else {
        name
    }
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let norm = |v: &[f32]| v.iter().map(|x| x * x).sum::<f32>().sqrt();
    let n = norm(a) * norm(b);
    if n == 0.0 {
        0.0
    } else {
        dot / n
    }
}

/// Whether two documents of the same normalized name, with these vectors, are versions of one.
pub fn alike(a: &[f32], b: &[f32]) -> bool {
    cosine(a, b) >= MIN_COSINE
}

/// Sets each hit's `version_group` to the doc id of the best-ranked document it is a version of
/// (its own when none). `vector` returns a document's vector; it is called only for documents
/// whose normalized name another document in `hits` shares.
pub fn group(
    hits: &mut [SearchHit],
    vector: impl FnMut(DocId) -> Result<Option<Vec<f32>>, RagError>,
) -> Result<(), RagError> {
    let groups = groups(
        hits.iter().map(|h| (h.doc_id, h.file_name.as_str())),
        vector,
    )?;
    for h in hits.iter_mut() {
        h.version_group = groups.get(&h.doc_id).copied().unwrap_or(h.doc_id);
    }
    Ok(())
}

/// The group of each document in `ranked`, which holds the doc id and file name of each result.
pub fn groups<'a>(
    ranked: impl Iterator<Item = (i64, &'a str)>,
    mut vector: impl FnMut(DocId) -> Result<Option<Vec<f32>>, RagError>,
) -> Result<HashMap<i64, i64>, RagError> {
    // Documents in rank order with their normalized names.
    let mut docs: Vec<(i64, String)> = Vec::new();
    for (doc, file_name) in ranked {
        if !docs.iter().any(|(id, _)| *id == doc) {
            docs.push((doc, normalized_name(file_name)));
        }
    }
    let mut groups: HashMap<i64, i64> = HashMap::new();
    let mut vectors: HashMap<i64, Option<Vec<f32>>> = HashMap::new();
    for (j, (doc, name)) in docs.iter().enumerate() {
        let mut lead = *doc;
        for (earlier, earlier_name) in &docs[..j] {
            if earlier_name != name {
                continue;
            }
            for id in [*doc, *earlier] {
                if let std::collections::hash_map::Entry::Vacant(e) = vectors.entry(id) {
                    e.insert(vector(DocId(id))?);
                }
            }
            if let (Some(Some(a)), Some(Some(b))) = (vectors.get(doc), vectors.get(earlier)) {
                if alike(a, b) {
                    lead = groups.get(earlier).copied().unwrap_or(*earlier);
                    break;
                }
            }
        }
        groups.insert(*doc, lead);
    }
    Ok(groups)
}

/// A value that an answer takes from a cited passage and that another version of the passage's
/// document states differently (ADR-117).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct VersionValue {
    /// The value as the cited passage writes it ("30 days").
    pub cited: String,
    /// The value as the other version writes it.
    pub other: String,
    /// The other version's passage, one of the answer's results.
    #[cfg_attr(test, ts(type = "number"))]
    pub other_chunk_id: i64,
}

/// The values in `sentences` that other versions of the cited documents state differently, going
/// by `hits`, the answer's results. A cited passage is compared only with the closest passage of
/// each other version, and only when they share enough text: any other passage is about something
/// else more often than not (ADR-117).
pub fn version_values(
    db: &Db,
    hits: &[SearchHit],
    sentences: &[AnswerSentence],
) -> Result<Vec<VersionValue>, RagError> {
    let cited: HashSet<i64> = sentences.iter().flat_map(|s| s.citations.clone()).collect();
    let groups: HashSet<i64> = hits
        .iter()
        .filter(|h| cited.contains(&h.chunk_id))
        .map(|h| h.version_group)
        .collect();
    let versions: Vec<SearchHit> = hits
        .iter()
        .filter(|h| groups.contains(&h.version_group))
        .cloned()
        .collect();
    if versions.iter().all(|h| h.doc_id == versions[0].doc_id) {
        return Ok(Vec::new());
    }
    let texts = synthesizer::read_sources(db, &versions)?;
    let passages: Vec<_> = versions
        .iter()
        .filter_map(|h| {
            let s = texts.iter().find(|s| s.chunk_id.0 == h.chunk_id)?;
            Some((h, s.text.as_str(), pieces(&s.text)))
        })
        .collect();
    let mut out: Vec<VersionValue> = Vec::new();
    for (hit, text, own) in passages.iter().filter(|p| cited.contains(&p.0.chunk_id)) {
        let stated: Vec<_> = sentences
            .iter()
            .filter(|s| s.citations.contains(&hit.chunk_id))
            .flat_map(|s| synthesizer::mentions(&s.text))
            .collect();
        let mut closest: Vec<(f32, &SearchHit, &str)> = Vec::new();
        for (other, theirs, p) in &passages {
            if other.version_group != hit.version_group || other.doc_id == hit.doc_id {
                continue;
            }
            let share = shared(own, p);
            if share < SAME_SHARE {
                continue;
            }
            // `shared` counts on the shorter text, so a short text inside `text` would come first.
            let alike = share * own.len().min(p.len()) as f32 / own.len().max(p.len()) as f32;
            match closest.iter_mut().find(|c| c.1.doc_id == other.doc_id) {
                Some(c) if c.0 >= alike => {}
                Some(c) => *c = (alike, *other, *theirs),
                None => closest.push((alike, *other, *theirs)),
            }
        }
        for (_, other, theirs) in closest {
            for (a, b) in synthesizer::conflicts_between(text, theirs) {
                if !stated
                    .iter()
                    .any(|m| m.unit == a.unit && synthesizer::same(m.value, a.value))
                {
                    continue;
                }
                let value = VersionValue {
                    cited: text[a.span].to_owned(),
                    other: theirs[b.span].to_owned(),
                    other_chunk_id: other.chunk_id,
                };
                if !out.contains(&value) {
                    out.push(value);
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rag::embedder::FakeEmbedder;
    use crate::rag::hybrid::tests::add_doc;
    use crate::rag::hybrid::MatchKind;
    use crate::storage::db::tests::temp_db;

    #[test]
    fn version_markers_normalize_away() {
        for name in [
            "Report.docx",
            "report_v2.docx",
            "Report v1.3.pdf",
            "report-final.pdf",
            "Report FINAL (1).docx",
            "report (12).txt",
            "report_2025-03-04.pdf",
            "report 20250304.docx",
            "report_250304.hwp",
            "report.2025.3.4.pdf",
            "최종 report.docx",
            "report copy.docx",
            "report copy 2.docx",
            "report_rev2.docx",
            "report rev.docx",
        ] {
            assert_eq!(normalized_name(name), "report", "{name}");
        }
        assert_eq!(normalized_name("기획서_v3_최종.docx"), "기획서");
        for name in [
            "제안서_최종본.docx",
            "제안서_진짜최종.docx",
            "제안서 진짜 최종본.docx",
            "제안서_수정본.docx",
            "제안서 사본.docx",
            "제안서사본.docx",
            "제안서 복사본 2.docx",
        ] {
            assert_eq!(normalized_name(name), "제안서", "{name}");
        }
        let nfd: String = "기획서_v3_최종.docx".nfd().collect();
        assert_eq!(normalized_name(&nfd), "기획서");
        assert_eq!(normalized_name("Q3 plan_final.md"), "q3 plan");
    }

    #[test]
    fn different_names_stay_different() {
        for (a, b) in [
            ("report.docx", "budget.docx"),
            ("chapter 3.md", "chapter 4.md"),
            ("invoice 1042.pdf", "invoice 1043.pdf"),
            ("final.pdf", "notes.pdf"),
            ("finalize.md", "ize.md"),
            ("2025 roadmap.md", "2026 roadmap.md"),
            ("copyright.md", "right.md"),
            ("review.md", "iew.md"),
            ("회사본부.md", "회부.md"),
            ("회사본부.md", "회 부.md"),
        ] {
            assert_ne!(normalized_name(a), normalized_name(b), "{a} vs {b}");
        }
        assert_eq!(normalized_name("final.pdf"), "final");
    }

    fn hit(doc_id: i64, file_name: &str) -> SearchHit {
        SearchHit {
            chunk_id: doc_id * 10,
            doc_id,
            file_name: file_name.into(),
            rel_path: file_name.into(),
            folder_label: String::new(),
            page: None,
            section_path: None,
            snippet: String::new(),
            highlights: Vec::new(),
            score: 0.0,
            match_kind: MatchKind::Both,
            reranked: false,
            modified: None,
            version_group: 0,
            referenced_by: None,
        }
    }

    /// A unit vector at `angle` radians from the x axis in the first two of 4 dimensions.
    fn at(angle: f32) -> Vec<f32> {
        vec![angle.cos(), angle.sin(), 0.0, 0.0]
    }

    fn groups(hits: &[SearchHit], vectors: &[(i64, Vec<f32>)]) -> Vec<(i64, i64)> {
        let mut hits = hits.to_vec();
        group(&mut hits, |d| {
            Ok(vectors
                .iter()
                .find(|(id, _)| *id == d.0)
                .map(|(_, v)| v.clone()))
        })
        .unwrap();
        hits.iter().map(|h| (h.doc_id, h.version_group)).collect()
    }

    #[test]
    fn same_name_and_close_vectors_fold_under_the_best_ranked() {
        // cos(0.2) ≈ 0.980, cos(0.35) ≈ 0.939: both above 0.92.
        let hits = [
            hit(7, "Report final.pdf"),
            hit(3, "report_v2.docx"),
            hit(7, "Report final.pdf"),
            hit(9, "report (1).docx"),
        ];
        let v = [(7, at(0.0)), (3, at(0.2)), (9, at(0.35))];
        assert_eq!(groups(&hits, &v), [(7, 7), (3, 7), (7, 7), (9, 7)]);
    }

    #[test]
    fn same_name_with_different_content_stays_apart() {
        // cos(0.5) ≈ 0.878, under 0.92: a template filled in for two clients.
        let hits = [hit(1, "contract.docx"), hit(2, "contract (1).docx")];
        assert_eq!(
            groups(&hits, &[(1, at(0.0)), (2, at(0.5))]),
            [(1, 1), (2, 2)]
        );
        // A document without vectors never groups.
        assert_eq!(groups(&hits, &[(1, at(0.0))]), [(1, 1), (2, 2)]);
    }

    #[test]
    fn close_vectors_with_other_names_stay_apart_and_load_no_vector() {
        let mut hits = [hit(1, "minutes.md"), hit(2, "agenda.md")];
        group(&mut hits, |_| panic!("no vector needed")).unwrap();
        assert_eq!((hits[0].version_group, hits[1].version_group), (1, 2));
    }

    #[test]
    fn a_stated_value_is_compared_with_the_closest_passage_of_each_other_version() {
        let (_dir, db) = temp_db();
        let f = db.upsert_folder("/f", "f").unwrap();
        let notice = "The tenant gives the landlord written notice of 30 days before moving out. \
                      The deposit is paid back within 14 days.";
        // Alike in words, but about another clause.
        let repair =
            "The landlord gives the tenant written notice of 7 days before a repair visit.";
        let mut hits = Vec::new();
        for (doc, texts) in [
            ("lease.txt", vec![notice.to_owned()]),
            (
                "lease_v1.txt",
                vec![repair.into(), notice.replace("30", "60")],
            ),
            ("lease_v2.txt", vec![repair.into(), notice.into()]),
            ("letter.txt", vec![notice.replace("30", "90")]),
        ] {
            let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
            let d = add_doc(&db, f, doc, &texts, &FakeEmbedder);
            for c in db.chunk_ids(d).unwrap() {
                hits.push(SearchHit {
                    chunk_id: c.0,
                    version_group: if doc == "letter.txt" { 2 } else { 1 },
                    ..hit(d.0, doc)
                });
            }
        }
        let says = |text: &str| {
            let s = AnswerSentence {
                text: text.into(),
                citations: vec![hits[0].chunk_id],
            };
            version_values(&db, &hits, &[s]).unwrap()
        };
        let differs = VersionValue {
            cited: "30 days".into(),
            other: "60 days".into(),
            other_chunk_id: hits[2].chunk_id,
        };
        assert_eq!(says("The notice is 30 days."), [differs]);
        assert_eq!(says("The deposit comes back within 14 days."), []);
        assert_eq!(version_values(&db, &hits, &[]).unwrap(), []);
    }

    #[test]
    fn cosine_handles_zero_vectors() {
        assert_eq!(cosine(&[0.0, 0.0], &[1.0, 0.0]), 0.0);
        assert!((cosine(&[2.0, 0.0], &[1.0, 0.0]) - 1.0).abs() < 1e-6);
    }
}
