// SPDX-License-Identifier: GPL-3.0-or-later
// Builds the animated README hero, docs/images/hero-{light,dark}.webp: the main window on a
// wallpaper, with the quick-search demo (site/assets/demo-*.mp4) playing in a panel in front.
// Rerun after `pnpm ui:snap` or `pnpm ui:demo` changes the source media.
// Needs ffmpeg and img2webp (brew install ffmpeg webp) and `pnpm exec playwright install webkit`.
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { webkit } from "playwright";

const root = new URL("..", import.meta.url).pathname;
const W = 1360;
const H = 840;
// The demo is recorded at 680x520; the panel shows it 1:1 so nothing is rescaled.
const PANEL = { x: 616, y: 262, w: 680, h: 520, r: 14 };
const FPS = 12;

const THEMES = {
	light: {
		page: "linear-gradient(180deg, #e2e8f0 0%, #f8fafc 100%)",
		wall: `radial-gradient(60% 80% at 15% 20%, #a1a7d8 0%, transparent 70%),
			radial-gradient(55% 70% at 90% 15%, #9ad8d0 0%, transparent 70%),
			radial-gradient(70% 80% at 70% 100%, #f6c9a8 0%, transparent 70%),
			linear-gradient(135deg, #d0d4f0, #eceefa)`,
		panel: "#ffffff",
		shadow: "0 30px 80px rgba(15, 23, 42, 0.28), 0 8px 24px rgba(15, 23, 42, 0.12)",
		border: "rgba(15, 23, 42, 0.10)",
	},
	dark: {
		page: "linear-gradient(180deg, #18181b 0%, #09090b 100%)",
		wall: `radial-gradient(60% 80% at 15% 20%, #454b86 0%, transparent 70%),
			radial-gradient(55% 70% at 90% 15%, #1f6f68 0%, transparent 70%),
			radial-gradient(70% 80% at 70% 100%, #5b3a5e 0%, transparent 70%),
			linear-gradient(135deg, #1b1d3a, #0f1024)`,
		panel: "#1e1e1e",
		shadow: "0 30px 80px rgba(0, 0, 0, 0.6), 0 8px 24px rgba(0, 0, 0, 0.4)",
		border: "rgba(255, 255, 255, 0.12)",
	},
};

function scene(t, theme, mask) {
	const shot = `file://${root}site/assets/screens/main-search-results-${theme}.png`;
	const lights = ["#ff5f57", "#febc2e", "#28c840"]
		.map((c, i) => `<i style="left:${16 + i * 20}px;background:${c}"></i>`)
		.join("");
	// The mask frame is white where the video shows and black elsewhere.
	const slot = mask
		? `background:#fff;box-shadow:none`
		: `background:${t.panel};box-shadow:${t.shadow};outline:1px solid ${t.border}`;
	return `<!doctype html><html><body style="margin:0;width:${W}px;height:${H}px;
		background:${mask ? "#000" : t.page};overflow:hidden">
	<style>i{position:absolute;top:16px;width:12px;height:12px;border-radius:50%}</style>
	<div style="position:absolute;inset:28px;border-radius:24px;overflow:hidden;
		background:${t.wall};visibility:${mask ? "hidden" : "visible"}">
		<div style="position:absolute;left:44px;top:44px;width:900px;height:600px;border-radius:12px;
			overflow:hidden;box-shadow:${t.shadow};outline:1px solid ${t.border}">
			<img src="${shot}" style="width:100%;display:block">${lights}
		</div>
	</div>
	<div style="position:absolute;left:${PANEL.x}px;top:${PANEL.y}px;width:${PANEL.w}px;
		height:${PANEL.h}px;border-radius:${PANEL.r}px;${slot}"></div>
	</body></html>`;
}

const run = (cmd, args) => execFileSync(cmd, args, { stdio: ["ignore", "ignore", "inherit"] });

const browser = await webkit.launch();
const page = await browser.newPage({ viewport: { width: W, height: H } });
mkdirSync(join(root, "docs/images"), { recursive: true });
for (const [name, t] of Object.entries(THEMES)) {
	const work = mkdtempSync(join(tmpdir(), "hero-"));
	for (const mask of [false, true]) {
		// A file:// page, so it may load the file:// screenshot.
		const html = join(work, "scene.html");
		writeFileSync(html, scene(t, name, mask));
		await page.goto(`file://${html}`, { waitUntil: "load" });
		await page.screenshot({ path: join(work, mask ? "mask.png" : "base.png") });
	}
	const demo = join(root, `site/assets/demo-${name}.mp4`);
	// Pad the video to the canvas at the panel's spot, cut it to the rounded mask, lay it on the base.
	// The stills loop without end, so every filter stops at the video's last frame (shortest=1).
	const still = ["-loop", "1", "-framerate", String(FPS)];
	run("ffmpeg", ["-v", "error", ...still, "-i", join(work, "base.png"), "-i", demo,
		...still, "-i", join(work, "mask.png"), "-filter_complex",
		`[1:v]fps=${FPS},format=rgba,pad=${W}:${H}:${PANEL.x}:${PANEL.y}:black@0[v];` +
		"[2:v]format=gray[m];[v][m]alphamerge=shortest=1[vm];[0:v][vm]overlay=shortest=1,format=rgb24",
		join(work, "f%04d.png")]);
	const frames = readdirSync(work).filter((f) => /^f\d+\.png$/.test(f)).sort().map((f) => join(work, f));
	const out = join(root, `docs/images/hero-${name}.webp`);
	run("img2webp", ["-loop", "0", "-lossy", "-q", "80", "-m", "4", "-d", String(Math.round(1000 / FPS)),
		...frames, "-o", out]);
	rmSync(work, { recursive: true });
	console.log(out);
}
await browser.close();
