// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
// The library's Search page end to end on the harness's mocked IPC and fixtures, keyboard first.
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, type MockInstance, vi } from "vitest";
import { baseFixture } from "../dev/fixtures/state";
import { installMockIpc } from "../dev/mockIpc";
import { MainWindow } from "./MainWindow";

let invoke: MockInstance;
const calls = (cmd: string) =>
	invoke.mock.calls.filter(([c]) => c === cmd).map(([, args]) => args);

const install = (f = baseFixture()) => {
	installMockIpc("main", f);
	const internals = (window as unknown as { __TAURI_INTERNALS__: { invoke(): unknown } })
		.__TAURI_INTERNALS__;
	invoke = vi.spyOn(internals, "invoke");
};
beforeEach(() => install());

const detail = () => screen.getByRole("region", { name: "Selected result" });
const field = () => screen.getByRole("combobox");

it("selects, shows versions, reads in context, and cites from the search field", async () => {
	const user = userEvent.setup();
	render(<MainWindow />);
	field().focus();
	await user.keyboard("budget");
	const options = await screen.findAllByRole("option", {}, { timeout: 2000 });
	const count = options.length;
	expect(within(detail()).getByRole("heading").textContent).toBe(
		"2026 budget plan.pdf",
	);
	expect(options[0]?.textContent).toContain("Versions1");
	await waitFor(() =>
		expect(calls("expand_context")).toContainEqual({
			chunkId: 10,
			before: 1,
			after: 1,
		}),
	);

	await user.keyboard("{ArrowRight}");
	expect(screen.getAllByRole("option")).toHaveLength(count + 1);
	await user.keyboard("{ArrowDown}");
	expect(field().getAttribute("aria-activedescendant")).toBe("hit-1");
	expect(detail().textContent).toContain("Work/Planning/Drafts");

	// ← hides the versions and hands the selection back to their row.
	await user.keyboard("{ArrowLeft}");
	expect(screen.getAllByRole("option")).toHaveLength(count);
	expect(field().getAttribute("aria-activedescendant")).toBe("hit-0");

	await user.keyboard("{Meta>}c{/Meta}");
	await waitFor(() => expect(calls("copy_citation")).toEqual([{ chunkId: 10 }]));
	await user.keyboard("{Meta>}{Shift>}c{/Shift}{/Meta}");
	expect(calls("copy_citation")).toHaveLength(1);

	// Only actions that work are shown.
	expect(
		within(detail())
			.getAllByRole("button")
			.filter((b) => (b as HTMLButtonElement).disabled),
	).toEqual([]);
});

it("sorts by date and keeps the selected hit", async () => {
	const user = userEvent.setup();
	render(<MainWindow />);
	field().focus();
	await user.keyboard("budget");
	await screen.findAllByRole("option", {}, { timeout: 2000 });
	await user.keyboard("{ArrowDown}");
	const picked = within(detail()).getByRole("heading").textContent;
	await user.click(screen.getByRole("radio", { name: "Date" }));
	expect(within(detail()).getByRole("heading").textContent).toBe(picked);
	const dates = screen
		.getAllByRole("option")
		.map((o) => Date.parse(o.querySelector(".hit-date")?.textContent ?? ""));
	expect(dates).toEqual([...dates].sort((a, b) => b - a));

	// Hiding versions under a row that is not first hands the selection to that row.
	const rows = screen.getAllByRole("option");
	const at = rows.findIndex((o) => o.textContent?.includes("Versions"));
	expect(at).toBeGreaterThan(0);
	field().focus();
	await user.keyboard("{ArrowUp}".repeat(rows.length));
	await user.keyboard("{ArrowDown}".repeat(at));
	await user.keyboard("{ArrowRight}{ArrowDown}{ArrowLeft}");
	expect(field().getAttribute("aria-activedescendant")).toBe(`hit-${at}`);
});

it("removes one filter chip or all of them from the query", async () => {
	const user = userEvent.setup();
	render(<MainWindow />);
	field().focus();
	await user.keyboard("budget type:pdf after:2026-01");
	const remove = await screen.findByRole(
		"button",
		{ name: "Remove filter Type: pdf" },
		{ timeout: 2000 },
	);
	await user.click(remove);
	expect(field()).toHaveProperty("value", "budget after:2026-01");
	expect(field()).toHaveProperty("ownerDocument.activeElement", field());
	await user.click(
		await screen.findByRole("button", { name: "Clear All" }, { timeout: 2000 }),
	);
	expect(field()).toHaveProperty("value", "budget");
	await waitFor(() => expect(screen.queryByRole("button", { name: "Clear All" })).toBeNull(), {
		timeout: 2000,
	});
});

it("invites adding a folder on first run, and only then", async () => {
	const f = baseFixture();
	f.folders = [];
	install(f);
	const user = userEvent.setup();
	const { unmount } = render(<MainWindow />);
	const main = screen.getByRole("main");
	await user.click(
		await within(main).findByRole("button", { name: "Add Folder…" }),
	);
	expect(calls("add_watched_folder")).toHaveLength(1);
	unmount();

	install();
	render(<MainWindow />);
	await screen.findByText("Search your folders");
	expect(
		within(screen.getByRole("main")).queryByRole("button", { name: "Add Folder…" }),
	).toBeNull();
});
