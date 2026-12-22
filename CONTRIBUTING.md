# Contributing

Thanks for helping. Locite indexes private documents entirely on-device, so every change is held to the privacy rules below before anything else.

## Before you start

- Read the absolute rules in [CLAUDE.md](CLAUDE.md). A pull request that breaks one is closed, however useful it is.
- For anything larger than a bug fix, open an issue first so the design can be agreed before you write code.
- Follow the [Code of Conduct](CODE_OF_CONDUCT.md).
- Locite is free for everyone. Pull requests that add feature locks, usage limits, payment or license code, or telemetry are closed.
- Maintainers triage once a week, so expect a reply within about a week.

## Development setup

You need macOS on Apple Silicon, the Xcode Command Line Tools (`xcode-select --install`), [rustup](https://rustup.rs/) (it installs the Rust version pinned in `rust-toolchain.toml`), Node.js 26, and pnpm 10. The crate builds only on macOS because of the keychain key provider and Vision OCR.

```sh
pnpm install
bash scripts/fetch-pdfium.sh   # once; pinned PDFium, SHA-256 checked
pnpm tauri dev
```

PDF parsing loads a native PDFium library. `scripts/fetch-pdfium.sh` downloads the pinned build into `src-tauri/vendor/pdfium/` (git-ignored) and skips the download when it is already there. The build bundles that library, so `cargo build` fails until the script has run, and the PDF tests panic with "run scripts/fetch-pdfium.sh". The app itself never downloads it.

Debug builds run as `DEV_BUNDLE_ID` and `DEV_KEYCHAIN_SERVICE` from `src-tauri/src/brand.rs`, so they keep their own library, logs, and DB key and never migrate an installed release's library. The first debug run starts with an empty library.

Dev builds are ad-hoc signed, so every rebuild looks like a new app to the login keychain, and macOS asks for your password again to release the DB key. To stop that, sign dev builds with a code-signing identity you already have (an Apple Development certificate works):

```sh
security find-identity -v -p codesigning           # pick a SHA-1 or name
export LOCITE_DEV_SIGN_IDENTITY=<SHA-1 or name>      # e.g. in ~/.zshrc
```

`cargo run` and `pnpm tauri dev` start the app through `scripts/dev-sign.sh`, which re-signs it with that identity and a fixed identifier. Click "Always Allow" on the next prompt and it will not come back after rebuilds. With the variable unset, nothing changes.

## Running tests and checks

Run everything CI runs before you push. `pnpm build` comes before `cargo test` because the crate embeds the built frontend.

```sh
pnpm lint && pnpm contrast && pnpm typecheck && pnpm test && pnpm build
bash scripts/check-brand.sh        # brand strings only via brand.rs (app and site/)
bash scripts/check-boundaries.sh   # SQL only in storage/, file access and DB use only where CLAUDE.md allows
node site/build.mjs                # landing page builds with no script or non-local resource
bash scripts/check-spdx.sh         # SPDX header on every source file (--fix adds it)
bash scripts/check-workflows.sh    # secrets and environments only in release.yml, which runs on tags only
node scripts/check-npm-licenses.mjs
bash scripts/check-net-usage.sh    # networking APIs only in src-tauri/src/net; rewrites docs/network-deps.md
node scripts/check-dist-urls.mjs   # no external URLs in dist/ outside its allow list
node scripts/third-party-notices.mjs THIRD_PARTY_NOTICES  # after any crate, npm, model, or version change; commit the result
pnpm exec playwright install webkit  # once
pnpm ui:axe                        # axe, keyboard, and en-XA clipping on every UI harness state
pnpm ui:snap --check               # key screens against tests/ui-baselines/ (macOS 26; --update accepts a change)
pnpm ui:snap:accept <pr>           # accept the screenshots CI took for a PR as the new baselines
cd src-tauri
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
cargo deny check                   # licenses, advisories, bans, sources
cargo audit                        # advisories for every Cargo.lock entry (cargo install cargo-audit)
```

Tests that need real model weights are `#[ignore]`d. Run `bash scripts/fetch-models.sh`, then `cargo test --release -- --ignored`.

CI also checks DCO sign-off on every pull request commit (`scripts/check-dco.sh`), and scans the full history for secrets with [gitleaks](https://github.com/gitleaks/gitleaks).

Every new source file starts with `// SPDX-License-Identifier: GPL-3.0-or-later` (`#` in shell scripts, after the shebang).

## Bug reports

Use the issue form, which asks for your macOS version and chip. Reproduce the bug with a small sample file you made yourself and attach that, never a real document.

## Pull requests

1. Fork the repository and branch from `main`.
2. Make the change with its tests, and run the checks above.
3. Open a pull request and fill in every section of the template.
4. A maintainer reviews it against the absolute rules in [CLAUDE.md](CLAUDE.md). One maintainer approval and green CI are enough to merge. Pull requests are squash-merged.

Workflows run on `pull_request` only, never `pull_request_target`, so pull requests from forks get a read-only token and no secrets.

Guidelines:

- Keep one logical change per pull request, with its tests in the same change.
- Write commit messages in [Conventional Commits](https://www.conventionalcommits.org/) form with a scope, for example `feat(storage): ...` or `fix(rag): ...`.
- Write code, comments, docs, and commit messages in English.
- Add an ADR to [docs/decisions.md](docs/decisions.md) for any architecture decision.
- For a change users can see, add one entry under `## [Unreleased]` in [CHANGELOG.md](CHANGELOG.md). Write one sentence of what the user sees, and end it with the pull request number, plus the issue it closes if any, as links in parentheses: `([#232](https://github.com/skyoo2003/locite/pull/232))`. Add the number once the pull request is open.
- Never paste real document contents, queries, file paths, or keys into issues, pull requests, logs, or test fixtures.

## Keeping docs current

A pull request updates the pages in `docs/`, the README, and the site that its change makes wrong, in the same pull request. Find them in this table. If a change needs explaining and no page fits, add a page under `docs/` and link it from the documentation table in [README.md](README.md).

| When the change touches | Update |
| --- | --- |
| A feature users see, install steps, supported Macs, a privacy promise, or how to start contributing | [README.md](README.md) and its translations ([한국어](README.ko.md), [日本語](README.ja.md), [简体中文](README.zh-CN.md)). Keep each feature to one line, and keep the four in the same structure. |
| Modules, data flow, IPC boundaries, or the network boundary | [docs/architecture.md](docs/architecture.md) |
| An architecture decision, a new dependency, a model, or a license | [docs/decisions.md](docs/decisions.md): add a new ADR. To change an old decision, add an ADR and mark the old one "(Superseded by ADR-N)" or "(Amended by ADR-N)" instead of rewriting it. |
| What shipped or what is planned | [docs/roadmap.md](docs/roadmap.md) |
| A number you measured: speed, memory, or search and answer quality | [docs/benchmarks.md](docs/benchmarks.md), with the machine, the date, and the command |
| `net::Client`, `AirGapGuard`, or anything that makes a request | [docs/airgap-verification.md](docs/airgap-verification.md) |
| Toolchain, build steps, signing, or the release workflow | [docs/building.md](docs/building.md) |
| The model catalog, the models kit, or model import | [docs/offline-install.md](docs/offline-install.md) |
| A networking crate | [docs/network-deps.md](docs/network-deps.md) is generated. Run `bash scripts/check-net-usage.sh` and commit the result. CI fails if it drifts. |
| Anything the landing page states: features, supported Macs, privacy and Air-Gap behavior, model downloads, measured numbers, or planned items | The site copy in `site/src/i18n/` (`en.json`, `ko.json`, `ja.json`, `zh.json`, all four in the same change). Run `node site/build.mjs` to check it. [site/README.md](site/README.md) has the site's rules. |
| UI rules or shared components | [docs/design/DESIGN.md](docs/design/DESIGN.md) |
| Windows, the menu bar, Settings panes, or navigation | [docs/design/ia.md](docs/design/ia.md), and run [docs/design/qa-checklist.md](docs/design/qa-checklist.md) |
| A screen state or its copy | [docs/design/states.md](docs/design/states.md) and [docs/design/voice.md](docs/design/voice.md) |

[docs/design/audit.md](docs/design/audit.md) is a record of the past. Leave it as it is.

## New dependencies

Record the reason, the license, and any network use in [docs/decisions.md](docs/decisions.md) before adding a crate or npm package. The license must be compatible with GPL-3.0. Apache-2.0, MIT, BSD, and MPL-2.0 are compatible. GPL-2.0-only, AGPL, and non-commercial licenses are not. If `cargo deny check licenses` rejects it, do not widen `src-tauri/deny.toml` without an ADR explaining why the license is compatible.

## Developer Certificate of Origin

All commits must be signed off. By signing off you certify the [Developer Certificate of Origin 1.1](https://developercertificate.org/), which says you wrote the change or have the right to submit it under the project license.

```sh
git commit -s
```

This adds a `Signed-off-by: Your Name <you@example.com>` line that must match the commit author.

## License

By contributing, you agree that your contributions are licensed under [GPL-3.0-or-later](LICENSE). Copyright stays with you. There is no CLA.
