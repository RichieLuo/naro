# Naro 智能团队历史安装与线上部署（v1，2026-12-01）

> 本文只记录此前 v1 安装部署。随后 v2 和当前 v3 普通会话按需帮手的源码变更 **没有自动覆盖安装、推送或生产部署**；不要以本文的安装/线上结果推断当前源码已在运行。当前设计见 [智能团队](smart-teams.md)，新功能契约见 [v3](smart-teams-conversation-contract.md)。

用户明确要求三端安装部署，按当前未提交工作区构建，未提交或推送。已有 Naro 任务和用户数据保留。

## Web / 中继：已上线并验证

- 地址：<https://relay.naro.chat>
- 现有服务器/Compose项目、域名、数据库卷、账户秘密、监控及Nginx保持原配置。
- 镜像：`narolink-relay:0.0.2-smart-teams-20261201045414`，linux/amd64，非root、只读根、cap-drop/no-new-privileges保持。
- 旧镜像：`narolink-relay:0.0.2-20261130-upload-window`。
- 线上备份：`/opt/narolink/.backups/0.0.2-smart-teams-20261201045414/`，含compose.yml及一致性pg_dump（0600）。未删除数据库或旧镜像。
- 独立候选容器先验证健康、指标及15个资源SHA-256，再仅切换relay；生产HTTPS和本机公网请求均复核15个资源、healthz、metrics。
- 真实Chromium访问新Web，smart-teams.js/css均200、page_errors=[]、failed_requests=[]；已打开系统浏览器。
- 启动切换窗口出现一次短暂502，后续自动重试健康成功；不是隐藏的持续错误。

上线前预检首次发现缺少relay静态白名单中的smart-teams.js/css，返回404，生产未切换。已补白名单与`relay/smart_teams_assets_test.go`后重新构建；`go test -race ./...`、`go vet ./...`通过。另修`oauth_test.go`中3个忽略HTTP错误再访问Body的测试写法，未改变OAuth业务。

## macOS：已安装，等待当前对话空闲后重启

- `/Applications/Naro.app` 已替换为当前release构建并沿用原Apple Development签名/team；codesign --verify --deep --strict通过。
- bundle identifier：`chat.bato.narolink`；版本0.0.2，build `20261201045141`，标识smart-teams-v1。
- 旧应用备份：`~/Library/Application Support/narolink/backups/Naro-before-0.0.2-smart-teams-20261201045414.app`。
- 安装暂存与完整日志：`~/Library/Application Support/narolink/releases/0.0.2-smart-teams-20261201045140.M995n0/`。
- 安装后二进制与签名stage SHA-256相同；签名会改变Mach-O，故不以未签release二进制hash当安装hash。
- 实际从`/Applications/Naro.app/Contents/MacOS/narolink`用隔离状态/随机端口启动，`/api/teams`、`/api/team-capabilities`及团队资源通过；该预检进程已结束，不污染正式状态。
- 当前对话仍由旧进程PID9798托管，不能中途强退。launchd已运行idle updater，等待现有任务空闲8秒后正常quit并打开新版，保留pairing.key，复核本机14个资源和已鉴权本地远程连接状态。
- 截至本记录写入：`installed_waiting_for_idle`，**尚未确认正式旧进程已退出/新版4318已启动**；以stage的`installation-status.json`及restart.log为准。未强杀旧进程。
- updater已适配当前账号协议：auth-result.css仅relay存在，桌面校验跳过该文件；公网设备access需账号，不再匿名断言online，改核对已鉴权本地WSS状态（不冒充远程浏览器已配对验证）。

## 原生 iOS：真机与模拟器均已安装并打开

- bundle：`chat.bato.naro.ios`，**1.0（19）**。
- 真实iPhone16Pro（系统显示设备名HUAWEI Mate70Pro），UDID `00008140-000819303E11801C`：覆盖安装并启动成功，PID37800。
- iPhone18Pro / iOS27.2模拟器，UDID `3C7E7C9F-B04D-4C5A-A6D6-F01F0D0F3EB2`：覆盖安装/启动成功，PID49731，已打开DeviceHub。
- 原证书、TeamIdentifier XK7Z6R5Z2R和profiles沿用；不更换bundle/team，不uninstall。数据容器路径由系统搬迁，但真机17项、sim42项完整偏好逐一一致，原配对恢复。
- 七个Teams文件均有编译产物。截图已读取确认正常原生界面，未用mock替代安装。
- 备份/签名/构建/安装/截图报告：`/private/tmp/naro-deploy-smart-teams-20261201044930.QgvgjC/installation-report.json`，旧v18真机和旧sim app位于该目录backups。
- 原开发profile主app **2026-12-05**、扩展 **2026-12-06**到期，需要正常重新签名，不是本次新增限制。

## 查看入口

- iPhone：右上「+」→「智能团队」，或会话侧栏中的「智能团队」。
- 桌面：空闲重启后「新建会话」→「智能团队」。
- Web：<https://relay.naro.chat/devices/9461b8f39498a30f7adc83867168538c/>，沿用用户自己的账号和设备配对；不要公开Cookie/令牌。正式桌面重启前可能仍由旧宿主服务响应，待升级完成才提供团队API。

此次只安装部署，未声称已经突破[验收记录](smart-teams-acceptance.md)中的真实CLI额度/地区限制，也未创建伪造团队供演示。
