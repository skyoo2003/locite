#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Air-Gap journey: flip the Settings > Privacy & Air-Gap switch, relaunch, check it persisted, then restore it
# the same way. Settings opens with Cmd+, from the quick-search popup, the only window a script can bring
# frontmost while the app is an Accessory. Needs the default Cmd+Shift+Space shortcut and an English UI
# (launch.sh -- -AppleLanguages '(en)'); its relaunches reuse those args.
# Usage: journey-air-gap.sh   (needs a live instance from launch.sh; relaunches twice with --no-build)
# Evidence -> the starting run dir: air-gap.txt, air-gap-*.png, air-gap-*-ax.txt
set -euo pipefail
source "$(dirname "$0")/lib.sh"
alive || die "no live instance; run launch.sh"
EV=$(readlink "$RUN"); OUT="$EV/air-gap.txt"; : > "$OUT"
log() { echo "$*" | tee -a "$OUT"; }
fail() { log "FAIL: $*"; exit 1; }
SWITCH="AXCheckBox/AXSwitch title=Air-Gap mode value="
PRIVACY="Privacy & Air-Gap"
shown() { osascript -l JavaScript "$SCRIPTS/windows.js" "$(pid)" | awk -v l="$1" '$1==l {print $2}'; }
# Same parsing as journey-quick-search.sh: newer macOS prints `pid = N` instead of `"pid"=N`.
front() { lsappinfo info -only pid "$(lsappinfo front)" | grep -oE '"?pid"? ?= ?[0-9]+' | grep -oE '[0-9]+$' | head -1; }
front_is_us() { for _ in 1 2 3 4 5 6; do [ "$(front)" = "$(pid)" ] && return 0; sleep 0.5; done; return 1; }
# Shows settings on the Privacy tab: popup (shortcut) -> Cmd+, -> AX press on the tab. Keystrokes only go out
# while our pid is frontmost.
open_privacy() {
  if [ "$(shown settings)" != 1 ]; then
    osascript -e 'tell application "System Events" to key code 49 using {command down, shift down}'
    front_is_us || fail "$APP_SLUG not frontmost after the shortcut; refusing to send Cmd+,"
    osascript -e 'tell application "System Events" to keystroke "," using command down'
    for _ in 1 2 3 4 5 6; do [ "$(shown settings)" = 1 ] && break; sleep 0.5; done
    [ "$(shown settings)" = 1 ] || fail "settings window did not open"
  fi
  ax_until "$EV/air-gap-tabs-ax.txt" "AXRadioButton title=$PRIVACY" 10 || fail "no '$PRIVACY' tab; the journey needs an English UI: launch.sh -- -AppleLanguages '(en)'"
  osascript -l JavaScript "$SCRIPTS/press.js" "$(pid)" AXRadioButton "$PRIVACY" >/dev/null || fail "could not press the $PRIVACY tab"
}
# Prints 1 (ON) or 0 (OFF) as the UI shows it, saving the AX dump as evidence.
value() { ax_until "$EV/air-gap-$1-ax.txt" "$SWITCH" 10 || fail "switch not found; see air-gap-$1-ax.txt"
  grep -o "${SWITCH}[01]" "$EV/air-gap-$1-ax.txt" | tail -c 2; }
shot() { "$SCRIPTS/shot.sh" settings "air-gap-$1" >/dev/null && cp "$RUN/air-gap-$1.png" "$EV/" 2>/dev/null || true; }
relaunch() { # with the app args launch.sh recorded, so the UI language survives
  local a=() x; if [ -f "$RUN/args" ]; then while IFS= read -r -d '' x; do a+=("$x"); done < "$RUN/args"; fi
  "$SCRIPTS/cleanup.sh" >/dev/null; "$SCRIPTS/launch.sh" --no-build -- ${a[@]+"${a[@]}"} >/dev/null || fail "relaunch failed"; }
flip() { # $1 = step name, $2 = expected new value
  osascript -l JavaScript "$SCRIPTS/press.js" "$(pid)" AXCheckBox "Air-Gap mode" || fail "press failed"
  for _ in 1 2 3 4 5; do [ "$(value "$1")" = "$2" ] && break; sleep 0.5; done
  [ "$(value "$1")" = "$2" ] || fail "switch did not change to $2 after press"
  grep -q "AXApplicationAlert\|Could not" "$EV/air-gap-$1-ax.txt" && fail "error shown after press"
  shot "$1"; log "  $1: switch shows $2"
}

# Settings remembers its last tab; note it so the journey can put it back.
open_privacy
tab=$(grep -oE 'AXRadioButton title=.* value=1' "$EV/air-gap-tabs-ax.txt" | head -1 | sed -E 's/AXRadioButton title=(.*) value=1/\1/')
orig=$(value start); flipped=$(( 1 - orig ))
log "start: switch shows $orig (settings tab was ${tab:-?})"; shot start
log "step 1: press the switch"; flip flipped "$flipped"
log "step 2: relaunch, the flipped value must persist"; relaunch; open_privacy
[ "$(value relaunched)" = "$flipped" ] || fail "after relaunch the switch shows $(value relaunched), not $flipped"
shot relaunched; log "  relaunched: switch shows $flipped"
log "step 3: press again to restore"; flip restored "$orig"
log "step 4: relaunch, the original value must persist"; relaunch; open_privacy
[ "$(value final)" = "$orig" ] || fail "after the restore relaunch the switch shows $(value final), not $orig"
shot final; log "  final: switch shows $orig"
[ -n "$tab" ] && osascript -l JavaScript "$SCRIPTS/press.js" "$(pid)" AXRadioButton "$tab" >/dev/null
# The final relaunch started with settings hidden, so close the one this journey opened.
front_is_us && osascript -e 'tell application "System Events" to keystroke "w" using command down'
sleep 0.7; [ "$(shown settings)" = 0 ] || log "  note: settings window left open"
log "PASS: air-gap toggle/persist/restore ($orig -> $flipped -> $orig)"
