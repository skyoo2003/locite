// SPDX-License-Identifier: GPL-3.0-or-later
// Records a typical quick search on mocked IPC as a video, for the landing page demo:
// search, look through the results, preview a passage, then ask a question and get a cited answer.
//   pnpm ui:demo [light|dark] [en|ko]   -> out/ui-demo/quick-search-{theme}-{lang}.webm
import { mkdirSync, renameSync } from "node:fs";
import { webkit } from "playwright";
import { createServer } from "vite";

const theme = process.argv[2] === "dark" ? "dark" : "light";
const lang = process.argv[3] === "ko" ? "ko" : "en";
const size = { width: 680, height: 520 };
const out = new URL("../out/ui-demo/", import.meta.url).pathname;
mkdirSync(out, { recursive: true });

process.env.VITE_MOCK_IPC = "1";
const server = await createServer({
  root: new URL("..", import.meta.url).pathname,
  logLevel: "warn",
  server: { port: 1423, strictPort: false },
});
await server.listen();
const base = server.resolvedUrls.local[0].replace(/\/$/, "");
const browser = await webkit.launch();
try {
  const context = await browser.newContext({
    viewport: size,
    deviceScaleFactor: 2,
    colorScheme: theme,
    timezoneId: "Asia/Seoul",
    recordVideo: { dir: out, size },
  });
  const page = await context.newPage();
  await page.clock.setFixedTime(new Date("2026-11-26T10:00:00+09:00"));
  await page.goto(`${base}/__harness/app?screen=quick-search&state=demo&lang=${lang}`);
  await page.locator("html[data-harness=ready]").waitFor({ timeout: 15_000 });
  const field = page.getByRole("combobox");
  const pause = (ms) => page.waitForTimeout(ms);
  const press = async (key, ms = 450) => {
    await field.press(key);
    await pause(ms);
  };

  await pause(900);
  await field.pressSequentially(lang === "ko" ? "예산" : "budget", { delay: 110 });
  await pause(1400);
  await press("ArrowDown", 550);
  await press("ArrowDown", 550);
  await press("ArrowUp", 700);
  await press("ArrowRight", 2600);
  await press("ArrowLeft", 700);
  // Ask mode: the same panel answers a question, and every sentence cites its source.
  await press("Tab", 900);
  await field.fill("");
  await field.pressSequentially(lang === "ko" ? "2026 현장 조사 예산?" : "2026 field research budget?", { delay: 70 });
  await pause(600);
  await press("Enter");
  await page.locator(".quick-answer .source-chip").first().waitFor({ timeout: 10_000 });
  await pause(4200);

  const video = page.video();
  await context.close();
  const file = `${out}quick-search-${theme}-${lang}.webm`;
  renameSync(await video.path(), file);
  console.log(`ui-demo: ${file}`);
} finally {
  await browser.close();
  await server.close();
}
