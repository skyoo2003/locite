// SPDX-License-Identifier: GPL-3.0-or-later
// Writes THIRD_PARTY_NOTICES for a release: every Rust crate in the built graph (cargo-about, offline,
// src-tauri/about.toml), the npm packages bundled into dist/ (production dependencies), PDFium, and the
// models in the catalog (models/licenses/). The app compiles in the copy at the repository root.
// Usage: node scripts/third-party-notices.mjs <out-file>. Needs scripts/fetch-pdfium.sh and fetched crates.
import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const out = process.argv[2];
if (!out) throw new Error("usage: third-party-notices.mjs <out-file>");
const root = new URL("..", import.meta.url).pathname;
const tauri = join(root, "src-tauri");
const read = (p) => readFileSync(p, "utf8").trimEnd();

// about.toml's accepted list must match deny.toml's allow list, so a newly allowed license never fails a release.
const list = (file, key) => {
  const m = read(join(tauri, file)).match(new RegExp(`^${key}\\s*=\\s*\\[([\\s\\S]*?)\\]`, "m"));
  if (!m) throw new Error(`third-party-notices: no ${key} list in ${file}`);
  return [...m[1].matchAll(/"([^"]+)"/g)].map((x) => x[1]).sort().join("\n");
};
if (list("deny.toml", "allow") !== list("about.toml", "accepted")) {
  throw new Error("third-party-notices: src-tauri/about.toml accepted differs from deny.toml allow");
}

const rule = `${"=".repeat(80)}\n`;
const parts = [];

parts.push(`${rule}Rust crates\n${rule}`);
// `cargo about --frozen` reads `cargo metadata` for every platform, but a build only downloads the crates
// of its own target, so a fresh machine lacks the rest. Fetch every locked crate first.
execFileSync("cargo", ["fetch", "--locked"], { cwd: tauri, stdio: "inherit" });
parts.push(
  execFileSync("cargo", ["about", "generate", "--frozen", "--fail", "about.hbs"], {
    cwd: tauri,
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
  }).trimEnd(),
);

parts.push(`\n${rule}npm packages bundled into the app's web UI\n${rule}`);
const npm = JSON.parse(
  execFileSync("pnpm", ["licenses", "list", "--prod", "--json"], { cwd: root, encoding: "utf8" }),
);
const pkgs = Object.values(npm)
  .flat()
  .sort((a, b) => a.name.localeCompare(b.name));
for (const p of pkgs) {
  for (const dir of p.paths) {
    // A package that ships no license file gets the upstream text from scripts/npm-licenses/<name>.txt.
    const files = readdirSync(dir)
      .filter((f) => /^(licen[cs]e|copying|notice)/i.test(f))
      .map((f) => join(dir, f));
    const fallback = join(root, "scripts", "npm-licenses", `${p.name}.txt`);
    if (files.length === 0 && existsSync(fallback)) files.push(fallback);
    if (files.length === 0) throw new Error(`third-party-notices: no license file in ${p.name}`);
    parts.push(`${"-".repeat(80)}\n${p.name} ${p.versions.join(", ")} (${p.license})\n`);
    for (const f of files.sort()) parts.push(`${read(f)}\n`);
  }
}

// The viewer serves pdf.js's CMaps, standard fonts, and decoder fallbacks (vite.config.ts), each with
// its own notice beside pdfjs-dist's Apache-2.0 license above.
parts.push(`\n${rule}pdf.js data files served by the viewer\n${rule}`);
const pdfjs = join(root, "node_modules", "pdfjs-dist");
for (const f of [
  "cmaps/LICENSE",
  "standard_fonts/LICENSE_FOXIT",
  "wasm/LICENSE_JBIG2",
  "wasm/LICENSE_PDFJS_JBIG2",
  "wasm/LICENSE_OPENJPEG",
  "wasm/LICENSE_PDFJS_OPENJPEG",
]) {
  parts.push(`${"-".repeat(80)}\npdfjs-dist/${f}\n\n${read(join(pdfjs, f))}\n`);
}
// The legacy build, which the viewer loads, inlines core-js 3.51.0 (MIT) in pdf.mjs and its worker.
parts.push(`${"-".repeat(80)}\ncore-js 3.51.0 (MIT)\n\n${read(join(root, "scripts", "npm-licenses", "core-js.txt"))}\n`);

parts.push(`\n${rule}PDFium (libpdfium.dylib)\n${rule}`);
const pdfium = join(tauri, "vendor", "pdfium");
parts.push(`${read(join(pdfium, "LICENSE"))}\n`);
for (const f of readdirSync(join(pdfium, "licenses")).sort()) {
  parts.push(`${"-".repeat(80)}\n${f}\n\n${read(join(pdfium, "licenses", f))}\n`);
}

// The keyword analyzer embeds mecab-ko-dic (Apache-2.0), mecab-ipadic (ICOT/NAIST terms), and
// mecab-jieba (MIT, with CC BY-SA 4.0 data); each lindera dictionary crate ships its data notice beside
// the crate's own MIT license, which cargo-about covers.
const meta = JSON.parse(
  execFileSync("cargo", ["metadata", "--format-version", "1", "--frozen"], {
    cwd: tauri,
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
  }),
);
for (const [crate, title] of [
  ["lindera-ko-dic", "mecab-ko-dic (Korean dictionary, embedded through lindera-ko-dic)"],
  ["lindera-ipadic", "mecab-ipadic (Japanese dictionary, embedded through lindera-ipadic)"],
  ["lindera-jieba", "mecab-jieba (Chinese dictionary, embedded through lindera-jieba)"],
]) {
  const pkg = meta.packages.find((p) => p.name === crate);
  if (!pkg) throw new Error(`third-party-notices: ${crate} is not in the crate graph`);
  parts.push(`\n${rule}${title}\n${rule}`);
  parts.push(`${read(join(pkg.manifest_path, "..", "NOTICE.txt"))}\n`);
}

parts.push(`\n${rule}Models (downloaded or imported separately, not bundled)\n${rule}`);
const catalog = JSON.parse(read(join(root, "models", "catalog.json")));
for (const m of [...catalog.models].sort((a, b) => a.id.localeCompare(b.id))) {
  parts.push(`${"-".repeat(80)}\n${read(join(root, "models", "licenses", `${m.id}.txt`))}\n`);
}

writeFileSync(out, `${parts.join("\n")}\n`);
console.log(`third-party-notices: wrote ${out} (${pkgs.length} npm packages)`);
