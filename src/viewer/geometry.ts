// SPDX-License-Identifier: GPL-3.0-or-later
// Where a chunk's boxes go on a page, and whether the file is the one the boxes were made from.

export type Rect = readonly [number, number, number, number];
export type Box = { left: number; top: number; width: number; height: number };

/** `rect` (`[x0, y0, x1, y1]`, 0..1 of the page as displayed, top-left origin) in the units of
 * `viewport`: px for a pdf.js viewport, or percent for `{ width: 100, height: 100 }`. */
export const toViewportRect = (
	[x0, y0, x1, y1]: Rect,
	viewport: { width: number; height: number },
): Box => ({
	left: x0 * viewport.width,
	top: y0 * viewport.height,
	width: (x1 - x0) * viewport.width,
	height: (y1 - y0) * viewport.height,
});

/** Lowercase hex SHA-256, as `SourceView.sha256`. */
export async function sha256Hex(bytes: Uint8Array<ArrayBuffer>): Promise<string> {
	const digest = await crypto.subtle.digest("SHA-256", bytes);
	return [...new Uint8Array(digest)]
		.map((b) => b.toString(16).padStart(2, "0"))
		.join("");
}
