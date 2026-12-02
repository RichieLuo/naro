# Naro 会话帮手：线上与 Mac 更新（2026-12-01）

用户授权更新线上服务与 Mac 应用，明确手机暂不更新。本次未提交、推送或修改iOS安装。

## 版本与冻结构建

- 发布标识：`0.0.2-conversation-helpers-20261201124440`。
- Naro.app：版本0.0.2，build `20261201124440`，bundle `chat.bato.narolink`。
- 当前普通会话帮手为唯一团队实现；没有旧团队兼容入口或API。
- 冻结源码与全部日志：`~/Library/Application Support/narolink/releases/0.0.2-conversation-helpers-20261201124440.oj8cxtc4/`。
- `source.sha256.json`记录147个构建输入，`web.sha256`记录15个Web资源；运行时源码与工作区核对一致，仅安装脚本为本次部署追加账户恢复/安全核验修正，已单独保存，不影响已编译应用与资源。
- 冻结源码Rust **221/221通过**，Go race测试与vet通过；macOS release arm64和Linux amd64 relay构建通过。
- 签名版release帮手验收 **18/18通过**：实际Rust MCP桥+原生协议mock，不调用厂商推理。报告 `.../T/naro-conversation-helpers-mock-jLWgBC/report.json`。

## 线上：已更新并验证

- 地址：<https://relay.naro.chat>。
- 新镜像：`narolink-relay:0.0.2-conversation-helpers-20261201124440`。
- 镜像ID：`sha256:cfbfb855d1470762b2c09308735277d3f4b0d3db3b145d7888248cdf1e6e66d7`。
- 旧镜像保留：`narolink-relay:0.0.2-smart-teams-20261201045414`。
- 备份：`/opt/narolink/.backups/0.0.2-conversation-helpers-20261201124440/`，原Compose配置+一致性pg_dump（0600）。数据库容器与卷未重建或删除。
- 原Compose项目narolink、域名、账号秘密、监控、网络和Nginx配置保持。新容器仍为非root65532:65532、只读根、cap-drop ALL、no-new-privileges、loopback7319/7320。
- 独立候选容器先验证健康、监控及15项资源hash，再只重建relay服务；成功后公网再次核验15项hash与healthz。
- `naro_relay_up 1`，PostgreSQL持续healthy，Mac WSS重连正常、设备ID保持。未登录公开页面只验证登录页与资源，不冒称配对账号真实操作全链路。
- 系统Chrome打开生产登录页，HTTP200、page_errors=[]、failed_requests=[]；截图`production-web.png`已Read目视确认，未注入用户账户Cookie。

### 上线中遇到的非产品问题

- 默认SSH无已加载身份拒绝；改用本机已有部署key后成功，不修改SSH授权。
- openrsync上传后目标目录为空，脚本不存在；确认生产镜像未改变后改scp逐文件上传、远端SHA256校验，再执行预检和切换。初次日志保留，不记为已部署。
- Playwright默认新版本headless shell未安装；改已安装Google Chrome，不下载或升级浏览器。生产页有持续请求，networkidle超时；改DOM可见＋资源响应＋错误收集＋截图验证通过。

## Mac：已安装，等待当前对话空闲后重启

- `/Applications/Naro.app`已替换为签名版新release，签名及安装文件hash与已验stage相同。
- 沿用Apple Development签名及原TeamIdentifier `XK7Z6R5Z2R`，codesign --verify --deep --strict通过。此本机开发签名不等于Developer ID公证发布。
- 旧应用备份：`~/Library/Application Support/narolink/backups/Naro-before-0.0.2-conversation-helpers-20261201124440.app`。
- stage私有`state-backup/`保存配对key、账户、客户端身份、偏好及SQLite一致性备份，不公开其内容。
- 签名stage隔离启动通过：14个桌面资源hash，新`/api/collaborations`与`/api/helper-profiles`可用，旧`/api/teams`、模板和旧能力接口404。
- 当前正式进程PID54508托管本对话，未强停。launchd任务`chat.bato.narolink.upgrade.0.0.2-conversation-helpers-20261201124440`等待全部宿主任务结束、连续空闲后正常quit并打开新版。
- 安装脚本以已保存账户恢复连接，不再给新进程注入旧共享relay token；本机HTTP绕过代理。重启后自动核验配对key、账户内容、设备ID、中继连接、资源hash及已删除路由404。
- 本记录写入状态为 **installed_waiting_for_idle**，不是“正式旧进程已退出/新版已运行”。最终以stage的`installation-status.json`是否为`restarted_verified`及`restart.log`为准。

线上静态Web已经更新；这条对话结束并完成Mac安全重启后，正式宿主才切换到新帮手API。在此之前旧宿主响应与新线上资源可能暂时不匹配，不应据线上资源已新推断宿主已重启。

## 手机

**未更新。** 未构建、安装、启动或改动用户iPhone/模拟器应用。原配对与账户保持。

## 回退边界

线上脚本在切换后验证失败会恢复原Compose与镜像，旧镜像/配置/数据库dump保留。Mac原app与状态备份保留；未自动回滚或清用户数据。停止/重启不承诺撤销已经发生的文件或外部副作用。
