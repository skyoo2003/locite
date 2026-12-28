// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import type { IndexProgress } from "../../ipc/IndexProgress";
import type { IndexStatus } from "../../ipc/IndexStatus";
import { baseFixture } from "../../dev/fixtures/state";
import { installMockIpc } from "../../dev/mockIpc";
import { footerText, IndexFooter } from "./IndexFooter";

const status = (p: Partial<IndexProgress>): IndexStatus => ({
	indexing: true,
	progress: {
		queued: 0,
		running: 0,
		done: 5,
		failed: 0,
		ocrPages: 0,
		ocrFailed: 0,
		paused: false,
		phase: null,
		...p,
	},
});

afterEach(() => vi.useRealTimers());

it("says that scanned pages are left once every file is done", () => {
	expect(footerText(status({ queued: 3, ocrPages: 143 })).label).toBe("Indexing 5/8");
	expect(footerText(status({ ocrPages: 143 }))).toEqual({
		label: "143 scan pages left",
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
	expect(said()).toBe("8 scan pages left");
	rerender(<IndexFooter status={status({ ocrPages: 7 })} />);
	rerender(<IndexFooter status={status({})} />);
	expect(said()).toBe("8 scan pages left");
	act(() => vi.advanceTimersByTime(10_000));
	expect(said()).toBe("Up to date");
});

it("says which pages could not be read, and tries them again", async () => {
	expect(footerText(status({ ocrPages: 2, ocrFailed: 3 })).label).toBe("2 scan pages left");
	const failed = status({ ocrFailed: 3 });
	expect(footerText(failed)).toEqual({ label: "3 scan pages not read", fraction: 0 });
	installMockIpc("main", baseFixture());
	const internals = (window as unknown as { __TAURI_INTERNALS__: { invoke: () => unknown } })
		.__TAURI_INTERNALS__;
	const invoke = vi.spyOn(internals, "invoke");
	render(<IndexFooter status={failed} />);
	fireEvent.click(screen.getByRole("button", { name: /3 scan pages not read/ }));
	fireEvent.click(await screen.findByRole("button", { name: "Try Again" }));
	expect(invoke.mock.calls.flat()).toContain("retry_scans");
});
