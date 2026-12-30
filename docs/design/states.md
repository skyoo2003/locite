# State catalog

Every screen and the states DESIGN.md asks each one to design: loading, empty, no results, partial, error, blocked by Air-Gap, and model missing. Each row gives what the user sees, the i18n key that holds the copy (`src/lib/i18n.ts`), and the harness state that renders it. Copy follows [voice.md](voice.md).

Screenshots are at `out/ui-snapshots/{screen}/{state}-{light|dark}-{en|ko}.png`. To rebuild them, run `pnpm ui:snap` (or `pnpm ui:snap main/first-` for one prefix). A dash in the harness column means the state has no screenshot. The reason is in the row.

"N/A" means the screen has no such state. The row says why.

## Quick search

| State | What the user sees | Copy | Harness |
|---|---|---|---|
| Loading | Skeleton rows after 150ms. Nothing before that. | — | `quick-search/loading` |
| Empty | Two tips, never past queries. | `quick.tipType`, `quick.tipKeys` | `quick-search/empty` |
| Ask, before a question | Tab switches to the chat at once, with or without text in the field: the header, a line on how to ask, and the input bar. | `ask.hint` | `quick-search/ask-empty`, `quick-search/ask` |
| No results | Neutral line. With filters, a hint to drop one. | `search.noResults`, `quick.removeFilter` | `quick-search/no-results`, `quick-search/filters-no-results` |
| Reordered | The same list in the deeper order, with the selected hit still selected (DESIGN.md, "Results that reorder"). Nothing else on screen changes. VoiceOver reads the line. | `search.reordered` | — (looks like `quick-search/results`) |
| Referenced | After a question, a passage that a higher hit names (an article, annex, table, defined term, or another file) follows that hit among the cards. Its location line reads "p.3 · Referenced in p.12" in place of the folder, with the citing file's name when the citing passage is in another file. Answer chips show the same text. Results as you type never follow references. | `reference.from` | — (no fixture hit carries a reference yet) |
| Partial | Results, and "Indexing N files" in the footer. | `quick.indexing` | `quick-search/partial-indexing` |
| Partial, scans left | Results under "Still reading scans, N pages left.", and "N scan pages left" in the footer. | `search.scans`, `footer.scans` | `quick-search/partial-scans` |
| Error | Error banner. Typing again retries. | `search.failed` | `quick-search/error` |
| Error: source moved | Banner. The hit leaves the results. | `search.sourceNotFound` | `quick-search/source-missing` |
| Blocked by Air-Gap | No model and Air-Gap on. The line says to import the file instead, with ↵ to Settings › Models. | `quick.modelMissingAirGap`, `quick.openModels` | `quick-search/airgap-blocked` |
| Model missing | Line with ↵ to Settings › Models. | `search.modelMissing`, `quick.openModels` | `quick-search/model-missing` |
| Keyword matches only | No search model: the hits, under a line that says so, with **Open Settings › Models**. In Ask, the model-missing line shows instead and nothing is sent. | `search.keywordOnly`, `search.modelMissing` | `quick-search/keyword-only`, `quick-search/ask-keyword-only` |
| Copy preview | ⌘C on a hit or answer with sensitive details: the text with each detail marked, a count by kind, one Mask checkbox per kind, ↵ to copy and Esc to cancel. The field keeps focus. ⇧⌘C copies masked with no preview. | `pii.summary`, `pii.kind.*`, `pii.mask`, `pii.count` | — |

## Main window

### Search

| State | What the user sees | Copy | Harness |
|---|---|---|---|
| Loading | Skeleton rows after 150ms. | — | `main/loading` |
| Empty, no folders | "Add a folder to search", the promise that nothing leaves the Mac, and **Add Folder…**. | `search.firstRun`, `search.firstRunNote` | `main/first-run` |
| Empty, first indexing, model not loaded | "Indexing your documents", what to do if the search model is missing, and **Open Settings › Models**. | `first.title`, `first.phase.model` | `main/first-indexing-model` |
| Empty, first indexing | Progress bar, "N of M documents", the phase, and the time left. | `first.counts`, `first.phase.reading`, `first.eta.*` | `main/first-indexing` |
| Partial, first indexing | As above, plus "You can already search". | `first.canSearch` | `main/first-indexing-partial` |
| Partial, first indexing, scans left | Every file is in. "Reading scans, N pages left.", the time left, and "You can already search", with no bar. Paused: no time left. | `folders.progress.scans`, `folders.progress.scansPaused`, `first.canSearch` | `main/first-indexing-scans` |
| First indexing finished | Toast: "Indexing finished. N documents are ready to search." | `first.done`, `first.doneBody` | `main/first-indexing-done` |
| Empty | Search hint with the filter syntax. | `search.placeholder`, `search.hint` | `main/search-empty` |
| Empty, with favorites | The hint, then "Favorites": every favorite, newest first, with its folder and a filled star that removes it. Removing one with the keyboard moves focus to the next star, and after the last one to the search field. It stands above "Recently opened". With none, or when they cannot be read, nothing shows. | `favorites.title`, `favorites.row` | `main/search-favorites`, `main/search-favorites-recent` |
| Favorite, on and off | A "Favorite" toggle after Copy Citation, and in the viewer's header. The star is filled when on, and VoiceOver reads the pressed state. | `favorites.toggle` | `main/search-favorite-on`, `main/search-results`, `main/viewer-text` |
| Favorite not saved | A banner above the page says so. The star and the list stay as they were. | `favorites.saveFailed` | — |
| Empty, documents opened before | The hint, then "Recently opened": up to 8 documents with the folder, when each was opened, and whether its content changed since. A line says the list is kept only on this Mac, with **Open Settings › Privacy**. If the list cannot be read, only the hint shows. | `recent.*` | `main/search-recent` |
| Empty, a recent document is gone | A line under the list says the file was moved or deleted. | `search.sourceNotFound` | — (same component as Related documents) |
| Empty, with similar documents | Last on the page, "Similar documents": up to 6 documents that are in neither list above, each with the opened document or favorite it is similar to and why. A document that is only named in the other one says "Referenced in {file}" instead. A row opens with the shared keywords marked. It loads after the other lists and moves nothing above it. With none, or when they cannot be read, nothing shows. | `suggested.*`, `related.*`, `reference.from` | `main/search-similar`, `main/search-similar-favorites` |
| No results | Neutral empty state. With filters, **Clear All**. | `search.noResults`, `search.clearFilters` | `main/search-no-results` |
| Opened before | With search history on and a search repeated: "Opened before from this search", up to 3 documents on one line each, above the results or the no-results state. It arrives with the results and never changes their order, selection, or keys. When there are none, or they cannot be read, nothing shows. Quick search never shows it, because it floats over other apps. | `opened.title`, `recent.opened`, `recent.changed` | `main/search-opened-before`, `main/search-no-results-opened-before` |
| Reordered | The same list in the deeper order, with the selected hit still selected (DESIGN.md, "Results that reorder"). Nothing else on screen changes. VoiceOver reads the line. | `search.reordered` | — (looks like `main/search-results`) |
| Referenced | N/A. The list is search as you type, which never follows references. Quick search's Ask and Compare do. | — | — |
| Versions | A row with other versions of its file shows how many, and "Newer" when one of them was modified later. Shown with →, that one is marked "Last modified". A missing or equal date marks none. Only versions among the results are compared, so a newer file that the search did not find is not mentioned. | `search.versions`, `search.newer`, `search.newerVersion`, `search.newestVersion` | `main/search-versions` |
| Partial | Results under an info banner: "Still indexing N files." Once only scanned pages are left, "Still reading scans, N pages left." | `search.indexing`, `search.scans` | `main/search-partial-indexing` |
| Error | Error banner over the list. | `search.failed`, `search.sourceNotFound`, `search.clipboardFailed` | — (same component as quick search's `error`) |
| Blocked by Air-Gap | N/A. Search never uses the network. Air-Gap blocks only downloads and update checks. | — | — |
| Model missing | Banner after a query. | `search.modelMissing` | `main/search-model-missing` |
| Keyword matches only | No search model: the hits, under a line that says so. | `search.keywordOnly` | `main/search-keyword-only` |
| Copy preview | As quick search's, in a popover on the detail's **Copy Citation** button. | `pii.summary`, `pii.kind.*`, `pii.mask`, `pii.count` | — |

The first-indexing states show only for a library with no indexed documents when the window first read it. A later rescan never brings them back. `src/lib/firstIndex.ts` holds the rule. The time left appears after 3 files and 5 seconds, measured from when indexing was first seen.

### Folder page

| State | What the user sees | Copy | Harness |
|---|---|---|---|
| Loading | The sidebar has the folder before the page opens. Failed files fill in when `list_failed_documents` answers. | — | `main/folder` |
| Empty | "No files failed in this folder." | `folder.noFailed` | `main/folder-paused` |
| No results | N/A. The page has no query. | — | — |
| Partial | The sidebar footer shows the progress. Counts update on each progress event. | `footer.indexing` | `main/indexing` |
| Error | Banner when a pause, a resume, or a retry fails, or when the failed list cannot be read. | `error.generic`, `folders.errorListFailed` | — |
| Failed file: password-protected PDF or Word file | Reason, and "Remove the password in the app that opens the file, such as Preview or Word, and save it." | `folders.reason.encrypted`, `folders.reasonHelp.encrypted` | `main/folder-failed-reasons` |
| Failed file: old Word file named `.docx` | Reason, and "Open it in Word and save it as .docx." | `folders.reason.old_format`, `folders.reasonHelp.old_format` | `main/folder-failed-reasons` |
| Failed file: too large | "Files over 200 MB are skipped. Split it into smaller files." | `folders.reason.too_large`, `folders.reasonHelp.too_large` | `main/folder-failed-reasons` |
| Files not read | "N not read" on the folder row opens a sheet grouped by reason; cloud-only says Locite never downloads files. | `folders.notRead`, `folders.skip.*`, `folders.skipHelp.*` | `settings/folders-skips` |
| Failed file: text in a scan not read | "The scan may be blurry or rotated. Scan it again, then retry." | `folders.reason.ocr_failed`, `folders.reasonHelp.ocr_failed` | `main/folder-failed-reasons` |
| Failed file: reading stopped or took too long | "Reading stopped partway." or "Reading took too long.", then "It is read again when the file changes, or on retry." | `folders.reason.crashed`, `folders.reason.timed_out`, `folders.reasonHelp.crashed`, `folders.reasonHelp.timed_out` | `main/folder-failed-reasons` |
| Failed file: damaged, unreadable, unparsed, not added | Reason and next step for each. | `folders.reason.*`, `folders.reasonHelp.*` | `main/folder-failed-reasons` |
| Folder unavailable (external drive) | Status line: "Cannot be reached. If it is on an external drive, connect the drive." The sidebar icon changes shape. When the drive returns, the watcher rescans it. | `folder.statusUnavailable`, `nav.folderUnavailable` | `main/folder-unavailable` |
| Folder paused | "Paused, left out of search." **Search in This Folder** is off. | `folder.statusPaused` | `main/folder-paused` |
| Folder removed elsewhere | "This folder is no longer in the index." | `folder.gone` | — (needs a removal in Settings while the page is open) |
| Blocked by Air-Gap | N/A. Indexing never uses the network. | — | — |
| Model missing | The footer says "Waiting for the search model". The folder still lists its files. | `footer.waiting` | `main/first-indexing-model` |

### Ask

A chat of questions and cited answers (ADR-076). The input bar stays at the bottom, and **New Chat** sits in the header.

| State | What the user sees | Copy | Harness |
|---|---|---|---|
| Empty, no folders | "Add a folder to ask about its documents", the promise that nothing leaves the Mac, and **Add Folder…**. | `ask.noFolders`, `search.firstRunNote` | `main/ask-no-folders` |
| Empty, before a question | What answers come from and how follow-ups work. | `ask.emptyTitle`, `ask.emptyBody` | `main/ask` |
| Loading | The question, then the AI label, **Stop**, and the typing dots. Stop puts the question back in the field. | `ask.answering`, `ask.stop` | `main/ask-running` |
| Checking | Sentences that passed the citation check, dimmed with their source chips, and "Checking sources…". Screen readers wait for the checked answer (ADR-086). | `ask.checking` | `main/ask-streaming` |
| Answered | Each sentence with a source chip per citation, as quick search shows it. A chip opens the source in the viewer. If the checks removed shown sentences, a note under the answer (or the not-found message) says how many. When a cited file has a more recently modified version among the results, a line under the answer links to it. When another version of a cited file states a value of the answer differently, a line shows both values and links to that version (ADR-117). | `answer.aiLabel`, `answer.withdrawn`, `answer.newerVersion`, `answer.versionValue` | `main/ask-answer` |
| Follow-up answered | "Searched for: …" with the rewritten query, then the answer. | `ask.searched` | `main/ask-follow-up` |
| Partial (weak evidence) | Warning banner and **Summarize Anyway**, which asks the same question again. | `ask.weak`, `ask.summarizeAnyway` | `main/ask-weak` |
| No results | The fixed not-found message in the answer bubble, never styled as an error. | `answer.notFound`, `ask.insufficient` | `main/ask-not-found` |
| Error | Error banner. The next question asks again. | `ask.error` | `main/ask-error` |
| Blocked by Air-Gap | No answer model and Air-Gap on: import the model file, with **Open Settings › Models**. | `ask.llmMissingAirGap`, `quick.openModels` | `main/ask-airgap-blocked` |
| Model missing (answer) | Banner with **Open Settings › Models**. | `ask.llmMissing`, `quick.openModels` | `main/ask-llm-missing` |
| Model missing (search) | Banner with **Open Settings › Models**. With Air-Gap on, it says to import the file. | `search.modelMissing`, `quick.modelMissingAirGap` | `main/ask-model-missing` |
| Partial (indexing) | An info banner under the page header while files are still to index, or scanned pages still to read. | `search.indexing`, `search.scans` | `main/ask-partial-indexing` |
| Session ended | Info banner under the last turn: idle for 30 minutes, or 10 questions. The next question starts a new chat. Closing the window, Cmd+Q, and a screen lock start over with the empty state. | `ask.ended`, `ask.endedCap` | `main/ask-ended` |

### Compare, Changes

Compare and Changes shipped in 0.1.4. Their harness states are `main/compare-empty`, `main/compare-running`, `main/compare-stopped`, `main/compare`, `main/compare-conflicts`, `main/compare-export`, `main/compare-not-found`, and `main/changes`.

| State | What the user sees | Copy | Harness |
|---|---|---|---|
| Loading (Compare) | "Comparing…" and **Stop** above the loading columns. Esc stops it too, and keeps the question. Both move the focus to the question. On another page Esc does not stop it (ADR-130). Another page can be opened meanwhile, and the result is there on return. | `compare.running`, `ask.stop` | `main/compare-running` |
| Stopped (Compare) | A neutral note, never an error, that says to press **Compare** to run it again. The question and its documents are kept. It shows after Stop or Esc, after a newer question in any window, and after the window was closed (ADR-123). | `compare.stopped` | `main/compare-stopped` |
| Referenced | A passage a column's hit names in the same document is cited like any other. Its chip adds "Referenced in p.12" after the place. A column never gets a passage from another document. | `reference.from` | — (no fixture hit carries a reference yet) |

### Related documents

| State | What the user sees | Copy | Harness |
|---|---|---|---|
| Referenced | A document the selected one names by file is listed, even before its own profile exists. Its reason starts with "Referenced in {file}", the selected document's name. | `reference.from`, `related.*` | — (no fixture hit carries a reference yet) |

### Sidebar footer and whole window

| State | What the user sees | Copy | Harness |
|---|---|---|---|
| Loading | Toolbar and sidebar with no folders, and nothing in the content area. | — | `main/loading` |
| No folders | "No folders yet", with an empty ring that does not spin. | `footer.noFolders` | `main/first-run` |
| Waiting | "Waiting for the search model", with a spinning ring. | `footer.waiting` | `main/first-indexing-model` |
| Indexing | Ring and "Indexing N/M". The popover adds the schedule. | `footer.indexing`, `schedule.*` | `main/indexing` |
| Reading scans | Every file is in, and pages still wait for OCR. Spinning ring and "N scan pages left". The popover says "Reading scans, N pages left." | `footer.scans`, `folders.progress.scans` | `main/reading-scans` |
| Scans not read | Only pages that failed every retry are left. Empty ring and "N scan pages not read". The popover has **Try Again**. Results show "N scanned pages could not be read." | `footer.scansFailed`, `folders.progress.scansFailed`, `search.scansFailed`, `footer.retryScans` | `main/scans-failed` |
| Paused | "Paused N/M", or "Paused, N pages left" with an empty ring once only scanned pages are left. | `footer.paused`, `footer.scansPaused`, `folders.progress.scansPaused` | `main/indexing-paused` |
| Error | The folder list did not load. An error banner shows **Try Again**, which reads folders, settings, and the index status again. | `folders.listFailed`, `error.retry` | `main/backend-error` |
| Adding a folder failed | Error banner near the top of the content. | `folders.error.*` | `main/add-folder-error` |
| Broad folder added | Info banner: "This is a large folder… You can search while it runs." | `folders.broadPath` | `main/add-folder-broad-path` |
| Air-Gap off | Amber shield in the toolbar. | `airgap.off` | `main/airgap-off` |
| Sponsor milestone | A quiet gray inline banner at the top of the content. It shows in one session only and closes with ×. | `banner.text`, `banner.open` | `main/sponsor-banner` |

## Settings window

| Pane | State | What the user sees | Copy | Harness |
|---|---|---|---|---|
| All | Loading | Controls render disabled until their command answers. | — | `settings/loading` |
| All | Error | Each group says what it could not read. | `folders.listFailed`, `models.listFailed`, `security.readFailed`, `shortcut.readFailed` | `settings/backend-error` |
| General | Update available | "Version N is available." and **Install and Restart**. | `update.available`, `update.install` | `settings/general-update-available` |
| General | Update error | What failed and to try later. Signature failures say nothing was installed. | `update.error.*` | `settings/general-update-error` |
| General | Blocked by Air-Gap | **Check for Updates** is off, with "Air-Gap is on, so update checks are off." | `update.airGapOnNote` | `settings/general` |
| General | Delete all indexes | A destructive alert that lists what goes and what stays. | `delete.*` | `settings/general-delete-confirm` |
| General | Export failed | Inline status under the button. | `diag.failed` | `settings/general-export-failed` |
| Folders & Indexing | Empty | "No folders yet. Add one to start indexing." | `folders.empty` | `settings/folders-first-run` |
| Folders & Indexing | Failed files | Each file, its reason, what to do, and **Retry**. | `folders.reason.*`, `folders.reasonHelp.*` | `settings/folders-errors` |
| Folders & Indexing | Unavailable folder | "(unavailable)" after the counts. | `folders.unavailable` | `settings/folders` |
| Folders & Indexing | Errors | Overlap, missing, unreadable, invalid hours. | `folders.error.*` | `settings/folders-add-error` |
| Folders & Indexing | Partial | The schedule line says what runs and why. | `schedule.*` | `settings/folders-schedule` |
| Folders & Indexing | Model missing | "Indexing starts once the search model loads." | `folders.progress.waiting` | `settings/folders-first-run` |
| Models | Model missing | The first-run group: size, two ways to install, and the file list for a manual import. | `models.firstRun.*` | `settings/models-first-run` |
| Models | Blocked by Air-Gap | The primary button reads "Turn off Air-Gap for this download". Air-Gap turns back on when the download ends. | `models.firstRun.downloadAirGap`, `models.firstRun.airGapNote`, `models.airGapOnNote` | `settings/models-first-run` |
| Models | Downloading | Progress bar, percent, and **Cancel**. | `models.downloading` | `settings/models-downloading` |
| Models | Integrity check failed | "The file did not pass its integrity check, so it was not installed." | `models.error.hashMismatch` | `settings/models-hash-mismatch` |
| Models | Other errors | Not in the catalog, cancelled, download stopped. | `models.error.*` | — |
| Privacy | On, off | Switch and what each state allows. | `security.airGapOn`, `security.airGapOff` | `settings/privacy`, `settings/privacy-airgap-off` |
| Privacy | Opened documents | The switch, a note on what is kept, what it is used for, and that turning it off deletes it, and **Clear History**, which clears the searches too and is off while both switches are. | `history.label`, `history.note`, `history.clear` | `settings/privacy` |
| Privacy | Searches | A switch, off by default. Its note says that the search text itself is kept, where, for how long, and only for searches a document was opened from, and that turning it off deletes it. | `history.queryLabel`, `history.queryNote` | `settings/privacy`, `settings/privacy-search-history` |
| Privacy | History cleared | "History cleared." beside the button, or a banner when it failed. | `history.cleared`, `history.clearFailed` | — |
| Shortcuts | Conflict | "{keys} is in use by another app…" | `shortcut.unregistered` | `settings/shortcuts-conflict` |
| Appearance | — | No waiting or error state beyond the shared ones. | — | `settings/appearance` |
| Sponsor | Blocked by Air-Gap | A QR code and the address instead of opening the browser. | `sponsor.qrHint` | `settings/sponsor-qr` |
| About | Error | "Could not read this text." under a disclosure. | `about.readFailed` | — |

## Onboarding window

It opens at launch on a fresh install, until it is done. **Help › Getting Started…** reopens it. Each step has **Skip**, and each move saves the step in Rust (`set_onboarding`). Closing the window counts as done and shows the library. ADR-030 has the contract.

| Step | State | What the user sees | Copy | Harness |
|---|---|---|---|---|
| Welcome | Default | What the app does, "Nothing leaves your Mac.", and **How to Verify This**. | `onb.welcome.*` | `onboarding/welcome` |
| Add a folder | Empty | A drop zone and **Choose Folder…**. | `onb.folder.body`, `onb.folder.drop` | `onboarding/folder` |
| Add a folder | Drag over | The zone turns accent: "Release to add this folder". | `onb.folder.dropActive` | `onboarding/folder-drop-hover` |
| Add a folder | Added | "Added Work." and the estimate: "About 4,210 files to index." | `onb.folder.added`, `onb.folder.files*` | `onboarding/folder-added` |
| Add a folder | Broad folder | A warning banner with the estimate. | `folders.broadPath`, `onb.folder.filesMany` | `onboarding/folder-broad` |
| Add a folder | Error | Overlap, missing, or unreadable, as in Settings. | `folders.error.*` | `onboarding/folder-drop-error` |
| Get the search model | Offer | The model's name, size, and license, then **Download (size)** and **Import from File…** side by side. | `onb.model.*` | `onboarding/model` |
| Get the search model | Blocked by Air-Gap | Download asks first: "Turn off Air-Gap for this download?" Cancel changes nothing. | `onb.model.confirm*` | `onboarding/model-confirm` |
| Get the search model | Downloading | A progress bar, the percentage, and **Cancel**. | `models.downloading` | `onboarding/model-downloading` |
| Get the search model | Installed | "The search model is installed." and "Air-Gap is on again." | `onb.model.installed`, `onb.model.airGapBack` | `onboarding/model-installed` |
| Get the search model | Imported | "The file passed its integrity check." and what was installed. | `onb.model.hashOk`, `models.installed` | `onboarding/model-imported` |
| Get the search model | Integrity check failed | The hash mismatch message. Nothing is installed. | `models.error.hashMismatch` | `onboarding/model-hash-mismatch` |
| Try it | Indexing | The shortcut with **Change…**, a search field, and "N of M documents indexed". | `onb.try.*` | `onboarding/try` |
| Try it | Scans left | Every file is in. "Reading scans, N pages left." stands in place of the document count. | `folders.progress.scans`, `folders.progress.scansPaused` | `onboarding/try-scans` |
| Try it | Results | Up to 5 passages from what is indexed so far. | — | `onboarding/try-results` |
| Try it | Model missing | "Search finds keywords only until the search model is installed. Go back a step to get it." | `onb.try.noModel` | `onboarding/try-no-model` |
| Try it | Shortcut in use | "No shortcut yet", with **Change…** to pick another. | `onb.try.noShortcut`, `shortcut.inUse` | `onboarding/try-shortcut-conflict` |

`src/windows/onboarding/OnboardingWindow.test.tsx` runs a fresh profile from launch to a first result through these steps alone, on the harness mock.
