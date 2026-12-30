<div align="center">

<img src="src-tauri/icons/128x128@2x.png" width="96" height="96" alt="">

# Locite

**向你的文档提问。回答在本地生成，每句都有出处。**

也可以按语义或关键词搜索。文档不会离开你的 Mac。

[![CI](https://github.com/skyoo2003/locite/actions/workflows/ci.yml/badge.svg)](https://github.com/skyoo2003/locite/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/skyoo2003/locite)](https://github.com/skyoo2003/locite/releases)
[![License: GPL-3.0-or-later](https://img.shields.io/badge/license-GPL--3.0--or--later-blue)](LICENSE)

[网站](https://skyoo2003.github.io/locite/zh/) · [安装](#安装) · [功能](#功能) · [隐私](#隐私) · [文档](#文档) · [参与贡献](#参与贡献)

[English](README.md) · [한국어](README.ko.md) · [日本語](README.ja.md) · **简体中文**

</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/hero-dark.webp">
  <img src="docs/images/hero-light.webp" alt="Locite：主窗口和快速搜索面板在这台 Mac 上找到带出处的摘录">
</picture>

## 为什么选择 Locite

- **一切都在你的 Mac 上完成。** 索引、搜索和回答都使用本地模型。文档内容、搜索词、文件路径一样都不会发到网上，也没有遥测。
- **每个答案都有出处。** 每条结果、回答里的每一句都会注明文件、页码和原文段落。没有出处的句子一律不显示。
- **对所有人免费。** Locite 以 GPL 开源，没有付费版，也没有锁住的功能。

## 安装

Locite 运行在 Apple Silicon 的 Mac 上（[SUPPORT.md](SUPPORT.md)）。用 [Homebrew](https://brew.sh) 安装：

```sh
brew install --cask skyoo2003/tap/locite
```

也可以用其他方式安装：

| 方式 | 从哪里开始 |
| --- | --- |
| DMG | 从 [GitHub Releases](https://github.com/skyoo2003/locite/releases) 下载 |
| 离线 | 用 DMG 和模型包[离线安装](docs/offline-install.md) |
| 源码 | [自行构建](docs/building.md) |

> [!NOTE]
> 发布版已签名，但还没有经过公证（notarization），所以第一次打开从 DMG 安装的应用时 macOS 会拦截。请在 **系统设置 > 隐私与安全性** 中点击 **仍要打开**。用 Homebrew 安装则不需要这一步。

目前是早期版本（0.1.x），任何一个版本都可能带来不兼容的改动。

### 开始使用

1. **选择文件夹。** Locite 只读取你添加的文件夹。文件有改动时，索引会随之更新。
2. **添加模型。** 下载一次搜索模型，或者从[模型包](docs/offline-install.md)导入。回答模型是可选的，只有提问时才需要。
3. **在任何应用中搜索。** 按 `Cmd+Shift+Space` 输入要找的内容，或者按 Tab 提问。

## 功能

### 搜索与提问

- **搜索**：文本、Markdown、DOCX、PDF 和图片文件都能搜，扫描件也会用 macOS Vision 或你选的 Qwen3-VL 或 Gemma 4 模型识别文字后再搜。Word 文档的脚注和尾注会读取，批注、页眉和页脚不读取。同时考虑语义和关键词，关键词按英文、韩文、日文、中文各自的方式切分。
- **快速搜索**：在任何应用里按 `Cmd+Shift+Space` 即可打开。打开文件、在 Finder 中显示、复制引用，全部用键盘完成。
- **提问**：在快速搜索里按 Tab，本地模型会根据你的文档以及文档中提到的条款、附表和文件回答，每一句都附上引用。文档里没有答案时，会直接说明。主窗口的“Ask”（提问）标签页也能回答，还可以继续追问。
- **边输入边筛选**：`ext:pdf`、`type:image`、`folder:<名称>`、`after:2025-01`、`changed:7d`、`"精确短语"`。

### 阅读、对比与分享

- **阅读原文**：打开结果时会跳到引用的页面并高亮对应段落，旁边列出相关文档。搜索框为空时，会列出收藏的文档、最近打开的文档，以及与它们相似的文档。
- **对比与变更追踪**：并排查看 2 到 5 份文档对同一个问题的说法，并标出可能矛盾的地方。还能查看某个日期或你标记的时间点之后新增、修改、重命名或删除的文档。
- **安全复制与分享**：复制引用或导出为 Markdown 之前，会先遮盖电子邮件、电话号码、银行卡号、密钥等个人信息。

### 索引与模型

- **后台索引**：搜索时索引会先让路，使用电池或 Mac 发热时会放慢速度。
- **选择模型**：在“设置 › 模型”中选择。回答模型都采用 MIT 或 Apache-2.0 许可。

| 用途 | 可选模型 |
| --- | --- |
| 搜索 | bge-small、multilingual-e5、Qwen3-Embedding、EmbeddingGemma 2 |
| 排序 | mmarco、bge-reranker-v2-m3、Qwen3-Reranker |
| 回答 | Phi-4-mini、Qwen3、Gemma 4 |
| 读取扫描页面 | Apple Vision、Qwen3-VL、Gemma 4 |

## 隐私

- **只有两种联网，都要你点按钮。** 只有从 `huggingface.co` 下载模型和在 `github.com` 检查更新时才会联网。Air-Gap 模式默认开启，只在这一项操作完成前临时解除。
- **索引加密存储。** 索引放在一个 SQLCipher 数据库里，密钥存在 macOS 钥匙串中。收藏和最近 90 天打开过哪些文档也只记录在这里，其中打开记录可以在“设置 › 隐私”中关闭或清除。只有在那里手动开启后，才会保存你从中打开过文档的搜索词。不会留下未加密的缓存或临时文件。
- **只读取登记过的文件夹。** 用 `..` 跳到上层的路径，以及指向文件夹外的符号链接，一律不跟随。
- **日志里也不留痕迹。** 文档正文、搜索词、文件名和密钥都不会写进日志。
- **欢迎亲自验证。** 每个官方版本都只用本仓库的代码构建，按照 [Air-Gap 验证步骤](docs/airgap-verification.md)操作大约 15 分钟。

## 文档

详细文档只有英文版。

| 想了解 | 文档 |
| --- | --- |
| 模块结构、数据流和网络边界 | [docs/architecture.md](docs/architecture.md) |
| 现在这样设计的原因（ADR） | [docs/decisions.md](docs/decisions.md) |
| 后续计划和变更记录 | [docs/roadmap.md](docs/roadmap.md)、[CHANGELOG.md](CHANGELOG.md) |
| 搜索质量和性能 | [evals/README.md](evals/README.md)、[docs/benchmarks.md](docs/benchmarks.md) |
| 角色、决策和发布流程 | [GOVERNANCE.md](GOVERNANCE.md) |

## 参与贡献

Locite 公开开发，任何大小的帮助都很重要：一份 bug 报告、一组在你的 Mac 上测得的基准数据（[#36](https://github.com/skyoo2003/locite/issues/36)），或者一个拉取请求。在装有 Rust、Node.js 26 和 pnpm 的 Apple Silicon Mac 上从源码运行：

```sh
pnpm install
bash scripts/fetch-pdfium.sh
pnpm tauri dev
```

提交拉取请求之前，请注意：

- 检查方法和拉取请求流程见 [CONTRIBUTING.md](CONTRIBUTING.md)。
- 不知道从哪里开始的话，可以挑一个 [good first issue](https://github.com/skyoo2003/locite/labels/good%20first%20issue)。
- 所有改动都必须遵守 [CLAUDE.md](CLAUDE.md) 中的绝对规则和[行为准则](CODE_OF_CONDUCT.md)。

如果发现数据可能流出 Mac 的途径，请不要公开提 issue，而是按照 [SECURITY.md](SECURITY.md) 的说明私下报告。

## 赞助

Locite 是免费的。如果它对你有帮助，欢迎通过 [GitHub Sponsors](https://github.com/sponsors/skyoo2003) 或 [Buy Me a Coffee](https://buymeacoffee.com/skyoo2003) 赞助。赞助用于项目维护，无论是否赞助，所有功能对每个人都一样。

### 致谢

只列出同意公开的赞助者，并使用他们选择的名字或账号。随时告诉我们，我们就会移除。

暂时还没有赞助者。

## 许可证

[GPL-3.0-or-later](LICENSE)。只要以同样的许可证公开完整源码，你就可以自由地分叉、修改和再发布 Locite，包括商业用途。分发分叉版本时需要使用不同的名称和图标（[TRADEMARK.md](TRADEMARK.md)）。模型权重是独立于程序的数据文件，各模型的许可证记录在 `models/catalog.json` 中。
