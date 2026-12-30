// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
// The viewer on the harness's mocked IPC; pdf.js itself is replaced by pages of a fixed size.
import { act, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { baseFixture } from "../../../dev/fixtures/state";
import { NOTES_STALE_VIEW, NOTES_VIEW } from "../../../dev/fixtures/viewer";
import { type Fixture, installMockIpc } from "../../../dev/mockIpc";
import type { SourceView } from "../../../ipc/SourceView";
import { sha256Hex } from "./geometry";
import { ViewerPage } from "./ViewerPage";

/** The mocked PDF: its pages' sizes at scale 1 (null cannot be read), and what was drawn. */
const book = vi.hoisted(() => ({
	sizes: [] as ({ width: number; height: number } | null)[],
	read: new Set<number>(),
	drawn: [] as [page: number, scale: number][],
	cancelled: [] as number[],
	/** Pages whose drawing never ends by itself. */
	slow: new Set<number>(),
	/** Reading a page waits for this. */
	gate: Promise.resolve(),
}));
vi.mock("./pdf", () => ({
	openPdf: async () => ({
		numPages: book.sizes.length,
		page: async (n: number) => {
			const size = book.sizes[n - 1];
			if (!book.read.has(n)) await book.gate;
			if (!size) throw new Error("bad page");
			book.read.add(n);
			return {
				...size,
				draw: (canvas: HTMLCanvasElement, scale: number) => {
					book.drawn.push([n, scale]);
					canvas.width = size.width * scale;
					let cancel = () => {};
					const done = new Promise<void>((resolve, reject) => {
						cancel = () => {
							if (book.slow.has(n)) book.cancelled.push(n);
							reject(new Error("cancelled"));
						};
						if (!book.slow.has(n)) resolve();
					});
					return { done, cancel };
				},
				text: (layer: HTMLElement) => {
					layer.innerHTML = `<span>notice ${n}</span>`;
					return { done: Promise.resolve(), cancel: () => {} };
				},
				cleanup: () => {},
			};
		},
		destroy: () => {},
	}),
}));

const BYTES = new TextEncoder().encode("%PDF-1.7 a scanned contract");
let f: Fixture;
beforeEach(() => {
	f = baseFixture();
	book.sizes = Array.from({ length: 3 }, () => ({ width: 600, height: 800 }));
	book.read.clear();
	book.drawn = [];
	book.cancelled = [];
	book.slow.clear();
	book.gate = Promise.resolve();
});
afterEach(() => {
	vi.restoreAllMocks();
	vi.unstubAllGlobals();
});

const pdf = async (indexed: string, page = 2): Promise<SourceView> => ({
	kind: "pdf",
	docId: 1,
	fileName: "contract.pdf",
	page,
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

it("draws a heading's number in the heading", async () => {
	if (NOTES_VIEW.kind !== "text") throw new Error("not a text file");
	const { container } = open({
		...NOTES_VIEW,
		blocks: NOTES_VIEW.blocks.map((b) =>
			b.body.kind === "heading" && b.body.runs[0]?.text === "Budget" ? { ...b, marker: "제2조" } : b,
		),
	});
	await screen.findByRole("heading", { level: 3, name: "제2조 Budget" });
	expect(container.querySelectorAll(".viewer-marker")).toHaveLength(4);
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

const GAP = 16;
/** happy-dom lays nothing out, so this stacks the pages by their style heights in a scroller. */
function fakeLayout(room: { width: number; height: number }) {
	let resized = () => {};
	vi.stubGlobal(
		"ResizeObserver",
		class {
			constructor(report: () => void) {
				resized = report;
			}
			observe() {}
			disconnect() {}
		},
	);
	const height = (el: Element) => Number.parseFloat((el as HTMLElement).style.height);
	const box = (el: Element): DOMRect => {
		const sheet = el.closest(".viewer-page");
		if (!sheet) return new DOMRect(0, 0, room.width, room.height);
		const scroller = sheet.parentElement as HTMLElement;
		let top = -scroller.scrollTop;
		for (const page of scroller.querySelectorAll(".viewer-page")) {
			if (page === sheet) break;
			top += height(page) + GAP;
		}
		return el === sheet
			? new DOMRect(0, top, 0, height(sheet))
			: new DOMRect(
					0,
					top + Number.parseFloat((el as HTMLElement).style.top),
					0,
					height(el),
				);
	};
	vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (
		this: Element,
	) {
		return box(this);
	});
	vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(() => room.width);
	vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockImplementation(
		() => room.height,
	);
	vi.spyOn(Element.prototype, "scrollIntoView").mockImplementation(function (
		this: Element,
		how,
	) {
		const { top, height: own } = box(this);
		const centred = typeof how === "object" && how.block === "center";
		const scroller = this.closest(".viewer-pages") as HTMLElement;
		scroller.scrollTop += centred ? top + own / 2 - room.height / 2 : top;
	});
	return {
		resize: (width: number) => {
			room.width = width;
			act(() => resized());
		},
	};
}
const sheet = (container: HTMLElement, n: number) =>
	container.querySelector(`[data-page="${n}"]`) as HTMLElement;
const top = (container: HTMLElement, n: number) =>
	sheet(container, n).getBoundingClientRect().top;
const drawnPages = (container: HTMLElement) =>
	[...container.querySelectorAll<HTMLElement>(".viewer-page:has(canvas)")].map((el) =>
		Number(el.dataset.page),
	);
const ready = (container: HTMLElement, n: number) =>
	waitFor(() => expect(sheet(container, n)?.dataset.rendered).toBe("true"));
const scrollTo = (container: HTMLElement, n: number) => {
	const scroller = sheet(container, n).parentElement as HTMLElement;
	scroller.scrollTop += top(container, n);
	scroller.dispatchEvent(new Event("scroll"));
};
const pages = (n: number) => Array.from({ length: n }, () => ({ width: 600, height: 800 }));
// 648 px of room is scale 1, after the 48 px margin.
const ROOM = () => ({ width: 648, height: 700 });

it("draws the cited page first, then three pages on each side, and drops the far ones", async () => {
	fakeLayout(ROOM());
	book.sizes = pages(30);
	const { container } = open(await pdf(await sha256Hex(BYTES), 10));
	await waitFor(() => expect(drawnPages(container)).toEqual([7, 8, 9, 10, 11, 12, 13]));
	expect(book.drawn[0]?.[0]).toBe(10);
	expect(Math.max(...book.read)).toBeLessThan(15);

	const old = sheet(container, 10).querySelector("canvas") as HTMLCanvasElement;
	scrollTo(container, 25);
	await ready(container, 25);
	await waitFor(() => expect(Math.min(...drawnPages(container))).toBe(22));
	expect(old.width).toBe(0);
	expect(sheet(container, 10).querySelector(".textLayer")?.childNodes).toHaveLength(0);
	expect(sheet(container, 10).dataset.rendered).toBeUndefined();

	scrollTo(container, 10);
	await ready(container, 10);
	expect(sheet(container, 10).querySelector("mark")?.textContent).toBe("notice");
});

it("cancels the drawing of a page that left the view, and goes on with the next", async () => {
	fakeLayout(ROOM());
	book.sizes = pages(30);
	book.slow.add(10);
	const { container } = open(await pdf(await sha256Hex(BYTES), 10));
	await waitFor(() => expect(book.drawn.map(([n]) => n)).toEqual([10]));
	scrollTo(container, 25);
	await ready(container, 25);
	expect(book.cancelled).toEqual([10]);
});

it("fits the pages to a new window size and keeps the middle of the view in place", async () => {
	const { resize } = fakeLayout(ROOM());
	book.sizes = pages(30);
	const { container } = open(await pdf(await sha256Hex(BYTES), 10));
	await ready(container, 10);
	const light = sheet(container, 10).querySelector(".viewer-highlight") as HTMLElement;
	const middle = () => {
		const r = light.getBoundingClientRect();
		return r.top + r.height / 2;
	};
	expect(middle()).toBeCloseTo(350, 0);
	const canvas = sheet(container, 10).querySelector("canvas");

	resize(948);
	expect(sheet(container, 10).style.width).toBe("900px");
	expect([light.style.left, light.style.top, light.style.width, light.style.height]).toEqual([
		"90px",
		"300px",
		"450px",
		"300px",
	]);
	expect(middle()).toBeCloseTo(350, 0);
	// The old picture stays until the new one is ready.
	expect(sheet(container, 10).querySelector("canvas")).toBe(canvas);
	await waitFor(() => expect(book.drawn).toContainEqual([10, 1.5]));
	await waitFor(() =>
		expect(sheet(container, 10).querySelector("canvas")?.width).toBe(900),
	);
});

it("lands on the last page of mixed sizes, and a real size does not move what is read", async () => {
	fakeLayout(ROOM());
	// Every third page is wide, and page 1 is not.
	book.sizes = pages(40).map((s, i) => (i % 3 === 2 ? { width: 1200, height: 800 } : s));
	const { container } = open(await pdf(await sha256Hex(BYTES), 40));
	await ready(container, 40);
	const light = sheet(container, 40).querySelector(".viewer-highlight") as Element;
	expect(light.getBoundingClientRect().top).toBeCloseTo(250, 0);
	expect(book.read.has(20)).toBe(false);
	expect(sheet(container, 21).style.height).toBe("800px");

	scrollTo(container, 25);
	await ready(container, 25);
	// Pages 24 and 27 took their real size, and page 25 did not move.
	expect(sheet(container, 24).style.height).toBe("400px");
	expect(top(container, 25)).toBeCloseTo(0, 0);
});

it("keeps a scroll that a page's size arrives in the middle of", async () => {
	fakeLayout(ROOM());
	book.sizes = pages(40).map((s, i) => (i === 12 ? { width: 600, height: 500 } : s));
	const { container } = open(await pdf(await sha256Hex(BYTES), 20));
	await ready(container, 20);
	let open13 = () => {};
	book.gate = new Promise((r) => {
		open13 = r;
	});
	scrollTo(container, 16);
	await waitFor(() => expect(sheet(container, 13).querySelector(".textLayer")).toBeTruthy());
	// The reader goes on, and the browser has not told the page yet.
	const untold = (e: Event) => e.stopPropagation();
	document.addEventListener("scroll", untold, { capture: true });
	const scroller = sheet(container, 16).parentElement as HTMLElement;
	scroller.scrollTop += 60;
	open13();
	await waitFor(() => expect(sheet(container, 13).style.height).toBe("500px"));
	document.removeEventListener("scroll", untold, { capture: true });
	expect(top(container, 16)).toBeCloseTo(-60, 0);
});

it("keeps the text of a far page while it is inside the selection", async () => {
	fakeLayout(ROOM());
	book.sizes = pages(30);
	const { container } = open(await pdf(await sha256Hex(BYTES), 10));
	await ready(container, 11);
	const text = (n: number) => sheet(container, n).querySelector(".textLayer");
	act(() => {
		document.getSelection()?.setBaseAndExtent(text(10) as Element, 0, text(11) as Element, 1);
		document.dispatchEvent(new Event("selectionchange"));
	});
	scrollTo(container, 25);
	await ready(container, 25);
	expect(drawnPages(container)).not.toContain(10);
	expect(text(10)?.textContent).toBe("notice 10");
	expect(text(9)).toBeNull();
	act(() => {
		document.getSelection()?.removeAllRanges();
		document.dispatchEvent(new Event("selectionchange"));
	});
	// The highlight keeps the cited page's layers, now empty.
	await waitFor(() => expect(text(10)?.textContent).toBe(""));
	expect(text(11)).toBeNull();
});

it("leaves a page it cannot read blank and shows the others", async () => {
	fakeLayout(ROOM());
	book.sizes = pages(5);
	book.sizes[2] = null;
	const { container } = open(await pdf(await sha256Hex(BYTES), 2));
	await ready(container, 4);
	expect(sheet(container, 3).dataset.rendered).toBeUndefined();
	expect(sheet(container, 3).style.height).toBe("800px");
	expect(screen.queryByText(/can.t show/i)).toBeNull();
});
