#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# GOVERNANCE.md step 2: a change to CLAUDE.md's absolute rules, LICENSE, or GOVERNANCE.md needs an
# issue open for comment for at least 7 days. Fails unless the PR body references such an issue.
# Usage: PR=<number> GH_REPO=<owner/repo> GH_TOKEN=<token> scripts/check-governance.sh <base> [head]
set -euo pipefail
base=${1:?usage: check-governance.sh <base> [head]}
head=${2:-HEAD}

rules() { git show "$1:CLAUDE.md" | awk '/^## Absolute rules/ {p = 1} p && /^## / && !/^## Absolute rules/ {exit} p'; }
if [ "$(rules "$base")" = "$(rules "$head")" ] && git diff --quiet "$base" "$head" -- LICENSE GOVERNANCE.md; then
  echo "check-governance: no governed change"
  exit 0
fi

# The body is read live, not from the event payload, so a rerun sees an edited body.
body=$(gh pr view "${PR:?PR is required}" --json body --jq .body)
for n in $(grep -oE "(#|github\.com/${GH_REPO:?GH_REPO is required}/issues/)[0-9]+" <<<"$body" | grep -oE '[0-9]+$' | sort -u); do
  days=$(gh api "repos/$GH_REPO/issues/$n" --jq 'select(.pull_request == null) | (now - (.created_at | fromdateiso8601)) / 86400 | floor' 2>/dev/null) || continue
  if [ -n "$days" ] && [ "$days" -ge 7 ]; then
    echo "check-governance: ok (#$n open for $days days)"
    exit 0
  fi
  [ -n "$days" ] && echo "check-governance: #$n has been open for $days days, not 7"
done
echo "check-governance: this changes an absolute rule, LICENSE, or GOVERNANCE.md (GOVERNANCE.md step 2)." >&2
echo "Reference an issue open for comment for at least 7 days in the PR body, then rerun this job." >&2
exit 1
