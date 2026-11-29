// SPDX-License-Identifier: GPL-3.0-or-later
import { invoke } from "@tauri-apps/api/core";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { ChunkContext } from "../ipc/ChunkContext";
import type { SearchHit } from "../ipc/SearchHit";
import { matchedTerms, termSpans } from "../quickSearch";
import { splitHighlights } from "../search";
import { Marked } from "./SearchResultCard";

/** `label` names the text. The text scrolls on its own, so it is a region that takes focus and keys. */
type Props = { hit: SearchHit; className: string; label: string };

/** The hit's chunk with the text around it (`expand_context`); the snippet until that arrives. */
export function HitContext({ hit, className, label }: Props) {
	const [loaded, setLoaded] = useState<{ id: number; ctx: ChunkContext }>();
	const pane = useRef<HTMLElement>(null);
	const main = useRef<HTMLSpanElement>(null);

	useEffect(() => {
		let live = true;
		invoke<ChunkContext>("expand_context", { chunkId: hit.chunkId }).then(
			(ctx) => live && setLoaded({ id: hit.chunkId, ctx }),
			// A file gone since the search keeps its snippet; opening it reports it.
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
		<Marked
			segments={splitHighlights(text, termSpans(text, terms))}
			as="mark"
		/>
	);
	return (
		<section
			ref={pane}
			className={className}
			data-selectable
			aria-label={label}
			// biome-ignore lint/a11y/noNoninteractiveTabindex: a scrolling region must be keyboard-reachable
			tabIndex={0}
		>
			{ctx?.before && (
				<span className="hit-context-near">{marked(ctx.before)}</span>
			)}
			<span ref={main}>{marked(ctx ? ctx.text : hit.snippet)}</span>
			{ctx?.after && (
				<span className="hit-context-near">{marked(ctx.after)}</span>
			)}
		</section>
	);
}
