// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
// "Opened before from this search" above the Search page's results, on the harness's mocked IPC.
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, type MockInstance, vi } from "vitest";
import { baseFixture } from "../../dev/fixtures/state";
import { installMockIpc } from "../../dev/mockIpc";
import type { RecentDoc } from "../../ipc/RecentDoc";
import { MainWindow } from "./MainWindow";

const doc = (docId: number): RecentDoc => ({
	docId,
	chunkId: docId * 10,
	fileName: `Doc ${docId}.pdf`,
	folderLabel: "Work",
	openedAt: 1_780_000_000 - docId,
	changedSince: false,
});

let invoke: MockInstance;
const calls = (cmd: string) =>
	invoke.mock.calls.filter(([c]) => c === cmd).map(([, args]) => args);
const TITLE = "Opened before from this search";
const list = () => screen.queryByRole("region", { name: TITLE });
const names = () =>
	[...(list()?.querySelectorAll(".doc-list-name") ?? [])].map((e) => e.textContent);
const field = () => screen.getByRole("combobox");
const hits = () => screen.findAllByRole("option", {}, { timeout: 2000 });

let fixture = baseFixture();
beforeEach(() => {
	fixture = baseFixture();
	fixture.settings.queryHistory = true;
	fixture.openedBefore = [doc(101), doc(102)];
	installMockIpc("main", fixture);
	const internals = (
		window as unknown as { __TAURI_INTERNALS__: { invoke(): unknown } }
	).__TAURI_INTERNALS__;
	invoke = vi.spyOn(internals, "invoke");
});

const search = async (user: ReturnType<typeof userEvent.setup>, text: string) => {
	field().focus();
	await user.keyboard(text);
};

it("lists the documents above the results, and leaves the results, selection, and keys alone", async () => {
	const user = userEvent.setup();
	fixture.settings.queryHistory = false;
	const { unmount } = render(<MainWindow />);
	await search(user, "budget");
	const without = (await hits()).map((o) => o.textContent);
	expect(list()).toBeNull();
	unmount();

	fixture.settings.queryHistory = true;
	render(<MainWindow />);
	await search(user, "budget");
	expect((await hits()).map((o) => o.textContent)).toEqual(without);
	// In the same render as the results.
	expect(names()).toEqual(["Doc 101.pdf", "Doc 102.pdf"]);
	expect(within(screen.getByRole("listbox")).queryByText("Doc 101.pdf")).toBeNull();
	expect(document.activeElement).toBe(field());
	expect(field().getAttribute("aria-activedescendant")).toBe("hit-0");
	await user.keyboard("{ArrowDown}");
	expect(field().getAttribute("aria-activedescendant")).toBe("hit-1");
	expect(screen.getByRole("option", { selected: true }).id).toBe("hit-1");
	await user.click(screen.getByRole("button", { name: /Doc 102\.pdf/ }));
	expect(calls("open_source")).toEqual([
		{ chunkId: 1020, mode: "in_app", terms: [], query: "budget" },
	]);
});

it("shows with no results too, and not when there is nothing to list", async () => {
	const user = userEvent.setup();
	render(<MainWindow />);
	await search(user, "zebra crossing");
	await screen.findByText("No results", { exact: false }, { timeout: 2000 });
	expect(list()).toBeTruthy();
	fixture.openedBefore = [];
	await user.clear(field());
	expect(list()).toBeNull();
	await search(user, "budget");
	await hits();
	expect(list()).toBeNull();
});

it("a list that cannot be read never holds back the results", async () => {
	fixture.fail.opened_before = "internal";
	const user = userEvent.setup();
	render(<MainWindow />);
	await search(user, "budget");
	await hits();
	expect(list()).toBeNull();
	expect(screen.queryByRole("alert")).toBeNull();
});

it("opens a hit with the search that listed it, not newer text in the field", async () => {
	const user = userEvent.setup();
	render(<MainWindow />);
	await search(user, "budget");
	await hits();
	const searched = calls("search").length;
	await user.keyboard("s{Enter}");
	expect(calls("search")).toHaveLength(searched);
	expect(calls("open_source")).toEqual([
		expect.objectContaining({ query: "budget" }),
	]);
});

it("drops a late reply for an older search", async () => {
	const user = userEvent.setup();
	const replies: Record<string, (d: RecentDoc[]) => void> = {};
	const internals = (
		window as unknown as {
			__TAURI_INTERNALS__: { invoke(cmd: string, args: unknown): Promise<unknown> };
		}
	).__TAURI_INTERNALS__;
	invoke.mockRestore();
	const mocked = internals.invoke.bind(internals);
	vi.spyOn(internals, "invoke").mockImplementation((cmd, args) =>
		cmd === "opened_before"
			? new Promise((r) => {
					replies[(args as { query: string }).query] = r;
				})
			: mocked(cmd, args),
	);
	render(<MainWindow />);
	await search(user, "budget");
	await waitFor(() => expect(replies.budget).toBeTruthy(), { timeout: 2000 });
	await user.keyboard(" plan");
	await waitFor(() => expect(replies["budget plan"]).toBeTruthy(), {
		timeout: 2000,
	});
	await act(async () => replies["budget plan"]?.([doc(102)]));
	await waitFor(() => expect(names()).toEqual(["Doc 102.pdf"]));
	await act(async () => replies.budget?.([doc(101)]));
	expect(names()).toEqual(["Doc 102.pdf"]);
});

it("on focus it drops what was cleared, and adds nothing until the next search", async () => {
	const user = userEvent.setup();
	render(<MainWindow />);
	await search(user, "budget");
	await hits();
	fixture.openedBefore = [doc(103), doc(102)];
	act(() => void window.dispatchEvent(new Event("focus")));
	await waitFor(() => expect(names()).toEqual(["Doc 102.pdf"]));
	fixture.openedBefore = [];
	act(() => void window.dispatchEvent(new Event("focus")));
	await waitFor(() => expect(list()).toBeNull());
	expect(await hits()).not.toHaveLength(0);
});
