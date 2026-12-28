// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
import { act, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import type { IndexProgress } from "../../ipc/IndexProgress";
import type { IndexStatus } from "../../ipc/IndexStatus";
import { footerText, IndexFooter } from "./IndexFooter";

const status = (p: Partial<IndexProgress>): IndexStatus => ({
	indexing: true,
	progress: {
		queued: 0,
		running: 0,
		done: 5,
		failed: 0,
		ocrPages: 0,
		paused: false,
		phase: null,
		...p,
	},
});

afterEach(() => vi.useRealTimers());

it("says that scanned pages are left once every file is done", () => {
	expect(footerText(status({ queued: 3, ocrPages: 143 })).label).toBe("Indexing 5/8");
	expect(footerText(status({ ocrPages: 143 }))).toEqual({
		label: "Reading scans, 143 pages left",
		fraction: undefined,
	});
	expect(footerText(status({ ocrPages: 1, paused: true }))).toEqual({
		label: "Paused, 1 page left",
		fraction: 0,
	});
	expect(footerText(status({}))).toEqual({ label: "Up to date", fraction: 1 });
});

it("announces the pages left every 10 seconds at most, and the end", () => {
	vi.useFakeTimers();
	const { rerender } = render(<IndexFooter status={status({ ocrPages: 9 })} />);
	const said = () => screen.getByRole("status").textContent;
	rerender(<IndexFooter status={status({ ocrPages: 8 })} />);
	expect(said()).toBe("Reading scans, 8 pages left");
	rerender(<IndexFooter status={status({ ocrPages: 7 })} />);
	rerender(<IndexFooter status={status({})} />);
	expect(said()).toBe("Reading scans, 8 pages left");
	act(() => vi.advanceTimersByTime(10_000));
	expect(said()).toBe("Up to date");
});
