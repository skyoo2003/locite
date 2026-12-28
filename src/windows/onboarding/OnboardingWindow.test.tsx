// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
// A fresh install, launch to first result, through the onboarding window alone, on the harness's
// mocked IPC: no folders, no model, Air-Gap on.
import { emit } from "@tauri-apps/api/event";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, type MockInstance, vi } from "vitest";
import { baseFixture, models } from "../../dev/fixtures/state";
import { type Fixture, installMockIpc } from "../../dev/mockIpc";
import { OnboardingWindow } from "./OnboardingWindow";

let invoke: MockInstance;
let f: Fixture;
const calls = (cmd: string) =>
	invoke.mock.calls.filter(([c]) => c === cmd).map(([, args]) => args);

beforeEach(() => {
	f = baseFixture();
	const work = f.folders[0];
	if (!work) throw new Error("fixture has no folder");
	f.folders = [];
	f.models = models(false);
	f.index = {
		indexing: false,
		progress: {
			queued: 0,
			running: 0,
			done: 0,
			failed: 0,
			ocrPages: 0,
			ocrFailed: 0,
			paused: false,
			phase: null,
		},
	};
	f.settings.onboarding = "welcome";
	f.addResult = {
		folder: { ...work, documents: 0 },
		warning: null,
		files: 4210,
	};
	installMockIpc("onboarding", f);
	const internals = (
		window as unknown as { __TAURI_INTERNALS__: { invoke(): unknown } }
	).__TAURI_INTERNALS__;
	invoke = vi.spyOn(internals, "invoke");
});

it("goes from launch to a first result", async () => {
	const user = userEvent.setup();
	render(<OnboardingWindow />);

	await screen.findByText("Nothing leaves your Mac.");
	expect(screen.getByText("Step 1 of 4")).toBeTruthy();
	await user.click(screen.getByRole("button", { name: "Continue" }));

	await user.click(
		await screen.findByRole("button", { name: "Choose Folder…" }),
	);
	await screen.findByText("About 4,210 files to index.");
	await user.click(screen.getByRole("button", { name: "Continue" }));

	// Air-Gap is on, so the download asks first, and only the confirmed call may turn it off.
	await user.click(await screen.findByRole("button", { name: /^Download/ }));
	expect(calls("download_model")).toEqual([]);
	await user.click(
		await screen.findByRole("button", { name: "Turn Off and Download" }),
	);
	await screen.findByText("Air-Gap is on again.");
	expect(calls("download_model")).toEqual([
		{ id: "multilingual-e5-small" },
	]);
	expect(calls("set_air_gap")).toEqual([]);
	await user.click(screen.getByRole("button", { name: "Continue" }));

	await user.type(await screen.findByRole("searchbox"), "budget");
	const hits = await screen.findAllByRole("option", {}, { timeout: 2000 });
	expect(hits.length).toBeGreaterThan(0);

	await user.click(screen.getByRole("button", { name: "Start Searching" }));
	await waitFor(() =>
		expect(calls("set_onboarding")).toEqual([
			{ step: "folder" },
			{ step: "model" },
			{ step: "try" },
			{ step: "done" },
		]),
	);
});

it("cancelling the Air-Gap question downloads nothing", async () => {
	f.settings.onboarding = "model";
	const user = userEvent.setup();
	render(<OnboardingWindow />);
	await user.click(await screen.findByRole("button", { name: /^Download/ }));
	await user.click(await screen.findByRole("button", { name: "Cancel" }));
	expect(calls("download_model")).toEqual([]);
	expect(f.settings.airGap).toBe(true);
});

it("every step can be skipped", async () => {
	const user = userEvent.setup();
	render(<OnboardingWindow />);
	await user.click(await screen.findByRole("button", { name: "Continue" }));
	for (const n of [2, 3]) {
		await screen.findByText(`Step ${n} of 4`);
		await user.click(screen.getByRole("button", { name: "Skip" }));
	}
	await screen.findByText("Step 4 of 4");
	await user.click(screen.getByRole("button", { name: "Start Searching" }));
	await waitFor(() => expect(f.settings.onboarding).toBe("done"));
	expect(calls("add_watched_folder")).toEqual([]);
	expect(calls("download_model")).toEqual([]);
});

it("says that scans are still being read once every file is in", async () => {
	f.settings.onboarding = "try";
	f.index = {
		indexing: true,
		progress: { ...f.index.progress, done: 5, ocrPages: 143 },
	};
	installMockIpc("onboarding", f);
	render(<OnboardingWindow />);
	await screen.findByText("Reading scans, 143 pages left.");
	await act(() => emit("index://progress", { ...f.index.progress, ocrPages: 0 }));
	expect(screen.queryByText("0")).toBeNull();
	expect(screen.queryByText(/pages left|Up to date/)).toBeNull();
});
