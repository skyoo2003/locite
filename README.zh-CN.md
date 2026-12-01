# Locite

[English](README.md) · [한국어](README.ko.md) · [日本語](README.ja.md) · **简体中文**

**搜索你自己的文档，查看带出处的答案。你的文档、图片等文件不会被发送到互联网。**

Locite 为你选定的文件夹建立索引，所有搜索都在本机完成。每条结果都附有出处：文件、页码、位置和原文摘录。

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="site/assets/screens/main-search-results-dark.webp">
  <img src="site/assets/screens/main-search-results-light.webp" alt="Locite 主窗口：搜索结果与带出处的摘录">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="site/assets/screens/quick-search-preview-dark.webp">
  <img src="site/assets/screens/quick-search-preview-light.webp" alt="按 Cmd+Shift+Space 打开的快速搜索面板">
</picture>

## 安装

```sh
brew install --cask skyoo2003/tap/locite
```

也可以从 [GitHub Releases](https://github.com/skyoo2003/locite/releases) 直接下载 DMG。发布版已签名，但尚未经过公证（notarization），因此首次打开从 DMG 安装的应用时，macOS 会阻止其运行。请前往 **系统设置 > 隐私与安全性**，点击 **仍要打开**。通过 Homebrew 安装则无需这一步。

- 无网络的 Mac：[docs/offline-install.md](docs/offline-install.md)
- 从源代码构建、验证官方版本：[docs/building.md](docs/building.md)
- 支持的 macOS 版本：[SUPPORT.md](SUPPORT.md)

> **状态：早期版本（0.1.x）。** 索引、混合搜索、快速搜索和 Air-Gap 防护现已可用。带出处的问答和摘要尚未实现。仅支持搭载 Apple 芯片的 Mac。目前尚无 1.0 计划，任何版本都可能包含不兼容的改动。

## 功能

- **索引。** 支持纯文本、Markdown、DOCX、PDF 和图片（PNG、JPEG）。图片和扫描版 PDF 通过 macOS Vision 进行 OCR。文件一有变动，文件夹监视器就会更新索引。
- **混合搜索。** 用 RRF 融合向量搜索和关键词搜索的结果，还可以选用本地交叉编码器重新排序。关键词分析支持英语、韩语、日语和中文。
- **快速搜索。** 在任何地方按 `Cmd+Shift+Space` 即可打开搜索面板。只用键盘就能打开文件、在访达中显示，或复制引用。
- **搜索运算符。** `"精确短语"`、`ext:pdf`、`type:image`、`folder:<名称>`、`after:2025-01`、`before:2026`。
- **后台索引。** 搜索时索引会主动让出资源；使用电池、开启低电量模式或 Mac 发热时会放慢速度。你也可以暂停索引，或只在指定时段运行。
- **离线安装。** 每个版本都附带模型包，从不联网的 Mac 也能安装和使用。

## 隐私

- **与文档有关的任何信息都不会离开本机。** 应用从不通过网络发送文档内容、文本块、嵌入向量、搜索词或文件路径，也没有遥测。
- **网络请求只有两种。** 从 `huggingface.co` 下载模型，以及在 `github.com` 检查更新，都只在你点击相应按钮时发出。Air-Gap 模式默认开启，仅在该操作进行期间临时解除。
- **静态加密。** 索引存放在一个 SQLCipher 数据库中，密钥保存在 macOS 钥匙串里。不产生明文缓存或临时文件。
- **只读取授权路径。** 只读取你登记的文件夹内的文件，拒绝含 `..` 的路径和指向文件夹之外的符号链接。
- **日志不含隐私。** 日志中不会出现文档正文、搜索词、文件名或密钥。
- **可自行验证。** 本仓库就是每个官方版本的完整源代码。大约 15 分钟即可[亲自验证 Air-Gap](docs/airgap-verification.md)。

## 文档

详细文档仅提供英文版。

| 主题 | 文档 |
| --- | --- |
| 模块结构、数据流和网络边界 | [docs/architecture.md](docs/architecture.md) |
| 开发环境、检查和拉取请求 | [CONTRIBUTING.md](CONTRIBUTING.md) |
| 后续计划 | [docs/roadmap.md](docs/roadmap.md) |
| 各版本的变更 | [CHANGELOG.md](CHANGELOG.md) |
| 架构决策记录（ADR） | [docs/decisions.md](docs/decisions.md) |
| 搜索质量与性能 | [eval/README.md](eval/README.md)、[docs/benchmarks.md](docs/benchmarks.md) |
| 角色、决策和发布流程 | [GOVERNANCE.md](GOVERNANCE.md) |
| 报告安全漏洞 | [SECURITY.md](SECURITY.md) |

## 赞助

Locite 免费。所有功能对每个人都一样，没有功能锁、用量限制、升级提示或付款代码。我们通过 [GitHub Sponsors](https://github.com/sponsors/skyoo2003) 和 [Buy Me a Coffee](https://buymeacoffee.com/skyoo2003) 接受赞助，所得用于代码签名和日常维护。赞助不会给应用增加任何功能。赞助目标和季度报告见 [docs/funding.md](docs/funding.md)。

### 致谢

暂无赞助者。

## 参与贡献

欢迎参与贡献，请先阅读 [CONTRIBUTING.md](CONTRIBUTING.md)。所有改动都必须遵守 [CLAUDE.md](CLAUDE.md) 中的绝对规则和[行为准则](CODE_OF_CONDUCT.md)。如果发现数据可能离开本机的途径，请按 [SECURITY.md](SECURITY.md) 所述私下报告，不要提交公开 Issue。

## 许可证

[GPL-3.0-or-later](LICENSE)。只要以同一许可证提供完整源代码，你就可以复刻、修改和再分发 Locite，包括用于商业用途。对外分发的复刻版必须使用不同的名称和图标（[TRADEMARK.md](TRADEMARK.md)）。模型权重是独立于程序的数据文件，各模型的许可证记录在 `models/catalog.json` 中。
