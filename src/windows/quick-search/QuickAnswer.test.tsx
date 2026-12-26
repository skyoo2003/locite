// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { searchFixtures } from "../../dev/fixtures/documents";
import type { AskState } from "../../lib/quickSearch";
import { QuickAnswer } from "./QuickAnswer";

const hits = searchFixtures("budget").hits;
const noop = () => {};

function renderAsk(ask: AskState, airGap: boolean | null = true, shown = hits) {
	return render(
		<QuickAnswer
			ask={ask}
			hint
			question="budget"
			hits={shown}
			airGap={airGap}
			onAirGap={noop}
			onCite={noop}
			onStop={noop}
			onOpenModels={noop}
			onSummarizeAnyway={noop}
		/>,
	);
}

describe("QuickAnswer", () => {
	it("shows the question and a typing indicator before the first checked sentence", () => {
		const { container } = renderAsk({ kind: "running", sentences: [] });
		expect(
			container.querySelector('[data-side="question"]')?.textContent,
		).toContain("budget");
		expect(container.querySelector(".chat-typing")?.textContent).toBe(
			"Writing the answer…",
		);
		expect(screen.getByRole("button", { name: "Stop" })).toBeDefined();
		expect(container.querySelector(".answer-text")).toBeNull();
	});

	it("dims checked sentences while the answer runs and keeps them from screen readers", () => {
		const hit = hits[0];
		if (!hit) throw new Error("fixture has no hits");
		const { container } = renderAsk({
			kind: "running",
			sentences: [{ text: "So far.", citations: [hit.chunkId] }],
		});
		const text = container.querySelector(".answer-text");
		expect(text?.textContent).toContain("So far.");
		expect(text?.hasAttribute("data-provisional")).toBe(true);
		expect(text?.getAttribute("aria-hidden")).toBe("true");
		expect(text?.querySelector(".source-chip")?.getAttribute("tabindex")).toBe("-1");
		expect(container.textContent).toContain("Checking sources…");
	});

	it("says how many shown sentences the checks removed, also when nothing was found", () => {
		const { container } = renderAsk({
			kind: "done",
			answer: { status: "not_found", dropped: 0, versionValues: [], sentences: [] },
			withdrawn: 2,
		});
		expect(container.textContent).toContain("Not found in the provided local documents");
		expect(container.textContent).toContain("2 sentences were removed after checking their sources.");
	});

	it("points to a more recently modified version of a cited document", () => {
		const [a, b, c] = hits;
		if (!a || !b || !c) throw new Error("fixture has too few hits");
		const old = { ...a, docId: 1, versionGroup: 1, modified: 1 };
		const newest = { ...b, docId: 2, versionGroup: 1, modified: 2 };
		const other = { ...c, docId: 3, versionGroup: 3, modified: 3 };
		const note = (cited: number) => {
			const { container, unmount } = renderAsk(
				{
					kind: "done",
					answer: {
						status: "ok",
						dropped: 0,
						versionValues: [],
						sentences: [{ text: "Cited.", citations: [cited] }],
					},
					withdrawn: 0,
				},
				true,
				[old, newest, other],
			);
			const text = container.querySelector(".answer-text + p")?.textContent;
			unmount();
			return text;
		};
		expect(note(old.chunkId)).toContain("A more recently modified version was also found:");
		expect(note(old.chunkId)).toContain(`[2]${newest.fileName}`);
		expect(note(newest.chunkId)).toBeUndefined();
		expect(note(other.chunkId)).toBeUndefined();
	});

	it("shows a value that another version states differently, with its source", () => {
		const [a, b] = hits;
		if (!a || !b) throw new Error("fixture has too few hits");
		const { container } = renderAsk({
			kind: "done",
			answer: {
				status: "ok",
				dropped: 0,
				versionValues: [{ cited: "30 days", other: "60 days", otherChunkId: b.chunkId }],
				sentences: [{ text: "Cited.", citations: [a.chunkId] }],
			},
			withdrawn: 0,
		});
		expect(container.textContent).toContain(
			`The cited version says 30 days. Another version says 60 days: [2]${b.fileName}`,
		);
	});

	it("puts a source chip after each cited sentence and keeps the AI label", () => {
		const hit = hits[0];
		if (!hit) throw new Error("fixture has no hits");
		const { container } = renderAsk({
			kind: "done",
			answer: {
				status: "ok",
				dropped: 0,
				versionValues: [],
				sentences: [{ text: "Cited.", citations: [hit.chunkId] }],
			},
			withdrawn: 0,
		});
		const text = container.querySelector(".answer-text");
		expect(text?.textContent).toContain("Cited.");
		expect(text?.querySelector(".source-chip")?.textContent).toContain("[1]");
		expect(container.querySelector(".ai-label")).not.toBeNull();
		expect(text?.hasAttribute("data-provisional")).toBe(false);
		expect(container.textContent).not.toContain("removed after checking");
	});

	it("hides the Air-Gap indicator until its state is known", () => {
		const { container } = renderAsk({ kind: "idle" }, null);
		expect(container.querySelector(".airgap")).toBeNull();
		expect(container.querySelector('[data-side="question"]')).toBeNull();
	});

	it("shows Air-Gap as a shield alone, named by its state", () => {
		renderAsk({ kind: "idle" }, false);
		const shield = screen.getByRole("button", { name: "Air-Gap Off" });
		expect(shield.textContent).toBe("");
		expect(shield.title).toBe("Air-Gap Off");
	});
});
