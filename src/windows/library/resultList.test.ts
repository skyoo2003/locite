// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from "vitest";
import type { SearchHit } from "../../ipc/SearchHit";
import {
	foldVersions,
	hitFolder,
	newestVersion,
	removeFilter,
	sortRows,
	versionCount,
	visibleHits,
} from "./resultList";

const hit = (
	chunkId: number,
	docId: number,
	fileName: string,
	modified: number | null = null,
	versionGroup = docId,
): SearchHit => ({
	chunkId,
	docId,
	fileName,
	relPath: fileName,
	folderLabel: "Work",
	page: null,
	sectionPath: null,
	snippet: "",
	highlights: [],
	score: 0,
	matchKind: "both",
	reranked: false,
	modified,
	versionGroup,
	referencedBy: null,
});

describe("foldVersions", () => {
	it("folds other documents of a version group under the better-ranked one", () => {
		const rows = foldVersions([
			hit(1, 1, "Plan final.pdf"),
			hit(2, 2, "notes.md"),
			hit(3, 3, "plan_v2.docx", null, 1),
		]);
		expect(rows.map((r) => r.lead.chunkId)).toEqual([1, 2]);
		expect(rows[0]?.versions.map((h) => h.chunkId)).toEqual([3]);
	});

	it("keeps same-named documents of different groups apart", () => {
		const rows = foldVersions([hit(1, 1, "contract.docx"), hit(2, 2, "contract.docx")]);
		expect(rows.map((r) => r.versions.length)).toEqual([0, 0]);
	});

	it("counts a version with several passages once", () => {
		const [row] = foldVersions([
			hit(1, 1, "plan.txt"),
			hit(2, 2, "plan.txt", null, 1),
			hit(3, 2, "plan.txt", null, 1),
			hit(4, 3, "plan.txt", null, 1),
		]);
		expect(row && versionCount(row)).toBe(2);
	});

	it("keeps more passages of the same document as rows", () => {
		const rows = foldVersions([hit(1, 1, "a.pdf"), hit(2, 1, "a.pdf")]);
		expect(rows.map((r) => r.versions.length)).toEqual([0, 0]);
	});
});

describe("newestVersion", () => {
	const newest = (...dates: (number | null)[]) => {
		const [row] = foldVersions(dates.map((d, i) => hit(i, i + 1, "plan.txt", d, 1)));
		return row && newestVersion(row);
	};

	it("is the version with the latest date, wherever it ranks", () => {
		expect(newest(5, 9, 7)).toBe(2);
		expect(newest(9, 5)).toBe(1);
	});

	it("is unknown when the dates cannot tell", () => {
		expect(newest(9, 9, 5)).toBeNull();
		expect(newest(9, null)).toBeNull();
		expect(newest(9)).toBeNull();
	});
});

describe("sortRows", () => {
	const rows = foldVersions([
		hit(1, 1, "old", 10),
		hit(2, 2, "undated"),
		hit(3, 3, "new", 30),
	]);
	it("keeps the rank for relevance", () => {
		expect(sortRows(rows, "relevance")).toBe(rows);
	});
	it("puts the newest first and undated last for date", () => {
		expect(sortRows(rows, "date").map((r) => r.lead.chunkId)).toEqual([
			3, 1, 2,
		]);
	});
});

it("visibleHits shows versions only under expanded rows", () => {
	const rows = foldVersions([hit(1, 1, "a"), hit(2, 2, "a", null, 1), hit(3, 3, "b")]);
	expect(visibleHits(rows, new Set()).map((h) => h.chunkId)).toEqual([1, 3]);
	expect(visibleHits(rows, new Set([1])).map((h) => h.chunkId)).toEqual([
		1, 2, 3,
	]);
});

describe("removeFilter", () => {
	it("drops the operator and keeps the words", () => {
		expect(
			removeFilter("budget type:pdf after:2026-01", {
				key: "type",
				value: "pdf",
			}),
		).toBe("budget after:2026-01");
	});
	it("matches the parser's normalization", () => {
		expect(removeFilter("a EXT:.PDF b", { key: "ext", value: "pdf" })).toBe(
			"a b",
		);
		expect(removeFilter("TYPE:Doc x", { key: "type", value: "doc" })).toBe("x");
	});
	it("removes a quoted folder and every duplicate", () => {
		expect(
			removeFilter('folder:"My Docs" plan folder:“My Docs”', {
				key: "folder",
				value: "My Docs",
			}),
		).toBe("plan");
	});
	it("leaves other values and plain phrases alone", () => {
		const q = 'folder:Work "type:pdf exact" type:image';
		expect(removeFilter(q, { key: "type", value: "pdf" })).toBe(q);
	});
});

it("hitFolder names the folder and the file's subfolder, never part of the file name", () => {
	expect(hitFolder({ ...hit(1, 1, "notes.md"), relPath: "notes.md" })).toBe("Work");
	expect(
		hitFolder({ ...hit(1, 1, "plan.pdf"), relPath: "Planning/Q1/plan.pdf" }),
	).toBe("Work/Planning/Q1");
});
