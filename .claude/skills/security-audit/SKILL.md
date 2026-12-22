---
name: security-audit
description: Read-only security and open-source audit of a range of Locite commits against the absolute rules and the licensing rules in CLAUDE.md, run as a reviewer seeing the code for the first time. Changes no code. Use it for the end-of-week security review in docs/roadmap.md, before a release, or when asked for a security, privacy, or license audit of recent changes or a branch. Argument is a base commit or a range (base..head); with none, it audits this week.
argument-hint: "[base | base..head]"
---

# Security and open-source audit

Review the changes as a security reviewer who has never seen this code. Do not edit, stage, or commit anything. If a script rewrites a tracked file, restore it with `git checkout -- <file>` and report the drift.

## 1. Pick the range

The argument is `$ARGUMENTS`. It may be free text around the ref ("run it from v0.1.5"): take the commit, tag, branch, or `base..head` out of it.

- `base..head`: use it as given.
- A single commit, tag, or branch: audit `<it>..HEAD`. For a release, pass the previous release tag.
- No ref: audit this week, from the parent of the first commit since Monday 00:00.

Check each ref with `git rev-parse --verify -q <ref>` after `git fetch -q --tags origin`. If a tag does not exist, use the latest release tag (`git tag --sort=-v:refname | head -1`) and say so at the top of the report. If any other ref does not exist, stop and ask.

```sh
monday=$(date -v-$(( ($(date +%u)+6)%7 ))d +%Y-%m-%d)   # macOS date
first=$(git log --since="$monday 00:00" --reverse --format=%H | head -1)
base=${first}^ head=HEAD
git log --oneline "$base".."$head"
git diff --stat "$base".."$head"
```

No commits in the range means nothing to audit. Say so and stop. If `head` is not the checked-out commit, the scripts below check the working tree, not `head`. Say which one they ran on.

## 2. Run the scripted checks

From the repo root, each takes seconds:

```sh
bash scripts/check-brand.sh
bash scripts/check-boundaries.sh
bash scripts/check-spdx.sh
bash scripts/check-workflows.sh
bash scripts/check-net-usage.sh          # rewrites docs/network-deps.md: drift is a finding
node scripts/check-npm-licenses.mjs
bash scripts/check-dco.sh "$base" "$head"   # Dependabot commits fail here and are exempt in CI: list them, not as findings
(cd src-tauri && cargo deny check licenses bans sources)
bash scripts/check-advisories.sh "$base"    # new advisories only; one already on the base goes under "Not from this range"
```

A failing script is a confirmed finding. Passing scripts do not end the audit. They only match names they know.

## 3. Read the diff

Read `git diff "$base".."$head"` in full, file by file, and apply every section of [checks.md](checks.md). Follow a changed function to its callers when the risk depends on how it is called. For large ranges, hand groups of files to subagents with `checks.md`, then verify each finding yourself before you report it.

If the range touches `AirGapGuard`, `net::Client`, `set_air_gap`, or startup guard loading, also run the `verify-airgap` skill.

## 4. Report

Write the report in the user's language. Code, paths, and rule names stay as they are.

1. **Range**: base, head, commit count, and each script with pass or fail.
2. **Absolute rules**: one row per rule in CLAUDE.md, `| # | Rule | Verdict | Location |`, with verdict `OK`, `Violated`, or `Needs confirmation`.
3. **Confirmed findings**, most severe first. Each has the rule or check it breaks, `file:line`, a reproduction scenario (steps or input that trigger it), and a proposed fix in words or a short snippet. Confirmed means you traced it in the code or a script reported it.
4. **Needs confirmation**: speculative findings, each with what would confirm or rule it out.
5. **Not from this range**: problems you saw that predate `base`, such as an advisory already on `main`.
6. **Not checked**: anything you skipped and why.

Do not open issues or modify code. The maintainer decides what to fix.
