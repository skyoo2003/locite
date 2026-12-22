#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Fails if non-test Rust code crosses a module boundary from CLAUDE.md: SQL outside storage/, file
# access in rag/ outside the model loaders, or the DB or a model in ingest/ outside the indexing files.
# shortcut: matches names, not types, so a re-export or macro from an allowed file passes; review covers that.
set -euo pipefail
cd "$(dirname "$0")/../src-tauri/src"

fail=0
# check <message> <pattern> <path regex of files that may match> <find paths...>
check() {
  local msg=$1 pattern=$2 allowed=$3 files code hits
  shift 3
  files=$(find "$@" -name '*.rs' | grep -vE "$allowed" | sort)
  # Code before `mod tests {`, without `//` comments.
  code=$(while read -r f; do
    awk -v f="${f#./}" '/^(pub(\([a-z]+\))? )?mod tests \{/ { exit }
      { sub(/^[ \t]*\/\/.*/, ""); sub(/[ \t]\/\/ .*/, ""); print "src-tauri/src/" f ":" FNR ": " $0 }' "$f"
  done <<<"$files")
  hits=$(grep -E "$pattern" <<<"$code" || true)
  [ -z "$hits" ] && return
  echo "$hits"
  echo "check-boundaries: $msg" >&2
  fail=1
}

check "SQL belongs in storage/" \
  '\brusqlite(::|;| as )|\.(prepare|prepare_cached|execute|execute_batch|query_row|query_map)\(|\.(read|write)\(\|' \
  '^\./storage(\.rs|/)' .
check "rag/ opens model files only, in models, embedder, synthesizer, and vision" \
  '\bfs(::| as )|\b(File|OpenOptions)(::| as )|_from_file\(|\b[Mm]map|\.(exists|is_file|is_dir|metadata|read_dir|canonicalize)\(\)' \
  '^rag/(models|embedder|synthesizer|vision)\.rs$' rag.rs rag
check "in ingest/, only pipeline, queue, scanner, scheduler, and watcher use the DB or a model" \
  '\bDb\b|\brag(::| as )' \
  '^ingest/(pipeline|queue|scanner|scheduler|watcher|error)\.rs$' ingest.rs ingest

[ "$fail" -eq 0 ] || exit 1
echo "check-boundaries: ok"
