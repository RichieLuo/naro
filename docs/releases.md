# Naro 版本发布

GitHub Actions 工作流 [`release.yml`](../.github/workflows/release.yml) 在推送 `v` 开头的版本标签后，构建桌面安装包和中继镜像，并发布到 GitHub Release / GitHub Container Registry（GHCR）。不会登录、重启或修改生产中继服务器。

## 发布产物

以 `v0.0.3` 为例：

| 产物 | 用途 |
| --- | --- |
| `Naro-0.0.3-macOS-arm64.dmg` | Apple Silicon Mac 安装镜像，打开后将 `Naro.app` 拖入「应用程序」 |
| `Naro-0.0.3-macOS-x86_64.dmg` | Intel Mac 安装镜像 |
| `Naro-0.0.3-Windows-x86_64-Setup.exe` | Windows x64 安装向导，无需管理员权限，安装到当前用户的 `%LOCALAPPDATA%\Programs\Naro`，创建开始菜单快捷方式，可选桌面快捷方式，支持在系统设置中卸载 |
| `Naro-0.0.3-macOS-*.zip`、`Naro.exe` | 桌面应用内更新的配套文件，不是主要安装入口 |
| `SHA256SUMS` | 安装包和更新文件的 SHA-256 校验值 |
| `naro-update-v1.json` | 仅在正式版且配置了更新私钥时生成的 Ed25519 签名更新清单 |
| `ghcr.io/richieluo/narolink-relay:0.0.3` | 中继镜像，支持 `linux/amd64` 和 `linux/arm64` |

镜像名称自动从 GitHub 仓库名生成：`ghcr.io/<小写 owner>/<小写 repository>-relay`。在 fork 中不需要改工作流内的镜像地址。

Windows 安装器本身带 `-Setup.exe` 后缀；安装后的程序仍叫 `Naro.exe`，与桌面更新器约定一致。[`.cargo/config.toml`](../.cargo/config.toml) 为 Windows x64 静态链接 CRT 及相关原生依赖，安装后无需额外下载 Visual C++ Redistributable；CI 也会检查生成程序的直接 DLL 依赖。

## 首次配置 GitHub

1. 在仓库 **Settings → Actions → General** 允许工作流运行。若组织限制了可用 Actions，还需放行工作流引用的官方 Actions、Docker Actions、Rust 工具链和缓存 Action。
2. 发布使用 GitHub 自动提供的 `GITHUB_TOKEN`，工作流只在最终发布任务授予 `contents: write`、`packages: write`。**不需要配置 PAT、Docker Hub 密码或 SSH 私钥。** 如果组织禁止工作流写入 Release 或 Packages，需要先由管理员放开对应策略。
3. 第一次推送镜像后，在 GitHub 账号或组织的 **Packages → narolink-relay → Package settings** 中确认包已关联本仓库，并按需要将可见性改为 **Public**。GHCR 首次创建的包可能为私有；私有包在服务器拉取时需要有 `read:packages` 权限的凭证。
4. 如需桌面应用内自动更新，配置下述更新私钥。Apple Developer ID 签名和公证也见下文。

### 桌面自动更新签名

在 **Settings → Secrets and variables → Actions → Repository secrets** 添加：

| Secret | 内容 |
| --- | --- |
| `NARO_UPDATE_PRIVATE_KEY` | 完整的 PEM 格式 Ed25519 私钥文本，包含 BEGIN / END 行；不是文件路径，也不是 Base64 编码后的 PEM |

该私钥必须与 [`desktop/assets/update-key.txt`](../desktop/assets/update-key.txt) 中的公钥匹配。工作流复用 `desktop/scripts/sign-update.mjs` 进行匹配检查、SHA-256 计算和签名；密钥错误会让发布失败，不会绕过校验。不要把私钥提交到仓库。

未配置私钥时，仍发布安装包，但不会生成 `naro-update-v1.json`，使用者需要手动安装。测试版也不生成更新清单，当前桌面更新器只接受正式版。

### macOS Developer ID 签名与公证（可选）

不配置 Apple Secrets 也可以构建 DMG；此时应用使用 ad hoc 签名，**没有 Developer ID 信任或 Apple 公证**，分发给其他用户时可能受到 Gatekeeper 阻止。公开发行建议配置完整的签名与公证。

| Secret | 内容 |
| --- | --- |
| `MACOS_CERTIFICATE_BASE64` | 包含私钥的 **Developer ID Application** `.p12` 证书的 Base64 内容，可用 `base64 < DeveloperID.p12 \| pbcopy` 复制 |
| `MACOS_CERTIFICATE_PASSWORD` | 导出 `.p12` 时的密码；如果证书无密码可不填 |
| `MACOS_SIGNING_IDENTITY` | 完整签名身份，例如 `Developer ID Application: Example Name (TEAMID)` |
| `APPLE_ID` | 用于 Apple 公证的 Apple 账号 |
| `APPLE_APP_PASSWORD` | 该账号的 App 专用密码 |
| `APPLE_TEAM_ID` | Apple Developer Team ID |

证书和签名身份必须一起配置。三个 `APPLE_*` 值也必须一起配置。工作流导入临时钥匙串，打包时先签名 / 公证 `.app` 和更新 ZIP，再构建、签名 / 公证 DMG，并在任务结束时删除临时钥匙串和证书文件。

### Windows 安装器签名

当前使用 Inno Setup 生成完整安装器，但**未接入 Authenticode 代码签名**。首次下载运行可能看到 SmartScreen 的未知发布者提示。安装器的 Ed25519 更新签名和 `SHA256SUMS` 不等于 Windows 代码签名。若需要消除未知发布者提示，需要另外接入可信代码签名证书或签名服务。

## 推送标签发布

先将要发布的代码和工作流提交并推送，再为对应提交打标签：

```sh
# 示例版本号；每个发布使用新的版本号。
git tag -a v0.0.3 -m "Naro 0.0.3"
git push origin v0.0.3
```

版本号以标签为准。工作流只在 runner 的临时检出目录中同步修改 `desktop/Cargo.toml` 和 `desktop/Cargo.lock` 的应用版本，使界面、安装器、更新清单和镜像标签一致；**不会自动提交或回写仓库**，也不会升级依赖。

测试版示例：

```sh
git tag -a v0.0.4-rc.1 -m "Naro 0.0.4-rc.1"
git push origin v0.0.4-rc.1
```

规则：

- 接受 `vMAJOR.MINOR.PATCH` 和 `vMAJOR.MINOR.PATCH-prerelease`，例如 `v1.2.3-rc.1`。
- 不接受不带 `v` 的版本、前导零、`+build` 元数据等格式；`v` 开头但格式错误的标签会在校验阶段失败。
- 正式版创建普通 Release；比已发布正式版更新时才更新 GitHub 的 **Latest** 和镜像 `:latest`。补发旧版不会倒退 `latest`。
- 测试版创建 **Pre-release**，镜像只发布自己的版本标签，不修改稳定版 `latest`，不进入桌面正式更新通道。
- macOS 的 `Info.plist` 和 Windows 的数值版本资源使用不含 `-rc.1` 的数字部分；文件名、应用内部版本和 Release 保留完整测试版版本号。
- 已公开的同名 Release 不允许被覆盖；已发布内容要修正时使用新版本标签。正式版需要更新私钥匹配后才能包含可用的应用内更新清单。

### 构建与失败处理

1. 校验标签和版本脚本测试。
2. 在原生 macOS arm64、macOS Intel、Windows x64 runner 上运行 Rust 单元测试并打包。macOS 检查 DMG 的应用签名、版本、架构和 Applications 链接；Windows 静默安装、校验已安装程序及运行库依赖、启动本机服务确认可用，再静默卸载。
3. 在 Linux runner 运行 Go race 测试，构建双架构中继 OCI 镜像归档，此时不推送注册表。
4. 三个平台和中继都成功后，汇总文件、生成可选更新签名和校验值，创建 / 复用 Release **草稿**。
5. 上传安装包和更新文件；推送版本镜像；必要时推进 `latest`；最后公开 Release。

因此普通编译 / 测试失败不会生成公开 Release，也不会推送中继镜像。如果最终发布阶段失败，可能留下可重试的 Release 草稿或已推送镜像；在 Actions 页面使用 **Re-run failed jobs** 重试即可。GitHub Releases 与容器注册表之间没有跨服务事务，生产服务器也不会被自动更新。

不同版本可以并行构建，但最终发布被串行化，以免竞争 `latest`。GitHub concurrency 只保留一个 pending 任务；不要同时连续推送多个需要全部发布的标签，前一个发布结束后再推下一个，避免排队中的运行被后续运行替换。

## 部署中继镜像

服务器不需要 Rust、Go 或源码构建环境，只需 Docker Compose 和 [`relay/compose.release.yml`](../relay/compose.release.yml)。这份配置没有本地 `build`，内置 `postgres:16-alpine` 服务（数据卷 `naro-postgres-data`），`relay` 容器保留只读文件系统、非 root 用户、移除 capabilities 和默认 loopback 端口绑定。

以当前仓库的正式镜像为例：

```sh
# 在保存了 compose.release.yml 的目录执行。
export NARO_RELAY_IMAGE=ghcr.io/richieluo/narolink-relay:0.0.3
export NARO_PUBLIC_URL=https://naro.example.com
export NARO_PG_PASSWORD='替换为预先生成的 PostgreSQL 密码（openssl rand -hex 24）'
export NARO_SESSION_SECRET='替换为预先生成并妥善保存的随机签名密钥（openssl rand -hex 32）'
# 按需配置 Google / GitHub / Apple / X 的 NARO_OAUTH_* 环境变量
export NARO_OAUTH_GITHUB_CLIENT_ID='your-github-client-id'
export NARO_OAUTH_GITHUB_CLIENT_SECRET='your-github-client-secret'
docker compose -p naro -f compose.release.yml pull
docker compose -p naro -f compose.release.yml up -d --no-build
```

也可通过 `NARO_DATABASE_URL` 连接外部托管 PostgreSQL 实例。实际从仓库根目录执行时，将 `-f compose.release.yml` 改为 `-f relay/compose.release.yml`。也可将 `NARO_*` 变量放入服务器上受限访问的 `.env`，避免在每次部署时重新输入。已有 Compose 部署要保留原来的 `-p <项目名>`、域名、端口与数据库卷；不要直接用示例项目名创建第二套占用相同端口的容器。旧版 `NARO_RELAY_TOKEN` 已停用，不再需要配置。

生产环境建议固定具体版本，而不是 `latest`。升级 / 回滚时，将 `NARO_RELAY_IMAGE` 改为目标版本后重新 `pull` 和 `up -d --no-build`。反向代理和 WebSocket / SSE 设置仍参照主 README。

如果 GHCR 包不是公开的，需要先用有 `read:packages` 权限的凭证执行 `docker login ghcr.io`。这个凭证只保存在服务器，不需要添加到本工作流。

## 本地构建安装包

macOS（Rust、Xcode Command Line Tools）：

```sh
sh desktop/scripts/package-macos.sh
```

Windows（x64 MSVC Rust、Visual Studio Build Tools、[Inno Setup 6](https://jrsoftware.org/isinfo.php)；在 Developer PowerShell 中执行）：

```powershell
./desktop/scripts/package-windows.ps1
# 如果编译器不在默认位置：
# ./desktop/scripts/package-windows.ps1 -ISCCPath 'D:\Tools\Inno Setup 6\ISCC.exe'
```

安装包和桌面更新文件均输出到 `desktop/dist/`。本地直接打包使用 `Cargo.toml` 的版本；只有 GitHub 标签工作流会在临时目录中自动同步标签版本。

### iOS IPA

在本机使用 Xcode 和已配置的 `publish-ipa` 命令打包：

```sh
sh ios/scripts/package-ios.sh
# 也可指定构建号
sh ios/scripts/package-ios.sh 46
```

脚本生成无签名 IPA，保存到 `ios/build/packages/`，上传成功后打印 HTTPS 下载链接。上传失败时，可用 `publish-ipa naro /path/to/Naro.ipa` 重传本地文件。已发布的包在 [Naro IPA 下载目录](https://www.naro.chat/download/naro/)。
