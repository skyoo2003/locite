// SPDX-License-Identifier: GPL-3.0-or-later
// Builds the static landing page into site/dist/ with no dependencies: `node site/build.mjs`.
// Brand strings come from src-tauri/src/brand.rs (the single brand config) and the design tokens
// from src/ui/tokens.css, both at build time.
// Templates in site/src/ use {{KEY}}. An unknown key, a script, or any non-local resource fails the build.
import { copyFileSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";

const root = new URL("..", import.meta.url);
const read = (path) => readFileSync(new URL(path, root), "utf8");
const out = new URL("site/dist/", root);

const brandRs = read("src-tauri/src/brand.rs");
const brand = (name) => {
  const m = brandRs.match(new RegExp(`pub const ${name}: [^=]+=([^;]+);`));
  const values = m ? [...m[1].matchAll(/"([^"]*)"/g)].map((v) => v[1]) : [];
  if (values.length === 0) throw new Error(`site: no ${name} in brand.rs`);
  return values;
};

const [repoUrl] = brand("REPO_URL");
const [githubSponsors, buyMeACoffee] = brand("SPONSOR_URLS");
const keys = {
  APP_NAME: brand("APP_NAME")[0],
  APP_SLUG: brand("APP_SLUG")[0],
  PACK_EXT: brand("PACK_EXT")[0],
  SITE_URL: brand("SITE_URL")[0],
  REPO_URL: repoUrl,
  OWNER: new URL(repoUrl).pathname.split("/")[1],
  SPONSOR_GITHUB: githubSponsors,
  SPONSOR_BMAC: buyMeACoffee,
};

rmSync(out, { recursive: true, force: true });
mkdirSync(new URL("assets/screens/", out), { recursive: true });

for (const page of ["index.html", "privacy.html"]) {
  const html = read(`site/src/${page}`).replace(/\{\{(\w+)\}\}/g, (_, key) => {
    if (!(key in keys)) throw new Error(`site: unknown {{${key}}} in ${page}`);
    return keys[key];
  });
  // No tracking, ever: no scripts, and every resource the page loads is served by the site itself.
  if (/<script/i.test(html)) throw new Error(`site: ${page} contains a script`);
  for (const [, attr, value] of html.matchAll(/\s(src|srcset|poster|data)="([^"]*)"/g)) {
    if (/^(?:[a-z]+:|\/\/)/i.test(value)) throw new Error(`site: ${page} loads a non-local ${attr}: ${value}`);
  }
  for (const [, href] of html.matchAll(/<link (?!rel="canonical")[^>]*href="([^"]*)"/g)) {
    if (/^(?:[a-z]+:|\/\/)/i.test(href)) throw new Error(`site: ${page} links a non-local resource: ${href}`);
  }
  writeFileSync(new URL(page, out), html);
}

copyFileSync(new URL("src/ui/tokens.css", root), new URL("tokens.css", out));
copyFileSync(new URL("site/src/site.css", root), new URL("site.css", out));
// The app icon: SVG for sharp tabs, PNG for browsers without SVG favicons, 256px for iOS home screens.
copyFileSync(new URL("src-tauri/icons/icon.svg", root), new URL("icon.svg", out));
copyFileSync(new URL("src-tauri/icons/128x128.png", root), new URL("icon.png", out));
copyFileSync(new URL("src-tauri/icons/128x128@2x.png", root), new URL("apple-touch-icon.png", out));
for (const f of readdirSync(new URL("site/assets/", root))) {
  if (f.endsWith(".mp4")) copyFileSync(new URL(`site/assets/${f}`, root), new URL(`assets/${f}`, out));
}
for (const f of readdirSync(new URL("site/assets/screens/", root))) {
  if (f.endsWith(".webp")) copyFileSync(new URL(`site/assets/screens/${f}`, root), new URL(`assets/screens/${f}`, out));
}
writeFileSync(new URL(".nojekyll", out), "");
console.log(`site: built ${new URL(out).pathname}`);
