// SPDX-License-Identifier: GPL-3.0-or-later
//! Finds personal details and secrets in text before it leaves the app through the clipboard,
//! and masks them. Local regexes and validation functions only.

use core::net::Ipv6Addr;
use std::ops::Range;
use std::str::FromStr;
use std::sync::LazyLock;

use regex::{Regex, RegexSet};
use serde::{Deserialize, Serialize};

use super::error::SecurityError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "snake_case")]
pub enum PiiKind {
    Email,
    Phone,
    CreditCard,
    Iban,
    BankAccount,
    ApiKey,
    Jwt,
    PrivateKey,
    Password,
    IpAddress,
    KrRrn,
    UsSsn,
}

impl PiiKind {
    /// The name used in `[REDACTED:<label>]`.
    pub fn label(self) -> &'static str {
        match self {
            PiiKind::Email => "EMAIL",
            PiiKind::Phone => "PHONE",
            PiiKind::CreditCard => "CREDIT_CARD",
            PiiKind::Iban => "IBAN",
            PiiKind::BankAccount => "BANK_ACCOUNT",
            PiiKind::ApiKey => "API_KEY",
            PiiKind::Jwt => "JWT",
            PiiKind::PrivateKey => "PRIVATE_KEY",
            PiiKind::Password => "PASSWORD",
            PiiKind::IpAddress => "IP_ADDRESS",
            PiiKind::KrRrn => "KR_RRN",
            PiiKind::UsSsn => "US_SSN",
        }
    }
}

/// One finding: `range` is a byte range of the scanned text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PiiMatch {
    pub kind: PiiKind,
    pub range: Range<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaskStyle {
    /// `[REDACTED:EMAIL]`
    Label,
    /// `****1234`: the last four characters kept.
    Partial,
}

/// Gets the whole (folded) text and the candidate's byte range, because some rules look at
/// the characters around a match.
type Validator = fn(&str, Range<usize>) -> bool;

/// Text-shaped rules as (kind, rank, pattern, validator). Number-shaped kinds are in [`NUMS`].
/// A lower rank wins an overlap: checksummed and structural kinds first, the generic
/// high-entropy token last. A group named `value` is the finding, and the rest of the pattern only
/// its label. Digits are `[0-9]` because `\d` also matches non-ASCII digits.
const RULES: &[(PiiKind, u8, &str, Validator)] = &[
    (
        PiiKind::PrivateKey,
        0,
        r"(?s)-----BEGIN [A-Z ]*PRIVATE KEY(?: BLOCK)?-----.*?(?:-----END [A-Z ]*PRIVATE KEY(?: BLOCK)?-----|\z)",
        always,
    ),
    (
        PiiKind::Jwt,
        1,
        r"eyJ[A-Za-z0-9_-]{4,}\.[A-Za-z0-9_-]{2,}\.[A-Za-z0-9_-]*",
        valid_jwt,
    ),
    (PiiKind::ApiKey, 2, r"AKIA[0-9A-Z]{16}", token_bounded),
    (PiiKind::ApiKey, 2, r"ghp_[A-Za-z0-9]{36}", token_bounded),
    (
        PiiKind::ApiKey,
        2,
        r"github_pat_[A-Za-z0-9_]{22,}",
        token_bounded,
    ),
    (
        PiiKind::ApiKey,
        2,
        r"sk-[A-Za-z0-9_-]{20,}",
        token_with_digit,
    ),
    (
        PiiKind::ApiKey,
        2,
        r"xox[bp]-[0-9A-Za-z-]{10,}",
        token_bounded,
    ),
    (PiiKind::ApiKey, 2, r"AIza[0-9A-Za-z_-]{35}", token_bounded),
    (
        PiiKind::Password,
        3,
        r#"(?i)(?:password|passwd|passphrase|passcode|pwd|비밀번호|비번|암호|패스워드|パスワード|暗証番号|密码|密碼|口令)["'`)]?(?:\*\*)?[ \t]{0,4}[:=]{1,2}[ \t]{0,4}(?:\*\*)?[ \t]?["'`]?(?P<value>[!-~&&[^"'`]]{3,127}[!-~&&[^"'`.,;)]])"#,
        labeled_password,
    ),
    (
        PiiKind::Password,
        3,
        r#"[A-Za-z][A-Za-z0-9+.-]{1,30}://[^\s:/@"'`<>]{0,64}:(?P<value>[^\s/"'`]{1,128})@"#,
        url_password,
    ),
    (
        PiiKind::Iban,
        4,
        r"[A-Za-z]{2}[0-9]{2}(?:[ -][A-Za-z0-9]{4}){2,7}(?:[ -][A-Za-z0-9]{1,4})?|[A-Za-z]{2}[0-9]{2}[A-Za-z0-9]{11,30}",
        valid_iban,
    ),
    (
        PiiKind::Email,
        7,
        r"[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}",
        always,
    ),
    (
        PiiKind::IpAddress,
        10,
        r"[0-9A-Fa-f]{0,4}(?::[0-9A-Fa-f]{0,4}){2,7}",
        valid_ipv6,
    ),
    (
        PiiKind::ApiKey,
        11,
        r"[A-Za-z0-9_+/-]{32,}={0,2}",
        high_entropy_token,
    ),
];

/// Number-shaped kinds, matched on the digit groups of a number run (see [`number_runs`]).
#[derive(Clone, Copy)]
enum Num {
    Card,
    Rrn,
    Ssn,
    Account,
    Phone,
    Ipv4,
}

/// (shape, kind, rank, separators that may border the value inside a longer number run).
/// A card may sit next to an expiry or CVV, an IPv4 address next to a port or prefix length.
const NUMS: [(Num, PiiKind, u8, &[u8]); 6] = [
    (Num::Card, PiiKind::CreditCard, 3, b" /-"),
    (Num::Rrn, PiiKind::KrRrn, 5, b" /"),
    (Num::Ssn, PiiKind::UsSsn, 6, b" /"),
    (Num::Account, PiiKind::BankAccount, 8, b" /"),
    (Num::Phone, PiiKind::Phone, 9, b" /"),
    (Num::Ipv4, PiiKind::IpAddress, 10, b" /:-"),
];

#[derive(Clone, Copy)]
enum Rule {
    Text(usize),
    Num(usize),
}

impl Rule {
    fn kind(self) -> PiiKind {
        match self {
            Rule::Text(i) => RULES[i].0,
            Rule::Num(i) => NUMS[i].1,
        }
    }
}

struct Candidate {
    rank: u8,
    rule: Rule,
    range: Range<usize>,
}

struct Compiled {
    set: RegexSet,
    find: Vec<Regex>,
    /// The same patterns anchored at both ends, to re-check a trimmed candidate.
    whole: Vec<Regex>,
}

/// The patterns are constants, so this is always Ok; an Err fails every copy instead of
/// letting one through unscanned.
static COMPILED: LazyLock<Result<Compiled, regex::Error>> = LazyLock::new(|| {
    let patterns = || RULES.iter().map(|(_, _, p, _)| *p);
    Ok(Compiled {
        set: RegexSet::new(patterns())?,
        find: patterns().map(Regex::new).collect::<Result<_, _>>()?,
        whole: patterns()
            .map(|p| Regex::new(&format!("^(?:{p})$")))
            .collect::<Result<_, _>>()?,
    })
});

/// Findings in `text`, sorted by start and never overlapping.
pub fn scan(text: &str) -> Result<Vec<PiiMatch>, SecurityError> {
    let compiled = COMPILED.as_ref().map_err(|_| SecurityError::PiiPatterns)?;
    let folded = fold(text);
    let s = folded.as_ref().map_or(text, |(s, _)| s.as_str());
    let mut found = candidates(compiled, s);
    found.sort_by_key(|c| (c.rank, std::cmp::Reverse(c.range.len()), c.range.start));
    // Sorted by start and disjoint.
    let mut kept: Vec<PiiMatch> = Vec::new();
    for c in found {
        let kind = c.rule.kind();
        let at = kept.partition_point(|k| k.range.end <= c.range.start);
        let mut parts = Vec::new();
        let mut from = c.range.start;
        for k in kept[at..]
            .iter()
            .take_while(|k| k.range.start < c.range.end)
        {
            if k.range.start > from {
                parts.push(from..k.range.start);
            }
            from = k.range.end;
        }
        if from == c.range.start {
            kept.insert(
                at,
                PiiMatch {
                    kind,
                    range: c.range,
                },
            );
            continue;
        }
        if from < c.range.end {
            parts.push(from..c.range.end);
        }
        // A better candidate took part of this one: keep the rest only where it still holds.
        for p in parts {
            let p = trim_separators(s, p);
            if !p.is_empty() && revalidate(compiled, c.rule, s, p.clone()) {
                let at = kept.partition_point(|k| k.range.start < p.start);
                kept.insert(at, PiiMatch { kind, range: p });
            }
        }
    }
    if let Some((_, map)) = &folded {
        for m in &mut kept {
            m.range = map[m.range.start]..map[m.range.end];
        }
    }
    Ok(kept)
}

/// Full-width ASCII, special spaces, and dashes as their ASCII form.
fn fold_char(c: char) -> Option<char> {
    match c {
        '\u{FF01}'..='\u{FF5E}' => char::from_u32(u32::from(c) - 0xFEE0),
        '\u{A0}' | '\u{2007}' | '\u{202F}' | '\u{3000}' => Some(' '),
        '\u{2010}'..='\u{2015}' | '\u{2212}' => Some('-'),
        _ => None,
    }
}

/// The text the rules run on, and for each of its bytes (plus its end) the byte offset in
/// `text`. `None` when nothing folds, so the rules run on `text` itself.
fn fold(text: &str) -> Option<(String, Vec<usize>)> {
    if text.is_ascii() || !text.chars().any(|c| fold_char(c).is_some()) {
        return None;
    }
    let mut s = String::with_capacity(text.len());
    let mut map = Vec::with_capacity(text.len() + 1);
    for (i, c) in text.char_indices() {
        let c = fold_char(c).unwrap_or(c);
        s.push(c);
        map.extend(std::iter::repeat_n(i, c.len_utf8()));
    }
    map.push(text.len());
    Some((s, map))
}

/// Every validated candidate, overlapping ones included.
fn candidates(compiled: &Compiled, text: &str) -> Vec<Candidate> {
    let mut out = Vec::new();
    for i in compiled.set.matches(text).into_iter() {
        let (kind, rank, _, valid) = RULES[i];
        for c in compiled.find[i].captures_iter(text) {
            let r = c.name("value").unwrap_or(c.get_match()).range();
            let range = if valid(text, r.clone()) {
                Some(r)
            } else if kind == PiiKind::Iban {
                shorter_iban(text, r)
            } else {
                None
            };
            if let Some(range) = range {
                out.push(Candidate {
                    rank,
                    rule: Rule::Text(i),
                    range,
                });
            }
        }
    }
    number_candidates(text, &mut out);
    out
}

/// An IBAN whose match took in a word after it (`BE68 5390 0754 7034 EUR`): the longest
/// valid span with trailing groups dropped.
fn shorter_iban(text: &str, r: Range<usize>) -> Option<Range<usize>> {
    text[r.clone()]
        .rmatch_indices([' ', '-'])
        .map(|(i, _)| r.start..r.start + i)
        .find(|p| valid_iban(text, p.clone()))
}

fn trim_separators(text: &str, mut r: Range<usize>) -> Range<usize> {
    let b = text.as_bytes();
    while r.start < r.end && RUN_SEPARATORS.contains(&b[r.start]) {
        r.start += 1;
    }
    while r.end > r.start && RUN_SEPARATORS.contains(&b[r.end - 1]) {
        r.end -= 1;
    }
    r
}

/// Whether the trimmed part `r` of a candidate of `rule` is still a whole valid value.
fn revalidate(compiled: &Compiled, rule: Rule, text: &str, r: Range<usize>) -> bool {
    match rule {
        Rule::Text(i) => compiled.whole[i].is_match(&text[r.clone()]) && (RULES[i].3)(text, r),
        Rule::Num(k) => {
            let b = text.as_bytes();
            let glued = r
                .start
                .checked_sub(1)
                .is_some_and(|i| b[i].is_ascii_alphanumeric())
                || b.get(r.end).is_some_and(u8::is_ascii_alphanumeric);
            let mut whole = false;
            number_runs(text, r.clone(), |g| {
                whole |= g[0].outer_start() == r.start
                    && g[g.len() - 1].outer_end() == r.end
                    && g.len() <= MAX_GROUPS
                    && num_valid(NUMS[k].0, text, g);
            });
            whole && !glued
        }
    }
}

/// One digit group of a number run. `sep` is the separator before it: 0 for the first group,
/// and after a parenthesized group with nothing between. `mark` is `+` or `(` on a run's
/// first group.
#[derive(Clone, Copy)]
struct Group {
    start: usize,
    end: usize,
    sep: u8,
    mark: u8,
}

impl Group {
    fn outer_start(&self) -> usize {
        self.start - usize::from(self.mark != 0)
    }

    fn outer_end(&self) -> usize {
        self.end + usize::from(self.mark == b'(')
    }

    fn len(&self) -> usize {
        self.end - self.start
    }
}

const RUN_SEPARATORS: &[u8] = b" .-/:";

/// The most groups a candidate spans. The longest shape needs 5 (a card with a trailing
/// group; a `+` number in short groups a few more), and the cap keeps a long run linear.
const MAX_GROUPS: usize = 8;

/// The border of a value glued to a letter or digit, or to a group with no separator.
const GLUED: u8 = b'a';

/// Calls `f` with the groups of every maximal number run in `text[within]`: digit groups
/// joined by one separator from [`RUN_SEPARATORS`], with an optional leading `+` or a
/// parenthesized first group (`(02) 123-4567`).
fn number_runs(text: &str, within: Range<usize>, mut f: impl FnMut(&[Group])) {
    let (b, to) = (text.as_bytes(), within.end);
    let digit = |i: usize| i < to && b[i].is_ascii_digit();
    let digits_end = |mut i: usize| {
        while digit(i) {
            i += 1;
        }
        i
    };
    let mut groups = Vec::new();
    let mut i = within.start;
    while i < to {
        let (start, mark) = match b[i] {
            b'0'..=b'9' => (i, 0),
            b'+' if digit(i + 1) => (i + 1, b'+'),
            b'(' => {
                let end = digits_end(i + 1);
                if (2..=4).contains(&(end - i - 1)) && end < to && b[end] == b')' {
                    (i + 1, b'(')
                } else {
                    i += 1;
                    continue;
                }
            }
            _ => {
                i += 1;
                continue;
            }
        };
        groups.clear();
        groups.push(Group {
            start,
            end: digits_end(start),
            sep: 0,
            mark,
        });
        let mut at = groups[0].outer_end();
        loop {
            let (sep, start) = if mark == b'(' && groups.len() == 1 && digit(at) {
                (0, at)
            } else if at < to && RUN_SEPARATORS.contains(&b[at]) && digit(at + 1) {
                (b[at], at + 1)
            } else {
                break;
            };
            let end = digits_end(start);
            groups.push(Group {
                start,
                end,
                sep,
                mark: 0,
            });
            at = end;
        }
        f(&groups);
        i = at;
    }
}

/// Every group-aligned span of every number run that fully matches a number-shaped kind.
fn number_candidates(text: &str, out: &mut Vec<Candidate>) {
    let b = text.as_bytes();
    let inner = |sep: u8| if sep == 0 { GLUED } else { sep };
    number_runs(text, 0..text.len(), |g| {
        let n = g.len();
        // A letter or digit glued to the run (`abc123-45-6789`) rejects the spans at its ends;
        // `Tel.` or `ssn_` before it does not.
        let left_glued = g[0]
            .outer_start()
            .checked_sub(1)
            .is_some_and(|i| b[i].is_ascii_alphanumeric());
        let right_glued = b
            .get(g[n - 1].outer_end())
            .is_some_and(u8::is_ascii_alphanumeric);
        for i in 0..n {
            let left = match i {
                0 if left_glued => GLUED,
                0 => 0,
                _ => inner(g[i].sep),
            };
            let mut digit_count = 0;
            for j in i + 1..=n.min(i + MAX_GROUPS) {
                digit_count += g[j - 1].len();
                if digit_count > 19 {
                    break;
                }
                let right = if j < n {
                    inner(g[j].sep)
                } else if right_glued {
                    GLUED
                } else {
                    0
                };
                for (k, &(num, _, rank, borders)) in NUMS.iter().enumerate() {
                    let fits = |x: u8| x == 0 || borders.contains(&x);
                    if fits(left) && fits(right) && num_valid(num, text, &g[i..j]) {
                        out.push(Candidate {
                            rank,
                            rule: Rule::Num(k),
                            range: g[i].outer_start()..g[j - 1].outer_end(),
                        });
                    }
                }
            }
        }
    });
}

/// Whether the groups `g` (a span of one run) have the shape of `num` and pass its check.
fn num_valid(num: Num, text: &str, g: &[Group]) -> bool {
    let n = g.len();
    let len = |k: usize| g[k].len();
    let group = |k: usize| &text[g[k].start..g[k].end];
    let lens =
        |want: &[usize]| n == want.len() && want.iter().enumerate().all(|(k, &l)| len(k) == l);
    let seps_in = |set: &[u8]| g[1..].iter().all(|x| set.contains(&x.sep));
    let uniform = |set: &[u8]| seps_in(set) && g[1..].windows(2).all(|w| w[0].sep == w[1].sep);
    let total: usize = (0..n).map(len).sum();
    let d = || digits(&text[g[0].start..g[n - 1].end]);
    let plain = g[0].mark == 0;
    match num {
        Num::Card => {
            let fours = (n == 4 || n == 5)
                && (0..4).all(|k| len(k) == 4)
                && (n == 4 || (1..=3).contains(&len(4)));
            plain
                && (n == 1 && (13..=19).contains(&total)
                    || (lens(&[4, 6, 5]) || fours) && uniform(b" -."))
                && valid_card(&d())
        }
        Num::Rrn => plain && (lens(&[13]) || lens(&[6, 7]) && seps_in(b" -")) && valid_kr_rrn(&d()),
        // shortcut: a bare 9-digit SSN is not detected because order and tracking numbers share
        // the shape; upgrade with a keyword rule like BankAccount's if one is reported missed.
        Num::Ssn => plain && lens(&[3, 2, 4]) && uniform(b"- ") && valid_us_ssn(&d()),
        Num::Account => {
            plain
                && (2..=4).contains(&n)
                && (2..=6).contains(&len(0))
                && (1..n).all(|k| (2..=8).contains(&len(k)))
                && seps_in(b"-")
                && (10..=14).contains(&total)
                && has_account_keyword(text, g[0].start)
        }
        Num::Phone => {
            let kr_area = |s: &str| {
                let s = s.as_bytes();
                s[0] == b'0'
                    && match s.len() {
                        2 => s[1] == b'2',
                        3 => matches!(
                            (s[1], s[2]),
                            (b'1', b'0' | b'1' | b'6'..=b'9')
                                | (b'3'..=b'6', b'1'..=b'5')
                                | (b'7', b'0')
                        ),
                        _ => false,
                    }
            };
            let us_area = |k: usize| group(k).as_bytes()[0] >= b'2';
            match g[0].mark {
                b'+' => seps_in(b" -.") && (8..=15).contains(&total),
                b'(' => {
                    n == 3
                        && len(2) == 4
                        && matches!(g[1].sep, 0 | b' ' | b'-')
                        && matches!(g[2].sep, b' ' | b'-')
                        && (kr_area(group(0)) && (3..=4).contains(&len(1))
                            || len(0) == 3 && len(1) == 3 && us_area(0))
                }
                _ => {
                    let kr = n == 3
                        && kr_area(group(0))
                        && (3..=4).contains(&len(1))
                        && len(2) == 4
                        && (seps_in(b" -") || len(0) == 3 && seps_in(b"."));
                    let kr_mobile = n == 1
                        && (10..=11).contains(&total)
                        && group(0).starts_with("01")
                        && kr_area(&group(0)[..3]);
                    let us = uniform(b"-.")
                        && (lens(&[3, 3, 4]) && us_area(0)
                            || lens(&[1, 3, 3, 4]) && group(0) == "1" && us_area(1));
                    // A local number with no area code (`555-0100`, `1588-1234`): one dash,
                    // with no dash around it, so `A-1234-5678` and a dash run stay out. A
                    // 3-digit exchange starts at 2, a 4-digit one is never 0 (`0900-1800`),
                    // and a rising year range (`2019-2024`) is prose.
                    let b = text.as_bytes();
                    let year = |k: usize| matches!(&group(k)[..2], "19" | "20");
                    let local = n == 2
                        && g[1].sep == b'-'
                        && len(1) == 4
                        && (len(0) == 3 && us_area(0)
                            || len(0) == 4
                                && !group(0).starts_with('0')
                                && !(year(0) && year(1) && group(0) <= group(1)))
                        && g[0].start.checked_sub(1).is_none_or(|i| b[i] != b'-')
                        && b.get(g[1].end) != Some(&b'-');
                    kr || kr_mobile || us || local
                }
            }
        }
        Num::Ipv4 => {
            let b = text.as_bytes();
            plain
                && n == 4
                && seps_in(b".")
                && (0..4).all(|k| len(k) <= 3 && group(k).parse::<u16>().is_ok_and(|o| o <= 255))
                && !g[0]
                    .start
                    .checked_sub(8)
                    .is_some_and(|s| b[s..g[0].start].eq_ignore_ascii_case(b"version "))
        }
    }
}

/// `text` with every match in `matches` (sorted, non-overlapping, from [`scan`]) replaced.
pub fn mask(text: &str, matches: &[PiiMatch], style: MaskStyle) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for m in matches {
        out.push_str(&text[at..m.range.start]);
        let value = &text[m.range.clone()];
        match style {
            MaskStyle::Partial
                if !matches!(
                    m.kind,
                    PiiKind::PrivateKey | PiiKind::Jwt | PiiKind::Password
                ) =>
            {
                let mut tail: Vec<char> = value
                    .chars()
                    .rev()
                    .filter(|c| c.is_alphanumeric())
                    .take(4)
                    .collect();
                tail.reverse();
                out.push_str("****");
                out.extend(tail);
            }
            _ => {
                out.push_str("[REDACTED:");
                out.push_str(m.kind.label());
                out.push(']');
            }
        }
        at = m.range.end;
    }
    out.push_str(&text[at..]);
    out
}

fn always(_: &str, _: Range<usize>) -> bool {
    true
}

/// Not glued to a longer word or number: no letter, digit, or joiner before it, and no
/// letter or digit after it (directly or behind `-`, `.`, `/`).
fn standalone(text: &str, r: Range<usize>) -> bool {
    let before = text[..r.start].chars().next_back();
    if before.is_some_and(|c| c.is_ascii_alphanumeric() || "_-./+".contains(c)) {
        return false;
    }
    let mut after = text[r.end..].chars();
    match after.next() {
        Some(c) if c.is_ascii_alphanumeric() || c == '_' => false,
        Some('-' | '.' | '/') => !after.next().is_some_and(|c| c.is_ascii_alphanumeric()),
        _ => true,
    }
}

fn is_token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

fn token_bounded(text: &str, r: Range<usize>) -> bool {
    !text[..r.start]
        .chars()
        .next_back()
        .is_some_and(is_token_char)
        && !text[r.end..].chars().next().is_some_and(is_token_char)
}

/// Not a stand-in for a password: `********`, `<your-password>`, `${DB_PASSWORD}`, `{{password}}`.
fn not_placeholder(value: &str) -> bool {
    !value.contains("**") && !value.contains("${") && !value.starts_with(['<', '{', '[', '%'])
}

/// A password after its label. Policy text follows the same labels ("password: must be 8-16
/// characters"), so a value needs a digit, or a symbol inside a word. Digits joined by separators
/// are a range, a date, or a time.
fn labeled_password(text: &str, r: Range<usize>) -> bool {
    let value = &text[r];
    let digit = value.bytes().any(|b| b.is_ascii_digit());
    let letter = value.bytes().any(|b| b.is_ascii_alphabetic());
    let numbers = value
        .bytes()
        .all(|b| b.is_ascii_digit() || b"-~./:+".contains(&b));
    let inner = &value[1..value.len() - 1];
    not_placeholder(value)
        && (letter && (digit || inner.contains(['!', '@', '#', '$', '%', '^', '&', '*']))
            || digit && (!numbers || value.bytes().all(|b| b.is_ascii_digit())))
}

/// The password of `scheme://user:password@host`, unless it only names its place.
fn url_password(text: &str, r: Range<usize>) -> bool {
    let value = text[r].to_ascii_lowercase();
    not_placeholder(&value) && !["password", "passwd", "pass", "pwd"].contains(&value.as_str())
}

fn token_with_digit(text: &str, r: Range<usize>) -> bool {
    token_bounded(text, r.clone()) && text[r].bytes().any(|b| b.is_ascii_digit())
}

fn high_entropy_token(text: &str, r: Range<usize>) -> bool {
    let t = &text[r];
    let has = |f: fn(&u8) -> bool| t.as_bytes().iter().any(f);
    if !(has(u8::is_ascii_uppercase) && has(u8::is_ascii_lowercase) && has(u8::is_ascii_digit)) {
        return false;
    }
    // Hex digests and UUIDs (hex plus dashes) are identifiers, not secrets.
    if t.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
        return false;
    }
    let mut counts = [0u32; 128];
    for b in t.bytes() {
        counts[usize::from(b & 0x7f)] += 1;
    }
    let n = t.len() as f64;
    let entropy: f64 = counts
        .iter()
        .filter(|&&c| c > 0)
        .map(|&c| {
            let p = f64::from(c) / n;
            -p * p.log2()
        })
        .sum();
    entropy >= 4.0
}

fn digits(s: &str) -> Vec<u8> {
    s.bytes()
        .filter(u8::is_ascii_digit)
        .map(|b| b - b'0')
        .collect()
}

fn luhn(d: &[u8]) -> bool {
    let sum: u32 = d
        .iter()
        .rev()
        .enumerate()
        .map(|(i, &x)| {
            let x = u32::from(x);
            if i % 2 == 1 {
                let y = x * 2;
                if y > 9 {
                    y - 9
                } else {
                    y
                }
            } else {
                x
            }
        })
        .sum();
    sum.is_multiple_of(10)
}

fn valid_card(d: &[u8]) -> bool {
    if !(13..=19).contains(&d.len()) {
        return false;
    }
    let prefix = |n: usize| d[..n].iter().fold(0u32, |a, &x| a * 10 + u32::from(x));
    // Each network's IIN with the lengths it issues, so digits that only share a prefix
    // (an IBAN's BBAN, an order number) do not pass on Luhn alone.
    let len = d.len();
    let known = match d[0] {
        4 => matches!(len, 13 | 16 | 19),
        5 => (51..=55).contains(&prefix(2)) && len == 16,
        2 => (2221..=2720).contains(&prefix(4)) && len == 16,
        3 => match prefix(2) {
            34 | 37 => len == 15,
            35 => len >= 16,
            36 | 38 | 39 => len >= 14,
            _ => false,
        },
        6 => (prefix(4) == 6011 || prefix(2) == 65) && len >= 16,
        _ => false,
    };
    known && luhn(d)
}

fn valid_iban(text: &str, r: Range<usize>) -> bool {
    if !standalone(text, r.clone()) {
        return false;
    }
    let s: Vec<u8> = text[r]
        .bytes()
        .filter(u8::is_ascii_alphanumeric)
        .map(|b| b.to_ascii_uppercase())
        .collect();
    if !(15..=34).contains(&s.len()) {
        return false;
    }
    let rem = s[4..].iter().chain(&s[..4]).fold(0u32, |acc, &b| {
        let v = u32::from(if b.is_ascii_digit() {
            b - b'0'
        } else {
            b - b'A' + 10
        });
        if v >= 10 {
            (acc * 100 + v) % 97
        } else {
            (acc * 10 + v) % 97
        }
    });
    rem == 1
}

fn valid_kr_rrn(d: &[u8]) -> bool {
    // shortcut: RRNs issued since Oct 2020 no longer carry a checksum digit, so they are missed;
    // upgrade when a lower false-positive alternative exists.
    let month = d[2] * 10 + d[3];
    let day = d[4] * 10 + d[5];
    let max_day = match month {
        2 => 29,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return false,
    };
    const W: [u32; 12] = [2, 3, 4, 5, 6, 7, 8, 9, 2, 3, 4, 5];
    let sum: u32 = d.iter().zip(W).map(|(&x, w)| u32::from(x) * w).sum();
    (1..=max_day).contains(&day)
        && (1..=8).contains(&d[6])
        && u32::from(d[12]) == (11 - sum % 11) % 10
}

fn valid_us_ssn(d: &[u8]) -> bool {
    let (area, group, serial) = (&d[0..3], &d[3..5], &d[5..9]);
    area != [0, 0, 0]
        && area != [6, 6, 6]
        && area[0] != 9
        && group != [0, 0]
        && serial != [0, 0, 0, 0]
}

const ACCOUNT_KEYWORDS: &[&str] = &["account", "acct", "a/c", "계좌", "口座", "账户", "账号"];

/// An account keyword within the 40 characters before `start`, on the same line.
fn has_account_keyword(text: &str, start: usize) -> bool {
    // 40 characters fit in 160 bytes; looking no further keeps a long line linear.
    let mut from = start.saturating_sub(160);
    while !text.is_char_boundary(from) {
        from += 1;
    }
    let line = &text[from..start];
    let line = &line[line.rfind('\n').map_or(0, |i| i + 1)..];
    let cut = line.char_indices().rev().nth(39).map_or(0, |(i, _)| i);
    let window = line[cut..].to_lowercase();
    ACCOUNT_KEYWORDS.iter().any(|k| window.contains(k))
}
fn valid_ipv6(text: &str, r: Range<usize>) -> bool {
    let t = &text[r.clone()];
    standalone(text, r)
        && (t.contains("::") || t.split(':').count() == 8)
        && Ipv6Addr::from_str(t).is_ok()
}

/// Decodes unpadded base64url; `None` on any other character.
fn base64url_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for b in s.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

fn valid_jwt(text: &str, r: Range<usize>) -> bool {
    if !token_bounded(text, r.clone()) {
        return false;
    }
    let header = text[r].split('.').next().unwrap_or_default();
    base64url_decode(header)
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .is_some_and(|v| v.get("alg").is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn scan(text: &str) -> Vec<PiiMatch> {
        super::scan(text).unwrap()
    }

    use PiiKind::*;

    fn b64url(data: &[u8]) -> String {
        const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let mut out = String::new();
        for chunk in data.chunks(3) {
            let n =
                chunk.iter().fold(0u32, |a, &b| (a << 8) | u32::from(b)) << (8 * (3 - chunk.len()));
            for i in 0..=chunk.len() {
                out.push(A[((n >> (18 - 6 * i)) & 63) as usize] as char);
            }
        }
        out
    }

    /// Synthetic, high-entropy filler so token shapes never appear literally in the source.
    const MIX: &str = "Zx8Qp2Lm7Vn4Rt6Ys1Wk9Hd3Fg5Jb0TcAeUo";

    fn jwt(header: &str, payload: &str) -> String {
        format!(
            "{}.{}.{}",
            b64url(header.as_bytes()),
            b64url(payload.as_bytes()),
            &MIX[..32]
        )
    }

    fn pem(label: &str, end: bool) -> String {
        let (dashes, body) = ("-----", format!("{MIX}{MIX}\n{MIX}"));
        let begin = format!("{dashes}BEGIN {label}{dashes}");
        if end {
            format!("{begin}\n{body}\n{dashes}END {label}{dashes}")
        } else {
            format!("{begin}\n{body}")
        }
    }

    fn positives() -> Vec<(PiiKind, String)> {
        let s = |k: PiiKind, v: &str| (k, v.to_string());
        vec![
            s(Email, "alice@example.com"),
            s(Email, "bob.smith+tag@example.org"),
            s(Email, "carol_99@mail.example.net"),
            s(Email, "dave-o@sub.example.test"),
            s(Email, "eve.x@example.co.uk"),
            s(Phone, "+44 20 7946 0958"),
            s(Phone, "010-1234-5678"),
            s(Phone, "02-123-4567"),
            s(Phone, "(555) 123-4567"),
            s(Phone, "555-123-4567"),
            s(CreditCard, "4111111111111111"),
            s(CreditCard, "5555 5555 5555 4444"),
            s(CreditCard, "378282246310005"),
            s(CreditCard, "6011-1111-1111-1117"),
            s(CreditCard, "2223003122003222"),
            s(Iban, "GB82WEST12345698765432"),
            s(Iban, "DE89 3704 0044 0532 0130 00"),
            s(Iban, "FR1420041010050500013M02606"),
            s(Iban, "NL91ABNA0417164300"),
            s(Iban, "CH9300762011623852957"),
            s(BankAccount, "123-456-789012"),
            s(BankAccount, "1002-345-678901"),
            s(BankAccount, "110-123-456789"),
            s(BankAccount, "1234-567-8901"),
            s(BankAccount, "3333-01-1234567"),
            (ApiKey, format!("{}{}", "AKIA", "IOSFODNN7EXAMPLE")),
            (ApiKey, format!("{}{}", "ghp", &format!("_{MIX}")[..37])),
            (
                ApiKey,
                format!("{}{}", "github", &format!("_pat_11{MIX}")[..40]),
            ),
            (ApiKey, format!("{}{}", "sk-ant-", &MIX[..30])),
            (ApiKey, format!("{}{}", "AI", &format!("za{MIX}")[..37])),
            (
                Jwt,
                jwt(r#"{"alg":"HS256","typ":"JWT"}"#, r#"{"sub":"1234567890"}"#),
            ),
            (Jwt, jwt(r#"{"alg":"RS256"}"#, r#"{"iss":"example.test"}"#)),
            (
                Jwt,
                jwt(r#"{"typ":"JWT","alg":"ES256"}"#, r#"{"exp":1700000000}"#),
            ),
            (Jwt, jwt(r#"{"alg":"none"}"#, r#"{"name":"Test User"}"#)),
            (
                Jwt,
                jwt(r#"{"alg":"HS512","kid":"k1"}"#, r#"{"admin":true}"#),
            ),
            (PrivateKey, pem("RSA PRIVATE KEY", true)),
            (PrivateKey, pem("PRIVATE KEY", true)),
            (PrivateKey, pem("EC PRIVATE KEY", true)),
            (PrivateKey, pem("PGP PRIVATE KEY BLOCK", true)),
            (PrivateKey, pem("OPENSSH PRIVATE KEY", false)),
            s(Password, "hunter2"),
            s(Password, "Tr0ub4dor&3"),
            s(Password, "p@ssword"),
            s(Password, "4821"),
            s(Password, "qwer1234!@"),
            s(IpAddress, "192.0.2.1"),
            s(IpAddress, "198.51.100.42"),
            s(IpAddress, "203.0.113.255"),
            s(IpAddress, "2001:db8::1"),
            s(IpAddress, "2001:db8:85a3:0:0:8a2e:370:7334"),
            s(KrRrn, "900101-1234568"),
            s(KrRrn, "851231-2345673"),
            s(KrRrn, "020315-3123455"),
            s(KrRrn, "750708-2123450"),
            s(KrRrn, "9911304123459"),
            s(UsSsn, "123-45-6789"),
            s(UsSsn, "078-05-1120"),
            s(UsSsn, "219-09-9999"),
            s(UsSsn, "457-55-5462"),
            s(UsSsn, "536-22-1234"),
        ]
    }

    /// Bank-account and password positives need their label, so each sample gets its own sentence.
    fn sentence(kind: PiiKind, i: usize, v: &str) -> String {
        if kind == BankAccount {
            let kw = [
                "account",
                "Acct no.",
                "계좌",
                "口座番号 (口座)",
                "Wire to a/c",
            ][i % 5];
            return format!("{kw} {v} please.");
        }
        if kind == Password {
            return [
                format!("Password: {v}, then sign in."),
                format!("비밀번호: {v}입니다."),
                format!("DB_PASSWORD={v}"),
                format!("**초기 비번**: {v} (변경 필요)"),
                format!("{{\"password\": \"{v}\", \"user\": \"kim\"}}"),
            ][i % 5]
                .clone();
        }
        if kind == PrivateKey {
            return format!("Key follows:\n{v}");
        }
        [
            format!("Contact {v} today."),
            format!("값은 {v} 입니다."),
            format!("See ({v}) for details."),
            format!("Saved: {v}, then closed."),
            format!("{v} was in the note."),
        ][i % 5]
            .clone()
    }

    fn negatives() -> Vec<(PiiKind, String)> {
        let s = |k: PiiKind, v: &str| (k, v.to_string());
        vec![
            s(Email, "Write to alice at example dot com."),
            s(Email, "Ping @example on chat."),
            s(Email, "Mail user@localhost for help."),
            s(Email, "Meet at 10@ the cafe."),
            s(Email, "Use name@ or @domain in the form."),
            s(Phone, "Released on 2024-01-15."),
            s(Phone, "Order ORD-2024-000123 shipped."),
            s(Phone, "Upgrade to version 10.2.3 now."),
            s(Phone, "ISBN 978-3-16-148410-0 is listed."),
            s(Phone, "Build 20240115-1432 passed."),
            s(CreditCard, "Card 4111111111111112 was declined."),
            s(CreditCard, "Card 5555 5555 5555 4445 was declined."),
            s(CreditCard, "Ref 378282246310006 is invalid."),
            s(CreditCard, "ISBN 9780306406157 in stock."),
            s(CreditCard, "Serial 1234567812345670 shipped."),
            s(Iban, "Pay GB82WEST12345698765431 now."),
            s(Iban, "Pay DE89 3704 0044 0532 0130 01 now."),
            s(Iban, "Code AB12CDEF34567890123 here."),
            s(Iban, "Pay NL91ABNA0417164301 now."),
            s(Iban, "Pay FR1420041010050500013M02607 now."),
            s(BankAccount, "Order 123-456-789012 shipped."),
            s(BankAccount, "account 12-34 closed."),
            s(BankAccount, "account opened 2024-01-15."),
            s(BankAccount, "account balance 1,234,567.89 today."),
            s(BankAccount, "Tracking 1002-345-678901 updated."),
            (
                ApiKey,
                "sha256 e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855 ok."
                    .to_string(),
            ),
            s(
                ApiKey,
                "Commit 9fceb02d0ae598e95dc970b74767f19372d61af8 merged.",
            ),
            s(ApiKey, "Id 123e4567-e89b-12d3-a456-426614174000 stored."),
            s(ApiKey, "Class ThisIsALongCamelCaseIdentifierName here."),
            s(ApiKey, "Blob QUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFB end."),
            (
                Jwt,
                format!("Token {}.e30.sig end.", b64url(br#"{"typ":"JWT"}"#)),
            ),
            (
                Jwt,
                format!("Token {}.{} end.", b64url(br#"{"alg":"HS256"}"#), "abc"),
            ),
            (Jwt, format!("Token {}.ab.cd end.", b64url(br#"{"foo":1}"#))),
            s(Jwt, "Token eyJ.abc.def end."),
            (Jwt, format!("Token eyJ{}.ab.cd end.", "!!notbase64")),
            (
                PrivateKey,
                format!(
                    "{d}BEGIN PUBLIC KEY{d}\nMIIBIjANBgkq\n{d}END PUBLIC KEY{d}",
                    d = "-----"
                ),
            ),
            (
                PrivateKey,
                format!(
                    "{d}BEGIN CERTIFICATE{d}\nMIIBIjANBgkq\n{d}END CERTIFICATE{d}",
                    d = "-----"
                ),
            ),
            s(PrivateKey, "The private key is stored in the keychain."),
            s(
                PrivateKey,
                "-----BEGIN PRIVATE KEY is how the header starts.",
            ),
            s(PrivateKey, "-----BEGIN ENCRYPTED MESSAGE-----"),
            s(Password, "비밀번호는 8자 이상이어야 합니다."),
            s(Password, "password: ********"),
            s(Password, "password: <your-password1>"),
            s(
                Password,
                "Password: 8-16 characters, changed by 2026-12-31.",
            ),
            s(Password, "Password: must-have for every account."),
            s(IpAddress, "Windows v10.0.19041.1 installed."),
            s(IpAddress, "Bumped to version 1.2.3.4 today."),
            s(IpAddress, "Section 1.2.3.4.5 applies."),
            s(IpAddress, "Value 256.10.10.10 is out of range."),
            s(IpAddress, "Meeting at 12:30:45 today."),
            s(KrRrn, "번호 900101-1234567 입니다."),
            s(KrRrn, "번호 901301-1234567 입니다."),
            s(KrRrn, "번호 900101-9234567 입니다."),
            s(KrRrn, "번호 900132-1234560 입니다."),
            s(KrRrn, "번호 9001011234560 입니다."),
            s(UsSsn, "SSN 000-12-3456 is invalid."),
            s(UsSsn, "SSN 666-12-3456 is invalid."),
            s(UsSsn, "SSN 912-34-5678 is invalid."),
            s(UsSsn, "SSN 123-00-4567 is invalid."),
            s(UsSsn, "SSN 123-45-0000 is invalid."),
        ]
    }

    const KINDS: [PiiKind; 12] = [
        Email,
        Phone,
        CreditCard,
        Iban,
        BankAccount,
        ApiKey,
        Jwt,
        PrivateKey,
        Password,
        IpAddress,
        KrRrn,
        UsSsn,
    ];

    #[test]
    fn detection_and_false_positive_rates_per_kind() {
        let (pos, neg) = (positives(), negatives());
        assert_eq!((pos.len(), neg.len()), (60, 60));
        let mut failures = Vec::new();
        let (mut hit_total, mut fp_total) = (0, 0);
        println!("kind          detection  false-positive");
        for kind in KINDS {
            let mut hits = 0;
            for (i, (_, v)) in pos.iter().filter(|(k, _)| *k == kind).enumerate() {
                let text = sentence(kind, i, v);
                let found = scan(&text);
                let ok = found.len() == 1
                    && found[0].kind == kind
                    && text[found[0].range.clone()] == **v;
                if ok {
                    hits += 1;
                } else {
                    failures.push(format!("missed {kind:?} #{i}: {found:?}"));
                }
            }
            let mut fps = 0;
            for (i, (_, text)) in neg.iter().filter(|(k, _)| *k == kind).enumerate() {
                let found = scan(text);
                if !found.is_empty() {
                    fps += 1;
                    failures.push(format!(
                        "false positive for {kind:?} negative #{i}: {found:?}"
                    ));
                }
            }
            println!(
                "{:<13} {:>5.0}%     {:>5.0}%",
                format!("{kind:?}"),
                hits as f64 * 20.0,
                fps as f64 * 20.0
            );
            hit_total += hits;
            fp_total += fps;
        }
        println!(
            "overall       {:>5.1}%     {:>5.1}%",
            hit_total as f64 / 60.0 * 100.0,
            fp_total as f64 / 60.0 * 100.0
        );
        assert!(failures.is_empty(), "{failures:#?}");
        assert_eq!((hit_total, fp_total), (60, 0));
    }

    #[test]
    fn extra_api_key_shapes_are_found() {
        for v in [
            format!("{}{}", "xoxb-", "1234567890-AbCdEfGhIj"),
            format!("{}{}", "sk-proj-", &MIX[..32]),
            MIX.to_string(),
        ] {
            let text = format!("key={v} ok");
            assert_eq!(
                scan(&text),
                vec![PiiMatch {
                    kind: ApiKey,
                    range: 4..4 + v.len()
                }]
            );
        }
    }

    #[test]
    fn mask_label_and_partial_with_unicode_around() {
        let card = "4111 1111 1111 1111";
        let token = jwt(r#"{"alg":"HS256"}"#, r#"{"sub":"1"}"#);
        let text = format!("연락처 alice@example.com, 카드 {card} 및 토큰 {token} 입니다.");
        let found = scan(&text);
        assert_eq!(
            found.iter().map(|m| m.kind).collect::<Vec<_>>(),
            vec![Email, CreditCard, Jwt]
        );

        let label = mask(&text, &found, MaskStyle::Label);
        assert_eq!(
            label,
            "연락처 [REDACTED:EMAIL], 카드 [REDACTED:CREDIT_CARD] 및 토큰 [REDACTED:JWT] 입니다."
        );
        let partial = mask(&text, &found, MaskStyle::Partial);
        assert_eq!(
            partial,
            "연락처 ****ecom, 카드 ****1111 및 토큰 [REDACTED:JWT] 입니다."
        );
        for masked in [label, partial] {
            for v in ["alice@example.com", card, token.as_str()] {
                assert!(!masked.contains(v));
            }
        }
        assert_eq!(mask("plain", &[], MaskStyle::Label), "plain");
    }

    #[test]
    fn outer_secret_wins_over_inner_high_entropy_token() {
        for (kind, v) in [
            (
                Jwt,
                jwt(r#"{"alg":"HS256"}"#, &format!(r#"{{"k":"{MIX}"}}"#)),
            ),
            (PrivateKey, pem("PRIVATE KEY", true)),
        ] {
            let text = format!("x {v} y");
            assert_eq!(
                scan(&text),
                vec![PiiMatch {
                    kind,
                    range: 2..2 + v.len()
                }]
            );
        }
    }

    #[test]
    fn a_password_is_found_in_every_label_and_masked_without_its_label() {
        for (text, masked) in [
            ("비밀번호：abc123", "비밀번호：[REDACTED:PASSWORD]"),
            ("패스워드 = a1b2c3.", "패스워드 = [REDACTED:PASSWORD]."),
            ("パスワード: a1b2c3", "パスワード: [REDACTED:PASSWORD]"),
            ("密码：a1b2c3", "密码：[REDACTED:PASSWORD]"),
            ("**Password:** a1b2c3", "**Password:** [REDACTED:PASSWORD]"),
            ("PWD=010-1234-5678x", "PWD=[REDACTED:PASSWORD]"),
            (
                "postgres://app:s3cr/et@db",
                "postgres://app:s3cr/et@db", // An unescaped slash ends the authority.
            ),
            (
                "postgres://app:secret@db.example.com/x",
                "postgres://app:[REDACTED:PASSWORD]@db.example.com/x",
            ),
            (
                "redis://:p@ss@10.0.0.5:6379",
                "redis://:[REDACTED:PASSWORD]@[REDACTED:IP_ADDRESS]:6379",
            ),
        ] {
            let found = scan(text);
            assert_eq!(mask(text, &found, MaskStyle::Label), masked);
            assert!(!mask(text, &found, MaskStyle::Partial).contains("c123"));
        }
        for text in [
            "postgres://user:password@localhost/db",
            "postgres://user:${DB_PASSWORD}@localhost/db",
            "https://example.com:8080/a@b",
            "password: {{password1}}",
            "password=${PASSWORD1}",
            "암호: 영문과 숫자 8자",
            "비밀번호: 2026-12-31까지 변경",
            "Password: required!",
        ] {
            assert!(
                scan(text).iter().all(|m| m.kind != Password),
                "{text}: {:?}",
                scan(text)
            );
        }
    }

    /// The public documents of the evals hold no password.
    #[test]
    fn the_eval_documents_have_no_password() {
        let evals = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../evals");
        let mut read = 0;
        for set in ["", "ko", "ko-office", "ko-predicate", "ja", "zh"] {
            for file in std::fs::read_dir(evals.join(set).join("corpus")).unwrap() {
                let text = std::fs::read_to_string(file.unwrap().path()).unwrap();
                assert!(scan(&text).iter().all(|m| m.kind != Password));
                read += 1;
            }
        }
        assert!(read > 30, "{read}");
    }

    #[test]
    fn output_is_sorted_and_disjoint() {
        let text = positives()
            .iter()
            .filter(|(k, _)| ![PrivateKey, BankAccount, Password].contains(k))
            .map(|(_, v)| v.as_str())
            .collect::<Vec<_>>()
            .join(" , ");
        let found = scan(&text);
        assert_eq!(found.len(), 45);
        assert!(found.windows(2).all(|w| w[0].range.end <= w[1].range.start));
    }

    /// Red-team repros: overlapping values, values with a token after them, and everyday
    /// formats of covered kinds.
    fn red_team_cases() -> Vec<(String, Vec<PiiKind>)> {
        let c = |t: &str, k: &[PiiKind]| (t.to_string(), k.to_vec());
        vec![
            c("+1 555 123 4567 4111 1111 1111 1111", &[Phone, CreditCard]),
            (
                format!("{}/jane.doe@example.com", &MIX[..32]),
                vec![ApiKey, Email],
            ),
            c("+1 555 123 4567 900101-1234568", &[Phone, KrRrn]),
            c("Card 4111 1111 1111 1111 123", &[CreditCard]),
            c("Card 4111 1111 1111 1111 2027", &[CreditCard]),
            c("Card 4111 1111 1111 1111 12/27", &[CreditCard]),
            c("IBAN BE68 5390 0754 7034 EUR", &[Iban]),
            c("Tel +44 20 7946 0958 2024", &[Phone]),
            c("Tel.010-1234-5678", &[Phone]),
            c("No.4111111111111111", &[CreditCard]),
            c("ssn_123-45-6789", &[UsSsn]),
            c("http://192.0.2.1/admin", &[IpAddress]),
            c("http://192.0.2.1:8080", &[IpAddress]),
            c("198.51.100.42/32", &[IpAddress]),
            c("010-1234-5678/02-123-4567", &[Phone, Phone]),
            c("900101-1234568/851231-2345673", &[KrRrn, KrRrn]),
            c("123-45-6789/078-05-1120", &[UsSsn, UsSsn]),
            c("01012345678", &[Phone]),
            c("010.1234.5678", &[Phone]),
            c("1-800-555-0199", &[Phone]),
            c("555.123.4567", &[Phone]),
            c("(02) 123-4567", &[Phone]),
            c("4111.1111.1111.1111", &[CreditCard]),
            c("Card 4111\u{a0}1111\u{a0}1111\u{a0}1111 x", &[CreditCard]),
            c("900101\u{2013}1234568", &[KrRrn]),
            c("900101 1234568", &[KrRrn]),
            c("123 45 6789", &[UsSsn]),
            c("전화 ０１０-１２３４-５６７８ 입니다", &[Phone]),
            c("번호 ９００１０１-１２３４５６８", &[KrRrn]),
            c("카드 ４１１１１１１１１１１１１１１１", &[CreditCard]),
            c("메일 ａｌｉｃｅ＠ｅｘａｍｐｌｅ．ｃｏｍ", &[Email]),
            c("Pay gb82west12345698765432 now", &[Iban]),
            c("Pay GB82-WEST-1234-5698-7654-32 now", &[Iban]),
            c(
                "Account number (Shinhan Bank): 110-123-456789",
                &[BankAccount],
            ),
            c(
                "Payment goes to account holder at 555-0100 on request.",
                &[Phone],
            ),
            c("Call 1234-5678 after six.", &[Phone]),
            c("대표번호 1588\u{2013}1234 입니다", &[Phone]),
            c("Lines 555-0100/555-0101.", &[Phone, Phone]),
            c("Room 12 555-0100", &[Phone]),
        ]
    }

    #[test]
    fn red_team_values_are_found() {
        let failures: Vec<String> = red_team_cases()
            .into_iter()
            .filter_map(|(text, want)| {
                let got: Vec<PiiKind> = scan(&text).iter().map(|m| m.kind).collect();
                (got != want).then(|| format!("{text:?}: want {want:?}, got {got:?}"))
            })
            .collect();
        assert!(failures.is_empty(), "{failures:#?}");
    }

    #[test]
    fn overlapping_values_leak_nothing() {
        let token = &MIX[..32];
        for (text, secrets) in [
            (
                "+1 555 123 4567 4111 1111 1111 1111".to_string(),
                vec!["555", "4567", "4111", "1111"],
            ),
            (
                format!("{token}/jane.doe@example.com"),
                vec![token, "jane", "doe", "example"],
            ),
            (
                "+1 555 123 4567 900101-1234568".to_string(),
                vec!["555", "4567", "900101", "1234568"],
            ),
        ] {
            let masked = mask(&text, &scan(&text), MaskStyle::Label);
            for s in secrets {
                assert!(!masked.contains(s), "{text:?} leaks {s:?}: {masked:?}");
            }
        }
    }

    #[test]
    fn folded_text_reports_original_byte_ranges() {
        let (phone, card) = (
            "０１０-１２３４-５６７８",
            "4111\u{a0}1111\u{a0}1111\u{a0}1111",
        );
        let text = format!("전화 {phone}, 카드 {card} 끝");
        let found = scan(&text);
        assert_eq!(
            found
                .iter()
                .map(|m| (m.kind, &text[m.range.clone()]))
                .collect::<Vec<_>>(),
            vec![(Phone, phone), (CreditCard, card)]
        );
    }

    #[test]
    fn everyday_numbers_stay_unflagged() {
        for text in [
            "Released on 2024-01-15.",
            "Released on 2024.01.15.",
            "Meeting at 12:30:45 today.",
            "Section 1.2.3.4.5 applies.",
            "Windows v10.0.19041.1 installed.",
            "Order ORD-2024-000123 shipped.",
            "Tracking 123456789012 updated.",
            "ISBN 978-3-16-148410-0 is listed.",
            "Commit 9fceb02d0ae598e95dc970b74767f19372d61af8 merged.",
            "Id 123e4567-e89b-12d3-a456-426614174000 stored.",
            "See page 12/34.",
            "Total 1,234,567 won.",
            "Order 123456789 placed.",
            "From 2019-2024 the plan ran.",
            "Open 0900-1800 daily.",
            "Ref A-1234-5678 filed.",
            "Part 555-0100-B fits.",
            "Code x1234-5678 here.",
            "Item 123-4567 and 12345-6789.",
            "Pi is 314.1592 or 555 0100.",
            "Serial 1234-5678-9012 shipped.",
        ] {
            assert_eq!(scan(text), vec![], "{text:?}");
        }
    }

    #[test]
    #[ignore = "timing; run in release"]
    fn scan_perf_3000_chars() {
        let pii = [
            "alice@example.com".to_string(),
            "010-1234-5678".into(),
            "4111 1111 1111 1111".into(),
            "GB82WEST12345698765432".into(),
            "192.0.2.1".into(),
            "2001:db8::1".into(),
            "123-45-6789".into(),
            "900101-1234568".into(),
            format!("{}{}", "AKIA", "IOSFODNN7EXAMPLE"),
            jwt(r#"{"alg":"HS256"}"#, r#"{"sub":"1"}"#),
        ];
        let prose =
            "The quarterly report covers revenue, version 1.2.3 notes, and 2024-01-15 plans. "
                .repeat(3);
        let mut text = String::new();
        let mut i = 0;
        while text.len() < 3000 {
            text.push_str(&prose);
            text.push_str(&pii[i % pii.len()]);
            text.push(' ');
            i += 1;
        }
        let text: String = text.chars().take(3000).collect();

        let t = Instant::now();
        let cold_found = scan(&text);
        let cold = t.elapsed();
        assert!(cold_found.len() >= 9);
        for _ in 0..100 {
            scan(&text);
        }
        let mut times: Vec<Duration> = (0..1000)
            .map(|_| {
                let t = Instant::now();
                std::hint::black_box(scan(std::hint::black_box(&text)));
                t.elapsed()
            })
            .collect();
        times.sort();
        let median = times[times.len() / 2];
        println!("pii_guard scan: cold first call {cold:?}, median {median:?} over 1000 scans of 3000 chars");
        assert!(median < Duration::from_millis(1));
    }
}
