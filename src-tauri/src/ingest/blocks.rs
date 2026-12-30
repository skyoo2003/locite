// SPDX-License-Identifier: GPL-3.0-or-later
//! The blocks (headings, paragraphs, lists, tables) the in-app viewer draws a text file with.
//! A parser gives each run of text as a range into the index text, so what the viewer shows and
//! what a citation points into are the same text. Headings and raw HTML are not in the index
//! text; they carry their own and are never cited.

use std::mem::take;
use std::ops::Range;

use pulldown_cmark::{Event, Tag, TagEnd};
use serde::Serialize;
use unicode_normalization::UnicodeNormalization;

// No Debug on types that hold document text.
#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export, concrete(R = Run)))]
pub struct Block<R = Run> {
    /// How many block quotes it is in.
    pub quote: u8,
    /// How many lists it is in.
    pub indent: u8,
    /// "•" or "3.", only on a list item's first block.
    pub marker: Option<String>,
    pub body: BlockBody<R>,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export, concrete(R = Run)))]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum BlockBody<R = Run> {
    Heading {
        level: u8,
        runs: Vec<Run>,
    },
    Paragraph {
        runs: Vec<R>,
    },
    Code {
        runs: Vec<R>,
    },
    /// An HTML block, as its source.
    Html {
        text: String,
    },
    /// Rows of cells of runs. `header`: the first row names the columns.
    Table {
        header: bool,
        rows: Vec<Vec<Vec<R>>>,
    },
}

#[derive(Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Run {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    /// Part of the chunk the viewer was opened for.
    pub cited: bool,
}

#[derive(Clone, Copy, PartialEq, Default)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
}

impl Run {
    pub fn new(text: String, style: Style, cited: bool) -> Self {
        let Style { bold, italic, code } = style;
        Self {
            text,
            bold,
            italic,
            code,
            cited,
        }
    }
}

/// `start..end` are `char` indices into the text of `units[unit]`.
pub struct RunAt {
    pub unit: usize,
    pub start: usize,
    pub end: usize,
    pub style: Style,
}

/// Runs are in text order and never overlap.
#[derive(Default)]
pub struct Layout {
    pub blocks: Vec<Block<RunAt>>,
    /// Each heading's index in `blocks` and its path, itself last.
    pub headings: Vec<(usize, Vec<String>)>,
}

impl<R> Block<R> {
    /// A block in no quote or list.
    pub fn plain(body: BlockBody<R>) -> Self {
        Self {
            quote: 0,
            indent: 0,
            marker: None,
            body,
        }
    }

    /// Replaces each run, in text order, with what `f` makes of it.
    pub fn map_runs<S, I: IntoIterator<Item = S>>(self, mut f: impl FnMut(R) -> I) -> Block<S> {
        let mut all = |runs: Vec<R>| -> Vec<S> { runs.into_iter().flat_map(&mut f).collect() };
        let body = match self.body {
            BlockBody::Heading { level, runs } => BlockBody::Heading { level, runs },
            BlockBody::Paragraph { runs } => BlockBody::Paragraph { runs: all(runs) },
            BlockBody::Code { runs } => BlockBody::Code { runs: all(runs) },
            BlockBody::Html { text } => BlockBody::Html { text },
            BlockBody::Table { header, rows } => BlockBody::Table {
                header,
                rows: rows
                    .into_iter()
                    .map(|cells| cells.into_iter().map(&mut all).collect())
                    .collect(),
            },
        };
        Block {
            quote: self.quote,
            indent: self.indent,
            marker: self.marker,
            body,
        }
    }
}

/// A run while its section is still being read: a byte range into the section's untrimmed text.
pub(super) type OpenRun = (Range<usize>, Style);

fn add_run(runs: &mut Vec<OpenRun>, at: Range<usize>, style: Style) {
    match runs.last_mut() {
        Some((last, s)) if *s == style && last.end == at.start => last.end = at.end,
        _ => runs.push((at, style)),
    }
}

/// The runs with their own text, for a heading.
pub(super) fn own_runs(text: &str, runs: Vec<OpenRun>) -> Vec<Run> {
    runs.into_iter()
        .map(|(at, style)| Run::new(text[at].nfc().collect(), style, false))
        .collect()
}

/// Text on its way into a section, with the runs that cover it.
#[derive(Default)]
pub(super) struct StyledText {
    text: String,
    runs: Vec<OpenRun>,
}

impl StyledText {
    pub(super) fn text(&self) -> &str {
        &self.text
    }

    pub(super) fn push(&mut self, text: &str, style: Style) {
        let at = self.text.len();
        self.text.push_str(text);
        add_run(&mut self.runs, at..self.text.len(), style);
    }

    pub(super) fn append(&mut self, other: &Self) {
        for (at, style) in other.runs_at(self.text.len()) {
            add_run(&mut self.runs, at, style);
        }
        self.text.push_str(&other.text);
    }

    pub(super) fn trimmed(&self) -> Self {
        let text = self.text.trim();
        let lead = self.text.len() - self.text.trim_start().len();
        let kept = |byte: usize| byte.saturating_sub(lead).min(text.len());
        let runs = self.runs.iter();
        Self {
            text: text.to_owned(),
            runs: runs
                .map(|(at, style)| (kept(at.start)..kept(at.end), *style))
                .filter(|(at, _)| !at.is_empty())
                .collect(),
        }
    }

    /// Whether all of its text is bold, whitespace aside.
    pub(super) fn is_bold(&self) -> bool {
        let mut runs = self.runs.iter();
        runs.all(|(at, style)| style.bold || self.text[at.clone()].trim().is_empty())
    }

    /// The runs once the text is copied to byte `start` of another.
    pub(super) fn runs_at(&self, start: usize) -> Vec<OpenRun> {
        let runs = self.runs.iter();
        runs.map(|(at, style)| (start + at.start..start + at.end, *style))
            .collect()
    }
}

#[derive(Default)]
pub(super) struct MdBlocks {
    quote: usize,
    /// The next number of each open list; `None` for bullets.
    lists: Vec<Option<u64>>,
    marker: Option<String>,
    bold: usize,
    italic: usize,
    runs: Vec<OpenRun>,
    cells: Vec<Vec<OpenRun>>,
    rows: Vec<Vec<Vec<OpenRun>>>,
    html: String,
}

impl MdBlocks {
    /// Call before the event's text is added to the section, which is `at` bytes long.
    pub(super) fn event(&mut self, event: &Event, at: usize, out: &mut Vec<Block<OpenRun>>) {
        match event {
            Event::Text(t) => self.run(at..at + t.len(), false),
            Event::Code(t) => self.run(at..at + t.len(), true),
            Event::SoftBreak | Event::HardBreak => self.run(at..at + 1, false),
            Event::Html(t) => self.html.push_str(t),
            Event::Rule => self.paragraph(out),
            Event::Start(tag) => self.start(tag, out),
            Event::End(tag) => self.end(tag, out),
            _ => {}
        }
    }

    fn start(&mut self, tag: &Tag, out: &mut Vec<Block<OpenRun>>) {
        match tag {
            Tag::Emphasis => self.italic += 1,
            Tag::Strong => self.bold += 1,
            Tag::BlockQuote(_) => {
                self.paragraph(out);
                self.quote += 1;
            }
            Tag::List(first) => {
                self.paragraph(out);
                self.bare_marker(out);
                self.lists.push(*first);
            }
            Tag::Item => {
                self.marker = Some(match self.lists.last_mut() {
                    Some(Some(n)) => {
                        *n += 1;
                        format!("{}.", *n - 1)
                    }
                    _ => "•".to_owned(),
                });
            }
            // A tight list item's text has no paragraph of its own, so the next block ends it.
            Tag::Heading { .. } | Tag::CodeBlock(_) | Tag::HtmlBlock | Tag::Table(_) => {
                self.paragraph(out)
            }
            _ => {}
        }
    }

    fn end(&mut self, tag: &TagEnd, out: &mut Vec<Block<OpenRun>>) {
        match tag {
            TagEnd::Emphasis => self.italic -= 1,
            TagEnd::Strong => self.bold -= 1,
            TagEnd::BlockQuote(_) => self.quote -= 1,
            TagEnd::Paragraph => self.paragraph(out),
            TagEnd::Item => {
                self.paragraph(out);
                self.bare_marker(out);
            }
            TagEnd::List(_) => {
                self.lists.pop();
            }
            TagEnd::CodeBlock => {
                let runs = take(&mut self.runs);
                out.push(self.block(BlockBody::Code { runs }));
            }
            TagEnd::HtmlBlock => {
                let text = take(&mut self.html).trim_end().to_owned();
                out.push(self.block(BlockBody::Html { text }));
            }
            TagEnd::TableCell => self.cells.push(take(&mut self.runs)),
            TagEnd::TableHead | TagEnd::TableRow => self.rows.push(take(&mut self.cells)),
            TagEnd::Table => {
                let rows = take(&mut self.rows);
                out.push(self.block(BlockBody::Table { header: true, rows }));
            }
            _ => {}
        }
    }

    pub(super) fn heading_runs(&mut self, text: &str) -> Vec<Run> {
        own_runs(text, take(&mut self.runs))
    }

    fn run(&mut self, at: Range<usize>, code: bool) {
        let style = Style {
            bold: self.bold > 0,
            italic: self.italic > 0,
            code,
        };
        add_run(&mut self.runs, at, style);
    }

    fn paragraph(&mut self, out: &mut Vec<Block<OpenRun>>) {
        if !self.runs.is_empty() {
            let runs = take(&mut self.runs);
            out.push(self.block(BlockBody::Paragraph { runs }));
        }
    }

    /// Shows the marker of an item that has no block of its own to carry it.
    fn bare_marker(&mut self, out: &mut Vec<Block<OpenRun>>) {
        if self.marker.is_some() {
            out.push(self.block(BlockBody::Paragraph { runs: Vec::new() }));
        }
    }

    pub(super) fn block<R>(&mut self, body: BlockBody<R>) -> Block<R> {
        Block {
            quote: u8::try_from(self.quote).unwrap_or(u8::MAX),
            indent: u8::try_from(self.lists.len()).unwrap_or(u8::MAX),
            marker: self.marker.take(),
            body,
        }
    }
}
