# SPDX-License-Identifier: GPL-3.0-or-later
# Sourced by the verify-locite scripts. Brand values come from brand.rs (rule 9: never hardcode them).
ROOT=$(git -C "$(dirname "${BASH_SOURCE[0]}")" rev-parse --show-toplevel)
brand() { grep -E "^pub const $1:" "$ROOT/src-tauri/src/brand.rs" | grep -oE '"[^"]*"' | head -1 | tr -d '"'; }
# The scripts run the debug build, which runs as DEV_BUNDLE_ID.
BUNDLE_ID=$(brand DEV_BUNDLE_ID)
APP_SLUG=$(brand APP_SLUG)
BIN="$ROOT/src-tauri/target/debug/$APP_SLUG"
DATA_DIR="$HOME/Library/Application Support/$BUNDLE_ID"
LOG_DIR="$HOME/Library/Logs/$BUNDLE_ID"
# The app's log file rotates daily by UTC date.
LOG="$LOG_DIR/$APP_SLUG.$(date -u +%F).log"
RUNS="$ROOT/.verify"
RUN="$RUNS/current"
SCRIPTS="$ROOT/.claude/skills/verify-locite/scripts"
# Plain `cargo build` / `cargo test` / `cargo clippy` write the same $BIN without the embedded frontend;
# that binary loads the dev server (localhost:1420) and every window stays blank. The asset name is hashed
# per build, so this also catches a binary older than dist/.
embeds_frontend() { local a; a=$(grep -oE 'assets/index-[A-Za-z0-9_-]+\.js' "$ROOT/dist/index.html" 2>/dev/null | head -1)
  [ -n "$a" ] && grep -aqF "$a" "$BIN"; }
die() { echo "verify-locite: $*" >&2; exit 1; }
pid() { cat "$RUN/pid" 2>/dev/null; }
alive() { local p; p=$(pid) && [ -n "$p" ] && kill -0 "$p" 2>/dev/null; }
# WebKit builds its AX tree lazily, and a busy main thread (setup, keychain prompt) answers nothing,
# so poll. Usage: ax_until <outfile> <grep pattern> [tries]
ax_until() {
  for _ in $(seq 1 "${3:-5}"); do alive || return 1; osascript -l JavaScript "$SCRIPTS/ax.js" "$(pid)" > "$1" 2>&1; grep -q "$2" "$1" && return 0; sleep 0.5; done; return 1; }
# lsappinfo prints "[ NULL ]" in a launchd Background session (a shell under a daemon, not a terminal app).
# An app started there never becomes active, so blur, Finder and the system file panels cannot be driven.
front_readable() { lsappinfo front | grep -q ASN; }
# Keys for our process only: key_to <window-width|any> <keycode> [cmd] [shift] | digits <0-9...>
key_to() { osascript -l JavaScript "$SCRIPTS/key.js" "$(pid)" "$@"; }
