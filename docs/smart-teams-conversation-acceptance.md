# Naro 普通会话按需帮手：当前验收

## 交付规则（2026-12-01 用户最新确认）

**智能团队是新功能，不兼容旧团队。** 旧入口、旧编排、旧模板、旧任务图、旧角色映射、迁移与兼容 API 均已删除，不再维护相应测试。保留历史事实文档不代表支持旧功能。用户磁盘上的原生会话、数据库、设置未删除。

本次没有 reset/clean/stash、提交、推送、覆盖安装或生产部署。当前源码、debug 构建、QA 模拟器构建与已安装/线上版本仍需区分。

## 1. 本轮删除

- Rust `desktop/src/teams.rs`、`desktop/src/teams/` 的调度、动态任务图、角色/策略、固定审查/返修/汇总、模板及版本迁移全部删除。
- 桌面 `desktop/src/desktop/teams*`、`desktop/src/desktop/ui/teams*` 及状态、入口、侧栏、旧 API 与旧测试删除。
- Web 历史团队、模板导入、任务图、审查/返修、旧 actions、迁移及旧合同测试删除；保留 `smart-teams.js/css` 作为产品静态资源文件名，内容只有当前会话帮手。
- iOS `Naro/Teams/`、`SmartTeamsUITests.swift`、旧类型测试及旧 mixed fixture 脚本删除。新 fixture 仅服务当前帮手。
- 旧 `/api/teams`、`/api/team-templates`、`/api/team-capabilities` 均不注册路由，没有别名、fallback 或迁移入口。
- 旧宿主协议脚本及旧真实团队验收脚本删除；不再跑“旧团队兼容通过”来替代新功能验证。

## 2. 独立保留的新帮手基础

- `desktop/src/collaboration/{model,runtime,snapshot,tests}.rs`：Profile、Authorization、Helper、Attempt、独立版本差异/验证DTO、快照、幂等、预算、取消、重启核对与安全下一轮结果回收。
- `collaboration/snapshot/tests.rs`：脏工作副本/暂存/未跟踪保护、敏感/二进制/符号链接/大文件边界、已删除工作文件的暂存材料、不可变快照覆盖拒绝。保留安全覆盖，不依赖旧 Team fixture。
- `engine::helper_capability/helper_permission_choices/helper_permission_options/require_helper_materials`：实际原生目录、权限语义与真实材料隔离。
- `Service::start_collaboration_helper/acquire_helper_workspace/release_helper_workspace`：唯一当前帮手启动路径和工作区协调；旧 `start_team` 删除。
- 桌面 `collaboration/{api,options}.rs`：仅提取新功能用到的目录/权限/版本diff DTO与本机配对API，不保留 TeamRun/Template/任务图。
- iOS `ConversationHelperEvidenceViews.swift` 等当前帮手类型/证据视图：只保留新功能实际用到的公开回复、目录、运行选项与diff。
- 当前目录接口为 `/api/helper-options-capabilities`；不再依赖旧团队接口。配置偏好依旧与授权分离。

当前主路径和安全规则详见[产品说明](smart-teams.md)、[工具/API契约](smart-teams-conversation-contract.md)、[设置契约](smart-teams-member-options.md)。

## 3. 删除后的验证

| 层次 | 命令/方式 | 当前结果 |
|---|---|---|
| Rust完整回归 | `cargo test --manifest-path desktop/Cargo.toml` | 最终 **221 passed / 0 failed**；`/tmp/naro-helper-only-rust-final.log`。数量较此前减少来自删除旧工作流测试，未弱化当前帮手权限断言 |
| Rust构建 | `cargo build --manifest-path desktop/Cargo.toml` | 最终通过，`/tmp/naro-helper-only-final-build.log`，包含最终 Web 资源；两条原有未用代码warning保留 |
| 实际Rust宿主+原生协议mock+实际Rust MCP桥 | `node tests/conversation-helpers-e2e.mjs desktop/target/debug/narolink` | **18/18通过**，报告 最终构建报告 `.../T/naro-conversation-helpers-mock-5sQHVm/report.json`，日志 `/tmp/naro-helper-only-final-host.log`。新增断言全部旧路由404，新选项目录正常且无strategy/role/template字段 |
| 普通会话+relay | `node tests/e2e.mjs desktop/target/debug/narolink relay/dist/naro-relay` | 完整通过；日志 `/tmp/naro-helper-only-ordinary.log` |
| 桌面提取API/状态/egui | `cargo test ... desktop::` | 删除后 **95 passed / 0 failed**，包含新增的提取API安全/重试/证据测试；不引用删除前122项作为当前结果 |
| Web当前帮手 | `web/tests/collaboration-e2e.mjs` | 删除后Chrome/WebKit×320/390/1280全部通过；普通native UI/loading两浏览器×402/1280、原生子代理活动两浏览器×390/1280通过。fixture遇旧接口请求立即失败，不提供旧路由；截图 `/private/tmp/naro-web-helpers-only-chrome.png` 已目视核对 |
| iOS构建/类型 | generic Simulator / unsigned generic iOS device；当前帮手类型+scroll state+stream buffer+model cache | 删除后最终两目标构建与4项Swift测试通过；日志 `ios/build/conversation-helpers/no-legacy-{simulator,device}-final.log`；没有物理真机安装 |
| iOS当前帮手UI | `node ios/tests/run-conversation-helpers.mjs 'platform=iOS Simulator,id=A2C7FF2E-0022-4BDD-A8A6-8502C98D0F8D'` | 删除后独立当前帮手fixture **6/6通过、0失败、0跳过**；`ios/build/conversation-helpers/no-legacy-ui-tests.log`。UI通过后仅改两处默认审批文案并重新双目标构建，没有再次UI重跑 |

新18项宿主覆盖：旧路由缺失、保存偏好不派工、普通消息零额外调用、授权不强制派工、真实桥接start/wait、跨引擎运行选项、幂等/work_key去重、原帮手续接、累计预算、问题与单次审批分离、过期请求、写入租约与下一轮交接、停止/迟到/重启核对、本机工具安全通道。mock不冒充厂商实际推理。

## 4. 此前真实CLI证据（本轮未新增付费推理）

删除旧功能之前，当前帮手的真实双向小材料验证已通过；本轮只是拆除旧模块与提取基础，**没有重复消费账号额度**，不将旧结果冒称本轮重新实测：

- Claude → Codex：主session `c07a43c4-d97e-476b-8098-53eb2b0a1790`；独立帮手session `01a22f8a-bb0f-7121-8c1e-362ab0668210`；launch_count=1、delivery=tool_result；回报gpt-6.2-sol/source=codex.thread.open.model。报告 `.../T/naro-conversation-helpers-real-GkoB7Z/report.json`。
- Codex → Claude：主session `01a22f90-08a6-7ed2-bd5b-c77d56e78e1c`；独立帮手session `1727c1c2-d4be-4b57-b5d2-c3c571ac9a70`；launch_count=1、delivery=tool_result；回报claude-opus-5-5/source=claude.assistant.message.model。报告 `.../T/naro-conversation-helpers-real-OwNm9K/report.json`。

两次实际调用Naro工具后，原主会话收到“参考总数42、未运行测试”。不代表大工程效果或整体自动验收。

Claude Code2.1.325、Codex0.169.0的临时MCP接入、同原生ID恢复、撤销后工具不可用、Codex两种审批回调亦在此前无厂商推理探针通过。Codex生产路径使用临时MCP，不持久化dynamicTools；只允许五个受宿主约束的Naro操作，不改变Shell/文件/网络或帮手原生权限。

## 5. 平台与未验边界

- macOS实际窗口此前启动成功；accessibility/screenCapture/postEvents均false，当前仍未修改系统权限。egui控件测试不冒充真实窗口点击/截图。
- 原生iOS仅专用QA模拟器UI与unsigned真机目标编译，不覆盖用户手机或普通模拟器应用。
- 未验证Windows/Linux新构建或生产HTTPS新功能完整链；材料隔离仍实际不支持时拒绝。
- Antigravity调用方和材料只读未支持，明确说明，不为展示而强制调用。
- 停止不回滚副作用，重启不能接管旧进程，不承诺任意外部副作用exactly-once。
- 历史部署/验收文档保留为事实存档，已显著标明旧代码/命令不可作为当前入口；当前功能不再维护旧团队兼容。
