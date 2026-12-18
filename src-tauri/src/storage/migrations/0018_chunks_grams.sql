-- SPDX-License-Identifier: GPL-3.0-or-later
-- v18. Character bigrams of the Hangul words, beside the morphemes of chunks_terms (ADR-090): a
-- phrase of a word's bigrams finds that word inside a longer one, however the dictionary split it.
-- Contentless like chunks_terms; insert_chunks writes the rows and chunks_ad removes them.
CREATE VIRTUAL TABLE chunks_grams USING fts5(
    title,
    grams,
    content='',
    contentless_delete=1,
    tokenize='unicode61 remove_diacritics 2'
);

DROP TRIGGER chunks_ad;
CREATE TRIGGER chunks_ad AFTER DELETE ON chunks BEGIN
    INSERT INTO chunks_fts(chunks_fts, rowid, text) VALUES ('delete', old.id, old.text);
    DELETE FROM vec_chunks WHERE chunk_id = old.id;
    DELETE FROM chunks_terms WHERE rowid = old.id;
    DELETE FROM chunks_grams WHERE rowid = old.id;
END;

-- Chunks up to this id still wait for their bigrams; the background backfill counts it down to 0.
CREATE TABLE grams_backfill (upto INTEGER NOT NULL) STRICT;
INSERT INTO grams_backfill(upto) SELECT COALESCE(MAX(id), 0) FROM chunks;
