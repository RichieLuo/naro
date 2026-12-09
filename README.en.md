# Naro

[简体中文](README.md) · **English** · [日本語](README.ja.md)

Pick up your Codex, Claude Code, Antigravity, Grok Build, and DeepSeek Harness sessions from a computer, phone, or tablet. Naro runs the CLI on the host computer. Connect from another computer with the Naro desktop app, from iOS or Android with the native Naro app, or from a browser.

[Source layout](#source-layout) · [System architecture](#system-architecture) · [Get started](#get-started) · [Deploy the Go relay](#deploy-the-go-relay) · [Build and test from source](#build-and-test-from-source)

## Source layout

The desktop app, relay, browser workspace, iOS app, Android app, and product site each have their own directory.

```text
naro-link/
├── desktop/            # Rust desktop app and local API
│   ├── Cargo.toml      # Cargo manifest
│   ├── Cargo.lock      # Locked Rust dependency versions
│   ├── build.rs        # Build script for Windows resources
│   ├── src/            # UI, task service, and CLI adapters
│   ├── assets/         # App icons, font, and update public key
│   ├── vendor/         # Patched Rust dependency
│   ├── scripts/        # Desktop packaging, install, and signing
│   └── tests/          # Real CLI acceptance
├── relay/              # Go relay server
│   ├── go.mod          # Go module manifest
│   ├── relay.go        # Relay entry point, ownership checks, and routes
│   ├── relay_ws.go     # WebSocket connections, forwarding, and revocation aborts
│   ├── relay_stream.go # Streaming routes and timeout
│   ├── oauth.go        # Google / GitHub / Apple / X OAuth and account APIs
│   ├── jwt.go          # OIDC JWKS verification and Apple ES256 client_secret signing
│   ├── store.go        # Storage interface and in-memory test store
│   ├── store_postgres.go # PostgreSQL persistence (minimal account, device, and session hashes)
│   ├── schema.sql      # Embedded PostgreSQL schema (no email/name/avatar columns)
│   ├── ratelimit.go    # Rate limiting for login, device registration, pairing, and WS
│   ├── relay_test.go   # Relay unit tests
│   ├── oauth_test.go   # OAuth, isolation, and data-minimization tests
│   ├── Dockerfile      # Relay image build
│   ├── compose.yml     # Relay container configuration
│   └── scripts/        # Relay deployment
├── web/                # Shared browser workspace
│   ├── public/         # HTML, CSS, JavaScript, and icons
│   ├── embed.go        # Embeds the workspace for the relay
│   ├── go.mod          # Go module for embedding browser assets
│   └── tests/          # Browser UI regression tests
├── ios/                # SwiftUI iPhone and iPad app and simulator tests
├── android/            # Kotlin / Jetpack Compose Android app and device tests
├── site/               # Product and download site
├── tests/              # Desktop and relay integration tests, mock CLI
└── docs/               # Architecture images and acceptance records
```

Both the desktop app and relay embed `web/public/` in their binaries. For Docker deployments, the relay container also serves the browser workspace. Desktop packages go in `desktop/dist/`, and relay binaries go in `relay/dist/`.

### Inside `desktop/src/`

Rust can organize a module as a file with a matching folder. For example, `web.rs` defines the `web` module and `web/` contains its children. The `mod remote;` declaration in `web.rs` leads to `web/remote.rs`, whose `mod ws;` leads to `web/remote/ws.rs`. The tree shows commonly used files.

```text
desktop/src/
├── main.rs             # Desktop app entry point
├── desktop.rs          # Desktop app and UI state
├── desktop/            # Desktop UI submodules
│   ├── ui.rs           # Desktop layout and interaction
│   ├── account.rs      # Third-party login, device registration, and client key identity
│   ├── workspace.rs    # Dispatches local and remote operations
│   ├── remote.rs       # Desktop client for another computer
│   ├── file_tree.rs    # Desktop workspace file tree
│   └── git.rs          # Desktop Git panel
├── web.rs              # Local HTTP server and API routes
├── web/                # HTTP server submodules
│   ├── auth.rs         # Pairing and authentication
│   ├── stream.rs       # Streams task updates via SSE
│   ├── remote.rs       # Host connection to the relay
│   └── remote/         # Subdirectory of the remote module
│       └── ws.rs       # WebSocket transport for the relay connection
├── service.rs          # Sessions, tasks, and queues shared by desktop and web
├── service/            # Task service submodules for permissions and titles
├── engine.rs           # Shared types and CLI dispatch
├── engine/             # CLI adapters and their shared tools
│   ├── codex.rs        # Codex adapter
│   ├── claude.rs       # Claude Code adapter
│   ├── antigravity.rs  # Antigravity adapter
│   └── process.rs      # Finds and launches CLI processes
├── file_preview.rs     # Reads text files for preview
├── git.rs              # Git operations shared by the UI and API
├── settings.rs         # Data location, CLI paths, and proxy settings
├── syntax.rs           # Syntax highlighting for desktop and web
├── update.rs           # Desktop update checks and downloads
└── update/             # Desktop update installation
```

### Source entry points

- **Desktop app** · [main.rs](desktop/src/main.rs) · [desktop.rs](desktop/src/desktop.rs) · [web.rs](desktop/src/web.rs) · [service.rs](desktop/src/service.rs) · [engine/](desktop/src/engine/)
- **Relay** · [relay.go](relay/relay.go) · [compose.yml](relay/compose.yml)
- **Browser workspace** · [index.html](web/public/index.html) · [app.js](web/public/app.js)
- **Integration tests** · [e2e.mjs](tests/e2e.mjs) · [mock-cli.mjs](tests/mock-cli.mjs)

## System architecture

**Each session runs on the computer that holds the workspace.** Naro and the signed-in CLI run on this host. You can use its desktop window or browser directly. Phones and other computers connect to the same host through the Go relay.

![Naro system architecture. Remote devices reach the host's local API through the Go relay and WSS. The local browser connects to the same API. The API and desktop window share a task service that invokes the local CLI through adapters. Project files and CLI history live on the host.](docs/images/architecture.en.png)

### How the host is organized

- **Entry points.** The desktop window, local HTTP API, and WSS client belong to one Rust process. The window calls the task service directly. The local browser and requests forwarded by the relay go through the HTTP API.
- **Task management.** The shared `Service` tracks run state and handles queuing, steering, stopping, and approvals. Devices connected to the same host can view and control the same run.
- **Execution.** `engine` calls the appropriate CLI subprocess to start or resume a session and turns CLI output into task events. Project files and CLI session history live on the host.

### Sending a message from a phone

The phone browser sends the message to the Go relay over HTTPS. The relay finds the host by device ID and forwards the request over the WSS connection opened by that host. Naro passes it to the local API. The browser receives live CLI output through SSE, carried back over the same WSS connection and through the relay.

## Get started

**Naro is a local-first tool by default.** A fresh install opens directly into the desktop workbench with no login required, even offline or when third-party identity providers are unreachable. Local-only use creates no cloud records and sends no requests to identity providers.

Install and sign in to the CLI you want to use on the host computer (`codex`, `claude`, `agy`, `grok`, or `dsh`). Download an installer from [GitHub Releases](https://github.com/RichieLuo/narolink/releases): on macOS, open the `.dmg` for your architecture and drag `Naro.app` into Applications; on Windows, run `Naro-<version>-Windows-x86_64-Setup.exe`. You can also build from source using the instructions below.

Open an existing session from the sidebar, or choose an engine and a working directory on the host to start a new session. Naro groups Codex sessions by registered project and includes older sessions when it can identify their project from the working directory. Click **＋** beside a project to start a session there. For a project with multiple folders, choose the folder to work in. Claude Code and Antigravity can use previously opened working directories.

- The model menu lists the models and reasoning effort levels from the CLI. For models that support fast mode, click the lightning bolt next to the menu to switch speeds. A filled bolt means fast mode, and an outline means standard speed. If you change models during a run, the next turn uses the settings selected when you send the message.
- Choose Simplified Chinese, English, or Japanese under **Settings → General → Interface language** on desktop or web. The change applies immediately and each client remembers its own choice. Settings are also available before pairing on the web.
- Choose **Light / Dark / System** under **Settings → General → Appearance**. System is the default and follows the current device. Changes apply immediately; desktop and web remember their own choices, and browser tabs share the web preference.
- Open **Usage → Token usage** to view total and per-engine counts for the past 24 hours, 7 days, or 30 days. Input counts include cache reads and writes. Naro uses the connected computer's CLI history, including archived Codex sessions and Antigravity's SQLite sessions. **Account limits** shows the remaining provider allowances and reset times.
- Send follow-ups during a reply on desktop or web. **Queue** sends messages in order after the current turn. **Steer** sends a new or queued message into the current turn using its existing model (supported for Codex, Claude Code, and Antigravity). Change the send mode in **Settings → Sessions**. Each client remembers its selection and defaults to Queue. Clear the draft during a run to reveal **Stop**. Stopping marks the remaining queued messages as unsent.
- Select **Withdraw to edit** in the queue above the composer to bring a message and its images back into the editor. Use **Switch draft** to return to a message you were already writing. Resending puts the edited message at the end of the queue. The copy icon works on your messages and assistant replies.
- Click a file link in an assistant reply to open a read-only preview with copy and reload actions. It opens on the right on computers and fills the screen in phone browsers. The web app previews files within the session's working directory. Markdown renders by default, with **Preview / Source** controls. Other UTF-8 text files show source. Files are limited to 2 MiB, and Markdown larger than 256 KiB shows source only. The desktop app also supports **Show in folder** and hides the session list while previewing in a small window.
- `sandbox:/…` links in replies use the same preview flow. Files must exist in the session's working directory on the host computer; images in Codex's `generated_images` directory also work. Remote clients still need the host's file access permission.
- Press **Enter** to send or **Shift+Enter** for a new line. Paste text, screenshots, or images with **⌘V** (macOS), **Ctrl+V**, or the right-click menu.
- Attach up to four PNG, JPEG, GIF, or WebP images per message. Desktop, web, iOS, and Android compress large images to under 1 MB (1,000,000 bytes) each before sending. Large animated images are sent as still images. The host validates and normalizes images before passing them to the CLI. The browser can preview images from recent runs. The per-image limit excludes transfer encoding and message text.

To use the browser workspace on the host itself, open **Device connections → Open local web app** (**设备连接 → 打开本机网页**). The default address is `http://127.0.0.1:4318`.

## How the relay works & data transparency

![Naro relay flow. The host opens a single outbound WSS connection and sends heartbeats when idle. The Go relay multiplexes HTTPS requests and SSE replies in memory.](docs/images/relay.en.png)

Each host opens **one outbound WSS connection** to the Go relay with no inbound ports required, sending only heartbeats while idle. The relay multiplexes concurrent requests, chunked responses, streamed replies, and client-revocation aborts over that single connection by request ID, so stop, approval, and follow-up requests stay responsive during streaming. After a disconnect or relay restart, the host reconnects with jittered exponential backoff without automatically re-running side-effecting requests.

Naro separates data handled by remote access into three clear categories:

1. **Account & device ownership records (persisted in PostgreSQL).** Only when you sign in to use remote access, the relay stores minimal records in PostgreSQL (configured via `NARO_DATABASE_URL`, with automatic schema migration on startup): your internal user ID, sign-in provider and server-verified stable provider user ID (the schema has no email, name, or avatar columns, and accounts from different providers are never auto-merged by email), linked computer device IDs/names/ownership and revocable per-device token hashes, and active session hashes.
2. **Session content forwarding (in-memory only, not end-to-end encrypted).** Prompts, replies, attachments, and file previews are forwarded in memory over WSS and are never written to PostgreSQL or relay disk, though the relay server can read forwarded plaintext while relaying. Each CLI manages its session history on the host, and project files stay on the host.
3. **Reverse proxy access logs.** Official and self-hosted HTTPS reverse proxies (such as Nginx) keep standard access logs (such as source IP and request path) under their own deployment retention rules. Neither the app nor proxy logs authorization codes, tokens, cookies, invite secrets, prompts, or attachments.

Open **Settings → Sign-in & privacy** anytime to view your sign-in provider and linked computers, **Sign out**, or **Delete Naro account & cloud data** (immediately cascading-deleting cloud identity/device/session records from PostgreSQL and cutting off remote access while keeping local projects and CLI history intact).

On iOS, Android, or the web, sign in and select **Link another account**. Choose another provider enabled on your relay and authorize it. You can then use any linked sign-in method to access the same Naro account and computers.

## Deploy the Go relay

Run these commands from the repository root. Build the relay with Go 1.23 or later. The relay no longer accepts a shared `NARO_RELAY_TOKEN`; configure your public HTTPS origin, a PostgreSQL connection string (`NARO_DATABASE_URL`, tables are created automatically on startup), and OAuth credentials for the third-party providers you want to enable (Google, GitHub, Apple, X):

```sh
(cd relay && mkdir -p dist && go build -trimpath -ldflags="-s -w" -o dist/naro-relay .)
export NARO_PUBLIC_URL=https://naro.example.com
export NARO_DATABASE_URL="postgres://naro:your-password@127.0.0.1:5432/naro?sslmode=require"
export NARO_SESSION_SECRET="$(openssl rand -hex 32)"
# Configure at least one OAuth provider (GitHub example)
export NARO_OAUTH_GITHUB_CLIENT_ID="your-github-client-id"
export NARO_OAUTH_GITHUB_CLIENT_SECRET="your-github-client-secret"
./relay/dist/naro-relay
```

You can also deploy the relay with Docker Compose using the relay [Dockerfile](relay/Dockerfile) and [compose.yml](relay/compose.yml) (includes a `postgres:16-alpine` service plus a read-only, non-root `naro-relay` `scratch` image bound to `127.0.0.1:7319` by default):

```sh
export NARO_PUBLIC_URL=https://naro.example.com
export NARO_PG_PASSWORD="$(openssl rand -hex 24)"
export NARO_SESSION_SECRET="$(openssl rand -hex 32)"
export NARO_OAUTH_GITHUB_CLIENT_ID="your-github-client-id"
export NARO_OAUTH_GITHUB_CLIENT_SECRET="your-github-client-secret"
docker compose -f relay/compose.yml up -d --build
```

For an existing Compose deployment, use `-p <existing-project-name>` to manage the same containers.

| Environment variable | Purpose |
| --- | --- |
| `NARO_PUBLIC_URL` | Public HTTPS origin of the relay (scheme, host, optional port), used for OAuth callbacks and Origin validation |
| `NARO_DATABASE_URL` | PostgreSQL connection string (e.g. `postgres://user:pass@host:5432/naro?sslmode=require`); schema is migrated automatically on startup |
| `NARO_SESSION_SECRET` | Optional 32+ char signing secret; auto-generated and persisted in PostgreSQL (`naro_meta`) if omitted |
| `NARO_RELAY_ADDR` | Relay listen address. Defaults to `127.0.0.1:7319` |
| `NARO_TRUST_PROXY` | Optional. Set `true` to trust `X-Forwarded-For` from your reverse proxy for per-client rate limiting |
| `NARO_LOG_RETENTION_NOTICE` | Optional retention notice displayed in the Data & privacy view |
| `NARO_TLS_CERT`, `NARO_TLS_KEY` | Optional. Set both the certificate and key files to serve HTTPS directly from Go |
| `NARO_OAUTH_GOOGLE_CLIENT_ID`, `NARO_OAUTH_GOOGLE_CLIENT_SECRET` | Google OIDC config; callback URL `{NARO_PUBLIC_URL}/api/auth/callback/google` |
| `NARO_OAUTH_GITHUB_CLIENT_ID`, `NARO_OAUTH_GITHUB_CLIENT_SECRET` | GitHub OAuth config; callback URL `{NARO_PUBLIC_URL}/api/auth/callback/github` |
| `NARO_OAUTH_APPLE_CLIENT_ID`, `NARO_OAUTH_APPLE_TEAM_ID`, `NARO_OAUTH_APPLE_KEY_ID`, `NARO_OAUTH_APPLE_PRIVATE_KEY` (or `_FILE`) | Apple Sign In config (ES256 dynamic secret); callback URL `{NARO_PUBLIC_URL}/api/auth/callback/apple` |
| `NARO_OAUTH_X_CLIENT_ID`, `NARO_OAUTH_X_CLIENT_SECRET` | X OAuth 2.0 PKCE config; callback URL `{NARO_PUBLIC_URL}/api/auth/callback/x` |

If you use an HTTPS reverse proxy, preserve the original `Host` header, enable HTTP/1.1 WebSocket upgrades (`Upgrade` / `Connection`), allow request bodies of at least 36 MiB, and disable response buffering for WSS and SSE. Here is an Nginx configuration for a single Go relay service:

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

    # Single host-to-relay WSS connection (25s idle heartbeat)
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

    # Browser HTTPS API and SSE reply streams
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

With Caddy, a standard reverse proxy works out of the box:

```caddyfile
naro.example.com {
    reverse_proxy 127.0.0.1:7319
}
```

## Connect from another device

1. **Enable remote access & link the host.** On the host computer, open **Device connection → Pair this computer**, review the relay server URL and plaintext forwarding notice, and sign in with **Google, GitHub, Apple, or X**. Once signed in, the host registers an independent, revocable per-device relay credential and opens a single outbound WSS connection. A pre-login **Data & privacy** link is shown next to the sign-in buttons.
2. **Open a short-lived pairing window.** Pairing is closed by default. Click **Add device** on the host to create a single 2-minute high-entropy one-time invite (invalidated immediately when closed, cancelled, expired, or restarted), usable via QR code or copyable full invite link.
3. **Approve the new client locally.** The recipient signs in to their own Naro account on the same relay and scans or pastes the invite. Match the six-digit verification code on the host and click **Allow** to authorize the client. The client can reuse that approval when reconnecting. Computers under the signed-in account appear in **My computers**. Computers added by invite from another account appear in **Other computers** on the paired client.
4. **Manage authorized devices & live revocation.** Under **Device connection → Pair this computer → Authorized devices**, inspect each client's name, authorization time, last-used time, and status, and **Revoke** one device or **Revoke all**. Revocation immediately blocks new requests, renewals, and reconnects, closes active SSE streams and in-flight requests, cancels pending queued messages and approvals, and requests stop on running tasks (already-written local files or completed Git actions cannot be rolled back). **Sign out** and **Revoke** are separate actions: signing out never affects the local workbench, and revoking a lost phone leaves other authorized devices working.

> **Migrating from older versions:** Remote access no longer accepts shared `NARO_RELAY_TOKEN`, legacy 8-digit remote pairing codes, or legacy remote cookies. If `NAROLINK_RELAY_TOKEN` is still present in the environment, Naro disables remote access safely and prompts you to sign in and re-pair; local projects and session history remain intact. `NAROLINK_DEVICE_NAME` still overrides the displayed computer name.

### iPhone and iPad

Naro for iOS uses SwiftUI and requires iOS 17 or later. Open `ios/Naro.xcodeproj` in Xcode and select the **Naro** scheme and a simulator. To install on a physical device, select your Apple Developer team in **Signing & Capabilities**.

Sign in to Naro (Google, GitHub, Apple, or X) via the system authentication sheet, tap **Scan to connect** to scan the one-time QR code under **Device connection → Pair this computer → Add device** on the host (or paste the full invite link), then confirm the verification code on the host computer. The client keypair and account session are stored in the iOS Keychain, and **Settings → Sign-in & privacy** provides sign-out and cloud account deletion.

Run the iOS UI test with the project’s Go relay, Rust desktop service, and mock CLIs. Pass the ID of a dedicated simulator. The test creates temporary pairings there.

```sh
cargo build --manifest-path desktop/Cargo.toml --locked
(cd relay && go build -o dist/naro-relay .)
node ios/tests/run-smoke.mjs desktop/target/debug/narolink relay/dist/naro-relay 'platform=iOS Simulator,id=YOUR_SIMULATOR_ID'
```

### Android

Naro for Android uses Kotlin and Jetpack Compose and supports Android 8.0 or later. Open `android/` in Android Studio and run the app on a phone or emulator. For a command-line build, use JDK 17 or 21 and Android SDK 35.

```sh
(cd android && ./gradlew :app:assembleDebug)
```

Install `android/app/build/outputs/apk/debug/app-debug.apk`, sign in to Naro on the host computer's relay, and approve the pairing request on that computer. Long-press the Naro launcher icon and choose **Devices** to scan or paste an invite.

Run the pairing, sidebar gesture, appearance and message round-trip checks on a dedicated emulator.

```sh
cargo build --manifest-path desktop/Cargo.toml --locked
node android/tests/run-desktop.mjs emulator-5554
```

## CLI settings

Codex reads its existing sessions through `app-server`. Claude Code reads local JSONL history and resumes with `--resume`. Antigravity reads and resumes sessions over ACP, using the corresponding data directory for sessions from the Antigravity desktop app.

Grok Build uses the official `grok` CLI on the host computer. The unified CLI (2.x) offers third-party models according to your account plan, and Naro reads the model catalog from the CLI. After installation, run `grok login` and select **Grok Build** in Naro. Naro uses ACP for prompts, session resume, and tool approvals. Token totals come from local CLI session records. With the unified CLI signed in, see your remaining plan usage and reset time in Naro under Usage → Account quota. [Grok Build CLI documentation](https://docs.grok.com/build/whats-new)

DeepSeek Harness uses the official `dsh` CLI on the host computer. With Node.js 24.9 or later, run `npm install -g @deepseek-ai/dsh@0.2.2-rc.5`, configure credentials in `dsh web`, then select **DeepSeek Harness** in Naro. Naro gets model and reasoning choices, resumes sessions, and relays tool approvals through `dsh --profile acp`. Tool permissions follow the Harness configuration. The default local JSONL session store supports history import and token usage. If Naro cannot find `dsh`, set it under **Settings → CLI paths** or via `NAROLINK_DSH_CLI`. [DeepSeek Harness ACP documentation](https://github.com/deepseek-ai/deepseek-harness/blob/dsh-v0.2.2-rc.5/packages/acp/acp/README.md)

Use **Permissions** (**权限**) next to the model button in the composer to set permissions for the next Codex or Claude Code turn. In Codex, the default **Request approval** (**请求批准**) allows workspace edits and asks you to approve edits outside the workspace or network access. **Approve for me** (**替我批准**) lets Codex review eligible requests. **Full access** (**完全访问**) uses your local account's file and network permissions. **Custom (config.toml)** (**自定义 (config.toml)**) uses the active Codex configuration for the project. Claude Code uses the permission modes supplied by its CLI. In Antigravity, use **CLI execution mode** (**CLI 执行模式**) next to the model button to choose from the session modes the CLI exposes over ACP. Set the Antigravity desktop app's local permission preset in the native app.

Set an HTTP or HTTPS proxy under **Settings → Network → CLI proxy** in the desktop app. It applies to CLI processes Naro launches after you save it, including runs started from other devices. Clear the address and save to inherit Naro's launch environment again.

In **Settings → CLI paths** on the host desktop, paste the absolute path or pick the executable for each engine. When settings open, empty fields are filled with detected paths, using only the first match in the existing search order and leaving entered values unchanged. You can edit these paths; they are written to configuration only when you click **Save CLI paths**. Naro uses saved paths for new CLI processes. Clear a field and save to use its launch environment variable (`NAROLINK_CODEX_CLI`, `NAROLINK_CLAUDE_CLI`, or `NAROLINK_AGY_CLI`) and automatic discovery again.

## Desktop updates

Naro checks for updates after launch. You can also check manually under **Settings → Software update**. Download an available release and confirm the restart after your running tasks finish. Users moving from `0.1.x` need to install the new `0.0.0` baseline once. See the [tag-based release process](docs/releases.md).

## Build and test from source

The desktop app requires Rust 1.89 or later. Building the relay requires Go 1.23 or later. The end-to-end test also requires Node.js. Run the commands below from the repository root.

**macOS** (with Xcode Command Line Tools installed)

```sh
sh desktop/scripts/package-macos.sh
(cd relay && mkdir -p dist && go build -o dist/naro-relay .)
node tests/e2e.mjs desktop/target/release/narolink relay/dist/naro-relay
```

The script writes a `desktop/dist/Naro-<version>-macOS-<architecture>.dmg` installer and a companion `.zip` for the desktop updater. For repeated local installs, set `git config --local narolink.macosSigningIdentity '<signing identity>'` to a keychain identity so macOS can retain removable-volume permission across updates. Use `NAROLINK_MACOS_SIGN_IDENTITY` to override it. Without a configured identity, the script signs ad hoc.

**Windows** (with the MSVC build tools and Inno Setup 6 installed, in Visual Studio Developer PowerShell)

```powershell
./desktop/scripts/package-windows.ps1
Push-Location relay
New-Item -ItemType Directory -Force dist
go build -o dist/naro-relay.exe .
Pop-Location
node tests/e2e.mjs desktop/dist/Naro.exe relay/dist/naro-relay.exe
```

The Windows script writes `desktop/dist/Naro-<version>-Windows-x86_64-Setup.exe` and keeps `Naro.exe` for desktop updates. Push a version tag such as `v0.0.3` to build all installers, publish a GitHub Release, and push a multi-platform relay image to GHCR. See the [release configuration and deployment guide](docs/releases.md).

Run `cargo test --manifest-path desktop/Cargo.toml --locked` for Rust. For Go, run `go test ./...` from `relay/`. The end-to-end test uses mock CLIs, one Go relay, and two independent Rust instances. It covers device pairing, request isolation, resuming by the original session ID, image transfer, switching models, stopping runs, and responding to approvals.

## Web API

The following endpoints are available after pairing. When connecting through the relay, prefix each path with `/devices/{device_id}`. The local web app uses the paths as shown. Write requests require a same-origin `Origin` header. Supported `provider` values are `codex`, `claude`, and `antigravity`.

| Method and path | Purpose |
| --- | --- |
| `GET /api/sessions/{provider}` | List sessions on the host |
| `GET /api/sessions/{provider}/{id}` | Read session metadata, messages, and the active run |
| `GET /api/models/{provider}` | List models with supported reasoning effort levels and fast mode availability. Add `?settings=true` to include permissions and collaboration modes |
| `GET /api/usage` | Read recorded token totals and per-engine counts for the past 24 hours, 7 days, and 30 days |
| `GET /api/activity` | List active and recently completed runs |
| `GET /api/runs` | List active runs |
| `POST /api/runs` | Start a run and return a summary with its ID. Provide `provider`, `cwd`, and `prompt`, with optional `session_id`, `project_id`, `images`, and model settings |
| `GET /api/runs/{id}` | Read the reply snapshot, run status, pending approvals and questions, and follow-up delivery status |
| `POST /api/runs/{id}/messages` | Send a follow-up with `mode` (`queue` or `steer`), `prompt`, and optional `images`. Queued messages can specify model settings for the next turn in `options` |
| `POST /api/runs/{id}/messages/{message_id}/steer` | Move a queued message into the active turn |
| `POST /api/runs/{id}/messages/{message_id}/withdraw` | Withdraw a pending message and return its `prompt` and Base64-encoded PNG `images`. Pass `display_name` on upload to keep each original filename |
| `GET /api/runs/{id}/images/{index}` | Fetch a normalized PNG from a recent run |
| `GET /api/previews/{key}` | Fetch an image preview referenced by a message |
| `GET /api/file-previews/{key}` | Read a linked text file within the working directory, with a rendered Markdown preview when available |
| `POST /api/runs/{id}/stop` | Stop the run |
| `POST /api/runs/{id}/approval` | Submit `approval_id` and a Boolean `allow` |
| `POST /api/runs/{id}/answer` | Submit `question_id` and `answers`, a map from individual question IDs to arrays of selected options or custom text |

Each entry in `images` has a `name` and Base64-encoded `data`. Model settings include `model`, `reasoning_effort`, `fast_mode`, `permission_mode`, `approval_policy`, and Codex's `collaboration_mode` (`default` or `plan`). Codex supports the `request-approval`, `approve-for-me`, `full-access`, and `custom` permission presets. The selected preset determines the approval policy. Legacy requests can still supply a sandbox mode and `approval_policy`.

## License

Naro's source code is available under the [MIT License](LICENSE). The bundled Noto Sans CJK SC font is available under the [SIL Open Font License 1.1](desktop/assets/OFL.txt).
