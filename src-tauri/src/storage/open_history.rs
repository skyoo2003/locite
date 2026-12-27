// SPDX-License-Identifier: GPL-3.0-or-later
//! Open history (ADR-124): when each document was last opened from the app, one `doc_opens` row
//! per document, for the library's Recently opened list. On unless `OPEN_HISTORY_OFF_SETTING`
//! is set. And search history (ADR-125): which documents were opened from which search, in
//! `query_opens`, for the library's "Opened before from this search". Off unless
//! `QUERY_HISTORY_SETTING` is "1". All calls block.

use rusqlite::{params, Connection, Params, Row};
use serde::Serialize;
use unicode_normalization::UnicodeNormalization;

use super::db::{upsert_setting, ChunkId, Db};
use super::error::StorageError;
use super::vector_store::folder_label;

const OPEN_HISTORY_OFF_SETTING: &str = "open_history_off";
const QUERY_HISTORY_SETTING: &str = "query_history";
const KEEP_SECS: i64 = 90 * 86_400;
const SHOWN: i64 = 8;
const SHOWN_FOR_QUERY: i64 = 3;
const MAX_QUERY_CHARS: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct RecentDoc {
    #[cfg_attr(test, ts(type = "number"))]
    pub doc_id: i64,
    /// The document's first chunk, which opening it starts at.
    #[cfg_attr(test, ts(type = "number"))]
    pub chunk_id: i64,
    pub file_name: String,
    pub folder_label: String,
    /// Unix seconds.
    #[cfg_attr(test, ts(type = "number"))]
    pub opened_at: i64,
    /// Its indexed content differs from what it was when opened.
    pub changed_since: bool,
}

// `documents.sha256` is NULL while a file waits to be read again, so the content hash comes from
// the last version.
pub(super) const LAST_SHA: &str = "(SELECT v.sha256 FROM doc_versions v WHERE v.doc_id = d.id
     ORDER BY v.seen_at DESC, v.id DESC LIMIT 1)";

// `query_opens` holds no hash, so the content at the open is the version last seen by then.
const SHA_AT_OPEN: &str = "(SELECT v.sha256 FROM doc_versions v WHERE v.doc_id = d.id
     AND v.seen_at <= o.opened_at ORDER BY v.seen_at DESC, v.id DESC LIMIT 1)";

/// Joins `o.doc_id` to its document `d`, folder `f`, and first chunk `c`, and keeps what search
/// can find: a document with a chunk, in an enabled folder. Ends inside the WHERE clause.
pub(super) const SEARCHABLE: &str = "JOIN documents d ON d.id = o.doc_id
     JOIN folders f ON f.id = d.folder_id
     JOIN chunks c ON c.id = (SELECT id FROM chunks WHERE doc_id = d.id
                              ORDER BY chunk_index LIMIT 1)
     WHERE f.enabled = 1";

/// The form a query is stored and looked up in, so case, spacing, and Unicode form do not
/// matter. `None` when it is empty or too long to keep.
fn normalize(query: &str) -> Option<String> {
    let folded: String = query.to_lowercase().nfc().collect();
    let q = folded.split_whitespace().collect::<Vec<_>>().join(" ");
    (!q.is_empty() && q.chars().count() <= MAX_QUERY_CHARS).then_some(q)
}

/// The newest rows of `opens` that can still be opened: indexed, with a chunk, in an enabled
/// folder. `sha` is the content hash at the open. `params`: the oldest time shown, the limit,
/// then what `filter` reads.
fn list(
    c: &Connection,
    opens: &str,
    sha: &str,
    filter: &str,
    params: impl Params,
) -> rusqlite::Result<Vec<RecentDoc>> {
    c.prepare_cached(&format!(
        // An edit from before the open that was indexed after it is not a change; mtime is in
        // nanoseconds.
        "SELECT d.id, c.id, d.rel_path, f.label, f.path, o.opened_at,
                coalesce({sha} <> {LAST_SHA} AND d.mtime > o.opened_at * 1000000000, 0)
         FROM {opens} o {SEARCHABLE}
           AND d.status = 'indexed' AND o.opened_at >= ?1 {filter}
         ORDER BY o.opened_at DESC, d.id DESC LIMIT ?2"
    ))?
    .query_map(params, recent_doc)?
    .collect()
}

fn recent_doc(r: &Row<'_>) -> rusqlite::Result<RecentDoc> {
    let rel_path: String = r.get(2)?;
    let path: String = r.get(4)?;
    Ok(RecentDoc {
        doc_id: r.get(0)?,
        chunk_id: r.get(1)?,
        file_name: rel_path.rsplit('/').next().unwrap_or_default().to_owned(),
        folder_label: folder_label(r.get(3)?, &path),
        opened_at: r.get(5)?,
        changed_since: r.get(6)?,
    })
}

/// Drops the rows of both tables past 90 days.
fn expire(c: &Connection, now: i64) -> rusqlite::Result<()> {
    for table in ["doc_opens", "query_opens"] {
        c.execute(
            &format!("DELETE FROM {table} WHERE opened_at < ?1"),
            [now - KEEP_SECS],
        )?;
    }
    Ok(())
}

impl Db {
    /// Records that `chunk`'s document was opened at `now` (Unix seconds) and drops rows past
    /// 90 days. The insert reads the switch itself, so an open racing it leaves no row.
    pub fn record_open(&self, chunk: ChunkId, now: i64) -> Result<(), StorageError> {
        self.write(|c| {
            let tx = c.transaction()?;
            tx.execute(
                &format!(
                    "INSERT INTO doc_opens(doc_id, opened_at, sha256)
                     SELECT d.id, ?2, {LAST_SHA}
                     FROM chunks c JOIN documents d ON d.id = c.doc_id
                     WHERE c.id = ?1
                       AND coalesce((SELECT value FROM settings WHERE key = ?3), '0') = '0'
                     ON CONFLICT(doc_id) DO UPDATE SET opened_at = excluded.opened_at,
                         sha256 = excluded.sha256"
                ),
                params![chunk.0, now, OPEN_HISTORY_OFF_SETTING],
            )?;
            expire(&tx, now)?;
            tx.commit()
        })
    }

    /// The last 8 documents opened in the 90 days before `now`, newest first, that can still be
    /// opened: indexed, with a chunk, in an enabled folder.
    pub fn recent_docs(&self, now: i64) -> Result<Vec<RecentDoc>, StorageError> {
        self.read(|c| list(c, "doc_opens", "o.sha256", "", [now - KEEP_SECS, SHOWN]))
    }

    /// Records that `chunk`'s document was opened from a search for `query` at `now` (Unix
    /// seconds), if search history is on. The insert reads the switch itself, as `record_open`'s.
    pub fn record_query_open(
        &self,
        query: &str,
        chunk: ChunkId,
        now: i64,
    ) -> Result<(), StorageError> {
        let Some(query) = normalize(query) else {
            return Ok(());
        };
        self.write(|c| {
            let tx = c.transaction()?;
            tx.execute(
                "INSERT INTO query_opens(query, doc_id, opened_at)
                 SELECT ?1, doc_id, ?3 FROM chunks
                 WHERE id = ?2
                   AND EXISTS (SELECT 1 FROM settings WHERE key = ?4 AND value = '1')
                 ON CONFLICT(query, doc_id) DO UPDATE SET opened_at = excluded.opened_at",
                params![query, chunk.0, now, QUERY_HISTORY_SETTING],
            )?;
            expire(&tx, now)?;
            tx.commit()
        })
    }

    /// The last 3 documents opened from a search for `query`, by the rules of `recent_docs`.
    /// None while search history is off.
    pub fn opened_before(&self, query: &str, now: i64) -> Result<Vec<RecentDoc>, StorageError> {
        let Some(query) = normalize(query) else {
            return Ok(Vec::new());
        };
        self.read(|c| {
            list(
                c,
                "query_opens",
                SHA_AT_OPEN,
                "AND o.query = ?3
                 AND EXISTS (SELECT 1 FROM settings WHERE key = ?4 AND value = '1')",
                params![
                    now - KEEP_SECS,
                    SHOWN_FOR_QUERY,
                    query,
                    QUERY_HISTORY_SETTING
                ],
            )
        })
    }

    /// Whether opens are recorded, by the rule `record_open` applies.
    pub fn open_history_on(&self) -> Result<bool, StorageError> {
        Ok(self
            .setting(OPEN_HISTORY_OFF_SETTING)?
            .is_none_or(|v| v == "0"))
    }

    /// Turning it off deletes the history in the same transaction.
    pub fn set_open_history(&self, on: bool) -> Result<(), StorageError> {
        self.write(|c| {
            let tx = c.transaction()?;
            upsert_setting(&tx, OPEN_HISTORY_OFF_SETTING, if on { "0" } else { "1" })?;
            if !on {
                tx.execute("DELETE FROM doc_opens", [])?;
            }
            tx.commit()
        })
    }

    /// Whether searches are recorded, by the rule `record_query_open` applies.
    pub fn query_history_on(&self) -> Result<bool, StorageError> {
        Ok(self.setting(QUERY_HISTORY_SETTING)?.as_deref() == Some("1"))
    }

    /// Turning it off deletes the searches in the same transaction.
    pub fn set_query_history(&self, on: bool) -> Result<(), StorageError> {
        self.write(|c| {
            let tx = c.transaction()?;
            upsert_setting(&tx, QUERY_HISTORY_SETTING, if on { "1" } else { "0" })?;
            if !on {
                tx.execute("DELETE FROM query_opens", [])?;
            }
            tx.commit()
        })
    }

    /// Clears the opened documents and the searches.
    pub fn clear_history(&self) -> Result<(), StorageError> {
        self.write(|c| {
            let tx = c.transaction()?;
            tx.execute("DELETE FROM doc_opens", [])?;
            tx.execute("DELETE FROM query_opens", [])?;
            tx.commit()
        })
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::ingest::chunker::Chunk;
    use crate::ingest::hash::{FileStat, FileState};
    use crate::storage::db::tests::temp_db;
    use crate::storage::db::DocId;
    use crate::storage::vector_store::DIM;

    pub const NOW: i64 = 1_800_000_000;
    pub const DAY: i64 = 86_400;

    pub fn folder(db: &Db) -> i64 {
        db.upsert_folder("/f", "Work").unwrap()
    }

    /// Indexes `doc` as content `sha`, last edited at `edited` (Unix seconds).
    fn index(db: &Db, doc: DocId, sha: u8, edited: i64) {
        let state = FileState {
            stat: FileStat {
                size: 1,
                mtime_ns: edited * 1_000_000_000,
            },
            sha256: [sha; 32],
        };
        let chunk = Chunk {
            doc_id: doc,
            chunk_index: 0,
            page: None,
            section_path: None,
            start_offset: 0,
            end_offset: 1,
            bbox: None,
            text: "x".into(),
            sha256: [sha; 32],
        };
        db.replace_chunks(doc, &state, &[], &[chunk], &[vec![1.0; DIM]])
            .unwrap();
    }

    pub fn add(db: &Db, folder: i64, rel: &str, sha: u8) -> DocId {
        let doc = db.insert_pending_document(folder, rel, "txt").unwrap();
        index(db, doc, sha, NOW - DAY);
        doc
    }

    fn chunk(db: &Db, doc: DocId) -> ChunkId {
        db.read(|c| {
            c.query_row("SELECT id FROM chunks WHERE doc_id = ?1", [doc.0], |r| {
                r.get(0).map(ChunkId)
            })
        })
        .unwrap()
    }

    fn open(db: &Db, doc: DocId, at: i64) {
        db.record_open(chunk(db, doc), at).unwrap();
    }

    fn open_from(db: &Db, query: &str, doc: DocId, at: i64) {
        db.record_query_open(query, chunk(db, doc), at).unwrap();
    }

    fn before(db: &Db, query: &str, now: i64) -> Vec<String> {
        let docs = db.opened_before(query, now).unwrap();
        docs.into_iter().map(|d| d.file_name).collect()
    }

    fn queries(db: &Db) -> i64 {
        db.read(|c| c.query_row("SELECT count(*) FROM query_opens", [], |r| r.get(0)))
            .unwrap()
    }

    fn names(db: &Db, now: i64) -> Vec<String> {
        let docs = db.recent_docs(now).unwrap();
        docs.into_iter().map(|d| d.file_name).collect()
    }

    fn rows(db: &Db) -> i64 {
        db.read(|c| c.query_row("SELECT count(*) FROM doc_opens", [], |r| r.get(0)))
            .unwrap()
    }

    #[test]
    fn the_last_eight_documents_are_listed_newest_first_once_each() {
        let (_dir, db) = temp_db();
        let f = folder(&db);
        let docs: Vec<DocId> = (0..9)
            .map(|i| add(&db, f, &format!("Sub/{i}.txt"), i))
            .collect();
        for (doc, at) in docs.iter().zip(NOW..) {
            open(&db, *doc, at);
        }
        open(&db, docs[2], NOW + 100);
        assert_eq!(rows(&db), 9);
        let got = db.recent_docs(NOW + 100).unwrap();
        assert_eq!(
            (got[0].file_name.as_str(), got[0].folder_label.as_str()),
            ("2.txt", "Work")
        );
        assert_eq!((got[0].opened_at, got[0].changed_since), (NOW + 100, false));
        assert_eq!(
            names(&db, NOW + 100),
            ["2.txt", "8.txt", "7.txt", "6.txt", "5.txt", "4.txt", "3.txt", "1.txt"]
        );
    }

    #[test]
    fn a_document_that_cannot_be_opened_is_left_out() {
        let (_dir, db) = temp_db();
        let f = folder(&db);
        let (kept, gone) = (add(&db, f, "a.txt", 1), add(&db, f, "b.txt", 2));
        open(&db, kept, NOW);
        open(&db, gone, NOW + 1);
        db.delete_document(gone).unwrap();
        assert_eq!(names(&db, NOW + 1), ["a.txt"]);
        assert_eq!(rows(&db), 1);
        db.set_folder_enabled(f, false).unwrap();
        assert!(names(&db, NOW + 1).is_empty());
        db.set_folder_enabled(f, true).unwrap();
        assert_eq!(names(&db, NOW + 1), ["a.txt"]);
    }

    #[test]
    fn only_content_edited_after_the_open_counts_as_changed() {
        let (_dir, db) = temp_db();
        let f = folder(&db);
        let doc = add(&db, f, "a.txt", 1);
        let changed = || db.recent_docs(NOW + DAY).unwrap()[0].changed_since;
        open(&db, doc, NOW);
        // Edited before the open and indexed after it: the user saw this content.
        index(&db, doc, 2, NOW - 1);
        assert!(!changed());
        index(&db, doc, 3, NOW + 60);
        assert!(changed());
        // Put back as it was.
        index(&db, doc, 1, NOW + 120);
        assert!(!changed());
        // A migration that has files read again clears the hash; nothing changed.
        db.write(|c| c.execute("UPDATE documents SET sha256 = NULL", []))
            .unwrap();
        open(&db, doc, NOW);
        assert!(!changed());
        index(&db, doc, 4, NOW + 180);
        assert!(changed());
        open(&db, doc, NOW + 240);
        assert!(!changed());
    }

    #[test]
    fn a_moved_document_keeps_its_row_and_is_not_changed() {
        let (_dir, db) = temp_db();
        let f = folder(&db);
        let doc = add(&db, f, "a.txt", 1);
        index(&db, doc, 1, NOW + 60);
        open(&db, doc, NOW);
        let from = db.move_candidates(None, &[1; 32], "txt").unwrap().remove(0);
        assert!(db.relink_document(&from, f, "New/b.txt", None).unwrap());
        let got = db.recent_docs(NOW).unwrap();
        assert_eq!(
            (got[0].file_name.as_str(), got[0].changed_since),
            ("b.txt", false)
        );
    }

    #[test]
    fn opens_are_forgotten_after_90_days() {
        let (_dir, db) = temp_db();
        let f = folder(&db);
        let (a, b) = (add(&db, f, "a.txt", 1), add(&db, f, "b.txt", 2));
        open(&db, a, NOW);
        assert_eq!(names(&db, NOW + 90 * DAY), ["a.txt"]);
        // Not listed even before the next open deletes the row.
        assert!(names(&db, NOW + 90 * DAY + 1).is_empty());
        assert_eq!(rows(&db), 1);
        open(&db, b, NOW + 90 * DAY + 1);
        assert_eq!(rows(&db), 1);
    }

    #[test]
    fn off_deletes_the_history_and_records_nothing() {
        let (_dir, db) = temp_db();
        let doc = add(&db, folder(&db), "a.txt", 1);
        assert!(db.open_history_on().unwrap());
        open(&db, doc, NOW);
        db.set_open_history(false).unwrap();
        assert!(!db.open_history_on().unwrap());
        assert_eq!(rows(&db), 0);
        open(&db, doc, NOW);
        assert_eq!(rows(&db), 0);
        db.set_open_history(true).unwrap();
        open(&db, doc, NOW);
        assert_eq!(rows(&db), 1);
        db.clear_history().unwrap();
        assert_eq!(rows(&db), 0);
        assert!(db.open_history_on().unwrap());
        // A value the app never writes records nothing either.
        db.set_setting(OPEN_HISTORY_OFF_SETTING, "?").unwrap();
        open(&db, doc, NOW);
        assert_eq!(rows(&db), 0);
    }

    #[test]
    fn a_search_is_kept_only_while_its_own_switch_is_on() {
        let (_dir, db) = temp_db();
        let doc = add(&db, folder(&db), "a.txt", 1);
        assert!(!db.query_history_on().unwrap());
        open_from(&db, "budget", doc, NOW);
        assert_eq!(queries(&db), 0);
        // A value the app never writes counts as off, for rows already there too.
        db.set_query_history(true).unwrap();
        open_from(&db, "budget", doc, NOW);
        assert_eq!(before(&db, "budget", NOW), ["a.txt"]);
        db.set_setting(QUERY_HISTORY_SETTING, "yes").unwrap();
        assert!(!db.query_history_on().unwrap());
        assert!(before(&db, "budget", NOW).is_empty());
        open_from(&db, "plan", doc, NOW);
        assert_eq!(queries(&db), 1);

        db.set_query_history(true).unwrap();
        open(&db, doc, NOW);
        // Neither switch touches the other's rows.
        db.set_open_history(false).unwrap();
        assert_eq!((rows(&db), queries(&db)), (0, 1));
        open_from(&db, "plan", doc, NOW);
        assert_eq!((rows(&db), queries(&db)), (0, 2));
        db.set_open_history(true).unwrap();
        open(&db, doc, NOW);
        db.set_query_history(false).unwrap();
        assert!(!db.query_history_on().unwrap());
        assert_eq!((rows(&db), queries(&db)), (1, 0));
        open_from(&db, "plan", doc, NOW);
        assert_eq!(queries(&db), 0);
    }

    #[test]
    fn clear_empties_both_histories_and_leaves_the_switches() {
        let (_dir, db) = temp_db();
        let doc = add(&db, folder(&db), "a.txt", 1);
        db.set_query_history(true).unwrap();
        open(&db, doc, NOW);
        open_from(&db, "budget", doc, NOW);
        assert_eq!((rows(&db), queries(&db)), (1, 1));
        db.clear_history().unwrap();
        assert_eq!((rows(&db), queries(&db)), (0, 0));
        assert!(db.open_history_on().unwrap() && db.query_history_on().unwrap());
    }

    #[test]
    fn a_search_matches_whatever_its_case_spacing_and_unicode_form() {
        let (_dir, db) = temp_db();
        let doc = add(&db, folder(&db), "a.txt", 1);
        db.set_query_history(true).unwrap();
        // Decomposed, as text from a file name can be.
        let decomposed: String = "예산 Résumé".nfd().collect();
        open_from(&db, &format!("  {decomposed}\u{3000}\t2026 "), doc, NOW);
        assert_eq!(before(&db, "예산  résumé 2026", NOW), ["a.txt"]);
        assert_eq!(before(&db, "예산 RÉSUMÉ 2026\n", NOW), ["a.txt"]);
        for other in [
            "예산 résumé",
            "예산résumé 2026",
            "2026 예산 résumé",
            "",
            "%",
        ] {
            assert!(before(&db, other, NOW).is_empty(), "{other}");
        }
        open_from(&db, "예산 résumé 2026", doc, NOW + 1);
        assert_eq!(queries(&db), 1);
    }

    #[test]
    fn an_empty_or_over_long_search_is_not_kept() {
        let (_dir, db) = temp_db();
        let doc = add(&db, folder(&db), "a.txt", 1);
        db.set_query_history(true).unwrap();
        let (fits, long) = ("가".repeat(200), "가".repeat(201));
        for q in ["", " \n\t", &long] {
            open_from(&db, q, doc, NOW);
            assert!(before(&db, q, NOW).is_empty());
        }
        assert_eq!(queries(&db), 0);
        open_from(&db, &format!(" {fits} "), doc, NOW);
        assert_eq!(before(&db, &fits, NOW), ["a.txt"]);
    }

    #[test]
    fn a_search_lists_its_last_three_documents_that_can_be_opened() {
        let (_dir, db) = temp_db();
        let f = folder(&db);
        db.set_query_history(true).unwrap();
        let docs: Vec<DocId> = (0..5)
            .map(|i| add(&db, f, &format!("{i}.txt"), i))
            .collect();
        for (doc, at) in docs.iter().zip(NOW..) {
            open_from(&db, "budget", *doc, at);
        }
        open_from(&db, "budget", docs[0], NOW + 10);
        open_from(&db, "plan", docs[1], NOW + 11);
        assert_eq!(before(&db, "budget", NOW + 11), ["0.txt", "4.txt", "3.txt"]);
        db.delete_document(docs[4]).unwrap();
        assert_eq!(before(&db, "budget", NOW + 11), ["0.txt", "3.txt", "2.txt"]);
        assert_eq!(queries(&db), 5);
        db.set_folder_enabled(f, false).unwrap();
        assert!(before(&db, "budget", NOW + 11).is_empty());
    }

    #[test]
    fn searches_are_forgotten_after_90_days() {
        let (_dir, db) = temp_db();
        let doc = add(&db, folder(&db), "a.txt", 1);
        db.set_query_history(true).unwrap();
        open_from(&db, "budget", doc, NOW);
        assert_eq!(before(&db, "budget", NOW + 90 * DAY), ["a.txt"]);
        assert!(before(&db, "budget", NOW + 90 * DAY + 1).is_empty());
        assert_eq!(queries(&db), 1);
        // Any open deletes it, not only one from a search.
        open(&db, doc, NOW + 90 * DAY + 1);
        assert_eq!(queries(&db), 0);
    }

    #[test]
    fn a_document_edited_since_it_was_opened_from_a_search_says_so() {
        let (_dir, db) = temp_db();
        let doc = add(&db, folder(&db), "a.txt", 1);
        db.set_query_history(true).unwrap();
        // `replace_chunks` stamps versions with the real clock, so the open is placed around it.
        let real = crate::storage::documents::now();
        let changed = || db.opened_before("budget", real).unwrap()[0].changed_since;
        db.write(|c| c.execute("UPDATE doc_versions SET seen_at = ?1", [real - 100]))
            .unwrap();
        open_from(&db, "budget", doc, real - 50);
        assert!(!changed());
        index(&db, doc, 2, real - 60);
        assert!(!changed(), "edited before the open, indexed after it");
        index(&db, doc, 3, real - 10);
        assert!(changed());
        index(&db, doc, 1, real - 5);
        assert!(!changed(), "put back as it was");
    }
}
