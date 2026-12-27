// SPDX-License-Identifier: GPL-3.0-or-later
//! Documents similar to those the user opened last or marked as a favorite (ADR-127), for the
//! empty Search page. Each is related (ADR-055) to one of a few seed documents and says which.

use serde::Serialize;
use unicode_normalization::UnicodeNormalization;

use super::error::RagError;
use super::related::{self, RelatedDoc};
use super::revisions;
use crate::storage::db::{Db, DocId};
use crate::storage::doc_terms::DocProfile;

/// Seeds from each list.
const SEEDS: usize = 3;
const PER_SEED: usize = 2;
const SHOWN: usize = 6;
/// Different shared keywords that make a reason. One is too often an everyday word.
const MIN_KEYWORDS: usize = 2;

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct SuggestedDoc {
    #[serde(flatten)]
    pub doc: RelatedDoc,
    /// The file name of the document it is similar to.
    pub seed_name: String,
    /// That document is a seed as a favorite, not as one opened last.
    pub seed_is_favorite: bool,
}

struct Seed {
    id: DocId,
    name: String,
    favorite: bool,
}

/// What tells whether two documents are one for the reader.
struct Identity {
    id: DocId,
    name: String,
    hash: Option<Vec<u8>>,
    vector: Option<Vec<f32>>,
}

impl Identity {
    fn read(db: &Db, all: &[DocProfile], id: DocId, file_name: &str) -> Result<Self, RagError> {
        Ok(Self {
            id,
            name: revisions::normalized_name(file_name),
            hash: db.content_hash(id)?,
            vector: match all.iter().find(|p| p.doc_id == id) {
                Some(p) => p.embedding.clone(),
                None => db.doc_vector(id)?,
            },
        })
    }

    /// The same document, a copy of it, or a version of it by the rule of `revisions::groups`.
    fn same(&self, other: &Self) -> bool {
        self.id == other.id
            || (self.hash.is_some() && self.hash == other.hash)
            || (self.name == other.name
                && matches!((&self.vector, &other.vector),
                    (Some(a), Some(b)) if revisions::alike(a, b)))
    }
}

/// How many of `terms` are different words. One that begins another is the same word: the keyword
/// index holds a Korean verb as "올리" and "올린다", which only match letter by letter (NFD).
fn different(terms: &[String]) -> usize {
    let mut seen: Vec<String> = Vec::new();
    for term in terms {
        let term: String = term.to_lowercase().nfd().collect();
        if !seen
            .iter()
            .any(|s| s.starts_with(&term) || term.starts_with(s.as_str()))
        {
            seen.push(term);
        }
    }
    seen.len()
}

/// Up to 6 documents related to the 3 opened last and the 3 newest favorites, one per seed in
/// turn and 2 per seed at most. Each shares 2 keywords with its seed or is named by it, and none is
/// a recent document, a favorite, or a copy or version of one or of another suggestion. `now` is
/// in Unix seconds.
pub fn suggested_docs(db: &Db, now: i64) -> Result<Vec<SuggestedDoc>, RagError> {
    let opened = db.recent_docs(now)?;
    let favorites = db.favorites()?;
    let mut seeds: Vec<Seed> = opened
        .iter()
        .take(SEEDS)
        .map(|d| Seed {
            id: DocId(d.doc_id),
            name: d.file_name.clone(),
            favorite: false,
        })
        .collect();
    let marked: Vec<Seed> = favorites
        .iter()
        .filter(|d| !seeds.iter().any(|s| s.id.0 == d.doc_id))
        .take(SEEDS)
        .map(|d| Seed {
            id: DocId(d.doc_id),
            name: d.file_name.clone(),
            favorite: true,
        })
        .collect();
    seeds.extend(marked);
    if seeds.is_empty() {
        return Ok(Vec::new());
    }

    let ids: Vec<DocId> = seeds.iter().map(|s| s.id).collect();
    let (all, named) = related::profiles_and_names(db, &ids)?;
    let mut candidates: Vec<_> = seeds
        .iter()
        .zip(&named)
        .filter_map(|(seed, named)| {
            let profile = all.iter().find(|p| p.doc_id == seed.id)?;
            let docs = related::related(profile, &all, named, all.len());
            // The same folder, a near date, or a similar vector alone is no reason to show.
            let explained = docs.into_iter().filter(|d| {
                different(&d.shared_terms) >= MIN_KEYWORDS || d.referenced_by.is_some()
            });
            Some((seed, explained))
        })
        .collect();

    let mut taken = opened
        .iter()
        .map(|d| (d.doc_id, &d.file_name))
        .chain(favorites.iter().map(|d| (d.doc_id, &d.file_name)))
        .map(|(id, name)| Identity::read(db, &all, DocId(id), name))
        .collect::<Result<Vec<_>, _>>()?;
    let mut out = Vec::new();
    for _ in 0..PER_SEED {
        for (seed, docs) in &mut candidates {
            if out.len() == SHOWN {
                return Ok(out);
            }
            for doc in docs {
                let identity = Identity::read(db, &all, DocId(doc.doc_id), &doc.file_name)?;
                if taken.iter().any(|t| t.same(&identity)) {
                    continue;
                }
                taken.push(identity);
                out.push(SuggestedDoc {
                    doc,
                    seed_name: seed.name.clone(),
                    seed_is_favorite: seed.favorite,
                });
                break;
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ingest::chunker::Chunk;
    use crate::ingest::hash::{FileStat, FileState};
    use crate::storage::db::tests::temp_db;
    use crate::storage::vector_store::DIM;

    const NOW: i64 = 1_800_000_000;

    /// Indexes `text` as `rel`, its content hash and its vector's axis both `content`. No vector
    /// is stored for 0.
    fn add(db: &Db, folder: i64, rel: &str, text: &str, content: u8) -> DocId {
        let doc = db.insert_pending_document(folder, rel, "txt").unwrap();
        let state = FileState {
            stat: FileStat {
                size: 1,
                mtime_ns: 1,
            },
            sha256: [content; 32],
        };
        let chunk = Chunk {
            doc_id: doc,
            chunk_index: 0,
            page: None,
            section_path: None,
            start_offset: 0,
            end_offset: text.chars().count() as u32,
            bbox: None,
            text: text.into(),
            sha256: [content; 32],
        };
        let mut vector = vec![0.0; DIM];
        vector[usize::from(content)] = 1.0;
        db.replace_chunks(doc, &state, &[], &[chunk], &[vector])
            .unwrap();
        if content == 0 {
            db.write(|c| c.execute("DELETE FROM vec_chunks WHERE chunk_id IN (SELECT id FROM chunks WHERE doc_id = ?1)", [doc.0]))
                .unwrap();
        }
        assert!(db.refresh_doc_terms(doc).unwrap());
        doc
    }

    fn folder(db: &Db, path: &str) -> i64 {
        db.upsert_folder(path, "Work").unwrap()
    }

    fn open(db: &Db, doc: DocId, at: i64) {
        db.record_open(db.chunk_ids(doc).unwrap()[0], at).unwrap();
    }

    /// Each suggestion's file name and its seed's.
    fn names(db: &Db) -> Vec<(String, String)> {
        let docs = suggested_docs(db, NOW + 100).unwrap();
        docs.into_iter()
            .map(|d| (d.doc.file_name, d.seed_name))
            .collect()
    }

    fn pairs(want: &[(&str, &str)]) -> Vec<(String, String)> {
        want.iter()
            .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
            .collect()
    }

    #[test]
    fn opens_of_two_topics_suggest_two_documents_of_each_in_turn() {
        let (_dir, db) = temp_db();
        let f = folder(&db, "/f");
        let mut content = 0;
        let mut topic = |dir: &str, word: &str, word2: &str| {
            [1, 2, 3, 4].map(|i| {
                content += 1;
                let rel = format!("{dir}{i}/{word}{i}.txt");
                add(&db, f, &rel, &format!("{word} {word2}"), content)
            })
        };
        let garden = topic("g", "garden", "soil");
        let budget = topic("b", "budget", "invoice");
        assert_eq!(names(&db), [], "nothing opened and no favorite");
        open(&db, garden[0], NOW);
        open(&db, budget[0], NOW + 1);
        let want = pairs(&[
            ("budget2.txt", "budget1.txt"),
            ("garden2.txt", "garden1.txt"),
            ("budget3.txt", "budget1.txt"),
            ("garden3.txt", "garden1.txt"),
        ]);
        assert_eq!(names(&db), want);
        let first = &suggested_docs(&db, NOW + 100).unwrap()[0];
        assert!(!first.seed_is_favorite);
        assert_eq!(first.doc.shared_terms.len(), 2);

        // What is on the page already gives its place to the next one.
        db.set_favorite(budget[1], true, NOW).unwrap();
        db.set_favorite(budget[0], true, NOW).unwrap();
        let got = suggested_docs(&db, NOW + 100).unwrap();
        let got: Vec<_> = got
            .iter()
            .map(|d| (d.doc.file_name.as_str(), d.seed_is_favorite))
            .collect();
        assert_eq!(
            got,
            [
                ("budget3.txt", false),
                ("garden2.txt", false),
                ("budget4.txt", true),
                ("garden3.txt", false),
            ]
        );
    }

    #[test]
    fn six_at_most_from_the_three_newest_of_each_list() {
        let (_dir, db) = temp_db();
        let f = folder(&db, "/f");
        let words = [
            "apple", "brick", "cloud", "drum", "eagle", "flute", "grape", "house",
        ];
        let mut content = 0;
        for (i, word) in words.iter().enumerate() {
            let docs = ["one", "two", "three"].map(|n| {
                content += 1;
                add(
                    &db,
                    f,
                    &format!("{word}{n}/{word} {n}.txt"),
                    &format!("{word} ticket{word}"),
                    content,
                )
            });
            let at = NOW + i as i64;
            if i < 4 {
                open(&db, docs[0], at);
            } else {
                db.set_favorite(docs[0], true, at).unwrap();
            }
        }
        let seeds: Vec<String> = names(&db).into_iter().map(|(_, seed)| seed).collect();
        assert_eq!(
            seeds,
            ["drum", "cloud", "brick", "house", "grape", "flute"].map(|w| format!("{w} one.txt"))
        );
    }

    #[test]
    fn copies_and_versions_of_what_is_listed_or_suggested_are_left_out() {
        let (_dir, db) = temp_db();
        let f = folder(&db, "/f");
        let seed = add(&db, f, "a/plan.txt", "garden soil", 1);
        let listed = add(&db, f, "b/seeds.txt", "garden soil", 2);
        // Copies: the same content under another name.
        add(&db, f, "c/other.txt", "garden soil", 1);
        add(&db, f, "c/again.txt", "garden soil", 2);
        // Versions: the same name but for its marker, and the same vector.
        let version = add(&db, f, "d/seeds v2.txt", "garden garden soil", 2);
        db.write(|c| {
            c.execute(
                "UPDATE doc_versions SET sha256 = zeroblob(32) WHERE doc_id = ?1",
                [version.0],
            )
        })
        .unwrap();
        // The same name with other content is another document.
        add(&db, f, "e/plan v2.txt", "garden soil", 3);
        add(&db, f, "e/copy of e.txt", "garden soil", 3);
        add(&db, f, "g/tools.txt", "garden soil", 4);
        open(&db, seed, NOW);
        db.set_favorite(listed, true, NOW).unwrap();
        assert_eq!(
            names(&db),
            pairs(&[("plan v2.txt", "plan.txt"), ("tools.txt", "seeds.txt")])
        );
        // A file waiting to be read again has no hash of its own; its last version's counts.
        db.write(|c| c.execute("UPDATE documents SET sha256 = NULL", []))
            .unwrap();
        assert_eq!(names(&db).len(), 2);
    }

    #[test]
    fn one_shared_word_is_no_reason_however_many_forms_of_it_are_shared() {
        let terms = |t: &[&str]| t.iter().map(|t| (*t).to_owned()).collect::<Vec<_>>();
        assert_eq!(different(&terms(&["올리", "올린다"])), 1);
        assert_eq!(different(&terms(&["Confidential", "confidentiality"])), 1);
        assert_eq!(different(&terms(&["예산", "검토"])), 2);
        assert_eq!(different(&[]), 0);

        let (_dir, db) = temp_db();
        let f = folder(&db, "/f");
        let seed = add(&db, f, "a/plan.txt", "garden soil", 1);
        add(&db, f, "b/party.txt", "garden music", 2);
        open(&db, seed, NOW);
        assert_eq!(names(&db), []);
        add(&db, f, "c/tools.txt", "garden soil hammer", 3);
        assert_eq!(names(&db), pairs(&[("tools.txt", "plan.txt")]));
    }

    #[test]
    fn the_same_folder_date_or_vector_alone_suggests_nothing_but_a_file_reference_does() {
        let (_dir, db) = temp_db();
        let f = folder(&db, "/f");
        let seed = add(&db, f, "a/plan.txt", "garden, see tools.txt", 1);
        add(&db, f, "a/invoice.txt", "payment", 1);
        db.write(|c| {
            c.execute(
                "UPDATE doc_versions SET sha256 = zeroblob(32) WHERE doc_id <> ?1",
                [seed.0],
            )
        })
        .unwrap();
        open(&db, seed, NOW);
        assert_eq!(names(&db), []);
        let tools = add(&db, f, "b/tools.txt", "hammer", 2);
        assert!(db.refresh_refs(tools).unwrap());
        assert!(db.refresh_refs(seed).unwrap());
        let got = suggested_docs(&db, NOW + 100).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].doc.file_name, "tools.txt");
        assert!(got[0].doc.shared_terms.is_empty());
        assert_eq!(got[0].doc.referenced_by.as_ref().unwrap().doc_id, seed.0);
    }

    #[test]
    fn a_favorite_suggests_with_history_off_and_no_vectors_and_not_from_a_disabled_folder() {
        let (_dir, db) = temp_db();
        let (f, off) = (folder(&db, "/f"), folder(&db, "/off"));
        let a = add(&db, f, "plan.txt", "garden soil", 0);
        let b = add(&db, f, "tools.txt", "garden soil", 0);
        for (doc, content) in [(a, 7u8), (b, 8)] {
            db.write(|c| {
                c.execute(
                    "UPDATE doc_versions SET sha256 = ?2 WHERE doc_id = ?1",
                    rusqlite::params![doc.0, vec![content; 32]],
                )
            })
            .unwrap();
        }
        add(&db, off, "hidden.txt", "garden soil", 3);
        db.set_folder_enabled(off, false).unwrap();
        open(&db, b, NOW);
        db.set_open_history(false).unwrap();
        assert_eq!(names(&db), []);
        db.set_favorite(a, true, NOW).unwrap();
        assert_eq!(names(&db), pairs(&[("tools.txt", "plan.txt")]));
        // A favorite whose folder is off seeds nothing.
        db.set_folder_enabled(off, true).unwrap();
        db.set_folder_enabled(f, false).unwrap();
        assert_eq!(names(&db), []);
    }

    #[test]
    #[ignore = "timing; run in release"]
    fn suggestions_from_six_seeds_over_two_thousand_documents_take_under_200_ms() {
        use std::time::{Duration, Instant};
        let (_dir, db) = temp_db();
        related::tests::seed(&db, 2_000);
        for i in 0..8 {
            open(&db, DocId(1 + i * 97), NOW + i);
            db.set_favorite(DocId(1_000 + i * 97), true, NOW + i)
                .unwrap();
        }
        let mut runs: Vec<Duration> = (0..15)
            .map(|_| {
                let t = Instant::now();
                let got = suggested_docs(&db, NOW + 100).unwrap();
                let took = t.elapsed();
                assert_eq!(got.len(), SHOWN);
                took
            })
            .collect();
        println!("suggested_docs over 2,000 docs, first run {:?}", runs[0]);
        runs.sort();
        let t = Instant::now();
        let all = db.doc_profiles().unwrap();
        let read = t.elapsed();
        let t = Instant::now();
        for p in &all[..6] {
            related::related(p, &all, &[], all.len());
        }
        println!(
            "median {:?}, {:?} to {:?}; once: read {read:?}, scoring 6 seeds {:?}",
            runs[7],
            runs[0],
            runs[14],
            t.elapsed()
        );
        assert!(runs[7] < Duration::from_millis(200));
    }
}
