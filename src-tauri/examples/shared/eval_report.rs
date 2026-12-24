// SPDX-License-Identifier: GPL-3.0-or-later
//! The numbers of one eval run, as console lines and as the Markdown of `--report` (ADR-096).
//! The report goes into public pull requests, so nothing here holds a query, a reply, a file
//! name, or a path.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

use crate::answer_score::{KeyFacts, Share};

/// A value that a run or its baseline does not have.
const MISSING: &str = "–";
const UNKNOWN: &str = "unknown";

/// Query ID to score.
type PerQuery = BTreeMap<String, f64>;

/// One run, as `--save` writes it and `--baseline` reads it. Each map goes by mode name. Files
/// written before ADR-096 hold only the model and `modes`, the nDCG@10.
#[derive(serde::Serialize, serde::Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Saved {
    pub model: String,
    pub modes: BTreeMap<String, PerQuery>,
    #[serde(default)]
    pub recall5: BTreeMap<String, PerQuery>,
    #[serde(default)]
    pub rr: BTreeMap<String, PerQuery>,
    #[serde(default)]
    pub latency: BTreeMap<String, Latency>,
    #[serde(default)]
    pub origin: Option<Origin>,
}

/// Where and when a run was measured.
#[derive(serde::Serialize, serde::Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Origin {
    pub commit: String,
    pub machine: String,
    pub date: String,
}

impl Origin {
    /// The commit is the one checked out at `root` now, where this binary was built.
    pub fn here(root: &Path) -> Self {
        let or_unknown = |v: Option<String>| v.unwrap_or_else(|| UNKNOWN.to_owned());
        let commit = output(Command::new("git").arg("-C").arg(root).args([
            "describe",
            "--always",
            "--dirty",
            "--exclude=*",
        ]));
        let sysctl = |name: &str| output(Command::new("sysctl").args(["-n", name]));
        let memory = sysctl("hw.memsize")
            .and_then(|bytes| bytes.parse::<u64>().ok())
            .map(|bytes| (bytes >> 30).to_string());
        // The first line is "Now drawing from 'AC Power'".
        let power = output(Command::new("pmset").args(["-g", "batt"])).and_then(|text| {
            let source = text.split('\'').nth(1)?;
            Some(source.replace(" Power", " power"))
        });
        Self {
            commit: or_unknown(commit),
            machine: format!(
                "{}, {} cores, {} GB, macOS {}, {}",
                or_unknown(sysctl("machdep.cpu.brand_string")),
                or_unknown(sysctl("hw.ncpu")),
                or_unknown(memory),
                or_unknown(output(Command::new("sw_vers").arg("-productVersion"))),
                or_unknown(power),
            ),
            date: or_unknown(output(Command::new("date").arg("+%F"))),
        }
    }
}

/// What the command printed. None when it failed or printed nothing.
fn output(command: &mut Command) -> Option<String> {
    let out = command.output().ok().filter(|out| out.status.success())?;
    let text = String::from_utf8(out.stdout).ok()?.trim().to_owned();
    (!text.is_empty()).then_some(text)
}

/// The name of a query set in this checkout's `evals/`: `en`, `ko`, `ko-predicate/tune`. Any
/// other file is `custom`, because its path can name a person or a document.
pub fn set_name(evals: &Path, queries: &Path) -> String {
    let name = || {
        let queries = queries.canonicalize().ok()?;
        let name = queries.strip_prefix(evals.canonicalize().ok()?).ok()?;
        let name = name.with_extension("");
        Some(name.to_str()?.to_owned())
    };
    match name().as_deref() {
        None => "custom".to_owned(),
        Some("queries") => "en".to_owned(),
        Some(name) => name.strip_suffix("/queries").unwrap_or(name).to_owned(),
    }
}

/// Nearest-rank percentile of an unsorted sample. None when the sample is empty.
pub fn percentile(v: &mut [f64], p: f64) -> Option<f64> {
    v.sort_by(f64::total_cmp);
    let rank = (p * v.len() as f64).ceil() as usize;
    v.get(rank.saturating_sub(1)).copied()
}

/// p50 and p95 of `n` samples: milliseconds, or tokens and tokens per second in the answer eval.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Latency {
    pub p50: f64,
    pub p95: f64,
    pub n: usize,
}

impl Latency {
    pub fn of(v: &mut [f64]) -> Option<Self> {
        Some(Self {
            p50: percentile(v, 0.5)?,
            p95: percentile(v, 0.95)?,
            n: v.len(),
        })
    }
}

/// The scores of one query, or their sum or mean over several.
#[derive(Default)]
pub struct Scores {
    /// Share of `relevant` found in the top 5.
    pub recall5: f64,
    /// Share of the top 5 hits that hold a relevant entry. At most `relevant.len() / 5` unless
    /// chunks overlap, so compare it only between runs of one set.
    pub precision5: f64,
    /// 1/rank of the first relevant hit within the top 10.
    pub rr: f64,
    /// Binary-gain nDCG@10: a hit gains 1 when it covers a relevant entry no earlier hit
    /// covered, so one entry never counts twice.
    pub ndcg10: f64,
}

impl Scores {
    pub fn add(&mut self, other: &Self) {
        self.recall5 += other.recall5;
        self.precision5 += other.precision5;
        self.rr += other.rr;
        self.ndcg10 += other.ndcg10;
    }

    /// The mean of a sum over `n` queries. None over no query.
    pub fn mean(&self, n: usize) -> Option<Self> {
        let of = n as f64;
        (n > 0).then(|| Self {
            recall5: self.recall5 / of,
            precision5: self.precision5 / of,
            rr: self.rr / of,
            ndcg10: self.ndcg10 / of,
        })
    }
}

/// The queries whose nDCG@10 changed, as (ID, old, new), the largest drop first.
pub struct Changes {
    /// Queries that both runs scored.
    pub shared: usize,
    pub loss_rate: f64,
    pub dropped: Vec<(String, f64, f64)>,
    pub rose: Vec<(String, f64, f64)>,
}

/// Scores this close are equal.
const EPS: f64 = 1e-9;

impl Changes {
    pub fn of(old: &PerQuery, new: &PerQuery) -> Self {
        let mut dropped: Vec<(String, f64, f64)> = new
            .iter()
            .filter_map(|(id, &n)| old.get(id).map(|&o| (id.clone(), o, n)))
            .collect();
        let shared = dropped.len();
        dropped.retain(|(_, o, n)| (n - o).abs() > EPS);
        dropped.sort_by(|a, b| (a.2 - a.1).total_cmp(&(b.2 - b.1)));
        let rose = dropped.split_off(dropped.partition_point(|(_, o, n)| n < o));
        Self {
            shared,
            loss_rate: dropped.len() as f64 / shared.max(1) as f64,
            dropped,
            rose,
        }
    }

    pub fn console(&self) -> String {
        format!(
            "vs baseline: Loss Rate {:.3} ({} of {} worse, {} better)",
            self.loss_rate,
            self.dropped.len(),
            self.shared,
            self.rose.len()
        )
    }
}

/// One mode against a mode of the baseline. Each difference is a mean over the shared queries,
/// and None when the baseline does not have that number.
pub struct Comparison {
    /// The baseline's mode.
    pub mode: String,
    pub changes: Changes,
    pub ndcg10: Option<f64>,
    /// See [`interval`].
    pub ndcg10_interval: (f64, f64),
    pub recall5: Option<f64>,
    pub rr: Option<f64>,
    /// None also when the runs were not measured on the same machine.
    pub p50: Option<f64>,
    pub p95: Option<f64>,
}

impl Comparison {
    /// None when the two modes share no query.
    pub fn of(old: &Saved, old_mode: &str, new: &Saved, new_mode: &str) -> Option<Self> {
        let (old_scores, new_scores) = (old.modes.get(old_mode)?, new.modes.get(new_mode)?);
        let changes = Changes::of(old_scores, new_scores);
        let ndcg10_interval = interval(&differences(old_scores, new_scores))?;
        let change = |old: &BTreeMap<String, PerQuery>, new: &BTreeMap<String, PerQuery>| {
            mean(&differences(old.get(old_mode)?, new.get(new_mode)?))
        };
        let same_machine = match (&old.origin, &new.origin) {
            (Some(o), Some(n)) => o.machine == n.machine && !n.machine.contains(UNKNOWN),
            _ => false,
        };
        let latency = old
            .latency
            .get(old_mode)
            .zip(new.latency.get(new_mode))
            .filter(|_| same_machine);
        Some(Self {
            mode: old_mode.to_owned(),
            changes,
            ndcg10: change(&old.modes, &new.modes),
            ndcg10_interval,
            recall5: change(&old.recall5, &new.recall5),
            rr: change(&old.rr, &new.rr),
            p50: latency.map(|(o, n)| n.p50 - o.p50),
            p95: latency.map(|(o, n)| n.p95 - o.p95),
        })
    }

    /// The Loss Rate, the mean change of nDCG@10, and the queries that dropped.
    pub fn console(&self) -> String {
        let mut lines = vec![self.changes.console()];
        if let Some(change) = self.ndcg10_change() {
            lines.push(format!("nDCG@10 change, 95% interval: {change}"));
        }
        for (id, o, n) in &self.changes.dropped {
            lines.push(format!("  {id}: {o:.3} -> {n:.3} ({:+.3})", n - o));
        }
        lines.join("\n")
    }

    fn ndcg10_change(&self) -> Option<String> {
        let (low, high) = self.ndcg10_interval;
        let mean = self.ndcg10?;
        Some(format!("{mean:+.3} ({low:+.3} to {high:+.3})"))
    }
}

/// New minus old for each query that both runs scored.
fn differences(old: &PerQuery, new: &PerQuery) -> Vec<f64> {
    new.iter()
        .filter_map(|(id, n)| old.get(id).map(|o| n - o))
        // Without this, a score that JSON rounded shows as -0.000.
        .map(|d| if d.abs() > EPS { d } else { 0.0 })
        .collect()
}

fn mean(v: &[f64]) -> Option<f64> {
    (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64)
}

const RESAMPLES: usize = 4000;

/// The 95% interval of the mean difference: a percentile bootstrap that draws the queries, each
/// with its old and new score together. The seed is fixed, so a run always gives the same one.
fn interval(differences: &[f64]) -> Option<(f64, f64)> {
    let n = differences.len();
    let mut state = 0x10c1_u64;
    let mut draw = || {
        // SplitMix64.
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        differences[((z ^ (z >> 31)) % n as u64) as usize]
    };
    let mut means = (0..RESAMPLES)
        .map(|_| mean(&(0..n).map(|_| draw()).collect::<Vec<_>>()))
        .collect::<Option<Vec<f64>>>()?;
    Some((
        percentile(&mut means, 0.025)?,
        percentile(&mut means, 0.975)?,
    ))
}

/// One search mode. A mean or a latency without a sample is None.
pub struct ModeReport {
    pub name: String,
    pub answerable: usize,
    pub mean: Option<Scores>,
    pub latency: Option<Latency>,
    /// Only for a `--typed` run.
    pub typed: Option<TypedReport>,
    pub kinds: Vec<KindReport>,
    /// One line for each query whose answers are not all in the top 5.
    pub misses: Vec<String>,
    /// Only for a Hybrid run.
    pub top_scores: Option<TopScores>,
    pub comparison: Option<Comparison>,
}

pub struct TypedReport {
    pub refine: Option<Latency>,
    /// Refines that changed the shown hits.
    pub reordered: usize,
    pub idle: Option<Latency>,
    pub after_refine: Option<Latency>,
}

pub struct KindReport {
    pub kind: String,
    pub mean: Scores,
    pub n: usize,
}

/// The best scores, in ascending order, and how many queries have each evidence level.
pub struct TopScores {
    pub reranked: bool,
    pub no_answer: Vec<f32>,
    pub answerable: Vec<f32>,
    /// By (no_answer, level).
    pub levels: BTreeMap<(bool, String), usize>,
}

fn dist(name: &str, v: &[f32]) -> String {
    if v.is_empty() {
        return format!("  {name}: none");
    }
    let list: Vec<String> = v.iter().map(|s| format!("{s:.3}")).collect();
    format!(
        "  {name} (n={}): min {:.3}  p50 {:.3}  max {:.3}\n    [{}]",
        v.len(),
        v[0],
        v[v.len() / 2],
        v[v.len() - 1],
        list.join(", ")
    )
}

impl ModeReport {
    /// All but the comparison, which the eval prints after the signals of `EVAL_SIGNALS`.
    pub fn console(&self) -> String {
        let mut lines = vec![format!("\n== {} ==", self.name)];
        if let Some(m) = &self.mean {
            lines.push(format!(
                "nDCG@10 {:.3}  Recall@5 {:.3}  Precision@5 {:.3}  MRR@10 {:.3}  (answerable n={})",
                m.ndcg10, m.recall5, m.precision5, m.rr, self.answerable
            ));
        }
        if let Some(Latency { p50, p95, n }) = self.latency {
            lines.push(format!("latency ms: p50 {p50:.1}  p95 {p95:.1}  (n={n})"));
        }
        if let Some(typed) = &self.typed {
            if let Some(Latency { p50, p95, n }) = typed.refine {
                lines.push(format!(
                    "refine ms: p50 {p50:.1}  p95 {p95:.1}  (n={n}, {} changed the shown hits)",
                    typed.reordered
                ));
            }
            for (name, latency) in [
                ("after a pause", typed.idle),
                ("after a pause that stopped a refine", typed.after_refine),
            ] {
                if let Some(Latency { p50, p95, n }) = latency {
                    lines.push(format!(
                        "latency ms, {name}: p50 {p50:.1}  p95 {p95:.1}  (n={n})"
                    ));
                }
            }
        }
        for KindReport { kind, mean, n } in &self.kinds {
            lines.push(format!(
                "  {kind}: nDCG@10 {:.3}  Recall@5 {:.3}  MRR@10 {:.3} (n={n})",
                mean.ndcg10, mean.recall5, mean.rr
            ));
        }
        if self.misses.is_empty() {
            lines.push("misses: none".to_owned());
        } else {
            lines.push(format!("misses:\n{}", self.misses.join("\n")));
        }
        if let Some(top) = &self.top_scores {
            let name = if top.reranked {
                "top hit score"
            } else {
                "top_score"
            };
            lines.push(format!("{name}:"));
            lines.push(dist("no_answer", &top.no_answer));
            lines.push(dist("answerable", &top.answerable));
            lines.push("evidence levels (EvidenceGuard):".to_owned());
            for ((none, level), n) in &top.levels {
                let set = if *none { "no_answer" } else { "answerable" };
                lines.push(format!("  {set} {level}: {n}"));
            }
        }
        lines.join("\n")
    }
}

/// The run with the answer model. Each list holds question IDs.
pub struct AnswerReport {
    pub llm: &'static str,
    /// None for the default.
    pub seed: Option<u32>,
    pub answerable: usize,
    pub answered: usize,
    pub relevant_cited: usize,
    pub not_found: usize,
    pub gated: usize,
    pub own_words: usize,
    pub copied: Vec<String>,
    pub listing: Vec<String>,
    /// Expected passages whose anchor is in the trimmed sources, when the model is asked.
    pub expected_given: Share,
    /// Questions whose first source holds one.
    pub expected_first: Share,
    /// Reply sentences with a citation.
    pub raw_cited: Share,
    pub relevant_citations: usize,
    pub citations: usize,
    pub sentences: usize,
    pub dropped: u32,
    pub wrong_number_sentences: usize,
    pub wrong_number_queries: usize,
    pub wrong_number_lost: Vec<String>,
    pub wrong_number_none: Vec<String>,
    pub no_answer: usize,
    pub refused_none: usize,
    pub answered_none: Vec<String>,
    pub answered_weak_none: Vec<String>,
    pub weak: Vec<String>,
    pub key_facts: KeyFacts,
    pub baseline: Option<KeyFacts>,
    pub total_ms: Option<Latency>,
    pub check_ms: Option<Latency>,
    /// Search, with the deeper rerank when the model is asked.
    pub ground_ms: Option<Latency>,
    pub token_ms: Option<Latency>,
    pub decode_tok_s: Option<Latency>,
    pub prompt_tokens: Option<Latency>,
    pub tok_s: Option<Latency>,
}

impl AnswerReport {
    pub fn console(&self) -> String {
        let mut lines = vec![
            format!(
                "answerable (n={}): answered {}, cites a relevant file {}, NotFound {}, gated {}",
                self.answerable, self.answered, self.relevant_cited, self.not_found, self.gated
            ),
            format!(
                "answered in its own words {}, copied from a source {:?}, source listing {:?}",
                self.own_words, self.copied, self.listing
            ),
        ];
        if let (Some(given), Some(first)) = (self.expected_given.text(), self.expected_first.text())
        {
            lines.push(format!(
                "expected passages in the sources: {given}; first source is one: {first}"
            ));
        }
        // Absolute rule 7 drops every uncited sentence, so this caps what an answer can keep.
        if let Some(share) = self.raw_cited.text() {
            lines.push(format!("reply sentences with a citation: {share}"));
        }
        lines.push(format!(
            "citations: {} of {} point to a relevant file; sentences kept {}, dropped {}",
            self.relevant_citations, self.citations, self.sentences, self.dropped
        ));
        lines.push(format!(
            "dropped, but another source supports it: {} sentences in {} answerable queries, \
             which left {:?} with no answer; in no_answer {:?}",
            self.wrong_number_sentences,
            self.wrong_number_queries,
            self.wrong_number_lost,
            self.wrong_number_none
        ));
        // Only a Strong one is a gate leak: the app asks a Weak one only after "Summarize anyway".
        lines.push(format!(
            "no_answer (n={}): refused {}, answered past the gate {:?}, \
             answered when asked anyway {:?}",
            self.no_answer, self.refused_none, self.answered_none, self.answered_weak_none
        ));
        lines.push(format!("Weak evidence, asked anyway: {:?}", self.weak));
        lines.push(format!("-- key facts --\n{}", self.key_facts.console()));
        if let Some(Latency { p50, p95, n }) = self.total_ms {
            lines.push(format!(
                "whole answer ms: p50 {p50:.0}  p95 {p95:.0}  (n={n})"
            ));
        }
        if let Some(Latency { p50, p95, n }) = self.check_ms {
            lines.push(format!(
                "support check ms: p50 {p50:.0}  p95 {p95:.0}  (n={n})"
            ));
        }
        if let Some(Latency { p50, p95, n }) = self.ground_ms {
            lines.push(format!("search ms: p50 {p50:.0}  p95 {p95:.0}  (n={n})"));
        }
        if let Some(Latency { p50, p95, .. }) = self.token_ms {
            let decode = self.decode_tok_s.map_or_else(String::new, |d| {
                format!("; decode tokens/s p50 {:.1}", d.p50)
            });
            lines.push(format!(
                "first token ms (search + prompt): p50 {p50:.0}  p95 {p95:.0}{decode}"
            ));
            if let Some(Latency { p50, p95, .. }) = self.prompt_tokens {
                lines.push(format!("user message tokens: p50 {p50:.0}  p95 {p95:.0}"));
            }
        }
        if let Some(Latency { p50, n, .. }) = self.tok_s {
            lines.push(format!(
                "answer tokens/s incl. prompt: p50 {p50:.1}  (n={n})"
            ));
        }
        lines.join("\n")
    }
}

pub struct BaselineInfo {
    pub model: String,
    pub origin: Option<Origin>,
}

/// What `--report` writes.
pub struct Report {
    pub set: String,
    pub model: String,
    pub origin: Origin,
    pub baseline: Option<BaselineInfo>,
    pub answerable: usize,
    pub modes: Vec<ModeReport>,
    pub answers: Option<AnswerReport>,
}

/// A table row, with no baseline cell when there is no baseline.
fn row(name: &str, this: &str, baseline: Option<&str>) -> String {
    match baseline {
        Some(baseline) => format!("| {name} | {this} | {baseline} |"),
        None => format!("| {name} | {this} |"),
    }
}

fn list<'a>(ids: impl Iterator<Item = &'a String>) -> String {
    let ids: Vec<&str> = ids.map(String::as_str).collect();
    if ids.is_empty() {
        "none".to_owned()
    } else {
        ids.join(", ")
    }
}

fn key_fact_rows(k: &KeyFacts) -> Vec<(String, String)> {
    let (all, several) = (&k.answerable, &k.several_documents);
    let shares = [
        ("Answered", all.answered),
        ("Key facts stated", all.stated),
        (
            "Key facts stated, of answered questions",
            all.stated_when_answered,
        ),
        (
            "Sentences whose citation holds the stated fact",
            all.supported,
        ),
        ("Refusal precision", k.precision),
        ("Refusal recall", k.recall),
        ("Needs several documents: answered", several.answered),
        ("Needs several documents: key facts stated", several.stated),
        (
            "Needs several documents: sentences whose citation holds the stated fact",
            several.supported,
        ),
    ];
    let shares = shares.into_iter().map(|(name, share)| {
        let share = share.text().unwrap_or_else(|| MISSING.to_owned());
        (name.to_owned(), share)
    });
    let failed = k.failed.iter();
    shares
        .chain(failed.map(|(what, ids)| (format!("Failed: {what}"), list(ids.iter()))))
        .collect()
}

impl Report {
    pub fn markdown(&self) -> String {
        let mut lines = vec![format!("# Eval report: {}\n", self.set)];
        self.header(&mut lines);
        self.search(&mut lines);
        if let Some(answers) = &self.answers {
            key_facts(answers, &mut lines);
        }
        lines.join("\n") + "\n"
    }

    fn header(&self, lines: &mut Vec<String>) {
        let baseline = self.baseline.as_ref();
        let old = baseline.and_then(|b| b.origin.as_ref());
        let mut add = |name: &str, this: &str, old: Option<&str>| {
            lines.push(row(name, this, baseline.map(|_| old.unwrap_or(MISSING))));
        };
        let new = &self.origin;
        add("", "This run", Some("Baseline"));
        add("---", "---", Some("---"));
        let model = baseline.map(|b| b.model.as_str());
        add("Embedding model", &self.model, model);
        add("Commit", &new.commit, old.map(|o| o.commit.as_str()));
        add("Machine", &new.machine, old.map(|o| o.machine.as_str()));
        add("Date", &new.date, old.map(|o| o.date.as_str()));
        if let Some(a) = &self.answers {
            let seed = a.seed.map_or("default".to_owned(), |s| s.to_string());
            // The answer baseline does not record them.
            add("Answer model, seed", &format!("{}, {seed}", a.llm), None);
        }
    }

    fn search(&self, lines: &mut Vec<String>) {
        lines.push(format!("\n## Search ({} answerable)\n", self.answerable));
        lines.push("| Mode | nDCG@10 | Recall@5 | MRR@10 | p50 ms | p95 ms |".to_owned());
        lines.push("| --- | --- | --- | --- | --- | --- |".to_owned());
        let cell = |value: Option<f64>, change: Option<f64>, digits: usize| match (value, change) {
            (None, _) => MISSING.to_owned(),
            (Some(v), Some(d)) => format!("{v:.digits$} ({d:+.digits$})"),
            (Some(v), None) if self.baseline.is_some() => format!("{v:.digits$} ({MISSING})"),
            (Some(v), None) => format!("{v:.digits$}"),
        };
        for m in &self.modes {
            let (mean, c) = (m.mean.as_ref(), m.comparison.as_ref());
            lines.push(format!(
                "| {} | {} | {} | {} | {} | {} |",
                m.name,
                cell(mean.map(|s| s.ndcg10), c.and_then(|c| c.ndcg10), 3),
                cell(mean.map(|s| s.recall5), c.and_then(|c| c.recall5), 3),
                cell(mean.map(|s| s.rr), c.and_then(|c| c.rr), 3),
                cell(m.latency.map(|l| l.p50), c.and_then(|c| c.p50), 1),
                cell(m.latency.map(|l| l.p95), c.and_then(|c| c.p95), 1),
            ));
        }
        let alternated = "Only runs that alternate on an idle machine support a latency claim.";
        if self.baseline.is_none() {
            lines.push(format!("\n{alternated}"));
            return;
        }
        lines.push(format!(
            "\nEach difference is over the queries that both runs share. A latency difference \
             shows only when both runs name the same machine. {alternated}"
        ));
        lines.push("\n## Loss Rate\n".to_owned());
        lines.push(
            "| Mode | Compared with | nDCG@10 change (95% interval) | Loss Rate | Dropped | Rose |"
                .to_owned(),
        );
        lines.push("| --- | --- | --- | --- | --- | --- |".to_owned());
        for m in &self.modes {
            lines.push(match &m.comparison {
                Some(c @ Comparison { mode, changes, .. }) => format!(
                    "| {} | {mode} | {} | {:.3} ({} of {}) | {} | {} |",
                    m.name,
                    c.ndcg10_change().as_deref().unwrap_or(MISSING),
                    changes.loss_rate,
                    changes.dropped.len(),
                    changes.shared,
                    list(changes.dropped.iter().map(|(id, ..)| id)),
                    list(changes.rose.iter().map(|(id, ..)| id)),
                ),
                None => format!(
                    "| {} | {MISSING} | {MISSING} | {MISSING} | {MISSING} | {MISSING} |",
                    m.name
                ),
            });
        }
        lines.push(
            "\nThe interval comes from drawing the questions again, 4,000 times. When it holds 0, \
             this set does not tell the change from chance. It does not replace criteria fixed \
             before the run, and it does not cover the seeds of the answer model."
                .to_owned(),
        );
    }
}

fn key_facts(answers: &AnswerReport, lines: &mut Vec<String>) {
    let old = answers.baseline.as_ref().map(key_fact_rows);
    lines.push("\n## Key facts\n".to_owned());
    lines.push(row("Metric", "This run", old.as_ref().map(|_| "Baseline")));
    lines.push(row("---", "---", old.as_ref().map(|_| "---")));
    for (i, (name, this)) in key_fact_rows(&answers.key_facts).iter().enumerate() {
        lines.push(row(name, this, old.as_ref().map(|old| old[i].1.as_str())));
    }
    lines.push("\nOne seed is one sample. Compare a change over several seeds.".to_owned());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::answer_score::{parse_facts, Need, Outcome};

    #[test]
    fn a_percentile_is_the_nearest_rank_and_an_empty_sample_has_none() {
        let mut v: Vec<f64> = (1..=20).rev().map(f64::from).collect();
        assert_eq!(percentile(&mut v, 0.5), Some(10.0));
        assert_eq!(percentile(&mut v, 0.95), Some(19.0));
        assert_eq!(percentile(&mut v, 1.0), Some(20.0));
        assert_eq!(percentile(&mut [7.0], 0.5), Some(7.0));
        assert_eq!(percentile(&mut [], 0.5), None);
        let of_two = Latency {
            p50: 1.0,
            p95: 3.0,
            n: 2,
        };
        assert_eq!(Latency::of(&mut [3.0, 1.0]), Some(of_two));
        assert_eq!(Latency::of(&mut []), None);
    }

    const HYBRID: &str = "Hybrid";

    fn saved(commit: &str, machine: &str, ndcg10: &[(&str, f64)], p50: f64) -> Saved {
        let scores: PerQuery = ndcg10.iter().map(|(id, s)| ((*id).into(), *s)).collect();
        let latency = Latency {
            p50,
            p95: 31.0,
            n: 4,
        };
        Saved {
            model: "e5".into(),
            modes: BTreeMap::from([(HYBRID.into(), scores.clone())]),
            recall5: BTreeMap::from([(HYBRID.into(), scores)]),
            rr: BTreeMap::new(),
            latency: BTreeMap::from([(HYBRID.into(), latency)]),
            origin: Some(Origin {
                commit: commit.into(),
                machine: machine.into(),
                date: "2026-12-19".into(),
            }),
        }
    }

    fn mode(name: &str, mean: Option<Scores>, comparison: Option<Comparison>) -> ModeReport {
        ModeReport {
            name: name.into(),
            answerable: 4,
            latency: mean.as_ref().map(|_| Latency {
                p50: 20.1,
                p95: 31.0,
                n: 4,
            }),
            mean,
            typed: None,
            kinds: Vec::new(),
            misses: Vec::new(),
            top_scores: None,
            comparison,
        }
    }

    fn mean() -> Option<Scores> {
        Some(Scores {
            recall5: 0.625,
            precision5: 0.2,
            rr: 0.5,
            ndcg10: 0.625,
        })
    }

    fn answers(key_facts: KeyFacts, baseline: Option<KeyFacts>) -> AnswerReport {
        AnswerReport {
            llm: "Phi-4-mini-instruct",
            seed: None,
            answerable: 0,
            answered: 0,
            relevant_cited: 0,
            not_found: 0,
            gated: 0,
            own_words: 0,
            copied: Vec::new(),
            listing: Vec::new(),
            expected_given: Share(0, 0),
            expected_first: Share(0, 0),
            raw_cited: Share(0, 0),
            relevant_citations: 0,
            citations: 0,
            sentences: 0,
            dropped: 0,
            wrong_number_sentences: 0,
            wrong_number_queries: 0,
            wrong_number_lost: Vec::new(),
            wrong_number_none: Vec::new(),
            no_answer: 0,
            refused_none: 0,
            answered_none: Vec::new(),
            answered_weak_none: Vec::new(),
            weak: Vec::new(),
            key_facts,
            baseline,
            total_ms: None,
            check_ms: None,
            ground_ms: None,
            token_ms: None,
            decode_tok_s: None,
            prompt_tokens: None,
            tok_s: None,
        }
    }

    #[test]
    fn the_report_compares_a_run_with_its_baseline() {
        let machine = "Apple M4, 10 cores, 16 GB, macOS 27.2.1, AC power";
        // k05 is only in the baseline and k04 only in this run.
        let old = [("k01", 1.0), ("k02", 0.5), ("k03", 0.5), ("k05", 0.0)];
        let new = [("k01", 0.5), ("k02", 1.0), ("k03", 1.0), ("k04", 0.0)];
        let old = saved("461f2d8", machine, &old, 19.8);
        let new = saved("abc1234-dirty", machine, &new, 20.1);
        let outcome = |id: &str, answered: bool| {
            let facts = parse_facts(r#"{"id":"q","facts":[["30 days"],["a fee"]]}"#).unwrap();
            let shown = [("It ends after 30 days.", vec!["30 days"])];
            let shown = if answered { &shown[..] } else { &[] };
            Outcome::of(id, Need::SeveralDocuments, &facts["q"], shown)
        };
        let none = |id: &str| Outcome::of(id, Need::NoAnswer, &[], &[]);
        let report = Report {
            set: "ko".into(),
            model: new.model.clone(),
            answerable: 4,
            modes: vec![
                mode(HYBRID, mean(), Comparison::of(&old, HYBRID, &new, HYBRID)),
                mode("VectorOnly", mean(), None),
            ],
            answers: Some(answers(
                KeyFacts::of(&[outcome("k01", true), outcome("k02", false), none("k60")]),
                Some(KeyFacts::of(&[outcome("k01", false), none("k60")])),
            )),
            origin: new.origin.unwrap(),
            baseline: Some(BaselineInfo {
                model: old.model,
                origin: old.origin,
            }),
        };
        let want = "\
# Eval report: ko

|  | This run | Baseline |
| --- | --- | --- |
| Embedding model | e5 | e5 |
| Commit | abc1234-dirty | 461f2d8 |
| Machine | Apple M4, 10 cores, 16 GB, macOS 27.2.1, AC power | Apple M4, 10 cores, 16 GB, macOS 27.2.1, AC power |
| Date | 2026-12-19 | 2026-12-19 |
| Answer model, seed | Phi-4-mini-instruct, default | – |

## Search (4 answerable)

| Mode | nDCG@10 | Recall@5 | MRR@10 | p50 ms | p95 ms |
| --- | --- | --- | --- | --- | --- |
| Hybrid | 0.625 (+0.167) | 0.625 (+0.167) | 0.500 (–) | 20.1 (+0.3) | 31.0 (+0.0) |
| VectorOnly | 0.625 (–) | 0.625 (–) | 0.500 (–) | 20.1 (–) | 31.0 (–) |

Each difference is over the queries that both runs share. A latency difference shows only when both runs name the same machine. Only runs that alternate on an idle machine support a latency claim.

## Loss Rate

| Mode | Compared with | nDCG@10 change (95% interval) | Loss Rate | Dropped | Rose |
| --- | --- | --- | --- | --- | --- |
| Hybrid | Hybrid | +0.167 (-0.500 to +0.500) | 0.333 (1 of 3) | k01 | k02, k03 |
| VectorOnly | – | – | – | – | – |

The interval comes from drawing the questions again, 4,000 times. When it holds 0, this set does not tell the change from chance. It does not replace criteria fixed before the run, and it does not cover the seeds of the answer model.

## Key facts

| Metric | This run | Baseline |
| --- | --- | --- |
| Answered | 1 of 2 (50%) | 0 of 1 (0%) |
| Key facts stated | 1 of 4 (25%) | 0 of 2 (0%) |
| Key facts stated, of answered questions | 1 of 2 (50%) | – |
| Sentences whose citation holds the stated fact | 1 of 1 (100%) | – |
| Refusal precision | 1 of 2 (50%) | 1 of 2 (50%) |
| Refusal recall | 1 of 1 (100%) | 1 of 1 (100%) |
| Needs several documents: answered | 1 of 2 (50%) | 0 of 1 (0%) |
| Needs several documents: key facts stated | 1 of 4 (25%) | 0 of 2 (0%) |
| Needs several documents: sentences whose citation holds the stated fact | 1 of 1 (100%) | – |
| Failed: answered a no-answer question | none | none |
| Failed: refused an answerable question | k02 | k01 |
| Failed: answered without a key fact | none | none |
| Failed: a stated fact is not in its citation | none | none |

One seed is one sample. Compare a change over several seeds.
";
        assert_eq!(report.markdown(), want);
    }

    #[test]
    fn an_interval_repeats_and_narrows_around_the_mean() {
        assert_eq!(interval(&[]), None);
        assert_eq!(interval(&[0.0; 20]), Some((0.0, 0.0)));
        assert_eq!(interval(&[0.25]), Some((0.25, 0.25)));
        // Ten queries that gain 1 and ten that do not: the exact binomial ends are 0.3 and 0.7.
        let half: Vec<f64> = (0..20).map(|i| f64::from(i % 2)).collect();
        assert_eq!(interval(&half), Some((0.3, 0.7)));
        assert_eq!(interval(&half), interval(&half));
    }

    #[test]
    fn every_saved_baseline_loads_and_does_not_differ_from_itself() {
        let dir = Path::new(crate::ROOT).join("evals/baselines");
        let mut modes = 0;
        for file in std::fs::read_dir(dir).unwrap() {
            let path = file.unwrap().path();
            if path.extension().is_none_or(|e| e != "json") {
                continue;
            }
            let b: Saved = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
            for mode in b.modes.keys() {
                let c = Comparison::of(&b, mode, &b, mode).unwrap();
                assert_eq!((c.ndcg10, c.ndcg10_interval), (Some(0.0), (0.0, 0.0)));
                modes += 1;
            }
        }
        assert!(modes > 0);
    }

    fn alone(mean: Option<Scores>, answerable: usize) -> Report {
        Report {
            set: "custom".into(),
            model: "e5".into(),
            origin: Origin {
                commit: UNKNOWN.into(),
                machine: "Apple M4".into(),
                date: "2026-12-19".into(),
            },
            baseline: None,
            answerable,
            modes: vec![mode(HYBRID, mean, None)],
            answers: None,
        }
    }

    #[test]
    fn a_report_without_a_baseline_has_no_differences() {
        let want = "\
# Eval report: custom

|  | This run |
| --- | --- |
| Embedding model | e5 |
| Commit | unknown |
| Machine | Apple M4 |
| Date | 2026-12-19 |

## Search (4 answerable)

| Mode | nDCG@10 | Recall@5 | MRR@10 | p50 ms | p95 ms |
| --- | --- | --- | --- | --- | --- |
| Hybrid | 0.625 | 0.625 | 0.500 | 20.1 | 31.0 |

Only runs that alternate on an idle machine support a latency claim.
";
        assert_eq!(alone(mean(), 4).markdown(), want);
    }

    /// A file with only multi_doc questions searches for nothing outside `--answer`.
    #[test]
    fn an_empty_sample_has_no_number() {
        let report = alone(Scores::default().mean(0), 0);
        let want = "\
# Eval report: custom

|  | This run |
| --- | --- |
| Embedding model | e5 |
| Commit | unknown |
| Machine | Apple M4 |
| Date | 2026-12-19 |

## Search (0 answerable)

| Mode | nDCG@10 | Recall@5 | MRR@10 | p50 ms | p95 ms |
| --- | --- | --- | --- | --- | --- |
| Hybrid | – | – | – | – | – |

Only runs that alternate on an idle machine support a latency claim.
";
        assert_eq!(report.markdown(), want);
        assert_eq!(report.modes[0].console(), "\n== Hybrid ==\nmisses: none");
    }

    #[test]
    fn a_latency_difference_needs_the_same_known_machine() {
        let p50 = |old: &str, new: &str| {
            let of = |machine: &str| saved("c", machine, &[("k01", 1.0)], 20.0);
            Comparison::of(&of(old), HYBRID, &of(new), HYBRID).and_then(|c| c.p50)
        };
        assert_eq!(p50("M4, AC power", "M4, AC power"), Some(0.0));
        assert_eq!(p50("M4, AC power", "M4, Battery power"), None);
        assert_eq!(p50("M4, unknown", "M4, unknown"), None);
    }

    /// Everything private here goes through the code that the eval puts its own data through.
    #[test]
    fn the_report_quotes_no_query_reply_or_file_name() {
        let (folder, file) = ("위약금 분쟁", "임대차 계약서.pdf");
        let (query, reply) = ("위약금은 얼마인가요?", "위약금은 300만원입니다.");
        let tmp = tempfile::tempdir().unwrap();
        let private = tmp.path().join(folder);
        std::fs::create_dir(&private).unwrap();
        let queries = private.join("queries.jsonl");
        std::fs::write(&queries, query).unwrap();

        let facts = parse_facts(r#"{"id":"k01","facts":[["300만원"]]}"#).unwrap();
        let shown = format!("{query} {file}: {reply}");
        let outcomes = [Outcome::of(
            "k01",
            Need::OneDocument,
            &facts["k01"],
            &[(shown.as_str(), vec![reply])],
        )];
        let mut report = alone(mean(), 1);
        report.set = set_name(&Path::new(crate::ROOT).join("evals"), &queries);
        report.answers = Some(answers(KeyFacts::of(&outcomes), None));
        let text = report.markdown();
        assert!(text.contains("| Key facts stated | 1 of 1 (100%) |\n"));
        assert!(text.starts_with("# Eval report: custom\n"));
        for private in [folder, file, query, reply, "300만원", "queries"] {
            assert!(!text.contains(private), "{private} in:\n{text}");
        }
    }

    #[test]
    fn only_the_sets_of_this_checkout_have_a_name() {
        let evals = Path::new(crate::ROOT).join("evals");
        for (queries, want) in [
            ("queries.jsonl", "en"),
            ("ko/queries.jsonl", "ko"),
            ("ko-predicate/tune.jsonl", "ko-predicate/tune"),
            ("ko-predicate/../ja/queries.jsonl", "ja"),
            ("../README.md", "custom"),
            ("no-such-set/queries.jsonl", "custom"),
        ] {
            assert_eq!(set_name(&evals, &evals.join(queries)), want);
        }
    }
}
