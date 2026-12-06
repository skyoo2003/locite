// SPDX-License-Identifier: GPL-3.0-or-later
import { expect, it } from "vitest";
import { headingOffset, termRanges } from "./marks";

it("finds the search's words in any case, longest first, without overlaps", () => {
	expect(termRanges("Notice: the NOTICE period", ["notice", "notice period"])).toEqual([
		[0, 6],
		[12, 25],
	]);
	expect(termRanges("가격 (USD)", ["(usd)"])).toEqual([[3, 8]]);
	expect(termRanges("anything", [])).toEqual([]);
});

it("finds a stale file's section by its last heading", () => {
	const text = "# Plan\n\nIntro\n\n## Budget\n\nNumbers";
	expect(headingOffset(text, "Plan > Budget")).toBe(text.indexOf("## Budget"));
	expect(headingOffset(text, "Plan > Gone")).toBe(-1);
	expect(headingOffset(text, null)).toBe(-1);
});
