// SPDX-License-Identifier: GPL-3.0-or-later
// The search and source commands, shared by quick search and the library window.
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import type { MessageKey } from "./i18n";
import type { AppError } from "../ipc/AppError";
import type { OpenMethod } from "../ipc/OpenMethod";
import type { OpenMode } from "../ipc/OpenMode";
import type { RecentDoc } from "../ipc/RecentDoc";
import type { RerankedEvent } from "../ipc/RerankedEvent";
import type { SearchHit } from "../ipc/SearchHit";
import type { SearchResults } from "../ipc/SearchResults";

export function searchErrorKey(e: unknown): MessageKey {
	switch ((e as Partial<AppError>)?.code) {
		case "model_missing":
			return "search.modelMissing";
		case "source_not_found":
			return "search.sourceNotFound";
		case "source_too_large":
			return "viewer.tooLarge";
		case "clipboard_failed":
			return "search.clipboardFailed";
		default:
			return "search.failed";
	}
}

/** `searchId`: this window's number for the search, which its `onReranked` event carries back. */
export const runSearch = (query: string, searchId: number) =>
	invoke<SearchResults>("search", {
		query,
		utcOffsetMinutes: -new Date().getTimezoneOffset(),
		searchId,
	});

/** Stops the deeper rerank of the last search, whose order the changed query made stale. */
export const cancelRerank = () => void invoke("cancel_rerank").catch(() => {});

// Must match `rag::hybrid::RERANKED_EVENT`.
const RERANKED_EVENT = "search://reranked";

/** Calls `apply` with the deeper order of each search this window ran. Returns the cleanup.
 * Listens on this webview, because the global `listen` also hears events sent to other windows,
 * whose searches have the same numbers. */
export function onReranked(apply: (e: RerankedEvent) => void): () => void {
	const un = getCurrentWebview().listen<RerankedEvent>(RERANKED_EVENT, (e) =>
		apply(e.payload),
	);
	return () => void un.then((f) => f());
}

/** `open` uses the method Settings picks, `openOther` the other one, `reveal` shows it in Finder. */
export type HitCommand = "open" | "openOther" | "reveal";

export const openMode = (cmd: HitCommand, method: OpenMethod): OpenMode =>
	cmd === "reveal"
		? "reveal"
		: (method === "viewer") === (cmd === "open")
			? "in_app"
			: "open";

/** The words search matched in the hit, for the viewer to mark. */
export const hitTerms = (hit: SearchHit) => [
	...new Set(
		hit.highlights.map(([a, b]) => hit.snippet.slice(a, b).toLowerCase()),
	),
];

/** The documents opened from a search for `query` before; none when they cannot be read. */
export const openedBefore = (query: string) =>
	invoke<RecentDoc[]>("opened_before", { query }).catch((): RecentDoc[] => []);

/** Opens or reveals a hit. Rejects with the AppError. Copies go through `copyGuard`.
 * `query`: the search that listed the hit, for the search history; only search results have one. */
export const actOnHit = (
	cmd: HitCommand,
	hit: SearchHit,
	method: OpenMethod,
	query?: string,
) =>
	invoke("open_source", {
		chunkId: hit.chunkId,
		mode: openMode(cmd, method),
		terms: hitTerms(hit),
		query,
	});
