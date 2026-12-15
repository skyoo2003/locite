// SPDX-License-Identifier: GPL-3.0-or-later
// Finding the search's words in the viewer's text, and a stale text file's section.

const literal = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

/** UTF-16 ranges of each case-insensitive match of `terms` in `text`, in order, never overlapping. */
export function termRanges(
	text: string,
	terms: readonly string[],
): Array<[number, number]> {
	const words = terms.filter((w) => w.trim()).sort((a, b) => b.length - a.length);
	if (words.length === 0) return [];
	const re = new RegExp(words.map(literal).join("|"), "giu");
	return [...text.matchAll(re)].map((m) => [m.index, m.index + m[0].length]);
}

/** Wraps each match of `terms` in the text under `root` (pdf.js's text layer) in a `<mark>`. */
export function markTerms(root: HTMLElement, terms: readonly string[]) {
	const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
	const nodes: Text[] = [];
	while (walker.nextNode()) nodes.push(walker.currentNode as Text);
	for (const node of nodes) {
		const text = node.data;
		const ranges = termRanges(text, terms);
		if (ranges.length === 0) continue;
		const parts: Node[] = [];
		let at = 0;
		for (const [a, b] of ranges) {
			if (a > at) parts.push(document.createTextNode(text.slice(at, a)));
			const mark = document.createElement("mark");
			mark.className = "viewer-term";
			mark.textContent = text.slice(a, b);
			parts.push(mark);
			at = b;
		}
		if (at < text.length) parts.push(document.createTextNode(text.slice(at)));
		node.replaceWith(...parts);
	}
}

/** Where the line naming the last part of `section` ("A > B") starts in `text`; -1 if none. */
export function headingOffset(text: string, section: string | null): number {
	const name = section?.split(" > ").pop()?.trim();
	if (!name) return -1;
	let at = 0;
	for (const line of text.split("\n")) {
		if (line.replace(/^#+\s*/, "").trim() === name) return at;
		at += line.length + 1;
	}
	return -1;
}
