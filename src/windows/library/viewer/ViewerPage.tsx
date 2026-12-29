// SPDX-License-Identifier: GPL-3.0-or-later
// The in-app viewer: a search result in its file, with the chunk's place lit. A PDF page or an
// image gets translucent boxes from the index (`SourceView.rects`); a text file gets the chunk
// marked in its blocks (TextBlocks.tsx). When the file changed after it was indexed, a banner says
// so and nothing is lit.
import { invoke } from "@tauri-apps/api/core";
import { ExternalLink, FileWarning } from "lucide-react";
import { VisuallyHidden } from "radix-ui";
import {
	type CSSProperties,
	memo,
	useCallback,
	useEffect,
	useLayoutEffect,
	useRef,
	useState,
} from "react";
import { flushSync } from "react-dom";
import { t } from "../../../lib/i18n";
import type { AppError } from "../../../ipc/AppError";
import type { ErrorCode } from "../../../ipc/ErrorCode";
import type { SourceView } from "../../../ipc/SourceView";
import { Banner } from "../../../ui/Banner";
import { Button } from "../../../ui/Button";
import { EmptyState } from "../../../ui/EmptyState";
import { Text } from "../../../ui/Text";
import { FavoriteButton, type Favorites } from "../Favorites";
import { type Rect, sha256Hex, toViewportRect } from "./geometry";
import { type Anchor, NEAR, nearestFirst, pageAt, pageScale } from "./layout";
import { markTerms } from "./marks";
import type { PdfDoc, PdfPage, Task } from "./pdf";
import { TextBlocks } from "./TextBlocks";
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
	favorites,
}: {
	chunkId: number;
	terms: string[];
	favorites: Favorites;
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
				<FavoriteButton docId={view.docId} favorites={favorites} />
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
			{view.kind === "text" && (
				<div className="viewer-scroll" {...SCROLL}>
					<TextBlocks blocks={view.blocks} scrollTo={view.scrollTo} />
				</div>
			)}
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

// Room beside a page: the scroller's padding and a little air.
const MARGIN = 48;
/** How long the window keeps its size before pages are drawn again at the new scale. */
const SETTLE_MS = 150;
const NO_RECTS: readonly Rect[] = [];
type Span = { from: number; to: number };
const inside = (s: Span | null, page: number) =>
	s !== null && page >= s.from && page <= s.to;
const sameSpan = (next: Span | null) => (old: Span | null) =>
	old?.from === next?.from && old?.to === next?.to ? old : next;

/** The pages of `numbers` that could be read. The others keep the first page's size. */
async function readPages(doc: PdfDoc, numbers: number[]) {
	const read = await Promise.allSettled(numbers.map((n) => doc.page(n)));
	return read.flatMap((r, i): [number, PdfPage][] =>
		r.status === "fulfilled" ? [[numbers[i] as number, r.value]] : [],
	);
}

const around = ({ from, to }: Span, count: number) => {
	const first = Math.max(1, from - NEAR);
	const last = Math.min(count, to + NEAR);
	return Array.from({ length: Math.max(0, last - first + 1) }, (_, i) => first + i);
};

/** A PDF, laid out from its first page's size. Only the pages near the view are read and drawn,
 * and the point in the middle of the view stays put when a size or the window changes (ADR-131). */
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
	const [opened, setOpened] = useState<{ doc: PdfDoc; first: PdfPage } | null>(null);
	const [pages, setPages] = useState<ReadonlyMap<number, PdfPage>>(new Map());
	const [failed, setFailed] = useState(false);
	const [view, setView] = useState({ width: 0, height: 0 });
	const [drawnWidth, setDrawnWidth] = useState(0);
	const [seen, setSeen] = useState<Span | null>(null);
	const [selected, setSelected] = useState<Span | null>(null);
	const anchor = useRef<Anchor | null>(null);
	/** The scroll offset that `anchor` was last put back with, until the reader scrolls. */
	const held = useRef(Number.NaN);
	const [queue] = useState(() => nearestFirst(() => anchor.current?.page ?? page));

	useEffect(() => {
		let doc: PdfDoc | null = null;
		let live = true;
		(async () => {
			const { openPdf } = await import("./pdf");
			const d = await openPdf(data);
			doc = d;
			if (!live) return d.destroy();
			const [first, near] = await Promise.all([
				d.page(1),
				readPages(d, around({ from: page, to: page }, d.numPages)),
			]);
			if (!live) return;
			setPages(new Map([[1, first], ...near]));
			setOpened({ doc: d, first });
		})().catch(() => live && setFailed(true));
		return () => {
			live = false;
			doc?.destroy();
		};
	}, [data, page]);

	useLayoutEffect(() => {
		const el = scroller.current;
		if (!el) return;
		const measure = () =>
			setView((v) =>
				v.width === el.clientWidth && v.height === el.clientHeight
					? v
					: { width: el.clientWidth, height: el.clientHeight },
			);
		measure();
		setDrawnWidth(el.clientWidth);
		// It reports at most once per frame.
		const resized = new ResizeObserver(measure);
		resized.observe(el);
		return () => resized.disconnect();
	}, []);

	useEffect(() => {
		const timer = setTimeout(() => setDrawnWidth(view.width), SETTLE_MS);
		return () => clearTimeout(timer);
	}, [view.width]);

	/** Notes which pages are in view and, once the reader has scrolled, what is in the middle. */
	const look = useCallback(() => {
		const el = scroller.current;
		const sheets = el?.getElementsByClassName("viewer-page");
		if (!el || !sheets?.length) return;
		const rect = (n: number) => (sheets[n - 1] as Element).getBoundingClientRect();
		const at = (y: number) => pageAt(y, sheets.length, (n) => rect(n).top);
		const top = el.getBoundingClientRect().top;
		setSeen(sameSpan({ from: at(top), to: at(top + el.clientHeight) }));
		if (el.scrollTop === held.current) return;
		held.current = Number.NaN;
		const middle = top + el.clientHeight / 2;
		const number = at(middle);
		const box = rect(number);
		anchor.current = {
			page: number,
			at: box.height > 0 ? (middle - box.top) / box.height : 0,
		};
	}, []);

	useEffect(() => {
		const el = scroller.current;
		// The browser sends it once per frame.
		el?.addEventListener("scroll", look, { passive: true });
		return () => el?.removeEventListener("scroll", look);
	}, [look]);

	// The first layout jumps to the chunk: its first box, else its page. Each later one puts the
	// middle of the view back where it was.
	// biome-ignore lint/correctness/useExhaustiveDependencies: `pages` and `view` change the layout
	useLayoutEffect(() => {
		const el = scroller.current;
		if (!el || !opened) return;
		const at = anchor.current;
		if (at) {
			const box = el
				.querySelector(`[data-page="${at.page}"]`)
				?.getBoundingClientRect();
			if (box) {
				const middle = el.getBoundingClientRect().top + el.clientHeight / 2;
				const off = box.top + at.at * box.height - middle;
				if (Math.abs(off) >= 0.5) el.scrollTop += off;
				held.current = el.scrollTop;
			}
		} else {
			const target =
				el.querySelector(`[data-page="${page}"] .viewer-highlight`) ??
				el.querySelector(`[data-page="${page}"]`);
			target?.scrollIntoView({ block: rects.length > 0 ? "center" : "start" });
		}
		look();
	}, [opened, pages, view, page, rects, look]);

	useEffect(() => {
		if (!opened || !seen) return;
		const missing = around(seen, opened.doc.numPages).filter((n) => !pages.has(n));
		if (missing.length === 0) return;
		let live = true;
		readPages(opened.doc, missing).then((read) => {
			if (!live || read.length === 0) return;
			// The reader may have scrolled since the last event. Note where to, and change the layout
			// before they can go on, or it would put them back.
			look();
			flushSync(() => setPages((old) => new Map([...old, ...read])));
		});
		return () => {
			live = false;
		};
	}, [opened, seen, pages, look]);

	// A page inside the selection keeps its text while it is far away, so copying is complete.
	useEffect(() => {
		const changed = () => {
			const s = document.getSelection();
			const pageOf = (node: Node | null | undefined) => {
				const el = node instanceof Element ? node : node?.parentElement;
				const sheet = el?.closest<HTMLElement>(".viewer-page");
				return sheet && scroller.current?.contains(sheet)
					? Number(sheet.dataset.page)
					: null;
			};
			const a = s?.isCollapsed ? null : pageOf(s?.anchorNode);
			const b = s?.isCollapsed ? null : pageOf(s?.focusNode);
			setSelected(
				sameSpan(
					a === null || b === null
						? null
						: { from: Math.min(a, b), to: Math.max(a, b) },
				),
			);
		};
		document.addEventListener("selectionchange", changed);
		return () => document.removeEventListener("selectionchange", changed);
	}, []);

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
			{opened &&
				Array.from({ length: opened.doc.numPages }, (_, i) => {
					const number = i + 1;
					const own = pages.get(number);
					const size = own ?? opened.first;
					const scale = pageScale(view.width - MARGIN, opened.first, size);
					return (
						<PdfPageView
							key={number}
							number={number}
							page={own}
							width={size.width * scale}
							height={size.height * scale}
							scale={scale}
							drawScale={pageScale(drawnWidth - MARGIN, opened.first, size)}
							near={
								seen !== null &&
								number >= seen.from - NEAR &&
								number <= seen.to + NEAR
							}
							selected={inside(selected, number)}
							rects={number === page ? rects : NO_RECTS}
							terms={terms}
							queue={queue}
						/>
					);
				})}
		</div>
	);
}

/** One page: a blank sheet until it comes near the view, and again once it is far. */
const PdfPageView = memo(function PdfPageView({
	number,
	page,
	width,
	height,
	scale,
	drawScale,
	near,
	selected,
	rects,
	terms,
	queue,
}: {
	number: number;
	/** Not there until the page is read. Its size is then the first page's. */
	page: PdfPage | undefined;
	width: number;
	height: number;
	scale: number;
	drawScale: number;
	near: boolean;
	selected: boolean;
	rects: readonly Rect[];
	terms: string[];
	queue: ReturnType<typeof nearestFirst>;
}) {
	const picture = useRef<HTMLDivElement>(null);
	const text = useRef<HTMLDivElement>(null);
	const [drawn, setDrawn] = useState(false);
	const [written, setWritten] = useState(false);
	const [keepsText, setKeepsText] = useState(near);
	const wantsText = near || (keepsText && selected);
	if (wantsText !== keepsText) setKeepsText(wantsText);

	// A new scale draws a second canvas, and the old one stays, stretched, until it is ready.
	useEffect(() => {
		const box = picture.current;
		if (!near || !page || !box) return;
		const canvas = document.createElement("canvas");
		let task: Task | null = null;
		let live = true;
		const forget = queue(number, async () => {
			task = page.draw(canvas, drawScale);
			await task.done;
			if (!live) return;
			for (const old of box.querySelectorAll("canvas")) free(old);
			empty(box);
			box.append(canvas);
			setDrawn(true);
		});
		return () => {
			live = false;
			forget();
			task?.cancel();
			if (!canvas.isConnected) free(canvas);
		};
	}, [near, page, drawScale, number, queue]);

	useEffect(() => {
		const layer = text.current;
		if (!wantsText || !page || !layer) return;
		let task: Task | null = null;
		let live = true;
		const forget = queue(number, async () => {
			empty(layer);
			task = page.text(layer);
			await task.done;
			if (!live) return;
			markTerms(layer, terms);
			setWritten(true);
		});
		return () => {
			live = false;
			forget();
			task?.cancel();
			empty(layer);
			setWritten(false);
		};
	}, [wantsText, page, terms, number, queue]);

	// Last, so the drawing above is cancelled before its page is cleaned up.
	useEffect(() => {
		const box = picture.current;
		if (!near || !page || !box) return;
		return () => {
			for (const old of box.querySelectorAll("canvas")) free(old);
			empty(box);
			page.cleanup();
			setDrawn(false);
		};
	}, [near, page]);

	return (
		<section
			className="viewer-page"
			data-page={number}
			data-rendered={(drawn && written) || undefined}
			aria-label={t("viewer.page", { page: number })}
			style={
				{
					width,
					height,
					// pdf.js's text layer sizes its spans from this.
					"--total-scale-factor": scale,
				} as CSSProperties
			}
		>
			{(wantsText || rects.length > 0) && (
				<div className="viewer-layers">
					<div ref={picture} aria-hidden />
					<div ref={text} className="textLayer" />
					<Overlay rects={rects} viewport={{ width, height }} unit="px" />
				</div>
			)}
		</section>
	);
});

/** WebKit keeps a dropped canvas's pixels until it collects garbage. An empty one has none. */
function free(canvas: HTMLCanvasElement) {
	canvas.width = 0;
	canvas.height = 0;
}

/** Not `replaceChildren()`: WebKit kept every node it removed, 0.1 MB for each page (ADR-131). */
function empty(box: HTMLElement) {
	while (box.lastChild) box.lastChild.remove();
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
