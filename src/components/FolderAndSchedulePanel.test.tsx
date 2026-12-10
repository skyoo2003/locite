// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";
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
		`Remove ${first.label} from the index? Files on disk stay.`,
	);
	expect(fixture.folders.some((f) => f.id === first.id)).toBe(true);
	await userEvent.click(screen.getByRole("button", { name: "Remove" }));

	await waitFor(() =>
		expect(screen.queryByText(first.label, { selector: "strong" })).toBeNull(),
	);
	expect(fixture.folders.some((f) => f.id === first.id)).toBe(false);
});
