// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
// The export sheet, opened from Compare's result on the harness's mocked IPC.
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { beforeEach, expect, it, type MockInstance, vi } from "vitest";
import { PACK_EXT } from "../brand";
import { baseFixture } from "../dev/fixtures/state";
import { type Fixture, installMockIpc } from "../dev/mockIpc";
import { ToastProvider } from "../ui/Toast";
import { ComparePage } from "./ComparePage";
import { type PackDraft, PackSheet } from "./PackSheet";

let invoke: MockInstance;
const calls = (cmd: string) =>
	invoke.mock.calls.filter(([c]) => c === cmd).map(([, args]) => args);

function install(f: Fixture = baseFixture()) {
	installMockIpc("main", f);
	const internals = (window as unknown as { __TAURI_INTERNALS__: { invoke(): unknown } })
		.__TAURI_INTERNALS__;
	invoke = vi.spyOn(internals, "invoke");
}
beforeEach(() => install());

function Compare() {
	const [draft, setDraft] = useState<PackDraft | null>(null);
	return (
		<>
			<ComparePage
				request={{ query: "termination notice period", filter: "", docIds: null }}
				onPackChange={() => {}}
				onExportPack={setDraft}
			/>
			<PackSheet draft={draft} onClose={() => setDraft(null)} />
		</>
	);
}

async function openSheet() {
	const user = userEvent.setup();
	render(
		<ToastProvider label="Notifications">
			<Compare />
		</ToastProvider>,
	);
	await user.click(await screen.findByRole("button", { name: `Export .${PACK_EXT}… ⇧⌘E` }));
	const sheet = await screen.findByRole("dialog", { name: `Export as .${PACK_EXT}` });
	await within(sheet).findByRole("list", { name: "3 excerpts" });
	return { user, sheet };
}
const heads = (sheet: HTMLElement) =>
	[...sheet.querySelectorAll(".pack-item-head")].map((h) => h.textContent);

it("exports every shown hit in citation order with a passphrase of 12 or more characters", async () => {
	const { user, sheet } = await openSheet();
	expect(heads(sheet)).toEqual([
		"[1]Document A, p.7",
		expect.stringMatching(/^\[2\]Document B, .*12\. Term and Termination/),
		"[3]Document C, p.4",
	]);
	expect((within(sheet).getByRole("textbox", { name: "Title" }) as HTMLInputElement).value).toBe(
		"termination notice period",
	);
	expect(within(sheet).getByRole("checkbox", { name: "Mask sensitive details" }).getAttribute("aria-checked")).toBe("true");
	expect(within(sheet).getByRole("checkbox", { name: "Include file names" }).getAttribute("aria-checked")).toBe("false");

	const exportButton = within(sheet).getByRole("button", { name: "Export…" });
	const passphrase = within(sheet).getByLabelText("Passphrase");
	await user.type(passphrase, "short");
	expect(exportButton).toHaveProperty("disabled", true);
	expect(sheet.textContent).toContain("Too short");
	await user.type(passphrase, " but long enough");
	expect(exportButton).toHaveProperty("disabled", false);
	expect(sheet.textContent).toContain("Good");

	await user.click(exportButton);
	await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
	expect(calls("export_locitepack")).toEqual([
		{
			request: {
				chunkIds: [1010, 1020, 1030],
				title: "termination notice period",
				note: "",
				maskPii: true,
				includeFileNames: false,
			},
			passphrase: "short but long enough",
		},
	]);
	expect(await screen.findByText("Pack exported")).toBeTruthy();
});

it("shows file names only when asked, fetching the preview again", async () => {
	const { user, sheet } = await openSheet();
	await user.click(within(sheet).getByRole("checkbox", { name: "Include file names" }));
	await waitFor(() => expect(heads(sheet)[0]).toBe("[1]Alpha supply agreement.pdf, p.7"));
	await user.click(within(sheet).getByRole("checkbox", { name: "Mask sensitive details" }));
	await waitFor(() => expect(calls("pack_preview")).toHaveLength(3));
	expect(calls("pack_preview").at(-1)).toEqual({
		chunkIds: [1010, 1020, 1030],
		maskPii: false,
		includeFileNames: true,
	});
});

it("warns that Markdown is not encrypted and exports it without a passphrase", async () => {
	const { user, sheet } = await openSheet();
	expect(sheet.textContent).toContain("Markdown is not encrypted");
	await user.click(within(sheet).getByRole("button", { name: "Export as Markdown…" }));
	await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
	expect(calls("export_pack_markdown")).toEqual([
		{ request: expect.objectContaining({ chunkIds: [1010, 1020, 1030], maskPii: true }) },
	]);
	expect(await screen.findByText("Markdown exported")).toBeTruthy();
});

it("stays open with what was typed when the save panel is cancelled", async () => {
	const f = baseFixture();
	f.saveResult = false;
	install(f);
	const { user, sheet } = await openSheet();
	await user.type(within(sheet).getByLabelText("Passphrase"), "twelve chars!");
	await user.click(within(sheet).getByRole("button", { name: "Export…" }));
	await waitFor(() => expect(calls("export_locitepack")).toHaveLength(1));
	expect(screen.getByRole("dialog")).toBe(sheet);
	expect((within(sheet).getByLabelText("Passphrase") as HTMLInputElement).value).toBe("twelve chars!");
	expect(screen.queryByText("Pack exported")).toBeNull();
});

it("starts over with no passphrase each time it opens", async () => {
	const { user, sheet } = await openSheet();
	await user.type(within(sheet).getByLabelText("Passphrase"), "secret passphrase");
	await user.click(within(sheet).getByRole("button", { name: "Cancel" }));
	await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
	await user.click(screen.getByRole("button", { name: `Export .${PACK_EXT}… ⇧⌘E` }));
	const again = await screen.findByRole("dialog");
	expect((within(again).getByLabelText("Passphrase") as HTMLInputElement).value).toBe("");
});
