<div align="center">
  <img src="docs/images/logo.png" width="112" alt="SlimStudio">
  <h1>SlimStudio</h1>
  <p>Git、実行、デバッグ、ちょっとした編集を、小さなアプリひとつで。IDE を丸ごと開く必要はありません。</p>
  <p><a href="README.md">English</a> · <a href="README.zh-CN.md">简体中文</a> · <a href="README.zh-TW.md">繁體中文</a> · <b>日本語</b> · <a href="README.ko.md">한국어</a></p>
</div>

**本格的な IDE の Git と実行構成は好き。でも、そのためだけにメモリを大量に使うものを起動するのは気が進まない。そんなことはありませんか？**

コードの多くを AI が書く時代になっても、人が見るべきことは残ります。何が変わったのか、サービスはきちんと動くのか、何を取り込むのか、そしてどの行を、誰が、いつ、なぜ変更したのか。

そのために IDE を丸ごと開く必要はありません。必要なのは、あの Git ウィンドウと実行ウィンドウ、それに軽いエディターだけです。

**そこで SlimStudio です。** コミットグラフ、行単位の blame、左右に並べた差分、3 方向マージ、変更リスト、対話的リベース。使い慣れた機能に、実行構成、Java・Node.js・Python・Go・Rust のデバッガー、ターミナル、検索を加えました。コードは AI に任せて、履歴は自分の手に。

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/main-en-dark.png">
  <img src="docs/images/main-en-light.png" alt="SlimStudio のメインウィンドウ：変更一覧、行ごとの注釈、コミットグラフ">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/debug-en-dark.png">
  <img src="docs/images/debug-en-light.png" alt="SlimStudio で自身のリリーススクリプトをデバッグ：ブレークポイント、行末の値、呼び出し履歴、変数">
</picture>

## 機能

### Git

- **履歴の監査**: ブランチ、作者、日付、パス、テキストで絞り込めるコミットグラフ。ファイル、ディレクトリ、選択範囲の履歴。Git Blame による注釈。任意のリビジョン時点のリポジトリの閲覧
- **変更のレビュー**: 左右並列と統合の 2 種類の差分表示、単語単位のハイライト。ブランチ、リビジョン、ローカルファイルの比較
- **きめ細かなコミット**: 変更リストまたはステージングエリア。選んだブロックや行だけのコミット。amend、fixup、squash。コミット前チェック。GPG 署名
- **履歴の書き換え**: 対話的リベース、メッセージの変更、squash、drop、cherry-pick、revert、reset、コミットの取り消し
- **コンフリクトの解決**: 競合しない変更を自動で適用できる 3 方向マージ
- **ブランチとリモート**: お気に入り、比較、整理に対応したブランチメニュー。worktree とタグ。fetch、pull、push、複数リポジトリの一括更新
- **作業の一時退避**: シェルフ、stash、パッチの書き出しと取り込み
- **どの OS でも心地よく**: Apple のデザインガイドラインに沿った落ち着いた画面を Windows、macOS、Linux で。ライトとダークのテーマ。英語と簡体字中国語の表示

### 実行とデバッグ

- **実行構成**: Java のメインクラス、JAR、Maven、Gradle、npm、Node.js、Python、Go、Cargo、シェルコマンド、複数をまとめて起動する複合構成。自動検出、`.idea`・`.vscode`・`.claude` からの取り込み、`main` の横のアイコンからの実行に対応
- **デバッガー**: Java、Node.js（JavaScript と TypeScript）、Python、Go、Rust に対応。条件付き、ログ出力、例外のブレークポイント。ステップ実行、呼び出し履歴、変数、ウォッチ、式の評価。npm スクリプトと子プロセス。実行中のプログラムへの接続。Java はホットスワップにも対応
- **コンソール**: スタックトレースからソースへの移動、フレームワーク部分の折りたたみ、ポートの準備完了の表示、テスト結果、スレッドダンプ、ポートを使用中のプロセスの確認
- **Maven**: ライフサイクル、プロファイル、テストのスキップ、オフライン、依存関係ツリー
- **SDK**: インストール済みの JDK、Maven、Gradle、Node.js、Python、Go、Rust を自動検出。プロジェクトごとにバージョンを選択可能

### 編集と検索

- **軽量エディター**: 構文ハイライト、折りたたみ、アウトライン、Markdown プレビュー。ファイル操作ができるファイルツリー。ローカル履歴
- **検索**: 全文検索と置換、ファイル名で開く
- **コードの理解**: ソースの型をたどって正しい定義へ移動し、メンバーを補完。さらに正確な結果が必要なら、Java、TypeScript、Python、Go、Rust の言語サーバーを有効にできます。既定では無効で、必要なときだけインストールし、使わなければ自動で停止します
- **ターミナルと HTTP リクエスト**: 内蔵ターミナル。`.http` ファイルのリクエストを環境を切り替えて送信
- **配置は自由に**: ツールウィンドウは固定、自動で隠す、フローティングから選べます。検索、実行、ターミナル、Git、Maven は独立したウィンドウにして別の画面に置けます
- **AI レビュー**: AI に作業させる前にラウンドを開始すると、その後の変更がコミット済みのものも含めて一覧できます。行にコメントを付けて、まとめて AI に返せます
- **プロジェクトをそのまま引き継ぐ**: IDEA、PyCharm、GoLand、WebStorm などで開いたことのあるプロジェクトを選ぶだけで、SDK、Maven の設定、実行構成ごと開けます
- **どこからでも開ける**: 「プログラムから開く」、`slimstudio ファイル:行` コマンド、`slimstudio://` リンクに対応。1 つのファイルは小さなウィンドウで開き、ワンクリックでプロジェクト全体に切り替えられます
- **AI クライアント向け**: 任意で有効にできるローカルの MCP サーバー。Claude Code などから、保存済みの構成の起動、出力の読み取り、変更の確認、レビューコメントの受け取り、検索が可能。既定では無効

## ダウンロード

いずれも[最新リリース](https://github.com/baymax-teams/slimstudio/releases/latest)から入手できます。

| プラットフォーム | ファイル | 補足 |
| --- | --- | --- |
| Windows 10 以降（Intel / AMD） | `SlimStudio_0.6.3_windows-x86_64-setup.exe` | コード署名はありません。SmartScreen の警告が出たら **詳細情報 → 実行** を選んでください。 |
| Windows 11（ARM） | `SlimStudio_0.6.3_windows-aarch64-setup.exe` | 同上。 |
| macOS 12 以降（Intel） | `SlimStudio_0.6.3_macos-x86_64.dmg` | 署名済みで、Apple の公証を受けています。SlimStudio を「アプリケーション」にドラッグして開くだけです。 |
| macOS 12 以降（Apple シリコン） | `SlimStudio_0.6.3_macos-aarch64.dmg` | 同上。 |
| Linux（Intel / AMD） | `SlimStudio_0.6.3_linux-x86_64.AppImage` | 最近のディストリビューションで動作します。実行権限を付けて起動してください。`.deb` と `.rpm` もあります。 |

新しいバージョンの確認とインストールはアプリ内で行えます（**Help → Check for Updates**）。自動確認は設定でオフにできます。

SlimStudio はお使いのコンピューターにインストール済みの Git を使います。**Git 2.19 以降**が必要です。

## ソースからのビルド

Node.js（20.19+ / 22.12+）、Rust 1.93 以降、お使いの OS に応じた [Tauri の前提環境](https://tauri.app/start/prerequisites/)が必要です。

```bash
npm install

# 開発モードで実行
npm run app:dev

# お使いの OS 向けのインストーラー
npm run app:build

# テスト
npm test
cargo test -p slimstudio-core
```

Tauri 2、Rust、React、TypeScript で作られています。

## 現在の状況

これは初期リリース（0.6.3）です。すべての変更は Windows、macOS、Linux（Intel と ARM）で自動テストしています。日常的な利用は、これまで主に Windows 11（x64）で行っています。不具合は [Issues](https://github.com/baymax-teams/slimstudio/issues) でお知らせください。

## ライセンス

[Apache License 2.0](LICENSE)。使用しているサードパーティーのコード、アイコン、フォントの出典とライセンスは [NOTICE](NOTICE) をご覧ください。
