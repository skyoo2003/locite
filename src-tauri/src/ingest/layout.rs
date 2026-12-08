// SPDX-License-Identifier: GPL-3.0-or-later
//! Reading order for positioned text: OCR lines, or PDF words grouped into lines. Finds
//! columns and tables from gaps in the x projection and from row alignment, then writes text
//! columns one after another and each table row as `column name: value` pairs.

use super::ocr::OcrLine;
use super::parser::Span;

/// Bump when `arrange` or `words_to_lines` changes output; `Db::sync_layout_version` then
/// reindexes the documents with tables.
pub const LAYOUT_VERSION: u32 = 1;

/// The narrowest empty x band that separates two columns, as a fraction of the page width.
const MIN_GUTTER: f32 = 0.015;
/// A text column holds at least this many lines; fewer is a stray label, not a column.
const MIN_COLUMN_LINES: usize = 3;
/// Lines wider than this cross the columns of a multi-column page (titles, full-width notes).
const MAX_COLUMN_LINE_WIDTH: f32 = 0.5;
/// Mean cell width over column pitch. Text columns fill their pitch (about 0.85); table
/// cells leave most of it empty.
const MAX_TABLE_FILL: f32 = 0.65;
/// Two columns of ragged text are the usual false table, so two columns need emptier cells.
const MAX_TWO_COLUMN_TABLE_FILL: f32 = 0.45;
/// Words closer than this many line heights belong to one cell or line.
const WORD_GAP_HEIGHTS: f32 = 0.8;

// No Debug, because it holds document text.
pub struct Arranged {
    pub text: String,
    /// One per input line, in output order. Table cells span their value only.
    pub spans: Vec<Span>,
    /// At least one table was found.
    pub has_table: bool,
}

pub fn arrange(mut lines: Vec<OcrLine>) -> Arranged {
    lines.retain(|l| !l.text.trim().is_empty());
    let mut out = Out::default();
    let rows = rows(lines);
    let mut text_rows: Vec<Vec<OcrLine>> = Vec::new();
    let mut i = 0;
    while i < rows.len() {
        let run = rows[i..].iter().take_while(|r| r.len() >= 2).count();
        if let Some(table) = (run >= 2).then(|| table(&rows[i..i + run])).flatten() {
            write_text(&mut out, std::mem::take(&mut text_rows));
            write_table(&mut out, &rows[i..i + run], &table);
            out.has_table = true;
            i += run;
        } else {
            text_rows.push(rows[i].clone());
            i += 1;
        }
    }
    write_text(&mut out, text_rows);
    Arranged {
        text: out.text,
        spans: out.spans,
        has_table: out.has_table,
    }
}

/// Groups a page's word spans into lines: words on one row whose gap is under
/// `WORD_GAP_HEIGHTS` line heights join with a space.
pub fn words_to_lines(text: &str, spans: &[Span]) -> Vec<OcrLine> {
    let chars: Vec<char> = text.chars().collect();
    let words = spans.iter().filter_map(|s| {
        let t: String = chars
            .get(s.char_start as usize..s.char_end as usize)?
            .iter()
            .collect();
        Some(OcrLine {
            text: t,
            bbox: s.bbox,
        })
    });
    let mut lines = Vec::new();
    for row in rows(words.collect()) {
        let mut row = row.into_iter();
        let Some(mut cur) = row.next() else { continue };
        for w in row {
            let height = (cur.bbox[3] - cur.bbox[1]).max(w.bbox[3] - w.bbox[1]);
            if w.bbox[0] - cur.bbox[2] < height * WORD_GAP_HEIGHTS {
                cur.text.push(' ');
                cur.text.push_str(&w.text);
                cur.bbox = union(cur.bbox, w.bbox);
            } else {
                lines.push(std::mem::replace(&mut cur, w));
            }
        }
        lines.push(cur);
    }
    lines
}

fn center(l: &OcrLine) -> f32 {
    (l.bbox[1] + l.bbox[3]) / 2.0
}

fn union(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

/// Top to bottom; a line joins the row whose first line its vertical center falls inside.
/// Each row is sorted left to right.
fn rows(mut lines: Vec<OcrLine>) -> Vec<Vec<OcrLine>> {
    lines.sort_by(|a, b| center(a).total_cmp(&center(b)));
    let mut rows: Vec<Vec<OcrLine>> = Vec::new();
    for line in lines {
        match rows.last_mut() {
            Some(row) if center(&line) <= row[0].bbox[3] => row.push(line),
            _ => rows.push(vec![line]),
        }
    }
    for row in &mut rows {
        row.sort_by(|a, b| a.bbox[0].total_cmp(&b.bbox[0]));
    }
    rows
}

/// Empty bands of the x projection of `lines`, at least `MIN_GUTTER` wide, between the
/// leftmost and rightmost ink. Ink covered by at most `noise` lines counts as empty, so one
/// centered title does not close a gutter. Returns `(x0, x1)` per gutter, left to right.
fn gutters<'a>(lines: impl Iterator<Item = &'a OcrLine>, noise: usize) -> Vec<(f32, f32)> {
    const BINS: usize = 400;
    let mut cover = [0usize; BINS];
    let bin = |x: f32| ((x * BINS as f32) as usize).min(BINS - 1);
    for l in lines {
        let [x0, _, x1, _] = l.bbox;
        // Mirrored text can give x0 > x1; a reversed range would panic.
        for c in &mut cover[bin(x0.min(x1))..=bin(x0.max(x1))] {
            *c += 1;
        }
    }
    let ink = |c: &usize| *c > noise;
    let (Some(first), Some(last)) = (cover.iter().position(ink), cover.iter().rposition(ink))
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut start = None;
    for (i, c) in cover.iter().enumerate().take(last + 1).skip(first) {
        match (ink(c), start) {
            (false, None) => start = Some(i),
            (true, Some(s)) => {
                let (x0, x1) = (s as f32 / BINS as f32, i as f32 / BINS as f32);
                if x1 - x0 >= MIN_GUTTER {
                    out.push((x0, x1));
                }
                start = None;
            }
            _ => {}
        }
    }
    out
}

/// Column `i` of `n` holds the line whose center lies between gutters `i - 1` and `i`.
fn column_of(l: &OcrLine, gutters: &[(f32, f32)]) -> usize {
    let x = (l.bbox[0] + l.bbox[2]) / 2.0;
    gutters.iter().take_while(|g| g.1 <= x).count()
}

fn crosses(l: &OcrLine, gutters: &[(f32, f32)]) -> bool {
    gutters.iter().any(|g| l.bbox[0] < g.0 && l.bbox[2] > g.1)
}

/// The run's column gutters, if its rows read as a table: at least two columns, no cell
/// across a gutter, and cells that leave most of their column's pitch empty.
fn table(run: &[Vec<OcrLine>]) -> Option<Vec<(f32, f32)>> {
    let gutters = gutters(run.iter().flatten(), 0);
    if gutters.is_empty() {
        return None;
    }
    let cols = gutters.len() + 1;
    let mut lefts = vec![f32::MAX; cols];
    for l in run.iter().flatten() {
        let c = column_of(l, &gutters);
        lefts[c] = lefts[c].min(l.bbox[0]);
    }
    let right = run.iter().flatten().map(|l| l.bbox[2]).fold(0.0, f32::max);
    let mean_gap = gutters.iter().map(|g| g.1 - g.0).sum::<f32>() / gutters.len() as f32;
    let pitch = |c: usize| match lefts.get(c + 1) {
        Some(next) => next - lefts[c],
        None => right - lefts[c] + mean_gap,
    };
    let cells: Vec<f32> = run
        .iter()
        .flatten()
        .map(|l| (l.bbox[2] - l.bbox[0]) / pitch(column_of(l, &gutters)).max(f32::EPSILON))
        .collect();
    let fill = cells.iter().sum::<f32>() / cells.len() as f32;
    let max = match cols {
        2 => MAX_TWO_COLUMN_TABLE_FILL,
        _ => MAX_TABLE_FILL,
    };
    (fill < max).then_some(gutters)
}

/// Builds the text and its spans; `n` counts chars.
#[derive(Default)]
struct Out {
    text: String,
    spans: Vec<Span>,
    n: u32,
    has_table: bool,
}

impl Out {
    fn push(&mut self, s: &str, bbox: Option<[f32; 4]>) {
        let len = u32::try_from(s.chars().count()).unwrap_or(u32::MAX);
        if let Some(bbox) = bbox {
            self.spans.push(Span {
                char_start: self.n,
                char_end: self.n.saturating_add(len),
                bbox,
            });
        }
        self.text.push_str(s);
        self.n = self.n.saturating_add(len);
    }

    fn newline(&mut self) {
        if !self.text.is_empty() {
            self.push("\n", None);
        }
    }

    /// One output line: the row's lines joined with spaces.
    fn row(&mut self, row: &[OcrLine]) {
        self.newline();
        for (i, l) in row.iter().enumerate() {
            if i > 0 {
                self.push(" ", None);
            }
            self.push(l.text.trim(), Some(l.bbox));
        }
    }
}

/// Header row first, as is; then each row as `header: value` pairs joined by `; `. A cell
/// under an empty header keeps its value alone.
fn write_table(out: &mut Out, run: &[Vec<OcrLine>], gutters: &[(f32, f32)]) {
    let mut header = vec![String::new(); gutters.len() + 1];
    for l in &run[0] {
        let h = &mut header[column_of(l, gutters)];
        if !h.is_empty() {
            h.push(' ');
        }
        h.push_str(l.text.trim());
    }
    out.row(&run[0]);
    for row in &run[1..] {
        out.newline();
        for (i, l) in row.iter().enumerate() {
            if i > 0 {
                out.push("; ", None);
            }
            let h = &header[column_of(l, gutters)];
            if !h.is_empty() {
                out.push(h, None);
                out.push(": ", None);
            }
            out.push(l.text.trim(), Some(l.bbox));
        }
    }
}

/// Rows between tables. With columns, each band between full-width lines is read column by
/// column; without, row by row.
fn write_text(out: &mut Out, rows: Vec<Vec<OcrLine>>) {
    let lines: Vec<OcrLine> = rows.iter().flatten().cloned().collect();
    let narrow = lines
        .iter()
        .filter(|l| l.bbox[2] - l.bbox[0] <= MAX_COLUMN_LINE_WIDTH);
    let gutters = gutters(narrow, lines.len() / 10);
    let mut per_column = vec![0; gutters.len() + 1];
    for l in lines.iter().filter(|l| !crosses(l, &gutters)) {
        per_column[column_of(l, &gutters)] += 1;
    }
    if gutters.is_empty() || per_column.iter().any(|&n| n < MIN_COLUMN_LINES) {
        for row in &rows {
            out.row(row);
        }
        return;
    }
    let mut band: Vec<OcrLine> = Vec::new();
    let flush = |out: &mut Out, band: &mut Vec<OcrLine>| {
        for c in 0..=gutters.len() {
            let col = band
                .iter()
                .filter(|l| column_of(l, &gutters) == c)
                .cloned()
                .collect();
            for row in self::rows(col) {
                out.row(&row);
            }
        }
        band.clear();
    };
    for row in rows {
        for l in row {
            if crosses(&l, &gutters) {
                flush(out, &mut band);
                out.row(std::slice::from_ref(&l));
            } else {
                band.push(l);
            }
        }
    }
    flush(out, &mut band);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn line(text: &str, bbox: [f32; 4]) -> OcrLine {
        OcrLine {
            text: text.into(),
            bbox,
        }
    }

    fn spanned(a: &Arranged) -> Vec<String> {
        let chars: Vec<char> = a.text.chars().collect();
        a.spans
            .iter()
            .map(|s| {
                chars[s.char_start as usize..s.char_end as usize]
                    .iter()
                    .collect()
            })
            .collect()
    }

    #[test]
    fn reversed_box_counts_like_its_mirror() {
        let reversed = [
            line("a", [0.5, 0.1, 0.1, 0.12]),
            line("b", [0.7, 0.1, 0.9, 0.12]),
        ];
        let normal = [
            line("a", [0.1, 0.1, 0.5, 0.12]),
            line("b", [0.7, 0.1, 0.9, 0.12]),
        ];
        assert_eq!(gutters(reversed.iter(), 0), gutters(normal.iter(), 0));
    }

    #[test]
    fn single_column_reads_row_by_row() {
        let a = arrange(vec![
            line("third", [0.1, 0.50, 0.4, 0.55]),
            line("right", [0.6, 0.11, 0.9, 0.16]),
            line("  ", [0.1, 0.30, 0.2, 0.35]),
            line("left 한글", [0.1, 0.10, 0.4, 0.15]),
            line("second", [0.1, 0.30, 0.4, 0.35]),
        ]);
        assert_eq!(a.text, "left 한글 right\nsecond\nthird");
        assert_eq!(spanned(&a), ["left 한글", "right", "second", "third"]);
        assert_eq!(a.spans[1].bbox, [0.6, 0.11, 0.9, 0.16]);
        assert!(!a.has_table);
        assert!(arrange(Vec::new()).text.is_empty());
    }

    /// A title across both columns, then two columns of five aligned lines, then a footer.
    pub(crate) fn two_column_page() -> Vec<OcrLine> {
        let mut lines = vec![line("Annual Report", [0.35, 0.05, 0.65, 0.09])];
        for i in 0..5 {
            let y = 0.15 + 0.05 * i as f32;
            lines.push(line(&format!("left {i}"), [0.08, y, 0.46, y + 0.03]));
            lines.push(line(&format!("right {i}"), [0.54, y, 0.92, y + 0.03]));
        }
        lines.push(line(
            "Footer across the whole page width",
            [0.08, 0.9, 0.92, 0.93],
        ));
        lines
    }

    #[test]
    fn two_columns_read_column_by_column() {
        let a = arrange(two_column_page());
        let expect = "Annual Report\nleft 0\nleft 1\nleft 2\nleft 3\nleft 4\n\
                      right 0\nright 1\nright 2\nright 3\nright 4\n\
                      Footer across the whole page width";
        assert_eq!(a.text, expect);
        assert!(!a.has_table);
        assert_eq!(a.spans.len(), 12);
    }

    #[test]
    fn offset_columns_still_read_column_by_column() {
        let mut lines = Vec::new();
        for i in 0..4 {
            let y = 0.1 + 0.05 * i as f32;
            lines.push(line(&format!("a{i} body text"), [0.08, y, 0.46, y + 0.03]));
            let y = y + 0.025;
            lines.push(line(&format!("b{i} body text"), [0.54, y, 0.92, y + 0.03]));
        }
        let a = arrange(lines);
        assert!(a.text.starts_with("a0 body text\na1"), "{}", a.text);
        assert!(a.text.ends_with("b2 body text\nb3 body text"));
    }

    /// Three rows of four cells: a header and two data rows.
    pub(crate) fn table_3x4() -> Vec<OcrLine> {
        let cells = [
            ["Region", "Spring", "Summer", "Total"],
            ["North", "120", "135", "255"],
            ["South", "98", "110", "208"],
        ];
        let mut lines = vec![line(
            "Sales by region in thousands of units sold",
            [0.1, 0.05, 0.9, 0.08],
        )];
        for (r, row) in cells.iter().enumerate() {
            let y = 0.2 + 0.05 * r as f32;
            for (c, text) in row.iter().enumerate() {
                let x = 0.1 + 0.22 * c as f32;
                lines.push(line(text, [x, y, x + 0.08, y + 0.03]));
            }
        }
        lines
    }

    #[test]
    fn table_rows_become_column_value_pairs() {
        let a = arrange(table_3x4());
        assert!(a.has_table);
        assert_eq!(
            a.text,
            "Sales by region in thousands of units sold\n\
             Region Spring Summer Total\n\
             Region: North; Spring: 120; Summer: 135; Total: 255\n\
             Region: South; Spring: 98; Summer: 110; Total: 208"
        );
        let values = spanned(&a);
        assert_eq!(values[9..13], ["South", "98", "110", "208"]);
        let (x, y) = (0.1 + 0.22 * 2.0, 0.2 + 0.05 * 2.0);
        assert_eq!(a.spans[11].bbox, [x, y, x + 0.08, y + 0.03]);
    }

    #[test]
    fn empty_cell_keeps_other_columns_in_place() {
        let mut lines = table_3x4();
        lines.retain(|l| l.text != "135");
        let a = arrange(lines);
        assert!(a.text.contains("Region: North; Spring: 120; Total: 255"));
    }

    #[test]
    fn words_join_into_cells_and_lines() {
        let text = "Total revenue 1,200 Net 900";
        let word = |s: u32, e: u32, x0: f32, x1: f32| Span {
            char_start: s,
            char_end: e,
            bbox: [x0, 0.5, x1, 0.52],
        };
        let spans = [
            word(0, 5, 0.10, 0.16),
            word(6, 13, 0.165, 0.25),
            word(14, 19, 0.50, 0.56),
            word(20, 23, 0.70, 0.74),
            word(24, 27, 0.745, 0.78),
        ];
        let lines = words_to_lines(text, &spans);
        let texts: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["Total revenue", "1,200", "Net 900"]);
        assert_eq!(lines[0].bbox, [0.10, 0.5, 0.25, 0.52]);
    }
}
