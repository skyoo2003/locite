// SPDX-License-Identifier: GPL-3.0-or-later
// Builds the static landing page into site/dist/ with no dependencies: `node site/build.mjs`.
// Brand strings come from src-tauri/src/brand.rs (the single brand config) and the design tokens
// from src/ui/tokens.css, both at build time.
// Templates in site/src/ use {{KEY}} for brand and layout values and {{t.key}} for strings from
// site/src/i18n/. An unknown or unused key, a locale missing a key, a script, or any non-local
// resource fails the build.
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

// English is served at the root, every other locale under its own folder. Strings live in
// site/src/i18n/<file>.json, and every locale must have exactly the keys en.json has.
const locales = [
  { lang: "en", dir: "", name: "English", file: "en" },
  { lang: "ko", dir: "ko/", name: "한국어", file: "ko" },
  { lang: "ja", dir: "ja/", name: "日本語", file: "ja" },
  { lang: "zh-CN", dir: "zh/", name: "简体中文", file: "zh" },
];
const strings = Object.fromEntries(locales.map((l) => [l.file, JSON.parse(read(`site/src/i18n/${l.file}.json`))]));
const enKeys = Object.keys(strings.en).sort().join();
for (const l of locales) {
  if (Object.keys(strings[l.file]).sort().join() !== enKeys) {
    const missing = Object.keys(strings.en).filter((k) => !(k in strings[l.file]));
    const extra = Object.keys(strings[l.file]).filter((k) => !(k in strings.en));
    throw new Error(`site: ${l.file}.json keys differ from en.json (missing: ${missing}; extra: ${extra})`);
  }
}

const fill = (html, values, where) =>
  html.replace(/\{\{([\w.]+)\}\}/g, (_, key) => {
    if (!(key in values)) throw new Error(`site: unknown {{${key}}} in ${where}`);
    return values[key];
  });

const footer = read("site/src/footer.html");
const usedKeys = new Set();

rmSync(out, { recursive: true, force: true });
mkdirSync(new URL("assets/screens/", out), { recursive: true });

for (const locale of locales) {
  const root = locale.dir ? "../" : "";
  if (locale.dir) mkdirSync(new URL(locale.dir, out), { recursive: true });
  for (const page of ["index.html", "privacy.html"]) {
    const file = page === "index.html" ? "" : page;
    const where = `${locale.dir}${page}`;
    const link = (l) => `${root}${l.dir}${file}` || "./";
    const items = locales
      .map((l) => {
        const current = l === locale ? ' aria-current="page"' : "";
        return `<li><a href="${link(l)}" hreflang="${l.lang}" lang="${l.lang}"${current}>${l.name}</a></li>`;
      })
      .join("");
    const layout = {
      ALTERNATES: [...locales, { lang: "x-default", dir: "" }]
        .map((l) => `\t<link rel="alternate" hreflang="${l.lang}" href="${keys.SITE_URL}/${l.dir}${file}">`)
        .join("\n"),
      LANG_MENU: `\t\t<details class="lang"><summary aria-label="{{t.language}}">${locale.name}</summary><ul>${items}</ul></details>`,
      LANG_LIST: `\t\t\t<ul>${items}</ul>`,
    };
    // Layout first (it holds {{t.*}} and brand keys), then strings (they hold brand keys), then the rest.
    let html = read(`site/src/${page}`)
      .replace("{{FOOTER}}", footer)
      .replace(/\{\{(ALTERNATES|LANG_MENU|LANG_LIST)\}\}/g, (_, k) => layout[k]);
    html = html.replace(/\{\{t\.(\w+)\}\}/g, (_, key) => {
      if (!(key in strings[locale.file])) throw new Error(`site: unknown {{t.${key}}} in ${where}`);
      usedKeys.add(key);
      return strings[locale.file][key];
    });
    html = fill(html, { ...keys, LANG: locale.lang, ROOT: root, PATH: locale.dir }, where);
    // No tracking, ever: no scripts, and every resource the page loads is served by the site itself.
    if (/<script/i.test(html)) throw new Error(`site: ${where} contains a script`);
    for (const [, attr, value] of html.matchAll(/\s(src|srcset|poster|data)="([^"]*)"/g)) {
      if (/^(?:[a-z]+:|\/\/)/i.test(value)) throw new Error(`site: ${where} loads a non-local ${attr}: ${value}`);
    }
    for (const [, href] of html.matchAll(/<link (?!rel="(?:canonical|alternate)")[^>]*href="([^"]*)"/g)) {
      if (/^(?:[a-z]+:|\/\/)/i.test(href)) throw new Error(`site: ${where} links a non-local resource: ${href}`);
    }
    writeFileSync(new URL(where, out), html);
  }
}
const unused = Object.keys(strings.en).filter((k) => !usedKeys.has(k));
if (unused.length) throw new Error(`site: unused strings in en.json: ${unused}`);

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
