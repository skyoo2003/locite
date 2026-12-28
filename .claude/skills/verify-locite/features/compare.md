# Compare

The library's Compare page shows what 2 to 5 documents each say about one question, one column a document, with cited excerpts, short AI summaries, how they differ, and possible conflicts. A running compare is stopped with Stop or Escape, and the answer model is then free for the next question.

## Sub-features

- `compare-empty` shows "Compare documents side by side" until a question is run.
- `compare-run` shows "Comparing…" and a Stop button, then "Found in N of M documents.", a column per document, "Copy All Citations", and "Export…" (Shift+Cmd+E). With no documents it says "Found in 0 of 0 documents."
- `compare-stop`: Stop, or Escape wherever the focus is on the page, ends the run with "The comparison was stopped. Press Compare to run it again." and keeps the question. With nothing running, Escape in the field clears the question.
- `compare-background`: opening another library page keeps the compare running, and Escape there does not stop it. A new question stops it (ADR-123, ADR-130).
- `compare-weak` offers "Summarize Anyway" when some documents only partly match.

## How to get to it (user POV)

- The library sidebar's Compare, or Cmd+3. Type a question and press Compare.
- The popup: mark 2 to 5 results with Cmd+X or Cmd-click, then Shift+Return or "Compare {count}". Or the `/` palette's "Compare View" and `/compare <question>`.

## Driving it with System Events + AX

Preconditions: `doctor.sh` prints `doctor: ok`, the UI is English, and the library window is open. `P=$(cat .verify/current/pid)`.

- **Empty page.** `osascript -l JavaScript $S/press.js "$P" AXButton Compare`. `ax.js` shows `AXHeading title=Compare` and "Compare documents side by side".
- **Type and run.** `press.js "$P" AXTextField "Question to compare on"`, then `key.js "$P" 1080 digits 20261122` (use the library's width from `windows.js`) and `key.js "$P" 1080 36`. With no folder registered it settles at once on "Found in 0 of 0 documents."
- **Stop, then ask.** Step 9b of `$S/journey-fixtures.sh` (normal terminal, answer model installed) runs `folder:lvf7731 What are the hours, truck limit, …` on this page and waits for "Comparing…". It stops the run with Escape, runs it again with Return, and stops it with the Stop button. Each time it expects "The comparison was stopped" with the question kept. Then it asks on the Ask page at once and expects an answer that cites `notice.txt`. Evidence: `fixtures-compare-*-ax.txt` and `fixtures-compare-stopped.png`. The stop lands within a second of the start, so it probably hits the searches, before the answer model writes. Not covered: a stop while the model writes, a finished compare, Escape on another page, and Escape in full screen.

## Gotchas

- `press.js … AXButton Compare` presses the first match, the sidebar item. Run a question with Return, not the page's own Compare button.
- A compare of the three small fixtures is short. If it ends before the stop, step 9b fails with "no running compare to stop" or "the compare did not stop": check the dump for "Found in" before you suspect the app.
- An open sheet (for example Keyboard Shortcuts) hides the page from the AX tree and takes Escape first.
