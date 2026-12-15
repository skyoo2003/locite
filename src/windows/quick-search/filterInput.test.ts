// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from "vitest";
import type { FilterChip } from "../../ipc/FilterChip";
import type { FilterSuggestion } from "../../ipc/FilterSuggestion";
import {
	activeOperator,
	chipQuery,
	finishedToken,
	matchSuggestions,
	paletteItems,
	withChip,
} from "./filterInput";

const chip = (
	text: string,
	key: "ext" | "folder" | "after",
	value: string,
): FilterChip => ({ text, filter: { key, value } }) as FilterChip;

describe("finishedToken", () => {
	it("finds an operator once whitespace follows it", () => {
		expect(finishedToken("fee ext:pdf ")).toEqual({
			token: "ext:pdf",
			before: "fee ",
		});
		expect(finishedToken("ext:pdf")).toBeNull();
		expect(finishedToken('folder:"Tax Returns" ')).toEqual({
			token: 'folder:"Tax Returns"',
			before: "",
		});
		expect(finishedToken("folder:“Tax Returns”　")?.token).toBe(
			"folder:“Tax Returns”",
		);
	});

	it("ignores an unclosed quoted value and tokens inside a phrase", () => {
		expect(finishedToken('folder:"Tax ')).toBeNull();
		expect(finishedToken('"late ext:pdf ')).toBeNull();
		expect(finishedToken('"late fee" ext:pdf ')?.token).toBe("ext:pdf");
	});

	it("leaves plain words and times to the text", () => {
		expect(finishedToken("late fee ")).toBeNull();
		expect(finishedToken("10:30 ")).toBeNull();
	});
});

describe("chipQuery", () => {
	it("puts the chip tokens before the text", () => {
		const chips = [
			chip('folder:"Tax Returns"', "folder", "Tax Returns"),
			chip("ext:pdf", "ext", "pdf"),
		];
		expect(chipQuery(chips, "  refund ")).toBe(
			'folder:"Tax Returns" ext:pdf refund',
		);
		expect(chipQuery([], "")).toBe("");
	});

	it("a finished token becomes a chip without changing the query", () => {
		const typed = "refund ext:pdf ";
		const done = finishedToken(typed);
		expect(done).not.toBeNull();
		if (!done) return;
		const chips = [chip("ext:pdf", "ext", "pdf")];
		expect(chipQuery(chips, done.before).split(" ").sort()).toEqual(
			typed.trim().split(" ").sort(),
		);
	});

	it("keeps one chip per token", () => {
		const a = chip("ext:pdf", "ext", "pdf");
		expect(withChip([a], { ...a })).toHaveLength(1);
	});
});

describe("suggestions", () => {
	const all: FilterSuggestion[] = [
		{
			chip: chip('folder:"Work Contracts"', "folder", "Work Contracts"),
			count: null,
			preset: null,
		},
		{ chip: chip("ext:pdf", "ext", "pdf"), count: 12, preset: null },
		{ chip: chip("ext:md", "ext", "md"), count: 3, preset: null },
		{
			chip: chip("after:2025-01", "after", "2025-01"),
			count: null,
			preset: "thisMonth",
		},
	];

	it("reads the operator being typed at the end", () => {
		expect(activeOperator("fee EXT:p")).toEqual({
			key: "ext",
			prefix: "p",
			start: 4,
		});
		expect(activeOperator('folder:"work c')).toEqual({
			key: "folder",
			prefix: "work c",
			start: 0,
		});
		expect(activeOperator("ext:pdf ")).toBeNull();
		expect(activeOperator("author:k")).toBeNull();
	});

	it("matches the key and the value, without chips already set", () => {
		const op = (v: string) =>
			activeOperator(v) ?? { key: "", prefix: "", start: 0 };
		const texts = (v: string, chips: FilterChip[] = []) =>
			matchSuggestions(all, op(v), chips).map((s) => s.chip.text);
		expect(texts("ext:")).toEqual(["ext:pdf", "ext:md"]);
		expect(texts("ext:M")).toEqual(["ext:md"]);
		expect(texts("ext:", [chip("ext:pdf", "ext", "pdf")])).toEqual(["ext:md"]);
		expect(texts("folder:contr")).toEqual(['folder:"Work Contracts"']);
		expect(texts("after:")).toEqual(["after:2025-01"]);
	});
});

describe("paletteItems", () => {
	const label = (k: string) => k;
	it("turns Air-Gap on, sends turning it off to Settings, and offers none while unknown", () => {
		const air = (on: boolean | null) =>
			paletteItems(on, "", label).find((i) => i.id === "airGap")?.command;
		expect(air(true)).toEqual({ kind: "air_gap_settings" });
		expect(air(false)).toEqual({ kind: "air_gap_on" });
		expect(air(null)).toBeUndefined();
	});

	it("filters by label", () => {
		expect(paletteItems(true, "COMP", label).map((i) => i.id)).toEqual([
			"compare",
		]);
	});

	it("runs Compare on the question after /compare", () => {
		expect(paletteItems(true, "compare  termination notice ", label)).toEqual([
			{
				id: "compare",
				label: "palette.compareQuestion",
				params: { query: "termination notice" },
				command: {
					kind: "compare",
					query: "termination notice",
					filter: "",
					docIds: null,
				},
			},
		]);
		expect(paletteItems(true, "compare", label)[0]?.command).toEqual({
			kind: "compare",
			query: "",
			filter: "",
			docIds: null,
		});
	});
});
