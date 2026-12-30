<div align="center">

<img src="src-tauri/icons/128x128@2x.png" width="96" height="96" alt="">

# Locite

**自分の文書に質問できます。回答はローカルで、一文ごとに出典付き。**

意味やキーワードでの検索もできます。文書は Mac の外には出ません。

[![CI](https://github.com/skyoo2003/locite/actions/workflows/ci.yml/badge.svg)](https://github.com/skyoo2003/locite/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/skyoo2003/locite)](https://github.com/skyoo2003/locite/releases)
[![License: GPL-3.0-or-later](https://img.shields.io/badge/license-GPL--3.0--or--later-blue)](LICENSE)

[ウェブサイト](https://skyoo2003.github.io/locite/ja/) · [インストール](#インストール) · [機能](#機能) · [プライバシー](#プライバシー) · [ドキュメント](#ドキュメント) · [コントリビューション](#コントリビューション)

[English](README.md) · [한국어](README.ko.md) · **日本語** · [简体中文](README.zh-CN.md)

</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/hero-dark.webp">
  <img src="docs/images/hero-light.webp" alt="Locite: メインウィンドウとクイック検索パネルが、この Mac の中で出典付きの抜粋を見つけている様子">
</picture>

## Locite を選ぶ理由

- **すべて Mac の中で完結します。** インデックス化、検索、回答はローカルモデルで行います。文書の内容、検索クエリ、ファイルパスのどれもネットワークに送らず、テレメトリもありません。
- **どの答えにも出典が付きます。** 検索結果と回答の一文ごとに、ファイル、ページ、該当箇所を引用します。出典のない文は表示しません。
- **誰でも無料です。** GPL で公開しているオープンソースです。有料プランも、機能の制限もありません。

## インストール

Locite は Apple Silicon の Mac で動きます([SUPPORT.md](SUPPORT.md))。[Homebrew](https://brew.sh) でインストールします。

```sh
brew install --cask skyoo2003/tap/locite
```

ほかの方法でもインストールできます。

| 方法 | 手順 |
| --- | --- |
| DMG | [GitHub Releases](https://github.com/skyoo2003/locite/releases) からダウンロード |
| ネットなし | DMG とモデルキットで[オフラインインストール](docs/offline-install.md) |
| ソース | [自分でビルド](docs/building.md) |

> [!NOTE]
> リリースには署名していますが、まだ公証(notarization)を受けていないため、DMG から入れたアプリを初めて開くと macOS がブロックします。**システム設定 > プライバシーとセキュリティ**で**このまま開く**をクリックしてください。Homebrew ならこの手順は不要です。

初期リリース(0.1.x)のため、どのリリースでも互換性のない変更が入ることがあります。

### はじめに

1. **フォルダを選びます。** Locite は追加したフォルダだけを読み、ファイルが変わるとインデックスを更新します。
2. **モデルを追加します。** 検索モデルを一度だけダウンロードするか、[モデルキット](docs/offline-install.md)から読み込みます。質問機能を使うときだけ、回答モデルをもう 1 つ追加します。
3. **どのアプリからでも検索します。** `Cmd+Shift+Space` を押して探したい内容を入力するか、Tab を押して質問します。

## 機能

### 検索と質問

- **検索**: テキスト、Markdown、DOCX、PDF、画像ファイルを探せます。スキャンした文書も macOS Vision か、選んだ Qwen3-VL か Gemma 4 のモデルで文字を認識して探します。Word 文書の脚注と文末脚注は読みますが、コメント、ヘッダー、フッターは読みません。意味とキーワードを組み合わせ、キーワードは英語、韓国語、日本語、中国語それぞれに合わせて区切ります。
- **クイック検索**: どのアプリからでも `Cmd+Shift+Space` で開けます。ファイルを開く、Finder で表示する、引用をコピーする、までキーボードだけで済みます。
- **質問**: クイック検索で Tab を押すと、ローカルモデルが文書と、文書が指す条文、別表、ファイルをもとに答え、一文ごとに引用を付けます。文書に答えがなければ、そう伝えます。メインウィンドウの「Ask」（質問）タブでも答え、続けて質問できます。
- **入力しながら絞り込み**: `ext:pdf`、`type:image`、`folder:<名前>`、`after:2025-01`、`changed:7d`、`"完全一致のフレーズ"`。

### 閲覧、比較、共有

- **原文を読む**: 結果を開くと引用したページで該当箇所が強調され、関連する文書が隣に並びます。検索欄が空のときは、お気に入りと最近開いた文書、それらに似た文書を表示します。
- **比較と変更の追跡**: 1 つの質問について 2〜5 件の文書が何と言っているかを並べて見られ、食い違いそうな箇所に印が付きます。ある日付や印を付けた時点以降に追加、変更、名前変更、削除された文書も確認できます。
- **安全なコピーと共有**: 引用をコピーしたり Markdown に書き出したりする前に、メールアドレス、電話番号、カード番号、鍵などの個人情報を伏せます。

### インデックスとモデル

- **バックグラウンドでのインデックス化**: 検索中はインデックス化を待たせ、バッテリー駆動中や Mac が熱いときはゆっくり進めます。
- **モデルを選ぶ**: 設定 › モデルで選べます。回答モデルはどれも MIT または Apache-2.0 です。

| 用途 | 選べるモデル |
| --- | --- |
| 検索 | bge-small、multilingual-e5、Qwen3-Embedding、EmbeddingGemma 2 |
| ランキング | mmarco、bge-reranker-v2-m3、Qwen3-Reranker |
| 回答 | Phi-4-mini、Qwen3、Gemma 4 |
| スキャンしたページの読み取り | Apple Vision、Qwen3-VL、Gemma 4 |

## プライバシー

- **通信は 2 つだけで、どちらもボタンを押したときだけです。** ネットにつなぐのは、`huggingface.co` からモデルをダウンロードするときと、`github.com` でアップデートを確認するときだけです。エアギャップモードは最初からオンで、その作業が終わるまでの間だけ外れます。
- **インデックスは暗号化します。** 1 つの SQLCipher データベースにまとめ、鍵は macOS のキーチェーンに置きます。お気に入りと、過去 90 日間に開いた文書の記録もここだけに保存します。開いた文書の記録は、設定 › プライバシーでオフにしたり消去したりできます。文書を開いた検索の検索語は、同じ画面でオンにした場合だけ保存します。暗号化していないキャッシュや一時ファイルは作りません。
- **読むのは登録したフォルダだけです。** `..` で上の階層へ抜けるパスや、フォルダの外を指すシンボリックリンクはたどりません。
- **ログにも残しません。** 文書の本文、検索クエリ、ファイル名、鍵はログに書き込みません。
- **自分で確かめてください。** 公式ビルドはすべてこのリポジトリのコードだけから作っており、[エアギャップの検証手順](docs/airgap-verification.md)は 15 分ほどで終わります。

## ドキュメント

詳しいドキュメントは英語のみです。

| 知りたいこと | ドキュメント |
| --- | --- |
| モジュール構成、データの流れ、ネットワークの境界 | [docs/architecture.md](docs/architecture.md) |
| 今の設計になった理由(ADR) | [docs/decisions.md](docs/decisions.md) |
| 今後の計画と変更点 | [docs/roadmap.md](docs/roadmap.md)、[CHANGELOG.md](CHANGELOG.md) |
| 検索の品質と性能 | [evals/README.md](evals/README.md)、[docs/benchmarks.md](docs/benchmarks.md) |
| 役割、意思決定、リリース手順 | [GOVERNANCE.md](GOVERNANCE.md) |

## コントリビューション

Locite はオープンに開発しています。バグ報告、手元の Mac で測ったベンチマーク([#36](https://github.com/skyoo2003/locite/issues/36))、プルリクエストなど、大きさを問わずどんな協力も歓迎します。Rust、Node.js 26、pnpm が入った Apple Silicon の Mac でソースから動かすには:

```sh
pnpm install
bash scripts/fetch-pdfium.sh
pnpm tauri dev
```

プルリクエストを出す前に確認してください。

- チェックの方法とプルリクエストの流れは [CONTRIBUTING.md](CONTRIBUTING.md) にあります。
- 何から始めるか迷ったら、[good first issue](https://github.com/skyoo2003/locite/labels/good%20first%20issue) から選んでください。
- すべての変更は [CLAUDE.md](CLAUDE.md) の絶対ルールと[行動規範](CODE_OF_CONDUCT.md)に従います。

データが Mac の外に漏れる経路を見つけたら、公開の Issue ではなく [SECURITY.md](SECURITY.md) の手順で非公開で報告してください。

## スポンサー

Locite は無料です。役に立ったら [GitHub Sponsors](https://github.com/sponsors/skyoo2003) か [Buy Me a Coffee](https://buymeacoffee.com/skyoo2003) で支援していただけると助かります。支援金は保守に使い、支援の有無にかかわらず、すべての機能は誰にとっても同じです。

### 謝辞

同意してくださったスポンサーだけを、希望する名前やアカウントでここに載せます。外してほしいときはいつでもお知らせください。

スポンサーはまだいません。

## ライセンス

[GPL-3.0-or-later](LICENSE) です。ソース全体を同じライセンスで公開すれば、商用も含めて自由にフォーク、改変、再配布できます。フォークを配布するときは名前とアイコンを変えてください([TRADEMARK.md](TRADEMARK.md))。モデルの重みはプログラムとは別のデータファイルで、モデルごとのライセンスは `models/catalog.json` にあります。
