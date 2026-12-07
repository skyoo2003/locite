// SPDX-License-Identifier: GPL-3.0-or-later
// Search state for the library window. The toolbar field drives it, and the Search page shows it.
import { type KeyboardEvent, useEffect, useMemo, useState } from "react";
import { t } from "../lib/i18n";
import type { OpenMethod } from "../ipc/OpenMethod";
import type { SearchHit } from "../ipc/SearchHit";
import type { SearchResults } from "../ipc/SearchResults";
import {
	createSearcher,
	keyCommand,
	moveSelection,
	type SearchUpdate,
} from "../lib/search";
import { MARK_ACCEL } from "../lib/quickSearch";
import {
	actOnHit,
	type HitCommand,
	runSearch,
	searchErrorKey,
} from "../lib/searchCommands";
import { matchesAccel } from "../ui/KeyboardShortcut";
import { citationSource, useCopyGuard } from "../lib/copyGuard";
import {
	foldVersions,
	type Row,
	type Sort,
	sortRows,
	visibleHits,
} from "./resultList";

export type LibrarySearch = ReturnType<typeof useLibrarySearch>;

/** `openMethod`: where Return and a double-click open a hit; ⌥Return uses the other one. */
export function useLibrarySearch(query: string, openMethod: OpenMethod) {
	const [update, setUpdate] = useState<SearchUpdate<SearchResults>>({
		kind: "idle",
	});
	// By chunk id, so sorting or opening versions keeps the hit the user is reading.
	const [selectedId, setSelectedId] = useState<number | null>(null);
	const [sort, setSort] = useState<Sort>("relevance");
	const [expanded, setExpanded] = useState<ReadonlySet<number>>(new Set());
	const [status, setStatus] = useState<string | null>(null);
	const [actionError, setActionError] = useState<string | null>(null);
	// Chunk ids marked for a pack, cleared with each new result.
	const [marks, setMarks] = useState<ReadonlySet<number>>(new Set());

	const searcher = useMemo(
		() =>
			createSearcher(runSearch, (u) => {
				setUpdate(u);
				setSelectedId(null);
				setExpanded(new Set());
				setMarks(new Set());
			}),
		[],
	);
	// biome-ignore lint/correctness/useExhaustiveDependencies: guard.cancel only bumps a ref and clears state; this runs per query
	useEffect(() => {
		searcher.set(query);
		setStatus(null);
		setActionError(null);
		// A copy asked for under the old query is dropped, preview and all.
		guard.cancel();
	}, [searcher, query]);
	useEffect(() => () => searcher.cancel(), [searcher]);

	const results = update.kind === "done" ? update.result : null;
	const rows = useMemo(
		() => sortRows(foldVersions(results?.hits ?? []), sort),
		[results, sort],
	);
	const hits = useMemo(() => visibleHits(rows, expanded), [rows, expanded]);
	const found = hits.findIndex((h) => h.chunkId === selectedId);
	const selected = found === -1 ? 0 : found;
	const current: SearchHit | undefined = hits[selected];
	// A copy belongs to the hit it was asked for.
	const setSelected = (i: number) => {
		guard.cancel();
		setSelectedId(hits[i]?.chunkId ?? null);
	};
	const rowOf = (hit: SearchHit): Row | undefined =>
		rows.find((r) => r.lead === hit || r.versions.includes(hit));

	const toggleMark = (hit: SearchHit) =>
		setMarks((m) => {
			const next = new Set(m);
			if (!next.delete(hit.chunkId)) next.add(hit.chunkId);
			return next;
		});
	/** Marked hits in list order, versions folded or not. */
	const markedIds = rows
		.flatMap((r) => [r.lead, ...r.versions])
		.filter((h) => marks.has(h.chunkId))
		.map((h) => h.chunkId);

	const toggleVersions = (row: Row) => {
		const open = expanded.has(row.lead.chunkId);
		setExpanded((s) => {
			const next = new Set(s);
			if (open) next.delete(row.lead.chunkId);
			else next.add(row.lead.chunkId);
			return next;
		});
		// A version hidden under its row hands the selection to the row.
		if (open && current && row.versions.includes(current)) {
			guard.cancel();
			setSelectedId(row.lead.chunkId);
		}
	};

	const act = async (cmd: HitCommand, hit: SearchHit) => {
		try {
			await actOnHit(cmd, hit, openMethod);
			setActionError(null);
			setStatus(null);
		} catch (e) {
			setActionError(t(searchErrorKey(e)));
		}
	};

	const guard = useCopyGuard(
		(s) => {
			setActionError(null);
			setStatus(s);
		},
		(e) => setActionError(t(searchErrorKey(e))),
	);
	/** Cites a hit, through the preview when it holds sensitive details. */
	const copy = (hit: SearchHit) => guard.copy(citationSource(hit));
	const copyMasked = (hit: SearchHit) => guard.copyMasked(citationSource(hit));

	/** The toolbar field's keys: ↑↓ select, → and ← show and hide other versions, Return opens,
	 * ⌥Return opens the other way, ⌘Return reveals, ⌘C cites, ⇧⌘C cites masked, ⌘X (no text selected) marks, as in quick search. */
	const onKeyDown = (e: KeyboardEvent<HTMLInputElement>) => {
		const el = e.currentTarget;
		const plain = !e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey;
		const row = current && rowOf(current);
		const open = row ? expanded.has(row.lead.chunkId) : false;
		// → acts only once the caret is at the end, so it still moves the caret, as in quick search.
		const toggle =
			plain &&
			!e.nativeEvent.isComposing &&
			row &&
			row.versions.length > 0 &&
			((e.key === "ArrowRight" &&
				!open &&
				el.selectionEnd === el.value.length) ||
				(e.key === "ArrowLeft" && open));
		if (toggle) {
			e.preventDefault();
			toggleVersions(row);
			return;
		}
		if (
			current &&
			el.selectionStart === el.selectionEnd &&
			matchesAccel(e, MARK_ACCEL)
		) {
			e.preventDefault();
			toggleMark(current);
			return;
		}
		const cmd = keyCommand(
			{
				key: e.key,
				metaKey: e.metaKey,
				shiftKey: e.shiftKey,
				altKey: e.altKey,
				isComposing: e.nativeEvent.isComposing,
			},
			el.selectionStart !== el.selectionEnd,
		);
		if (cmd === "close" || !cmd) return;
		if (cmd === "up" || cmd === "down") {
			e.preventDefault();
			setSelected(moveSelection(selected, cmd, hits.length));
			return;
		}
		if (!current) return;
		e.preventDefault();
		if (cmd === "copy") void copy(current);
		else if (cmd === "copyMasked") void copyMasked(current);
		else void act(cmd, current);
	};

	const error =
		update.kind === "error" ? t(searchErrorKey(update.error)) : actionError;

	return {
		update,
		results,
		rows,
		hits,
		expanded,
		toggleVersions,
		sort,
		setSort,
		selected,
		setSelected,
		current,
		marks,
		markedIds,
		toggleMark,
		act,
		copy,
		copyMasked,
		guard,
		onKeyDown,
		error,
		status,
		openMethod,
	};
}
