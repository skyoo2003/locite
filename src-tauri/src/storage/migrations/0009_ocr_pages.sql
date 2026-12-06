-- SPDX-License-Identifier: GPL-3.0-or-later
-- v9. OCR runs page by page from `ocr_pages`, the OCR queue (ingest/queue.rs), ordered by
-- documents.mtime, has_tables, and page_count. A page's row goes once its OCR text is stored.
ALTER TABLE documents ADD COLUMN has_tables INTEGER NOT NULL DEFAULT 0;
ALTER TABLE documents ADD COLUMN page_count INTEGER NOT NULL DEFAULT 0;

CREATE TABLE ocr_pages (
    doc_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    page INTEGER NOT NULL,
    PRIMARY KEY (doc_id, page)
) STRICT, WITHOUT ROWID;

-- Layout-aware text and the new columns need every PDF and image parsed again, once.
UPDATE documents SET sha256 = NULL WHERE ext IN ('pdf', 'png', 'jpg', 'jpeg');
