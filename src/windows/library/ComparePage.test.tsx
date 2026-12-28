// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
// The Compare page on the harness's mocked IPC and its three synthetic contracts.
import { emit } from "@tauri-apps/api/event";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { Profiler } from "react";
import { beforeEach, expect, it, type MockInstance, vi } from "vitest";
import { baseFixture } from "../../dev/fixtures/state";
import { installMockIpc } from "../../dev/mockIpc";
import type { CompareRequest } from "../../ipc/CompareRequest";
import { AskPage } from "./AskPage";
import { ComparePage } from "./ComparePage";
import { MainWindow } from "./MainWindow";

let invoke: MockInstance;
let mockInvoke: (...args: unknown[]) => unknown;
const calls = (cmd: string) =>
	invoke.mock.calls.filter(([c]) => c === cmd).map(([, args]) => args);

beforeEach(() => {
	installMockIpc("main", baseFixture());
	const internals = (window as unknown as { __TAURI_INTERNALS__: { invoke(): unknown } })
		.__TAURI_INTERNALS__;
	mockInvoke = internals.invoke;
	invoke = vi.spyOn(internals, "invoke");
});

const Compare = ({ request }: { request: CompareRequest | null }) => (
	<ComparePage request={request} onPackChange={() => {}} onExportPack={() => {}} />
);
const request = (docIds: number[] | null = null): CompareRequest => ({
	query: "termination notice period",
	filter: "",
	docIds,
});
const columns = () =>
	within(screen.getByRole("group", { name: "Documents" })).getAllByRole("region");

it("shows each contract's source in its own column (DoD)", async () => {
	render(<Compare request={request()} />);
	await waitFor(() => expect(columns()).toHaveLength(3));
	expect(calls("compare")).toEqual([
		expect.objectContaining({ query: "termination notice period", docIds: null, filter: null }),
	]);
	const names = ["Alpha supply agreement.pdf", "Beta service contract.docx", "Gamma license terms.pdf"];
	columns().forEach((col, i) => {
		expect(col.getAttribute("aria-label")).toBe(names[i]);
		expect(within(col).getByRole("heading").textContent).toBe(names[i]);
		expect(col.textContent).toMatch(/Modified \w+ \d+, 2026/);
		// Its own citation number and source: [1] Alpha, [2] Beta, [3] Gamma.
		const chips = within(col).getAllByRole("button").filter((b) => b.classList.contains("source-chip"));
		expect(chips.map((c) => c.textContent)).toContain(
			`[${i + 1}]${["p.7", "12. Term and Termination", "p.4"][i]}`,
		);
	});
	expect(screen.getByText("Found in 3 of 3 documents.")).toBeTruthy();
	expect(screen.getByRole("region", { name: "Summary of differences" }).textContent).toContain(
		"The notice period differs: 30, 60, 90 days.",
	);
	expect(screen.getByRole("button", { name: "Export… ⇧⌘E" })).toHaveProperty(
		"disabled",
		false,
	);
});

it("says a document has nothing on the question instead of showing a snippet", async () => {
	render(<Compare request={request([101, 102, 104])} />);
	await waitFor(() => expect(columns()).toHaveLength(3));
	const delta = columns()[2] as HTMLElement;
	expect(within(delta).getByRole("status").textContent).toBe("Not found in the provided local documents");
	expect(delta.querySelector(".source-chip")).toBeNull();
	expect(screen.getByText("Found in 2 of 3 documents.")).toBeTruthy();
});

it("never shows a sentence whose citations name no shown source (rule 7)", async () => {
	const f = baseFixture();
	const real = f.compare;
	f.compare = (q, ids) => ({
		...real(q, ids),
		diffNotes: [{ text: "Uncited claim.", citations: [999] }],
	});
	installMockIpc("main", f);
	render(<Compare request={request()} />);
	await waitFor(() => expect(columns()).toHaveLength(3));
	expect(screen.queryByText(/Uncited claim/)).toBeNull();
	expect(screen.queryByText("How they differ")).toBeNull();
});

it("moves between columns with ← → and opens a column's source with Return", async () => {
	const user = userEvent.setup();
	render(<Compare request={request()} />);
	await waitFor(() => expect(columns()).toHaveLength(3));
	const [a, b, c] = columns() as [HTMLElement, HTMLElement, HTMLElement];
	expect(document.activeElement).toBe(a);
	expect([a, b, c].map((x) => x.tabIndex)).toEqual([0, -1, -1]);
	await user.keyboard("{ArrowRight}{ArrowRight}{ArrowRight}");
	expect(document.activeElement).toBe(c);
	await user.keyboard("{ArrowLeft}");
	expect(document.activeElement).toBe(b);
	expect([a, b, c].map((x) => x.tabIndex)).toEqual([-1, 0, -1]);
	await user.keyboard("{Enter}");
	expect(calls("open_source")).toEqual([
		{ chunkId: 1020, mode: "in_app", terms: ["notice", "period"] },
	]);
});

it("focuses the first column in the commit that shows the columns", async () => {
	const focused: Array<string | null | undefined> = [];
	// Profiler reports inside the commit, before any effect that runs after paint.
	const onRender = () => {
		if (screen.queryByRole("group", { name: "Documents" }))
			focused.push(document.activeElement?.getAttribute("aria-label"));
	};
	render(
		<Profiler id="compare" onRender={onRender}>
			<Compare request={request()} />
		</Profiler>,
	);
	await waitFor(() => expect(columns()).toHaveLength(3));
	expect(focused[0]).toBe("Alpha supply agreement.pdf");
});

it("copies every citation, numbered as on screen, through the copy guard", async () => {
	const user = userEvent.setup();
	render(<Compare request={request()} />);
	await waitFor(() => expect(columns()).toHaveLength(3));
	await user.click(screen.getByRole("button", { name: "Copy All Citations" }));
	const source = { kind: "citations", chunkIds: [1010, 1020, 1030] };
	expect(calls("preview_copy")).toEqual([{ source }]);
	await waitFor(() => expect(calls("commit_copy")).toEqual([{ source, masked: false, keep: [] }]));
});

it("asks a new question about the same documents from its field", async () => {
	const user = userEvent.setup();
	render(<Compare request={request([101, 104])} />);
	await waitFor(() => expect(columns()).toHaveLength(2));
	const field = screen.getByRole("searchbox", { name: "Question to compare on" });
	await user.clear(field);
	await user.type(field, "confidential{Enter}");
	await waitFor(() =>
		expect(calls("compare").at(-1)).toEqual(
			expect.objectContaining({ query: "confidential", docIds: [101, 104] }),
		),
	);
	// The field keeps focus while the new result arrives.
	expect(document.activeElement).toBe(field);
});

it("shows how to start when nothing was asked", () => {
	render(<Compare request={null} />);
	expect(screen.getByText("Compare documents side by side")).toBeTruthy();
	expect(calls("compare")).toEqual([]);
});

it("shows each column's evidence level and summarizes weak documents only when asked anyway", async () => {
	const f = baseFixture();
	const real = f.compare;
	let asked = 0;
	f.compare = (q, ids) => {
		const r = real(q, ids);
		if (asked++ > 0) return r;
		const columns = r.columns.map((c, i) =>
			i === 1 ? { ...c, evidence: "weak" as const, summary: null } : c,
		);
		return { ...r, columns, weakSkipped: true };
	};
	installMockIpc("main", f);
	const internals = (
		window as unknown as { __TAURI_INTERNALS__: { invoke(): unknown } }
	).__TAURI_INTERNALS__;
	invoke = vi.spyOn(internals, "invoke");
	const user = userEvent.setup();
	render(<Compare request={request()} />);
	await waitFor(() => expect(columns()).toHaveLength(3));
	expect(
		columns().map((c) => c.querySelector(".evidence")?.textContent),
	).toEqual(["Strong evidence", "Weak evidence", "Strong evidence"]);
	expect(screen.getByText(/only partly match the question/)).toBeTruthy();

	await user.click(screen.getByRole("button", { name: "Summarize Anyway" }));
	await waitFor(() =>
		expect(screen.queryByText(/only partly match the question/)).toBeNull(),
	);
	expect(
		calls("compare").map(
			(a) => (a as { summarizeAnyway: boolean }).summarizeAnyway,
		),
	).toEqual([false, true]);
	expect(calls("compare")[1]).toMatchObject({
		query: "termination notice period",
		docIds: null,
	});
});

it("a possible-conflict badge opens both sources side by side with the values marked", async () => {
	const user = userEvent.setup();
	render(<Compare request={request()} />);
	await waitFor(() => expect(columns()).toHaveLength(3));
	const summary = screen.getByRole("region", { name: "Summary of differences" });
	expect(summary.textContent).toContain("Automatic detection can miss conflicts or flag false ones.");

	await user.click(within(summary).getByRole("button", { name: /3 possible conflicts/ }));
	const sheet = await screen.findByRole("dialog", { name: "Possible Conflicts" });
	expect(sheet.textContent).toContain("Automatic detection can miss conflicts or flag false ones.");
	const pairs = sheet.querySelectorAll(".compare-conflict-pair");
	expect(pairs).toHaveLength(3);
	const first = pairs[0] as HTMLElement;
	expect([...first.querySelectorAll("mark")].map((m) => m.textContent)).toEqual(["30 days", "60 days"]);
	expect(
		within(first)
			.getAllByRole("button")
			.map((b) => b.textContent),
	).toEqual(["[1]Alpha supply agreement.pdf· p.7", expect.stringMatching(/^\[2\]Beta service contract/)]);
	expect(sheet.textContent).not.toContain("Checked by the answer model");

	await user.click(within(sheet).getByRole("button", { name: "Close" }));
	expect(screen.queryByRole("dialog")).toBeNull();
});

it("shows no conflict badge when no values differ", async () => {
	render(<Compare request={request([101, 104])} />);
	await waitFor(() => expect(columns()).toHaveLength(2));
	expect(screen.queryByText(/possible conflict/i)).toBeNull();
});

/** Holds each compare until it is stopped, as Rust does: `cancel_ask` or a newer run ends it. */
function holdCompare() {
	let stop = () => {};
	invoke.mockImplementation((cmd, args, ...rest) => {
		if (cmd === "cancel_ask") stop();
		if (cmd !== "compare") return mockInvoke(cmd, args, ...rest);
		stop();
		return new Promise((_, reject) => {
			stop = () => reject({ code: "answer_cancelled", message: "mock" });
		});
	});
	return () => stop();
}
/** Not the sidebar's, which has the same name. */
const compareButton = () => {
	const form = screen.getByRole("searchbox", { name: "Question to compare on" }).closest("form");
	return within(form as HTMLElement).getByRole("button", { name: "Compare" });
};

it("stops a running compare calmly, with the question ready to run again", async () => {
	holdCompare();
	const user = userEvent.setup();
	render(<Compare request={request([101, 104])} />);
	await user.click(await screen.findByRole("button", { name: "Stop" }));
	expect(await screen.findByText(/^The comparison was stopped/)).toBeTruthy();
	const [{ askId }] = calls("compare") as [{ askId: number }];
	expect(calls("cancel_ask")).toEqual([{ askId }]);
	expect(screen.queryByRole("alert")).toBeNull();
	expect(screen.queryByRole("button", { name: "Stop" })).toBeNull();
	expect(document.activeElement).toBe(screen.getByRole("searchbox"));

	await user.keyboard("{Enter}");
	expect(calls("compare")[1]).toMatchObject({
		query: "termination notice period",
		docIds: [101, 104],
	});
	expect(screen.queryByText(/^The comparison was stopped/)).toBeNull();
});

it("stops a running compare on Escape and keeps the question, wherever the focus is", async () => {
	holdCompare();
	const user = userEvent.setup();
	render(<Compare request={request()} />);
	await screen.findByRole("button", { name: "Stop" });
	expect(document.activeElement).toBe(document.body);
	await user.keyboard("{Escape}");
	expect(await screen.findByText(/^The comparison was stopped/)).toBeTruthy();

	const question = screen.getByRole("searchbox");
	expect(document.activeElement).toBe(question);
	await user.keyboard("{Enter}");
	await screen.findByRole("button", { name: "Stop" });
	await user.keyboard("{Escape}");
	expect(await screen.findByText(/^The comparison was stopped/)).toBeTruthy();
	expect(question).toHaveProperty("value", "termination notice period");
	const ids = (calls("compare") as { askId: number }[]).map(({ askId }) => ({ askId }));
	expect(calls("cancel_ask")).toEqual(ids);

	// With nothing to stop, Escape clears the field as it does elsewhere.
	await user.keyboard("{Escape}");
	expect(question).toHaveProperty("value", "");
	expect(calls("cancel_ask")).toHaveLength(2);
});

it("drops the result of a compare that a newer one replaced", async () => {
	const replies: Array<() => Promise<void>> = [];
	invoke.mockImplementation((cmd, args, ...rest) => {
		if (cmd !== "compare") return mockInvoke(cmd, args, ...rest);
		return new Promise((resolve) => {
			replies.push(async () => resolve(await mockInvoke(cmd, args, ...rest)));
		});
	});
	const { rerender } = render(<Compare request={request([101, 104])} />);
	await waitFor(() => expect(replies).toHaveLength(1));
	rerender(<Compare request={request()} />);
	await waitFor(() => expect(replies).toHaveLength(2));
	await act(async () => replies[0]?.());
	expect(screen.getByRole("button", { name: "Stop" })).toBeTruthy();
	await act(async () => replies[1]?.());
	await screen.findByRole("group", { name: "Documents" });
	expect(columns()).toHaveLength(3);
});

it("keeps a typed compare running on another tab, and says on return that a question stopped it", async () => {
	const stop = holdCompare();
	const user = userEvent.setup();
	const go = (section: string) =>
		act(() => emit("menu://action", { kind: "navigate", section }));
	render(<MainWindow />);
	await go("compare");
	await user.type(
		screen.getByRole("searchbox", { name: "Question to compare on" }),
		"notice{Enter}",
	);
	await screen.findByRole("button", { name: "Stop" });
	await go("changes");
	// WebKit takes the focus off a hidden field; happy-dom leaves it there.
	act(() => (document.activeElement as HTMLElement).blur());
	await user.keyboard("{Escape}");
	expect(calls("cancel_ask")).toEqual([]);
	await act(async () => stop());
	await go("compare");
	expect(screen.getByText(/^The comparison was stopped/)).toBeTruthy();
	expect(compareButton()).toHaveProperty("disabled", false);
});

it("numbers compares and questions in one order, so Rust can tell which is newer", async () => {
	const user = userEvent.setup();
	render(
		<>
			<AskPage folders={3} airGap={false} partial={null} onAddFolder={() => {}} onCite={() => {}} />
			<Compare request={request()} />
		</>,
	);
	const question = screen.getByRole("searchbox", { name: "Question" });
	await user.type(question, "budget{Enter}");
	await waitFor(() => expect(compareButton()).toHaveProperty("disabled", false));
	await user.click(compareButton());
	await user.type(question, "budget{Enter}");
	const ids = invoke.mock.calls
		.filter(([c]) => c === "ask" || c === "compare")
		.map(([, a]) => (a as { askId: number }).askId);
	expect(ids).toHaveLength(4);
	expect(ids).toEqual([...new Set(ids)].sort((a, b) => a - b));
});
