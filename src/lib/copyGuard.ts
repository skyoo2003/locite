// SPDX-License-Identifier: GPL-3.0-or-later
// The one path to the clipboard. Every copy (quick search, the library, the Q&A answer, and
// Compare's citations) goes through this module; nothing else may invoke `preview_copy` or
// `commit_copy`.
import { invoke } from "@tauri-apps/api/core";
import { useRef, useState } from "react";
import { type MessageKey, t } from "./i18n";
import type { CopyPreview } from "../ipc/CopyPreview";
import type { CopySource } from "../ipc/CopySource";
import type { PiiKind } from "../ipc/PiiKind";
import type { SearchHit } from "../ipc/SearchHit";

/** A hit's citation; `context` chunks on each side are copied too. */
export const citationSource = (hit: SearchHit, context = 0): CopySource => ({
	kind: "citation",
	chunkId: hit.chunkId,
	before: context,
	after: context,
});

const commit = (source: CopySource, masked: boolean, keep: PiiKind[]) =>
	invoke<number>("commit_copy", { source, masked, keep });

/** Each kind found, once, in the order it first appears. */
export const kindsOf = (preview: CopyPreview): PiiKind[] => [
	...new Set(preview.matches.map((m) => m.kind)),
];

/** A copy waiting on the preview. `mask` holds the kinds the user keeps masked. */
export type PendingCopy = {
	source: CopySource;
	preview: CopyPreview;
	mask: PiiKind[];
};

/** The status line after a copy, by what was copied. */
const COPIED = {
	citation: "search.copied",
	answer: "answer.copied",
	citations: "compare.copied",
	pack: "compare.copied",
} as const satisfies Record<CopySource["kind"], MessageKey>;

/** The status line after a copy. */
export const copiedText = (masked: number, source: CopySource) =>
	masked > 0
		? t("pii.count", { count: masked })
		: t(
				source.kind === "pack" && source.items.length === 1
					? "search.copied"
					: COPIED[source.kind],
			);

/** `onCopied` gets the status line for the copy; `onError` the AppError. */
export function useCopyGuard(
	onCopied: (status: string) => void,
	onError: (e: unknown) => void,
) {
	const [pending, setPending] = useState<PendingCopy | null>(null);
	// Bumped by every copy, cancel, and masked copy, so a late preview for a dropped copy is ignored.
	const gen = useRef(0);
	const settle = (source: CopySource, masked: boolean, keep: PiiKind[]) =>
		commit(source, masked, keep).then(
			(n) => onCopied(copiedText(n, source)),
			onError,
		);

	/** Copies at once when there is nothing to warn about, else shows the preview. Warning off
	 * means a plain copy. */
	const copy = async (source: CopySource) => {
		const id = ++gen.current;
		try {
			const preview = await invoke<CopyPreview>("preview_copy", { source });
			if (gen.current !== id) return;
			if (!preview.warn || preview.matches.length === 0)
				return settle(source, false, []);
			setPending({ source, preview, mask: kindsOf(preview) });
		} catch (e) {
			onError(e);
		}
	};

	/** Every match masked, with no preview. */
	const copyMasked = (source: CopySource) => {
		gen.current++;
		setPending(null);
		return settle(source, true, []);
	};

	const toggle = (kind: PiiKind, on: boolean) =>
		setPending(
			(p) =>
				p && {
					...p,
					mask: on ? [...p.mask, kind] : p.mask.filter((k) => k !== kind),
				},
		);

	/** Copies the previewed source, masking the kinds still toggled on. */
	const confirm = () => {
		if (!pending) return;
		setPending(null);
		const keep = kindsOf(pending.preview).filter(
			(k) => !pending.mask.includes(k),
		);
		return settle(pending.source, pending.mask.length > 0, keep);
	};

	return {
		pending,
		copy,
		copyMasked,
		toggle,
		confirm,
		cancel: () => {
			gen.current++;
			setPending(null);
		},
	};
}

export type CopyGuard = ReturnType<typeof useCopyGuard>;
