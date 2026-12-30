# Roadmap

Locite is at 0.1. There is no 1.0 planned for now. Releases stay on 0.x, so a minor version can carry breaking changes. Items below have no dates.

## Released

| Version | Date | Highlights |
| --- | --- | --- |
| 0.1.0 | 2026-11-30 | Encrypted storage, Air-Gap guard, ingestion with OCR, hybrid search, quick search, model manager, offline kit, signed manual updates |
| 0.1.1 | 2026-11-30 | Downloads and updates lift Air-Gap per click, embedding model picker, Cmd+Q keeps the tray running |
| 0.1.2 | 2026-12-03 | Cross-encoder reranking, keyword analysis for Korean, Japanese, and Chinese with English stemming, Qwen3-Embedding-0.6B as an option, new app icon |
| 0.1.3 | 2026-12-05 | Questions in quick search with a citation on every sentence, filter chips, `/` commands, more preview context, a personal-data check and masking before every copy |
| 0.1.4 | 2026-12-06 | Change history with snapshots (UC-05), Compare with cited summaries for 2 to 5 documents (UC-01), revisions folded into one result |
| 0.1.5 | 2026-12-06 | Encrypted `.locitepack` export and a read-only pack viewer (UC-08), evidence levels and conflict flags (UC-06), typed search no longer waits on reranking |
| 0.1.6 | 2026-12-08 | In-app source viewer that opens at the cited spot, layout OCR for columns and tables (UC-02), related documents (UC-07), page-by-page OCR |
| 0.1.7 | 2026-12-08 | Square, flat look, one switch style across Settings |
| 0.1.8 | 2026-12-09 | "N not read" list for each folder, cloud-only files never downloaded, an alert when the library can't be opened |
| 0.1.9 | 2026-12-12 | A rounded new look with questions as a chat, a sooner answer, moved and renamed files keep their place in the index (ADR-059) |
| 0.1.10 | 2026-12-15 | More accurate order about a second after typing stops, stricter evidence checks before an answer, `.locitepack` retired for Markdown export (ADR-070) |
| 0.1.11 | 2026-12-18 | The Ask tab with follow-up questions, a model picker per role with more answer, search, ranking, and page-reading models, PDFs and images read in helper processes |
| 0.1.12 | 2026-12-23 | Keyword search before any search model is installed, one result order for every language, Korean words found inside longer ones, steadier reading of scanned pages and tables |
| 0.1.13 | 2026-12-25 | Markdown and DOCX files shown with their structure in the viewer, copied files counted once in answers, PDF pages with broken text read by OCR, passwords found before a copy |
| 0.1.14 | 2026-12-29 | Recently opened, favorite, and similar documents on the empty Search page, a note when another version of a cited file states a different value, long PDFs that open sooner, scanned pages no longer lost or stuck |
| 0.1.15 | 2026-12-30 | Values in Word tables found by their column names, also in merged cells, forms, and text boxes, searchable Word equations, a clear reason for password-protected and old Word files |

[CHANGELOG.md](../CHANGELOG.md) has the full list.

## Planned

| Theme | Items |
| --- | --- |
| Distribution | Notarization (needs the paid Apple Developer Program) |
| Verification | A manual Air-Gap run by a person ([airgap-verification.md](airgap-verification.md)) |

## How the work runs

1. The shared rules live in [CLAUDE.md](../CLAUDE.md) at the repository root.
2. Each task runs in a fresh session and is committed when its definition of done passes.
3. Each week ends with a security review of that week's changes. Every external pull request gets a review against the absolute rules.
4. One hour each week goes to triaging issues and pull requests.

## Open decisions

- **Trademark search.** The project was renamed from Hush to Locite (ADR-012). A trademark search (KIPRIS, USPTO) is still to do. See [TRADEMARK.md](../TRADEMARK.md).
- **Relicensing.** Contributions come in under the DCO with no CLA, so copyright stays with each contributor, and any later relicensing or dual licensing needs every contributor's consent. Today there is one contributor. If that option should stay open, decide on a CLA before accepting outside contributions.
