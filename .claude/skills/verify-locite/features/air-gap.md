# Air-Gap toggle

The user turns Air-Gap mode on (the default) or off in Settings > Privacy. While it is on, the app makes no outbound requests. A model download, an update check, or an update install that the user starts lifts it in memory for that step only; the saved value stays on. The setting survives a restart. The popup and the main toolbar show its state as "Air-Gap On" or "Air-Gap Off".

## Sub-features

- `airgap-default-on` makes Air-Gap on by default. Any saved value other than `"0"` counts as on.
- `airgap-toggle` switches it with the `Air-Gap mode` switch in Settings > Privacy. The note under the switch reads "On. Nothing leaves this computer." while it is on.
- `airgap-persist` keeps the choice after a restart.
- `airgap-indicator` shows "Air-Gap On" or "Air-Gap Off" in the main toolbar and in the quick-search popup (there only once the state loads; in Ask mode it sits in the chat header). It draws a shield icon, and the text is its accessible name and tooltip, so look for it in the AX dump, not in a screenshot. During a lift it shows Off. Pressing either opens Settings on the Privacy tab.
- `airgap-palette` offers "Air-Gap Settings…" in the `/` palette while it is on, and "Turn Air-Gap On" while it is off, which turns it on directly. The palette never turns it off.

## How to get to it (user POV)

- `Cmd+,`, the app menu's Settings…, or the tray's `Settings…` opens settings on the last tab used. Then pick the Privacy tab.
- The Air-Gap indicator (toolbar or popup), and the `/` palette's "Air-Gap Settings…" (shown only while it is on), open settings directly on that tab.

## Driving it with System Events + AX

Preconditions:

- `doctor.sh` prints `doctor: ok`, with an English UI (`launch.sh -- -AppleLanguages '(en)'`) and the default shortcut.
- A relaunch must not show a keychain prompt: `LOCITE_DEV_SIGN_IDENTITY` is set, or the user chose "Always Allow" for this binary.

- **Whole journey.** Run `$S/journey-air-gap.sh`. Expect exit 0 and a last line of `PASS: air-gap toggle/persist/restore (<orig> -> <flipped> -> <orig>)`. It opens settings with the shortcut and then `Cmd+,`, presses the `Privacy` tab and the switch through AX, relaunches twice with `--no-build` and the recorded app args, and restores both the value and the user's last settings tab. Evidence: `air-gap.txt`, `air-gap-{start,flipped,relaunched,restored,final}-ax.txt`, and the matching `.png` files in the starting run dir.
- **Find the switch.** With settings on the Privacy tab, `ax.js` shows `AXCheckBox/AXSwitch title=Air-Gap mode value=1` (ON) or `value=0` (OFF). On other tabs it is not in the AX tree.
- **Flip it.** `osascript -l JavaScript $S/press.js "$(cat .verify/current/pid)" AXCheckBox "Air-Gap mode"`. Poll `ax.js` until `value=` changes. No `AXApplicationAlert` element (how the error banner's `role=alert` shows in `ax.js`) and no "Could not save the Air-Gap setting. It is unchanged." may appear.

## Gotchas

- Do not "verify" this feature by invoking `set_air_gap` over IPC or by citing the `set_air_gap_persists_and_get_settings_reads_it` unit test. Neither is a user path.
- If the journey fails midway, the user's setting may be left flipped. Read `air-gap.txt`, then restore it with `press.js` (the switch title is `에어갭 모드` in a Korean UI) and prove it.
- This is the user's real setting. Any verification that flips it must restore it.
- A relaunch without the original app args comes back in the system language, and then the English titles no longer match. `launch.sh` records the args so the journey's relaunches keep them.
- Do not press "Check for Updates" or a model download as a routine check: each makes a real network request.
- Network side effects are not observable with this harness. Proving "no outbound requests" needs a packet-level tool and is out of scope.
