-- SPDX-License-Identifier: GPL-3.0-or-later
-- v17. Text and titles are indexed in NFC (ADR-089). Hangul stored as separate jamo (NFD,
-- U+1100..U+11FF) gave no keyword terms.
-- A document with such text is read again: a NULL hash makes the next scan do that.
UPDATE documents SET sha256 = NULL WHERE id IN (
    SELECT doc_id FROM chunks
    WHERE text GLOB '*[ᄀ-ᇿ]*' OR section_path GLOB '*[ᄀ-ᇿ]*'
);

-- A document with only such a file name keeps its text; the queue embeds its chunks again and
-- rewrites their keyword rows. The rtrim strips the file name, so a folder's name does not count.
CREATE TEMP TABLE nfd_names AS
    SELECT id FROM documents
    WHERE substr(rel_path, length(rtrim(rel_path, replace(rel_path, '/', ''))) + 1)
        GLOB '*[ᄀ-ᇿ]*';
UPDATE chunks SET stale_vector = 1 WHERE doc_id IN (SELECT id FROM nfd_names);
-- The background refresh writes the row again, with name_key in NFC.
DELETE FROM doc_refs WHERE doc_id IN (SELECT id FROM nfd_names);
DROP TABLE nfd_names;
