// SPDX-License-Identifier: GPL-3.0-or-later
// What the quick-search panel shows, as pure functions of its state (QuickSearchModal.tsx).
import type { MessageKey } from "./i18n";
import type { Answer } from "../ipc/Answer";
import type { AnswerSentence } from "../ipc/AnswerSentence";
import type { AppError } from "../ipc/AppError";
import type { SearchHit } from "../ipc/SearchHit";
import type { SearchResults } from "../ipc/SearchResults";
import type { SearchUpdate } from "./search";
import { accelKeys, type ShortcutKeys } from "../ui/KeyboardShortcut";
import { SHORTCUTS } from "../ui/shortcuts";

/** Results with the query that produced them, so the panel can tell they are out of date. */
export type Shown = {
	query: string;
	results: SearchResults;
	/** The sources of an answer, not the results of a search. */
	asked?: true;
};

export type Body =
	| { kind: "tips" }
	| { kind: "loading" }
	/** `stale`: the query changed and its results have not arrived; the old ones stay, dimmed. */
	| { kind: "hits"; shown: Shown; stale: boolean }
	| { kind: "noResults"; shown: Shown; stale: boolean }
	| { kind: "modelMissing" }
	| { kind: "error"; error: unknown };

export function panelBody(query: string, update: SearchUpdate<Shown>): Body {
	if (!query.trim()) return { kind: "tips" };
	if (update.kind === "error")
		return (update.error as Partial<AppError>)?.code === "model_missing"
			? { kind: "modelMissing" }
			: { kind: "error", error: update.error };
	if (update.kind === "idle") return { kind: "loading" };
	const shown = update.result;
	const stale = shown.query !== query;
	return shown.results.hits.length > 0
		? { kind: "hits", shown, stale }
		: { kind: "noResults", shown, stale };
}

export const TOP_HITS = 3;

export type Group = {
	label: "quick.top" | "quick.more" | null;
	/** Index of the group's first hit in the whole list. */
	start: number;
	hits: SearchHit[];
};

/** Headers only help when there is a rest to set apart from the best few. Order stays the rank. */
export function groupHits(hits: SearchHit[]): Group[] {
	if (hits.length <= TOP_HITS + 1) return [{ label: null, start: 0, hits }];
	return [
		{ label: "quick.top", start: 0, hits: hits.slice(0, TOP_HITS) },
		{ label: "quick.more", start: TOP_HITS, hits: hits.slice(TOP_HITS) },
	];
}

/** The most recently modified version of `hit`'s document in `hits`, if `hit` is an older one. */
export function newerVersion(hits: SearchHit[], hit: SearchHit): SearchHit | null {
	let newest = hit;
	for (const h of hits)
		if (
			h.versionGroup === hit.versionGroup &&
			h.modified !== null &&
			newest.modified !== null &&
			h.modified > newest.modified
		)
			newest = h;
	return newest === hit ? null : newest;
}

/** The Q&A view (Tab). While running, the sentences that passed the citation check so far show,
 * provisional; the checked answer replaces them once the model stops (ADR-086). */
export type AskState =
	| { kind: "idle" }
	| { kind: "running"; sentences: AnswerSentence[] }
	/** `withdrawn`: streamed sentences the checked answer left out. */
	| { kind: "done"; answer: Answer; withdrawn: number }
	| { kind: "llmMissing" }
	| { kind: "error" };

/** How many of the `provisional` sentences shown while running the checked `answer` left out. */
export const withdrawnCount = (provisional: AnswerSentence[], answer: Answer) =>
	provisional.filter((p) => !answer.sentences.some((s) => s.text === p.text)).length;

/** What a finished or failed `ask` leaves on screen, after the `provisional` sentences it
 * streamed; a cancelled one changes nothing. */
export function askOutcome(
	r: { answer: Answer } | { error: unknown },
	provisional: AnswerSentence[] = [],
): AskState | null {
	if ("answer" in r)
		return { kind: "done", answer: r.answer, withdrawn: withdrawnCount(provisional, r.answer) };
	switch ((r.error as Partial<AppError>)?.code) {
		case "answer_cancelled":
			return null;
		case "llm_missing":
			return { kind: "llmMissing" };
		default:
			return { kind: "error" };
	}
}

export type Hint = { keys: ShortcutKeys; label: MessageKey };

const TAB = { key: "Tab" };

/** Neighboring chunks the preview shows on each side at most; `expand_context` caps at the same. */
export const MAX_CONTEXT = 3;

/** `preview`: chunks of context shown on each side, 0 while the preview is closed. */
export function footerHints(body: Body, preview: number, asking = false): Hint[] {
	if (body.kind === "modelMissing")
		return [{ keys: accelKeys(SHORTCUTS.open.accel), label: "quick.keys.settings" }];
	if (asking)
		return [
			{ keys: accelKeys(SHORTCUTS.open.accel), label: "quick.keys.ask" },
			{ keys: TAB, label: "quick.keys.search" },
		];
	if (body.kind !== "hits") return [{ keys: TAB, label: "quick.keys.askMode" }];
	return [
		{ keys: accelKeys(SHORTCUTS.open.accel), label: "search.keys.open" },
		{ keys: accelKeys(SHORTCUTS.reveal.accel), label: "search.keys.reveal" },
		{ keys: accelKeys(SHORTCUTS.copy.accel), label: "search.keys.copy" },
		...(preview === 0
			? [{ keys: { key: "ArrowRight" }, label: "quick.keys.preview" } as const]
			: preview < MAX_CONTEXT
				? [{ keys: { key: "ArrowRight" }, label: "quick.keys.expand" } as const]
				: []),
		...(preview > 0
			? [
					{
						keys: { key: "ArrowLeft" },
						label: preview > 1 ? "quick.keys.lessContext" : "quick.keys.hidePreview",
					} as const,
				]
			: []),
		{ keys: TAB, label: "quick.keys.askMode" },
	];
}

/** Marks the selected result's document for Compare, or unmarks it. ⌘X with no text selected,
 * as ⌘C copies only then. */
export const MARK_ACCEL = "CmdOrCtrl+X";
/** Compares the marked documents once there are two. */
export const COMPARE_ACCEL = "Shift+Enter";
/** `rag::compare::MAX_DOCS`. */
export const MAX_MARKED = 5;

/** `marked` with `hit`'s document added, or taken out when it was in; null when already full. */
export function toggleMark(marked: SearchHit[], hit: SearchHit): SearchHit[] | null {
	if (marked.some((m) => m.docId === hit.docId))
		return marked.filter((m) => m.docId !== hit.docId);
	return marked.length < MAX_MARKED ? [...marked, hit] : null;
}

/** Every quick-search key, for the ⌘/ sheet. A row may list more than one key. */
export const QUICK_KEYS: Array<{ keys: ShortcutKeys[]; label: MessageKey }> = [
	{
		keys: [{ key: "ArrowUp" }, { key: "ArrowDown" }],
		label: "quick.keys.select",
	},
	{ keys: [accelKeys(SHORTCUTS.open.accel)], label: "search.keys.open" },
	{ keys: [accelKeys(SHORTCUTS.reveal.accel)], label: "search.keys.reveal" },
	{ keys: [accelKeys(SHORTCUTS.copy.accel)], label: "search.keys.copy" },
	{ keys: [{ key: "ArrowRight" }, { key: " " }], label: "quick.keys.expand" },
	{ keys: [{ key: "ArrowLeft" }], label: "quick.keys.less" },
	{ keys: [TAB], label: "quick.keys.askMode" },
	{ keys: [accelKeys(MARK_ACCEL)], label: "quick.keys.mark" },
	{ keys: [accelKeys(COMPARE_ACCEL)], label: "quick.keys.compare" },
	{ keys: [{ key: "/" }], label: "quick.keys.commands" },
	{ keys: [{ key: "Backspace" }], label: "quick.keys.removeFilter" },
	{ keys: [{ key: "Escape" }], label: "quick.keys.close" },
	{ keys: [accelKeys(SHORTCUTS.help.accel)], label: "quick.shortcuts" },
];

/** The words the backend highlighted in a hit's snippet, each once. */
export function matchedTerms(hit: SearchHit): string[] {
	const terms = hit.highlights.map(([a, b]) => hit.snippet.slice(a, b));
	return [...new Set(terms.map((w) => w.toLocaleLowerCase()))];
}

/** `[start, end)` UTF-16 spans of `terms` in `text`, ignoring case, for text the backend did not
 * highlight (file names, the preview's wider context). */
export function termSpans(text: string, terms: string[]): Array<[number, number]> {
	const words = terms.filter((w) => w.trim());
	if (words.length === 0) return [];
	const escaped = words
		.sort((a, b) => b.length - a.length)
		.map((w) => w.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
	const re = new RegExp(escaped.join("|"), "giu");
	return [...text.matchAll(re)].map((m) => [m.index, m.index + m[0].length]);
}
