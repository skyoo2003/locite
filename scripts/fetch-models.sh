#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Fetches the embedding models in models/catalog.json into models/{id}/ (git-ignored) and checks
# each file's sha256 against the catalog. Developer tooling only. The app installs models itself.
# Idempotent: files that already match are not downloaded again.
# --answer also fetches what `eval --answer` runs: the default reranker and the answer model (3 GB).
# With catalog ids instead, fetches only those models, for example to run `eval --answer --llm <id>`.
set -eu

case "${1:-}" in
  "" | --answer) ;;
  -*) echo "usage: fetch-models.sh [--answer | <id>...]" >&2; exit 1 ;;
esac

root="$(cd "$(dirname "$0")/.." && pwd)/models"

# One "id name url sha256" line per model file. Not piped, so an unknown id stops the script.
files="$(python3 -I -c '
import json, sys
models = json.load(open(sys.argv[1]))["models"]
ids = {m["id"] for m in models if m["kind"] == "embedding"}
if sys.argv[2:] == ["--answer"]:
    ids |= {"mmarco-mMiniLMv2-L12-H384-v1", "Phi-4-mini-instruct"}
elif sys.argv[2:]:
    ids = set(sys.argv[2:])
    if unknown := ids - {m["id"] for m in models}:
        sys.exit(f"fetch-models: not in the catalog: {sorted(unknown)}")
# A file that two models list is kept once, under the first of them (ADR-083).
home = {}
for m in models:
    for f in m["files"]:
        home.setdefault(f["sha256"], m["id"])
for m in models:
    if m["id"] in ids:
        for f in m["files"]:
            print(home[f["sha256"]], f["name"], f["url"], f["sha256"])
' "$root/catalog.json" "$@")"
printf '%s\n' "$files" | while read -r id name url sha; do
  out="$root/$id/$name"
  mkdir -p "$root/$id"
  if [ -f "$out" ] && echo "$sha  $out" | shasum -a 256 -c - >/dev/null 2>&1; then
    continue
  fi
  # A stalled transfer counts as a timeout, which --retry tries again.
  curl -fsSL --connect-timeout 30 --speed-limit 1000 --speed-time 60 --retry 5 -o "$out.part" "$url"
  echo "$sha  $out.part" | shasum -a 256 -c - >/dev/null || { rm -f "$out.part"; echo "fetch-models: $id/$name checksum mismatch" >&2; exit 2; }
  mv "$out.part" "$out"
done
echo "fetch-models: ok"
