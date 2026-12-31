# Benchmarks

## Beta stress set: 2,000 files (2026-11-26)

- Machine: Apple M4, 10 cores, 16 GB, on AC power. Queue defaults (5 parse workers, one embed thread).
- Model: bge-small-en-v1.5 on candle CPU (Accelerate). Hybrid search, limit 10, no reranker.
- Corpus: `cargo run --release --example make_corpus -- <dir> --beta`, deterministic, built from the public license and policy texts in `evals/corpus`. The runs below used the earlier Swift generator (CoreText layout, textutil DOCX). The Rust generator (2026-12-10) writes the same kinds and counts with different bytes, so chunks, times, and sizes will differ until the set is measured again:

| Files | Kind |
|---|---|
| 700 | `.txt`, about 3 KB |
| 368 | `.md`, about 3 KB |
| 300 | `.docx`, about 3 KB |
| 400 | text PDFs, 1 to 3 pages |
| 200 | scanned PDFs (10%): 1 or 2 grayscale bitmap pages at 150 dpi, no text layer, so every page goes through OCR |
| 2 | text PDFs of 520 and 610 pages |
| 10 | password-protected PDFs |
| 10 | 0-byte files (`.txt`, `.md`, `.pdf`, `.docx`, `.png`) |
| 10 | broken `.docx`: 5 truncated zips, 5 text files named `.docx` |

- Command: `/usr/bin/time -l cargo run --release --example stress_bench -- <corpus> <work>`. Indexing time is from `rescan` to an idle queue. DB size is the DB, WAL, and SHM after `wal_checkpoint(TRUNCATE)`. Search is 300 searches over 10 queries after indexing, three warm-ups not counted. Peak RSS is `maximum resident set size` from `time -l`, which includes the model (about 130 MB) and PDFium.

| Run | Indexing | Indexed | Failed (reason) | Chunks | DB size | Peak RSS | Search p50 / p95 / p99 |
|---|---|---|---|---|---|---|---|
| v0.1.0 registry (PDFs and images ignored) | 250 s | 1,372 | 12 corrupted; 616 files never admitted | 3,824 | 15.4 MB | 1.25 GB | 11 / 13 / 13 ms |
| Full registry, embed batch 32 | 1,345 s | 1,974 | 16 corrupted, 10 encrypted | 12,135 | 50.4 MB | 5.30 GB | 15 / 19 / 19 ms |
| Full registry, embed batch 8 (shipped) | 1,369 s | 1,974 | 16 corrupted, 10 encrypted | 12,135 | 50.4 MB | 2.16 GB | 15 / 19 / 20 ms |

`integrity_check` returned `ok` after every run. The 16 corrupted are the 10 broken DOCX plus the six 0-byte files of a type with a magic number (`.pdf`, `.docx`, `.png`, two of each). 0-byte `.txt` and `.md` index as empty documents.

### What the numbers say

- Peak memory came from embedding, not parsing or OCR. Parsing and chunking the 610-page PDF alone peaks at 0.41 GB (`examples/chunk`). The 200 scanned PDFs alone peak at 1.47 GB. The two long PDFs alone peaked at 5.22 GB. Their chunks are all near the 512-token limit, and attention memory grows with batch size times tokens. On the 610-page PDF alone, batch 32 peaked at 4.37 GB and batch 8 at 1.90 GB, with indexing time 328 s and 344 s (run side by side, so within noise). The full run with batch 8 took 2% longer than with batch 32.
- OCR and the long PDFs dominate the time. The 200 scanned PDFs alone took 1,238 s (about 4 s per page, run beside other benchmarks, so an upper bound). The 610-page PDF alone took 344 s, one embed thread at about 8 chunks/s.
- Search p95 stays under 20 ms idle at 12,000 chunks, far below the 300 ms target.

### Force-quit during indexing

`stress_bench <corpus> <work> crash 300` starts a full run as a child process, sends SIGKILL after 300 s (no destructor, no checkpoint), reopens the DB, runs `integrity_check`, counts unfinished documents (`pending`, or `indexed` with no hash), rescans, and fails unless no document is left unfinished, no chunk lacks its document, no indexed document lacks chunks, and `integrity_check` passes again. Both checks run on the writer connection: `PRAGMA integrity_check` and FTS5's own `integrity-check` with rank 1, which also compares the keyword index with the `chunks` rows.

| Stage | integrity_check | FTS5 check | Indexed | Pending (unfinished) | Failed | Chunks |
|---|---|---|---|---|---|---|
| Right after SIGKILL at 300 s | ok | ok | 505 | 11 | 4 corrupted, 2 encrypted | 1,805 |
| After resume (1,129 s) | ok | ok | 1,974 | 0 | 16 corrupted, 10 encrypted | 12,135 |

The end state matches a clean run exactly, with no orphan chunks and no non-empty indexed document without chunks. The 11 pending rows are files a parse worker had claimed. Their chunks and hash had not committed, so the rescan treated them as new. A 400-file text subset killed after 15 s gave the same result three times.

One false alarm is worth knowing about. A first version of this check ran `PRAGMA integrity_check` on a reader connection, before and after resuming. The second run reported `fts5: corruption found reading blob … from table "chunks_fts"` every time, even without a crash (index 200 files, add 200, check again). The same DB checked from a fresh connection was clean, and on that same reader a `MATCH` count equaled the writer's (630 and 630), so searches were right. The false report needs a connection whose only FTS5 use was an earlier integrity_check, made stale by writes from other connections. The app never runs integrity_check, so this affects only tools. Run integrity checks on the writer or on a fresh connection.

### Not measured

- An 8 GB or M1 Mac, and battery power. The peak RSS above is on 16 GB, where macOS does not press on memory.
- Korean text and the multilingual model.
- Search while this set is indexing (the scheduler benchmark below covers that for `.txt`).

### Reference edges (2026-12-16, ADR-075)

Same set and command on an M4 with 16 GB, `main` at 5c5d1b9 and then the reference edges change, run back to back.

| Run | Indexing | Indexed | Chunks | DB size | Peak RSS | Search p50 / p95 / p99 |
|---|---|---|---|---|---|---|
| Base | 1,247 s | 1,974 | 12,472 | 76.8 MB | 7.87 GB | 17 / 20 / 20 ms |
| With reference edges | 1,027 s | 1,974 | 12,472 | 77.8 MB | 7.63 GB | 17 / 20 / 20 ms |

The run with the change was faster, which is drift between runs, not the change. Extraction alone, over all 1,974 indexed documents, took 2.13 s (1.08 ms per document).

### Parse helpers (2026-12-17, ADR-084)

PDFs and images are parsed and OCR'd in helper processes. On the beta set, indexing took 951.6 s against 947.8 s for `main` run back to back, and peak RSS summed over the app and its helpers was 6.34 GB against 5.85 GB. The app process's own peak RSS fell from 6.17 GB to 2.05 GB. Search p95 stayed at 20 ms. Every run, including the ones that overlapped other benchmarks, is in ADR-084. Two of those runs gave fewer chunks (11,336 and 11,750) because OCR stopped working partway; ADR-106 has the cause and the fix.

## Long PDFs in the viewer (2026-12-29, ADR-131)

- Machine: Apple M4, 10 cores, 16 GB, macOS 27.2.1, on AC power, 2x display. No other heavy job ran.
- Files: T08 of the [trap set](#trap-set-files-that-break-indexers-2026-12-08) and its first 600 pages. Both came from a Python port of the generator in `traps.rs`, which was not compared with the Rust output.
- What runs: the library's production code on mocked IPC, in a `WKWebView` of 1080 x 720. Reading the file and the real IPC are not in the times.

Time from opening a result to its page drawn and lit, median (range) of 6 fresh windows per side, the two sides in turns:

| File | Cited page | Before | After |
| --- | --- | --- | --- |
| 600 pages | 300 | 192 ms (187 to 198) | 144 ms (139 to 148) |
| 600 pages | 600 | 197 ms (188 to 201) | 145 ms (137 to 150) |
| T08 | 1,000 | 442 ms (420 to 446) | 171 ms (168 to 172) |
| T08 | 2,000 | 445 ms (427 to 448) | 174 ms (169 to 176) |

Command: `node scripts/viewer-bench/run.mjs <file.pdf> <page> --base <checkout of main>`. Reading every size took 133 to 232 ms of the time before on T08, and about 30 ms on the 600-page file. An 8-page file took 121 ms before the change, so little is left to gain.

Memory of WebKit's content and GPU processes (1 MB is 1,048,576 bytes) while T08 scrolls page by page, one run each:

| Side and speed | Peak | At page 200 | At page 2,000 | 3 s after the end |
| --- | --- | --- | --- | --- |
| Before, full speed | over 4 GB, stopped at page 190 and 200 (2 runs) | | | |
| After, full speed | 1,510 MB | 1,253 MB | 1,367 MB | 320 MB |
| After, 0.3 s on each page | 595 MB | 509 MB | 470 MB | 328 MB |

Command: `node scripts/viewer-bench/run.mjs <file.pdf> 1000 --scroll`, with `--pause 300` for reading speed. Full speed goes on as soon as a page is drawn, about 19 pages a second. With a selection dragged along over 100 pages (`--select --last 100 --pause 200`) the peak was 552 MB, and the copy was complete. The fix of ADR-131's decision 8 took the peaks from 1,557 MB and 752 MB to those above.

## Where the time of an OCR page goes (2026-12-31, ADR-142)

A made scan of 200 pages (114 MB) read by Apple Vision in the parse helpers, on an M4 with 16 GB. Times are the range of the run means per page. Another program used the GPU during most runs, so recognition may be faster on a quiet Mac.

| | File read | Transfer to the helper | PDF load | Render | Recognition |
| --- | --- | --- | --- | --- | --- |
| One helper, 6 runs | 22–32 ms | 27–44 ms | 0.1–0.2 ms | 34–51 ms | 923–1,475 ms |
| Five helpers at once, 10 runs | 35–50 ms | 123–188 ms | 0.3–1.5 ms | 87–120 ms | 1,956–2,072 ms |

The measuring program is not in the repository. [ADR-142](decisions.md) has the method, the 10-page scan, and the limits.

## Scans in four languages (2026-12-31, ADR-145)

The ja, zh, ko, and en eval documents drawn as 466 A4 pages at 200 dpi with scan-like wear, read by Apple Vision on an M4 with 16 GB, macOS 27.2.1. Before: Korean, then English. After: Vision detects the language. CER is the character error rate without spaces.

| | CER before | CER after | Hybrid nDCG@10 before | After | Median s/page before | After |
| --- | --- | --- | --- | --- | --- | --- |
| ja | 99.65% | 11.45% | 0.010 | 0.642 | not measured | not measured |
| zh | 99.59% | 1.98% | 0.329 | 0.796 | not measured | not measured |
| ko | 11.74% | 11.75% | 0.655 | 0.648 | 0.970 | 0.954 |
| en | 0.74% | 0.52% | 0.940 | 0.925 | 1.387 | 0.477 |

The measuring program is not in the repository. [ADR-145](decisions.md) has the intervals, the held-out questions, and the limits. [ADR-146](decisions.md) has the numbers for older text encodings.

## Filtered vector search (2026-12-27, ADR-119)

- Machine: Apple M4, 10 cores, 16 GB, macOS 27.2.1, on AC power. A training job of another project ran throughout, so the times are for comparing the two sides only.
- Library: synthetic, 500 documents of 100 chunks each, with random 384-dimension unit vectors.
- Command: a throwaway release-mode example that calls `Db::knn` for the 50 nearest chunks. It is not in the repository.
- The two builds alternated, A-B-B-A-A-B. Each run timed 100 queries per filter in 3 rounds. Each cell is the median over the 9 rounds of a round's median / p95.

| Filter (share of chunks) | Before | After |
| --- | --- | --- |
| None | 29.2 / 33.4 ms | 29.1 / 33.0 ms |
| One folder (90%) | 29.2 / 33.8 ms | 28.9 / 32.6 ms |
| 450 documents (90%) | 29.2 / 33.6 ms | 29.0 / 32.6 ms |
| One folder (10%) | 95.3 / 109.7 ms | 45.5 / 54.5 ms |
| One document (0.2%) | 259.1 / 321.5 ms, too few results | 39.0 / 43.4 ms |

Embedding the query, keyword search, and ranking are not included. ADR-119 says what limits the time.

## Similar documents on the empty Search page (2026-12-27, ADR-127)

- Machine: Apple M4, 10 cores, 16 GB, macOS 27.2.1. No other heavy job ran (load average 1.6 at the start).
- Library: synthetic, 2,000 documents of one chunk each, with random 384-dimension vectors and 20 keywords out of 400. 8 opened documents and 8 favorites, so 6 seeds.
- Command: `cargo test --release --lib -- --ignored --nocapture --test-threads=1 suggestions_from_six`, 3 times. Each run calls `suggested_docs` 15 times.

The medians of the 3 runs were 53, 53, and 59 ms, and single calls took 43 to 74 ms. Scoring the 6 seeds against every document takes 44 to 49 ms of that, and reading the profiles 5 ms. IPC and rendering are not included.

## Scanned pages in the progress (2026-12-27, ADR-128)

Apple M4, 16 GB, macOS 27.2.1, AC power, release builds of `main` (7a6d9a1) and the change, in the order main, change, change, main.

Trap set, small, two rounds: `cargo run --release --example stress_bench -- <corpus> <work> traps --fake-embedder`. Every run stored 2,657 chunks and passed the integrity check.

| Build | First scan, 4 runs in order | Median |
| --- | --- | --- |
| main | 9.6, 7.7, 8.9, 8.8 s | 8.85 s |
| change | 127.9, 9.4, 9.3, 8.7 s | 9.35 s |

- The 127.9 s run was the first run of a new binary. macOS built that binary's Vision cache during about 115 s of it.
- Spotlight used about 90% of one core during all eight runs, so small differences here mean little.

Typed search, one round per language: `cargo run --release --example eval -- --model <model> --rerank mmarco-mMiniLMv2-L12-H384-v1:5:512 --typed <queries> <corpus>`, with `bge-small-en-v1.5` for English and `multilingual-e5-small` for Korean.

| Set | main p95 | change p95 |
| --- | --- | --- |
| English (n=128) | 484.0, 472.9 ms | 467.1, 481.0 ms |
| Korean (n=135) | 477.2, 464.8 ms | 463.8, 493.8 ms |

- The Korean median of the change, 478.8 ms, is above the slowest main run, 477.2 ms. That fails the rule written beforehand. Quality scores are the same in both builds.
- The eval does not start the index queue, so it does not run the code this change adds to it.
- Every run, on both builds, is over the 300 ms budget (issue #284).
- A quiet Mac was confirmed before the English runs only. Another process used about 40% of a core after some runs.

Count query, 200 calls each:

| Pages queued | p50 | p95 | max |
| --- | --- | --- | --- |
| 10,000 | 0.467 ms | 0.541 ms | 0.980 ms |
| 100,000 | 1.832 ms | 1.922 ms | 4.215 ms |

## Typed search latency (2026-12-20, ADR-096)

- Machine: Apple M4, 10 cores, 16 GB, macOS 27.2.1, on AC power, with no other eval or build running.
- Command, from `src-tauri/`: `eval --rerank mmarco-mMiniLMv2-L12-H384-v1:5:512 --typed`, with bge-small-en-v1.5 for en and multilingual-e5-small for ko, and the query and corpus arguments in [evals/README.md](../evals/README.md).
- `main` (461f2d8) and a branch that changes only the eval alternated, A-B-B-A-A-B-B-A, 4 runs each per set. Median p95 of `search_typed` (range):

| Set | `main` | Branch |
|---|---|---|
| en (128 searches) | 312.3 ms (311.4–330.1) | 312.4 ms (311.1–314.1) |
| ko (135 searches) | 272.4 ms (268.2–329.8) | 272.2 ms (270.3–275.5) |

The two sides do not differ. en is over the 300 ms target on both when searches run back to back. After a pause in typing, its p95 stays at 269 to 282 ms. Reranking the top 5 takes most of the time: Hybrid search without it has a p95 of 15 ms on en. Why en is slower than the 288.6 ms recorded in ADR-076 is not known ([#284](https://github.com/skyoo2003/locite/issues/284)).

## Reranking 30 candidates before an answer (2026-12-20, ADR-097)

- Machine: Apple M4, 10 cores, 16 GB, on AC power.
- Command, from `src-tauri/`: `eval --model multilingual-e5-small --rerank <id>:5:512 --answer --ask-depth 5` (or `30`), with the Korean query and corpus arguments in [evals/README.md](../evals/README.md), and `--seed 0`, `1`, and `2` for the answers.

With the default reranker, Korean key facts stated went from a mean of 39.3 of 110 to 38.7 over three seeds, so the app stays at 5. Time to the first token on 8 Korean questions, one run at a time, mean of two runs' p50:

| Reranker | 5 candidates | 30 candidates |
| --- | --- | --- |
| mmarco-mMiniLMv2-L12-H384-v1 (default) | 7.7 s | 8.1 s |
| bge-reranker-v2-m3 | 9.0 s | 13.4 s |
| Qwen3-Reranker-0.6B | 12.1 s | 25.6 s |

## Qwen3-Reranker with whole passages (2026-12-21, ADR-099)

- Machine: Apple M4, 10 cores, 16 GB, on AC power, with no other eval or build running.
- Command, from `src-tauri/`: `eval --model multilingual-e5-small --rerank mmarco-mMiniLMv2-L12-H384-v1:5 --rerank Qwen3-Reranker-0.6B:5:512 --rerank Qwen3-Reranker-0.6B:5:1024 --rerank Qwen3-Reranker-0.6B:30:1024` over the first 20 answerable Korean queries and the Korean corpus arguments in [evals/README.md](../evals/README.md), then again with the `--rerank` options in reverse order.

Whole Hybrid search, the two runs' p50 and p95:

| Reranker | p50 | p95 |
| --- | --- | --- |
| mmarco, top 5 | 0.30 / 0.30 s | 0.38 / 0.40 s |
| Qwen3, top 5, 512 tokens (before) | 4.2 / 4.2 s | 9.3 / 8.2 s |
| Qwen3, top 5, 1024 tokens (now) | 8.5 / 8.6 s | 11.2 / 10.5 s |
| Qwen3, top 30, 1024 tokens | 33.4 / 34.4 s | 40.8 / 41.5 s |

## Answer models (2026-12-19, ADR-090)

`eval --answer --llm <id>` with the default reranker over the en, ko, ja, and zh sets, on an M4 with 16 GB (the commands are in [evals/README.md](../evals/README.md)). Quality is one seed summed over the four sets. Speed is 10 English questions with the model alone on the Mac, two runs. [ADR-090](decisions.md) has three seeds for Phi-4-mini and Gemma 4 E4B.

| Model | Key facts stated (of 293) | No-answer questions answered (of 351) | Whole answer, p50 | Peak resident memory |
| --- | --- | --- | --- | --- |
| Phi-4-mini-instruct (default) | 105 | 26 | 7.9–9.2 s | 4.9 GB |
| Qwen3-4B-Instruct-2507 | 97 | 5 | 9.2–9.3 s | 4.9 GB |
| gemma-4-E2B-it | 220 | 80 | 5.4 s | 5.5 GB |
| gemma-4-E4B-it | 227 | 14 | 9.7–9.8 s | 7.5 GB |

An 8 GB Mac was not measured.

## Page readers on Korean pages (2026-12-19, ADR-093)

`cargo run --release --example read_pages -- <apple | vision model id> <out dir> <file>...` over 38 files: 10 scanned prose pages, 14 ruled tables, 9 handwriting photos (2 of them also turned upright), and 3 form photos, on an M4 with 16 GB. Quality is the share of reference phrases read exactly, in percent. Seconds are two form photos with the Mac otherwise idle.

| Reader | Prose | Tables | Handwriting | Forms | Files stuck repeating | Seconds per photo | Peak resident memory |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Apple Vision (default) | 87.9 | 84.9 | 51.7 | 82.6 | 0 | 0.3 | not measured |
| Qwen3-VL-2B-Instruct | 53.5 | 53.8 | 8.3 | 56.5 | 20 | 9–11 | 2.7 GB |
| Qwen3-VL-4B-Instruct | 51.6 | 72.6 | 11.7 | 71.7 | 3 | 17–22 | 4.2 GB |
| gemma-4-E2B-it-vision | 40.1 | 55.7 | 13.3 | 50.0 | 5 | 15–16 | 4.9 GB |
| gemma-4-E4B-it-vision | 31.8 | 46.2 | 13.3 | 56.5 | 4 | 24–27 | 6.9 GB |

[ADR-093](decisions.md) has the sources, the rule, and the limits.

## EmbeddingGemma 2 (2026-12-17, ADR-081)

The ko set with EmbeddingGemma 2 at 768 and the default reranker, Apple M4 (16 GB). nDCG@10: VectorOnly 0.774, KeywordOnly 0.723, Hybrid 0.809, reranked 0.905, against 0.848, 0.693, 0.792, and 0.866 for Qwen3-Embedding-0.6B at 1024. Latency was not compared, because other benchmarks shared the machine. ADR-081 has the command and the reading.

## Qwen3-Embedding-0.6B at its full width (2026-12-16, ADR-077)

The ko set with Qwen3-Embedding-0.6B and the default reranker, Apple M4 (16 GB). nDCG@10: VectorOnly 0.808 at 384 and 0.848 at 1024, Hybrid 0.804 and 0.792, reranked 0.885 and 0.866. Latency was not compared, because another benchmark ran during the 1024 run. ADR-077 has the command and the reading.

## Trap set: files that break indexers (2026-12-08)

Each trap is a folder under `traps/` whose name starts with its ID. A prompt that changes how one is indexed names the row it changes, then updates the row here with a new run.

- Build: `cargo run --release --example make_corpus -- <out> --traps [--full]` writes `<out>/traps`. Deterministic: the same bytes on every run with the same PDFium build. `--full` adds T09 and T12.
- Run: `/usr/bin/time -l cargo run --release --example stress_bench -- <out> <work> traps [--full] [--fake-embedder]`. It rewrites `<out>/traps`, indexes it, moves T15's file and renames T16's, rescans, and prints how many passages the second scan embedded, how many chunks the renamed file holds, and each file's outcome by trap ID, kind, chunk count, and doc_id. It never prints a file name, so its output can go into an issue.
- CI: `cargo test` runs the stress bench's tests (`test = true` in `Cargo.toml`). One writes the small set twice and compares every byte. The other runs `traps` on the small set with `FakeEmbedder` and the CI PDFium, and fails if a file is left pending, the moved and renamed files do not keep their doc_ids at their new paths, the second scan embeds anything but the renamed file's chunks, T18 is not `failed crashed`, or (on macOS) a T14 image has no chunks after OCR in the sandboxed helper.

| ID | Files | What it tests |
|---|---|---|
| T01 | A `.txt` and a `.png` screenshot named like a macOS screenshot, with U+202F before "PM" | A path that round-trips through the DB, the watcher, open, and reveal |
| T02 | `회의록.txt` with an NFD (decomposed) name | An NFD name on disk against NFC queries and events |
| T03 | An Arabic name, and a name with U+202E (right-to-left override) | Names that display reversed or spoofed |
| T04 | `-rf.txt`, `--help.md` | A path a subprocess could read as a flag |
| T05a | A `.docx` whose zip headers claim 2 GiB uncompressed for a 1 KB paragraph | Trusting a size a header claims |
| T05b | A `.docx` of about 2 MB whose `document.xml` really inflates to 2 GiB | A zip bomb |
| T06 | A `.docx` that is an OLE compound file (D0 CF 11 E0 A1 B1 1A E1) | An encrypted Office file |
| T07 | A `.docx` cut off before its central directory | A truncated zip |
| T08 | A text PDF of 2,000 pages, about 1.5 KB each | A long document |
| T09 | A text PDF of 5,000 pages (`--full` only) | A longer document |
| T10 | A Hangul page: the right image (`tests/fixtures/udhr1-ko.jpg`) under an invisible text layer whose /ToUnicode yields conjoining jamo, initial and vowel swapped in every third syllable | A garbled text layer that NFC repairs only in part |
| T11 | The same for Arabic: letters extract as `?` and U+FFFD | A garbled text layer with letters lost |
| T12 | A 5 GiB sparse `.txt` (`--full` only) | A huge file |
| T13 | `clip_000000.txt` … `clip_000599.txt`, about 120 bytes each | Many tiny machine-named files |
| T14 | `IMG_0001.jpg` … `IMG_0024.jpg`, 1280x800 screenshots of English text | OCR throughput on images |
| T15 | A file moved to another subfolder between the two scans | Move |
| T16 | A file renamed in place between the two scans | Rename |
| T17 | A cloud placeholder (by hand only, below) | A file whose bytes are not on disk |
| T18 | A `.pdf` whose bytes carry a marker on which the bench's parse helper aborts, as PDFium would crash on a hostile PDF | A parser that crashes (ADR-084) |

### Baseline (v0.1.6 + this change)

- Machine: Apple M4, 10 cores, 16 GB, on AC power. Queue defaults. Model bge-small-en-v1.5 on candle CPU. OCR is the macOS Vision engine.
- Full set (`--full`), 642 files: first scan 1,390 s, second scan 4.3 s, peak RSS 2.09 GB, 10,300 chunks, `integrity_check` and the FTS5 check `ok`.
- The same set with `--fake-embedder`: first scan 24.5 s, peak RSS 0.87 GB. Embedding is about 98% of the time, nearly all of it T08 and T09's chunks at about 7.4 chunks/s on the one embed thread.
- T15 and T16 after ADR-059 (2026-12-09), small set, bge-small-en-v1.5: first scan 221 s, second scan 0.1 s, `second scan embedded 2 passages`, which are the 2 chunks of the renamed T16 file under its new name. T15 kept its file name and embedded nothing. Both doc_ids kept, nothing parsed again, `integrity_check` and the FTS5 check `ok`, peak RSS 2.21 GB.
- The small set (no T09 or T12) with `--fake-embedder`: first scan 15.9 s, second scan 0.1 s, peak RSS 1.01 GB. Peak RSS without the model moves by about 0.15 GB between runs, so do not compare those two numbers.

- T05b and T06 after ADR-134 (2026-12-30, macOS 27.2.1), small set with `--fake-embedder`: T05b `too_large`, T06 `encrypted`, and every other row as before. T05b alone ran as `stress_bench <folder with the one file> <work> full` with the default embedding model, twice each, alternating with a folder that holds one small text file. `/usr/bin/time -l` gave the peak RSS. Other evals were running, so no times are given.

"Now" is what this run did. "Later" says what a change to the row would look like. A prompt that changes a row updates both.

| ID | Kind | Now | Later |
|---|---|---|---|
| T01 | txt, png | indexed | Find it by name with a plain space typed for U+202F |
| T02 | txt | indexed | Find it by an NFC name query; the watcher pairs NFD events with the stored row |
| T03 | txt ×2 | indexed | Names shown with bidi isolation, so U+202E cannot spoof an extension |
| T04 | txt, md | indexed | Stays indexed; any new subprocess gets `--` or an absolute path (E05 on Windows and Linux) |
| T05a | docx | **indexed**: the zip crate reads the real 1 KB and ignores the 2 GiB claim | Stays indexed, or failed `corrupted` if the size mismatch is checked |
| T05b | docx | failed `too_large` after 128 MiB of `document.xml` (`max_document_bytes`, ADR-134). Alone, the bench peaked at 411 and 448 MB, against 312 and 313 MB for one small text file; with the 512 MiB limit it was 850 and 850 MB (2026-12-30, below) | Unchanged |
| T06 | docx | failed `encrypted` (ADR-134) | Unchanged |
| T07 | docx | failed `corrupted` | Unchanged |
| T08 | pdf, 2,000 pages | indexed | Lower peak RSS and time; progress by page |
| T09 | pdf, 5,000 pages | indexed | Same as T08 |
| T10 | pdf | **indexed with garbled text**: conjoining jamo, a third of syllables misordered | Garbled layer detected; NFC, or OCR of the page instead |
| T11 | pdf | **indexed with garbled text**: `?` and U+FFFD in place of letters | Garbled layer detected and flagged or OCR'd (OCR reads the Arabic image on macOS 13 and later, ADR-145) |
| T12 | txt, 5 GiB sparse | failed `too_large`, **after hashing all 5 GiB on every scan**: the second scan took 4.3 s instead of 0.1 s | Size checked before the hash; no rehash of a known too-large file |
| T13 | txt ×600 | indexed | Grouped or batched as one source of noise |
| T14 | jpg ×24 | indexed through OCR | OCR scheduling and throughput |
| T15 | txt, moved | Same doc_id; it keeps its file name, so nothing is parsed or embedded, and change history lists it as renamed (ADR-059) | Unchanged |
| T16 | txt, renamed | Same doc_id; nothing is parsed, and its chunks are embedded again under the new name once no file job waits (ADR-059) | Unchanged |
| T17 | placeholder | Not run. Counted by `ScanPlan::placeholders`, then indexed, which downloads it | Skipped and shown as "in the cloud" with no read (E02) |
| T18 | pdf | failed `crashed`; the helper restarts and the other files index (ADR-084) | Unchanged |

Bold marks the behavior a later prompt is expected to change.

### Making a cloud placeholder by hand (T17)

No script can make one, because only the sync provider can. On a Mac signed in to iCloud Drive with "Optimize Mac Storage" on:

1. Copy a text file of made-up content into a folder in iCloud Drive and wait until it shows as uploaded.
2. In Finder, Control-click it and choose "Remove Download". `ls -lO` now shows the `dataless` flag, and `du` shows 0 bytes.
3. Add that folder in the app, or run `stress_bench <folder> <work> full`.

Reading the file makes macOS download it. In tests, `scanner::scan_with` takes a probe that marks any file as a placeholder; `scanner::is_placeholder` is the real one (`SF_DATALESS`). Today a scan only counts placeholders in `ScanPlan::placeholders` and indexes them like other files.

## Search latency while indexing (index scheduler, ADR-019)

- Date: 2026-11-25
- Machine: Apple M4, 10 cores, 16 GB, on AC power. The queue spawns 5 parse workers (`cores / 2`).
- Command: `cargo run --release --example sched_bench -- 60` (needs `scripts/fetch-models.sh`).
- Model: bge-small-en-v1.5 on candle CPU (Accelerate). Hybrid search, limit 10, no reranker.
- Corpus: synthetic `.txt` files of about 3 KB, shuffled sentences from the license texts in `evals/corpus`. A 1,000-document seed folder is indexed first (181 s, 5.5 documents/s at full speed). Then each run indexes a fresh 1,000-document folder while one thread searches every 150 ms for 60 s, cycling 10 queries. Three warm-up searches per run are not counted.
- Latency is the `SearchService::search` call (query embedding, vector KNN, FTS, ranking). It does not include IPC or rendering.

| Run | Plan | Searches | p50 ms | p95 ms | p99 ms | max ms | Documents indexed in the 60 s |
|---|---|---|---|---|---|---|---|
| Scheduler OFF | 5 parse workers, embedding on | 389 | 35 | 49 | 58 | 65 | 290 |
| Scheduler ON, Normal | 2 parse workers, embedding on | 388 | 40 | 49 | 67 | 84 | 294 |
| Scheduler ON, Interactive (search open) | 1 parse worker, embedding held | 388 | 32 | 36 | 38 | 55 | 0 |

Target: p95 at or below 300 ms while indexing. Every run met it, including the run with the scheduler off.

### What the numbers say

- Interactive lowers p95 from 49 to 36 ms and p99 from 58 to 38 ms. With embedding held, a search shares the CPU only with one parser.
- The limit on indexing speed is the single embed thread, not the parse workers. Normal (2 workers) indexed as many documents as OFF (5 workers). Normal costs no throughput on this corpus.
- Interactive indexes nothing until search closes. That is the intended trade. In the app it lasts only while the quick-search window is open.
- The query-first gate in the embedder (then `BertEmbedder`, now `CandleEmbedder`) showed no measurable effect here. A second run with the gate removed (a throwaway patch, not committed) gave a p95 of 45 ms for OFF, 54 ms for Normal, and 37 ms for Interactive. That is within run-to-run noise of the table above. On 10 cores a query's forward pass runs beside a passage batch without waiting for it. The gate is kept for slower machines, where it is not yet measured.

### Not measured

- PDFs and OCR. Parsing them is far heavier than `.txt`, so parse workers would compete with search more than here.
- An 8 GB or M1 Mac, and battery power.
- Latency through the webview (IPC and rendering).
