# Naro 团队成员运行设置：实现与验证（2026-12-01）

> 历史验收记录：旧团队源码、入口、兼容 API 与测试已删除，文中旧命令不再是可用验收入口。保留事实记录不意味着支持旧功能；当前规则见[会话帮手](smart-teams.md)与[当前验收](smart-teams-conversation-acceptance.md)。

本次补齐用户指出的缺口：成员不能只存模型名称，思考强度、快速模式与原生权限必须与实际CLI目录关联，并真实进入原任务服务。动态任务编排/权限安全边界不变，普通会话默认不变。

## 实现

### 独立设置与向后兼容

`desktop/src/teams/model.rs` 的 MemberConfig 新增reasoning_effort/fast_mode/permission_mode可选字段；缺失/null兼容旧记录。成员请求参数独立保存在模板、运行配置及替换版本中，修改模板不追溯旧运行。相同engine/model的两名成员可使用不同推理强度/快速模式/权限。

- effort只接受所选model.reasoning_efforts中的真实ID；无选项显示未提供。
- fast仅model.fast_mode=true时可选，null=未覆盖CLI默认；不支持时即使false也拒绝显式配置，不静默吞参数。
- mode必须在该引擎实际catalog.permission_modes且宿主标兼容；未知fail closed，不新增模型品牌对应职责规则。
- 用户主动切换模型只重置失效选项并说明，兼容值保留；切换引擎清空模型/参数/原生权限并回宿主只读。旧模板非法值保留显示错误，不在读取时自动修改。

### 权限与审批统一选择器

三端不再以孤立“允许写入”开关代替权限配置，而是显示宿主只读和实际CLI原生权限，展示label/description和团队不兼容原因。内部permission字段保留为授权上限，兼容旧模板；不是删除安全约束。

适配层按已核对语义开放：Claude manual/acceptEdits/dontAsk；Codex request-approval；Antigravity default/accept-edits。catalog中绕过、完全访问、代理自动审批、无法核对的custom或plan模式仍显示但禁用，不伪装已应用。accept-edits是用户对常规编辑的明确授权，不是偷偷扩大审批；CLI随后发起的原生审批仍仅允许一次。

所有只读任务、组织与独立审查轮实际收紧为材料隔离：Claude dontAsk＋工具关闭＋宿主沙箱；Codex read-only/never＋工具关闭＋宿主沙箱。对显式不兼容权限先拒绝，不能用“本轮收紧”掩盖非法选择。Antigravity材料能力仍拒绝。

### 实际传递与尝试记录

- `desktop/src/engine/materials.rs` 新增team_permission_choices/options，前者只注释实际目录项，不杜撰可用选项。
- `Service::start_team`改为按用户requested policy解析，保留model/effort/fast，不再无条件套write默认。
- 宿主每次派发再次校验目录、解析effective并记录Attempt.requested_options/effective_options/materials_only/permission_reason。传给Service的是requested，由同一适配层实际应用；避免把Codex effective read-only再次当selected解析而误拒。
- “本轮有效配置”明确是发送参数，不是CLI确认；CLI实际模型与来源仍另列。旧Attempt未保存参数时显示未知，不用当前成员配置冒充历史。
- `/api/team-capabilities.permission_modes`返回实际模式兼容性与原因，catalog错误保留permission_errors。慢查询放blocking工作线程，不阻塞异步Gateway。

三端路径：desktop Teams状态/类型/UI；web/public/smart-teams.js/css；ios/Naro/Teams。iOS不改全局NaroClient/Conversation，保持撤权清缓存、迟到响应拒绝与动态任务图等既有逻辑。

## 已执行验证

| 层次 | 命令/方式 | 结果与性质 |
|---|---|---|
| 全Rust回归 | `cargo test --manifest-path desktop/Cargo.toml` | **241 passed / 0 failed**，`/tmp/naro-options-final-rust.log`。包含既有功能，不将全部归本次新增 |
| 编译 | `cargo check`、`cargo build --manifest-path desktop/Cargo.toml` | 通过，`/tmp/naro-options-final-build.log`；普通build仍有既有multi_file/start未使用警告 |
| egui控件/状态 | `cargo test ... desktop::` | **101/101通过**；含真实egui合成点击、禁用权限、模型切换、默认null、非法历史、Attempt区分。这是headless egui，不冒充macOS窗口操作 |
| 引擎/Service | `cargo test ... engine::`、`service::` | 44/44、24/24通过，三CLI本地mock协议捕获args/RPC/config、材料收紧和原生单次审批；不是账号调用 |
| 动态宿主/旧记录回归 | `node tests/smart-teams-host-e2e.mjs desktop/target/debug/narolink --all` | **53检查通过**，`.../T/naro-team-host-mock-3uRNV1/report.json`，mock不是真实CLI |
| 成员配置→宿主→原生协议专项 | `node tests/smart-teams-options-e2e.mjs desktop/target/debug/narolink` | **6/6通过**，`/private/var/folders/73/z8qsmgsx2nz_d0c5drvjd5b00000gn/T/naro-member-options-KsqPxd/report.json`。见下节原生帧依据 |
| 普通会话/relay | `node tests/e2e.mjs desktop/target/debug/narolink relay/dist/naro-relay` | 完整通过，`/tmp/naro-options-ordinary-e2e.log` |
| Web合同UI | `PLAYWRIGHT_MODULE=... WEBKIT_EXECUTABLE=... node web/tests/smart-teams-e2e.mjs` | 最终增强版Chrome/WebKit×320/390/1280六组全部exit0，含历史null options+默认false不推断隔离状态。Chrome主题回归exit0；并行首测Chrome退出pipe偶发等待已停止测试后分引擎/组合重跑通过，不当作页面断言失败隐藏 |
| iOS构建/类型/UI | 专用QA模拟器、unsigned arm64 | 最终双构建/类型通过；17个独立UI场景中16项分别通过、1个外部真实宿主skip。首完整轮10通过/4失败/1外部真实宿主skip，失败包含同名按钮/AX列表定位，以及长Attempt详情离屏后DisclosureGroup展开状态丢失；后者已改为Task详情持有稳定展开状态，定向修正后全部相关失败场景有PASS：核心模型设置82.996s、模板82.327s，最终stop/legacy/sidebar三项3/3 TEST SUCCEEDED（`ios/build/smart-teams-ui/Logs/Test/Test-Naro-2026.12.01_08-09-03-+0800.xcresult`）。新增模型目录失效、宿主能力失效、非法旧配置和目录加载失败也分别通过；不将分轮通过称单轮全绿 |
| 静态 | cargo fmt --check、git diff --check、新JS node --check | 最终均通过 |
| relay兼容 | `go -C relay test ./...`、`go -C relay vet ./...` | 通过，`/tmp/naro-options-relay-regression.log` |

### 六项专项协议证据（mock）

独立实际Rust宿主和两CLI协议fixture，不向厂商发请求：

1. 目录真实返回low/high与fast支持，host实际模式注释保留acceptEdits并拒bypass。
2. Claude成员selected=high/fast=true/acceptEdits，材料plan与execute捕获`--effort high`、settings.fastMode=true、permission-mode=dontAsk；Attempt分别保留requested与effective。
3. 同模型两成员low/false与high/true分别进入原生启动参数，互不覆盖。
4. 模板更改后，已完成运行的原选择不变。
5. 非法effort、不支持模型fast=false、blocked权限、readonly+write原生权限矛盾，在保存前拒绝，不派发。
6. Codex材料turn/start捕获effort=low、serviceTier=default（显式fast=false）、readOnly sandbox、approvalPolicy=never。

首轮专项capture日志放在沙箱白名单外导致fixture进程失败（AI CLI closed output），是测试夹具路径错误，不放宽产品沙箱；改为各自原生state目录后6项通过，原失败报告`.../T/naro-member-options-ZYuseM/`保留。

### 原生iOS实际界面证据

专用iOS27.2模拟器点选实际SwiftUI控件（HTTP合同fixture，不是真实账号）：新增思考强度、快速模式显式false、原生权限标签/禁用原因、切模型提示和切引擎安全清理均实际验证；Attempt requested/effective、材料收紧原因、旧记录未知显示分别验证。首轮/targeted失败日志保留在 `/tmp/naro-teams-options-ui{,-targeted,-final}.log`，没有用编译代替界面。

截图已Read检查，非空且展示完整选择：`ios/build/smart-teams-options-attachments/F0903BE3-8B00-4FE2-BC87-0EB701E3868D.png`。其中Catalog One/Two、Shared、native-review是测试目录项，**不是产品硬编码或真实CLI模型/权限名称**。最终长列表展开状态修复后sidebar与legacy测试通过。

## 本次未验证/未部署

- 本次没有额外真实CLI账号推理调用，不能把fixture捕获说成厂商实际采用了某种推理强度或速度。
- 本次没有覆盖已安装macOS/iPhone或发布线上relay；此前安装版本与当前源码严格区分。
- 没有修改系统权限、清用户工作区、提交或推送。之前全部未提交与并行改动保留。

契约：[成员运行设置](smart-teams-member-options.md)；总体：[动态团队设计](smart-teams.md)。
