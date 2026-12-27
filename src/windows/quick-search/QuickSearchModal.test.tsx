// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
// The panel end to end, keyboard only, on the harness's mocked IPC and fixtures.
import { emit } from "@tauri-apps/api/event";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, type MockInstance, vi } from "vitest";
import { baseFixture, llm } from "../../dev/fixtures/state";
import { installMockIpc } from "../../dev/mockIpc";
import type { SearchHit } from "../../ipc/SearchHit";
import { QuickSearchModal } from "./QuickSearchModal";

let invoke: MockInstance;
const calls = (cmd: string) =>
	invoke.mock.calls.filter(([c]) => c === cmd).map(([, args]) => args);

const cite = (chunkId: number, context = 0) => ({
	kind: "citation",
	chunkId,
	before: context,
	after: context,
});
const commit = (source: object, masked = false, keep: string[] = []) => ({
	source,
	masked,
	keep,
});

beforeEach(() => {
	installMockIpc("quick-search", baseFixture());
	const internals = (
		window as unknown as { __TAURI_INTERNALS__: { invoke(): unknown } }
	).__TAURI_INTERNALS__;
	invoke = vi.spyOn(internals, "invoke");
});

it("searches, moves, previews, cites, and opens without a mouse", async () => {
	const user = userEvent.setup();
	render(<QuickSearchModal />);
	const field = screen.getByRole("combobox");
	expect(field).toHaveProperty("ownerDocument.activeElement", field);
	expect(screen.queryByRole("listbox")).toBeNull();

	await user.keyboard("budget");
	const options = await screen.findAllByRole("option", {}, { timeout: 2000 });
	expect(options).toHaveLength(10);
	expect(field.getAttribute("aria-activedescendant")).toBe("hit-0");

	await user.keyboard("{ArrowDown}");
	expect(field.getAttribute("aria-activedescendant")).toBe("hit-1");
	const second = options[1]?.textContent ?? "";

	await user.keyboard("{ArrowRight}");
	const preview = await screen.findByRole("complementary", { name: "Preview" });
	await waitFor(() =>
		expect(preview.textContent).toContain("The section opens"),
	);
	expect(second).toContain(
		preview.querySelector(".source-chip-label")?.textContent,
	);
	await user.keyboard("{ArrowLeft}");
	expect(screen.queryByRole("complementary")).toBeNull();

	await user.keyboard("{Meta>}c{/Meta}");
	await screen.findByText("Citation copied");
	// Nothing sensitive in it, so no preview.
	expect(calls("commit_copy")).toEqual([commit(cite(30))]);
	await user.keyboard("{Shift>}{Meta>}c{/Meta}{/Shift}");
	await waitFor(() =>
		expect(calls("commit_copy").at(-1)).toEqual(commit(cite(30), true)),
	);
	expect(calls("preview_copy")).toHaveLength(1);

	await user.keyboard("{Enter}");
	await waitFor(() => expect(calls("hide_window")).toHaveLength(1));
	expect(calls("open_source")).toEqual([
		{ chunkId: 30, mode: "in_app", terms: ["budget"], query: "budget" },
	]);
	expect((field as HTMLInputElement).value).toBe("");
});

const chunkIds = (hits: SearchHit[]) => hits.map((h) => h.chunkId);
const names = () =>
	screen.getAllByRole("option").map((o) => o.querySelector(".hit-name")?.textContent);
const selectedRow = () => screen.getByRole("option", { selected: true });

/** Types "budget" and returns its hits and the number this window gave the search. */
async function typeBudget(user: ReturnType<typeof userEvent.setup>) {
	await user.keyboard("budget");
	await screen.findAllByRole("option", {}, { timeout: 2000 });
	const { searchId } = calls("search").at(-1) as { searchId: number };
	return { hits: baseFixture().search("budget").hits, searchId };
}
const rerank = (searchId: number, hits: SearchHit[]) =>
	act(() => emit("search://reranked", { searchId, hits }));

it("takes a deeper order without moving off the hit the selection is on", async () => {
	const user = userEvent.setup();
	render(<QuickSearchModal />);
	const { hits, searchId } = await typeBudget(user);
	const before = names();
	const first = selectedRow().textContent;
	expect(new Set(chunkIds(hits)).size).toBe(hits.length);

	await rerank(searchId, [...hits].reverse());
	expect(names()).toEqual([...before].reverse());
	expect(selectedRow().textContent).toBe(first);
	expect(screen.getByRole("combobox").getAttribute("aria-activedescendant")).toBe(
		`hit-${hits.length - 1}`,
	);
	expect(
		screen.getByText("Results updated. The selected result is the same."),
	).toBeTruthy();
	await user.keyboard("{Enter}");
	await waitFor(() =>
		expect(calls("open_source")).toEqual([
			expect.objectContaining({ chunkId: hits[0]?.chunkId }),
		]),
	);
});

it("keeps the row under a selection the user moved, and fills in around it", async () => {
	const user = userEvent.setup();
	render(<QuickSearchModal />);
	const { hits, searchId } = await typeBudget(user);
	await user.keyboard("{ArrowDown}{ArrowDown}");
	const before = names();
	const held = selectedRow();
	const text = held.textContent;

	await rerank(searchId, [...hits].reverse());
	expect(selectedRow().id).toBe("hit-2");
	expect(selectedRow().textContent).toBe(text);
	const others = before.filter((_, i) => i !== 2).reverse();
	expect(names()).toEqual([...others.slice(0, 2), before[2], ...others.slice(2)]);
});

it("ignores a deeper order for an older search or a query that changed since", async () => {
	const user = userEvent.setup();
	render(<QuickSearchModal />);
	const { hits, searchId } = await typeBudget(user);
	const before = names();
	await rerank(searchId - 1, [...hits].reverse());
	expect(names()).toEqual(before);

	// One more key: the next search has not started, and the old order is already stale.
	expect(calls("cancel_rerank")).toEqual([]);
	await user.keyboard("s");
	expect(calls("cancel_rerank")).toHaveLength(1);
	await rerank(searchId, [...hits].reverse());
	expect(names()).toEqual(before);
	expect(screen.queryByText(/^Results updated/)).toBeNull();
});

it("leaves an answer's cards in the order its citations point at", async () => {
	const f = baseFixture();
	f.models = [...f.models.filter((m) => m.kind !== "llm"), llm(true)];
	installMockIpc("quick-search", f);
	invoke = vi.spyOn(
		(window as unknown as { __TAURI_INTERNALS__: { invoke(): unknown } })
			.__TAURI_INTERNALS__,
		"invoke",
	);
	const user = userEvent.setup();
	render(<QuickSearchModal />);
	const { hits, searchId } = await typeBudget(user);
	await user.keyboard("{Tab}{Enter}");
	await waitFor(() => expect(calls("ask")).toHaveLength(1));
	await screen.findByRole("button", { name: /Copy/ });
	const before = names();
	await rerank(searchId, [...hits].reverse());
	expect(names()).toEqual(before);
});

it("follows the open method from Settings, and ⌥Return opens the other way", async () => {
	const f = baseFixture();
	f.settings.openMethod = "app";
	installMockIpc("quick-search", f);
	invoke = vi.spyOn(
		(window as unknown as { __TAURI_INTERNALS__: { invoke(): unknown } })
			.__TAURI_INTERNALS__,
		"invoke",
	);
	const user = userEvent.setup();
	render(<QuickSearchModal />);
	await waitFor(() => expect(calls("get_open_method")).toHaveLength(1));
	await user.keyboard("budget");
	await screen.findAllByRole("option", {}, { timeout: 2000 });
	await user.keyboard("{Enter}");
	await waitFor(() => expect(calls("hide_window")).toHaveLength(1));
	await user.keyboard("budget");
	await screen.findAllByRole("option", {}, { timeout: 2000 });
	await user.keyboard("{Alt>}{Enter}{/Alt}");
	await waitFor(() => expect(calls("hide_window")).toHaveLength(2));
	expect(calls("open_source").map((a) => (a as { mode: string }).mode)).toEqual(
		["open", "in_app"],
	);
});

it("opens a hit with the search that listed it, chips included, not newer text in the field", async () => {
	const user = userEvent.setup();
	render(<QuickSearchModal />);
	await user.keyboard("ext:pdf ");
	await screen.findByRole("button", { name: /ext:pdf/ });
	await user.keyboard("budget");
	await waitFor(
		() =>
			expect(calls("search").at(-1)).toMatchObject({ query: "ext:pdf budget" }),
		{ timeout: 2000 },
	);
	await screen.findAllByRole("option");
	const searched = calls("search").length;
	await user.keyboard("s{Enter}");
	await waitFor(() => expect(calls("open_source")).toHaveLength(1));
	expect(calls("search")).toHaveLength(searched);
	expect(calls("open_source")[0]).toMatchObject({ query: "ext:pdf budget" });
});

it("opens an answer's source without its question", async () => {
	const f = baseFixture();
	f.models = f.models.map((m) => (m.kind === "llm" ? llm(true) : m));
	installMockIpc("quick-search", f);
	invoke = vi.spyOn(
		(window as unknown as { __TAURI_INTERNALS__: { invoke(): unknown } })
			.__TAURI_INTERNALS__,
		"invoke",
	);
	const user = userEvent.setup();
	render(<QuickSearchModal />);
	await typeBudget(user);
	await user.keyboard("{Tab}{Enter}");
	await waitFor(() => expect(document.querySelector(".source-chip")).toBeTruthy());
	// Back in search mode the cards are still the answer's.
	await user.keyboard("{Tab}{Enter}");
	await waitFor(() => expect(calls("open_source")).toHaveLength(1));
	expect(calls("open_source")[0]?.query).toBeUndefined();
});

it("Esc hides the panel", async () => {
	const user = userEvent.setup();
	render(<QuickSearchModal />);
	await user.keyboard("{Escape}");
	await waitFor(() => expect(calls("hide_window")).toHaveLength(1));
});

it("Enter on a missing model opens Settings at Models", async () => {
	const f = baseFixture();
	f.fail.search = "model_missing";
	installMockIpc("quick-search", f);
	invoke = vi.spyOn(
		(window as unknown as { __TAURI_INTERNALS__: { invoke(): unknown } })
			.__TAURI_INTERNALS__,
		"invoke",
	);
	const user = userEvent.setup();
	render(<QuickSearchModal />);
	await user.keyboard("budget");
	await screen.findByText(/Air-Gap is on/, {}, { timeout: 2000 });
	await user.keyboard("{Enter}");
	expect(calls("open_settings")).toEqual([{ pane: "models" }]);
});

it("with no search model it shows keyword matches, says so, and sends no question", async () => {
	const f = baseFixture();
	const search = f.search;
	f.search = (q) => ({ ...search(q), keywordOnly: true });
	installMockIpc("quick-search", f);
	invoke = vi.spyOn(
		(window as unknown as { __TAURI_INTERNALS__: { invoke(): unknown } })
			.__TAURI_INTERNALS__,
		"invoke",
	);
	const user = userEvent.setup();
	render(<QuickSearchModal />);
	await user.keyboard("budget");
	await screen.findByText(/keyword matches only/, {}, { timeout: 2000 });
	expect(screen.getAllByRole("option").length).toBeGreaterThan(0);
	await user.keyboard("{Tab}");
	await screen.findByText(/This needs the search model/);
	await user.keyboard("{Enter}");
	expect(calls("ask")).toEqual([]);
});

it("Tab on an empty field shows the chat at once, and Tab again goes back", async () => {
	const user = userEvent.setup();
	const { container } = render(<QuickSearchModal />);
	await user.keyboard("{Tab}");
	expect(container.querySelector(".quick-chat")).not.toBeNull();
	expect(container.querySelector(".quick-tips")).toBeNull();
	expect(screen.getByRole("button", { name: "Ask" })).toHaveProperty(
		"disabled",
		true,
	);
	expect(document.activeElement).toBe(screen.getByRole("combobox"));
	await user.keyboard("{Tab}");
	expect(container.querySelector(".quick-chat")).toBeNull();
	expect(container.querySelector(".quick-tips")).not.toBeNull();
});

it("Tab asks; without the answer model it shows install guidance and keeps the results", async () => {
	const user = userEvent.setup();
	render(<QuickSearchModal />);
	await user.keyboard("budget");
	await screen.findAllByRole("option", {}, { timeout: 2000 });
	await user.keyboard("{Tab}");
	expect(screen.getByRole("combobox").getAttribute("placeholder")).toBe(
		"Ask about your documents",
	);
	await user.keyboard("{Enter}");
	await screen.findByText(/Answers need the answer model/);
	expect(screen.getAllByRole("option")).toHaveLength(10);
	expect(calls("open_source")).toEqual([]);
});

it("the question bubble keeps the question that was asked while the field changes", async () => {
	const user = userEvent.setup();
	render(<QuickSearchModal />);
	await user.keyboard("budget");
	await screen.findAllByRole("option", {}, { timeout: 2000 });
	await user.keyboard("{Tab}{Enter}");
	await screen.findByText(/Answers need the answer model/);
	await user.keyboard(" plan");
	expect(
		document.querySelector(".chat-bubble[data-side='question']")?.textContent,
	).toBe("Question:budget");
});

function withLlm() {
	const f = baseFixture();
	f.models = f.models.map((m) => (m.kind === "llm" ? llm(true) : m));
	installMockIpc("quick-search", f);
	invoke = vi.spyOn(
		(window as unknown as { __TAURI_INTERNALS__: { invoke(): unknown } })
			.__TAURI_INTERNALS__,
		"invoke",
	);
	return f;
}

it("a citation chip in the answer goes to its result card", async () => {
	withLlm();
	const user = userEvent.setup();
	render(<QuickSearchModal />);
	const field = screen.getByRole("combobox");
	await user.keyboard("budget");
	await screen.findAllByRole("option", {}, { timeout: 2000 });
	await user.keyboard("{ArrowDown}{ArrowDown}{Tab}{Enter}");
	await screen.findByText("AI-generated summary — check the sources.");
	expect(field.getAttribute("aria-activedescendant")).toBe("hit-2");
	await user.click(await screen.findByRole("button", { name: /^\[1\]/ }));
	expect(field.getAttribute("aria-activedescendant")).toBe("hit-0");
	expect(document.activeElement).toBe(field);
});

it("weak evidence warns first; Return, the send button, or Summarize Anyway summarizes anyway, a new question does not", async () => {
	withLlm();
	invoke.mockRestore();
	const internals = (
		window as unknown as {
			__TAURI_INTERNALS__: { invoke(cmd: string, args: unknown): unknown };
		}
	).__TAURI_INTERNALS__;
	const real = internals.invoke.bind(internals);
	invoke = vi
		.spyOn(internals, "invoke")
		.mockImplementation((cmd, args) =>
			cmd === "ask" && !(args as { summarizeAnyway: boolean }).summarizeAnyway
				? { sentences: [], dropped: 0, versionValues: [], status: "weak_evidence" }
				: real(cmd, args),
		);
	const user = userEvent.setup();
	render(<QuickSearchModal />);
	await user.keyboard("budget");
	await screen.findAllByRole("option", {}, { timeout: 2000 });
	await user.keyboard("{Tab}{Enter}");
	await screen.findByText(/only partly match the question/);
	expect(
		screen.queryByText("AI-generated summary — check the sources."),
	).toBeNull();

	await user.keyboard("{Enter}");
	await screen.findByText("AI-generated summary — check the sources.");
	expect(
		calls("ask").map(
			(a) => (a as { summarizeAnyway: boolean }).summarizeAnyway,
		),
	).toEqual([false, true]);

	await user.keyboard(" plan{Enter}");
	await screen.findByText(/only partly match the question/);
	await user.click(screen.getByRole("button", { name: "Summarize Anyway" }));
	await screen.findByText("AI-generated summary — check the sources.");
	expect(
		calls("ask").map(
			(a) => (a as { summarizeAnyway: boolean }).summarizeAnyway,
		),
	).toEqual([false, true, false, true]);
	expect(document.activeElement).toBe(screen.getByRole("combobox"));

	// The send button does what Return does.
	await user.keyboard(" now");
	await user.click(screen.getByRole("button", { name: "Ask" }));
	await screen.findByText(/only partly match the question/);
	await user.click(screen.getByRole("button", { name: "Ask" }));
	await screen.findByText("AI-generated summary — check the sources.");
	expect(
		calls("ask")
			.slice(4)
			.map((a) => (a as { summarizeAnyway: boolean }).summarizeAnyway),
	).toEqual([false, true]);
});

it("Stop ends the answer and leaves the field ready to ask again", async () => {
	// The model is still reading when Stop is clicked.
	withLlm().hang = ["ask"];
	const user = userEvent.setup();
	render(<QuickSearchModal />);
	const field = screen.getByRole("combobox");
	await user.keyboard("budget");
	await screen.findAllByRole("option", {}, { timeout: 2000 });
	await user.keyboard("{Tab}{Enter}");
	const [{ askId }] = calls("ask") as [{ askId: number }];
	await user.click(await screen.findByRole("button", { name: "Stop" }));
	expect(calls("cancel_ask")).toContainEqual({ askId });
	expect(screen.queryByRole("button", { name: "Stop" })).toBeNull();
	expect(document.activeElement).toBe(field);
	await user.keyboard("{Enter}");
	expect(calls("ask")).toHaveLength(2);
});

it("the cards follow the results the answer was built from", async () => {
	const f = withLlm();
	const user = userEvent.setup();
	render(<QuickSearchModal />);
	await user.keyboard("budget");
	await screen.findAllByRole("option", {}, { timeout: 2000 });
	// The index changes between the search on screen and the question.
	const search = f.search;
	f.search = (q) => {
		const r = search(q);
		const hits = r.hits.map((h, i) =>
			i === 0 ? { ...h, chunkId: 9999, fileName: "added-later.md" } : h,
		);
		return { ...r, hits };
	};
	await user.keyboard("{Tab}{Enter}");
	const chip = await screen.findByRole("button", {
		name: /^\[1\] added-later\.md/,
	});
	await user.click(chip);
	expect(
		screen.getByRole("combobox").getAttribute("aria-activedescendant"),
	).toBe("hit-0");
	expect(screen.getAllByRole("option")[0]?.textContent).toContain(
		"added-later",
	);
});

it("a typed operator becomes a chip that Backspace removes and a click edits", async () => {
	const user = userEvent.setup();
	render(<QuickSearchModal />);
	const field = screen.getByRole("combobox") as HTMLInputElement;
	await user.keyboard("budget ext:docx ");
	const chip = await screen.findByRole("button", {
		name: "Edit filter Extension: docx",
	});
	expect(field.value).toBe("budget ");
	await waitFor(() =>
		expect(calls("search")).toContainEqual(
			expect.objectContaining({ query: "ext:docx budget" }),
		),
	);

	await user.keyboard("after:2025-01 ");
	await user.click(
		await screen.findByRole("button", { name: "Edit filter After: 2025-01" }),
	);
	const editor = screen.getByRole("textbox", {
		name: "Edit filter After: 2025-01",
	});
	await user.clear(editor);
	await user.keyboard("2025-13{Enter}");
	expect(editor.getAttribute("aria-invalid")).toBe("true");
	await user.keyboard("{Escape}");
	expect(
		screen.getByRole("button", { name: "Edit filter After: 2025-01" }),
	).toBeTruthy();
	expect(document.activeElement).toBe(field);

	await user.click(
		screen.getByRole("button", { name: "Edit filter After: 2025-01" }),
	);
	await user.clear(
		screen.getByRole("textbox", { name: "Edit filter After: 2025-01" }),
	);
	await user.keyboard("2024-02-29{Enter}");
	await screen.findByRole("button", { name: "Edit filter After: 2024-02-29" });

	field.setSelectionRange(0, 0);
	await user.keyboard("{Backspace}");
	expect(screen.queryByRole("button", { name: /After/ })).toBeNull();
	expect(chip.isConnected).toBe(true);
	await user.keyboard("{Backspace}");
	expect(screen.queryByRole("button", { name: /Edit filter/ })).toBeNull();
	expect(field.value).toBe("budget ");
});

it("suggests operator values and takes one with Enter", async () => {
	const user = userEvent.setup();
	render(<QuickSearchModal />);
	await user.keyboard("ext:");
	const list = await screen.findByRole("listbox", {
		name: "Filter suggestions",
	});
	expect(list.textContent).toContain("Extension: pdf");
	await user.keyboard("{ArrowDown}{Enter}");
	await screen.findByRole("button", { name: "Edit filter Extension: md" });
	expect((screen.getByRole("combobox") as HTMLInputElement).value).toBe("");
});

it("/ opens the commands; Enter runs one and Q&A mode switches the field", async () => {
	const user = userEvent.setup();
	render(<QuickSearchModal />);
	await user.keyboard("/air");
	const list = await screen.findByRole("listbox", { name: "Commands" });
	expect(list.textContent).toBe("Air-Gap Settings…");
	expect(calls("search")).toEqual([]);
	await user.keyboard("{Enter}");
	expect(calls("run_palette_command")).toEqual([
		{ command: { kind: "air_gap_settings" } },
	]);
	await user.keyboard("/q&a{Enter}");
	expect(screen.getByRole("combobox").getAttribute("placeholder")).toBe(
		"Ask about your documents",
	);
});

it("⌘X marks results by document, and ⇧Return or the button sends them to Compare", async () => {
	const user = userEvent.setup();
	render(<QuickSearchModal />);
	await user.keyboard("budget");
	const options = await screen.findAllByRole("option", {}, { timeout: 2000 });
	await user.keyboard("{Meta>}x{/Meta}{ArrowDown}{Meta>}x{/Meta}");
	expect(options.slice(0, 2).map((o) => o.hasAttribute("data-marked"))).toEqual(
		[true, true],
	);
	expect(screen.getByRole("button", { name: /Compare 2/ })).toHaveProperty(
		"disabled",
		false,
	);
	// ⌘X again unmarks; ⌘-click marks without opening.
	await user.keyboard("{Meta>}x{/Meta}");
	expect(options[1]?.hasAttribute("data-marked")).toBe(false);
	await user.keyboard("{Meta>}");
	await user.click(options[2] as HTMLElement);
	await user.keyboard("{/Meta}");
	expect(calls("open_source")).toEqual([]);
	await user.keyboard("{Shift>}{Enter}{/Shift}");
	expect(calls("run_palette_command")).toEqual([
		{
			command: {
				kind: "compare",
				query: "budget",
				filter: "",
				docIds: [0, 2].map(
					(i) => baseFixture().search("budget").hits[i]?.docId,
				),
			},
		},
	]);
	expect(screen.queryByRole("button", { name: /Compare/ })).toBeNull();
});

it("/compare <question> sends the question and the chips to Compare", async () => {
	const user = userEvent.setup();
	render(<QuickSearchModal />);
	await user.keyboard("ext:pdf ");
	await screen.findByRole("button", { name: "Edit filter Extension: pdf" });
	await user.keyboard("/compare termination notice");
	const list = await screen.findByRole("listbox", { name: "Commands" });
	expect(list.textContent).toBe("Compare “termination notice”");
	await user.keyboard("{Enter}");
	expect(calls("run_palette_command")).toEqual([
		{
			command: {
				kind: "compare",
				query: "termination notice",
				filter: "ext:pdf",
				docIds: null,
			},
		},
	]);
});

it("→ widens the preview to three chunks a side, and ⌘C asks what to copy", async () => {
	const user = userEvent.setup();
	render(<QuickSearchModal />);
	await user.keyboard("budget");
	await screen.findAllByRole("option", {}, { timeout: 2000 });
	await user.keyboard("{ArrowRight}");
	const preview = await screen.findByRole("complementary", { name: "Preview" });
	await waitFor(() =>
		expect(preview.textContent).toContain("The section opens"),
	);
	expect(preview.textContent).not.toContain("It then sets out");

	await user.keyboard("{ArrowRight}{ArrowRight}{ArrowRight}");
	await waitFor(() =>
		expect(preview.textContent).toContain("An earlier draft"),
	);
	expect(calls("expand_context").at(-1)).toEqual({
		chunkId: 10,
		before: 3,
		after: 3,
	});
	expect(screen.getByRole("separator").textContent).toBe("Page 5");

	await user.keyboard("{Meta>}c{/Meta}");
	expect(calls("preview_copy")).toEqual([]);
	await user.keyboard("{Enter}");
	await waitFor(() =>
		expect(calls("commit_copy")).toEqual([commit(cite(10, 3))]),
	);
	await user.keyboard("{Meta>}c{/Meta}{Meta>}c{/Meta}");
	await waitFor(() =>
		expect(calls("commit_copy").at(-1)).toEqual(commit(cite(10))),
	);

	await user.keyboard("{ArrowLeft}");
	await waitFor(() =>
		expect(preview.textContent).not.toContain("An earlier draft"),
	);
	await user.keyboard("{ArrowLeft}{ArrowLeft}");
	expect(screen.queryByRole("complementary")).toBeNull();
});

it("Help › Keyboard Shortcuts shows the quick-search keys, and Esc closes them", async () => {
	const { emit } = await import("@tauri-apps/api/event");
	const user = userEvent.setup();
	render(<QuickSearchModal />);
	await emit("quick://shortcuts");
	const sheet = await screen.findByRole("region", {
		name: "Keyboard Shortcuts",
	});
	expect(sheet.textContent).toContain("More Context");
	await user.keyboard("{Escape}");
	expect(
		screen.queryByRole("region", { name: "Keyboard Shortcuts" }),
	).toBeNull();
	expect(calls("hide_window")).toEqual([]);
});

/** The fixture with a synthetic email in the first "budget" hit, installed. */
function withEmail(f = baseFixture()) {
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
	installMockIpc("quick-search", f);
	invoke = vi.spyOn(
		(window as unknown as { __TAURI_INTERNALS__: { invoke(): unknown } })
			.__TAURI_INTERNALS__,
		"invoke",
	);
	return f;
}

async function searchBudget() {
	const user = userEvent.setup();
	render(<QuickSearchModal />);
	await user.keyboard("budget");
	await screen.findAllByRole("option", {}, { timeout: 2000 });
	return user;
}

it("⌘C on a hit with an email previews it, and Return copies it masked", async () => {
	withEmail();
	const user = await searchBudget();
	await user.keyboard("{Meta>}c{/Meta}");
	const preview = await screen.findByRole("region", { name: "Copy preview" });
	expect(preview.textContent).toContain("1 sensitive item (1 email)");
	const mark = preview.querySelector("mark");
	expect(mark?.textContent).toBe("jane.doe@example.com");
	expect(mark?.getAttribute("data-kind")).toBe("email");
	expect(calls("commit_copy")).toEqual([]);
	await user.keyboard("{Enter}");
	await screen.findByText("1 personal detail masked");
	expect(calls("commit_copy")).toEqual([commit(cite(10), true)]);
	expect(screen.queryByRole("region", { name: "Copy preview" })).toBeNull();
	expect(document.activeElement).toBe(screen.getByRole("combobox"));
});

it("a kind toggled off in the preview is copied as is", async () => {
	withEmail();
	const user = await searchBudget();
	await user.keyboard("{Meta>}c{/Meta}");
	await user.click(await screen.findByRole("checkbox", { name: "1 email" }));
	expect(document.activeElement).toBe(screen.getByRole("combobox"));
	await user.keyboard("{Enter}");
	await waitFor(() =>
		expect(calls("commit_copy")).toEqual([commit(cite(10), false, ["email"])]),
	);
});

it("a toggle pressed through accessibility gives focus back, so Return still copies", async () => {
	withEmail();
	const user = await searchBudget();
	await user.keyboard("{Meta>}c{/Meta}");
	const box = await screen.findByRole("checkbox", { name: "1 email" });
	// VoiceOver's press focuses the control and clicks it, with no mousedown to cancel.
	box.focus();
	fireEvent.click(box);
	expect(document.activeElement).toBe(screen.getByRole("combobox"));
	await user.keyboard("{Enter}");
	await waitFor(() =>
		expect(calls("commit_copy")).toEqual([commit(cite(10), false, ["email"])]),
	);
});

it("Esc on the preview copies nothing and keeps the panel", async () => {
	withEmail();
	const user = await searchBudget();
	await user.keyboard("{Meta>}c{/Meta}");
	await screen.findByRole("region", { name: "Copy preview" });
	await user.keyboard("{Escape}");
	expect(screen.queryByRole("region", { name: "Copy preview" })).toBeNull();
	expect(calls("commit_copy")).toEqual([]);
	expect(calls("hide_window")).toEqual([]);
});

/** `preview_copy` answers 50 ms late, as a real `spawn_blocking` round trip can. */
function latePreview() {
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
}
const settled = () => new Promise((r) => setTimeout(r, 120));

it("a preview that arrives after Esc hid the panel stays away, and Return copies nothing", async () => {
	withEmail();
	latePreview();
	const user = await searchBudget();
	await user.keyboard("{Meta>}c{/Meta}{Escape}");
	await waitFor(() => expect(calls("hide_window")).toHaveLength(1));
	await settled();
	expect(screen.queryByRole("region", { name: "Copy preview" })).toBeNull();
	await user.keyboard("{Enter}");
	expect(calls("commit_copy")).toEqual([]);
});

it("a preview that arrives after the query changed stays away, and Return copies nothing", async () => {
	withEmail();
	latePreview();
	const user = await searchBudget();
	await user.keyboard("{Meta>}c{/Meta}x");
	await settled();
	expect(screen.queryByRole("region", { name: "Copy preview" })).toBeNull();
	await user.keyboard("{Enter}");
	expect(calls("commit_copy")).toEqual([]);
});

it("with the warning off, ⌘C copies as is and ⇧⌘C still masks", async () => {
	const f = baseFixture();
	f.settings.piiWarning = false;
	withEmail(f);
	const user = await searchBudget();
	await user.keyboard("{Meta>}c{/Meta}");
	await waitFor(() => expect(calls("commit_copy")).toEqual([commit(cite(10))]));
	expect(screen.queryByRole("region", { name: "Copy preview" })).toBeNull();
	await user.keyboard("{Shift>}{Meta>}c{/Meta}{/Shift}");
	await screen.findByText("1 personal detail masked");
	expect(calls("commit_copy").at(-1)).toEqual(commit(cite(10), true));
	expect(calls("preview_copy")).toHaveLength(1);
});

it("⌘C, ⇧⌘C, and Copy take the shown answer instead of the selected card", async () => {
	withLlm();
	const user = await searchBudget();
	await user.keyboard("{Tab}{Enter}");
	await screen.findByText("AI-generated summary — check the sources.");
	await user.keyboard("{Meta>}c{/Meta}");
	await screen.findByText("Answer copied");
	const [{ source }] = calls("commit_copy") as [{ source: object }];
	expect(source).toMatchObject({
		kind: "answer",
		sentences: [{ citations: [10] }],
	});
	await user.keyboard("{Shift>}{Meta>}c{/Meta}{/Shift}");
	await waitFor(() =>
		expect(calls("commit_copy").at(-1)).toEqual(commit(source, true)),
	);
	await user.click(screen.getByRole("button", { name: "Copy" }));
	await waitFor(() => expect(calls("commit_copy")).toHaveLength(3));
	expect(calls("commit_copy").at(-1)).toEqual(commit(source));
	expect(document.activeElement).toBe(screen.getByRole("combobox"));
});

it("the preview's buttons reveal and copy while the field keeps focus", async () => {
	const user = userEvent.setup();
	render(<QuickSearchModal />);
	const field = screen.getByRole("combobox");
	await user.keyboard("budget");
	await screen.findAllByRole("option", {}, { timeout: 2000 });
	await user.keyboard("{ArrowRight}");
	await screen.findByRole("complementary", { name: "Preview" });

	await user.click(screen.getByRole("button", { name: "Show in Finder" }));
	await waitFor(() =>
		expect(calls("open_source")).toEqual([
			expect.objectContaining({ mode: "reveal" }),
		]),
	);
	expect(field).toHaveProperty("ownerDocument.activeElement", field);

	await user.click(screen.getByRole("button", { name: "Copy Citation" }));
	expect(await screen.findByRole("group", { name: "Copy" })).toBeDefined();
});

it("keeps the banner up while only scanned pages are left", async () => {
	const f = baseFixture();
	f.index.progress = { ...f.index.progress, queued: 0, running: 0, ocrPages: 143 };
	installMockIpc("quick-search", f);
	const user = userEvent.setup();
	render(<QuickSearchModal />);
	await user.keyboard("budget");
	await screen.findAllByRole("option", {}, { timeout: 2000 });
	expect(
		screen.getByText("Still reading scans, 143 pages left. Results may be incomplete."),
	).toBeTruthy();
	expect(screen.getByText("Reading scans, 143 pages left")).toBeTruthy();
	await act(() => emit("index://progress", { ...f.index.progress, ocrPages: 0 }));
	expect(screen.queryByText(/Reading scans|reading scans/)).toBeNull();
});
