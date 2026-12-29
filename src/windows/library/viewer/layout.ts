// SPDX-License-Identifier: GPL-3.0-or-later
// How a PDF's pages are sized and which is drawn next (ADR-131). No DOM, no pdf.js.

/** A page at scale 1, in CSS px. */
export type Size = { width: number; height: number };
/** A point of the document that stays put: a page, and how far down it (0 top, 1 bottom). */
export type Anchor = { page: number; at: number };

/** Pages kept drawn on each side of the ones in view. */
export const NEAR = 3;

/** The first page fits `room`, and so do wider pages. A page no wider than the first shares its
 * scale, so its size is not needed to place the others. */
export function pageScale(room: number, first: Size, own: Size): number {
	if (room <= 0) return 1;
	return Math.min(2, Math.max(0.5, room / Math.max(first.width, own.width)));
}

/** The last of `count` pages whose top is at or above `y`, counted from 1. */
export function pageAt(y: number, count: number, top: (page: number) => number): number {
	let low = 1;
	let high = count;
	while (low < high) {
		const mid = Math.ceil((low + high) / 2);
		if (top(mid) <= y) low = mid;
		else high = mid - 1;
	}
	return low;
}

/** Runs one job at a time, the page nearest `middle()` first. Adding returns a way to take the
 * job back before it starts. */
export function nearestFirst(middle: () => number) {
	const waiting = new Set<{ page: number; run: () => Promise<void> }>();
	let busy = false;
	const next = () => {
		if (busy || waiting.size === 0) return;
		const at = middle();
		const job = [...waiting].reduce((a, b) =>
			Math.abs(b.page - at) < Math.abs(a.page - at) ? b : a,
		);
		waiting.delete(job);
		busy = true;
		// A page that fails or is cancelled stays blank; the rest go on.
		job.run()
			.catch(() => {})
			.finally(() => {
				busy = false;
				next();
			});
	};
	return (page: number, run: () => Promise<void>) => {
		const job = { page, run };
		waiting.add(job);
		queueMicrotask(next);
		return () => void waiting.delete(job);
	};
}
