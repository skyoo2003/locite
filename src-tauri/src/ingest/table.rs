// SPDX-License-Identifier: GPL-3.0-or-later
//! What the tables of scans, PDFs, and DOCX files share: which rows are the header, and how a
//! row is written as `column name: value` pairs.

/// More rows than this above the first row of numbers are not all a header.
const MAX_HEADER_ROWS: usize = 4;

/// Digits without letters, except a bare year: a value, where a header has a label.
pub(super) fn is_number(text: &str) -> bool {
    let t = text.trim();
    t.chars().any(|c| c.is_ascii_digit())
        && !t.chars().any(char::is_alphabetic)
        && !t.parse().is_ok_and(|y: u32| (1900..2100).contains(&y))
}

/// How many rows are above the first row of numbers, where at least half of two or more cells
/// are numbers. `None` when there is no such row or it is too far down. `rows` has the texts of
/// each row's cells that are not empty.
pub(super) fn header_rows<'a, R>(rows: impl Iterator<Item = R>) -> Option<usize>
where
    R: Iterator<Item = &'a str>,
{
    rows.take(MAX_HEADER_ROWS + 1).position(|row| {
        let (cells, numbers) = row.fold((0, 0), |(cells, numbers), text| {
            (cells + 1, numbers + usize::from(is_number(text)))
        });
        cells >= 2 && numbers * 2 >= cells
    })
}

/// A piece of a written row: text that is not in this cell of the table, or a cell's value.
pub(super) enum Piece<'a, T> {
    Added(&'a str),
    Value(T),
}

/// Writes a row as `name: value; name: value`. A cell with an empty name is its value alone.
pub(super) fn write_pairs<'a, T>(
    cells: impl Iterator<Item = (&'a str, T)>,
    mut out: impl FnMut(Piece<'a, T>),
) {
    for (i, (name, value)) in cells.enumerate() {
        if i > 0 {
            out(Piece::Added("; "));
        }
        if !name.is_empty() {
            out(Piece::Added(name));
            out(Piece::Added(": "));
        }
        out(Piece::Value(value));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_header_is_above_the_first_row_of_numbers() {
        let head = |rows: &[&[&str]]| header_rows(rows.iter().map(|r| r.iter().copied()));
        assert_eq!(head(&[&["Item", "Price"], &["Pen", "3"]]), Some(1));
        assert_eq!(
            head(&[&["Item", "2024"], &["Ink", "ml"], &["4", "5"]]),
            Some(2)
        );
        assert_eq!(head(&[&["1", "2"], &["3", "4"]]), Some(0));
        assert_eq!(head(&[&["Item", "Size"], &["Pen", "10 cm"]]), None);
        // One number is no row of numbers.
        assert_eq!(head(&[&["Item", "Price"], &["3"]]), None);
        let words: &[&str] = &["a", "b"];
        assert_eq!(head(&[words, words, words, words, &["1", "2"]]), Some(4));
        assert_eq!(
            head(&[words, words, words, words, words, &["1", "2"]]),
            None
        );
    }
}
