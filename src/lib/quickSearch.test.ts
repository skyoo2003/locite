// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from "vitest";
import type { Answer } from "../ipc/Answer";
import type { SearchHit } from "../ipc/SearchHit";
import type { SearchResults } from "../ipc/SearchResults";
import {
	askOutcome,
	footerHints,
	groupHits,
	matchedTerms,
	newerVersion,
	panelBody,
	type Shown,
	termSpans,
	toggleMark,
	withdrawnCount,
} from "./quickSearch";

const hit = (n: number, snippet = "a budget line", highlights: Array<[number, number]> = [[2, 8]]): SearchHit => ({
	chunkId: n,
	docId: n,
	versionGroup: n,
	fileName: `f${n}.pdf`,
	relPath: `f${n}.pdf`,
	folderLabel: "Docs",
	page: 1,
	sectionPath: null,
	snippet,
	highlights,
	score: 1,
	matchKind: "both",
	reranked: false,
	modified: null,
	referencedBy: null,
});
const results = (hits: SearchHit[]): SearchResults => ({
	hits,
	topScore: 0,
	keywordOnly: false,
	scores: [],
	filters: [],
});
const done = (query: string, hits: SearchHit[]) => ({
	kind: "done" as const,
	result: { query, results: results(hits) } satisfies Shown,
});

describe("panelBody", () => {
	it("shows tips for an empty query, never earlier queries", () => {
		expect(panelBody("  ", done("budget", [hit(1)]))).toEqual({
			kind: "tips",
		});
	});

	it("keeps the previous results, marked stale, until the new query answers", () => {
		const body = panelBody("budget plan", done("budget", [hit(1)]));
		expect(body).toMatchObject({ kind: "hits", stale: true });
		expect(panelBody("budget", done("budget", [hit(1)]))).toMatchObject({
			kind: "hits",
			stale: false,
		});
	});

	it("tells loading, no results, a missing model, and other errors apart", () => {
		expect(panelBody("x", { kind: "idle" })).toEqual({ kind: "loading" });
		expect(panelBody("x", done("x", []))).toMatchObject({
			kind: "noResults",
		});
		const error = (code: string) => ({ kind: "error" as const, error: { code } });
		expect(panelBody("x", error("model_missing"))).toEqual({
			kind: "modelMissing",
		});
		expect(panelBody("x", error("search_failed")).kind).toBe("error");
	});

});

describe("groupHits", () => {
	it("adds no headers to a short list", () => {
		const groups = groupHits([1, 2, 3, 4].map((n) => hit(n)));
		expect(groups.map((g) => g.label)).toEqual([null]);
	});

	it("splits a longer list into top hits and the rest, keeping rank order", () => {
		const groups = groupHits([1, 2, 3, 4, 5].map((n) => hit(n)));
		expect(groups.map((g) => [g.label, g.start, g.hits.map((h) => h.chunkId)])).toEqual([
			["quick.top", 0, [1, 2, 3]],
			["quick.more", 3, [4, 5]],
		]);
	});
});

describe("footerHints", () => {
	it("offers the hit actions only when there are hits", () => {
		const hits = panelBody("x", done("x", [hit(1)]));
		expect(footerHints(hits, 0).map((h) => h.label)).toEqual([
			"search.keys.open",
			"search.keys.reveal",
			"search.keys.copy",
			"quick.keys.preview",
			"quick.keys.askMode",
		]);
		const arrows = (level: number) =>
			footerHints(hits, level)
				.filter((h) => h.keys.key.startsWith("Arrow"))
				.map((h) => h.label);
		expect(arrows(1)).toEqual(["quick.keys.expand", "quick.keys.hidePreview"]);
		expect(arrows(2)).toEqual(["quick.keys.expand", "quick.keys.lessContext"]);
		expect(arrows(3)).toEqual(["quick.keys.lessContext"]);
		expect(footerHints({ kind: "tips" }, 0).map((h) => h.label)).toEqual([
			"quick.keys.askMode",
		]);
		expect(footerHints({ kind: "modelMissing" }, 0).map((h) => h.label)).toEqual([
			"quick.keys.settings",
		]);
	});

	it("offers asking and going back to search in Q&A", () => {
		const hits = panelBody("x", done("x", [hit(1)]));
		expect(footerHints(hits, 0, true).map((h) => h.label)).toEqual([
			"quick.keys.ask",
			"quick.keys.search",
		]);
	});
});

describe("askOutcome", () => {
	const answer: Answer = { sentences: [], dropped: 0, versionValues: [], status: "not_found" };
	it("shows the answer, install guidance, or an error, and ignores a cancel", () => {
		expect(askOutcome({ answer })).toEqual({ kind: "done", answer, withdrawn: 0 });
		expect(askOutcome({ error: { code: "llm_missing", message: "" } })).toEqual({
			kind: "llmMissing",
		});
		expect(askOutcome({ error: { code: "answer_cancelled", message: "" } })).toBeNull();
		expect(askOutcome({ error: { code: "answer_failed", message: "" } })).toEqual({
			kind: "error",
		});
	});
});

describe("newerVersion", () => {
	const at = (docId: number, versionGroup: number, modified: number | null) =>
		({ docId, versionGroup, modified }) as SearchHit;

	it("finds the newest version, and none without a later date", () => {
		const [old, mid, last, other] = [at(1, 1, 1), at(2, 1, 2), at(3, 1, 3), at(4, 4, 9)];
		const hits = [old, last, mid, other];
		expect(newerVersion(hits, old)).toBe(last);
		expect(newerVersion(hits, last)).toBeNull();
		expect(newerVersion(hits, other)).toBeNull();
		const undated = at(5, 1, null);
		expect(newerVersion([undated, old], old)).toBeNull();
		expect(newerVersion([undated, old], undated)).toBeNull();
		expect(newerVersion([old, at(6, 1, 1)], old)).toBeNull();
	});
});

describe("withdrawnCount", () => {
	it("counts the streamed sentences the checked answer left out", () => {
		const a = { text: "A.", citations: [1] };
		const b = { text: "B.", citations: [2] };
		const ok: Answer = { sentences: [a], dropped: 1, versionValues: [], status: "ok" };
		expect(withdrawnCount([a, b], ok)).toBe(1);
		expect(askOutcome({ answer: ok }, [a, b])).toEqual({ kind: "done", answer: ok, withdrawn: 1 });
		expect(withdrawnCount([a, b], { sentences: [], dropped: 0, versionValues: [], status: "not_found" })).toBe(2);
	});
});

describe("termSpans", () => {
	it("finds the snippet's matched words elsewhere, ignoring case", () => {
		const h = hit(1, "Budget 예산 plan", [
			[0, 6],
			[7, 9],
		]);
		expect(matchedTerms(h)).toEqual(["budget", "예산"]);
		expect(termSpans("2026 BUDGET-예산안.pdf", matchedTerms(h))).toEqual([
			[5, 11],
			[12, 14],
		]);
	});

	it("treats terms as text, not patterns", () => {
		expect(termSpans("a (b) c", ["(b)"])).toEqual([[2, 5]]);
		expect(termSpans("abc", [])).toEqual([]);
	});
});

describe("toggleMark", () => {
	const doc = (docId: number, chunkId = docId * 10) =>
		({ docId, chunkId }) as SearchHit;
	it("marks one result a document, unmarks it again, and stops at five", () => {
		const two = toggleMark([doc(1)], doc(2)) ?? [];
		expect(two.map((h) => h.docId)).toEqual([1, 2]);
		// Another passage of a marked document unmarks that document.
		expect(toggleMark(two, doc(1, 11))?.map((h) => h.docId)).toEqual([2]);
		const five = [1, 2, 3, 4, 5].map((d) => doc(d));
		expect(toggleMark(five, doc(6))).toBeNull();
		expect(toggleMark(five, doc(5))).toHaveLength(4);
	});
});
