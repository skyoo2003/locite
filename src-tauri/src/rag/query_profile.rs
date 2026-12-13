// SPDX-License-Identifier: GPL-3.0-or-later
//! What a query looks like, read from its text alone, and the fusion that fits it (ADR-065).

use super::hybrid::Fusion;
use crate::storage::analyzer::{is_han, is_hangul, is_kana, query_readings, words};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueryScript {
    /// No Hangul, kana, or Han.
    Latin,
    /// Any Hangul, so Korean with English words in it too.
    Hangul,
    /// Kana or Han without Hangul: Japanese or Chinese.
    Han,
}

impl QueryScript {
    pub fn of(text: &str) -> Self {
        if text.chars().any(is_hangul) {
            Self::Hangul
        } else if text.chars().any(|c| is_kana(c) || is_han(c)) {
            Self::Han
        } else {
            Self::Latin
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct QueryProfile {
    pub script: QueryScript,
    /// The query has a quoted phrase, which every hit must contain.
    pub quoted: bool,
    /// Share of words with a digit, such as "72", "2.1", or "제60조". No row of `TABLE` reads it or
    /// `terms`: rows for them did not hold on held-out queries (ADR-065). The eval prints both.
    pub number_share: f32,
    /// Distinct search terms, in the reading with the fewest: the dictionary of another language
    /// splits words it does not know.
    pub terms: usize,
}

/// A row applies when each `Some` equals the profile's value.
struct Row {
    script: Option<QueryScript>,
    quoted: Option<bool>,
    fusion: Fusion,
}

const RRF: Fusion = Fusion::Rrf {
    k: 60.0,
    vector_weight: 1.0,
};

/// The first row that applies wins, and RRF when none does: Korean, Japanese, and Chinese.
const TABLE: &[Row] = &[
    // Every hit holds the phrase already, and no eval query has one to fit a weight on.
    Row {
        script: None,
        quoted: Some(true),
        fusion: RRF,
    },
    Row {
        script: Some(QueryScript::Latin),
        quoted: None,
        fusion: Fusion::Convex { alpha: 0.4 },
    },
];

impl QueryProfile {
    /// `query` is the text without operators; its quotes are already parsed away, so the caller
    /// says whether it had a phrase.
    pub fn of(query: &str, quoted: bool) -> Self {
        let words = words(query);
        let numbers = words
            .iter()
            .filter(|&&(a, b)| query[a..b].chars().any(char::is_numeric))
            .count();
        Self {
            script: QueryScript::of(query),
            quoted,
            number_share: numbers as f32 / words.len().max(1) as f32,
            terms: query_readings(query)
                .iter()
                .map(Vec::len)
                .min()
                .unwrap_or(0),
        }
    }

    pub fn fusion(&self) -> Fusion {
        TABLE
            .iter()
            .find(|r| {
                r.script.is_none_or(|s| s == self.script)
                    && r.quoted.is_none_or(|q| q == self.quoted)
            })
            .map_or(RRF, |r| r.fusion)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_reads_script_numbers_and_terms_in_each_language() {
        for (query, script, number_share, terms) in [
            (
                "72 hours security incident notification",
                QueryScript::Latin,
                0.2,
                5,
            ),
            ("What is the GPL", QueryScript::Latin, 0.0, 1),
            ("근로기준법 제60조", QueryScript::Hangul, 0.5, 6),
            ("Apache 라이선스", QueryScript::Hangul, 0.0, 2),
            ("休業手当の金額", QueryScript::Han, 0.0, 3),
            ("国家核心数据", QueryScript::Han, 0.0, 3),
            ("  ", QueryScript::Latin, 0.0, 0),
        ] {
            let p = QueryProfile::of(query, false);
            assert_eq!(
                (p.script, p.number_share, p.terms, p.quoted),
                (script, number_share, terms, false),
                "{query}"
            );
        }
    }

    #[test]
    fn the_table_gives_each_profile_its_fusion() {
        let convex = Fusion::Convex { alpha: 0.4 };
        for (query, quoted, fusion) in [
            ("termination notice", false, convex),
            ("termination notice", true, RRF),
            ("계약 해지", false, RRF),
            ("GPL 저작권 고지", false, RRF),
            ("解雇予告は何日前にするか", false, RRF),
            ("试用期最长多久", false, RRF),
            ("试用期最长多久", true, RRF),
        ] {
            assert_eq!(QueryProfile::of(query, quoted).fusion(), fusion, "{query}");
        }
        // The fallback is the fusion ADR-041 kept.
        assert_eq!(RRF, Fusion::default());
    }
}
