# Landing page

This folder holds the static site at `SITE_URL` (`src-tauri/src/brand.rs`). Plain HTML and CSS, no framework, no dependencies, and no JavaScript in the published pages. Like the rest of the repository, it is free software under GPL-3.0-or-later ([LICENSE](../LICENSE)).

## Build

```sh
node site/build.mjs        # writes site/dist/
cd site/dist && python3 -m http.server 8765
```

`build.mjs` fills the `{{KEY}}` placeholders in `site/src/*.html` from three sources, read at build time:

| Source | Gives |
| --- | --- |
| `src-tauri/src/brand.rs` | Name, slug, pack extension, site, repository, and sponsor URLs. The site never hardcodes them, and `scripts/check-brand.sh` scans `site/src/` to enforce that. |
| `docs/funding.md` | The `**Current goal:**` and `**Progress:** <raised> / <target or TODO> USD` lines. |
| `src/ui/tokens.css` | Copied as is, so the site uses the app's colors, type, spacing, and radii. `site.css` raises `--text-scale` instead of setting its own sizes. |

The build fails on an unknown placeholder, any `<script>`, or any image, video, or stylesheet not served by the site itself. Each page's Content Security Policy blocks the rest. CI runs the build on every pull request.

## Media

Screenshots (`assets/screens/*.png`) come from the UI harness (`pnpm ui:snap`). The demo video is the quick-search recording from `pnpm ui:demo`. After either changes, regenerate the committed WebP and MP4 files:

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
