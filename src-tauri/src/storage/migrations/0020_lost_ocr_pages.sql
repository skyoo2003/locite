-- SPDX-License-Identifier: GPL-3.0-or-later
-- v20. A page that waited for OCR could leave the queue unread when its file was renamed or its
-- embedding failed (ADR-118). A PDF or image with a page neither stored nor queued is read again:
-- a NULL hash makes the next scan do that. A blank page looks the same, so its file is read again
-- too, once. An image's chunks have no page.
UPDATE documents SET sha256 = NULL
WHERE ext IN ('pdf', 'png', 'jpg', 'jpeg') AND page_count > (
    SELECT count(*) FROM (
        SELECT coalesce(page, 1) FROM chunks WHERE doc_id = documents.id
        UNION
        SELECT page FROM ocr_pages WHERE doc_id = documents.id
    )
);
