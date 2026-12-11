# Landing page

This folder holds the static site at `SITE_URL` (`src-tauri/src/brand.rs`). Plain HTML and CSS, no framework, no dependencies, and no JavaScript in the published pages. Like the rest of the repository, it is free software under GPL-3.0-or-later ([LICENSE](../LICENSE)).

## Build

```sh
node site/build.mjs        # writes site/dist/
cd site/dist && python3 -m http.server 8765
```

`build.mjs` fills the `{{KEY}}` placeholders in `site/src/*.html` (and the shared `footer.html`) from two sources, read at build time:

| Source | Gives |
| --- | --- |
| `src-tauri/src/brand.rs` | Name, slug, pack extension, site, repository, and sponsor URLs. The site never hardcodes them, and `scripts/check-brand.sh` scans `site/src/` to enforce that. |
| `src/ui/tokens.css` | Copied as is, so the site uses the app's colors, type, spacing, and radii. `site.css` raises `--text-scale` instead of setting its own sizes. |

## Languages

English is served at the root, and Korean, Japanese, and Simplified Chinese at `/ko/`, `/ja/`, and `/zh/`. The templates hold no prose: every string is a `{{t.key}}` looked up in `site/src/i18n/<locale>.json`, and string values may use the brand keys too. The build fails when a locale is missing a key that `en.json` has or has one it doesn't, and when `en.json` has a key no page uses. To change copy, edit all four files in the same change. To add a language, add its JSON file and a row to `locales` in `build.mjs`. The language menu is a `<details>` element, so it needs no script, and each page lists every translation with `<link rel="alternate" hreflang>`. There is no automatic redirect by browser language, since that would need a script.

Screenshots and the demo video are the English UI on every locale, because the app ships English and Korean only.

The build fails on an unknown placeholder, any `<script>`, or any image, video, or stylesheet not served by the site itself. Each page's Content Security Policy blocks the rest. CI runs the build on every pull request.

## Media

Screenshots (`assets/screens/*.png`) come from the UI harness (`pnpm ui:snap`). The demo video is the quick-search recording from `pnpm ui:demo`. Until the app adopts the site's design (#205), the landing page shows HTML mockups of that design (`.chat` and `.win` in `site.css`) instead of these files. The README hero still uses `main-search-results-*.png`. After either changes, regenerate the committed WebP and MP4 files:

```sh
pnpm ui:demo light en && pnpm ui:demo dark en
bash site/make-assets.sh   # needs cwebp and ffmpeg (brew install webp ffmpeg)
```

## Publishing

`.github/workflows/site.yml` builds on every push to `main` that touches the site or its sources, and force-pushes `site/dist` to the `gh-pages` branch. GitHub Pages serves that branch (Settings > Pages > Deploy from a branch: `gh-pages`, `/`).

## Rules

- No tracking of any kind: no analytics, cookies, pixels, third-party fonts, or embeds.
- No certification claims (HIPAA, GDPR, SOC 2, or similar). Describe what the app does, and link to how to verify it.
- No release dates on roadmap items.
- Examples use made-up files only.
