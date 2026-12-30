-- SPDX-License-Identifier: GPL-3.0-or-later
-- v26. DOCX files are read again: the automatic numbers of lists and headings are now in the index
-- text and the section paths (ADR-140). A NULL hash makes the next scan do that.
UPDATE documents SET sha256 = NULL WHERE ext = 'docx';
