#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Which CodeQL languages a change touches: prints languages=<JSON array> for $GITHUB_OUTPUT.
# Usage: codeql-languages.sh [<base> <head>]. With no range (push, schedule), or when the CodeQL
# workflow or this script changes, every language runs.
set -euo pipefail
cd "$(dirname "$0")/.."

files=
[ $# -eq 2 ] && files=$(git diff --name-only "$1...$2")
all=true
[ $# -eq 2 ] && ! grep -qE '^(\.github/workflows/codeql\.yml|scripts/codeql-languages\.sh)$' <<<"$files" && all=false

picked=
pick() { if $all || grep -qE "$2" <<<"$files"; then picked+=${picked:+,}\"$1\"; fi; }
pick actions '^\.github/(workflows|actions)/'
pick javascript-typescript '\.([cm]?[jt]sx?|html?)$'
pick rust '\.rs$'
echo "languages=[$picked]"
