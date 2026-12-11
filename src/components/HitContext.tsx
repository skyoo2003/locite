// SPDX-License-Identifier: GPL-3.0-or-later
import { invoke } from "@tauri-apps/api/core";
import {
	type KeyboardEvent,
	useEffect,
	useLayoutEffect,
	useRef,
	useState,
} from "react";
import { t } from "../lib/i18n";
import type { ExpandedContext } from "../ipc/ExpandedContext";
import type { SearchHit } from "../ipc/SearchHit";
import { MAX_CONTEXT, matchedTerms, termSpans } from "../lib/quickSearch";
import { splitHighlights } from "../lib/search";
import { Marked } from "./SearchResultCard";

type Props = {
	hit: SearchHit;
	className: string;
	/** Names the text. The text scrolls on its own, so it is a region that takes focus and keys. */
	label: string;
	/** Neighboring chunks shown on each side, 1 to `MAX_CONTEXT`. */
	level?: number;
	/** Set to let Space or → show one more chunk on each side, and ← one fewer. */
	onLevel?(level: number): void;
};

type ContextPiece =
	| { kind: "text"; text: string; hit: boolean }
	| { kind: "page"; page: number | null };

/** Cuts the context at the hit's range and at each page break, in order. */
function contextPieces(ctx: ExpandedContext): ContextPiece[] {
	const cuts = new Set([0, ctx.hit[0], ctx.hit[1], ctx.text.length]);
	for (const b of ctx.pageBreaks) cuts.add(b.at);
	const at = [...cuts].sort((a, b) => a - b);
	const out: ContextPiece[] = [];
	at.slice(1).forEach((end, i) => {
		const start = at[i] ?? 0;
		const brk = ctx.pageBreaks.find((b) => b.at === start);
		if (brk) out.push({ kind: "page", page: brk.page });
		const text = ctx.text.slice(start, end);
		if (text)
			out.push({
				kind: "text",
				text,
				hit: start >= ctx.hit[0] && end <= ctx.hit[1],
			});
	});
	return out;
}

/** The hit's chunk with `level` chunks around it (`expand_context`); the snippet until that arrives. */
export function HitContext({
	hit,
	className,
	label,
	level = 1,
	onLevel,
}: Props) {
	const [loaded, setLoaded] = useState<{ id: number; ctx: ExpandedContext }>();
	const pane = useRef<HTMLElement>(null);
	const main = useRef<HTMLSpanElement>(null);

	useEffect(() => {
		let live = true;
		invoke<ExpandedContext>("expand_context", {
			chunkId: hit.chunkId,
			before: level,
			after: level,
		}).then(
			(ctx) => live && setLoaded({ id: hit.chunkId, ctx }),
			// A file gone since the search keeps its snippet; opening it reports it.
			() => {},
		);
		return () => {
			live = false;
		};
	}, [hit.chunkId, level]);
	const ctx = loaded?.id === hit.chunkId ? loaded.ctx : null;

	// Keep the hit's own chunk in view, with the text before it a scroll away.
	useLayoutEffect(() => {
		if (pane.current && main.current)
			pane.current.scrollTop = ctx ? main.current.offsetTop : 0;
	}, [ctx]);

	const onKeyDown = (e: KeyboardEvent) => {
		if (!onLevel || e.metaKey || e.ctrlKey || e.altKey || e.shiftKey) return;
		const next =
			e.key === " " || e.key === "ArrowRight"
				? Math.min(level + 1, MAX_CONTEXT)
				: e.key === "ArrowLeft"
					? Math.max(level - 1, 1)
					: level;
		if (next === level) return;
		e.preventDefault();
		e.stopPropagation();
		onLevel(next);
	};

	const terms = matchedTerms(hit);
	const marked = (text: string) => (
		<Marked
			segments={splitHighlights(text, termSpans(text, terms))}
			as="mark"
		/>
	);
	let first = true;
	return (
		<section
			ref={pane}
			className={className}
			data-selectable
			aria-label={label}
			// biome-ignore lint/a11y/noNoninteractiveTabindex: a scrolling region must be keyboard-reachable
			tabIndex={0}
			onKeyDown={onKeyDown}
		>
			{ctx ? (
				contextPieces(ctx).map((p, i) => {
					if (p.kind === "page")
						return (
							// biome-ignore lint/suspicious/noArrayIndexKey: pieces have no identity but their order
							// biome-ignore lint/a11y/useSemanticElements: an <hr> cannot hold the page number
							<span key={i} role="separator" className="hit-context-page">
								{p.page === null ? "" : t("context.page", { page: p.page })}
							</span>
						);
					const ref = p.hit && first ? main : undefined;
					if (p.hit) first = false;
					return (
						<span
							// biome-ignore lint/suspicious/noArrayIndexKey: pieces have no identity but their order
							key={i}
							ref={ref}
							className={p.hit ? "hit-context-hit" : "hit-context-near"}
						>
							{marked(p.text)}
						</span>
					);
				})
			) : (
				<span ref={main}>{marked(hit.snippet)}</span>
			)}
		</section>
	);
}
