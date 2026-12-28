// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
// The Ask page on the harness's mocked IPC: each state, follow-ups, and the ended reset.
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { emit } from "@tauri-apps/api/event";
import { beforeEach, expect, it, type MockInstance, vi } from "vitest";
import { baseFixture, llm } from "../../dev/fixtures/state";
import { type Fixture, installMockIpc } from "../../dev/mockIpc";
import type { SearchHit } from "../../ipc/SearchHit";
import { AskPage, askReducer, initialAsk } from "./AskPage";

let invoke: MockInstance;
let f: Fixture;
const calls = (cmd: string) =>
	invoke.mock.calls.filter(([c]) => c === cmd).map(([, args]) => args);

beforeEach(() => {
	f = baseFixture();
	f.settings.airGap = false;
	f.models = f.models.map((m) => (m.kind === "llm" ? llm(true) : m));
});

function renderPage(
	opts: { folders?: number | null; airGap?: boolean; partial?: string; onCite?: (h: SearchHit) => void } = {},
) {
	installMockIpc("main", f);
	const internals = (window as unknown as { __TAURI_INTERNALS__: { invoke(): unknown } })
		.__TAURI_INTERNALS__;
	invoke = vi.spyOn(internals, "invoke");
	return render(
		<AskPage
			folders={opts.folders === undefined ? 3 : opts.folders}
			airGap={opts.airGap ?? false}
			partial={opts.partial ?? null}
			onAddFolder={() => {}}
			onCite={opts.onCite ?? (() => {})}
		/>,
	);
}

const field = () => screen.getByRole("searchbox", { name: "Question" });
async function ask(text: string) {
	const user = userEvent.setup();
	await user.clear(field());
	await user.type(field(), `${text}{Enter}`);
}
const banner = () => document.querySelector(".ask-thread .banner")?.textContent ?? "";

it("says what answers come from before a question, and asks for a folder with none", () => {
	const { unmount } = renderPage();
	expect(screen.getByText("Ask about your documents")).toBeTruthy();
	expect(screen.getByRole("button", { name: "New Chat" })).toHaveProperty("disabled", true);
	unmount();
	renderPage({ folders: 0 });
	expect(screen.getByText("Add a folder to ask about its documents")).toBeTruthy();
	expect(screen.getByRole("button", { name: "Add Folder…" })).toBeTruthy();
});

it("says that answers may miss text while any is still to index", () => {
	const text = "Still reading scans, 3 pages left. Results may be incomplete.";
	const { unmount } = renderPage({ partial: text });
	expect(screen.getByText(text)).toBeTruthy();
	unmount();
	renderPage();
	expect(screen.queryByText(/^Still/)).toBeNull();
});

it("answers with cited sentences, and a citation opens its hit", async () => {
	const onCite = vi.fn();
	renderPage({ onCite });
	await ask("budget");
	const chip = await waitFor(() => {
		const c = document.querySelector<HTMLButtonElement>(".ask-answer .source-chip");
		if (!c) throw new Error("no chip");
		return c;
	});
	expect(chip.textContent).toContain("[1]");
	expect(document.querySelector(".ai-label")).not.toBeNull();
	expect(document.querySelector('[data-side="question"]')?.textContent).toContain("budget");
	expect(screen.queryByText(/^Searched for/)).toBeNull();
	expect(calls("ask")).toEqual([
		expect.objectContaining({
			query: "budget",
			summarizeAnyway: false,
			turn: { sessionId: expect.any(String), turn: 0 },
		}),
	]);
	await userEvent.setup().click(chip);
	expect(onCite).toHaveBeenCalledWith(expect.objectContaining({ chunkId: expect.any(Number) }));
});

it("sends a follow-up as the next turn of the same session and shows what it searched", async () => {
	renderPage();
	await ask("budget");
	await waitFor(() => expect(document.querySelector(".ask-answer .source-chip")).not.toBeNull());
	await ask("approved");
	await screen.findByText("Searched for: budget approved");
	await waitFor(() => expect(document.querySelectorAll(".ask-answer")).toHaveLength(2));
	const [first, second] = calls("ask") as Array<{ turn: { sessionId: string; turn: number } }>;
	expect(second?.turn).toEqual({ sessionId: first?.turn.sessionId, turn: 1 });
});

it("warns on weak evidence, and Summarize Anyway asks the same turn again", async () => {
	f.evidence = "weak";
	renderPage();
	await ask("budget");
	await waitFor(() => expect(banner()).toContain("only partly match"));
	await userEvent.setup().click(screen.getByRole("button", { name: "Summarize Anyway" }));
	await waitFor(() => expect(document.querySelector(".ask-answer .source-chip")).not.toBeNull());
	const [first, again] = calls("ask") as Array<{
		summarizeAnyway: boolean;
		turn: { sessionId: string; turn: number };
	}>;
	expect(again?.summarizeAnyway).toBe(true);
	expect(again?.turn).toEqual(first?.turn);
});

it("says not found when nothing answers the question", async () => {
	renderPage();
	await ask("zebra");
	const status = await screen.findByRole("status");
	expect(status.textContent).toContain("Not found in the provided local documents");
});

it("points to Settings › Models when a model is missing, saying to import with Air-Gap on", async () => {
	f.models = f.models.map((m) => (m.kind === "llm" ? llm(false) : m));
	const { unmount } = renderPage();
	await ask("budget");
	await waitFor(() => expect(banner()).toContain("Install it in Settings › Models"));
	expect(screen.getByRole("button", { name: "Open Settings › Models" })).toBeTruthy();
	unmount();

	renderPage({ airGap: true });
	await ask("budget");
	await waitFor(() => expect(banner()).toContain("import the model file"));
});

it("says the search model is missing, or that the answer failed", async () => {
	f.fail.ask = "model_missing";
	const { unmount } = renderPage();
	await ask("budget");
	await waitFor(() => expect(banner()).toContain("search model"));
	unmount();

	f.fail.ask = "answer_failed";
	renderPage();
	await ask("budget");
	await waitFor(() => expect(banner()).toContain("Ask again"));
});

it("says an ended session ended, and the next question starts a new one", async () => {
	f.askTurns = 1;
	renderPage();
	await ask("budget");
	await waitFor(() => expect(document.querySelector(".ask-answer .source-chip")).not.toBeNull());
	await ask("approved");
	await waitFor(() => expect(banner()).toContain("Your next question starts a new chat"));
	expect(field()).toHaveProperty("value", "approved");
	await ask("budget");
	await waitFor(() => expect(calls("ask")).toHaveLength(3));
	const asks = calls("ask") as Array<{ turn: { sessionId: string; turn: number } }>;
	expect(asks[2]?.turn.turn).toBe(0);
	expect(asks[2]?.turn.sessionId).not.toBe(asks[0]?.turn.sessionId);
	expect(calls("end_ask_session")).toEqual([{ sessionId: asks[0]?.turn.sessionId }]);
});

it("resets when Rust ends the window's sessions, and New Chat ends the session", async () => {
	renderPage();
	await ask("budget");
	await waitFor(() => expect(document.querySelector(".ask-answer")).not.toBeNull());
	await act(() => emit("ask://ended"));
	await screen.findByText("Ask about your documents");

	await ask("budget");
	await waitFor(() => expect(document.querySelector(".ask-answer")).not.toBeNull());
	const second = (calls("ask")[1] as { turn: { sessionId: string; turn: number } }).turn;
	expect(second.turn).toBe(0);
	expect(second.sessionId).not.toBe(
		(calls("ask")[0] as { turn: { sessionId: string } }).turn.sessionId,
	);
	await userEvent.setup().click(screen.getByRole("button", { name: "New Chat" }));
	expect(calls("end_ask_session")).toEqual([{ sessionId: second.sessionId }]);
	expect(screen.getByText("Ask about your documents")).toBeTruthy();
});

it("puts a stopped question back in the field and keeps the turns", () => {
	let s = initialAsk("s");
	s = askReducer(s, { type: "send", askId: 1, sessionId: "s", question: "budget" });
	s = askReducer(s, { type: "failed", askId: 1, error: { code: "answer_cancelled" } });
	expect(s.request).toEqual({ kind: "idle" });
	expect(s.draft).toBe("budget");
	// A reply for a question that is no longer the latest changes nothing.
	expect(
		askReducer(s, { type: "answered", askId: 0, answer: { sentences: [], dropped: 0, versionValues: [], status: "ok" } }),
	).toBe(s);
});

it("shows checked sentences of the latest question only, and counts the ones the answer drops", () => {
	const a = { text: "A.", citations: [1] };
	const b = { text: "B.", citations: [2] };
	let s = initialAsk("s");
	s = askReducer(s, { type: "send", askId: 2, sessionId: "s", question: "budget" });
	expect(askReducer(s, { type: "sentence", askId: 1, sentence: a })).toBe(s);
	s = askReducer(s, { type: "sentence", askId: 2, sentence: a });
	s = askReducer(s, { type: "sentence", askId: 2, sentence: b });
	expect(s.request.kind === "running" && s.request.provisional).toEqual([a, b]);
	s = askReducer(s, {
		type: "answered",
		askId: 2,
		answer: { sentences: [a], dropped: 1, versionValues: [], status: "ok" },
	});
	expect(s.turns[0]?.withdrawn).toBe(1);
	expect(s.request).toEqual({ kind: "idle" });
});
