# Locite

**English** · [한국어](README.ko.md) · [日本語](README.ja.md) · [简体中文](README.zh-CN.md)

**Search your own documents and see answers with their sources. Your documents, images, and other files never go out to the internet.**

Locite indexes the folders you choose and searches them entirely on your device. Every result shows its source: the file, the page, the location, and the exact excerpt.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="site/assets/screens/main-search-results-dark.webp">
  <img src="site/assets/screens/main-search-results-light.webp" alt="Locite main window: search results with a cited excerpt">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="site/assets/screens/quick-search-preview-dark.webp">
  <img src="site/assets/screens/quick-search-preview-light.webp" alt="Quick search panel opened with Cmd+Shift+Space">
</picture>

## Install

```sh
brew install --cask skyoo2003/tap/locite
```

You can also download the DMG from [GitHub Releases](https://github.com/skyoo2003/locite/releases). Releases are signed but not yet notarized, so the first time you open a downloaded DMG, macOS blocks it. Open **System Settings > Privacy & Security** and click **Open Anyway**. The Homebrew cask handles this for you.

- Mac with no network: [docs/offline-install.md](docs/offline-install.md)
- Build from source and check an official build: [docs/building.md](docs/building.md)
- Supported macOS versions: [SUPPORT.md](SUPPORT.md)

> **Status: early release (0.1.x).** Indexing, hybrid search, quick search, and the Air-Gap guard work today. Cited Q&A and summaries are not built yet. Locite runs on macOS with Apple Silicon only. No 1.0 is planned yet, so any release may bring breaking changes.

## Features

- **Indexing.** Text, Markdown, DOCX, PDF, and images (PNG, JPEG) with OCR through macOS Vision. A folder watcher keeps the index up to date as files change.
- **Hybrid search.** Vector search and keyword search, fused by RRF and reranked by an optional local cross-encoder. Keywords are analyzed for English, Korean, Japanese, and Chinese.
- **Quick search.** `Cmd+Shift+Space` opens a search panel from anywhere. Open the file, show it in Finder, or copy its citation from the keyboard.
- **Search operators.** `"exact phrase"`, `ext:pdf`, `type:image`, `folder:<name>`, `after:2025-01`, `before:2026`.
- **Background indexing.** Indexing yields to search and slows on battery, in Low Power Mode, or when the Mac is hot. You can pause it or limit it to set hours.
- **Offline install.** Each release ships a models kit, so a Mac that never goes online can still install and use Locite.

## Privacy

- **Nothing about your documents leaves the device.** The app never sends document content, chunks, embeddings, queries, or file paths over the network, and there is no telemetry.
- **Only two kinds of requests exist.** A model download from `huggingface.co` and an update check on `github.com`, each only when you click its button. Air-Gap mode is on by default and lifts for that one step only.
- **Encrypted at rest.** The index is one SQLCipher database whose key is kept in the macOS Keychain. There are no plaintext caches or temp files.
- **Scoped reads.** Locite reads only inside folders you register, and rejects `..` paths and symlinks that lead outside them.
- **Private logs.** Logs never contain document text, queries, file names, or keys.
- **Verifiable.** This repository is the complete source of every official build. [Verify the Air-Gap yourself](docs/airgap-verification.md) in about 15 minutes.

## Documentation

| Topic | Document |
| --- | --- |
| Modules, data flow, and the network boundary | [docs/architecture.md](docs/architecture.md) |
| Development setup, checks, and pull requests | [CONTRIBUTING.md](CONTRIBUTING.md) |
| What is next | [docs/roadmap.md](docs/roadmap.md) |
| What changed in each release | [CHANGELOG.md](CHANGELOG.md) |
| Architecture decisions (ADRs) | [docs/decisions.md](docs/decisions.md) |
| Search quality and performance | [eval/README.md](eval/README.md), [docs/benchmarks.md](docs/benchmarks.md) |
| Roles, decisions, and releases | [GOVERNANCE.md](GOVERNANCE.md) |
| Reporting a vulnerability | [SECURITY.md](SECURITY.md) |

## Sponsors

Locite is free. Every feature works the same for everyone, and the app has no feature locks, usage limits, upgrade prompts, or payment code. Sponsors pay for code signing and maintenance through [GitHub Sponsors](https://github.com/sponsors/skyoo2003) or [Buy Me a Coffee](https://buymeacoffee.com/skyoo2003). Sponsoring adds nothing to the app. See [docs/funding.md](docs/funding.md) for goals and quarterly reports.

### Thank you

No sponsors yet.

## Contributing

Contributions are welcome. Start with [CONTRIBUTING.md](CONTRIBUTING.md). Every change must follow the absolute rules in [CLAUDE.md](CLAUDE.md) and the [Code of Conduct](CODE_OF_CONDUCT.md). If you find a way for data to leave the device, report it privately as described in [SECURITY.md](SECURITY.md).

## License

[GPL-3.0-or-later](LICENSE). You may fork, modify, and redistribute Locite, even commercially, as long as you ship the complete source under the same license. A fork you distribute must use a different name and icon ([TRADEMARK.md](TRADEMARK.md)). Model weights are separate data files under their own licenses, recorded in `models/catalog.json`.
