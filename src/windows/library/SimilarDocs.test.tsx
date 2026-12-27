// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
// The Similar documents list on the harness's mocked IPC.
import { emit } from "@tauri-apps/api/event";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, type MockInstance, vi } from "vitest";
import { baseFixture } from "../../dev/fixtures/state";
import { installMockIpc } from "../../dev/mockIpc";
import type { SuggestedDoc } from "../../ipc/SuggestedDoc";
import { MainWindow } from "./MainWindow";

const doc = (docId: number, more: Partial<SuggestedDoc> = {}): SuggestedDoc => ({
	docId,
	chunkId: docId * 10,
	fileName: `Doc ${docId}.pdf`,
	modified: null,
	score: 0.5,
	sameFolder: false,
	sharedTerms: ["budget", "travel"],
	referencedBy: null,
	seedName: "plan.pdf",
	seedIsFavorite: false,
	...more,
});
const favorite = (docId: number) => ({
	docId,
	chunkId: docId * 10,
	fileName: `Favorite ${docId}.pdf`,
	folderLabel: "Work",
});

type Internals = { invoke(cmd: string, args: unknown): Promise<unknown> };
const internals = () =>
	(window as unknown as { __TAURI_INTERNALS__: Internals }).__TAURI_INTERNALS__;

let invoke: MockInstance;
const calls = (cmd: string) =>
	invoke.mock.calls.filter(([c]) => c === cmd).map(([, args]) => args);
const list = () => screen.queryByRole("region", { name: "Similar documents" });
const texts = (selector: string) =>
	[...(list()?.querySelectorAll(selector) ?? [])].map((e) => e.textContent);
const names = () => texts(".doc-list-name");
const focus = () => act(() => void window.dispatchEvent(new Event("focus")));

let fixture = baseFixture();
beforeEach(() => {
	fixture = baseFixture();
	installMockIpc("main", fixture);
	invoke = vi.spyOn(internals(), "invoke");
});

it("lists documents last, each with what it is similar to and why", async () => {
	fixture.recent = [{ ...favorite(50), openedAt: 1_780_000_000, changedSince: false }];
	const referencedBy = {
		kind: "file" as const,
		chunkId: 500,
		docId: 50,
		fileName: "plan.pdf",
		page: null,
		sectionPath: null,
	};
	fixture.suggested = [
		doc(1),
		doc(2, { seedIsFavorite: true, sameFolder: true }),
		doc(3, { sharedTerms: [], referencedBy }),
	];
	const user = userEvent.setup();
	render(<MainWindow />);
	const recent = await screen.findByRole("region", { name: "Recently opened" });
	await waitFor(() => expect(names()).toEqual(["Doc 1.pdf", "Doc 2.pdf", "Doc 3.pdf"]));
	expect(texts(".doc-list-note")).toEqual([
		"Similar to plan.pdf · Shared keywords: budget, travel",
		"Similar to your favorite plan.pdf · Same folder · Shared keywords: budget, travel",
		"Referenced in plan.pdf",
	]);
	expect(recent.nextElementSibling).toBe(list());
	await user.click(screen.getByRole("button", { name: /^Doc 2\.pdf/ }));
	expect(calls("open_source")).toEqual([
		{ chunkId: 20, mode: "in_app", terms: ["budget", "travel"] },
	]);
});

it("shows nothing when there are none or they cannot be read", async () => {
	render(<MainWindow />);
	await waitFor(() => expect(calls("suggested_docs").length).toBeGreaterThan(0));
	expect(list()).toBeNull();
	fixture.suggested = [doc(1)];
	focus();
	await waitFor(() => expect(names()).toEqual(["Doc 1.pdf"]));
	fixture.fail.suggested_docs = "internal";
	focus();
	await waitFor(() => expect(list()).toBeNull());
});

it("reloads on a folder change and when a favorite is removed on the page", async () => {
	fixture.favorites = [favorite(50), favorite(51)];
	fixture.suggested = [doc(1)];
	const user = userEvent.setup();
	render(<MainWindow />);
	await waitFor(() => expect(names()).toEqual(["Doc 1.pdf"]));
	fixture.suggested = [doc(2)];
	await act(() => emit("folders://changed"));
	await waitFor(() => expect(names()).toEqual(["Doc 2.pdf"]));
	fixture.suggested = [doc(3)];
	await user.click(screen.getByRole("button", { name: "Favorite: Favorite 50.pdf" }));
	await waitFor(() => expect(names()).toEqual(["Doc 3.pdf"]));
});

it("a reply that a newer one overtook is dropped", async () => {
	render(<MainWindow />);
	await waitFor(() => expect(calls("suggested_docs").length).toBeGreaterThan(0));
	const replies: ((d: SuggestedDoc[]) => void)[] = [];
	invoke.mockRestore();
	const mocked = internals().invoke.bind(internals());
	vi.spyOn(internals(), "invoke").mockImplementation((cmd, args) =>
		cmd === "suggested_docs" ? new Promise((r) => replies.push(r)) : mocked(cmd, args),
	);
	focus();
	focus();
	await act(async () => replies[1]?.([doc(6)]));
	await act(async () => replies[0]?.([doc(5)]));
	expect(names()).toEqual(["Doc 6.pdf"]);
});
