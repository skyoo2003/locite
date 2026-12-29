-- SPDX-License-Identifier: GPL-3.0-or-later
-- v25. DOCX files are read again: table rows now have their column names, equations keep their
-- structure, and deleted text is left out of them (ADR-132). The stored text does not show which
-- files have an equation, so every one is read. A NULL hash makes the next scan do that.
UPDATE documents SET sha256 = NULL WHERE ext = 'docx';
