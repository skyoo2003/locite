// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
// The star buttons and the Favorites list on the harness's mocked IPC.
import { emit } from "@tauri-apps/api/event";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, type MockInstance, vi } from "vitest";
import { baseFixture } from "../../dev/fixtures/state";
import { NOTES_VIEW } from "../../dev/fixtures/viewer";
import { installMockIpc } from "../../dev/mockIpc";
import type { FavoriteDoc } from "../../ipc/FavoriteDoc";
import { MainWindow } from "./MainWindow";

const doc = (docId: number): FavoriteDoc => ({
	docId,
	chunkId: docId * 10,
	fileName: `Doc ${docId}.pdf`,
	folderLabel: "Work",
});

let invoke: MockInstance;
const calls = (cmd: string) =>
	invoke.mock.calls.filter(([c]) => c === cmd).map(([, args]) => args);
const list = () => screen.queryByRole("region", { name: "Favorites" });
const names = () =>
	[...(list()?.querySelectorAll(".doc-list-name") ?? [])].map((e) => e.textContent);
const star = () => screen.findByRole("button", { name: "Favorite" }, { timeout: 2000 });
const pressed = async () => (await star()).getAttribute("aria-pressed");
const rowStar = (docId: number) =>
	screen.getByRole("button", { name: `Favorite: Doc ${docId}.pdf` });
const field = () => screen.getByRole("combobox");

let fixture = baseFixture();
beforeEach(() => {
	fixture = baseFixture();
	installMockIpc("main", fixture);
	const internals = (
		window as unknown as { __TAURI_INTERNALS__: { invoke(): unknown } }
	).__TAURI_INTERNALS__;
	invoke = vi.spyOn(internals, "invoke");
});

it("the star on a result adds its document to the list, and takes it off again", async () => {
	const user = userEvent.setup();
	render(<MainWindow />);
	await user.type(field(), "budget");
	expect(await pressed()).toBe("false");
	await user.click(await star());
	await waitFor(async () => expect(await pressed()).toBe("true"));
	const name = fixture.favorites[0]?.fileName;
	await user.clear(field());
	expect(names()).toEqual([name]);
	await user.type(field(), "budget");
	await user.click(await star());
	await waitFor(async () => expect(await pressed()).toBe("false"));
	await user.clear(field());
	expect(list()).toBeNull();
	const docId = calls("set_favorite")[0]?.docId;
	expect(calls("set_favorite")).toEqual([
		{ docId, on: true },
		{ docId, on: false },
	]);
});

it("the viewer's star is the same one", async () => {
	fixture.sources[7] = { view: NOTES_VIEW, file: async () => new ArrayBuffer(0) };
	const user = userEvent.setup();
	render(<MainWindow />);
	await act(() => emit("viewer://open", { chunkId: 7, terms: [] }));
	expect(await pressed()).toBe("false");
	await user.click(await star());
	await waitFor(async () => expect(await pressed()).toBe("true"));
	await user.click(screen.getByRole("button", { name: "Back" }));
	await waitFor(() => expect(names()).toEqual([fixture.favorites[0]?.fileName]));
});

it("lists every favorite above the recent documents, and a row opens its document", async () => {
	fixture.favorites = Array.from({ length: 12 }, (_, i) => doc(i + 1));
	fixture.recent = [{ ...doc(50), openedAt: 1_780_000_000, changedSince: false }];
	const user = userEvent.setup();
	render(<MainWindow />);
	const recent = await screen.findByRole("region", { name: "Recently opened" });
	await waitFor(() => expect(names()).toHaveLength(12));
	expect(
		(list() as HTMLElement).compareDocumentPosition(recent) &
			Node.DOCUMENT_POSITION_FOLLOWING,
	).toBeTruthy();
	expect(within(recent).queryByRole("button", { name: /^Favorite/ })).toBeNull();
	await user.click(screen.getByRole("button", { name: /^Doc 2\.pdf/ }));
	expect(calls("open_source")).toEqual([{ chunkId: 20, mode: "in_app", terms: [] }]);
});

it("removing rows with the keyboard moves focus to the next star, then to the search field", async () => {
	fixture.favorites = [doc(1), doc(2), doc(3)];
	const user = userEvent.setup();
	render(<MainWindow />);
	await waitFor(() => expect(names()).toHaveLength(3));
	expect(rowStar(2).getAttribute("aria-pressed")).toBe("true");
	rowStar(2).focus();
	await user.keyboard("{Enter}");
	await waitFor(() => expect(names()).toEqual(["Doc 1.pdf", "Doc 3.pdf"]));
	expect(document.activeElement).toBe(rowStar(3));
	await user.keyboard(" ");
	await waitFor(() => expect(names()).toEqual(["Doc 1.pdf"]));
	expect(document.activeElement).toBe(rowStar(1));
	await user.keyboard("{Enter}");
	await waitFor(() => expect(list()).toBeNull());
	expect(document.activeElement).toBe(field());
});

it("a save that fails says so and leaves the star and the list as they were", async () => {
	fixture.favorites = [doc(50)];
	fixture.fail.set_favorite = "internal";
	const user = userEvent.setup();
	render(<MainWindow />);
	await waitFor(() => expect(names()).toEqual(["Doc 50.pdf"]));
	await user.click(rowStar(50));
	expect((await screen.findByRole("alert")).textContent).toContain(
		"Could not save the favorite",
	);
	expect(names()).toEqual(["Doc 50.pdf"]);
	await user.type(field(), "budget");
	await user.click(await star());
	expect(await screen.findByRole("alert")).toBeTruthy();
	expect(await pressed()).toBe("false");
	fixture.fail = {};
	await user.click(await star());
	await waitFor(async () => expect(await pressed()).toBe("true"));
	expect(screen.queryByRole("alert")).toBeNull();
});

it("reloads on focus and folder changes, and keeps the list when it cannot be read", async () => {
	fixture.favorites = [doc(1)];
	render(<MainWindow />);
	await waitFor(() => expect(names()).toEqual(["Doc 1.pdf"]));
	fixture.favorites = [doc(2)];
	act(() => void window.dispatchEvent(new Event("focus")));
	await waitFor(() => expect(names()).toEqual(["Doc 2.pdf"]));
	fixture.favorites = [doc(3)];
	await act(() => emit("folders://changed"));
	await waitFor(() => expect(names()).toEqual(["Doc 3.pdf"]));
	fixture.fail.favorites = "internal";
	const before = calls("favorites").length;
	await act(async () => void window.dispatchEvent(new Event("focus")));
	expect(calls("favorites")).toHaveLength(before + 1);
	expect(names()).toEqual(["Doc 3.pdf"]);
});

it("a reply that a newer one overtook is dropped", async () => {
	render(<MainWindow />);
	await waitFor(() => expect(calls("favorites").length).toBeGreaterThan(0));
	const replies: ((d: FavoriteDoc[]) => void)[] = [];
	const internals = (
		window as unknown as {
			__TAURI_INTERNALS__: { invoke(cmd: string, args: unknown): Promise<unknown> };
		}
	).__TAURI_INTERNALS__;
	invoke.mockRestore();
	const mocked = internals.invoke.bind(internals);
	vi.spyOn(internals, "invoke").mockImplementation((cmd, args) =>
		cmd === "favorites" ? new Promise((r) => replies.push(r)) : mocked(cmd, args),
	);
	act(() => void window.dispatchEvent(new Event("focus")));
	act(() => void window.dispatchEvent(new Event("focus")));
	await act(async () => replies[1]?.([doc(6)]));
	await act(async () => replies[0]?.([doc(5)]));
	expect(names()).toEqual(["Doc 6.pdf"]);
});
