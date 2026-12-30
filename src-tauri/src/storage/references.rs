// SPDX-License-Identifier: GPL-3.0-or-later
//! Reference edges: where a passage names an article, section, annex, table, figure, defined
//! term, or another indexed file (`chunk_refs`), and the passages those keys land on
//! (`ref_anchors`). Extraction is pure pattern matching over KO/JA/ZH/EN text, no model. Edges
//! keep the target as a key; `Db::references` resolves them at query time. All calls block.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::{Captures, Regex};
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use unicode_normalization::UnicodeNormalization;

use super::db::{Db, DocId};
use super::doc_terms::CHUNKS_KEY;
use super::error::StorageError;
use crate::ingest::parser::INDEXED_EXTENSIONS;

/// Bump to re-extract every document with the background refresh.
pub const REFS_VERSION: i64 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum RefKind {
    File,
    Section,
    Term,
    TableFigure,
}

impl RefKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Section => "section",
            Self::Term => "term",
            Self::TableFigure => "table_figure",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "file" => Self::File,
            "section" => Self::Section,
            "term" => Self::Term,
            "table_figure" => Self::TableFigure,
            _ => return None,
        })
    }
}

/// A file name as references match it: the stem without a 1..=5 char extension, lowercased,
/// runs of whitespace, `_`, and `-` folded to one space, trimmed, in NFC.
pub fn name_key(file_name: &str) -> String {
    let stem = match file_name.rsplit_once('.') {
        Some((stem, ext))
            if !stem.is_empty()
                && (1..=5).contains(&ext.len())
                && ext.chars().all(|c| c.is_ascii_alphanumeric()) =>
        {
            stem
        }
        _ => file_name,
    };
    stem.nfc()
        .collect::<String>()
        .to_lowercase()
        .split(|c: char| c.is_whitespace() || c == '_' || c == '-')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// One chunk as extraction reads it. No Debug: it holds document text.
pub(crate) struct RefChunk {
    pub id: i64,
    pub section_path: Option<String>,
    pub text: String,
    /// Char offset of the chunk in its document; chunks overlap, so a line is one anchor.
    pub start_offset: i64,
}

/// No Debug: the key can quote document text.
pub(crate) struct Mention {
    pub chunk: i64,
    pub kind: RefKind,
    pub key: String,
    pub scope: Option<String>,
    /// Char offsets in the chunk text.
    pub start: usize,
    pub end: usize,
}

pub(crate) struct Anchor {
    pub chunk: i64,
    pub key: String,
}

const CJK_NUM: &str = "[〇零一二两三四五六七八九十百千]+";

#[derive(Clone, Copy, PartialEq)]
enum Script {
    /// 제N조, 第N条: a heading line needs what follows checked.
    Numbered,
    /// 별표, 표, 그림: never right after a Hangul syllable (대표 1).
    KoWord,
    CjkWord,
    Latin,
}

struct Patterns {
    rules: Vec<(Regex, Script)>,
    /// Numbers and paragraph suffixes inside an English list.
    list_item: Regex,
    en_heading: Regex,
    file: Regex,
    title: Regex,
    definition: Regex,
}

/// The patterns are constants, so this is always Some; None extracts nothing.
static PATTERNS: LazyLock<Option<Patterns>> = LazyLock::new(|| {
    let num = format!("[0-9]+|{CJK_NUM}");
    let dotted = r"[0-9]+(?:[.\-][0-9]+)*";
    let id = r"(?:[0-9]+(?:\.[0-9]+)*|[A-Z]\b)(?:\([A-Za-z0-9]{1,4}\))*";
    let rules = [
        (
            r"제\s*(?P<n>[0-9]+)\s*(?P<l>조|장|절)(?:\s*의\s*(?P<m>[0-9]+))?(?:\s*제\s*[0-9]+\s*[항호])*"
                .to_owned(),
            Script::Numbered,
        ),
        (
            format!(
                r"第\s*(?P<n>{num})\s*(?P<l>条|條|章|節|节)(?:\s*の\s*(?P<m>{num}))?(?:\s*第\s*(?:{num})\s*[項项款号號])*"
            ),
            Script::Numbered,
        ),
        (
            format!(r"(?P<l>별표|표|그림)\s*(?P<n>{dotted})(?:\s*의\s*(?P<m>[0-9]+))?"),
            Script::KoWord,
        ),
        (
            format!(r"(?P<l>別表|附件|附表|表|図|图)\s*(?:第\s*)?(?P<n>{dotted}|{CJK_NUM})"),
            Script::CjkWord,
        ),
        (
            format!(
                r"(?:\b(?P<l>(?i:articles?|art\.|sections?|clauses?|chapters?|annex(?:es)?|schedules?|appendix|appendices|exhibits?|tables?|figures?|figs?\.))|(?P<s>§§?))\s*(?P<list>{id}(?:\s*(?:,\s*(?:and|or)?|and|or|&)\s*{id})*)"
            ),
            Script::Latin,
        ),
    ];
    Some(Patterns {
        rules: rules
            .into_iter()
            .map(|(p, s)| Regex::new(&p).map(|r| (r, s)))
            .collect::<Result<_, _>>()
            .ok()?,
        list_item: Regex::new(r"\([^)]*\)|(?P<id>[0-9]+(?:\.[0-9]+)*|\b[A-Z]\b)").ok()?,
        en_heading: Regex::new(
            r"^(?:(?P<l>(?i:section|article))\s+)?(?P<n>[0-9]+(?:\.[0-9]+)*)\.?\s+\p{Lu}",
        )
        .ok()?,
        file: Regex::new(&format!(
            r#"[^\s"'“”‘’「」『』《》()\[\]<>,;:]+\.(?i:{})\b"#,
            INDEXED_EXTENSIONS.join("|")
        ))
        .ok()?,
        title: Regex::new(r"「([^「」\n]{1,60})」|『([^『』\n]{1,60})』|《([^《》\n]{1,60})》").ok()?,
        definition: Regex::new(
            r#"["“]([^"“”\n]{1,80})["”]\s*(?:means|shall mean|has the meaning)|["“]([^"“”\n]{1,80})["”]\s*(?:이란|란|이라\s*함은|라\s*함은)|「([^「」\n]{1,80})」\s*とは|["“]([^"“”\n]{1,80})["”]\s*[，,]?\s*是指"#,
        )
        .ok()?,
    })
});

fn label(word: &str) -> Option<&'static str> {
    let w = word.to_lowercase();
    Some(match w.trim_end_matches('.') {
        "조" | "条" | "條" | "article" | "articles" | "art" => "art",
        "절" | "節" | "节" | "section" | "sections" | "clause" | "clauses" | "§" | "§§" => {
            "sec"
        }
        "장" | "章" | "chapter" | "chapters" => "chap",
        "별표" | "別表" | "附件" | "附表" | "annex" | "annexes" | "schedule" | "schedules"
        | "appendix" | "appendices" | "exhibit" | "exhibits" => "annex",
        "표" | "表" | "table" | "tables" => "table",
        "그림" | "図" | "图" | "figure" | "figures" | "fig" | "figs" => "fig",
        _ => return None,
    })
}

fn kind_of(key: &str) -> RefKind {
    if key.starts_with("table:") || key.starts_with("fig:") {
        RefKind::TableFigure
    } else {
        RefKind::Section
    }
}

/// 一百零五 -> 105, 三十九 -> 39, 十 -> 10.
fn cjk_number(s: &str) -> Option<u32> {
    let (mut total, mut digit) = (0u32, None::<u32>);
    for c in s.chars() {
        let unit = match c {
            '十' => 10,
            '百' => 100,
            '千' => 1000,
            _ => {
                digit = Some(match c {
                    '〇' | '零' => 0,
                    '一' => 1,
                    '二' | '两' => 2,
                    '三' => 3,
                    '四' => 4,
                    '五' => 5,
                    '六' => 6,
                    '七' => 7,
                    '八' => 8,
                    '九' => 9,
                    _ => return None,
                });
                continue;
            }
        };
        total = total.checked_add(digit.unwrap_or(1).checked_mul(unit)?)?;
        digit = None;
    }
    total.checked_add(digit.unwrap_or(0))
}

/// ASCII form of a section number: Arabic and dotted as is, a single letter lowercased, CJK
/// numerals converted.
fn number(s: &str) -> Option<String> {
    if s.chars()
        .all(|c| c.is_ascii_digit() || c == '.' || c == '-')
    {
        Some(s.to_owned())
    } else if s.len() == 1 && s.chars().all(|c| c.is_ascii_alphabetic()) {
        Some(s.to_ascii_lowercase())
    } else {
        cjk_number(s).map(|n| n.to_string())
    }
}

fn hangul(c: char) -> bool {
    ('\u{AC00}'..='\u{D7A3}').contains(&c)
}

fn cjk(c: char) -> bool {
    hangul(c)
        || ('\u{3040}'..='\u{30FF}').contains(&c)
        || ('\u{3400}'..='\u{4DBF}').contains(&c)
        || ('\u{4E00}'..='\u{9FFF}').contains(&c)
}

/// One section/table pattern match: its byte span, and each key it names with that key's span.
struct Found {
    start: usize,
    end: usize,
    keys: Vec<(String, usize, usize)>,
    script: Script,
}

fn single(c: &Captures, script: Script) -> Option<Found> {
    let all = c.get(0)?;
    let l = label(c.name("l")?.as_str())?;
    let mut key = format!("{l}:{}", number(c.name("n")?.as_str())?);
    if let Some(m) = c.name("m") {
        key = format!("{key}-{}", number(m.as_str())?);
    }
    Some(Found {
        start: all.start(),
        end: all.end(),
        keys: vec![(key, all.start(), all.end())],
        script,
    })
}

/// `Sections 5.5 and 5.6(a)`: one key per number for a plural label, the first only otherwise.
fn latin(c: &Captures, item: &Regex) -> Option<Found> {
    let all = c.get(0)?;
    let word = c.name("l").or_else(|| c.name("s"))?.as_str();
    let l = label(word)?;
    let plural = word.trim_end_matches('.').to_lowercase().ends_with('s') || word == "§§";
    let list = c.name("list")?;
    let mut keys: Vec<(String, usize, usize)> = Vec::new();
    for m in item.captures_iter(list.as_str()) {
        let whole = m.get(0)?;
        let (start, end) = (list.start() + whole.start(), list.start() + whole.end());
        match m.name("id") {
            // A paragraph suffix right after a number is part of that mention.
            None => {
                if let Some(last) = keys.last_mut().filter(|k| k.2 == start) {
                    last.2 = end;
                }
            }
            Some(id) if keys.is_empty() || plural => {
                let from = if keys.is_empty() { all.start() } else { start };
                keys.push((format!("{l}:{}", number(id.as_str())?), from, end));
            }
            Some(_) => break,
        }
    }
    (!keys.is_empty()).then_some(Found {
        start: all.start(),
        end: keys.last()?.2,
        keys,
        script: Script::Latin,
    })
}

/// Section, annex, table, and figure mentions in `text`, by start, never overlapping: at one
/// place the longer match wins (別表 over 表).
fn sections(text: &str) -> Vec<Found> {
    let Some(p) = PATTERNS.as_ref() else {
        return Vec::new();
    };
    let mut all = Vec::new();
    for (re, script) in &p.rules {
        for c in re.captures_iter(text) {
            let Some(m) = c.get(0) else { continue };
            if *script == Script::KoWord
                && text[..m.start()].chars().next_back().is_some_and(hangul)
            {
                continue;
            }
            let found = match script {
                Script::Latin => latin(&c, &p.list_item),
                _ => single(&c, *script),
            };
            all.extend(found);
        }
    }
    all.sort_by_key(|f| (f.start, std::cmp::Reverse(f.end)));
    let mut kept: Vec<Found> = Vec::new();
    for f in all {
        if kept.last().is_none_or(|k| k.end <= f.start) {
            kept.push(f);
        }
    }
    kept
}

/// The key a heading names: a section path segment (`line` false) needs the label at its start;
/// a line of text needs the heading form, so `제3조에 따라` at a line start is no heading.
fn heading_key(s: &str, line: bool) -> Option<String> {
    let p = PATTERNS.as_ref()?;
    let s =
        s.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '[' | '［' | '【' | '#'));
    if let Some(c) = p.en_heading.captures(s) {
        let l = c.name("l").map_or(Some("sec"), |l| label(l.as_str()))?;
        return Some(format!("{l}:{}", c.name("n")?.as_str()));
    }
    let f = sections(s).into_iter().next().filter(|f| f.start == 0)?;
    let key = f.keys.into_iter().next()?.0;
    if !line {
        return Some(key);
    }
    let rest = &s[f.end..];
    let end = rest.trim().is_empty();
    let ok = match (f.script, key.split(':').next()?) {
        (_, "annex" | "table" | "fig") => true,
        // `Section 5 Payment` is `en_heading`'s; `Section 5 of the Agreement` is a mention.
        (Script::Latin, _) => false,
        (_, "art") if s.starts_with('제') => end || rest.trim_start().starts_with(['(', '（']),
        (_, "art") => end || rest.starts_with([' ', '　', '(', '（']),
        _ => end || rest.starts_with(char::is_whitespace),
    };
    ok.then_some(key)
}

/// A defined term worth following: 2+ Latin words or 4+ CJK chars.
fn followable(term: &str) -> bool {
    let words = term
        .split_whitespace()
        .filter(|w| w.chars().any(|c| c.is_ascii_alphabetic()))
        .count();
    words >= 2 || term.chars().filter(|c| cjk(*c)).count() >= 4
}

fn chars(text: &str, byte: usize) -> usize {
    text[..byte].chars().count()
}

/// Mentions and anchors of one document's chunks, in chunk_index order.
pub(crate) fn extract(chunks: &[RefChunk]) -> (Vec<Mention>, Vec<Anchor>) {
    let Some(p) = PATTERNS.as_ref() else {
        return (Vec::new(), Vec::new());
    };
    let mut anchors: Vec<Anchor> = Vec::new();
    // (key, identity): a section path prefix, or a line or definition's offset in the document.
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut anchor = |chunk: i64, key: String, identity: String, anchors: &mut Vec<Anchor>| {
        if seen.insert((key.clone(), identity))
            && !anchors.iter().any(|a| a.chunk == chunk && a.key == key)
        {
            anchors.push(Anchor { chunk, key });
        }
    };
    let mut mentions = Vec::new();
    // Each followable term with the position of the first chunk that defines it.
    let mut terms: Vec<(String, usize)> = Vec::new();
    let mut defined: Vec<HashSet<String>> = Vec::new();
    for (i, c) in chunks.iter().enumerate() {
        if let Some(path) = &c.section_path {
            let mut prefix = String::new();
            for seg in path.split(" > ") {
                if !prefix.is_empty() {
                    prefix.push_str(" > ");
                }
                prefix.push_str(seg);
                if let Some(key) = heading_key(seg, false) {
                    anchor(c.id, key, format!("p{prefix}"), &mut anchors);
                }
            }
        }
        let mut at = 0;
        for line in c.text.split('\n') {
            if let Some(key) = heading_key(line, true) {
                anchor(c.id, key, format!("l{}", c.start_offset + at), &mut anchors);
            }
            at += line.chars().count() as i64 + 1;
        }
        let mut here = HashSet::new();
        for d in p.definition.captures_iter(&c.text) {
            let Some(g) = (1..=4).find_map(|g| d.get(g)) else {
                continue;
            };
            let term = g.as_str().trim();
            if term.is_empty() {
                continue;
            }
            let offset = c.start_offset + chars(&c.text, g.start()) as i64;
            anchor(
                c.id,
                format!("term:{term}"),
                format!("d{offset}"),
                &mut anchors,
            );
            if followable(term) && !terms.iter().any(|(t, _)| t == term) {
                terms.push((term.to_owned(), i));
            }
            here.insert(term.to_owned());
        }
        defined.push(here);

        let text = &c.text;
        let found = sections(text);
        let mut scopes: Vec<Option<String>> = vec![None; found.len()];
        for t in p.title.captures_iter(text) {
            let (Some(all), Some(title)) = (t.get(0), (1..=3).find_map(|g| t.get(g))) else {
                continue;
            };
            let key = name_key(title.as_str());
            if key.is_empty() {
                continue;
            }
            // 「근로기준법」 제60조: the article is the titled document's.
            if let Some(i) = found.iter().position(|f| {
                f.start >= all.end()
                    && text[all.end()..f.start].chars().count() <= 3
                    && text[all.end()..f.start].chars().all(char::is_whitespace)
            }) {
                if found[i]
                    .keys
                    .iter()
                    .all(|k| kind_of(&k.0) == RefKind::Section)
                {
                    scopes[i] = Some(key.clone());
                }
            }
            mentions.push(Mention {
                chunk: c.id,
                kind: RefKind::File,
                key,
                scope: None,
                start: chars(text, all.start()),
                end: chars(text, all.end()),
            });
        }
        for m in p.file.find_iter(text) {
            let name = m.as_str().rsplit(['/', '\\']).next().unwrap_or_default();
            let key = name_key(name);
            if !key.is_empty() {
                mentions.push(Mention {
                    chunk: c.id,
                    kind: RefKind::File,
                    key,
                    scope: None,
                    start: chars(text, m.start()),
                    end: chars(text, m.end()),
                });
            }
        }
        for (f, scope) in found.into_iter().zip(scopes) {
            for (key, s, e) in f.keys {
                mentions.push(Mention {
                    chunk: c.id,
                    kind: kind_of(&key),
                    key,
                    scope: scope.clone(),
                    start: chars(text, s),
                    end: chars(text, e),
                });
            }
        }
    }
    // A later use of a defined term, once per chunk, outside the chunks that define it.
    for (term, first) in &terms {
        for (j, c) in chunks.iter().enumerate().skip(first + 1) {
            if defined[j].contains(term) {
                continue;
            }
            if let Some(b) = c.text.find(term.as_str()) {
                mentions.push(Mention {
                    chunk: c.id,
                    kind: RefKind::Term,
                    key: format!("term:{term}"),
                    scope: None,
                    start: chars(&c.text, b),
                    end: chars(&c.text, b + term.len()),
                });
            }
        }
    }
    (mentions, anchors)
}

/// What a refresh read, and the state its write checks is unchanged.
struct Snapshot {
    sha256: Option<Vec<u8>>,
    chunks_key: String,
    rel_path: String,
    chunks: Vec<RefChunk>,
}

impl Db {
    /// Re-extracts `doc`'s edges and anchors. Reads, then extracts with no connection held, then
    /// writes only if the document, its path, and its chunks are what was read. False when they
    /// changed or the document is gone, with nothing written.
    pub fn refresh_refs(&self, doc: DocId) -> Result<bool, StorageError> {
        let Some(snap) = self.refs_snapshot(doc)? else {
            return Ok(false);
        };
        let (mentions, anchors) = extract(&snap.chunks);
        self.store_refs(doc, &snap, &mentions, &anchors)
    }

    fn refs_snapshot(&self, doc: DocId) -> Result<Option<Snapshot>, StorageError> {
        self.read(|c| {
            let head = c
                .query_row(
                    &format!("SELECT sha256, {CHUNKS_KEY}, rel_path FROM documents WHERE id = ?1"),
                    [doc.0],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            let Some((sha256, chunks_key, rel_path)) = head else {
                return Ok(None);
            };
            let chunks = c
                .prepare_cached(
                    "SELECT id, section_path, text, start_offset FROM chunks
                     WHERE doc_id = ?1 ORDER BY chunk_index",
                )?
                .query_map([doc.0], |r| {
                    Ok(RefChunk {
                        id: r.get(0)?,
                        section_path: r.get(1)?,
                        text: r.get(2)?,
                        start_offset: r.get(3)?,
                    })
                })?
                .collect::<rusqlite::Result<_>>()?;
            Ok(Some(Snapshot {
                sha256,
                chunks_key,
                rel_path,
                chunks,
            }))
        })
    }

    fn store_refs(
        &self,
        doc: DocId,
        snap: &Snapshot,
        mentions: &[Mention],
        anchors: &[Anchor],
    ) -> Result<bool, StorageError> {
        let file_name = snap.rel_path.rsplit('/').next().unwrap_or_default();
        self.write(|c| {
            let tx = c.transaction()?;
            let same = tx
                .query_row(
                    &format!(
                        "SELECT 1 FROM documents WHERE id = ?1 AND sha256 IS ?2
                           AND {CHUNKS_KEY} = ?3 AND rel_path = ?4"
                    ),
                    params![doc.0, snap.sha256, snap.chunks_key, snap.rel_path],
                    |_| Ok(()),
                )
                .optional()?;
            if same.is_none() {
                return Ok(false);
            }
            tx.execute("DELETE FROM chunk_refs WHERE doc_id = ?1", [doc.0])?;
            tx.execute("DELETE FROM ref_anchors WHERE doc_id = ?1", [doc.0])?;
            {
                let mut m = tx.prepare(
                    "INSERT INTO chunk_refs(chunk_id, doc_id, kind, key, scope, start_offset, end_offset)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                )?;
                for x in mentions {
                    m.execute(params![
                        x.chunk,
                        doc.0,
                        x.kind.as_str(),
                        x.key,
                        x.scope,
                        x.start as i64,
                        x.end as i64
                    ])?;
                }
                let mut a = tx
                    .prepare("INSERT INTO ref_anchors(chunk_id, doc_id, key) VALUES (?1, ?2, ?3)")?;
                for x in anchors {
                    a.execute(params![x.chunk, doc.0, x.key])?;
                }
            }
            tx.execute(
                "INSERT INTO doc_refs(doc_id, version, name_key) VALUES (?1, ?2, ?3)
                 ON CONFLICT(doc_id) DO UPDATE SET version = excluded.version,
                     name_key = excluded.name_key",
                params![doc.0, REFS_VERSION, name_key(file_name)],
            )?;
            tx.commit()?;
            Ok(true)
        })
    }

    /// Refreshes up to `limit` indexed documents with no `doc_refs` row, or one extracted by an
    /// older `REFS_VERSION`. Returns how many were written; a document whose refresh fails is
    /// logged by id and skipped, and the next call retries it.
    pub fn refresh_stale_refs(&self, limit: usize) -> Result<usize, StorageError> {
        let stale: Vec<i64> = self.read(|c| {
            c.prepare_cached(
                "SELECT d.id FROM documents d LEFT JOIN doc_refs r ON r.doc_id = d.id
                 WHERE d.status = 'indexed' AND (r.doc_id IS NULL OR r.version < ?2)
                 ORDER BY d.id LIMIT ?1",
            )?
            .query_map(
                params![i64::try_from(limit).unwrap_or(i64::MAX), REFS_VERSION],
                |r| r.get(0),
            )?
            .collect()
        })?;
        let mut written = 0;
        for id in stale {
            // One document that keeps failing must not hold back the rest of the batch.
            match self.refresh_refs(DocId(id)) {
                Ok(w) => written += usize::from(w),
                Err(e) => tracing::warn!(doc_id = id, error = %e, "references not refreshed"),
            }
        }
        Ok(written)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn chunk(id: i64, section: Option<&str>, text: &str) -> RefChunk {
        RefChunk {
            id,
            section_path: section.map(str::to_owned),
            text: text.to_owned(),
            start_offset: id * 10_000,
        }
    }

    /// `(key, scope, matched text)` of each mention in one chunk of `text`.
    fn mentions(text: &str) -> Vec<(String, Option<String>, String)> {
        let (m, _) = extract(&[chunk(1, None, text)]);
        m.into_iter()
            .map(|m| {
                let s: String = text.chars().skip(m.start).take(m.end - m.start).collect();
                (m.key, m.scope, s)
            })
            .collect()
    }

    fn keys(text: &str) -> Vec<String> {
        mentions(text).into_iter().map(|m| m.0).collect()
    }

    fn anchors(chunks: &[RefChunk]) -> Vec<(i64, String)> {
        extract(chunks)
            .1
            .into_iter()
            .map(|a| (a.chunk, a.key))
            .collect()
    }

    #[test]
    fn patterns_compile() {
        assert!(PATTERNS.is_some());
    }

    #[test]
    fn name_key_folds_case_separators_and_the_extension() {
        assert_eq!(name_key("Q3_Budget - Review.DOCX"), "q3 budget review");
        assert_eq!(name_key("근로기준법"), "근로기준법");
        assert_eq!(
            name_key(&"근로기준법.md".nfd().collect::<String>()),
            "근로기준법"
        );
        assert_eq!(name_key("Act No. 5"), "act no. 5");
        assert_eq!(name_key("archive.tar.gz"), "archive.tar");
        assert_eq!(name_key(".env"), ".env");
    }

    #[test]
    fn numbers_convert_to_ascii() {
        assert_eq!(cjk_number("三十九"), Some(39));
        assert_eq!(cjk_number("六十"), Some(60));
        assert_eq!(cjk_number("十"), Some(10));
        assert_eq!(cjk_number("一百零五"), Some(105));
        assert_eq!(cjk_number("两千"), Some(2000));
        assert_eq!(number("A").as_deref(), Some("a"));
        assert_eq!(number("2.1").as_deref(), Some("2.1"));
    }

    #[test]
    fn korean_mentions() {
        assert_eq!(
            mentions("제60조제1항에 따라 제60조의2 및 별표 1을 적용한다. 대표 3명, 표 2, 그림 4."),
            [
                ("art:60".into(), None, "제60조제1항".into()),
                ("art:60-2".into(), None, "제60조의2".into()),
                ("annex:1".into(), None, "별표 1".into()),
                ("table:2".into(), None, "표 2".into()),
                ("fig:4".into(), None, "그림 4".into()),
            ]
        );
        assert_eq!(keys("제2장 제3절"), ["chap:2", "sec:3"]);
    }

    #[test]
    fn japanese_mentions() {
        assert_eq!(
            mentions("第三十九条第一項及び別表第一、第十条の二、表3、図2"),
            [
                ("art:39".into(), None, "第三十九条第一項".into()),
                ("annex:1".into(), None, "別表第一".into()),
                ("art:10-2".into(), None, "第十条の二".into()),
                ("table:3".into(), None, "表3".into()),
                ("fig:2".into(), None, "図2".into()),
            ]
        );
    }

    #[test]
    fn chinese_mentions() {
        assert_eq!(
            mentions("依照第六十条和第三十九条第一款以及附件一"),
            [
                ("art:60".into(), None, "第六十条".into()),
                ("art:39".into(), None, "第三十九条第一款".into()),
                ("annex:1".into(), None, "附件一".into()),
            ]
        );
        assert_eq!(keys("第二章 第三节"), ["chap:2", "sec:3"]);
    }

    #[test]
    fn english_mentions() {
        assert_eq!(
            mentions("See Section 2.1(a), Sections 5.5 and 5.6, Annex A and Table 3."),
            [
                ("sec:2.1".into(), None, "Section 2.1(a)".into()),
                ("sec:5.5".into(), None, "Sections 5.5".into()),
                ("sec:5.6".into(), None, "5.6".into()),
                ("annex:a".into(), None, "Annex A".into()),
                ("table:3".into(), None, "Table 3".into()),
            ]
        );
        // A singular label takes one number; a lowercase letter is no annex; no word inside
        // another word.
        assert_eq!(keys("Article 4 and 5"), ["art:4"]);
        assert_eq!(
            keys("schedule a meeting in subsection 5"),
            Vec::<String>::new()
        );
        assert_eq!(
            keys("§ 7, Fig. 2, chapter 3, Exhibit B"),
            ["sec:7", "fig:2", "chap:3", "annex:b"]
        );
    }

    #[test]
    fn file_mentions_and_cross_document_scope() {
        assert_eq!(
            mentions("「근로기준법」 제60조와 『시행령』, budget/Q3_plan.PDF 참조"),
            [
                ("근로기준법".into(), None, "「근로기준법」".into()),
                ("시행령".into(), None, "『시행령』".into()),
                ("q3 plan".into(), None, "budget/Q3_plan.PDF".into()),
                ("art:60".into(), Some("근로기준법".into()), "제60조".into()),
            ]
        );
        // Too far from the title to be its article.
        assert_eq!(mentions("「근로기준법」에 따른 제60조")[1].1, None);
        let (m, _) = extract(&[chunk(1, None, "see report.pdf")]);
        assert_eq!(m[0].kind, RefKind::File);
    }

    #[test]
    fn anchors_from_section_paths_and_heading_lines() {
        let chunks = [
            chunk(
                1,
                Some("제1장 총칙 > 제3조(목적)"),
                "제3조(목적) 이 법은...\n제3조에 따라 정한다.\n제4조 (정의)",
            ),
            chunk(2, Some("제1장 총칙 > 제3조(목적)"), "계속"),
            chunk(3, None, "第三十九条　使用者は\n別表第一\n第六十条 用人单位"),
            chunk(
                4,
                Some("2. Terms > 2.1. Grants"),
                "Section 5 Payment\nSection 5 of the Agreement\n[별표 1]\nAnnex A\nTable 3: Rates",
            ),
        ];
        assert_eq!(
            anchors(&chunks),
            [
                (1, "chap:1".into()),
                (1, "art:3".into()),
                (1, "art:4".into()),
                (3, "art:39".into()),
                (3, "annex:1".into()),
                (3, "art:60".into()),
                (4, "sec:2".into()),
                (4, "sec:2.1".into()),
                (4, "sec:5".into()),
                (4, "annex:1".into()),
                (4, "annex:a".into()),
                (4, "table:3".into()),
            ]
        );
    }

    #[test]
    fn a_heading_in_two_places_is_two_anchors_and_an_overlap_is_one() {
        // 본칙 and 부칙 each have a 제1조.
        let two = [
            chunk(1, Some("본칙 > 제1조(목적)"), "본문"),
            chunk(2, Some("부칙 > 제1조(시행일)"), "부칙"),
        ];
        assert_eq!(anchors(&two), [(1, "art:1".into()), (2, "art:1".into())]);
        // The same line at the same document offset, repeated by the chunk overlap.
        let mut a = chunk(1, None, "앞\n제5조(기간) 내용");
        let mut b = chunk(2, None, "제5조(기간) 내용");
        a.start_offset = 0;
        b.start_offset = 2;
        assert_eq!(anchors(&[a, b]), [(1, "art:5".into())]);
    }

    #[test]
    fn a_defined_term_anchors_its_definition_and_marks_later_uses() {
        let chunks = [
            chunk(1, None, "Uses of Effective Date before it is defined."),
            chunk(
                2,
                None,
                "\"Effective Date\" means the first day. “근로계약기간”이란 기간을 말한다.",
            ),
            chunk(
                3,
                None,
                "On the Effective Date and the Effective Date again; 근로계약기간 동안.",
            ),
            chunk(
                4,
                None,
                "「労働契約期間」とは期間をいう。“Fee” means money; Fee",
            ),
        ];
        let (m, a) = extract(&chunks);
        let a: Vec<(i64, String)> = a.into_iter().map(|a| (a.chunk, a.key)).collect();
        assert_eq!(
            a,
            [
                (2, "term:Effective Date".into()),
                (2, "term:근로계약기간".into()),
                (4, "term:労働契約期間".into()),
                (4, "term:Fee".into()),
            ]
        );
        let terms: Vec<(i64, String, usize)> = m
            .into_iter()
            .filter(|m| m.kind == RefKind::Term)
            .map(|m| (m.chunk, m.key, m.start))
            .collect();
        // One per chunk and term, after the definition; "Fee" is one word, too short to follow.
        assert_eq!(
            terms,
            [
                (3, "term:Effective Date".into(), 7),
                (3, "term:근로계약기간".into(), 52),
            ]
        );
    }

    use crate::ingest::chunker::Chunk;
    use crate::ingest::hash::{FileStat, FileState};
    use crate::storage::db::tests::temp_db;
    use crate::storage::db::ChunkId;
    use crate::storage::doc_terms::tests::folder;
    use crate::storage::documents::MoveCandidate;
    use crate::storage::vector_store::{Reference, SearchFilter, DIM};
    use sha2::{Digest, Sha256};

    /// `(section path, text)` per chunk, indexed as `rel` with file hash `[sha; 32]`.
    pub(crate) fn index(
        db: &Db,
        folder: i64,
        rel: &str,
        parts: &[(Option<&str>, &str)],
        sha: u8,
    ) -> DocId {
        let doc = db.insert_pending_document(folder, rel, "txt").unwrap();
        reindex(db, doc, parts, sha);
        doc
    }

    fn reindex(db: &Db, doc: DocId, parts: &[(Option<&str>, &str)], sha: u8) {
        let chunks: Vec<Chunk> = parts
            .iter()
            .enumerate()
            .map(|(i, (section, t))| Chunk {
                doc_id: doc,
                chunk_index: i as u32,
                page: None,
                section_path: section.map(str::to_owned),
                start_offset: i as u32 * 1000,
                end_offset: i as u32 * 1000 + t.chars().count() as u32,
                bbox: None,
                text: (*t).to_string(),
                sha256: Sha256::digest(t.as_bytes()).into(),
            })
            .collect();
        let state = FileState {
            stat: FileStat {
                size: 1,
                mtime_ns: 1,
            },
            sha256: [sha; 32],
        };
        let vectors = vec![vec![0.0; DIM]; chunks.len()];
        db.replace_chunks(doc, &state, &[], &chunks, &vectors)
            .unwrap();
    }

    fn chunk_ids(db: &Db, doc: DocId) -> Vec<ChunkId> {
        db.read(|c| {
            c.prepare("SELECT id FROM chunks WHERE doc_id = ?1 ORDER BY chunk_index")?
                .query_map([doc.0], |r| Ok(ChunkId(r.get(0)?)))?
                .collect()
        })
        .unwrap()
    }

    fn refs(db: &Db, from: ChunkId) -> Vec<Reference> {
        db.references(&[from], &SearchFilter::default()).unwrap()
    }

    fn rows(db: &Db, table: &str) -> i64 {
        db.read(|c| c.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)))
            .unwrap()
    }

    /// The numbers of the articles are only in `word/numbering.xml` (ADR-140).
    #[test]
    fn a_reference_leads_to_an_automatically_numbered_article() {
        use crate::ingest::chunker::{chunk, CharApprox, ChunkerConfig};
        use crate::ingest::parser::tests::{fixture, item, numbered_docx, p};
        use crate::ingest::parser::ParserRegistry;

        let articles = [
            "(목적) 이 계약은 보관 업무를 정한다.",
            "(기간) 기간은 두 해로 한다.",
            "(해지) 한 달 전에 서면으로 알린다.",
            "(정산) 제3조에 따른 해지에는 남은 요금을 돌려준다.",
        ];
        let headings = articles.map(|a| {
            let (title, text) = a.split_once(' ').unwrap();
            p(Some("Heading1"), title) + &p(None, text)
        });
        let paragraphs = articles.map(|a| item(4, a));
        for (n, body) in [headings.concat(), paragraphs.concat()].iter().enumerate() {
            let (_dir, path) = fixture(&numbered_docx(body), "contract.docx");
            let doc = ParserRegistry::new().parse(&path).unwrap();
            let (_db_dir, db) = temp_db();
            let f = folder(&db, "/f");
            let id = db
                .insert_pending_document(f, "contract.docx", "docx")
                .unwrap();
            // Small enough for one article in a chunk.
            let cfg = ChunkerConfig {
                target_tokens: 8,
                max_tokens: 16,
                overlap_tokens: 0,
            };
            let chunks = chunk(id, &doc, &cfg, &CharApprox);
            let parts: Vec<_> = chunks
                .iter()
                .map(|c| (c.section_path.as_deref(), c.text.as_str()))
                .collect();
            reindex(&db, id, &parts, 1);
            assert!(db.refresh_refs(id).unwrap());
            let at = |text: &str| {
                let i = parts.iter().position(|(_, t)| t.contains(text)).unwrap();
                chunk_ids(&db, id)[i]
            };
            let found = refs(&db, at("제3조에 따른"));
            assert_eq!(found.len(), 1, "form {n}");
            assert_eq!(found[0].target, Some(at("한 달 전에")), "form {n}");
        }
    }

    /// A law with articles and an annex, and a guide that cites it and a report by name.
    fn library(db: &Db) -> (DocId, DocId, DocId) {
        let f = folder(db, "/f");
        let law = index(
            db,
            f,
            "Law/근로기준법.txt",
            &[
                (
                    Some("제1장 총칙 > 제60조(연차 유급휴가)"),
                    "제60조(연차 유급휴가) 사용자는 별표 1에 따른다.",
                ),
                (None, "[별표 1]\n휴가 일수"),
            ],
            1,
        );
        let guide = index(
            db,
            f,
            "guide.txt",
            &[(None, "「근로기준법」 제60조와 report.pdf 참조")],
            1,
        );
        let report = index(db, f, "Report.pdf", &[(None, "Figures")], 1);
        for d in [law, guide, report] {
            assert!(db.refresh_refs(d).unwrap());
        }
        (law, guide, report)
    }

    #[test]
    fn edges_resolve_in_the_same_document_across_documents_and_to_files() {
        let (_dir, db) = temp_db();
        let (law, guide, report) = library(&db);
        let law_chunks = chunk_ids(&db, law);
        let from = chunk_ids(&db, guide)[0];
        assert_eq!(
            refs(&db, from),
            [
                Reference {
                    from,
                    kind: RefKind::File,
                    target_doc: law,
                    target: None
                },
                Reference {
                    from,
                    kind: RefKind::Section,
                    target_doc: law,
                    target: Some(law_chunks[0])
                },
                Reference {
                    from,
                    kind: RefKind::File,
                    target_doc: report,
                    target: None
                },
            ]
        );
        // 별표 1 in the law's own text; its own article heading names no other passage.
        assert_eq!(
            refs(&db, law_chunks[0]),
            [Reference {
                from: law_chunks[0],
                kind: RefKind::Section,
                target_doc: law,
                target: Some(law_chunks[1])
            }]
        );
        // Ordered by the sources given, then by place; a target already seen is not repeated.
        let both = db
            .references(&[law_chunks[0], from], &SearchFilter::default())
            .unwrap();
        assert_eq!(both.len(), 4);
        assert_eq!(both[0].from, law_chunks[0]);
    }

    #[test]
    fn ambiguous_keys_and_names_resolve_to_nothing() {
        let (_dir, db) = temp_db();
        let f = folder(&db, "/f");
        let g = folder(&db, "/g");
        let law = index(
            &db,
            f,
            "law.txt",
            &[
                (Some("본칙 > 제1조(목적)"), "목적"),
                (Some("부칙 > 제1조(시행일)"), "시행일"),
                (None, "제1조에 따라 a.txt를 본다."),
            ],
            1,
        );
        index(&db, f, "a.txt", &[(None, "x")], 1);
        index(&db, g, "A.md", &[(None, "y")], 1);
        db.refresh_stale_refs(16).unwrap();
        assert!(refs(&db, chunk_ids(&db, law)[2]).is_empty());
    }

    #[test]
    fn the_filter_keeps_only_targets_it_passes() {
        let (_dir, db) = temp_db();
        let (law, guide, _) = library(&db);
        let from = chunk_ids(&db, guide)[0];
        let only = |docs: Vec<i64>| SearchFilter {
            docs: Some(docs),
            ..Default::default()
        };
        assert!(db
            .references(&[from], &only(vec![guide.0]))
            .unwrap()
            .is_empty());
        let r = db.references(&[from], &only(vec![law.0])).unwrap();
        assert_eq!(r.len(), 2);
        // A phrase filters a passage target, not a whole document.
        let phrased = SearchFilter {
            phrases: vec!["사용자는".into()],
            ..Default::default()
        };
        assert_eq!(db.references(&[from], &phrased).unwrap().len(), 3);
        let phrased = SearchFilter {
            phrases: vec!["nowhere".into()],
            ..Default::default()
        };
        let r = db.references(&[from], &phrased).unwrap();
        assert!(r.iter().all(|r| r.target.is_none()) && r.len() == 2);
    }

    #[test]
    fn edges_go_with_the_document_and_come_back_on_reindex_never_stale() {
        let (_dir, db) = temp_db();
        let (law, guide, report) = library(&db);
        let from = chunk_ids(&db, guide)[0];
        reindex(&db, law, &[(None, "제60조(연차) 새 본문")], 2);
        assert_eq!(rows(&db, "doc_refs"), 2);
        assert_eq!(
            refs(&db, from).len(),
            1,
            "only the report until the law is refreshed"
        );
        assert_eq!(db.refresh_stale_refs(16).unwrap(), 1);
        assert_eq!(db.refresh_stale_refs(16).unwrap(), 0);
        let target = Some(chunk_ids(&db, law)[0]);
        assert!(refs(&db, from).iter().any(|r| r.target == target));

        // Changed between the read and the write: nothing is written.
        let snap = db.refs_snapshot(law).unwrap().unwrap();
        reindex(&db, law, &[(None, "다른 본문")], 2);
        assert!(!db.store_refs(law, &snap, &[], &[]).unwrap());
        assert_eq!(rows(&db, "doc_refs"), 2);
        assert!(!db.refresh_refs(DocId(999)).unwrap());

        // An older version is refreshed.
        db.write(|c| c.execute("UPDATE doc_refs SET version = 0", []))
            .unwrap();
        assert_eq!(db.refresh_stale_refs(16).unwrap(), 3);

        for d in [law, guide, report] {
            db.delete_document(d).unwrap();
        }
        for t in ["doc_refs", "chunk_refs", "ref_anchors"] {
            assert_eq!(rows(&db, t), 0, "{t}");
        }
    }

    #[test]
    fn edges_still_resolve_after_a_move_and_a_file_reference_follows_a_rename() {
        let (_dir, db) = temp_db();
        let (law, guide, report) = library(&db);
        let from = chunk_ids(&db, guide)[0];
        let f = folder(&db, "/f");
        let relink = |doc: DocId, old: &str, new: &str| {
            let c = MoveCandidate {
                doc_id: doc,
                folder_id: f,
                root: "/f".into(),
                rel_path: old.into(),
                sha256: [1; 32],
            };
            assert!(db.relink_document(&c, f, new, None).unwrap());
        };
        relink(law, "Law/근로기준법.txt", "Archive/근로기준법.txt");
        relink(guide, "guide.txt", "Notes/guide v2.txt");
        assert_eq!(refs(&db, from).len(), 3);
        relink(report, "Report.pdf", "Final.pdf");
        assert_eq!(refs(&db, from).len(), 2, "report.pdf names no document now");
        let other = index(&db, f, "x.txt", &[(None, "see final.pdf")], 1);
        db.refresh_refs(other).unwrap();
        let r = refs(&db, chunk_ids(&db, other)[0]);
        assert_eq!((r.len(), r[0].target_doc), (1, report));
    }
}
