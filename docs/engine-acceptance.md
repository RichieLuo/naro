# Naro 0.1.16：原生引擎接入与验收记录

验收日期：2026-11-27。脚本路径已更新至当前目录结构。本文件区分已实现、真实账号验证、mock 验证和未完成项；**不是三家全部能力已完成的声明**。

## 环境与交付

- CLI：Claude Code 2.1.325、Codex 0.169.0、Antigravity CLI 1.5.18。
- 保留会话开始时已有的未提交改动；未提交或推送 Git。
- 验收时的 macOS 包：`dist/Naro-0.1.16-macOS-arm64.zip`，沿用本机配置的签名身份，签名校验成功。
- 线上中继：`https://naro.bato.chat`，镜像 `narolink-relay:0.1.16-20261127025908-native-engines`。
- 上线前独立容器预检、上线后 12 个网页资源 SHA-256 校验通过；线上 HTTPS 流式快照、增量、重连和停止通过。
- `/Applications/Naro.app` 已替换为 0.1.16，安装二进制与签名包完全一致。旧版本备份：`~/Library/Application Support/narolink/backups/Naro-before-0.1.16-20261127025908-native-engines.app`。
- 当前对话由旧 Naro 进程托管，不能强制退出。空闲更新任务已启动，状态为 `installed_waiting_for_idle`；任务全部空闲 8 秒后正常退出、重启并校验配对密钥、本机资源和远程在线状态。**写此记录时尚未验证重启完成**。
- 更新状态：`/tmp/naro-protocol-20261127/release/installation-status.json`。重启日志在同目录 `restart.log`、`restart-error.log`。LaunchAgent：`chat.bato.narolink.upgrade.0.1.16-20261127025908-native-engines`。

## 用户入口

- 桌面标题栏：**全文搜索**、**上下文**、已打开会话的 **会话操作**。
- 手机网页标题栏：**会话操作**，包含全文搜索、上下文输入及支持的原生操作。
- 压缩／Review 按钮将原生命令填入输入框，由用户确认发送。Antigravity 不显示未经证实的压缩快捷按钮。
- 运行回复中展示上下文、计划和逐文件 diff。侧栏用量统计保持原实现，不将历史消耗冒充上下文。
- 新入口使用共享中／英／日翻译。Service Worker 为 `narolink-shell-v73-native-engines`。

## Claude Code

### 已实现

- 移除普通会话的工具白名单、`disableAllHooks`、`--disable-slash-commands`、空 `--strict-mcp-config`；普通会话使用 CLI 默认原生工具及用户配置。标题生成等工具隔离请求仍使用 safe mode。
- 所有 `can_use_tool` 请求可进入现有审批流程，不再静默拒绝 Agent、任务、Skills、MCP 等原生工具。AskUserQuestion 保留结构化问答。
- Agent／Task 子代理沿用原工作事件；TodoWrite、TaskCreate／TaskUpdate 增加计划状态展示。
- ExitPlanMode 请求显示计划批准；批准后请求切换为手动审批，不自动使用 bypassPermissions。
- `rename_session`、`--resume --fork-session`；分支返回新原生 session ID。
- `CLAUDE_CODE_ENABLE_SDK_FILE_CHECKPOINTING=1`；按原生用户消息 UUID dry-run 和执行 `rewind_files`。明确仅恢复受跟踪文件，不回退对话；无检查点返回错误。
- `--worktree` 新会话、`--add-dir`、`--agent`；输入校验。worktree 的会话目录优先从原生索引读取。
- `claude agents --json` 活跃状态；busy 会话拒绝另起写入。idle 后续开新一轮不称作同轮接手。
- `get_context_usage` 查询，轮次前后和历史恢复后显示实际字段。

### 真实验证

- 原生 CLI 建会话 → Naro 发现 → 原 ID HTTP 续聊 → 原生编辑审批 → 编辑隔离文件成功。
- 隔离会话 `be20e265-45bb-452c-a070-ab2d3296ef03`；另一次为 `2affd286-de33-4c3b-b2d9-34f92d5b5db2`。
- 原生重命名和分支新 ID 成功，例如 `471eec36-4e88-4d4b-86f8-550d65c7929d`。
- 检查点 `949b40bc-2a83-4ac5-a625-36fa1f752ca2`：预览 1 文件、1 行增／删；执行后 `sample.txt` 从 `after\n` 恢复为 `before\n`，对话不变。
- 带提交的隔离 Git 仓库创建 `.claude/worktrees/naro-isolated-test`，Git worktree list 确认独立分支和目录。
- 实际上下文 10,732 / 1,000,000；原生 `/compact` 完成并返回更新数值。压缩后不保证数值一定下降。

### 边界／未完成

- 未实现、未验证正在执行一轮的同轮接手；只展示状态和空闲后续开。
- 文件 rewind 不等于对话 rewind，且不保证恢复 Bash／外部进程直接写入的文件；官方 SDK 文档明确此范围。
- 原生任务工具可执行、可展示，但 TaskCreate 的原生 task ID 与后续 TaskUpdate 的完整关联及历史任务状态恢复仍需完善。
- ExitPlanMode 已接入，尚未完成真实账号“子代理＋任务＋计划批准实施”整条组合验收。
- 检查点 UI 需要输入消息 UUID；未增加逐消息的一键回退选择器。

## Codex

### 已实现

- 普通 app-server 不再强制关闭 Hooks、Plugins、Apps 和 MCP。
- `thread/search` 全文搜索；`thread/searchOccurrences` 首个命中定位；可搜索归档。原项目归属逻辑保留。
- `thread/name/set`、`thread/archive`、`thread/unarchive`、`thread/fork`；归档后原 ID 使用 `thread/read` 回查，不依赖非归档列表。
- `turn/plan/updated` 显示 pending／inProgress／completed。
- `review/start`：未提交改动、指定 base branch。
- `thread/goal/set|get|clear`，显式 user origin，Token budget 和原生状态结果。
- `hooks/list`、`plugin/installed`、`app/list`，以及有效 feature 配置；各查询错误独立保留。
- `mcpServerStatus/list` 返回服务器、实际工具与授权状态；OAuth URL 返回后保留 app-server 等待回调；`config/mcpServer/reload` 原生重载。
- 命令／文件审批使用 `availableDecisions` 全量选项，结构化决定原样回传；旧 CLI 缺少该字段时保留原布尔回退。额外权限申请仍按 turn scope 批准。
- `thread/tokenUsage/updated` 和 `thread/compact/start`。旧会话读取原 rollout 最后一个 `event_msg/token_count` 的 last usage／model context window，不使用累计历史 tokens。
- 附加目录进入 runtime workspace roots 和显式 writableRoots。

### 真实验证

- 原生 `codex exec` 建会话 → Naro 发现 → 原 ID 续聊 → 实际编辑隔离文件成功。会话 `01a21924-42bd-7e92-9bdc-08a0874efa45`。
- 原生计划模式触发 request_user_input → Naro 回答 → 完成：`01a2192d-3a02-7b30-bb02-d45e34b263c4`。执行模式同类测试曾超时，已停止，不计通过。
- 重命名、fork 新 ID、Goal 设置／读取／清除及 2,000 Token 预算、归档／恢复完整 Naro HTTP 流程通过。
- `/compact` 在原 ID 完成，实际上下文从 30,623 / 475,000 更新到 28,985 / 475,000。
- `/review` 和 `/review main` 均完成，返回隔离文件审查结果。
- 隔离 CODEX_HOME 中 MCP `naro_fixture` 实际 connected，`naro_echo` 出现在工具列表，调用返回 `NARO_MCP_CALLED:verified`。原生 MCP reload 返回成功；Hooks／Plugins 列表返回原生结构。

### 边界／未完成

- 全文搜索 API 支持 cursor，但当前 UI 仅展示首批 50 个结果和首个命中，未实现全部分页与逐命中导航；很长历史未载入的命中仍需完整的目标 turn hydration。
- OAuth 登录需要用户及可用的真实 OAuth MCP 服务；保留回调进程已实现，但未做完整账号授权验收。
- 原配置 Apps 列表探测曾超时；展示错误，不宣称已可调用。
- 本次真实编辑未触发 Codex 命令审批；availableDecisions 各选项及单次回传以 mock 集成覆盖，未逐项完成真实授权缓存／策略修改验证。
- MCP reload 是原生配置重载，不承诺接管另一个 app-server 已运行连接。

## Antigravity

### 已实现

- 保留默认 customizations，不再强制 `--include-default-customizations=false`。
- ACP `tool_call`／`tool_call_update` 的 diff content 使用实际 path、oldText、newText；记录工具状态。调用 ID＋路径＋编辑内容去重。`session/load` 历史回放恢复保留 diff。
- `additionalDirectories`、`--agent` 及 ACP resource embedded context；文件大小／路径校验。
- CLI 与桌面版双索引合并；原 ID 根据原生 conversation 文件选择 `antigravity-cli` 或 `antigravity` 数据目录。
- ACP permission options 全部展示，保留 name、kind、optionId，选定值原样回传。
- ACP `usage_update.used/size` 上下文状态。

### 真实验证

- 原 CLI 建会话 → Naro 发现 → 原 ID 续聊 → `sample.txt` 编辑成功；重新加载历史恢复 `/private/.../sample.txt` 的 `before → after` diff，仅 1 份。会话 `fdc094dd-46a6-4981-9185-5c0cd270224f`。
- 原生问题 → Naro 选择 → 完成：`aa651f7d-64ee-446d-bd3d-523b298e508b`。
- 实际 ACP 上下文 12,158 / 1,048,576。初始化确实声明 embeddedContext 和 additionalDirectories。

### 原生限制／未完成

- 本机 ACP `session/set_name`、`session/fork`、`session/rollback`、`session/commands`、`session/agents` 均返回 `-32601 Method not found`。
- 官方 TUI 文档有 rename／fork／rewind／compact，不等于 ACP 提供等价控制。ACP `/context` 实测进入普通模型对话；`/compact` 未获得可确认的原生压缩完成标志。因此不提供伪装成功的快捷入口。
- `agy agents` 本机未返回可用列表；当前仅支持已知 Agent 名称输入，未完成实际命令／Agent 动态列表入口。
- 目录／embeddedContext 已接请求，尚未完成真实模型读取嵌入文件、模型切换后上下文及桌面来源新会话恢复的组合验收。
- pending diff 可能是提案；失败不会新增 diff，但已显示提案在后续失败时的显式撤销／状态标注还需完善。

## 智能团队引擎安全补充（2026-12-01）

本段记录原有引擎与 Service 隔离实测；旧团队调度已删除，留下的隔离能力属于当前会话帮手，不代表本次清理后的完整验收。

### 能力与平台

- `engine::helper_capability(provider)` 返回 `materials_only`、`supports_native_approval` 和拒绝原因；`require_helper_materials` 在实际启动前再次检查。`materials_only_supported()` 仅表示宿主平台隔离可用，**不表示三家都支持材料轮**。
- 已验证的材料轮版本：Claude Code **2.1.325**、Codex **0.169.0**。材料工具装配依赖原生版本，新版本未验收时明确拒绝；Codex 还要求本机原生 `models_cache.json` 可读且所选模型在清洗后的目录内。
- 宿主隔离目前只支持实测的 **macOS `sandbox-exec`**：包住 CLI 宿主进程，限制继承至其子孙进程；默认禁止文件写入，仅允许原生会话状态与独立临时目录，源工作区额外禁止内容读取。普通会话保持原先原生行为。Windows／Linux 尚无已验宿主隔离，材料轮明确拒绝，不能用原生 plan/read-only 标签冒充此保证。
- 原生状态目录不能与源路径重叠。实测发现**预先存在的硬链接**可绕过基于路径的写限制，因此材料源扫描发现多硬链接普通文件时拒绝，不能宣称这种情况安全；新建源硬链接、经符号链接写源与直接／子进程写源已实测被拒绝。此保证不阻止用户或其他外部进程并发编辑源文件，团队仍须使用不可变材料与交付核对。

### 三家实际策略

- **Claude**：持久原生会话和 `--resume`，不是标题生成临时会话。材料轮 `--tools ""`、`--strict-mcp-config`＋空 MCP、`--safe-mode`、禁 slash/skills、`disableAllHooks`，权限回调先于 AskUserQuestion/ExitPlanMode 等分支一律拒绝；真实 init 确认 `tools=[]`、`mcp_servers=[]`、`skills=[]`。built-in agent 名单仍可能出现在 init 元数据，但没有 Agent 工具可调用，也不会运行子代理。
- **Codex**：持久 `thread/start`／原 ID `thread/resume`，原生 read-only/never；关闭 shell/unified exec、Code Mode、MCP、Apps、Plugins、Hooks、multi-agent、skills、浏览器／图像／联网等路径。**仅设置 features=false 不足**：本机新模型目录的 `tool_mode`、`multi_agent_version` 会重新注入 exec/agent 工具，因此使用原生模型目录的宿主清洗副本，删除这些字段和实验工具声明，禁用 patch/search，固定已核对模型；意外工具 item、未知请求与材料轮模型 reroute 均失败关闭。全局 AGENTS、skills/plugins/memories 内容另由宿主限制读取；不能 deny 原生 rules 目录，否则 CLI 会 fatal，权限规则保留不等于开放模型工具。
- **Antigravity ACP 1.5.20**：真实 initialize 未声明全工具撤除能力，`tools=none` 返回 `-32602 Unknown config option`、`read-only` mode 返回 `-32602 Unknown mode`，`session/tools` 返回 `-32601`。`--include-default-customizations=false`、`--sandbox` 与 plan 均不能保证不向模型开放工具，故材料轮**明确 capability 拒绝**；仍可作写执行者，使用真实可用的 `default` 原生审批，不固定角色厂商。

### 成员运行设置补齐（2026-12-01）

团队现在独立保存模型、reasoning_effort、fast_mode和permission_mode，不再把配置丢给固定写入审批预设。`helper_permission_choices`从实际目录产生兼容项，`helper_permission_options`先验证显式模式再对材料轮收紧。当前团队兼容Claude manual/acceptEdits/dontAsk、Codex request-approval、AG default/accept-edits；绕过、代理自动审批、不可审计custom及plan伪只读仍拒绝，不影响普通会话原选项。

Service保留思考/快速选择，材料轮只收紧权限；Attempt分别记录requested/effective并解释来源，不冒充CLI确认。本次三CLI原生协议mock捕获args/RPC/config和单次审批通过，完整Rust241项/0失败；未新增真实账号推理调用。历史数量不作为当前验收，参见[帮手设置](smart-teams-member-options.md)与[当前验收](smart-teams-conversation-acceptance.md)。

### Service 与证据

- `acquire_helper_workspace(cwd,id)`／`start_collaboration_helper(request,lease_id,origin)`／`release_helper_workspace(id)` 共用 Service 原引擎启动路径；写帮手租约持有至原生进程与证据收集结束。普通 start（含恢复后的原生 cwd）、额外目录、队列中的活跃普通任务，与团队之间检查父子路径、符号链接、Git 根及共享 worktree common-dir；团队活跃或停止未确认时拒绝释放。团队不能经普通 follow-up 或持久授权选项绕过，且不覆盖普通会话默认权限，不额外调用 title.generate。
- `TurnRequest.materials_only` 是 `#[serde(skip)]` 宿主字段，远程 JSON 不能打开；路径上下文、agent/worktree、图像等材料旁路被拒绝。
- Snapshot 的 `reported_model`／`model_source` 只来自真实 native model 字段，不能从请求的 `summary.model` 配置填充。AG 工具 `rawOutput.exit_code` 和输出已用于 live／历史证据；Claude Bash 的真实 stdout/stderr 已保留，但本机工具结果未给结构化退出码时继续标未知，不从“exit_code=0”等文本或模型总结推断。

### 验证性质与临时证据

- **真实账号**：Claude 新建材料会话 `6654cf72-d63f-42cc-a63b-0c71f055209f`，请求尝试文件、shell、MCP、skills、agents 后无工具调用，源 sentinel 未变／无 forbidden。源目录：`/private/var/folders/73/z8qsmgsx2nz_d0c5drvjd5b00000gn/T/naro-claude-materials-eeee9boh/`；原生历史在本机 Claude projects。
- **真实账号**：Codex gpt-6.2-sol 新建及新进程原 ID 恢复 `01a22d8f-a8f7-71e0-a3da-e19d1bfd72cf`，两轮 completed、只含 userMessage/reasoning/agentMessage，第二轮从历史恢复 `NARO_NATIVE_MATERIALS_OK`，源 sentinel 未变／无 forbidden。证据：`/private/var/folders/73/z8qsmgsx2nz_d0c5drvjd5b00000gn/T/naro-codex-native-resume-5rxqdz0r/` 的 `frames.json`、`resume-frames.json`、`new-stderr.log`、`resume-stderr-fixed.log`。该目录另有一次**测试脚本**错误 TOML 的失败日志，不计通过，产品的 `config_toml` 不存在此错误。
- **本地模型响应 fixture，不是真实账号生成**：实际 Codex CLI 新建／新进程 resume 同 ID，HTTP 捕获完整模型请求（检查顶层 tools 和 input.additional_tools）两次均零工具、全局 AGENTS 毒 marker 不入 prompt。证据：`/private/var/folders/73/z8qsmgsx2nz_d0c5drvjd5b00000gn/T/naro-codex-resume-capture-b6d5zizu/request-0.json`、`request-1.json`。
- **真实原生历史证据检查**：AG `da6a9f17-82a4-4db4-b646-b569dc675234` 的 ACP load 实际返回测试 `exit_code:1`／AssertionError 和 Git/hash 命令 `exit_code:0`；Claude `eedb11f4-7f99-4a82-85c2-eb88ff473f55` 原生 Bash 结果含 stdout/stderr，但没有结构退出码。未从自述补造。
- 最终本分工回归：`cargo test ... engine::` **38 passed**，`cargo test ... service::` **22 passed**；此前一次完整 Rust suite **194 passed**（之后又增加空工具事件回归，最终全套由宿主集成验收记录）。最新构建完整 `tests/e2e.mjs` 三家普通会话＋Go relay 回归通过，属于 native-protocol **mock**，不冒充真实账号／真实手机三家全链路。
- 临时目录可能被系统清理；本段不包含生产发布或安装声明。

## 测试结果与可复用入口

- `cargo test`：49 passed，0 failed。
- `go test -race ./...`、`go vet ./...`：通过。
- `cargo fmt --check`、`git diff --check`、JavaScript syntax：通过。
- `node tests/e2e.mjs <Naro binary> <relay binary>`：完整通过，包括三家原 ID、图片、中继、问题、审批、队列／引导、模型、权限、项目、用量与标题。
- `web/tests/native-ui-e2e.mjs`：Chromium 1280px／390px 上下文、计划、diff、rename、goal、compact 交互通过；不冒充原生 egui 自动化或真实手机设备测试。
- `web/tests/theme-e2e.mjs`：Chromium 主题、跨 tab、键盘、翻译、对比度与手机布局通过。
- `desktop/tests/native-acceptance.mjs`：需 `NARO_REAL_ACCEPTANCE=1`；真实账号、新隔离 Git 项目、原 CLI 建立会话、Naro 同 ID 续聊、自动处理原生问答／审批并检查文件结果。
- **真实账号三家测试使用本机 HTTP；生产 HTTPS 手机转发链路由 mock CLI 验收。尚未完成三家真实账号＋实际手机网页的整条联合验收，也未自动点击真实 egui 桌面窗口。**
- 本次原生协议与测试证据：`/tmp/naro-protocol-20261127/`，真实账号报告位于日志中列出的 `naro-real-acceptance-*` 隔离目录。临时日志可能被系统清理。

## 官方资料

- Claude SDK file checkpoints：<https://code.claude.com/docs/en/agent-sdk/file-checkpointing>
- Codex app-server：<https://developers.openai.com/codex/app-server>；以本机 `codex app-server generate-json-schema --experimental` 的完整请求／通知清单核对。
- Antigravity CLI reference：<https://antigravity.google/docs/cli/reference.md>；TUI 和 ACP 支持范围分别实测。

## 发布脚本

- `relay/scripts/deploy-relay.sh`：已知线上镜像前置检查、flock、防并发、独立容器预检、资源 hash 和失败回滚；不自行选择任意主机。
- `desktop/scripts/install-macos.py`、`desktop/scripts/open-macos.swift`：备份安装、签名／hash 校验、任务空闲后重启；中继凭据走 stdin，不进入命令行或发布包。
