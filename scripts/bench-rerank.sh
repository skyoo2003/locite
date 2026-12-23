#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# ADR-064. Run from an idle Apple Silicon Mac on AC power. Uses only installed models.
set -euo pipefail
cd "$(dirname "$0")/../src-tauri"
bin=${CARGO_TARGET_DIR:-target}/release/examples

usage() {
  echo "usage: bash scripts/bench-rerank.sh timing [mmarco|bge] | eval <cpu:1|metal:8> [mmarco|bge [<set>...]]" >&2
  exit 2
}
model() {
  runs=30
  case "$1" in
    mmarco) id=mmarco-mMiniLMv2-L12-H384-v1 ;;
    bge) id=bge-reranker-v2-m3 runs=20 ;; # about 11 s a call at 30 pairs
    *) usage ;;
  esac
}

case "${1:-}" in
  timing)
    model "${2:-mmarco}"
    cargo build --locked --release --features bench-metal --example rerank_bench
    for pairs in 5 30; do
      for batch in 1 "$pairs"; do
        for device in cpu metal; do
          args=("$id" --pairs "$pairs" --tokens 512 --runs "$runs" --trial "$device:$batch")
          # One process per case. Loading the CPU reference would inflate peak RSS.
          /usr/bin/time -l "$bin/rerank_bench" "${args[@]}"
          "$bin/rerank_bench" "${args[@]}" --check
        done
      done
    done
    ;;
  eval)
    trial=${2:?supply the device and batch size, e.g. metal:8}
    model "${3:-mmarco}"
    only=" ${*:4} " # every set when blank
    cargo build --locked --release --features bench-metal --example eval
    tmp=$(mktemp -d)
    trap 'rm -f "$tmp/reference.json"; rmdir "$tmp"' EXIT
    status=0
    run_trial() {
      # eval exits 3 after measuring a score change. Other failures invalidate the run.
      local code
      "$bin/eval" "$@" --trial "$trial" || {
        code=$?
        if [[ $code != 3 ]]; then exit "$code"; fi
        status=$code
      }
    }
    check_set() {
      local set=$1
      shift
      [[ -z ${only// /} || $only == *" $set "* ]] || return 0
      echo "== $set $id $trial =="
      # The CPU run also compares top 5 with the checked-in scores, which hold mmarco only.
      "$bin/eval" "$@" --rerank "$id:5:512" --rerank "$id:30:512" \
        --baseline "../evals/baselines/$set.json" --save "$tmp/reference.json"
      run_trial "$@" --rerank "$id:5:512" --rerank "$id:30:512" \
        --baseline "$tmp/reference.json" ${during[@]+"${during[@]}"}
    }
    during=(--during-generation)
    check_set en
    e5=(--model multilingual-e5-small)
    check_set ko "${e5[@]}" ../evals/ko/queries.jsonl ../evals/ko/corpus ../evals/corpus
    for lang in ja zh; do
      check_set "$lang" "${e5[@]}" "../evals/$lang/queries.jsonl" ../evals/ja/corpus ../evals/zh/corpus
    done
    # The other sets check the scores only.
    during=()
    check_set ko-office "${e5[@]}" ../evals/ko-office/queries.jsonl \
      ../evals/ko-office/corpus ../evals/ko/corpus ../evals/corpus
    for part in tune held-out; do
      check_set "ko-predicate-$part" "${e5[@]}" "../evals/ko-predicate/$part.jsonl" \
        ../evals/ko-predicate/corpus ../evals/ko-office/corpus ../evals/ko/corpus ../evals/corpus
      check_set "ja-$part" "${e5[@]}" "../evals/ja/$part.jsonl" ../evals/ja/corpus ../evals/zh/corpus
    done
    for lang in ja zh; do
      check_set "$lang-mixed-held-out" "${e5[@]}" "../evals/$lang/mixed-held-out/queries.jsonl" \
        ../evals/ja/corpus ../evals/zh/corpus
    done
    exit "$status"
    ;;
  *) usage ;;
esac
