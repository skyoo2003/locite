// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from "vitest";
import { filesText, next, previous, startAt } from "./steps";

describe("onboarding steps", () => {
	it("resumes where it stopped, and starts over once done", () => {
		expect(startAt("model")).toBe("model");
		expect(startAt("done")).toBe("welcome");
	});

	it("moves forward to done and back to the first step", () => {
		expect(next("welcome")).toBe("folder");
		expect(next("try")).toBe("done");
		expect(previous("folder")).toBe("welcome");
		expect(previous("welcome")).toBe("welcome");
	});

	it("says how many files a folder will index, without claiming a count it lacks", () => {
		expect(filesText(null)).toBeNull();
		expect(filesText(0)).toMatch(/No files/);
		expect(filesText(1)).toBe("1 file to index.");
		expect(filesText(4210)).toBe("About 4,210 files to index.");
		expect(filesText(100_000)).toMatch(/More than 100,000/);
	});
});
