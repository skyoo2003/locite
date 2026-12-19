// SPDX-License-Identifier: GPL-3.0-or-later
//! Turns text into keyword-index terms. A word in Hangul, kana, or Han goes through Lindera with
//! the embedded dictionary of its language (mecab-ko-dic, IPADIC, or Jieba), and its content
//! morphemes become terms, so "계약서를" indexes as "계약서" plus its parts "계약" and "서", and
//! "個人情報の保護" as "個人", "情報", and "保護". Any other word is one lowercased term, the same
//! unit the unicode61 tokenizer makes, and a word of Latin letters is stemmed ("running" -> "run").
//! Pure and in-memory; each dictionary loads the first time its script appears.

use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::LazyLock;

use lindera::dictionary::load_dictionary;
use lindera::mode::Mode;
use lindera::segmenter::Segmenter;
use rust_stemmers::{Algorithm, Stemmer};

/// English words too common to help an ORed keyword query: with "of" alone nearly every chunk
/// would match.
pub(crate) const STOPWORDS: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "be", "by", "can", "do", "does", "for", "from", "has",
    "have", "how", "i", "if", "in", "is", "it", "its", "my", "of", "on", "or", "that", "the",
    "their", "this", "to", "was", "were", "what", "when", "where", "which", "who", "why", "will",
    "with", "you",
];

/// ko-dic: nouns, numerals, verb and adjective stems, roots, and foreign, Hanja, and number
/// tokens. Particles, endings, affixes, and symbols are dropped.
const KO_TAGS: &[&str] = &["NNG", "NNP", "NR", "VV", "VA", "XR", "SL", "SH", "SN"];

/// Korean verb and adjective stems that nearly every text has, so a query does not search by them:
/// do, become, be there, be like, be so, be how.
const KO_LIGHT: &[&str] = &["하", "되", "있", "같", "그렇", "이렇", "어떻"];

/// Jieba (ICTCLAS) tag initials dropped: particles, prepositions, conjunctions, pronouns,
/// adverbs, modal words, interjections, onomatopoeia, and punctuation.
const ZH_SKIP: &[char] = &['u', 'p', 'c', 'r', 'd', 'y', 'e', 'o', 'w'];

// shortcut: English Snowball for every Latin-script word, on both the index and the query side, so
// matching stays symmetric; pick the stemmer per document language once a non-English Latin eval set exists.
static STEMMER: LazyLock<Stemmer> = LazyLock::new(|| Stemmer::create(Algorithm::English));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lang {
    Ko,
    Ja,
    Zh,
}

impl Lang {
    fn segmenter(self) -> Option<&'static Segmenter> {
        fn load(uri: &str) -> Option<Segmenter> {
            load_dictionary(uri)
                .map(|d| Segmenter::new(Mode::Normal, d, None))
                .inspect_err(|_| tracing::error!("keyword dictionary {uri} failed to load"))
                .ok()
        }
        static KO: LazyLock<Option<Segmenter>> = LazyLock::new(|| load("embedded://ko-dic"));
        static JA: LazyLock<Option<Segmenter>> = LazyLock::new(|| load("embedded://ipadic"));
        static ZH: LazyLock<Option<Segmenter>> = LazyLock::new(|| load("embedded://jieba"));
        match self {
            Lang::Ko => KO.as_ref(),
            Lang::Ja => JA.as_ref(),
            Lang::Zh => ZH.as_ref(),
        }
    }

    /// The dictionary for a word: Hangul reads as Korean, kana as Japanese, and other Han as
    /// `han`. None for a word with none of them.
    fn of(word: &str, han: Lang) -> Option<Lang> {
        if word.chars().any(is_hangul) {
            Some(Lang::Ko)
        } else if word.chars().any(is_kana) {
            Some(Lang::Ja)
        } else if word.chars().any(is_han) {
            Some(han)
        } else {
            None
        }
    }

    /// The language of a text's Han-only words: Japanese if the text has kana, Korean if it has
    /// Hangul, else Chinese.
    fn of_han(text: &str) -> Lang {
        if text.chars().any(is_kana) {
            Lang::Ja
        } else if text.chars().any(is_hangul) {
            Lang::Ko
        } else {
            Lang::Zh
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Term {
    /// Byte range in the analyzed text. The parts of a compound share the compound's range.
    pub start: usize,
    pub end: usize,
    pub text: String,
    /// One part of a dictionary compound, indexed beside the whole word.
    pub part: bool,
    /// A form of a `KO_LIGHT` verb.
    pub light: bool,
}

pub fn analyze(text: &str) -> Vec<Term> {
    analyze_as(text, Lang::of_han(text))
}

/// `analyze` with the Han-only words read as `han`.
fn analyze_as(text: &str, han: Lang) -> Vec<Term> {
    let runs = words(text);
    let langs: Vec<Option<Lang>> = runs
        .iter()
        .map(|&(a, b)| Lang::of(&text[a..b], han))
        .collect();
    let mut out = Vec::new();
    let mut segmented = Vec::new();
    for lang in [Lang::Ko, Lang::Ja, Lang::Zh] {
        let mine: Vec<(usize, usize)> = runs
            .iter()
            .zip(&langs)
            .filter(|(_, l)| **l == Some(lang))
            .map(|(r, _)| *r)
            .collect();
        // Lindera reads the whole text, because a word alone loses the context that tells "정한"
        // (verb, stem "정하") from a noun.
        if !mine.is_empty()
            && lang
                .segmenter()
                .is_some_and(|seg| segment(seg, lang, text, &mine, &mut out))
        {
            segmented.push(lang);
        }
    }
    for (&(start, end), lang) in runs.iter().zip(&langs) {
        let word = &text[start..end];
        let done = lang.is_some_and(|l| segmented.contains(&l));
        // A word with digits ("제60조", "第13条") stays findable as written, beside its morphemes.
        if !done || word.chars().any(|c| c.is_ascii_digit()) {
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

/// The overlapping character pairs of each Hangul run, joined by spaces for an FTS5 column: a
/// phrase of them matches a word anywhere inside a longer one.
pub fn grams(text: &str) -> String {
    let mut out = String::new();
    for (a, b) in hangul_runs(text) {
        let run: Vec<char> = text[a..b].chars().collect();
        for pair in run.windows(2) {
            if !out.is_empty() {
                out.push(' ');
            }
            out.extend(pair);
        }
    }
    out
}

/// The distinct nouns of a query in Hangul, two syllables or longer, as written but for their
/// trailing particles and endings: "쿠버네티스를" is "쿠버네티스", whatever pieces the dictionary
/// cuts it in. Words of only verbs, adverbs, pronouns, and the like ("어떻게", "하나") are left out,
/// since nearly every text has them.
pub fn hangul_stems(query: &str) -> Vec<String> {
    // Before the segmenter, whose first use loads the dictionary.
    if !query.chars().any(is_hangul) {
        return Vec::new();
    }
    let mut tokens = Lang::Ko
        .segmenter()
        .and_then(|s| s.segment(Cow::Borrowed(query)).ok())
        .unwrap_or_default();
    let tokens: Vec<(usize, usize, String)> = tokens
        .iter_mut()
        .map(|t| {
            let tags = t.details().first().copied().unwrap_or_default().to_string();
            (t.byte_start, t.byte_end, tags)
        })
        .collect();
    let particle = |tag: &str| tag.starts_with('J') || matches!(tag, "VCP" | "XSV" | "XSA");
    let ending = |tag: &str| tag.starts_with('E');
    let mut out: Vec<String> = Vec::new();
    for (start, end) in hangul_runs(query) {
        let inside = || tokens.iter().filter(|t| t.0 >= start && t.1 <= end);
        let noun = |tags: &str| {
            !tags.starts_with(['J', 'E', 'V', 'M', 'I', 'X']) && !tags.starts_with("NP")
        };
        if !inside().any(|t| noun(&t.2)) {
            continue;
        }
        // Endings go only with the 하다 or 이다 before them: "장애보고서" reads as 장애 + 보 + 고서,
        // and cutting the ending 고서 would leave "장애보".
        let mut stem_end = end;
        for t in inside().collect::<Vec<_>>().into_iter().rev() {
            if !t.2.split('+').all(|tag| particle(tag) || ending(tag)) {
                break;
            }
            if !ending(&t.2) {
                stem_end = t.0;
            }
        }
        let stem = query
            .get(start..stem_end)
            .filter(|s| s.chars().nth(1).is_some());
        if let Some(stem) = stem.filter(|s| !out.iter().any(|o| o == s)) {
            out.push(stem.to_string());
        }
    }
    out
}

/// Byte ranges of the maximal runs of Hangul syllables.
fn hangul_runs(s: &str) -> Vec<(usize, usize)> {
    runs(s, |c| matches!(c, '\u{AC00}'..='\u{D7A3}'))
}

/// Distinct whole-word terms of a query without stopwords. Compound parts are left out so that
/// "계약서" does not also match every "서". A query has little context, so each Hangul word is
/// also analyzed alone ("계약서를 해지" reads "해지" as 하 + 지, but "해지" alone is the noun),
/// and a Han-only word as Japanese, Chinese, and Korean, since nothing says which it is.
pub fn query_terms(query: &str) -> Vec<String> {
    let alone = words(query).into_iter().flat_map(|(a, b)| {
        let word = &query[a..b];
        let hans: &[Lang] = match Lang::of(word, Lang::Zh) {
            Some(Lang::Ko) => &[Lang::Ko],
            Some(Lang::Zh) => &[Lang::Ja, Lang::Zh, Lang::Ko],
            _ => &[],
        };
        hans.iter()
            .flat_map(|&han| analyze_as(word, han))
            .map(move |t| Term {
                start: t.start + a,
                end: t.end + a,
                ..t
            })
            .collect::<Vec<_>>()
    });
    distinct_terms(query, analyze(query).into_iter().chain(alone))
}

/// The query's terms once per language its Han-only words can be read in, or just `query_terms`
/// when it has none. `query_terms` holds every reading at once, which helps a search, but a text
/// matches the terms of one language only, so a share of matched terms must count one reading.
pub fn query_readings(query: &str) -> Vec<Vec<String>> {
    let han_only = |&(a, b): &(usize, usize)| Lang::of(&query[a..b], Lang::Zh) == Some(Lang::Zh);
    if !words(query).iter().any(han_only) {
        return vec![query_terms(query)];
    }
    [Lang::Ja, Lang::Zh, Lang::Ko]
        .map(|han| distinct_terms(query, analyze_as(query, han)))
        .into()
}

/// The texts of whole-word terms of `query`, once each, without stopwords, and without light verbs
/// unless it has nothing else.
fn distinct_terms(query: &str, terms: impl IntoIterator<Item = Term>) -> Vec<String> {
    let mut seen = HashSet::new();
    let terms: Vec<Term> = terms
        .into_iter()
        // Stopwords are checked as written: "does" stems to "doe".
        .filter(|t| !t.part && !STOPWORDS.contains(&query[t.start..t.end].to_lowercase().as_str()))
        .collect();
    let only_light = terms.iter().all(|t| t.light);
    terms
        .into_iter()
        .filter(|t| only_light || !t.light)
        .map(|t| t.text)
        .filter(|t| seen.insert(t.clone()))
        .collect()
}

/// Pushes the content morphemes that fall inside `runs`, the words of `text` in `lang`. False
/// when Lindera fails on the text.
fn segment(
    seg: &Segmenter,
    lang: Lang,
    text: &str,
    runs: &[(usize, usize)],
    out: &mut Vec<Term>,
) -> bool {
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
        let d: Vec<String> = tok.details().into_iter().map(str::to_string).collect();
        let light = lang == Lang::Ko && is_light(&d, &surface);
        let mut push = |text: &str, part: bool| {
            out.push(Term {
                light,
                ..term(start, end, text, part)
            })
        };
        match lang {
            Lang::Ko => korean(&d, &surface, &mut push),
            Lang::Ja => japanese(&d, &surface, &mut push),
            Lang::Zh => {
                let tag = d.first().and_then(|t| t.chars().next());
                if !tag.is_some_and(|c| ZH_SKIP.contains(&c)) {
                    push(&surface, false);
                }
            }
        }
    }
    true
}

/// Whether a ko-dic token is a form of a `KO_LIGHT` verb or adjective.
fn is_light(d: &[String], surface: &str) -> bool {
    let verb = d
        .first()
        .is_some_and(|t| t.starts_with("VV") || t.starts_with("VA"));
    let stem = match d.get(7) {
        Some(e) if e != "*" => e.split('/').next().unwrap_or(surface),
        _ => surface,
    };
    verb && KO_LIGHT.contains(&stem)
}

/// ko-dic details: tag, meaning, final consonant, reading, type, first tag, last tag,
/// expression ("정하/VV/*+ᆫ/ETM/*").
fn korean(d: &[String], surface: &str, push: &mut impl FnMut(&str, bool)) {
    let tag = d.first().map(|t| t.split('+').next().unwrap_or(t));
    if !tag.is_some_and(|t| KO_TAGS.contains(&t)) {
        return;
    }
    let morphemes = || {
        d.get(7)
            .into_iter()
            .flat_map(|e| e.split('+'))
            .filter_map(|m| {
                let mut f = m.split('/');
                Some((f.next()?, f.next()?))
            })
    };
    match d.get(4).map(String::as_str) {
        // An inflected form indexes as its stem ("정한" -> "정하") and as written, since a
        // short query can read the other way ("해지" as 하 + 지).
        Some("Inflect") => {
            let stem = morphemes().next().map_or(surface, |m| m.0);
            push(stem, false);
            if stem != surface {
                push(surface, false);
            }
        }
        Some("Compound") => {
            push(surface, false);
            for (m, tag) in morphemes() {
                if KO_TAGS.contains(&tag) && m != surface {
                    push(m, true);
                }
            }
        }
        _ => push(surface, false),
    }
}

/// IPADIC details: part of speech, three subclasses, conjugation type and form, base form,
/// reading, pronunciation. Nouns index as written, independent verbs and adjectives as their
/// base form ("施行した" -> "する"), and the rest is dropped.
fn japanese(d: &[String], surface: &str, push: &mut impl FnMut(&str, bool)) {
    let field = |i: usize| d.get(i).map(String::as_str);
    match (field(0), field(1)) {
        (Some("名詞"), Some(sub)) if !matches!(sub, "非自立" | "代名詞" | "接尾") => {
            push(surface, false)
        }
        (Some("動詞" | "形容詞"), Some("自立")) => match field(6) {
            Some(base) if base != "*" => push(base, false),
            _ => push(surface, false),
        },
        (Some("UNK") | None, _) => push(surface, false),
        _ => {}
    }
}

/// A word without a dictionary: stemmed when it is all Latin letters, else lowercased as written.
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
        light: false,
    }
}

pub(crate) fn is_hangul(c: char) -> bool {
    matches!(c, '\u{AC00}'..='\u{D7A3}' | '\u{1100}'..='\u{11FF}' | '\u{3130}'..='\u{318F}')
}

/// Hiragana and katakana, including half-width katakana.
pub(crate) fn is_kana(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30FF}' | '\u{31F0}'..='\u{31FF}' | '\u{FF66}'..='\u{FF9F}')
}

/// CJK unified ideographs, extension A, and compatibility ideographs.
pub(crate) fn is_han(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}')
}

/// Byte ranges of maximal alphanumeric runs.
pub(crate) fn words(s: &str) -> Vec<(usize, usize)> {
    runs(s, char::is_alphanumeric)
}

/// Byte ranges of the maximal runs of chars that `of` accepts.
fn runs(s: &str, of: impl Fn(char) -> bool) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, ch) in s.char_indices() {
        match (of(ch), start) {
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
    fn hangul_stems_keep_the_written_word_without_its_particles() {
        assert_eq!(
            hangul_stems("쿠버네티스를 저장소에서 재계약은"),
            ["쿠버네티스", "저장소", "재계약"]
        );
        assert_eq!(
            hangul_stems("장애보고서는 해지하고는 회의실이다"),
            ["장애보고서", "해지", "회의실"]
        );
        // One syllable has no bigram.
        assert_eq!(hangul_stems("집을 GPL 계약, 계약"), ["계약"]);
        assert!(hangul_stems("the GPL 個人情報").is_empty());
        assert_eq!(hangul_stems("가용성은 어떻게 계산하나"), ["가용성", "계산"]);
    }

    #[test]
    fn grams_are_the_pairs_of_each_hangul_run() {
        assert_eq!(
            grams("저장소 v2 집 k8s클러스터"),
            "저장 장소 클러 러스 스터"
        );
        assert_eq!(grams("GPL-3.0 제60조"), "");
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
    fn query_terms_skip_light_verbs_unless_nothing_else_is_left() {
        assert_eq!(query_terms("자료가 있는지"), ["자료"]);
        assert_eq!(query_terms("무엇을 해야 되나"), ["하", "해야", "되"]);
        // The index keeps them, so a query of only those still finds something.
        assert!(texts("자료가 있는지").contains(&"있".to_string()));
    }

    #[test]
    fn an_irregular_verb_shares_a_term_with_its_other_forms() {
        for (a, b, stem) in [
            ("소리를 들어서", "소리를 듣다", "듣"),
            ("고기를 구워", "고기를 굽다", "굽"),
            ("새로 지은 건물", "건물을 짓다", "짓"),
            ("버튼을 눌러", "버튼을 누르다", "누르"),
            ("빌린 책", "책을 빌리다", "빌리"),
        ] {
            for (index, query) in [(a, b), (b, a)] {
                assert!(texts(index).contains(&stem.to_string()), "{index}");
                assert!(query_terms(query).contains(&stem.to_string()), "{query}");
            }
        }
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
    fn japanese_keeps_nouns_and_base_forms() {
        assert_eq!(
            texts("個人情報の保護に関する法律を施行した"),
            ["個人", "情報", "保護", "法律", "施行", "する"]
        );
    }

    #[test]
    fn chinese_drops_particles_and_punctuation() {
        assert_eq!(texts("保护作者的权利，"), ["保护", "作者", "权利"]);
    }

    #[test]
    fn han_only_query_words_read_as_every_language() {
        // Alone, "個人情報" is Chinese by default; the Japanese reading must also be there.
        let q = query_terms("個人情報");
        assert!(
            q.contains(&"個人".to_string()) && q.contains(&"情報".to_string()),
            "{q:?}"
        );
        // In a Japanese text, Han-only words take the Japanese dictionary.
        assert_eq!(Lang::of_han("情報の保護"), Lang::Ja);
        assert_eq!(Lang::of_han("个人信息保护法"), Lang::Zh);
    }

    #[test]
    fn a_reading_holds_the_terms_of_one_language() {
        let q = "数据分类分级保护制度";
        let readings = query_readings(q);
        assert_eq!(readings.len(), 3);
        // The Chinese reading is the one a Chinese text can match in full.
        let zh: HashSet<String> = texts(q).into_iter().collect();
        assert!(readings.iter().any(|r| r.iter().all(|t| zh.contains(t))));
        assert!(!query_terms(q).iter().all(|t| zh.contains(t)));
        // Nothing to choose between without a Han-only word.
        for q in ["What is the GPL", "계약서를 해지", "休業手当の金額"] {
            assert_eq!(query_readings(q), [query_terms(q)]);
        }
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
