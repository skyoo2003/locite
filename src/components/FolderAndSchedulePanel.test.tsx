// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later

import { emit } from "@tauri-apps/api/event";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, type MockInstance, vi } from "vitest";
import { APP_NAME } from "../brand";
import { baseFixture } from "../dev/fixtures/state";
import { installMockIpc } from "../dev/mockIpc";
import { t } from "../lib/i18n";
import { FolderAndSchedulePanel } from "./FolderAndSchedulePanel";

it("lists each folder from list_folders with its counts, and marks unavailable ones", async () => {
	const fixture = baseFixture();
	installMockIpc("settings", fixture);
	const logs = (["log", "info", "warn", "error"] as const).map((m) =>
		vi.spyOn(console, m),
	);
	render(<FolderAndSchedulePanel />);

	await screen.findByText("Archive", { selector: "strong" });
	for (const f of fixture.folders) {
		const label = screen.getByText(f.label, { selector: "strong" });
		const row = label.parentElement as HTMLElement;
		expect(row.textContent).toContain(`${f.failed} failed`);
		expect(row.textContent?.includes("(unavailable)")).toBe(
			f.status === "unavailable",
		);
	}
	const paths = fixture.folders.map((f) => f.path);
	for (const [msg] of logs.flatMap((l) => l.mock.calls))
		expect(paths.some((p) => String(msg).includes(p))).toBe(false);
});

it("Add Folder shows the broad path warning when add_watched_folder returns it", async () => {
	const fixture = baseFixture();
	fixture.addResult = {
		folder: {
			id: 99,
			path: "/demo/wide",
			label: "Wide",
			status: "active",
			enabled: true,
			documents: 0,
			failed: 0,
			skipped: 0,
			indexDatasets: false,
		},
		warning: "broad_path",
		files: 1,
	};
	installMockIpc("settings", fixture);
	render(<FolderAndSchedulePanel />);

	await userEvent.click(
		await screen.findByRole("button", { name: "Add Folder…" }),
	);

	await screen.findByText(t("folders.broadPath"));
	await screen.findByText("Wide", { selector: "strong" });
});

it.each([
	["folder_overlap", t("folders.error.overlap")],
	["folder_unreadable", t("folders.error.unreadable", { app: APP_NAME })],
] as const)("Add Folder explains %s", async (code, message) => {
	const fixture = baseFixture();
	fixture.fail.add_watched_folder = code;
	installMockIpc("settings", fixture);
	render(<FolderAndSchedulePanel />);

	await userEvent.click(
		await screen.findByRole("button", { name: "Add Folder…" }),
	);

	await screen.findByText(message);
});

it("Remove asks first, then drops the folder through remove_watched_folder", async () => {
	const fixture = baseFixture();
	installMockIpc("settings", fixture);
	const [first] = fixture.folders;
	if (!first) throw new Error("the fixture has no folders");
	render(<FolderAndSchedulePanel />);

	await userEvent.click(
		await screen.findByRole("button", { name: `Remove ${first.label}` }),
	);
	await screen.findByText(
		`Remove ${first.label} from the index? Files on disk stay. Favorites in this folder are deleted.`,
	);
	expect(fixture.folders.some((f) => f.id === first.id)).toBe(true);
	await userEvent.click(screen.getByRole("button", { name: "Remove" }));

	await waitFor(() =>
		expect(screen.queryByText(first.label, { selector: "strong" })).toBeNull(),
	);
	expect(fixture.folders.some((f) => f.id === first.id)).toBe(false);
});

it("shows the progress from get_index_status, follows index://progress, and stops on unmount", async () => {
	const fixture = baseFixture();
	fixture.index = {
		indexing: true,
		progress: {
			queued: 3,
			running: 1,
			done: 5,
			failed: 2,
			ocrPages: 0,
			ocrFailed: 0,
			paused: false,
			phase: "reading",
		},
	};
	installMockIpc("settings", fixture);
	const invoke: MockInstance = vi.spyOn(
		(window as unknown as { __TAURI_INTERNALS__: { invoke(): unknown } })
			.__TAURI_INTERNALS__,
		"invoke",
	);
	const { unmount } = render(<FolderAndSchedulePanel />);

	await screen.findByText("Indexing: 4 left, 5 done, 2 failed.");

	await act(() =>
		emit("index://progress", { ...fixture.index.progress, paused: true }),
	);
	await screen.findByText("Indexing paused.");

	const pages = { ...fixture.index.progress, queued: 0, running: 0, ocrPages: 143 };
	await act(() => emit("index://progress", pages));
	await screen.findByText("Reading scans, 143 pages left.");
	await act(() => emit("index://progress", { ...pages, paused: true }));
	await screen.findByText("Paused, 143 pages left to read in scans.");

	unmount();
	// unlisten resolves a tick after unmount.
	await new Promise((r) => setTimeout(r, 10));
	const before = invoke.mock.calls.length;
	await act(() => emit("index://progress", fixture.index.progress));
	await new Promise((r) => setTimeout(r, 10));
	expect(invoke.mock.calls.slice(before).map(([c]) => c)).not.toContain(
		"list_folders",
	);
});

it("re-reads the folders when another window changes them", async () => {
	const fixture = baseFixture();
	installMockIpc("settings", fixture);
	render(<FolderAndSchedulePanel />);
	await screen.findByText("Archive", { selector: "strong" });

	// The library window removed it; this one only hears the event.
	fixture.folders = fixture.folders.filter((f) => f.label !== "Archive");
	await act(() => emit("folders://changed"));

	await waitFor(() =>
		expect(screen.queryByText("Archive", { selector: "strong" })).toBeNull(),
	);
});
