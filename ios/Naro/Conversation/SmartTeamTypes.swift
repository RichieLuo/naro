import Foundation
import CoreGraphics

struct TeamMemberPreset: Sendable, Equatable, Identifiable {
    let id: String
    let name: String
    let role: String
    let isManager: Bool
    let provider: String
    let model: String?
    let reasoningEffort: String?
    let fastMode: Bool?
    let permissionMode: String?
    let systemPrompt: String
    let order: Int

    init(_ value: JSON) {
        id = value["id"].string
        name = value["name"].string
        role = value["role_description"].string
        isManager = value["is_manager"].bool
        provider = value["provider"].string
        model = value["model"].optionalString
        reasoningEffort = value["reasoning_effort"].optionalString
        fastMode = value["fast_mode"].optionalBool
        permissionMode = value["permission_mode"].optionalString
        systemPrompt = value["system_prompt"].string
        order = value["sort_order"].int
    }
}

struct TeamPreset: Sendable, Equatable, Identifiable {
    let id: String
    let name: String
    let description: String
    let confirmBeforeDispatch: Bool
    let workspacePolicy: String
    let watchdogTimeoutSecs: Int
    let members: [TeamMemberPreset]

    var manager: TeamMemberPreset? { members.first(where: \.isManager) }
    var nonManagerMembers: [TeamMemberPreset] { members.filter { !$0.isManager } }
    var providers: [String] {
        var seen = Set<String>()
        return members.map(\.provider).filter { !$0.isEmpty && seen.insert($0).inserted }
    }

    init(_ value: JSON) {
        id = value["id"].string
        name = value["name"].string
        description = value["description"].string
        confirmBeforeDispatch = value["dispatch_mode"].string != "auto_dispatch"
        workspacePolicy = value["default_workspace_policy"].optionalString ?? "shared"
        watchdogTimeoutSecs = value["watchdog_timeout_secs"].optionalInt ?? 300
        // Use roster order, preserving payload order when older hosts omit sort_order.
        members = value["members"].array.map(TeamMemberPreset.init).sorted { $0.order < $1.order }
    }
}

struct TeamPlanItem: Sendable, Equatable, Identifiable {
    var id: String { taskKey }
    let taskKey: String
    let memberID: String
    let title: String
    let spec: String
    let deps: [String]
    let workspacePolicy: String

    init(_ value: JSON) {
        taskKey = value["task_key"].string
        memberID = value["member_id"].string
        title = value["title"].string
        spec = value["spec"].string
        deps = value["deps"].array.compactMap(\.optionalString)
        workspacePolicy = value["workspace_policy"].optionalString ?? "shared"
    }
}

struct TeamDispatchPlan: Sendable, Equatable, Identifiable {
    let id: String
    let runID: String
    let teamID: String
    let summary: String
    let items: [TeamPlanItem]
    let status: String
    let feedback: String?

    init(_ value: JSON) {
        id = value["id"].string
        runID = value["run_id"].string
        teamID = value["team_id"].string
        summary = value["summary"].string
        items = value["items"].array.map(TeamPlanItem.init)
        status = value["status"].string
        feedback = value["feedback"].optionalString
    }
}

struct TeamTaskNode: Sendable, Equatable, Identifiable {
    let id: String
    let title: String
    let spec: String
    let memberID: String?
    let status: String
    let deps: [String]
    let resultSummary: String?

    init(_ value: JSON) {
        id = value["id"].string
        title = value["title"].string
        spec = value["spec"].string
        memberID = value["member_id"].optionalString
        status = value["status"].string
        deps = value["deps"].array.compactMap(\.optionalString)
        resultSummary = value["result_summary"].optionalString
    }
}

struct TeamWorkerDispatch: Sendable, Equatable, Identifiable {
    let id: String
    let runID: String
    let taskID: String
    let title: String
    let spec: String
    let provider: String
    let model: String?
    let reasoningEffort: String?
    let permissionMode: String?
    let worktreeMode: String
    let worktreePath: String?
    let worktreeBranch: String?
    let workerSessionID: String?
    let workerRunID: String?
    let status: String
    let outcome: String?
    let summary: String
    let filesModified: [String]
    let output: String
    let error: String?
    let progressNote: String?
    let approval: JSON?
    let question: JSON?
    let cleared: Bool
    let memberID: String?
    let memberName: String?
    let reworkCount: Int

    var isLive: Bool {
        ["starting", "running", "waiting_approval", "waiting_answer", "waiting_user"].contains(status)
    }

    var needsAttention: Bool {
        ["waiting_approval", "waiting_user", "waiting_answer", "failed", "circuit_broken"].contains(status)
            || approval != nil || question != nil
    }

    var conversationIdentity: ConversationIdentity {
        .init(sessionID: workerSessionID, liveRunID: isLive ? workerRunID : nil,
              model: model, effort: reasoningEffort, permission: permissionMode)
    }

    struct ConversationIdentity: Equatable {
        let sessionID: String?
        let liveRunID: String?
        let model: String?
        let effort: String?
        let permission: String?
    }

    var memberSessionKey: String? {
        guard !cleared, !provider.isEmpty, let workerSessionID, !workerSessionID.isEmpty else { return nil }
        return "\(provider):\(workerSessionID)"
    }

    enum LegacyTranscript: Equatable {
        case fetchSnapshot(String)
        case summary

        var snapshotID: String? {
            if case let .fetchSnapshot(id) = self { return id }
            return nil
        }
    }

    func legacyTranscript(
        hasHistory: Bool, hasSnapshot: Bool, historyLoading: Bool, attemptedRunID: String?
    ) -> LegacyTranscript? {
        guard !cleared, workerSessionID == nil, !hasHistory, !hasSnapshot, !historyLoading else { return nil }
        if let workerRunID, !workerRunID.isEmpty, workerRunID != attemptedRunID {
            return .fetchSnapshot(workerRunID)
        }
        return .summary
    }

    init(_ value: JSON) {
        id = value["id"].string
        runID = value["run_id"].string
        taskID = value["task_id"].string
        title = value["title"].string
        spec = value["spec"].string
        provider = value["provider"].string
        model = value["model"].optionalString
        reasoningEffort = value["reasoning_effort"].optionalString
        permissionMode = value["permission_mode"].optionalString
        worktreeMode = value["worktree_mode"].optionalString ?? "current"
        worktreePath = value["worktree_path"].optionalString
        worktreeBranch = value["worktree_branch"].optionalString
        workerSessionID = value["worker_session_id"].optionalString
        workerRunID = value["worker_run_id"].optionalString
        status = value["status"].string
        outcome = value["outcome"].optionalString
        summary = value["summary"].string
        filesModified = value["files_modified"].array.compactMap(\.optionalString)
        output = value["output"].string
        error = value["error"].optionalString
        progressNote = value["progress_note"].optionalString
        approval = value["approval"].isNull ? .none : .some(value["approval"])
        question = value["question"].isNull ? .none : .some(value["question"])
        cleared = value["cleared"].bool
        memberID = value["member_id"].optionalString
        memberName = value["member_name"].optionalString
        reworkCount = value["rework_count"].int
    }
}

struct LiveOrgTask: Sendable, Equatable, Identifiable {
    var id: String { taskID }
    let taskID: String
    let title: String
    let status: String
    let depsTitles: [String]
    let spec: String?
    let resultSummary: String?
    let filesModified: [String]
    let reworkCount: Int

    init(_ value: JSON) {
        taskID = value["task_id"].string
        title = value["title"].string
        status = value["status"].string
        depsTitles = value["deps_titles"].array.compactMap(\.optionalString)
        spec = value["spec"].optionalString
        resultSummary = value["result_summary"].optionalString
        filesModified = value["files_modified"].array.compactMap(\.optionalString)
        reworkCount = value["rework_count"].int
    }
}

struct LiveOrgRole: Sendable, Equatable, Identifiable {
    var id: String { memberID }
    let memberID: String
    let name: String
    let provider: String
    let model: String?
    let reasoningEffort: String?
    let dispatchID: String?
    let conversationID: String?
    let status: String
    let reworkCount: Int
    let worktreeBranch: String?
    let needsAttention: Bool
    let tasks: [LiveOrgTask]

    var isExecuting: Bool { status == "working" || status == "reworking" }

    init(_ value: JSON) {
        memberID = value["member_id"].string
        name = value["name"].string
        provider = value["provider"].string
        model = value["model"].optionalString
        reasoningEffort = value["reasoning_effort"].optionalString
        dispatchID = value["dispatch_id"].optionalString
        conversationID = value["conversation_id"].optionalString
        status = value["status"].string
        reworkCount = value["rework_count"].int
        worktreeBranch = value["worktree_branch"].optionalString
        needsAttention = value["needs_attention"].bool
        tasks = value["tasks"].array.map(LiveOrgTask.init)
    }
}

struct LiveOrgManager: Sendable, Equatable, Identifiable {
    var id: String { "master" }
    let name: String
    let provider: String
    let model: String?
    let status: String
    let statusLabel: String

    init(name: String, provider: String, model: String?, status: String, statusLabel: String) {
        self.name = name.isEmpty ? "Master" : name
        self.provider = provider
        self.model = model
        self.status = status
        self.statusLabel = statusLabel
    }

    init(_ value: JSON) {
        self.init(name: value["name"].string, provider: value["provider"].optionalString ?? "codex",
                  model: value["model"].optionalString, status: value["status"].string,
                  statusLabel: value["status_label"].string)
    }
}

struct LiveTeamOrg: Sendable, Equatable, Identifiable {
    var id: String { teamID ?? teamName }
    let teamID: String?
    let teamName: String
    let stage: String
    let manager: LiveOrgManager
    let roles: [LiveOrgRole]

    private init(teamID: String?, teamName: String, stage: String, manager: LiveOrgManager, roles: [LiveOrgRole]) {
        self.teamID = teamID
        self.teamName = teamName
        self.stage = stage
        self.manager = manager
        self.roles = roles
    }

    init(_ value: JSON) {
        self.init(teamID: value["team_id"].optionalString, teamName: value["team_name"].string,
                  stage: value["stage"].string, manager: LiveOrgManager(value["manager"]),
                  roles: value["roles"].array.map(LiveOrgRole.init))
    }

    static func planningOnly(team: TeamPreset, managerActive: Bool) -> Self {
        let master = team.manager
        return Self(
            teamID: team.id.isEmpty ? nil : team.id, teamName: team.name, stage: "planning",
            manager: .init(name: master?.name.trimmingCharacters(in: .whitespacesAndNewlines) ?? "",
                           provider: master?.provider ?? "codex", model: master?.model, status: "planning",
                           statusLabel: managerActive ? "需求沟通中" : "等待开始"),
            roles: []
        )
    }
}

struct TeamRunSnapshot: Sendable, Equatable, Identifiable {
    var id: String { runID }
    let runID: String
    let coordinatorProvider: String
    let coordinatorSessionID: String?
    let coordinatorConversationID: String?
    let coordinatorRunID: String?
    let cwd: String
    let status: String
    let revision: Int
    let teamID: String?
    let team: TeamPreset?
    let pendingPlan: TeamDispatchPlan?
    let tasks: [TeamTaskNode]
    let dispatches: [TeamWorkerDispatch]
    let liveOrg: LiveTeamOrg?

    var isTeamRun: Bool { teamID != nil || team != nil || pendingPlan != nil }
    var memberSessionKeys: Set<String> { Set(dispatches.compactMap(\.memberSessionKey)) }

    init(_ value: JSON) {
        let run = value["run"]
        runID = run["id"].string
        coordinatorProvider = run["coordinator_provider"].string
        coordinatorSessionID = run["coordinator_session_id"].optionalString
        coordinatorConversationID = run["coordinator_conversation_id"].optionalString
        coordinatorRunID = run["coordinator_run_id"].optionalString
        cwd = run["cwd"].string
        status = run["status"].string
        revision = run["revision"].int
        team = value["team"].isNull ? nil : TeamPreset(value["team"])
        pendingPlan = value["pending_plan"].isNull ? nil : TeamDispatchPlan(value["pending_plan"])
        tasks = value["tasks"].array.map(TeamTaskNode.init)
        dispatches = value["dispatches"].array.map(TeamWorkerDispatch.init)
        liveOrg = value["live_org"].isNull ? nil : LiveTeamOrg(value["live_org"])
        teamID = [run["team_id"].optionalString, team?.id, liveOrg?.teamID, pendingPlan?.teamID]
            .compactMap { $0 }.first { !$0.isEmpty }
    }
}

struct TeamRunSummary: Sendable, Equatable, Identifiable {
    let id: String
    let anyLive: Bool
    let needsAttention: Bool
    let completed: Bool
    let teamName: String?

    init(snapshot: TeamRunSnapshot, teamName: String? = nil) {
        id = snapshot.id
        anyLive = snapshot.coordinatorRunID != nil || snapshot.dispatches.contains(where: \.isLive)
        needsAttention = snapshot.pendingPlan?.status == "pending" || snapshot.dispatches.contains(where: \.needsAttention)
        completed = !anyLive && !needsAttention
        self.teamName = [snapshot.team?.name, teamName, snapshot.liveOrg?.teamName]
            .compactMap { $0 }.first { !$0.isEmpty }
    }
}

enum SmartTeamStatusKind: Sendable, Equatable {
    case working, reworking, waiting, failed, completed, idle

    static func org(_ status: String, needsAttention: Bool) -> Self {
        if status == "failed" { return .failed }
        if needsAttention || ["waiting_approval", "waiting_user", "waiting_answer"].contains(status) {
            return .waiting
        }
        switch status {
        case "working": return .working
        case "reworking": return .reworking
        case "completed": return .completed
        default: return .idle
        }
    }
}

enum SmartTeamOrgTabStatus: Sendable, Equatable {
    case waiting(Int), completed, working(Int), coordinating, planning

    static func resolve(_ org: LiveTeamOrg?) -> Self {
        guard let org else { return .planning }
        let waiting = org.roles.count(where: {
            $0.needsAttention || SmartTeamStatusKind.org($0.status, needsAttention: false) == .waiting
        })
        if waiting > 0 { return .waiting(waiting) }
        if org.stage == "completed" { return .completed }
        let working = org.roles.count(where: \.isExecuting)
        if working > 0 { return .working(working) }
        return org.roles.isEmpty ? .planning : .coordinating
    }
}

enum SmartTeamLabels: String, Sendable {
    case working = "工作中"
    case reworking = "返工中"
    case awaitingApproval = "待审批"
    case awaitingAnswer = "待回答"
    case awaitingPrerequisites = "等待前置"
    case failed = "异常"
    case completed = "已完成"
    case idle = "空闲"
    case inProgress = "进行中"
    case ready = "就绪"
    case pendingPrerequisites = "待前置"
    case done = "完成"
    case stopped = "停止"

    static func role(_ status: String) -> Self {
        switch status {
        case "working": return .working
        case "reworking": return .reworking
        case "waiting_approval": return .awaitingApproval
        case "waiting_user", "waiting_answer": return .awaitingAnswer
        case "waiting_deps": return .awaitingPrerequisites
        case "failed": return .failed
        case "completed": return .completed
        default: return .idle
        }
    }

    static func task(_ status: String) -> Self {
        switch status {
        case "working": return .inProgress
        case "ready": return .ready
        case "waiting_deps": return .pendingPrerequisites
        case "completed": return .done
        default:
            let label = role(status)
            return label == .idle ? .stopped : label
        }
    }
}

struct SmartTeamTaskLocator: Sendable, Equatable {
    let taskID: String
    let title: String

    static func liveMessageID(_ entry: JSON) -> String { "live-task-\(entry["id"].string)" }

    func messageID(history: [JSON], snapshot: JSON?) -> String? {
        let live = snapshot.map { snapshot in
            [snapshot] + snapshot["follow_ups"].array.filter { $0["delivery"].string == "sent" }
        } ?? []
        let messages = history + live.map { ["role": "user", "text": $0["prompt"]] }
        guard let index = findTeamTaskMessageIndex(messages: messages, taskID: taskID, title: title) else { return nil }
        return index < history.count ? "history-\(index)" : Self.liveMessageID(live[index - history.count])
    }
}

struct SmartTeamTaskDetail: Sendable, Equatable, Identifiable {
    var id: String { task.taskID }
    let dispatchID: String?
    let isUndispatched: Bool
    let memberID: String
    let roleName: String
    let task: LiveOrgTask

    init(role: LiveOrgRole, task: LiveOrgTask, dispatches: [TeamWorkerDispatch]) {
        memberID = role.memberID
        roleName = role.name
        self.task = task
        let matching = dispatches.last { !$0.cleared && $0.taskID == task.taskID }
        let awaitsDispatch = ["waiting_deps", "ready", "pending"].contains(task.status)
        // A reused member conversation can contain older tasks whose dispatch was updated in place.
        dispatchID = [matching?.id, awaitsDispatch ? nil : role.dispatchID]
            .compactMap { $0 }.first { !$0.isEmpty }
        isUndispatched = awaitsDispatch && dispatchID == nil
    }
}

struct SmartTeamMasterDirective: Sendable, Equatable {
    enum Kind: Sendable, Equatable { case dispatch, rework, instruction, answer }

    let kind: Kind
    let title: String?
    let body: String

    var summary: String { smartTeamMarkdownSummary(body) }

    static func parse(_ text: String) -> Self? {
        guard let firstBreak = text.firstIndex(where: \.isNewline) else { return nil }
        let payload = text[text.index(after: firstBreak)...]
        switch text[..<firstBreak] {
        case "[Naro Dispatched Worker]":
            let lines = payload.split(omittingEmptySubsequences: false, whereSeparator: \.isNewline)
            let taskStart = lines.firstIndex(of: "=== TASK ===") ?? lines.endIndex
            let title = lines[..<taskStart].lazy.compactMap { line in
                line.wholeMatch(of: #/- Task: (.+) \(`[^`]+`\)/#).map { smartTeamMarkdownSummary(String($0.1)) }
            }.first
            let body = lines.dropFirst(taskStart + 1).joined(separator: "\n")
            return Self(kind: .dispatch, title: title, body: cleanBody(body[...]))
        case "[Master 返工要求]":
            return Self(kind: .rework, title: nil,
                        body: cleanBody(payload, footer: "请按上述要求修改，完成后重新调用 naro_worker_done 汇报。"))
        case "[Coordinator Message]":
            return Self(kind: .instruction, title: nil,
                        body: cleanBody(payload, footer: "When finished, report via `naro_worker_done`."))
        case "[Coordinator Answer to your question]":
            return Self(kind: .answer, title: nil,
                        body: cleanBody(payload, footer: "Continue your task and report via `naro_worker_done` when finished."))
        default:
            return nil
        }
    }

    private static func cleanBody(_ payload: Substring, footer: String? = nil) -> String {
        let lines = payload.split(omittingEmptySubsequences: false, whereSeparator: \.isNewline)
        let content = lines.drop(while: { $0.allSatisfy(\.isWhitespace) })
        guard let last = content.lastIndex(where: { !$0.allSatisfy(\.isWhitespace) }) else { return "" }
        if let footer, content[last] == footer {
            let body = content[..<last]
            guard let end = body.lastIndex(where: { !$0.allSatisfy(\.isWhitespace) }) else { return "" }
            return body[...end].joined(separator: "\n")
        }
        return content[...last].joined(separator: "\n")
    }
}

struct SmartTeamWakeNotice: Sendable, Equatable {
    enum Kind: Sendable, Equatable {
        case completed, failed, question, escalation, planRejected, userIntervention, watchdogAlert, update
    }

    struct Report: Sendable, Equatable {
        let kind: Kind
        let title: String
        var memberName: String?
        let fromUser: Bool
        var files: [String] = []
        var worktreeBranch: String?
        var body = ""

        var summary: String { SmartTeamWakeNotice.plainText(body) }
    }

    let reports: [Report]
    let unlockedTasks: [String]

    private static let marker = "[Naro Orchestration Wake — Incoming Worker Updates]"

    static func parse(_ text: String) -> Self? {
        guard text.hasPrefix(marker) else { return nil }
        let lines = text.split(omittingEmptySubsequences: false, whereSeparator: \.isNewline)
        guard lines.first == Substring(marker) else { return nil }

        var reports: [Report] = []
        var current: Report?
        var body: [String] = []
        var unlockedTasks: [String] = []
        var readsUnlockedTasks = false

        func finishReport() {
            if var report = current {
                report.body = body.joined(separator: "\n").trimmingCharacters(in: .whitespacesAndNewlines)
                reports.append(report)
            }
            current = nil
            body.removeAll(keepingCapacity: true)
        }

        for rawLine in lines.dropFirst() {
            let line = rawLine.trimmingCharacters(in: .whitespaces)
            if line.hasPrefix("Still running (") || line.hasPrefix("Handle any questions/unblocked tasks")
                || line.hasPrefix("All dispatched workers have now settled") { break }

            if line == "### Unblocked Ready DAG Tasks" {
                finishReport()
                readsUnlockedTasks = true
            } else if readsUnlockedTasks {
                if let task = line.wholeMatch(of: #/-\s+`task[_-][^`]+`:\s*(.+)/#) {
                    unlockedTasks.append(plainText(String(task.1)))
                }
            } else if let header = line.wholeMatch(of: #/### \[([^\]]+)\] (.*) \(`([^`]*)`\)/#) {
                finishReport()
                let tag = header.1.components(separatedBy: " (")[0]
                let subject = String(header.2)
                let kind: Kind
                switch tag {
                case "WORKER DONE": kind = subject.hasPrefix("Failed:") ? .failed : .completed
                case "WORKER QUESTION": kind = .question
                case "WORKER ESCALATION": kind = .escalation
                case "PLAN REJECTED": kind = .planRejected
                case "USER INTERVENTION": kind = .userIntervention
                case "WATCHDOG ALERT": kind = .watchdogAlert
                default: kind = .update
                }
                let title = value(after: ["Completed:", "Failed:", "Question from ", "Worker exited with error:",
                                         "用户插话更新：", "静默巡检提醒："], in: subject) ?? subject
                current = Report(kind: kind, title: plainText(title), fromUser: header.3 == "user")
            } else if current != nil {
                if line == marker || line.hasPrefix("- message_id:") || line.hasPrefix("Dispatch ID:")
                    || (current?.kind == .escalation && ["Status: failed", "Status: circuit_broken"].contains(line))
                    || line.hasPrefix("请调用 `naro_member_inspect` 查看该成员") { continue }
                if let member = value(after: ["- 成员:", "- 成员："], in: line) {
                    let name = member.replacingOccurrences(of: #"\s+\(`[^`]*`\)$"#, with: "", options: .regularExpression)
                    current?.memberName = readableName(name)
                } else if let files = value(after: ["- 改动文件:", "- 改动文件：", "改动文件：", "Files modified:"], in: line) {
                    let paths = files.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces.union(CharacterSet(charactersIn: "`"))) }
                    for path in paths where !path.isEmpty && current?.files.contains(path) == false {
                        current?.files.append(path)
                    }
                } else if let branch = value(after: ["- Worktree 分支:", "- Worktree 分支：", "Worktree 分支：", "Worktree branch:"], in: line) {
                    current?.worktreeBranch = branch.trimmingCharacters(in: CharacterSet(charactersIn: "`"))
                } else {
                    var content = cleanInternalMarkers(String(rawLine))
                    if let member = line.firstMatch(of: #/^成员「([^」]+)」（member_id: `[^`]*`，dispatch_id: `[^`]*`）/#) {
                        current?.memberName = readableName(String(member.1))
                        if current?.memberName == nil {
                            content = content.replacingOccurrences(of: "成员「\(member.1)」", with: "成员")
                        }
                    }
                    body.append(content)
                }
            }
        }
        finishReport()
        return Self(reports: reports, unlockedTasks: unlockedTasks)
    }

    private static func value(after prefixes: [String], in line: String) -> String? {
        guard let prefix = prefixes.first(where: { line.hasPrefix($0) }) else { return nil }
        return line.dropFirst(prefix.count).trimmingCharacters(in: .whitespaces)
    }

    private static func readableName(_ name: String) -> String? {
        let name = plainText(name)
        return name.isEmpty || name.hasPrefix("dispatch:") || name == "unknown member"
            || name.wholeMatch(of: #/(?:m|member|mem|tm|disp)[_-][a-f0-9]{8,}(?:_[0-9]+)?/#) != nil ? nil : name
    }

    private static func cleanInternalMarkers(_ text: String) -> String {
        text.replacingOccurrences(of: #"\s*\(`dispatch:[^`]*`\)|（member_id: `[^`]*`，dispatch_id: `[^`]*`）"#,
                                  with: "", options: .regularExpression)
    }

    private static func plainText(_ text: String) -> String {
        smartTeamMarkdownSummary(cleanInternalMarkers(text))
    }
}

private func smartTeamMarkdownSummary(_ text: String) -> String {
    let lines = text.split(whereSeparator: \.isNewline).compactMap { line -> String? in
        let line = line.trimmingCharacters(in: .whitespaces)
        guard !line.hasPrefix("```") && !line.hasPrefix("~~~"),
              line.wholeMatch(of: #/[-:|\s]+|\*{3,}|_{3,}|=+/#) == nil else { return nil }
        var stripped = line.replacingOccurrences(of: #"^(?:(?:#{1,6}|>|[-*+]|[0-9]+[.)]|\[[ xX]\])\s+)+"#,
                                                  with: "", options: .regularExpression)
        if stripped.hasPrefix("|"), stripped.hasSuffix("|") {
            stripped = stripped.split(separator: "|").map { $0.trimmingCharacters(in: .whitespaces) }
                .filter { !$0.isEmpty }.joined(separator: " · ")
        }
        let inline = try? AttributedString(markdown: stripped, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace))
        return inline.map { String($0.characters) } ?? stripped
    }
    return lines.joined(separator: " ").trimmingCharacters(in: .whitespaces)
}

struct SmartTeamPulsePath: Sendable {
    let start: CGPoint
    let control1: CGPoint
    let control2: CGPoint
    let end: CGPoint
    private let cumulativeLengths: [CGFloat]
    private static let subdivisionCount = 64

    init(master: CGRect, role: CGRect, roleIndex: Int, roleCount: Int) {
        let intervals = CGFloat(max(1, roleCount - 1))
        let fan = CGFloat(roleIndex) / intervals
        let stagger = min(intervals * 5, 28, max(0, master.height - 28)) * fan
        let start = CGPoint(x: master.minX, y: master.maxY - min(14, master.height / 2) - stagger)
        let end = CGPoint(x: role.minX, y: role.midY)
        // Later roles use more of the left gutter as they pass the cards above them.
        let bendX = min(start.x, end.x) * (0.55 - 0.30 * fan)
        self.init(start: start, control1: CGPoint(x: bendX, y: start.y),
                  control2: CGPoint(x: bendX, y: end.y), end: end)
    }

    init(role: CGRect, task: CGRect) {
        let inset = task.minX - role.minX
        let start = CGPoint(x: role.minX + inset * 0.32, y: role.maxY)
        let end = CGPoint(x: task.minX, y: task.midY)
        self.init(start: start, control1: CGPoint(x: start.x, y: start.y + (end.y - start.y) * 0.74),
                  control2: CGPoint(x: end.x - inset * 0.43, y: end.y), end: end)
    }

    init(start: CGPoint, control1: CGPoint, control2: CGPoint, end: CGPoint) {
        self.start = start
        self.control1 = control1
        self.control2 = control2
        self.end = end

        // Cache the arc-length approximation before the animation starts.
        var lengths: [CGFloat] = [0]
        lengths.reserveCapacity(Self.subdivisionCount + 1)
        var previous = start
        var length: CGFloat = 0
        for index in 1...Self.subdivisionCount {
            let t = CGFloat(index) / CGFloat(Self.subdivisionCount)
            let point = Self.evaluate(at: t, start: start, control1: control1, control2: control2, end: end)
            length += hypot(point.x - previous.x, point.y - previous.y)
            lengths.append(length)
            previous = point
        }
        cumulativeLengths = lengths
    }

    func sample(at progress: Double) -> CGPoint {
        guard progress > 0 else { return start }
        guard progress < 1 else { return end }
        let distance = CGFloat(progress) * cumulativeLengths[Self.subdivisionCount]
        guard distance > 0 else { return start }

        var lower = 0
        var upper = Self.subdivisionCount
        while upper - lower > 1 {
            let middle = (lower + upper) / 2
            if cumulativeLengths[middle] < distance {
                lower = middle
            } else {
                upper = middle
            }
        }
        let fraction = (distance - cumulativeLengths[lower]) / (cumulativeLengths[upper] - cumulativeLengths[lower])
        let t = (CGFloat(lower) + fraction) / CGFloat(Self.subdivisionCount)
        return Self.evaluate(at: t, start: start, control1: control1, control2: control2, end: end)
    }

    private static func evaluate(at t: CGFloat, start: CGPoint, control1: CGPoint, control2: CGPoint, end: CGPoint) -> CGPoint {
        let remaining = 1 - t
        let firstWeight = 3 * remaining * remaining * t
        let secondWeight = 3 * remaining * t * t
        let endWeight = t * t * t
        return CGPoint(
            x: start.x + firstWeight * (control1.x - start.x) + secondWeight * (control2.x - start.x) + endWeight * (end.x - start.x),
            y: start.y + firstWeight * (control1.y - start.y) + secondWeight * (control2.y - start.y) + endWeight * (end.y - start.y)
        )
    }

    static func downProgress(at time: TimeInterval, index: Int, period: TimeInterval = 1.4) -> Double {
        let phase = time / period + Double(index) * 0.19
        return phase - floor(phase)
    }

    static func returnProgress(at date: Date, deadline: Date) -> Double? {
        let remaining = deadline.timeIntervalSince(date)
        guard remaining > 0 else { return nil }
        let phase = max(0, 1 - remaining / TeamOrgRoleStatusTracker.pulseDuration) * 2
        return 1 - (phase - floor(phase))
    }
}

func findTeamTaskMessageIndex(messages: [JSON], taskID: String, title: String) -> Int? {
    func firstUserMessage(matching matches: (String) -> Bool) -> Int? {
        messages.firstIndex { $0["role"].string == "user" && matches($0["text"].string) }
    }
    if !taskID.isEmpty {
        if let exact = firstUserMessage(matching: { $0.contains("(`\(taskID)`)") }) { return exact }
        // A bare ID is a token, not a prefix of another task's ID (e.g. task-20).
        let pattern = "(?<![\\p{L}\\p{N}_-])" + NSRegularExpression.escapedPattern(for: taskID) + "(?![\\p{L}\\p{N}_-])"
        if let bare = firstUserMessage(matching: { $0.range(of: pattern, options: .regularExpression) != nil }) { return bare }
    }
    return title.isEmpty ? nil : firstUserMessage(matching: { $0.contains(title) })
}

struct TeamOrgRoleStatusTracker: Equatable, Sendable {
    enum Node: Hashable, Sendable {
        case role(String), task(String)
    }

    static let pulseDuration: TimeInterval = 2.2
    private var statuses: [String: [Node: String]] = [:]
    private(set) var deadlines: [String: [Node: Date]] = [:]

    mutating func trackOrgRoleStatuses(_ snapshots: [TeamRunSnapshot], now: Date) {
        var next: [String: [Node: String]] = [:]
        var pulses: [String: [Node: Date]] = [:]

        func track(_ node: Node, status: String, runID: String) {
            next[runID, default: [:]][node] = status
            guard status == "completed" else { return }
            if let previous = statuses[runID]?[node],
               previous == "working" || previous == "reworking" || previous.hasPrefix("waiting_")
                || (previous == "ready" && node.isTask) {
                pulses[runID, default: [:]][node] = now.addingTimeInterval(Self.pulseDuration)
            } else if let deadline = deadlines[runID]?[node], deadline > now {
                pulses[runID, default: [:]][node] = deadline
            }
        }

        for snapshot in snapshots {
            guard let org = snapshot.liveOrg else { continue }
            for role in org.roles {
                track(.role(role.id), status: role.status, runID: snapshot.runID)
                for task in role.tasks where !task.id.isEmpty {
                    track(.task(task.id), status: task.status, runID: snapshot.runID)
                }
            }
        }
        statuses = next
        deadlines = pulses
    }
}

private extension TeamOrgRoleStatusTracker.Node {
    var isTask: Bool {
        if case .task = self { return true }
        return false
    }
}
