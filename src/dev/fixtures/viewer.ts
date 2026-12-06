// SPDX-License-Identifier: GPL-3.0-or-later
// The viewer's harness sources. scanned-contract.pdf is a synthetic, image-only scan, and
// scanned-contract.json holds the `source_view` answers that the Rust DoD test got for it after
// Vision OCR (`a_scanned_contract_highlights_the_clause_where_it_was_drawn`; regenerate both with
// LOCITE_VIEWER_FIXTURE=1 cargo test --lib scanned_contract). Clause 7 on page 1, Schedule A on page 2.
import type { SourceView } from "../../ipc/SourceView";
import contract from "./scanned-contract.json";
import contractPdf from "./scanned-contract.pdf?url";

export const CONTRACT_VIEWS = contract as SourceView[];

export const contractFile = () =>
	fetch(contractPdf).then((r) => r.arrayBuffer());

const NOTES = `# Office move

Notes from the planning meeting. Every name and date here is made up.

## Timeline

The lease on the old office ends on 30 June. Movers are booked for the last weekend of June, and the new office opens on 1 July.

## Budget

The move budget is 12,000 for movers, 4,500 for new desks, and 2,000 kept back for repairs to the old office before it is handed back.

## Open questions

Who keeps the spare keys after the handover, and whether the meeting rooms need new screens.
`;
const CHUNK =
	"The move budget is 12,000 for movers, 4,500 for new desks, and 2,000 kept back for repairs to the old office before it is handed back.";

export const NOTES_VIEW: SourceView = {
	kind: "text",
	fileName: "office-move.md",
	text: NOTES,
	range: [NOTES.indexOf(CHUNK), NOTES.indexOf(CHUNK) + CHUNK.length],
	section: "Office move > Budget",
	stale: false,
};
