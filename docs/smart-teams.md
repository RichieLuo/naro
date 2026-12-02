# Naro 智能团队

在普通会话中开启「智能团队」，让当前 AI 担任主控，在需要时自动并行或串行调用其他已配置的本机 CLI 成员（Claude Code、Codex、Antigravity），在同一轮对话内直接完成编码、调研、审查并交付结果。

## 核心体验

- **常驻团队阵容，一键开关**：在输入框上方简洁的「智能团队」栏中，配置一次成员后自动保存在本机；后续只需拨动右侧开关即可一键开启/关闭，默认作用于当前会话。
- **三家引擎全面参与**：Claude Code、Codex、Antigravity 均可作为主控或团队成员，支持按成员自由指定模型、思考强度、快速模式与原生权限模式（如自动接受编辑、自动审批、跳过权限检查等）。
- **真工具、同轮交付、支持并行**：
  - 成员直接在当前项目工作区使用原生工具干活，不再禁用工具或封锁源码读取。
  - 开启「仅分析 / 审查」时，采用对应 CLI 的原生只读/计划模式，成员仍可直接读文件、搜代码、看 diff。
  - 写入与只读任务均在同一轮内立即启动并最多支持 4 个成员并发执行，主 AI 可直接等待结果、跟进返修并最终汇总回复用户。
- **清爽透明的动态与审批**：会话内只在实际派发任务时展示简洁的成员卡片（成员名、模型、状态、Markdown 回复、文件改动 diff），需要审批或提问时直接在卡片内处理，成员子会话自动从侧栏去重。

## 架构与接口

- **宿主与工具桥接**：
  - [collaboration.rs](file:///Volumes/0/WorkSpace/naro-link/desktop/src/collaboration.rs)、[collaboration/model.rs](file:///Volumes/0/WorkSpace/naro-link/desktop/src/collaboration/model.rs)、[collaboration/runtime.rs](file:///Volumes/0/WorkSpace/naro-link/desktop/src/collaboration/runtime.rs)
  - [collaboration_bridge.rs](file:///Volumes/0/WorkSpace/naro-link/desktop/src/collaboration_bridge.rs)（按次注入临时 MCP stdio 服务，覆盖 Claude Code、Codex 与 Antigravity ACP）
  - 5 个精简工具：`naro_helper_status`、`naro_start_helper`（仅必填 `profile_id` 与 `goal`）、`naro_wait_helper`、`naro_message_helper`、`naro_stop_helper`
- **HTTP 接口**：
  - `POST /api/runs`（可选附带 `collaboration` 字段）
  - `GET /api/helper-profiles`、`POST /api/helper-profiles`、`DELETE /api/helper-profiles/{id}`（及 `POST /api/helper-profiles/{id}/delete`）
  - `GET /api/collaboration-capabilities`、`GET /api/helper-options-capabilities`
  - `GET /api/collaborations`、`POST /api/collaborations/{id}/actions`
- **三端界面**：
  - 桌面端：[desktop/src/desktop/collaboration.rs](file:///Volumes/0/WorkSpace/naro-link/desktop/src/desktop/collaboration.rs)、[desktop/src/desktop/ui/collaboration.rs](file:///Volumes/0/WorkSpace/naro-link/desktop/src/desktop/ui/collaboration.rs)
  - Web 端：[web/public/smart-teams.js](file:///Volumes/0/WorkSpace/naro-link/web/public/smart-teams.js)、[web/public/smart-teams.css](file:///Volumes/0/WorkSpace/naro-link/web/public/smart-teams.css)
  - iOS 端：[ConversationHelperAuthorizationView.swift](file:///Volumes/0/WorkSpace/naro-link/ios/Naro/Conversation/ConversationHelperAuthorizationView.swift)、[ConversationCollaborationView.swift](file:///Volumes/0/WorkSpace/naro-link/ios/Naro/Conversation/ConversationCollaborationView.swift)、[ConversationView.swift](file:///Volumes/0/WorkSpace/naro-link/ios/Naro/Conversation/ConversationView.swift)
