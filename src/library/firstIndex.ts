// SPDX-License-Identifier: GPL-3.0-or-later
// The first indexing of an empty library, shown in place of the search hint until it ends.
import { t } from "../i18n";
import type { IndexStatus } from "../ipc/IndexStatus";

/** Finished files when indexing was first seen running, to measure the pace from. */
export type Sample = { at: number; finished: number };

export type FirstIndex =
	| { phase: "model" }
	| {
			phase: "reading" | "adding" | "paused";
			finished: number;
			total: number;
			/** Some documents are in: a search finds them already. */
			canSearch: boolean;
			eta: string;
	  };

/** The footer's rule: finished is done + failed, of everything known to the queue. */
export const counts = (s: IndexStatus) => {
	const p = s.progress;
	const finished = p.done + p.failed;
	return { finished, total: finished + p.queued + p.running };
};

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
	if (minutes === 1) return t("first.eta.minute");
	return t("first.eta.minutes", { count: minutes });
}

/** Null once nothing is left. The caller shows it only for a library that started empty. */
export function firstIndex(
	status: IndexStatus | null,
	start: Sample | null,
	now: number,
): FirstIndex | null {
	if (!status) return null;
	if (!status.indexing) return { phase: "model" };
	const { finished, total } = counts(status);
	if (finished === total) return null;
	return {
		phase: status.progress.paused
			? "paused"
			: status.progress.phase === "adding_to_search"
				? "adding"
				: "reading",
		finished,
		total,
		canSearch: status.progress.done > 0,
		eta: etaText(start, finished, total, now),
	};
}
