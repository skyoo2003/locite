// SPDX-License-Identifier: GPL-3.0-or-later
// The page of run.mjs: the library on mocked IPC opens a PDF at a page and may scroll it all.
import { emit } from "@tauri-apps/api/event";
import { baseFixture } from "@src/dev/fixtures/state";
import { installMockIpc } from "@src/dev/mockIpc";

const q = new URL(location.href).searchParams;
const page = Number(q.get("page"));
const post = (m) => window.webkit.messageHandlers.bench.postMessage(JSON.stringify(m));
const frame = () => new Promise((r) => requestAnimationFrame(r));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const errors = [];
addEventListener("error", (e) => errors.push(e.message));
addEventListener("unhandledrejection", (e) => errors.push(String(e.reason)));
const sheet = (n) => document.querySelector(`[data-page="${n}"]`);
const drawn = (n) => sheet(n)?.hasAttribute("data-rendered");

async function open() {
	const bytes = await (await fetch("/bench.pdf")).arrayBuffer();
	const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
	const f = baseFixture();
	f.sources[1] = {
		view: {
			kind: "pdf",
			docId: 1,
			fileName: "bench.pdf",
			page,
			rects: [[0.08, 0.3, 0.9, 0.36]],
			sha256: [...digest].map((b) => b.toString(16).padStart(2, "0")).join(""),
		},
		file: async () => bytes.slice(0),
	};
	installMockIpc("main", f);
	await import("@src/main");
	await sleep(1500);

	const lit = () => {
		const box = sheet(page)?.querySelector(".viewer-highlight")?.getBoundingClientRect();
		const view = document.querySelector(".viewer-pages")?.getBoundingClientRect();
		return box && view && box.top >= view.top && box.bottom <= view.bottom;
	};
	const from = performance.now();
	await emit("viewer://open", { chunkId: 1, terms: [] });
	while (!(lit() && drawn(page))) {
		await frame();
		if (performance.now() - from > 60_000) throw new Error("the page never showed");
	}
	post({ event: "shown", ms: Math.round(performance.now() - from) });
	await sleep(1000);
}

async function scroll() {
	const view = document.querySelector(".viewer-pages");
	const pages = document.querySelectorAll("[data-page]").length;
	const last = Math.min(pages, Number(q.get("last")) || pages);
	let late = 0;
	for (let n = 1; n <= last; n++) {
		view.scrollTop += sheet(n).getBoundingClientRect().top - view.getBoundingClientRect().top;
		const from = performance.now();
		while (!drawn(n) && performance.now() - from < 5000) await frame();
		if (!drawn(n)) late++;
		else if (q.has("select"))
			getSelection().setBaseAndExtent(
				n === 1 ? sheet(1).querySelector(".textLayer span").firstChild : getSelection().anchorNode,
				0,
				sheet(n).querySelector(".textLayer span").firstChild,
				1,
			);
		await sleep(Number(q.get("pause")));
		post({ event: "page", page: n });
	}
	const copied = q.has("select") ? String(getSelection()).length : undefined;
	await sleep(3000);
	post({ event: "end", pages: last, late, copied });
}

(async () => {
	await open();
	if (q.get("mode") === "scroll") await scroll();
	post({ event: "done", errors });
})().catch((e) => post({ event: "failed", error: String(e), errors }));
