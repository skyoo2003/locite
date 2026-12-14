# Locite

**English** · [한국어](README.ko.md) · [日本語](README.ja.md) · [简体中文](README.zh-CN.md)

**Search your own documents and check the source of every answer. Your documents and images never leave your Mac.**

Locite indexes the folders you pick and searches them only on your Mac. Every result shows where it came from: the file, the page, the spot on the page, and the original text.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/hero-dark.webp">
  <img src="docs/images/hero-light.webp" alt="Locite: the main window and the quick-search panel finding cited excerpts on this Mac">
</picture>

## Install

```sh
brew install --cask skyoo2003/tap/locite
```

Or download the DMG from [GitHub Releases](https://github.com/skyoo2003/locite/releases). Releases are signed but not notarized yet, so macOS blocks the app the first time you open it from a DMG. Go to **System Settings > Privacy & Security** and click **Open Anyway**. Homebrew installs skip this step.

- Installing on a Mac with no internet: [docs/offline-install.md](docs/offline-install.md)
- Building from source and checking an official build: [docs/building.md](docs/building.md)
- Supported macOS versions: [SUPPORT.md](SUPPORT.md)

> **Locite is an early release (0.1.x).** It runs on Apple Silicon Macs only. There is no 1.0 plan yet, so any release may bring breaking changes.

## Features

- **Indexing**: Reads text, Markdown, DOCX, PDF, and images (PNG, JPEG). Images and scanned PDFs go through OCR with macOS Vision. When a file changes, the index follows right away.
- **Hybrid search**: Merges semantic (vector) and keyword results, weighted to suit the query. Install a local cross-encoder and it reorders the top hits once more. Keywords are split the right way for English, Korean, Japanese, and Chinese.
- **Quick search**: Press `Cmd+Shift+Space` in any app to open a search panel. Open the file, show it in Finder, or copy the citation without touching the mouse.
- **Questions**: In quick search, press Tab, type a question, and press Return. A local model you install in Settings > Models answers from your documents, and every sentence cites the passage it came from. A sentence with no source is never shown. When your documents don't cover the question, the answer says so. Asking in the library window's **Ask** tab is not there yet.
- **Compare and Changes**: See what 2 to 5 documents say about one question, side by side, each column with cited passages, a summary, and possible conflicts flagged. See which documents were added, changed, renamed, or deleted in the past 7 or 30 days, or since a point you marked.
- **Source viewer**: A result opens at the cited page in the library window, with the passage highlighted. Two-column pages and tables are read in order. The detail pane lists related documents and why they are related.
- **Safe copy and sharing**: Before you copy a citation, Locite finds emails, phone numbers, card numbers, keys, and other personal data and masks them. Export cited excerpts as one Markdown file, with personal data masked and file names left out by default.
- **Search operators**: `"exact phrase"`, `ext:pdf`, `type:image`, `folder:<name>`, `after:2025-01`, `before:2026`, `changed:7d`. Each operator becomes a filter chip you can edit.
- **Background indexing**: Indexing waits while you search. It slows down on battery, in Low Power Mode, or when the Mac runs hot. Pause it, or let it run only during the hours you set.
- **Offline install**: Every release comes with a models kit, so a Mac that has never been online installs and runs Locite just the same.

## Privacy

- **Your documents stay on your Mac.** No document text, chunks, embeddings, queries, or file paths go over the network. There is no telemetry.
- **Locite goes online for two things only.** Downloading a model from `huggingface.co` and checking for updates on `github.com`, and only when you click the button. Air-Gap mode is on by default and lifts only until that one task ends.
- **The index is encrypted.** It lives in one SQLCipher database, and its key stays in the macOS Keychain. There are no unencrypted caches or temp files.
- **Only registered folders are read.** Paths that climb out with `..` and symlinks that point outside the folder are not followed.
- **Logs stay clean too.** Document text, queries, file names, and keys never go into the logs.
- **Check it yourself.** Every official build comes from the code in this repository alone. The [Air-Gap check](docs/airgap-verification.md) takes about 15 minutes.

## Documentation

| Topic | Document |
| --- | --- |
| Modules, data flow, and the network boundary | [docs/architecture.md](docs/architecture.md) |
| Development setup, checks, and pull requests | [CONTRIBUTING.md](CONTRIBUTING.md) |
| What is next | [docs/roadmap.md](docs/roadmap.md) |
| What changed in each release | [CHANGELOG.md](CHANGELOG.md) |
| Architecture decisions (ADRs) | [docs/decisions.md](docs/decisions.md) |
| Search quality and performance | [evals/README.md](evals/README.md), [docs/benchmarks.md](docs/benchmarks.md) |
| Roles, decisions, and releases | [GOVERNANCE.md](GOVERNANCE.md) |
| Reporting a vulnerability | [SECURITY.md](SECURITY.md) |

## Sponsors

Locite is free and open source. If it helps you, please sponsor it through [GitHub Sponsors](https://github.com/sponsors/skyoo2003) or [Buy Me a Coffee](https://buymeacoffee.com/skyoo2003). Sponsorships go to maintaining the project, and we are grateful for every one. Sponsor or not, every feature is the same for everyone.

### Thank you

Only sponsors who agree are listed here, under the name or handle they choose. Ask anytime and we will take your name off.

No sponsors yet.

## Contributing

Contributions are always welcome. Start with [CONTRIBUTING.md](CONTRIBUTING.md). Every change must follow the absolute rules in [CLAUDE.md](CLAUDE.md) and the [Code of Conduct](CODE_OF_CONDUCT.md). If you find a way for data to leak off the Mac, do not open a public issue. Report it privately as [SECURITY.md](SECURITY.md) describes.

## License

[GPL-3.0-or-later](LICENSE). As long as you publish the complete source under the same license, you are free to fork, change, and redistribute Locite, commercially too. A fork you distribute needs its own name and icon ([TRADEMARK.md](TRADEMARK.md)). Model weights are data files separate from the program, and each model's license is recorded in `models/catalog.json`.
