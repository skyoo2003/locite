// SPDX-License-Identifier: GPL-3.0-or-later
//! Compare (UC-01): what 2–5 documents each say about one query, side by side. Each document
//! gets its own search restricted to it, and its top hits are numbered once across the whole
//! result, so `[3]` means one excerpt wherever it appears. With the answer model installed, each
//! document also gets a one-sentence summary and the documents a few sentences on how they
//! differ, both kept only when the answer [`Validator`](super::synthesizer::Validator) passes
//! them (absolute rule 7). Calls block; run them in `spawn_blocking`.

use std::ops::Range;

use serde::Serialize;
use tokio_util::sync::CancellationToken;

use super::error::RagError;
use super::hybrid::{SearchHit, SearchMode, SearchService};
use super::synthesizer::{
    self, AnswerSentence, ConflictFlag, ConflictSide, EvidenceLevel, Llm, Verdict,
};
use crate::storage::db::{Db, DocId};
use crate::storage::vector_store::SearchFilter;

pub const MIN_DOCS: usize = 2;
pub const MAX_DOCS: usize = 5;
const HITS_PER_DOC: usize = 2;
/// Hits read to pick documents when the caller names none. `PER_DOC` caps each at 3, so this
/// reaches at least 7 documents when the library has them.
const PICK_POOL: usize = 20;
/// Top hits of each found document checked for conflicting values.
const CONFLICT_HITS: usize = 2;
pub const MAX_CONFLICTS: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct CompareDoc {
    #[cfg_attr(test, ts(type = "number"))]
    pub doc_id: i64,
    pub file_name: String,
    pub rel_path: String,
    /// File mtime in milliseconds since the Unix epoch.
    #[cfg_attr(test, ts(type = "number | null"))]
    pub modified: Option<i64>,
}

/// A hit and its citation number, unique across the whole [`CompareResult`].
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct CitedHit {
    pub citation: u32,
    pub hit: SearchHit,
}

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct CompareColumn {
    pub doc: CompareDoc,
    /// Empty when `evidence` is `None`.
    pub hits: Vec<CitedHit>,
    /// Its citations are chunk ids of this column's hits. None without the answer model, when
    /// no sentence passed the check, or for `Weak` evidence unless the caller asked anyway.
    pub summary: Option<AnswerSentence>,
    /// `None`: the document says nothing on the query; the UI shows the not-found text (rule 7).
    pub evidence: EvidenceLevel,
}

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct CompareResult {
    pub query: String,
    pub columns: Vec<CompareColumn>,
    /// Checked sentences on how the documents differ; citations are chunk ids of the columns'
    /// hits. Empty without the answer model or with fewer than two documents found.
    pub diff_notes: Vec<AnswerSentence>,
    /// Values of one unit that differ between similar hits of two documents, most similar
    /// first, at most `MAX_CONFLICTS`. With the answer model, only those it confirmed.
    pub conflicts: Vec<ConflictFlag>,
    /// The answer model is installed and a `Weak` column was not summarized, because the
    /// caller did not ask anyway: the UI offers "Summarize Anyway".
    pub weak_skipped: bool,
}

/// Compares `docs` (the caller checks there are `MIN_DOCS..=MAX_DOCS`, no repeats), or the
/// top documents for `query` when None, under `filter`. `query` is the text without operators.
/// `llm` is None when the answer model is not installed. `anyway` also summarizes the columns
/// with `Weak` evidence (the user's "Summarize anyway"). `cancel` stops it between searches and
/// while the model writes.
#[allow(clippy::too_many_arguments)]
pub fn compare(
    service: &SearchService,
    db: &Db,
    query: &str,
    docs: Option<&[i64]>,
    filter: &SearchFilter,
    llm: Option<&dyn Llm>,
    anyway: bool,
    cancel: &CancellationToken,
) -> Result<CompareResult, RagError> {
    let search = |f: &SearchFilter, limit| {
        let r = service.search(db, query, SearchMode::Hybrid, f, limit)?;
        // Counting tokens already loads the model, so a stopped run must not get that far.
        if cancel.is_cancelled() {
            return Err(RagError::Cancelled);
        }
        Ok(r)
    };
    let picked = match docs {
        Some(d) => d.to_vec(),
        None => {
            let mut picked = Vec::new();
            for h in search(filter, PICK_POOL)?.hits {
                if !picked.contains(&h.doc_id) && picked.len() < MAX_DOCS {
                    picked.push(h.doc_id);
                }
            }
            picked
        }
    };

    let mut next = 1;
    let mut columns = Vec::with_capacity(picked.len());
    for doc in picked {
        // A `changed:` list that lacks the document leaves it nothing to match.
        let only = match &filter.docs {
            Some(allowed) if !allowed.contains(&doc) => Vec::new(),
            _ => vec![doc],
        };
        let r = search(
            &SearchFilter {
                docs: Some(only),
                ..filter.clone()
            },
            HITS_PER_DOC,
        )?;
        let sources = synthesizer::sources(db, &r.hits)?;
        // Only the hit the reranker believes most, or the first without one: the guard's gap is
        // calibrated between candidates from the whole library, and a second strong chunk of the same document is agreement, not doubt.
        let best = r
            .hits
            .iter()
            .filter(|h| h.reranked)
            .max_by(|a, b| a.score.total_cmp(&b.score))
            .or(r.hits.first());
        let evidence = EvidenceLevel::of(
            query,
            best.map_or(&[], std::slice::from_ref),
            r.gate,
            &sources,
        );
        let doc_info = match r.hits.first() {
            Some(h) => CompareDoc {
                doc_id: doc,
                file_name: h.file_name.clone(),
                rel_path: h.rel_path.clone(),
                modified: h.modified,
            },
            None => named(db, doc)?,
        };
        let hits = if evidence != EvidenceLevel::None {
            r.hits
                .into_iter()
                .map(|hit| {
                    let c = CitedHit {
                        citation: next,
                        hit,
                    };
                    next += 1;
                    c
                })
                .collect()
        } else {
            Vec::new()
        };
        columns.push(CompareColumn {
            doc: doc_info,
            hits,
            summary: None,
            evidence,
        });
    }

    let mut diff_notes = Vec::new();
    if let Some(llm) = llm {
        let summary_q = format!("In one sentence, what does this document say about: {query}");
        let asked = |c: &CompareColumn| match c.evidence {
            EvidenceLevel::Strong => true,
            EvidenceLevel::Weak => anyway,
            EvidenceLevel::None => false,
        };
        for col in columns.iter_mut().filter(|c| asked(c)) {
            let hits: Vec<SearchHit> = col.hits.iter().map(|c| c.hit.clone()).collect();
            let sources = synthesizer::sources(db, &hits)?;
            let a = synthesizer::checked(llm, &summary_q, query, &sources, cancel)?;
            col.summary = a.sentences.into_iter().next();
        }
        let tops: Vec<SearchHit> = columns
            .iter()
            .filter(|c| asked(c))
            .filter_map(|c| c.hits.first().map(|h| h.hit.clone()))
            .collect();
        if tops.len() >= MIN_DOCS {
            let diff_q = format!(
                "In one or two sentences, how do the sources differ on: {query}? Name each \
                 source's file and cite it."
            );
            let sources = synthesizer::sources(db, &tops)?;
            diff_notes = synthesizer::checked(llm, &diff_q, query, &sources, cancel)?.sentences;
        }
    }

    let weak_skipped =
        llm.is_some() && !anyway && columns.iter().any(|c| c.evidence == EvidenceLevel::Weak);
    let conflicts = conflicts(db, &columns, llm, cancel)?;
    Ok(CompareResult {
        query: query.to_owned(),
        columns,
        diff_notes,
        conflicts,
        weak_skipped,
    })
}

/// Conflicting values between the top hits of different found documents (UC-06).
fn conflicts(
    db: &Db,
    columns: &[CompareColumn],
    llm: Option<&dyn Llm>,
    cancel: &CancellationToken,
) -> Result<Vec<ConflictFlag>, RagError> {
    // (doc id, citation, chunk id, text)
    let mut chunks = Vec::new();
    for col in columns.iter().filter(|c| !c.hits.is_empty()) {
        let top = &col.hits[..col.hits.len().min(CONFLICT_HITS)];
        let hits: Vec<SearchHit> = top.iter().map(|c| c.hit.clone()).collect();
        for s in synthesizer::sources(db, &hits)? {
            if let Some(c) = top.iter().find(|c| c.hit.chunk_id == s.chunk_id.0) {
                chunks.push((col.doc.doc_id, c.citation, s.chunk_id.0, s.text));
            }
        }
    }
    let side = |(doc_id, citation, chunk_id, text): &(i64, u32, i64, String),
                span: &Range<usize>| {
        let (excerpt, value) = synthesizer::excerpt(text, span);
        ConflictSide {
            chunk_id: *chunk_id,
            doc_id: *doc_id,
            citation: *citation,
            excerpt,
            value,
        }
    };
    let mut found = Vec::new();
    for (i, a) in chunks.iter().enumerate() {
        for b in chunks[i + 1..].iter().filter(|b| b.0 != a.0) {
            let (sim, pairs) = synthesizer::scored_conflicts(&a.3, &b.3);
            for (x, y) in pairs {
                let flag = ConflictFlag {
                    unit: x.unit,
                    a: side(a, &x.span),
                    b: side(b, &y.span),
                    ai_checked: false,
                };
                found.push((sim, flag));
            }
        }
    }
    found.sort_by(|p, q| q.0.total_cmp(&p.0));
    found.truncate(MAX_CONFLICTS);
    let mut out = Vec::new();
    for (_, mut flag) in found {
        match llm {
            None => out.push(flag),
            Some(llm) => {
                if synthesizer::verdict(llm, &flag.a.excerpt, &flag.b.excerpt, cancel)?
                    == Verdict::Yes
                {
                    flag.ai_checked = true;
                    out.push(flag);
                }
            }
        }
    }
    Ok(out)
}

/// The name of a document no chunk matched, if it is still indexed in an enabled folder.
fn named(db: &Db, doc: i64) -> Result<CompareDoc, RagError> {
    let file = db
        .document_file(DocId(doc))?
        .filter(|f| f.enabled)
        .ok_or(RagError::DocumentGone)?;
    Ok(CompareDoc {
        doc_id: doc,
        file_name: file
            .rel_path
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_owned(),
        rel_path: file.rel_path,
        modified: file.mtime.map(|ns| ns / 1_000_000),
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::ops::ControlFlow;
    use std::sync::Arc;

    use super::*;
    use crate::rag::embedder::FakeEmbedder;
    use crate::rag::hybrid::tests::add_doc;
    use crate::rag::hybrid::NoopReranker;
    use crate::rag::synthesizer::{TimeUnit, Unit};
    use crate::storage::db::tests::temp_db;

    /// Three contracts that differ in notice period and payment terms; only gamma has a
    /// liquidated-damages clause. Synthetic text, no real document.
    fn contracts() -> (tempfile::TempDir, Db, [i64; 3]) {
        let (dir, db) = temp_db();
        let f = db.upsert_folder("/contracts", "contracts").unwrap();
        let e = FakeEmbedder;
        let alpha = add_doc(
            &db,
            f,
            "alpha.txt",
            &[
                "Termination: either party may terminate with 30 days written notice.",
                "Payment is due within 15 days of invoice.",
            ],
            &e,
        );
        let beta = add_doc(
            &db,
            f,
            "beta.txt",
            &[
                "Termination: either party may terminate with 60 days written notice.",
                "Payment is due within 45 days of invoice.",
            ],
            &e,
        );
        let gamma = add_doc(
            &db,
            f,
            "gamma.txt",
            &[
                "Termination: either party may terminate with 90 days written notice.",
                "Liquidated damages of 5000 USD apply to late delivery.",
                "Payment is due within 30 days of invoice.",
            ],
            &e,
        );
        (dir, db, [alpha.0, beta.0, gamma.0])
    }

    fn service() -> SearchService {
        SearchService::new(Arc::new(FakeEmbedder), Box::new(NoopReranker))
    }

    fn run(db: &Db, query: &str, docs: Option<&[i64]>, llm: Option<&dyn Llm>) -> CompareResult {
        let cancel = CancellationToken::new();
        compare(
            &service(),
            db,
            query,
            docs,
            &SearchFilter::default(),
            llm,
            false,
            &cancel,
        )
        .unwrap()
    }

    /// Echoes every source it is given as one cited sentence: "<text> [n]." Each sentence's terms
    /// and numbers are then in the source it cites, so the validator keeps it.
    struct Echo;

    impl Llm for Echo {
        fn count_tokens(&self, text: &str) -> Result<usize, RagError> {
            Ok(text.len() / 4)
        }
        fn generate(
            &self,
            system: &str,
            user: &str,
            _: &CancellationToken,
            on_text: &mut dyn FnMut(&str) -> ControlFlow<()>,
        ) -> Result<(), RagError> {
            if system == synthesizer::SUPPORT_PROMPT {
                let _ = on_text(synthesizer::ALL_SUPPORTED);
                return Ok(());
            }
            for block in user.split("<source id=\"").skip(1) {
                let (n, rest) = block.split_once('"').unwrap();
                let text = rest.split_once('\n').unwrap().1.split('\n').next().unwrap();
                let _ = on_text(&format!("{} [{n}]. ", text.trim_end_matches('.')));
            }
            Ok(())
        }
    }

    fn statuses(r: &CompareResult) -> Vec<(&str, EvidenceLevel)> {
        r.columns
            .iter()
            .map(|c| (c.doc.file_name.as_str(), c.evidence))
            .collect()
    }

    #[test]
    fn named_documents_each_get_their_own_top_two_hits_in_the_given_order() {
        let (_dir, db, [alpha, beta, gamma]) = contracts();
        let r = run(&db, "termination notice", Some(&[gamma, alpha, beta]), None);
        assert_eq!(
            statuses(&r),
            [
                ("gamma.txt", EvidenceLevel::Strong),
                ("alpha.txt", EvidenceLevel::Strong),
                ("beta.txt", EvidenceLevel::Strong),
            ]
        );
        for c in &r.columns {
            assert_eq!(c.hits.len(), HITS_PER_DOC);
            assert!(c.hits.iter().all(|h| h.hit.doc_id == c.doc.doc_id));
            assert!(c.hits[0].hit.snippet.contains("Termination"));
        }
        assert_eq!(r.query, "termination notice");
    }

    #[test]
    fn without_a_reranker_a_document_missing_the_query_words_is_weak() {
        let (_dir, db, _) = contracts();
        let r = run(&db, "liquidated damages", None, None);
        assert_eq!(r.columns.len(), 3, "all three were picked from the search");
        let mut levels = statuses(&r);
        levels.sort_by_key(|(name, _)| *name);
        assert_eq!(
            levels,
            [
                ("alpha.txt", EvidenceLevel::Weak),
                ("beta.txt", EvidenceLevel::Weak),
                ("gamma.txt", EvidenceLevel::Strong),
            ]
        );
        let gamma = &r
            .columns
            .iter()
            .find(|c| c.doc.file_name == "gamma.txt")
            .unwrap();
        assert!(gamma.hits[0].hit.snippet.contains("Liquidated"));
    }

    #[test]
    fn without_the_answer_model_there_are_hits_but_no_summaries_or_notes() {
        let (_dir, db, _) = contracts();
        let r = run(&db, "payment due invoice", None, None);
        assert_eq!(r.columns.len(), 3);
        assert!(r
            .columns
            .iter()
            .all(|c| c.evidence == EvidenceLevel::Strong));
        assert!(r.columns.iter().all(|c| c.summary.is_none()));
        assert!(r.diff_notes.is_empty());
        assert!(!r.weak_skipped, "nothing to summarize with");
    }

    #[test]
    fn differing_values_across_documents_are_flagged_with_their_cited_hits() {
        let (_dir, db, [alpha, beta, gamma]) = contracts();
        let r = run(&db, "termination notice", Some(&[alpha, beta, gamma]), None);
        assert_eq!(r.conflicts.len(), MAX_CONFLICTS);
        let cited: Vec<&CitedHit> = r.columns.iter().flat_map(|c| &c.hits).collect();
        for f in &r.conflicts {
            assert_eq!(f.unit, Unit::Duration(TimeUnit::Day));
            assert_ne!(f.a.doc_id, f.b.doc_id);
            assert!(!f.ai_checked);
            for side in [&f.a, &f.b] {
                let units: Vec<u16> = side.excerpt.encode_utf16().collect();
                let value = String::from_utf16(&units[side.value.0..side.value.1]).unwrap();
                assert!(value.ends_with(" days"), "{value}");
                let hit = cited.iter().find(|h| h.citation == side.citation).unwrap();
                assert_eq!(
                    (hit.hit.chunk_id, hit.hit.doc_id),
                    (side.chunk_id, side.doc_id)
                );
            }
        }
    }

    #[test]
    fn values_that_differ_within_one_document_are_not_flagged() {
        let (_dir, db) = temp_db();
        let f = db.upsert_folder("/notes", "notes").unwrap();
        let e = FakeEmbedder;
        let one = add_doc(
            &db,
            f,
            "one.txt",
            &[
                "Termination needs 30 days written notice.",
                "Termination needs 60 days written notice.",
            ],
            &e,
        );
        let two = add_doc(&db, f, "two.txt", &["Termination needs a board vote."], &e);
        let r = run(&db, "termination notice", Some(&[one.0, two.0]), None);
        assert!(r.columns.iter().all(|c| c.evidence != EvidenceLevel::None));
        assert_eq!(r.columns[0].hits.len(), 2);
        assert!(r.conflicts.is_empty(), "{:?}", r.conflicts);
    }

    /// Confirms a conflict only when both excerpts are about termination.
    struct Judge;

    impl Llm for Judge {
        fn count_tokens(&self, text: &str) -> Result<usize, RagError> {
            Ok(text.len() / 4)
        }
        fn generate(
            &self,
            _: &str,
            user: &str,
            _: &CancellationToken,
            on_text: &mut dyn FnMut(&str) -> ControlFlow<()>,
        ) -> Result<(), RagError> {
            let yes = user.matches("terminate").count() == 2;
            let _ = on_text(if yes { "YES" } else { "NO" });
            Ok(())
        }
    }

    #[test]
    fn with_the_answer_model_only_confirmed_conflicts_are_kept() {
        let (_dir, db, [alpha, beta, gamma]) = contracts();
        let r = run(
            &db,
            "termination notice",
            Some(&[alpha, beta, gamma]),
            Some(&Judge),
        );
        assert_eq!(r.conflicts.len(), 2, "the payment pair was not confirmed");
        assert!(r.conflicts.iter().all(|f| f.ai_checked
            && f.a.excerpt.contains("terminate")
            && f.b.excerpt.contains("terminate")));
    }

    #[test]
    fn citation_numbers_are_unique_and_every_sentence_cites_a_shown_hit() {
        let (_dir, db, [alpha, beta, gamma]) = contracts();
        let r = run(
            &db,
            "termination notice",
            Some(&[alpha, beta, gamma]),
            Some(&Echo),
        );
        let numbers: Vec<u32> = r
            .columns
            .iter()
            .flat_map(|c| c.hits.iter().map(|h| h.citation))
            .collect();
        assert_eq!(numbers, (1..=6).collect::<Vec<_>>());

        for c in &r.columns {
            let own: HashSet<i64> = c.hits.iter().map(|h| h.hit.chunk_id).collect();
            let summary = c.summary.as_ref().expect("a checked summary");
            assert!(summary.text.contains("Termination"), "{}", summary.text);
            assert!(summary.citations.iter().all(|id| own.contains(id)));
        }
        let shown: HashSet<i64> = r
            .columns
            .iter()
            .flat_map(|c| c.hits.iter().map(|h| h.hit.chunk_id))
            .collect();
        assert_eq!(r.diff_notes.len(), 3);
        assert!(r
            .diff_notes
            .iter()
            .all(|s| !s.citations.is_empty() && s.citations.iter().all(|id| shown.contains(id))));
        assert!(r.conflicts.is_empty());
    }

    /// Keeps the prompts it is given and answers nothing.
    struct Prompts(std::sync::Mutex<Vec<String>>);

    impl Llm for Prompts {
        fn count_tokens(&self, text: &str) -> Result<usize, RagError> {
            Ok(text.len() / 4)
        }
        fn generate(
            &self,
            _: &str,
            user: &str,
            _: &CancellationToken,
            _: &mut dyn FnMut(&str) -> ControlFlow<()>,
        ) -> Result<(), RagError> {
            self.0.lock().unwrap().push(user.to_owned());
            Ok(())
        }
    }

    #[test]
    fn a_clause_two_documents_share_is_a_source_of_both() {
        let (_dir, db) = temp_db();
        let f = db.upsert_folder("/contracts", "contracts").unwrap();
        let clause = ["Termination: either party may terminate with 30 days written notice."];
        let docs = ["a.txt", "b.txt"].map(|n| add_doc(&db, f, n, &clause, &FakeEmbedder).0);
        let prompts = Prompts(Default::default());
        run(&db, "termination notice", Some(&docs), Some(&prompts));
        let asked = prompts.0.into_inner().unwrap();
        assert!(asked
            .iter()
            .any(|p| p.contains("a.txt") && p.contains("b.txt")));
    }

    /// Fails the test if a stopped compare reaches the answer model.
    struct Untouched;

    impl Llm for Untouched {
        fn count_tokens(&self, _: &str) -> Result<usize, RagError> {
            panic!("the model was started");
        }
        fn generate(
            &self,
            _: &str,
            _: &str,
            _: &CancellationToken,
            _: &mut dyn FnMut(&str) -> ControlFlow<()>,
        ) -> Result<(), RagError> {
            panic!("the model was started");
        }
    }

    #[test]
    fn a_compare_stopped_while_it_searches_never_starts_the_model() {
        let (_dir, db, docs) = contracts();
        let cancel = CancellationToken::new();
        cancel.cancel();
        let r = compare(
            &service(),
            &db,
            "termination notice",
            Some(&docs),
            &SearchFilter::default(),
            Some(&Untouched),
            false,
            &cancel,
        );
        assert!(matches!(r, Err(RagError::Cancelled)));
    }

    /// Stops the compare during the first prompt that contains `at`, as the user would, and ends
    /// that reply as the real model does. Fails the test if it is asked anything after that.
    struct StoppedAt {
        at: &'static str,
        user_stop: CancellationToken,
    }

    impl Llm for StoppedAt {
        fn count_tokens(&self, text: &str) -> Result<usize, RagError> {
            Echo.count_tokens(text)
        }
        fn generate(
            &self,
            system: &str,
            user: &str,
            cancel: &CancellationToken,
            on_text: &mut dyn FnMut(&str) -> ControlFlow<()>,
        ) -> Result<(), RagError> {
            assert!(!self.user_stop.is_cancelled(), "asked again after the stop");
            if user.contains(self.at) {
                self.user_stop.cancel();
            }
            if cancel.is_cancelled() {
                return Err(RagError::Cancelled);
            }
            Echo.generate(system, user, cancel, on_text)
        }
    }

    #[test]
    fn a_compare_stopped_while_the_model_writes_ends_there() {
        let (_dir, db, docs) = contracts();
        for at in [
            "In one sentence, what does this document say",
            "Judge each sentence.",
            "how do the sources differ",
            "different values for the same thing",
        ] {
            let cancel = CancellationToken::new();
            let llm = StoppedAt {
                at,
                user_stop: cancel.clone(),
            };
            let r = compare(
                &service(),
                &db,
                "termination notice",
                Some(&docs),
                &SearchFilter::default(),
                Some(&llm),
                false,
                &cancel,
            );
            assert!(cancel.is_cancelled(), "never asked: {at}");
            assert!(matches!(r, Err(RagError::Cancelled)), "{at}");
        }
    }

    #[test]
    fn a_weak_document_is_summarized_only_when_asked_anyway() {
        let (_dir, db, [alpha, _, gamma]) = contracts();
        let ask = |anyway| {
            compare(
                &service(),
                &db,
                "liquidated damages",
                Some(&[alpha, gamma]),
                &SearchFilter::default(),
                Some(&Echo),
                anyway,
                &CancellationToken::new(),
            )
            .unwrap()
        };
        let r = ask(false);
        assert_eq!(
            statuses(&r),
            [
                ("alpha.txt", EvidenceLevel::Weak),
                ("gamma.txt", EvidenceLevel::Strong)
            ]
        );
        assert!(r.columns[0].summary.is_none());
        assert!(r.weak_skipped);
        assert!(!r.columns[0].hits.is_empty(), "weak hits are still shown");
        assert!(r.columns[1].summary.is_some());
        assert!(
            r.diff_notes.is_empty(),
            "one document asked about is nothing to diff"
        );

        let r = ask(true);
        assert!(r.columns.iter().all(|c| c.summary.is_some()));
        assert!(!r.weak_skipped);
    }

    #[test]
    fn a_document_outside_the_changed_list_or_gone_is_not_searched() {
        let (_dir, db, [alpha, beta, _]) = contracts();
        let filter = SearchFilter {
            docs: Some(vec![alpha]),
            ..SearchFilter::default()
        };
        let cancel = CancellationToken::new();
        let r = compare(
            &service(),
            &db,
            "termination",
            Some(&[alpha, beta]),
            &filter,
            None,
            false,
            &cancel,
        )
        .unwrap();
        assert_eq!(
            statuses(&r),
            [
                ("alpha.txt", EvidenceLevel::Strong),
                ("beta.txt", EvidenceLevel::None),
            ]
        );
        let gone = compare(
            &service(),
            &db,
            "termination",
            Some(&[alpha, 9999]),
            &SearchFilter::default(),
            None,
            false,
            &cancel,
        );
        assert!(matches!(gone, Err(RagError::DocumentGone)));
    }
}
