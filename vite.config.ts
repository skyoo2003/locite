// SPDX-License-Identifier: GPL-3.0-or-later
/// <reference types="vitest/config" />
import { readdirSync, readFileSync } from "node:fs";
import { join, normalize } from "node:path";
import { defineConfig, loadEnv, type Plugin } from "vite";

// UI harness (src/dev): with VITE_MOCK_IPC=1 the dev server runs src/dev/boot.tsx before main.tsx,
// which mocks the IPC and serves /__harness. `apply: "serve"` keeps it out of every build.
// CI checks dist/ for the mock's marker.
const mockIpc: Plugin = {
  name: "mock-ipc",
  apply: "serve",
  transformIndexHtml: (html) =>
    html.replace(
      '<script type="module" src="/src/main.tsx">',
      '<script type="module" src="/src/dev/boot.tsx"></script>\n    $&',
    ),
};

// pdf.js's CMaps, standard fonts, and the JS fallbacks of its JPX and JBIG2 decoders, served from
// this origin at /pdfjs/ (src/windows/library/viewer/pdf.ts) in dev and copied into dist/ for builds. The .wasm
// files are left out: CSP has no 'wasm-unsafe-eval', so pdf.js runs with useWasm: false. So are the
// Liberation fonts (GPL-2.0 with a font exception, not GPL-3.0-compatible): with system fonts on, as in
// any browser, pdf.js only fetches the Foxit Symbol and Dingbats fonts.
const PDFJS = "node_modules/pdfjs-dist";
const pdfjsFiles = () =>
	["cmaps", "standard_fonts", "wasm"].flatMap((dir) =>
		readdirSync(join(PDFJS, dir))
			.filter((f) => (dir !== "wasm" || f.endsWith("_nowasm_fallback.js")) && !/liberation/i.test(f))
			.map((f) => `${dir}/${f}`),
	);
const pdfjsAssets: Plugin = {
	name: "pdfjs-assets",
	configureServer(server) {
		const files = new Set(pdfjsFiles());
		server.middlewares.use("/pdfjs/", (req, res, next) => {
			const file = normalize(decodeURIComponent((req.url ?? "").split("?")[0] ?? "")).replace(/^\//, "");
			if (!files.has(file)) return next();
			if (file.endsWith(".js")) res.setHeader("Content-Type", "text/javascript");
			res.end(readFileSync(join(PDFJS, file)));
		});
	},
	generateBundle() {
		for (const file of pdfjsFiles())
			this.emitFile({ type: "asset", fileName: `pdfjs/${file}`, source: readFileSync(join(PDFJS, file)) });
	},
};

// No @vitejs/plugin-react: its inline refresh preamble violates CSP script-src 'self'.
// Vite 8 transforms with Oxc (the `esbuild` option is deprecated), so JSX is configured here.
export default defineConfig(({ mode }) => ({
  clearScreen: false,
  oxc: { jsx: { runtime: "automatic" } },
  plugins: [
    pdfjsAssets,
    ...(loadEnv(mode, ".", "VITE_").VITE_MOCK_IPC === "1" ? [mockIpc] : []),
  ],
  server: {
    port: 1420,
    strictPort: true,
    watch: { ignored: ["**/src-tauri/**"] },
  },
  build: { target: "safari15" },
  test: { setupFiles: ["src/test-setup.ts"] },
}));
