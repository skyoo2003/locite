-- SPDX-License-Identifier: GPL-3.0-or-later
-- v12. Moves keep their document (ADR-059). A file's identity, (dev, ino) on Unix, stored as two
-- bit-cast integers and filled on each file's next index, so no reindex is forced. A new path
-- whose identity or content matches a document whose file is gone takes over that document.
ALTER TABLE documents ADD COLUMN file_volume INTEGER;
ALTER TABLE documents ADD COLUMN file_index INTEGER;
CREATE INDEX documents_file_id ON documents(file_volume, file_index) WHERE file_index IS NOT NULL;
CREATE INDEX documents_sha256 ON documents(sha256) WHERE sha256 IS NOT NULL;

-- 1 on the version row a move adds, so change history lists it as a move.
ALTER TABLE doc_versions ADD COLUMN moved INTEGER NOT NULL DEFAULT 0;
