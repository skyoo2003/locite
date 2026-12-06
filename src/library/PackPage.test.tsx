// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
// The read-only pack viewer on the harness's mocked IPC and its synthetic pack.
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, type MockInstance, vi } from "vitest";
import { APP_NAME, PACK_EXT } from "../brand";
import { baseFixture, PACK_PASSPHRASE } from "../dev/fixtures/state";
import { type Fixture, installMockIpc } from "../dev/mockIpc";
import { ToastProvider } from "../ui/Toast";
import { PackPage } from "./PackPage";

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

const page = (openRequest = 0) =>
	render(
		<ToastProvider label="Notifications">
			<PackPage openRequest={openRequest} />
		</ToastProvider>,
	);

async function unlock(user: ReturnType<typeof userEvent.setup>, passphrase: string) {
	const field = await screen.findByLabelText("Passphrase");
	await user.clear(field);
	await user.type(field, `${passphrase}{Enter}`);
}

it("opens a pack, retries a wrong passphrase, and shows its items read-only", async () => {
	const user = userEvent.setup();
	page();
	await user.click(screen.getByRole("button", { name: `Open .${PACK_EXT}…` }));
	await unlock(user, "not the passphrase");
	expect(await screen.findByText("That passphrase does not open this pack. Try again.")).toBeTruthy();
	// The same file, no new panel.
	await unlock(user, PACK_PASSPHRASE);
	expect(await screen.findByRole("heading", { name: "Notice periods across supplier contracts" })).toBeTruthy();
	expect(calls("open_locitepack")).toHaveLength(1);
	expect(calls("unlock_locitepack")).toEqual([
		{ passphrase: "not the passphrase" },
		{ passphrase: PACK_PASSPHRASE },
	]);
	expect(screen.getByText(new RegExp(`^Created .* with ${APP_NAME} 0\\.1\\.5$`))).toBeTruthy();
	expect(screen.getByText(/For the Thursday review/)).toBeTruthy();
	expect(screen.getByText(/Read-only\. This pack is not part of your library/)).toBeTruthy();
	const list = screen.getByRole("list", { name: "3 excerpts" });
	const items = within(list).getAllByRole("listitem");
	expect(items.map((i) => i.querySelector(".pack-item-head")?.textContent)).toEqual([
		"[1]Document A, p.7",
		"[2]Document B, 12. Term and Termination" + "Masked",
		"[3]Document A, p.9",
	]);
});

it("copies an item and all items through the copy guard, with the PII preview", async () => {
	const user = userEvent.setup();
	page(1);
	await unlock(user, PACK_PASSPHRASE);
	await screen.findByRole("list", { name: "3 excerpts" });

	await user.click(screen.getByRole("button", { name: "Copy excerpt 1" }));
	const first = calls("preview_copy")[0] as { source: { kind: string; items: { cite_no: number }[] } };
	expect(first.source.kind).toBe("pack");
	expect(first.source.items.map((i) => i.cite_no)).toEqual([1]);
	await waitFor(() => expect(calls("commit_copy")).toHaveLength(1));
	expect(await screen.findByText("Citation copied")).toBeTruthy();
	expect(screen.queryByText("Citations copied")).toBeNull();

	// Item 3 holds an email: the preview asks first.
	await user.click(screen.getByRole("button", { name: "Copy All" }));
	const preview = await screen.findByRole("region", { name: "Copy preview" });
	expect(preview.textContent).toContain("1 sensitive item (1 email)");
	expect(calls("commit_copy")).toHaveLength(1);
	await user.keyboard("{Enter}");
	await waitFor(() => expect(calls("commit_copy")).toHaveLength(2));
	expect(calls("commit_copy")[1]).toMatchObject({
		source: { kind: "pack", items: expect.arrayContaining([expect.objectContaining({ cite_no: 3 })]) },
		masked: true,
	});
});

it("Close Pack drops the pack, and the open panel is not shown again by itself", async () => {
	const user = userEvent.setup();
	page(1);
	await unlock(user, PACK_PASSPHRASE);
	await screen.findByRole("list", { name: "3 excerpts" });
	await user.click(screen.getByRole("button", { name: "Close Pack" }));
	expect(screen.queryByText(/Notice periods/)).toBeNull();
	expect(screen.getByRole("button", { name: `Open .${PACK_EXT}…` })).toBeTruthy();
	expect(calls("open_locitepack")).toHaveLength(1);
});

it("says when a file is not a pack, and starts over", async () => {
	const f = baseFixture();
	f.fail.unlock_locitepack = "pack_corrupt";
	install(f);
	const user = userEvent.setup();
	page(1);
	await unlock(user, PACK_PASSPHRASE);
	expect(await screen.findByText("This file is not a pack, or it is damaged.")).toBeTruthy();
	expect(screen.queryByLabelText("Passphrase")).toBeNull();
});

it("keeps nothing when the open panel is cancelled", async () => {
	const f = baseFixture();
	f.pack = null;
	install(f);
	page(1);
	await waitFor(() => expect(calls("open_locitepack")).toHaveLength(1));
	expect(screen.queryByLabelText("Passphrase")).toBeNull();
	expect(screen.getByRole("button", { name: `Open .${PACK_EXT}…` })).toBeTruthy();
});
