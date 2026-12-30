<div align="center">

<img src="src-tauri/icons/128x128@2x.png" width="96" height="96" alt="">

# Locite

**Ask your documents. Local answers, every sentence cited.**

Search them by meaning or keyword too. Your documents never leave your Mac.

[![CI](https://github.com/skyoo2003/locite/actions/workflows/ci.yml/badge.svg)](https://github.com/skyoo2003/locite/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/skyoo2003/locite)](https://github.com/skyoo2003/locite/releases)
[![License: GPL-3.0-or-later](https://img.shields.io/badge/license-GPL--3.0--or--later-blue)](LICENSE)

[Website](https://skyoo2003.github.io/locite/) · [Install](#install) · [Features](#features) · [Privacy](#privacy) · [Documentation](#documentation) · [Contributing](#contributing)

**English** · [한국어](README.ko.md) · [日本語](README.ja.md) · [简体中文](README.zh-CN.md)

</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/hero-dark.webp">
  <img src="docs/images/hero-light.webp" alt="Locite: the main window and the quick-search panel finding cited excerpts on this Mac">
</picture>

## Why Locite

- **Everything runs on your Mac.** Indexing, search, and answers use local models. No document text, query, or file path goes over the network, and there is no telemetry.
- **Every answer shows its source.** Each result and each answer sentence cites the file, the page, and the passage. A sentence with no source is never shown.
- **Free for everyone.** Locite is open source under the GPL. No paid tier, no feature locks.

## Install

Locite runs on Apple Silicon Macs ([SUPPORT.md](SUPPORT.md)). Install it with [Homebrew](https://brew.sh):

```sh
brew install --cask skyoo2003/tap/locite
```

You can also install it another way:

| Way | Where to start |
| --- | --- |
| DMG | Download it from [GitHub Releases](https://github.com/skyoo2003/locite/releases) |
| No network | [Install Locite offline](docs/offline-install.md) with the DMG and the models kit |
| Source | [Build it yourself](docs/building.md) |

> [!NOTE]
> Releases are signed but not notarized yet, so the first time you open the DMG's app, macOS blocks it. Click **Open Anyway** in **System Settings > Privacy & Security**. Homebrew skips this step.

Locite is an early release (0.1.x), so any release may bring breaking changes.

### First steps

1. **Choose folders.** Locite reads only the folders you add, and updates the index when a file changes.
2. **Add a model.** Download a search model once, or import it from the [models kit](docs/offline-install.md). Asking questions needs a second, optional answer model.
3. **Search from any app.** Press `Cmd+Shift+Space` and type what you are looking for, or press Tab to ask a question.

## Features

### Search and ask

- **Search** your text, Markdown, DOCX, PDF, and image files, scans included (OCR with macOS Vision, or a Qwen3-VL or Gemma 4 model you pick). Word footnotes and endnotes are read, but not comments, headers, or footers. Meaning and keywords are combined, and keywords are split the right way for English, Korean, Japanese, and Chinese.
- **Quick search** from any app with `Cmd+Shift+Space`. Open the file, show it in Finder, or copy a citation without the mouse.
- **Ask a question.** Press Tab in quick search, and a local model answers from your documents, and from the articles, annexes, and files they point to, with a citation on every sentence. When your documents don't cover it, the answer says so. The library window's Ask tab answers too, and takes follow-up questions.
- **Filter as you type** with `ext:pdf`, `type:image`, `folder:<name>`, `after:2025-01`, `changed:7d`, and `"exact phrase"`.

### Read, compare, and share

- **Read the source.** A result opens at the cited page with the passage highlighted, next to related documents. The empty Search page lists your favorites, the documents you opened last, and others similar to them.
- **Compare and track changes.** See what 2 to 5 documents say about one question side by side, with possible conflicts flagged. See which documents were added, changed, renamed, or deleted since a date or a point you marked.
- **Copy and share safely.** Emails, phone numbers, card numbers, keys, and other personal data are masked before a citation is copied or exported as Markdown.

### Indexing and models

- **Index in the background.** Indexing waits while you search and slows down on battery or when the Mac runs hot.
- **Pick your models.** Choose them in Settings › Models. Every answer model is under MIT or Apache-2.0.

| Used for | Choices |
| --- | --- |
| Search | bge-small, multilingual-e5, Qwen3-Embedding, EmbeddingGemma 2 |
| Ranking | mmarco, bge-reranker-v2-m3, Qwen3-Reranker |
| Answers | Phi-4-mini, Qwen3, Gemma 4 |
| Reading scanned pages | Apple Vision, Qwen3-VL, Gemma 4 |

## Privacy

- **Two connections, both on your click.** Locite goes online only to download a model from `huggingface.co` or to check for updates on `github.com`. Air-Gap mode is on by default and lifts only until that one task ends.
- **An encrypted index.** One SQLCipher database holds the index, with its key in the macOS Keychain. It also keeps your favorites and a record of which documents you opened in the last 90 days. You can turn that record off or clear it in Settings › Privacy. Only if you turn it on there, it also keeps the text of searches you opened a document from. There are no unencrypted caches or temp files.
- **Registered folders only.** Paths that climb out with `..` and symlinks that point outside are not followed.
- **Clean logs.** Document text, queries, file names, and keys never go into the logs.
- **Check it yourself.** Every official build comes from this repository alone, and the [Air-Gap check](docs/airgap-verification.md) takes about 15 minutes.

## Documentation

| To learn about | Read |
| --- | --- |
| Modules, data flow, and the network boundary | [docs/architecture.md](docs/architecture.md) |
| Why things are the way they are (ADRs) | [docs/decisions.md](docs/decisions.md) |
| What is next, and what changed | [docs/roadmap.md](docs/roadmap.md), [CHANGELOG.md](CHANGELOG.md) |
| Search quality and performance | [evals/README.md](evals/README.md), [docs/benchmarks.md](docs/benchmarks.md) |
| Roles, decisions, and releases | [GOVERNANCE.md](GOVERNANCE.md) |

## Contributing

Locite is built in the open, and help of every size counts: a bug report, a benchmark from your Mac ([#36](https://github.com/skyoo2003/locite/issues/36)), or a pull request. To run it from source on an Apple Silicon Mac with Rust, Node.js 26, and pnpm:

```sh
pnpm install
bash scripts/fetch-pdfium.sh
pnpm tauri dev
```

Before you open a pull request:

- Read [CONTRIBUTING.md](CONTRIBUTING.md) for the checks and how pull requests work.
- Pick a [good first issue](https://github.com/skyoo2003/locite/labels/good%20first%20issue) if you want a place to start.
- Follow the absolute rules in [CLAUDE.md](CLAUDE.md) and the [Code of Conduct](CODE_OF_CONDUCT.md) in every change.

If you find a way for data to leave the Mac, report it privately as [SECURITY.md](SECURITY.md) describes, not in a public issue.

## Sponsors

Locite is free. If it helps you, you can sponsor it through [GitHub Sponsors](https://github.com/sponsors/skyoo2003) or [Buy Me a Coffee](https://buymeacoffee.com/skyoo2003). Sponsorships pay for maintenance, and every feature stays the same for everyone, sponsor or not.

### Thank you

Only sponsors who agree are listed here, under the name or handle they choose. Ask anytime and we will take your name off.

No sponsors yet.

## License

[GPL-3.0-or-later](LICENSE). You may fork, change, and redistribute Locite, commercially too, as long as you publish the complete source under the same license. A fork you distribute needs its own name and icon ([TRADEMARK.md](TRADEMARK.md)). Model weights are separate data files, and each model's license is in `models/catalog.json`.
