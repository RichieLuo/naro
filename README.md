# Naro

**简体中文** · [English](README.en.md) · [日本語](README.ja.md)

在电脑、手机和平板之间接续 Codex、Claude Code、Antigravity、Grok Build 和 DeepSeek Harness 会话。目标电脑上的 Naro 桌面端运行 CLI，其他电脑可通过 Naro 桌面端连接，iPhone、iPad 和 Android 设备可使用原生 Naro App，其他设备也可通过网页连接。

[源码目录](#源码目录) · [系统架构](#系统架构) · [开始使用](#开始使用) · [部署 Go 中继](#部署-go-中继) · [从源码构建与测试](#从源码构建与测试) · [标签发布](docs/releases.md)

## 源码目录

桌面端、中继、网页工作台、iOS App、Android App 和产品站各有自己的目录。

```text
naro-link/
├── desktop/            # Rust 桌面程序和本机服务
│   ├── Cargo.toml      # Cargo 构建入口
│   ├── Cargo.lock      # Rust 依赖的锁定版本
│   ├── build.rs        # Windows 应用资源的构建脚本
│   ├── src/            # 桌面界面、任务服务和 CLI 适配
│   ├── assets/         # 桌面图标、字体和更新公钥
│   ├── vendor/         # 桌面端修补的 Rust 依赖
│   ├── scripts/        # 桌面打包、安装和签名
│   └── tests/          # 真实 CLI 验收
├── relay/              # Go 中继服务器
│   ├── go.mod          # Go 模块入口
│   ├── relay.go        # 中继入口、设备归属校验与路由
│   ├── relay_ws.go     # WebSocket 连接、转发与撤销中断
│   ├── relay_stream.go # 流式路由和超时
│   ├── oauth.go        # Google / GitHub / Apple / X 登录与账号接口
│   ├── jwt.go          # OIDC JWKS 验签与 Apple client_secret 签名
│   ├── store.go        # 存储抽象与测试用内存实现
│   ├── store_postgres.go # PostgreSQL 持久化（最小账号、设备归属与会话哈希）
│   ├── schema.sql      # PostgreSQL 自动建表脚本（不含邮箱/姓名/头像列）
│   ├── ratelimit.go    # 登录、设备登记、配对与建连限流
│   ├── relay_test.go   # 中继单元测试
│   ├── oauth_test.go   # 第三方登录、账号隔离与数据最小化测试
│   ├── Dockerfile      # 构建中继镜像
│   ├── compose.yml     # 启动中继容器
│   └── scripts/        # 中继部署
├── web/                # 共享的浏览器工作台
│   ├── public/         # HTML、CSS、JavaScript 和图标
│   ├── embed.go        # 中继的网页嵌入入口
│   ├── go.mod          # 网页资源的 Go 模块
│   └── tests/          # 网页界面回归测试
├── ios/                # SwiftUI iPhone 和 iPad App 与模拟器测试
├── android/            # Kotlin / Jetpack Compose Android App 与设备测试
├── site/               # 产品介绍和下载站
├── tests/              # 桌面与中继联调、模拟 CLI
└── docs/               # 架构插图与验收记录
```

桌面端和中继都把 `web/public/` 打包进各自的程序。Docker 部署时，中继容器同时提供网页工作台。桌面安装包写入 `desktop/dist/`，中继二进制写入 `relay/dist/`。

### 展开 `desktop/src/`

Rust 用同名文件和目录组织一个模块。例如 `web.rs` 是 `web` 模块的主体，`web/` 放它的子模块。`web.rs` 中的 `mod remote;` 对应 `web/remote.rs`，该文件里的 `mod ws;` 再对应 `web/remote/ws.rs`。下面展开常用文件。

```text
desktop/src/
├── main.rs             # 桌面程序启动入口
├── desktop.rs          # 桌面应用主体和界面状态
├── desktop/            # 桌面界面的子模块
│   ├── ui.rs           # 桌面界面布局与交互
│   ├── account.rs      # 第三方登录、设备绑定与客户端公钥身份
│   ├── workspace.rs    # 分发本机和远程操作
│   ├── remote.rs       # 桌面端访问另一台电脑
│   ├── file_tree.rs    # 桌面工作区文件树
│   └── git.rs          # 桌面的 Git 面板
├── web.rs              # 本机 HTTP 服务与 API 路由
├── web/                # HTTP 服务的子模块
│   ├── auth.rs         # 配对与访问鉴权
│   ├── stream.rs       # 通过 SSE 返回任务更新
│   ├── remote.rs       # 目标电脑接入中继
│   └── remote/         # remote 模块的子目录
│       └── ws.rs       # 中继连接的 WebSocket 实现
├── service.rs          # 桌面和网页共用的会话、任务与队列
├── service/            # 权限和标题等任务服务子模块
├── engine.rs           # 定义共用类型，按 CLI 分发任务
├── engine/             # 各 CLI 的适配代码和共用工具
│   ├── codex.rs        # Codex 适配
│   ├── claude.rs       # Claude Code 适配
│   ├── antigravity.rs  # Antigravity 适配
│   └── process.rs      # 查找并启动 CLI 进程
├── file_preview.rs     # 读取文本文件以供预览
├── git.rs              # 执行 Git 操作，供界面和 API 共用
├── settings.rs         # 本机数据目录、CLI 路径和代理设置
├── syntax.rs           # 桌面和网页共用的语法高亮
├── update.rs           # 桌面更新检查与下载
└── update/             # 桌面更新的安装逻辑
```

### 源码入口

- **桌面端** · [main.rs](desktop/src/main.rs) · [desktop.rs](desktop/src/desktop.rs) · [web.rs](desktop/src/web.rs) · [service.rs](desktop/src/service.rs) · [engine/](desktop/src/engine/)
- **中继** · [relay.go](relay/relay.go) · [compose.yml](relay/compose.yml)
- **网页工作台** · [index.html](web/public/index.html) · [app.js](web/public/app.js)
- **联调测试** · [e2e.mjs](tests/e2e.mjs) · [mock-cli.mjs](tests/mock-cli.mjs)

## 系统架构

**会话在项目所在的电脑上运行。** 这台目标电脑运行 Naro 和已登录的 CLI。本机可以用桌面窗口或浏览器操作，手机和另一台电脑通过 Go 中继接入同一台目标电脑。

![Naro 系统架构。外部设备经 Go 中继和 WSS 进入目标电脑的本机 API，本机浏览器也连接该 API。API 与本机桌面窗口共用任务服务，经适配层调用本机 CLI。项目文件和 CLI 会话历史在目标电脑。](docs/images/architecture.zh-CN.png)

### 目标电脑上的分层

- **接入。** 桌面窗口、本机 HTTP API 和 WSS 客户端都在同一个 Rust 进程里。桌面窗口直接调用任务服务。本机浏览器和中继转来的请求通过 HTTP API 进入。
- **任务。** 共用的 `Service` 管理运行状态、排队、引导、停止和审批。接入同一台目标电脑的设备可以查看和操作同一个任务。
- **执行。** `engine` 调用对应的 CLI 子进程来开启或续聊会话，并把 CLI 输出转成任务事件。项目文件和 CLI 会话历史都保存在目标电脑上。

### 从手机发一条消息

手机网页用 HTTPS 把消息发给 Go 中继。中继按设备 ID 找到目标电脑，沿这台电脑主动建立的 WSS 长连接转发请求。Naro 把请求交给本机 API。网页通过 SSE 事件流接收 CLI 的实时输出，输出也沿这条 WSS 连接经中继返回。

## 开始使用

**Naro 默认是本机工具。** 全新安装、未登录、断网或第三方登录平台不可用时，都能直接进入桌面工作台；仅使用本机功能时不会创建云端记录，也不会请求任何第三方身份服务。

在目标电脑安装并登录要使用的 CLI（`codex`、`claude`、`agy`、`grok` 或 `dsh`）。从 [GitHub Releases](https://github.com/RichieLuo/narolink/releases) 下载安装包：macOS 打开对应架构的 `.dmg`，将 `Naro.app` 拖入「应用程序」再打开；Windows 运行 `Naro-<版本>-Windows-x86_64-Setup.exe` 安装向导。也可以按下文从源码构建。

从侧栏选择已有会话，或选择引擎和目标电脑上的工作目录开始新会话。Codex 会话按登记的项目显示，能从工作目录确定归属的旧会话也会归入对应项目。点击项目旁的 **＋** 可在该项目中新建会话。项目包含多个文件夹时，可以选用其中一个。Claude Code 和 Antigravity 可以选择用过的工作目录。

- 在桌面端或网页端的 **设置 → 通用 → 界面语言** 中，可切换简体中文、English 和日本語。切换立即生效，各端分别记住选择。网页配对前也可以打开设置。
- 在 **设置 → 通用 → 外观** 中选择 **浅色 / 深色 / 跟随系统**，默认跟随当前设备的系统外观。切换立即生效，桌面和网页各自记住选择；网页同一浏览器的标签页会同步外观设置。
- 模型菜单会显示 CLI 提供的模型及其支持的思考强度。支持快速模式的模型可以用旁边的闪电按钮切换速度，实心表示快速模式，空心表示标准速度。运行中切换模型后，下一轮使用发送时选定的设置。
- 点击侧栏底部的 **用量 → Token 用量**，查看目标电脑上 Codex、Claude Code、Antigravity 和 Grok Build 最近 24 小时、7 天或 30 天有记录的总消耗及分引擎用量。输入包含缓存读取和写入。统计使用目标电脑保留的 CLI 历史，支持已归档的 Codex 会话和 Antigravity 的 SQLite 会话。
- 在 **用量 → 账号额度** 查看各引擎登录账号的剩余额度和重置时间。有可用重置次数的 Codex 账号可在这里确认使用 1 次。Claude Code 需要当前登录方式提供套餐额度。Antigravity CLI 需要 1.1.11 或更新版本。
- 桌面和网页都支持在回复期间发送后续消息。**加入队列** 会在当前轮结束后按顺序发送。**引导会话** 可将新消息或已排队的消息送入当前轮，并沿用该轮的模型（支持 Codex、Claude Code 和 Antigravity）。可在 **设置 → 会话** 中更改发送方式，各端会记住选择，默认加入队列。运行中清空草稿后可点击 **停止**，队列里剩下的消息会标为未发送。
- 输入框上方的队列支持 **撤回修改**。消息和图片回到输入框，可用 **切换草稿** 找回原来在写的内容。修改后重新发送会排到队尾。自己的消息和助手回复都可通过复制图标复制文字。
- 点击助手回复中的文件链接可打开只读预览，支持复制和刷新。桌面端和电脑浏览器在右侧打开，手机浏览器全屏打开。网页支持当前会话工作目录内的文件。Markdown 默认渲染，可切换 **预览 / 原始内容**。其他 UTF-8 文本显示源码。单文件上限 2 MiB，超过 256 KiB 的 Markdown 仅显示原始内容。桌面端还可 **在文件夹中显示**，小窗口预览时会暂时收起会话列表。
- 回复中的 `sandbox:/…` 链接走同一套预览流程。文件必须实际存在于目标电脑的会话工作目录内；Codex 的 `generated_images` 目录内的图片也可预览。远程访问仍须获得目标电脑的文件授权。
- 桌面端与网页端顶部栏均提供 **Git 管理** 入口，跟随当前会话或选定的工作目录，支持查看仓库状态与文件 Diff、暂存 / 取消暂存、丢弃更改、提交（含 Amend）、新建与切换本地分支、查看近期提交历史与提交 Diff，以及 Fetch / Pull / Push 远端同步（远程连接其他电脑时同样可用）。
- 输入框按 **Enter** 发送、按 **Shift+Enter** 换行。用 **⌘V**（macOS）、**Ctrl+V** 或右键菜单粘贴文字、截图和图片。
- 支持 PNG、JPEG、GIF 和 WebP 图片，每次最多 4 张。桌面、网页、iOS 和 Android 在发送前将每张大图压缩到 1 MB（1,000,000 字节）以下；较大的动图会以静态图发送。目标电脑会验证并规范化图片，再交给 CLI。网页可以预览近期任务的图片。单图上限不含传输编码或消息正文。

同一台电脑可通过 **设备连接 → 打开本机网页** 使用浏览器工作台，默认地址是 `http://127.0.0.1:4318`。

Naro 桌面端会在启动后检查更新，也可以打开 **设置 → 软件更新** 手动检查。发现新版本后，可下载并在任务结束后确认重启安装。之前使用 `0.1.x` 的用户需要先手动安装新的 `0.0.0` 起始版一次。

## 中继如何工作与数据说明

![Naro 中继流程。目标电脑主动建立单条 WSS 长连接并在空闲时只发心跳，Go 中继在内存中复用该连接并发转发 HTTPS 请求与 SSE 流式回复。](docs/images/relay.zh-CN.png)

目标电脑只需主动建立 **1 条到 Go 中继的 WSS 长连接**，无需开放入站端口，空闲时只收发心跳。中继通过请求 ID 在这条连接上并发转发请求、分片响应和流式回复，流式输出期间仍可即时处理停止、审批、后续消息以及客户端撤销中断。断线或中继重启后，目标电脑使用带随机抖动的退避策略自动重连，且不会自动重复执行已发出的写操作。

Naro 将远程中继涉及的数据按三类分开说明：

1. **账号与设备归属记录（持久化在 PostgreSQL）。** 仅当用户主动登录并启用远程功能时，中继在 PostgreSQL 数据库（通过 `NARO_DATABASE_URL` 连接，启动自动建表）保存最小必要记录：内部用户 ID、第三方登录方式与经服务端验证的稳定用户标识（表结构不包含邮箱、姓名或头像列，也不因邮箱相同合并不同平台身份）、名下电脑的设备 ID / 名称 / 归属关系及可撤销的独立接入凭证哈希、以及活跃登录会话哈希。
2. **会话内容转发（仅内存转发，非端到端加密）。** 任务提示词、回复、附件和文件预览仅在内存中沿 WSS 转发，不写入中继数据库或磁盘；但中继服务器在转发过程中可以读取明文流量。会话历史由目标电脑上的 CLI 管理，项目文件从目标电脑的工作区读取。
3. **反代与访问日志。** 官方与自托管的 HTTPS 反向代理（如 Nginx）会按各自部署配置记录标准访问日志（如来源 IP 与请求路径），保留期限取决于实际部署配置。应用与代理不记录授权码、令牌、Cookie、邀请秘密、任务正文或附件内容。

你可以在 **设置 → 登录与隐私** 随时查看登录方式、名下电脑，执行 **退出登录** 或 **删除 Naro 账号及云端数据**（立即从 PostgreSQL 级联删除云端用户、登录关联、设备归属与会话记录并切断远程接入；本机项目文件与 CLI 历史不受影响）。

在 iOS、Android 或网页中，登录后点 **绑定其他账号**，选择中继已启用的另一种登录方式，并在该平台完成授权。之后，用任一已绑定的方式登录都能看到同一账号下的电脑。

## 部署 Go 中继

从仓库根目录执行以下命令。使用 Go 1.23 或更新版本构建中继。中继不再使用共享的 `NARO_RELAY_TOKEN`；需要配置公开 HTTPS 地址、PostgreSQL 连接串（`NARO_DATABASE_URL`，启动自动建表）以及所需第三方登录（Google、GitHub、Apple、X）的 OAuth 凭据：

```sh
(cd relay && mkdir -p dist && go build -trimpath -ldflags="-s -w" -o dist/naro-relay .)
export NARO_PUBLIC_URL=https://naro.example.com
export NARO_DATABASE_URL="postgres://naro:your-password@127.0.0.1:5432/naro?sslmode=require"
export NARO_SESSION_SECRET="$(openssl rand -hex 32)"
# 按需配置至少一个 OAuth 提供方（示例为 GitHub）
export NARO_OAUTH_GITHUB_CLIENT_ID="your-github-client-id"
export NARO_OAUTH_GITHUB_CLIENT_SECRET="your-github-client-secret"
./relay/dist/naro-relay
```

也可以使用中继目录的 [`Dockerfile`](relay/Dockerfile) 和 [`compose.yml`](relay/compose.yml) 通过 Docker Compose 一键部署（内置 `postgres:16-alpine` 服务 + 基于 `scratch` 的只读非 root `naro-relay` 镜像，默认绑定 `127.0.0.1:7319`）：

```sh
export NARO_PUBLIC_URL=https://naro.example.com
export NARO_PG_PASSWORD="$(openssl rand -hex 24)"
export NARO_SESSION_SECRET="$(openssl rand -hex 32)"
export NARO_OAUTH_GITHUB_CLIENT_ID="your-github-client-id"
export NARO_OAUTH_GITHUB_CLIENT_SECRET="your-github-client-secret"
docker compose -f relay/compose.yml up -d --build
```

如需直接拉取标签发布的 GHCR 镜像，不在服务器编译，使用 [`relay/compose.release.yml`](relay/compose.release.yml)，具体命令见[部署中继镜像](docs/releases.md#部署中继镜像)。原来的 `compose.yml` 仍用于本地源码构建。

已有 Compose 部署可加 `-p <原项目名>`，让新配置继续管理原来的容器。

| 环境变量 | 用途 |
| --- | --- |
| `NARO_PUBLIC_URL` | 中继的公开 HTTPS 地址（协议 + 主机名 + 可选端口），用于 OAuth 回调地址与 Origin 校验 |
| `NARO_DATABASE_URL` | PostgreSQL 连接串（如 `postgres://user:pass@host:5432/naro?sslmode=require`）；中继启动时自动建表 |
| `NARO_SESSION_SECRET` | 可选。至少 32 字符的签名密钥；留空时自动生成并持久化到 PostgreSQL 的 `naro_meta` 表 |
| `NARO_RELAY_ADDR` | 中继监听地址，默认 `127.0.0.1:7319` |
| `NARO_TRUST_PROXY` | 可选。设为 `true` 时信任反代传入的 `X-Forwarded-For` 以按真实客户端 IP 限流 |
| `NARO_LOG_RETENTION_NOTICE` | 可选。展示在「数据与隐私」中的日志与备份保留期限说明 |
| `NARO_TLS_CERT`、`NARO_TLS_KEY` | 可选。由 Go 中继直接提供 HTTPS 时，同时指定证书和私钥文件 |
| `NARO_OAUTH_GOOGLE_CLIENT_ID`、`NARO_OAUTH_GOOGLE_CLIENT_SECRET` | Google OIDC 登录配置；回调地址 `{NARO_PUBLIC_URL}/api/auth/callback/google` |
| `NARO_OAUTH_GITHUB_CLIENT_ID`、`NARO_OAUTH_GITHUB_CLIENT_SECRET` | GitHub OAuth 登录配置；回调地址 `{NARO_PUBLIC_URL}/api/auth/callback/github` |
| `NARO_OAUTH_APPLE_CLIENT_ID`、`NARO_OAUTH_APPLE_TEAM_ID`、`NARO_OAUTH_APPLE_KEY_ID`、`NARO_OAUTH_APPLE_PRIVATE_KEY`（或 `_FILE`） | Apple Sign In 配置（ES256 动态密钥）；回调地址 `{NARO_PUBLIC_URL}/api/auth/callback/apple` |
| `NARO_OAUTH_X_CLIENT_ID`、`NARO_OAUTH_X_CLIENT_SECRET` | X OAuth 2.0 PKCE 配置；回调地址 `{NARO_PUBLIC_URL}/api/auth/callback/x` |

使用 HTTPS 反向代理时，保留原始 `Host`，启用 HTTP/1.1 与 WebSocket 升级（`Upgrade` / `Connection`），允许至少 36 MiB 的请求体，并对 WSS 与 SSE 关闭响应缓冲。以 Nginx + 单 Go 中继为例：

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

    # 目标电脑 WSS 长连接（空闲时每 25 秒心跳一次）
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

    # 网页 HTTPS API 与 SSE 流式回复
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

如果使用 Caddy，也可以直接反向代理：

```caddyfile
naro.example.com {
    reverse_proxy 127.0.0.1:7319
}
```

## 连接其他设备

1. **启用远程连接并绑定本机。** 在目标电脑打开 **设备连接 → 本机配对**，确认要使用的中继服务器地址及明文转发说明后，点击 **使用 Google / GitHub / Apple / X 继续** 登录。登录成功后目标电脑自动向中继注册并获取独立、可撤销的设备接入凭证，建立单条出站 WSS。登录入口旁提供无需登录即可查看的 **数据与隐私** 说明。
2. **开启短时配对窗口。** 平时配对处于关闭状态。在目标电脑点击 **添加设备** 开启默认 2 分钟的一次性高熵邀请（同时仅保留一个，关闭窗口、取消、过期或重启后立即失效），可展示二维码或复制完整邀请链接。
3. **本机确认客户端授权。** 对方用自己的 Naro 账号登录同一中继，扫码或粘贴完整邀请链接发起配对。请在目标电脑核对请求设备和两端的 6 位验证码，再点击 **允许**。授权绑定到当前客户端，之后重连可沿用该授权。同账号的电脑自动出现在 **我的电脑**，通过邀请成功添加的不同账号电脑显示在当前客户端的 **其他电脑**。
4. **管理已授权设备与即时撤销。** 在目标电脑的 **设备连接 → 本机配对 → 已授权设备** 查看各客户端名称、授权时间、最近使用时间及状态，支持单独 **撤销** 或 **全部撤销**。撤销后立即拒绝该设备的新请求、续期与重连，主动关闭其实时事件流与在途请求，取消尚未执行的队列消息与待审批动作，并向其运行中任务发送停止请求（已写入本地的文件或已完成的 Git 操作不会回滚）。**退出登录** 与 **撤销设备** 相互独立：退出登录不影响本机工作台，撤销丢失设备不影响其他已授权客户端。

> **从旧版本迁移：** 远程接入已停用共享 `NARO_RELAY_TOKEN`、旧版 8 位远程配对码和旧远程 Cookie。若旧环境仍配置了 `NAROLINK_RELAY_TOKEN`，桌面端会自动关闭远程接入并提示升级后重新登录配对；本地项目和会话历史完整保留。设备名默认取主机名，仍可用 `NAROLINK_DEVICE_NAME` 覆盖。

### iPhone 和 iPad

Naro iOS 使用 SwiftUI，支持 iOS 17 及以上。在 Xcode 打开 `ios/Naro.xcodeproj`，选择 **Naro** scheme 和模拟器。安装到真机时，在 **Signing & Capabilities** 选择你的 Apple Developer 团队。

在 Naro iOS 中通过系统安全浏览器登录 Naro 账号（Google / GitHub / Apple / X），点击 **扫码连接** 扫描电脑端 **设备连接 → 本机配对 → 添加设备** 中的一次性二维码，或粘贴完整邀请链接，在目标电脑核对验证码并点击 **允许** 后即可持续使用。客户端密钥与账号会话保存在 iOS 钥匙串中，在 **设置 → 登录与隐私** 可退出登录或删除云端账号。

以下命令使用项目的 Go 中继、Rust 桌面服务和模拟 CLI 运行 iOS 界面测试。使用一个专用模拟器，传入它的设备 ID。测试会在该模拟器里创建临时设备配对。

```sh
cargo build --manifest-path desktop/Cargo.toml --locked
(cd relay && go build -o dist/naro-relay .)
node ios/tests/run-smoke.mjs desktop/target/debug/narolink relay/dist/naro-relay 'platform=iOS Simulator,id=YOUR_SIMULATOR_ID'
```

### Android

Naro Android 使用 Kotlin 和 Jetpack Compose，支持 Android 8.0 及以上。用 Android Studio 打开 `android/`，选择手机或模拟器运行。命令行使用 JDK 17 或 21 及 Android SDK 35。

```sh
(cd android && ./gradlew :app:assembleDebug)
```

构建后可安装 `android/app/build/outputs/apk/debug/app-debug.apk`。在目标电脑所用的中继登录 Naro，再在目标电脑核对并允许配对请求。长按 Android 桌面的 Naro 图标，选择 **设备列表**，可扫码或粘贴邀请链接。

在专用模拟器上验证配对、侧栏手势、主题切换和消息往返：

```sh
cargo build --manifest-path desktop/Cargo.toml --locked
node android/tests/run-desktop.mjs emulator-5554
```

## 浏览器扩展桥接

在目标电脑上为 Chrome 或 Edge 配对一个已登录的自有系统测试页后，普通本机 Naro 会话可读取公开测试内容、填写测试字段并申请点击下单。每次填写或点击均在扩展窗口确认。安装步骤、页面标记、权限与测试命令见[浏览器扩展说明](browser-extension/README.md)。

## CLI 设置

Codex 使用 `app-server` 读取原会话。Claude Code 从本机 JSONL 读取历史，并用 `--resume` 续聊。Antigravity 通过 ACP 读取和续聊，来自 Antigravity 桌面端的会话会使用对应的数据目录。

Grok Build 使用目标电脑上的官方 `grok` CLI。统一版（2.x）会按账号套餐提供第三方模型，Naro 读取 CLI 返回的模型列表。安装后运行 `grok login`，再在 Naro 中选择 **Grok Build**。Naro 通过 ACP 发送消息、续聊和处理工具审批，并从 CLI 会话记录统计 Token。已登录的统一版 CLI 支持在 Naro 的「用量 → 账号额度」查看套餐剩余比例和重置时间。[Grok Build CLI 文档](https://docs.grok.com/build/whats-new)

DeepSeek Harness 使用目标电脑上的官方 `dsh`。使用 Node.js 24.9 或更新版本执行 `npm install -g @deepseek-ai/dsh@0.2.2-rc.5`，在 `dsh web` 中配置凭据，然后在 Naro 选择 **DeepSeek Harness**。Naro 通过 `dsh --profile acp` 读取模型和思考强度、延续会话并转发工具审批。工具权限沿用 Harness 的配置。使用默认的本机 JSONL 会话存储时，可导入历史并查看 Token 用量。若未自动找到 CLI，请在 **设置 → CLI 路径** 中指定 `dsh`，也可设置 `NAROLINK_DSH_CLI`。[DeepSeek Harness ACP 文档](https://github.com/deepseek-ai/deepseek-harness/blob/dsh-v0.2.2-rc.5/packages/acp/acp/README.md)

点击输入框中模型旁的 **权限** 按钮，选择 Codex 或 Claude Code 下一轮的运行权限。Codex 默认使用 **请求批准**，允许编辑工作区，编辑外部文件或联网时由你批准。**替我批准** 由 Codex 审查符合条件的请求。**完全访问** 使用本机账户的文件和网络权限。**自定义 (config.toml)** 使用当前项目生效的 Codex 配置。Claude Code 使用其 CLI 提供的权限模式。在 Antigravity 中，点击模型旁的 **CLI 执行模式** 可以选择由 CLI 通过 ACP 提供的会话模式。Antigravity 桌面版的本机权限预设在原生应用中设置。

在桌面端 **设置 → 网络 → CLI 网络代理** 中，可以为 Naro 新启动的 CLI 设置 HTTP 或 HTTPS 代理，也适用于从其他设备发起的任务。清空地址并保存后，CLI 会继承 Naro 的启动环境。

在目标电脑的 Naro 桌面端打开 **设置 → CLI 路径**，可为每个引擎粘贴可执行文件的绝对路径或用「选择文件」定位。打开设置时，未填写的项会自动填入检测到的路径；多个候选按现有查找顺序只取第一个，已填写的内容不会被覆盖。自动填入的路径可手动修改，点击「保存 CLI 路径」后才会写入配置。保存后，新启动的 CLI 会优先使用设置的路径。清空某一项并保存后，Naro 会依次读取该引擎的启动环境变量（`NAROLINK_CODEX_CLI`、`NAROLINK_CLAUDE_CLI` 或 `NAROLINK_AGY_CLI`）和自动查找位置。

## 从源码构建与测试

桌面端需要 Rust 1.89 或更新版本。构建中继需要 Go 1.23 或更新版本。端到端测试还需要 Node.js。以下命令从仓库根目录执行。

**macOS**（安装 Xcode Command Line Tools 后执行）

```sh
sh desktop/scripts/package-macos.sh
(cd relay && mkdir -p dist && go build -o dist/naro-relay .)
node tests/e2e.mjs desktop/target/release/narolink relay/dist/naro-relay
```

脚本生成 `desktop/dist/Naro-<版本>-macOS-<架构>.dmg` 安装镜像，以及供桌面更新器使用的同名 `.zip`。本机反复安装时，可用 `git config --local narolink.macosSigningIdentity '<签名身份>'` 为此工作区固定一个钥匙串中的签名身份，让 macOS 在后续更新时沿用可移除卷授权。也可用环境变量 `NAROLINK_MACOS_SIGN_IDENTITY` 覆盖。未设置时使用 ad hoc 签名。

**Windows**（安装 MSVC 构建工具和 Inno Setup 6 后，在 Visual Studio Developer PowerShell 中执行）

```powershell
./desktop/scripts/package-windows.ps1
Push-Location relay
New-Item -ItemType Directory -Force dist
go build -o dist/naro-relay.exe .
Pop-Location
node tests/e2e.mjs desktop/dist/Naro.exe relay/dist/naro-relay.exe
```

Windows 脚本生成 `desktop/dist/Naro-<版本>-Windows-x86_64-Setup.exe` 安装向导，并保留更新用的 `Naro.exe`。

Rust 测试用 `cargo test --manifest-path desktop/Cargo.toml --locked`，Go 测试在 `relay/` 下运行 `go test ./...`。端到端测试用模拟 CLI 启动一个 Go 中继和两个独立的 Rust 实例，覆盖设备配对、请求隔离、原 ID 续聊、图片传输、模型切换、停止和操作确认。

### 标签自动发布

推送 `v0.0.3` 或 `v0.0.4-rc.1` 这样的版本标签，即可由 GitHub Actions 构建 macOS DMG、Windows 安装向导，创建对应的 GitHub Release，并向 GHCR 推送同版本的双架构中继镜像。测试版不覆盖 `latest`，也不会自动修改生产服务器。

完整产物列表、Secrets 配置、失败重试和服务器部署命令见[版本发布说明](docs/releases.md)。Windows 安装器尚未接入 Authenticode；macOS 公开发行建议配置 Developer ID 签名与公证。以下是仍可使用的手动更新签名流程。

### 发布桌面更新（手动）

1. 用同一产品版本构建各平台的最终安装包。公开发行的 macOS 包可使用 `NAROLINK_MACOS_SIGN_IDENTITY` 指定 Developer ID Application，并用 `NAROLINK_MACOS_NOTARY_PROFILE` 指定 `notarytool` 的钥匙串配置，打包脚本会完成公证并附上票据。
2. 用发布者保存在本机的 Ed25519 私钥为最终安装包生成更新清单。公钥在 `desktop/assets/update-key.txt`，私钥保存在仓库和中继之外。

   ```sh
   node desktop/scripts/sign-update.mjs 0.0.0 "$NAROLINK_UPDATE_KEY_FILE" desktop/dist/Naro-0.0.0-macOS-arm64.zip desktop/dist/Naro.exe
   ```

3. 将 `desktop/dist/naro-update-v1.json` 和参与签名的安装包上传到对应的 GitHub Release 草稿（例如 `v0.0.0`），保留文件名，再作为最新的正式版本发布。客户端通过 HTTPS 检查签名清单，并按平台下载和校验安装包。

## 网页 API

配对后，浏览器可调用以下接口。通过中继连接时，在路径前加 `/devices/{device_id}`。本机网页直接使用表中的路径。写请求需要同源 `Origin`。可用的 `provider` 为 `codex`、`claude` 和 `antigravity`。

历史消息和运行快照的 `local_files` 仅提供文件或文件夹的显示名 `name` 和类型标记 `directory`，不返回本机路径或文件内容。

| 方法和路径 | 用途 |
| --- | --- |
| `GET /api/sessions/{provider}` | 列出本机会话 |
| `GET /api/sessions/{provider}/{id}` | 读取会话元数据、历史消息和正在运行的任务 |
| `GET /api/models/{provider}` | 列出模型及其支持的思考强度和快速模式。加 `?settings=true` 可同时读取权限和协作模式 |
| `GET /api/usage` | 统计目标电脑记录的 Token 用量，返回最近 24 小时、7 天和 30 天的总量及分引擎结果 |
| `GET /api/git/status` | 查询指定 `cwd` 工作目录的 Git 仓库状态、分支列表、远端与最近提交 |
| `GET /api/git/diff` | 查询指定 `cwd` 下已暂存、未暂存、未跟踪文件或指定提交的文本 Diff |
| `POST /api/git/action` | 对指定 `cwd` 执行 Git 操作（`stage`、`unstage`、`discard`、`commit`、`checkout`、`create_branch`、`fetch`、`pull`、`push`）并返回最新状态 |
| `GET /api/quotas/{provider}` | 读取目标电脑上 CLI 登录账号的剩余额度和重置信息 |
| `POST /api/quotas/codex/reset` | 使用一次 Codex 额度重置机会。请求提供 `idempotency_key`（UUID），同一次重试须沿用原值 |
| `GET /api/activity` | 列出运行中和近期完成的任务 |
| `GET /api/runs` | 列出正在运行的任务 |
| `POST /api/runs` | 开始任务，返回包含任务 ID 的摘要。请求提供 `provider`、`cwd` 和 `prompt`，可选 `session_id`、`project_id`、`images` 和模型设置 |
| `GET /api/runs/{id}` | 读取回复快照、运行状态、待审批操作、待回答问题和后续消息的发送状态 |
| `POST /api/runs/{id}/messages` | 发送后续消息。请求提供 `mode`（`queue` 或 `steer`）、`prompt` 和可选的 `images`。队列消息可通过 `options` 指定下一轮的模型设置 |
| `POST /api/runs/{id}/messages/{message_id}/steer` | 将排队消息送入当前轮 |
| `POST /api/runs/{id}/messages/{message_id}/withdraw` | 从队列撤回待发送的消息，返回 `prompt` 和 Base64 编码的 PNG `images`。重新上传时可用 `display_name` 保留原文件名 |
| `GET /api/runs/{id}/images/{index}` | 获取近期任务的规范化 PNG |
| `GET /api/previews/{key}` | 获取消息中提供的图片预览 |
| `GET /api/file-previews/{key}` | 读取回复链接指向的工作目录内文本文件，返回原文和可用的 Markdown 预览 |
| `POST /api/runs/{id}/stop` | 停止任务 |
| `POST /api/runs/{id}/approval` | 提交 `approval_id` 和布尔值 `allow` |
| `POST /api/runs/{id}/answer` | 提交 `question_id` 和 `answers`。后者以题目 ID 为键，值为选项或自定义文本组成的字符串数组 |

`images` 的每项包含 `name` 和 Base64 编码的 `data`。模型设置包括 `model`、`reasoning_effort`、`fast_mode`、`permission_mode`、`approval_policy` 和 Codex 的 `collaboration_mode`（`default` 或 `plan`）。Codex 的 `permission_mode` 支持 `request-approval`、`approve-for-me`、`full-access` 和 `custom`。所选预设决定审批策略。旧版请求仍可传入沙盒模式和 `approval_policy`。

## 许可证

Naro 源码采用 [MIT 许可证](LICENSE)。随附的 Noto Sans CJK SC 字体采用 [SIL Open Font License 1.1](desktop/assets/OFL.txt)。
