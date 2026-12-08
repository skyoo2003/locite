-- SPDX-License-Identifier: GPL-3.0-or-later
-- v13. A moved document's vectors still carry its old name in their title (ADR-037). Relink sets
-- this on each chunk; the queue embeds them again under the new name when no file job waits.
ALTER TABLE chunks ADD COLUMN stale_vector INTEGER NOT NULL DEFAULT 0;
CREATE INDEX chunks_stale_vector ON chunks(doc_id) WHERE stale_vector = 1;
