#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Writes corpus/*.docx, numbering/corpus/*.docx, and notes/corpus/*.docx from the text in the
source/ beside each: `python3 evals/docx/make.py`. Same bytes on every run.

All content is made up. `|` separates cells. In a cell, `^` continues the merged cell above
(w:vMerge) and a trailing `<n` spans n columns (w:gridSpan). `[n.l] ` before a paragraph or a
heading puts it on level l of the automatic list n in LISTS. `{fn: text}` is a footnote referred to
at that place, and `{en: text}` an endnote.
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


def level(at, form, text, more=""):
    return f'<w:lvl w:ilvl="{at}"><w:start w:val="1"/><w:numFmt w:val="{form}"/>{more}<w:lvlText w:val="{text}"/></w:lvl>'


CIRCLED = "decimalEnclosedCircle"
LISTS = [
    level(0, "decimal", "제%1조") + level(1, CIRCLED, "%2"),
    level(0, "decimal", "제%1조") + level(1, CIRCLED, "%2"),
    # The articles do not start again in a new chapter.
    level(0, "decimal", "제%1장")
    + level(1, "decimal", "제%2조", '<w:lvlRestart w:val="0"/>')
    + level(2, CIRCLED, "%3"),
    level(0, "bullet", "•"),
]
NUMBERED = {
    "[Content_Types].xml": PARTS["[Content_Types].xml"].replace("</Types>", f'<Override PartName="/word/numbering.xml" ContentType="{CT}.numbering+xml"/></Types>'),
    "word/_rels/document.xml.rels": PARTS["word/_rels/document.xml.rels"].replace("</Relationships>", f'<Relationship Id="rId2" Type="{REL}/numbering" Target="numbering.xml"/></Relationships>'),
    "word/styles.xml": PARTS["word/styles.xml"].replace("</w:styles>", '<w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/></w:style></w:styles>'),
    "word/numbering.xml": f"{HEAD}<w:numbering {W}>"
    + "".join(f'<w:abstractNum w:abstractNumId="{i}">{levels}</w:abstractNum>' for i, levels in enumerate(LISTS))
    + "".join(f'<w:num w:numId="{i + 1}"><w:abstractNumId w:val="{i}"/></w:num>' for i in range(len(LISTS)))
    + "</w:numbering>",
}

NOTES = {"fn": "footnote", "en": "endnote"}
NOTED = {
    "[Content_Types].xml": PARTS["[Content_Types].xml"].replace("</Types>", "".join(f'<Override PartName="/word/{n}s.xml" ContentType="{CT}.{n}s+xml"/>' for n in NOTES.values()) + "</Types>"),
    "word/_rels/document.xml.rels": PARTS["word/_rels/document.xml.rels"].replace("</Relationships>", "".join(f'<Relationship Id="{n}s" Type="{REL}/{n}s" Target="{n}s.xml"/>' for n in NOTES.values()) + "</Relationships>"),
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


def paragraph(line):
    hashes, n, at, text = re.fullmatch(r"(?:(#+) )?(?:\[(\d)\.(\d)\] )?(.*)", line).groups()
    props = f'<w:pStyle w:val="Heading{len(hashes)}"/>' if hashes else ""
    if n:
        props += f'<w:numPr><w:ilvl w:val="{at}"/><w:numId w:val="{n}"/></w:numPr>'
    return p(text, f"<w:pPr>{props}</w:pPr>" if props else "")


def document(source):
    """`# ` starts a heading, `!n` before a table marks its first n rows as header rows."""
    body = ""
    for block in source.strip().split("\n\n"):
        lines = block.split("\n")
        marked = int(lines.pop(0)[1:]) if lines[0].startswith("!") else 0
        if "|" in lines[0]:
            body += table(lines, marked) + "<w:p/>"
        else:
            body += "".join(paragraph(line) for line in lines)
    return f"{HEAD}<w:document {W}><w:body>{body}</w:body></w:document>"


def move_notes(document):
    """The document with references in place of its notes, and the parts that have the notes."""
    notes = {n: [] for n in NOTES.values()}

    def reference(m):
        name = NOTES[m[1]]
        notes[name].append(m[2])
        return f'</w:t></w:r><w:r><w:{name}Reference w:id="{len(notes[name])}"/></w:r><w:r><w:t xml:space="preserve">'

    parts = {"word/document.xml": re.sub(r"\{(fn|en): ([^}]*)\}", reference, document)}
    for name, texts in notes.items():
        # Word keeps the line above the notes in here as well.
        xml = f'<w:{name} w:type="separator" w:id="0"><w:p><w:r><w:separator/></w:r></w:p></w:{name}>'
        for i, text in enumerate(texts, 1):
            xml += f'<w:{name} w:id="{i}"><w:p><w:r><w:{name}Ref/></w:r><w:r><w:t xml:space="preserve"> {text}</w:t></w:r></w:p></w:{name}>'
        parts[f"word/{name}s.xml"] = f"{HEAD}<w:{name}s {W}>{xml}</w:{name}s>"
    return parts


def write_corpus(folder, more):
    out = folder / "corpus"
    out.mkdir(exist_ok=True)
    for source in sorted((folder / "source").glob("*.txt")):
        body = document(source.read_text("utf-8"))
        parts = PARTS | more | (move_notes(body) if more is NOTED else {"word/document.xml": body})
        with zipfile.ZipFile(out / f"{source.stem}.docx", "w") as z:
            for name, xml in parts.items():
                info = zipfile.ZipInfo(name, (2026, 1, 1, 0, 0, 0))
                info.compress_type = zipfile.ZIP_DEFLATED
                z.writestr(info, xml)


here = Path(__file__).parent
write_corpus(here, {})
write_corpus(here / "numbering", NUMBERED)
write_corpus(here / "notes", NOTED)
