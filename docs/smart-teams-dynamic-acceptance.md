# Naro 动态任务编排 v2 实施与验收（2026-12-01）

> 历史验收记录：旧团队源码、入口、兼容 API 与测试已删除，文中旧命令不再是可用验收入口。保留事实记录不意味着支持旧功能；当前规则见[会话帮手](smart-teams.md)与[当前验收](smart-teams-conversation-acceptance.md)。

用户澄清“统筹、执行、审查”只是举例，本次将此前固定三角色闭环改为任务图/能力/验收策略。不是仅换名称。旧安装/首次v1验收分别见 [部署记录](smart-teams-deployment.md) 与 [v1验收](smart-teams-acceptance.md)；本次代码与已安装版本明确区分，未自动发布。

## 1. 实现

- 新模板schema_version=2，1–10自由成员，能力多选、permission只读/写上限，不再强制三职位/三人数。四工作方式adaptive/investigation/development/strict_review，自动或指定初始负责人。
- 任务kind调查/设计/实现/验证/集成/用户决策，validation证据/独立审查/用户，附验收依据、reviewer与证据要求。成员可跨任务承担不同职责，不能审自己参与的任务。
- 简单任务mode=direct、一项无依赖只读交付可满足宿主证据策略后直接结束，不强制独立审查与额外收尾聊天；仍保留任务/尝试/交付身份。
- needs_replan保存真实交付再有界改图；图版本、原因、保留的已完成任务和新依赖持久化；旧任务/验收/产物不重写。明确负责人交接而非永久统筹。
- 默认最多3次重规划，每图最多24任务、历史最多96任务；严格/开发策略不能由模型降低，权限不能因新职责扩大。
- 人工验收task_id+delivery_id+当前要求绑定，必须理由，记录method=user，不冒充独立审查或测试通过。retry不能重放等人工验收的交付；失败review重试只重试review，不重放writer。
- evidence只采宿主材料/CLI结构来源，不信model_report退出码；原生命令有非零/未知（含一个成功旁边另一个未知）都不能自动验收。source cli_command_event与cli_tool_event分开保留。
- 保留现有工作区串行租约、原生审批/取消/会话、immutable diff、隐私撤权/迟到响应拒绝、幂等、停止和重启待核对，不另建绕过通道。
- 旧v1记录可读不重写，旧授权映射不扩大；复用模板迁移严格审查。CLI能力边界仍与版本/实际隔离有关，非品牌职位规则。

代码：`desktop/src/teams.rs`、`teams/model.rs`、新增`teams/dynamic.rs`；三端`desktop/src/desktop/teams*`、`desktop/src/desktop/ui/teams*`、`web/public/smart-teams.js/css`、`ios/Naro/Teams/`。宿主模型结构/状态归电脑，客户端不自建状态机。

## 2. 可重复测试与编译

环境Darwin27.2 macOS；Rust测试/CLI协议mock与实际账号分开。

- `cargo test --manifest-path desktop/Cargo.toml`：当前 **219 passed / 0 failed**，日志 `/tmp/naro-dynamic-rust-tests.log`。包含既有功能，不全部归本功能新增。
- `cargo build --manifest-path desktop/Cargo.toml`：通过；`/tmp/naro-dynamic-build.log`。两条已有未使用代码warning，不隐去。
- 桌面`cargo test ... desktop::`：92/92通过（状态15+UI6动态团队测试）。egui无头控件点击不冒充真实桌面窗口操作。
- `node tests/smart-teams-host-e2e.mjs desktop/target/debug/narolink --all`：最终完整 **53/53** 检查通过，报告 `/private/var/folders/73/z8qsmgsx2nz_d0c5drvjd5b00000gn/T/naro-team-host-mock-RWJfT8/report.json`；独立mock-cli fixture，自检 **13** 个原生帧场景通过，不是真实模型。
- 宿主矩阵覆盖v1+v2、单人调查无审查、按能力分工、多专长串行依赖、Claude/Codex双向职责互换、证据原生/失败/未知/混合未知/模型伪造、策略不能降级、自审拒绝、有限重规划/图历史/负责人交接/扩权拒绝、明确版本人工验收/过期拒绝、要求变化/停止/重启/幂等/替换/旧历史。
- Web `PLAYWRIGHT_MODULE=... WEBKIT_EXECUTABLE=... node web/tests/smart-teams-e2e.mjs`：Chrome/WebKit×320/390/1280 **6组通过**，含动态配置、只读运行保留write上限、strict互审write上限、图历史、新动作、旧模板迁移以及旧隐私/断线/过期请求/子代理过滤。仅合同fixture，不是真实宿主调度。
- 普通`node tests/e2e.mjs desktop/target/debug/narolink relay/dist/naro-relay`：全通过，日志 `/tmp/naro-dynamic-ordinary-e2e.log`，包括三CLI原生协议mock、图片、审批、问题、队列、默认权限、标题、设备/中继。不冒充真实账号。
- iOS Simulator与unsigned arm64真机目标编译通过；独立swift类型/旧授权迁移/策略/模型目录/session-child过滤/版本验收测试通过。真实设备未覆盖安装本次v2。构建日志 `/tmp/naro-teams-v2-sim-final.log`、`/tmp/naro-teams-v2-device-final.log`；swiftc类型测试带warnings-as-errors通过。
- iOS合同UI **10个场景分别有PASS**：完整前轮8通过、2个测试选择器失败、1个外部真实宿主用例skip（本次未接该环境）；修复测试多行字段AX类型/滚动定位后2/2定向重跑TEST SUCCEEDED。没有声称一次suite全绿。最终结果 `ios/build/smart-teams-ui/Logs/Test/Test-Naro-2026.12.01_05-34-22-+0800.xcresult`，前轮05-26-38 xcresult，日志 `/tmp/naro-teams-v2-targeted.log`、`/tmp/naro-teams-v2-ui-final.log`。覆盖配置/单人/能力/写上限/负责人/交接/重规划/人工验收/旧审批/问答/停止/撤权/恢复。已发现修复成员删除后旧Binding索引越界；其后无新增app崩溃，Xcode断言后runner重启不当作产品成功证据。

测试框架曾触及Service100运行句柄上限；改为安全用例边界停止非终态并重启独立测试宿主，磁盘材料保留，不改产品上限以迎合测试。

## 3. 真实 CLI 验证

只使用三条有界真实运行，不跑已受额度/地区限制的Antigravity，不自动换模型，不自动接受用户决策。脚本 `NARO_REAL_ACCEPTANCE=1 NARO_TEAM_CONFIGS=... node desktop/tests/smart-teams-real.mjs desktop/target/debug/narolink --v2`。CLI真实版本Claude2.1.325、Codex0.169.0；模型由实际目录选，以下值只是此次验收选择。

### A. 单成员只读调查：正确暂停，未算通过

root `/private/var/folders/73/z8qsmgsx2nz_d0c5drvjd5b00000gn/T/naro-smart-teams-real-PLdGPl/`，team `8a863e33-be79-4dae-aeb1-24ccb6ccee42`。

一名Claude/claude-opus-5-5，无固定role、read_only，plan+execute两轮和一交付。模型交回有文件定位的调查，但将未跑测试、未实施建议、未实时核验Git等列入unverified，宿主保守waiting_user，没有强制补出review或伪装pass。该运行验证真实单人成员路径/不强制审查及缺证暂停，**不是单人真实成功证明**。没有为得到通过而删掉模型缺口或追加无限重试。

### B. 同引擎同模型两成员动态互换职责：真实通过

root `.../T/naro-smart-teams-real-qpXqU6/`，team `eeb933eb-2ef6-46a4-968a-21e980395061`，两名均Claude/claude-opus-5-5，回报来源claude.assistant.message.model：

- A member `eaf0cc3f-af99-4eb1-800e-c986960752c7`，native session `a37b968d-2025-4028-96c9-710e49e23465`。
- B member `5a95e694-95f4-4563-95e0-3991126f5e14`，native session `f9f95886-ce9d-43f4-b2b5-b9fae263db78`。
- investigate task `1f750834-0292-489b-a414-c3e14b58f544` 由A交付 `dc7b627f-1d32-49bf-ade3-d039486d272e`，B独立审查 `599aa272-0b4b-4a88-a0e7-3bbd78c47823` pass。
- 依赖上项的design task `806d3218-6899-42ea-8b4a-ea7c1eb9acca` 由B交付 `26e1c935-9bea-4e6c-885b-83d5f95c43f8`，A独立审查 `dcddd36b-6f7e-40c3-a180-a98f4768da26` pass。
- 每任务acceptance_record绑定对应delivery/review/requirement，主负责人汇总后passed。两个成员不是永久执行/审查职位，原生会话独立且各自续接；7attempt为plan/execute/review/review/execute/review/finalize。
- 其中第一次review同时写pass+findings，被宿主拒绝并有限纠正，再由同B原会话交回合法结论；不是补造审查或忽略问题。
- 全工作副本哈希、Git索引、用户原暂存/未暂存/未跟踪、测试文件保持。没有工具审批（只读材料）。report.json完整保留。

### C. Codex负责人/审查、Claude写任务：实际能力校验受阻

同qpXqU6报告第二条，team `43fe6ff6-d2bb-4b16-93be-d468a59e4d9a`。Codex明确配置plan负责人和review能力，Claude写任务；不是厂商固定流程。首轮thread/start实际回报native/requested均gpt-6.2-sol，但不在当时清洗原生工具目录，宿主安全拒绝：`Codex selected a model outside the tool-free native catalog: native=gpt-6.2-sol requested=gpt-6.2-sol method=thread/start`。

1attempt/0delivery，waiting_user；未换模型、未放宽工具、未重跑花费更多额度。旧v1已验证的session目录持久化解决恢复缓存漂移，但**新session创建时全局CLI目录仍可能刷新不一致**，需后续按真实目录版本解决，不能据编译/mock声称跨引擎新版成功。

以上真实账号报告含本机connection.json凭据，不公开；临时目录可能被清理。

## 4. UI与部署边界

- 桌面控件与配置/图历史渲染经过egui测试，当前未实际自动点按macOS真实窗口（系统辅助功能权限边界仍在）。
- Web实际页面v2以合同UI矩阵验证；旧v1同iOS审批团队实际Web验证不自动算本次v2真实三端链路。
- iOS在专用Naro Smart Teams QA模拟器实际点按；同时工作区另一会话的ConversationScrollState/ConversationView滚动修复全部保留，不覆盖、不冒充真机验证。
- 本次尚未覆盖已安装v1或线上relay；用户先前的安装完成与本次新实现严格区分。若继续安装，应重新构建三端并保留旧app、配对和设置，不强停当前托管对话。

## 5. 已知保守边界

证据验收是可机检门槛，不声称能自动证明任何自然语言验收语义。调查模型将范围外未做事项列unverified时仍可能保守暂停；权限和未知不能为提高自动通过率而隐藏。动态规划有显式负责人，不等于任意外部副作用exactly-once。模型提出图，宿主校验状态，不凭模型自然语言完成。

用户可从“新建会话→智能团队”选一名成员、工作方式及真实引擎/模型；按需增加成员能力，不再先凑统筹/执行/审查职位。需要独立审查时另指定任务核对者，产品判断用用户验收；图变更、理由与历史可展开查看。
