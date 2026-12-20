// SPDX-License-Identifier: GPL-3.0-or-later
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { ReferencedBy } from "../ipc/ReferencedBy";
import type { SearchHit } from "../ipc/SearchHit";
import {
	hitLocation,
	referenceReason,
	SearchResultCard,
	splitExtension,
} from "./SearchResultCard";

describe("splitExtension", () => {
	it("keeps the last extension whole and leaves dotfiles and bare names alone", () => {
		expect(splitExtension("Q3 budget review.docx")).toEqual(["Q3 budget review", ".docx"]);
		expect(splitExtension("archive.tar.gz")).toEqual(["archive.tar", ".gz"]);
		expect(splitExtension(".env")).toEqual([".env", ""]);
		expect(splitExtension("README")).toEqual(["README", ""]);
	});
});

describe("referenceReason", () => {
	const by = (docId: number, page: number | null, sectionPath: string | null): ReferencedBy => ({
		kind: "section",
		chunkId: 7,
		docId,
		fileName: "Lease.pdf",
		page,
		sectionPath,
	});

	it("names the citing page or last section in the same document, else its file", () => {
		expect(referenceReason(null, 1)).toBeUndefined();
		expect(referenceReason(by(1, 3, "Terms > 2.1 Rent"), 1)).toBe("Referenced in p.3");
		expect(referenceReason(by(1, null, "Terms > 2.1 Rent"), 1)).toBe("Referenced in 2.1 Rent");
		expect(referenceReason(by(1, null, null), 1)).toBe("Referenced in Lease.pdf");
		expect(referenceReason(by(2, 3, "Terms"), 1)).toBe("Referenced in Lease.pdf");
	});

	it("follows the hit's own place in the location slot", () => {
		const hit = { docId: 1, page: 5, sectionPath: null, referencedBy: null } as SearchHit;
		expect(hitLocation(hit)).toBe("p.5");
		expect(hitLocation({ ...hit, referencedBy: by(1, 3, null) })).toBe("p.5 · Referenced in p.3");
		expect(hitLocation({ ...hit, page: null })).toBeUndefined();
	});
});

describe("SearchResultCard", () => {
	const hit = {
		docId: 1,
		fileName: "Act.md",
		folderLabel: "Docs",
		page: null,
		sectionPath: "Chapter 1 > Section 7",
		modified: null,
		snippet: "",
		highlights: [],
		referencedBy: null,
	} as unknown as SearchHit;
	const html = (h: SearchHit) =>
		renderToStaticMarkup(
			createElement(SearchResultCard, { hit: h, id: "h", selected: false, onOpen() {} }),
		);

	it("keeps only a page whole, so a long section path cannot push out the file name", () => {
		expect(html(hit)).not.toContain("hit-page");
		expect(html(hit)).toContain(
			'<span class="hit-folder">Chapter 1 &gt; Section 7 · Docs</span>',
		);
		expect(html({ ...hit, page: 12 })).toContain(
			'<span class="hit-page">p.12 · </span><span class="hit-folder">Docs</span>',
		);
	});
});
