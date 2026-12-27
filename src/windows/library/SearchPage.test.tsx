// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
// The library's Search page end to end on the harness's mocked IPC and fixtures, keyboard first.
import { emit } from "@tauri-apps/api/event";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, type MockInstance, vi } from "vitest";
import { baseFixture } from "../../dev/fixtures/state";
import { installMockIpc } from "../../dev/mockIpc";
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

const cite = (chunkId: number) => ({
	kind: "citation",
	chunkId,
	before: 0,
	after: 0,
});
const commit = (source: object, masked = false, keep: string[] = []) => ({
	source,
	masked,
	keep,
});

const detail = () => screen.getByRole("region", { name: "Selected result" });
const field = () => screen.getByRole("combobox");

it("selects, shows versions, reads in context, and cites from the search field", async () => {
	const user = userEvent.setup();
	render(<MainWindow />);
	field().focus();
	await user.keyboard("budget");
	const options = await screen.findAllByRole("option", {}, { timeout: 2000 });
	const count = options.length;
	expect(within(detail()).getByRole("heading", { level: 2 }).textContent).toBe(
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
	expect(screen.queryByText("Last modified")).toBeNull();

	// ← hides the versions and hands the selection back to their row.
	await user.keyboard("{ArrowLeft}");
	expect(screen.getAllByRole("option")).toHaveLength(count);
	expect(field().getAttribute("aria-activedescendant")).toBe("hit-0");

	await user.keyboard("{Meta>}c{/Meta}");
	await waitFor(() => expect(calls("commit_copy")).toEqual([commit(cite(10))]));
	await user.keyboard("{Meta>}{Shift>}c{/Shift}{/Meta}");
	await waitFor(() =>
		expect(calls("commit_copy").at(-1)).toEqual(commit(cite(10), true)),
	);
	expect(calls("preview_copy")).toHaveLength(1);

	// Only actions that work are shown.
	expect(
		within(detail())
			.getAllByRole("button")
			.filter((b) => (b as HTMLButtonElement).disabled),
	).toEqual([]);
});

const rows = () => screen.getAllByRole("option");
const texts = () => rows().map((o) => o.textContent);
const heading = () =>
	within(detail()).getByRole("heading", { level: 2 }).textContent;

/** Types "budget", then sends its hits back in reverse as the deeper order. */
async function typeBudget(user: ReturnType<typeof userEvent.setup>) {
	render(<MainWindow />);
	field().focus();
	await user.keyboard("budget");
	await screen.findAllByRole("option", {}, { timeout: 2000 });
	const { searchId } = calls("search").at(-1) as { searchId: number };
	const hits = baseFixture().search("budget").hits;
	return (id = searchId, next = [...hits].reverse()) =>
		act(() => emit("search://reranked", { searchId: id, hits: next }));
}

it("takes a deeper order and stays on the hit being read", async () => {
	const user = userEvent.setup();
	const rerank = await typeBudget(user);
	const before = texts();
	const reading = heading();
	await rerank();
	expect(texts()).not.toEqual(before);
	expect(heading()).toBe(reading);
	expect(
		screen.getByText("Results updated. The selected result is the same."),
	).toBeTruthy();
});

it("ignores a deeper order once the query changed", async () => {
	const user = userEvent.setup();
	const rerank = await typeBudget(user);
	const before = texts();
	await user.keyboard("s");
	await rerank();
	expect(texts()).toEqual(before);
});

it("keeps the rows the user touched in place while the rest reorders", async () => {
	const user = userEvent.setup();
	const rerank = await typeBudget(user);
	// Opens the first row's versions, then marks and stays on a row below them.
	await user.keyboard("{ArrowRight}{ArrowDown}{ArrowDown}{ArrowDown}{Meta>}x{/Meta}");
	const before = texts();
	await rerank();
	const after = texts();
	expect(field().getAttribute("aria-activedescendant")).toBe("hit-3");
	expect(after[0]).toBe(before[0]);
	expect(after[1]).toBe(before[1]);
	expect(after[3]).toBe(before[3]);
	expect(after).not.toEqual(before);
	expect([...after].sort()).toEqual([...before].sort());
});

it("keeps a marked hit that the deeper order dropped", async () => {
	const user = userEvent.setup();
	const rerank = await typeBudget(user);
	await user.keyboard("{ArrowDown}{Meta>}x{/Meta}{ArrowUp}");
	const marked = rows()[1]?.textContent;
	const dropped = baseFixture()
		.search("budget")
		.hits.filter((h) => !marked?.includes(h.snippet.slice(0, 20)));
	await rerank(undefined, dropped);
	expect(rows()[1]?.textContent).toBe(marked);
	// Another sort lets the row go, but not the hit.
	await user.click(screen.getByRole("radio", { name: "Date" }));
	expect(texts()).toContain(marked);
});

it("sorts by date and keeps the selected hit", async () => {
	const user = userEvent.setup();
	render(<MainWindow />);
	field().focus();
	await user.keyboard("budget");
	await screen.findAllByRole("option", {}, { timeout: 2000 });
	await user.keyboard("{ArrowDown}");
	const picked = within(detail()).getByRole("heading", { level: 2 }).textContent;
	await user.click(screen.getByRole("radio", { name: "Date" }));
	expect(within(detail()).getByRole("heading", { level: 2 }).textContent).toBe(picked);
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

it("reaches a filter chip with Tab and removes it with Enter", async () => {
	const user = userEvent.setup();
	render(<MainWindow />);
	field().focus();
	await user.keyboard("budget type:pdf after:2026-01");
	const remove = await screen.findByRole(
		"button",
		{ name: "Remove filter After: 2026-01" },
		{ timeout: 2000 },
	);
	for (let i = 0; i < 20 && document.activeElement !== remove; i++) await user.tab();
	expect(document.activeElement).toBe(remove);
	await user.keyboard("{Enter}");
	expect(field()).toHaveProperty("value", "budget type:pdf");
	await waitFor(
		() =>
			expect(calls("search").at(-1)).toEqual(
				expect.objectContaining({ query: "budget type:pdf" }),
			),
		{ timeout: 2000 },
	);
	await waitFor(
		() =>
			expect(
				screen.queryByRole("button", { name: "Remove filter After: 2026-01" }),
			).toBeNull(),
		{ timeout: 2000 },
	);
	expect(screen.getByRole("button", { name: "Remove filter Type: pdf" })).toBeTruthy();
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

it("previews a copy with an email from the Copy button, and the menu copies masked", async () => {
	const f = baseFixture();
	const search = f.search;
	f.search = (q) => {
		const r = search(q);
		return {
			...r,
			hits: r.hits.map((h, i) =>
				i === 0
					? { ...h, snippet: `${h.snippet} Mail jane.doe@example.com.` }
					: h,
			),
		};
	};
	install(f);
	const user = userEvent.setup();
	render(<MainWindow />);
	field().focus();
	await user.keyboard("budget");
	await screen.findAllByRole("option", {}, { timeout: 2000 });

	field().focus();
	await user.keyboard("{Meta>}c{/Meta}");
	let preview = await screen.findByRole("region", { name: "Copy preview" });
	expect(preview.textContent).toContain("1 sensitive item (1 email)");
	await user.keyboard("{Escape}");
	await waitFor(() =>
		expect(screen.queryByRole("region", { name: "Copy preview" })).toBeNull(),
	);
	expect(calls("commit_copy")).toEqual([]);

	await user.click(
		within(detail()).getByRole("button", { name: "Copy Citation" }),
	);
	preview = await screen.findByRole("region", { name: "Copy preview" });
	await user.keyboard("{Enter}");
	await screen.findByText("1 personal detail masked");
	expect(calls("commit_copy")).toEqual([commit(cite(10), true)]);

	const { emit } = await import("@tauri-apps/api/event");
	await emit("menu://action", { kind: "copy_masked" });
	await waitFor(() => expect(calls("commit_copy")).toHaveLength(2));
	expect(calls("commit_copy").at(-1)).toEqual(commit(cite(10), true));
	await emit("menu://action", { kind: "copy_citation" });
	await screen.findByRole("region", { name: "Copy preview" });
	expect(calls("preview_copy")).toHaveLength(3);
});

it("a preview that arrives after the selection or the query changed stays away", async () => {
	const f = baseFixture();
	const search = f.search;
	f.search = (q) => {
		const r = search(q);
		return {
			...r,
			hits: r.hits.map((h) => ({
				...h,
				snippet: `${h.snippet} Mail jane.doe@example.com.`,
			})),
		};
	};
	install(f);
	// `preview_copy` answers 50 ms late, as a real `spawn_blocking` round trip can.
	const internals = (
		window as unknown as {
			__TAURI_INTERNALS__: { invoke(...a: unknown[]): unknown };
		}
	).__TAURI_INTERNALS__;
	const real = internals.invoke.bind(internals);
	internals.invoke = (...a: unknown[]) =>
		a[0] === "preview_copy"
			? new Promise((r) => setTimeout(() => r(real(...a)), 50))
			: real(...a);
	invoke = vi.spyOn(internals, "invoke");
	const settled = () => new Promise((r) => setTimeout(r, 120));
	const user = userEvent.setup();
	render(<MainWindow />);
	field().focus();
	await user.keyboard("budget");
	await screen.findAllByRole("option", {}, { timeout: 2000 });

	await user.keyboard("{Meta>}c{/Meta}{ArrowDown}");
	await settled();
	expect(screen.queryByRole("region", { name: "Copy preview" })).toBeNull();

	await user.keyboard("{Meta>}c{/Meta}x");
	await settled();
	expect(screen.queryByRole("region", { name: "Copy preview" })).toBeNull();
	await user.keyboard("{Enter}");
	expect(calls("commit_copy")).toEqual([]);
});

it("marks results with ⌘X or ⌘-click and exports them in list order", async () => {
	const user = userEvent.setup();
	render(<MainWindow />);
	field().focus();
	await user.keyboard("budget");
	const options = await screen.findAllByRole("option", {}, { timeout: 2000 });
	expect(screen.queryByRole("button", { name: /^Export \d/ })).toBeNull();

	await user.keyboard("{Meta>}x{/Meta}");
	await user.keyboard("{Meta>}");
	await user.click(options[2] as HTMLElement);
	await user.keyboard("{/Meta}");
	expect(screen.getAllByRole("option").map((o) => o.hasAttribute("data-marked")).slice(0, 3)).toEqual([true, false, true]);
	// ⌘-click marks; it does not select.
	expect(field().getAttribute("aria-activedescendant")).toBe("hit-0");
	await waitFor(() =>
		expect(calls("set_menu_context").at(-1)).toMatchObject({
			context: { section: "search", canExportPack: true },
		}),
	);

	await user.click(screen.getByRole("button", { name: "Export 2… ⇧⌘E" }));
	const sheet = await screen.findByRole("dialog", { name: "Export excerpts" });
	await within(sheet).findByRole("list", { name: "2 excerpts" });
	await user.click(within(sheet).getByRole("button", { name: "Export…" }));
	await waitFor(() => expect(calls("export_pack_markdown")).toHaveLength(1));
	const { request } = calls("export_pack_markdown")[0] as { request: { chunkIds: number[]; title: string } };
	// The top hit first, as listed.
	expect(request.chunkIds).toHaveLength(2);
	expect(request.chunkIds[0]).toBe(10);
	expect(request.title).toBe("budget");

	// ⌘X again unmarks, and a new query starts with no marks.
	await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
	field().focus();
	await user.keyboard("{Meta>}x{/Meta}");
	expect(screen.getByRole("button", { name: "Export 1… ⇧⌘E" })).toBeTruthy();
	await user.keyboard(" plan");
	await waitFor(() => expect(screen.queryByRole("button", { name: /^Export \d/ })).toBeNull());
});

it("keeps the banner up on Search and Ask while only scanned pages are left", async () => {
	const f = baseFixture();
	f.index.progress = { ...f.index.progress, queued: 0, running: 0, ocrPages: 143 };
	install(f);
	const user = userEvent.setup();
	render(<MainWindow />);
	field().focus();
	await user.keyboard("budget");
	await screen.findAllByRole("option", {}, { timeout: 2000 });
	const text = "Still reading scans, 143 pages left. Results may be incomplete.";
	expect(screen.getAllByText(text)).toHaveLength(1);
	await user.click(screen.getByText("Ask", { selector: "nav *" }));
	await screen.findByRole("heading", { level: 1, name: "Ask" });
	expect(screen.getByText(text)).toBeTruthy();

	await act(() => emit("index://progress", { ...f.index.progress, ocrPages: 0 }));
	expect(screen.queryByText(text)).toBeNull();
});
