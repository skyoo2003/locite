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

export type PdfPage = {
	/** CSS px at the scale asked for, page rotation and crop box applied. */
	width: number;
	height: number;
	scale: number;
	render(canvas: HTMLCanvasElement, textLayer: HTMLElement): Promise<void>;
};
export type PdfDoc = {
	numPages: number;
	page(number: number, scale: number): Promise<PdfPage>;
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
		async page(number, scale) {
			const page = await doc.getPage(number);
			const viewport = page.getViewport({ scale });
			return {
				width: viewport.width,
				height: viewport.height,
				scale,
				async render(canvas, textLayer) {
					const ratio = window.devicePixelRatio || 1;
					canvas.width = Math.floor(viewport.width * ratio);
					canvas.height = Math.floor(viewport.height * ratio);
					await page.render({
						canvas,
						viewport,
						transform: ratio === 1 ? undefined : [ratio, 0, 0, ratio, 0, 0],
					}).promise;
					textLayer.replaceChildren();
					await new TextLayer({
						textContentSource: page.streamTextContent(),
						container: textLayer,
						viewport,
					}).render();
				},
			};
		},
		destroy: () => void task.destroy(),
	};
}
