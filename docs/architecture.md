# Architecture

Locite is a Tauri v2 app. A Rust backend (`src-tauri/`) does all the work, and a React + TypeScript frontend (`src/`) talks to it only through IPC commands. This page shows how the modules fit together, how a document moves through them, and where the network boundary sits. The rules behind these boundaries are the absolute rules in [CLAUDE.md](../CLAUDE.md).

## Modules

| Module | Job | Must not |
| --- | --- | --- |
| `ingest/` | Turns a file into a `ParsedDocument` (text in NFC, ADR-089) and then `Vec<Chunk>`, or into the blocks the viewer draws a text file with (ADR-108). Rows of tables in scans, PDFs, and DOCX files become `column name: value` pairs (`table.rs`, ADR-132, ADR-135), also in a Word text box (ADR-136), and Word equations one line of text (`omml.rs`, ADR-133). The automatic numbers of Word lists and headings are counted (`numbering.rs`, ADR-139) and go before their text in the index and the section path; the viewer shows them as the block's marker (ADR-140). A Word footnote or endnote follows the paragraph or table that refers to it, and comments, headers, and footers are not read (ADR-141). A text file that is not Unicode is read in the older encoding whose common characters it holds (`encoding.rs`, ADR-146). Holds the scanner, the folder watcher, the index queue and its scheduler, the PDF and image parsers, OCR, and the chunker. | Touch the DB or a model outside `pipeline`, `queue`, `scanner`, `scheduler`, and `watcher`, which call `Db` methods or the embedder. |
| `rag/` | The model catalog, embeddings (`CandleEmbedder`, BERT and Qwen3 on candle), the search-operator parser, hybrid search (vector + keyword, ordered by one weighted sum of signals, `ranking`, ADR-095), and the cross-encoder reranker. Cited answers (`synthesizer`) and the Markdown export of cited excerpts (`pack`, ADR-070), built in memory. | Touch any file but model files (`models`, and the loaders that read them). It never opens a user document. |
| `storage/` | The SQLCipher connection, migrations, FTS5, sqlite-vec, the chunk index queries (`vector_store`), the keyword analyzer (Lindera with ko-dic, IPADIC, and Jieba, plus English Snowball stemming), change history, open history and search history (`open_history`, ADR-124, ADR-125), favorites (`favorites`, ADR-126), and the keychain key. All SQL outside tests lives here. | Write anything outside the one encrypted DB. |
| `security/` | `AirGapGuard`, `ScopedPath`, and the PII guard. | Depend on any other app module but `brand` and `Db`, where `AirGapGuard` keeps its switch. |
| `net.rs` | The only HTTP client. Every request passes `AirGapGuard::check(NetPurpose)` first. | Carry document content, chunks, embeddings, queries, or paths. |
| `commands.rs` | IPC entry points. Each one calls a service and converts its error to `AppError`. | Hold business logic. |
| `brand.rs` | Brand strings (name, bundle ID, keychain service, file extension, URLs). `build.rs` mirrors them into `src/brand.ts` and `tauri.conf.json`. | Be bypassed by hardcoded strings (`scripts/check-brand.sh` fails CI). |

`scripts/check-boundaries.sh` enforces the `ingest/`, `rag/`, and `storage/` rows in CI, by name.

Each module has its own `error.rs` (thiserror). Errors become `AppError { code, message }` only at the IPC boundary. IPC types are generated from Rust by ts-rs into `src/ipc/`.

```mermaid
flowchart LR
  UI["React frontend<br/>src/"] -- IPC --> CMD["commands.rs"]
  CMD --> ING["ingest/"]
  CMD --> RAG["rag/"]
  CMD --> NET["net.rs"]
  ING -- "indexing files only" --> ST["storage/"]
  RAG --> ST
  ING --> SEC["security/<br/>ScopedPath"]
  NET --> AG["security/<br/>AirGapGuard"]
  ST --> DB[("SQLCipher DB<br/>FTS5 + sqlite-vec")]
  ST --> KC["macOS Keychain<br/>DB key"]
```

## File layout

- The root holds the two halves of the Tauri app, `src/` (web UI) and `src-tauri/` (Rust), plus `docs/`, `scripts/` (dev and release tooling, including the Biome plugin in `scripts/lint/`), `tests/` (the Air-Gap TLA+ model, UI baselines, fixtures), `evals/` (retrieval eval sets), `models/` (catalog and licenses), `packaging/`, and `site/`. Generated UI output goes to the git-ignored `out/`.
- Rust modules are `foo.rs` with submodules in `foo/`, never `foo/mod.rs`. Clippy's `mod_module_files` lint (`src-tauri/Cargo.toml`) enforces it.
- Each window has one folder in `src/windows/`: `library/` (main), `onboarding/`, `settings/`, and `quick-search/`. `App.tsx` picks it by window label. Code that only one window uses lives in that window's folder, including whole pages such as the source viewer (`windows/library/viewer/`). A window folder never imports another window's folder, and `components/`, `ui/`, and `lib/` never import a window folder. Biome's `noRestrictedImports` (`biome.json`) fails `pnpm lint` when either happens (ADR-073).
- `src/components/` holds app components that two or more windows share. `src/ui/` holds the design-system primitives. `src/lib/` holds logic shared across windows. `src/brand.ts` (generated by `src-tauri/build.rs`), `src/test-setup.ts` (Vitest setup), `App.tsx`, and `main.tsx` stay at the top level.
- A stylesheet for one component is named after it (`SearchResultCard.css`). A stylesheet for a whole window or page is kebab-case (`quick-search.css`, `library.css`).

## Data flow

Indexing runs on background threads, never on the async runtime.

```mermaid
flowchart TD
  F["Registered folder"] --> W["FolderWatcher<br/>(notify, debounced)"]
  F --> S["Scanner<br/>(startup and rescans)"]
  W --> Q["IndexQueue<br/>dedup by path, retries"]
  S --> Q
  Q --> P["Parse threads<br/>ScopedPath read → PDF / image → layout → chunker"]
  P -- "scanned and broken pages" --> O["OCR queue (ocr_pages)<br/>one page per task, same threads and budget"]
  O --> E
  P --> E["Embed thread<br/>CandleEmbedder, local weights"]
  E --> C["commit<br/>chunks + vectors + FTS in one transaction"]
  C --> DB[("SQLCipher DB")]
  QY["Search query from the UI"] --> H["Hybrid search<br/>KNN + keyword, top hits reranked,<br/>ordered by one weighted sum"]
  DB --> H
  H --> R["SearchHit<br/>file, page, location, excerpt"]
```

1. The user picks a folder through the native picker. It is registered in the DB, and from then on `ScopedPath` allows reads only inside it, with no `..` and no symlink escapes.
2. The scanner and the watcher submit index jobs. The queue parses, chunks, embeds, and commits each file, at the pace the scheduler sets from search focus, power, idle time, and the user's schedule. A file that changed or vanished during indexing is requeued or removed. One that keeps changing waits longer each time, up to 256 seconds, and keeps its old chunks until it is indexed (ADR-120). A file moved or renamed between registered folders keeps its document. The new path's job takes over the row whose file vanished, matched by file id or content hash, and parses nothing again. A rename that changes only letter case or Unicode form counts as a move too: the old name still opens the file on most Macs, so the directory listing decides whether a name is there (ADR-122). If the file name changed, its chunks are embedded again under the new name when no file job is due, before OCR pages (ADR-059). Parsing never runs OCR: a scanned PDF page, a PDF page whose text layer is broken (ADR-114), or an image goes into the `ocr_pages` table, which the same parse threads drain one page at a time when no file job is due (recently modified documents first, then documents with tables, then shorter ones). Each page is searchable as soon as its own commit lands. A page leaves the queue once it is stored or its OCR fails. A page whose file is missing waits for the next index job or rescan, since the file may have moved, and one that could not be read, embedded, or stored is tried again, then waits for the next rescan or app start (ADR-118). The progress counts these pages apart from files, so the app says "Reading scans" until the last one is read (ADR-128). PDFs and images are parsed and OCR'd in parse helpers: the app's own binary started with `--parse-helper`, one per busy parse worker, at lower priority. The parent opens the file through `ScopedPath` and sends its bytes over a pipe; the helper opens no file, DB, or key, and on macOS a sandbox profile denies it the network and every file write but the app's own Core ML model cache (ADR-107). On Linux, where only the helpers' tests run so far, a seccomp filter denies it sockets (ADR-105). A watchdog kills a helper over a quarter of RAM (at least 2 GB) or past its deadline (2 minutes to parse, 15 to OCR a page), and that one file is marked `crashed` or `timed_out`. When all helpers together pass half of RAM (at least 4 GB), it kills the largest ones (ADR-144). Such a file is read again only when it changes or the user retries it (ADR-084). A panic in the app itself, in a parser, the chunker, or the embedder, marks the file `crashed` in the same way, and the queue goes on (ADR-120). A helper whose OCR fails is ended, and the page is tried once more in a new one (ADR-106). After a document's chunks commit, patterns (no model) record where its passages name an article, section, annex, table, figure, defined term, or another indexed file, and which passages those names land on, in `chunk_refs`, `ref_anchors`, and `doc_refs` (ADR-075). `ingest/layout.rs` orders OCR lines, and the words of PDF pages with ruled tables, into columns, and writes each table row as `column name: value` pairs (ADR-053). Apple Vision picks the language of each page itself on macOS 13 and later, and reads Korean and English before that (ADR-145). When the user picks a vision model, `rag/vision.rs` reads each OCR page instead of Apple Vision and writes the page's text itself, so `layout.rs` is skipped (ADR-082). The model runs once in the app: a helper draws the page and sends its pixels back, and the app reads them (ADR-084).
3. Search parses operators (`ext:`, `type:`, `folder:`, `after:`, `before:`, quoted phrases), embeds the query locally, runs KNN (again inside the filter when too few of the nearest chunks pass it, ADR-119) and keyword search (which also finds a Korean word inside a longer one, through the character bigrams of `chunks_grams`, ADR-091), orders them by one weighted sum for every language (vector similarity, keyword match, words of the query standing close together, readable text, and recent files, ADR-095), sets aside passages whose text a better one already has, or nearly has in another version of its document, reranks the top 5 with the cross-encoder when one is installed, whose score then takes the place of the similarity in that sum, and returns hits that each carry their source, each copy right after its original (ADR-113). Of the versions of a passage, the most recently modified file takes the lead (ADR-116). Once an answer is checked, each value it takes from a cited passage is compared with the closest passage of each other version among the results, and a different one is named under the answer (ADR-117). With no embedding model, search is by keyword only and Ask and Compare are off; files are indexed without vectors, and the first model installed adds them from the stored text (ADR-092). For Ask and Compare, before the rerank, the passages that the top 5 hits name join the pool when the name resolves to exactly one passage or file, and each carries the hit that named it (ADR-075). Search as you type does not follow names. One question or compare runs at a time, and a new one stops the last, as do Stop and closing the library window (ADR-123). Then a background job reranks the top 30 and sends the new order to the window that typed, as `search://reranked` with that window's search number. The next keystroke or search stops the job (ADR-063). Queries are never logged, and step 4 has the only case where one is stored.
4. `open_source` opens a result by its chunk id, in the viewer or the default app. After it succeeds, `doc_opens` keeps the time and the indexed content hash, one row per document, unless Settings › Privacy turned this off. `recent_docs` lists the last 8 for the empty Search page (ADR-124). Show in Finder records nothing. When the user has turned search history on in Settings › Privacy (it is off by default), `open_source` also takes the query whose results listed the hit, and `query_opens` keeps it with the document and the time. The library's Search page asks `opened_before` along with each search and shows up to 3 documents opened from the same words above the results, whose order never changes for it (ADR-125). Both tables drop rows after 90 days. The viewer's terms are never stored. `set_favorite` marks a document in `doc_favorites`, which nothing expires or clears but the document's own deletion, and `favorites` lists the marked ones that search can find, for the star buttons and the empty Search page (ADR-126). Under these lists, `suggested_docs` names up to 6 documents that share 2 different keywords with one of the 3 opened last or the 3 newest favorites, or that one of them names by file. It is worked out from the `doc_terms` profiles on each request, and nothing about it is stored (`rag/suggested.rs`, ADR-127). Neither history nor favorites change the order of results.

## Network boundary

The app makes outbound requests for two purposes only, each starting at exactly one host. A model download may follow a redirect to a Hugging Face CDN host (`*.hf.co`), and an update check or update download to `release-assets.githubusercontent.com`. Each hop passes the guard again. Updates run only on a click, and `update.rs` installs a package only after its minisign signature verifies against the key in `tauri.conf.json` (ADR-022). Air-Gap mode is on by default and blocks both, except that clicking a download or update button lifts it in memory for that one action (`AirGapGuard::lift`). Nothing is saved, so a crash leaves it on. Sponsorship links open in the external browser, and the app itself sends no request for them.

```mermaid
flowchart LR
  subgraph Device["On device: everything about your documents"]
    DOCS["Documents"] --> APP["ingest / rag / storage"]
    APP --> DB[("Encrypted DB")]
    APP -. "no network path" .-> X(("✕"))
    NETC["net::Client"] --> G{"AirGapGuard::check<br/>(NetPurpose)"}
  end
  G -- "ModelDownload<br/>(Air-Gap off or lifted)" --> HF["huggingface.co"]
  G -- "UpdateCheck<br/>(Air-Gap off or lifted)" --> GH["github.com<br/>(brand::UPDATE_MANIFEST_URL)"]
  G -- "Air-Gap on, other host,<br/>or other purpose" --> BLOCK["Rejected before sending"]
```

- `NetPurpose` has two variants, and `NetPurpose::host()` maps each to the one host its requests start at. Hosts are compared exactly, so subdomains do not match. `net::Client::get` follows at most 3 redirects itself. A ModelDownload redirect hop may reach a `*.hf.co` host (ADR-017). An UpdateCheck redirect hop may reach exactly `release-assets.githubusercontent.com` and no other host (ADR-022).
- A response body stays in flight until it is read or dropped, so turning Air-Gap on stops a download mid-file.
- Turning Air-Gap on cancels in-flight requests, and the setting survives a relaunch. This is model-checked with TLA+ in `tests/airgap/`.
- There is no telemetry and no license or payment check, so nothing else needs the network.
