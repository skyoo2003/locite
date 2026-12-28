---
name: verify-locite
description: Launch and drive the real Locite desktop app (Tauri v2, macOS) to prove a change works the way a user sees it, through its main window and the Cmd+Shift+Space quick-search popup. Use it after touching the frontend, IPC commands, window/shortcut setup, or startup/storage. Use it when asked to verify, run, screenshot, or demo Locite, or when unit tests pass but you need proof from the running app.
---

# Verify Locite

Locite is a macOS desktop app: a Rust backend plus a React UI in four WKWebView windows. `main` (the library: sidebar, toolbar search, Air-Gap indicator, in-app viewer) is 1080x720 by default, hidden at launch once folders exist, and opened from the tray's Library item. `settings` is 680 wide, opened with `Cmd+,` or the tray's `Settings…` item, and holds Air-Gap, folders, models, and the other tabs. `onboarding` is 600x520 and shows at launch until the user finishes or closes it. `quick-search` is an always-on-top popup, 680 wide, hidden at start, toggled by the global shortcut `Cmd+Shift+Space`; it shrinks its height to its content (520 at most). There is no web URL to point a browser at. Without the Tauri runtime, `invoke()` fails, so `pnpm dev` in a browser proves nothing. Drive the real binary through macOS Accessibility (System Events keystrokes plus an AX tree dump) and capture windows with `screencapture -l`.

All helpers live in `.claude/skills/verify-locite/scripts/`. Run them from the repo root. Each run writes its evidence to `.verify/<UTC timestamp>/` (git-ignored), and `.verify/current` points at the latest run.

## Read this first: you are driving the user's real data

The debug build runs as `DEV_BUNDLE_ID` from `src-tauri/src/brand.rs`, currently `io.github.skyoo2003.locite.dev`, so it never touches an installed release's library. It is still the user's real dev library, and the scripts read the ID from there.

- The data dir (`~/Library/Application Support/io.github.skyoo2003.locite.dev/`) and log dir (`~/Library/Logs/io.github.skyoo2003.locite.dev/`) come from the bundle ID.
- The SQLCipher DB key is always read from the user's **login keychain**.
- **Never set `HOME` to a scratch dir to isolate it.** The data dir moves, but macOS then reports the keychain missing and shows a **"Reset your keychain?"** dialog. Clicking Reset deletes all of the user's saved passwords. If any keychain dialog appears, never click it: run `cleanup.sh`, then tell the user.
- Ad-hoc signed rebuilds make macOS ask "locite wants to use your confidential information stored in … keychain" again. `launch.sh` starts the app through `scripts/dev-sign.sh`, which re-signs with `$LOCITE_DEV_SIGN_IDENTITY` when it is set (see CONTRIBUTING.md), and then no prompt appears after rebuilds. If the variable is unset or the prompt appears anyway, only the user may answer it. `launch.sh` times out after 120s with a screenshot and tells you to ask the user.
- `launch.sh` refuses to start if any `locite` process is already running. Never drive or kill an instance you did not start.
- `journey-fixtures.sh` adds the committed fixture folder `fixtures/lvf7731` to this library through Add Folder…, and removes it through Settings on every exit, even a failed one. If a run is killed hard, Settings > Folders & Indexing still lists `lvf7731`. The next run's preflight removes it, but only when its path is the committed fixture folder. A `lvf7731` at any other path stops the run untouched.
- Evidence can show the user's real UI state, including document text. It stays local in `.verify/`. Never attach it to issues, PRs, or chat (see the governance rules in CLAUDE.md).

Requirements: the terminal app needs Accessibility and Screen Recording permission (System Settings > Privacy & Security). `doctor.sh` checks Accessibility. `journey-fixtures.sh` also needs a shell in the user's login session. In a launchd `Background` session (`launchctl managername`, for example an agent under a daemon) `lsappinfo front` prints `[ NULL ]`, and an app launched there never becomes active: hide on blur, `Cmd+/` in the popup, `Cmd+W`, Finder and the system file panels do not behave as they do for a user. Do not report those as bugs. `doctor.sh` prints a `session` line then.

## Launch

```sh
.claude/skills/verify-locite/scripts/launch.sh            # pnpm tauri build --debug --no-bundle, then start
.claude/skills/verify-locite/scripts/launch.sh --no-build # reuse src-tauri/target/debug/locite
.claude/skills/verify-locite/scripts/launch.sh --no-build -- -AppleLanguages '(en)'  # English UI for this run only
```

- The build embeds `dist/`, so no Vite server or port 1420 is involved. A cold build takes about 40s, and an incremental one a few seconds.
- A plain `cargo build`, `cargo test`, or `cargo clippy` rewrites `src-tauri/target/debug/locite` without the frontend. That binary loads `localhost:1420`, and every window renders as an empty grey box. `doctor.sh` reports `NO FRONTEND` and `launch.sh --no-build` refuses it. Relaunch without `--no-build`.
- The app is ready when the log (`~/Library/Logs/io.github.skyoo2003.locite.dev/locite.<UTC date>.log`) has a new `app ready` line, written when setup returns. `app started` is written *before* storage opens, and a keychain prompt can block setup after it. A setup failure logs `storage open failed`, shows the alert "Locite can't open its library", and exits only once the alert is dismissed, so run `cleanup.sh`.
- The app has no Dock icon (Accessory). At launch it shows `onboarding` until onboarding is done; after that, `main` opens only when no folder is registered or the shortcut failed to register. Otherwise every window starts hidden. The app switches to Regular (Dock icon) while main, settings, or onboarding is open and back when they close.
- On success the script prints the run dir. On failure it exits non-zero with the reason: build failed, `storage open failed`, the app exited, or a 120s timeout plus `launch-timeout.png`.
- App args (after `--`) are saved to the run dir's `args`, and `journey-air-gap.sh` relaunches with them, so an English run stays English.
- An empty data dir is fine. The app creates the DB and the keychain key on first launch. On a machine that already has a key, it reuses it.

## Doctor

```sh
.claude/skills/verify-locite/scripts/doctor.sh
```

This is read-only. It checks that the recorded pid is alive, that no foreign `locite` pids exist (the app's own `--parse-helper` children, which parse PDFs and images, are not foreign), that the binary is not older than `src/` or `src-tauri/src/`, that the log has `app ready` since launch (and shows the last WARN/ERROR), and that System Events is reachable. It also lists every window as `<label> <onscreen> <CGWindowID> <size>`. Run it first whenever anything looks off. `doctor: NOT ok` means do not drive.

## Drive

| Need | Command |
| --- | --- |
| Window state | `osascript -l JavaScript .claude/skills/verify-locite/scripts/windows.js "$(cat .verify/current/pid)"` gives `main 0 2440 1080x720`, `settings 0 2441 680x560`, `onboarding 0 2442 600x521`, and `quick-search 0 2443 680x189` (labels come from width and layer) |
| UI tree (ARIA labels, input values, headings) | `osascript -l JavaScript .claude/skills/verify-locite/scripts/ax.js "$(cat .verify/current/pid)"` |
| Toggle quick-search | `osascript -e 'tell application "System Events" to key code 49 using {command down, shift down}'` |
| Send a key or digits to Locite only | `osascript -l JavaScript .claude/skills/verify-locite/scripts/key.js "$(cat .verify/current/pid)" 680 digits 20261122`, or a key code with `cmd` or `shift`: `key.js <pid> 680 53` (Escape), `key.js <pid> 680 43 cmd` (Cmd+,). `680` (popup or settings) is the width the focused window must have; `any` skips that check. In a script, use `key_to` from `lib.sh` |
| Type into the frontmost app | Digits only: `osascript -e 'tell application "System Events" to keystroke "20261122"'` |
| Enter words or operators | Paste them: save `pbpaste`, `printf '%s' 'folder:lvf7731' \| pbcopy`, then `osascript -e 'tell application "System Events" to key code 9 using command down'`, and restore the clipboard |
| Cmd shortcuts | By key code: Cmd+C is `key code 8 using command down`, Cmd+V `key code 9`, Cmd+, `key code 43`, Cmd+Enter `key code 36 using command down` |
| Escape | `osascript -e 'tell application "System Events" to key code 53'` |
| Window screenshot | `.claude/skills/verify-locite/scripts/shot.sh <main\|settings\|onboarding\|quick-search> <name>` writes `.verify/current/<name>.png` |
| Open settings | Show the popup with the shortcut, confirm our pid is frontmost, then `osascript -e 'tell application "System Events" to keystroke "," using command down'`. Pick a tab with `press.js … AXRadioButton "Privacy"` |
| Close the frontmost window | `osascript -e 'tell application "System Events" to keystroke "w" using command down'` (frontmost pid checked first) |
| Press a control (checkbox, switch, button) | `osascript -l JavaScript .claude/skills/verify-locite/scripts/press.js "$(cat .verify/current/pid)" AXCheckBox "Air-Gap mode"` |
| Scripted journeys | `.claude/skills/verify-locite/scripts/journey-quick-search.sh`, `.claude/skills/verify-locite/scripts/journey-air-gap.sh`, `.claude/skills/verify-locite/scripts/journey-fixtures.sh` (fixed search, citation, open, reveal, and Ask cases on committed fixtures) |

The search input in both quick search and the main toolbar has the stable handle `AXComboBox desc=Search` (`aria-label="Search"`). The Air-Gap switch is in the settings window (Privacy tab). Settings tabs are `AXRadioButton title=<tab>`, and only the selected tab's content is in the AX tree. Every window has the title `Locite`, so identify them by `windows.js` label, never by title. Hidden windows are missing from `ax.js` and `press.js`. The popup is the only window a script can bring forward without a click: a tray press through `AXExtrasMenuBar` did not open its menu in a live run, so reach settings or main through the popup (`Cmd+,`, or Enter on a hit for the viewer).

Rules:

- Prefer `key.js`: its events go to our process only, so they cannot land in another app. It does not reach the system folder and save panels, which run in another process.
- System Events keystrokes go to whatever app is frontmost. Before typing, confirm that the frontmost pid is ours: `lsappinfo info -only pid "$(lsappinfo front)"`. System Events never reports Locite as frontmost, because it is an Accessory (UIElement) app.
- The Mac's keyboard and mouse are shared with the person at it, and synthetic keys reset the HID idle time as theirs do. `journey-fixtures.sh` sends a key only after 2s with no input other than its own (`HIDIdleTime` compared with the time of its last key). If focus moves away, the run exits 75 and starts over, up to three runs. It does not bring Locite back, because that would not bring back the window the next key was meant for (the popup hides on blur). The third interruption counts as a failure.
- WebKit builds its AX tree lazily. The first `ax.js` call after a window appears often shows an empty `AXGroup`. Poll a few times, as `journey-quick-search.sh` does, before you call it a failure.
- Type digits or other non-words. Words trigger the macOS autocorrect bubble, and the next Escape closes the bubble instead of reaching the page.
- With a non-Latin input source (this Mac uses Korean 2-Set), typed keys pass through the input method: letters can arrive seconds late, Escape or Tab during composition never reaches the page, and `keystroke "c" using command down` never fires Cmd+C. Paste words and send shortcuts by key code, as `journey-fixtures.sh` does.
- A key sent right after a window appears can land before the field has focus. Poll for its effect (Tab: the Ask placeholder) and send it again.
- From the popup, Cmd+1 opens the library's Search page, Cmd+2 its Ask page, and Cmd+3 its Compare page. `press.js "$P" AXTextField Question` focuses the Ask page's field.
- `ax.js` dumps every visible window. The library's Ask page has the same placeholder and answers as the popup, so read only the popup's block (`popup_ax` in `journey-fixtures.sh`).

## Evidence

A proof has three parts, all from the real user path: the action you took, the resulting UI state, and the side effect.

- **UI state:** an `ax.js` dump (text you can grep) plus a `shot.sh` window capture, taken after each meaningful step, not only at the end.
- **Side effects:** new lines in the app log since `log-start` (`tail -n +$(( $(cat .verify/current/log-start) + 1 )) ~/Library/Logs/io.github.skyoo2003.locite.dev/locite.$(date -u +%F).log`), the DB file's existence and header (it must not start with `SQLite format 3`), and window visibility from `windows.js`.
- Never prove a feature by calling an IPC command, a test-only path, or a Rust unit test. Those are tests, not verification. If a feature has no UI entry point yet, report it as unreachable. Do not substitute another path.
- Logs never contain queries or document text (rule 5). If your probe string shows up in the log, report that as a bug.
- Write a short `.txt` summary next to the images in the run dir. `journey-quick-search.sh` writes `quick-search.txt`.

## Cleanup

```sh
.claude/skills/verify-locite/scripts/cleanup.sh
```

This stops only the pid recorded in `.verify/current/pid`, after checking that its command path is our binary, then waits for its `--parse-helper` children to exit, so a relaunch does not see them. It never kills by process name. Evidence in `.verify/<run>/` is kept, and the script prints where. It never deletes the user's DB, logs, or keychain item. Run it after every failed attempt too.

## Features

See [features/README.md](features/README.md) for the feature map and a recipe for each feature.
