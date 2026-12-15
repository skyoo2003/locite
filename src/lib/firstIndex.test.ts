// SPDX-License-Identifier: GPL-3.0-or-later
import { describe, expect, it } from "vitest";
import type { IndexStatus } from "../ipc/IndexStatus";
import { etaText, firstIndex } from "./firstIndex";

const status = (done: number, queued: number, paused = false): IndexStatus => ({
	indexing: true,
	progress: { queued, running: 0, done, failed: 0, paused, phase: null },
});

describe("first indexing", () => {
	it("waits for the search model before the queue starts", () => {
		expect(firstIndex({ ...status(0, 0), indexing: false }, null, 0)).toEqual({
			phase: "model",
		});
	});

	it("ends once nothing is left", () => {
		expect(firstIndex(status(15, 0), null, 0)).toBeNull();
	});

	it("says search works once a document is in", () => {
		const before = firstIndex(status(0, 10), null, 0);
		const after = firstIndex(status(1, 9, true), null, 0);
		expect(before).toMatchObject({
			phase: "reading",
			canSearch: false,
			total: 10,
		});
		expect(after).toMatchObject({
			phase: "paused",
			canSearch: true,
			finished: 1,
		});
	});

	it("says when every running file is read and waits to be added to search", () => {
		const s = status(3, 5);
		s.progress.running = 2;
		s.progress.phase = "adding_to_search";
		expect(firstIndex(s, null, 0)).toMatchObject({ phase: "adding" });
	});

	it("estimates from the pace since indexing was first seen", () => {
		const start = { at: 0, finished: 0 };
		expect(etaText(start, 2, 100, 60_000)).toBe("Estimating the time left…");
		expect(etaText(start, 10, 100, 2_000)).toBe("Estimating the time left…");
		// 10 files a minute, 90 left.
		expect(etaText(start, 10, 100, 60_000)).toBe("About 9 minutes left");
		expect(etaText(start, 90, 100, 60_000)).toBe("Less than a minute left");
		expect(etaText(start, 50, 100, 60_000)).toBe("About 1 minute left");
	});
});
