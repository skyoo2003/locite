// SPDX-License-Identifier: GPL-3.0-or-later
//! Document and chunk rows for the ingest pipeline. All of its SQL lives here.

use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::analyzer::{grams, index_text};
use super::db::{ChunkId, Db, DocId};
use super::error::StorageError;
use crate::ingest::chunker::Chunk;
use crate::ingest::hash::{FileId, FileStat, FileState};
use crate::ingest::parser::PageInfo;
use crate::storage::vector_store::{shape_ok, to_blob};

pub(crate) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

fn sql_int(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn size_sql(size: u64) -> i64 {
    i64::try_from(size).unwrap_or(i64::MAX)
}

/// A moved document's chunks to embed again under its current name.
#[derive(Debug)]
pub struct StaleVectors {
    pub doc_id: DocId,
    pub folder_id: i64,
    pub rel_path: String,
    pub chunks: Vec<StaleChunk>,
}

#[derive(Debug)]
pub struct StaleChunk {
    pub id: ChunkId,
    pub section_path: Option<String>,
    pub text: String,
}

/// Writes a chunk's two keyword rows, replacing any it has.
fn index_keywords(
    tx: &rusqlite::Transaction,
    chunk: i64,
    title: &str,
    text: &str,
) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "INSERT OR REPLACE INTO chunks_terms(rowid, title, terms) VALUES (?1, ?2, ?3)",
    )?
    .execute(params![chunk, index_text(title), index_text(text)])?;
    index_grams(tx, chunk, title, text)
}

fn index_grams(
    tx: &rusqlite::Transaction,
    chunk: i64,
    title: &str,
    text: &str,
) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "INSERT OR REPLACE INTO chunks_grams(rowid, title, grams) VALUES (?1, ?2, ?3)",
    )?
    .execute(params![chunk, grams(title), grams(text)])?;
    Ok(())
}

/// Inserts `chunks` for `doc` and their vectors inside the caller's transaction. A chunk with an
/// empty vector gets none and is marked stale.
/// Callers check `shape_ok` first; `zip` would drop unmatched rows silently.
pub(crate) fn insert_chunks(
    tx: &rusqlite::Transaction,
    doc: DocId,
    chunks: &[Chunk],
    embeddings: &[Vec<f32>],
) -> rusqlite::Result<()> {
    let mut insert_vec =
        tx.prepare("INSERT INTO vec_chunks(chunk_id, embedding) VALUES (?1, ?2)")?;
    let rel_path: String = tx.query_row(
        "SELECT rel_path FROM documents WHERE id = ?1",
        [doc.0],
        |r| r.get(0),
    )?;
    let mut insert = tx.prepare(
        "INSERT INTO chunks(id, doc_id, chunk_index, page, section_path, start_offset,
                            end_offset, bbox_json, text, sha256, stale_vector)
         VALUES ((SELECT next FROM chunk_ids), ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
    )?;
    for (ch, e) in chunks.iter().zip(embeddings) {
        let bbox = ch
            .bbox
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
        insert.execute(params![
            doc.0,
            ch.chunk_index,
            ch.page,
            ch.section_path,
            ch.start_offset,
            ch.end_offset,
            bbox,
            ch.text,
            &ch.sha256[..],
            // No model made a vector, so the queue embeds the chunk once there is one (ADR-092).
            e.is_empty(),
        ])?;
        let id = tx.last_insert_rowid();
        if !e.is_empty() {
            insert_vec.execute(params![id, to_blob(e)])?;
        }
        index_keywords(tx, id, &ch.title(&rel_path), &ch.text)?;
    }
    Ok(())
}

/// Replaces the page's chunks with `chunks`, whose offsets count from the page's start. They
/// go after the pages before, the pages after move past them if needed, and `chunk_index` is
/// renumbered by offset.
fn place_page_chunks(
    tx: &rusqlite::Transaction,
    page: &OcrPage,
    chunks: &[Chunk],
    embeddings: &[Vec<f32>],
) -> rusqlite::Result<()> {
    let (doc, number) = (page.doc_id.0, page.page);
    tx.execute(
        "DELETE FROM chunks WHERE doc_id = ?1 AND (page = ?2 OR page IS NULL)",
        params![doc, number],
    )?;
    let base: i64 = tx.query_row(
        "SELECT coalesce(max(end_offset) + 1, 0) FROM chunks WHERE doc_id = ?1 AND page < ?2",
        params![doc, number],
        |r| r.get(0),
    )?;
    let base = u32::try_from(base).unwrap_or(u32::MAX);
    // Out of 0.. while the new rows go in.
    tx.execute(
        "UPDATE chunks SET chunk_index = -1 - chunk_index WHERE doc_id = ?1",
        [doc],
    )?;
    let placed: Vec<Chunk> = chunks
        .iter()
        .map(|ch| Chunk {
            start_offset: ch.start_offset.saturating_add(base),
            end_offset: ch.end_offset.saturating_add(base),
            ..ch.clone()
        })
        .collect();
    insert_chunks(tx, page.doc_id, &placed, embeddings)?;
    let end = placed.iter().map(|ch| ch.end_offset).max().unwrap_or(base);
    tx.execute(
        "UPDATE chunks SET start_offset = start_offset + shift, end_offset = end_offset + shift
         FROM (SELECT ?3 + 1 - min(start_offset) AS shift FROM chunks
               WHERE doc_id = ?1 AND page > ?2)
         WHERE doc_id = ?1 AND page > ?2 AND shift > 0",
        params![doc, number, end],
    )?;
    // Two passes, so no row takes an index another row still holds.
    tx.execute(
        "UPDATE chunks SET chunk_index = -1000000000 - r.k
         FROM (SELECT id, row_number() OVER (ORDER BY start_offset, id) - 1 AS k
               FROM chunks WHERE doc_id = ?1) AS r
         WHERE chunks.id = r.id",
        [doc],
    )?;
    tx.execute(
        "UPDATE chunks SET chunk_index = -1000000000 - chunk_index WHERE doc_id = ?1",
        [doc],
    )?;
    Ok(())
}

/// Stored in `folders.status`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum FolderStatus {
    Active,
    /// The folder is missing, such as when its drive is unplugged. Its documents are kept.
    Unavailable,
}

impl FolderStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Unavailable => "unavailable",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct FolderInfo {
    #[cfg_attr(test, ts(type = "number"))]
    pub id: i64,
    /// Canonical path, shown only to the user who chose it.
    pub path: String,
    pub label: String,
    pub status: FolderStatus,
    /// A disabled folder is not watched or scanned, and its documents are left out of search.
    pub enabled: bool,
    pub documents: u32,
    /// Documents whose last index attempt failed.
    pub failed: u32,
    /// Files the scan did not read, the sum of `skipped_files` rows.
    pub skipped: u32,
    /// The machine-named dataset rule is off, so such directories are indexed.
    pub index_datasets: bool,
}

const FOLDER_SELECT: &str = "SELECT f.id, f.path, coalesce(f.label, f.path), f.status, f.enabled,
        (SELECT count(*) FROM documents d WHERE d.folder_id = f.id),
        (SELECT count(*) FROM documents d WHERE d.folder_id = f.id AND d.status = 'error'),
        (SELECT count(*) FROM skipped_files s WHERE s.folder_id = f.id),
        f.index_datasets
    FROM folders f";

/// Deletes the skip row of the document `?1`'s file.
const FORGET_DOC_SKIP: &str = "DELETE FROM skipped_files WHERE (folder_id, rel_path) =
    (SELECT folder_id, rel_path FROM documents WHERE id = ?1)";

/// The size a scan compares with the file's. -1 matches no file: a document that failed is read
/// again even if its file looks as it did when last indexed, since only a read can clear the error.
/// One that stopped a parser waits for a change instead (`Db::failed_stat`).
const TRUSTED_SIZE: &str = "CASE WHEN status = 'error'
    AND error_code NOT IN ('crashed', 'timed_out') THEN -1 ELSE size END";

/// Why a document's last index attempt failed. Stored in `documents.error_code`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum FailReason {
    Encrypted,
    /// An old Word file under the name of a newer one (ADR-137).
    OldFormat,
    Corrupted,
    TooLarge,
    OcrFailed,
    ReadFailed,
    EmbedFailed,
    /// Any other parse failure, and codes written before the reasons were split.
    ParseFailed,
    /// The parse helper died or ran out of memory on it (ADR-084).
    Crashed,
    /// The parse helper ran past its deadline on it (ADR-084).
    TimedOut,
}

impl FailReason {
    const ALL: [Self; 10] = [
        Self::Encrypted,
        Self::OldFormat,
        Self::Corrupted,
        Self::TooLarge,
        Self::OcrFailed,
        Self::ReadFailed,
        Self::EmbedFailed,
        Self::ParseFailed,
        Self::Crashed,
        Self::TimedOut,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Encrypted => "encrypted",
            Self::OldFormat => "old_format",
            Self::Corrupted => "corrupted",
            Self::TooLarge => "too_large",
            Self::OcrFailed => "ocr_failed",
            Self::ReadFailed => "read_failed",
            Self::EmbedFailed => "embed_failed",
            Self::ParseFailed => "parse_failed",
            Self::Crashed => "crashed",
            Self::TimedOut => "timed_out",
        }
    }

    fn parse(code: Option<&str>) -> Self {
        Self::ALL
            .into_iter()
            .find(|r| Some(r.as_str()) == code)
            .unwrap_or(Self::ParseFailed)
    }
}

/// Why a scan did not read a file. Stored in `skipped_files.reason`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum SkipReason {
    /// Its bytes are in the cloud only; reading it would download it.
    CloudOnly,
    /// Larger than `parser::MAX_FILE_BYTES`, by stat.
    TooLarge,
    /// No parser for its extension, and codes this version does not know.
    Unsupported,
    /// An exclude pattern matches the file itself.
    Excluded,
    /// Its directory looks like a generated dataset (`ingest::dataset`).
    MachineNamedSet,
}

impl SkipReason {
    const ALL: [Self; 5] = [
        Self::CloudOnly,
        Self::TooLarge,
        Self::Unsupported,
        Self::Excluded,
        Self::MachineNamedSet,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::CloudOnly => "cloud_only",
            Self::TooLarge => "too_large",
            Self::Unsupported => "unsupported",
            Self::Excluded => "excluded",
            Self::MachineNamedSet => "machine_named_set",
        }
    }

    fn parse(code: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|r| r.as_str() == code)
            .unwrap_or(Self::Unsupported)
    }
}

/// How many of a folder's files were not read for one reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct SkipCount {
    pub reason: SkipReason,
    pub count: u32,
}

/// Most paths `skipped_files` returns for one reason.
pub const SKIPPED_LIST_CAP: u32 = 1000;

/// A document in a folder's error list. `rel_path` is shown only to the user who chose the folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct FailedDocument {
    #[cfg_attr(test, ts(type = "number"))]
    pub doc_id: i64,
    pub rel_path: String,
    pub reason: FailReason,
}

fn folder_row(r: &rusqlite::Row) -> rusqlite::Result<FolderInfo> {
    let status: String = r.get(3)?;
    Ok(FolderInfo {
        id: r.get(0)?,
        path: r.get(1)?,
        label: r.get(2)?,
        // Anything but 'unavailable' was written as active.
        status: if status == FolderStatus::Unavailable.as_str() {
            FolderStatus::Unavailable
        } else {
            FolderStatus::Active
        },
        enabled: r.get(4)?,
        documents: r.get(5)?,
        failed: r.get(6)?,
        skipped: r.get(7)?,
        index_datasets: r.get(8)?,
    })
}

/// A document's folder and path as stored. Not yet checked, so build a `ScopedPath` before use.
#[derive(Debug, PartialEq, Eq)]
pub struct DocFile {
    pub folder_id: i64,
    pub root: String,
    pub rel_path: String,
    pub enabled: bool,
    /// File mtime in nanoseconds since the Unix epoch, as the indexer last saw it.
    pub mtime: Option<i64>,
}

/// An indexed document that a new path may take over, if its own file is gone.
#[derive(Debug, PartialEq, Eq)]
pub struct MoveCandidate {
    pub doc_id: DocId,
    pub folder_id: i64,
    pub root: String,
    pub rel_path: String,
    pub sha256: [u8; 32],
}

/// Bit-cast, since SQLite integers are signed.
fn file_id_sql(id: Option<FileId>) -> (Option<i64>, Option<i64>) {
    (id.map(|i| i.volume as i64), id.map(|i| i.file as i64))
}

/// Where a chunk sits in its file, for the in-app viewer. No Debug, because it holds text.
pub struct ChunkSource {
    pub doc_id: i64,
    pub file: DocFile,
    pub ext: String,
    pub page: Option<u32>,
    pub section_path: Option<String>,
    /// `char` range into `chunker::doc_text`.
    pub start_offset: u32,
    pub end_offset: u32,
    /// Normalized to the page or image as displayed; empty without boxes.
    pub rects: Vec<[f32; 4]>,
    pub text: String,
    /// The file's hash when the chunks were made: the latest `doc_versions` row.
    pub sha256: Option<[u8; 32]>,
}

/// Settings key for the model that produced the stored vectors.
const EMBEDDING_MODEL_KEY: &str = "embedding_model_id";
/// Its value while no model has made a vector.
const NO_MODEL: &str = "none";
/// Width of `vec_chunks`; migration 0015 records the 384 that 0001 created.
const EMBEDDING_DIM_KEY: &str = "embedding_dim";
/// Settings key for the layout algorithm version behind the stored table pages.
const LAYOUT_VERSION_KEY: &str = "layout_version";
const PAGE_READER_KEY: &str = "page_reader";

/// A page waiting in the OCR queue, with the document hash it was queued under.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct OcrPage {
    pub doc_id: DocId,
    /// 1-based.
    pub page: u32,
    pub sha256: [u8; 32],
}

impl Db {
    /// Every document row in `folder_id` with its relative path and its last indexed stat.
    /// The stat is `None` until the document has been indexed once.
    pub fn folder_documents(
        &self,
        folder_id: i64,
    ) -> Result<Vec<(DocId, String, Option<FileStat>)>, StorageError> {
        self.read(|c| {
            c.prepare(
                &format!("SELECT id, rel_path, {TRUSTED_SIZE}, mtime, sha256 IS NOT NULL FROM documents WHERE folder_id = ?1"),
            )?
            .query_map([folder_id], |r| {
                let stat = match (r.get::<_, Option<i64>>(2)?, r.get::<_, Option<i64>>(3)?, r.get(4)?) {
                    (Some(size), Some(mtime_ns), true) => Some(FileStat {
                        // A negative size never matches a real stat, so the file is rehashed.
                        size: u64::try_from(size).unwrap_or(u64::MAX),
                        mtime_ns,
                    }),
                    _ => None,
                };
                Ok((DocId(r.get(0)?), r.get(1)?, stat))
            })?
            .collect()
        })
    }

    /// Every folder, in the order it was added.
    pub fn folders(&self) -> Result<Vec<FolderInfo>, StorageError> {
        self.read(|c| {
            c.prepare(&format!("{FOLDER_SELECT} ORDER BY f.id"))?
                .query_map([], folder_row)?
                .collect()
        })
    }

    /// (status, error code, document count) for the diagnostics summary.
    pub fn status_counts(&self) -> Result<Vec<(String, Option<String>, i64)>, StorageError> {
        self.read(|c| {
            c.prepare(
                "SELECT status, error_code, count(*) FROM documents GROUP BY 1, 2 ORDER BY 1, 2",
            )?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect()
        })
    }

    /// (schema version, folder count, chunk count) for the diagnostics summary.
    pub fn schema_folder_chunk_counts(&self) -> Result<(i64, i64, i64), StorageError> {
        self.read(|c| {
            c.query_row(
                "SELECT (SELECT user_version FROM pragma_user_version),
                        (SELECT count(*) FROM folders), (SELECT count(*) FROM chunks)",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
        })
    }

    /// (extension, document count) of indexed documents in enabled folders, most first.
    pub fn ext_counts(&self) -> Result<Vec<(String, u32)>, StorageError> {
        self.read(|c| {
            c.prepare(
                "SELECT lower(d.ext), count(*) FROM documents d
                 JOIN folders f ON f.id = d.folder_id
                 WHERE f.enabled = 1 AND d.status = 'indexed' AND d.ext <> ''
                 GROUP BY 1 ORDER BY 2 DESC, 1",
            )?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect()
        })
    }

    pub fn folder(&self, id: i64) -> Result<Option<FolderInfo>, StorageError> {
        self.read(|c| {
            c.query_row(
                &format!("{FOLDER_SELECT} WHERE f.id = ?1"),
                [id],
                folder_row,
            )
            .optional()
        })
    }

    pub fn set_folder_status(&self, id: i64, status: FolderStatus) -> Result<(), StorageError> {
        self.write(|c| {
            c.execute(
                "UPDATE folders SET status = ?2 WHERE id = ?1",
                params![id, status.as_str()],
            )
        })?;
        Ok(())
    }

    pub fn set_folder_enabled(&self, id: i64, enabled: bool) -> Result<(), StorageError> {
        self.write(|c| {
            c.execute(
                "UPDATE folders SET enabled = ?2 WHERE id = ?1",
                params![id, enabled],
            )
        })?;
        Ok(())
    }

    pub fn set_folder_index_datasets(&self, id: i64, on: bool) -> Result<(), StorageError> {
        self.write(|c| {
            c.execute(
                "UPDATE folders SET index_datasets = ?2 WHERE id = ?1",
                params![id, on],
            )
        })?;
        Ok(())
    }

    /// Stores a scan's skipped files. A complete scan replaces the folder's rows; an incomplete
    /// one only adds or updates, so files under a subfolder it could not read keep theirs.
    pub fn record_skipped(
        &self,
        folder_id: i64,
        skipped: &[(String, SkipReason)],
        complete: bool,
    ) -> Result<(), StorageError> {
        self.write(|c| {
            let tx = c.transaction()?;
            if complete {
                tx.execute(
                    "DELETE FROM skipped_files WHERE folder_id = ?1",
                    [folder_id],
                )?;
            }
            let mut put = tx.prepare(
                "INSERT INTO skipped_files(folder_id, rel_path, reason) VALUES (?1, ?2, ?3)
                 ON CONFLICT DO UPDATE SET reason = excluded.reason",
            )?;
            for (rel, reason) in skipped {
                put.execute(params![folder_id, rel, reason.as_str()])?;
            }
            drop(put);
            tx.commit()
        })
    }

    /// Drops the rows for `rel` and everything under it, for a file or directory that is gone.
    pub fn forget_skipped(&self, folder_id: i64, rel: &str) -> Result<(), StorageError> {
        self.write(|c| {
            c.execute(
                "DELETE FROM skipped_files WHERE folder_id = ?1
                 AND (rel_path = ?2 OR substr(rel_path, 1, length(?2) + 1) = ?2 || '/')",
                params![folder_id, rel],
            )
        })?;
        Ok(())
    }

    /// The folder's skipped files counted by reason, most first, ties in enum order.
    pub fn folder_skips(&self, folder_id: i64) -> Result<Vec<SkipCount>, StorageError> {
        self.read(|c| {
            c.prepare(
                "SELECT reason, count(*) FROM skipped_files WHERE folder_id = ?1
                 GROUP BY reason",
            )?
            .query_map([folder_id], |r| {
                Ok((SkipReason::parse(&r.get::<_, String>(0)?), r.get(1)?))
            })?
            .collect::<rusqlite::Result<Vec<(SkipReason, u32)>>>()
        })
        .map(|rows| {
            // Unknown codes read as Unsupported, so merge them into its row.
            let mut out: Vec<SkipCount> = Vec::new();
            for (reason, count) in rows {
                match out.iter_mut().find(|s| s.reason == reason) {
                    Some(s) => s.count += count,
                    None => out.push(SkipCount { reason, count }),
                }
            }
            out.sort_by_key(|s| (std::cmp::Reverse(s.count), s.reason));
            out
        })
    }

    /// Up to `SKIPPED_LIST_CAP` of the folder's skipped paths for `reason`, sorted.
    pub fn skipped_files(
        &self,
        folder_id: i64,
        reason: SkipReason,
    ) -> Result<Vec<String>, StorageError> {
        self.read(|c| {
            c.prepare(
                "SELECT rel_path FROM skipped_files WHERE folder_id = ?1 AND reason = ?2
                 ORDER BY rel_path LIMIT ?3",
            )?
            .query_map(params![folder_id, reason.as_str(), SKIPPED_LIST_CAP], |r| {
                r.get(0)
            })?
            .collect()
        })
    }

    /// Directories (relative, `""` for the root) whose files were skipped as a dataset.
    pub fn dataset_dirs(&self, folder_id: i64) -> Result<Vec<String>, StorageError> {
        self.read(|c| {
            c.prepare(
                "SELECT DISTINCT rtrim(rtrim(rel_path, replace(rel_path, '/', '')), '/')
                 FROM skipped_files WHERE folder_id = ?1 AND reason = ?2",
            )?
            .query_map(
                params![folder_id, SkipReason::MachineNamedSet.as_str()],
                |r| r.get(0),
            )?
            .collect()
        })
    }

    /// The folder's documents whose last index attempt failed, by path.
    pub fn failed_documents(&self, folder_id: i64) -> Result<Vec<FailedDocument>, StorageError> {
        self.read(|c| {
            c.prepare(
                "SELECT id, rel_path, error_code FROM documents
                 WHERE folder_id = ?1 AND status = 'error' ORDER BY rel_path",
            )?
            .query_map([folder_id], |r| {
                Ok(FailedDocument {
                    doc_id: r.get(0)?,
                    rel_path: r.get(1)?,
                    reason: FailReason::parse(r.get::<_, Option<String>>(2)?.as_deref()),
                })
            })?
            .collect()
        })
    }

    /// Deletes, in one transaction, the folder's documents (their chunks, vectors, FTS rows,
    /// and versions go by cascade and trigger), then the folder.
    pub fn delete_folder(&self, id: i64) -> Result<(), StorageError> {
        self.write(|c| {
            let tx = c.transaction()?;
            tx.execute("DELETE FROM documents WHERE folder_id = ?1", [id])?;
            tx.execute("DELETE FROM folders WHERE id = ?1", [id])?;
            tx.commit()
        })
    }

    /// Records that the library is indexed without vectors, unless a model already made some, so
    /// that the first model only adds its vectors and no document is read again.
    pub fn start_without_model(&self) -> Result<(), StorageError> {
        self.write(|c| {
            c.execute(
                "INSERT INTO settings(key, value) SELECT ?1, ?2
                 WHERE NOT EXISTS (SELECT 1 FROM vec_chunks)
                 ON CONFLICT(key) DO NOTHING",
                [EMBEDDING_MODEL_KEY, NO_MODEL],
            )
        })?;
        Ok(())
    }

    /// Records `model_id`, whose vectors are `dim` wide, as the model behind the stored vectors.
    /// When either differs from the stored pair, the same transaction rebuilds `vec_chunks` at
    /// `dim` (ADR-077), drops the documents' mean vectors, and clears every document's sha256,
    /// so the next scan reindexes it with the new model. Until then a query vector meets only
    /// vectors from the same model; keyword search still covers every chunk. The first model of a
    /// library indexed without one clears no sha256: every chunk is marked stale already.
    /// Returns whether anything changed.
    pub fn sync_embedding_model(&self, model_id: &str, dim: usize) -> Result<bool, StorageError> {
        let dim_text = dim.to_string();
        let stored = self.setting(EMBEDDING_MODEL_KEY)?;
        if stored.as_deref() == Some(model_id)
            && self.setting(EMBEDDING_DIM_KEY)?.as_deref() == Some(dim_text.as_str())
        {
            return Ok(false);
        }
        if dim == 0 {
            return Err(StorageError::EmbeddingShape);
        }
        self.write(|c| {
            let tx = c.transaction()?;
            // vec0 fixes its width at creation. Dropping also beats deleting row by row.
            tx.execute_batch(&format!(
                "DROP TABLE vec_chunks;
                 CREATE VIRTUAL TABLE vec_chunks USING vec0(chunk_id INTEGER PRIMARY KEY, embedding float[{dim}]);
                 UPDATE doc_terms SET embedding = NULL;"
            ))?;
            if stored.as_deref() != Some(NO_MODEL) {
                tx.execute("UPDATE documents SET sha256 = NULL", [])?;
            }
            let mut set = tx.prepare(
                "INSERT INTO settings(key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            )?;
            set.execute([EMBEDDING_MODEL_KEY, model_id])?;
            set.execute([EMBEDDING_DIM_KEY, dim_text.as_str()])?;
            drop(set);
            tx.commit()
        })?;
        Ok(true)
    }

    /// Records the layout algorithm version. When an earlier one is stored, the same
    /// transaction clears the sha256 of every document with tables, so the next scan parses
    /// them again. A database that never stored one was just created or migrated, and its
    /// PDFs and images already wait to be parsed. Returns whether documents were reset.
    pub fn sync_layout_version(&self, version: u32) -> Result<bool, StorageError> {
        let version = version.to_string();
        let stored = self.setting(LAYOUT_VERSION_KEY)?;
        if stored.as_deref() == Some(version.as_str()) {
            return Ok(false);
        }
        self.write(|c| {
            let tx = c.transaction()?;
            if stored.is_some() {
                tx.execute(
                    "UPDATE documents SET sha256 = NULL WHERE has_tables = 1",
                    [],
                )?;
            }
            tx.execute(
                "INSERT INTO settings(key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [LAYOUT_VERSION_KEY, version.as_str()],
            )?;
            tx.commit()
        })?;
        Ok(stored.is_some())
    }

    /// Records `reader`, what reads page images (a vision model id, or the system OCR), and when
    /// it differs from the stored one clears the sha256 of every PDF and image, so the next scan
    /// reads them again. The first call only records it. Returns whether anything was cleared.
    pub fn sync_page_reader(&self, reader: &str) -> Result<bool, StorageError> {
        let stored = self.setting(PAGE_READER_KEY)?;
        if stored.as_deref() == Some(reader) {
            return Ok(false);
        }
        self.write(|c| {
            let tx = c.transaction()?;
            if stored.is_some() {
                tx.execute(
                    "UPDATE documents SET sha256 = NULL WHERE ext IN ('pdf', 'png', 'jpg', 'jpeg')",
                    [],
                )?;
            }
            tx.execute(
                "INSERT INTO settings(key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                [PAGE_READER_KEY, reader],
            )?;
            tx.commit()
        })?;
        Ok(stored.is_some())
    }

    /// Up to `limit` queued OCR pages in the order they should run: documents modified at or
    /// after `recent_ns` first, then documents with tables, then shorter documents; pages in
    /// order. Pages of disabled or unavailable folders and of unindexed documents wait.
    pub fn next_ocr_pages(
        &self,
        limit: usize,
        recent_ns: i64,
    ) -> Result<Vec<OcrPage>, StorageError> {
        let rows: Vec<(i64, u32, Vec<u8>)> = self.read(|c| {
            c.prepare_cached(
                "SELECT o.doc_id, o.page, d.sha256 FROM ocr_pages o
                 JOIN documents d ON d.id = o.doc_id
                 JOIN folders f ON f.id = d.folder_id
                 WHERE f.enabled = 1 AND f.status = 'active' AND d.sha256 IS NOT NULL
                 ORDER BY d.mtime >= ?1 DESC, d.has_tables DESC, d.page_count, d.mtime DESC,
                          o.doc_id, o.page
                 LIMIT ?2",
            )?
            .query_map(params![recent_ns, sql_int(limit)], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?
            .collect()
        })?;
        Ok(rows
            .into_iter()
            .filter_map(|(doc, page, sha)| {
                Some(OcrPage {
                    doc_id: DocId(doc),
                    page,
                    sha256: sha.try_into().ok()?,
                })
            })
            .collect())
    }

    /// How many pages `next_ocr_pages` would return without a limit.
    pub fn count_ocr_pages(&self) -> Result<u32, StorageError> {
        self.read(|c| {
            c.prepare_cached(
                "SELECT count(*) FROM ocr_pages o
                 JOIN documents d ON d.id = o.doc_id
                 JOIN folders f ON f.id = d.folder_id
                 WHERE f.enabled = 1 AND f.status = 'active' AND d.sha256 IS NOT NULL",
            )?
            .query_row([], |r| r.get(0))
        })
    }

    /// Takes `page` off the OCR queue. Non-empty `chunks` replace the page's chunks (an
    /// image's chunks have no page) and go between the pages around it, so offsets and
    /// `chunk_index` keep reading order. Returns false, writing nothing, when the page left
    /// the queue or the document changed since `page` was taken.
    pub fn finish_ocr_page(
        &self,
        page: &OcrPage,
        chunks: &[Chunk],
        embeddings: &[Vec<f32>],
        has_tables: bool,
    ) -> Result<bool, StorageError> {
        if !shape_ok(chunks, embeddings) {
            return Err(StorageError::EmbeddingShape);
        }
        let (doc, number) = (page.doc_id.0, page.page);
        self.write(|c| {
            let tx = c.transaction()?;
            let queued = tx
                .query_row(
                    "SELECT 1 FROM ocr_pages o JOIN documents d ON d.id = o.doc_id
                     WHERE o.doc_id = ?1 AND o.page = ?2 AND d.sha256 = ?3",
                    params![doc, number, &page.sha256[..]],
                    |_| Ok(()),
                )
                .optional()?;
            if queued.is_none() {
                return Ok(false);
            }
            if !chunks.is_empty() {
                place_page_chunks(&tx, page, chunks, embeddings)?;
                tx.execute("DELETE FROM doc_terms WHERE doc_id = ?1", [doc])?;
                tx.execute("DELETE FROM doc_refs WHERE doc_id = ?1", [doc])?;
            }
            tx.execute(
                "DELETE FROM ocr_pages WHERE doc_id = ?1 AND page = ?2",
                params![doc, number],
            )?;
            tx.execute(
                "UPDATE documents SET has_tables = has_tables OR ?2,
                        needs_ocr = EXISTS (SELECT 1 FROM ocr_pages WHERE doc_id = ?1)
                 WHERE id = ?1",
                params![doc, has_tables],
            )?;
            tx.commit()?;
            Ok(true)
        })
    }

    /// The document's id and its last indexed state; the state is `None` until the first index.
    pub fn document_state(
        &self,
        folder_id: i64,
        rel_path: &str,
    ) -> Result<Option<(DocId, Option<FileState>)>, StorageError> {
        let row = self.read(|c| {
            c.query_row(
                &format!("SELECT id, sha256, {TRUSTED_SIZE}, mtime FROM documents WHERE folder_id = ?1 AND rel_path = ?2"),
                params![folder_id, rel_path],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, Option<Vec<u8>>>(1)?,
                        r.get::<_, Option<i64>>(2)?,
                        r.get::<_, Option<i64>>(3)?,
                    ))
                },
            )
            .optional()
        })?;
        Ok(row.map(|(id, sha, size, mtime)| {
            let state = match (sha.and_then(|s| <[u8; 32]>::try_from(s).ok()), size, mtime) {
                (Some(sha256), Some(size), Some(mtime_ns)) => Some(FileState {
                    // A negative size never matches a real stat, so the file is rehashed.
                    stat: FileStat {
                        size: u64::try_from(size).unwrap_or(u64::MAX),
                        mtime_ns,
                    },
                    sha256,
                }),
                _ => None,
            };
            (DocId(id), state)
        }))
    }

    /// The stat a document crashed or timed out a parser at.
    pub fn failed_stat(&self, doc: DocId) -> Result<Option<FileStat>, StorageError> {
        let row = self.read(|c| {
            c.query_row(
                "SELECT size, mtime FROM documents WHERE id = ?1 AND status = 'error'
                   AND error_code IN ('crashed', 'timed_out')
                   AND size IS NOT NULL AND mtime IS NOT NULL",
                [doc.0],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
            )
            .optional()
        })?;
        Ok(row.map(|(size, mtime_ns)| FileStat {
            size: u64::try_from(size).unwrap_or(u64::MAX),
            mtime_ns,
        }))
    }

    /// Drops the stat `failed_stat` returns, so the next attempt reads the file again.
    pub fn forget_failed_stat(&self, doc: DocId) -> Result<(), StorageError> {
        self.write(|c| {
            c.execute(
                "UPDATE documents SET size = NULL, mtime = NULL WHERE id = ?1 AND status = 'error'
                   AND error_code IN ('crashed', 'timed_out')",
                [doc.0],
            )
        })?;
        Ok(())
    }

    pub fn insert_pending_document(
        &self,
        folder_id: i64,
        rel_path: &str,
        ext: &str,
    ) -> Result<DocId, StorageError> {
        self.write(|c| {
            c.execute(
                "INSERT INTO documents(folder_id, rel_path, ext, status) VALUES (?1, ?2, ?3, 'pending')",
                params![folder_id, rel_path, ext],
            )?;
            Ok(DocId(c.last_insert_rowid()))
        })
    }

    /// Records a new stat for content just read and found unchanged, so the next scan skips
    /// hashing. Clears the error of an earlier attempt: the stored chunks are the file's.
    pub fn update_stat(&self, doc: DocId, stat: FileStat) -> Result<(), StorageError> {
        self.write(|c| {
            c.execute(
                "UPDATE documents SET size = ?2, mtime = ?3, status = 'indexed', error_code = NULL
                 WHERE id = ?1",
                params![doc.0, size_sql(stat.size), stat.mtime_ns],
            )
        })?;
        Ok(())
    }

    /// In one transaction, the doc's chunks and their vectors are replaced, its pages that
    /// need OCR replace its queued OCR pages, the doc is marked indexed, and one version row
    /// is added. A shape mismatch writes nothing.
    pub fn replace_chunks(
        &self,
        doc: DocId,
        state: &FileState,
        pages: &[PageInfo],
        chunks: &[Chunk],
        embeddings: &[Vec<f32>],
    ) -> Result<(), StorageError> {
        if !shape_ok(chunks, embeddings) {
            return Err(StorageError::EmbeddingShape);
        }
        let (size, mtime, now) = (size_sql(state.stat.size), state.stat.mtime_ns, now());
        self.write(|c| {
            let tx = c.transaction()?;
            tx.execute("DELETE FROM chunks WHERE doc_id = ?1", [doc.0])?;
            tx.execute("DELETE FROM doc_terms WHERE doc_id = ?1", [doc.0])?;
            tx.execute("DELETE FROM doc_refs WHERE doc_id = ?1", [doc.0])?;
            insert_chunks(&tx, doc, chunks, embeddings)?;
            tx.execute(
                "UPDATE documents SET sha256 = ?2, size = ?3, mtime = ?4, status = 'indexed',
                        error_code = NULL, indexed_at = ?5, needs_ocr = ?6, has_tables = ?7,
                        page_count = ?8
                 WHERE id = ?1",
                params![
                    doc.0,
                    &state.sha256[..],
                    size,
                    mtime,
                    now,
                    pages.iter().any(|p| p.needs_ocr),
                    pages.iter().any(|p| p.has_tables),
                    sql_int(pages.len()),
                ],
            )?;
            tx.execute("DELETE FROM ocr_pages WHERE doc_id = ?1", [doc.0])?;
            tx.execute(FORGET_DOC_SKIP, [doc.0])?;
            let mut queue = tx.prepare("INSERT INTO ocr_pages(doc_id, page) VALUES (?1, ?2)")?;
            for p in pages.iter().filter(|p| p.needs_ocr) {
                queue.execute(params![doc.0, p.number])?;
            }
            drop(queue);
            tx.execute(
                "INSERT INTO doc_versions(doc_id, sha256, size, mtime, seen_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![doc.0, &state.sha256[..], size, mtime, now],
            )?;
            tx.commit()
        })
    }

    /// Records the file's identity; writes nothing when it is already stored.
    pub fn set_file_id(&self, doc: DocId, id: Option<FileId>) -> Result<(), StorageError> {
        let (volume, file) = file_id_sql(id);
        self.write(|c| {
            c.execute(
                "UPDATE documents SET file_volume = ?2, file_index = ?3
                 WHERE id = ?1 AND (file_volume IS NOT ?2 OR file_index IS NOT ?3)",
                params![doc.0, volume, file],
            )
        })?;
        Ok(())
    }

    /// Indexed documents with extension `ext` whose identity is `id` or, failing that, whose
    /// content is `sha256`; identity matches first. The caller checks that their file is gone.
    pub fn move_candidates(
        &self,
        id: Option<FileId>,
        sha256: &[u8; 32],
        ext: &str,
    ) -> Result<Vec<MoveCandidate>, StorageError> {
        let (volume, file) = file_id_sql(id);
        self.read(|c| {
            let mut stmt = c.prepare(
                "SELECT d.id, d.folder_id, f.path, d.rel_path, d.sha256 FROM documents d
                 JOIN folders f ON f.id = d.folder_id
                 WHERE d.ext = ?4 AND d.sha256 IS NOT NULL
                   AND ((d.file_volume = ?1 AND d.file_index = ?2) OR d.sha256 = ?3)
                 ORDER BY (d.file_volume = ?1 AND d.file_index = ?2) DESC, d.id",
            )?;
            let rows = stmt.query_map(params![volume, file, &sha256[..], ext], |r| {
                Ok(MoveCandidate {
                    doc_id: DocId(r.get(0)?),
                    folder_id: r.get(1)?,
                    root: r.get(2)?,
                    rel_path: r.get(3)?,
                    sha256: r.get::<_, Vec<u8>>(4)?.try_into().unwrap_or([0; 32]),
                })
            })?;
            rows.collect()
        })
    }

    /// Moves the candidate's document to `rel_path` in `folder_id`, keeping its chunks and
    /// vectors: one transaction rewrites each chunk's keyword title for the new name and adds a
    /// version row marked moved. False, writing nothing, when the document is no longer where
    /// the candidate found it.
    // shortcut: analyzes every chunk under the writer lock (contentless FTS rows are rewritten
    // whole); analyze outside the transaction if large moves stall commits.
    pub fn relink_document(
        &self,
        from: &MoveCandidate,
        folder_id: i64,
        rel_path: &str,
        id: Option<FileId>,
    ) -> Result<bool, StorageError> {
        let (volume, file) = file_id_sql(id);
        let doc = from.doc_id;
        self.write(|c| {
            let tx = c.transaction()?;
            let moved = tx.execute(
                "UPDATE documents SET folder_id = ?2, rel_path = ?3, file_volume = ?4,
                        file_index = ?5
                 WHERE id = ?1 AND folder_id = ?6 AND rel_path = ?7",
                params![
                    doc.0,
                    folder_id,
                    rel_path,
                    volume,
                    file,
                    from.folder_id,
                    from.rel_path
                ],
            )?;
            if moved == 0 {
                return Ok(false);
            }
            tx.execute(FORGET_DOC_SKIP, [doc.0])?;
            let file_name = rel_path.rsplit('/').next().unwrap_or_default();
            tx.execute(
                "UPDATE doc_refs SET name_key = ?2 WHERE doc_id = ?1",
                params![doc.0, super::references::name_key(file_name)],
            )?;
            let chunks: Vec<(i64, Option<String>, String)> = tx
                .prepare("SELECT id, section_path, text FROM chunks WHERE doc_id = ?1")?
                .query_map([doc.0], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<rusqlite::Result<_>>()?;
            // A chunk whose title changed keeps old-name vectors until the queue embeds it again.
            let mut stale = tx.prepare("UPDATE chunks SET stale_vector = 1 WHERE id = ?1")?;
            for (chunk, section, text) in &chunks {
                let title = crate::ingest::chunker::title(rel_path, section.as_deref());
                if title != crate::ingest::chunker::title(&from.rel_path, section.as_deref()) {
                    stale.execute([chunk])?;
                }
                index_keywords(&tx, *chunk, &title, text)?;
            }
            drop(stale);
            tx.execute(
                "INSERT INTO doc_versions(doc_id, sha256, size, mtime, seen_at, moved)
                 SELECT id, sha256, size, mtime, ?2, 1 FROM documents
                 WHERE id = ?1 AND sha256 IS NOT NULL",
                params![doc.0, now()],
            )?;
            tx.commit()?;
            Ok(true)
        })
    }

    /// Up to `limit` chunks of one moved document whose vectors still carry its old name.
    pub fn stale_vectors(&self, limit: usize) -> Result<Option<StaleVectors>, StorageError> {
        self.read(|c| {
            let Some((doc, folder_id, rel_path)) = c
                .query_row(
                    "SELECT d.id, d.folder_id, d.rel_path FROM chunks c
                     JOIN documents d ON d.id = c.doc_id
                     WHERE c.stale_vector = 1 LIMIT 1",
                    [],
                    |r| Ok((DocId(r.get(0)?), r.get(1)?, r.get::<_, String>(2)?)),
                )
                .optional()?
            else {
                return Ok(None);
            };
            let chunks = c
                .prepare(
                    "SELECT id, section_path, text FROM chunks
                     WHERE doc_id = ?1 AND stale_vector = 1 LIMIT ?2",
                )?
                .query_map(params![doc.0, sql_int(limit)], |r| {
                    Ok(StaleChunk {
                        id: ChunkId(r.get(0)?),
                        section_path: r.get(1)?,
                        text: r.get(2)?,
                    })
                })?
                .collect::<rusqlite::Result<_>>()?;
            Ok(Some(StaleVectors {
                doc_id: doc,
                folder_id,
                rel_path,
                chunks,
            }))
        })
    }

    /// Stores `embeddings` for the batch's chunks, the ones still stale with the same text, and
    /// rewrites their keyword rows, which migration 0017 left with a title in NFD.
    /// False, writing nothing, when the document moved again since the batch was read.
    pub fn refresh_vectors(
        &self,
        batch: &StaleVectors,
        embeddings: &[Vec<f32>],
    ) -> Result<bool, StorageError> {
        if embeddings.len() != batch.chunks.len() {
            return Err(StorageError::EmbeddingShape);
        }
        self.write(|c| {
            let tx = c.transaction()?;
            let here = tx
                .query_row(
                    "SELECT 1 FROM documents WHERE id = ?1 AND folder_id = ?2 AND rel_path = ?3",
                    params![batch.doc_id.0, batch.folder_id, batch.rel_path],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            if !here {
                return Ok(false);
            }
            // A reindex in the meantime replaced the chunks, and a reused id holds other text.
            let mut fresh = tx.prepare(
                "UPDATE chunks SET stale_vector = 0
                 WHERE id = ?1 AND doc_id = ?2 AND stale_vector = 1 AND text = ?3",
            )?;
            let mut delete = tx.prepare("DELETE FROM vec_chunks WHERE chunk_id = ?1")?;
            let mut insert =
                tx.prepare("INSERT INTO vec_chunks(chunk_id, embedding) VALUES (?1, ?2)")?;
            for (ch, e) in batch.chunks.iter().zip(embeddings) {
                if fresh.execute(params![ch.id.0, batch.doc_id.0, ch.text])? == 1 {
                    delete.execute([ch.id.0])?;
                    insert.execute(params![ch.id.0, to_blob(e)])?;
                    let title =
                        crate::ingest::chunker::title(&batch.rel_path, ch.section_path.as_deref());
                    index_keywords(&tx, ch.id.0, &title, &ch.text)?;
                }
            }
            drop((fresh, delete, insert));
            // The profile's mean vector is made again from the new ones (doc_terms.rs).
            tx.execute("DELETE FROM doc_terms WHERE doc_id = ?1", [batch.doc_id.0])?;
            tx.commit()?;
            Ok(true)
        })
    }

    /// Writes the bigrams of up to `limit` chunks indexed before migration 0018, newest first, and
    /// returns how many. 0: none are left. An interrupted run goes on from its last commit.
    pub fn backfill_grams(&self, limit: usize) -> Result<usize, StorageError> {
        let upto = |c: &rusqlite::Connection| {
            c.query_row("SELECT upto FROM grams_backfill", [], |r| {
                r.get::<_, i64>(0)
            })
        };
        // The finished state, every launch but the first, takes no writer lock.
        if self.read(upto)? == 0 {
            return Ok(0);
        }
        self.write(|c| {
            let tx = c.transaction()?;
            let chunks: Vec<(i64, String, Option<String>, String)> = tx
                .prepare(
                    "SELECT c.id, d.rel_path, c.section_path, c.text FROM chunks c
                     JOIN documents d ON d.id = c.doc_id
                     WHERE c.id <= (SELECT upto FROM grams_backfill) ORDER BY c.id DESC LIMIT ?1",
                )?
                .query_map([sql_int(limit)], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })?
                .collect::<rusqlite::Result<_>>()?;
            for (id, rel_path, section, text) in &chunks {
                let title = crate::ingest::chunker::title(rel_path, section.as_deref());
                index_grams(&tx, *id, &title, text)?;
            }
            tx.execute(
                "UPDATE grams_backfill SET upto = ?1",
                [chunks.last().map_or(0, |c| c.0 - 1)],
            )?;
            tx.commit()?;
            Ok(chunks.len())
        })
    }

    /// Registers `path` as an active folder, or reactivates it. Returns its id.
    pub fn upsert_folder(&self, path: &str, label: &str) -> Result<i64, StorageError> {
        self.write(|c| {
            c.query_row(
                "INSERT INTO folders(path, label, added_at, status) VALUES (?1, ?2, ?3, 'active')
                 ON CONFLICT(path) DO UPDATE SET status = 'active' RETURNING id",
                params![path, label, now()],
                |r| r.get(0),
            )
        })
    }

    /// The document's chunks, in order.
    pub fn chunk_ids(&self, doc: DocId) -> Result<Vec<ChunkId>, StorageError> {
        self.read(|c| {
            c.prepare_cached("SELECT id FROM chunks WHERE doc_id = ?1 ORDER BY chunk_index")?
                .query_map([doc.0], |r| Ok(ChunkId(r.get(0)?)))?
                .collect()
        })
    }

    /// Where the document holding `chunk` lives; `None` when the chunk is gone.
    pub fn chunk_file(&self, chunk: ChunkId) -> Result<Option<DocFile>, StorageError> {
        self.doc_file("JOIN chunks c ON c.doc_id = d.id WHERE c.id = ?1", chunk.0)
    }

    /// The viewer's view of `chunk`; `None` when the chunk is gone.
    pub fn chunk_source(&self, chunk: ChunkId) -> Result<Option<ChunkSource>, StorageError> {
        self.read(|c| {
            c.query_row(
                "SELECT d.folder_id, f.path, d.rel_path, f.enabled, d.mtime, d.ext, c.page,
                        c.section_path, c.start_offset, c.end_offset, c.bbox_json, c.text,
                        (SELECT v.sha256 FROM doc_versions v WHERE v.doc_id = d.id
                         ORDER BY v.id DESC LIMIT 1), d.id
                 FROM chunks c
                 JOIN documents d ON d.id = c.doc_id
                 JOIN folders f ON f.id = d.folder_id
                 WHERE c.id = ?1",
                [chunk.0],
                |r| {
                    let bbox: Option<String> = r.get(10)?;
                    let sha: Option<Vec<u8>> = r.get(12)?;
                    Ok(ChunkSource {
                        doc_id: r.get(13)?,
                        file: DocFile {
                            folder_id: r.get(0)?,
                            root: r.get(1)?,
                            rel_path: r.get(2)?,
                            enabled: r.get(3)?,
                            mtime: r.get(4)?,
                        },
                        ext: r.get(5)?,
                        page: r.get(6)?,
                        section_path: r.get(7)?,
                        start_offset: r.get(8)?,
                        end_offset: r.get(9)?,
                        rects: bbox
                            .and_then(|b| serde_json::from_str(&b).ok())
                            .unwrap_or_default(),
                        text: r.get(11)?,
                        sha256: sha.and_then(|s| s.try_into().ok()),
                    })
                },
            )
            .optional()
        })
    }

    /// Where `doc` lives; `None` when the document is gone.
    pub fn document_file(&self, doc: DocId) -> Result<Option<DocFile>, StorageError> {
        self.doc_file("WHERE d.id = ?1", doc.0)
    }

    fn doc_file(&self, tail: &str, id: i64) -> Result<Option<DocFile>, StorageError> {
        self.read(|c| {
            c.query_row(
                &format!(
                    "SELECT d.folder_id, f.path, d.rel_path, f.enabled, d.mtime FROM documents d
                     JOIN folders f ON f.id = d.folder_id {tail}"
                ),
                [id],
                |r| {
                    Ok(DocFile {
                        folder_id: r.get(0)?,
                        root: r.get(1)?,
                        rel_path: r.get(2)?,
                        enabled: r.get(3)?,
                        mtime: r.get(4)?,
                    })
                },
            )
            .optional()
        })
    }

    /// Also drops the file's skip row: it was read, so it is listed as failed instead.
    pub fn mark_error(&self, doc: DocId, reason: FailReason) -> Result<(), StorageError> {
        self.mark_failed(doc, reason, None)
    }

    /// Like `mark_error`, and keeps the stat the file failed at, so a rescan tries it again only
    /// once the file changes (`failed_stat`).
    pub fn mark_failed(
        &self,
        doc: DocId,
        reason: FailReason,
        stat: Option<FileStat>,
    ) -> Result<(), StorageError> {
        self.write(|c| {
            let tx = c.transaction()?;
            tx.execute(
                "UPDATE documents SET status = 'error', error_code = ?2 WHERE id = ?1",
                params![doc.0, reason.as_str()],
            )?;
            if let Some(s) = stat {
                tx.execute(
                    "UPDATE documents SET size = ?2, mtime = ?3 WHERE id = ?1",
                    params![doc.0, i64::try_from(s.size).unwrap_or(-1), s.mtime_ns],
                )?;
            }
            tx.execute(FORGET_DOC_SKIP, [doc.0])?;
            tx.commit()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::db::tests::temp_db;

    /// An indexed document with `pages` pages and `queued` pages in the OCR queue.
    fn doc(
        db: &Db,
        folder: i64,
        mtime: i64,
        has_tables: bool,
        pages: u32,
        queued: &[u32],
    ) -> DocId {
        db.write(|c| {
            c.execute(
                "INSERT INTO documents(folder_id, rel_path, ext, sha256, mtime, status, has_tables,
                                       page_count)
                 VALUES (?1, 'd' || ?2 || '-' || ?3 || '.pdf', 'pdf', zeroblob(32), ?2, 'indexed',
                         ?4, ?3)",
                params![folder, mtime, pages, has_tables],
            )?;
            let id = c.last_insert_rowid();
            for p in queued {
                c.execute(
                    "INSERT INTO ocr_pages(doc_id, page) VALUES (?1, ?2)",
                    params![id, p],
                )?;
            }
            Ok(DocId(id))
        })
        .unwrap()
    }

    fn folder(db: &Db, path: &str) -> i64 {
        db.upsert_folder(path, "f").unwrap()
    }

    #[test]
    fn ocr_queue_runs_recent_then_tables_then_shorter_documents() {
        let (_dir, db) = temp_db();
        let f = folder(&db, "/root");
        let tables = doc(&db, f, 1, true, 9, &[2, 1]);
        let small = doc(&db, f, 1, false, 2, &[1]);
        let big = doc(&db, f, 2, false, 9, &[1]);
        let recent = doc(&db, f, 100, false, 50, &[3]);
        let off = folder(&db, "/off");
        doc(&db, off, 200, true, 1, &[1]);
        db.set_folder_enabled(off, false).unwrap();
        let unindexed = doc(&db, f, 300, true, 1, &[1]);
        db.write(|c| {
            c.execute(
                "UPDATE documents SET sha256 = NULL WHERE id = ?1",
                [unindexed.0],
            )
        })
        .unwrap();

        let order: Vec<(DocId, u32)> = db
            .next_ocr_pages(10, 50)
            .unwrap()
            .iter()
            .map(|p| (p.doc_id, p.page))
            .collect();
        assert_eq!(
            order,
            [(recent, 3), (tables, 1), (tables, 2), (small, 1), (big, 1)]
        );
        assert_eq!(db.next_ocr_pages(1, 50).unwrap().len(), 1);
        assert_eq!(db.count_ocr_pages().unwrap(), 5);
    }

    #[test]
    fn a_stale_ocr_page_writes_nothing() {
        let (_dir, db) = temp_db();
        let f = folder(&db, "/root");
        doc(&db, f, 1, false, 1, &[1]);
        let mut page = db.next_ocr_pages(1, 0).unwrap()[0];
        page.sha256[0] = 1;
        assert!(!db.finish_ocr_page(&page, &[], &[], true).unwrap());
        page.sha256[0] = 0;
        assert!(db.finish_ocr_page(&page, &[], &[], true).unwrap());
        assert!(db.next_ocr_pages(1, 0).unwrap().is_empty());
        assert!(!db.finish_ocr_page(&page, &[], &[], true).unwrap());
        let flags: (bool, bool) = db
            .read(|c| {
                c.query_row("SELECT has_tables, needs_ocr FROM documents", [], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
            })
            .unwrap();
        assert_eq!(flags, (true, false));
    }

    #[test]
    fn a_deleted_chunk_id_is_never_given_to_new_text() {
        use crate::storage::vector_store::DIM;
        let (_dir, db) = temp_db();
        let f = folder(&db, "/root");
        let id = doc(&db, f, 1, false, 1, &[]);
        let chunk = |text: &str| Chunk {
            doc_id: id,
            chunk_index: 0,
            page: None,
            section_path: None,
            start_offset: 0,
            end_offset: text.chars().count() as u32,
            bbox: None,
            text: text.into(),
            sha256: [0; 32],
        };
        // A reindex of the last file written: its rows go, and new text comes in their place.
        let write = |text: &str| -> i64 {
            db.write(|c| {
                let tx = c.transaction()?;
                tx.execute("DELETE FROM chunks WHERE doc_id = ?1", [id.0])?;
                insert_chunks(&tx, id, &[chunk(text)], &[vec![0.0; DIM]])?;
                let new = tx.last_insert_rowid();
                tx.commit()?;
                Ok(new)
            })
            .unwrap()
        };
        let old = write("old text");
        let new = write("new text");
        assert!(
            new > old,
            "the reindexed text took id {new}, the old text had {old}"
        );
    }

    #[test]
    fn an_ocr_page_goes_between_its_neighbours() {
        use crate::storage::vector_store::DIM;
        let (_dir, db) = temp_db();
        let f = folder(&db, "/root");
        let id = doc(&db, f, 1, false, 3, &[2]);
        let chunk = |i: u32, page: u32, start: u32, text: &str| Chunk {
            doc_id: id,
            chunk_index: i,
            page: Some(page),
            section_path: None,
            start_offset: start,
            end_offset: start + text.chars().count() as u32,
            bbox: None,
            text: text.into(),
            sha256: [0; 32],
        };
        // Text layers of pages 1 and 3, as `replace_chunks` would have written them.
        db.write(|c| {
            let tx = c.transaction()?;
            let layer = [chunk(0, 1, 0, "first page"), chunk(1, 3, 11, "third page")];
            insert_chunks(&tx, id, &layer, &[vec![0.0; DIM], vec![0.0; DIM]])?;
            tx.commit()
        })
        .unwrap();
        let page = db.next_ocr_pages(1, 0).unwrap()[0];
        let ocr = [chunk(0, 2, 0, "second page, read by OCR")];
        assert!(db
            .finish_ocr_page(&page, &ocr, &[vec![0.0; DIM]], false)
            .unwrap());

        let rows: Vec<(u32, u32, u32, u32)> = db
            .read(|c| {
                c.prepare(
                    "SELECT chunk_index, page, start_offset, end_offset FROM chunks
                     ORDER BY chunk_index",
                )?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect()
            })
            .unwrap();
        assert_eq!(rows, [(0, 1, 0, 10), (1, 2, 11, 35), (2, 3, 36, 46)]);
    }

    #[test]
    fn a_layout_change_resets_only_documents_with_tables() {
        let (_dir, db) = temp_db();
        assert!(!db.sync_layout_version(1).unwrap());
        let f = folder(&db, "/root");
        let tables = doc(&db, f, 1, true, 1, &[]);
        let plain = doc(&db, f, 2, false, 1, &[]);
        assert!(!db.sync_layout_version(1).unwrap());
        assert!(db.sync_layout_version(2).unwrap());
        let reset = |d: DocId| -> bool {
            db.read(|c| {
                c.query_row(
                    "SELECT sha256 IS NULL FROM documents WHERE id = ?1",
                    [d.0],
                    |r| r.get(0),
                )
            })
            .unwrap()
        };
        assert!(reset(tables) && !reset(plain));
        assert!(!db.sync_layout_version(2).unwrap());
    }

    #[test]
    fn another_page_reader_resets_pdfs_and_images_only() {
        let (_dir, db) = temp_db();
        assert!(
            !db.sync_page_reader("system").unwrap(),
            "the first call records"
        );
        let f = folder(&db, "/root");
        let pdf = doc(&db, f, 1, false, 1, &[]);
        let text = doc(&db, f, 2, false, 1, &[]);
        db.write(|c| c.execute("UPDATE documents SET ext = 'md' WHERE id = ?1", [text.0]))
            .unwrap();
        let reset = |d: DocId| -> bool {
            db.read(|c| {
                c.query_row(
                    "SELECT sha256 IS NULL FROM documents WHERE id = ?1",
                    [d.0],
                    |r| r.get(0),
                )
            })
            .unwrap()
        };
        assert!(!db.sync_page_reader("system").unwrap());
        assert!(!reset(pdf));
        assert!(db.sync_page_reader("Qwen3-VL-2B-Instruct").unwrap());
        assert!(reset(pdf) && !reset(text));
        assert!(!db.sync_page_reader("Qwen3-VL-2B-Instruct").unwrap());
    }

    #[test]
    fn chunk_file_finds_the_folder_and_relative_path() {
        let (_dir, db) = temp_db();
        let chunk = db
            .write(|c| {
                c.execute(
                    "INSERT INTO folders(path, added_at, status) VALUES ('/root', 0, 'active')",
                    [],
                )?;
                c.execute(
                    "INSERT INTO documents(folder_id, rel_path, ext, status)
                     VALUES (last_insert_rowid(), 'sub/a.txt', 'txt', 'indexed')",
                    [],
                )?;
                c.execute(
                    "INSERT INTO chunks(doc_id, chunk_index, start_offset, end_offset, text)
                     VALUES (last_insert_rowid(), 0, 0, 1, 'x')",
                    [],
                )?;
                Ok(ChunkId(c.last_insert_rowid()))
            })
            .unwrap();

        let file = db.chunk_file(chunk).unwrap().unwrap();
        assert_eq!(
            (file.root.as_str(), file.rel_path.as_str(), file.enabled),
            ("/root", "sub/a.txt", true)
        );
        assert_eq!(db.chunk_file(ChunkId(chunk.0 + 1)).unwrap(), None);
        db.set_folder_enabled(file.folder_id, false).unwrap();
        let doc = DocId(
            db.read(|c| c.query_row("SELECT id FROM documents", [], |r| r.get(0)))
                .unwrap(),
        );
        assert_eq!(
            db.document_file(doc).unwrap().map(|f| f.enabled),
            Some(false)
        );
    }

    #[test]
    fn failed_documents_list_their_reason_and_folder_counts_skipped() {
        let (_dir, db) = temp_db();
        let folder = db.upsert_folder("/root", "root").unwrap();
        let doc = |rel: &str| db.insert_pending_document(folder, rel, "pdf").unwrap();
        let (b, a, ok) = (doc("b.pdf"), doc("a.pdf"), doc("c.pdf"));
        db.mark_error(b, FailReason::OcrFailed).unwrap();
        db.mark_error(a, FailReason::Encrypted).unwrap();
        // A code from before the reasons were split, or an unknown one, reads as parse_failed.
        db.write(|c| {
            c.execute(
                "UPDATE documents SET status = 'error', error_code = 'old' WHERE id = ?1",
                [ok.0],
            )
        })
        .unwrap();
        let skips: Vec<_> = ["x.bin", "y.bin", "z.bin", "w.tmp"]
            .map(|f| (f.to_owned(), SkipReason::Unsupported))
            .into();
        db.record_skipped(folder, &skips, true).unwrap();

        let reasons: Vec<_> = db
            .failed_documents(folder)
            .unwrap()
            .into_iter()
            .map(|f| (f.rel_path, f.reason))
            .collect();
        assert_eq!(
            reasons,
            [
                ("a.pdf".to_owned(), FailReason::Encrypted),
                ("b.pdf".to_owned(), FailReason::OcrFailed),
                ("c.pdf".to_owned(), FailReason::ParseFailed),
            ]
        );
        let info = db.folder(folder).unwrap().unwrap();
        assert_eq!(
            (info.documents, info.failed, info.skipped, info.enabled),
            (3, 3, 4, true)
        );
    }

    #[test]
    fn skipped_files_are_counted_listed_and_cleared() {
        use SkipReason::*;
        let (_dir, db) = temp_db();
        let folder = db.upsert_folder("/root", "root").unwrap();
        let other = db.upsert_folder("/other", "other").unwrap();
        let rows = |v: &[(&str, SkipReason)]| -> Vec<(String, SkipReason)> {
            v.iter().map(|(p, r)| ((*p).to_owned(), *r)).collect()
        };
        db.record_skipped(
            folder,
            &rows(&[
                ("a.bin", Unsupported),
                ("d/c.pdf", CloudOnly),
                ("d/b.pdf", CloudOnly),
                ("set/1.csv", MachineNamedSet),
                ("set/2.csv", MachineNamedSet),
                ("set/deep/3.csv", MachineNamedSet),
            ]),
            true,
        )
        .unwrap();
        db.record_skipped(other, &rows(&[("x.pdf", TooLarge)]), true)
            .unwrap();
        // An unknown code, from a newer version, counts as unsupported.
        db.write(|c| {
            c.execute(
                "INSERT INTO skipped_files VALUES (?1, 'new.x', 'future')",
                [folder],
            )
        })
        .unwrap();

        let counts = |f| -> Vec<(SkipReason, u32)> {
            db.folder_skips(f)
                .unwrap()
                .into_iter()
                .map(|s| (s.reason, s.count))
                .collect()
        };
        assert_eq!(
            counts(folder),
            [(MachineNamedSet, 3), (CloudOnly, 2), (Unsupported, 2)]
        );
        assert_eq!(db.folder(folder).unwrap().unwrap().skipped, 7);
        assert_eq!(
            db.skipped_files(folder, CloudOnly).unwrap(),
            ["d/b.pdf", "d/c.pdf"]
        );
        let mut dirs = db.dataset_dirs(folder).unwrap();
        dirs.sort();
        assert_eq!(dirs, ["set", "set/deep"]);

        // An incomplete scan only adds; a complete one replaces.
        db.record_skipped(folder, &rows(&[("a.bin", TooLarge)]), false)
            .unwrap();
        assert_eq!(db.folder(folder).unwrap().unwrap().skipped, 7);
        assert_eq!(db.skipped_files(folder, TooLarge).unwrap(), ["a.bin"]);

        // A gone directory takes the rows under it.
        db.forget_skipped(folder, "set").unwrap();
        db.forget_skipped(folder, "d/c.pdf").unwrap();
        assert_eq!(
            counts(folder),
            [(CloudOnly, 1), (TooLarge, 1), (Unsupported, 1)]
        );

        // Indexing or failing a file drops its row.
        let doc = db
            .insert_pending_document(folder, "d/b.pdf", "pdf")
            .unwrap();
        db.mark_error(doc, FailReason::Encrypted).unwrap();
        assert!(db.skipped_files(folder, CloudOnly).unwrap().is_empty());

        db.record_skipped(folder, &[], true).unwrap();
        assert!(db.folder_skips(folder).unwrap().is_empty());
        assert_eq!(counts(other), [(TooLarge, 1)]);
        db.set_folder_index_datasets(other, true).unwrap();
        assert!(db.folder(other).unwrap().unwrap().index_datasets);
    }

    #[test]
    fn only_a_crash_or_timeout_keeps_its_failed_stat_until_forgotten() {
        let (_d, db) = temp_db();
        let folder = db.upsert_folder("/root", "root").unwrap();
        let stat = FileStat {
            size: 9,
            mtime_ns: 42,
        };
        let crashed = db.insert_pending_document(folder, "a.pdf", "pdf").unwrap();
        let corrupt = db.insert_pending_document(folder, "b.pdf", "pdf").unwrap();
        db.mark_failed(crashed, FailReason::Crashed, Some(stat))
            .unwrap();
        db.mark_failed(corrupt, FailReason::Corrupted, Some(stat))
            .unwrap();
        assert_eq!(db.failed_stat(crashed).unwrap(), Some(stat));
        assert_eq!(db.failed_stat(corrupt).unwrap(), None);
        db.forget_failed_stat(crashed).unwrap();
        assert_eq!(db.failed_stat(crashed).unwrap(), None);
        assert_eq!(FailReason::parse(Some("timed_out")), FailReason::TimedOut);
    }
}
