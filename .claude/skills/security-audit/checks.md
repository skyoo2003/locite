# Review checks

Shared by `security-audit` and `review-pr`. Each section lists what to look for in the diff and where it usually hides.

## Absolute rules

Go through every numbered absolute rule in `CLAUDE.md`, one row each, even when it is not violated. Read the rule text there. Do not work from memory.

## Network and telemetry (rules 1, 2)

- Networking code or crates outside `src-tauri/src/net`. `scripts/check-net-usage.sh` catches names it knows. Look for what it misses: a new crate that pulls in an HTTP client, a crate feature that enables downloads or update checks, a `fetch`, `XMLHttpRequest`, `WebSocket`, `<img src="https://...">`, or a remote font in `src/`.
- A new `NetPurpose`, a new host, or a redirect rule in `security/airgap.rs` or `net.rs`. If one appears, also run the `verify-airgap` skill.
- Anything that behaves like telemetry: counters sent or written anywhere other than the DB, crash reports that leave the machine, "anonymous" usage pings.

## Sponsorship (rule 8)

The app holds no sponsorship state. Code that stores, reads, or branches on whether the user sponsors (a setting, a flag, a key, a license check) is a finding, wherever it sits. `sponsor.rs` may only open a link or show a QR code.

## Paths, concurrency, panics (rules 3, 4)

- File reads that do not go through `security::paths::ScopedPath`. `..`, symlinks, and paths built by string concatenation.
- Races: a check-then-use on a path, a setting read before it is written, two writers on one DB row.
- Panics in non-test code: `unwrap`, `expect`, indexing, `as` casts that truncate, `panic!`.
- Temp files or caches outside the SQLCipher DB.

## Logs and IPC (rules 5, 6)

- `tracing`/`log` calls that format a path, file name, query, snippet, document text, or key. `doc_id` and counts are fine. `src-tauri/tests/privacy_audit.rs` is the end-to-end check. Note when new log sites are not covered by it.
- IPC return types (`src/ipc/*.ts` is generated from them) that carry an absolute path where a folder id plus relative path would do.
- Keys or tokens that implement `Debug`/`Display`, or are held outside `Zeroizing`/`SecretBox`.
- Capabilities in `src-tauri/capabilities/*.json` that grant more than the window uses (fs, shell, http, opener scopes, wildcard permissions).

## Data that leaves the app

Clipboard (`copyGuard.ts`, `PiiPreview`, copy commands in `commands.rs`), `.locitepack` export (`rag/locitepack.rs`, `docs/locitepack-format.md`), and diagnostics export (`diagnostics/`). Each must carry only what the user saw and chose. Look for extra fields, absolute paths, raw chunks beyond the cited excerpt, and skipped PII preview.

## Open source and licensing

- Committed secrets: keys, tokens, `.env`, private keys, real credentials in tests.
- New fixtures under `tests/fixtures` or `src-tauri/**/fixtures`: who made them, under what license, and that they hold no real document content, queries, or paths.
- New crates and npm packages: name, license, GPL-3.0 compatibility, network features, maintenance (last release, open advisories), and an entry in `docs/decisions.md`. `src-tauri/deny.toml` is the allowlist. A widened allowlist needs an ADR.
- Code that looks copied from elsewhere (a different style, a foreign license header, a URL to a gist or Stack Overflow) without a compatible license and its notice.
- `THIRD_PARTY_NOTICES` not regenerated after a dependency or model change.
- Changes to `build.rs`, `.github/workflows/`, `scripts/`, the license, `GOVERNANCE.md`, or the absolute rules. Workflows and build scripts run with repository credentials, so read them line by line.

## Brand (rule 9)

`scripts/check-brand.sh` catches the literal strings in `brand.rs`. Look also for near-misses it cannot see: a lowercased or split name, a bundle ID built from parts, a domain in a doc comment that ships to the UI.
