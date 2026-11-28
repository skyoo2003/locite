// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from "vitest";
import type { SearchHit } from "./ipc/SearchHit";
import type { SearchResults } from "./ipc/SearchResults";
import {
	footerHints,
	groupHits,
	matchedTerms,
	panelBody,
	type Shown,
	termSpans,
} from "./quickSearch";

const hit = (n: number, snippet = "a budget line", highlights: Array<[number, number]> = [[2, 8]]): SearchHit => ({
	chunkId: n,
	docId: n,
	fileName: `f${n}.pdf`,
	relPath: `f${n}.pdf`,
	folderLabel: "Docs",
	page: 1,
	sectionPath: null,
	snippet,
	highlights,
	score: 1,
	matchKind: "both",
	modified: null,
});
const results = (hits: SearchHit[]): SearchResults => ({
	hits,
	topScore: 0,
	scores: [],
	filters: [],
});
const done = (query: string, hits: SearchHit[]) => ({
	kind: "done" as const,
	result: { query, results: results(hits) } satisfies Shown,
});

describe("panelBody", () => {
	it("shows tips for an empty query, never earlier queries", () => {
		expect(panelBody("search", "  ", done("budget", [hit(1)]))).toEqual({
			kind: "tips",
		});
	});

	it("keeps the previous results, marked stale, until the new query answers", () => {
		const body = panelBody("search", "budget plan", done("budget", [hit(1)]));
		expect(body).toMatchObject({ kind: "hits", stale: true });
		expect(panelBody("search", "budget", done("budget", [hit(1)]))).toMatchObject({
			kind: "hits",
			stale: false,
		});
	});

	it("tells loading, no results, a missing model, and other errors apart", () => {
		expect(panelBody("search", "x", { kind: "idle" })).toEqual({ kind: "loading" });
		expect(panelBody("search", "x", done("x", []))).toMatchObject({
			kind: "noResults",
		});
		const error = (code: string) => ({ kind: "error" as const, error: { code } });
		expect(panelBody("search", "x", error("model_missing"))).toEqual({
			kind: "modelMissing",
		});
		expect(panelBody("search", "x", error("search_failed")).kind).toBe("error");
	});

	it("shows Ask whatever the search state", () => {
		expect(panelBody("ask", "x", done("x", [hit(1)]))).toEqual({ kind: "ask" });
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
		const hits = panelBody("search", "x", done("x", [hit(1)]));
		expect(footerHints(hits, false).map((h) => h.label)).toEqual([
			"search.keys.open",
			"search.keys.reveal",
			"search.keys.copy",
			"quick.keys.preview",
			"quick.keys.ask",
		]);
		expect(footerHints(hits, true)).toContainEqual({
			keys: { key: "ArrowLeft" },
			label: "quick.keys.hidePreview",
		});
		expect(footerHints({ kind: "tips" }, false).map((h) => h.label)).toEqual([
			"quick.keys.ask",
		]);
		expect(footerHints({ kind: "ask" }, false).map((h) => h.label)).toEqual([
			"quick.keys.search",
		]);
		expect(footerHints({ kind: "modelMissing" }, false).map((h) => h.label)).toEqual([
			"quick.keys.settings",
		]);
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
