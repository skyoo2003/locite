# Locite

[English](README.md) · [한국어](README.ko.md) · **日本語** · [简体中文](README.zh-CN.md)

**手元の文書を検索し、出典付きの答えを確認できます。文書や画像などのファイルがインターネットに送られることはありません。**

Locite は、指定したフォルダの文書をインデックス化し、検索をすべてデバイス上で処理します。検索結果には必ず出典として、ファイル、ページ、位置、原文の抜粋が付きます。

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="site/assets/screens/main-search-results-dark.webp">
  <img src="site/assets/screens/main-search-results-light.webp" alt="Locite のメインウィンドウ: 検索結果と出典付きの抜粋">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="site/assets/screens/quick-search-preview-dark.webp">
  <img src="site/assets/screens/quick-search-preview-light.webp" alt="Cmd+Shift+Space で開くクイック検索パネル">
</picture>

## インストール

```sh
brew install --cask skyoo2003/tap/locite
```

[GitHub Releases](https://github.com/skyoo2003/locite/releases) から DMG を直接ダウンロードすることもできます。リリースは署名済みですが、まだ公証（notarization）を受けていません。そのため、ダウンロードした DMG からインストールしたアプリを初めて開くと、macOS に起動をブロックされます。その場合は **システム設定 > プライバシーとセキュリティ** で **このまま開く** をクリックしてください。Homebrew でインストールすれば、この手順は不要です。

- ネットワークのない Mac: [docs/offline-install.md](docs/offline-install.md)
- ソースからのビルドと公式ビルドの検証: [docs/building.md](docs/building.md)
- 対応する macOS のバージョン: [SUPPORT.md](SUPPORT.md)

> **ステータス: 初期リリース（0.1.x）。** インデックス作成、ハイブリッド検索、クイック検索、エアギャップガードは動作します。出典付きの質疑応答と要約はまだ実装していません。Apple シリコン搭載の Mac にのみ対応しています。1.0 の予定はまだなく、どのリリースでも互換性のない変更が入る可能性があります。

## 機能

- **インデックス作成。** テキスト、Markdown、DOCX、PDF、画像（PNG、JPEG）に対応します。画像とスキャンした PDF は macOS Vision で OCR します。ファイルが変わると、フォルダ監視がインデックスをすぐに更新します。
- **ハイブリッド検索。** ベクトル検索とキーワード検索の結果を RRF で統合し、必要に応じてローカルのクロスエンコーダで再ランキングします。キーワードは英語、韓国語、日本語、中国語に合わせて解析します。
- **クイック検索。** どこからでも `Cmd+Shift+Space` で検索パネルを開けます。ファイルを開く、Finder で表示する、引用をコピーする、といった操作をキーボードだけで行えます。
- **検索演算子。** `"完全一致のフレーズ"`、`ext:pdf`、`type:image`、`folder:<名前>`、`after:2025-01`、`before:2026`。
- **バックグラウンドでのインデックス作成。** 検索中はインデックス作成を後回しにし、バッテリー駆動時、低電力モード時、Mac が高温のときは速度を落とします。一時停止や、決まった時間帯だけ動かす設定もできます。
- **オフラインインストール。** リリースごとにモデルキットを同梱しているので、一度もネットワークにつながない Mac でもインストールして使えます。

## プライバシー

- **文書に関する情報はデバイスから出ません。** 文書の内容、チャンク、埋め込み、検索クエリ、ファイルパスをネットワークに送ることはなく、テレメトリもありません。
- **ネットワーク通信は 2 種類だけです。** `huggingface.co` からのモデルのダウンロードと、`github.com` でのアップデート確認です。どちらもユーザーがボタンを押したときにだけ行います。エアギャップモードは既定でオンで、その操作の間だけ一時的に解除されます。
- **保存データの暗号化。** インデックスは 1 つの SQLCipher データベースに保存し、鍵は macOS のキーチェーンで管理します。平文のキャッシュや一時ファイルは作りません。
- **許可したパスだけを読み取り。** 登録したフォルダ内のファイルだけを読み取ります。`..` を含むパスや、フォルダの外を指すシンボリックリンクは拒否します。
- **ログの保護。** ログに文書の本文、検索クエリ、ファイル名、鍵が残ることはありません。
- **自分で検証可能。** このリポジトリは、すべての公式ビルドの完全なソースコードです。15 分ほどで[エアギャップを自分で検証](docs/airgap-verification.md)できます。

## ドキュメント

詳細なドキュメントは英語のみです。

| 内容 | ドキュメント |
| --- | --- |
| モジュール構成、データの流れ、ネットワーク境界 | [docs/architecture.md](docs/architecture.md) |
| 開発環境、チェック、プルリクエスト | [CONTRIBUTING.md](CONTRIBUTING.md) |
| 今後の計画 | [docs/roadmap.md](docs/roadmap.md) |
| リリースごとの変更点 | [CHANGELOG.md](CHANGELOG.md) |
| アーキテクチャ決定記録（ADR） | [docs/decisions.md](docs/decisions.md) |
| 検索の品質と性能 | [eval/README.md](eval/README.md)、[docs/benchmarks.md](docs/benchmarks.md) |
| 役割、意思決定、リリース手順 | [GOVERNANCE.md](GOVERNANCE.md) |
| 脆弱性の報告 | [SECURITY.md](SECURITY.md) |

## スポンサー

Locite は無料です。すべての機能が誰にとっても同じように動き、機能制限、利用回数の上限、アップグレードの案内、決済コードはありません。スポンサーからの支援は [GitHub Sponsors](https://github.com/sponsors/skyoo2003) と [Buy Me a Coffee](https://buymeacoffee.com/skyoo2003) で受け付け、コード署名とメンテナンスに充てます。スポンサーになっても、アプリに追加される機能はありません。目標額と四半期ごとの報告は [docs/funding.md](docs/funding.md) にあります。

### 謝辞

スポンサーはまだいません。

## コントリビューション

コントリビューションを歓迎します。まず [CONTRIBUTING.md](CONTRIBUTING.md) をお読みください。すべての変更は、[CLAUDE.md](CLAUDE.md) の絶対ルールと[行動規範](CODE_OF_CONDUCT.md)に従う必要があります。データがデバイスの外に出る経路を見つけた場合は、公開の Issue ではなく、[SECURITY.md](SECURITY.md) の手順に沿って非公開で報告してください。

## ライセンス

[GPL-3.0-or-later](LICENSE) です。ソースコード全体を同じライセンスで公開する限り、商用利用を含め、Locite をフォーク、改変、再配布できます。配布するフォークには別の名前とアイコンを使ってください（[TRADEMARK.md](TRADEMARK.md)）。モデルの重みはプログラムとは別のデータファイルで、各モデルのライセンスは `models/catalog.json` に記録しています。
