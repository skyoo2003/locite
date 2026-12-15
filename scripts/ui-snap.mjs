// SPDX-License-Identifier: GPL-3.0-or-later
// Photographs every UI harness state (src/dev/scenarios.ts) in WebKit, the engine behind WKWebView:
// out/ui-snapshots/{screen}/{state}-{theme}-{lang}.png. An argument keeps only names that start with it,
// for example `pnpm ui:snap quick-search/results`. Time, randomness, caret, and animations are frozen.
//   --check   photographs the BASELINES and compares each with tests/ui-baselines/ (committed). Writes
//             {name}.png, {name}-baseline.png, and {name}-diff.png to out/ui-snap-diff/ for each that
//             differs, and exits non-zero. CI runs this.
//   --update  rewrites tests/ui-baselines/ from the BASELINES. Use it to accept an intended change.
//   --landing photographs LANDING at 2x into site/assets/screens/ for the landing page.
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import { openHarness } from "./harness.mjs";

/** Key screens, light and dark, en (ADR-029). */
const BASELINES = [
  "quick-search/results",
  "quick-search/ask-answer",
  "quick-search/empty",
  "main/search-results",
  "main/compare",
  "main/ask-follow-up",
  "settings/general",
  "onboarding/welcome",
].flatMap((s) => ["light", "dark"].map((t) => `${s}-${t}-en`));
/** Landing page screenshots: synthetic fixtures only (src/dev/fixtures). */
const LANDING = [
  "quick-search/results",
  "quick-search/preview",
  "main/search-results",
  "main/airgap-off",
  "settings/privacy",
].flatMap((s) => ["light", "dark"].map((t) => `${s}-${t}-en`));
// Antialiasing noise allowed per channel, out of 255. A shot fails past MAX_RATIO of differing pixels.
const CHANNEL_TOLERANCE = 24;
const MAX_RATIO = 0.0002;

const flag = process.argv.find((a) => a.startsWith("--"));
const only = process.argv.find((a) => !a.startsWith("--") && a !== process.argv[0] && a !== process.argv[1]) ?? "";
const root = new URL("../", import.meta.url).pathname;
const out = `${root}${{ "--check": "out/ui-snap-diff/current/", "--update": "tests/ui-baselines/", "--landing": "site/assets/screens/" }[flag] ?? "out/ui-snapshots/"}`;
const list = { "--check": BASELINES, "--update": BASELINES, "--landing": LANDING }[flag];

const { base, browser, close } = await openHarness();
const failures = [];
try {
  const context = await browser.newContext({
    viewport: { width: 1200, height: 860 },
    deviceScaleFactor: 2,
    timezoneId: "Asia/Seoul",
    reducedMotion: "reduce",
  });
  // mulberry32 with a fixed seed, in every frame.
  await context.addInitScript(() => {
    let a = 42;
    Math.random = () => {
      a = (a + 0x6d2b79f5) | 0;
      let t = Math.imul(a ^ (a >>> 15), 1 | a);
      t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
      return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
    };
  });
  const page = await context.newPage();
  await page.clock.setFixedTime(new Date("2026-11-26T10:00:00+09:00"));
  await page.goto(`${base}/__harness`);
  const shots = await page
    .locator("a[data-scenario]")
    .evaluateAll((as) => as.map((a) => ({ name: a.dataset.scenario, href: a.getAttribute("href") })));
  const todo = shots.filter((s) => (list ? list.includes(s.name) : s.name.startsWith(only)));
  if (list && todo.length !== list.length) throw new Error(`missing harness states: ${list.filter((n) => !todo.some((s) => s.name === n))}`);
  if (flag === "--check") rmSync(`${root}out/ui-snap-diff`, { recursive: true, force: true });
  if (todo.length === 0) throw new Error(`no harness state starts with "${only}"`);

  for (const { name, href } of todo) {
    const theme = name.includes("-dark-") ? "dark" : "light";
    const contrast = name.includes("increase-contrast") ? "more" : "no-preference";
    await page.emulateMedia({ colorScheme: theme, contrast });
    await page.goto(base + href);
    const frame = page.frameLocator("#window");
    const html = frame.locator("html[data-harness]");
    await html.waitFor({ state: "attached", timeout: 15_000 }).catch(() => {});
    const status = (await html.getAttribute("data-harness").catch(() => null)) ?? "timed out";
    if (status !== "ready") {
      failures.push(`${name}: ${status}`);
      continue;
    }
    const path = `${out}${flag === "--landing" ? name.replace("/", "-").replace(/-en$/, "") : name}.png`;
    mkdirSync(dirname(path), { recursive: true });
    await page.locator("#window").screenshot({ path, animations: "disabled", caret: "hide" });
  }
  console.log(`ui-snap: ${todo.length - failures.length}/${todo.length} screenshots in ${out.slice(root.length)}`);
  if (flag === "--check") {
    for (const { name } of todo) {
      if (failures.some((f) => f.startsWith(`${name}:`))) continue;
      const baseline = `${root}tests/ui-baselines/${name}.png`;
      const current = `${out}${name}.png`;
      const d = await diff(page, readFileSync(baseline, { encoding: "base64" }), readFileSync(current, { encoding: "base64" }));
      const verdict = d.ratio < MAX_RATIO && d.sameSize;
      console.log(`${verdict ? "same" : "DIFFERS"} ${name}: ${(d.ratio * 100).toFixed(3)}% of pixels${d.sameSize ? "" : ", other size"}`);
      if (verdict) continue;
      failures.push(`${name}: differs from tests/ui-baselines/ (pnpm ui:snap --update accepts it)`);
      const dest = `${root}out/ui-snap-diff/${name}`;
      mkdirSync(dirname(dest), { recursive: true });
      writeFileSync(`${dest}.png`, readFileSync(current));
      writeFileSync(`${dest}-baseline.png`, readFileSync(baseline));
      if (d.png) writeFileSync(`${dest}-diff.png`, Buffer.from(d.png, "base64"));
    }
    rmSync(out, { recursive: true, force: true });
  }
} finally {
  await close();
}

/** Compares two PNGs in the page's canvas: the share of pixels where a channel differs by more
 * than CHANNEL_TOLERANCE, and a diff image (red on a faded baseline). */
async function diff(page, a, b) {
  await page.goto("about:blank");
  return page.evaluate(
    async ({ a, b, tol }) => {
      const load = (src) =>
        new Promise((res, rej) => {
          const img = new Image();
          img.onload = () => res(img);
          img.onerror = rej;
          img.src = `data:image/png;base64,${src}`;
        });
      const [ia, ib] = await Promise.all([load(a), load(b)]);
      if (ia.width !== ib.width || ia.height !== ib.height) return { sameSize: false, ratio: 1, png: null };
      const pixels = (img) => {
        const c = new OffscreenCanvas(img.width, img.height);
        const x = c.getContext("2d");
        x.drawImage(img, 0, 0);
        return x.getImageData(0, 0, img.width, img.height);
      };
      const pa = pixels(ia);
      const pb = pixels(ib);
      const out = new ImageData(ia.width, ia.height);
      let bad = 0;
      for (let i = 0; i < pa.data.length; i += 4) {
        let differs = false;
        for (let c = 0; c < 4; c++) if (Math.abs(pa.data[i + c] - pb.data[i + c]) > tol) differs = true;
        if (differs) bad++;
        const gray = (pa.data[i] + pa.data[i + 1] + pa.data[i + 2]) / 3;
        out.data.set(differs ? [255, 0, 0, 255] : [gray, gray, gray, 60], i);
      }
      const canvas = new OffscreenCanvas(ia.width, ia.height);
      canvas.getContext("2d").putImageData(out, 0, 0);
      const blob = await canvas.convertToBlob({ type: "image/png" });
      const bytes = new Uint8Array(await blob.arrayBuffer());
      let bin = "";
      for (const byte of bytes) bin += String.fromCharCode(byte);
      return { sameSize: true, ratio: bad / (pa.data.length / 4), png: btoa(bin) };
    },
    { a, b, tol: CHANNEL_TOLERANCE },
  );
}
if (failures.length) {
  console.error(failures.join("\n"));
  process.exit(1);
}
