-- SPDX-License-Identifier: GPL-3.0-or-later
-- v10. Related documents (ADR-055): one profile row per document, written when its chunks are
-- and backfilled in the background for documents indexed before this version. replace_chunks
-- and finish_ocr_page delete the row with the chunks it was computed from, so it is missing,
-- never stale.
CREATE TABLE doc_terms (
    doc_id INTEGER PRIMARY KEY REFERENCES documents(id) ON DELETE CASCADE,
    -- JSON [[term, shown], ...]: the top 20 analyzer terms by TF-IDF, best first.
    terms TEXT NOT NULL,
    -- Chunk count (count(*) FROM chunks) the IDF was computed against.
    corpus INTEGER NOT NULL,
    -- Mean of the document's chunk vectors, DIM f32 little-endian; NULL with no chunks.
    embedding BLOB
) STRICT;

-- Chunk-level document frequency of each keyword-index term, read by doc_terms.rs.
CREATE VIRTUAL TABLE chunks_terms_vocab USING fts5vocab(chunks_terms, row);
