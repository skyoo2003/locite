// SPDX-License-Identifier: GPL-3.0-or-later
// The first indexing of an empty library, shown in place of the search hint until it ends.
import { t } from "./i18n";
import type { IndexProgress } from "../ipc/IndexProgress";
import type { IndexStatus } from "../ipc/IndexStatus";

/** Finished files when indexing was first seen running, to measure the pace from. */
export type Sample = { at: number; finished: number };

/** Pages left when only scanned pages were first seen left, to measure their pace from. */
export type ScanSample = { at: number; pages: number };

export type FirstIndex =
	| { phase: "model" }
	/** Every file is in; only scanned pages are left to read. */
	| {
			phase: "scans";
			pages: number;
			canSearch: boolean;
			/** Null while paused. */
			eta: string | null;
	  }
	| {
			phase: "reading" | "adding" | "paused";
			finished: number;
			total: number;
			/** Some documents are in, so a search finds them already. */
			canSearch: boolean;
			eta: string;
	  };

/** The footer's rule: finished is done + failed, of everything known to the queue. */
export const counts = (s: IndexStatus) => {
	const p = s.progress;
	const finished = p.done + p.failed;
	return { finished, total: finished + p.queued + p.running };
};

/** The banner over results that may miss something, or null when nothing is left to index. */
export function partialText(p: IndexProgress): string | null {
	const files = p.queued + p.running;
	if (files) return t("search.indexing", { count: files });
	if (p.ocrPages) return t("search.scans", { count: p.ocrPages });
	if (p.ocrFailed) return t("search.scansFailed", { count: p.ocrFailed });
	return null;
}

const MIN_FILES = 3;
const MIN_MS = 5000;

export function etaText(
	start: Sample | null,
	finished: number,
	total: number,
	now: number,
) {
	const files = start ? finished - start.finished : 0;
	const ms = start ? now - start.at : 0;
	if (!start || files < MIN_FILES || ms < MIN_MS)
		return t("first.eta.estimating");
	const minutes = Math.round(((total - finished) * ms) / files / 60_000);
	if (minutes < 1) return t("first.eta.lessThanMinute");
	return t("first.eta.minutes", { count: minutes });
}

/** Null once nothing is left. The caller shows it only for a library that started empty. */
export function firstIndex(
	status: IndexStatus | null,
	start: Sample | null,
	now: number,
	scans: ScanSample | null = null,
): FirstIndex | null {
	if (!status) return null;
	if (!status.indexing) return { phase: "model" };
	const { finished, total } = counts(status);
	const { ocrPages: pages, paused, done } = status.progress;
	const canSearch = done > 0;
	if (finished === total) {
		if (!pages) return null;
		const from = scans && { at: scans.at, finished: 0 };
		const all = scans?.pages ?? pages;
		return {
			phase: "scans",
			pages,
			canSearch,
			eta: paused ? null : etaText(from, all - pages, all, now),
		};
	}
	return {
		phase: paused
			? "paused"
			: status.progress.phase === "adding_to_search"
				? "adding"
				: "reading",
		finished,
		total,
		canSearch,
		eta: etaText(start, finished, total, now),
	};
}
