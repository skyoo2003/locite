-- SPDX-License-Identifier: GPL-3.0-or-later
-- v22. Open history (ADR-124): when each document was last opened from the app.
CREATE TABLE doc_opens (
    doc_id INTEGER PRIMARY KEY REFERENCES documents(id) ON DELETE CASCADE,
    -- Unix seconds.
    opened_at INTEGER NOT NULL,
    -- The indexed content hash when opened.
    sha256 BLOB
) STRICT;
CREATE INDEX doc_opens_opened_at ON doc_opens(opened_at);
