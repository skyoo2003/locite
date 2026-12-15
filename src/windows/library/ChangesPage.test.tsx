// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
// The Changes page on the harness's mocked IPC: the period list, a snapshot, and opening a file.
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, type MockInstance, vi } from "vitest";
import { baseFixture } from "../../dev/fixtures/state";
import { installMockIpc } from "../../dev/mockIpc";
import { ChangesPage, sinceOf } from "./ChangesPage";

let invoke: MockInstance;
const calls = (cmd: string) =>
	invoke.mock.calls.filter(([c]) => c === cmd).map(([, args]) => args);

let fixture = baseFixture();
beforeEach(() => {
	fixture = baseFixture();
	installMockIpc("main", fixture);
	const internals = (window as unknown as { __TAURI_INTERNALS__: { invoke(): unknown } })
		.__TAURI_INTERNALS__;
	invoke = vi.spyOn(internals, "invoke");
});

const rows = () => screen.getAllByRole("option");

it("lists the past week's changes, a deleted file without its name", async () => {
	render(<ChangesPage folders={fixture.folders} />);
	await waitFor(() => expect(rows()).toHaveLength(4));
	expect(screen.getByText("1 new · 1 changed · 1 renamed · 1 deleted")).toBeTruthy();
	expect(screen.getByText("A deleted file. Its name is not kept.")).toBeTruthy();
	const [args] = calls("changes_since") as [{ since: number; folderId: null }];
	expect(Math.floor(Date.now() / 1000) - args.since).toBeGreaterThanOrEqual(7 * 86_400);
	expect(args.folderId).toBeNull();
});

it("opens a changed file with Return", async () => {
	const user = userEvent.setup();
	render(<ChangesPage folders={fixture.folders} />);
	await waitFor(() => expect(rows()).toHaveLength(4));
	rows()[0]?.focus();
	await user.keyboard("{ArrowDown}{ArrowUp}{Enter}");
	expect(calls("open_source")).toEqual([
		{ chunkId: fixture.changes[0]?.chunkId, mode: "in_app" },
	]);
});

it("marks this point, refuses quotes, and then lists changes since the snapshot", async () => {
	const user = userEvent.setup();
	render(<ChangesPage folders={fixture.folders} />);
	await user.click(await screen.findByRole("button", { name: "Mark This Point…" }));
	const name = screen.getByRole("textbox", { name: "Snapshot name" });
	await user.clear(name);
	await user.type(name, 'Q4 "draft"{Enter}');
	expect(await screen.findByText("Use a name of up to 80 characters without quotes.")).toBeTruthy();
	await user.clear(name);
	await user.type(name, "Before trip{Enter}");
	expect(calls("mark_snapshot").at(-1)).toEqual({ name: "Before trip" });
	await screen.findByText("Nothing changed in this period.");
	expect(screen.queryByRole("textbox")).toBeNull();
	const since = (calls("changes_since").at(-1) as { since: number }).since;
	expect(since).toBe(fixture.snapshots[0]?.createdAt);
});

it("resolves a period to a moment", () => {
	const snaps = [{ id: 3, name: "x", createdAt: 500 }];
	expect(sinceOf("d7", snaps, 1_000_000)).toBe(1_000_000 - 7 * 86_400);
	expect(sinceOf("s3", snaps, 1_000_000)).toBe(500);
});
