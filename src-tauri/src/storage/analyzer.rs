// SPDX-License-Identifier: GPL-3.0-or-later
//! Turns text into keyword-index terms. A word with Hangul goes through Lindera with the
//! embedded mecab-ko-dic, and its content morphemes become terms, so "계약서를" indexes as
//! "계약서" plus its parts "계약" and "서". Any other word is one lowercased term, the same unit
//! the unicode61 tokenizer makes, and a word of Latin letters is stemmed ("running" -> "run").
//! Pure and in-memory; the dictionary loads on first use.

use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::LazyLock;

use lindera::dictionary::load_dictionary;
use lindera::mode::Mode;
use lindera::segmenter::Segmenter;
use rust_stemmers::{Algorithm, Stemmer};

/// English words too common to help an ORed keyword query: with "of" alone nearly every chunk
/// would match.
const STOPWORDS: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "be", "by", "can", "do", "does", "for", "from", "has",
    "have", "how", "i", "if", "in", "is", "it", "its", "my", "of", "on", "or", "that", "the",
    "their", "this", "to", "was", "were", "what", "when", "where", "which", "who", "why", "will",
    "with", "you",
];

/// Nouns, numerals, verb and adjective stems, roots, and foreign, Hanja, and number tokens.
/// Particles, endings, affixes, and symbols are dropped.
const CONTENT_TAGS: &[&str] = &["NNG", "NNP", "NR", "VV", "VA", "XR", "SL", "SH", "SN"];

static SEGMENTER: LazyLock<Option<Segmenter>> = LazyLock::new(|| {
    load_dictionary("embedded://ko-dic")
        .map(|d| Segmenter::new(Mode::Normal, d, None))
        .inspect_err(|_| tracing::error!("Korean dictionary failed to load"))
        .ok()
});

// shortcut: English Snowball for every Latin-script word, on both the index and the query side, so
// matching stays symmetric; pick the stemmer per document language once a non-English Latin eval set exists.
static STEMMER: LazyLock<Stemmer> = LazyLock::new(|| Stemmer::create(Algorithm::English));

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Term {
    /// Byte range in the analyzed text. The parts of a compound share the compound's range.
    pub start: usize,
    pub end: usize,
    pub text: String,
    /// One part of a dictionary compound, indexed beside the whole word.
    pub part: bool,
}

pub fn analyze(text: &str) -> Vec<Term> {
    let runs = words(text);
    let korean_runs: Vec<(usize, usize)> = runs
        .iter()
        .copied()
        .filter(|&(a, b)| text[a..b].chars().any(is_hangul))
        .collect();
    let mut out = Vec::new();
    // Lindera reads the whole text, because a word alone loses the context that tells "정한"
    // (verb, stem "정하") from a noun.
    let segmented = match SEGMENTER.as_ref() {
        Some(seg) if !korean_runs.is_empty() => korean(seg, text, &korean_runs, &mut out),
        _ => false,
    };
    for &(start, end) in &runs {
        let word = &text[start..end];
        let in_korean = korean_runs.binary_search(&(start, end)).is_ok();
        // A Korean word with digits ("제60조") stays findable as written, beside its morphemes.
        if !in_korean || !segmented || word.chars().any(|c| c.is_ascii_digit()) {
            out.push(latin(start, end, word));
        }
    }
    out.sort_by_key(|t| t.start);
    out
}

/// The terms of `text` joined by spaces, for an FTS5 column whose unicode61 tokenizer then sees
/// one token per term.
pub fn index_text(text: &str) -> String {
    analyze(text)
        .into_iter()
        .map(|t| t.text)
        .collect::<Vec<_>>()
        .join(" ")
}

/// Distinct whole-word terms of a query without stopwords. Compound parts are left out so that
/// "계약서" does not also match every "서". A query has little context, so each word is also
/// analyzed alone: "계약서를 해지" reads "해지" as 하 + 지, but "해지" alone is the noun.
pub fn query_terms(query: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let alone = words(query)
        .into_iter()
        .filter(|&(a, b)| query[a..b].chars().any(is_hangul))
        .flat_map(|(a, b)| {
            analyze(&query[a..b]).into_iter().map(move |t| Term {
                start: t.start + a,
                end: t.end + a,
                ..t
            })
        });
    analyze(query)
        .into_iter()
        .chain(alone)
        // Stopwords are checked as written: "does" stems to "doe".
        .filter(|t| !t.part && !STOPWORDS.contains(&query[t.start..t.end].to_lowercase().as_str()))
        .map(|t| t.text)
        .filter(|t| seen.insert(t.clone()))
        .collect()
}

/// Pushes the content morphemes that fall inside `runs`, the Hangul words of `text`. False
/// when Lindera fails on the text.
fn korean(seg: &Segmenter, text: &str, runs: &[(usize, usize)], out: &mut Vec<Term>) -> bool {
    let Ok(mut tokens) = seg.segment(Cow::Borrowed(text)) else {
        return false;
    };
    for tok in &mut tokens {
        let (start, end) = (tok.byte_start, tok.byte_end);
        let run = runs.partition_point(|r| r.1 <= start);
        if runs.get(run).is_none_or(|r| r.0 > start || r.1 < end) {
            continue;
        }
        let surface = tok.surface.to_string();
        // ko-dic details: tag, meaning, final consonant, reading, type, first tag, last tag,
        // expression ("정하/VV/*+ᆫ/ETM/*").
        let d: Vec<String> = tok.details().into_iter().map(str::to_string).collect();
        let tag = d.first().map(|t| t.split('+').next().unwrap_or(t));
        if !tag.is_some_and(|t| CONTENT_TAGS.contains(&t)) {
            continue;
        }
        let kind = d.get(4).map(String::as_str);
        let morphemes = || {
            d.get(7)
                .into_iter()
                .flat_map(|e| e.split('+'))
                .filter_map(|m| {
                    let mut f = m.split('/');
                    Some((f.next()?, f.next()?))
                })
        };
        match kind {
            // An inflected form indexes as its stem ("정한" -> "정하") and as written, since a
            // short query can read the other way ("해지" as 하 + 지).
            Some("Inflect") => {
                let stem = morphemes().next().map_or(surface.as_str(), |m| m.0);
                out.push(term(start, end, stem, false));
                if stem != surface {
                    out.push(term(start, end, &surface, false));
                }
            }
            Some("Compound") => {
                out.push(term(start, end, &surface, false));
                for (m, tag) in morphemes() {
                    if CONTENT_TAGS.contains(&tag) && m != surface {
                        out.push(term(start, end, m, true));
                    }
                }
            }
            _ => out.push(term(start, end, &surface, false)),
        }
    }
    true
}

/// A non-Korean word: stemmed when it is all Latin letters, else lowercased as written.
fn latin(start: usize, end: usize, word: &str) -> Term {
    let mut t = term(start, end, word, false);
    if t.text.chars().all(|c| c.is_alphabetic() && c < '\u{0250}') {
        t.text = STEMMER.stem(&t.text).into_owned();
    }
    t
}

fn term(start: usize, end: usize, text: &str, part: bool) -> Term {
    Term {
        start,
        end,
        text: text.to_lowercase(),
        part,
    }
}

fn is_hangul(c: char) -> bool {
    matches!(c, '\u{AC00}'..='\u{D7A3}' | '\u{1100}'..='\u{11FF}' | '\u{3130}'..='\u{318F}')
}

/// Byte ranges of maximal alphanumeric runs.
fn words(s: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, ch) in s.char_indices() {
        match (ch.is_alphanumeric(), start) {
            (true, None) => start = Some(i),
            (false, Some(st)) => {
                out.push((st, i));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(st) = start {
        out.push((st, s.len()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(s: &str) -> Vec<String> {
        analyze(s).into_iter().map(|t| t.text).collect()
    }

    #[test]
    fn korean_drops_particles_and_endings() {
        assert_eq!(texts("계약서를 해지하고"), ["계약서", "계약", "서", "해지"]);
        assert_eq!(texts("정한 기간이"), ["정하", "정한", "기간"]);
    }

    #[test]
    fn query_terms_skip_compound_parts_and_stopwords() {
        let q = query_terms("계약서를 해지");
        assert!(q.contains(&"계약서".to_string()) && q.contains(&"해지".to_string()));
        assert!(!q.contains(&"서".to_string()));
        assert_eq!(query_terms("What is the GPL"), ["gpl"]);
        // A word's own analysis keeps its place in the query.
        assert!(query_terms("가 해지").contains(&"해지".to_string()));
    }

    #[test]
    fn other_words_split_like_unicode61() {
        assert_eq!(
            texts("GPL-3.0 Free Software"),
            ["gpl", "3", "0", "free", "softwar"]
        );
    }

    #[test]
    fn latin_words_are_stemmed_on_both_sides() {
        assert_eq!(texts("Terminating agreements"), ["termin", "agreement"]);
        assert_eq!(query_terms("terminated agreement"), ["termin", "agreement"]);
        assert_eq!(query_terms("Does it apply"), ["appli"]);
        assert_eq!(texts("v2 Ωmega"), ["v2", "ωmega"]);
    }

    #[test]
    fn article_numbers_keep_the_written_form() {
        let t = texts("제60조");
        assert!(t.contains(&"60".to_string()));
        assert!(t.contains(&"제60조".to_string()));
    }

    #[test]
    fn spans_point_into_the_text() {
        let s = "the 계약서를 보라";
        let t = analyze(s);
        let first = t.iter().find(|t| t.text == "계약서").unwrap();
        assert_eq!(&s[first.start..first.end], "계약서");
    }
}
