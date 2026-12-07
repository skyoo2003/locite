#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Copies the screenshots CI's ui job took for a pull request into tests/ui-baselines/, so an intended UI
# change is accepted without a local macOS 26 (ADR-035). Review and commit the result yourself.
# Usage: pnpm ui:snap:accept <pr-number>
set -euo pipefail
cd "$(dirname "$0")/.."

pr=${1:?usage: pnpm ui:snap:accept <pr-number>}
head=$(gh pr view "$pr" --json headRefOid -q .headRefOid)
[ "$(git rev-parse HEAD)" = "$head" ] ||
  echo "warning: local HEAD is not PR #$pr's head ($head); the shots are of that commit" >&2
run=$(gh run list --workflow ci.yml --commit "$head" --limit 1 --json databaseId -q '.[0].databaseId')
[ -n "$run" ] || { echo "no CI run for PR #$pr's head $head" >&2; exit 1; }

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
gh run download "$run" --name ui-snap-diff --dir "$tmp" ||
  { echo "run $run has no ui-snap-diff artifact: its screenshots matched, or the ui job did not run" >&2; exit 1; }

n=0
while IFS= read -r f; do
  rel=${f#"$tmp"/}
  mkdir -p "tests/ui-baselines/$(dirname "$rel")"
  cp "$f" "tests/ui-baselines/$rel"
  echo "accepted $rel"
  n=$((n + 1))
done < <(find "$tmp" -name '*.png' ! -name '*-baseline.png' ! -name '*-diff.png')
[ "$n" -gt 0 ] || { echo "run $run's artifact holds no screenshots" >&2; exit 1; }
echo "Look at the new baselines, then commit them."
