# Search results and citations

The user types a query in the quick-search popup (or the main window's toolbar search) and gets results from their indexed folders. Each card shows an icon, the file name, the folder label, the modified date, and a highlighted snippet. Operators such as `ext:txt` turn into editable filter chips. From a result the user can open it in Locite's viewer (or the default app), reveal it in Finder, copy a citation, or preview it. In Ask mode the popup answers with cited sentences, or says the documents do not support an answer.

## Sub-features

- `search-query` shows ranked results and filter chips. A typed operator becomes a chip once a space follows it. A notice shows while indexing is still running.
- `search-open-source` (Enter) hides the popup and opens the hit with the method chosen in Settings > General > "Open results in". The default is the in-app viewer in the main window ("File contents", passage highlighted). Option+Enter opens it the other way (the default app).
- `search-reveal` (Cmd+Enter) selects the file in Finder. The popup stays open.
- `search-copy-citation` (Cmd+C with no text selected in the input) copies `[file, p.N] "excerpt…"`, or `[file, p.A–B]`, `[file, section]`, or `[file]` when there is no page. Detected personal data shows a preview first. With the preview pane (→) open, Cmd+C first asks how much to copy.
- `search-no-results` shows "No matching passages in your folders.", plus "Try again without a filter: …" when chips are set.
- `search-insufficient` (Ask mode: Tab, type a question, Return) shows "Not found in the provided local documents" (「제공된 로컬 문서에서 확인되지 않음」), with "The closest results are too far from the question to answer from them." when evidence is insufficient. It needs the answer model, or the popup says "Answers need the answer model…".
- `search-related` shows "Related documents" in the main window's search detail pane when another indexed document shares the folder or keywords.

## How to get to it (user POV)

- Register a folder with the main toolbar's "Add Folder…" button or Settings > Folders & Indexing > Add Folder…, wait for the sidebar footer to say "Up to date", then press the shortcut and type.

## Driving it with System Events + AX

Preconditions: `doctor.sh` prints `doctor: ok`, the UI is English, and some indexed file matches the probe. The registered folders are the user's real ones. Drive open, reveal, and copy only on a hit whose file is public text (for example a license notice), or on a synthetic folder the user agreed to register. Use a digit token such as `20261122`, since words trigger autocorrect.

- **Query and chip.** Type `ext:txt ` (with the trailing space), then `20261122`. `ax.swift` shows `AXButton title=Edit filter Extension: txt`, `AXButton title=Remove filter ext:txt`, and `AXComboBox … value=20261122`. Before any Cmd+C or Enter, poll until the status line `“ext:txt 20261122”: N results` is in the dump (`ax_until … ': [1-9][0-9]* results'`). A fixed sleep is not enough: right after a relaunch the first search shows skeleton cards for several seconds while the reranker loads, and keys sent then act on nothing. Cards sit in `AXList title=Results` as `AXStaticText title=<name> .<ext>` (with a space before the extension). Semantic matching returns nearby passages even when no file holds the digits.
- **Copy.** Save `pbpaste`, press Cmd+C, check that `pbpaste` matches `^\[<file>(, p\.[0-9–]+)?\] ".*"`, then restore the clipboard with `pbcopy`.
- **Open.** Press Enter. `windows.swift` shows `quick-search 0` and `main 1`, and the main window's AX dump has "File contents" and the file name. Close main with Cmd+W afterward.
- **Reveal.** Press Cmd+Enter. `lsappinfo front` is Finder, and `tell application "Finder" to get name of item 1 of (get selection)` is the file. Close that Finder window afterward.
- **Not found.** Press Tab, type `99887766`, and press Return. Within about 6s, `ax.swift` shows "Not found in the provided local documents".
- **No match.** Type `folder:nomatch ` and `20261122`. The dump shows "No matching passages in your folders." and "Try again without a filter: Folder: nomatch."

## Gotchas

- The UI follows the system language. Launch with `-- -AppleLanguages '(en)'`, or grep for values, not labels.
- macOS turns a typed `"` into `“` or `”`. The parser accepts both.
- The first `ax.swift` call after typing can come back empty. Poll again.
- The query must never appear in the log (rule 5). Grep the new log lines for the probe after every run.
- Results and screenshots show the user's real file names and text. They stay in `.verify/`.
