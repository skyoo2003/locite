// SPDX-License-Identifier: GPL-3.0-or-later
// The viewer's harness sources. scanned-contract.pdf is a synthetic, image-only scan, and
// scanned-contract.json holds the `source_view` answers that the Rust DoD test got for it after
// Vision OCR (`a_scanned_contract_highlights_the_clause_where_it_was_drawn`; regenerate both with
// LOCITE_VIEWER_FIXTURE=1 cargo test --lib scanned_contract). Clause 7 on page 1, Schedule A on page 2.
import type { Block } from "../../ipc/Block";
import type { BlockBody } from "../../ipc/BlockBody";
import type { Run } from "../../ipc/Run";
import type { SourceView } from "../../ipc/SourceView";
import contract from "./scanned-contract.json";
import contractPdf from "./scanned-contract.pdf?url";

export const CONTRACT_VIEWS = contract as SourceView[];

export const contractFile = () =>
	fetch(contractPdf).then((r) => r.arrayBuffer());

const run = (text: string, style: Partial<Run> = {}): Run => ({
	text,
	bold: false,
	italic: false,
	code: false,
	cited: false,
	...style,
});
const block = (body: BlockBody, place: Partial<Block> = {}): Block => ({
	quote: 0,
	indent: 0,
	marker: null,
	body,
	...place,
});
const heading = (level: number, text: string) =>
	block({ kind: "heading", level, runs: [run(text)] });
const paragraph = (runs: Run[], place?: Partial<Block>) =>
	block({ kind: "paragraph", runs }, place);

const notes = (cited: boolean): Block[] => [
	heading(1, "Office move"),
	paragraph([run("Notes from the planning meeting. Every name and date here is made up.")]),
	heading(2, "Timeline"),
	paragraph([
		run("The lease on the old office ends on "),
		run("30 June", { bold: true }),
		run(". Movers are booked for the last weekend of June."),
	]),
	paragraph([run("Book the lift", { italic: true }), run(" for both days.")], {
		indent: 1,
		marker: "1.",
	}),
	paragraph([run("Label every box:")], { indent: 1, marker: "2." }),
	paragraph([run("floor")], { indent: 2, marker: "•" }),
	paragraph([run("room")], { indent: 2, marker: "•" }),
	heading(2, "Budget"),
	paragraph([
		run("The move budget is ", { cited }),
		run("18,500", { cited, bold: true }),
		run(", with 2,000 kept back for repairs.", { cited }),
	]),
	block({
		kind: "table",
		header: true,
		rows: [
			[[run("Item", { cited })], [run("Amount", { cited })]],
			[[run("Movers", { cited })], [run("12,000", { cited })]],
			[[run("New desks")], [run("4,500")]],
		],
	}),
	heading(2, "Open questions"),
	paragraph([run("Who keeps the spare keys after the handover?")], { quote: 1 }),
	block({
		kind: "code",
		runs: [run("keys:\n  front: 2\n  store: 1\n")],
	}),
	block({ kind: "html", text: "<!-- ask facilities -->" }),
];

export const NOTES_VIEW: SourceView = {
	kind: "text",
	docId: 1,
	fileName: "office-move.md",
	blocks: notes(true),
	scrollTo: null,
	stale: false,
};

/** The same note, changed after it was indexed: it opens at "Office move > Budget". */
export const NOTES_STALE_VIEW: SourceView = {
	...NOTES_VIEW,
	blocks: notes(false),
	scrollTo: 8,
	stale: true,
};
