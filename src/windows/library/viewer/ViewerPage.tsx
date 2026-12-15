// SPDX-License-Identifier: GPL-3.0-or-later
// The in-app viewer: a search result in its file, with the chunk's place lit. A PDF page or an
// image gets translucent boxes from the index (`SourceView.rects`); a text file gets the chunk
// marked. When the file changed after it was indexed, a banner says so and nothing is lit.
import { invoke } from "@tauri-apps/api/core";
import { ExternalLink, FileWarning } from "lucide-react";
import { VisuallyHidden } from "radix-ui";
import { type CSSProperties, useEffect, useRef, useState } from "react";
import { t } from "../../../lib/i18n";
import type { AppError } from "../../../ipc/AppError";
import type { ErrorCode } from "../../../ipc/ErrorCode";
import type { SourceView } from "../../../ipc/SourceView";
import { Banner } from "../../../ui/Banner";
import { Button } from "../../../ui/Button";
import { EmptyState } from "../../../ui/EmptyState";
import { Text } from "../../../ui/Text";
import { type Rect, sha256Hex, toViewportRect } from "./geometry";
import { headingOffset, markTerms } from "./marks";
import type { PdfDoc, PdfPage } from "./pdf";
import "./viewer.css";

type Bytes = Uint8Array<ArrayBuffer>;
// The file's contents scroll; a tab stop lets the keyboard scroll them too.
const SCROLL = { tabIndex: 0, role: "region", "aria-label": t("viewer.contents") } as const;
type Loaded = { view: SourceView; bytes: Bytes | null; stale: boolean };
type State =
	| { kind: "loading" }
	| { kind: "error"; code: ErrorCode | null }
	| ({ kind: "ready" } & Loaded);

async function load(chunkId: number): Promise<Loaded> {
	const view = await invoke<SourceView>("source_view", { chunkId });
	if (view.kind === "text") return { view, bytes: null, stale: view.stale };
	const bytes = new Uint8Array(
		await invoke<ArrayBuffer>("read_source_bytes", { chunkId }),
	);
	return { view, bytes, stale: (await sha256Hex(bytes)) !== view.sha256 };
}

export function ViewerPage({
	chunkId,
	terms,
}: {
	chunkId: number;
	terms: string[];
}) {
	const [state, setState] = useState<State>({ kind: "loading" });
	useEffect(() => {
		let live = true;
		setState({ kind: "loading" });
		load(chunkId).then(
			(r) => live && setState({ kind: "ready", ...r }),
			(e) =>
				live &&
				setState({ kind: "error", code: (e as Partial<AppError>)?.code ?? null }),
		);
		return () => {
			live = false;
		};
	}, [chunkId]);

	const openInApp = () =>
		void invoke("open_source", { chunkId, mode: "open" }).catch((e) =>
			setState({ kind: "error", code: (e as Partial<AppError>)?.code ?? null }),
		);
	const fallback = (
		<Button icon={ExternalLink} onClick={openInApp}>
			{t("viewer.openInApp")}
		</Button>
	);

	if (state.kind === "loading")
		return (
			<div className="viewer viewer-status" role="status">
				{t("viewer.loading")}
			</div>
		);
	if (state.kind === "error")
		return (
			<div className="viewer viewer-status">
				<EmptyState
					icon={FileWarning}
					title={t(
						state.code === "source_not_found"
							? "search.sourceNotFound"
							: state.code === "source_too_large"
								? "viewer.tooLarge"
								: "viewer.failed",
					)}
					action={fallback}
				/>
			</div>
		);

	const { view, bytes, stale } = state;
	return (
		<div className="viewer">
			<header className="viewer-header">
				<Text as="h1" variant="title3" selectable>
					{view.fileName}
				</Text>
				{fallback}
			</header>
			{stale && (
				<Banner tone="warning" className="viewer-stale">
					{t("viewer.stale")}
				</Banner>
			)}
			{view.kind === "pdf" && bytes && (
				<PdfView
					data={bytes}
					page={view.page}
					rects={stale ? [] : view.rects}
					terms={terms}
				/>
			)}
			{view.kind === "image" && bytes && (
				<ImageView
					data={bytes}
					fileName={view.fileName}
					rects={stale ? [] : view.rects}
				/>
			)}
			{view.kind === "text" && <TextView view={view} />}
		</div>
	);
}

/** Translucent boxes over a page or image, in `viewport` units (`unit`). */
function Overlay({
	rects,
	viewport,
	unit,
}: {
	rects: readonly Rect[];
	viewport: { width: number; height: number };
	unit: "px" | "%";
}) {
	return rects.map((r) => {
		const b = toViewportRect(r, viewport);
		return (
			<div
				key={r.join()}
				className="viewer-highlight"
				aria-hidden
				style={{
					left: `${b.left}${unit}`,
					top: `${b.top}${unit}`,
					width: `${b.width}${unit}`,
					height: `${b.height}${unit}`,
				}}
			/>
		);
	});
}

function PdfView({
	data,
	page,
	rects,
	terms,
}: {
	data: Bytes;
	page: number;
	rects: readonly Rect[];
	terms: string[];
}) {
	const scroller = useRef<HTMLDivElement>(null);
	const [pages, setPages] = useState<PdfPage[] | null>(null);
	const [failed, setFailed] = useState(false);

	useEffect(() => {
		let doc: PdfDoc | null = null;
		let live = true;
		(async () => {
			const { openPdf } = await import("./pdf");
			const d = await openPdf(data);
			doc = d;
			// shortcut: reads every page's size up front; size pages lazily if very long PDFs open slowly.
			const at = (scale: number) =>
				Promise.all(Array.from({ length: d.numPages }, (_, i) => d.page(i + 1, scale)));
			// The widest page fits; a window resize keeps this scale.
			const widest = Math.max(...(await at(1)).map((p) => p.width));
			const room = (scroller.current?.clientWidth ?? 0) - 48;
			const scale = room > 0 ? Math.min(2, Math.max(0.5, room / widest)) : 1;
			const all = await at(scale);
			if (live) setPages(all);
		})().catch(() => live && setFailed(true));
		return () => {
			live = false;
			doc?.destroy();
		};
	}, [data]);

	// Jump to the chunk once the pages have their sizes: its first box, else its page.
	useEffect(() => {
		if (!pages) return;
		const el = scroller.current;
		const target =
			el?.querySelector(`[data-page="${page}"] .viewer-highlight`) ??
			el?.querySelector(`[data-page="${page}"]`);
		target?.scrollIntoView({
			block: rects.length > 0 ? "center" : "start",
		});
	}, [pages, page, rects]);

	if (failed)
		return (
			<Banner tone="error" className="viewer-stale">
				{t("viewer.failed")}
			</Banner>
		);
	return (
		<div
			className="viewer-scroll viewer-pages"
			ref={scroller}
			{...SCROLL}
		>
			{rects.length > 0 && (
				<VisuallyHidden.Root role="status">
					{t("viewer.highlighted", { page })}
				</VisuallyHidden.Root>
			)}
			{pages?.map((p, i) => (
				<PdfPageView
					// biome-ignore lint/suspicious/noArrayIndexKey: a page's number is its identity
					key={i}
					number={i + 1}
					page={p}
					rects={i + 1 === page ? rects : []}
					terms={terms}
				/>
			))}
		</div>
	);
}

/** One page, drawn once it comes near the view. */
function PdfPageView({
	number,
	page,
	rects,
	terms,
}: {
	number: number;
	page: PdfPage;
	rects: readonly Rect[];
	terms: string[];
}) {
	const box = useRef<HTMLElement>(null);
	const canvas = useRef<HTMLCanvasElement>(null);
	const text = useRef<HTMLDivElement>(null);
	const [rendered, setRendered] = useState(false);

	useEffect(() => {
		const el = box.current;
		if (!el) return;
		let started = false;
		const draw = () => {
			if (started || !canvas.current || !text.current) return;
			started = true;
			const layer = text.current;
			page
				.render(canvas.current, layer)
				.then(() => {
					markTerms(layer, terms);
					setRendered(true);
				})
				.catch(() => {});
		};
		if (typeof IntersectionObserver === "undefined") {
			draw();
			return;
		}
		// shortcut: a drawn page is never released; drop far canvases if long PDFs use too much memory.
		const seen = new IntersectionObserver(
			(entries) => entries.some((e) => e.isIntersecting) && draw(),
			{ rootMargin: "100% 0px" },
		);
		seen.observe(el);
		return () => seen.disconnect();
	}, [page, terms]);

	return (
		<section
			ref={box}
			className="viewer-page"
			data-page={number}
			data-rendered={rendered || undefined}
			aria-label={t("viewer.page", { page: number })}
			style={
				{
					width: page.width,
					height: page.height,
					// pdf.js's text layer sizes its spans from this.
					"--total-scale-factor": page.scale,
				} as CSSProperties
			}
		>
			<canvas ref={canvas} aria-hidden />
			<div ref={text} className="textLayer" />
			<Overlay rects={rects} viewport={page} unit="px" />
		</section>
	);
}

function ImageView({
	data,
	fileName,
	rects,
}: {
	data: Bytes;
	fileName: string;
	rects: readonly Rect[];
}) {
	const [url, setUrl] = useState<string | null>(null);
	const box = useRef<HTMLDivElement>(null);
	useEffect(() => {
		const type = /\.png$/i.test(fileName) ? "image/png" : "image/jpeg";
		const u = URL.createObjectURL(new Blob([data], { type }));
		setUrl(u);
		return () => URL.revokeObjectURL(u);
	}, [data, fileName]);
	return (
		<div className="viewer-scroll" {...SCROLL}>
			{rects.length > 0 && (
				<VisuallyHidden.Root role="status">
					{t("viewer.highlightedImage")}
				</VisuallyHidden.Root>
			)}
			<div className="viewer-image" ref={box}>
				{url && (
					<img
						src={url}
						alt={fileName}
						onLoad={() =>
							box.current
								?.querySelector(".viewer-highlight")
								?.scrollIntoView({ block: "center" })
						}
					/>
				)}
				<Overlay rects={rects} viewport={{ width: 100, height: 100 }} unit="%" />
			</div>
		</div>
	);
}

function TextView({ view }: { view: Extract<SourceView, { kind: "text" }> }) {
	const target = useRef<HTMLElement>(null);
	// Once: the page remounts for another result.
	useEffect(() => {
		target.current?.scrollIntoView({ block: "center" });
	}, []);
	const { text, range } = view;
	if (range) {
		const [a, b] = range;
		return (
			<div className="viewer-scroll" {...SCROLL}>
				<pre className="viewer-text">
					{text.slice(0, a)}
					<mark ref={target} className="viewer-chunk">
						{text.slice(a, b)}
					</mark>
					{text.slice(b)}
				</pre>
			</div>
		);
	}
	const at = headingOffset(text, view.section);
	if (at < 0)
		return (
			<div className="viewer-scroll" {...SCROLL}>
				<pre className="viewer-text">{text}</pre>
			</div>
		);
	const end = text.indexOf("\n", at);
	const stop = end < 0 ? text.length : end;
	return (
		<div className="viewer-scroll" {...SCROLL}>
			<pre className="viewer-text">
				{text.slice(0, at)}
				<span ref={target}>{text.slice(at, stop)}</span>
				{text.slice(stop)}
			</pre>
		</div>
	);
}
