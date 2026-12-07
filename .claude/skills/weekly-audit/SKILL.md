---
name: weekly-audit
description: Security and open-source review of Locite's changes since a base commit (default the start of this week) against the absolute rules and the licensing rules in CLAUDE.md. Read-only report, changes no code. Use it for the end-of-week security review in docs/roadmap.md, or when asked for a security, privacy, or license audit of recent commits. Argument is an optional base commit.
argument-hint: "[base-commit]"
---

# Weekly security and open-source audit

Review the changes as a security reviewer who has never seen this code. Do not edit, stage, or commit anything. If a script rewrites a tracked file, restore it with `git checkout -- <file>` and report the drift.

## 1. Pick the range

Base is `$ARGUMENTS` if given. Otherwise it is the parent of the first commit since Monday 00:00:

```sh
monday=$(date -v-$(( ($(date +%u)+6)%7 ))d +%Y-%m-%d)   # macOS date
first=$(git log --since="$monday 00:00" --reverse --format=%H | head -1)
base=${first}^
git log --oneline "$base"..HEAD
git diff --stat "$base"..HEAD
```

No commits in the range means nothing to audit. Say so and stop.

## 2. Run the scripted checks

From the repo root, each takes seconds:

```sh
bash scripts/check-brand.sh
bash scripts/check-spdx.sh
bash scripts/check-workflows.sh
bash scripts/check-net-usage.sh          # rewrites docs/network-deps.md: drift is a finding
node scripts/check-npm-licenses.mjs
bash scripts/check-dco.sh "$base" HEAD   # Dependabot commits fail here and are exempt in CI: list them, not as findings
(cd src-tauri && cargo deny check licenses bans sources)
bash scripts/check-advisories.sh "$base"
```

A failing script is a confirmed finding. Passing scripts do not end the review. They only match names they know.

## 3. Read the diff

Read `git diff "$base"..HEAD` in full, file by file. For large ranges, hand groups of files to subagents with `checks.md` and collect their findings, then verify each one yourself before you report it.

Apply every section of [checks.md](checks.md).

## 4. Report

Write the report in the user's language. Code, paths, and rule names stay as they are.

1. **Range**: base, HEAD, commit count, and which scripts passed or failed.
2. **Absolute rules**: one row per rule in CLAUDE.md, `| # | Rule | Verdict | Location |`, with verdict `OK`, `Violated`, or `Needs confirmation`.
3. **Confirmed findings**, most severe first. Each has the rule or check it breaks, `file:line`, a reproduction scenario (steps or input that trigger it), and a proposed fix in words or a short snippet. Confirmed means you traced it in the code or a script reported it.
4. **Needs confirmation**: speculative findings, each with what would confirm or rule it out.
5. **Not checked**: anything you skipped and why.

Do not open issues or modify code. The maintainer decides what to fix.
