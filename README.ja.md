# Naro

[简体中文](README.md) · [English](README.en.md) · **日本語**

Codex、Claude Code、Antigravity、Grok Build、DeepSeek Harness のセッションを、PC・スマートフォン・タブレットから再開できます。Naro は接続先の PC で CLI を実行します。別の PC にある Naro デスクトップアプリ、iPhone・iPad・Android のネイティブアプリ、またはブラウザーから接続できます。

[ソースコードの構成](#ソースコードの構成) · [システム構成](#システム構成) · [はじめに](#はじめに) · [Go リレーを配備する](#go-リレーを配備する) · [ソースからのビルドとテスト](#ソースからのビルドとテスト)

## ソースコードの構成

デスクトップアプリ、リレー、ブラウザー版、iOS アプリ、Android アプリ、製品サイトはそれぞれ専用のディレクトリにあります。

```text
naro-link/
├── desktop/            # Rust デスクトップアプリとローカル API
│   ├── Cargo.toml      # Cargo のマニフェスト
│   ├── Cargo.lock      # Rust 依存関係の固定バージョン
│   ├── build.rs        # Windows リソースのビルドスクリプト
│   ├── src/            # 画面、タスクサービス、CLI アダプター
│   ├── assets/         # アイコン、フォント、更新用公開鍵
│   ├── vendor/         # 修正済みの Rust の依存ライブラリ
│   ├── scripts/        # パッケージ化・インストール・署名
│   └── tests/          # 実際の CLI を使う検証
├── relay/              # Go リレーサーバー
│   ├── go.mod          # Go モジュールの設定
│   ├── relay.go        # リレーの起動、所有権検証、端末別ルーティング
│   ├── relay_ws.go     # WebSocket 接続、転送、失効時の中断制御
│   ├── relay_stream.go # ストリーミング経路とタイムアウト
│   ├── oauth.go        # Google / GitHub / Apple / X ログインとアカウント API
│   ├── jwt.go          # OIDC JWKS 検証と Apple ES256 client_secret 署名
│   ├── store.go        # ストレージインターフェースとテスト用インメモリ実装
│   ├── store_postgres.go # PostgreSQL 永続化（最小限のアカウント・端末・セッション）
│   ├── schema.sql      # 埋め込み PostgreSQL スキーマ（メール・氏名・アイコン列なし）
│   ├── ratelimit.go    # ログイン・端末登録・ペアリング・WS 接続のレート制限
│   ├── relay_test.go   # リレーの単体テスト
│   ├── oauth_test.go   # サードパーティ認証・アカウント分離・データ最小化テスト
│   ├── Dockerfile      # リレーイメージのビルド
│   ├── compose.yml     # リレーコンテナーの設定
│   └── scripts/        # リレーの配備
├── web/                # 共有のブラウザー版
│   ├── public/         # HTML・CSS・JavaScript・アイコン
│   ├── embed.go        # リレーへのブラウザー版の組み込み
│   ├── go.mod          # ブラウザー資産を組み込む Go モジュール
│   └── tests/          # ブラウザー画面の回帰テスト
├── ios/                # iPhone・iPad 向け SwiftUI アプリとシミュレーターテスト
├── android/            # Kotlin / Jetpack Compose Android アプリと端末テスト
├── site/               # 製品紹介・ダウンロードサイト
├── tests/              # デスクトップ版とリレーの統合テスト・モック CLI
└── docs/               # 構成図と検証記録
```

デスクトップ版とリレーはそれぞれ `web/public/` を実行ファイルに組み込みます。Docker ではリレーコンテナーがブラウザー版も配信します。デスクトップ版の配布物は `desktop/dist/`、リレーの実行ファイルは `relay/dist/` に出力します。

### `desktop/src/` の中身

Rust では同じ名前のファイルとディレクトリでモジュールを構成できます。たとえば `web.rs` が `web` モジュール本体で、`web/` にサブモジュールが入ります。`web.rs` の `mod remote;` は `web/remote.rs`、その中の `mod ws;` は `web/remote/ws.rs` に対応します。以下は主なファイルです。

```text
desktop/src/
├── main.rs             # デスクトップアプリの起動入口
├── desktop.rs          # デスクトップアプリ本体と画面の状態
├── desktop/            # デスクトップ画面のサブモジュール
│   ├── ui.rs           # 画面のレイアウトと操作
│   ├── account.rs      # サードパーティログイン、端末登録、クライアント鍵 ID
│   ├── workspace.rs    # ローカル・リモート操作の振り分け
│   ├── remote.rs       # 別の PC にアクセスするクライアント
│   ├── file_tree.rs    # デスクトップ版のファイルツリー
│   └── git.rs          # デスクトップ版の Git パネル
├── web.rs              # ローカル HTTP サーバーと API ルート
├── web/                # HTTP サーバーのサブモジュール
│   ├── auth.rs         # ペアリングと認証
│   ├── stream.rs       # SSE によるタスク更新の配信
│   ├── remote.rs       # 接続先 PC からリレーへの接続
│   └── remote/         # remote モジュールのサブディレクトリ
│       └── ws.rs       # リレー接続の WebSocket 実装
├── service.rs          # デスクトップ版と Web 版が共有するセッション・タスク・キュー
├── service/            # 権限やタイトルなどを扱うタスクサービスのサブモジュール
├── engine.rs           # 共通の型定義と CLI ごとの振り分け
├── engine/             # 各 CLI のアダプターと共通ツール
│   ├── codex.rs        # Codex アダプター
│   ├── claude.rs       # Claude Code アダプター
│   ├── antigravity.rs  # Antigravity アダプター
│   └── process.rs      # CLI 実行ファイルの検出とプロセス起動
├── file_preview.rs     # プレビュー用のテキストファイルの読み込み
├── git.rs              # 画面と API が共用する Git 操作
├── settings.rs         # ローカルデータの場所、CLI パス、プロキシ設定
├── syntax.rs           # デスクトップ版と Web 版に共通の構文強調
├── update.rs           # デスクトップ版の更新確認・ダウンロード
└── update/             # デスクトップ版の更新インストール
```

### ソースコードの入口

- **デスクトップアプリ** · [main.rs](desktop/src/main.rs) · [desktop.rs](desktop/src/desktop.rs) · [web.rs](desktop/src/web.rs) · [service.rs](desktop/src/service.rs) · [engine/](desktop/src/engine/)
- **リレー** · [relay.go](relay/relay.go) · [compose.yml](relay/compose.yml)
- **ブラウザー版** · [index.html](web/public/index.html) · [app.js](web/public/app.js)
- **統合テスト** · [e2e.mjs](tests/e2e.mjs) · [mock-cli.mjs](tests/mock-cli.mjs)

## システム構成

**セッションは作業ディレクトリがある PC で実行します。** この接続先 PC で Naro とログイン済みの CLI が動作します。同じ PC ではデスクトップ画面やブラウザーから直接操作できます。スマートフォンや別の PC からは Go リレーを経由して同じ PC に接続します。

![Naro のシステム構成。別の端末は Go リレーと WSS を経由して接続先 PC のローカル API にアクセスします。同じ PC のブラウザーもこの API を使います。API とデスクトップ画面は共通のタスクサービスを使い、アダプター経由でローカルの CLI を呼び出します。作業ファイルと CLI の会話履歴は接続先 PC にあります。](docs/images/architecture.ja.png)

### 接続先 PC の内部構成

- **操作の入口。** デスクトップ画面、ローカル HTTP API、WSS クライアントは同じ Rust プロセス内にあります。デスクトップ画面はタスクサービスを直接呼び出します。ブラウザーやリレーからのリクエストは HTTP API を通ります。
- **タスク管理。** 共通の `Service` が実行状態、キュー、実行中のターンへの指示、停止、承認を扱います。同じ PC につないだ端末から同じタスクを確認・操作できます。
- **実行。** `engine` は対応する CLI の子プロセスを呼び出してセッションを開始・再開し、その出力をタスクイベントに変換します。作業ファイルと CLI の会話履歴は接続先 PC に保存されます。

### スマートフォンからメッセージを送る

スマートフォンのブラウザーは HTTPS でメッセージを Go リレーに送信します。リレーはデバイス ID から接続先 PC を特定し、その PC が確立した WSS 接続でリクエストを転送します。Naro はリクエストをローカル API に渡します。CLI の出力は同じ WSS 接続とリレーを通り、SSE でブラウザーに逐次届きます。

## はじめに

**Naro は既定でローカルツールとして動作します。** 新規インストール直後や未ログイン・オフライン状態、サードパーティ認証基盤の障害時でも、デスクトップのワークスペースをそのまま利用できます。ローカル機能のみを使う場合、クラウド記録は作成されず、外部認証サービスへのリクエストも発生しません。

接続先の PC に使用する CLI（`codex`、`claude`、`agy`、`grok`、`dsh`）をインストールし、ログインしておきます。[GitHub Releases](https://github.com/RichieLuo/narolink/releases) からインストーラーをダウンロードします。macOS では対応するアーキテクチャの `.dmg` を開き、`Naro.app` を「アプリケーション」に移動します。Windows では `Naro-<バージョン>-Windows-x86_64-Setup.exe` を実行します。ソースからのビルド手順は後述します。

サイドバーから既存のセッションを選べます。新規セッションでは、エンジンと接続先 PC の作業ディレクトリを選びます。Codex のセッションは登録済みのプロジェクトごとに表示され、過去のセッションも作業ディレクトリから所属先を特定できれば対応するプロジェクトに表示されます。プロジェクトの横にある **＋** からセッションを作成できます。フォルダーが複数ある場合は、その中から作業先を選びます。Claude Code と Antigravity では、以前に使った作業ディレクトリを選べます。

- モデルメニューには、CLI が提供するモデルと、各モデルで利用できる推論の強度が表示されます。高速モード対応モデルでは、メニュー横の稲妻ボタンで速度を切り替えられます。塗りつぶされた稲妻は高速モード、輪郭だけの稲妻は標準速度です。応答中にモデルを変更した場合、次のターンにはメッセージ送信時の設定が適用されます。
- デスクトップ版またはウェブ版の **設定 → 一般 → 表示言語** で、簡体字中国語、英語、日本語を選べます。変更はすぐに反映され、クライアントごとに記憶されます。ウェブ版ではペアリング前にも設定を開けます。
- **設定 → 一般 → 外観** で **ライト / ダーク / システムに合わせる** を選べます。初期値はシステムに合わせるで、現在のデバイスの外観に従います。変更はすぐに反映され、デスクトップとウェブで別々に記憶されます。同じブラウザーのタブ間ではウェブの設定が同期されます。
- **使用量 → トークン使用量** で、過去24時間、7日間、30日間の合計とエンジン別の内訳を確認できます。入力にはキャッシュの読み取りと書き込みが含まれます。接続先の CLI 履歴を使用し、アーカイブ済みの Codex セッションと Antigravity の SQLite セッションにも対応します。**アカウントの利用上限** では残りの利用枠とリセット時刻を確認できます。
- デスクトップとブラウザーのどちらからも応答中にメッセージを追加できます。**キューに追加**を選ぶと、現在のターンが終わってから順番に送信されます。**応答を誘導**では、新規のメッセージやキュー内のメッセージを、同じモデルで実行中のターンに送れます（Codex、Claude Code、Antigravity に対応）。送信方法は **設定 → セッション**で変更でき、クライアントごとに記憶されます。初期値はキューへの追加です。応答中に入力欄を空にすると **停止** が表示されます。停止すると、キューに残ったメッセージは未送信になります。
- 入力欄の上にあるキューで **取り消して編集** を選ぶと、メッセージと画像が入力欄に戻ります。書きかけの内容には **下書きを切り替え** で戻れます。再送すると編集後のメッセージはキューの末尾に入ります。自分のメッセージとアシスタントの応答はコピーアイコンでコピーできます。
- アシスタントの応答内のファイルリンクから、コピーと再読み込みができる読み取り専用プレビューを開けます。PC では右側、スマートフォンのブラウザーでは全画面で表示します。Web 版で表示できるのは、セッションの作業ディレクトリ内のファイルです。Markdown は初期状態で整形表示され、**プレビュー / ソース**を切り替えられます。他の UTF-8 テキストはソースを表示します。上限は 1 ファイル 2 MiB で、256 KiB を超える Markdown はソースのみ表示します。デスクトップ版では **フォルダーに表示**も利用でき、小さいウィンドウではプレビュー中にセッション一覧を一時的に隠します。
- 応答内の `sandbox:/…` リンクも同じ方法でプレビューできます。ファイルは接続先のセッションの作業ディレクトリに実在する必要があります。Codex の `generated_images` 内の画像も対象です。リモートからの表示には、引き続き接続先のファイルアクセス許可が必要です。
- 入力欄では **Enter** で送信、**Shift+Enter** で改行します。**⌘V**（macOS）、**Ctrl+V**、または右クリックメニューで、テキストやスクリーンショット、画像を貼り付けられます。
- PNG、JPEG、GIF、WebP を 1 回につき 4 枚まで添付できます。デスクトップ、ブラウザー、iOS、Android は、送信前に大きな画像を 1 枚あたり 1 MB（1,000,000 バイト）未満に圧縮します。大きなアニメーション画像は静止画として送信されます。接続先 PC で画像を検証・変換し、CLI に渡します。最近の実行で使った画像はブラウザーでプレビューできます。この上限には転送時のエンコードやメッセージ本文は含まれません。

同じ PC でブラウザー版を使うには、**デバイス接続 → この PC の Web 版を開く**（**设备连接 → 打开本机网页**）を選びます。既定のアドレスは `http://127.0.0.1:4318` です。

## リレーの仕組みとデータ保護

![Naro の中継の流れ。接続先 PC が単一の WSS 接続を確立して待機中はハートビートのみを送信し、Go リレーがメモリ上で HTTPS リクエストと SSE 応答を多重転送します。](docs/images/relay.ja.png)

接続先 PC は受信用ポートを公開せず、Go リレーへ **1 本の WSS 接続**を能動的に確立し、待機中はハートビートのみを送受信します。リレーはその 1 本の接続上でリクエスト ID ごとに通常リクエスト・チャンク応答・逐次応答・端末失効時の中断通知を並行転送するため、逐次応答中でも停止・承認・追加メッセージを即座に処理できます。切断やリレー再起動後はランダムジッター付きバックオフで自動再接続し、送信済みリクエストを自動で再実行しません。

Naro ではリモート機能に関わるデータを次の 3 区分で明確に扱います：

1. **アカウント・端末所有記録（PostgreSQL に保存）。** リモート機能を利用するためにログインした場合のみ、PostgreSQL データベース（`NARO_DATABASE_URL` で接続、起動時に自動マイグレーション）に最小限の記録を保存します：内部ユーザー ID、ログイン方式とサーバー側で検証した安定した外部ユーザー識別子（スキーマにメールアドレス・氏名・アイコン列はなく、メールアドレスの一致による異プラットフォーム間の自動統合も行いません）、紐付けコンピューターのデバイス ID・表示名・所有関係・失効可能な個別認証トークンハッシュ、アクティブなログインセッションハッシュ。
2. **会話内容の転送（メモリ転送のみ・E2EE 非対応）。** プロンプト、応答、添付画像、ファイルプレビューは WSS 上のメモリ転送のみで PostgreSQL やリレーのディスクには書き込みませんが、リレーサーバーは転送中の平文を読み取れます。会話履歴は接続先 PC の各 CLI が管理し、プロジェクトファイルも接続先 PC に残ります。
3. **リバースプロキシのアクセスログ。** 公式およびセルフホストの HTTPS リバースプロキシ（Nginx など）は、各配備設定に従って標準アクセスログ（接続元 IP やリクエストパスなど）を記録します。アプリおよびプロキシは、認可コード、トークン、Cookie、招待シークレット、タスク本文、添付内容をログに出力しません。

**設定 → ログインとプライバシー**から、ログイン方式と紐付け済み PC の確認、**ログアウト**、**Naro アカウントとクラウドデータを削除**（PostgreSQL からクラウド上のアカウント・端末・セッション記録を即座にカスケード削除してリモート接続を遮断。ローカルのプロジェクトファイルと CLI 履歴は保持）をいつでも実行できます。

iOS、Android または Web でログインした状態で **他のアカウントを連携** を選びます。リレーで有効な別のログイン方法を選び、そのサービスで認証を完了してください。以降は、連携済みのどの方法でログインしても同じ Naro アカウントと登録済みの PC にアクセスできます。

## Go リレーを配備する

以下のコマンドはリポジトリのルートから実行します。Go 1.23 以降でリレーをビルドします。共有の `NARO_RELAY_TOKEN` は廃止されました。公開 HTTPS オリジン、PostgreSQL 接続文字列（`NARO_DATABASE_URL`、起動時にテーブルを自動作成）、および有効にするサードパーティログイン（Google・GitHub・Apple・X）の OAuth 設定を指定して起動します：

```sh
(cd relay && mkdir -p dist && go build -trimpath -ldflags="-s -w" -o dist/naro-relay .)
export NARO_PUBLIC_URL=https://naro.example.com
export NARO_DATABASE_URL="postgres://naro:your-password@127.0.0.1:5432/naro?sslmode=require"
export NARO_SESSION_SECRET="$(openssl rand -hex 32)"
# 利用する OAuth プロバイダーを設定（GitHub の例）
export NARO_OAUTH_GITHUB_CLIENT_ID="your-github-client-id"
export NARO_OAUTH_GITHUB_CLIENT_SECRET="your-github-client-secret"
./relay/dist/naro-relay
```

リレーの [Dockerfile](relay/Dockerfile) と [compose.yml](relay/compose.yml) を使い、Docker Compose で配備することもできます（`postgres:16-alpine` サービスと、既定で `127.0.0.1:7319` にバインドする読み取り専用・非 root の `naro-relay` `scratch` イメージ）：

```sh
export NARO_PUBLIC_URL=https://naro.example.com
export NARO_PG_PASSWORD="$(openssl rand -hex 24)"
export NARO_SESSION_SECRET="$(openssl rand -hex 32)"
export NARO_OAUTH_GITHUB_CLIENT_ID="your-github-client-id"
export NARO_OAUTH_GITHUB_CLIENT_SECRET="your-github-client-secret"
docker compose -f relay/compose.yml up -d --build
```

既存の Compose 配備では `-p <既存のプロジェクト名>` を指定すると、同じコンテナーを引き続き管理できます。

| 環境変数 | 用途 |
| --- | --- |
| `NARO_PUBLIC_URL` | リレーの公開 HTTPS オリジン（スキーム・ホスト・任意ポート）。OAuth コールバックと Origin 検証に使用 |
| `NARO_DATABASE_URL` | PostgreSQL 接続文字列（例 `postgres://user:pass@host:5432/naro?sslmode=require`）。起動時にスキーマを自動作成 |
| `NARO_SESSION_SECRET` | 任意。32 文字以上の署名鍵。省略時は自動生成して PostgreSQL（`naro_meta`）に保存 |
| `NARO_RELAY_ADDR` | リレーの待ち受けアドレス。既定値は `127.0.0.1:7319` |
| `NARO_TRUST_PROXY` | 任意。`true` にするとリバースプロキシからの `X-Forwarded-For` をレート制限に利用 |
| `NARO_LOG_RETENTION_NOTICE` | 任意。「データとプライバシー」画面に表示するログ・バックアップ保持期間の説明文 |
| `NARO_TLS_CERT`、`NARO_TLS_KEY` | 任意。Go リレーで直接 HTTPS を提供する場合は、証明書ファイルと秘密鍵ファイルの両方を指定 |
| `NARO_OAUTH_GOOGLE_CLIENT_ID`、`NARO_OAUTH_GOOGLE_CLIENT_SECRET` | Google OIDC 設定。コールバック `{NARO_PUBLIC_URL}/api/auth/callback/google` |
| `NARO_OAUTH_GITHUB_CLIENT_ID`、`NARO_OAUTH_GITHUB_CLIENT_SECRET` | GitHub OAuth 設定。コールバック `{NARO_PUBLIC_URL}/api/auth/callback/github` |
| `NARO_OAUTH_APPLE_CLIENT_ID`、`NARO_OAUTH_APPLE_TEAM_ID`、`NARO_OAUTH_APPLE_KEY_ID`、`NARO_OAUTH_APPLE_PRIVATE_KEY`（または `_FILE`） | Apple Sign In 設定（ES256 動的シークレット）。コールバック `{NARO_PUBLIC_URL}/api/auth/callback/apple` |
| `NARO_OAUTH_X_CLIENT_ID`、`NARO_OAUTH_X_CLIENT_SECRET` | X OAuth 2.0 PKCE 設定。コールバック `{NARO_PUBLIC_URL}/api/auth/callback/x` |

HTTPS リバースプロキシを使う場合は、元の `Host` ヘッダーを保持し、HTTP/1.1 と WebSocket アップグレード（`Upgrade` / `Connection`）を有効にし、リクエストボディーの上限を 36 MiB 以上に設定して WSS と SSE のバッファリングを無効にします。Nginx + 単一 Go リレーの構成例は以下の通りです。

```nginx
map $http_upgrade $connection_upgrade {
    default upgrade;
    ''      close;
}

server {
    listen 443 ssl http2;
    server_name naro.example.com;

    ssl_certificate     /etc/letsencrypt/live/naro.example.com/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/naro.example.com/privkey.pem;

    client_max_body_size 36m;

    # 接続先 PC の WSS 長接続（待機時は 25 秒ごとにハートビート）
    location ~ "^/relay/devices/[a-f0-9]{32}/ws$" {
        proxy_pass http://127.0.0.1:7319;
        proxy_http_version 1.1;
        proxy_set_header Host $host;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection $connection_upgrade;
        proxy_buffering off;
        proxy_read_timeout 90s;
        proxy_send_timeout 90s;
    }

    # ブラウザー向け HTTPS API・SSE 逐次応答
    location / {
        proxy_pass http://127.0.0.1:7319;
        proxy_http_version 1.1;
        proxy_set_header Host $host;
        proxy_set_header Connection "";
        proxy_buffering off;
        proxy_read_timeout 90s;
        proxy_send_timeout 90s;
    }
}
```

Caddy を利用する場合は、以下のように設定できます。

```caddyfile
naro.example.com {
    reverse_proxy 127.0.0.1:7319
}
```

## 別の端末から接続する

1. **リモート接続を有効化して PC を紐付ける。** 接続先 PC で **デバイス接続 → このコンピューターをペアリング** を開き、使用するリレーアドレスと平文転送の説明を確認したうえで **Google / GitHub / Apple / X で続ける** からログインします。ログイン完了後、端末ごとの失効可能なリレー認証情報が発行され、単一の送信 WSS が確立されます。ログインボタンの横からログイン前でも **データとプライバシー** を閲覧できます。
2. **短時間のペアリング受付を開く。** ペアリングは通常オフです。接続先 PC で **デバイスを追加** をクリックすると、2 分間有効な高エントロピーのワンタイム招待（同時に 1 件のみ、画面を閉じる・キャンセル・期限切れ・再起動で即時失効）が発行され、QR コードとコピー可能な完全な招待リンクが表示されます。
3. **接続先 PC 側で承認する。** 招待を受け取った人は、接続先と同じリレーで自分の Naro アカウントにログインし、QR コードを読み取るか招待リンクを貼り付けます。接続先 PC で 6 桁の確認コードを照合し、**許可** をクリックします。認証はクライアントごとに付与され、再接続でも使えます。同じアカウントの PC は **自分のコンピューター** に、招待で追加した別アカウントの PC はペアリングした端末の **その他のコンピューター** に表示されます。
4. **承認済みデバイスの管理と即時失効。** 接続先 PC の **デバイス接続 → このコンピューターをペアリング → 承認済みデバイス** で各端末の名称・承認日時・最終使用日時・状態を確認でき、1 台ずつ **失効** または **すべて失効** できます。失効後は新規リクエスト・更新・再接続を即座に拒否し、アクティブな SSE ストリームや進行中リクエストを切断、キュー内の未実行メッセージと承認待ち操作を取り消し、実行中のタスクへ停止を要求します（書き込み済みのファイルや完了済みの Git 操作は巻き戻せません）。**ログアウト** と **失効** は別の操作であり、ログアウトはローカルのワークスペースに影響せず、紛失した端末の失効も他の承認済み端末に影響しません。

> **旧バージョンからの移行：** リモート接続では共有の `NARO_RELAY_TOKEN`、旧 8 桁リモートペアリングコード、旧リモート Cookie を受け付けません。環境に `NAROLINK_RELAY_TOKEN` が残っている場合、デスクトップ版はリモート接続を安全に停止し、再ログインと再ペアリングを案内します（ローカルのプロジェクトと会話履歴は保持されます）。デバイス名は `NAROLINK_DEVICE_NAME` で上書きできます。

### iPhone と iPad

Naro の iOS 版は SwiftUI を使用し、iOS 17 以降に対応しています。Xcode で `ios/Naro.xcodeproj` を開き、**Naro** スキームとシミュレーターを選択します。実機にインストールする場合は、**Signing & Capabilities** で Apple Developer チームを選択します。

iOS アプリでシステム認証ブラウザーから Naro（Google / GitHub / Apple / X）にログインし、**QR コードで接続** から PC 側の **デバイス接続 → このコンピューターをペアリング → デバイスを追加** のワンタイム QR コードを読み取るか完全な招待リンクを貼り付け、接続先 PC で照合コードを確認して **許可** します。クライアント鍵ペアとアカウントセッションは iOS のキーチェーンに保存され、**設定 → ログインとプライバシー** からログアウトやクラウドアカウント削除を行えます。

以下のコマンドは Go リレー、Rust デスクトップサービス、模擬 CLI で iOS の UI テストを実行します。専用シミュレーターの ID を指定してください。テストはそのシミュレーターに一時的なペアリングを作成します。

```sh
cargo build --manifest-path desktop/Cargo.toml --locked
(cd relay && go build -o dist/naro-relay .)
node ios/tests/run-smoke.mjs desktop/target/debug/narolink relay/dist/naro-relay 'platform=iOS Simulator,id=YOUR_SIMULATOR_ID'
```

### Android

Naro の Android 版は Kotlin と Jetpack Compose を使用し、Android 8.0 以降に対応しています。Android Studio で `android/` を開き、端末またはエミュレーターを選んで実行します。コマンドラインでビルドするには JDK 17 または 21 と Android SDK 35 を使います。

```sh
(cd android && ./gradlew :app:assembleDebug)
```

`android/app/build/outputs/apk/debug/app-debug.apk` をインストールし、接続先 PC と同じリレーで Naro にログインします。ペアリング要求を PC で確認し、許可してください。Android のホーム画面で Naro のアイコンを長押しし、**デバイス一覧** から招待をスキャンまたは貼り付けることもできます。

専用エミュレーターでペアリング、サイドバーのスワイプ、外観の切り替え、メッセージの送受信を検証できます。

```sh
cargo build --manifest-path desktop/Cargo.toml --locked
node android/tests/run-desktop.mjs emulator-5554
```

## CLI の設定

Codex は `app-server` 経由で既存のセッションを読み込みます。Claude Code はローカルの JSONL から履歴を読み込み、`--resume` で再開します。Antigravity は ACP 経由でセッションを読み込み、再開します。Antigravity のデスクトップアプリに由来するセッションには、対応するデータディレクトリを使います。

Grok Build は接続先 PC の公式 `grok` CLI を使用します。統合版（2.x）では契約プランに応じて他社モデルが利用でき、Naro はモデル一覧を CLI から読み込みます。インストール後に `grok login` を実行し、Naro で **Grok Build** を選択してください。Naro は ACP 経由でメッセージの送信、セッションの再開、ツール実行の承認を行い、CLI の履歴からトークン使用量を集計します。統合版 CLI にログインしている場合は、Naro の「使用量 → アカウントの利用上限」で残りの利用枠とリセット時刻を確認できます。[Grok Build CLI のドキュメント](https://docs.grok.com/build/whats-new)

DeepSeek Harness は接続先 PC の公式 `dsh` CLI を使用します。Node.js 24.9 以降で `npm install -g @deepseek-ai/dsh@0.2.2-rc.5` を実行し、`dsh web` で認証情報を設定してから Naro で **DeepSeek Harness** を選択してください。`dsh --profile acp` を通じてモデルと推論の強度を取得し、セッションの再開とツール実行の承認を行います。ツールの権限は Harness の設定に従います。既定のローカル JSONL ストアでは履歴を取り込め、トークン使用量も確認できます。`dsh` が検出されない場合は **設定 → CLI パス** または `NAROLINK_DSH_CLI` で指定してください。[DeepSeek Harness ACP ドキュメント](https://github.com/deepseek-ai/deepseek-harness/blob/dsh-v0.2.2-rc.5/packages/acp/acp/README.md)

入力欄のモデルボタン横にある **権限**（**权限**）で、Codex と Claude Code の次のターンの実行権限を選べます。Codex の既定値は **承認を求める**（**请求批准**）です。作業ディレクトリ内の編集ができ、その外部での編集やネットワークアクセスにはユーザーの承認が必要です。**承認を任せる**（**替我批准**）では、対象となる承認リクエストを Codex が審査します。**フルアクセス**（**完全访问**）はローカルユーザーのファイル・ネットワーク権限を使います。**カスタム (config.toml)**（**自定义 (config.toml)**）はプロジェクトで有効な Codex の設定を使います。Claude Code では CLI が提供する権限モードを使います。Antigravity では、モデルボタン横の **CLI 実行モード**（**CLI 执行模式**）から、CLI が ACP 経由で提供するセッションモードを選べます。Antigravity デスクトップアプリのローカル権限プリセットは、アプリ本体で設定します。

デスクトップ版の **設定 → ネットワーク → CLI プロキシ**で HTTP または HTTPS プロキシを設定できます。保存後に Naro が起動する CLI に適用され、別の端末から開始した実行にも反映されます。アドレスを空にして保存すると、CLI は Naro の起動環境を継承します。

接続先 PC のデスクトップ版で **設定 → CLI パス** を開き、各エンジンの実行ファイルを個別に指定できます。絶対パスを入力するか、ファイルを選択してください。設定を開くと空欄に検出したパスが入力されます。候補が複数ある場合は既存の検索順で最初のものだけを選び、入力済みの値は上書きしません。自動入力されたパスは手動で変更でき、**CLI パスを保存**をクリックしたときに設定へ書き込まれます。保存後に起動する CLI には指定したパスが優先されます。欄を空にして保存すると、起動時の環境変数（`NAROLINK_CODEX_CLI`、`NAROLINK_CLAUDE_CLI`、`NAROLINK_AGY_CLI`）や自動検出が使われます。

## デスクトップ版のアップデート

Naro は起動後にアップデートを確認します。**設定 → ソフトウェアアップデート**から手動でも確認できます。新しいバージョンをダウンロードし、タスクの完了後に再起動してインストールできます。`0.1.x` を使用している場合は、新しい起点となる `0.0.0` を一度手動でインストールしてください。[タグによるリリース手順](docs/releases.md)を参照してください。

## ソースからのビルドとテスト

デスクトップアプリには Rust 1.89 以降、リレーのビルドには Go 1.23 以降が必要です。エンドツーエンドテストには Node.js も必要です。以下のコマンドはリポジトリのルートから実行します。

**macOS**（Xcode Command Line Tools をインストールしてから実行）

```sh
sh desktop/scripts/package-macos.sh
(cd relay && mkdir -p dist && go build -o dist/naro-relay .)
node tests/e2e.mjs desktop/target/release/narolink relay/dist/naro-relay
```

スクリプトは `desktop/dist/Naro-<バージョン>-macOS-<アーキテクチャ>.dmg` インストーラーと、デスクトップ更新用の `.zip` を生成します。ローカルで繰り返しインストールする場合は、`git config --local narolink.macosSigningIdentity '<コード署名用 ID>'` でキーチェーンの署名用 ID を設定すると、更新後もリムーバブルボリュームへのアクセス許可を引き継げます。環境変数 `NAROLINK_MACOS_SIGN_IDENTITY` で上書きできます。未設定の場合はアドホック署名を使用します。

**Windows**（MSVC ビルドツールと Inno Setup 6 をインストールし、Visual Studio Developer PowerShell で実行）

```powershell
./desktop/scripts/package-windows.ps1
Push-Location relay
New-Item -ItemType Directory -Force dist
go build -o dist/naro-relay.exe .
Pop-Location
node tests/e2e.mjs desktop/dist/Naro.exe relay/dist/naro-relay.exe
```

Windows スクリプトは `desktop/dist/Naro-<バージョン>-Windows-x86_64-Setup.exe` を生成し、更新用の `Naro.exe` も保存します。`v0.0.3` などのタグを push すると、GitHub Actions が全インストーラーをビルドし、GitHub Release と GHCR のマルチアーキテクチャリレーイメージを公開します。[リリース設定とデプロイ手順](docs/releases.md)を参照してください。

Rust のテストは `cargo test --manifest-path desktop/Cargo.toml --locked`、Go のテストは `relay/` で `go test ./...` を実行します。エンドツーエンドテストではモック CLI を使用し、Go リレー 1 台と独立した Rust インスタンス 2 台で、ペアリング、リクエストの分離、元の ID でのセッション再開、画像の送受信、モデルの切り替え、実行の停止、承認操作を確認します。

## Web API

ペアリング後、以下の API を使用できます。リレー経由では各パスの先頭に `/devices/{device_id}` を付けます。ローカルの Web 版では表のパスをそのまま使います。書き込みリクエストには同一オリジンの `Origin` ヘッダーが必要です。`provider` には `codex`、`claude`、`antigravity` を指定できます。

| メソッドとパス | 用途 |
| --- | --- |
| `GET /api/sessions/{provider}` | 接続先 PC のセッション一覧を取得 |
| `GET /api/sessions/{provider}/{id}` | セッションのメタデータ、メッセージ履歴、実行中のタスクを取得 |
| `GET /api/models/{provider}` | モデル一覧と各モデルの推論の強度、高速モード対応状況を取得。`?settings=true` で権限とコラボレーションモードも取得 |
| `GET /api/usage` | 過去24時間、7日間、30日間の記録済みトークン使用量を合計およびエンジン別に取得 |
| `GET /api/activity` | 実行中および最近完了したタスクの一覧を取得 |
| `GET /api/runs` | 実行中のタスク一覧を取得 |
| `POST /api/runs` | タスクを開始し、ID を含む概要を返す。`provider`、`cwd`、`prompt` は必須。`session_id`、`project_id`、`images`、モデル設定は任意 |
| `GET /api/runs/{id}` | 応答のスナップショット、実行状況、承認待ちの操作、未回答の質問、追加メッセージの送信状況を取得 |
| `POST /api/runs/{id}/messages` | `mode`（`queue` または `steer`）、`prompt`、任意の `images` でメッセージを追加。キューへの追加時は `options` で次のターンのモデル設定を指定可能 |
| `POST /api/runs/{id}/messages/{message_id}/steer` | キュー内のメッセージを実行中のターンへ送る |
| `POST /api/runs/{id}/messages/{message_id}/withdraw` | 送信待ちのメッセージをキューから外し、`prompt` と Base64 エンコード済みの PNG `images` を返す。再アップロード時に `display_name` を指定すると元のファイル名を保持できる |
| `GET /api/runs/{id}/images/{index}` | 最近のタスクから PNG に変換された画像を取得 |
| `GET /api/previews/{key}` | メッセージが参照する画像のプレビューを取得 |
| `GET /api/file-previews/{key}` | リンク先の作業ディレクトリ内のテキストを取得し、対応する場合は Markdown の整形結果も返す |
| `POST /api/runs/{id}/stop` | タスクを停止 |
| `POST /api/runs/{id}/approval` | `approval_id` と真偽値の `allow` を送信 |
| `POST /api/runs/{id}/answer` | `question_id` と `answers` を送信。`answers` は個々の設問 ID をキー、選択肢や自由入力の文字列配列を値とするマップ |

`images` の各要素には `name` と Base64 エンコード済みの `data` を指定します。モデル設定には `model`、`reasoning_effort`、`fast_mode`、`permission_mode`、`approval_policy`、Codex の `collaboration_mode`（`default` または `plan`）があります。Codex の `permission_mode` では `request-approval`、`approve-for-me`、`full-access`、`custom` を指定できます。選択したプリセットで承認ポリシーが決まります。旧形式のリクエストでは、引き続きサンドボックスモードと `approval_policy` を指定できます。

## ライセンス

Naro のソースコードは [MIT ライセンス](LICENSE) で公開されています。同梱の Noto Sans CJK SC フォントは [SIL Open Font License 1.1](desktop/assets/OFL.txt) で提供されます。
