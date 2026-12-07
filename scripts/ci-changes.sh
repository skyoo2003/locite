#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Which CI sides a change touches: prints rust=true|false and web=true|false for $GITHUB_OUTPUT.
# Usage: ci-changes.sh <base> <head>. ci.yml itself counts as both, so a CI edit runs everything.
set -euo pipefail
cd "$(dirname "$0")/.."

RUST='^(src-tauri/|tests/fixtures/|evals/|models/|rust-toolchain\.toml$|src/(ipc/|brand\.ts$|ui/shortcuts\.ts$)|docs/network-deps\.md$|scripts/(fetch-pdfium|check-net-usage)\.sh$|\.github/workflows/ci\.yml$)'
WEB='^(src/|scripts/lint/|tests/ui-baselines/|index\.html$|package\.json$|pnpm-lock\.yaml$|tsconfig\.json$|vite\.config\.ts$|biome\.json$|\.stylelintrc\.json$|scripts/(harness\.mjs|ui-[a-z]+\.mjs|check-contrast\.ts|check-dist-urls\.mjs|check-npm-licenses\.mjs)$|\.github/workflows/ci\.yml$)'

files=$(git diff --name-only "$1...$2")
touches() { grep -qE "$1" <<<"$files" && echo true || echo false; }
echo "rust=$(touches "$RUST")"
echo "web=$(touches "$WEB")"
