-- SPDX-License-Identifier: GPL-3.0-or-later
-- v24. Favorites (ADR-126): the documents the user marked.
CREATE TABLE doc_favorites (
    doc_id INTEGER PRIMARY KEY REFERENCES documents(id) ON DELETE CASCADE,
    -- Unix seconds.
    added_at INTEGER NOT NULL
) STRICT;
