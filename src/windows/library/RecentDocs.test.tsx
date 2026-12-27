// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
// The Recently opened list on the harness's mocked IPC.
import { emit } from "@tauri-apps/api/event";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, type MockInstance, vi } from "vitest";
import { APP_NAME } from "../../brand";
import { llm, baseFixture } from "../../dev/fixtures/state";
import { installMockIpc } from "../../dev/mockIpc";
import type { RecentDoc } from "../../ipc/RecentDoc";
import { MainWindow } from "./MainWindow";
import { RecentDocs } from "./RecentDocs";

const doc = (docId: number, changedSince = false): RecentDoc => ({
	docId,
	chunkId: docId * 10,
	fileName: `Doc ${docId}.pdf`,
	folderLabel: "Work",
	openedAt: 1_780_000_000 - docId,
	changedSince,
});

let invoke: MockInstance;
const calls = (cmd: string) =>
	invoke.mock.calls.filter(([c]) => c === cmd).map(([, args]) => args);
const list = () => screen.findByRole("region", { name: "Recently opened" });
const names = () =>
	[...document.querySelectorAll(".doc-list-name")].map((e) => e.textContent);

let fixture = baseFixture();
beforeEach(() => {
	fixture = baseFixture();
	fixture.recent = [doc(1), doc(2, true)];
	installMockIpc("main", fixture);
	const internals = (
		window as unknown as { __TAURI_INTERNALS__: { invoke(): unknown } }
	).__TAURI_INTERNALS__;
	invoke = vi.spyOn(internals, "invoke");
});

it("lists documents in order, marks the changed one, and opens them where Settings says", async () => {
	const user = userEvent.setup();
	const { rerender } = render(<RecentDocs openMethod="viewer" />);
	await list();
	expect(names()).toEqual(["Doc 1.pdf", "Doc 2.pdf"]);
	const changed = `Changed since you opened it in ${APP_NAME}`;
	const [first, second] = screen.getAllByRole("listitem");
	expect(first?.textContent).toMatch(/Work · Opened .*2026/);
	expect(first?.textContent).not.toContain(changed);
	expect(second?.textContent).toContain(changed);
	await user.click(screen.getByRole("button", { name: /Doc 2\.pdf/ }));
	rerender(<RecentDocs openMethod="app" />);
	await user.click(screen.getByRole("button", { name: /Doc 1\.pdf/ }));
	expect(calls("open_source")).toEqual([
		{ chunkId: 20, mode: "in_app", terms: [] },
		{ chunkId: 10, mode: "open", terms: [] },
	]);
	await user.click(
		screen.getByRole("button", { name: "Open Settings › Privacy" }),
	);
	expect(calls("open_settings")).toEqual([{ pane: "privacy" }]);
});

it("says so when a document cannot be opened", async () => {
	fixture.fail.open_source = "source_not_found";
	const user = userEvent.setup();
	render(<RecentDocs openMethod="viewer" />);
	await list();
	await user.click(screen.getByRole("button", { name: /Doc 1\.pdf/ }));
	expect((await screen.findByRole("alert")).textContent).toContain(
		"moved or deleted",
	);
});

it("reloads on focus and folder changes, and drops a late reply", async () => {
	render(<RecentDocs openMethod="viewer" />);
	await list();
	fixture.recent = [doc(3)];
	act(() => void window.dispatchEvent(new Event("focus")));
	await waitFor(() => expect(names()).toEqual(["Doc 3.pdf"]));
	fixture.recent = [doc(4)];
	await act(() => emit("folders://changed"));
	await waitFor(() => expect(names()).toEqual(["Doc 4.pdf"]));

	const replies: ((d: RecentDoc[]) => void)[] = [];
	invoke.mockImplementation(() => new Promise((r) => replies.push(r)));
	act(() => void window.dispatchEvent(new Event("focus")));
	act(() => void window.dispatchEvent(new Event("focus")));
	await act(async () => replies[1]?.([doc(6)]));
	await act(async () => replies[0]?.([doc(5)]));
	expect(names()).toEqual(["Doc 6.pdf"]);
});

it("shows on the Search page only while the query is empty, and only when there are any", async () => {
	const user = userEvent.setup();
	render(<MainWindow />);
	await list();
	const hint = "Search your folders";
	expect(screen.getByText(hint)).toBeTruthy();
	const field = screen.getByRole("combobox");
	await user.type(field, "budget");
	expect(screen.queryByRole("region", { name: "Recently opened" })).toBeNull();
	fixture.recent = [];
	const before = calls("recent_docs").length;
	await user.clear(field);
	await waitFor(() => expect(calls("recent_docs")).toHaveLength(before + 1));
	expect(screen.getByText(hint)).toBeTruthy();
	expect(screen.queryByRole("region", { name: "Recently opened" })).toBeNull();
});

it("opens a source cited on the Ask page through open_source, so it is kept too", async () => {
	fixture.models = fixture.models.map((m) => (m.kind === "llm" ? llm(true) : m));
	const user = userEvent.setup();
	render(<MainWindow />);
	await user.click(await screen.findByRole("button", { name: /^Ask/ }));
	await user.type(
		document.querySelector(".ask-input input") as HTMLInputElement,
		"budget{Enter}",
	);
	const chip = await waitFor(() => {
		const c = document.querySelector<HTMLButtonElement>(".ask-answer .source-chip");
		if (!c) throw new Error("no answer yet");
		return c;
	});
	await user.click(chip);
	expect(calls("open_source")).toEqual([
		expect.objectContaining({ mode: "in_app" }),
	]);
});
