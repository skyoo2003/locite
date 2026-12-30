# Retrieval eval

`cargo run --example eval` (from `src-tauri/`) indexes `corpus/` into a temporary DB and runs `queries.jsonl` in VectorOnly, KeywordOnly, and Hybrid mode. It needs the embedding models (`scripts/fetch-models.sh`). It prints nDCG@10, Recall@5, Precision@5, MRR@10, and p50/p95 search latency per mode and per query kind.

The Korean set indexes the Korean statutes and the English corpus together, because its mixed Korean-English queries ("GPL 3조") target English documents:

```sh
cargo run --release --example eval -- --model multilingual-e5-small \
  ../evals/ko/queries.jsonl ../evals/ko/corpus ../evals/corpus
```

The Korean office set holds what statutes do not: compounds typed as one word, words newer than the dictionary, and prefixes that change a word (ADR-091). It indexes its own documents with the corpora above, so they compete:

```sh
cargo run --release --example eval -- --model multilingual-e5-small \
  ../evals/ko-office/queries.jsonl ../evals/ko-office/corpus ../evals/ko/corpus ../evals/corpus
```

It has no `facts.jsonl`, so it does not run with `--answer`.

The Korean predicate set asks with verbs and adjectives in other forms than the documents use ("차를 빌리려면 어떻게 하나요" for "배차표에 적고 빌린다"). Its 52 queries are in two files. Tune on `tune.jsonl`, and run `held-out.jsonl` only to check a finished change:

```sh
cargo run --release --example eval -- --model multilingual-e5-small \
  ../evals/ko-predicate/tune.jsonl ../evals/ko-predicate/corpus \
  ../evals/ko-office/corpus ../evals/ko/corpus ../evals/corpus
```

It has no `facts.jsonl` either. Precision@5 is the share of the top 5 hits that hold an answer. Most queries have one or two answers, so it cannot pass 0.2 to 0.4; compare it only between runs of one set.

The Word table set asks for a value in a table of a DOCX file, with a few questions about the prose around the tables as a control (ADR-132). Half of its 48 questions are in `held-out/`. Run that half only to check a finished change:

```sh
cargo run --release --example eval -- --model multilingual-e5-small \
  ../evals/docx/queries.jsonl ../evals/docx/corpus ../evals/ko-office/corpus ../evals/corpus
cargo run --release --example eval -- --model multilingual-e5-small \
  ../evals/docx/held-out/queries.jsonl ../evals/docx/corpus ../evals/ko-office/corpus ../evals/corpus
```

Its `facts.jsonl` files are for `--check`. The answer baselines do not cover it. `python3 evals/docx/make.py` writes the DOCX files from the text in `docx/source/`.

The Word numbering set asks for a clause whose number is only in Word's list settings, not in the text (ADR-140). `n01` to `n08` name the clause by its number, and `n09` to `n12` need the clause that another one refers to. Its files stay out of `docx/corpus`, so the scores of that set do not move:

```sh
cargo run --release --example eval -- --model multilingual-e5-small \
  ../evals/docx/numbering/queries.jsonl ../evals/docx/numbering/corpus \
  ../evals/docx/corpus ../evals/ko-office/corpus ../evals/corpus
```

Its `facts.jsonl` is for `--check` too, and `make.py` also writes its files.

The Word notes set asks for facts that are only in a footnote or an endnote (ADR-141). Four of its 8 questions are in Korean and four in English:

```sh
cargo run --release --example eval -- --model multilingual-e5-small \
  ../evals/docx/notes/queries.jsonl ../evals/docx/notes/corpus \
  ../evals/docx/corpus ../evals/ko-office/corpus ../evals/corpus
```

It has a `facts.jsonl` for `--check`, and `make.py` writes its files.

The Japanese and Chinese sets index both corpora together, so Han words shared by the two languages compete:

```sh
cargo run --release --example eval -- --model multilingual-e5-small \
  ../evals/ja/queries.jsonl ../evals/ja/corpus ../evals/zh/corpus
cargo run --release --example eval -- --model multilingual-e5-small \
  ../evals/zh/queries.jsonl ../evals/ja/corpus ../evals/zh/corpus
```

Two more Japanese files ask about the same five statutes in everyday words, as someone who has not read them would ("会社を辞めたのに最後の給料がまだ" for 「労働者の死亡又は退職の場合」). Each holds 20 answerable queries, with the same number per statute and per kind. Tune on `tune.jsonl`, and run `held-out.jsonl` only to check a finished change:

```sh
cargo run --release --example eval -- --model multilingual-e5-small \
  ../evals/ja/tune.jsonl ../evals/ja/corpus ../evals/zh/corpus
cargo run --release --example eval -- --model multilingual-e5-small \
  ../evals/ja/held-out.jsonl ../evals/ja/corpus ../evals/zh/corpus
```

The queries were fixed before any search ran on them. Do not reword, drop, or swap one because of its rank. Fix only an anchor that does not mark the answer, and measure both baselines again when you do. `ja/facts.jsonl` does not cover these queries, so they do not run with `--answer`.

`ja/mixed-held-out/` and `zh/mixed-held-out/` hold 30 answerable queries each, 6 per statute, half in the statute's words and half in everyday words (ADR-111). They are the held-out half of `ja/queries.jsonl` and `zh/queries.jsonl`, whose 30 queries are the half to tune on: run them only to check a finished change. One query moves a half by up to 0.033, and both halves together by up to 0.017:

```sh
cargo run --release --example eval -- --model multilingual-e5-small \
  ../evals/ja/mixed-held-out/queries.jsonl ../evals/ja/corpus ../evals/zh/corpus
cargo run --release --example eval -- --model multilingual-e5-small \
  ../evals/zh/mixed-held-out/queries.jsonl ../evals/ja/corpus ../evals/zh/corpus
```

Do not confuse them with `ja/held-out.jsonl`, the older set in everyday words only. They have a `facts.jsonl` for `--check`, but the answer baselines do not cover them.

After each mode, the eval prints the scores by expected document, with the change against `--baseline`. Read it before you trust a mean: a change that comes from one statute only says little about the others. A set outside this checkout's `evals/` shows `document 1` instead of the file name.

`--rerank <id>[:<top n>[:<max tokens>]]` adds a Hybrid run through that reranker over the same index, compared against the baseline's Hybrid run; repeat it to compare settings without indexing again. The app's default is `--rerank mmarco-mMiniLMv2-L12-H384-v1:5:512` (ADR-040). Without a max tokens, each reranker gets the app's limit: 512, or 1024 for `Qwen3-Reranker-0.6B`, whose tokenizer needs more tokens for a Korean or Japanese chunk (ADR-099). Reranker weights go in `models/{id}/` like the embedding models.

`--typed` adds a run per `--rerank` along the path of a search as the user types: `search_typed`, which shows results after the top 5, then `refine`, which scores the rest of the top 30 (ADR-063). Its scores are those of the final order. It prints the latency of both steps, and of a typed search after a pause, without and with a `refine` that a keystroke stopped. Compare latencies only between runs that alternate on an idle Mac on AC power: one binary's p95 drifted from 260 to 379 ms over three rounds on battery.

`ms-marco-MiniLM-L6-v2` and `jina-reranker-v1-tiny-en` also load for `--rerank` and `rerank_bench`, from `models/{id}/` without catalog pins (`examples/shared/bert_reranker.rs`). They are English-only and not in the app. ADR-051 holds their numbers.

`--weights <relevance>,<similarity>,<bm25>,<gram>,<proximity>,<quality>,<recency>` adds Hybrid runs with those ranking weights over the same index, without and with each `--rerank`, named `Hybrid@<spec>` and compared against the baseline's run of the same name without `@<spec>`. Without it, every query is ordered by the app's weights, `1,0.2,0.1,0.05,0.1,0.05,0.01` (ADR-095).

The queries j01 to j20 and z01 to z20 were written while reading the statutes, so they share more words with their answers than real queries would, which flatters the keyword path.

`--answer` also asks the answer model (`models/Phi-4-mini-instruct/`) every query through Hybrid search with the first `--rerank`, the evidence gate, and the citation guard, as the app does. It prints how many answerable queries got an answer and how many cite a file that answers them, how many no-answer queries were refused, and the time to the first token and sentence. Set `EVAL_ANSWERS=1` to print each raw reply. `--seed <n>` samples the answers from another seed. It also prints the share of reply sentences that carry a citation, before the guard: absolute rule 7 drops every other sentence, so a prompt that lowers this share loses answers. It splits the answered queries into own words, copied (every sentence shown is word for word in a source it cites, or one echoes a `<source>` tag), and source listings, because a prompt can raise answered by pasting sources (ADR-067). It also counts the dropped sentences that would pass if they cited one other source, and lists the answerable queries left with no answer that way, because the model often cites the wrong number (ADR-072). The guard moves such a sentence to the source that holds most of its words when that source passes and names every word of the question (ADR-078), so the count holds the sentences it does not move and the moved ones that the support check drops. The guard compares only terms and numbers, so that count is an upper bound. A copied clause can still be the right answer, so read the replies before judging a change. `EVAL_REPLIES=<file>` saves the raw replies, or replays them through the guard and the counts when the file exists. The replay still loads the model for the support check (ADR-074), so the time it reports is search and that check. `EVAL_CLAIMS=<file>` writes each shown answer with the sources it cites, and `cargo run --release --example check_bench -- <file>` runs the support check alone over them and prints each verdict and its time. `--neighbors` widens each answer source with the chunks before and after it in its document, the wider sources of ADR-060. A run repeats exactly, so one run is one sample: compare a change over several seeds (ADR-060). `--source-tokens <n>` trims the sources to `n` tokens instead of the app's budget (ADR-062). `--max-sources <n>` keeps the first `n` sources instead of the app's 6, with the evidence level still judged before the cut (ADR-109). `--supply missing` puts the expected passages that the search did not find in place of the lowest other sources, and `--supply only` leaves the expected passages alone in the prompt (ADR-110). Both ask the model whatever the evidence level, and neither changes a no-answer question. Compare the key facts of a run without it, with `missing`, and with `only`: a gain at the first step is what the search loses, and a gain at the second is what the other sources cost. `--ask-depth <n>` reranks `n` candidates instead of 5 before the model reads the sources, with the evidence level still judged on the first 5 (ADR-097). `--no-references` searches without following references (ADR-075), to compare against a run that follows them. The `expected passages in the sources` line counts the expected passages that reached the model and the questions whose first source is one, so you can tell a search miss from an answer miss. Each answer takes about 9 s on an M4. Run it on AC power under `caffeinate -i`: when the Mac sleeps, Metal work stalls and the latencies of that run are meaningless.

### Is the answer true?

Citing the right file says nothing about what the sentence claims. `--answer` therefore also checks each shown answer against the key facts in `facts.jsonl`, the file beside `queries.jsonl` (ADR-071). The check matches text. No model judges an answer.

From a clean checkout, these fetch what the eval needs. Everything after them runs offline:

```sh
bash scripts/fetch-pdfium.sh            # the build links it
bash scripts/fetch-models.sh --answer   # embedding models, default reranker, answer model
cd src-tauri
caffeinate -i cargo run --release --example eval -- --model bge-small-en-v1.5 \
  --rerank mmarco-mMiniLMv2-L12-H384-v1:5:512 --answer \
  --save-answers ../evals/baselines/en-answers.jsonl ../evals/queries.jsonl ../evals/corpus
```

To measure another answer model, fetch it with `bash scripts/fetch-models.sh <id>` and add `--llm <id>` (ADR-090). For the other languages, use the model, queries, and corpora of their commands above. Run at most two answer evals at once on a 16 GB Mac.

The `-- key facts --` block reports, for one language:

| Metric | Meaning |
| --- | --- |
| Key facts stated | Key facts that the shown answer states, of all key facts of the answerable questions. A refused question states none. The second number counts answered questions only. |
| Sentences whose citation holds the stated fact | Shown sentences that state a key fact and cite an expected chunk that contains it. A sentence that states several needs all of them in the expected chunks it cites. An expected chunk is one that contains the question's anchor. |
| Refusal precision | Refused questions that no document answers, of all refused questions. |
| Refusal recall | Refused questions that no document answers, of all such questions. |
| Needs several documents | The answer metrics over the questions whose `relevant` names two or more files. |

A refusal is any reply that shows no sentence: the evidence gate stopped it, the model said NOT_FOUND, or the citation guard dropped every sentence. Weak evidence is asked anyway, as above. The `failed` lines list the questions behind each number by ID.

Know these limits before you act on a number:

- A true sentence that states no key fact counts against the sentence share. So does a fact in a spelling that `facts.jsonl` does not list.
- The script does not understand a sentence. One that states a key fact and gets something else wrong passes. So does one that gives a fact as the answer to the wrong half of a question, such as the period of one document for the other. The share of key facts stated shows the half that is missing.
- A flagged sentence may still cite a passage with the same words. Only a passage that answers the question counts: "two years" from another clause does not support the answer.
- Precision depends on how many no-answer questions a set has. Compare it only between runs of the same set.

The block and `--save-answers` hold IDs and counts, with no query, reply, or file name, so you can paste them into an issue. `EVAL_ANSWERS=1`, `EVAL_REPLIES`, and `EVAL_CLAIMS` do print or save replies, and `EVAL_CLAIMS` saves source text too.

Baseline of the app at ad45ac6, measured on 2026-12-24 (M4, default seed, the commands above, two at a time). `baselines/{en,ko,ja,zh}-answers.jsonl` hold it per question:

| Set | Answered | Key facts stated | of answered questions | Sentences whose citation holds the stated fact | Refusal precision | Refusal recall |
| --- | --- | --- | --- | --- | --- | --- |
| en | 31 of 69 | 38 of 124 (31%) | 38 of 56 (68%) | 25 of 41 (61%) | 87 of 125 (70%) | 87 of 87 (100%) |
| ko | 46 of 79 | 45 of 147 (31%) | 45 of 90 (50%) | 30 of 77 (39%) | 72 of 105 (69%) | 72 of 84 (86%) |
| ja | 27 of 58 | 21 of 94 (22%) | 21 of 41 (51%) | 20 of 34 (59%) | 82 of 113 (73%) | 82 of 90 (91%) |
| zh | 19 of 58 | 17 of 105 (16%) | 17 of 31 (55%) | 12 of 20 (60%) | 81 of 120 (68%) | 81 of 90 (90%) |

Questions that need several documents, also counted above:

| Set | Answered | Key facts stated | Sentences whose citation holds the stated fact |
| --- | --- | --- | --- |
| en | 8 of 20 | 8 of 40 | 8 of 10 |
| ko | 11 of 21 | 9 of 42 | 9 of 14 |
| ja | 5 of 20 | 4 of 40 | 4 of 7 |
| zh | 2 of 20 | 1 of 40 | 1 of 2 |

This is one seed. Compare a change over several. The default seed is the app's own, not 0, so a run with `--seed 0` does not match these files. The shares are lower than in the baseline of 2026-12-18 because the new questions are harder, not because the app got worse (ADR-111).

## Reranker device trials (ADR-064)

On Apple Silicon, follow the build setup in [CONTRIBUTING.md](../CONTRIBUTING.md).
Install the three files listed for `mmarco-mMiniLMv2-L12-H384-v1` in
`models/catalog.json` under `models/mmarco-mMiniLMv2-L12-H384-v1/`. For `bge`, do the
same with `bge-reranker-v2-m3`. The scripts do not fetch weights. Use AC power and an
idle machine. From the repository root, run

```sh
caffeinate -i bash scripts/bench-rerank.sh timing
caffeinate -i bash scripts/bench-rerank.sh timing bge
```

This compares F32 on CPU and Metal at 5 and 30 pairs, serially and in a single
batch. Each pair fills 512 tokens including the query and special tokens. Each
case reports load time (device creation, file reads, hashes, parsing and weight
upload), then nearest-rank p50 and p95 over 30 calls (20 for `bge`) after one warm-up. Scoring
includes tokenization, padding, transfers and reading the logits back. Record
the maximum resident set size from macOS `/usr/bin/time -l` in bytes for each
process. This includes load and host allocations and is not a GPU allocation
counter. Separate `--check` runs print maximum absolute logit error and ordering
agreement against the app's serial CPU scorer for both full and mixed lengths.

To try smaller batches or short inputs, run from `src-tauri/` with the same model ID

```sh
cargo run --release --features bench-metal --example rerank_bench -- \
  mmarco-mMiniLMv2-L12-H384-v1 --trial metal:8 --pairs 30 --tokens 128 --runs 50
```

`--trial` takes `cpu:N` or `metal:N` with a positive batch size. `--pairs` takes
5 or 30, `--tokens` takes 64, 128, 256 or 512, and `--runs` must be at least 20.
A Metal error fails the run. Without trial options, the original word-count
benchmark still runs.

For ranking and contention, also install the two baseline embedding models and
the catalog's Phi-4-mini answer model. From the repository root, repeat for the
batch sizes under consideration

```sh
caffeinate -i bash scripts/bench-rerank.sh eval cpu:1
caffeinate -i bash scripts/bench-rerank.sh eval metal:8
caffeinate -i bash scripts/bench-rerank.sh eval metal:1 bge ja ja-tune ja-held-out
```

Set names after the model limit the run to those sets, for a slow model.

For each set in `baselines/`, `eval --trial` with `--baseline` requires the exact reranked
mode, embedding model, query IDs and per-query nDCG@10 (tolerance 1e-9).
The reference is a fresh CPU run at both depths, which also compares its top 5 with
the checked-in scores. Those hold mmarco only, so ignore that comparison for `bge`.
Trials list both gains and drops by query ID. If any score changes beyond the
tolerance, the script finishes both depths, the generation measurements and
all the sets before exiting with status 3. Missing references, mismatched
query sets and execution errors still stop the run immediately. Run `--typed`
separately from `--trial`.

The ordinary Hybrid run measures complete search without a deadline. The
additional `--during-generation` run, on en, ko, ja and zh, times `search_typed` with
its actual deadline, first idle and then during local decode of a fixed synthetic
prompt, and then the complete search without a deadline during the same decode.
Check the reranked count alongside p95. A fast fused fallback does not mean
the top 30 fit. Decode rate is approximate, from retokenizing text emitted
during the timed searches. No generated text is printed.

## Report for a pull request

`--report <out.md>` writes the run as Markdown. With `--baseline`, it puts the baseline beside it: the mean change of each score over the queries both runs share, the 95% interval of the nDCG@10 change, the Loss Rate, and the queries that dropped or rose. Paste it into the pull request of a ranking, parsing, or answer change. From `src-tauri/`:

```sh
caffeinate -i cargo run --release --example eval -- --model multilingual-e5-small \
  --rerank mmarco-mMiniLMv2-L12-H384-v1:5:512 --typed --answer \
  --baseline ../evals/baselines/ko.json --report /tmp/ko.md \
  ../evals/ko/queries.jsonl ../evals/ko/corpus ../evals/corpus
```

With `--answer`, it also reads the key facts beside the baseline, `ko-answers.jsonl` for `ko.json`. Without that file it shows those of this run alone. `–` means that a run does not have the number. `--report` does not run with `--trial`.

The report names the set only when the queries are in this checkout's `evals/`, and calls any other file `custom`. It holds question IDs, numbers, the models, the commit, the date, and the machine (chip, cores, memory, macOS version, power source), with no query, reply, file name, or path.

To measure both sides yourself, use one git worktree per side, because the report takes the commit from the checkout that built the eval. Both worktrees need `models/` and need a commit that has `--report`. Run the old side with `--save /tmp/old.json` and `--save-answers /tmp/old-answers.jsonl`, and the new side with `--baseline /tmp/old.json --report /tmp/ko.md`. A latency difference shows only when both runs name the same machine, and even then it supports a claim only when the two sides alternate on an idle Mac on AC power. The answers come from one seed, which is one sample.

## Baselines and Loss Rate

`baselines/{en,ko,ko-office,ko-predicate-tune,ko-predicate-held-out,ja,ja-tune,ja-held-out,ja-mixed-held-out,zh,zh-mixed-held-out,docx,docx-held-out,docx-numbering,docx-notes}.json` hold per-query nDCG@10 for each mode on `main`, for the default reranked run under `Hybrid+<id>:<top n>:<max tokens>`, and for its final order in the app under `Typed+<id>:<top n>:<max tokens>` (`--typed`). Pass one with `--baseline` to print the Loss Rate: the share of queries whose nDCG@10 dropped, with each drop listed. A ranking change reports it next to the averages, because fusion can raise the mean while it breaks single queries. Pass `--save` to write a new baseline, and commit it with the change that moves the numbers.

The nDCG@10 change comes with its 95% interval, on the console and in the report. It is a paired bootstrap: the questions are drawn again 4,000 times, each with its old and new score together, from a fixed seed, so two runs print the same interval. When it holds 0, the set is too small or the change too uneven to tell from chance. Most sets here have 20 to 60 questions, so that will be common. The interval does not replace the criteria you fix before a run. It covers which questions were asked, not the seeds of the answer model.

`--save` also writes Recall@5 and the reciprocal rank per query, the p50 and p95 latency of each mode, and where the run was measured (commit, machine, date). A baseline without them still loads, and the report shows `–` for what it lacks.

| Set | Model | Mode | nDCG@10 | Recall@5 | MRR@10 |
| --- | --- | --- | --- | --- | --- |
| en (41 answerable) | bge-small-en-v1.5 | VectorOnly | 0.824 | 0.890 | 0.809 |
| | | KeywordOnly | 0.896 | 0.951 | 0.873 |
| | | Hybrid | 0.909 | 0.963 | 0.898 |
| | | Hybrid + mMiniLM reranker, top 5 | 0.940 | 0.976 | 0.927 |
| | | + refine to top 30 (final order in the app) | 0.940 | 0.976 | 0.927 |
| ko (51 answerable) | multilingual-e5-small | VectorOnly | 0.680 | 0.775 | 0.654 |
| | | KeywordOnly | 0.749 | 0.814 | 0.729 |
| | | Hybrid | 0.660 | 0.676 | 0.639 |
| | | Hybrid + mMiniLM reranker, top 5 | 0.815 | 0.843 | 0.793 |
| | | + refine to top 30 (final order in the app) | 0.930 | 1.000 | 0.907 |
| ko-office (60 answerable) | multilingual-e5-small | VectorOnly | 0.885 | 0.900 | 0.865 |
| | | KeywordOnly | 0.994 | 1.000 | 0.992 |
| | | Hybrid | 0.958 | 0.983 | 0.944 |
| | | Hybrid + mMiniLM reranker, top 5 | 0.966 | 0.983 | 0.956 |
| | | + refine to top 30 (final order in the app) | 0.977 | 1.000 | 0.969 |
| ko-predicate, tune (26 answerable) | multilingual-e5-small | VectorOnly | 0.852 | 0.846 | 0.839 |
| | | KeywordOnly | 0.898 | 0.942 | 0.879 |
| | | Hybrid | 0.912 | 0.923 | 0.902 |
| | | Hybrid + mMiniLM reranker, top 5 | 0.935 | 0.923 | 0.928 |
| | | + refine to top 30 (final order in the app) | 0.975 | 0.981 | 0.981 |
| ko-predicate, held out (26 answerable) | multilingual-e5-small | VectorOnly | 0.882 | 0.936 | 0.883 |
| | | KeywordOnly | 0.913 | 0.955 | 0.910 |
| | | Hybrid | 0.962 | 0.974 | 0.981 |
| | | Hybrid + mMiniLM reranker, top 5 | 0.980 | 0.974 | 1.000 |
| | | + refine to top 30 (final order in the app) | 0.985 | 0.974 | 1.000 |
| ja (30 answerable) | multilingual-e5-small | VectorOnly | 0.725 | 0.767 | 0.711 |
| | | KeywordOnly | 0.685 | 0.733 | 0.659 |
| | | Hybrid | 0.704 | 0.767 | 0.683 |
| | | Hybrid + mMiniLM reranker, top 5 | 0.846 | 0.900 | 0.828 |
| | | + refine to top 30 (final order in the app) | 0.818 | 0.867 | 0.792 |
| ja, mixed, held out (30 answerable) | multilingual-e5-small | VectorOnly | 0.577 | 0.633 | 0.558 |
| | | KeywordOnly | 0.474 | 0.500 | 0.454 |
| | | Hybrid | 0.617 | 0.633 | 0.611 |
| | | Hybrid + mMiniLM reranker, top 5 | 0.571 | 0.633 | 0.550 |
| | | + refine to top 30 (final order in the app) | 0.560 | 0.567 | 0.529 |
| ja, everyday words, tune (20 answerable) | multilingual-e5-small | VectorOnly | 0.203 | 0.300 | 0.171 |
| | | KeywordOnly | 0.036 | 0.050 | 0.017 |
| | | Hybrid | 0.149 | 0.150 | 0.133 |
| | | Hybrid + mMiniLM reranker, top 5 | 0.174 | 0.200 | 0.150 |
| | | + refine to top 30 (final order in the app) | 0.222 | 0.250 | 0.212 |
| ja, everyday words, held out (20 answerable) | multilingual-e5-small | VectorOnly | 0.219 | 0.300 | 0.193 |
| | | KeywordOnly | 0.000 | 0.000 | 0.000 |
| | | Hybrid | 0.182 | 0.200 | 0.175 |
| | | Hybrid + mMiniLM reranker, top 5 | 0.325 | 0.350 | 0.317 |
| | | + refine to top 30 (final order in the app) | 0.222 | 0.200 | 0.185 |
| zh (30 answerable) | multilingual-e5-small | VectorOnly | 0.789 | 0.900 | 0.751 |
| | | KeywordOnly | 0.831 | 0.867 | 0.819 |
| | | Hybrid | 0.867 | 0.933 | 0.844 |
| | | Hybrid + mMiniLM reranker, top 5 | 0.921 | 0.933 | 0.917 |
| | | + refine to top 30 (final order in the app) | 0.921 | 0.933 | 0.917 |
| zh, mixed, held out (30 answerable) | multilingual-e5-small | VectorOnly | 0.714 | 0.833 | 0.672 |
| | | KeywordOnly | 0.649 | 0.700 | 0.621 |
| | | Hybrid | 0.785 | 0.833 | 0.769 |
| | | Hybrid + mMiniLM reranker, top 5 | 0.831 | 0.867 | 0.819 |
| | | + refine to top 30 (final order in the app) | 0.785 | 0.767 | 0.762 |
| docx (24 answerable) | multilingual-e5-small | VectorOnly | 0.803 | 0.833 | 0.792 |
| | | KeywordOnly | 0.954 | 1.000 | 0.938 |
| | | Hybrid | 0.985 | 1.000 | 0.979 |
| | | Hybrid + mMiniLM reranker, top 5 | 1.000 | 1.000 | 1.000 |
| | | + refine to top 30 (final order in the app) | 1.000 | 1.000 | 1.000 |
| docx, held out (24 answerable) | multilingual-e5-small | VectorOnly | 0.813 | 0.917 | 0.778 |
| | | KeywordOnly | 0.873 | 0.958 | 0.844 |
| | | Hybrid | 0.920 | 1.000 | 0.894 |
| | | Hybrid + mMiniLM reranker, top 5 | 0.954 | 1.000 | 0.939 |
| | | + refine to top 30 (final order in the app) | 0.949 | 0.958 | 0.933 |
| docx, numbering (12 answerable) | multilingual-e5-small | VectorOnly | 0.749 | 0.750 | 0.722 |
| | | KeywordOnly | 0.833 | 0.917 | 0.806 |
| | | Hybrid | 0.897 | 1.000 | 0.861 |
| | | Hybrid + mMiniLM reranker, top 5 | 0.875 | 0.917 | 0.861 |
| | | + refine to top 30 (final order in the app) | 0.875 | 0.917 | 0.861 |
| docx, notes (8 answerable) | multilingual-e5-small | VectorOnly | 1.000 | 1.000 | 1.000 |
| | | KeywordOnly | 0.938 | 1.000 | 0.917 |
| | | Hybrid | 1.000 | 1.000 | 1.000 |
| | | Hybrid + mMiniLM reranker, top 5 | 1.000 | 1.000 | 1.000 |
| | | + refine to top 30 (final order in the app) | 1.000 | 1.000 | 1.000 |

The everyday Japanese sets score low because their words are not in the statutes. Asked with the words of its anchor, each of the 40 answers but one is in the top 10 of KeywordOnly (nDCG@10 0.947, 2026-12-20). One query moves the mean of a set by up to 0.05, and KeywordOnly has no room to drop, so read the queries that moved and not only the mean.

In the mixed Japanese held-out set the reranker lowers Hybrid from 0.617 to 0.571. The 15 questions in the statute's words gain (0.833 to 0.933) and the 15 in everyday words lose (0.400 to 0.208). Read both halves of a set, because the mean hides that.

In the Word table set, all 40 table questions rank first in the final order, so it can show a loss but no further gain. Its 8 questions about prose are too few to tell a small change.

## queries.jsonl

One JSON object per line:

```json
{"id":"q01","query":"...","kind":"proper_noun|clause|numeric|concept|compound|new_word|prefix|predicate|multi_doc|reference|no_answer","relevant":[{"file":"gpl-3.0.txt","anchor":"exact phrase"}]}
```

A hit is relevant when its file matches and its chunk contains the anchor (case-insensitive, whitespace-normalized). `no_answer` queries have no relevant chunk and feed the top_score distribution and the evidence level counts (ADR-066, ADR-068, ADR-069). Add fresh ones before you change the evidence gate, and fix the rule before you run them. The eval fails when an anchor is in no chunk of its file, since that query would miss in every mode. nDCG@10 uses binary gain, and one relevant entry counts once.

A `multi_doc` query needs two or more documents, and `relevant` names each of them. Only `--answer` asks these, so adding one does not move the nDCG baselines.

A `reference` query describes one passage, and its key facts sit only in another passage that the first one names, such as an article by its number (ADR-104). `relevant` holds the named passage. Only `--answer` asks these too. Add one only when, with `--no-references`, the naming passage is in the top 5, the named passage is not among the sources the model reads, and no source states a key fact. Do not look at the ranks or answers with references followed while you choose.

### Add a question

Each new question must be answerable from one passage, or, for `multi_doc`, from one passage of each document (ADR-111). Fix the questions before any search runs on them:

1. Choose a passage and read the 4 passages nearest to it. `--near <file>[:<chunk>]` prints them as JSON lines: 2 by the stored vector and 2 by keyword search, without the passage's own article. Without a chunk number it does so for every chunk of the file. Repeat it to ask for several at once, since each run indexes the corpora first. It takes no question, so you cannot see a question's rank while you write it:

   ```sh
   cargo run --release --example eval -- --model multilingual-e5-small \
     --near 労働基準法.md:3 --near 著作権法.md ../evals/ja/corpus ../evals/zh/corpus
   ```

2. Write a question that none of the 4 answers, and its key facts.
3. Run the checks. They stop before any search. `--answer` runs them too:

   ```sh
   cargo run --release --example eval -- --model multilingual-e5-small --check \
     ../evals/ja/queries.jsonl ../evals/ja/corpus ../evals/zh/corpus
   ```

   The check fails when a neighbor of the expected passage holds all the key facts as well. For `multi_doc`, it compares each passage's neighbors with the facts of that passage alone. Reword the question, or add the neighbor to `relevant` when it answers the question too. Questions up to q142, k149, j124, and z124 are older than this check, so it only lists them.
4. Commit the questions, and only then run a search. Do not reword or drop one because of its rank.

A Chinese chunk holds several articles and overlaps the next one, so `--near` leaves out the chunks right before and after it. The same goes for a document without numbered sections. Read those two yourself.

## facts.jsonl

One JSON object per answerable query, written by hand from the corpus:

```json
{"id":"q39","facts":[["three years","3 years"],["spare parts","customer support"]]}
```

Each entry of `facts` is one fact, given as the spellings that count for it. Case and line breaks do not matter, and neither do spaces next to Korean, Japanese, or Chinese characters. "7 days" does not match "17 days". Choose words that the question does not contain, so that an answer that repeats the question states nothing. `--answer` fails before it asks the model when an answerable query has no facts, when a fact is in no expected chunk, or when a `multi_doc` query has no fact from one of its documents.

## Corpus sources

All public texts, copied verbatim, except the Korean office, Korean predicate, and Word table sets, which are synthetic.

| File | Source | License |
| --- | --- | --- |
| `gpl-3.0.txt` | GNU GPL v3, this repository's `LICENSE` | Verbatim copying permitted |
| `apache-2.0.txt`, `mit.txt`, `mpl-2.0.txt`, `bsd-2-clause.txt`, `bsl-1.0.txt`, `unlicense.txt`, `cc0-1.0.txt` | License files shipped in crates on crates.io | License texts, verbatim |
| `commonpaper-mutual-nda.md`, `commonpaper-cloud-service-agreement.md`, `commonpaper-sla.md`, `commonpaper-dpa.md` | [Common Paper](https://github.com/CommonPaper) standard agreements | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/), © Common Paper, Inc. |
| `federal-source-code-policy.md` | OMB M-16-21, [WhiteHouse/source-code-policy](https://github.com/WhiteHouse/source-code-policy) `pages/*.md`, concatenated | U.S. Government work, public domain |

### Korean set (`ko/corpus`)

Statutes are not protected works under Article 7 of the Korean Copyright Act. The text comes from [legalize-kr](https://github.com/legalize-kr/legalize-kr), a Markdown mirror of the [National Law Information Center](https://www.law.go.kr), fetched on 2026-12-01 with the YAML front matter removed. Its README licenses the statute text as a Korean government public work and the repository's structure and metadata under MIT. The metadata (the front matter) is not kept; the Markdown headings that remain follow the statute's own chapters and articles.

| File | Promulgation | Effective |
| --- | --- | --- |
| `근로기준법.md` | Act No. 21857, 2026-08-04 | 2026-10-02 |
| `개인정보 보호법.md` | Act No. 21910, 2026-09-08 | 2027-03-09 |
| `저작권법.md` | Act No. 22092, 2026-10-20 | 2027-04-21 |
| `주택임대차보호법.md` | Act No. 21065, 2025-10-01 | 2026-01-02 |
| `약관의 규제에 관한 법률.md` | Act No. 20240, 2024-02-06 | 2024-02-09 |
| `전자서명법.md` | Act No. 18479, 2021-10-19 | 2022-10-20 |

### Korean office set (`ko-office/corpus`)

Twelve synthetic documents written for this repository, under its license. The company, rules, amounts, and events in them are made up.

### Korean predicate set (`ko-predicate/corpus`)

Eight synthetic documents written for this repository, under its license, on topics close to each other, so that several passages share the nouns of a query.

### Word table set (`docx/corpus`)

Six synthetic Word files written for this repository, under its license: three in English and three in Korean. The companies, people, places, and amounts in them are made up. In the five long tables, the first 22 rows were typed by hand and a script filled in about 38 more.

### Word numbering set (`docx/numbering/corpus`)

Three synthetic Korean contracts written for this repository, under its license, with 20 articles each. The companies, people, places, and amounts in them are made up.

### Word notes set (`docx/notes/corpus`)

Four synthetic Word files written for this repository, under its license: two in Korean and two in English, with 12 footnotes and endnotes in all. The companies, people, places, and amounts in them are made up.

### Japanese set (`ja/corpus`)

Statutes are not protected works under Article 13 of the Japanese Copyright Act. The text comes from the [e-Gov law API](https://laws.e-gov.go.jp) (v1 `lawdata`), fetched on 2026-12-01 and converted to Markdown: main provisions only, without supplementary provisions or tables.

| File | Law ID |
| --- | --- |
| `個人情報の保護に関する法律.md` | 415AC0000000057 |
| `著作権法.md` | 345AC0000000048 |
| `労働基準法.md` | 322AC0000000049 |
| `消費者契約法.md` | 412AC0000000061 |
| `公益通報者保護法.md` | 416AC0000000122 |

### Chinese set (`zh/corpus`)

Laws are not protected under Article 5 of the Copyright Law of the People's Republic of China. The text comes from [LawRefBook/Laws](https://github.com/LawRefBook/Laws), a Markdown mirror of the [National Database of Laws and Regulations](https://flk.npc.gov.cn), fetched on 2026-12-01 with its `<!-- INFO END -->` marker removed. The mirror states no license of its own. The files keep only the statute text, with Markdown headings that follow the law's own chapters.

| File | Version |
| --- | --- |
| `中华人民共和国著作权法.md` | 2020-11-11 |
| `中华人民共和国个人信息保护法.md` | 2021-08-20 |
| `中华人民共和国劳动合同法.md` | 2012-12-28 |
| `中华人民共和国消费者权益保护法.md` | 2013-10-25 |
| `中华人民共和国数据安全法.md` | 2021-06-10 |

## Conflict eval

`conflicts.jsonl` holds 20 synthetic clause pairs in English and Korean, 10 that state different values of one unit (`"conflict": true`) and 10 that do not: same value in another format, different subjects, section numbers, unrelated clauses. They were written before the ConflictDetector existed and are never tuned against. `cargo test held_out_conflict -- --nocapture` (from `src-tauri/`) prints precision and recall of `synthesizer::conflicts_between`, and fails below 0.8 precision, the point at which the [Possible conflict] badge must default to off (ADR-049).
