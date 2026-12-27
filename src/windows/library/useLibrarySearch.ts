// SPDX-License-Identifier: GPL-3.0-or-later
// Search state for the library window. The toolbar field drives it, and the Search page shows it.
import { listen } from "@tauri-apps/api/event";
import {
	type KeyboardEvent,
	useEffect,
	useEffectEvent,
	useMemo,
	useRef,
	useState,
} from "react";
import { FOLDERS_EVENT } from "../../lib/folders";
import { t } from "../../lib/i18n";
import type { OpenMethod } from "../../ipc/OpenMethod";
import type { RecentDoc } from "../../ipc/RecentDoc";
import type { RerankedEvent } from "../../ipc/RerankedEvent";
import type { SearchHit } from "../../ipc/SearchHit";
import type { SearchResults } from "../../ipc/SearchResults";
import {
	createSearcher,
	DEBOUNCE_MS,
	keyCommand,
	moveSelection,
	sameOrder,
	type SearchUpdate,
} from "../../lib/search";
import { MARK_ACCEL } from "../../lib/quickSearch";
import {
	actOnHit,
	cancelRerank,
	type HitCommand,
	onReranked,
	openedBefore,
	runSearch,
	searchErrorKey,
} from "../../lib/searchCommands";
import { matchesAccel } from "../../ui/KeyboardShortcut";
import { citationSource, useCopyGuard } from "../../lib/copyGuard";
import {
	arrangeRows,
	type Held,
	type Row,
	rowHits,
	type Sort,
	visibleHits,
} from "./resultList";

/** Results with the query that found them, which the field may have moved on from. */
type Shown = SearchResults & { query: string };

export type LibrarySearch = ReturnType<typeof useLibrarySearch>;

/** `openMethod`: where Return and a double-click open a hit; ⌥Return uses the other one. */
export function useLibrarySearch(query: string, openMethod: OpenMethod) {
	const [update, setUpdate] = useState<SearchUpdate<Shown>>({
		kind: "idle",
	});
	// By chunk id, so sorting or opening versions keeps the hit the user is reading.
	const [selectedId, setSelectedId] = useState<number | null>(null);
	const [sort, sortBy] = useState<Sort>("relevance");
	/** Rows the user was on when the deeper order arrived. A new sort lets them go. */
	const [held, setHeld] = useState<Held[]>([]);
	const setSort = (s: Sort) => {
		setHeld([]);
		sortBy(s);
	};
	/** The list took the deeper order, which VoiceOver is told once. */
	const [reordered, setReordered] = useState(false);
	const [expanded, setExpanded] = useState<ReadonlySet<number>>(new Set());
	const [status, setStatus] = useState<string | null>(null);
	const [actionError, setActionError] = useState<string | null>(null);
	// Chunk ids marked for a pack, cleared with each new result.
	const [marks, setMarks] = useState<ReadonlySet<number>>(new Set());
	/** Documents opened before from the search shown. */
	const [opened, setOpened] = useState<RecentDoc[]>([]);
	const openedLoad = useRef(0);

	const searcher = useMemo(
		() =>
			createSearcher(
				// Both at once, so the list above the results never pushes them down later.
				async (q: string, id) => {
					const [results, opened] = await Promise.all([
						runSearch(q, id),
						openedBefore(q),
					]);
					return { shown: { ...results, query: q }, opened };
				},
				(u) => {
					setUpdate(u.kind === "done" ? { ...u, result: u.result.shown } : u);
					openedLoad.current++;
					setOpened(u.kind === "done" ? u.result.opened : []);
					setSelectedId(null);
					setExpanded(new Set());
					setMarks(new Set());
					setHeld([]);
					setReordered(false);
				},
				DEBOUNCE_MS,
				cancelRerank,
			),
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
		() => arrangeRows(results?.hits ?? [], sort, held),
		[results, sort, held],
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

	// Rows the user touched keep their place and the rest reorders around them: the selected row
	// once the selection moved, marked rows, and rows with their versions open. An untouched
	// selection stays on its hit and moves with it, unless the new order has no row for it.
	const applyReranked = useEffectEvent(({ searchId, hits: next }: RerankedEvent) => {
		if (!searcher.isShown(searchId) || !results || !current) return;
		const leads = arrangeRows(next, sort, []).map((r) => r.lead.chunkId);
		const hold =
			selectedId !== null || !leads.includes(current.chunkId);
		const keep = rows
			.map((row, at) => ({ at, row }))
			.filter(
				({ row }) =>
					expanded.has(row.lead.chunkId) ||
					rowHits(row).some(
						(h) => marks.has(h.chunkId) || (hold && h === current),
					),
			);
		const ids = new Set(next.map((h) => h.chunkId));
		const dropped = keep
			.flatMap(({ row }) => rowHits(row))
			.filter((h) => !ids.has(h.chunkId));
		const all = [...next, ...dropped];
		setUpdate({ kind: "done", result: { ...results, hits: all } });
		setHeld(keep);
		setSelectedId(current.chunkId);
		setReordered(
			!sameOrder(visibleHits(arrangeRows(all, sort, keep), expanded), hits),
		);
	});
	useEffect(() => onReranked(applyReranked), []);

	// Settings, another window, may have cleared the history, and a folder may be off. What was
	// opened since the search waits for the next one, so the results stay where they are.
	const refreshOpened = useEffectEvent(() => {
		if (!results || opened.length === 0) return;
		const n = ++openedLoad.current;
		void openedBefore(results.query).then((docs) => {
			if (n === openedLoad.current)
				setOpened((old) =>
					docs.filter((d) => old.some((o) => o.docId === d.docId)),
				);
		});
	});
	useEffect(() => {
		const refresh = () => refreshOpened();
		window.addEventListener("focus", refresh);
		const folders = listen(FOLDERS_EVENT, refresh);
		return () => {
			window.removeEventListener("focus", refresh);
			void folders.then((f) => f());
		};
	}, []);

	const rowOf = (hit: SearchHit): Row | undefined =>
		rows.find((r) => rowHits(r).includes(hit));

	const toggleMark = (hit: SearchHit) =>
		setMarks((m) => {
			const next = new Set(m);
			if (!next.delete(hit.chunkId)) next.add(hit.chunkId);
			return next;
		});
	/** Marked hits in list order, versions folded or not. */
	const markedIds = rows
		.flatMap(rowHits)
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
			await actOnHit(cmd, hit, openMethod, results?.query);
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
		opened,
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
		reordered,
		openMethod,
	};
}
