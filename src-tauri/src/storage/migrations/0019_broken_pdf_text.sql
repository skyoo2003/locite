-- SPDX-License-Identifier: GPL-3.0-or-later
-- v19. A PDF page whose text layer is mostly unreadable characters goes to OCR (ADR-114). A PDF
-- with any such character is read again, where the parser decides page by page: a NULL hash makes
-- the next scan do that. U+0002 is PDFium's hyphen at the end of a line. GLOB stops at U+0000.
UPDATE documents SET sha256 = NULL WHERE ext = 'pdf' AND id IN (
    SELECT doc_id FROM chunks
    WHERE instr(text, char(0)) > 0
        OR text GLOB '*[' || char(1) || char(3) || '-' || char(8) || char(14) || '-' || char(31)
            || char(127) || '-' || char(132) || char(134) || '-' || char(159) || char(65533) || ']*'
);
