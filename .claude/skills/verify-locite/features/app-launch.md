# App launch

Starting Locite opens or creates the encrypted database and writes a daily log that holds no document data. On a fresh install it shows the onboarding window. After onboarding, it starts with every window hidden and no Dock icon, unless no folder is registered or the quick-search shortcut failed to register; then it shows the main window.

## Sub-features

- `launch-onboarding` shows the 600x520 `onboarding` window, until onboarding is done. The heading names the step: "Search your documents on this Mac", "Add a folder", "Get the search model", or "Try it". A relaunch resumes the saved step. Closing it counts as done and shows main.
- `launch-window` shows `main` (1080x720 by default; AppKit restores the user's last size) only when no folder is registered or the shortcut did not register. Otherwise nothing is onscreen, and `lsappinfo` reports type `UIElement`.
- `launch-storage` opens or creates the SQLCipher DB `locite.db` in the data dir, encrypted on disk.
- `launch-log` writes `app started labels=[...]` (all four window labels), then `app ready` once setup returns, with no ERROR line.
- `launch-shortcut` registers the saved shortcut (default `Cmd+Shift+Space`), or logs WARN `quick-search shortcut not registered` and still starts.
- `launch-helpers` starts PDF and image parsing in child processes: the same binary run as `locite --parse-helper …`. They start on the first such file, stay idle in a pool, and exit with the app.

## How to get to it (user POV)

- Launch the app binary. In development, run `pnpm tauri dev`. For verification, run `launch.sh`, which builds and runs `src-tauri/target/debug/locite`.
- Once it is running, the tray's Library item opens main, and `Settings…` opens settings.

## Driving it with System Events + AX

Preconditions:

- No `locite` process is running.
- The user is around to answer a keychain prompt if one appears after a rebuild.

- **Launch.** Run `$S/launch.sh` (add `-- -AppleLanguages '(en)'` for English strings). It prints `.verify/<timestamp>` and exits 0 once the log has `app ready`. Then `$S/doctor.sh` prints `doctor: ok`.
- **Window.** Run `osascript -l JavaScript $S/windows.js "$(cat .verify/current/pid)"`. It lists `main`, `settings 0 <id> 680x560`, `onboarding <0|1> <id> 600x5xx`, and `quick-search 0 <id> 680x<h>`. With onboarding done and folders registered, every line shows `0`, and `lsappinfo info -only ApplicationType -app <pid>` shows `type="UIElement"` (not readable from a `Background` session, see SKILL.md).
- **Log.** Run `tail -n +$(( $(cat .verify/current/log-start) + 1 )) ~/Library/Logs/io.github.skyoo2003.locite.dev/locite.$(date -u +%F).log`. It shows `app started labels=[...]` naming `main`, `settings`, `onboarding`, and `quick-search` (in any order), then `app ready`, and no ` ERROR ` line.
- **Storage encrypted.** Run `head -c 16 ~/Library/Application\ Support/io.github.skyoo2003.locite.dev/locite.db | xxd`. The bytes are not `53514c69746520666f726d6174203300` (`SQLite format 3\0`). This reads only the 16-byte header, never the content.
- **Proof.** If a window is onscreen, `$S/shot.sh <main|onboarding> launch` captures it. Onboarding's AX dump has the `AXHeading` of its current step. Main has `AXComboBox desc=Search` in its toolbar.

## Gotchas

- `app started` is logged *before* storage opens, and a keychain prompt can block setup after it. Only `app ready` means ready, and `launch.sh` and `doctor.sh` both wait for it.
- A new debug build triggers a keychain "allow access" prompt unless `LOCITE_DEV_SIGN_IDENTITY` is set (CONTRIBUTING.md). If one appears, `launch.sh` times out after 120s with `launch-timeout.png`. Ask the user to answer it. Never click it yourself.
- Never isolate the app with a fake `HOME`. macOS then offers to **reset the login keychain**. See SKILL.md.
- The log file name uses the UTC date. Around midnight UTC, a run's lines can span two files.
- `Cmd+Shift+Space` can be owned by another app (input source switching, Spotlight variants). Startup still succeeds, and the warning appears in the log.
- There is no `AXHeading title=Locite`. The name `Locite` is only the native window title, shared by every window.
- `pgrep -x locite` also lists the parse helpers. `ps -o pid,ppid,args` tells them apart: `--parse-helper` and a parent pid equal to `.verify/current/pid`. `doctor.sh` ignores them, and `cleanup.sh` waits for them to exit.
