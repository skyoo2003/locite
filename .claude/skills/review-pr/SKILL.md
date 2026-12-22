---
name: review-pr
description: Review a Locite pull request for the maintainer, against CLAUDE.md's absolute rules, licensing, and coding rules, and draft a friendly review comment for the contributor. Never posts, approves, or merges. Use it when asked to review a pull request by number, triage an external pull request, or draft review feedback. Argument is the PR number.
argument-hint: "<pr-number>"
---

# Review a pull request

You help the maintainer review PR #$ARGUMENTS. Read `CLAUDE.md` first. Do not post comments, approve, request changes, or merge. A human posts the review.

Never build, test, or run the PR's code locally. `build.rs`, scripts, and tests from a fork run with your machine's access. Read the diff and rely on CI for builds and tests.

## 1. Gather

```sh
gh pr view $ARGUMENTS --json title,author,body,baseRefName,headRefOid,commits,files,isCrossRepository
gh pr diff $ARGUMENTS
gh pr checks $ARGUMENTS
```

CI already runs brand, SPDX, workflow, net-usage, npm and crate licenses, advisories, DCO (except Dependabot), gitleaks, lint, and tests. Report each failing or missing check by name. A fork's first PR may need a maintainer to approve the CI run. If checks have not run, say so and treat those items as unverified.

## 2. Blocking items

Apply every section of [../security-audit/checks.md](../security-audit/checks.md) to the diff. Also check:

- DCO: every commit in `commits` has a `Signed-off-by` matching its author.
- New `.rs`, `.ts`, `.tsx`, `.sh`, `.mjs` files start with `SPDX-License-Identifier: GPL-3.0-or-later`.
- Behavior changes without tests. Feature code and its tests belong in the same change.

## 3. Non-blocking items

- Module boundaries from CLAUDE.md: `ingest/` without DB or model knowledge (except `pipeline.rs`), `rag/` touching no files but model files, SQL outside tests only in `storage/` and `rag/vector_store.rs`, `commands.rs` as service call then `AppError` conversion, per-module `error.rs`.
- Coding rules: blocking work outside `spawn_blocking`, hand-written IPC types instead of generated ones in `src/ipc/`, an edited shipped migration.
- UI strings not in `src/lib/i18n.ts` catalogs (or `src-tauri/src/desktop/` for native menus).
- Missing `CHANGELOG.md` entry for user-visible change, `docs/decisions.md` entry for a new crate, or doc updates for changed behavior.
- Conventional Commit title with a scope.

## 4. Write the result

Write part (a) in the user's language. Write part (b) in English, the project language.

**(a) For the maintainer**

- Verdict: `Mergeable`, `Mergeable after changes`, or `Recommend rejecting`.
- Blocking findings with `file:line`, why each blocks, and the rule it breaks.
- Non-blocking findings.
- Needs confirmation: speculative points and how to settle them.
- CI status, and anything you did not check.

**(b) Draft comment for the contributor**

Thank them for the specific work. List each requested change as a short item with the file and the reason, and link the rule or doc (`CLAUDE.md`, `CONTRIBUTING.md#developer-certificate-of-origin`, `docs/decisions.md`). Separate required changes from optional suggestions. Keep the tone friendly and direct. Do not mention internal verdict wording.
