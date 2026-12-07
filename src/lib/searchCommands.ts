// SPDX-License-Identifier: GPL-3.0-or-later
// The search and source commands, shared by quick search and the library window.
import { invoke } from "@tauri-apps/api/core";
import type { MessageKey } from "./i18n";
import type { AppError } from "../ipc/AppError";
import type { OpenMethod } from "../ipc/OpenMethod";
import type { OpenMode } from "../ipc/OpenMode";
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

export const runSearch = (query: string) =>
	invoke<SearchResults>("search", {
		query,
		utcOffsetMinutes: -new Date().getTimezoneOffset(),
	});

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

/** Opens or reveals a hit. Rejects with the AppError. Copies go through `copyGuard`. */
export const actOnHit = (cmd: HitCommand, hit: SearchHit, method: OpenMethod) =>
	invoke("open_source", {
		chunkId: hit.chunkId,
		mode: openMode(cmd, method),
		terms: hitTerms(hit),
	});
