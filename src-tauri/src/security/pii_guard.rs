// SPDX-License-Identifier: GPL-3.0-or-later
//! Finds personal details and secrets in text before it leaves the app through the clipboard,
//! and masks them. Local regexes and validation functions only.

use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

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
    IpAddress,
    KrRrn,
    UsSsn,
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

/// Findings in `text`, sorted by start and never overlapping.
// STUB: email only, replaced by the full scanner.
pub fn scan(text: &str) -> Vec<PiiMatch> {
    static EMAIL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}").expect("valid regex")
    });
    EMAIL
        .find_iter(text)
        .map(|m| PiiMatch {
            kind: PiiKind::Email,
            range: m.range(),
        })
        .collect()
}

/// `text` with every match in `matches` (sorted, non-overlapping, from [`scan`]) replaced.
// STUB: label style only, replaced by the full masker.
pub fn mask(text: &str, matches: &[PiiMatch], _style: MaskStyle) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for m in matches {
        out.push_str(&text[at..m.range.start]);
        out.push_str(&format!("[REDACTED:{:?}]", m.kind).to_uppercase());
        at = m.range.end;
    }
    out.push_str(&text[at..]);
    out
}

/// Returns the text to put on the clipboard. Removed once every copy goes through `commit_copy`.
pub fn before_copy(text: String) -> String {
    text
}
