-- SPDX-License-Identifier: GPL-3.0-or-later
-- v11. Files a folder's scan did not read, one row each with its SkipReason (documents.rs), so
-- Settings › Folders can say how many and why. The count replaces folders.skipped. A complete
-- scan rewrites a folder's rows; indexing a file deletes its row.
CREATE TABLE skipped_files (
    folder_id INTEGER NOT NULL REFERENCES folders(id) ON DELETE CASCADE,
    rel_path TEXT NOT NULL,
    reason TEXT NOT NULL,
    PRIMARY KEY (folder_id, rel_path)
) STRICT, WITHOUT ROWID;

-- 1 turns the machine-named dataset rule (ingest/dataset.rs) off for the folder.
ALTER TABLE folders ADD COLUMN index_datasets INTEGER NOT NULL DEFAULT 0;
ALTER TABLE folders DROP COLUMN skipped;
