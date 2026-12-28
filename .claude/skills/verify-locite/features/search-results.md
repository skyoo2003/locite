# Search results and citations

The user types a query in the quick-search popup (or the main window's toolbar search) and gets results from their indexed folders. Each card shows an icon, the file name, the folder label (or "Referenced in {place}" for a hit reached through a reference), the modified date, and a highlighted snippet. Operators such as `ext:txt` turn into editable filter chips. From a result the user can open it in Locite's viewer (or the default app), reveal it in Finder, copy a citation, or preview it. In Ask mode the popup answers with cited sentences, or says the documents do not support an answer.

## Sub-features

- `search-query` shows ranked results and filter chips. In the popup a typed operator becomes an editable chip once a space follows it. In the library it stays as text, and its chip above the results can only be removed. A notice ("Still indexing N files. Results may be incomplete.") shows while indexing runs, and counts pages ("Still reading scans, N pages left. Results may be incomplete.") once only scanned pages are left. "N scanned pages could not be read. Results may be incomplete." stays up after indexing ends. The reranker reorders the list after the first results without moving the selection.
- `search-open-source` (Enter) hides the popup and opens the hit with the method chosen in Settings > General > "Open results in". The default is the in-app viewer in the main window ("File contents", passage highlighted). Option+Enter opens it the other way (the default app).
- `search-reveal` (Cmd+Enter) selects the file in Finder. The popup does not hide itself, but Finder takes focus, and the popup hides on blur.
- `search-copy-citation` (Cmd+C with no text selected in the input) copies `[file, p.N] "excerpt…"`, or `[file, section] "excerpt…"` or `[file] "excerpt…"` when there is no page. `p.A–B` appears only for a context copy from the preview. Detected personal data shows a preview first while "Warn before copying sensitive details" is on. With the preview pane (→) open, Cmd+C first asks how much to copy. Shift+Cmd+C always masks personal data.
- `search-no-results` shows "No matching passages in your folders.", plus "Try again without a filter: …" (popup) or a "Clear All" button (library) when chips are set.
- `search-ask` (Tab, a question, Return) answers with cited sentences and `[n] file` citation buttons. Without evidence it shows "Not found in the provided local documents" (「제공된 로컬 문서에서 확인되지 않음」), plus "The closest results are too far from the question to answer from them." when evidence is insufficient. Weak evidence shows a "Summarize Anyway" banner instead. With no answer model the popup says "Answers need the answer model…".
- `search-related` shows "Related documents" in the main window's search detail pane, each with its reason: "Referenced in …", "Same folder", "Shared keywords: …", or "Similar content".
- `library-export`: in the library's Search page, Cmd+X marks the selected hit ("Marked for export"), and "Export {count}…" (Shift+Cmd+E) saves the marked excerpts as Markdown after a warning that the file is not encrypted.
- `library-ask`: the library's Ask page (sidebar "Ask", Cmd+2) answers with citations and takes follow-up questions. A follow-up is rewritten into a standalone query, and the filters and quoted phrases the user typed carry over unchanged ("Searched for: folder:… …").
- Removing a folder in Settings updates every open window. The library sidebar drops it at once.

## How to get to it (user POV)

- Register a folder with the main toolbar's "Add Folder…" button, the popup's `/` palette "Add Folder…", or Settings > Folders & Indexing > Add Folder…. Wait for Settings to say "Up to date.", then press the shortcut and type.

## Driving it with System Events + AX

Preconditions: `doctor.sh` prints `doctor: ok` with no `session` line, and the UI is English. A `lvf7731` left by a killed run is removed by the preflight. The Ask steps need an installed answer model.

- **Whole journey.** Run `$S/journey-fixtures.sh`. Expect exit 0 and a last line of `PASS: fixtures add/index/search/chip/copy/open/reveal/nomatch/export/ask/followup/notfound/compare-stop/remove`. It takes several minutes, most of it indexing and the answers. Evidence: `fixtures.txt`, `fixtures-*-ax.txt`, the exported `.md`, and PNGs in the run dir. Without an answer model it logs `UNREACHABLE: no answer model installed`, skips the Ask steps, and passes as `.../export/ask UNREACHABLE/remove`.
- **Fixed expectations** (all queries scoped with `folder:lvf7731`):

| Case | Input | Expected |
| --- | --- | --- |
| txt hit | `folder:lvf7731 ` (chip) + `48151623` | chips `Edit filter Folder: lvf7731` and `Remove filter folder:lvf7731`, status `“folder:lvf7731 48151623”: N results`, top hit `notice .txt` |
| txt citation | Cmd+C on the top hit | `[notice.txt] "Locite verification fixture. This file is synthetic and holds no real data. Harbor gate code 48151623 opens the north storage room at the Lumen Bay depot."` |
| open | Enter | popup hidden, main shows `AXHeading title=notice.txt` and "File contents" |
| PDF citation | `31415926`, Cmd+C | top hit `report .pdf`, `[report.pdf, p.2] "Sample batch 31415926 was stored at minus 18 degrees Celsius in freezer K7."` |
| reveal | Cmd+Enter | Finder frontmost, selection `report.pdf` in window `lvf7731` |
| no match | `folder:nomatch ` + `20261122` | "No matching passages in your folders." and "Try again without a filter: Folder: nomatch." |
| export | library: `folder:lvf7731 31415926`, Cmd+X, Shift+Cmd+E, save to the run dir | Markdown, apart from its `Created` line: `# folder:lvf7731 31415926`, `## [1] Document A, p.2`, the p.2 sentence as a quote, and the chunk's SHA-256 |
| answer | Ask: `folder:lvf7731 What does gate code 48151623 open?` | a `[n] notice.txt` citation button and no "Not found". The wording is the model's, so the journey does not match it |
| library answer, follow-up | library Ask: the same question, then `folder:lvf7731 Which room is that?` | a `[n] notice.txt` citation, then `Searched for: folder:lvf7731 …` |
| remove | Settings: Remove `lvf7731` while the library is open | the library sidebar no longer lists `lvf7731` |
| streamed answer | Ask: `folder:lvf7731 What are the hours, truck limit, forklift inspection day, and visitor rules of depot 27182818?` | "Checking sources…" shows before the answer settles; the dimmed sentence is on screen but not in the AX tree (`aria-hidden`), then the settled answer cites `[n] depot.txt` |
| not found | Ask: `folder:lvf7731 Which planet did probe 99887766 land on?` | "Not found in the provided local documents" |

- **Adding the folder.** The journey opens the picker from the `/` palette, types `/` to open Go to Folder, types the path, and presses Open only after the panel shows `AXPopUpButton title=Where: value=lvf7731`. Otherwise it cancels: Open on any other folder registers that folder in the user's library.
- **Saving the export.** In the save panel, Shift+Cmd+G (`key code 5`) opens Go to Folder. The journey saves only after `AXPopUpButton title=Where:` shows the run dir, so nothing lands outside `.verify/`.
- **Someone using the Mac.** The run waits until the keyboard and mouse have been idle for 2s before each key, and logs `waiting for the keyboard and mouse to be idle`. If focus is taken, the run logs `INTERRUPTED: …` and starts over (`run N was interrupted …; starting over`), up to three runs.
- **Status line.** `“query”: N results` stays unless the reranker changes the visible order. Then the same live region says `Results updated. The selected result is the same.`, so a wait accepts either.
- **Selection.** Before Cmd+C or Enter, the journey waits until two AX dumps of the list agree, then presses Up three times, so the top hit is the selected one.

## Gotchas

- The UI follows the system language. Launch with `-- -AppleLanguages '(en)'`.
- With the Korean input source, typed letters arrive late or stick, and `keystroke "c" using command down` copies nothing. Paste words and send Cmd+C as `key code 8 using command down`.
- A pasted operator stays text and still filters. Only a typed space after it makes a chip, which is why the journey pastes the operator and then sends `key code 49`.
- Cmd+X toggles the mark. A changed or cleared query drops every mark, and the same query pasted again keeps them, so mark only a hit that is not marked yet. After Cmd+F the query text is selected, and Cmd+X cuts it: press Right first.
- Ask mode survives a hide by blur (reveal, opening Settings). Escape, Tab, and opening a hit leave it. Check the placeholder ("Search your folders" or "Ask about your documents") before you press Enter.
- Indexing a new folder takes a minute or more on a debug build when other folders have work queued. Wait for "Up to date." in Settings > Folders & Indexing. While scanned pages of any folder wait or have failed, that line shows the scans instead ("Reading scans, N pages left.", "N scanned pages could not be read."), and the journey's step 2 times out after 10 minutes even though `lvf7731` is done. Searching too early shows the "Still indexing" notice and no hits.
- The query must never appear in the log (rule 5). The journey greps the new log lines for every probe and fixture name.
- Searches without `folder:lvf7731` show the user's real file names and text. Those stay in `.verify/`.
- Closing the library only hides it, so its query, results, and marks stay until the query changes, across folder removal. A second `journey-fixtures.sh` run in the same instance pastes the same query and can export an old mark (step 6 fails with `report.pdf` p.1). Relaunch between runs.
