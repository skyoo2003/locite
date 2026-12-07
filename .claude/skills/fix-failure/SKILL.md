---
name: fix-failure
description: Diagnose and fix a failing Locite build, test, lint, or CI job by ranking three cause hypotheses, checking the cheapest first, and fixing the root cause without weakening tests. Use it when stuck on a failure, or given a failure log or reproduction steps to fix. Argument is the log or steps.
argument-hint: "<failure log or reproduction steps>"
---

# Fix a failure

The failure:

$ARGUMENTS

If that is empty, ask for the log or the steps, or reproduce the last failing command from this session.

## 1. Reproduce

Run the narrowest command that shows the failure (one test, `cargo test -p ... <name>`, `pnpm test <file>`, one script). Keep its exact output. A failure you cannot reproduce gets reported as such, with what you ran.

## 2. Three hypotheses

Write three distinct candidate causes, each with the cheapest check that would confirm or rule it out, ordered by that check's cost. Common cheap ones here: stale generated files (`src/ipc`, `src/brand.ts`, `docs/network-deps.md`, `THIRD_PARTY_NOTICES`), `pnpm build` not run before `cargo test` (the crate embeds `dist/`), missing PDFium (`scripts/fetch-pdfium.sh`), and toolchain drift from `rust-toolchain.toml`.

Run the checks in order. Stop at the first confirmed cause. If all three are ruled out, write three new ones from what you learned.

## 3. Fix the root cause

Fix it where the system first went wrong, not where the symptom shows.

- Do not delete, loosen, or `#[ignore]` a test, skip it in `vitest`, or accept new UI baselines (`ui:snap --update`, `ui:snap:accept`) to make it pass, unless the test itself is wrong. Then say why it is wrong.
- Regenerate generated files with their script. Never edit them by hand.
- Never edit a shipped migration. Add a new one.
- If the only fix relaxes an absolute rule in CLAUDE.md, stop. Report the failure, the cause, and two or three options, and change nothing.

## 4. Prove it

Rerun the narrow command, then the full check from CLAUDE.md:

```sh
pnpm build && cd src-tauri && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test && cd .. && pnpm lint && pnpm typecheck && pnpm test
```

Report the confirmed cause, the hypotheses you ruled out and how, the fix, and the command output that shows it passing.
