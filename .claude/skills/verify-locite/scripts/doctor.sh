#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Read-only: is the instance from the current run worth driving? Exit 0 = yes.
set -uo pipefail
source "$(dirname "$0")/lib.sh"
ok=1
say() { printf '%-12s %s\n' "$1" "$2"; }
if alive; then say process "pid $(pid) up ($(ps -o comm= -p "$(pid)"))"; else say process "NOT RUNNING (no live pid in $RUN/pid)"; ok=0; fi
# The app re-runs its own binary as --parse-helper children (PDF/image parsing); those are ours too.
others=$(pgrep -x "$APP_SLUG" | grep -vxF "$(printf '%s\n' "$(pid)" $(pgrep -P "$(pid)"))" | tr '\n' ' ')
[ -z "$others" ] || { say others "FOREIGN $APP_SLUG pids: $others (not ours; do not drive or kill)"; ok=0; }
if [ -n "$(find "$ROOT/src" "$ROOT/src-tauri/src" -newer "$BIN" -type f 2>/dev/null | head -1)" ]; then
  say build "STALE: sources newer than $BIN; relaunch without --no-build"; ok=0
elif ! embeds_frontend; then
  say build "NO FRONTEND: $BIN does not embed the current dist/ (a plain cargo build or test rebuilt it); relaunch without --no-build"; ok=0
else say build "binary up to date"; fi
new=$(tail -n +"$(( $(cat "$RUN/log-start" 2>/dev/null || echo 0) + 1 ))" "$LOG" 2>/dev/null)
# app ready, not app started: started is logged before storage opens, so a keychain prompt can block after it.
if grep -q "app ready" <<<"$new"; then say log "app ready"; else say log "NO 'app ready' since launch (setup blocked or failed)"; ok=0; fi
if grep -qE " (ERROR|WARN) " <<<"$new"; then say log "$(grep -E ' (ERROR|WARN) ' <<<"$new" | tail -1)"; fi
if osascript -e 'tell application "System Events" to get name of first process whose frontmost is true' >/dev/null 2>&1; then
  say a11y "System Events reachable"; else say a11y "NO accessibility permission for this terminal"; ok=0; fi
front_readable || say session "frontmost app unreadable (launchd Background session): journey-fixtures.sh needs a normal terminal"
alive && osascript -l JavaScript "$SCRIPTS/windows.js" "$(pid)" | sed 's/^/windows      /'
[ "$ok" = 1 ] && echo "doctor: ok" || { echo "doctor: NOT ok"; exit 1; }
