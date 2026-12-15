# Changelog

All notable changes to Locite are recorded here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Changed

- Before an answer or a Compare summary appears, Locite asks the answer model whether each sentence's cited passage says what the sentence says. Sentences the passage contradicts or does not state are left out, and if none are left you see "Not found in the provided local documents". More of the sentences you see now match their source, and a few questions that got a partial answer before now get none. An answer takes a few seconds longer to appear. Nothing leaves your Mac.

## [0.1.10] - 2026-12-15

### Changed

- English searches put the right passage first more often, most of all without a ranking model. Locite now weighs exact words and meaning to suit the language of your query. Korean, Japanese, and Chinese searches, and searches with a quoted phrase, keep their order.
- Without a ranking model, Locite now checks that the words of your question sit close together in one passage, or in its file name or heading, before it answers right away. Far fewer questions your documents don't answer get through. Most Chinese questions no longer ask you to choose Summarize Anyway, and some English and Japanese questions now do.
- With a ranking model, Locite now answers right away only when the model is more sure than not that a passage fits, or when the words of your question also sit close together. Fewer questions your documents don't answer get through. A few that they do answer now ask you to choose Summarize Anyway.
- Search results get more accurate about a second after you stop typing. With a ranking model installed, Locite shows results as fast as before, then compares your query with 30 passages instead of 5 and updates the order. The result you have selected stays selected, and a row you moved to stays where it is.
- macOS now remembers where the main and Settings windows were. After this update each opens once at its default size. A window that was full screen when you quit opens at its normal size.
- Export… saves the cited excerpts as a Markdown file. Personal data is still masked and file names still left out by default.
- Compare, Changes, the source viewer, and onboarding now have the rounded look that 0.1.9 brought to the rest of the app.
- In quick search, Tab switches to the question chat right away, even when the field is empty or no search model is installed.
- For contributors: the answer eval now checks what an answer says. It reports how many key facts the answers state, how many sentences cite a passage that holds the fact, and how often Locite refuses a question that the documents don't answer. The app itself does not change.

### Removed

- Encrypted `.locitepack` files. Locite no longer makes or opens them. To open one you already have, use the `age` command-line tool: `age -d evidence.locitepack | tar -xO items.json` ([format](https://github.com/skyoo2003/locite/blob/main/docs/locitepack-format.md)).

### Fixed

- Sidebar text stays readable when the theme in Settings differs from the macOS appearance. Window backgrounds now follow the theme you chose.

## [0.1.9] - 2026-12-12

### Changed

- A new look: rounded cards, soft shadows, and tinted selection instead of square corners and flat surfaces. Questions in quick search read as a chat, with your question, the cited answer, and a send button that does the same as Return. The quick-search preview starts with the file name and has Open, Show in Finder, and Copy Citation buttons.
- Answers start sooner. Locite now sends the answer model only the sentences of each passage that matter to your question, plus the sentences around them, instead of whole passages. Citations still open and highlight the same place in the file.
- A file you move or rename inside your folders keeps its place in the index. Locite no longer reads, OCRs, and embeds it again, and Changes lists it as renamed instead of deleted and added. A renamed file's passages are embedded again under its new name once indexing is idle.
- Settings > Folders no longer saves an exclude pattern that is not valid, such as one with an unclosed `{`. It says so and keeps the saved patterns. Before, such a line was saved and silently ignored.

### Fixed

- Japanese answers no longer lose a cited sentence only because it uses different particles or verb endings than the source.

## [0.1.8] - 2026-12-09

### Added

- Settings > Folders shows "N not read" for each folder. It opens a list of the skipped files grouped by reason: cloud-only, too large, unsupported, excluded, or part of a large machine-named set. A folder can opt out of the machine-named rule.

### Changed

- Locite never reads a cloud-only file (an iCloud file not on this Mac, or a Windows online-only file), so indexing no longer makes the system download it. A file that was indexed before it went cloud-only stays searchable.
- Folders with 300 or more machine-named files, such as datasets or build output, are skipped unless they look like photos or scans.

### Fixed

- When the library can't be opened, for example after going back from a newer version, Locite shows an alert that says why and that nothing was changed, instead of quitting with no message. The same applies when the Air-Gap setting can't be read.
- A PDF page with mirrored text no longer stops that file from being indexed.
- Files the folder watcher skips now count toward "N not read" right away, instead of after the next full scan.
## [0.1.7] - 2026-12-08

### Changed

- A new look: square corners, flat surfaces with thin borders instead of shadows, and bolder titles. The quick-search panel keeps the rounded corners of its window.
- Every switch in Settings now sits at the right edge of its row, at the same size, with slightly rounded corners so it reads as a switch. On Privacy & Air-Gap the switches used to sit next to their labels, and the reranker switch on Models was smaller than the rest.

## [0.1.6] - 2026-12-08

### Added

- In-app source viewer: opening a search result shows the source in the library window at the cited page, with the passage highlighted. It handles PDFs, images, DOCX, Markdown, and text. If the file changed since it was indexed, the viewer says so and opens the page without a highlight.
- Related documents: the library's detail pane lists up to 8 documents like the selected result, each with why ("Same folder · Shared keywords: indemnity, schedule"). Click one to open it. Documents indexed before this version are added in the background.

### Changed

- Return on a search result now opens the in-app viewer, and ⌥Return opens the file in its default app. Settings > General > **Open results in** picks which one Return uses. ⌘Return still shows the file in Finder.
- Scanned PDFs and images become searchable page by page as OCR reads them, instead of only after the last page. Files modified in the last 7 days and files with tables go first.
- OCR and ruled text PDFs now read two-column pages column by column, and each table row keeps its column headers (`header: value; header: value`).
- After the upgrade, every PDF and image is indexed once more in the background, so existing documents get the new layout and viewer highlights.

## [0.1.5] - 2026-12-06

### Added

- Export cited excerpts as an encrypted `.locitepack`: from Compare's **Export** button, from library search results you mark with ⌘X or ⌘-click (then ⇧⌘E), or with File > Export as .locitepack. A pack is sealed with a passphrase of 12 or more characters. Personal data is masked and file names are left out by default. Markdown export is offered too, with a warning that it is not encrypted.
- File > Open .locitepack… shows a pack read-only once you enter its passphrase. The pack stays in memory and never joins the library. Copying from it goes through the same personal-data check as citations.
- Evidence levels: questions and Compare rate their evidence Strong, Weak, or None. On Weak evidence the answer model runs only if you click **Summarize Anyway**, and each Compare column shows its level.
- Compare flags a possible conflict when documents give different numbers or units for the same thing. The badge opens both sources side by side. Automatic detection can miss a conflict or flag a false one.

### Changed

- Typed searches no longer wait on reranking. After 300 ms, or as soon as you type more, results show in their hybrid order. Questions and Compare still rerank in full.

### Security

- The copy check now catches local phone numbers with no area code, such as `555-0100` and `1234-5678`.

## [0.1.4] - 2026-12-06

### Added

- Changes in the library: see which documents are new, changed, renamed, or deleted in the past 7 or 30 days, in every folder or one. **Mark This Point…** saves a named snapshot to compare against later. A deleted document keeps no path or content, only that it was deleted. Search with `changed:7d` or `changed:<snapshot>` to keep only those documents.
- Compare in the library: see what 2 to 5 documents say about one question, one column a document, each with its modified date and its top passages as citations. In quick search, mark results with ⌘X or ⌘-click and press Shift+Return, or type `/compare <question>` to compare the top documents. With the answer model installed, each column gets a summary and the view notes how the documents differ. Every sentence cites a passage, like answers. **Copy All Citations** goes through the same check before copying.
- Revisions of one document (`report.docx`, `report (1).docx`, `report_final_v2.docx`) fold into one library result when their content is nearly the same.

### Security

- Copying a citation now checks and masks the section heading too, not only the excerpt. The file name and page stay as they are, so a masked copy still leads to its source.
- Answer results, which hold excerpts and relative paths, go only to the quick-search window instead of every window.
- A database error no longer quotes SQL or search terms in its message, which could reach the log.

## [0.1.3] - 2026-12-05

### Added

- Questions in quick search: press Tab, type a question, and press Return. A local model (Phi-4-mini-instruct, installed from Settings > Models) answers from the top results, and every sentence cites them. Uncited sentences are never shown, and a weak match answers "Not found in the provided local documents" without running the model.
- Filter chips in quick search: a typed operator such as `ext:pdf` becomes a chip once you type a space. Click a chip to change its value, or press Backspace at the start of the field to remove the last one. Typing `folder:`, `ext:`, `after:`, or `before:` suggests your folders, your file extensions with their counts, and date ranges such as "Past week".
- Commands in quick search: type `/` to add a folder, pause or resume indexing, turn Air-Gap on or open its settings, switch to Q&A, or open Compare. Press ⌘/ to see every quick-search key.
- More context in the preview: press → (or Space in the preview) to show up to three more passages on each side, with a line where the page changes. ⌘C on the preview asks whether to copy the passage alone or with the text around it.
- A check before every copy: if a citation or answer holds an email, phone number, card number, IBAN, account number, API key, token, private key, IP address, or national ID number, ⌘C shows them highlighted and masks them by default, with a switch for each kind. ⇧⌘C copies masked right away. Turn the warning off in Settings › Privacy.

### Changed

- Locite now declares macOS 11 as its minimum, the first version that runs on Apple Silicon. Releases were already Apple Silicon only.

## [0.1.2] - 2026-12-03

### Added

- Reranking: a local cross-encoder reorders the top 5 hybrid hits. Install mmarco-mMiniLMv2-L12-H384-v1 or bge-reranker-v2-m3 in Settings > Models, and turn it off with **Rank results**.
- Keyword search analyzes Korean, Japanese, and Chinese words with embedded dictionaries, and stems English words. File names weigh more than body text.
- Qwen3-Embedding-0.6B as an optional embedding model, cut to 384 dimensions. bge-small-en-v1.5 stays the default.

### Changed

- A new app icon: one page with a highlighted excerpt and a [1] badge, like the source chip on every result.
- Chunks are embedded with their file name and section path.
- Switching the embedding model deletes every stored vector, so old and new vectors never mix.
- The existing index is rebuilt once after updating, so keyword results may miss a document until it is reindexed.

## [0.1.1] - 2026-11-30

### Added

- Settings > Models marks the embedding model in use and can switch to another installed one. The app saves the choice and relaunches to reindex.

### Changed

- Model downloads, update checks, and update installs now work with Air-Gap ON. Each one lifts Air-Gap in memory only while it runs, and nothing is saved. Overlapping lifts end together.
- Cmd+Q closes every window and keeps the tray, indexing, and the shortcut running. The tray's Quit ends the app.
- Release pipeline: one approval signs both the app and the updater archive. A second approval, given after checking the draft DMG, publishes the release and opens the Homebrew cask pull request.

### Removed

- The self-reported "I sponsored" switch and its badge. It was never verified, and "Don't show again" already dismisses the milestone banner.

## [0.1.0] - 2026-11-30

### Added

- Encrypted storage: one SQLCipher database with FTS5 and sqlite-vec, keyed from the macOS Keychain.
- Air-Gap guard: all HTTP goes through one client, limited to model download and update check, each starting at one host (`huggingface.co`, `github.com`) and redirected only to that service's download host.
- Signed manual updates (Security panel): "Check for updates" reads the latest GitHub release's `latest.json`, and an update installs only if its minisign signature matches the app's key and the version it was signed for. Nothing checks on its own.
- Scoped file access: reads only inside registered folders, with `..` and symlink escapes rejected.
- Document ingestion: PDF and image parsing, OCR through macOS Vision, chunking, and SHA-256 change detection.
- Local embeddings (bge-small-en-v1.5 by default) and hybrid search (vector + keyword, fused by RRF).
- Folder scanner, index queue, and folder watcher with incremental reindexing.
- Index scheduler: indexing yields to search, slows on low battery, Low Power Mode, or heat, speeds up when you are away, and follows Pause, Run now, and allowed hours (Folders panel and tray).
- Model manager: a built-in catalog with pinned SHA-256s, resumable downloads that Air-Gap refuses or stops, and manual import for offline machines (Security panel).
- Release pipeline: tagged releases are built without secrets, then signed with the project's release certificate after maintainer approval (not notarized yet), and published as drafts with the source archive, an SBOM, third-party notices, SHA256SUMS, and build provenance attestations. Install with `brew install --cask skyoo2003/tap/locite`.
- Repository governance: GPL-3.0-or-later license, contribution guide with DCO, security policy, trademark policy, and CI checks for licenses, advisories, SPDX headers, DCO sign-off, and secrets.
- Offline install: each release carries `models-kit-X.Y.Z.zip` with the redistributable embedding models, their licenses, a manifest, and `SHA256SUMS`. **Import a model file or kit…** installs the whole kit after checking every file against the catalog's SHA-256 ([docs/offline-install.md](docs/offline-install.md)).
- About panel: copyright, no-warranty notice, the license (GPL-3.0-or-later) with its full text, the third-party notices, and the source link for the exact commit the app was built from. `THIRD_PARTY_NOTICES` is now in the repository and also covers the embedding models.
- Crash reports are saved locally in the log folder, without the panic message (only the code location and symbol names). **Export diagnostics…** saves a zip of the summary counts, logs, and crash reports. Nothing is sent.
- **Delete all indexes…** deletes the index database and its keychain key after listing exactly what goes and what stays, then restarts with an empty index.

### Fixed

- PDFs and images (PNG, JPEG) were never indexed, because the app registered only the text, Markdown, and DOCX parsers, and the folder watcher ignored the other file types.

[Unreleased]: https://github.com/skyoo2003/locite/compare/v0.1.10...HEAD
[0.1.10]: https://github.com/skyoo2003/locite/compare/v0.1.9...v0.1.10
[0.1.9]: https://github.com/skyoo2003/locite/compare/v0.1.8...v0.1.9
[0.1.8]: https://github.com/skyoo2003/locite/compare/v0.1.7...v0.1.8
[0.1.7]: https://github.com/skyoo2003/locite/compare/v0.1.6...v0.1.7
[0.1.6]: https://github.com/skyoo2003/locite/compare/v0.1.5...v0.1.6
[0.1.5]: https://github.com/skyoo2003/locite/compare/v0.1.4...v0.1.5
[0.1.4]: https://github.com/skyoo2003/locite/compare/v0.1.3...v0.1.4
[0.1.3]: https://github.com/skyoo2003/locite/compare/v0.1.2...v0.1.3
[0.1.2]: https://github.com/skyoo2003/locite/compare/v0.1.1...v0.1.2
[0.1.1]: https://github.com/skyoo2003/locite/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/skyoo2003/locite/releases/tag/v0.1.0
