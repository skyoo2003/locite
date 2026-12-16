-- SPDX-License-Identifier: GPL-3.0-or-later
-- v15. vec_chunks takes the active embedding model's width (ADR-077). Db::sync_embedding_model
-- rebuilds it when the width changes; this records the width 0001 created it with.
INSERT INTO settings(key, value) VALUES ('embedding_dim', '384') ON CONFLICT(key) DO NOTHING;
