// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { searchFixtures } from "../../dev/fixtures/documents";
import type { AskState } from "../../lib/quickSearch";
import { QuickAnswer } from "./QuickAnswer";

const hits = searchFixtures("budget").hits;
const noop = () => {};

function renderAsk(ask: AskState, airGap: boolean | null = true) {
	return render(
		<QuickAnswer
			ask={ask}
			hint
			question="budget"
			hits={hits}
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
	it("shows the question and a typing indicator while the model runs, never partial text", () => {
		const { container } = renderAsk({ kind: "running" });
		expect(
			container.querySelector('[data-side="question"]')?.textContent,
		).toContain("budget");
		expect(container.querySelector(".chat-typing")?.textContent).toBe(
			"Writing the answer…",
		);
		expect(screen.getByRole("button", { name: "Stop" })).toBeDefined();
		expect(container.querySelector(".answer-text")).toBeNull();
	});

	it("puts a source chip after each cited sentence and keeps the AI label", () => {
		const hit = hits[0];
		if (!hit) throw new Error("fixture has no hits");
		const { container } = renderAsk({
			kind: "done",
			answer: {
				status: "ok",
				dropped: 0,
				sentences: [{ text: "Cited.", citations: [hit.chunkId] }],
			},
		});
		const text = container.querySelector(".answer-text");
		expect(text?.textContent).toContain("Cited.");
		expect(text?.querySelector(".source-chip")?.textContent).toContain("[1]");
		expect(container.querySelector(".ai-label")).not.toBeNull();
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
