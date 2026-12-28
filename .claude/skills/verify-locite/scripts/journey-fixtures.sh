#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Fixture journey: add the committed fixture folder (fixtures/lvf7731) through Add Folder…, wait for it
# to index, then check fixed expectations scoped with folder:lvf7731 so the user's own documents never
# match: search + chip, citation copy (txt and PDF page), open in the viewer, reveal in Finder, no match,
# Markdown export from the library, a cited answer and a follow-up on the library Ask page, quick-search
# Ask, not found, and a running compare stopped with Escape and with Stop. It removes the folder through
# Settings on every exit, and a folder an earlier killed run left behind at the start.
# Needs a live English instance (launch.sh -- -AppleLanguages '(en)') and the default shortcut.
# Usage: journey-fixtures.sh   Evidence -> .verify/current/fixtures.txt and fixtures-*-ax.txt / *.png
set -euo pipefail
source "$(dirname "$0")/lib.sh"
alive || die "no live instance; run launch.sh"
front_readable || die "this shell cannot read the frontmost app (launchd Background session); launch and run from a normal terminal"
# The run shares the keyboard and mouse with whoever sits at the Mac. Their input can take focus, so
# such a run exits 75 and starts over. Preflight makes a rerun safe.
if [ -z "${FIXTURES_TRY:-}" ]; then
  for t in 1 2 3; do rc=0; FIXTURES_TRY=$t "$0" || rc=$?; [ "$rc" = 75 ] || exit "$rc"
    echo "run $t was interrupted by keyboard or mouse input; starting over"; done
  exit 75
fi
P=$(pid); EV=$(readlink "$RUN"); OUT="$EV/fixtures.txt"; : > "$OUT"
FX="$ROOT/.claude/skills/verify-locite/fixtures/lvf7731"
NAME=lvf7731
TXT_CITE='[notice.txt] "Locite verification fixture. This file is synthetic and holds no real data. Harbor gate code 48151623 opens the north storage room at the Lumen Bay depot."'
PDF_CITE='[report.pdf, p.2] "Sample batch 31415926 was stored at minus 18 degrees Celsius in freezer K7."'
log() { echo "$*" | tee -a "$OUT"; }
now_ms() { perl -MTime::HiRes=time -e 'printf "%d", time * 1000'; }
idle_ms() { local i; i=$(ioreg -c IOHIDSystem -d 4 | awk '/HIDIdleTime/ {print int($NF / 1e6); exit}'); echo "${i:-99999999}"; }
LAST_SENT=0; HUMAN_AT=0; START=$(now_ms)
# Our own keys reset the HID idle time too, so only input after our last key is someone else's.
note_human() { local now i; now=$(now_ms); i=$(idle_ms)
  [ $((now - i)) -gt $((LAST_SENT + 300)) ] && HUMAN_AT=$((now - i)); return 0; }
# The last run reports an interruption as a failure, so a real bug cannot hide behind retries.
interrupted() { [ "$FIXTURES_TRY" -lt 3 ] || { log "FAIL: $* (interrupted in every run)"; exit 1; }
  log "INTERRUPTED: $*"; exit 75; }
# A failure while another app is frontmost, in a run someone used the Mac during, is their doing.
fail() {
  alive || set -- "$* (the app exited)"
  note_human
  [ "$(front)" != "$P" ] && [ "$HUMAN_AT" -gt "$START" ] && interrupted "$*"
  log "FAIL: $*"; exit 1
}
# lsappinfo, not System Events: Locite is an Accessory app. Newer macOS prints `pid = N`.
front() { lsappinfo info -only pid "$(lsappinfo front)" | grep -oE '"?pid"? ?= ?[0-9]+' | grep -oE '[0-9]+$' | head -1; }
front_is_us() { for _ in 1 2 3 4 5 6; do [ "$(front)" = "$P" ] && return 0; sleep 0.5; done; return 1; }
# Never type into someone's typing: send only after 2s without keyboard or mouse input.
wait_idle() { local said=""; while note_human; [ $(($(now_ms) - HUMAN_AT)) -lt 2000 ]; do
  [ -n "$said" ] || { log "  waiting for the keyboard and mouse to be idle"; said=1; }; sleep 0.5; done; }
send() { wait_idle; osascript -e "tell application \"System Events\" to $1"; LAST_SENT=$(now_ms); }
# Every keystroke is guarded: keys go to whatever app is frontmost.
key() {
  # Bringing Locite back would not bring back the window the key was meant for (the popup hides on
  # blur), so a run that lost focus starts over.
  wait_idle; front_is_us || interrupted "$(ps -o comm= -p "$(front)" | xargs basename) took focus"
  send "$1"
}
# Shortcuts go by key code: with a non-Latin input source (Korean 2-Set), `keystroke "c" using command
# down` never reaches the page.
copy() { key 'key code 8 using command down'; }
# Words go in by paste: typed words pass through the input method and autocorrect, arrive late, and
# Escape or Tab during composition belongs to the IME.
paste() { printf '%s' "$1" | pbcopy; key 'key code 9 using command down'; sleep 0.4; }
shown() { osascript -l JavaScript "$SCRIPTS/windows.js" "$P" | awk -v l="$1" '$1==l {print $2}' | sort -r | head -1; }
press() { osascript -l JavaScript "$SCRIPTS/press.js" "$P" "$@" >/dev/null; }
dump() { osascript -l JavaScript "$SCRIPTS/ax.js" "$P" > "$EV/fixtures-$1-ax.txt"; }
wait_ax() { ax_until "$EV/fixtures-$1-ax.txt" "$2" "${3:-20}"; }
# ax.js dumps every window. Popup checks read only the popup's block: the library's Ask page has the
# same placeholder and its own answers, and would match.
popup_ax() { awk '/^AXWindow/ {if (b ~ /AXHeading title=Quick search/) printf "%s", b; b = ""} {b = b $0 "\n"}
  END {if (b ~ /AXHeading title=Quick search/) printf "%s", b}' "$EV/fixtures-$1-ax.txt"; }
wait_in() { # $1 = popup or main, then wait_popup's arguments; main reads the whole dump
  if [ "$1" = popup ]; then shift; wait_popup "$@"; else shift
    wait_ax "$1" "$2" "${3:-20}" && cp "$EV/fixtures-$1-ax.txt" "$EV/fixtures-$1-main.txt"; fi; }
wait_popup() { # $1 = step name, $2 = pattern, $3 = tries; leaves the popup's block in fixtures-$1-popup.txt
  for _ in $(seq 1 "${3:-20}"); do alive || return 1; dump "$1"; popup_ax "$1" > "$EV/fixtures-$1-popup.txt"
    grep -q "$2" "$EV/fixtures-$1-popup.txt" && return 0; sleep 0.5; done; return 1; }
shot() { "$SCRIPTS/shot.sh" "$1" "fixtures-$2" >/dev/null 2>&1 || true; }

CLIP=$(pbpaste); ADDED=0; TAB=""; ASKED=ask/followup/notfound/compare-stop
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
close_front() { front_is_us && send 'key code 13 using command down'; sleep 0.7; }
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
  alive || { [ "$ADDED" = 1 ] && log "  $NAME stays registered; the next run's preflight removes it"; exit 1; }
  if [ "$ADDED" = 1 ]; then ADDED=0; remove_folder || rc=1; fi
  if [ "$(shown settings)" = 1 ]; then [ -n "$TAB" ] && press AXRadioButton "$TAB"; close_front; fi
  [ "$(shown main)" = 1 ] && close_front
  [ "$(shown quick-search)" = 1 ] && front_is_us && send 'key code 53'
  exit "$rc"
}
trap finish EXIT

# Hidden by Escape (which clears it), then shown again with an empty field.
popup_clean() {
  for _ in 1 2 3; do
    if [ "$(shown quick-search)" = 1 ]; then key 'key code 53'; for _ in $(seq 1 8); do [ "$(shown quick-search)" = 0 ] && break; sleep 0.5; done; fi
    # The shortcut toggles: sent to a popup that is still up, it would hide it.
    [ "$(shown quick-search)" = 0 ] || continue
    send 'key code 49 using {command down, shift down}'
    for _ in $(seq 1 8); do front_is_us && break; sleep 0.5; done; front_is_us || continue
    # Right after launch the app is busy loading models and WebKit answers AX slowly.
    wait_popup popup 'AXComboBox title=Search desc=Search$' 20 || continue
    # Ask mode outlives a hide by blur (Finder, Settings), so leave it with Tab.
    if grep -q 'Ask about your documents' "$EV/fixtures-popup-popup.txt"; then
      key 'key code 48'; wait_popup popup 'Search your folders' 6 || true
    fi
    grep -q 'Search your folders' "$EV/fixtures-popup-popup.txt" && return 0
  done
  grep -q 'AXComboBox' "$EV/fixtures-popup-ax.txt" && ! grep -q 'AXHeading title=Quick search' "$EV/fixtures-popup-ax.txt" &&
    fail "the UI is not English; relaunch with: launch.sh -- -AppleLanguages '(en)'"
  fail "popup is not an empty Search field after Escape"
}
# A typed space after the operator turns it into a chip.
query() { # $1 = filter, $2 = rest; the status line proves the search ran
  popup_clean; paste "$1"; key 'key code 49'
  wait_popup chip "Remove filter $1" || fail "no chip for $1"
  paste "$2"
}
# The reranker reorders the list after the first results without moving the selection, so wait
# until two dumps agree, then press Up past the top: the top hit is selected, whatever the order was.
settle() { # $1 = step name, $2 = status pattern, $3 = popup (default) or main
  local w=${3:-popup} prev="" cur
  # The reranker replaces the status line with its own notice in the same live region.
  wait_in "$w" "$1" "$2\|Results updated\. " 30 || fail "no results status line"
  for _ in $(seq 1 20); do sleep 1; wait_in "$w" "$1" . 1 || true; cur=$(grep -A40 'title=Results' "$EV/fixtures-$1-$w.txt" || true)
    [ -n "$cur" ] && [ "$cur" = "$prev" ] && break; prev=$cur; done
  key 'key code 126'; key 'key code 126'; key 'key code 126'
}
first_hit() { grep -A40 'title=Results' "$EV/fixtures-$1-popup.txt" | grep -oE 'AXStaticText title=[^ ]+ \.[a-z]+' | head -1 | sed 's/AXStaticText title=//; s/ \./\./'; }
# The library window: Cmd+1 Search, Cmd+2 Ask. Sent from the popup, they bring main forward.
library() { # $1 = key code (18 Search, 19 Ask), $2 = step name, $3 = pattern that proves the page
  popup_clean; key "key code $1 using command down"
  for _ in $(seq 1 10); do [ "$(shown main)" = 1 ] && break; sleep 0.5; done
  wait_ax "$2" "$3" 20 || fail "library page did not open"
}
# An Ask answer has settled once it shows a citation, Not found, the weak-evidence banner, or no model.
SETTLED='AXButton title=\[[0-9]*\] \|Not found in the provided\|Summarize Anyway\|Answers need the answer model'
NO_MODEL='Answers need the answer model'
check_copy() { # $1 = expected clipboard
  printf 'sentinel' | pbcopy; copy
  for _ in $(seq 1 10); do [ "$(pbpaste)" != sentinel ] && break; sleep 0.5; done
  [ "$(pbpaste)" = "$1" ] || fail "clipboard is not the expected citation: $(pbpaste | head -c 120)"
}
# A sentence streamed while the answer is checked already shows its [n] citation (ADR-086), so an
# answer has settled only once "Checking sources…" is gone too.
wait_settled() { # $1 = popup or main, $2 = step name; leaves the dump in fixtures-$2-popup.txt or -ax.txt
  local f; for _ in $(seq 1 360); do alive || return 1
    if [ "$1" = popup ]; then wait_popup "$2" "$SETTLED" 1 || true; f="$EV/fixtures-$2-popup.txt"
    else dump "$2"; f="$EV/fixtures-$2-ax.txt"; fi
    grep -q "$SETTLED" "$f" && ! grep -q 'Checking sources' "$f" && return 0; sleep 0.5; done; return 1; }
ask_send() { # $1 = question (with filter), $2 = step name
  popup_clean
  for _ in 1 2 3; do key 'key code 48'; wait_popup "$2-mode" 'Ask about your documents' 4 && break; done
  grep -q 'Ask about your documents' "$EV/fixtures-$2-mode-popup.txt" || fail "Tab did not switch to Ask"
  paste "$1"; key 'key code 36'
}
ask() { # $1 = question (with filter), $2 = step name; waits for a settled answer
  ask_send "$1" "$2"
  wait_settled popup "$2" || fail "no answer within the wait"
  grep -q "$NO_MODEL" "$EV/fixtures-$2-popup.txt" && { log "  UNREACHABLE: no answer model installed (Settings > Models)"; return 1; }
  return 0
}

# The banner shows only once the backend answered "cancelled", so the answer model is free by then.
compare_stopped() { # $1 = step name, $2 = question, $3... = the command that stops the run
  local name=$1 q=$2 t; shift 2
  wait_ax "$name-running" 'AXStaticText value=Comparing' 20 || fail "no running compare to stop (it never started, or ended first)"
  t=$(now_ms); "$@"
  wait_ax "$name" 'The comparison was stopped' 20 || fail "the compare did not stop"
  grep -q 'AXStaticText value=Comparing' "$EV/fixtures-$name-ax.txt" && fail "still comparing after the stop"
  grep -qF "title=Question to compare on desc=Question to compare on value=$q" "$EV/fixtures-$name-ax.txt" || fail "the stop did not keep the question"
  log "  $name: stopped within $(($(now_ms) - t)) ms (with the harness's own delay); question kept"
}

log "preflight"
open_settings
dump pre
if grep -q "AXButton title=Remove $NAME" "$EV/fixtures-pre-ax.txt"; then
  # Only this journey registers this path, so a listed one is a killed run's leftover.
  grep -qF "value=$FX" "$EV/fixtures-pre-ax.txt" || fail "a folder named $NAME at another path is registered; not touching it"
  log "  removing the fixture folder an earlier run left behind"; remove_folder
fi
close_front

log "step 1: Add Folder… from the / palette, Go to the fixture folder, Open"
popup_clean; key 'keystroke "/"'; wait_ax palette 'Add Folder…' || fail "palette has no Add Folder…"
key 'key code 36'; wait_ax panel 'AXButton title=Open' || fail "folder picker did not open"
# `/` opens Go to Folder prefilled with "/". The typed path is checked before Return.
key 'keystroke "/"'; wait_ax goto 'AXStaticText value=Go to:' 10 || fail "Go to Folder did not open"
key "keystroke \"${FX#/}\""
cancel() { press AXButton Cancel AXSheet || key 'key code 53'; fail "$1"; }
wait_ax goto-path "AXTextField value=$FX\$" 10 || { key 'key code 53'; cancel "Go to field does not hold the fixture path"; }
key 'key code 36'
# Never press Open on another folder: that registers it in the user's library.
wait_ax where "AXPopUpButton title=Where: value=$NAME" 10 || cancel "picker is not in $NAME"
press AXButton Open AXSheet || cancel "could not press Open"; ADDED=1
# A pressed Open that the panel ignored leaves it up; the folder is not added then.
for _ in $(seq 1 10); do dump opened; grep -q 'AXSheet desc=open' "$EV/fixtures-opened-ax.txt" || break; sleep 0.5; done
grep -q 'AXSheet desc=open' "$EV/fixtures-opened-ax.txt" && cancel "the folder picker stayed open after Open"
log "  added"

log "step 2: wait for indexing"
open_settings
for _ in $(seq 1 100); do dump index; grep -q 'Up to date' "$EV/fixtures-index-ax.txt" && grep -q '3 documents, 0 failed' <<<"$(grep -A6 "value=$FX" "$EV/fixtures-index-ax.txt")" && break; sleep 6; done
grep -q 'Up to date' "$EV/fixtures-index-ax.txt" || fail "indexing not up to date after 10 min"
log "  up to date, $NAME: 3 documents, 0 failed"
[ -n "$TAB" ] && press AXRadioButton "$TAB"; close_front

log "step 3: txt hit, chip, citation, open in the viewer"
query "folder:$NAME" 48151623
settle txt "“folder:$NAME 48151623”: [1-9][0-9]* result"
grep -q "Edit filter Folder: $NAME" "$EV/fixtures-txt-popup.txt" || fail "no Edit filter chip"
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
settle pdf "“folder:$NAME 31415926”: [1-9][0-9]* result"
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
wait_popup nomatch 'No matching passages in your folders.' 30 || fail "no 'No matching passages'"
grep -q 'Try again without a filter: Folder: nomatch.' "$EV/fixtures-nomatch-popup.txt" || fail "no 'Try again without a filter'"
log "  no-match message and filter hint shown"

log "step 6: library search, mark the top hit, export it as Markdown"
library 18 lib-search 'AXToolbar title=Library'
key 'key code 3 using command down'; paste "folder:$NAME 31415926"
settle lib-search "“folder:$NAME 31415926”: [1-9][0-9]* result" main
# Cmd+X toggles, and marks last until the query changes, so a rerun can find this hit marked. Cmd+F
# selected the field, and Cmd+X with text selected cuts it: collapse the selection first.
grep -q 'Marked for export report .pdf' "$EV/fixtures-lib-search-main.txt" || { key 'key code 124'; key 'key code 7 using command down'; }
wait_ax lib-marked 'AXButton title=Export 1… ⇧⌘E' 10 || fail "Cmd+X did not mark the top hit"
grep -q 'Marked for export report .pdf' "$EV/fixtures-lib-marked-ax.txt" || fail "the marked hit is not report.pdf"
press AXButton 'Export 1… ⇧⌘E'; wait_ax sheet 'Export excerpts' 10 || fail "no export sheet"
grep -q 'The file is not encrypted' "$EV/fixtures-sheet-ax.txt" || fail "no unencrypted-file warning"
rm -f "$EV/$APP_SLUG.md"
press AXButton 'Export…'; wait_ax save 'AXButton title=Save' 10 || fail "no save panel"
# The panel opens where it was last, which can be the fixture folder: an export there would be indexed.
key 'key code 5 using {command down, shift down}'; wait_ax save-goto 'Go to:' 10 || { press AXButton Cancel AXSheet; fail "Go to Folder did not open"; }
key 'key code 0 using command down'; key "keystroke \"$EV\""
wait_ax save-path "AXTextField value=$EV\$" 10 || { key 'key code 53'; press AXButton Cancel AXSheet; fail "Go to field does not hold the run dir"; }
key 'key code 36'
wait_ax save-where "AXPopUpButton title=Where: value=$(basename "$EV")" 10 || { press AXButton Cancel AXSheet; fail "save panel is not in the run dir"; }
press AXButton Save AXSheet
for _ in $(seq 1 10); do [ -s "$EV/$APP_SLUG.md" ] && break; sleep 0.5; done
[ -s "$EV/$APP_SLUG.md" ] || fail "no $APP_SLUG.md written"
# Everything but the Created line (time and version) is fixed by the fixture.
expected=$(printf '%s\n' "# folder:$NAME 31415926" '' '' '## [1] Document A, p.2' '' '> Sample batch 31415926 was stored at minus 18 degrees Celsius in freezer K7.' '' 'SHA-256 of the source chunk: `e15d048efe31b73dc99ddd6f13d0220b457018b5fb60a0ae42d2e191fcc92012`')
[ "$(grep -v '^Created ' "$EV/$APP_SLUG.md")" = "$expected" ] || fail "export differs from the expected Markdown; see $EV/$APP_SLUG.md"
log "  exported the marked excerpt as the expected Markdown"

log "step 7: library Ask, a cited answer and a follow-up that keeps its filter"
library 19 lib-ask 'AXSearchField title=Question'
press AXTextField Question; paste "folder:$NAME What does gate code 48151623 open?"; key 'key code 36'
wait_settled main lib-answer || fail "no answer within the wait"
if grep -q "$NO_MODEL" "$EV/fixtures-lib-answer-ax.txt"; then
  log "  UNREACHABLE: no answer model installed (Settings > Models)"; ASKED="ask UNREACHABLE"
else
  grep -q 'AXButton title=\[[0-9]*\] notice.txt' "$EV/fixtures-lib-answer-ax.txt" || fail "library answer does not cite notice.txt"
  press AXTextField Question; paste "folder:$NAME Which room is that?"; key 'key code 36'
  # The rewritten follow-up must keep the folder: filter the user typed, whatever the model writes.
  wait_ax lib-follow 'Searched for: ' 180 || fail "follow-up shows no 'Searched for'"
  grep -q "Searched for: folder:$NAME " "$EV/fixtures-lib-follow-ax.txt" || fail "follow-up search dropped folder:$NAME: $(grep -o 'Searched for: .*' "$EV/fixtures-lib-follow-ax.txt" | head -1)"
  shot main lib-ask; log "  answered citing notice.txt; the follow-up kept folder:$NAME"
fi
press AXButton 'New Chat' || true

log "step 8: Ask, answered with a citation"
if ask "folder:$NAME What does gate code 48151623 open?" answer; then
  # Model-independent: the wording varies by answer model, but a shown sentence always cites (rule 7).
  grep -q 'AXButton title=\[[0-9]*\] notice.txt' "$EV/fixtures-answer-popup.txt" || fail "answer does not cite notice.txt"
  grep -q 'Not found in the provided' "$EV/fixtures-answer-popup.txt" && fail "answerable question came back not found"
  shot quick-search answer; log "  answered, citing notice.txt"
  log "step 8b: Ask, checked sentences show while the answer is still checked"
  # Four facts draw several sentences; only a sentence the next one follows streams.
  ask_send "folder:$NAME What are the hours, truck limit, forklift inspection day, and visitor rules of depot 27182818?" stream
  wait_popup stream 'Checking sources' 360 || fail "no checked sentence showed before the answer settled"
  # The streamed sentence is on screen (see the shot) but aria-hidden, so VoiceOver gets only the
  # checked answer: its text and chip must not be in the AX tree.
  grep -q 'AXStaticText value=Depot 27182818\|AXButton title=\[[0-9]*\] depot.txt' "$EV/fixtures-stream-popup.txt" \
    && fail "a provisional sentence is in the AX tree, so VoiceOver would read it"
  shot quick-search stream
  wait_settled popup stream-done || fail "streamed answer never settled"
  # Phi-4-mini ends this reply with "NOT_FOUND [2]." about notice.txt; that must not withdraw it (ADR-087).
  grep -q 'AXButton title=\[[0-9]*\] depot.txt' "$EV/fixtures-stream-done-popup.txt" || fail "settled answer does not cite depot.txt"
  log "  a sentence showed while checking, hidden from VoiceOver, then the answer settled"
  log "step 9: Ask, not found"
  ask "folder:$NAME Which planet did probe 99887766 land on?" notfound
  grep -q 'Not found in the provided local documents' "$EV/fixtures-notfound-popup.txt" || fail "no 'Not found' answer"
  log "  not found shown"
  log "step 9b: stop a running compare with Escape, then with Stop, and ask at once"
  library 20 compare 'AXHeading title=Compare value=1'
  CQ="folder:$NAME What are the hours, truck limit, forklift inspection day, and visitor rules of depot 27182818?"
  press AXTextField "Question to compare on" || fail "no compare question field"
  paste "$CQ"; key 'key code 36'
  compare_stopped compare-escape "$CQ" key 'key code 53'
  key 'key code 36'  # the stop left the focus in the field, so Return runs the question again
  compare_stopped compare-button "$CQ" press AXButton Stop
  shot main compare-stopped
  key 'key code 19 using command down'; wait_ax compare-ask 'AXSearchField title=Question desc=Question' 20 || fail "Ask page did not open"
  press AXTextField Question; paste "folder:$NAME What does gate code 48151623 open?"; key 'key code 36'
  asked=$(now_ms); wait_settled main compare-answer || fail "no answer after the stopped compare"
  grep -q 'AXButton title=\[[0-9]*\] notice.txt' "$EV/fixtures-compare-answer-ax.txt" || fail "the answer after the stop does not cite notice.txt"
  log "  the next question was answered $(($(now_ms) - asked)) ms later, citing notice.txt"
  press AXButton 'New Chat' || true
else ASKED="ask UNREACHABLE"; log "step 9: Ask, not found: skipped, no answer model"
fi

log "step 10: rule 5, no probe or fixture name in the log"
new=$(tail -n +"$(( $(cat "$EV/log-start") + 1 ))" "$LOG")
grep -qE '48151623|31415926|99887766|20261122|lvf7731|notice\.txt|report\.pdf|gate code|Which room' <<<"$new" && fail "a probe or fixture name reached the log"
log "  clean"

log "step 11: remove the fixture folder while the library window shows it"
library 18 lib-before "AXButton title=$NAME [0-9]"
ADDED=0; remove_folder
# The library hears folders://changed: its sidebar must drop the folder without being focused.
for _ in $(seq 1 10); do dump lib-after; grep -q "AXButton title=$NAME [0-9]" "$EV/fixtures-lib-after-ax.txt" || break; sleep 0.5; done
grep -q "AXButton title=$NAME [0-9]" "$EV/fixtures-lib-after-ax.txt" && fail "the library sidebar still lists $NAME after removal"
log "  the library sidebar dropped it"
log "PASS: fixtures add/index/search/chip/copy/open/reveal/nomatch/export/$ASKED/remove"
