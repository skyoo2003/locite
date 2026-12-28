# Locite verification map

This directory is the maintained source for verifying Locite's user-facing behavior. Read this index before driving the app, then use the matching feature file as the recipe. Paths are relative to the repo root, and `S=.claude/skills/verify-locite/scripts`.

## Baseline preconditions

- No other `locite` process is running. `$S/launch.sh` refuses otherwise.
- Launch with `$S/launch.sh` (or `--no-build` when `doctor.sh` says the binary is up to date), then require `$S/doctor.sh` to print `doctor: ok`.
- The instance runs on the user's real data dir and login keychain. There is no disposable data dir and no seed data. Read SKILL.md's "you are driving the user's real data" section before the first run.
- The quick-search popup starts hidden (`quick-search 0` in `windows.js`).
- Fixed expectations come from the committed fixtures in `.claude/skills/verify-locite/fixtures/lvf7731/` (`notice.txt`, `depot.txt` with four facts for a streamed answer, and the two-page `report.pdf` made by `$S/make-fixture-pdf.py`). Every query scopes itself with `folder:lvf7731`, so the user's own documents never change the outcome. The text is synthetic: keep it that way.

## Driving conventions

- Prefer AX roles and accessible names (`AXComboBox desc=Search`, `AXRadioButton title=Privacy`, `AXSwitch title=Air-Gap mode`) over coordinates. Identify windows by the `windows.js` label, never by title (every window is `Locite`).
- Send keys with `key.js`, which reaches our process only. Before a System Events keystroke, confirm that the frontmost pid is ours.
- Leave the app as you found it: popup hidden, no setting changed. Undo any mutation and prove that the undo worked too.

## Proof and skip reporting

- Capture the action and the resulting state: an `ax.js` dump plus a `shot.sh` capture per step, saved in `.verify/current/`.
- Prove side effects through the log (new lines since `log-start`), window state, and the DB file, never through IPC calls or tests.
- When a feature has no UI entry point yet, report it as **unreachable**, with the attempted path. Do not report it as verified through another path.

## Feature entry contract

Each feature file starts with an H1 title and one paragraph describing the user-visible behavior. It then has exactly four H2 sections, in this order: `Sub-features`, `How to get to it (user POV)`, `Driving it with System Events + AX`, and `Gotchas`.

## Features

- [App launch](./app-launch.md): onboarding or main opens (or nothing, after setup), and the encrypted DB and log are created. Status: drivable.
- [Quick search popup](./quick-search.md): the global shortcut shows the popup, the user types, Escape clears and hides it, and Tab switches to Ask. Status: drivable, proven by `journey-quick-search.sh` (including the shortcut toggle).
- [Air-Gap toggle](./air-gap.md): turn network access for model downloads and update checks on or off in Settings > Privacy. Status: drivable, proven by `journey-air-gap.sh` (English UI).
- [Search results and citations](./search-results.md): run a query, open the source in the viewer, reveal it, copy a citation, export marked excerpts, ask a question and a follow-up. Status: drivable, proven by `journey-fixtures.sh` on the committed fixtures (English UI, answer model for the Ask steps, a normal terminal).
- [Compare](./compare.md): ask one question of 2 to 5 documents side by side, and stop it with Stop or Escape. Status: drivable. Stopping a running compare is proven by step 9b of `journey-fixtures.sh`. A finished compare has no scripted check.
