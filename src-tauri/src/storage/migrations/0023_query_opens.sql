-- SPDX-License-Identifier: GPL-3.0-or-later
-- v23. Search history (ADR-125): which documents were opened from which search, only while the
-- user keeps `query_history` on. The one place a query is stored.
CREATE TABLE query_opens (
    -- As `open_history::normalize` writes it.
    query TEXT NOT NULL,
    doc_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    -- Unix seconds.
    opened_at INTEGER NOT NULL,
    PRIMARY KEY (query, doc_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX query_opens_doc_id ON query_opens(doc_id);
CREATE INDEX query_opens_opened_at ON query_opens(opened_at);
