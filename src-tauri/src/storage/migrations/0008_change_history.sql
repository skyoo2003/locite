-- SPDX-License-Identifier: GPL-3.0-or-later
-- v8. Change history: deletions and named snapshots. No document content: a deleted document
-- keeps only a hash of its relative path and its last content hash, which pair a re-created or
-- renamed file with the row it replaces (storage/history.rs).
CREATE TABLE deleted_docs (
    id INTEGER PRIMARY KEY,
    -- documents.id may be reused after a delete, so it is not this table's key.
    doc_id INTEGER NOT NULL,
    folder_id INTEGER NOT NULL REFERENCES folders(id) ON DELETE CASCADE,
    rel_path_hash BLOB NOT NULL,
    sha256 BLOB,
    deleted_at INTEGER NOT NULL
) STRICT;
CREATE INDEX deleted_docs_deleted_at ON deleted_docs(deleted_at);

CREATE TABLE snapshots (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE,
    created_at INTEGER NOT NULL
) STRICT;

CREATE INDEX doc_versions_seen_at ON doc_versions(seen_at);
