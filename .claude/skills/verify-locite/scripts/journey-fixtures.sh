#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Fixture journey: add the committed fixture folder (fixtures/lvf7731) through Add Folder…, wait for it
# to index, then check fixed expectations scoped with folder:lvf7731 so the user's own documents never
# match: search + chip, citation copy (txt and PDF page), open in the viewer, reveal in Finder, no match,
# a cited answer, and not found. It removes the folder through Settings on every exit.
# Needs a live English instance (launch.sh -- -AppleLanguages '(en)') and the default shortcut.
# Usage: journey-fixtures.sh   Evidence -> .verify/current/fixtures.txt and fixtures-*-ax.txt / *.png
set -euo pipefail
source "$(dirname "$0")/lib.sh"
alive || die "no live instance; run launch.sh"
P=$(pid); EV=$(readlink "$RUN"); OUT="$EV/fixtures.txt"; : > "$OUT"
FX="$ROOT/.claude/skills/verify-locite/fixtures/lvf7731"
NAME=lvf7731
TXT_CITE='[notice.txt] "Locite verification fixture. This file is synthetic and holds no real data. Harbor gate code 48151623 opens the north storage room at the Lumen Bay depot."'
PDF_CITE='[report.pdf, p.2] "Sample batch 31415926 was stored at minus 18 degrees Celsius in freezer K7."'
log() { echo "$*" | tee -a "$OUT"; }
fail() { log "FAIL: $*"; exit 1; }
# lsappinfo, not System Events: Locite is an Accessory app. Newer macOS prints `pid = N`.
front() { lsappinfo info -only pid "$(lsappinfo front)" | grep -oE '"?pid"? ?= ?[0-9]+' | grep -oE '[0-9]+$' | head -1; }
front_is_us() { for _ in 1 2 3 4 5 6; do [ "$(front)" = "$P" ] && return 0; sleep 0.5; done; return 1; }
# Every keystroke is guarded: keys go to whatever app is frontmost.
key() { front_is_us || fail "$APP_SLUG not frontmost; refusing to send keys"; osascript -e "tell application \"System Events\" to $1"; }
# Shortcuts go by key code: with a non-Latin input source (Korean 2-Set), `keystroke "c" using command
# down` never reaches the page.
copy() { key 'key code 8 using command down'; }
# Words go in by paste: typed words pass through the input method and autocorrect, arrive late, and
# Escape or Tab during composition belongs to the IME.
paste() { printf '%s' "$1" | pbcopy; key 'key code 9 using command down'; sleep 0.4; }
shown() { osascript -l JavaScript "$SCRIPTS/windows.js" "$P" | awk -v l="$1" '$1==l {print $2}' | sort -r | head -1; }
press() { osascript -l JavaScript "$SCRIPTS/press.js" "$P" "$1" "$2" >/dev/null; }
dump() { osascript -l JavaScript "$SCRIPTS/ax.js" "$P" > "$EV/fixtures-$1-ax.txt"; }
wait_ax() { ax_until "$EV/fixtures-$1-ax.txt" "$2" "${3:-20}"; }
shot() { "$SCRIPTS/shot.sh" "$1" "fixtures-$2" >/dev/null 2>&1 || true; }

CLIP=$(pbpaste); ADDED=0; TAB=""
open_settings() { # on the Folders & Indexing tab; notes the user's last tab once
  # Cmd+, can land before the popup is key (right after main took focus), so try twice.
  for _ in 1 2; do
    [ "$(shown settings)" = 1 ] && break
    popup_clean; sleep 0.5; key 'key code 43 using command down'
    for _ in 1 2 3 4 5 6 7 8; do [ "$(shown settings)" = 1 ] && break; sleep 0.5; done
  done
  [ "$(shown settings)" = 1 ] || fail "settings did not open"
  wait_ax settings-tabs 'AXRadioButton title=Folders & Indexing' || fail "no Folders & Indexing tab (English UI?)"
  [ -n "$TAB" ] || TAB=$(grep -oE 'AXRadioButton title=.* value=1' "$EV/fixtures-settings-tabs-ax.txt" | head -1 | sed -E 's/AXRadioButton title=(.*) value=1/\1/')
  press AXRadioButton "Folders & Indexing"; sleep 0.5
}
close_front() { front_is_us && osascript -e 'tell application "System Events" to keystroke "w" using command down'; sleep 0.7; }
remove_folder() {
  open_settings
  wait_ax remove "AXButton title=Remove $NAME" 10 || { log "  fixture folder not listed; nothing to remove"; return 0; }
  press AXButton "Remove $NAME"; wait_ax confirm 'from the index' 10 || fail "no remove confirmation"
  press AXButton Remove
  for _ in $(seq 1 10); do dump removed; grep -q "Remove $NAME" "$EV/fixtures-removed-ax.txt" || break; sleep 0.5; done
  grep -q "Remove $NAME" "$EV/fixtures-removed-ax.txt" && fail "fixture folder still listed after Remove"
  log "  fixture folder removed (Settings no longer lists it)"
}
finish() {
  local rc=$?
  printf '%s' "$CLIP" | pbcopy
  osascript -e "tell application \"Finder\" to if (count of windows) > 0 then if name of target of front window is \"$NAME\" then close front window" >/dev/null 2>&1 || true
  if [ "$ADDED" = 1 ]; then ADDED=0; remove_folder || rc=1; fi
  if [ "$(shown settings)" = 1 ]; then [ -n "$TAB" ] && press AXRadioButton "$TAB"; close_front; fi
  [ "$(shown main)" = 1 ] && close_front
  [ "$(shown quick-search)" = 1 ] && front_is_us && osascript -e 'tell application "System Events" to key code 53'
  exit "$rc"
}
trap finish EXIT

# Hidden by Escape (which clears it), then shown again with an empty field.
popup_clean() {
  for _ in 1 2 3; do
    if [ "$(shown quick-search)" = 1 ]; then key 'key code 53'; for _ in 1 2 3 4; do [ "$(shown quick-search)" = 0 ] && break; sleep 0.5; done; fi
    osascript -e 'tell application "System Events" to key code 49 using {command down, shift down}'
    front_is_us || fail "popup not frontmost after the shortcut"
    wait_ax popup 'AXComboBox title=Search desc=Search$' 6 || continue
    # Ask mode outlives a hide by blur (Finder, Settings), so leave it with Tab.
    grep -q 'Ask about your documents' "$EV/fixtures-popup-ax.txt" && { key 'key code 48'; wait_ax popup 'Search your folders' 6; }
    grep -q 'Search your folders' "$EV/fixtures-popup-ax.txt" && return 0
  done
  fail "popup is not an empty Search field after Escape"
}
# A typed space after the operator turns it into a chip.
query() { # $1 = filter, $2 = rest; the status line proves the search ran
  popup_clean; paste "$1"; key 'key code 49'
  wait_ax "chip" "Remove filter $1" || fail "no chip for $1"
  paste "$2"
}
# The reranker reorders the list after the first results without moving the selection, so wait
# until two dumps agree, then press Up past the top: the top hit is selected, whatever the order was.
settle() { # $1 = step name, $2 = status pattern
  wait_ax "$1" "$2" 30 || fail "no results status line"
  local prev=""
  for _ in $(seq 1 20); do sleep 1; dump "$1"; local cur; cur=$(grep -A40 'title=Results' "$EV/fixtures-$1-ax.txt")
    [ -n "$cur" ] && [ "$cur" = "$prev" ] && break; prev=$cur; done
  key 'key code 126'; key 'key code 126'; key 'key code 126'
}
first_hit() { grep -A40 'title=Results' "$EV/fixtures-$1-ax.txt" | grep -oE 'AXStaticText title=[^ ]+ \.[a-z]+' | head -1 | sed 's/AXStaticText title=//; s/ \./\./'; }
check_copy() { # $1 = expected clipboard
  printf 'sentinel' | pbcopy; copy
  for _ in $(seq 1 10); do [ "$(pbpaste)" != sentinel ] && break; sleep 0.5; done
  [ "$(pbpaste)" = "$1" ] || fail "clipboard is not the expected citation: $(pbpaste | head -c 120)"
}
ask() { # $1 = question (with filter), $2 = step name; waits for a settled answer
  popup_clean
  for _ in 1 2 3; do key 'key code 48'; wait_ax "$2-mode" 'Ask about your documents' 4 && break; done
  grep -q 'Ask about your documents' "$EV/fixtures-$2-mode-ax.txt" || fail "Tab did not switch to Ask"
  paste "$1"; key 'key code 36'
  wait_ax "$2" 'AXButton title=\[[0-9]*\] \|Not found in the provided\|Summarize Anyway\|Answers need the answer model' 180 || fail "no answer within the wait"
  grep -q 'Answers need the answer model' "$EV/fixtures-$2-ax.txt" && { log "  UNREACHABLE: no answer model installed (Settings > Models)"; return 1; }
  return 0
}

log "preflight"
open_settings
dump pre; grep -q "AXButton title=Remove $NAME" "$EV/fixtures-pre-ax.txt" && fail "$NAME is already registered (an earlier run left it). Remove it in Settings > Folders & Indexing, then rerun"
close_front

log "step 1: Add Folder… from the / palette, Go to the fixture folder, Open"
popup_clean; key 'keystroke "/"'; wait_ax palette 'Add Folder…' || fail "palette has no Add Folder…"
key 'key code 36'; wait_ax panel 'AXButton title=Open' || fail "folder picker did not open"
# `/` opens Go to Folder prefilled with "/". The typed path is checked before Return.
key 'keystroke "/"'; wait_ax goto 'AXStaticText value=Go to:' 10 || fail "Go to Folder did not open"
key "keystroke \"${FX#/}\""
cancel() { press AXButton Cancel || key 'key code 53'; fail "$1"; }
wait_ax goto-path "AXTextField value=$FX\$" 10 || { key 'key code 53'; cancel "Go to field does not hold the fixture path"; }
key 'key code 36'
# Never press Open on another folder: that registers it in the user's library.
wait_ax where "AXPopUpButton title=Where: value=$NAME" 10 || cancel "picker is not in $NAME"
press AXButton Open || cancel "could not press Open"; ADDED=1
log "  added"

log "step 2: wait for indexing"
open_settings
for _ in $(seq 1 100); do dump index; grep -q 'Up to date' "$EV/fixtures-index-ax.txt" && grep -q '2 documents, 0 failed' <<<"$(grep -A6 "value=$FX" "$EV/fixtures-index-ax.txt")" && break; sleep 6; done
grep -q 'Up to date' "$EV/fixtures-index-ax.txt" || fail "indexing not up to date after 10 min"
log "  up to date, $NAME: 2 documents, 0 failed"
[ -n "$TAB" ] && press AXRadioButton "$TAB"; close_front

log "step 3: txt hit, chip, citation, open in the viewer"
query "folder:$NAME" 48151623
settle txt "“folder:$NAME 48151623”: [1-9][0-9]* results"
grep -q "Edit filter Folder: $NAME" "$EV/fixtures-txt-ax.txt" || fail "no Edit filter chip"
[ "$(first_hit txt)" = notice.txt ] || fail "top hit is $(first_hit txt), not notice.txt"
shot quick-search txt
check_copy "$TXT_CITE"; log "  top hit notice.txt; Cmd+C copied the exact citation"
key 'key code 36'
for _ in $(seq 1 10); do [ "$(shown main)" = 1 ] && break; sleep 0.5; done
wait_ax viewer 'AXHeading title=notice.txt' 20 || fail "viewer does not show notice.txt"
grep -q 'File contents' "$EV/fixtures-viewer-ax.txt" || fail "no File contents region"
[ "$(shown quick-search)" = 0 ] || fail "popup still visible after Enter"
shot main viewer; close_front; log "  Enter opened notice.txt in the viewer"

log "step 4: PDF page hit, citation, reveal in Finder"
query "folder:$NAME" 31415926
settle pdf "“folder:$NAME 31415926”: [1-9][0-9]* results"
[ "$(first_hit pdf)" = report.pdf ] || fail "top hit is $(first_hit pdf), not report.pdf"
check_copy "$PDF_CITE"; log "  top hit report.pdf; Cmd+C copied the exact p.2 citation"
key 'key code 36 using command down'
for _ in $(seq 1 10); do [ "$(ps -o comm= -p "$(front)")" = /System/Library/CoreServices/Finder.app/Contents/MacOS/Finder ] && break; sleep 0.5; done
sel=$(osascript -e 'tell application "Finder" to get (name of item 1 of (get selection)) & "|" & (name of target of front window)' 2>/dev/null || true)
[ "$sel" = "report.pdf|$NAME" ] || fail "Finder selection is '$sel', not report.pdf in $NAME"
osascript -e "tell application \"Finder\" to if name of target of front window is \"$NAME\" then close front window" >/dev/null
log "  Cmd+Enter selected report.pdf in Finder (the popup hides when Finder takes focus)"

log "step 5: no match"
query "folder:nomatch" 20261122
wait_ax nomatch 'No matching passages in your folders.' 30 || fail "no 'No matching passages'"
grep -q 'Try again without a filter: Folder: nomatch.' "$EV/fixtures-nomatch-ax.txt" || fail "no 'Try again without a filter'"
log "  no-match message and filter hint shown"

log "step 6: Ask, answered with a citation"
ASKED=ask/notfound
if ask "folder:$NAME What does gate code 48151623 open?" answer; then
  grep -q 'AXButton title=\[[0-9]*\] notice.txt' "$EV/fixtures-answer-ax.txt" || fail "answer does not cite notice.txt"
  grep -q 'north storage room' "$EV/fixtures-answer-ax.txt" || fail "answer text lacks 'north storage room'"
  shot quick-search answer; log "  answered, citing notice.txt"
  log "step 7: Ask, not found"
  ask "folder:$NAME Which planet did probe 99887766 land on?" notfound
  grep -q 'Not found in the provided local documents' "$EV/fixtures-notfound-ax.txt" || fail "no 'Not found' answer"
  log "  not found shown"
else ASKED="ask UNREACHABLE"
fi

log "step 8: rule 5, no probe or fixture name in the log"
new=$(tail -n +"$(( $(cat "$EV/log-start") + 1 ))" "$LOG")
grep -qE '48151623|31415926|99887766|20261122|lvf7731|notice\.txt|report\.pdf' <<<"$new" && fail "a probe or fixture name reached the log"
log "  clean"

log "step 9: remove the fixture folder"
ADDED=0; remove_folder
log "PASS: fixtures add/index/search/chip/copy/open/reveal/nomatch/$ASKED/remove"
