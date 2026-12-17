-- SPDX-License-Identifier: GPL-3.0-or-later
-- v16. A chunk id is never given out twice, so an id a window still holds (a search hit, an export
-- mark, a citation) names its own passage or none. A plain INTEGER PRIMARY KEY takes max(id) + 1,
-- which hands the ids of the last rows deleted (a reindexed file, a removed folder) to new text.
CREATE TABLE chunk_ids (next INTEGER NOT NULL) STRICT;
INSERT INTO chunk_ids(next) SELECT COALESCE(MAX(id), 0) + 1 FROM chunks;
CREATE TRIGGER chunk_ids_ai AFTER INSERT ON chunks BEGIN
    UPDATE chunk_ids SET next = MAX(next, new.id + 1);
END;
