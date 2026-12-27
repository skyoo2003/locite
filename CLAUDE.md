# Locite — Agent Rules

## Product in one line

A Zero-Cloud RAG desktop app that indexes, searches, and summarizes documents in user-chosen local folders 100% on-device, and attaches the original source (file, page, location, excerpt) to every result. Tauri v2 + Rust + React/TS. Locite is free and open source. Every feature works the same for every user, and sponsorships pay for maintenance. Sponsoring changes nothing in the app.

## Absolute rules (if a task would require breaking one, stop and report)

1. Do not write code that sends document content, chunks, embeddings, queries, or file paths over the network.
2. All outbound HTTP goes through the single `net::Client`, and every request first calls `security::airgap::AirGapGuard::check(NetPurpose)`. Only two purposes are allowed: ModelDownload and UpdateCheck. Each request starts at exactly one allowed host (ModelDownload: `huggingface.co`; UpdateCheck: `github.com`). Only a redirect may continue elsewhere: a ModelDownload redirect to a Hugging Face CDN host (`*.hf.co`, ADR-017), an UpdateCheck redirect to exactly `release-assets.githubusercontent.com` (ADR-022). Every hop passes the guard again. Updates are signed and checked only when the user asks; tauri-plugin-updater's own HTTP client is never called. There is no telemetry. Sponsorship is handled only through the external browser or a QR code; the app makes no requests for it.
3. File reads are allowed only on paths validated by `security::paths::ScopedPath`. Paths outside registered folders, `..`, and symlink escapes are forbidden.
4. Paths, snippets, metadata, vectors, the FTS index, change history, open history, and saved searches are stored only in the single SQLCipher DB. Plaintext caches and temp files are forbidden.
5. Logs never contain document bodies, snippets, queries, file names, or keys. Use doc_id when identification is needed. Counters such as search counts may be logged. Query strings are stored in exactly one place, the single SQLCipher DB, only while the user has turned the search history setting on (it is off by default), only with a document opened from that search, and never in logs, diagnostics, or anywhere else (ADR-125).
6. Keys and tokens are handled only as `Zeroizing`/`SecretBox` and never implement Debug/Display.
7. Sentences in an LLM answer that lack a citation are never shown to the user. When evidence is insufficient, return 「제공된 로컬 문서에서 확인되지 않음」 ("Not found in the provided local documents").
8. Every feature works the same for every user. No feature locks, usage limits, upgrade prompts, payment code, or license checks. Sponsoring changes nothing in the app. Thanks stay outside it (README list with consent, roadmap votes).
9. Brand name, bundle ID, keychain service name, file extension, and domain are referenced only through constants in `brand.rs` (Rust) and `src/brand.ts` (generated at build time). Hardcoding these strings is forbidden.
10. The public repository is the complete source of every official build. No private modules, obfuscation, or build-time code that is not in the repository.

## Module boundaries

- ingest/: file → ParsedDocument → Vec<Chunk>. The parsers, OCR, and the chunker know nothing about the DB or models. Only `pipeline`, `queue`, `scanner`, `scheduler`, and `watcher` call `Db` methods or the embedder.
- rag/: embedding, hybrid (vector + keyword + reranker), synthesizer (cited Q&A and guards), pack (excerpt export). Reads and writes model files only, never user documents.
- storage/: SQLCipher connection, schema and migrations, FTS, change history, open and search history, favorites, keychain. Also the chunk index queries (`vector_store`). All SQL outside tests lives here.
- security/: AirGapGuard, ScopedPath, pii_guard.
- `scripts/check-boundaries.sh` enforces the ingest/, rag/, and storage/ lines in CI. Change it and `docs/architecture.md` with them.
- commands.rs: IPC entry points only. Keep the order: service call → AppError conversion.
- Each module has its own error.rs (thiserror). Convert to AppError { code, message } only at the IPC boundary.

## Coding rules

- Rust stable, edition 2021. unwrap/expect only in tests. unsafe only for FFI, with a SAFETY comment.
- Parsing, OCR, embedding, reranking, and LLM work run in spawn_blocking or a dedicated worker. Never block the async runtime.
- Before using a new crate, record its reason, license, and network use in docs/decisions.md. Disable or replace any runtime auto-download feature.
- IPC types are generated from Rust with ts-rs. Use TS strict, and never define a type by hand twice.
- DB schema changes always go in a new migration. Never modify a migration that has shipped.

## Open source governance

- The project is GPL-3.0-or-later (`LICENSE`). `src-tauri/Cargo.toml` and `package.json` declare `GPL-3.0-or-later`. Never change the license, `GOVERNANCE.md`, or an absolute rule without an issue approved by the lead maintainer.
- Every dependency must be GPL-3.0-compatible (Apache-2.0, MIT, BSD, MPL-2.0 are fine; GPL-2.0-only, AGPL, and non-commercial licenses are not). `cargo deny check licenses` (`src-tauri/deny.toml`) enforces this for crates. Widening its allowlist needs an ADR in docs/decisions.md. Model weights are data, not program code; only models whose license allows redistribution go in the offline kit. Never copy third-party code without checking its license and keeping its notice.
- Commits use Conventional Commits with a scope (`feat(storage): ...`) and a DCO sign-off (`git commit -s`). There is no CLA.
- Distribution is GitHub Releases and Homebrew only (the Mac App Store terms conflict with the GPL). Every release uploads the source archive of its tag, and the About screen shows the license notice and a source link.
- Forks use a different name and icon (`TRADEMARK.md`). Sponsorship runs through GitHub Sponsors and Buy Me a Coffee (`.github/FUNDING.yml`). Sponsors are thanked only in the README list, with their consent and no other personal data.
- Keep `GOVERNANCE.md`, `CONTRIBUTING.md`, `SECURITY.md`, `SUPPORT.md`, `TRADEMARK.md`, `CODE_OF_CONDUCT.md`, and `.github/` (CODEOWNERS, issue forms, PR template, FUNDING.yml) in sync with these rules. A change to the absolute rules, the checks, or the maintainers updates them in the same change.
- Issues, PRs, fixtures, and examples never contain real document content, queries, file paths, or keys. Vulnerabilities go through GitHub private vulnerability reporting, never public issues.
- Do not add terms that restrict GPL rights.

## How to work

- Before implementing, present the input/output structs, error types, and public signatures.
- Feature code and its unit tests go in the same change.
- A user-visible change adds one entry under `## [Unreleased]` in CHANGELOG.md. Write one sentence of what the user sees, and end it with the pull request number, plus the issue it closes if any, as links in parentheses: `([#232](https://github.com/skyoo2003/locite/pull/232))`. Add the number once the pull request is open.
- A change updates the `docs/` pages, the README (with its translations), and the site copy (`site/src/i18n/`, all four locales) that it makes wrong, and adds a page when a change needs explaining and none fits. The table in CONTRIBUTING.md ("Keeping docs current") maps each kind of change to its page.
- Before finishing, run: pnpm build && (cd src-tauri && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test) && pnpm lint && pnpm typecheck && pnpm test
- When done, fill in `.github/PULL_REQUEST_TEMPLATE.md` as its comments say, and delete the network, dependencies, or governance section when the change touches none of them. Open an issue for any TODO that should outlive the PR.
- Work follows "How the work runs" in `docs/roadmap.md`: one task per fresh session, a commit when its definition of done passes, a security review at the end of each week, and a PR review for every external PR.
- If a requirement is ambiguous or conflicts with an absolute rule, present 2–3 options and stop.
- The project language is English: code, comments, docs, commit messages, and PRs.
