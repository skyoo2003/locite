# Changelog

All notable changes to Locite are recorded here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/). Each entry is one sentence that ends with links to its pull requests or issues.

## [Unreleased]

### Added

- The viewer now shows the automatic numbers of lists and headings in Word files, such as "1.", "(a)", or "제1조", and leaves a number out when it cannot tell what Word would show ([#377](https://github.com/skyoo2003/locite/pull/377)).

### Changed

- A clause of a Word file with automatic numbers is now found by its number, such as "제3조", a reference like "제3조에 따른" now leads to it, and citations show the number with the heading, after your DOCX files are read again once in the background ([#378](https://github.com/skyoo2003/locite/pull/378), [#309](https://github.com/skyoo2003/locite/issues/309)).
- Text in the footnotes and endnotes of Word files is now searchable, and the viewer shows each note below the paragraph or table that refers to it, after your DOCX files are read again once in the background ([#379](https://github.com/skyoo2003/locite/pull/379), [#364](https://github.com/skyoo2003/locite/issues/364)).

### Fixed

- Scanned pages and images in Japanese or Chinese are now read in their own language on macOS 13 and later, and most text files in Shift_JIS, EUC-JP, GB18030, or Big5 are no longer indexed as garbled text, once Locite has read your PDFs, images, and garbled text files again in the background ([#384](https://github.com/skyoo2003/locite/pull/384)).
- Several damaged or hostile PDFs read at the same time can no longer use up the Mac's memory: Locite stops reading them and lists them as files whose reading stopped ([#383](https://github.com/skyoo2003/locite/pull/383)).

## [0.1.15] - 2026-12-30

### Changed

- A value in a Word table is now found by the name of its column, also under merged cells and in forms of two columns, Word equations are searchable, and deleted equations and table rows are left out, after your DOCX files are read again once in the background ([#363](https://github.com/skyoo2003/locite/pull/363)).
- A Word form with several label and value pairs in a row is now read as those pairs when its labels are bold, and a table that may be such a form no longer gets column names that could be wrong ([#372](https://github.com/skyoo2003/locite/pull/372), [#368](https://github.com/skyoo2003/locite/issues/368)).
- A table in a Word text box is now searchable by its column names, and the text of a box now comes below the paragraph that holds it instead of in the middle of its sentence ([#373](https://github.com/skyoo2003/locite/pull/373), [#367](https://github.com/skyoo2003/locite/issues/367)).
- A password-protected Word file is now listed as password-protected instead of damaged ([#363](https://github.com/skyoo2003/locite/pull/363)).
- An old Word file (`.doc`) that was only renamed to `.docx` is now listed as the old Word format, with how to convert it, instead of as damaged ([#374](https://github.com/skyoo2003/locite/pull/374), [#369](https://github.com/skyoo2003/locite/issues/369)).

## [0.1.14] - 2026-12-29

### Added

- The empty Search page now suggests up to 6 documents similar to those you opened last or marked as a favorite, and says for each one what it is similar to and why ([#336](https://github.com/skyoo2003/locite/pull/336)).
- A star in a result and in the viewer now marks a document as a favorite, and the empty Search page lists your favorites above the documents you opened last ([#335](https://github.com/skyoo2003/locite/pull/335)).
- With a new switch in Settings › Privacy, off by default, repeating a search in the library lists the documents you opened from it before, and Clear History now clears those searches too ([#334](https://github.com/skyoo2003/locite/pull/334)).
- The empty Search page now lists the last 8 documents you opened and says which changed since, kept only in the encrypted index on your Mac, with a switch and Clear History in Settings › Privacy ([#333](https://github.com/skyoo2003/locite/pull/333)).
- When an answer gives an amount, a period, a percentage, or a date that another version of the cited file states differently, a line under the answer shows both values and links to that version ([#325](https://github.com/skyoo2003/locite/pull/325)).

### Changed

- The Ask page now says when files are still being indexed, so an answer that misses something is not read as proof that your documents do not have it ([#323](https://github.com/skyoo2003/locite/pull/323)).
- Results that fold versions of one file together now say when a folded version was modified more recently, and mark it when you show the versions ([#322](https://github.com/skyoo2003/locite/pull/322)).
- A long PDF now opens at the cited page sooner, uses far less memory as you scroll, and fits the window again when you resize it ([#357](https://github.com/skyoo2003/locite/pull/357)).

### Fixed

- In quick search, a pointer that rests over the results no longer takes the selection while you move it with the arrow keys ([#352](https://github.com/skyoo2003/locite/pull/352), [#351](https://github.com/skyoo2003/locite/issues/351)).
- Scanned pages that could not be read after several tries are now shown as not read, with a Try Again button, instead of as still being read, and the first indexing shows about how long the remaining pages take ([#345](https://github.com/skyoo2003/locite/pull/345), [#338](https://github.com/skyoo2003/locite/issues/338), [#337](https://github.com/skyoo2003/locite/issues/337)).
- While scanned pages still wait to be read, the sidebar, the menu bar, onboarding, and the note over results now say how many pages are left instead of "Up to date" or a wrong number of files ([#341](https://github.com/skyoo2003/locite/pull/341)).
- After a search in the library window, indexing goes on once you stop searching instead of waiting until quick search is opened and closed ([#344](https://github.com/skyoo2003/locite/pull/344), [#342](https://github.com/skyoo2003/locite/issues/342)).
- A file or folder renamed only by letter case, such as "report.pdf" to "Report.pdf", now stays one document with its history instead of showing up twice until the next full scan ([#330](https://github.com/skyoo2003/locite/pull/330)).
- An older version of a document no longer makes Ask treat a clear answer as uncertain, what several versions say is cited from the most recently modified one, and a line under the answer links to a newer version of a cited file ([#324](https://github.com/skyoo2003/locite/pull/324)).
- A scanned PDF or image that is renamed or moved while its pages wait for OCR no longer loses those pages, and files that may have lost pages this way are read again once ([#326](https://github.com/skyoo2003/locite/pull/326)).
- A scanned page that could not be read, embedded, or saved is tried again and stays in the queue instead of being left out of search ([#326](https://github.com/skyoo2003/locite/pull/326)).
- A search narrowed to a folder, file type, date, or document now finds its matches by meaning in a large library too, where closer passages outside the filter used to hide them ([#327](https://github.com/skyoo2003/locite/pull/327)).
- A file that never stops changing, such as a log, no longer keeps the indexer busy; it is tried less and less often and indexed once it goes quiet ([#328](https://github.com/skyoo2003/locite/pull/328)).
- A file that could not be read for a moment no longer stays in the list of unreadable files after it is read again, and Retry now works on it ([#328](https://github.com/skyoo2003/locite/pull/328)).
- A file that makes the indexer crash is now listed as unreadable instead of stopping all indexing until the app restarts ([#328](https://github.com/skyoo2003/locite/pull/328)).
- A TXT or Markdown file in UTF-8 with a few broken bytes, such as one cut off in the middle of a character, is no longer indexed and shown as garbled text ([#329](https://github.com/skyoo2003/locite/pull/329)).
- In Markdown, a list item and the nested list, quote, code block, or table right after it are no longer joined into one word ([#329](https://github.com/skyoo2003/locite/pull/329)).
- The text of a DOCX text box and text moved with tracked changes are no longer indexed and shown twice ([#329](https://github.com/skyoo2003/locite/pull/329)).
- Compare now has a Stop button while it runs, and it also stops when you ask a new question or close the window, so the next answer no longer waits for a comparison you left, and one started from the Compare page keeps running while you look at another page ([#331](https://github.com/skyoo2003/locite/pull/331)).
- Esc now stops a running comparison and keeps your question, instead of clearing the question while the comparison goes on ([#354](https://github.com/skyoo2003/locite/pull/354)).
- A page of a long scan is no longer left out of search because the process that reads scans was stopped for memory it did not really use ([#353](https://github.com/skyoo2003/locite/pull/353), [#350](https://github.com/skyoo2003/locite/issues/350)).

## [0.1.13] - 2026-12-25

### Added

- The check before you copy now also finds passwords written after a label such as "password:" or "비밀번호:", or inside a connection address, and masks only the password ([#319](https://github.com/skyoo2003/locite/pull/319)).

### Changed

- Results now fold together files whose names differ only by "copy", "rev2", 최종본, 진짜최종, 수정본, 사본, or 복사본, as they already did for "v2" and "final" ([#320](https://github.com/skyoo2003/locite/pull/320)).
- The viewer now shows Markdown files with their headings, lists, tables, quotes, code, and emphasis, and text files with the gaps between paragraphs, with the cited passage still highlighted, and a Markdown file that changed after it was indexed opens at the passage's section ([#308](https://github.com/skyoo2003/locite/pull/308)).
- The viewer now shows DOCX files with their headings, tables, list indentation, bold, and italic, with the cited passage still highlighted, and a DOCX file that changed after it was indexed opens at the passage's section ([#310](https://github.com/skyoo2003/locite/pull/310)).

### Fixed

- A copied file no longer makes Ask treat a clear answer as uncertain or fill its sources with the same text, and every copy still appears in the results, right after its original ([#316](https://github.com/skyoo2003/locite/pull/316)).
- PDF pages whose text cannot be extracted correctly, although they look fine, are now read with text recognition so that search finds them, and PDFs already indexed with such text are read again once in the background ([#318](https://github.com/skyoo2003/locite/pull/318)).

## [0.1.12] - 2026-12-23

### Added

- Without a search model, Locite now indexes your folders and finds keywords, and once you install one it adds search by meaning in the background without reading your files again ([#276](https://github.com/skyoo2003/locite/pull/276)).

### Changed

- An answer to a question such as "how many days" or "how long" now keeps a sentence that cited the wrong source number and moves it to the source that holds it, instead of dropping it ([#297](https://github.com/skyoo2003/locite/pull/297), [#253](https://github.com/skyoo2003/locite/issues/253)).
- Search results in every language are now ordered by meaning, keyword match, and how close together your words stand, so a passage with the exact word you typed stays nearer the top, and so does the answer to a Korean question built on a verb ([#280](https://github.com/skyoo2003/locite/pull/280)).

### Fixed

- Scanned pages and images are now read when your home folder is not under `/Users`, such as on an external disk ([#305](https://github.com/skyoo2003/locite/pull/305), [#261](https://github.com/skyoo2003/locite/issues/261)).
- Scanned pages no longer lose their text when macOS's text recognition stops working partway through indexing ([#304](https://github.com/skyoo2003/locite/pull/304), [#262](https://github.com/skyoo2003/locite/issues/262)).
- On the Compare page, the arrow keys now work as soon as the documents appear, instead of a key pressed right away sometimes being lost ([#303](https://github.com/skyoo2003/locite/pull/303)).
- With Qwen3-Reranker-0.6B picked in Settings › Models, Korean and Japanese results come in a better order than with no ranking model, because the model now reads each passage whole, though their reranked order takes about twice as long, and more questions with no answer in your documents are refused outright ([#295](https://github.com/skyoo2003/locite/pull/295), [#264](https://github.com/skyoo2003/locite/issues/264)).
- A long section path or folder name in a search result no longer covers the file name ([#283](https://github.com/skyoo2003/locite/pull/283)).
- Values in scanned and ruled tables far less often carry another row's values as their column name, and documents with tables are read again once in the background ([#279](https://github.com/skyoo2003/locite/pull/279), [#277](https://github.com/skyoo2003/locite/issues/277)).
- Reading a page with Qwen3-VL no longer fails and loses the page's text when the model writes a long reply ([#278](https://github.com/skyoo2003/locite/pull/278)).
- Settings › Models no longer says vision models read tables and small print better, since Apple Vision read Korean scans, tables, and handwriting more correctly than all four ([#278](https://github.com/skyoo2003/locite/pull/278)).
- Search finds and highlights a Korean word inside a longer one and new words the dictionary does not know, such as "만족도조사" in "고객만족도조사결과", and libraries already indexed gain this in the background ([#275](https://github.com/skyoo2003/locite/pull/275)).
- Search finds Korean files whose name or text is stored as separate letters (NFD), as macOS often does, and repairs the ones already indexed in the background ([#273](https://github.com/skyoo2003/locite/pull/273)).

## [0.1.11] - 2026-12-18

### Added

- Settings › Models can also read pages with Gemma 4 E2B or E4B, which share their language model file with the Gemma 4 answer models, so one already downloaded leaves only about 1 GB to fetch ([#263](https://github.com/skyoo2003/locite/pull/263)).
- Settings › Models can read images and scanned PDF pages with Qwen3-VL 2B or 4B instead of Apple Vision, which reads tables and small print better but takes seconds per page and points citations at the whole page ([#257](https://github.com/skyoo2003/locite/pull/257)).
- Settings › Models offers EmbeddingGemma 2 as a search model, which keeps its full 768-wide vectors and runs on your Mac like the others ([#256](https://github.com/skyoo2003/locite/pull/256)).
- Settings › Models offers Qwen3-Reranker-0.6B as a third ranking model, next to mmarco and bge-reranker-v2-m3 ([#255](https://github.com/skyoo2003/locite/pull/255)).
- Settings › Models groups the models by role, and you can pick the answer model from Phi-4-mini, Qwen3-4B, Gemma 4 E2B, and Gemma 4 E4B, which takes effect from your next question ([#252](https://github.com/skyoo2003/locite/pull/252)).
- The Ask tab in the library window answers your questions with a source on every sentence, takes follow-up questions, and shows what each follow-up searched for, and the chat is kept in memory only until you start a new one, close the window, lock the screen, or stop for 30 minutes ([#249](https://github.com/skyoo2003/locite/pull/249)).
- Answers and Compare also use the passage a result points to, such as an article, an annex, a table, or another file, and mark it "Referenced in" its source, and related documents now include the files a document names ([#248](https://github.com/skyoo2003/locite/pull/248)).

### Changed

- Answers in the Ask tab and quick search show each cited sentence as soon as it passes the citation check, dimmed until the whole answer is checked, and say how many shown sentences the final check removed ([#270](https://github.com/skyoo2003/locite/pull/270)).
- The Air-Gap status in search and chat is now a shield alone, checked when on and slashed when off, with its state in the tooltip, and its Settings tab is now called Privacy ([#270](https://github.com/skyoo2003/locite/pull/270)).
- With bge-reranker-v2-m3 or Qwen3-Reranker-0.6B picked in Settings › Models, answers judge the strength of the evidence on that model's own scale, so fewer questions are refused outright and fewer weak matches are answered as if they were strong ([#265](https://github.com/skyoo2003/locite/pull/265)).
- With Qwen3-Embedding-0.6B picked in Settings › Models, Locite now keeps its whole 1024-value vectors instead of the first 384, and reindexes your library once after this update ([#251](https://github.com/skyoo2003/locite/pull/251)).
- A PDF or image that crashes or hangs the reader no longer closes Locite or stops indexing: that one file shows as "Reading it stopped" or "Took too long to read", and the rest of the folder is indexed ([#258](https://github.com/skyoo2003/locite/pull/258)).
- Answers and Compare summaries now leave out each sentence that its cited passage does not state, which makes them match their sources more often and take a few seconds longer ([#239](https://github.com/skyoo2003/locite/pull/239)).
- Answers keep a correct sentence that the model tagged with the wrong source number, and show it with the one source that states it, so fewer answers turn into "Not found in the provided local documents" ([#254](https://github.com/skyoo2003/locite/pull/254), closes [#219](https://github.com/skyoo2003/locite/issues/219)).

### Fixed

- A search result, export mark, or citation still on screen while a file is indexed again, or a folder is removed and added back, no longer opens or exports a different passage ([#271](https://github.com/skyoo2003/locite/pull/271)).
- An answer is no longer withdrawn when the model adds a bare "not found" about a source it did not use after answering from another one ([#270](https://github.com/skyoo2003/locite/pull/270)).
- You can move the library, Settings, and onboarding windows again by dragging their toolbar, and double-clicking it zooms the window ([#270](https://github.com/skyoo2003/locite/pull/270)).
- Locite saves the Air-Gap switch all the way to the drive, so after a sudden power loss it relaunches with Air-Gap still on if you had turned it on ([#269](https://github.com/skyoo2003/locite/pull/269)).
- A follow-up question in the Ask tab keeps the filters and quoted phrases you typed, such as `folder:`, so it searches the same documents you named ([#267](https://github.com/skyoo2003/locite/pull/267)).
- Adding, removing, or turning off a folder in Settings now updates the library window's sidebar at once, without reopening it ([#267](https://github.com/skyoo2003/locite/pull/267)).

## [0.1.10] - 2026-12-15

### Changed

- English searches put the right passage first more often, because Locite now weighs exact words and meaning to suit the language of the query ([#217](https://github.com/skyoo2003/locite/pull/217)).
- Without a ranking model, Locite answers right away only when the words of your question sit close together in one passage, so far fewer unanswerable questions get through ([#225](https://github.com/skyoo2003/locite/pull/225)).
- With a ranking model, Locite answers right away only when the model is more sure than not that a passage fits, or the question's words sit close together ([#226](https://github.com/skyoo2003/locite/pull/226)).
- About a second after you stop typing, a ranking model reorders the top 30 results instead of 5, without moving your selection ([#214](https://github.com/skyoo2003/locite/pull/214)).
- macOS remembers where the main and Settings windows were, and each opens once at its default size after this update ([#230](https://github.com/skyoo2003/locite/pull/230)).
- Export… saves the cited excerpts as a Markdown file, with personal data masked and file names left out by default ([#232](https://github.com/skyoo2003/locite/pull/232)).
- Compare, Changes, the source viewer, and onboarding now share the rounded look from 0.1.9, and Tab in quick search switches to the question chat at once ([#211](https://github.com/skyoo2003/locite/pull/211)).
- For contributors, the answer eval now checks answers against hand-written key facts, and the app does not change ([#235](https://github.com/skyoo2003/locite/pull/235)).

### Removed

- Locite no longer makes or opens encrypted `.locitepack` files, so open an existing one with `age -d evidence.locitepack | tar -xO items.json` ([format](https://github.com/skyoo2003/locite/blob/v0.1.9/docs/locitepack-format.md)) ([#232](https://github.com/skyoo2003/locite/pull/232)).

### Fixed

- Sidebar text stays readable when the Settings theme differs from the macOS appearance, because window backgrounds now follow the chosen theme ([#212](https://github.com/skyoo2003/locite/pull/212)).

## [0.1.9] - 2026-12-12

### Changed

- A new look brings rounded cards, soft shadows, and a chat-style question view to quick search ([#209](https://github.com/skyoo2003/locite/pull/209)).
- Answers start sooner, because the answer model gets only the sentences of each passage that matter to your question ([#207](https://github.com/skyoo2003/locite/pull/207)).
- A file you move or rename inside your folders keeps its place in the index instead of being read and embedded again ([#182](https://github.com/skyoo2003/locite/pull/182)).
- Settings > Folders refuses to save an exclude pattern that is not valid and says why ([#190](https://github.com/skyoo2003/locite/pull/190)).

### Fixed

- Japanese answers no longer lose a cited sentence only because its particles or verb endings differ from the source ([#203](https://github.com/skyoo2003/locite/pull/203)).

## [0.1.8] - 2026-12-09

### Added

- Settings > Folders shows "N not read" for each folder and lists the skipped files by reason ([#166](https://github.com/skyoo2003/locite/pull/166)).

### Changed

- Locite never reads a cloud-only file, so indexing no longer makes the system download it ([#166](https://github.com/skyoo2003/locite/pull/166)).
- Folders with 300 or more machine-named files, such as datasets or build output, are skipped unless they look like photos or scans ([#166](https://github.com/skyoo2003/locite/pull/166)).

### Fixed

- When the library or the Air-Gap setting can't be read, Locite shows an alert that says why instead of quitting silently ([#167](https://github.com/skyoo2003/locite/pull/167), [#171](https://github.com/skyoo2003/locite/pull/171)).
- A PDF page with mirrored text no longer stops that file from being indexed ([#177](https://github.com/skyoo2003/locite/pull/177)).
- Files the folder watcher skips count toward "N not read" right away instead of after the next full scan ([#178](https://github.com/skyoo2003/locite/pull/178)).

## [0.1.7] - 2026-12-08

### Changed

- A new look brings square corners, flat surfaces with thin borders, and bolder titles ([#160](https://github.com/skyoo2003/locite/pull/160)).
- Every switch in Settings sits at the right edge of its row at the same size ([#164](https://github.com/skyoo2003/locite/pull/164)).

## [0.1.6] - 2026-12-08

### Added

- An in-app source viewer opens a search result at the cited page with the passage highlighted, for PDFs, images, DOCX, Markdown, and text ([#140](https://github.com/skyoo2003/locite/pull/140)).
- The library's detail pane lists up to 8 related documents, each with the reason it is related ([#146](https://github.com/skyoo2003/locite/pull/146)).

### Changed

- Return on a search result opens the in-app viewer, ⌥Return opens the file in its default app, and Settings > General picks which one Return uses ([#140](https://github.com/skyoo2003/locite/pull/140)).
- Scanned PDFs and images become searchable page by page as OCR reads them, with recent files and files with tables first ([#139](https://github.com/skyoo2003/locite/pull/139)).
- OCR and ruled text PDFs read two-column pages column by column, and each table row keeps its column headers ([#139](https://github.com/skyoo2003/locite/pull/139)).
- After the upgrade, every PDF and image is indexed once more in the background to get the new layout and highlights ([#139](https://github.com/skyoo2003/locite/pull/139)).

## [0.1.5] - 2026-12-06

### Added

- Cited excerpts can be exported as a passphrase-sealed `.locitepack` from Compare, marked library results, or the File menu ([#126](https://github.com/skyoo2003/locite/pull/126), [#127](https://github.com/skyoo2003/locite/pull/127), [#129](https://github.com/skyoo2003/locite/pull/129), [#130](https://github.com/skyoo2003/locite/pull/130)).
- File > Open .locitepack… shows a pack read-only in memory without adding it to the library ([#128](https://github.com/skyoo2003/locite/pull/128), [#131](https://github.com/skyoo2003/locite/pull/131)).
- Questions and Compare rate their evidence Strong, Weak, or None, and Weak evidence runs the answer model only after **Summarize Anyway** ([#120](https://github.com/skyoo2003/locite/pull/120), [#121](https://github.com/skyoo2003/locite/pull/121)).
- Compare flags a possible conflict when documents give different numbers or units for the same thing ([#122](https://github.com/skyoo2003/locite/pull/122), [#124](https://github.com/skyoo2003/locite/pull/124)).

### Changed

- Typed searches show results in hybrid order after 300 ms or on new input instead of waiting on reranking ([#136](https://github.com/skyoo2003/locite/pull/136)).

### Security

- The copy check now catches local phone numbers with no area code, such as `555-0100` ([#135](https://github.com/skyoo2003/locite/pull/135)).

## [0.1.4] - 2026-12-06

### Added

- The library's Changes view lists documents that are new, changed, renamed, or deleted since a period or a named snapshot ([#113](https://github.com/skyoo2003/locite/pull/113)).
- Compare in the library shows what 2 to 5 documents say about one question, one cited column per document ([#114](https://github.com/skyoo2003/locite/pull/114), [#115](https://github.com/skyoo2003/locite/pull/115)).
- Revisions of one document, such as `report.docx` and `report_final_v2.docx`, fold into one library result when their content is nearly the same ([#113](https://github.com/skyoo2003/locite/pull/113)).

### Security

- Copying a citation checks and masks the section heading too, answer results go only to the quick-search window, and database errors no longer quote SQL or search terms ([#117](https://github.com/skyoo2003/locite/pull/117)).

## [0.1.3] - 2026-12-05

### Added

- Quick search answers questions with a local model, and every shown sentence cites a result ([#106](https://github.com/skyoo2003/locite/pull/106)).
- Typed operators such as `ext:pdf` become editable filter chips, with suggestions for folders, extensions, and dates ([#107](https://github.com/skyoo2003/locite/pull/107)).
- Typing `/` in quick search runs commands such as adding a folder or turning Air-Gap on, and ⌘/ lists every key ([#107](https://github.com/skyoo2003/locite/pull/107)).
- The preview shows up to three more passages on each side, and ⌘C asks whether to copy them too ([#107](https://github.com/skyoo2003/locite/pull/107)).
- Every copy checks for personal data such as emails, card numbers, and keys, and masks it by default ([#109](https://github.com/skyoo2003/locite/pull/109)).

### Changed

- Locite declares macOS 11 as its minimum, the first version that runs on Apple Silicon ([#106](https://github.com/skyoo2003/locite/pull/106)).

## [0.1.2] - 2026-12-03

### Added

- A local cross-encoder reranks the top 5 hybrid hits, and **Rank results** turns it off ([#95](https://github.com/skyoo2003/locite/pull/95)).
- Keyword search analyzes Korean, Japanese, and Chinese words, stems English words, and weighs file names above body text ([#91](https://github.com/skyoo2003/locite/pull/91), [#93](https://github.com/skyoo2003/locite/pull/93), [#94](https://github.com/skyoo2003/locite/pull/94)).
- Qwen3-Embedding-0.6B is an optional embedding model cut to 384 dimensions, and bge-small-en-v1.5 stays the default ([#98](https://github.com/skyoo2003/locite/pull/98)).

### Changed

- A new app icon shows one page with a highlighted excerpt and a [1] badge ([#99](https://github.com/skyoo2003/locite/pull/99)).
- Chunks are embedded with their file name and section path ([#92](https://github.com/skyoo2003/locite/pull/92)).
- Switching the embedding model deletes every stored vector so old and new vectors never mix ([#98](https://github.com/skyoo2003/locite/pull/98)).
- The existing index is rebuilt once after updating, so keyword results may miss a document until it is reindexed ([#91](https://github.com/skyoo2003/locite/pull/91)).

## [0.1.1] - 2026-11-30

### Added

- Settings > Models marks the embedding model in use and can switch to another installed one ([#83](https://github.com/skyoo2003/locite/pull/83)).

### Changed

- Model downloads and updates work with Air-Gap ON by lifting it in memory only while each one runs ([#83](https://github.com/skyoo2003/locite/pull/83)).
- Cmd+Q closes every window and keeps the tray, indexing, and the shortcut running ([#83](https://github.com/skyoo2003/locite/pull/83)).
- One approval signs both the app and the updater archive, and a second one publishes the release and the Homebrew cask PR ([#77](https://github.com/skyoo2003/locite/pull/77)).

### Removed

- The self-reported "I sponsored" switch and its badge are gone, because they were never verified ([#85](https://github.com/skyoo2003/locite/pull/85)).

## [0.1.0] - 2026-11-30

### Added

- One SQLCipher database with FTS5 and sqlite-vec, keyed from the macOS Keychain, stores everything ([#2](https://github.com/skyoo2003/locite/pull/2)).
- The Air-Gap guard sends all HTTP through one client, limited to model download and update check ([#2](https://github.com/skyoo2003/locite/pull/2), [#12](https://github.com/skyoo2003/locite/pull/12)).
- Updates are checked only when you ask and install only with a matching minisign signature ([#49](https://github.com/skyoo2003/locite/pull/49)).
- File reads stay inside registered folders, with `..` and symlink escapes rejected ([#2](https://github.com/skyoo2003/locite/pull/2)).
- Ingestion parses PDFs and images, runs OCR through macOS Vision, chunks text, and detects changes by SHA-256 ([#9](https://github.com/skyoo2003/locite/pull/9), [#10](https://github.com/skyoo2003/locite/pull/10), [#11](https://github.com/skyoo2003/locite/pull/11)).
- Local embeddings (bge-small-en-v1.5 by default) feed hybrid vector and keyword search fused by RRF ([#16](https://github.com/skyoo2003/locite/pull/16), [#17](https://github.com/skyoo2003/locite/pull/17), [#18](https://github.com/skyoo2003/locite/pull/18)).
- A folder scanner, index queue, and folder watcher reindex changed files incrementally ([#19](https://github.com/skyoo2003/locite/pull/19), [#20](https://github.com/skyoo2003/locite/pull/20), [#21](https://github.com/skyoo2003/locite/pull/21)).
- The index scheduler yields to search, slows on low battery or heat, and follows Pause, Run now, and allowed hours ([#44](https://github.com/skyoo2003/locite/pull/44)).
- The model manager downloads pinned, SHA-256-checked models that Air-Gap can refuse or stop, and imports them offline ([#43](https://github.com/skyoo2003/locite/pull/43)).
- Tagged releases are built without secrets, signed after maintainer approval, and installed with `brew install --cask skyoo2003/tap/locite` ([#48](https://github.com/skyoo2003/locite/pull/48), [#52](https://github.com/skyoo2003/locite/pull/52)).
- The repository is GPL-3.0-or-later with a DCO contribution guide, security and trademark policies, and CI license and secret checks ([#4](https://github.com/skyoo2003/locite/pull/4), [#15](https://github.com/skyoo2003/locite/pull/15)).
- Each release carries `models-kit-X.Y.Z.zip`, which **Import a model file or kit…** installs after checking every file ([docs/offline-install.md](docs/offline-install.md)) ([#55](https://github.com/skyoo2003/locite/pull/55)).
- The About panel shows the license, third-party notices, and a source link for the exact commit of the build ([#56](https://github.com/skyoo2003/locite/pull/56)).
- Crash reports stay in the local log folder, and **Export diagnostics…** saves them with logs and counts to a zip ([#56](https://github.com/skyoo2003/locite/pull/56)).
- **Delete all indexes…** deletes the index database and its key after listing what goes and what stays ([#56](https://github.com/skyoo2003/locite/pull/56)).

### Fixed

- PDFs and images are now indexed, because the app registers their parsers and the folder watcher no longer ignores them ([#56](https://github.com/skyoo2003/locite/pull/56)).

[Unreleased]: https://github.com/skyoo2003/locite/compare/v0.1.15...HEAD
[0.1.15]: https://github.com/skyoo2003/locite/compare/v0.1.14...v0.1.15
[0.1.14]: https://github.com/skyoo2003/locite/compare/v0.1.13...v0.1.14
[0.1.13]: https://github.com/skyoo2003/locite/compare/v0.1.12...v0.1.13
[0.1.12]: https://github.com/skyoo2003/locite/compare/v0.1.11...v0.1.12
[0.1.11]: https://github.com/skyoo2003/locite/compare/v0.1.10...v0.1.11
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
