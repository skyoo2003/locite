// SPDX-License-Identifier: GPL-3.0-or-later
// How soon the viewer shows a cited PDF page, and WebKit's memory while the file scrolls (ADR-131).
// The library's production code on mocked IPC, in a real WKWebView, because Playwright's WebKit has
// other processes than the app. macOS only, needs Xcode's swiftc. It prints numbers, never text.
//   node scripts/viewer-bench/run.mjs <file.pdf> <page> [--runs 6] [--base <other checkout>]
//   node scripts/viewer-bench/run.mjs <file.pdf> <page> --scroll [--pause ms] [--last page] [--select]
// --base runs that checkout too, in turns (A-B-B-A). --scroll goes page by page, waits for each to be
// drawn, then for --pause. --select drags a selection along. A run stops at 4 GB (--cap).
import { execFileSync, spawn } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { extname, join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { build, loadConfigFromFile } from "vite";

const { values: opt, positionals } = parseArgs({
	allowPositionals: true,
	options: {
		runs: { type: "string", default: "6" },
		base: { type: "string" },
		scroll: { type: "boolean", default: false },
		select: { type: "boolean", default: false },
		pause: { type: "string", default: "0" },
		last: { type: "string", default: "" },
		cap: { type: "string", default: "4000" },
	},
});
const [file, page] = positionals;
if (!file || !Number(page)) throw new Error("usage: run.mjs <file.pdf> <page> [options]");

const here = import.meta.dirname;
const repo = resolve(here, "../..");
const pdf = readFileSync(file);
const work = mkdtempSync(join(tmpdir(), "viewer-bench-"));
const { app } = JSON.parse(readFileSync(join(repo, "src-tauri/tauri.conf.json"), "utf8"));
const TYPES = { ".html": "text/html", ".js": "text/javascript", ".mjs": "text/javascript", ".css": "text/css" };

async function serve(name, checkout) {
	const env = { command: "build", mode: "production" };
	const { config } = await loadConfigFromFile(env, join(repo, "vite.config.ts"));
	const outDir = join(work, name);
	await build({
		configFile: false,
		root: here,
		logLevel: "error",
		plugins: config.plugins,
		oxc: config.oxc,
		resolve: { alias: { "@src": join(resolve(checkout), "src") } },
		define: { "import.meta.env.VITE_MOCK_IPC": '"1"' },
		build: { target: config.build.target, outDir },
	});
	const server = createServer((req, res) => {
		const path = new URL(req.url, "http://localhost").pathname;
		res.setHeader("Content-Security-Policy", app.security.csp);
		res.setHeader("Content-Type", TYPES[extname(path)] ?? "application/octet-stream");
		if (path === "/bench.pdf") return res.end(pdf);
		try {
			res.end(readFileSync(join(outDir, path)));
		} catch {
			res.writeHead(404).end();
		}
	});
	await new Promise((r) => server.listen(0, "127.0.0.1", r));
	return { name, server, ms: [] };
}

/** One fresh window. Resolves with the time to the cited page, or null. */
function run(side) {
	const query = new URLSearchParams({ page, mode: opt.scroll ? "scroll" : "open", pause: opt.pause, last: opt.last });
	if (opt.select) query.set("select", "");
	const url = `http://127.0.0.1:${side.server.address().port}/index.html?${query}`;
	const host = spawn(join(work, "host"), [url, opt.cap, opt.scroll ? "100" : "1"], {
		stdio: ["ignore", "pipe", "ignore"],
	});
	let out = "";
	host.stdout.on("data", (d) => {
		out += d;
		if (opt.scroll) process.stdout.write(`${side.name} ${d}`);
	});
	return new Promise((done) =>
		host.on("exit", (code) => {
			if (code !== 0 && !opt.scroll) console.log(`${side.name} failed: ${out}`);
			done(Number(/"ms":(\d+)/.exec(out)?.[1]) || null);
		}),
	);
}

const sides = [];
try {
	execFileSync("swiftc", ["-O", join(here, "host.swift"), "-o", join(work, "host")], { stdio: "inherit" });
	if (opt.base) sides.push(await serve("base", opt.base));
	sides.push(await serve("this", repo));
	for (let i = 0; i < (opt.scroll ? 1 : Number(opt.runs)); i++)
		for (const side of i % 2 ? sides.toReversed() : sides) {
			const ms = await run(side);
			if (ms) side.ms.push(ms);
		}
	for (const { name, ms } of sides) {
		ms.sort((a, b) => a - b);
		const median = (ms[(ms.length - 1) >> 1] + ms[ms.length >> 1]) / 2;
		console.log(`${name}: page ${page} shown in ${median} ms, median of ${ms.length} (${ms[0]} to ${ms.at(-1)})`);
	}
} finally {
	for (const { server } of sides) server.close();
	rmSync(work, { recursive: true });
}
