#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# RustSec advisories for src-tauri, through cargo-deny (the built graph, deny.toml) and cargo-audit
# (every Cargo.lock entry). The advisory database changes without a commit, so (ADR-056):
#   no argument    fail on any advisory (push to main, the daily run)
#   <base commit>  fail only on advisories the checked-out tree has and <base> lacks (a pull request)
# Usage: scripts/check-advisories.sh [base]
set -euo pipefail
export LC_ALL=C # sort and comm must agree on order
cd "$(dirname "$0")/.."

if [ $# -eq 0 ]; then
  cd src-tauri
  cargo deny --all-features check advisories
  cargo audit
  exit
fi

# Prints, one per line, every advisory that fails <src-tauri dir>. A third argument, offline, reuses the
# databases the previous call fetched, so both trees are read against the same snapshot.
# A tool that fails without naming an advisory (a config or network error) stops the script, so a broken
# check never reads as "nothing new".
failing() {
  local dir=$1 deny_flags="" audit_flags="" out code ids all=""
  if [ "${2:-}" = offline ]; then deny_flags=--offline audit_flags=--no-fetch; fi

  code=0
  out=$(cd "$dir" && cargo deny $deny_flags --format json --all-features check advisories 2>&1 >/dev/null) || code=$?
  ids=$(jq -Rr 'fromjson? | select(.type == "diagnostic" and .fields.severity == "error")
    | .fields.advisory.id // "cargo-deny \(.fields.code)"' <<<"$out")
  if [ "$code" -ne 0 ] && [ -z "$ids" ]; then
    echo "$out" >&2
    echo "check-advisories: cargo deny failed in $dir without naming an advisory" >&2
    exit 2
  fi
  all+=$ids$'\n'

  code=0
  out=$(cd "$dir" && cargo audit $audit_flags --json) || code=$?
  ids=$(jq -r '.vulnerabilities.list[].advisory.id' <<<"$out" 2>/dev/null) || ids=""
  if [ "$code" -ne 0 ] && [ -z "$ids" ]; then
    echo "$out" >&2
    echo "check-advisories: cargo audit failed in $dir without naming an advisory" >&2
    exit 2
  fi
  all+=$ids

  grep . <<<"$all" | sort -u || true
}

base_tree=$(mktemp -d)
trap 'git worktree remove --force "$base_tree"' EXIT
git worktree add --quiet --detach "$base_tree" "$1"
# --offline below also stops crate downloads, and the base may lock crates the head does not.
(cd "$base_tree/src-tauri" && cargo fetch --locked --quiet)

head=$(failing src-tauri)
base=$(failing "$base_tree/src-tauri" offline)

while read -r id; do
  [ -n "$id" ] && echo "::warning::$id also fails $1 (the base). It fails main, not this pull request."
done < <(comm -12 <(echo "$base") <(echo "$head"))

new=$(comm -13 <(echo "$base") <(echo "$head"))
if [ -n "$new" ]; then
  while read -r id; do echo "::error::$id is new in this pull request. Run cargo deny check advisories in src-tauri."; done <<<"$new"
  exit 1
fi
echo "check-advisories: nothing new against $1"
