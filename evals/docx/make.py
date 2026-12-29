#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Writes corpus/*.docx from the text below: `python3 evals/docx/make.py`. Same bytes on every run.

All content is made up. `|` separates cells. In a cell, `^` continues the merged cell above
(w:vMerge) and a trailing `<n` spans n columns (w:gridSpan).
"""
import re
import zipfile
from pathlib import Path
from xml.sax.saxutils import escape

W = 'xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"'
HEAD = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
CT = "application/vnd.openxmlformats-officedocument.wordprocessingml"
REL = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
PARTS = {
    "[Content_Types].xml": f'{HEAD}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="{CT}.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="{CT}.styles+xml"/></Types>',
    "_rels/.rels": f'{HEAD}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{REL}/officeDocument" Target="word/document.xml"/></Relationships>',
    "word/_rels/document.xml.rels": f'{HEAD}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{REL}/styles" Target="styles.xml"/></Relationships>',
    "word/styles.xml": f'{HEAD}<w:styles {W}><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/></w:style></w:styles>',
}


def p(text, props=""):
    return f'<w:p>{props}<w:r><w:t xml:space="preserve">{escape(text)}</w:t></w:r></w:p>'


def table(lines, marked):
    """`marked`: how many rows from the top carry w:tblHeader."""
    rows = [[c.strip() for c in line.split("|")] for line in lines]
    out, grid = [], 0
    for r, row in enumerate(rows):
        cells, col = "", 0
        for text in row:
            m = re.fullmatch(r"(.*)<(\d)", text)
            text, span = (m[1], int(m[2])) if m else (text, 1)
            below = r + 1 < len(rows) and span == 1 and cell_at(rows[r + 1], col) == "^"
            props = f'<w:gridSpan w:val="{span}"/>' if span > 1 else ""
            if text == "^":
                text, props = "", props + "<w:vMerge/>"
            elif below:
                props += '<w:vMerge w:val="restart"/>'
            cells += f"<w:tc><w:tcPr>{props}</w:tcPr>{p(text)}</w:tc>"
            col += span
        grid = max(grid, col)
        head = "<w:trPr><w:tblHeader/></w:trPr>" if r < marked else ""
        out.append(f"<w:tr>{head}{cells}</w:tr>")
    cols = "<w:gridCol/>" * grid
    return f"<w:tbl><w:tblPr/><w:tblGrid>{cols}</w:tblGrid>{''.join(out)}</w:tbl>"


def cell_at(row, col):
    at = 0
    for text in row:
        if at == col:
            return text
        m = re.fullmatch(r".*<(\d)", text)
        at += int(m[1]) if m else 1
    return None


def document(source):
    """`# ` starts a heading, `!n` before a table marks its first n rows as header rows."""
    body = ""
    for block in source.strip().split("\n\n"):
        lines = block.split("\n")
        marked = int(lines.pop(0)[1:]) if lines[0].startswith("!") else 0
        if "|" in lines[0]:
            body += table(lines, marked) + "<w:p/>"
        elif lines[0].startswith("# "):
            body += p(lines[0][2:], '<w:pPr><w:pStyle w:val="Heading1"/></w:pPr>')
        else:
            body += "".join(p(line) for line in lines)
    return f"{HEAD}<w:document {W}><w:body>{body}</w:body></w:document>"


def main():
    here = Path(__file__).parent
    out = here / "corpus"
    out.mkdir(exist_ok=True)
    for source in sorted((here / "source").glob("*.txt")):
        parts = PARTS | {"word/document.xml": document(source.read_text("utf-8"))}
        with zipfile.ZipFile(out / f"{source.stem}.docx", "w") as z:
            for name, xml in parts.items():
                info = zipfile.ZipInfo(name, (2026, 1, 1, 0, 0, 0))
                info.compress_type = zipfile.ZIP_DEFLATED
                z.writestr(info, xml)


main()
