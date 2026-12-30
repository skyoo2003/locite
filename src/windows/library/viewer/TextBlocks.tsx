// SPDX-License-Identifier: GPL-3.0-or-later
// A TXT, Markdown, or DOCX file in the viewer, drawn from the blocks Rust parsed, with the
// chunk's runs marked.
import { type CSSProperties, Fragment, useEffect, useRef } from "react";
import type { Block } from "../../../ipc/Block";
import type { BlockBody } from "../../../ipc/BlockBody";
import type { Run } from "../../../ipc/Run";
import { t } from "../../../lib/i18n";
import { Text } from "../../../ui/Text";

// A wide table scrolls; a tab stop lets the keyboard scroll it too.
const TABLE_SCROLL = { tabIndex: 0, role: "group", "aria-label": t("viewer.table") } as const;
const HEADINGS = [
	{ as: "h2", variant: "title1" },
	{ as: "h3", variant: "title2" },
	{ as: "h4", variant: "title3" },
	{ as: "h5", variant: "headline" },
	{ as: "h6", variant: "headline" },
] as const;

export function TextBlocks({
	blocks,
	scrollTo,
}: {
	blocks: readonly Block[];
	scrollTo: number | null;
}) {
	const box = useRef<HTMLDivElement>(null);
	// Once: the page remounts for another result.
	// biome-ignore lint/correctness/useExhaustiveDependencies: see above
	useEffect(() => {
		const cited = box.current?.querySelector(".viewer-chunk");
		const target = cited ?? (scrollTo === null ? null : box.current?.children[scrollTo]);
		if (!target) return;
		// Blocks take their real height (`content-visibility`) only once they come near the view,
		// which moves the target. So hold it in place for the first frames.
		let top = Number.NaN;
		let frames = 10;
		let next = 0;
		const hold = () => {
			if (target.getBoundingClientRect().top !== top) {
				target.scrollIntoView({ block: cited ? "center" : "start" });
				top = target.getBoundingClientRect().top;
			}
			if (frames-- > 0) next = requestAnimationFrame(hold);
		};
		hold();
		return () => cancelAnimationFrame(next);
	}, []);
	return (
		<div className="viewer-text" ref={box} data-selectable>
			{blocks.map((b, i) => {
				const Box = b.quote > 0 ? "blockquote" : "div";
				return (
					<Box
						// biome-ignore lint/suspicious/noArrayIndexKey: the list never changes
						key={i}
						className="viewer-block"
						data-list={b.indent > 0 || undefined}
						style={{ "--quote": b.quote, "--indent": b.indent } as CSSProperties}
					>
						{b.marker && b.body.kind !== "heading" && (
							<span className="viewer-marker">{b.marker}</span>
						)}
						<Body body={b.body} marker={b.marker} />
					</Box>
				);
			})}
		</div>
	);
}

function Body({ body, marker }: { body: BlockBody; marker: string | null }) {
	switch (body.kind) {
		case "heading":
			return (
				<Text {...HEADINGS[Math.min(body.level, HEADINGS.length) - 1]}>
					{marker && `${marker} `}
					<Runs runs={body.runs} />
				</Text>
			);
		case "paragraph":
			return (
				<p>
					<Runs runs={body.runs} />
				</p>
			);
		case "code":
			return (
				<pre className="viewer-code">
					<Runs runs={body.runs} />
				</pre>
			);
		case "html":
			return <pre className="viewer-code">{body.text}</pre>;
		case "table":
			return (
				<div className="viewer-table" {...TABLE_SCROLL}>
					<table>
						<tbody>
							{body.rows.map((cells, row) => {
								const Cell = body.header && row === 0 ? "th" : "td";
								return (
									// biome-ignore lint/suspicious/noArrayIndexKey: the list never changes
									<tr key={row}>
										{cells.map((runs, column) => (
											// biome-ignore lint/suspicious/noArrayIndexKey: the list never changes
											<Cell key={column}>
												<Runs runs={runs} />
											</Cell>
										))}
									</tr>
								);
							})}
						</tbody>
					</table>
				</div>
			);
	}
}

function Runs({ runs }: { runs: readonly Run[] }) {
	return runs.map((r, i) => {
		let el = <>{r.text}</>;
		if (r.code) el = <code>{el}</code>;
		if (r.italic) el = <em>{el}</em>;
		if (r.bold) el = <strong>{el}</strong>;
		if (r.cited) el = <mark className="viewer-chunk">{el}</mark>;
		// biome-ignore lint/suspicious/noArrayIndexKey: the list never changes
		return <Fragment key={i}>{el}</Fragment>;
	});
}
