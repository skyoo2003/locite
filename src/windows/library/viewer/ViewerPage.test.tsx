// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
// The viewer on the harness's mocked IPC; pdf.js itself is replaced by pages of a fixed size.
import { render, screen, waitFor } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { baseFixture } from "../../../dev/fixtures/state";
import { NOTES_STALE_VIEW, NOTES_VIEW } from "../../../dev/fixtures/viewer";
import { type Fixture, installMockIpc } from "../../../dev/mockIpc";
import type { SourceView } from "../../../ipc/SourceView";
import { sha256Hex } from "./geometry";
import { ViewerPage } from "./ViewerPage";

vi.mock("./pdf", () => ({
	openPdf: async () => ({
		numPages: 3,
		page: async (_n: number, scale: number) => ({
			width: 600 * scale,
			height: 800 * scale,
			scale,
			render: async () => {},
		}),
		destroy: () => {},
	}),
}));

const BYTES = new TextEncoder().encode("%PDF-1.7 a scanned contract");
let f: Fixture;
beforeEach(() => {
	f = baseFixture();
});

const pdf = async (indexed: string): Promise<SourceView> => ({
	kind: "pdf",
	docId: 1,
	fileName: "contract.pdf",
	page: 2,
	rects: [[0.1, 0.25, 0.6, 0.5]],
	sha256: indexed,
});

const open = (view: SourceView) => {
	f.sources[5] = { view, file: async () => BYTES.slice().buffer };
	installMockIpc("main", f);
	const favorites = { docs: [], load: async () => {}, set: async () => true };
	return render(
		<ViewerPage chunkId={5} terms={["notice"]} favorites={favorites} />,
	);
};

// The scroll runs in an effect, which can come after the text a test waits for, so wait for it too.
const spyOnScroll = () => {
	const scrolled: Element[] = [];
	vi.spyOn(Element.prototype, "scrollIntoView").mockImplementation(function (
		this: Element,
	) {
		scrolled.push(this);
	});
	return scrolled;
};

it("lights the chunk on its page when the file is the one indexed", async () => {
	const { container } = open(await pdf(await sha256Hex(BYTES)));
	const box = await waitFor(() => {
		const el = container.querySelector<HTMLElement>(
			'[data-page="2"] .viewer-highlight',
		);
		if (!el) throw new Error("no highlight yet");
		return el;
	});
	// happy-dom has no layout, so the page keeps scale 1: 600 x 800 px.
	expect([box.style.left, box.style.top, box.style.width, box.style.height]).toEqual([
		"60px",
		"200px",
		"300px",
		"200px",
	]);
	expect(container.querySelectorAll(".viewer-highlight")).toHaveLength(1);
	expect(screen.queryByText(/changed after it was indexed/)).toBeNull();
});

it("warns and lights nothing when the file changed after indexing, but still shows its page", async () => {
	const scrolled = spyOnScroll();
	const { container } = open(await pdf("0".repeat(64)));
	await screen.findByText(/changed after it was indexed/);
	await waitFor(() => expect(container.querySelectorAll(".viewer-page")).toHaveLength(3));
	expect(container.querySelector(".viewer-highlight")).toBeNull();
	await waitFor(() =>
		expect(scrolled.at(-1)?.getAttribute("data-page")).toBe("2"),
	);
});

it("draws a text file's structure and scrolls to the first cited run", async () => {
	const scrolled = spyOnScroll();
	const { container } = open(NOTES_VIEW);
	await screen.findByRole("heading", { level: 1, name: "office-move.md" });
	screen.getByRole("heading", { level: 2, name: "Office move" });
	screen.getByRole("heading", { level: 3, name: "Budget" });
	screen.getByRole("columnheader", { name: "Amount" });
	screen.getByRole("cell", { name: "12,000" });
	const text = (selector: string) =>
		[...container.querySelectorAll(selector)].map((el) => el.textContent);
	expect(text("strong")).toEqual(["30 June", "18,500"]);
	expect(text("em")).toEqual(["Book the lift"]);
	expect(text(".viewer-marker")).toEqual(["1.", "2.", "•", "•"]);
	expect(text("blockquote p")).toEqual(["Who keeps the spare keys after the handover?"]);
	expect(text("pre")).toEqual(["keys:\n  front: 2\n  store: 1\n", "<!-- ask facilities -->"]);
	expect(text("mark.viewer-chunk")).toEqual([
		"The move budget is ",
		"18,500",
		", with 2,000 kept back for repairs.",
		"Item",
		"Amount",
		"Movers",
		"12,000",
	]);
	await waitFor(() =>
		expect(scrolled.map((el) => el.textContent)).toEqual(["The move budget is "]),
	);
	expect(screen.queryByText(/changed after it was indexed/)).toBeNull();
});

it("shows a changed text file from its section's heading, with nothing marked", async () => {
	const scrolled = spyOnScroll();
	const { container } = open(NOTES_STALE_VIEW);
	await screen.findByText(/changed after it was indexed/);
	expect(container.querySelector("mark")).toBeNull();
	await waitFor(() =>
		expect(scrolled.map((el) => el.textContent)).toEqual(["Budget"]),
	);
});

it("offers the default app when the file is too large to show", async () => {
	f.fail.source_view = "source_too_large";
	open(await pdf(""));
	await screen.findByText(/too large to show here/);
	screen.getByRole("button", { name: "Open in Default App" });
});
