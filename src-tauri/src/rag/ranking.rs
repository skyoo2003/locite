// SPDX-License-Identifier: GPL-3.0-or-later
//! The order of Hybrid results: one weighted sum of signals for every language (ADR-095).

use crate::storage::analyzer::{is_han, is_hangul, is_kana};

/// Letters of a passage long enough to say something; a heading alone has fewer. A Hangul, kana,
/// or Han letter counts as two.
const FULL_LETTERS: f32 = 60.0;
/// Share of letters and digits among the visible characters of clean text, tables included.
const CLEAN_SHARE: f32 = 0.6;

/// A year in nanoseconds: a file this much older than the newest candidate has half its recency.
const HALF_LIFE_NS: f32 = 365.0 * 86_400.0 * 1e9;

/// What is known about one candidate, each from 0 to 1 and higher is better. A signal that does
/// not apply is 0 for every candidate, so it moves nothing.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Signals {
    /// The reranker's probability that the passage answers the query; 0 until it has read it.
    pub relevance: f32,
    /// Cosine similarity scaled within the candidates; 0 once the reranker, the better judge of the
    /// same thing, has read the passage.
    pub similarity: f32,
    /// bm25 of the query's terms over the best among the candidates.
    pub bm25: f32,
    /// The same for Hangul words found inside longer ones.
    pub gram: f32,
    /// Share of the query's terms that stand close together.
    pub proximity: f32,
    /// Low for a heading alone and for text that came out garbled, such as a badly read scan.
    pub quality: f32,
    /// How new the file is next to the newest candidate.
    pub recency: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Weights {
    pub relevance: f32,
    pub similarity: f32,
    pub bm25: f32,
    pub gram: f32,
    pub proximity: f32,
    pub quality: f32,
    pub recency: f32,
}

impl Weights {
    /// Fitted on the eval sets of every language (ADR-095), but for `quality` and `recency`, which
    /// no set can show: those are small enough to settle only near ties.
    pub const DEFAULT: Self = Self {
        relevance: 1.0,
        similarity: 0.2,
        bm25: 0.1,
        gram: 0.05,
        proximity: 0.1,
        quality: 0.05,
        recency: 0.01,
    };

    pub fn score(&self, s: &Signals) -> f32 {
        self.relevance * s.relevance
            + self.similarity * s.similarity
            + self.bm25 * s.bm25
            + self.gram * s.gram
            + self.proximity * s.proximity
            + self.quality * s.quality
            + self.recency * s.recency
    }
}

/// A reranker logit as a probability.
pub fn sigmoid(logit: f32) -> f32 {
    1.0 / (1.0 + (-logit).exp())
}

/// Each value over the largest; all 0 when none is above 0.
pub fn over_max(values: &[f32]) -> Vec<f32> {
    let max = values.iter().copied().fold(0.0, f32::max);
    let scale = if max > 0.0 { 1.0 / max } else { 0.0 };
    values.iter().map(|v| v.max(0.0) * scale).collect()
}

/// 1 for the largest, 0 for the smallest; all 0 when every value is equal, which tells nothing
/// apart and must not put them all above a candidate without the value.
pub fn min_max(values: &[f32]) -> Vec<f32> {
    let lo = values.iter().copied().fold(f32::INFINITY, f32::min);
    let hi = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    values
        .iter()
        .map(|v| if hi > lo { (v - lo) / (hi - lo) } else { 0.0 })
        .collect()
}

/// How readable a passage is, from its text alone: the index does not keep whether a page was read
/// by OCR, and a page read well loses nothing.
pub fn quality(text: &str) -> f32 {
    let (mut visible, mut clean, mut letters) = (0.0f32, 0.0f32, 0.0f32);
    for c in text.chars().filter(|c| !c.is_whitespace()) {
        visible += 1.0;
        // A lone jamo ("ㅇㄹ") is a syllable that was not put together.
        if c.is_alphanumeric() && !matches!(c, '\u{3130}'..='\u{318F}') {
            clean += 1.0;
            letters += if is_hangul(c) || is_kana(c) || is_han(c) {
                2.0
            } else {
                1.0
            };
        }
    }
    if visible == 0.0 {
        return 0.0;
    }
    (letters / FULL_LETTERS).min(1.0) * (clean / visible / CLEAN_SHARE).min(1.0)
}

/// 1 for the newest modification time (ns), halved per year behind it, 0 when unknown. Measured
/// from the newest candidate and not from now, so the order does not change with the clock.
pub fn recency(mtimes: &[Option<i64>]) -> Vec<f32> {
    let newest = mtimes.iter().flatten().max().copied();
    mtimes
        .iter()
        .map(|m| match (m, newest) {
            (Some(m), Some(newest)) => 0.5f32.powf(newest.abs_diff(*m) as f32 / HALF_LIFE_NS),
            _ => 0.0,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signals_are_scaled_to_0_and_1() {
        assert_eq!(over_max(&[4.0, 1.0, 0.0]), [1.0, 0.25, 0.0]);
        assert_eq!(over_max(&[0.0, 0.0]), [0.0, 0.0]);
        assert!(over_max(&[]).is_empty());
        assert_eq!(min_max(&[0.9, 0.5, 0.7])[1], 0.0);
        assert_eq!(min_max(&[0.3, 0.3]), [0.0, 0.0]);
        assert_eq!(sigmoid(0.0), 0.5);
        let year = HALF_LIFE_NS as i64;
        let r = recency(&[Some(year), Some(2 * year), None]);
        assert!((r[0] - 0.5).abs() < 1e-3);
        assert_eq!(r[1..], [1.0, 0.0]);
        // Dates from broken clocks stay in range.
        assert!(recency(&[Some(i64::MIN), Some(i64::MAX)])
            .iter()
            .all(|v| (0.0..=1.0).contains(v)));
    }

    #[test]
    fn quality_is_low_for_a_heading_alone_and_for_garbled_text() {
        for whole in [
            "Either party may terminate this agreement by giving thirty days written notice.",
            "연차 휴가는 사용하기 사흘 전까지 부서장에게 신청하고 승인을 받아야 한다.",
            "| 항목 | 금액 | 비고 |\n|---|---|---|\n| 교통비 | 30,000원 | 영수증을 붙여 제출한다 |\n\
             | 숙박비 | 90,000원 | 1박 기준 한도 금액이다 |",
        ] {
            assert_eq!(quality(whole), 1.0, "{whole}");
        }
        assert!(quality("제3장 휴가") < 0.3);
        assert!(quality(&"~ㅇ| .ㄹ,; 휴 ^ㅏ ".repeat(20)) < 0.4);
        assert_eq!(quality(" \n"), 0.0);
    }

    #[test]
    fn the_score_is_the_weighted_sum() {
        let w = Weights {
            relevance: 1.0,
            similarity: 0.2,
            bm25: 0.5,
            gram: 0.25,
            proximity: 0.2,
            quality: 0.1,
            recency: 0.1,
        };
        let s = Signals {
            relevance: 0.5,
            similarity: 0.5,
            bm25: 1.0,
            gram: 1.0,
            proximity: 0.5,
            quality: 0.5,
            recency: 1.0,
        };
        assert!((w.score(&s) - 1.6).abs() < 1e-6);
        assert_eq!(w.score(&Signals::default()), 0.0);
    }
}
