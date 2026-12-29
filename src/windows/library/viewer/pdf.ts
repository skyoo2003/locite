// SPDX-License-Identifier: GPL-3.0-or-later
// pdf.js for the viewer. ViewerPage loads this module with import(), so pdf.js reaches the
// window only when a PDF is shown. pdf.js reads the bytes it is given; it fetches only its
// own cmaps, fonts, and image decoders, from this app's origin (vite.config.ts copies them).
import {
	GlobalWorkerOptions,
	getDocument,
	TextLayer,
} from "pdfjs-dist/legacy/build/pdf.mjs";
import workerSource from "pdfjs-dist/legacy/build/pdf.worker.min.mjs?raw";

/** `cancel` makes `done` reject, unless it has settled. */
export type Task = { done: Promise<void>; cancel(): void };
export type PdfPage = {
	/** CSS px at scale 1, page rotation and crop box applied. */
	width: number;
	height: number;
	draw(canvas: HTMLCanvasElement, scale: number): Task;
	/** `layer` is empty. Sized by the page's `--total-scale-factor`, so it follows a new scale by itself. */
	text(layer: HTMLElement): Task;
	/** Drops what pdf.js keeps to draw the page again. */
	cleanup(): void;
};
export type PdfDoc = {
	numPages: number;
	page(number: number): Promise<PdfPage>;
	destroy(): void;
};

let worker: Worker | null = null;
// From a blob, as CSP worker-src allows, so no worker file is fetched or served.
const workerPort = () => {
	worker ??= new Worker(
		URL.createObjectURL(new Blob([workerSource], { type: "text/javascript" })),
		{ type: "module" },
	);
	return worker;
};

// Absolute, because the worker runs from a blob: URL.
const asset = (dir: string) => new URL(`/pdfjs/${dir}/`, window.location.href).href;

export async function openPdf(data: Uint8Array): Promise<PdfDoc> {
	GlobalWorkerOptions.workerPort = workerPort();
	const task = getDocument({
		// A copy: pdf.js moves the buffer to its worker, and React may open the same bytes again.
		data: data.slice(),
		cMapUrl: asset("cmaps"),
		cMapPacked: true,
		standardFontDataUrl: asset("standard_fonts"),
		wasmUrl: asset("wasm"),
		// CSP has no 'wasm-unsafe-eval', so JPX and JBIG2 decode with pdf.js's JS fallbacks.
		useWasm: false,
		enableXfa: false,
	});
	const doc = await task.promise;
	return {
		numPages: doc.numPages,
		async page(number) {
			const page = await doc.getPage(number);
			const { width, height } = page.getViewport({ scale: 1 });
			return {
				width,
				height,
				draw(canvas, scale) {
					const viewport = page.getViewport({ scale });
					const ratio = window.devicePixelRatio || 1;
					canvas.width = Math.floor(viewport.width * ratio);
					canvas.height = Math.floor(viewport.height * ratio);
					const task = page.render({
						canvas,
						viewport,
						transform: ratio === 1 ? undefined : [ratio, 0, 0, ratio, 0, 0],
					});
					return { done: task.promise, cancel: () => task.cancel() };
				},
				text(layer) {
					const text = new TextLayer({
						textContentSource: page.streamTextContent(),
						container: layer,
						viewport: page.getViewport({ scale: 1 }),
					});
					return { done: text.render(), cancel: () => text.cancel() };
				},
				cleanup: () => void page.cleanup(),
			};
		},
		destroy: () => void task.destroy(),
	};
}
