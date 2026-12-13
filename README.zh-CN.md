# Locite

[English](README.md) · [한국어](README.ko.md) · [日本語](README.ja.md) · **简体中文**

**在自己的文档里搜索，每个答案的出处一目了然。文档和图片都不会离开你的 Mac。**

Locite 为你选定的文件夹建立索引，只在你的 Mac 上搜索。每条结果都会标明出处：哪个文件、第几页、什么位置，并附上原文。

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/hero-dark.webp">
  <img src="docs/images/hero-light.webp" alt="Locite：主窗口和快速搜索面板在本机中找到带出处的摘录">
</picture>

## 安装

```sh
brew install --cask skyoo2003/tap/locite
```

也可以直接从 [GitHub Releases](https://github.com/skyoo2003/locite/releases) 下载 DMG。发布版已签名，但还没有经过公证（notarization），所以第一次打开从 DMG 安装的应用时会被 macOS 拦下。到 **系统设置 > 隐私与安全性** 里点 **仍要打开** 就行。用 Homebrew 安装则不用这一步。

- 在不联网的 Mac 上安装：[docs/offline-install.md](docs/offline-install.md)
- 从源代码构建、验证官方版本：[docs/building.md](docs/building.md)
- 支持的 macOS 版本：[SUPPORT.md](SUPPORT.md)

> **目前是早期版本（0.1.x）。** 只支持搭载 Apple 芯片的 Mac。暂时没有 1.0 计划，所以任何版本都可能带来不兼容的改动。

## 功能

- **索引**：读取纯文本、Markdown、DOCX、PDF 和图片（PNG、JPEG）。图片和扫描版 PDF 里的文字由 macOS Vision 识别。文件一改，索引马上跟着更新。
- **混合搜索**：按适合查询的权重合并语义（向量）搜索和关键词搜索的结果。装上本地交叉编码器后，还会再调整一次靠前结果的顺序。关键词按英语、韩语、日语、中文各自的规则切分。
- **快速搜索**：在任何应用里按 `Cmd+Shift+Space` 就能打开搜索面板。打开文件、在访达中显示、复制引用，全程用键盘就够了。
- **提问**：在快速搜索里按 Tab，输入问题后按 Return。在设置 > 模型中安装的本地模型根据你的文档作答，每句话都引用它所依据的段落。没有出处的句子一律不显示。文档里找不到答案时，会直接说明。在资料库窗口的 **Ask** 标签页里提问还没有做。
- **对比和变更记录**：针对一个问题，把 2 到 5 份文档的说法并排对比。每一栏都附有引用段落和摘要，可能互相矛盾的地方会被标出来。还能查看过去 7 天、30 天或你标记的时间点以来新增、修改、改名或删除了哪些文档。
- **原文查看器**：打开结果时，资料库窗口会跳到引用的那一页，并高亮对应段落。双栏页面和表格也按正确顺序读取。详情面板会列出相关文档及相关的原因。
- **安全复制和分享**：复制引用之前，会找出邮箱、电话号码、卡号、密钥等个人信息并打上掩码。引用段落可以导出为加密的 `.locitepack`，只有知道密码的人才能打开。
- **搜索运算符**：`"精确短语"`、`ext:pdf`、`type:image`、`folder:<名称>`、`after:2025-01`、`before:2026`、`changed:7d`。输入的运算符会变成可以修改的筛选标签。
- **后台索引**：你在搜索时，索引会先等一等。用电池、开着低电量模式或 Mac 发热时，索引会放慢。也可以暂停，或者只在设定的时段运行。
- **离线安装**：每个版本都附带模型包。从没联过网的 Mac 也能照常安装使用。

## 隐私

- **文档不会离开你的 Mac。** 文档内容、文本块、嵌入向量、搜索词、文件路径，一样都不会发到网上。也没有遥测。
- **只有两种情况会联网。** 从 `huggingface.co` 下载模型，和在 `github.com` 检查更新，而且都要你点了按钮才会发生。Air-Gap 模式默认开启，只在这一项操作完成前临时解除。
- **索引加密存储。** 索引放在一个 SQLCipher 数据库里，密钥存在 macOS 钥匙串中。不会留下未加密的缓存或临时文件。
- **只读取登记过的文件夹。** 用 `..` 跳到上层的路径，以及指向文件夹外的符号链接，一律不跟随。
- **日志里也不留痕迹。** 文档正文、搜索词、文件名和密钥都不会写进日志。
- **欢迎亲自验证。** 每个官方版本都只用本仓库的代码构建。按照 [Air-Gap 验证步骤](docs/airgap-verification.md)操作，大约 15 分钟。

## 文档

详细文档只有英文版。

| 主题 | 文档 |
| --- | --- |
| 模块结构、数据流和网络边界 | [docs/architecture.md](docs/architecture.md) |
| 开发环境、检查和拉取请求 | [CONTRIBUTING.md](CONTRIBUTING.md) |
| 后续计划 | [docs/roadmap.md](docs/roadmap.md) |
| 各版本的变更 | [CHANGELOG.md](CHANGELOG.md) |
| 架构决策记录（ADR） | [docs/decisions.md](docs/decisions.md) |
| 搜索质量与性能 | [evals/README.md](evals/README.md)、[docs/benchmarks.md](docs/benchmarks.md) |
| 角色、决策和发布流程 | [GOVERNANCE.md](GOVERNANCE.md) |
| 报告安全漏洞 | [SECURITY.md](SECURITY.md) |

## 赞助

Locite 是免费的开源软件。如果它帮到了你，欢迎通过 [GitHub Sponsors](https://github.com/sponsors/skyoo2003) 或 [Buy Me a Coffee](https://buymeacoffee.com/skyoo2003) 赞助。赞助会用在项目维护上，谢谢你的心意。赞不赞助，大家用到的功能都完全一样。

### 致谢

只有同意公开的赞助者才会列在这里，名称或账号由本人决定。想撤下随时告诉我们。

暂无赞助者。

## 参与贡献

随时欢迎参与贡献，请先读 [CONTRIBUTING.md](CONTRIBUTING.md)。所有改动都要遵守 [CLAUDE.md](CLAUDE.md) 里的绝对规则和[行为准则](CODE_OF_CONDUCT.md)。如果发现数据可能流出 Mac 的途径，请不要提交公开 Issue，按 [SECURITY.md](SECURITY.md) 的说明私下报告。

## 许可证

[GPL-3.0-or-later](LICENSE)。只要以同一许可证公开完整源代码，就可以自由复刻、修改和再分发 Locite，商业用途也不例外。不过，对外分发的复刻版要换上自己的名称和图标（[TRADEMARK.md](TRADEMARK.md)）。模型权重是独立于程序的数据文件，各模型的许可证记录在 `models/catalog.json` 中。
