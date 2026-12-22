// SPDX-License-Identifier: GPL-3.0-or-later
//! Search-box operators: `penalty ext:pdf folder:Contracts after:2025-01` becomes the free
//! text `penalty` plus a [`SearchFilter`]. Anything that does not parse as an operator stays text.

use std::fmt;
use std::path::Path;

use serde::{Serialize, Serializer};
use unicode_normalization::UnicodeNormalization;

use crate::storage::documents::FolderInfo;
use crate::storage::history::Snapshot;
use crate::storage::vector_store::{KindFilter, SearchFilter};

/// A parsed operator, shown as a chip in the search field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(tag = "key", content = "value", rename_all = "camelCase")]
pub enum QueryFilter {
    Type(KindFilter),
    /// Lowercase, without the dot.
    Ext(String),
    /// Matches a folder label, or part of the folder's name, ignoring case.
    Folder(String),
    After(DatePrefix),
    Before(DatePrefix),
    /// New, changed, or renamed in the change history since then.
    Changed(ChangedSince),
}

/// `changed:7d` (the last N days, 1 to 3650) or `changed:<snapshot name>`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export, type = "string"))]
pub enum ChangedSince {
    Days(u32),
    /// Matches a snapshot name, ignoring case.
    Snapshot(String),
}

impl ChangedSince {
    fn parse(value: &str) -> Option<Self> {
        let days = value
            .strip_suffix(['d', 'D'])
            .filter(|n| !n.is_empty() && n.len() <= 4 && n.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|n| n.parse().ok());
        match days {
            Some(n @ 1..=3650) => Some(Self::Days(n)),
            Some(_) => None,
            None => (!value.is_empty()).then(|| Self::Snapshot(value.to_string())),
        }
    }
}

impl fmt::Display for ChangedSince {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Days(n) => write!(f, "{n}d"),
            Self::Snapshot(v) if v.contains(char::is_whitespace) => write!(f, "\"{v}\""),
            Self::Snapshot(v) => f.write_str(v),
        }
    }
}

/// As typed, such as `7d`.
impl Serialize for ChangedSince {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

/// `YYYY`, `YYYY-MM`, or `YYYY-MM-DD`; both `after:` and `before:` compare against its first
/// instant, so `after:` is inclusive and `before:` exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export, type = "string"))]
pub struct DatePrefix {
    year: i32,
    month: Option<u32>,
    day: Option<u32>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ParsedQuery {
    /// Words and phrase contents, for embedding and keyword search.
    pub text: String,
    /// Quoted phrases; a hit must contain each one.
    pub phrases: Vec<String>,
    pub filters: Vec<QueryFilter>,
}

/// The result is in NFC, as indexed text is.
pub fn parse(input: &str) -> ParsedQuery {
    let input: String = input.nfc().collect();
    let mut q = ParsedQuery::default();
    let mut text: Vec<&str> = Vec::new();
    let mut rest = input.trim_start();
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix(QUOTES) {
            let (phrase, after) = quoted(r);
            if !phrase.trim().is_empty() {
                text.push(phrase);
                q.phrases.push(phrase.to_string());
            }
            rest = after.trim_start();
            continue;
        }
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let (raw, value, after) = match rest[..end].split_once(':') {
            Some((key, v)) if v.starts_with(QUOTES) => {
                let open = v.chars().next().map_or(0, char::len_utf8);
                let (inner, after) = quoted(&rest[key.len() + 1 + open..]);
                (&rest[..rest.len() - after.len()], Some((key, inner)), after)
            }
            Some((key, v)) => (&rest[..end], Some((key, v)), &rest[end..]),
            None => (&rest[..end], None, &rest[end..]),
        };
        match value.and_then(|(k, v)| operator(k, v)) {
            Some(f) if !q.filters.contains(&f) => q.filters.push(f),
            Some(_) => {}
            None => text.push(raw),
        }
        rest = after.trim_start();
    }
    q.text = text.join(" ");
    q
}

/// Straight and curly double quotes; macOS text fields turn a typed `"` into `“` or `”`.
const QUOTES: [char; 3] = ['"', '\u{201C}', '\u{201D}'];

/// Splits at the closing quote; an unclosed quote runs to the end (the user is still typing).
fn quoted(s: &str) -> (&str, &str) {
    s.split_once(QUOTES).unwrap_or((s, ""))
}

/// An operator as a chip: `text` is the canonical token the query carries for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct FilterChip {
    pub filter: QueryFilter,
    pub text: String,
}

/// The chip for `token` when it is exactly one operator and nothing else; `None` for text, an
/// invalid value, or a value that would not survive the round trip back to text.
pub fn parse_filter(token: &str) -> Option<FilterChip> {
    let q = parse(token);
    let [filter] = <[QueryFilter; 1]>::try_from(q.filters).ok()?;
    let text = filter.to_string();
    (q.text.is_empty() && parse(&text).filters == [filter.clone()])
        .then_some(FilterChip { filter, text })
}

fn operator(key: &str, value: &str) -> Option<QueryFilter> {
    let value = value.trim();
    let lower = value.to_lowercase();
    match key.to_lowercase().as_str() {
        "type" => Some(QueryFilter::Type(match lower.as_str() {
            "pdf" => KindFilter::Pdf,
            "doc" => KindFilter::Docx,
            "text" => KindFilter::Text,
            "image" => KindFilter::Image,
            _ => return None,
        })),
        "ext" => {
            let ext = lower.strip_prefix('.').unwrap_or(&lower);
            (!ext.is_empty() && ext.chars().all(char::is_alphanumeric))
                .then(|| QueryFilter::Ext(ext.to_string()))
        }
        "folder" => (!value.is_empty()).then(|| QueryFilter::Folder(value.to_string())),
        "after" => DatePrefix::parse(value).map(QueryFilter::After),
        "before" => DatePrefix::parse(value).map(QueryFilter::Before),
        "changed" => ChangedSince::parse(value).map(QueryFilter::Changed),
        _ => None,
    }
}

/// The token `parse` reads back as this filter; a value with whitespace is quoted.
impl fmt::Display for QueryFilter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Type(k) => write!(f, "type:{}", kind_name(*k)),
            Self::Ext(e) => write!(f, "ext:{e}"),
            Self::Folder(v) if v.contains(char::is_whitespace) => write!(f, "folder:\"{v}\""),
            Self::Folder(v) => write!(f, "folder:{v}"),
            Self::After(d) => write!(f, "after:{d}"),
            Self::Before(d) => write!(f, "before:{d}"),
            Self::Changed(c) => write!(f, "changed:{c}"),
        }
    }
}

fn kind_name(k: KindFilter) -> &'static str {
    match k {
        KindFilter::Pdf => "pdf",
        KindFilter::Docx => "doc",
        KindFilter::Text => "text",
        KindFilter::Image => "image",
    }
}

/// A date chip offered for `after:` or `before:`, named by the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub enum DatePreset {
    PastWeek,
    ThisMonth,
    ThisYear,
}

/// An autocomplete candidate for the search field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct FilterSuggestion {
    pub chip: FilterChip,
    /// Indexed documents with this extension; set for `ext:` only.
    pub count: Option<u32>,
    pub preset: Option<DatePreset>,
}

/// Folder labels of enabled folders, `exts` (extension, document count) as given, date
/// presets for the local day of `now_secs` (Unix seconds), `utc_offset_minutes` east of UTC,
/// then `changed:7d` and one `changed:` per snapshot.
pub fn suggestions(
    folders: &[FolderInfo],
    exts: &[(String, u32)],
    snapshots: &[Snapshot],
    now_secs: i64,
    utc_offset_minutes: i32,
) -> Vec<FilterSuggestion> {
    let item = |token: String, count, preset| {
        parse_filter(&token).map(|chip| FilterSuggestion {
            chip,
            count,
            preset,
        })
    };
    let mut out: Vec<FilterSuggestion> = Vec::new();
    for info in folders.iter().filter(|f| f.enabled) {
        // An unlabeled folder's label is its path; offer its name, which `folder:` also matches.
        let name = match Path::new(&info.label).file_name() {
            Some(n) if info.label == info.path => n.to_string_lossy().into_owned(),
            _ => info.label.clone(),
        };
        let quoted = format!("folder:\"{name}\"");
        if let Some(s) = item(quoted, None, None) {
            if !out.iter().any(|o| o.chip == s.chip) {
                out.push(s);
            }
        }
    }
    out.extend(
        exts.iter()
            .filter_map(|(e, n)| item(format!("ext:{e}"), Some(*n), None)),
    );
    let today = (now_secs + i64::from(utc_offset_minutes) * 60).div_euclid(86_400);
    let (y, m, _) = civil_from_days(today);
    let (wy, wm, wd) = civil_from_days(today - 7);
    let dates = [
        (
            "after",
            format!("{wy:04}-{wm:02}-{wd:02}"),
            DatePreset::PastWeek,
        ),
        ("after", format!("{y:04}-{m:02}"), DatePreset::ThisMonth),
        ("after", format!("{y:04}"), DatePreset::ThisYear),
        ("before", format!("{y:04}-{m:02}"), DatePreset::ThisMonth),
        ("before", format!("{y:04}"), DatePreset::ThisYear),
    ];
    out.extend(
        dates
            .into_iter()
            .filter_map(|(k, v, p)| item(format!("{k}:{v}"), None, Some(p))),
    );
    out.extend(item("changed:7d".into(), None, Some(DatePreset::PastWeek)));
    out.extend(snapshots.iter().filter_map(|s| {
        item(
            QueryFilter::Changed(ChangedSince::Snapshot(s.name.clone())).to_string(),
            None,
            None,
        )
    }));
    out
}

impl ParsedQuery {
    /// The filter for these operators. `None` when a `folder:` names no registered folder, so
    /// nothing can match. Dates resolve at local midnight, `utc_offset_minutes` east of UTC.
    pub fn filter(&self, folders: &[FolderInfo], utc_offset_minutes: i32) -> Option<SearchFilter> {
        let mut f = SearchFilter {
            phrases: self.phrases.clone(),
            ..SearchFilter::default()
        };
        let at = |d: &DatePrefix| d.unix_nanos(utc_offset_minutes);
        let mut wants_folder = false;
        for filter in &self.filters {
            match filter {
                QueryFilter::Type(k) => f.kinds.push(*k),
                QueryFilter::Ext(e) => f.exts.push(e.clone()),
                QueryFilter::Folder(term) => {
                    wants_folder = true;
                    let term = term.to_lowercase();
                    f.folders.extend(
                        folders
                            .iter()
                            .filter(|info| folder_matches(info, &term))
                            .map(|info| info.id),
                    );
                }
                QueryFilter::After(d) => {
                    f.modified_after = f.modified_after.max(Some(at(d)));
                }
                QueryFilter::Before(d) => {
                    f.modified_before = Some(f.modified_before.map_or(at(d), |b| b.min(at(d))));
                }
                // Needs the change history; see `changed_since`.
                QueryFilter::Changed(_) => {}
            }
        }
        (!wants_folder || !f.folders.is_empty()).then_some(f)
    }
}

impl ParsedQuery {
    /// The moment (Unix seconds) `changed:` operators ask for changes since, the latest when
    /// there are several; `None` without one. A name no snapshot has gives `i64::MAX`, so
    /// nothing matches.
    pub fn changed_since(&self, snapshots: &[Snapshot], now_secs: i64) -> Option<i64> {
        self.filters
            .iter()
            .filter_map(|f| match f {
                QueryFilter::Changed(ChangedSince::Days(n)) => {
                    Some(now_secs - i64::from(*n) * 86_400)
                }
                QueryFilter::Changed(ChangedSince::Snapshot(name)) => Some(
                    snapshots
                        .iter()
                        .find(|s| folded(&s.name) == folded(name))
                        .map_or(i64::MAX, |s| s.created_at),
                ),
                _ => None,
            })
            .max()
    }
}

/// Lowercase NFC, so a name from the file system matches one from a query.
fn folded(s: &str) -> String {
    s.nfc().collect::<String>().to_lowercase()
}

fn folder_matches(info: &FolderInfo, term: &str) -> bool {
    let name = Path::new(&info.path)
        .file_name()
        .map(|n| folded(&n.to_string_lossy()))
        .unwrap_or_default();
    folded(&info.label) == term || name.contains(term)
}

impl DatePrefix {
    fn parse(s: &str) -> Option<Self> {
        let mut parts = s.split('-');
        let num = |p: Option<&str>, len: usize| -> Option<Option<u32>> {
            match p {
                None => Some(None),
                Some(p) if p.len() == len && p.bytes().all(|b| b.is_ascii_digit()) => {
                    p.parse().ok().map(Some)
                }
                Some(_) => None,
            }
        };
        let year = num(parts.next(), 4)??;
        let month = num(parts.next(), 2)?;
        let day = num(parts.next(), 2)?;
        if parts.next().is_some() {
            return None;
        }
        let year = i32::try_from(year).ok()?;
        if month.is_some_and(|m| !(1..=12).contains(&m))
            || day.is_some_and(|d| d < 1 || d > days_in_month(year, month.unwrap_or(1)))
        {
            return None;
        }
        Some(Self { year, month, day })
    }

    /// The first instant of this period at local midnight, in ns since the Unix epoch.
    fn unix_nanos(&self, utc_offset_minutes: i32) -> i64 {
        let days = days_from_civil(self.year, self.month.unwrap_or(1), self.day.unwrap_or(1));
        (days * 86_400 - i64::from(utc_offset_minutes) * 60).saturating_mul(1_000_000_000)
    }
}

impl fmt::Display for DatePrefix {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}", self.year)?;
        if let Some(m) = self.month {
            write!(f, "-{m:02}")?;
        }
        if let Some(d) = self.day {
            write!(f, "-{d:02}")?;
        }
        Ok(())
    }
}

/// As typed, such as `2025-01`.
impl Serialize for DatePrefix {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        2 if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Days since 1970-01-01 (Howard Hinnant's `days_from_civil`).
fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = i64::from(y) - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (i64::from(m) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// (year, month, day) of a day count since 1970-01-01 (Howard Hinnant's `civil_from_days`).
pub(crate) fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::documents::FolderStatus;

    const NS: i64 = 1_000_000_000;

    fn date(year: i32, month: Option<u32>, day: Option<u32>) -> DatePrefix {
        DatePrefix { year, month, day }
    }

    fn folder(id: i64, path: &str, label: &str) -> FolderInfo {
        FolderInfo {
            id,
            path: path.into(),
            label: label.into(),
            status: FolderStatus::Active,
            enabled: true,
            documents: 0,
            failed: 0,
            skipped: 0,
            index_datasets: false,
        }
    }

    #[test]
    fn splits_the_example_into_text_and_filters() {
        let q = parse("penalty ext:pdf folder:Contracts after:2025-01");
        assert_eq!(q.text, "penalty");
        assert_eq!(
            q.filters,
            vec![
                QueryFilter::Ext("pdf".into()),
                QueryFilter::Folder("Contracts".into()),
                QueryFilter::After(date(2025, Some(1), None)),
            ]
        );
    }

    #[test]
    fn plain_text_has_no_filters() {
        let q = parse("  late   payment fee ");
        assert_eq!(q.text, "late payment fee");
        assert!(q.filters.is_empty() && q.phrases.is_empty());
    }

    #[test]
    fn maps_every_type() {
        let q = parse("type:pdf type:doc type:text type:image");
        assert_eq!(
            q.filters,
            [
                KindFilter::Pdf,
                KindFilter::Docx,
                KindFilter::Text,
                KindFilter::Image
            ]
            .map(QueryFilter::Type)
        );
        assert_eq!(q.text, "");
    }

    #[test]
    fn an_unknown_type_stays_text() {
        let q = parse("type:video clip");
        assert_eq!(q.text, "type:video clip");
        assert!(q.filters.is_empty());
    }

    #[test]
    fn keys_and_values_ignore_case() {
        let q = parse("TYPE:PDF Ext:.MD");
        assert_eq!(
            q.filters,
            vec![
                QueryFilter::Type(KindFilter::Pdf),
                QueryFilter::Ext("md".into())
            ]
        );
    }

    #[test]
    fn an_ext_with_symbols_or_no_value_stays_text() {
        let q = parse("ext:p*f ext:");
        assert_eq!(q.text, "ext:p*f ext:");
        assert!(q.filters.is_empty());
    }

    #[test]
    fn unknown_operators_and_urls_stay_text() {
        let q = parse("author:kim https://example.com 10:30");
        assert_eq!(q.text, "author:kim https://example.com 10:30");
        assert!(q.filters.is_empty());
    }

    #[test]
    fn quoted_phrases_are_text_and_must_match() {
        let q = parse("\"late fee\" invoice \"net 30\"");
        assert_eq!(q.text, "late fee invoice net 30");
        assert_eq!(q.phrases, vec!["late fee", "net 30"]);
    }

    #[test]
    fn curly_quotes_work_like_straight_ones() {
        let q = parse("\u{201C}late fee\u{201D} folder:\u{201C}Tax Returns\u{201D}");
        assert_eq!(q.phrases, vec!["late fee"]);
        assert_eq!(q.filters, vec![QueryFilter::Folder("Tax Returns".into())]);
        assert_eq!(q.text, "late fee");
    }

    #[test]
    fn an_operator_inside_quotes_is_part_of_the_phrase() {
        let q = parse("\"ext:pdf report\"");
        assert!(q.filters.is_empty());
        assert_eq!(q.phrases, vec!["ext:pdf report"]);
    }

    #[test]
    fn an_unclosed_quote_runs_to_the_end() {
        let q = parse("fee \"net 30 days");
        assert_eq!(q.text, "fee net 30 days");
        assert_eq!(q.phrases, vec!["net 30 days"]);
    }

    #[test]
    fn empty_quotes_are_dropped() {
        let q = parse("\"\" fee \"  \"");
        assert_eq!(q.text, "fee");
        assert!(q.phrases.is_empty());
    }

    #[test]
    fn a_quoted_folder_may_contain_spaces() {
        let q = parse("folder:\"Tax Returns\" refund");
        assert_eq!(q.filters, vec![QueryFilter::Folder("Tax Returns".into())]);
        assert_eq!(q.text, "refund");
    }

    #[test]
    fn parses_all_three_date_forms() {
        let q = parse("after:2024 before:2025-03 after:2024-02-29");
        assert_eq!(
            q.filters,
            vec![
                QueryFilter::After(date(2024, None, None)),
                QueryFilter::Before(date(2025, Some(3), None)),
                QueryFilter::After(date(2024, Some(2), Some(29))),
            ]
        );
    }

    #[test]
    fn invalid_dates_stay_text() {
        for bad in [
            "after:2025-13",
            "after:2025-02-29",
            "before:25-01",
            "before:2025-1",
            "after:2025-01-01-01",
            "after:2025/01",
            "after:yesterday",
        ] {
            let q = parse(bad);
            assert_eq!(q.text, bad, "{bad}");
            assert!(q.filters.is_empty(), "{bad}");
        }
    }

    #[test]
    fn duplicate_operators_give_one_chip() {
        let q = parse("ext:pdf ext:PDF");
        assert_eq!(q.filters, vec![QueryFilter::Ext("pdf".into())]);
    }

    #[test]
    fn non_ascii_text_and_full_width_spaces_split() {
        let q = parse("위약금\u{3000}ext:hwp 계약");
        assert_eq!(q.text, "위약금 계약");
        assert_eq!(q.filters, vec![QueryFilter::Ext("hwp".into())]);
    }

    #[test]
    fn chips_serialize_as_key_and_value() {
        let v = serde_json::to_value(parse("type:doc before:2025-01-05").filters).unwrap();
        assert_eq!(
            v,
            serde_json::json!([
                {"key": "type", "value": "doc"},
                {"key": "before", "value": "2025-01-05"},
            ])
        );
    }

    #[test]
    fn dates_resolve_to_local_midnight() {
        let q = parse("after:2025-01 before:2025-01-02");
        let utc = q.filter(&[], 0).unwrap();
        assert_eq!(utc.modified_after, Some(1_735_689_600 * NS));
        assert_eq!(utc.modified_before, Some((1_735_689_600 + 86_400) * NS));
        // Seoul is UTC+9, so its midnight is 9 hours earlier.
        let seoul = q.filter(&[], 540).unwrap();
        assert_eq!(seoul.modified_after, Some((1_735_689_600 - 9 * 3600) * NS));
    }

    #[test]
    fn repeated_dates_keep_the_narrowest_range_and_lists_union() {
        let f = parse("after:2020 after:2024 before:2026 before:2025 ext:md type:text type:pdf")
            .filter(&[], 0)
            .unwrap();
        assert_eq!(
            f.modified_after,
            Some(days_from_civil(2024, 1, 1) * 86_400 * NS)
        );
        assert_eq!(
            f.modified_before,
            Some(days_from_civil(2025, 1, 1) * 86_400 * NS)
        );
        assert_eq!(f.exts, vec!["md"]);
        assert_eq!(f.kinds, vec![KindFilter::Text, KindFilter::Pdf]);
    }

    #[test]
    fn every_chip_round_trips_through_its_text() {
        for (token, text) in [
            ("type:doc", "type:doc"),
            ("TYPE:Image", "type:image"),
            ("Ext:.MD", "ext:md"),
            ("folder:Contracts", "folder:Contracts"),
            ("folder:\"Tax Returns\"", "folder:\"Tax Returns\""),
            (
                "folder:\u{201C}Tax Returns\u{201D}",
                "folder:\"Tax Returns\"",
            ),
            ("folder:\"Receipts\"", "folder:Receipts"),
            ("after:2024-02-29", "after:2024-02-29"),
            ("before:2025", "before:2025"),
            ("changed:7D", "changed:7d"),
            ("changed:\"Before trip\"", "changed:\"Before trip\""),
            ("changed:Q4", "changed:Q4"),
        ] {
            let chip = parse_filter(token).unwrap_or_else(|| panic!("{token}"));
            assert_eq!(chip.text, text, "{token}");
            assert_eq!(parse(&chip.text).filters, vec![chip.filter.clone()]);
            assert_eq!(parse(&chip.text).text, "");
            assert_eq!(parse_filter(&chip.text), Some(chip));
        }
    }

    #[test]
    fn a_query_of_chip_texts_parses_back_to_the_same_chips() {
        let q = parse("fee folder:\"Tax Returns\" ext:pdf after:2025-01 type:text");
        let text: Vec<String> = q.filters.iter().map(ToString::to_string).collect();
        let back = parse(&format!("{} {}", text.join(" "), q.text));
        assert_eq!((back.filters, back.text), (q.filters, q.text));
    }

    #[test]
    fn only_a_lone_valid_operator_becomes_a_chip() {
        for token in [
            "fee",
            "ext:pdf fee",
            "ext:pdf ext:md",
            "\"ext:pdf\"",
            "folder:\"a\"b\"",
            "folder:\"\"",
            "type:video",
            "after:2025-13",
            "after:2025-02-29",
            "after:2025-04-31",
            "before:2025-00",
            "before:25-01",
            "after:2025-1-5",
            "after:tomorrow",
            "changed:0d",
            "changed:3651d",
            "changed:\"\"",
        ] {
            assert_eq!(parse_filter(token), None, "{token}");
        }
    }

    #[test]
    fn suggests_folders_extensions_and_dates() {
        let mut off = folder(4, "/Users/u/Old", "Old");
        off.enabled = false;
        let folders = [
            folder(1, "/Users/u/Work Contracts", "Work Contracts"),
            folder(2, "/Users/u/tax-2024", "/Users/u/tax-2024"),
            folder(3, "/Users/u/Other/Work Contracts", "Work Contracts"),
            off,
            folder(5, "/Users/u/q", "say \"hi\" there"),
        ];
        let exts = [("pdf".to_string(), 12), ("p*f".to_string(), 1)];
        // 2024-12-31 20:00 UTC is already 2025-01-01 in Seoul.
        let now = days_from_civil(2024, 12, 31) * 86_400 + 20 * 3600;
        let got: Vec<(String, Option<u32>, Option<DatePreset>)> =
            suggestions(&folders, &exts, &[snapshot("Before trip", 0)], now, 540)
                .into_iter()
                .map(|s| (s.chip.text, s.count, s.preset))
                .collect();
        let s = |t: &str| t.to_string();
        assert_eq!(
            got,
            vec![
                (s("folder:\"Work Contracts\""), None, None),
                (s("folder:tax-2024"), None, None),
                (s("ext:pdf"), Some(12), None),
                (s("after:2024-12-25"), None, Some(DatePreset::PastWeek)),
                (s("after:2025-01"), None, Some(DatePreset::ThisMonth)),
                (s("after:2025"), None, Some(DatePreset::ThisYear)),
                (s("before:2025-01"), None, Some(DatePreset::ThisMonth)),
                (s("before:2025"), None, Some(DatePreset::ThisYear)),
                (s("changed:7d"), None, Some(DatePreset::PastWeek)),
                (s("changed:\"Before trip\""), None, None),
            ]
        );
        let utc = suggestions(&[], &[], &[], now, 0);
        assert_eq!(utc[0].chip.text, "after:2024-12-24");
        assert_eq!(utc[2].chip.text, "after:2024");
    }

    fn snapshot(name: &str, created_at: i64) -> Snapshot {
        Snapshot {
            id: 1,
            name: name.into(),
            created_at,
        }
    }

    #[test]
    fn changed_resolves_days_and_snapshots_to_the_latest_moment() {
        let snaps = [snapshot("Before trip", 5_000), snapshot("Q4", 9_000)];
        let since = |q: &str| parse(q).changed_since(&snaps, 1_000_000);
        assert_eq!(since("fee"), None);
        assert_eq!(since("changed:7d fee"), Some(1_000_000 - 7 * 86_400));
        assert_eq!(since("changed:\"before TRIP\""), Some(5_000));
        assert_eq!(since("changed:q4 changed:\"Before trip\""), Some(9_000));
        assert_eq!(since("changed:missing"), Some(i64::MAX));
        // `changed:` leaves the metadata filter alone.
        assert!(parse("changed:7d").filter(&[], 0).is_some());
    }

    #[test]
    fn civil_from_days_inverts_days_from_civil() {
        for z in (-800_000..800_000).step_by(997) {
            let (y, m, d) = civil_from_days(z);
            assert_eq!(days_from_civil(y as i32, m, d), z);
        }
    }

    #[test]
    fn folder_matches_a_label_or_part_of_a_name() {
        let folders = [
            folder(1, "/Users/u/Work Contracts", "Work Contracts"),
            folder(2, "/Users/u/Tax", "Receipts"),
            folder(3, "/Users/u/contracts-old", "/Users/u/contracts-old"),
        ];
        let ids = |q: &str| parse(q).filter(&folders, 0).map(|f| f.folders);
        assert_eq!(ids("folder:contract"), Some(vec![1, 3]));
        assert_eq!(ids("folder:receipts"), Some(vec![2]));
        // A label matches whole only; its path's parent never does.
        assert_eq!(ids("folder:Users"), None);
        assert_eq!(ids("folder:Tax folder:old"), Some(vec![2, 3]));
        assert_eq!(ids("fee").map(|f| f.is_empty()), Some(true));
    }

    #[test]
    fn decomposed_hangul_matches_in_queries_and_names() {
        let nfd = |s: &str| s.nfd().collect::<String>();
        let q = parse(&nfd("보증금 \"계약 해지\""));
        assert_eq!(
            (q.text.as_str(), &q.phrases[..]),
            ("보증금 계약 해지", &["계약 해지".to_string()][..])
        );
        let path = nfd("/Users/u/계약서");
        let folders = [folder(1, &path, &path)];
        let f = parse("folder:계약").filter(&folders, 0).map(|f| f.folders);
        assert_eq!(f, Some(vec![1]));
    }
}
