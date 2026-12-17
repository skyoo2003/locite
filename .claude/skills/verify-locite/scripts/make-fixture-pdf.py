#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# Writes fixtures/lvf7731/report.pdf: two pages of synthetic text with a text layer (stdlib only).
# Usage: make-fixture-pdf.py   Re-run only when the fixture text below changes, then commit the PDF.
from pathlib import Path

PAGES = [
    "Verification fixture report, page one. This page holds only an introduction.",
    "Sample batch 31415926 was stored at minus 18 degrees Celsius in freezer K7.",
]
OUT = Path(__file__).resolve().parent.parent / "fixtures" / "lvf7731" / "report.pdf"


def main():
    n = len(PAGES)
    # Objects: 1 catalog, 2 pages, 3 font, then a page and its content stream per page.
    objs = {1: b"<< /Type /Catalog /Pages 2 0 R >>", 3: b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"}
    kids = []
    for i, text in enumerate(PAGES):
        page, content = 4 + 2 * i, 5 + 2 * i
        kids.append(f"{page} 0 R")
        esc = text.replace("\\", "\\\\").replace("(", "\\(").replace(")", "\\)")
        stream = f"BT /F1 12 Tf 72 720 Td ({esc}) Tj ET".encode()
        objs[page] = (f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] "
                      f"/Resources << /Font << /F1 3 0 R >> >> /Contents {content} 0 R >>").encode()
        objs[content] = b"<< /Length %d >>\nstream\n%s\nendstream" % (len(stream), stream)
    objs[2] = f"<< /Type /Pages /Kids [{' '.join(kids)}] /Count {n} >>".encode()
    out, offsets = bytearray(b"%PDF-1.4\n"), {}
    for k in sorted(objs):
        offsets[k] = len(out)
        out += b"%d 0 obj\n%s\nendobj\n" % (k, objs[k])
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objs) + 1)
    out += b"".join(b"%010d 00000 n \n" % offsets[k] for k in sorted(objs))
    out += b"trailer\n<< /Size %d /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % (len(objs) + 1, xref)
    OUT.write_bytes(out)


if __name__ == "__main__":
    main()
