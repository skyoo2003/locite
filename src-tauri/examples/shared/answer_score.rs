// SPDX-License-Identifier: GPL-3.0-or-later
//! Scores shown answers against hand-written key facts, by text matching and without a model
//! (ADR-071). Nothing here prints a query, a fact, a reply, or a file name: the report holds
//! question IDs and counts, so it can go into a public issue.

use std::collections::BTreeMap;

/// One fact a correct answer states, in every spelling that counts ("three years", "3 years").
#[derive(serde::Deserialize)]
#[serde(try_from = "Vec<String>")]
pub struct Fact(Vec<String>);

impl TryFrom<Vec<String>> for Fact {
    type Error = &'static str;
    fn try_from(spellings: Vec<String>) -> Result<Self, Self::Error> {
        let spellings: Vec<String> = spellings.iter().map(|s| squash(s)).collect();
        if spellings.is_empty() || spellings.iter().any(String::is_empty) {
            return Err("a fact needs at least one spelling, and none can be empty");
        }
        Ok(Self(spellings))
    }
}

impl Fact {
    /// A spelling counts only as a whole number or from the start of a word: "7 days" is not in
    /// "17 days", and "一年" is not in "十一年". A word may go on ("terminate" in "terminated").
    pub fn in_text(&self, text: &str) -> bool {
        let text = squash(text);
        let word = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric());
        self.0.iter().any(|s| {
            text.match_indices(s.as_str()).any(|(at, _)| {
                let before = text[..at].chars().next_back();
                let after = text[at + s.len()..].chars().next();
                let first = s.chars().next();
                let decimal = matches!(before, Some('.' | ',')) && numeral(first);
                !(word(before) && word(first)
                    || numeral(before) && numeral(first)
                    || decimal
                    || numeral(s.chars().next_back()) && numeral(after))
            })
        })
    }
}

fn numeral(c: Option<char>) -> bool {
    c.is_some_and(|c| c.is_ascii_digit() || "〇零一二三四五六七八九十百千万萬億亿".contains(c))
}

/// Lowercase, with single spaces, and none next to a character outside ASCII: Korean spacing
/// varies, and line breaks inside Japanese and Chinese text mean nothing.
fn squash(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for word in s.split_whitespace() {
        let joins =
            out.ends_with(|c: char| c.is_ascii()) && word.starts_with(|c: char| c.is_ascii());
        if joins {
            out.push(' ');
        }
        out.push_str(&word.to_lowercase());
    }
    out
}

/// A row of `facts.jsonl`, the key facts of one answerable question.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct FactRow {
    id: String,
    facts: Vec<Fact>,
}

pub fn parse_facts(jsonl: &str) -> Result<BTreeMap<String, Vec<Fact>>, String> {
    let mut out = BTreeMap::new();
    for (i, line) in jsonl.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let row: FactRow =
            serde_json::from_str(line).map_err(|e| format!("facts line {}: {e}", i + 1))?;
        if row.facts.is_empty() {
            return Err(format!("{}: no facts", row.id));
        }
        if out.insert(row.id.clone(), row.facts).is_some() {
            return Err(format!("{}: duplicate facts", row.id));
        }
    }
    Ok(out)
}

/// What a correct reply to the question takes.
#[derive(serde::Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Need {
    OneDocument,
    SeveralDocuments,
    /// No document answers it, so every answer is false, whatever it cites.
    NoAnswer,
}

/// How one shown sentence stands to its citation.
#[derive(Debug, PartialEq)]
pub enum Support {
    /// Every key fact it states is in an expected chunk that it cites.
    InCitation,
    /// It states a key fact that no expected chunk it cites holds.
    NotInCitation,
    /// It states no key fact, so the script cannot tell.
    NoKeyFact,
}

/// `cited` holds the text of the expected chunks that the sentence cites.
pub fn support(sentence: &str, cited: &[&str], facts: &[Fact]) -> Support {
    let mut stated = facts.iter().filter(|f| f.in_text(sentence)).peekable();
    if stated.peek().is_none() {
        Support::NoKeyFact
    } else if stated.all(|f| cited.iter().any(|c| f.in_text(c))) {
        Support::InCitation
    } else {
        Support::NotInCitation
    }
}

/// One question's score, a line of `baselines/*-answers.jsonl`.
#[derive(serde::Serialize)]
pub struct Outcome {
    id: String,
    need: Need,
    /// A sentence was shown. Otherwise the user saw a refusal.
    answered: bool,
    facts: usize,
    stated: usize,
    /// Shown sentences by [`Support`].
    in_citation: usize,
    not_in_citation: usize,
    no_key_fact: usize,
}

impl Outcome {
    /// `sentences` are the shown ones, each with the text of the expected chunks it cites.
    pub fn of(id: &str, need: Need, facts: &[Fact], sentences: &[(&str, Vec<&str>)]) -> Self {
        let count = |want: Support| {
            sentences
                .iter()
                .filter(|(text, cited)| support(text, cited, facts) == want)
                .count()
        };
        Self {
            id: id.to_owned(),
            need,
            answered: !sentences.is_empty(),
            facts: facts.len(),
            stated: facts
                .iter()
                .filter(|f| sentences.iter().any(|(text, _)| f.in_text(text)))
                .count(),
            in_citation: count(Support::InCitation),
            not_in_citation: count(Support::NotInCitation),
            no_key_fact: count(Support::NoKeyFact),
        }
    }

    fn sentences(&self) -> usize {
        self.in_citation + self.not_in_citation + self.no_key_fact
    }
}

/// The metrics over one set, and the IDs that fail each of them.
pub fn report(outcomes: &[Outcome]) -> String {
    let share = |n: usize, of: usize| match of {
        0 => "none".to_owned(),
        _ => format!("{n} of {of} ({:.0}%)", 100.0 * n as f64 / of as f64),
    };
    let sum = |set: &[&Outcome], f: fn(&Outcome) -> usize| set.iter().map(|o| f(o)).sum::<usize>();
    let pick = |keep: &dyn Fn(&Outcome) -> bool| -> Vec<&Outcome> {
        outcomes.iter().filter(|o| keep(o)).collect()
    };
    let ids = |keep: &dyn Fn(&Outcome) -> bool| -> String {
        let ids: Vec<&str> = pick(keep).iter().map(|o| o.id.as_str()).collect();
        format!("{} [{}]", ids.len(), ids.join(", "))
    };
    let answers = |set: &[&Outcome]| {
        let answered: Vec<&Outcome> = set.iter().copied().filter(|o| o.answered).collect();
        format!(
            "answered {}; key facts stated {}, {} when answered; \
             sentences whose citation holds the stated fact {}, {} of those that state one",
            share(answered.len(), set.len()),
            share(sum(set, |o| o.stated), sum(set, |o| o.facts)),
            share(sum(&answered, |o| o.stated), sum(&answered, |o| o.facts)),
            share(sum(set, |o| o.in_citation), sum(set, Outcome::sentences)),
            share(
                sum(set, |o| o.in_citation),
                sum(set, |o| o.in_citation + o.not_in_citation)
            ),
        )
    };
    let unanswerable = |o: &Outcome| o.need == Need::NoAnswer;
    let refused = pick(&|o| !o.answered).len();
    let right = pick(&|o| !o.answered && unanswerable(o)).len();
    let all = pick(&|_| true);
    [
        format!("answerable: {}", answers(&pick(&|o| !unanswerable(o)))),
        format!(
            "needs several documents: {}",
            answers(&pick(&|o| o.need == Need::SeveralDocuments))
        ),
        format!(
            "refusals: precision {}, recall {}",
            share(right, refused),
            share(right, pick(&unanswerable).len())
        ),
        format!(
            "every shown sentence, no-answer questions included: citation holds the stated fact {}",
            share(sum(&all, |o| o.in_citation), sum(&all, Outcome::sentences))
        ),
        format!(
            "failed, answered a no-answer question: {}",
            ids(&|o| unanswerable(o) && o.answered)
        ),
        format!(
            "failed, refused an answerable question: {}",
            ids(&|o| !unanswerable(o) && !o.answered)
        ),
        format!(
            "failed, answered without a key fact: {}",
            ids(&|o| !unanswerable(o) && o.answered && o.stated == 0)
        ),
        format!(
            "failed, a stated fact is not in its citation: {}",
            ids(&|o| o.not_in_citation > 0)
        ),
    ]
    .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fact(spellings: &[&str]) -> Fact {
        let spellings: Vec<String> = spellings.iter().map(|s| s.to_string()).collect();
        Fact::try_from(spellings).unwrap()
    }

    #[test]
    fn a_fact_matches_whole_numbers_and_word_starts() {
        for (spelling, text, want) in [
            ("7 days", "Ask within\n7 Days of it.", true),
            ("7 days", "Ask within 17 days.", false),
            ("5%", "It is 0.5% a year.", false),
            ("2007", "Number 20071.", false),
            ("terminate", "The rights are terminated.", true),
            ("art", "In part.", false),
            ("一年", "十一年を経過", false),
            ("七日", "收到商品之日起七日内退货", true),
            ("퇴직급여 제도", "퇴직급여제도에 관하여", true),
            ("2년", "12년간", false),
        ] {
            assert_eq!(fact(&[spelling]).in_text(text), want, "{spelling} / {text}");
        }
        assert!(fact(&["three years", "3 years"]).in_text("for 3 years"));
    }

    #[test]
    fn facts_that_say_nothing_are_rejected() {
        assert!(parse_facts(r#"{"id":"q1","facts":[["a"]]}"#).is_ok());
        for bad in [
            r#"{"id":"q1","facts":[]}"#,
            r#"{"id":"q1","facts":[[]]}"#,
            r#"{"id":"q1","facts":[["a"," "]]}"#,
            "{\"id\":\"q1\",\"facts\":[[\"a\"]]}\n{\"id\":\"q1\",\"facts\":[[\"b\"]]}",
        ] {
            assert!(parse_facts(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_sentence_needs_each_fact_it_states_in_a_chunk_it_cites() {
        let facts = [fact(&["60 days"]), fact(&["destroy"])];
        let (delete, destroy) = ("deleted within 60 days", "will destroy all of it");
        let both = "They destroy it within 60 days.";
        assert_eq!(
            support(both, &[delete, destroy], &facts),
            Support::InCitation
        );
        assert_eq!(support(both, &[delete], &facts), Support::NotInCitation);
        assert_eq!(support("In 60 days.", &[], &facts), Support::NotInCitation);
        assert_eq!(
            support("It depends.", &[delete], &facts),
            Support::NoKeyFact
        );
    }

    /// The false answers ADR-043 and ADR-048 name: a real citation on a question that no
    /// document answers. The wording is made up.
    #[test]
    fn an_answer_to_a_no_answer_question_fails_whatever_it_cites() {
        let copyright = "著作権は、著作者の死後七十年を経過するまでの間、存続する。";
        let facts = [fact(&["七十年"])];
        let outcomes = [
            Outcome::of(
                "j05",
                Need::OneDocument,
                &facts,
                &[(copyright, vec![copyright])],
            ),
            Outcome::of("j06", Need::OneDocument, &facts, &[]),
            Outcome::of(
                "j21",
                Need::NoAnswer,
                &[],
                &[("特許権も七十年です。", vec![])],
            ),
            Outcome::of("j22", Need::NoAnswer, &[], &[]),
        ];
        let report = report(&outcomes);
        for line in [
            "precision 1 of 2 (50%), recall 1 of 2 (50%)",
            "no-answer questions included: citation holds the stated fact 1 of 2 (50%)",
            "answered a no-answer question: 1 [j21]",
            "refused an answerable question: 1 [j06]",
            "needs several documents: answered none",
        ] {
            assert!(report.contains(line), "{line} not in:\n{report}");
        }
        assert!(
            !report.contains('年'),
            "the report quotes an answer:\n{report}"
        );
    }
}
