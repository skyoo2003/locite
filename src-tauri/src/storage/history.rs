// SPDX-License-Identifier: GPL-3.0-or-later
//! Change history: which documents are new, changed, renamed, or deleted since a moment, read
//! from `doc_versions` and `deleted_docs`, and named snapshots ("Mark this point"). No document
//! content is stored: a deleted document keeps a hash of its relative path and its last sha256.

use std::collections::HashMap;

use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::db::{Db, DocId};
use super::documents::now;
use super::error::StorageError;
use super::open_history::LAST_SHA;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    New,
    /// Its content differs from what it was at the start of the period.
    Changed,
    /// Moved or renamed in the period with its content unchanged: kept its document, or (when
    /// it was indexed again) a new path whose content equals a document deleted in the period.
    Renamed,
    Deleted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct DocChange {
    pub kind: ChangeKind,
    /// For a deleted document, the id it had; it may since belong to another document.
    #[cfg_attr(test, ts(type = "number"))]
    pub doc_id: i64,
    #[cfg_attr(test, ts(type = "number"))]
    pub folder_id: i64,
    /// `None` for a deleted document, whose path is not kept.
    pub rel_path: Option<String>,
    /// The document's first chunk, for `open_source`; `None` when it has none.
    #[cfg_attr(test, ts(type = "number | null"))]
    pub chunk_id: Option<i64>,
    /// Unix seconds.
    #[cfg_attr(test, ts(type = "number"))]
    pub at: i64,
}

/// A named point in time to list changes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    #[cfg_attr(test, ts(type = "number"))]
    pub id: i64,
    pub name: String,
    /// Unix seconds.
    #[cfg_attr(test, ts(type = "number"))]
    pub created_at: i64,
}

fn path_hash(rel_path: &str) -> Vec<u8> {
    Sha256::digest(rel_path.as_bytes()).to_vec()
}

/// Inside the caller's transaction, before the delete: records `doc` as deleted when it was
/// ever indexed. A document that never had a version never showed up as new either.
pub(crate) fn record_deletion(tx: &rusqlite::Transaction, doc: DocId) -> rusqlite::Result<()> {
    let row: Option<(i64, String)> = tx
        .query_row(
            "SELECT folder_id, rel_path FROM documents d
             WHERE id = ?1 AND EXISTS (SELECT 1 FROM doc_versions v WHERE v.doc_id = d.id)",
            [doc.0],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((folder_id, rel_path)) = row else {
        return Ok(());
    };
    tx.execute(
        "INSERT INTO deleted_docs(doc_id, folder_id, rel_path_hash, sha256, deleted_at)
         VALUES (?1, ?2, ?3,
                 (SELECT sha256 FROM doc_versions WHERE doc_id = ?1 ORDER BY seen_at DESC, id DESC LIMIT 1),
                 ?4)",
        params![doc.0, folder_id, path_hash(&rel_path), now()],
    )?;
    Ok(())
}

/// A document with a version seen in the period.
#[derive(Debug, Clone)]
struct Live {
    doc_id: i64,
    folder_id: i64,
    rel_path: String,
    chunk_id: Option<i64>,
    last_seen: i64,
    sha: Vec<u8>,
    /// Its content at the start of the period; `None` when it did not exist then.
    before: Option<Vec<u8>>,
    /// It took over a new path in the period (`Db::relink_document`).
    moved: bool,
}

#[derive(Debug, Clone)]
struct Gone {
    doc_id: i64,
    folder_id: i64,
    path_hash: Vec<u8>,
    sha: Option<Vec<u8>>,
    deleted_at: i64,
}

/// Pairs a new document with a deletion in the period: the same path re-created is a change (or
/// nothing, when its content is the same), and the same content at a new path is a rename.
fn changes(live: Vec<Live>, gone: Vec<Gone>) -> Vec<DocChange> {
    let mut gone: Vec<Option<Gone>> = gone.into_iter().map(Some).collect();
    let mut take = |pred: &dyn Fn(&Gone) -> bool| {
        gone.iter_mut()
            .find(|g| g.as_ref().is_some_and(pred))
            .and_then(Option::take)
    };
    let mut out = Vec::new();
    for l in live {
        let kind = match &l.before {
            Some(before) if *before == l.sha && l.moved => ChangeKind::Renamed,
            Some(before) if *before == l.sha => continue,
            Some(_) => ChangeKind::Changed,
            None => {
                let hash = path_hash(&l.rel_path);
                if let Some(g) = take(&|g| g.folder_id == l.folder_id && g.path_hash == hash) {
                    if g.sha.as_ref() == Some(&l.sha) {
                        continue;
                    }
                    ChangeKind::Changed
                } else if take(&|g| g.sha.as_ref() == Some(&l.sha)).is_some() {
                    ChangeKind::Renamed
                } else {
                    ChangeKind::New
                }
            }
        };
        out.push(DocChange {
            kind,
            doc_id: l.doc_id,
            folder_id: l.folder_id,
            rel_path: Some(l.rel_path),
            chunk_id: l.chunk_id,
            at: l.last_seen,
        });
    }
    out.extend(gone.into_iter().flatten().map(|g| DocChange {
        kind: ChangeKind::Deleted,
        doc_id: g.doc_id,
        folder_id: g.folder_id,
        rel_path: None,
        chunk_id: None,
        at: g.deleted_at,
    }));
    out.sort_by(|a, b| b.at.cmp(&a.at).then(a.doc_id.cmp(&b.doc_id)));
    out
}

const LIVE_SQL: &str = "
    SELECT d.id, d.folder_id, d.rel_path,
           (SELECT min(c.id) FROM chunks c WHERE c.doc_id = d.id),
           (SELECT max(seen_at) FROM doc_versions v WHERE v.doc_id = d.id),
           (SELECT sha256 FROM doc_versions v WHERE v.doc_id = d.id
            ORDER BY seen_at DESC, id DESC LIMIT 1),
           (SELECT sha256 FROM doc_versions v WHERE v.doc_id = d.id AND seen_at < :since
            ORDER BY seen_at DESC, id DESC LIMIT 1),
           EXISTS (SELECT 1 FROM doc_versions v WHERE v.doc_id = d.id AND v.moved = 1
                   AND seen_at >= :since)
    FROM documents d JOIN folders f ON f.id = d.folder_id
    WHERE f.enabled = 1 AND (:folder IS NULL OR d.folder_id = :folder)
      AND d.id IN (SELECT doc_id FROM doc_versions WHERE seen_at >= :since)";

const GONE_SQL: &str = "
    SELECT g.doc_id, g.folder_id, g.rel_path_hash, g.sha256, g.deleted_at
    FROM deleted_docs g JOIN folders f ON f.id = g.folder_id
    WHERE f.enabled = 1 AND (:folder IS NULL OR g.folder_id = :folder) AND g.deleted_at >= :since";

impl Db {
    /// The hash of `doc`'s content when it was last indexed.
    pub fn content_hash(&self, doc: DocId) -> Result<Option<Vec<u8>>, StorageError> {
        self.read(|c| {
            c.prepare_cached(&format!(
                "SELECT {LAST_SHA} FROM documents d WHERE d.id = ?1"
            ))?
            .query_row([doc.0], |r| r.get(0))
            .optional()
            .map(Option::flatten)
        })
    }

    /// Documents of enabled folders (or only `folder`) that are new, changed, renamed, or
    /// deleted since `since` (Unix seconds), newest first. A document edited and then put back
    /// as it was is not listed.
    pub fn changes_since(
        &self,
        since: i64,
        folder: Option<i64>,
    ) -> Result<Vec<DocChange>, StorageError> {
        let (live, gone) = self.read(|c| {
            let p = rusqlite::named_params! { ":since": since, ":folder": folder };
            let live = c
                .prepare_cached(LIVE_SQL)?
                .query_map(p, |r| {
                    Ok(Live {
                        doc_id: r.get(0)?,
                        folder_id: r.get(1)?,
                        rel_path: r.get(2)?,
                        chunk_id: r.get(3)?,
                        last_seen: r.get(4)?,
                        sha: r.get(5)?,
                        before: r.get(6)?,
                        moved: r.get(7)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let gone = c
                .prepare_cached(GONE_SQL)?
                .query_map(p, |r| {
                    Ok(Gone {
                        doc_id: r.get(0)?,
                        folder_id: r.get(1)?,
                        path_hash: r.get(2)?,
                        sha: r.get(3)?,
                        deleted_at: r.get(4)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok((live, gone))
        })?;
        Ok(changes(live, gone))
    }

    /// Saves `name` at the current time; an existing snapshot of that name (any case) moves to now.
    pub fn mark_snapshot(&self, name: &str) -> Result<Snapshot, StorageError> {
        self.write(|c| {
            c.query_row(
                "INSERT INTO snapshots(name, created_at) VALUES (?1, ?2)
                 ON CONFLICT(name) DO UPDATE SET name = excluded.name, created_at = excluded.created_at
                 RETURNING id, name, created_at",
                params![name, now()],
                snapshot_row,
            )
        })
    }

    /// Newest first.
    pub fn snapshots(&self) -> Result<Vec<Snapshot>, StorageError> {
        self.read(|c| {
            c.prepare_cached(
                "SELECT id, name, created_at FROM snapshots ORDER BY created_at DESC, id DESC",
            )?
            .query_map([], snapshot_row)?
            .collect()
        })
    }
}

fn snapshot_row(r: &rusqlite::Row) -> rusqlite::Result<Snapshot> {
    Ok(Snapshot {
        id: r.get(0)?,
        name: r.get(1)?,
        created_at: r.get(2)?,
    })
}

/// Snapshot names by lowercase, for resolving `changed:<name>`.
pub fn snapshot_times(snapshots: &[Snapshot]) -> HashMap<String, i64> {
    snapshots
        .iter()
        .map(|s| (s.name.to_lowercase(), s.created_at))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ingest::chunker::{CharApprox, ChunkerConfig};
    use crate::ingest::parser::ParserRegistry;
    use crate::ingest::pipeline::index_folder_once;
    use crate::rag::embedder::FakeEmbedder;
    use crate::storage::db::tests::temp_db;
    use std::time::{Duration, SystemTime};

    struct Fixture {
        _db_dir: tempfile::TempDir,
        dir: tempfile::TempDir,
        db: Db,
    }

    impl Fixture {
        fn new(files: &[(&str, &str)]) -> Self {
            let (_db_dir, db) = temp_db();
            let f = Self {
                _db_dir,
                dir: tempfile::tempdir().unwrap(),
                db,
            };
            for (name, body) in files {
                f.write(name, body, 1_000);
            }
            f.index();
            f
        }

        fn write(&self, name: &str, body: &str, mtime: u64) {
            let path = self.dir.path().join(name);
            std::fs::write(&path, body).unwrap();
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(mtime))
                .unwrap();
        }

        fn index(&self) {
            index_folder_once(
                &self.db,
                &ParserRegistry::new(),
                self.dir.path(),
                &ChunkerConfig::default(),
                &CharApprox,
                &FakeEmbedder,
            )
            .unwrap();
        }

        /// Moves every recorded time an hour back and returns a moment between then and now,
        /// so what happens next falls after it.
        fn mark(&self) -> i64 {
            self.db
                .write(|c| {
                    c.execute_batch(
                        "UPDATE doc_versions SET seen_at = seen_at - 3600;
                         UPDATE deleted_docs SET deleted_at = deleted_at - 3600;",
                    )
                })
                .unwrap();
            now() - 1800
        }

        fn changes(&self, since: i64) -> Vec<(ChangeKind, Option<String>)> {
            let mut v: Vec<_> = self
                .db
                .changes_since(since, None)
                .unwrap()
                .into_iter()
                .map(|c| (c.kind, c.rel_path))
                .collect();
            v.sort_by(|a, b| a.1.cmp(&b.1));
            v
        }
    }

    fn some(s: &str) -> Option<String> {
        Some(s.to_string())
    }

    #[test]
    fn first_index_lists_every_document_as_new() {
        let f = Fixture::new(&[("a.txt", "alpha"), ("b.txt", "bravo")]);
        assert_eq!(
            f.changes(0),
            [
                (ChangeKind::New, some("a.txt")),
                (ChangeKind::New, some("b.txt"))
            ]
        );
        assert!(f.changes(now() + 1).is_empty());
    }

    #[test]
    fn an_edit_is_a_change_and_an_edit_put_back_is_not() {
        let f = Fixture::new(&[("a.txt", "alpha"), ("b.txt", "bravo")]);
        let since = f.mark();
        f.write("a.txt", "alpha edited", 2_000);
        f.write("b.txt", "bravo edited", 2_000);
        f.index();
        f.write("b.txt", "bravo", 3_000);
        f.index();
        assert_eq!(f.changes(since), [(ChangeKind::Changed, some("a.txt"))]);
    }

    #[test]
    fn the_same_content_indexed_again_is_no_change() {
        let f = Fixture::new(&[("a.txt", "alpha")]);
        let since = f.mark();
        // An embedding model switch clears every hash, so the next scan writes a version with
        // the same content.
        f.db.sync_embedding_model("other-model", 384).unwrap();
        f.index();
        let versions: i64 =
            f.db.read(|c| c.query_row("SELECT count(*) FROM doc_versions", [], |r| r.get(0)))
                .unwrap();
        assert_eq!(versions, 2);
        assert!(f.changes(since).is_empty());
    }

    #[test]
    fn a_delete_keeps_no_path_and_is_listed_once() {
        let f = Fixture::new(&[("secret-name.txt", "alpha"), ("b.txt", "bravo")]);
        let since = f.mark();
        std::fs::remove_file(f.dir.path().join("secret-name.txt")).unwrap();
        f.index();
        assert_eq!(f.changes(since), [(ChangeKind::Deleted, None)]);
        let stored: i64 =
            f.db.read(|c| {
                c.query_row(
                    "SELECT count(*) FROM deleted_docs WHERE length(rel_path_hash) = 32
                     AND instr(rel_path_hash, CAST('secret' AS BLOB)) = 0",
                    [],
                    |r| r.get(0),
                )
            })
            .unwrap();
        assert_eq!(stored, 1);
        // A delete before the period is not listed.
        let later = f.mark();
        assert!(f.changes(later).is_empty());
    }

    #[test]
    fn a_rename_is_one_renamed_entry_on_the_same_document() {
        let f = Fixture::new(&[("draft.txt", "alpha body"), ("b.txt", "bravo")]);
        let since = f.mark();
        let id = |c: &DocChange| c.doc_id;
        let before: Vec<i64> =
            f.db.changes_since(0, None)
                .unwrap()
                .iter()
                .map(id)
                .collect();
        std::fs::rename(
            f.dir.path().join("draft.txt"),
            f.dir.path().join("plan.txt"),
        )
        .unwrap();
        f.index();
        assert_eq!(f.changes(since), [(ChangeKind::Renamed, some("plan.txt"))]);
        let moved = f.db.changes_since(since, None).unwrap()[0].doc_id;
        assert!(
            before.contains(&moved),
            "a new document replaced the moved one"
        );
    }

    #[test]
    fn a_path_deleted_and_created_again_is_a_change_or_nothing() {
        let f = Fixture::new(&[("a.txt", "alpha"), ("b.txt", "bravo")]);
        let since = f.mark();
        for (name, body) in [("a.txt", "alpha"), ("b.txt", "bravo two")] {
            std::fs::remove_file(f.dir.path().join(name)).unwrap();
            f.index();
            f.write(name, body, 5_000);
        }
        f.index();
        assert_eq!(f.changes(since), [(ChangeKind::Changed, some("b.txt"))]);
    }

    #[test]
    fn folder_filter_and_disabled_folders() {
        let f = Fixture::new(&[("a.txt", "alpha")]);
        let folder = f.db.folders().unwrap()[0].id;
        assert_eq!(f.db.changes_since(0, Some(folder)).unwrap().len(), 1);
        assert!(f.db.changes_since(0, Some(folder + 1)).unwrap().is_empty());
        f.db.set_folder_enabled(folder, false).unwrap();
        assert!(f.db.changes_since(0, None).unwrap().is_empty());
    }

    #[test]
    fn removing_a_folder_records_no_deletes_and_clears_its_history() {
        let f = Fixture::new(&[("a.txt", "alpha"), ("b.txt", "bravo")]);
        std::fs::remove_file(f.dir.path().join("a.txt")).unwrap();
        f.index();
        f.db.delete_folder(f.db.folders().unwrap()[0].id).unwrap();
        let rows: i64 =
            f.db.read(|c| c.query_row("SELECT count(*) FROM deleted_docs", [], |r| r.get(0)))
                .unwrap();
        assert_eq!(rows, 0);
    }

    #[test]
    fn a_snapshot_name_marks_again_in_any_case() {
        let (_dir, db) = temp_db();
        let first = db.mark_snapshot("Before trip").unwrap();
        db.mark_snapshot("Q4").unwrap();
        let again = db.mark_snapshot("before TRIP").unwrap();
        assert_eq!(again.id, first.id);
        let names: Vec<String> = db
            .snapshots()
            .unwrap()
            .into_iter()
            .map(|s| s.name)
            .collect();
        assert_eq!(names.len(), 2);
        assert!(names.contains(&"before TRIP".to_string()));
    }
}
