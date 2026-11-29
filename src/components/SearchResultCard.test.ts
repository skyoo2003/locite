// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from "vitest";
import { splitExtension } from "./SearchResultCard";

describe("splitExtension", () => {
	it("keeps the last extension whole and leaves dotfiles and bare names alone", () => {
		expect(splitExtension("Q3 budget review.docx")).toEqual(["Q3 budget review", ".docx"]);
		expect(splitExtension("archive.tar.gz")).toEqual(["archive.tar", ".gz"]);
		expect(splitExtension(".env")).toEqual([".env", ""]);
		expect(splitExtension("README")).toEqual(["README", ""]);
	});
});
