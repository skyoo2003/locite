// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from "vitest";
import { catalogs, pseudo, t } from "./i18n";

describe("t", () => {
	it("picks the ICU plural branch for the app locale", () => {
		expect(t("quick.indexing", { count: 1 })).toBe("Indexing 1 file");
		expect(t("quick.indexing", { count: 3 })).toBe("Indexing 3 files");
	});

	it("prefers an exact =n branch", () => {
		expect(t("onb.folder.files", { count: 0 })).toMatch(/^No files here/);
		expect(t("onb.folder.files", { count: 1 })).toBe("1 file to index.");
	});

	it("formats numbers with the app locale, in # and in plain arguments", () => {
		expect(t("onb.folder.files", { count: 12345 })).toBe("About 12,345 files to index.");
		expect(t("footer.indexing", { done: 1200, total: 4800 })).toBe("Indexing 1,200/4,800");
	});

	it("fills other arguments inside a plural branch", () => {
		expect(t("folders.counts", { documents: 1, errors: 2, skipped: 0 })).toBe(
			"1 document, 2 failed, 0 skipped",
		);
	});

	it("reads a count given as a string", () => {
		expect(t("quick.indexing", { count: "3" })).toBe("Indexing 3 files");
	});

	it("leaves an argument it was not given", () => {
		expect(t("footer.indexing", { done: 1 })).toBe("Indexing 1/{total}");
	});
});

describe("pseudo (en-XA)", () => {
	it("accents text and pads it by at least 40%", () => {
		const p = pseudo("Add Folder");
		expect(p).toMatch(/^\[Ådd Fóldér [~ ]+\]$/);
		expect(p.length).toBeGreaterThanOrEqual("Add Folder".length * 1.4);
	});

	it("keeps argument names and ICU keywords, and accents the branches", () => {
		expect(pseudo("Indexing {count, plural, one {# file} other {# files}}")).toMatch(
			/^\[Îñdéxíñg {count, plural, one {# fílé} other {# fílés}} [~ ]+\]$/,
		);
		expect(pseudo("Step {n} of {total}")).toMatch(/^\[Stép {n} óf {total} [~ ]+\]$/);
		expect(pseudo("Saves a zip with the app and macOS versions")).toMatch(/ ~{6} ~/);
	});

	it("pads a plural by its branches' text, not its syntax", () => {
		const v = "{count, plural, =0 {No files here can be indexed yet.} other {# files}}";
		const letters = "Nofilesherecanbeindexedyetfiles".length;
		expect(pseudo(v).match(/~/g)?.length).toBe(Math.ceil(letters * 0.4));
	});

	it("stays a valid message for every en string", () => {
		for (const v of Object.values(catalogs.en)) {
			const p = pseudo(v);
			expect(p.match(/\{/g)?.length ?? 0).toBe(v.match(/\{/g)?.length ?? 0);
			expect([...p.matchAll(/\{(\w+)[,}]/g)].map((m) => m[1])).toEqual(
				[...v.matchAll(/\{(\w+)[,}]/g)].map((m) => m[1]),
			);
		}
	});
});
