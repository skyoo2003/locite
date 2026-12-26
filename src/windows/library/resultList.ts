// SPDX-License-Identifier: GPL-3.0-or-later
// The library's result list as pure functions: version folding, sort, and filter-chip removal.
import type { QueryFilter } from "../../ipc/QueryFilter";
import type { SearchHit } from "../../ipc/SearchHit";

export type Sort = "relevance" | "date";

/** A row and the other versions of its document (`SearchHit.versionGroup`), which fold under it. */
export type Row = { lead: SearchHit; versions: SearchHit[] };

/**
 * Folds each hit into the first, better-ranked row of another document in its version group.
 * More passages of the row's own document stay rows of their own, because they are matches, not versions.
 */
export function foldVersions(hits: SearchHit[]): Row[] {
	const rows: Row[] = [];
	const byGroup = new Map<number, Row>();
	for (const hit of hits) {
		const row = byGroup.get(hit.versionGroup);
		if (row && row.lead.docId !== hit.docId) {
			row.versions.push(hit);
			continue;
		}
		const own = { lead: hit, versions: [] };
		rows.push(own);
		if (!row) byGroup.set(hit.versionGroup, own);
	}
	return rows;
}

export const rowHits = (row: Row) => [row.lead, ...row.versions];

/** A row that keeps its place in the list while a deeper order fills in around it. */
export type Held = { at: number; row: Row };

/** The list's rows: `hits` folded and sorted, around the held rows. `held` is in list order. */
export function arrangeRows(hits: SearchHit[], sort: Sort, held: Held[]): Row[] {
	const taken = new Set(
		held.flatMap((h) => rowHits(h.row)).map((h) => h.chunkId),
	);
	const rows = sortRows(
		foldVersions(hits.filter((h) => !taken.has(h.chunkId))),
		sort,
	);
	for (const { at, row } of held) rows.splice(at, 0, row);
	return rows;
}

/** Other documents in the row. A document with several matching passages counts once. */
export const versionCount = (row: Row) =>
	new Set(row.versions.map((v) => v.docId)).size;

/** The doc id of the row's most recently modified version; null when a date is missing or tied. */
export function newestVersion(row: Row): number | null {
	const dates = new Map(rowHits(row).map((h) => [h.docId, h.modified]));
	const [first, second] = [...dates].sort((a, b) => (b[1] ?? 0) - (a[1] ?? 0));
	if (!first || !second || [...dates.values()].includes(null)) return null;
	return first[1] === second[1] ? null : first[0];
}

/** "Work/Planning", or the folder alone for a file at its top level. */
export function hitFolder(hit: SearchHit): string {
	const dir = hit.relPath.slice(0, Math.max(0, hit.relPath.lastIndexOf("/")));
	return dir ? `${hit.folderLabel}/${dir}` : hit.folderLabel;
}

/** Relevance keeps the rank. Date puts the newest first and undated files last. */
export function sortRows(rows: Row[], sort: Sort): Row[] {
	if (sort === "relevance") return rows;
	return [...rows].sort(
		(a, b) => (b.lead.modified ?? -Infinity) - (a.lead.modified ?? -Infinity),
	);
}

/** The hits the list shows, in order: each row, then its versions while it is expanded. */
export function visibleHits(rows: Row[], expanded: ReadonlySet<number>) {
	return rows.flatMap((r) =>
		expanded.has(r.lead.chunkId) ? rowHits(r) : [r.lead],
	);
}

const normalize = (key: QueryFilter["key"], value: string) => {
	const v = value.trim();
	if (key === "folder") return v;
	const lower = v.toLowerCase();
	return key === "ext" ? lower.replace(/^\./, "") : lower;
};

const QUOTES = /["“”]/;

/**
 * `query` without the operators that parse to `filter` (rag/query_parser.rs), so a chip's ×
 * edits the text the user typed. Other words keep their spacing.
 */
export function removeFilter(query: string, filter: QueryFilter): string {
	const out: string[] = [];
	let rest = query;
	while (rest.length > 0) {
		const space = /^\s+/.exec(rest)?.[0] ?? "";
		rest = rest.slice(space.length);
		if (!rest) break;
		let end = rest.search(/\s/);
		if (end === -1) end = rest.length;
		const colon = rest.indexOf(":");
		let value: string | null = null;
		if (colon > 0 && colon < end) {
			const v = rest.slice(colon + 1);
			if (QUOTES.test(v[0] ?? "")) {
				const close = v.slice(1).search(QUOTES);
				const inner = close === -1 ? v.slice(1) : v.slice(1, close + 1);
				end = colon + 1 + (close === -1 ? v.length : close + 2);
				value = inner;
			} else value = rest.slice(colon + 1, end);
		}
		const token = rest.slice(0, end);
		rest = rest.slice(end);
		const key = token.slice(0, colon).toLowerCase();
		const drop =
			value !== null &&
			key === filter.key &&
			normalize(filter.key, value) === normalize(filter.key, filter.value);
		if (!drop) out.push(out.length ? space || " " : "", token);
	}
	return out.join("").trim();
}
