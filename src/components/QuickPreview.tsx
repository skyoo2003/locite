// SPDX-License-Identifier: GPL-3.0-or-later
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { t } from "../i18n";
import type { ChunkContext } from "../ipc/ChunkContext";
import type { SearchHit } from "../ipc/SearchHit";
import { matchedTerms, termSpans } from "../quickSearch";
import { splitHighlights } from "../search";
import { SourceChip } from "../ui/SourceChip";
import { hitDate, Marked } from "./SearchResultCard";

type Props = { hit: SearchHit; index: number; onOpen(): void };

/** The selected hit with the text around it (`expand_context`); the snippet until that arrives. */
export function QuickPreview({ hit, index, onOpen }: Props) {
	const [loaded, setLoaded] = useState<{ id: number; ctx: ChunkContext }>();
	const pane = useRef<HTMLDivElement>(null);
	const main = useRef<HTMLSpanElement>(null);

	useEffect(() => {
		let live = true;
		invoke<ChunkContext>("expand_context", { chunkId: hit.chunkId }).then(
			(ctx) => live && setLoaded({ id: hit.chunkId, ctx }),
			// A file gone since the search keeps its snippet; Enter reports it.
			() => {},
		);
		return () => {
			live = false;
		};
	}, [hit.chunkId]);
	const ctx = loaded?.id === hit.chunkId ? loaded.ctx : null;

	// Start at the hit's own chunk, with the text before it a scroll away.
	useLayoutEffect(() => {
		if (pane.current && main.current)
			pane.current.scrollTop = ctx ? main.current.offsetTop : 0;
	}, [ctx]);

	const terms = matchedTerms(hit);
	const marked = (text: string) => (
		<Marked segments={splitHighlights(text, termSpans(text, terms))} as="mark" />
	);
	const where =
		hit.page !== null
			? t("card.page", { page: hit.page })
			: (hit.sectionPath ?? undefined);
	const date = hitDate(hit);
	return (
		<aside className="quick-preview" aria-label={t("quick.preview")}>
			<SourceChip
				index={index}
				label={hit.fileName}
				location={where}
				onOpen={onOpen}
				tabIndex={-1}
			/>
			<div className="quick-preview-meta">
				{date ? `${hit.folderLabel} · ${date}` : hit.folderLabel}
			</div>
			<div ref={pane} className="quick-preview-text" data-selectable>
				{ctx?.before && (
					<span className="quick-context">{marked(ctx.before)}</span>
				)}
				<span ref={main}>{marked(ctx ? ctx.text : hit.snippet)}</span>
				{ctx?.after && <span className="quick-context">{marked(ctx.after)}</span>}
			</div>
		</aside>
	);
}
