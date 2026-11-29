// SPDX-License-Identifier: GPL-3.0-or-later
// The UI harness (src/dev, VITE_MOCK_IPC=1) for the ui-* scripts: a Vite server with no file watcher
// and no HMR (an edit during a run used to reload a frame onto no mock IPC and hang the run),
// WebKit (the engine behind WKWebView), the list of states, and a small worker pool.
import { webkit } from "playwright";
import { createServer } from "vite";

export async function openHarness() {
	process.env.VITE_MOCK_IPC = "1";
	const server = await createServer({
		root: new URL("..", import.meta.url).pathname,
		logLevel: "warn",
		server: { port: 1421, strictPort: false, hmr: false, watch: null },
	});
	await server.listen();
	const base = server.resolvedUrls.local[0].replace(/\/$/, "");
	const browser = await webkit.launch();
	return {
		base,
		browser,
		async close() {
			await browser.close();
			await server.close();
		},
	};
}

/** `kind` "scenario": every state × theme × lang; "pseudo": every state in en-XA × text size. */
export async function listStates(browser, base, kind = "scenario") {
	const page = await browser.newPage();
	await page.goto(`${base}/__harness`);
	const states = await page.locator(`a[data-${kind}]`).evaluateAll(
		(as, k) =>
			as.map((a) => {
				const [width, height] = a.dataset.window.split("x").map(Number);
				const href = a.getAttribute("href");
				return { name: a.dataset[k], href, app: href.replace("/__harness?", "/__harness/app?"), width, height };
			}),
		kind,
	);
	await page.close();
	return states;
}

/** Waits for the harness to reach the state in `frame` (a Page or a FrameLocator's owner). */
export async function settled(locator) {
	await locator.waitFor({ state: "attached", timeout: 15_000 }).catch(() => {});
	return (await locator.getAttribute("data-harness").catch(() => null)) ?? "timed out";
}

/** Runs `fn(item, worker)` over `items` with `n` workers; `worker` is that worker's index. */
export async function pool(items, n, fn) {
	let next = 0;
	await Promise.all(
		Array.from({ length: Math.min(n, items.length) }, async (_, w) => {
			while (next < items.length) await fn(items[next++], w);
		}),
	);
}

export const theme = (name) => (name.includes("-dark-") ? "dark" : "light");
