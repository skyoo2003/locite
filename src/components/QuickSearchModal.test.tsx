// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
// The panel end to end, keyboard only, on the harness's mocked IPC and fixtures.
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, type MockInstance, vi } from "vitest";
import { baseFixture } from "../dev/fixtures/state";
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

it("searches, moves, previews, cites, switches mode, and opens without a mouse", async () => {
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

	await user.keyboard("{Tab}");
	expect(await screen.findByText(/Asking a question/)).toBeTruthy();
	expect(screen.queryByRole("listbox")).toBeNull();
	await user.keyboard("{Tab}");
	await screen.findAllByRole("option");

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
