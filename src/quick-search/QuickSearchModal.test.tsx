// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
// The panel end to end, keyboard only, on the harness's mocked IPC and fixtures.
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, type MockInstance, vi } from "vitest";
import { baseFixture, llm } from "../dev/fixtures/state";
import { installMockIpc } from "../dev/mockIpc";
import { QuickSearchModal } from "./QuickSearchModal";

let invoke: MockInstance;
const calls = (cmd: string) =>
	invoke.mock.calls.filter(([c]) => c === cmd).map(([, args]) => args);

beforeEach(() => {
	installMockIpc("quick-search", baseFixture());
	const internals = (window as unknown as { __TAURI_INTERNALS__: { invoke(): unknown } })
		.__TAURI_INTERNALS__;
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
	await waitFor(() => expect(preview.textContent).toContain("The section opens"));
	expect(second).toContain(preview.querySelector(".source-chip-label")?.textContent);
	await user.keyboard("{ArrowLeft}");
	expect(screen.queryByRole("complementary")).toBeNull();

	await user.keyboard("{Meta>}c{/Meta}");
	await screen.findByText("Citation copied");
	await user.keyboard("{Shift>}{Meta>}c{/Meta}{/Shift}");
	expect(calls("copy_citation")).toEqual([{ chunkId: 30 }]);

	await user.keyboard("{Enter}");
	await waitFor(() => expect(calls("hide_window")).toHaveLength(1));
	expect(calls("open_source")).toEqual([{ chunkId: 30, mode: "open" }]);
	expect((field as HTMLInputElement).value).toBe("");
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
	const chip = await screen.findByRole("button", { name: /^\[1\] added-later\.md/ });
	await user.click(chip);
	expect(screen.getByRole("combobox").getAttribute("aria-activedescendant")).toBe("hit-0");
	expect(screen.getAllByRole("option")[0]?.textContent).toContain("added-later");
});
