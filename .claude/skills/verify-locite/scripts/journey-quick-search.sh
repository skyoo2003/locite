#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Quick-search journey: global shortcut shows the popup, typing reaches the input, Escape clears and hides it,
# and the shortcut hides a visible popup.
# Usage: journey-quick-search.sh   Evidence -> .verify/current/quick-search.{txt,*.png}
set -euo pipefail
source "$(dirname "$0")/lib.sh"
alive || die "no live instance; run launch.sh"
P=$(pid); OUT="$RUN/quick-search.txt"; : > "$OUT"
PROBE=20261122  # digits only: words trigger the macOS autocorrect bubble, which eats the first Escape
state() { osascript -l JavaScript "$SCRIPTS/windows.js" "$P" | awk '$1=="quick-search" {print $2}'; }
# lsappinfo, not System Events: System Events never reports an Accessory (UIElement) app as frontmost.
# Newer macOS ignores -only and prints `pid = N` instead of `"pid"=N`, so match both.
front() { lsappinfo info -only pid "$(lsappinfo front)" | grep -oE '"?pid"? ?= ?[0-9]+' | grep -oE '[0-9]+$' | head -1; }
# Focus can land after the window shows, so poll for up to 3s.
front_is_us() { for _ in 1 2 3 4 5 6; do [ "$(front)" = "$P" ] && return 0; sleep 0.5; done; return 1; }
log() { echo "$*" | tee -a "$OUT"; }
fail() { log "FAIL: $*"; exit 1; }

[ "$(state)" = 0 ] || fail "quick-search already visible before the shortcut"
log "step 1: Cmd+Shift+Space"
osascript -e 'tell application "System Events" to key code 49 using {command down, shift down}'
sleep 1
[ "$(state)" = 1 ] || fail "popup not shown (another app may own the shortcut: grep 'shortcut not registered' $LOG)"
front_is_us || fail "popup shown but $APP_SLUG is not frontmost; refusing to type into another app"
log "  popup visible and frontmost"

log "step 2: type probe"
osascript -e "tell application \"System Events\" to keystroke \"$PROBE\""
sleep 0.5
"$SCRIPTS/shot.sh" quick-search quick-search-typed >/dev/null
# The field's label follows the UI language ("검색" on a Korean Mac), so match the role, not the label.
ax_until "$RUN/quick-search-ax.txt" "AXComboBox .*value=$PROBE" || fail "search field (AXComboBox) does not hold the probe; see quick-search-ax.txt"
log "  search field value=$PROBE"

log "step 3: Escape"
osascript -e 'tell application "System Events" to key code 53'
sleep 0.7
[ "$(state)" = 0 ] || fail "popup still visible after Escape"
log "  popup hidden"

log "step 4: reopen, field must be empty"
osascript -e 'tell application "System Events" to key code 49 using {command down, shift down}'
sleep 1
[ "$(state)" = 1 ] || fail "popup did not reopen"
ax_until "$RUN/quick-search-reopen-ax.txt" "AXComboBox " || fail "search field not found after reopen"
grep -q "value=$PROBE" "$RUN/quick-search-reopen-ax.txt" && fail "probe still in the field after Escape"
"$SCRIPTS/shot.sh" quick-search quick-search-reopened >/dev/null

log "step 5: Cmd+Shift+Space while visible hides it"
front_is_us || fail "$APP_SLUG is not frontmost; refusing to send the shortcut"
osascript -e 'tell application "System Events" to key code 49 using {command down, shift down}'
sleep 0.7
[ "$(state)" = 0 ] || fail "popup still visible after the shortcut toggle"
log "  popup hidden"
log "PASS: quick-search show/type/escape/clear/toggle"
