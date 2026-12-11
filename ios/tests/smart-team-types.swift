import Foundation

@main
struct SmartTeamTypesTests {
    static func main() throws {
        let value = try JSONDecoder().decode(JSON.self, from: Data(fixture.utf8))
        let snapshot = TeamRunSnapshot(value)
        try checkSnapshot(snapshot)
        checkDefaultsAndSummary()
        checkOrgStatuses()
        checkTaskDetailDispatch()
        checkTaskMessageLookup()
        checkLegacyMemberTranscript()
        try checkWakeNotice()
        try checkMasterDirectives()
        checkRolePulses()
        checkTaskPulses()
        checkPulsePath()
        print("Smart Team iOS types tests passed")
    }

    private static func checkLegacyMemberTranscript() {
        let legacy = TeamWorkerDispatch([
            "id": "legacy-dispatch", "status": "completed", "worker_run_id": "archived-run",
            "title": "Repair navigation", "spec": "Restore the back gesture",
            "summary": "Verified the fix", "output": "Build passed", "files_modified": ["MemberView.swift"],
        ])
        precondition(legacy.workerSessionID == nil && !legacy.isLive)
        precondition(legacy.legacyTranscript(hasHistory: false, hasSnapshot: false, historyLoading: false,
                                            attemptedRunID: nil) == .fetchSnapshot("archived-run"))
        precondition(legacy.legacyTranscript(hasHistory: false, hasSnapshot: false, historyLoading: false,
                                            attemptedRunID: "archived-run") == .summary)
        precondition(legacy.legacyTranscript(hasHistory: false, hasSnapshot: true, historyLoading: false,
                                            attemptedRunID: nil) == nil)
        precondition(legacy.legacyTranscript(hasHistory: true, hasSnapshot: false, historyLoading: false,
                                            attemptedRunID: nil) == nil)
        precondition(legacy.legacyTranscript(hasHistory: false, hasSnapshot: false, historyLoading: true,
                                            attemptedRunID: nil) == nil)

        let noRun = TeamWorkerDispatch(["id": "legacy-without-run", "status": "completed"])
        precondition(noRun.legacyTranscript(hasHistory: false, hasSnapshot: false, historyLoading: false,
                                           attemptedRunID: nil) == .summary)
        let persisted = TeamWorkerDispatch(["worker_session_id": "member-history", "worker_run_id": "live-run", "status": "running"])
        precondition(persisted.conversationIdentity.sessionID == "member-history")
        precondition(persisted.conversationIdentity.liveRunID == "live-run")
        precondition(persisted.legacyTranscript(hasHistory: false, hasSnapshot: false, historyLoading: false,
                                               attemptedRunID: nil) == nil)
        let cleared = TeamWorkerDispatch(["worker_run_id": "archived-run", "cleared": true])
        precondition(cleared.legacyTranscript(hasHistory: false, hasSnapshot: false, historyLoading: false,
                                             attemptedRunID: nil) == nil)
    }

    private static func checkSnapshot(_ snapshot: TeamRunSnapshot) throws {
        let team = try require(snapshot.team)
        precondition(team.id == "team-1" && team.name == "Release" && team.description == "Ship the release")
        precondition(!team.confirmBeforeDispatch && team.workspacePolicy == "worktree" && team.watchdogTimeoutSecs == 0)
        precondition(team.members.map(\.id) == ["master", "dev", "review"])
        precondition(team.nonManagerMembers.map(\.id) == ["dev", "review"])
        precondition(team.providers == ["codex", "claude"])
        let master = try require(team.manager)
        precondition(master.name == "Master" && master.role == "Coordinates the release" && master.order == 1)
        precondition(master.model == "model-m" && master.reasoningEffort == "high" && master.fastMode == false)
        precondition(master.permissionMode == "default" && master.systemPrompt == "Coordinate")
        let planning = LiveTeamOrg.planningOnly(team: team, managerActive: true)
        precondition(planning.teamID == team.id && planning.teamName == team.name && planning.stage == "planning")
        precondition(planning.manager.name == "Master" && planning.manager.provider == "codex" && planning.manager.model == "model-m")
        precondition(planning.manager.statusLabel == "需求沟通中" && planning.roles.isEmpty)
        precondition(LiveTeamOrg.planningOnly(team: team, managerActive: false).manager.statusLabel == "等待开始")

        precondition(snapshot.id == "run-1" && snapshot.coordinatorProvider == "codex")
        precondition(snapshot.coordinatorSessionID == "native-master" && snapshot.coordinatorConversationID == "conv-master")
        precondition(snapshot.coordinatorRunID == "master-turn" && snapshot.cwd == "/workspace" && snapshot.revision == 7)
        precondition(snapshot.isTeamRun && snapshot.teamID == team.id && snapshot.status == "active")
        let plan = try require(snapshot.pendingPlan)
        precondition(plan.id == "plan-1" && plan.runID == snapshot.id && plan.teamID == team.id && plan.status == "pending")
        precondition(plan.summary == "Build then verify" && plan.feedback == "Include tests")
        let item = try require(plan.items.last)
        precondition(item.id == "verify" && item.memberID == "review" && item.title == "Verify")
        precondition(item.spec == "Run tests" && item.deps == ["build"] && item.workspacePolicy == "shared")
        let task = try require(snapshot.tasks.first)
        precondition(task.id == "task-2" && task.title == "Verify" && task.spec == "Run tests")
        precondition(task.memberID == "review" && task.status == "dispatched" && task.deps == ["task-1"] && task.resultSummary == "Passed")
        let dispatch = try require(snapshot.dispatches.first)
        precondition(dispatch.id == "dispatch-2" && dispatch.runID == snapshot.id && dispatch.taskID == task.id)
        precondition(dispatch.title == task.title && dispatch.spec == task.spec && dispatch.provider == "claude")
        precondition(dispatch.model == "model-r" && dispatch.reasoningEffort == "medium" && dispatch.permissionMode == "default")
        precondition(dispatch.worktreeMode == "new" && dispatch.worktreePath == "/worktree" && dispatch.worktreeBranch == "release")
        precondition(dispatch.workerSessionID == "conv-review" && dispatch.workerRunID == "review-turn" && !dispatch.cleared)
        precondition(dispatch.isLive && dispatch.needsAttention && dispatch.status == "waiting_answer" && dispatch.outcome == nil)
        precondition(dispatch.approval == nil && dispatch.question?["id"].string == "question")
        precondition(dispatch.summary == "Verifying" && dispatch.output == "Log" && dispatch.error == nil && dispatch.progressNote == "Almost done")
        precondition(dispatch.filesModified == ["test.swift"] && dispatch.memberID == "review" && dispatch.memberName == "Review" && dispatch.reworkCount == 2)
        precondition(snapshot.memberSessionKeys == ["claude:conv-review", "codex:conv-same-id", "claude:conv-same-id"])

        let org = try require(snapshot.liveOrg)
        precondition(org.id == team.id && org.teamName == team.name && org.stage == "waiting_attention")
        precondition(org.manager.status == "pending_approval" && org.manager.statusLabel == "方案待审批")
        let role = try require(org.roles.first)
        precondition(role.id == "review" && role.name == "Review" && role.provider == "claude")
        precondition(role.model == "model-r" && role.reasoningEffort == "medium" && role.dispatchID == dispatch.id)
        precondition(role.conversationID == dispatch.workerSessionID && role.status == "waiting_user" && role.reworkCount == 2)
        precondition(role.worktreeBranch == "release" && role.needsAttention)
        let orgTask = try require(role.tasks.first)
        precondition(orgTask.id == task.id && orgTask.title == task.title && orgTask.status == "waiting_user")
        precondition(orgTask.depsTitles == ["Build"] && orgTask.spec == "Run tests" && orgTask.resultSummary == "Passed")
        precondition(orgTask.filesModified == dispatch.filesModified && orgTask.reworkCount == 2)
    }

    private static func checkDefaultsAndSummary() {
        let minimal = TeamPreset(["name": "Small", "watchdog_timeout_secs": nil, "members": nil])
        precondition(minimal.manager == nil && minimal.members.isEmpty && minimal.providers.isEmpty)
        precondition(minimal.watchdogTimeoutSecs == 300 && minimal.confirmBeforeDispatch && minimal.workspacePolicy == "shared")
        precondition(LiveTeamOrg.planningOnly(team: minimal, managerActive: false).manager.name == "Master")
        let member = TeamMemberPreset(["id": "dev", "model": nil, "fast_mode": nil])
        precondition(member.model == nil && member.fastMode == nil && member.order == 0 && member.systemPrompt.isEmpty)
        let role = LiveOrgRole(["member_id": "dev", "tasks": [["task_id": "task-1", "spec": nil, "files_modified": nil]]])
        precondition(!role.needsAttention && role.reworkCount == 0 && role.dispatchID == nil)
        precondition(role.tasks.first?.spec == nil && role.tasks.first?.filesModified == [] && role.tasks.first?.depsTitles == [])
        let activeRun: JSON = ["id": "run", "status": "active", "coordinator_run_id": nil]
        let idle = TeamRunSnapshot(["run": activeRun, "tasks": nil, "dispatches": nil, "live_org": nil])
        precondition(idle.team == nil && idle.pendingPlan == nil && idle.tasks.isEmpty && idle.dispatches.isEmpty && idle.liveOrg == nil)
        let idleSummary = TeamRunSummary(snapshot: idle)
        precondition(!idleSummary.anyLive && !idleSummary.needsAttention && idleSummary.completed)
        let pending = TeamRunSummary(snapshot: TeamRunSnapshot(["run": activeRun, "pending_plan": ["id": "p", "status": "pending"]]))
        precondition(!pending.anyLive && pending.needsAttention && !pending.completed)
        let working = TeamRunSummary(snapshot: TeamRunSnapshot(["run": activeRun, "dispatches": [["status": "starting"]]]))
        precondition(working.anyLive && !working.needsAttention && !working.completed)
        let coordinator = TeamRunSummary(snapshot: TeamRunSnapshot(["run": ["coordinator_run_id": "turn"]]))
        precondition(coordinator.anyLive && !coordinator.needsAttention && !coordinator.completed)
        let failed = TeamRunSummary(snapshot: TeamRunSnapshot(["run": activeRun, "dispatches": [["status": "failed"]]]))
        precondition(!failed.anyLive && failed.needsAttention && !failed.completed)
        let approval = TeamWorkerDispatch(["status": "running", "approval": ["id": "ask"]])
        precondition(approval.isLive && approval.needsAttention && approval.approval?["id"].string == "ask")
        let awaitingAnswer = TeamWorkerDispatch(["status": "waiting_answer"])
        precondition(awaitingAnswer.isLive && awaitingAnswer.needsAttention && awaitingAnswer.question == nil)
    }

    private static func checkOrgStatuses() {
        func resolve(_ stage: String, _ roles: [(String, Bool)]) -> SmartTeamOrgTabStatus {
            let values: [JSON] = roles.enumerated().map { index, role in
                ["member_id": .text("m\(index)"), "status": .text(role.0), "needs_attention": .flag(role.1)]
            }
            return .resolve(LiveTeamOrg(["stage": .text(stage), "roles": .list(values)]))
        }
        precondition(SmartTeamOrgTabStatus.resolve(nil) == .planning)
        precondition(resolve("planning", []) == .planning)
        precondition(resolve("completed", [("working", true), ("waiting_answer", false), ("waiting_deps", false)]) == .waiting(2))
        precondition(resolve("completed", [("working", false)]) == .completed)
        precondition(resolve("running", [("working", false), ("waiting_deps", false), ("reworking", false), ("completed", false)]) == .working(2))
        precondition(resolve("running", [("waiting_deps", false), ("ready", false), ("completed", false)]) == .coordinating)

        precondition(SmartTeamStatusKind.org("failed", needsAttention: true) == .failed)
        precondition(SmartTeamStatusKind.org("working", needsAttention: true) == .waiting)
        precondition(SmartTeamStatusKind.org("waiting_deps", needsAttention: false) == .idle)
        precondition(SmartTeamStatusKind.org("ready", needsAttention: false) == .idle)
        precondition(SmartTeamStatusKind.org("working", needsAttention: false) == .working)
        precondition(SmartTeamStatusKind.org("reworking", needsAttention: false) == .reworking)
        precondition(SmartTeamStatusKind.org("completed", needsAttention: false) == .completed)
        for status in ["waiting_approval", "waiting_user", "waiting_answer"] {
            precondition(SmartTeamStatusKind.org(status, needsAttention: false) == .waiting)
        }
        precondition(SmartTeamLabels.role("waiting_answer").rawValue == "待回答")
        precondition(SmartTeamLabels.role("waiting_deps").rawValue == "等待前置")
        precondition(SmartTeamLabels.task("waiting_deps").rawValue == "待前置")
        precondition(SmartTeamLabels.task("stopped").rawValue == "停止")
    }

    private static func checkTaskDetailDispatch() {
        let role = LiveOrgRole(["member_id": "dev", "name": "Developer", "dispatch_id": "latest"])
        let dispatches = [
            TeamWorkerDispatch(["id": "earlier", "task_id": "first"]),
            TeamWorkerDispatch(["id": "latest", "task_id": "second"]),
            TeamWorkerDispatch(["id": "cleared", "task_id": "first", "cleared": true]),
        ]
        let delivered = LiveOrgTask(["task_id": "first", "title": "Implement", "status": "completed"])
        let waiting = LiveOrgTask(["task_id": "third", "status": "waiting_deps"])
        let detail = SmartTeamTaskDetail(role: role, task: delivered, dispatches: dispatches)
        precondition(detail.dispatchID == "earlier" && detail.memberID == "dev" && detail.roleName == "Developer")
        precondition(detail.task == delivered)
        precondition(SmartTeamTaskDetail(role: role, task: waiting, dispatches: dispatches).dispatchID == nil)
        // The reuse updates task_id on the only surviving dispatch for this role.
        precondition(SmartTeamTaskDetail(role: role, task: delivered, dispatches: Array(dispatches.dropFirst())).dispatchID == "latest")
        for status in ["waiting_deps", "ready", "pending"] {
            let task = LiveOrgTask(["task_id": "third", "status": .text(status)])
            let detail = SmartTeamTaskDetail(role: role, task: task, dispatches: [])
            precondition(detail.dispatchID == nil && detail.isUndispatched)
        }
        let completedWithRoleDispatch = SmartTeamTaskDetail(role: role, task: delivered, dispatches: [])
        precondition(completedWithRoleDispatch.dispatchID == "latest" && !completedWithRoleDispatch.isUndispatched)
        let noDispatch = LiveOrgRole(["member_id": "dev"])
        for status in ["completed", "failed", "stopped"] {
            let task = LiveOrgTask(["task_id": "first", "status": .text(status)])
            let detail = SmartTeamTaskDetail(role: noDispatch, task: task, dispatches: [])
            precondition(detail.dispatchID == nil && !detail.isUndispatched)
        }
        let emptyDispatch = LiveOrgRole(["member_id": "dev", "dispatch_id": ""])
        precondition(SmartTeamTaskDetail(role: emptyDispatch, task: delivered, dispatches: []).dispatchID == nil)
        let replacement = TeamWorkerDispatch(["id": "replacement", "task_id": "first"])
        precondition(SmartTeamTaskDetail(role: role, task: delivered, dispatches: dispatches + [replacement]).dispatchID == "replacement")
    }

    private static func checkTaskMessageLookup() {
        let messages: [JSON] = [
            ["role": "assistant", "text": "Verify (`task-2`)"],
            ["role": "user", "text": "Other (`task-20`)"],
            ["role": "user", "text": "First (`task-1`) refers to task-2"],
            ["role": "user", "text": "Verify (`task-2`)"],
            ["role": "user", "text": "Review previous changes"],
            ["role": "user", "text": "Task with bare task-3."],
        ]
        precondition(findTeamTaskMessageIndex(messages: messages, taskID: "task-2", title: "Verify") == 3)
        precondition(findTeamTaskMessageIndex(messages: messages, taskID: "task-1", title: "Verify") == 2)
        precondition(findTeamTaskMessageIndex(messages: messages, taskID: "task-3", title: "") == 5)
        precondition(findTeamTaskMessageIndex(messages: messages, taskID: "task-4", title: "Review previous changes") == 4)
        precondition(findTeamTaskMessageIndex(messages: [messages[1]], taskID: "task-2", title: "Verify") == nil)
        precondition(findTeamTaskMessageIndex(messages: messages, taskID: "", title: "") == nil)
        let locator = SmartTeamTaskLocator(taskID: "task-2", title: "Verify")
        let snapshot: JSON = [
            "id": "worker-run",
            "prompt": "Verify (`task-2`)",
            "follow_ups": [
                ["id": "follow", "prompt": "Review (`task-3`)", "delivery": "sent"],
                ["id": "queued", "prompt": "Deploy (`task-4`)", "delivery": "pending"],
            ],
        ]
        precondition(locator.messageID(history: messages, snapshot: snapshot) == "history-3")
        precondition(locator.messageID(history: Array(messages.prefix(3)), snapshot: snapshot) == "live-task-worker-run")
        precondition(SmartTeamTaskLocator(taskID: "task-3", title: "Review").messageID(history: [], snapshot: snapshot) == "live-task-follow")
        precondition(SmartTeamTaskLocator(taskID: "task-4", title: "Deploy").messageID(history: [], snapshot: snapshot) == nil)
    }

    private static func checkMasterDirectives() throws {
        let dispatch = """
        [Naro Dispatched Worker]
        You are a dispatched worker agent inside Naro.
        - Task: Repair cards (iOS) (`task_cards`)
        - Dispatch ID: `disp_cards`
        - Workspace: shared project directory (`current`).

        ## Worker Protocol
        Report your work.

        ## After Calling naro_worker_done
        End your turn.

        === 角色设定 ===
        You are an iOS engineer.

        === TASK ===
        ### Details
        - Fix **flashing** in the card.
        """
        let assignment = try require(SmartTeamMasterDirective.parse(dispatch))
        precondition(assignment.kind == .dispatch && assignment.title == "Repair cards (iOS)")
        precondition(assignment.body == "### Details\n- Fix **flashing** in the card.")
        precondition(assignment.summary == "Details Fix flashing in the card.")

        let locator = SmartTeamTaskLocator(taskID: "task_cards", title: "")
        let history: [JSON] = [["role": "user", "text": .text(dispatch)]]
        let live: JSON = ["id": "run-cards", "prompt": .text(dispatch)]
        precondition(locator.messageID(history: history, snapshot: nil) == "history-0")
        precondition(locator.messageID(history: [], snapshot: live) == "live-task-run-cards")

        let rework = try require(SmartTeamMasterDirective.parse("""
        [Master 返工要求]
        请修复 **展开状态**。

        请按上述要求修改，完成后重新调用 naro_worker_done 汇报。
        """))
        precondition(rework.kind == .rework && rework.title == nil)
        precondition(rework.body == "请修复 **展开状态**。")

        let instructionFooter = "When finished, report via `naro_worker_done`."
        let instruction = try require(SmartTeamMasterDirective.parse("""
        [Coordinator Message]
        > Preserve this quoted footer:
        \(instructionFooter)

        Run the existing tests.

        \(instructionFooter)
        """))
        precondition(instruction.kind == .instruction && instruction.title == nil)
        precondition(instruction.body == "> Preserve this quoted footer:\n\(instructionFooter)\n\nRun the existing tests.")

        let answer = try require(SmartTeamMasterDirective.parse(
            "[Coordinator Answer to your question]\r\n\r\n    Keep this indentation.\r\n\r\n"
                + "Continue your task and report via `naro_worker_done` when finished.\r\n"
        ))
        precondition(answer.kind == .answer && answer.title == nil)
        precondition(answer.body == "    Keep this indentation.")

        precondition(SmartTeamMasterDirective.parse("请再检查一下历史消息") == nil)
        precondition(SmartTeamMasterDirective.parse("引用标签\n[Coordinator Message]\n原文") == nil)
        precondition(SmartTeamMasterDirective.parse("[Coordinator Message] 是什么？\n原文") == nil)
    }

    private static func checkWakeNotice() throws {
        let marker = "[Naro Orchestration Wake — Incoming Worker Updates]"
        let prompt = """
        \(marker)

        ### [WORKER DONE] Completed: **iOS 构建** (`dispatch:disp_one`)
        - 成员: iOS 工程师 (`member_123456789`)
        - 改动文件: ios/Naro.swift, `ios/View.swift`
        - Worktree 分支: `work/ios`
        ### 验证
        - **通过** `swiftc` 和 [构建](https://example.com/build)。
        - 修复完成 (`dispatch:disp_one`)

        Files modified: ios/Naro.swift, ios/View.swift
        Worktree branch: `work/ios`

        ### [WORKER DONE] Failed: 打包 (`dispatch:disp_two`)
        **签名失败**。
        Files modified: ios/Build.swift

        ### [WORKER QUESTION (reply with naro_reply)] Question from 核对输入 (`dispatch:disp_three`)
        - message_id: `msg_internal`
        需要哪一份输入？

        ### [WORKER ESCALATION] Worker exited with error: 构建 (`dispatch:disp_four`)
        Error: unavailable
        Dispatch ID: disp_four
        Status: circuit_broken

        ### [PLAN REJECTED (revise and re-propose with naro_team_propose_plan)] 方案被用户驳回 (`user`)
        先跑测试。

        ### [USER INTERVENTION (user steered a member sub-session directly)] 用户插话更新：检查 (`user`)
        成员「测试」（member_id: `member_12345678`，dispatch_id: `disp_five`）的子会话已被用户直接插话并完成本轮。
        改动文件：ios/Check.swift
        Worktree 分支：`work/check`

        ### [WATCHDOG ALERT (member silent — inspect with naro_member_inspect, then nudge/stop or inform the user)] 静默巡检提醒：测试 (`user`)
        成员「验证」（member_id: `member_12345678`，dispatch_id: `disp_five`）已静默约 300 秒。
        最近进展：正在测试

        请调用 `naro_member_inspect` 查看该成员的会话与改动详情，然后决定用 `naro_worker_send`。

        ### Unblocked Ready DAG Tasks
        - `task_1234`: **打包**
        - `task_5678`: 审核

        Still running (1): 审核 [working]
        Handle any questions/unblocked tasks above, then end your turn.
        """
        let notice = try require(SmartTeamWakeNotice.parse(prompt))
        precondition(notice.reports.map(\.kind) == [.completed, .failed, .question, .escalation, .planRejected, .userIntervention, .watchdogAlert])
        let first = notice.reports[0]
        precondition(first.title == "iOS 构建" && first.memberName == "iOS 工程师" && !first.fromUser)
        precondition(first.files == ["ios/Naro.swift", "ios/View.swift"] && first.worktreeBranch == "work/ios")
        precondition(first.body == "### 验证\n- **通过** `swiftc` 和 [构建](https://example.com/build)。\n- 修复完成")
        precondition(first.summary == "验证 通过 swiftc 和 构建。 修复完成")
        precondition(notice.reports[1].title == "打包" && notice.reports[1].files == ["ios/Build.swift"])
        precondition(notice.reports[2].title == "核对输入" && notice.reports[2].memberName == nil && notice.reports[2].body == "需要哪一份输入？")
        precondition(notice.reports[3].title == "构建" && notice.reports[3].body == "Error: unavailable")
        precondition(notice.reports[4].fromUser && notice.reports[4].body == "先跑测试。")
        precondition(notice.reports[5].memberName == "测试" && notice.reports[5].files == ["ios/Check.swift"])
        precondition(notice.reports[5].worktreeBranch == "work/check" && !notice.reports[5].body.contains("member_id"))
        precondition(notice.reports[6].memberName == "验证" && notice.reports[6].body == "成员「验证」已静默约 300 秒。\n最近进展：正在测试")
        precondition(notice.unlockedTasks == ["打包", "审核"])

        let settled = "\(marker)\r\n### [WORKER DONE] Completed: 检查 (`dispatch:disp_one`)\r\n检查完成。\r\nAll dispatched workers have now settled. Synthesize outcomes."
        precondition(SmartTeamWakeNotice.parse(settled)?.reports.first?.body == "检查完成。")
        let table = "\(marker)\n### [WORKER DONE] Completed: 检查 (`dispatch:disp_one`)\n| 项目 | 结果 |\n| --- | --- |\n| iOS | **通过** |"
        precondition(SmartTeamWakeNotice.parse(table)?.reports.first?.summary == "项目 · 结果 iOS · 通过")
        let unnamed = "\(marker)\n### [WATCHDOG ALERT] 检查 (`user`)\n成员「m_1234567890_2」（member_id: `m_1234567890_2`，dispatch_id: `disp_two`）已静默。"
        let unnamedReport = try require(SmartTeamWakeNotice.parse(unnamed)?.reports.first)
        precondition(unnamedReport.memberName == nil && unnamedReport.body == "成员已静默。")
        precondition(SmartTeamWakeNotice.parse("\(marker) in a quote") == nil)
        precondition(SmartTeamWakeNotice.parse("普通消息\n\(prompt)") == nil)
    }

    private static func checkRolePulses() {
        func run(_ id: String, status: String) -> TeamRunSnapshot {
            TeamRunSnapshot(["run": ["id": .text(id)], "live_org": ["roles": [["member_id": "dev", "status": .text(status)]]]])
        }
        let now = Date(timeIntervalSinceReferenceDate: 0)
        var tracker = TeamOrgRoleStatusTracker()
        tracker.trackOrgRoleStatuses([run("run-a", status: "working"), run("run-b", status: "completed")], now: now)
        precondition(tracker.deadlines.isEmpty)
        let finished = [run("run-a", status: "completed"), run("run-b", status: "completed")]
        let deadline = now.addingTimeInterval(3.2)
        tracker.trackOrgRoleStatuses(finished, now: now.addingTimeInterval(1))
        precondition(tracker.deadlines == ["run-a": [.role("dev"): deadline]])
        tracker.trackOrgRoleStatuses(finished, now: now.addingTimeInterval(2))
        precondition(tracker.deadlines == ["run-a": [.role("dev"): deadline]])
        tracker.trackOrgRoleStatuses(finished, now: deadline)
        precondition(tracker.deadlines.isEmpty)
        for status in ["reworking", "waiting_user", "waiting_approval", "waiting_deps"] {
            tracker.trackOrgRoleStatuses([run("run-a", status: status)], now: deadline)
            tracker.trackOrgRoleStatuses(finished, now: deadline)
            precondition(tracker.deadlines["run-a"]?[.role("dev")] == deadline.addingTimeInterval(2.2))
        }
    }

    private static func checkTaskPulses() {
        func run(_ id: String, tasks: [(String, String)]) -> TeamRunSnapshot {
            let taskEntries: [JSON] = tasks.map { taskID, status in
                ["task_id": .text(taskID), "status": .text(status)]
            }
            return TeamRunSnapshot(["run": ["id": .text(id)], "live_org": ["roles": [
                ["member_id": "a", "status": "working", "tasks": .list(taskEntries)],
            ]]])
        }
        let now = Date(timeIntervalSinceReferenceDate: 0)
        let before = [("a", "working"), ("b", "reworking"), ("c", "waiting_deps"), ("d", "ready"),
                      ("e", "completed"), ("f", "waiting_user"), ("g", "waiting_approval"), ("h", "failed")]
        let after = before.reversed().map { ($0.0, "completed") } + [("new", "completed")]
        let deadline = now.addingTimeInterval(3.2)
        let expected = Dictionary(uniqueKeysWithValues: ["a", "b", "c", "d", "f", "g"].map {
            (TeamOrgRoleStatusTracker.Node.task($0), deadline)
        })
        var tracker = TeamOrgRoleStatusTracker()
        tracker.trackOrgRoleStatuses([run("run-a", tasks: before)], now: now)
        precondition(tracker.deadlines.isEmpty)
        let finished = [run("run-a", tasks: after), run("run-b", tasks: after)]
        tracker.trackOrgRoleStatuses(finished, now: now.addingTimeInterval(1))
        precondition(tracker.deadlines == ["run-a": expected])
        tracker.trackOrgRoleStatuses(finished, now: now.addingTimeInterval(2))
        precondition(tracker.deadlines == ["run-a": expected])
        tracker.trackOrgRoleStatuses(finished, now: deadline)
        precondition(tracker.deadlines.isEmpty)
        tracker.trackOrgRoleStatuses([run("run-a", tasks: before)], now: deadline)
        tracker.trackOrgRoleStatuses(finished, now: deadline)
        tracker.trackOrgRoleStatuses([run("run-a", tasks: [("a", "reworking")])], now: deadline)
        precondition(tracker.deadlines.isEmpty)
    }

    private static func checkPulsePath() {
        func matches(_ point: CGPoint, _ expected: CGPoint) -> Bool {
            abs(point.x - expected.x) < 1e-8 && abs(point.y - expected.y) < 1e-8
        }
        let masterFrame = CGRect(x: 38, y: 10, width: 100, height: 40)
        let roleFrame = CGRect(x: 38, y: 80, width: 100, height: 40)
        let path = SmartTeamPulsePath(master: masterFrame, role: roleFrame, roleIndex: 0, roleCount: 2)
        let laterRole = roleFrame.offsetBy(dx: 0, dy: 760)
        let laterPath = SmartTeamPulsePath(master: masterFrame, role: laterRole, roleIndex: 1, roleCount: 2)
        precondition(path.start == CGPoint(x: 38, y: 36) && path.end == CGPoint(x: 38, y: 100))
        precondition(laterPath.start.x == path.start.x && laterPath.start.y == path.start.y - 5)
        precondition(laterPath.end == CGPoint(x: laterRole.minX, y: laterRole.midY))
        precondition(laterPath.control1.x < path.control1.x)
        for curve in [path, laterPath] {
            precondition(curve.control1.y == curve.start.y && curve.control2.y == curve.end.y)
            precondition(curve.control1.x > 0 && curve.control1.x < curve.start.x)
            precondition(curve.control2.x > 0 && curve.control2.x < curve.end.x)
        }
        // Equal control x values and horizontal endpoint tangents make this cubic symmetric.
        let midpoint = CGPoint(x: path.start.x * 0.25 + path.control1.x * 0.75, y: 68)
        precondition(matches(path.sample(at: 0.5), midpoint))
        precondition(path.sample(at: -1) == path.start && path.sample(at: 2) == path.end)
        let collapsed = SmartTeamPulsePath(start: path.start, control1: path.start, control2: path.start, end: path.start)
        precondition(collapsed.sample(at: 0.5) == path.start)

        let taskFrame = CGRect(x: 62, y: 128, width: 76, height: 44)
        let taskPath = SmartTeamPulsePath(role: roleFrame, task: taskFrame)
        let furtherTask = taskFrame.offsetBy(dx: 0, dy: 320)
        let furtherTaskPath = SmartTeamPulsePath(role: roleFrame, task: furtherTask)
        for (curve, target) in [(taskPath, taskFrame), (furtherTaskPath, furtherTask)] {
            precondition(curve.start.y == roleFrame.maxY)
            precondition(curve.start.x > roleFrame.minX && curve.start.x < target.minX)
            precondition(curve.end == CGPoint(x: target.minX, y: target.midY))
            precondition(curve.control1.x == curve.start.x && curve.control1.y > curve.start.y)
            precondition(curve.control2.x > roleFrame.minX && curve.control2.x < target.minX)
            precondition(curve.control2.y == curve.end.y)
        }

        for curve in [path, laterPath, taskPath, furtherTaskPath] {
            precondition(curve.sample(at: 0) == curve.start && curve.sample(at: 1) == curve.end)
            // Measure equal progress intervals with smaller chords to account for curvature.
            var previous = curve.start
            let distances: [CGFloat] = (0..<12).map { interval in
                var distance: CGFloat = 0
                for step in 1...16 {
                    let point = curve.sample(at: Double(interval * 16 + step) / 192)
                    distance += hypot(point.x - previous.x, point.y - previous.y)
                    previous = point
                }
                return distance
            }
            let average = distances.reduce(0, +) / CGFloat(distances.count)
            precondition(average > 0 && distances.allSatisfy { abs($0 - average) < average * 0.01 })
        }

        precondition(SmartTeamPulsePath.downProgress(at: 0, index: 0) == 0)
        precondition(SmartTeamPulsePath.downProgress(at: 0, index: 1) == 0.19)
        precondition(SmartTeamPulsePath.downProgress(at: 0.7, index: 0) == 0.5)
        precondition(SmartTeamPulsePath.downProgress(at: 1.4, index: 0) == 0)
        precondition(SmartTeamPulsePath.downProgress(at: 0.65, index: 0, period: 1.3) == 0.5)
        precondition(SmartTeamPulsePath.downProgress(at: 1.3, index: 0, period: 1.3) == 0)

        let started = Date(timeIntervalSinceReferenceDate: 0)
        let deadline = started.addingTimeInterval(2.2)
        func reverse(at elapsed: TimeInterval) -> Double {
            SmartTeamPulsePath.returnProgress(at: started.addingTimeInterval(elapsed), deadline: deadline) ?? -1
        }
        for (curve, period) in [(path, 1.4), (taskPath, 1.3)] {
            precondition(curve.sample(at: reverse(at: 0)) == curve.end)
            precondition(curve.sample(at: reverse(at: 1.1)) == curve.end)
            precondition(curve.sample(at: reverse(at: 2.19)).y < curve.start.y + 1)
            for fraction in [0.25, 0.5, 0.75] {
                let forward = SmartTeamPulsePath.downProgress(at: fraction * period, index: 0, period: period)
                precondition(matches(curve.sample(at: forward), curve.sample(at: reverse(at: (1 - fraction) * 1.1))))
            }
        }
        precondition(abs(reverse(at: 0.55) - 0.5) < 1e-8)
        precondition(reverse(at: 1.09) < 0.02)
        precondition(abs(reverse(at: 1.1) - 1) < 1e-8)
        precondition(abs(reverse(at: 1.65) - 0.5) < 1e-8)
        precondition(SmartTeamPulsePath.returnProgress(at: deadline, deadline: deadline) == nil)
        precondition(SmartTeamPulsePath.returnProgress(at: deadline.addingTimeInterval(1), deadline: deadline) == nil)
    }

    private static func require<T>(_ value: T?) throws -> T {
        guard let value else { throw CocoaError(.coderValueNotFound) }
        return value
    }

    private static let fixture = """
    {
      "run": {"id":"run-1","coordinator_provider":"codex","coordinator_session_id":"native-master",
              "coordinator_conversation_id":"conv-master","coordinator_run_id":"master-turn","cwd":"/workspace",
              "status":"active","revision":7,"team_id":"team-1"},
      "team": {"id":"team-1","name":"Release","description":"Ship the release","dispatch_mode":"auto_dispatch",
               "default_workspace_policy":"worktree","watchdog_timeout_secs":0,"members":[
        {"id":"dev","name":"Dev","provider":"claude","sort_order":2},
        {"id":"master","name":"Master","provider":"codex","is_manager":true,"sort_order":1,
         "role_description":"Coordinates the release","model":"model-m","reasoning_effort":"high","fast_mode":false,
         "permission_mode":"default","system_prompt":"Coordinate"},
        {"id":"review","name":"Review","provider":"claude","sort_order":3}]},
      "pending_plan": {"id":"plan-1","run_id":"run-1","team_id":"team-1","summary":"Build then verify",
                       "status":"pending","feedback":"Include tests","items":[
        {"task_key":"build","member_id":"dev","title":"Build","workspace_policy":"worktree"},
        {"task_key":"verify","member_id":"review","title":"Verify","spec":"Run tests","deps":["build"],"workspace_policy":"shared"}]},
      "tasks":[{"id":"task-2","title":"Verify","spec":"Run tests","member_id":"review","status":"dispatched",
                "deps":["task-1"],"result_summary":"Passed"}],
      "dispatches":[
        {"id":"dispatch-2","run_id":"run-1","task_id":"task-2","title":"Verify","spec":"Run tests","provider":"claude",
         "model":"model-r","reasoning_effort":"medium","permission_mode":"default","worktree_mode":"new",
         "worktree_path":"/worktree","worktree_branch":"release","worker_session_id":"conv-review","worker_run_id":"review-turn",
         "status":"waiting_answer","outcome":null,"summary":"Verifying","output":"Log","error":null,"progress_note":"Almost done",
         "files_modified":["test.swift"],"approval":null,"question":{"id":"question"},"cleared":false,
         "member_id":"review","member_name":"Review","rework_count":2},
        {"id":"dispatch-cleared","provider":"claude","worker_session_id":"conv-cleared","cleared":true},
        {"id":"dispatch-missing","provider":"claude","worker_session_id":null},
        {"id":"dispatch-same-1","provider":"codex","worker_session_id":"conv-same-id","status":"completed"},
        {"id":"dispatch-same-2","provider":"claude","worker_session_id":"conv-same-id","status":"completed"}],
      "live_org":{"team_id":"team-1","team_name":"Release","stage":"waiting_attention",
                  "manager":{"name":"Master","provider":"codex","model":"model-m","status":"pending_approval","status_label":"方案待审批"},
                  "roles":[{"member_id":"review","name":"Review","provider":"claude","model":"model-r","reasoning_effort":"medium",
                            "dispatch_id":"dispatch-2","conversation_id":"conv-review","status":"waiting_user","rework_count":2,
                            "worktree_branch":"release","needs_attention":true,"tasks":[
        {"task_id":"task-2","title":"Verify","status":"waiting_user","deps_titles":["Build"],"spec":"Run tests",
         "result_summary":"Passed","files_modified":["test.swift"],"rework_count":2}]}]}
    }
    """
}
