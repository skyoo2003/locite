// @vitest-environment happy-dom
// SPDX-License-Identifier: GPL-3.0-or-later
// The Related documents panel on the harness's mocked IPC.
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, type MockInstance, vi } from "vitest";
import { baseFixture } from "../../dev/fixtures/state";
import { installMockIpc } from "../../dev/mockIpc";
import type { RelatedDoc } from "../../ipc/RelatedDoc";
import { RelatedDocs, relatedReason } from "./RelatedDocs";

const doc = (
	docId: number,
	sameFolder: boolean,
	sharedTerms: string[],
): RelatedDoc => ({
	docId,
	chunkId: docId * 10,
	fileName: `Doc ${docId}.pdf`,
	modified: null,
	score: 0.5,
	sameFolder,
	sharedTerms,
	referencedBy: null,
});

let invoke: MockInstance;
const calls = (cmd: string) =>
	invoke.mock.calls.filter(([c]) => c === cmd).map(([, args]) => args);

let fixture = baseFixture();
beforeEach(() => {
	fixture = baseFixture();
	fixture.related = (id) =>
		id === 1
			? [
					doc(2, true, ["indemnity", "schedule"]),
					doc(3, false, ["notice"]),
					doc(4, false, []),
				]
			: [];
	installMockIpc("main", fixture);
	const internals = (
		window as unknown as { __TAURI_INTERNALS__: { invoke(): unknown } }
	).__TAURI_INTERNALS__;
	invoke = vi.spyOn(internals, "invoke");
});

it("says why each document is related", () => {
	expect(relatedReason(doc(2, true, ["indemnity", "schedule"]))).toBe(
		"Same folder · Shared keywords: indemnity, schedule",
	);
	expect(relatedReason(doc(3, true, []))).toBe("Same folder");
	expect(relatedReason(doc(3, false, ["notice"]))).toBe(
		"Shared keywords: notice",
	);
	expect(relatedReason(doc(4, false, []))).toBe("Similar content");
	const referenced: RelatedDoc = {
		...doc(5, true, []),
		referencedBy: {
			kind: "file",
			chunkId: 11,
			docId: 1,
			fileName: "Lease.pdf",
			page: 3,
			sectionPath: null,
		},
	};
	// The reference comes first, and names the citing file, not a page of another document.
	expect(relatedReason(referenced)).toBe("Referenced in Lease.pdf · Same folder");
});

it("lists related documents and opens one with its shared keywords", async () => {
	const user = userEvent.setup();
	render(<RelatedDocs docId={1} openMethod="viewer" />);
	const list = await screen.findByRole("region", { name: "Related documents" });
	expect(list.querySelectorAll("li")).toHaveLength(3);
	await user.click(
		screen.getByRole("button", {
			name: "Doc 2.pdf Same folder · Shared keywords: indemnity, schedule",
		}),
	);
	expect(calls("related_docs")).toEqual([{ docId: 1 }]);
	expect(calls("open_source")).toEqual([
		{ chunkId: 20, mode: "in_app", terms: ["indemnity", "schedule"] },
	]);
	// Return on a focused row opens it too, in the default app when Settings says so.
	render(<RelatedDocs docId={1} openMethod="app" />);
	await waitFor(() => expect(screen.getAllByRole("region")).toHaveLength(2));
	screen.getAllByRole("button", { name: /Doc 4\.pdf/ })[1]?.focus();
	await user.keyboard("{Enter}");
	expect(calls("open_source").at(-1)).toEqual({
		chunkId: 40,
		mode: "open",
		terms: [],
	});
});

it("is hidden with nothing related and when the call fails", async () => {
	const { rerender } = render(<RelatedDocs docId={9} openMethod="viewer" />);
	await waitFor(() => expect(calls("related_docs")).toHaveLength(1));
	expect(screen.queryByRole("region")).toBeNull();
	fixture.fail.related_docs = "internal";
	rerender(<RelatedDocs docId={1} openMethod="viewer" />);
	await waitFor(() => expect(calls("related_docs")).toHaveLength(2));
	expect(screen.queryByRole("region")).toBeNull();
});
