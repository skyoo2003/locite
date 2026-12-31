// SPDX-License-Identifier: GPL-3.0-or-later
//! The single SQLCipher DB: one writer connection plus a small reader pool, WAL mode.
//! All calls block; async callers run them in `spawn_blocking`.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, Once, TryLockError};

use rusqlite::{ffi, Connection};

use super::error::StorageError;
use super::keychain::{DbKey, KeyProvider};

/// Index `i` upgrades the schema from `user_version` i to i + 1.
const MIGRATIONS: &[&str] = &[
    include_str!("migrations/0001_init.sql"),
    include_str!("migrations/0002_chunk_sha256.sql"),
    include_str!("migrations/0003_folder_skipped.sql"),
    include_str!("migrations/0004_chunks_terms.sql"),
    include_str!("migrations/0005_embed_titles.sql"),
    include_str!("migrations/0006_stem_latin.sql"),
    include_str!("migrations/0007_cjk_terms.sql"),
    include_str!("migrations/0008_change_history.sql"),
    include_str!("migrations/0009_ocr_pages.sql"),
    include_str!("migrations/0010_doc_terms.sql"),
    include_str!("migrations/0011_skipped_files.sql"),
    include_str!("migrations/0012_file_identity.sql"),
    include_str!("migrations/0013_stale_vectors.sql"),
    include_str!("migrations/0014_references.sql"),
    include_str!("migrations/0015_embedding_dim.sql"),
    include_str!("migrations/0016_chunk_ids.sql"),
    include_str!("migrations/0017_nfc_text.sql"),
    include_str!("migrations/0018_chunks_grams.sql"),
    include_str!("migrations/0019_broken_pdf_text.sql"),
    include_str!("migrations/0020_lost_ocr_pages.sql"),
    include_str!("migrations/0021_text_extraction.sql"),
    include_str!("migrations/0022_open_history.sql"),
    include_str!("migrations/0023_query_opens.sql"),
    include_str!("migrations/0024_doc_favorites.sql"),
    include_str!("migrations/0025_docx_tables.sql"),
    include_str!("migrations/0026_docx_numbers.sql"),
    include_str!("migrations/0027_legacy_encodings.sql"),
];
const READERS: usize = 4;
/// Page cache budget, in KiB. Per ADR-001, KNN is about 10x faster once the vector table fits in the cache.
/// Each reader may grow to this size, and `soft_heap_limit` holds all connections together near it.
// shortcut: fixed 1 GiB (~600k vectors, ADR-001 estimate); derive from physical RAM if 8 GB Macs swap.
const CACHE_BUDGET_KIB: i64 = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DocId(pub i64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChunkId(pub i64);

pub struct Db {
    writer: Mutex<Connection>,
    readers: Vec<Mutex<Connection>>,
    next_reader: AtomicUsize,
}

/// Opens the DB with the stored key, creating both on first run.
/// A stored key that does not open the DB is an error, never a reason to make a new key.
pub fn open_or_create(path: &Path, keys: &dyn KeyProvider) -> Result<Db, StorageError> {
    match keys.load()? {
        Some(key) => Db::open(path, &key),
        None if path.try_exists()? => Err(StorageError::KeyMissing),
        None => {
            let key = DbKey::generate()?;
            // Key first. A key without a DB is harmless, but a DB without its key is unrecoverable.
            keys.store(&key)?;
            Db::open(path, &key)
        }
    }
}

/// The index DB file inside the app data folder.
pub fn db_path(data_dir: &Path) -> std::path::PathBuf {
    data_dir.join(format!("{}.db", crate::brand::APP_SLUG))
}

/// Deletes the DB with its WAL and shared-memory files, then its key.
/// Files first. A leftover key only makes the next DB reuse it, while a DB without its key
/// would stop the app from starting. Missing files and a missing key are not errors.
pub fn destroy(path: &Path, keys: &dyn KeyProvider) -> Result<(), StorageError> {
    let mut wal = path.as_os_str().to_owned();
    wal.push("-wal");
    let mut shm = path.as_os_str().to_owned();
    shm.push("-shm");
    for f in [path.as_os_str().to_owned(), wal, shm] {
        match std::fs::remove_file(&f) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
    }
    keys.delete()
}

pub(super) fn upsert_setting(c: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    c.execute(
        "INSERT INTO settings(key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [key, value],
    )?;
    Ok(())
}

impl Db {
    pub fn open(path: &Path, key: &DbKey) -> Result<Self, StorageError> {
        register_sqlite_vec();
        let mut writer = connect(path, key)?;
        writer.pragma_update(None, "journal_mode", "WAL")?;
        // A checkpoint moves committed rows from the WAL into the DB file, then lets the WAL be
        // reused, so it must reach the drive too, or `set_setting_durable` would not hold. One
        // flush per checkpoint, which runs about every 1,000 pages.
        writer.pragma_update(None, "checkpoint_fullfsync", true)?;
        migrate(&mut writer)?;
        let readers = (0..READERS)
            .map(|_| {
                let c = connect(path, key)?;
                c.pragma_update(None, "query_only", true)?;
                c.pragma_update(None, "cache_size", -CACHE_BUDGET_KIB)?;
                c.pragma_update(None, "soft_heap_limit", CACHE_BUDGET_KIB * 1024)?;
                Ok(Mutex::new(c))
            })
            .collect::<Result<_, StorageError>>()?;
        Ok(Self {
            writer: Mutex::new(writer),
            readers,
            next_reader: AtomicUsize::new(0),
        })
    }

    pub fn read<T>(
        &self,
        f: impl FnOnce(&Connection) -> rusqlite::Result<T>,
    ) -> Result<T, StorageError> {
        // Lowest free reader first, so a lone caller keeps hitting reader 0 and its warm page cache.
        let free = self.readers.iter().find_map(|m| match m.try_lock() {
            Ok(g) => Some(g),
            Err(TryLockError::Poisoned(e)) => Some(e.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        });
        let conn = free.unwrap_or_else(|| {
            let i = self.next_reader.fetch_add(1, Ordering::Relaxed) % self.readers.len();
            lock(&self.readers[i])
        });
        Ok(f(&conn)?)
    }

    pub fn write<T>(
        &self,
        f: impl FnOnce(&mut Connection) -> rusqlite::Result<T>,
    ) -> Result<T, StorageError> {
        Ok(f(&mut lock(&self.writer))?)
    }

    /// One transaction: a `deleted_docs` row for the change history, then the document. The
    /// chunks and doc_versions rows cascade, and the `chunks_ad` trigger removes the matching
    /// chunks_fts and vec_chunks rows.
    pub fn delete_document(&self, id: DocId) -> Result<(), StorageError> {
        self.write(|c| {
            let tx = c.transaction()?;
            super::history::record_deletion(&tx, id)?;
            tx.execute("DELETE FROM documents WHERE id = ?1", [id.0])?;
            tx.commit()
        })
    }

    pub fn setting(&self, key: &str) -> Result<Option<String>, StorageError> {
        self.read(|c| {
            match c.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
                r.get(0)
            }) {
                Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
                v => v.map(Some),
            }
        })
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), StorageError> {
        self.write(|c| upsert_setting(c, key, value))?;
        Ok(())
    }

    /// Like [`Db::set_setting`], but the commit reaches the drive itself (`F_FULLFSYNC` on
    /// macOS, where a plain fsync can leave it in the drive's cache), so it survives a power
    /// loss. That flush takes about 4 ms, so only this commit pays it, not indexing.
    pub fn set_setting_durable(&self, key: &str, value: &str) -> Result<(), StorageError> {
        self.write(|c| {
            c.pragma_update(None, "fullfsync", true)?;
            let saved = upsert_setting(c, key, value);
            // Only speed depends on this; the row is already committed, so a failure is not an error.
            let _ = c.pragma_update(None, "fullfsync", false);
            saved
        })?;
        Ok(())
    }

    /// Adds one to `counters.search_count`, the only counter kept (it drives the sponsor
    /// milestone). It takes no query; `open_history` is the one place that may keep one.
    pub fn increment_search_count(&self) -> Result<(), StorageError> {
        self.write(|c| {
            c.execute(
                "INSERT INTO counters(key, value) VALUES ('search_count', 1)
                 ON CONFLICT(key) DO UPDATE SET value = value + 1",
                [],
            )
        })?;
        Ok(())
    }

    /// `(counters.search_count, indexed documents)`, the two sponsor milestone numbers.
    pub fn milestone_counts(&self) -> Result<(i64, i64), StorageError> {
        self.read(|c| {
            c.query_row(
                "SELECT coalesce((SELECT value FROM counters WHERE key = 'search_count'), 0),
                        (SELECT count(*) FROM documents WHERE status = 'indexed')",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
        })
    }
}

fn lock(m: &Mutex<Connection>) -> MutexGuard<'_, Connection> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn connect(path: &Path, key: &DbKey) -> Result<Connection, StorageError> {
    let c = Connection::open(path)?;
    c.execute_batch(&key.pragma())?;
    c.execute_batch("PRAGMA cipher_memory_security = ON;")?;
    // The first read decrypts page 1, so a wrong key fails here and not later.
    c.query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(()))
        .map_err(|e| match e.sqlite_error_code() {
            Some(rusqlite::ErrorCode::NotADatabase) => StorageError::WrongKey,
            _ => e.into(),
        })?;
    // temp_store, for rule 4 (no plaintext temp files).
    c.execute_batch("PRAGMA foreign_keys = ON; PRAGMA temp_store = MEMORY;")?;
    Ok(c)
}

fn migrate(c: &mut Connection) -> Result<(), StorageError> {
    let current: i64 = c.pragma_query_value(None, "user_version", |r| r.get(0))?;
    let latest = MIGRATIONS.len() as i64;
    if current > latest {
        return Err(StorageError::SchemaTooNew(current));
    }
    for (version, sql) in (current..).zip(&MIGRATIONS[current as usize..]) {
        let tx = c.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", version + 1)?;
        tx.commit()?;
    }
    Ok(())
}

fn register_sqlite_vec() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: the sqlite-vec crate declares sqlite3_vec_init as `fn()`, but the C symbol has the
        // extension entry-point ABI that sqlite3_auto_extension expects. Registered once, before any open.
        unsafe {
            ffi::sqlite3_auto_extension(Some(std::mem::transmute::<
                *const (),
                unsafe extern "C" fn(
                    *mut ffi::sqlite3,
                    *mut *mut std::os::raw::c_char,
                    *const ffi::sqlite3_api_routines,
                ) -> i32,
            >(
                sqlite_vec::sqlite3_vec_init as *const ()
            )));
        }
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::storage::keychain::InMemoryKeyProvider;
    use rusqlite::params;
    use std::path::PathBuf;
    use tempfile::TempDir;

    const MARKER: &str = "Confidential-Marker";

    fn key(b: u8) -> DbKey {
        DbKey::from_slice(&[b; 32]).unwrap()
    }

    fn db_path() -> (TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.db");
        (dir, path)
    }

    pub(crate) fn temp_db() -> (TempDir, Db) {
        let (dir, path) = db_path();
        let db = Db::open(&path, &key(1)).unwrap();
        (dir, db)
    }

    /// Inserts a document with one chunk (with vector) and one version row. Returns the doc id.
    fn insert_doc(db: &Db, rel_path: &str, text: &str) -> DocId {
        db.write(|c| {
            c.execute(
                "INSERT OR IGNORE INTO folders(path, added_at, status) VALUES ('/f', 0, 'active')",
                [],
            )?;
            c.execute(
                "INSERT INTO documents(folder_id, rel_path, ext, status)
                 SELECT id, ?1, 'txt', 'indexed' FROM folders WHERE path = '/f'",
                [rel_path],
            )?;
            let doc = c.last_insert_rowid();
            c.execute(
                "INSERT INTO doc_versions(doc_id, sha256, size, mtime, seen_at) VALUES (?1, x'00', 1, 1, 1)",
                [doc],
            )?;
            c.execute(
                "INSERT INTO chunks(doc_id, chunk_index, start_offset, end_offset, text)
                 VALUES (?1, 0, 0, ?2, ?3)",
                params![doc, text.len() as i64, text],
            )?;
            let chunk = c.last_insert_rowid();
            let embedding: Vec<u8> = (0..384).flat_map(|i| (i as f32).to_le_bytes()).collect();
            c.execute(
                "INSERT INTO vec_chunks(chunk_id, embedding) VALUES (?1, ?2)",
                params![chunk, embedding],
            )?;
            Ok(DocId(doc))
        })
        .unwrap()
    }

    fn count(db: &Db, sql: &str) -> i64 {
        db.read(|c| c.query_row(sql, [], |r| r.get(0))).unwrap()
    }

    #[test]
    fn same_key_reopens_other_key_fails() {
        let (_dir, path) = db_path();
        insert_doc(&Db::open(&path, &key(1)).unwrap(), "a.txt", MARKER);

        let db = Db::open(&path, &key(1)).unwrap();
        let text: String = db
            .read(|c| c.query_row("SELECT text FROM chunks", [], |r| r.get(0)))
            .unwrap();
        assert_eq!(text, MARKER);
        drop(db);

        assert!(matches!(
            Db::open(&path, &key(2)),
            Err(StorageError::WrongKey)
        ));
    }

    #[test]
    fn no_plaintext_in_db_wal_or_shm() {
        let (_dir, path) = db_path();
        let db = Db::open(&path, &key(1)).unwrap();
        insert_doc(&db, "a.txt", &format!("{MARKER} secret body"));
        let needles = [
            "confidential-marker",
            "confidential",
            "secret body",
            "sqlite format 3",
        ];
        let scan = || {
            for suffix in ["", "-wal", "-shm"] {
                let Ok(bytes) = std::fs::read(format!("{}{suffix}", path.display())) else {
                    continue;
                };
                let lower = bytes.to_ascii_lowercase();
                for n in needles {
                    assert!(
                        !lower.windows(n.len()).any(|w| w == n.as_bytes()),
                        "{n:?} found in db{suffix}"
                    );
                }
            }
        };
        // The WAL is not checkpointed yet, so the chunk lives only in -wal here.
        assert!(
            std::fs::metadata(format!("{}-wal", path.display()))
                .unwrap()
                .len()
                > 0
        );
        scan();
        drop(db);
        scan();
    }

    #[test]
    fn a_durable_setting_is_saved_and_later_commits_skip_the_drive_flush() {
        let (_dir, path) = db_path();
        let db = Db::open(&path, &key(1)).unwrap();
        let w = |db: &Db, sql: &str| -> i64 {
            db.write(|c| c.query_row(sql, [], |r| r.get(0))).unwrap()
        };
        db.set_setting_durable("airgap_enabled", "1").unwrap();
        assert_eq!(
            w(&db, "PRAGMA fullfsync"),
            0,
            "indexing commits must not pay the flush"
        );
        assert_eq!(w(&db, "PRAGMA checkpoint_fullfsync"), 1);
        db.set_setting_durable("airgap_enabled", "0").unwrap();
        drop(db);
        let db = Db::open(&path, &key(1)).unwrap();
        assert_eq!(db.setting("airgap_enabled").unwrap().as_deref(), Some("0"));
    }

    #[test]
    fn connection_pragmas() {
        let (_dir, db) = temp_db();
        let w = |sql: &str| -> i64 { db.write(|c| c.query_row(sql, [], |r| r.get(0))).unwrap() };
        assert_eq!(w("PRAGMA foreign_keys"), 1);
        assert_eq!(w("PRAGMA temp_store"), 2);
        // SQLITE_TEMP_STORE=0 at compile time would force temp files whatever the pragma says.
        let opts: Vec<String> = db
            .read(|c| {
                c.prepare("PRAGMA compile_options")?
                    .query_map([], |r| r.get(0))?
                    .collect()
            })
            .unwrap();
        assert!(!opts.iter().any(|o| o == "TEMP_STORE=0"), "{opts:?}");
        assert_eq!(count(&db, "PRAGMA cache_size"), -CACHE_BUDGET_KIB);
        assert_eq!(
            count(&db, "PRAGMA soft_heap_limit"),
            CACHE_BUDGET_KIB * 1024
        );
        let mem: String = db
            .write(|c| c.query_row("PRAGMA cipher_memory_security", [], |r| r.get(0)))
            .unwrap();
        assert_eq!(mem, "1");
        let mode: String = db
            .read(|c| c.query_row("PRAGMA journal_mode", [], |r| r.get(0)))
            .unwrap();
        assert_eq!(mode, "wal");
        assert_eq!(count(&db, "PRAGMA foreign_keys"), 1);
        assert!(db.read(|c| c.execute("DELETE FROM settings", [])).is_err());
    }

    fn reader_id(db: &Db) -> usize {
        db.read(|c| Ok(std::ptr::from_ref(c) as usize)).unwrap()
    }

    #[test]
    fn sequential_reads_reuse_one_reader() {
        let (_dir, db) = temp_db();
        let first = reader_id(&db);
        for _ in 0..READERS * 2 {
            assert_eq!(reader_id(&db), first);
        }
    }

    #[test]
    fn busy_reader_does_not_block_others() {
        use std::sync::mpsc::channel;
        use std::time::Duration;
        let (_dir, db) = temp_db();
        let db = &db;
        let (release, held) = channel::<()>();
        let (entered, wait_entered) = channel();
        let (done, wait_done) = channel();
        std::thread::scope(|s| {
            s.spawn(move || {
                db.read(|_| {
                    entered.send(()).unwrap();
                    held.recv().unwrap();
                    Ok(())
                })
                .unwrap()
            });
            wait_entered.recv().unwrap();
            s.spawn(move || {
                // Round-robin would land on the held reader within READERS calls and wait.
                for _ in 0..READERS * 2 {
                    reader_id(db);
                }
                done.send(()).unwrap();
            });
            let r = wait_done.recv_timeout(Duration::from_secs(5));
            release.send(()).unwrap();
            assert!(r.is_ok(), "reads waited on the busy reader");
        });
    }

    #[test]
    fn migrations_run_once_and_newer_schema_is_rejected() {
        let (_dir, path) = db_path();
        let db = Db::open(&path, &key(1)).unwrap();
        assert_eq!(count(&db, "PRAGMA user_version"), MIGRATIONS.len() as i64);
        drop(db);
        let db = Db::open(&path, &key(1)).unwrap();
        db.write(|c| c.pragma_update(None, "user_version", 99))
            .unwrap();
        drop(db);
        assert!(matches!(
            Db::open(&path, &key(1)),
            Err(StorageError::SchemaTooNew(99))
        ));
    }

    #[test]
    fn v11_moves_folder_skip_counts_to_skipped_files() {
        register_sqlite_vec();
        let mut c = Connection::open_in_memory().unwrap();
        c.execute_batch("PRAGMA foreign_keys = ON").unwrap();
        for sql in &MIGRATIONS[..10] {
            c.execute_batch(sql).unwrap();
        }
        c.pragma_update(None, "user_version", 10).unwrap();
        c.execute(
            "INSERT INTO folders(path, label, added_at, status, skipped) VALUES ('/r', 'r', 0, 'active', 4)",
            [],
        )
        .unwrap();

        migrate(&mut c).unwrap();
        let v: i64 = c
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(v, MIGRATIONS.len() as i64);
        let (datasets, rows): (bool, i64) = c
            .query_row(
                "SELECT index_datasets, (SELECT count(*) FROM skipped_files) FROM folders",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        // The old bare count is dropped; the next scan writes the rows behind it.
        assert_eq!((datasets, rows), (false, 0));
        assert!(c.prepare("SELECT skipped FROM folders").is_err());
        c.execute(
            "INSERT INTO skipped_files VALUES (1, 'a.bin', 'unsupported')",
            [],
        )
        .unwrap();
        c.execute("DELETE FROM folders", []).unwrap();
        let left: i64 = c
            .query_row("SELECT count(*) FROM skipped_files", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0, "rows cascade with their folder");
    }

    #[test]
    fn v19_reads_again_only_pdfs_with_unreadable_characters() {
        register_sqlite_vec();
        let mut c = Connection::open_in_memory().unwrap();
        for sql in &MIGRATIONS[..18] {
            c.execute_batch(sql).unwrap();
        }
        c.pragma_update(None, "user_version", 18).unwrap();
        c.execute_batch(
            "INSERT INTO folders(path, label, added_at, status) VALUES ('/r', 'r', 0, 'active')",
        )
        .unwrap();
        for (name, ext, text) in [
            ("nul.pdf", "pdf", "ab\0cd"),
            ("control.pdf", "pdf", "ab\u{1f}cd"),
            ("c1.pdf", "pdf", "ab\u{90}cd"),
            ("replaced.pdf", "pdf", "ab\u{fffd}cd"),
            (
                "fine.pdf",
                "pdf",
                "a hy\u{2}\nphen,\ta tab, 한글 [x] \u{85} \u{f02b}",
            ),
            ("other.txt", "txt", "ab\u{1f}cd"),
        ] {
            c.execute(
                "INSERT INTO documents(folder_id, rel_path, ext, sha256, status) VALUES (1, ?1, ?2, x'00', 'indexed')",
                [name, ext],
            )
            .unwrap();
            c.execute(
                "INSERT INTO chunks(doc_id, chunk_index, start_offset, end_offset, text) VALUES (last_insert_rowid(), 0, 0, 1, ?1)",
                [text],
            )
            .unwrap();
        }
        migrate(&mut c).unwrap();
        let again: Vec<String> = c
            .prepare("SELECT rel_path FROM documents WHERE sha256 IS NULL ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(again, ["nul.pdf", "control.pdf", "c1.pdf", "replaced.pdf"]);
    }

    #[test]
    fn v20_reads_again_pdfs_and_images_with_a_page_neither_stored_nor_queued() {
        register_sqlite_vec();
        let mut c = Connection::open_in_memory().unwrap();
        for sql in &MIGRATIONS[..19] {
            c.execute_batch(sql).unwrap();
        }
        c.pragma_update(None, "user_version", 19).unwrap();
        c.execute_batch(
            "INSERT INTO folders(path, label, added_at, status) VALUES ('/r', 'r', 0, 'active')",
        )
        .unwrap();
        // (name, ext, page_count, pages of the stored chunks, queued pages)
        type Row = (
            &'static str,
            &'static str,
            i64,
            &'static [Option<i64>],
            &'static [i64],
        );
        let rows: &[Row] = &[
            ("whole.pdf", "pdf", 2, &[Some(1), Some(1), Some(2)], &[]),
            ("lost.pdf", "pdf", 3, &[Some(1), Some(1), Some(1)], &[]),
            ("waiting.pdf", "pdf", 3, &[Some(1), Some(2)], &[2, 3]),
            ("lost-and-waiting.pdf", "pdf", 3, &[Some(1)], &[2]),
            ("read.png", "png", 1, &[None], &[]),
            ("lost.jpg", "jpg", 1, &[], &[]),
            ("waiting.jpeg", "jpeg", 1, &[], &[1]),
            ("empty.txt", "txt", 0, &[], &[]),
        ];
        for (name, ext, page_count, stored, queued) in rows {
            c.execute(
                "INSERT INTO documents(folder_id, rel_path, ext, sha256, status, page_count) VALUES (1, ?1, ?2, x'00', 'indexed', ?3)",
                rusqlite::params![name, ext, page_count],
            )
            .unwrap();
            let doc = c.last_insert_rowid();
            for (i, page) in stored.iter().enumerate() {
                c.execute(
                    "INSERT INTO chunks(doc_id, chunk_index, page, start_offset, end_offset, text) VALUES (?1, ?2, ?3, 0, 1, 'x')",
                    rusqlite::params![doc, i as i64, page],
                )
                .unwrap();
            }
            for page in *queued {
                c.execute("INSERT INTO ocr_pages VALUES (?1, ?2)", [doc, *page])
                    .unwrap();
            }
        }
        migrate(&mut c).unwrap();
        let again: Vec<String> = c
            .prepare("SELECT rel_path FROM documents WHERE sha256 IS NULL ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(again, ["lost.pdf", "lost-and-waiting.pdf", "lost.jpg"]);
    }

    #[test]
    fn v27_reads_again_only_text_files_in_a_misread_encoding() {
        register_sqlite_vec();
        let mut c = Connection::open_in_memory().unwrap();
        for sql in &MIGRATIONS[..26] {
            c.execute_batch(sql).unwrap();
        }
        c.pragma_update(None, "user_version", 26).unwrap();
        c.execute_batch(
            "INSERT INTO folders(path, label, added_at, status) VALUES ('/r', 'r', 0, 'active')",
        )
        .unwrap();
        let shown = |enc: &'static encoding_rs::Encoding, text: &str| {
            let bytes = enc.encode(text).0;
            let shown = encoding_rs::WINDOWS_1252.decode_without_bom_handling(&bytes);
            shown.0.into_owned()
        };
        let sjis = shown(encoding_rs::SHIFT_JIS, "この法律において個人情報とは");
        let gbk = shown(encoding_rs::GB18030, "为了规范数据处理活动");
        for (name, ext, text) in [
            ("sjis.txt", "txt", sjis.as_str()),
            ("gbk.md", "md", &gbk),
            ("gbk.docx", "docx", &gbk),
            (
                "fine.txt",
                "txt",
                "Un “café”, déjà vu… Übergröße – 계약 契約 [x]",
            ),
        ] {
            c.execute(
                "INSERT INTO documents(folder_id, rel_path, ext, sha256, status) VALUES (1, ?1, ?2, x'00', 'indexed')",
                [name, ext],
            )
            .unwrap();
            c.execute(
                "INSERT INTO chunks(doc_id, chunk_index, start_offset, end_offset, text) VALUES (last_insert_rowid(), 0, 0, 1, ?1)",
                [text],
            )
            .unwrap();
        }
        migrate(&mut c).unwrap();
        let again: String = c
            .query_row(
                "SELECT group_concat(rel_path, ' ') FROM documents WHERE sha256 IS NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(again, "sjis.txt gbk.md");
    }

    #[test]
    fn v26_reads_again_every_docx() {
        register_sqlite_vec();
        let mut c = Connection::open_in_memory().unwrap();
        for sql in &MIGRATIONS[..25] {
            c.execute_batch(sql).unwrap();
        }
        c.pragma_update(None, "user_version", 25).unwrap();
        c.execute_batch(
            "INSERT INTO folders(path, label, added_at, status) VALUES ('/r', 'r', 0, 'active');
             INSERT INTO documents(folder_id, rel_path, ext, sha256, status, has_tables) VALUES
                (1, 'a.docx', 'docx', x'00', 'indexed', 0),
                (1, 'b.docx', 'docx', x'00', 'indexed', 1),
                (1, 'c.pdf', 'pdf', x'00', 'indexed', 1),
                (1, 'd.md', 'md', x'00', 'indexed', 0);",
        )
        .unwrap();
        migrate(&mut c).unwrap();
        let again: String = c
            .query_row(
                "SELECT group_concat(rel_path, ' ') FROM documents WHERE sha256 IS NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(again, "a.docx b.docx");
    }

    #[test]
    fn v21_reads_again_markdown_docx_and_garbled_txt() {
        register_sqlite_vec();
        let mut c = Connection::open_in_memory().unwrap();
        for sql in &MIGRATIONS[..20] {
            c.execute_batch(sql).unwrap();
        }
        c.pragma_update(None, "user_version", 20).unwrap();
        c.execute_batch(
            "INSERT INTO folders(path, label, added_at, status) VALUES ('/r', 'r', 0, 'active')",
        )
        .unwrap();
        for (name, ext, text) in [
            ("a.md", "md", "plain"),
            ("b.markdown", "markdown", "plain"),
            ("c.docx", "docx", "plain"),
            ("korean.txt", "txt", "ê³„ì•½ ê¸°ê°„"),
            ("c1.txt", "txt", "ã\u{81}\u{82}"),
            ("cafe.txt", "txt", "a cafÃ© here"),
            (
                "fine.txt",
                "txt",
                "Un “café”, déjà vu, Übergröße – 계약 契約 [x]",
            ),
            ("other.pdf", "pdf", "cafÃ©"),
        ] {
            c.execute(
                "INSERT INTO documents(folder_id, rel_path, ext, sha256, status) VALUES (1, ?1, ?2, x'00', 'indexed')",
                [name, ext],
            )
            .unwrap();
            c.execute(
                "INSERT INTO chunks(doc_id, chunk_index, start_offset, end_offset, text) VALUES (last_insert_rowid(), 0, 0, 1, ?1)",
                [text],
            )
            .unwrap();
        }
        migrate(&mut c).unwrap();
        let again: Vec<String> = c
            .prepare("SELECT rel_path FROM documents WHERE sha256 IS NULL ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(
            again,
            [
                "a.md",
                "b.markdown",
                "c.docx",
                "korean.txt",
                "c1.txt",
                "cafe.txt"
            ]
        );
    }

    #[test]
    fn delete_folder_clears_its_documents_and_everything_under_them() {
        use crate::storage::documents::FolderStatus;
        let (_dir, db) = temp_db();
        let bad = insert_doc(&db, "a.txt", "alpha");
        insert_doc(&db, "b.txt", "bravo");
        db.mark_error(bad, crate::storage::documents::FailReason::ParseFailed)
            .unwrap();
        let folder = db.folders().unwrap().remove(0);
        assert_eq!((folder.documents, folder.failed), (2, 1));
        db.set_folder_status(folder.id, FolderStatus::Unavailable)
            .unwrap();
        assert_eq!(
            db.folder(folder.id).unwrap().unwrap().status,
            FolderStatus::Unavailable
        );

        db.delete_folder(folder.id).unwrap();

        assert_eq!(db.folder(folder.id).unwrap(), None);
        for table in [
            "folders",
            "documents",
            "chunks",
            "chunks_fts",
            "vec_chunks",
            "doc_versions",
        ] {
            assert_eq!(
                count(&db, &format!("SELECT count(*) FROM {table}")),
                0,
                "{table}"
            );
        }
    }

    #[test]
    fn delete_document_clears_chunks_vectors_fts_and_versions() {
        let (_dir, db) = temp_db();
        let gone = insert_doc(&db, "a.txt", "alpha");
        insert_doc(&db, "b.txt", "bravo");

        db.delete_document(gone).unwrap();

        assert_eq!(count(&db, "SELECT count(*) FROM documents"), 1);
        assert_eq!(count(&db, "SELECT count(*) FROM chunks"), 1);
        assert_eq!(count(&db, "SELECT count(*) FROM doc_versions"), 1);
        assert_eq!(count(&db, "SELECT count(*) FROM vec_chunks"), 1);
        let fts = |q: &str| {
            db.read(|c| {
                c.query_row(
                    "SELECT count(*) FROM chunks_fts WHERE chunks_fts MATCH ?1",
                    [q],
                    |r| r.get::<_, i64>(0),
                )
            })
            .unwrap()
        };
        assert_eq!(fts("alpha"), 0);
        assert_eq!(fts("bravo"), 1);
        db.write(|c| {
            c.execute(
                "INSERT INTO chunks_fts(chunks_fts, rank) VALUES ('integrity-check', 1)",
                [],
            )
        })
        .unwrap();
    }

    #[test]
    fn settings_round_trip() {
        let (_dir, db) = temp_db();
        assert_eq!(db.setting("k").unwrap(), None);
        db.set_setting("k", "1").unwrap();
        db.set_setting("k", "2").unwrap();
        assert_eq!(db.setting("k").unwrap().as_deref(), Some("2"));
    }

    #[test]
    fn search_count_increments_and_is_the_only_counter() {
        let (_dir, db) = temp_db();
        db.increment_search_count().unwrap();
        db.increment_search_count().unwrap();
        assert_eq!(
            count(&db, "SELECT value FROM counters WHERE key = 'search_count'"),
            2
        );
        assert_eq!(count(&db, "SELECT count(*) FROM counters"), 1);
    }

    #[test]
    fn a_long_lived_reader_sees_fts_writes_and_merges() {
        let (_dir, db) = temp_db();
        let matches = |word: &str| -> i64 {
            db.read(|c| {
                c.query_row(
                    "SELECT count(*) FROM chunks_fts WHERE chunks_fts MATCH ?1",
                    [word],
                    |r| r.get(0),
                )
            })
            .unwrap()
        };
        // One transaction per document, as indexing does: each adds a segment, and automerge
        // rewrites segments the search reader has already read. About 3 KB of terms each.
        let add = |range: std::ops::Range<usize>| {
            for i in range {
                let body: String = (0..400).map(|j| format!(" t{}x{j}", i % 7)).collect();
                insert_doc(&db, &format!("d{i}.txt"), &format!("common word{i}{body}"));
            }
        };
        add(0..300);
        assert_eq!(matches("common"), 300);
        add(300..600);
        assert_eq!(matches("common"), 600);
        assert_eq!(matches("word599"), 1);
    }

    #[test]
    fn destroy_removes_every_db_file_and_the_key_even_while_open() {
        let (dir, path) = db_path();
        let keys = InMemoryKeyProvider::default();
        let open = open_or_create(&path, &keys).unwrap();
        insert_doc(&open, "a.txt", "x");
        let old_key = *keys.load().unwrap().unwrap().as_bytes();
        destroy(&path, &keys).unwrap();
        let left: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
        assert!(left.is_empty(), "left behind: {left:?}");
        assert!(keys.load().unwrap().is_none());
        destroy(&path, &keys).unwrap();
        drop(open);

        let fresh = open_or_create(&path, &keys).unwrap();
        assert_eq!(count(&fresh, "SELECT count(*) FROM documents"), 0);
        assert_ne!(keys.load().unwrap().unwrap().as_bytes(), &old_key);
    }

    #[test]
    fn first_run_creates_and_stores_key() {
        let (_dir, path) = db_path();
        let keys = InMemoryKeyProvider::default();
        insert_doc(&open_or_create(&path, &keys).unwrap(), "a.txt", "x");
        assert!(keys.load().unwrap().is_some());
        let db = open_or_create(&path, &keys).unwrap();
        assert_eq!(count(&db, "SELECT count(*) FROM documents"), 1);
    }

    #[test]
    fn stored_key_that_fails_is_an_error_not_a_new_key() {
        let (_dir, path) = db_path();
        drop(open_or_create(&path, &InMemoryKeyProvider::default()).unwrap());

        let other = InMemoryKeyProvider::default();
        other.store(&key(9)).unwrap();
        assert!(matches!(
            open_or_create(&path, &other),
            Err(StorageError::WrongKey)
        ));
        assert_eq!(other.load().unwrap().unwrap().as_bytes(), &[9; 32]);

        let empty = InMemoryKeyProvider::default();
        assert!(matches!(
            open_or_create(&path, &empty),
            Err(StorageError::KeyMissing)
        ));
        assert!(empty.load().unwrap().is_none());
    }
}
