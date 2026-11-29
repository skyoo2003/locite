// SPDX-License-Identifier: GPL-3.0-or-later
// Quick-search responsiveness on mocked IPC, in WebKit: real keystrokes into the panel, timed to the
// next painted frame. `echo` is keydown to the frame showing the keystroke; `results` is a `search`
// response to the frame showing its rows (the 200ms debounce is a choice, so it is not counted).
// Runs on the "results-max" harness state (50 hits, the backend's cap). Fails if p95 >= 50ms or a
// hit row is not --hit-height tall.
import { webkit } from "playwright";
import { createServer } from "vite";

const BUDGET_MS = 50;
const QUERIES = ["budget", "budget plan", "the review", "contract", "budget 2026", "meeting notes"];

process.env.VITE_MOCK_IPC = "1";
const server = await createServer({
  root: new URL("..", import.meta.url).pathname,
  logLevel: "warn",
  server: { port: 1422, strictPort: false },
});
await server.listen();
const base = server.resolvedUrls.local[0].replace(/\/$/, "");
const browser = await webkit.launch();
let failed = false;
try {
  const page = await browser.newPage({ viewport: { width: 680, height: 520 } });
  await page.addInitScript(() => {
    const perf = { echo: [], results: [] };
    window.__perf = perf;
    const afterPaint = (list, t0) =>
      requestAnimationFrame(() => setTimeout(() => list.push(performance.now() - t0), 0));
    document.addEventListener("keydown", () => afterPaint(perf.echo, performance.now()), true);
    window.__wrapInvoke = () => {
      const ipc = window.__TAURI_INTERNALS__;
      const invoke = ipc.invoke.bind(ipc);
      ipc.invoke = async (cmd, ...rest) => {
        const r = await invoke(cmd, ...rest);
        if (cmd === "search") afterPaint(perf.results, performance.now());
        return r;
      };
    };
  });
  // Two warm-up rounds load and JIT everything. Only the measured rounds count.
  for (const [round, measured] of [[0, false], [1, false], [2, true], [3, true], [4, true]]) {
    await page.goto(`${base}/__harness/app?screen=quick-search&state=results-max&lang=en`);
    await page.locator("html[data-harness=ready]").waitFor({ timeout: 15_000 });
    await page.evaluate(() => window.__wrapInvoke());
    await page.evaluate(() => {
      window.__perf.echo.length = 0;
      window.__perf.results.length = 0;
    });
    const field = page.getByRole("combobox");
    for (const q of QUERIES) {
      await field.press("Meta+a");
      await field.press("Backspace");
      await field.pressSequentially(q, { delay: 40 });
      await page.waitForTimeout(350);
    }
    const heights = await page.locator(".hit").evaluateAll((rows) => [
      ...new Set(rows.map((r) => r.getBoundingClientRect().height)),
    ]);
    const hit = await page.evaluate(() =>
      Number.parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--hit-height")),
    );
    if (heights.some((h) => h !== hit)) {
      console.error(`round ${round}: row heights ${heights.join(", ")} != --hit-height ${hit}`);
      failed = true;
    }
    if (!measured) continue;
    const { echo, results } = await page.evaluate(() => window.__perf);
    for (const [name, xs] of [["echo", echo], ["results", results]]) {
      const s = [...xs].sort((a, b) => a - b);
      const pct = (p) => s[Math.min(s.length - 1, Math.ceil((p / 100) * s.length) - 1)].toFixed(1);
      console.log(`round ${round} ${name.padEnd(7)} n=${s.length} p50=${pct(50)}ms p95=${pct(95)}ms max=${s.at(-1).toFixed(1)}ms`);
      if (Number(pct(95)) >= BUDGET_MS) failed = true;
    }
  }
} finally {
  await browser.close();
  await server.close();
}
if (failed) {
  console.error(`ui-perf: over the ${BUDGET_MS}ms p95 budget or a row changed height`);
  process.exit(1);
}
