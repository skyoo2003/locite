# Retrieval eval

`cargo run --example eval` (from `src-tauri/`) indexes `corpus/` into a temporary DB and runs `queries.jsonl` in VectorOnly, KeywordOnly, and Hybrid mode. It needs the embedding models (`scripts/fetch-models.sh`). It prints nDCG@10, Recall@5, MRR@10, and p50/p95 search latency per mode and per query kind.

The Korean set indexes the Korean statutes and the English corpus together, because its mixed Korean-English queries ("GPL 3조") target English documents:

```sh
cargo run --release --example eval -- --model multilingual-e5-small \
  ../eval/ko/queries.jsonl ../eval/ko/corpus ../eval/corpus
```

## Baselines and Loss Rate

`baselines/en.json` and `baselines/ko.json` hold per-query nDCG@10 for each mode on `main`. Pass one with `--baseline` to print the Loss Rate: the share of queries whose nDCG@10 dropped, with each drop listed. A ranking change reports it next to the averages, because fusion can raise the mean while it breaks single queries. Pass `--save` to write a new baseline, and commit it with the change that moves the numbers.

| Set | Model | Mode | nDCG@10 | Recall@5 | MRR@10 |
| --- | --- | --- | --- | --- | --- |
| en (41 answerable) | bge-small-en-v1.5 | VectorOnly | 0.824 | 0.890 | 0.809 |
| | | KeywordOnly | 0.896 | 0.951 | 0.873 |
| | | Hybrid | 0.836 | 0.939 | 0.810 |
| ko (51 answerable) | multilingual-e5-small | VectorOnly | 0.680 | 0.775 | 0.654 |
| | | KeywordOnly | 0.728 | 0.794 | 0.708 |
| | | Hybrid | 0.756 | 0.833 | 0.720 |

## queries.jsonl

One JSON object per line:

```json
{"id":"q01","query":"...","kind":"proper_noun|clause|numeric|concept|no_answer","relevant":[{"file":"gpl-3.0.txt","anchor":"exact phrase"}]}
```

A hit is relevant when its file matches and its chunk contains the anchor (case-insensitive, whitespace-normalized). `no_answer` queries have no relevant chunk and feed the top_score distribution. The eval fails when an anchor is in no chunk of its file, since that query would miss in every mode. nDCG@10 uses binary gain, and one relevant entry counts once.

## Corpus sources

All public texts, copied verbatim.

| File | Source | License |
| --- | --- | --- |
| `gpl-3.0.txt` | GNU GPL v3, this repository's `LICENSE` | Verbatim copying permitted |
| `apache-2.0.txt`, `mit.txt`, `mpl-2.0.txt`, `bsd-2-clause.txt`, `bsl-1.0.txt`, `unlicense.txt`, `cc0-1.0.txt` | License files shipped in crates on crates.io | License texts, verbatim |
| `commonpaper-mutual-nda.md`, `commonpaper-cloud-service-agreement.md`, `commonpaper-sla.md`, `commonpaper-dpa.md` | [Common Paper](https://github.com/CommonPaper) standard agreements | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/), © Common Paper, Inc. |
| `federal-source-code-policy.md` | OMB M-16-21, [WhiteHouse/source-code-policy](https://github.com/WhiteHouse/source-code-policy) `pages/*.md`, concatenated | U.S. Government work, public domain |

### Korean set (`ko/corpus`)

Statutes are not protected works under Article 7 of the Korean Copyright Act. The text comes from [legalize-kr](https://github.com/legalize-kr/legalize-kr), a Markdown mirror of the [National Law Information Center](https://www.law.go.kr), fetched on 2026-12-01 with the YAML front matter removed.

| File | Promulgation | Effective |
| --- | --- | --- |
| `근로기준법.md` | Act No. 21857, 2026-08-04 | 2026-10-02 |
| `개인정보 보호법.md` | Act No. 21910, 2026-09-08 | 2027-03-09 |
| `저작권법.md` | Act No. 22092, 2026-10-20 | 2027-04-21 |
| `주택임대차보호법.md` | Act No. 21065, 2025-10-01 | 2026-01-02 |
| `약관의 규제에 관한 법률.md` | Act No. 20240, 2024-02-06 | 2024-02-09 |
| `전자서명법.md` | Act No. 18479, 2021-10-19 | 2022-10-20 |
