-- SPDX-License-Identifier: GPL-3.0-or-later
-- v21. Text files are read again after three parser fixes (ADR-121): a NULL hash makes the next scan
-- do that. Joined Markdown words and doubled DOCX text leave no mark in the stored text, so every
-- such file is read. A TXT file is read when its text looks like UTF-8 shown as Windows-1252: a lead
-- byte's letter, then the characters of its one or more continuation bytes (0x80 to 0xBF).
WITH later(bytes) AS (
    SELECT '[' || char(128) || '-¿ŒœŠšŸŽžƒˆ˜–—‘’‚“”„†‡•…‰‹›€™]'
)
UPDATE documents SET sha256 = NULL
WHERE ext IN ('md', 'markdown', 'docx') OR (ext = 'txt' AND id IN (
    SELECT doc_id FROM chunks, later
    WHERE text GLOB '*[Â-ß]' || bytes || '*' OR text GLOB '*[à-ô]' || bytes || bytes || '*'
));
