// SPDX-License-Identifier: GPL-3.0-or-later
// The first-run window's four steps. Rust keeps the step (`set_onboarding`), so a quit resumes.
import { t } from "../i18n";
import type { OnboardingStep } from "../ipc/OnboardingStep";

export const STEPS = ["welcome", "folder", "model", "try"] as const;
export type Step = (typeof STEPS)[number];

/** Reopened from Help after it was done: start over. */
export const startAt = (saved: OnboardingStep): Step =>
	saved === "done" ? "welcome" : saved;

/** Continue and Skip both move on; past the last step is done. */
export const next = (s: Step): OnboardingStep =>
	STEPS[STEPS.indexOf(s) + 1] ?? "done";

export const previous = (s: Step): Step =>
	STEPS[Math.max(0, STEPS.indexOf(s) - 1)] ?? s;

// Must match `ingest::watcher::ESTIMATE_CAP`.
const ESTIMATE_CAP = 100_000;

/** The estimate under an added folder; null when the walk failed, so nothing is claimed. */
export function filesText(files: number | null): string | null {
	if (files === null) return null;
	if (files === 0) return t("onb.folder.filesNone");
	if (files >= ESTIMATE_CAP) return t("onb.folder.filesMany");
	if (files === 1) return t("onb.folder.filesOne");
	return t("onb.folder.files", { count: files.toLocaleString() });
}
