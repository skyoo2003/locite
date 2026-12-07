# Locite

[English](README.md) · [한국어](README.ko.md) · **日本語** · [简体中文](README.zh-CN.md)

**自分の文書から探して、出典までその場で確かめられます。文書も画像も Mac の外には出ません。**

Locite は、選んだフォルダの文書をインデックス化し、Mac の中だけで検索します。結果には必ず出典が付き、どのファイルの何ページ、どの位置にある文なのかを原文のまま表示します。

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/hero-dark.webp">
  <img src="docs/images/hero-light.webp" alt="Locite: メインウィンドウとクイック検索パネルが、この Mac の中で出典付きの抜粋を見つける様子">
</picture>

## インストール

```sh
brew install --cask skyoo2003/tap/locite
```

[GitHub Releases](https://github.com/skyoo2003/locite/releases) から DMG を直接ダウンロードしても構いません。リリースには署名していますが、まだ公証（notarization）を受けていないため、DMG から入れたアプリを初めて開くと macOS に止められます。**システム設定 > プライバシーとセキュリティ** で **このまま開く** を押してください。Homebrew で入れた場合、この手順はいりません。

- ネットにつながらない Mac に入れる: [docs/offline-install.md](docs/offline-install.md)
- ソースからビルドする、公式ビルドを検証する: [docs/building.md](docs/building.md)
- 対応している macOS のバージョン: [SUPPORT.md](SUPPORT.md)

> **現在は初期リリース（0.1.x）です。** 今使える機能は、インデックス作成、ハイブリッド検索、クイック検索、エアギャップです。出典付きの質疑応答と要約はまだありません。Apple シリコン搭載の Mac 専用です。1.0 の予定はまだないため、どのリリースでも互換性のない変更が入ることがあります。

## 機能

- **インデックス作成**: テキスト、Markdown、DOCX、PDF、画像（PNG、JPEG）を読み込みます。画像やスキャンした PDF の文字は macOS Vision で読み取ります。ファイルが変われば、インデックスもすぐ追いつきます。
- **ハイブリッド検索**: 意味検索（ベクトル）とキーワード検索の結果を RRF でまとめます。ローカルのクロスエンコーダを入れると、上位の順位をもう一度整えます。キーワードは英語、韓国語、日本語、中国語それぞれに合わせて区切ります。
- **クイック検索**: どのアプリからでも `Cmd+Shift+Space` で検索パネルが開きます。ファイルを開く、Finder で表示する、引用をコピーする、までキーボードだけで済みます。
- **検索演算子**: `"完全一致のフレーズ"`、`ext:pdf`、`type:image`、`folder:<名前>`、`after:2025-01`、`before:2026`
- **バックグラウンドでのインデックス作成**: 検索している間はインデックス作成を待たせます。バッテリー駆動中、低電力モード中、Mac が熱いときはペースを落とします。止めておくことも、決めた時間帯だけ動かすこともできます。
- **オフラインインストール**: リリースごとにモデルキットを用意しています。一度もネットにつないだことのない Mac でも、そのまま入れて使えます。

## プライバシー

- **文書は Mac の外に出ません。** 文書の内容、チャンク、埋め込み、検索クエリ、ファイルパスのどれもネットワークに送りません。テレメトリもありません。
- **ネットにつなぐのは 2 つの場面だけです。** `huggingface.co` からモデルをダウンロードするときと、`github.com` でアップデートを確認するときです。どちらもボタンを押したときにしか通信しません。エアギャップモードは最初からオンで、その作業が終わるまでの間だけ外れます。
- **インデックスは暗号化して保存します。** 1 つの SQLCipher データベースにまとめ、鍵は macOS のキーチェーンに置きます。暗号化していないキャッシュや一時ファイルは作りません。
- **読むのは登録したフォルダだけです。** `..` で上の階層へ抜けるパスや、フォルダの外を指すシンボリックリンクはたどりません。
- **ログにも残しません。** 文書の本文、検索クエリ、ファイル名、鍵はログに書き込みません。
- **自分で確かめてください。** 公式ビルドはすべて、このリポジトリのコードだけから作っています。[エアギャップの検証手順](docs/airgap-verification.md)は 15 分ほどで終わります。

## ドキュメント

詳しいドキュメントは英語版のみです。

| 内容 | ドキュメント |
| --- | --- |
| モジュール構成、データの流れ、ネットワーク境界 | [docs/architecture.md](docs/architecture.md) |
| 開発環境、チェック、プルリクエスト | [CONTRIBUTING.md](CONTRIBUTING.md) |
| 今後の計画 | [docs/roadmap.md](docs/roadmap.md) |
| リリースごとの変更点 | [CHANGELOG.md](CHANGELOG.md) |
| アーキテクチャ決定記録（ADR） | [docs/decisions.md](docs/decisions.md) |
| 検索の品質と性能 | [evals/README.md](evals/README.md)、[docs/benchmarks.md](docs/benchmarks.md) |
| 役割、意思決定、リリース手順 | [GOVERNANCE.md](GOVERNANCE.md) |
| 脆弱性の報告 | [SECURITY.md](SECURITY.md) |

## スポンサー

Locite は無料のオープンソースです。役に立ったと感じたら、[GitHub Sponsors](https://github.com/sponsors/skyoo2003) か [Buy Me a Coffee](https://buymeacoffee.com/skyoo2003) から支援していただけるとうれしいです。支援はプロジェクトのメンテナンスに使います。お気持ちに感謝します。支援してもしなくても、すべての機能は誰にとっても同じです。

### 謝辞

同意いただいたスポンサーだけを、ご希望の名前やアカウント名でここに載せます。外してほしいときは、いつでもお知らせください。

スポンサーはまだいません。

## コントリビューション

コントリビューションはいつでも歓迎です。まず [CONTRIBUTING.md](CONTRIBUTING.md) を読んでください。どの変更も、[CLAUDE.md](CLAUDE.md) の絶対ルールと[行動規範](CODE_OF_CONDUCT.md)を守る必要があります。データが Mac の外に漏れる経路を見つけたら、公開の Issue にはせず、[SECURITY.md](SECURITY.md) の手順で非公開で知らせてください。

## ライセンス

[GPL-3.0-or-later](LICENSE) です。ソースコード全体を同じライセンスで公開すれば、商用利用も含めて自由にフォーク、改変、再配布できます。ただし、配布するフォークには別の名前とアイコンを付けてください（[TRADEMARK.md](TRADEMARK.md)）。モデルの重みはプログラムとは別のデータファイルで、モデルごとのライセンスは `models/catalog.json` に書いてあります。
