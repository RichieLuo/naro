# Naro 智能团队入口的视觉调整（2026-12-01）

## 用户反馈与设计结论

用户指出“智能团队：允许使用帮手”缩成角落小标签，使值得强调的核心功能变得不起眼。问题是视觉层级和位置，不是概念解释不足。没有采用误解反馈后提出的改名、长说明或埋到附件工具栏方向。

三端改为输入区顶部完整功能栏：
- 图标＋明确的「智能团队」标题。
- 简短副标题「当前 AI 主导，按需协作」。
- 关闭时「启用协作」，开启时「协作设置」和克制的强调色/状态指示。
- 整行可点击，仍进入原有确认页，不自动授权、派工或另建主会话。
- 不单独挤小描边药丸，不把核心功能藏进次级工具栏，不增加角色/任务图/兼容层。

## 验证

- Web：58px全宽功能栏，Chrome/WebKit×320/390/1280通过；原授权、偏好、撤权/隐私用例保留，输入与发送区域不重叠、不横向溢出。
- 桌面：56px全宽功能栏，320/420/744宽度几何、整行点击及两态9项egui专项通过。
- iOS：56pt始终可见功能栏；QA模拟器2项聚焦UI最终通过，普通发送与本轮授权保持。初次两项因accessibility element暴露为Other而非Button失败，修正combine+button trait后2/2通过。
- 当前工作区另有并行attention源变更，正处于改动中，其编译错误未被覆盖或回滚。发布视觉调整使用上一已测试源码快照，仅追加本次视觉文件与composer调用顺序；隔离完整Rust223项通过，release签名版宿主18/18通过。

截图（已Read目视）：
- `/private/tmp/naro-smart-team-feature-chrome-390-off.png`
- `/private/tmp/naro-smart-team-feature-chrome-390-active.png`
- `/private/tmp/naro-smart-team-feature-chrome-1280-off.png`
- `ios/build/conversation-helpers/smart-teams-feature-bar.png`

## 版本与安装状态

- 视觉版Mac/Web：`0.0.2-smart-teams-ui-20261201134735`，私有stage `~/Library/Application Support/narolink/releases/0.0.2-smart-teams-ui-20261201134735.ovjl4thq/`。线上已部署，公网15项资源hash匹配，数据库/Compose备份保留。Mac已安装、签名校验通过，原app备份保留；当前对话仍在工作，因此重启状态为installed_waiting_for_idle（以stage实时installation-status.json为准），不是已在正式进程生效。
- 物理iPhone准备包：Naro1.0（23），bundle `chat.bato.naro.ios`，沿用Team `XK7Z6R5Z2R`，当前Profile覆盖目标iPhone，签名检查通过。
- 手机stage：`~/Library/Application Support/narolink/releases/ios-helpers-20261201133405.i2m7_biy/`，含冻结源码、原22版备份、原签名材料、最终构建和签名日志、安全安装脚本。
- iOS最终ConversationView源码sha256：`a4d02722e21de338630112bdfc2f76a1d2004ba14bff9746059e86c1ce62bc44`。
- 签名Naro二进制sha256：`6f15d503423d11ba73dd407e913a639c05bf937da5fddb0596191d64cdca5bda`。
- 当前目标iPhone16Pro（设备显示名HUAWEI Mate70Pro）连接为unavailable，CoreDevice4016，**尚未安装或启动23版**。没有改装到模拟器冒充真机，没有卸载旧应用。需手机连接这台Mac、解锁并允许原有信任连接后才可继续。
- 安装前先读取当前手机版本并备份偏好；覆盖安装后核验版本与偏好，再启动。结果不确定先查询版本，不盲目重复安装。现有开发profile主app2026-12-05、扩展2026-12-06到期，不等于永久签名。

本轮未提交或推送；不删除用户数据，不扩大CLI权限。手机不可连接时不宣称已安装。
