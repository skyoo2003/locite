// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
// The viewer on the harness's mocked IPC; pdf.js itself is replaced by pages of a fixed size.
import { render, screen, waitFor } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
import { baseFixture } from "../../../dev/fixtures/state";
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
	fileName: "contract.pdf",
	page: 2,
	rects: [[0.1, 0.25, 0.6, 0.5]],
	sha256: indexed,
});

const open = (view: SourceView) => {
	f.sources[5] = { view, file: async () => BYTES.slice().buffer };
	installMockIpc("main", f);
	return render(<ViewerPage chunkId={5} terms={["notice"]} />);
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
	const scrolled: Element[] = [];
	vi.spyOn(Element.prototype, "scrollIntoView").mockImplementation(function (
		this: Element,
	) {
		scrolled.push(this);
	});
	const { container } = open(await pdf("0".repeat(64)));
	await screen.findByText(/changed after it was indexed/);
	await waitFor(() => expect(container.querySelectorAll(".viewer-page")).toHaveLength(3));
	expect(container.querySelector(".viewer-highlight")).toBeNull();
	await waitFor(() =>
		expect(scrolled.at(-1)?.getAttribute("data-page")).toBe("2"),
	);
});

it("marks the chunk's range in a text file", async () => {
	const text = "# Plan\n\n가격 😀 intro.\n\n## Budget\n\nThe budget is 12,000.";
	const chunk = "The budget is 12,000.";
	const at = text.indexOf(chunk);
	open({
		kind: "text",
		fileName: "plan.md",
		text,
		range: [at, at + chunk.length],
		section: "Plan > Budget",
		stale: false,
	});
	const mark = await screen.findByText(chunk, { selector: "mark" });
	expect(mark.className).toBe("viewer-chunk");
	expect(screen.queryByText(/changed after it was indexed/)).toBeNull();
});

it("offers the default app when the file is too large to show", async () => {
	f.fail.source_view = "source_too_large";
	open(await pdf(""));
	await screen.findByText(/too large to show here/);
	screen.getByRole("button", { name: "Open in Default App" });
});
