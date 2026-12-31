-- SPDX-License-Identifier: GPL-3.0-or-later
-- v27. Shift_JIS, EUC-JP, GB18030, and Big5 files were shown as Windows-1252 (ADR-146). A text file
-- with four characters of its upper half in a row is read again: a NULL hash makes the next scan do
-- that. Western text hardly has four, and one that does is read again with the same result.
WITH upper_half(c) AS (
    SELECT '[' || char(128) || '-ÿŒœŠšŸŽžƒˆ˜–—‘’‚“”„†‡•…‰‹›€™]'
)
UPDATE documents SET sha256 = NULL
WHERE ext IN ('txt', 'md', 'markdown') AND id IN (
    SELECT doc_id FROM chunks, upper_half WHERE text GLOB '*' || c || c || c || c || '*'
);
