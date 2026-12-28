# Quick search popup

From anywhere in macOS, `Cmd+Shift+Space` shows a small always-on-top Locite popup with its search field focused. Escape clears the query and hides the popup, so the next open starts empty. Pressing the shortcut again, or clicking elsewhere, hides it but keeps the query (and Ask mode), which comes back selected. Tab switches the field between Search and Ask (cited answers), and `/` opens a command palette.

## Sub-features

- `qs-show` shows the hidden popup and makes it frontmost with the shortcut. The popup shrinks its height to its content (520 at most).
- `qs-type` sends typed text into the `Search` field. A Clear button appears.
- `qs-escape` makes Escape clear the field, chips, Ask mode, and preview, then hide the popup (through the `hide_window` command). With the shortcut sheet, a copy prompt, or the `/` palette open, Escape closes that first.
- `qs-reopen-empty` opens the popup again with an empty field after Escape.
- `qs-toggle` hides the visible popup when the shortcut is pressed again. The query is kept and comes back on the next open.
- `qs-ask` switches to Ask mode with Tab (placeholder "Ask about your documents"). Return asks. See search-results.md for the answer states.
- `qs-palette` lists commands when the field starts with `/`: "Add Folder…", "Pause or Resume Indexing", "Air-Gap Settings…" ("Turn Air-Gap On" while it is off; neither shows until the state loads), "Q&A Mode", and "Compare View". `/compare <question>` shows one item, "Compare “<question>”". Escape on the palette clears the field and keeps the popup open.

- `qs-compare` marks documents for a comparison: Cmd+X (no text selected) or Cmd-click on a result, up to 5, then Shift+Return or the footer's "Compare {count}". See compare.md.
- `qs-filter-suggest` lists up to 6 suggestions after `type:`, `ext:`, `folder:`, `after:`, or `before:`. Return or Tab accepts one, and Backspace at the start of the field removes the last chip.
- `qs-sheet` toggles the "Keyboard Shortcuts" sheet with Cmd+/ while the popup has focus. Otherwise Cmd+/ opens the library's sheet.

## How to get to it (user POV)

- Press `Cmd+Shift+Space` from any app. The shortcut can be changed in Settings > Shortcuts.
- The tray's Search item and the menu bar's File > Open Quick Search open it too. The menu item is disabled when the shortcut is not registered.

## Driving it with System Events + AX

Preconditions:

- `doctor.sh` prints `doctor: ok`, and `windows.js` shows `quick-search 0`.
- The log has no `quick-search shortcut not registered` line since launch, and the user has not changed the shortcut from the default.

- **Whole journey.** Run `$S/journey-quick-search.sh`. Expect exit 0 and a last line of `PASS: quick-search show/type/escape/clear/toggle`. Evidence: `quick-search.txt`, `quick-search-ax.txt`, `quick-search-typed.png`, `quick-search-reopen-ax.txt`, and `quick-search-reopened.png` in `.verify/current/`.
- **Show.** Run `osascript -e 'tell application "System Events" to key code 49 using {command down, shift down}'`. `windows.js` shows `quick-search 1`, and in a normal terminal the frontmost pid equals `.verify/current/pid`.
- **Type.** Run `osascript -l JavaScript $S/key.js "$(cat .verify/current/pid)" 680 digits 20261122`. `ax.js` (polled) contains `AXComboBox title=Search desc=Search value=20261122`.
- **Escape.** Run `osascript -l JavaScript $S/key.js "$(cat .verify/current/pid)" 680 53`. `windows.js` shows `quick-search 0`.
- **Reopen empty.** Press the shortcut again. `ax.js` shows `AXComboBox title=Search` with no `value=`. Press Escape to restore the baseline.
- **Toggle keeps the query.** Type the probe, press the shortcut (popup hides), and press it again. `ax.js` shows `value=20261122` again. Press Escape to clear it.
- **Privacy check.** After the journey, `grep 20261122` on the new log lines must find nothing (rule 5).

## Gotchas

- Typing a word (for example `verify-probe`) pops up the macOS autocorrect bubble, and the first Escape only closes the bubble. Use digits.
- The first `ax.js` call after the popup shows often returns only `AXGroup`, because WebKit builds the AX tree lazily. Poll with `ax_until` from `lib.sh`.
- A hidden popup is missing from the AX window list entirely. Use `windows.js` for visibility, not AX.
- If the shortcut does nothing, check the log for `quick-search shortcut not registered`, and check whether the user changed the shortcut, before blaming the frontend.
- System Events keystrokes go to the frontmost app (`key.js` keys do not). If Locite is not frontmost, stop. Typing would land in the user's other apps. Parse `lsappinfo` the way `front()` in `journey-fixtures.sh` does. Newer macOS prints `pid = N`, and a naive parse reads that as "not frontmost".
- Labels follow the UI language (`검색` on a Korean Mac). Launch with `-- -AppleLanguages '(en)'`, or match roles, not labels.
- The first Tab after the popup shows can land before the field has focus. Poll for "Ask about your documents" and press Tab again if it is missing.
- The library window's Ask page uses the same "Ask about your documents" placeholder. With main open, check which window the match is in.
