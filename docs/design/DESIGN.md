# Locite design rules (read before any UI work)

## Character

Locite is a quiet, native-feeling macOS utility. Content (excerpts and their sources) comes first, and chrome stays calm: rounded cards, soft shadows, and one accent, with answers laid out as a chat. When unsure, do what a well-made Apple app (Finder, Notes, Spotlight, System Settings, Messages) would do. Reference: Apple Human Interface Guidelines for macOS. The landing page (`site/`) shows the same design.

## Hard constraints (CLAUDE.md still applies)

- CSP: no external fonts, CDNs, images, or scripts. Use system fonts only, and never ship font files.
- The quick-search window keeps its minimal capabilities. A new window gets its own capabilities file with the least permissions.
- All UI strings go through i18n (en source, ko). Layouts must survive Korean text and English strings up to 1.5x longer than the placeholder.
- No feature locks. Every theme is selectable by everyone. Nothing in the app reads whether you sponsored.
- Sponsorship appears only in Settings > Sponsor, the tray menu, and the one-time milestone banner.
- Design sessions do not change IPC contracts or Rust behavior unless the session says so. If a design needs a new IPC, propose it and stop.

## Platform feel

- Fonts: `-apple-system, BlinkMacSystemFont, system-ui` for text, and `ui-monospace` (SF Mono) for paths, numbers in chips, and shortcuts.
- Type scale follows macOS text styles: Large Title 26, Title 1 22, Title 2 17, Title 3 15, Headline 13 semibold, Body 13, Callout 12, Subheadline 11, Footnote 10. Body text is 13px, not 16px.
- Color: semantic tokens only (tokens.css). Support light and dark (`prefers-color-scheme`) and Increase Contrast (`prefers-contrast: more`). Follow the system accent color, pushed from Rust as a CSS variable. Locite's own accent, indigo-violet `#5653e8` (`--prim-indigo`; white text on it is 5.5:1), applies only when the user picks it in Settings › Appearance. `--accent-text` carries the accent as small text at 4.5:1 with every system accent.
- Materials: the sidebar and the quick-search panel use native vibrancy (Tauri `windowEffects` in `tauri.conf.json`: `sidebar` and `hudWindow`) with a transparent web background behind them. Content areas are opaque.
- Window chrome: titleBarStyle Overlay with a hidden title. Leave room for the traffic lights (about 78px left inset). The toolbar area is draggable (`data-tauri-drag-region`) except for its controls.
- Controls: native sizes (regular 22–28px tall, small 18–20px). Corners: controls and rows 10px (`--radius-control`), cards, groups, and panels 16px (`--radius-card`, `--radius-panel`), pills, chips, and switches fully round (`--radius-pill`), the checkbox 4px (`--radius-small`) so it does not read as a radio button, and marks on a line of text in the viewer 4px too. A screen's main search field is 32px tall (`SearchField size="large"`). Button labels are semibold; a pop-up button's value is regular. Badges are pills in the text font, a status or accent color on its own tint. The quick-search panel follows its native 12px window corners (`--radius-window`).
- Shadows: soft, never a hard drop. `--shadow-soft` for cards and small floating surfaces (menus, popovers, tooltips, toasts), `--shadow-lift` for panels and sheets. Both carry a 1px hairline ring so the edge survives dark themes; with Increase Contrast they become a `--border-strong` ring alone. Titles are bold with tight tracking (`--tracking-tight`); mono labels and shortcuts use `--tracking-label`.
- Focus: a 3px accent focus ring on `:focus-visible`, always visible for keyboard users.
  Text fields, which hold focus while the user types, show it as a glow instead: an accent edge with a soft accent halo (`.field-box`, `TextField.css`). Increase Contrast brings back the full ring.
- Cursor: the default arrow for buttons and list rows, as on macOS. The hand cursor is only for real links.
- Text selection is off on chrome (buttons, labels, sidebar) and on in content (snippets, answers, viewer).
- Motion: 120–200ms ease-out for show/hide, no bounce, nothing longer than 250ms. With `prefers-reduced-motion`, fade only. The Ask typing indicator is a looping progress indicator, not a transition, so the 250ms limit does not apply; it is static with reduced motion.
- Reduce Transparency: the sidebar and the quick-search panel paint opaque (`data-vibrancy` is dropped; ADR-031).
- Live regions: polite only. Result counts once results arrive, a deeper result order once when it lands, indexing progress at most every 10s, toasts, and streamed answers one complete sentence at a time (`src/ui/LiveRegion.tsx`).
- Icons: Lucide (ISC license), 16px with a 1.5px stroke in chrome, 14px in dense rows. Do not copy SF Symbols artwork.
- No sounds.

## Spacing and layout

- 4px grid: 4, 8, 12, 16, 20, 24, 32.
- Main window default 1080x720, minimum 760x520. Sidebar 220px, resizable 180–300.
- List rows are 28px (dense) or 44–60px with a secondary line. No zebra striping. A selected row is an accent-tinted card (`--bg-selected`) with an accent outline (`--border-selected`), and its text keeps its own colors (tertiary moves to secondary), when the window is key; gray with no outline (`--bg-selected-inactive`) when it is not. Lists on a page (changes, failed files, a pack's excerpts) sit in a rounded, bordered group like the groups in Settings, with file names semibold. The sidebar's selected item and menu highlights keep the accent fill with `--fg-on-accent` text, as on macOS.

## Results that reorder (ADR-063)

Search shows its first order at once and may replace it about a second later, when the deeper rerank ends. The library and quick search follow the same rules:

- **Typing comes first.** A new order applies only after 200ms without a keystroke (`DEBOUNCE_MS`). The search itself starts after that pause, and the next keystroke makes its order stale, so no second timer is needed. At 60 words a minute keys are about 200ms apart. A shorter pause would start a search between most keys.
- **The selected hit stays selected.** If the user has not moved the selection, the new order applies in full, and the selection goes with its hit to the new rank. Return opens the same file before and after.
- **A row the user chose does not move.** After an arrow key, a click, or a hover in quick search, the selected row keeps its place and the other rows change around it. In the library, marked rows and rows with their versions open keep their place too, even when the new order no longer has them.
- **Say it once.** `LiveRegion` reads `search.reordered`, and only when the rows on screen changed. There is no animation, spinner, or badge.
- **An answer's cards never reorder.** Citations point at them.

## Trust UI (identical everywhere)

- Air-Gap indicator: a round shield icon, checked when on and slashed when off, named "Air-Gap On/Off" for VoiceOver and in its tooltip, in the toolbar trailing area, the quick-search field, the Ask header, and the tray. Calm green when on, amber when off (the status color on its own tint, `--success-soft`/`--warning-soft`). Clicking opens Settings > Privacy.
- Source chip: `[n] file label · p.X`, monospaced number, accent outline. Hover shows the excerpt, and a click jumps to the source.
- Evidence level: Strong / Weak / None as icon and text, never color alone.
- "Not found in the provided local documents" is its own neutral component, never styled as an error.
- AI-generated text always carries a small "AI summary — check the sources" label and sits in a neutral bubble (`--bg-hover`), in Ask and in Compare.
- Ask is a chat: a header with the avatar, the app name, and the Air-Gap indicator; the question in an accent bubble on the right (`--bg-question`, darkened so its text keeps 4.5:1 with every accent); the answer in a neutral bubble on the left next to the avatar, with a source chip after each cited sentence; the input bar with a send button at the bottom. Only cited sentences are shown (absolute rule 7). While the answer model runs, a three-dot typing indicator (static with reduced motion) stands in for the answer until a sentence passes the citation check. Checked sentences then show dimmed, with "Checking sources…", until the checked answer replaces them, and a note says how many the checks removed (ADR-086). Tokens never stream, only whole checked sentences.

## States every screen must design

loading (skeleton only after 150ms; no spinner for waits under 300ms), empty (first use), no results, partial (indexing in progress), error (with a recovery action), blocked by Air-Gap, model missing.

## Process

- Never hard-code colors, sizes, radii, shadows, or durations in components. Use tokens.
- New UI pieces go into src/ui/ with a story in the UI harness before any screen uses them.
- After each change, run `pnpm ui:snap` and look at the screenshots of the screens you touched (light/dark × en/ko). Record before/after paths in the PR description.
- Run `pnpm ui:axe` before a PR (CI runs it): axe-core, a keyboard pass (every control reachable with a visible ring, no trap outside dialogs), and a clipping pass in the `en-XA` pseudo-locale at Default and Large text size. Fix the layout, not the check.
- Visual baselines: CI runs `pnpm ui:snap --check` against `tests/ui-baselines/`. When a change to a key screen is intended, run `pnpm ui:snap --update` on macOS 26 and commit the new PNGs with the change. A failed CI run uploads `out/ui-snap-diff/` (shot, baseline, diff) as an artifact.
- Strings: `t()` only (`pnpm lint` rejects letters in JSX text and read-aloud props). Counts use ICU plurals (`{count, plural, one {# file} other {# files}}`). Numbers and dates go through `formatNumber` and `locale` from `src/lib/i18n.ts`.
- Shortcuts: add or change them in `src-tauri/src/shortcuts.rs` only. The menu bar uses that file, and `src/ui/shortcuts.ts` is generated from it for the sheet and key handlers.
- Text sizes: never set a font size or line height in px. Use the `--text-*` tokens, which scale with Settings › Appearance › Text size. Rows that hold text grow with it.
- Real windows: docs/design/qa-checklist.md covers what the harness cannot (vibrancy, menu bar, tray, displays, VoiceOver).
