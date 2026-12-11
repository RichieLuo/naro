# Naro 智能团队 v1 实施与验收（2026-12-01）

## 当前工作区跨端回归（2026-12-10）

本节覆盖 HEAD `51d2ff1` 上的未提交工作区变更；以下历史 v1 记录不代表本次结果。协调方确认 iOS 6A/6B/6C、Android、Web 已交付并经 Master 代码审查；这项确认与本次自动化结果分别记录。本次没有提交、安装或部署。

协议巡检：当前宿主注册 `/api/orchestration/runs`、`teams`、`teams/bind`、`actions`；三客户端按当前宿主快照及绑定接口操作，发起团队首轮时携带 `orchestration.enabled` 与 `team_id`。宿主远程编排访问要求文件及 Git 访问授权；客户端通过访问代次阻止撤权后的旧响应，运行快照按 revision 合并。代码检查不替代所有网络竞态实测。`smart-teams-conversation-contract.md` 和下方历史入口描述的是先前帮手设计，与本次编排接口不一致，不应作为当前协议依据。

| 验证 | 本次结果 |
|---|---|
| `git diff --check` | 通过。 |
| `cargo test --locked --manifest-path desktop/Cargo.toml` | **失败：463 通过、5 失败、2 忽略**；日志 `/tmp/naro-accept-rust.log`。失败分别为活动行宽、模型组合框、设置中文搜索、侧栏图标布局，以及 Codex 授权工具数量断言（实际 11、期望 8）；未判断根因。 |
| `cargo test --locked --manifest-path desktop/Cargo.toml orchestration::` | **36 通过**，日志 `/tmp/naro-accept-orchestration.log`。 |
| `cargo build --locked --manifest-path desktop/Cargo.toml` | 通过，debug 构建；日志 `/tmp/naro-accept-build.log`。 |
| `node tests/conversation-references-e2e.mjs desktop/target/debug/narolink` | 通过普通与团队会话引用、可选 MCP 读取、队列及删除；日志 `/tmp/naro-accept-references.log`，使用测试夹具。 |
| `node tests/e2e.mjs desktop/target/debug/narolink /tmp/naro-accept-relay` | **失败**：`tests/e2e.mjs:605` 权限模式实际 `approve-for-me`，期望 `full-access`；在此处终止，后续场景未运行。当前源码重建 relay 后仍复现，日志 `/tmp/naro-accept-e2e-fresh.log`。 |
| Android `:app:testDebugUnitTest :app:assembleDebug :app:assembleDebugAndroidTest` | Android Studio 自带 JDK、`ANDROID_HOME=$HOME/Library/Android/sdk` 下通过，7 项单元测试；日志 `/tmp/naro-accept-android-jbr.log`。默认 Java 24 首次配置测试失败；本机 ADB 无在线设备，未执行仪器测试或真机验证。 |
| iOS generic Simulator / generic iOS unsigned build | 均通过，日志 `/tmp/naro-accept-ios.log`、`/tmp/naro-accept-ios-device.log`；独立 `swiftc -warnings-as-errors` 智能团队类型测试通过，日志 `/tmp/naro-accept-swift.log`。真机目标仅编译。 |
| iOS 模拟器团队 UI | `NARO_IOS_SMOKE_LOCAL=1 NARO_IOS_TEST_SUITE=NaroUITests/ConversationFlowUITests/testTeamMemberLocatesReusedTaskAndHandlesActions node ios/tests/run-smoke.mjs ...`：**1/1 通过**，包括任务定位、成员审批与 Worktree 操作；日志 `/tmp/naro-accept-ios-ui.log`。仅本地夹具，非物理设备。 |
| Web `web/tests/smart-teams-e2e.mjs` | 通过团队启动、接管、方案及成员审批、组织图、成员会话、Worktree 和任务定位；日志 `/tmp/naro-accept-web.log`，为浏览器合同夹具。 |
| Web `collaboration`、`attention`、`session-pinning`、`provider-logos` 回归 | 四个脚本均通过；覆盖 Chromium/WebKit 的协作及提醒、双引擎多语言置顶和 Chromium 品牌图标，日志 `/tmp/naro-accept-web-regression.log`。 |
| Relay `go test ./...` | 通过，日志 `/tmp/naro-accept-go.log`。 |
| `node tests/security-e2e.mjs desktop/target/debug/narolink /tmp/naro-accept-relay` | 当前源码重建 relay 后 **7/7 通过**，日志 `/tmp/naro-accept-security-fresh.log`。首次使用旧 `relay/dist/naro-relay` 时配对接口返回 404，不能将旧二进制结果视为当前源码失败。 |

本次测试覆盖源码和测试夹具，不代表真实 CLI 多成员全链路、物理 iPhone/Android、Windows、安装版或线上环境已验收。上述失败仍待定位修复和重跑，不能判定全端自动化回归通过。

> 历史验收记录：旧团队源码、入口、兼容 API 与测试已删除，文中旧命令不再是可用验收入口。保留事实记录不意味着支持旧功能；当前规则见[会话帮手](smart-teams.md)与[当前验收](smart-teams-conversation-acceptance.md)。

本记录明确区分实现、真实 CLI、实际 UI、mock 和构建。**尚未达到“桌面创建 → iOS 真实审批 → Web 最终成功”的整条完成标准**：桌面 UI 自动输入权限受阻；三引擎目录刷新恢复问题已修并真实确认原生续接，但最后重跑在 Antigravity 返修遇第三方额度耗尽，未到最终复审与汇总。下述成功项不能替代这些缺口。

## 1. 已实现与代码

- 宿主结构化计划校验、串行依赖、交付/审查/返修/补证/收尾、操作幂等、要求与成员版本、停止和重启待核对：`desktop/src/teams.rs`。
- 稳定对象与契约：`desktop/src/teams/model.rs`；真实工作副本、独立暂存材料、不可变快照：`desktop/src/teams/snapshot.rs`；自动化：`desktop/src/teams/tests.rs`。
- 复用原任务服务的工作区租约、原生会话/审批/取消：`desktop/src/service/workspace.rs`、`desktop/src/service.rs`；真实材料隔离：`desktop/src/engine/materials.rs` 及三家适配器。
- HTTP、隐私、静态资源：`desktop/src/web.rs`。
- egui：`desktop/src/desktop/teams/`、`desktop/src/desktop/ui/teams/`；版本 diff 复用已有只读快照查看器。
- Web：`web/public/smart-teams.js`、`smart-teams.css`，新建/侧栏挂钩 `app.js`。
- 原生 iOS：`ios/Naro/Teams/`（7个Swift文件）、ConnectedHome/SessionInventory/SessionSidebar的小范围接入。
- 不改普通会话默认引擎、模型或权限；不固定职责与品牌；每成员 UUID 与独立原生会话。首次配置不预选厂商/模型。

工作区已有及并行用户改动完整保留；未reset/clean/stash/自动回滚/提交/推送，未安装覆盖 `/Applications/Naro.app`。

## 2. 能力与权限边界

目标环境：Darwin 27.2.0、macOS；Claude Code 2.1.325、Codex 0.169.0、Antigravity 1.5.20；iOS27.2模拟器。

材料只读目前为macOS宿主沙箱+实际关闭工具。Claude/Codex可担任统筹、审查或只读执行；Antigravity ACP缺全工具撤除能力，只读职责明确能力拒绝，可作原生default审批写执行者。不是品牌阵容规则。未知平台/CLI版本和不安全路径/硬链接明确拒绝。工具与原生状态边界及独立真实验证见 [引擎补充](engine-acceptance.md#智能团队引擎安全补充2026-12-01)。

CLI所报模型字段带来源，不冒充独立证明服务端推理权重；没有回报和结构退出码标未知。AG结构rawOutput可得真实退出码；Claude本机Bash结果有stdout/stderr但未给结构退出码。模型自述单独来源。

首版全团队工作区租约含审查窗口，普通会话/其他团队冲突拒绝。外部编辑器不受控，基线/只读期间变化暂停；写窗口归属可能混合且交付显式标记。敏感/忽略/二进制/大文件边界与限额详见设计文档。

## 3. 状态、版本与恢复

- 模型只提出JSON，宿主校验结构、成员/权限、ID和DAG，不凭“完成”推进。
- 计划纠正2次、返修2轮、补证1次；15分钟执行、24小时审批等待、20秒停止确认期限，超限暂停。
- 不可变交付绑定任务/要求/尝试/快照；增量与任务累计双基线；审查绑定具体delivery_id，旧版不能覆盖新版。
- 原成员返修续原ID；替换新UUID和新会话，旧历史保留。
- 新要求不覆写旧验收/要求ID，首版保守重建任务图；在途先取消再核对。
- SQLite WAL/FULL及不可变快照持久化。重启非终态一律待核对，不盲目重放；不能接管重启前已运行原轮次。
- 停止区分stopping/stopped/stop_unconfirmed，失效旧审批，保留文件及外部副作用；停止不等于回滚。
- 两端请求操作UUID幂等，同ID异负载冲突，旧attempt/停止后迟到消息不激活。

## 4. 自动化、编译和回归

以下命令在项目根执行，路径和结果各自独立：

| 类别 | 命令/方式 | 结果与边界 |
|---|---|---|
| Rust全套逻辑/既有回归 | `cargo test --manifest-path desktop/Cargo.toml` | 最终197 passed / 0 failed（含隐私、版本目录及失败审查只重试审查不重放执行者回归）。包含既有并行流式/agents修改，不将全数称本功能新增。日志 `/tmp/naro-team-final-rust-tests.log` |
| macOS桌面编译 | `cargo build --manifest-path desktop/Cargo.toml` | 通过，debug二进制；不是签名发布包，日志 `/tmp/naro-team-final-build.log` |
| 完整宿主+mock native协议 | `node tests/smart-teams-host-e2e.mjs desktop/target/debug/narolink` | 15组通过；报告 `/var/folders/73/z8qsmgsx2nz_d0c5drvjd5b00000gn/T/naro-team-host-mock-cFDroa/report.json`。独立 `tests/smart-teams-mock-cli.mjs`，不是真实账号 |
| 普通会话/relay mock回归 | `node tests/e2e.mjs desktop/target/debug/narolink relay/dist/naro-relay` | 最终主线程最新构建后再跑通过（`/tmp/naro-team-final-ordinary-e2e.log`），三家历史/图片/模型/权限/问答/审批/队列/标题/中继；AG空tool新增回归曾失败，已修且未弱化断言 |
| Web团队合同UI | `PLAYWRIGHT_MODULE=/Users/richie/.npm/_npx/e41f203b7505f1fb/node_modules/playwright/index.mjs WEBKIT_EXECUTABLE=/Users/richie/Library/Caches/ms-playwright/webkit-2359/pw_run.sh node web/tests/smart-teams-e2e.mjs` | Chromium/WebKit×320/390/1280六组通过；模型目录失败/恢复/下架、成员、单次审批/问答/幂等/重启/停止/版本diff，属于合同mock |
| Web既有回归 | 同模块变量运行 `web/tests/{native-ui,agent-activity,loading,theme}-e2e.mjs` | Chromium/WebKit通过。native-ui旧textarea断言与用户已改目录选择器不符，更新测试点选真实选择器和/fs fixture，未回滚产品 |
| iOS模拟器编译 | `xcodebuild -project ios/Naro.xcodeproj -scheme Naro -destination 'generic/platform=iOS Simulator' -derivedDataPath ios/build/smart-teams CODE_SIGNING_ALLOWED=NO build` | BUILD SUCCEEDED；`ios/build/smart-teams-final-build.log` |
| iOS真机目标编译 | 同上 `-destination 'generic/platform=iOS' -derivedDataPath ios/build/smart-teams-device` | unsigned arm64 BUILD SUCCEEDED；`ios/build/smart-teams-device-final.log`，没有物理设备运行 |
| iOS类型/目录/幂等 | `swiftc` 独立测试 `ios/tests/smart-team-types.swift`；既有model-catalog-cache测试 | 通过（产物ios/build/smart-team-types-tests、smart-teams-model-cache-tests） |
| iOS合同UI | `node ios/tests/run-smart-teams.mjs 'platform=iOS Simulator,name=Naro Smart Teams QA,OS=27.2'` | 4流程有通过记录：前三项01-51-09，模板项01-54-36独立重跑。前轮问答身份条遮挡真实可点按钮已修；模板最终失败为虚拟列表屏外断言，改核对实际POST，未改业务伪造。不是“一次全绿运行” |
| 静态 | `git diff --check`、新JS `node --check`、所改Rust `rustfmt --check` | 最终全部通过，含全crate `cargo fmt --check`。不得因个别平台编译推出其他平台已验。 |

宿主mock覆盖：重复创建/交付、双端竞争及过期审批、客户端离线/重连、宿主重启未知窗口、停止/派发、模型不可用/登录失效/额度/异常退出、计划/循环/缺交付、返修/缺证上限、要求旧结论失效、替换身份、多执行者串行、同engine/model独立会话。Rust另覆盖真实dirty基线/暂存/未跟踪保留、敏感/符号链接/二进制/大文件、外部变化、只读工具旁路/沙箱与租约。

## 5. 真实CLI记录

真实脚本：`NARO_REAL_ACCEPTANCE=1 node desktop/tests/smart-teams-real.mjs`，按实际目录选模型、独立临时Git和状态。不是mock。每条root保存report.json、connection.json（含本机凭据，勿公开）、host.stderr.log、快照和SQLite；下文只给无凭据标识。临时目录可被系统清理。

### A. 跨引擎只读调查：通过

运行 `9ccfd1a5-5de3-4e6e-9a81-11830d0d88f5`，root `.../T/naro-smart-teams-real-DnNRZ9/`：

| 职责 | 引擎 / 选择模型 | 原生会话 | CLI回报来源 |
|---|---|---|---|
| 统筹 | Codex / gpt-6.2-sol | `01a22d89-e9ed-7e80-9d76-70af57473ca7` | codex.thread.open.model，回报相同 |
| 执行 | Claude / claude-opus-5-5 | `318a7778-b3c2-4b93-b16c-b888ae26b0e7` | claude.assistant.message.model，回报相同 |
| 审查 | Codex / gpt-6.2-sol | `01a22d8b-41e2-7ff0-b40b-284d03d607b2` | codex.thread.open.model，回报相同 |

计划→调查交付→独立pass→原统筹会话finalize，状态passed。交付 `a36ed648-a722-41b4-9ee8-2f537b4d97ed`，审查 `7f019c0d-89fd-4c3f-888e-35aa9ebfc675` 明确绑定该交付。基线/终态files哈希和index完全一致；无制造代码diff。

### B. 同引擎同模型三职责：真实通过，验收脚本错误单独保留

运行 `01f1f8f0-a9a4-4711-9f42-a03808b4fb92`，root `.../T/naro-smart-teams-real-BGAb8B/`。三人均 Claude / claude-opus-5-5，CLI回报相同且来源claude.assistant.message.model：统筹 `fdbf184f-e55b-4e50-b1c5-85fdc185d3f3`，执行 `a70016b8-ddec-4149-9dbb-7109765a6da5`，审查 `09daadd1-3093-429b-ad5c-4344ef73b3c9`，原生ID独立；只读调查完成passed。

原脚本错误地断言`git diff`为空，忽略夹具本就存在user unstaged内容，故原report保留FAIL_OR_BLOCKED。已修脚本比较真实dirty基线；同次原生结果另做独立不可变baseline/files/index复核，`baseline-recheck.json`全部通过，不修改原report、任务或审查记录。这是验收断言错误，不是产品修改了用户文件。

### C. 三CLI写入→退回→返修：部分通过，最终复审尚受阻

1. root `.../T/naro-smart-teams-real-DnNRZ9/`、运行 `4aeb3d9e-c298-4e54-9783-622ac25a6a57`：Claude/claude-opus-5-5统筹、Antigravity/gemini-4-neon执行、Codex/gpt-6.2-sol审查。真实首交付→needs_repair→AG原session `da6a9f17-82a4-4db4-b646-b569dc675234` 返修曾遇 `FAILED_PRECONDITION (code400): User location is not supported for the API use`。显式重试未换人/模型后产生新版修复，但旧构建原生output字段遗漏使审查正确insufficient_evidence，补证一次后waiting_user，未称通过。对应首交付 `44c833d6-ed7a-4f58-8eda-3609c8063e14`、返修 `3d14d479-8b04-4b49-b6e5-5480d3333275`，附*-latest.json保留后续证据。
2. root `.../T/naro-smart-teams-real-x8d18i/`、运行 `67e449bd-4e6a-4de4-834a-83db0657bcac`：同配置，新证据代码；AG初次执行再遇同地区错误，未产生交付，明确暂停。不能据此宣称Gemini流程可用。
3. **显式选择目录中另一模型，非产品静默替换**：命令加 `NARO_TEAM_ANTIGRAVITY_MODEL=claude-sonnet-5-5`，root `.../T/naro-smart-teams-real-WgUnhb/`、运行 `3005a0fa-6355-496e-8741-2956017c0150`。三个真实CLI都参与，AG中所选模型可自由改变：
   - 统筹 Claude/claude-opus-5-5，session `462979f1-59b9-4414-8692-0a2c64e7d92c`。
   - 执行 AG/claude-sonnet-5-5，session `04ebf369-80ec-401a-b9b5-54eb3ebdd49f`；CLI configOptions.currentValue回报相同，不称服务端权重证明。
   - 审查 Codex/gpt-6.2-sol，session `01a22d99-cc3e-7872-8e0b-7b761ea40f65`。
   - 首尝试 `6216a0fd-b306-430f-a6ba-31fb5ff6a38e`，交付 `832142e0-e4e3-444d-bf87-13f344d29e27`；真实native工具 exit_code=1 和AssertionError。
   - 独立needs_repair针对首版；原执行者返修尝试 `33460f28-e1b9-408b-beac-d10865c526cb`，新版 `17a113e5-e328-44b7-b4bf-b9d0652ebe34`，真实native工具exit_code=0、boundary checks passed；用户暂存/文件保持。
   - 复审resume时Codex原生cache被其他CLI刷新，所选gpt-6.2-sol不在新清洗目录，宿主明确拒绝，不静默换模型。已增加每原生会话原子版本目录，严格匹配回报模型；真实原review ID续接已确认历史task_id与needs_repair，无工具，native task_complete。诊断不是审查pass，此旧运行不算整体成功。

4. **修复后的最后一轮三CLI重跑**：root `.../T/naro-smart-teams-real-iiDF66/`，运行 `0be6e4a9-71a9-4ad3-8203-236488279ef4`。配置仍是Claude/claude-opus-5-5统筹、AG/claude-sonnet-5-5执行、Codex/gpt-6.2-sol审查；原生session分别 `7c76616a-f52c-46f6-aee3-dc15f703ee53`、`ec2aed92-1c88-4658-8095-afc9521fd988`、`01a22da4-0032-7af1-af3a-44ae2fbfbaf5`。计划尝试e47cc4d1...→首次执行61d17f84...→交付 `552ce478-0188-423c-bca8-96706a604a47`→审查 `ffbee4e1-a41d-4963-ae08-f4691c28e00a` needs_repair→**同AG原session**返修db23e49e...。该轮返修返回真实错误 `Third-party quota reached. Please switch to Gemini models or upgrade your subscription ... Resets in 108h55m52s`，未产生新版交付，宿主waiting_user，未自动换模型。继续需要额度恢复或用户显式选择另一实际可用模型并保留变更记录；本次不绕账号/地区限制、不伪造复审或汇总。

### D. 同模型开发+iOS真实审批：可解释暂停，不是最终通过

运行 `1c7faec7-bc46-4812-af9a-f28344a60ace`，DnNRZ9，三职责Claude/claude-opus-5-5独立session（统筹5bca83e9...、执行eedb11f4...、审查a2159498...）。真实修改low+1→low、两个交付、两次insufficient_evidence后waiting_user。旧构建缺真实工具输出/结构码，审查不采信模型自述，符合安全语义；已补原生stdout/stderr关联且无结构码仍unknown。

## 6. 三端实际UI

### egui桌面

独立进程 PID68220，状态 `/private/tmp/naro-desktop-teams-ui.G6xprf`，随机端口59347。无`--web-only`真实启动，WindowServer确认onscreen窗口1160×792、NSRunningApplication存活，日志无启动错误。**辅助功能、屏幕录制、PostEvent权限均false；System Events -1712超时。** 未修改系统权限、未自动点新建、无可信窗口截图。headless egui84测试不是实际桌面交互。用户指定的桌面起点尚未验收。

### 原生iOS27.2模拟器

真实UI处理D中同run一次Bash补证审批，`testExternalHostNativeTeamApproval` 32.168s passed，直接点`team.approval.allowOnce`，不是API代审批。pending `2b9e...` → 宿主 event `62459488-c356-49f6-9c04-38c9c41e665a`、at1796060946、成员57cb96fc... 单次user_response。其它早期审批为HTTP测试脚本自动单次批准，不能都称iOS。

Xcode结果 `ios/build/smart-teams-ui/Logs/Test/Test-Naro-2026.12.01_01-48-26-+0800.xcresult`，`ios/build/smart-teams-real-host.log` **TEST SUCCEEDED**；外层zsh脚本误用只读变量status导致wrapper exit1，不隐藏，但Xcode和宿主独立确认通过。截图附件 `ios/build/smart-team-real-attachments/manifest.json`，两张真实PNG。

没有物理iPhone运行。未证明生产HTTPS/账户中继+三个真实账号组合。

### Web浏览器

对同D运行在真实host56528实际展开2交付、对应2审查、增量/累计diff，reload恢复一致；团队mutation请求0、pageerror0。截图 `.local/smart-teams-ios-web{,-diff,-review}.png`。对C也实际查看真实交付及needs_repair。没有用mock替代真实记录，但最终waiting_user并非成功汇总。Chrome/WebKit合同矩阵属于另一层测试。

## 7. 未通过、受阻与继续条件

- **尚缺整条三端成功链**：桌面真实新建点击受macOS权限限制；需要用户手工从保留窗口创建，或明确授予所用终端/自动化进程相应系统权限后再验，当前未擅自授予。
- **三真实CLI最终复审/主汇总尚未验收**：AG Gemini地区错误；AG另一实际目录模型可到返修，Codex目录刷新恢复已修复并独立真实验证，但最终重跑AG原成员返修时第三方额度耗尽，复审/汇总未达。
- **平台**：Windows/Linux只读宿主能力无保证而拒绝；真机仅编译；没有生产发布/安装/推送。
- 部分验证材料有容量边界；不承诺任意外部副作用exactly-once，不承诺撤销停止前副作用。
- 已有/并行改动与测试初始失败分开：Web旧selector为既有UI变化引起测试过期；AG空tool是本次新增回归已修；iOS问答遮挡是本次真实UI问题已修；Codex userMessage误拦、rules deny fatal、工具输出漏带及catalog刷新均为本次验证发现，保留原失败日志。

## 8. 用户接续步骤

1. `cargo build --manifest-path desktop/Cargo.toml`。独立启动例如 `NAROLINK_STATE_DIR=/private/tmp/naro-team-manual-<唯一目录> NAROLINK_PORT=0 desktop/target/debug/narolink`，勿替换在用Naro；选择临时Git项目，不用含凭据项目。
2. 新建会话→智能团队；为统筹/执行/审查从实际CLI目录逐人选模型。macOS当前只读成员选具备materials_only能力的引擎；可添加多个不同专长执行者，保存模板。
3. 提交一般需求或只读调查；检查原要求、任务理由/DAG、实际成员模型与来源。普通会话默认设置应不变。
4. 需要跨端时在目标电脑开启既有远程文件/Git访问并配对手机。原生审批时iOS点该成员单次批准，不扩大授权；断开手机后电脑继续。
5. 浏览器打开同team ID，展开交付版本/累计与增量diff/审查；注意unknown和未验证，不把模型自述等同CLI证据。
6. 可在临时项目验证停止、重启待核对、双端审批、要求变更与换人；停止不回滚文件。重启先核对进程与副作用再显式retry。
7. 自动化命令按上表执行；真实 CLI opt-in用 `NARO_REAL_ACCEPTANCE=1`，若登录/额度/地区/模型失效，记录具体错误，不自动替换。

## 最终收尾补充

- 最终Rust **197/197**、debug build、全crate fmt、git diff --check通过。普通会话与relay完整mock e2e通过，Web隐私/旧事件/模型目录/子代理过滤合同矩阵通过；未将这些写成真实CLI验收。
- iOS新增隐私UI **3/3** passed（70.280s），`ios/build/smart-teams-ui/Logs/Test/Test-Naro-2026.12.01_02-06-13-+0800.xcresult`，覆盖401/403撤权清可见diff、迟到成功响应失效、503离线保留陈旧标记；两目标最终build再次通过，类型测试含旧成员/无session/原生子代理过滤。
- 三端补了原生子代理和旧尝试会话过滤；Web/iOS/桌面撤权清旧内容并拒绝迟到快照。宿主stop/decline在隐私关闭时响应删去全部团队源码材料，原生成员transcript/run读接口同样检查团队隐私，避免旁路。
- Codex材料目录按原session+版本保存，真实恢复证据 `/private/var/folders/73/z8qsmgsx2nz_d0c5drvjd5b00000gn/T/naro-review-original-resume-j1cww7ih/`；脚本Python缓冲漏最后通知的timeout保留，native rollout实际task_complete，不声称那次诊断是独立审查通过。
- 最后主线程再用实际浏览器打开iOS审批同run，2交付/2审查、reload恢复、mutation_requests=0（`/tmp/naro-team-final-real-web.log`）；测试清场后界面如实显示已停止，历史缺证结论保留。
- 不再继续消耗受限AG账户。测试夹具中的未完成团队已通过产品stop结束并记录`test-teardown-stop.json`及全部stopped的`test-teardown-confirmation.json`，原report/交付/文件均保留，不把测试清场stop误写成业务成功。另一个hold审批夹具LStL8O等待满12分钟后测试timeout，随后实际stop确认stopped、pending=0（stop-confirmation.json）。
- 保留本次独立宿主和真实桌面窗口供手工回看，既有 `/Applications/Naro.app` 未停止。没有自动提交/推送、发布、安装或擅自调整macOS权限。

仍未将“代码可达”“编译通过”“部分真实交接”冒充“用户全部完成标准已达”。
