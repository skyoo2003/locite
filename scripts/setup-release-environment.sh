#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# One-time repository setup for .github/workflows/release.yml (ADR-021). Run by the repository admin:
#   bash scripts/setup-release-environment.sh <owner/repo>
# Creates or updates (idempotent), each environment accepting deployments only from v* tags:
#   - environment `release`: the admin running this is the required reviewer (the one signing approval);
#   - environment `release-update`: no reviewer, since its only job runs after `release`'s job;
#   - environment `homebrew`: the admin is the required reviewer (publishing after the DMG check);
#   - tag ruleset `release tags`: only the repository admin role may create, move, or delete refs/tags/v*.
# The admin then adds the secrets by hand: RELEASE_SIGNING_P12 and RELEASE_SIGNING_P12_PASSWORD to
# `release` (ADR-021), TAURI_SIGNING_PRIVATE_KEY and TAURI_SIGNING_PRIVATE_KEY_PASSWORD to `release-update`
# (ADR-022), and HOMEBREW_TAP_TOKEN to `homebrew`: a fine-grained token for the tap repository only, with
# Contents and Pull requests read and write.
set -euo pipefail
[ $# -eq 1 ] || { echo "usage: setup-release-environment.sh <owner/repo>" >&2; exit 2; }
repo=$1
uid=$(gh api user --jq .id)

# $1: true for the admin as the required reviewer.
environment() {
  local reviewers='[]'
  [ "$1" = true ] && reviewers="[{\"type\": \"User\", \"id\": $uid}]"
  cat <<JSON
{"reviewers": $reviewers, "prevent_self_review": false,
 "deployment_branch_policy": {"protected_branches": false, "custom_branch_policies": true}}
JSON
}
tag_policy='{"name": "v*", "type": "tag"}'
# actor_id 5 is the built-in repository admin role.
ruleset='{"name": "release tags", "target": "tag", "enforcement": "active",
  "conditions": {"ref_name": {"include": ["refs/tags/v*"], "exclude": []}},
  "rules": [{"type": "creation"}, {"type": "update"}, {"type": "deletion"}],
  "bypass_actors": [{"actor_id": 5, "actor_type": "RepositoryRole", "bypass_mode": "always"}]}'

for spec in release:true release-update:false homebrew:true; do
  env=${spec%%:*} reviewed=${spec#*:}
  environment "$reviewed" | gh api -X PUT "repos/$repo/environments/$env" --input - >/dev/null
  echo "environment $env: required reviewer $([ "$reviewed" = true ] && echo "$uid" || echo none), custom deployment policies"

  policies=repos/$repo/environments/$env/deployment-branch-policies
  if gh api "$policies" --jq '.branch_policies[] | select(.type == "tag" and .name == "v*") | .id' | grep -q .; then
    echo "  deployment policy v* (tag): exists"
  else
    gh api -X POST "$policies" --input - <<<"$tag_policy" >/dev/null
    echo "  deployment policy v* (tag): created"
  fi
done

id=$(gh api "repos/$repo/rulesets?includes_parents=false" --jq '.[] | select(.name == "release tags") | .id')
if [ -n "$id" ]; then
  gh api -X PUT "repos/$repo/rulesets/$id" --input - <<<"$ruleset" >/dev/null
  echo "ruleset release tags: updated ($id)"
else
  gh api -X POST "repos/$repo/rulesets" --input - <<<"$ruleset" >/dev/null
  echo "ruleset release tags: created"
fi
