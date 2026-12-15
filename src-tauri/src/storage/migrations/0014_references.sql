-- SPDX-License-Identifier: GPL-3.0-or-later
-- v14. Reference edges: a passage that names an article, annex, table, defined term, or another
-- indexed file. Edges keep the target as a key and resolve at query time, so a file indexed later
-- or a name that becomes ambiguous needs no maintenance. replace_chunks, finish_ocr_page, and
-- upsert_document_chunks delete the doc_refs row with the chunks; a background refresh rebuilds it.
CREATE TABLE doc_refs (
    doc_id INTEGER PRIMARY KEY REFERENCES documents(id) ON DELETE CASCADE,
    -- REFS_VERSION the rows were extracted with.
    version INTEGER NOT NULL,
    -- name_key(file name); rewritten by relink.
    name_key TEXT NOT NULL
) STRICT;
CREATE INDEX doc_refs_name ON doc_refs(name_key);

-- One row per distinct section or numbered line a key lands on.
CREATE TABLE ref_anchors (
    chunk_id INTEGER NOT NULL REFERENCES chunks(id) ON DELETE CASCADE,
    doc_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    key TEXT NOT NULL
) STRICT;
CREATE INDEX ref_anchors_key ON ref_anchors(doc_id, key);

-- The edges: a chunk names a key.
CREATE TABLE chunk_refs (
    chunk_id INTEGER NOT NULL REFERENCES chunks(id) ON DELETE CASCADE,
    doc_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('file', 'section', 'term', 'table_figure')),
    key TEXT NOT NULL,
    -- name_key of another document; NULL = the same document.
    scope TEXT,
    -- Char offsets of the matched text in the chunk text.
    start_offset INTEGER NOT NULL,
    end_offset INTEGER NOT NULL
) STRICT;
CREATE INDEX chunk_refs_chunk ON chunk_refs(chunk_id);
