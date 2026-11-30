-- v4. Keyword index over analyzer terms (storage/analyzer.rs): Korean words index as their
-- content morphemes, so "계약서" finds "계약서를". Contentless, so chunk text is not stored twice;
-- insert_chunks writes the terms and the chunks_ad trigger removes them. chunks_fts stays for
-- quoted-phrase filters, which need the words as written.

CREATE VIRTUAL TABLE chunks_terms USING fts5(
    title,
    terms,
    content='',
    contentless_delete=1,
    tokenize='unicode61 remove_diacritics 2'
);

DROP TRIGGER chunks_ad;
CREATE TRIGGER chunks_ad AFTER DELETE ON chunks BEGIN
    INSERT INTO chunks_fts(chunks_fts, rowid, text) VALUES ('delete', old.id, old.text);
    DELETE FROM vec_chunks WHERE chunk_id = old.id;
    DELETE FROM chunks_terms WHERE rowid = old.id;
END;

-- Empty until each document is indexed again; a NULL hash makes the next scan do that.
UPDATE documents SET sha256 = NULL;
