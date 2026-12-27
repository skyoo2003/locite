// SPDX-License-Identifier: GPL-3.0-or-later
//! Favorites (ADR-126): the documents the user marked, one `doc_favorites` row each. They are the
//! user's own data, so the history switches, Clear History, and expiry never touch them. All calls
//! block.

use rusqlite::params;
use serde::Serialize;

use super::db::{Db, DocId};
use super::error::StorageError;
use super::open_history::SEARCHABLE;
use super::vector_store::folder_label;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct FavoriteDoc {
    #[cfg_attr(test, ts(type = "number"))]
    pub doc_id: i64,
    /// The document's first chunk, which opening it starts at.
    #[cfg_attr(test, ts(type = "number"))]
    pub chunk_id: i64,
    pub file_name: String,
    pub folder_label: String,
}

impl Db {
    /// Marks or unmarks `doc` at `now` (Unix seconds). Marking it again keeps the first time.
    /// False when `on` and there is no such document.
    pub fn set_favorite(&self, doc: DocId, on: bool, now: i64) -> Result<bool, StorageError> {
        self.write(|c| {
            if !on {
                c.execute("DELETE FROM doc_favorites WHERE doc_id = ?1", [doc.0])?;
                return Ok(true);
            }
            // Updating a row to itself counts it, so 0 means there is no such document.
            c.execute(
                "INSERT INTO doc_favorites(doc_id, added_at)
                 SELECT id, ?2 FROM documents WHERE id = ?1
                 ON CONFLICT(doc_id) DO UPDATE SET added_at = added_at",
                params![doc.0, now],
            )
            .map(|n| n > 0)
        })
    }

    /// The favorites that search can find, newest first. One whose file could not be read again
    /// keeps its chunks and stays listed.
    pub fn favorites(&self) -> Result<Vec<FavoriteDoc>, StorageError> {
        self.read(|c| {
            c.prepare_cached(&format!(
                "SELECT d.id, c.id, d.rel_path, f.label, f.path
                 FROM doc_favorites o {SEARCHABLE}
                 ORDER BY o.added_at DESC, d.id DESC"
            ))?
            .query_map([], |r| {
                let rel_path: String = r.get(2)?;
                let path: String = r.get(4)?;
                Ok(FavoriteDoc {
                    doc_id: r.get(0)?,
                    chunk_id: r.get(1)?,
                    file_name: rel_path.rsplit('/').next().unwrap_or_default().to_owned(),
                    folder_label: folder_label(r.get(3)?, &path),
                })
            })?
            .collect()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::db::tests::temp_db;
    use crate::storage::db::ChunkId;
    use crate::storage::documents::FailReason;
    use crate::storage::open_history::tests::{add, folder, DAY, NOW};

    fn names(db: &Db) -> Vec<String> {
        let docs = db.favorites().unwrap();
        docs.into_iter().map(|d| d.file_name).collect()
    }

    fn rows(db: &Db) -> i64 {
        db.read(|c| c.query_row("SELECT count(*) FROM doc_favorites", [], |r| r.get(0)))
            .unwrap()
    }

    #[test]
    fn favorites_are_listed_newest_first_and_marking_again_keeps_the_first_time() {
        let (_dir, db) = temp_db();
        let f = folder(&db);
        let (a, b) = (add(&db, f, "Sub/a.txt", 1), add(&db, f, "b.txt", 2));
        assert!(db.set_favorite(a, true, NOW).unwrap());
        assert!(db.set_favorite(b, true, NOW + 1).unwrap());
        assert!(db.set_favorite(a, true, NOW + 2).unwrap());
        let got = db.favorites().unwrap();
        assert_eq!(names(&db), ["b.txt", "a.txt"]);
        assert_eq!(got[1].doc_id, a.0);
        assert_eq!(got[1].folder_label, "Work");
        assert_eq!(db.chunk_ids(a).unwrap(), [ChunkId(got[1].chunk_id)]);
        assert!(db.set_favorite(b, false, NOW).unwrap());
        assert!(db.set_favorite(b, false, NOW).unwrap());
        assert_eq!(names(&db), ["a.txt"]);
    }

    #[test]
    fn an_unknown_document_is_not_added() {
        let (_dir, db) = temp_db();
        assert!(!db.set_favorite(DocId(9), true, NOW).unwrap());
        assert!(db.set_favorite(DocId(9), false, NOW).unwrap());
        assert_eq!(rows(&db), 0);
    }

    #[test]
    fn only_what_search_can_find_is_listed_and_a_deleted_document_takes_its_mark() {
        let (_dir, db) = temp_db();
        let f = folder(&db);
        let (a, b) = (add(&db, f, "a.txt", 1), add(&db, f, "b.txt", 2));
        let waiting = db.insert_pending_document(f, "c.txt", "txt").unwrap();
        for doc in [a, b, waiting] {
            assert!(db.set_favorite(doc, true, NOW).unwrap());
        }
        assert_eq!(names(&db), ["b.txt", "a.txt"]);
        db.mark_error(a, FailReason::ReadFailed).unwrap();
        assert_eq!(names(&db), ["b.txt", "a.txt"], "search still finds it");
        db.set_folder_enabled(f, false).unwrap();
        assert!(names(&db).is_empty());
        db.set_folder_enabled(f, true).unwrap();
        assert_eq!(names(&db), ["b.txt", "a.txt"]);
        db.delete_document(b).unwrap();
        assert_eq!((names(&db), rows(&db)), (vec!["a.txt".to_owned()], 2));
        db.delete_folder(f).unwrap();
        assert_eq!(rows(&db), 0);
    }

    #[test]
    fn a_moved_document_stays_a_favorite() {
        let (_dir, db) = temp_db();
        let f = folder(&db);
        let doc = add(&db, f, "a.txt", 1);
        db.set_favorite(doc, true, NOW).unwrap();
        let from = db.move_candidates(None, &[1; 32], "txt").unwrap().remove(0);
        assert!(db.relink_document(&from, f, "New/b.txt", None).unwrap());
        assert_eq!(names(&db), ["b.txt"]);
        assert_eq!(db.favorites().unwrap()[0].doc_id, doc.0);
    }

    #[test]
    fn history_switches_clear_and_expiry_leave_favorites() {
        let (_dir, db) = temp_db();
        let doc = add(&db, folder(&db), "a.txt", 1);
        let chunk = db.chunk_ids(doc).unwrap()[0];
        db.set_favorite(doc, true, NOW).unwrap();
        db.record_open(chunk, NOW).unwrap();
        // This open drops history rows past 90 days.
        db.record_open(chunk, NOW + 91 * DAY).unwrap();
        db.clear_history().unwrap();
        for on in [true, false] {
            db.set_open_history(on).unwrap();
            db.set_query_history(on).unwrap();
        }
        assert_eq!(names(&db), ["a.txt"]);
    }
}
