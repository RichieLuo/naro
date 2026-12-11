import Foundation
import Observation

@MainActor @Observable
final class ConversationCollaborationStore {
    unowned let client: NaroClient
    private(set) var records: [ConversationCollaboration] = []
    private(set) var capabilities: JSON?
    private(set) var permissions: JSON?
    private(set) var catalogs: [String: JSON] = [:]
    private(set) var savedProfiles: [ConversationHelperProfile] = []
    private(set) var profilesLoaded = false
    private(set) var profileError: String?
    private(set) var error: String?
    private(set) var configurationError: String?
    private(set) var accessError: String?
    private(set) var accessRevision = 0
    private(set) var mutating = false
    private var scope: String?
    @ObservationIgnored private var runsRequest: Task<Void, Never>?
    @ObservationIgnored private var teamsRequest: Task<Void, Never>?
    private var bindingsRevision = 0
    private(set) var teams: [TeamPreset] = []
    private(set) var teamsError: String?
    private(set) var sessionTeamBindings: [String: String] = [:]
    private(set) var teamRuns: [TeamRunSnapshot] = []
    private var orgRoleStatusTracker = TeamOrgRoleStatusTracker()
    private var configurationRevision = 0
    private var mutations: [String: ConversationHelperMutation] = [:]
    private struct MemberIdentity: Equatable {
        let sessionKey: String?
        let runID: String?
    }
    @ObservationIgnored private var knownMemberDispatches: [String: MemberIdentity] = [:]
    private(set) var memberSessionKeys = Set<String>()
    private(set) var memberRunIDs = Set<String>()
    struct SafetyControl: Identifiable, Equatable {
        let id: String
        let selection: ConversationCollaborationSelection
        let approvals: [JSON]
    }
    private(set) var safetyControls: [SafetyControl] = []

    init(client: NaroClient) { self.client = client; scope = client.historyCacheScope }

    func matching(_ selection: ConversationCollaborationSelection) -> [ConversationCollaboration] {
        guard scope == client.historyCacheScope, accessError == nil else { return [] }
        return records.filter(selection.contains)
    }

    func record(_ id: String) -> ConversationCollaboration? {
        guard scope == client.historyCacheScope, accessError == nil else { return nil }
        return records.first { $0.id == id }
    }

    func reusable(_ selection: ConversationCollaborationSelection) -> ConversationHelperAuthorization? {
        guard let latest = matching(selection).first, latest.reusable else { return nil }
        return ConversationHelperAuthorization(latest.data["authorization"])
    }

    func resetScopeIfNeeded() {
        guard scope != client.historyCacheScope else { return }
        invalidate(nil)
        scope = client.historyCacheScope
        knownMemberDispatches = [:]; memberSessionKeys = []; memberRunIDs = []; safetyControls = []
    }

    func invalidate(_ message: String?) {
        if !records.isEmpty {
            safetyControls = records.filter(\.canStop).map { record in
                .init(
                    id: record.id,
                    selection: .init(
                        provider: record.data["parent_provider"].string,
                        sessionID: record.data["parent_session_id"].optionalString,
                        runID: record.data["parent_run_id"].optionalString
                    ),
                    approvals: record.helpers.filter { !$0["approval"]["id"].string.isEmpty }.map {
                        ["helper_id": $0["id"], "approval_id": $0["approval"]["id"]]
                    }
                )
            }
        }
        accessRevision += 1; configurationRevision += 1
        records = []; capabilities = nil; permissions = nil; catalogs = [:]; mutations = [:]
        savedProfiles = []; profilesLoaded = false; profileError = nil
        runsRequest?.cancel(); runsRequest = nil
        teamsRequest?.cancel(); teamsRequest = nil
        teams = []; teamsError = message; sessionTeamBindings = [:]; teamRuns = []
        orgRoleStatusTracker = .init()
        error = message; configurationError = nil; accessError = message
    }

    private func current(_ scope: String?, _ revision: Int) -> Bool {
        scope == self.scope && scope == client.historyCacheScope && revision == accessRevision
    }

    private func revoked(_ problem: Error, scope: String?, revision: Int) -> Bool {
        guard let problem = problem as? NaroProblem, problem.status == 401 || problem.status == 403 else { return false }
        if current(scope, revision) { invalidate(problem.localizedDescription) }
        return true
    }

    func refresh(afterMutation: Bool = false) async {
        resetScopeIfNeeded()
        guard client.paired, client.collaborationRemoteAccessAllowed != false else { return }
        let scope = scope, revision = accessRevision
        if let runsRequest {
            await runsRequest.value
            // An already-running GET may have been sent before the mutation.
            guard afterMutation, current(scope, revision), !Task.isCancelled else { return }
        }
        if let runsRequest { await runsRequest.value; return }
        // Keep the owner alive even if a shared refresh outlives its original caller.
        let task = Task { [self, client] in
            defer { if current(scope, revision) { runsRequest = nil } }
            do {
                let reply = try await client.request("/orchestration/runs", quiet: true)
                guard current(scope, revision), !Task.isCancelled, let values = reply.optionalArray else { return }
                var byID = Dictionary(teamRuns.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
                var legacy = Dictionary(records.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
                var seen = Set<String>()
                var snapshots: [TeamRunSnapshot] = []
                var projected: [ConversationCollaboration] = []
                for value in values {
                    let run = TeamRunSnapshot(value)
                    guard !run.id.isEmpty, seen.insert(run.id).inserted else { continue }
                    if (byID[run.id]?.revision ?? -1) <= run.revision {
                        byID[run.id] = run
                        legacy[run.id] = Self.projectRunSnapshot(value)
                    }
                    if let snapshot = byID[run.id] { snapshots.append(snapshot) }
                    if let record = legacy[run.id] { projected.append(record) }
                }
                if records != projected { records = projected }
                if teamRuns != snapshots { teamRuns = snapshots }
                trackOrgRoleStatuses(snapshots, now: .now)
                rememberMembers(snapshots); error = nil; accessError = nil
                profilesLoaded = true
            } catch is CancellationError {
            } catch {
                if revoked(error, scope: scope, revision: revision) { return }
                if current(scope, revision) { self.error = error.localizedDescription }
            }
        }
        runsRequest = task
        await task.value
    }

    func refreshTeams() async {
        resetScopeIfNeeded()
        guard client.paired, client.collaborationRemoteAccessAllowed != false else { return }
        if let teamsRequest { await teamsRequest.value; return }
        let scope = scope, revision = accessRevision, bindingsRevision = bindingsRevision
        let task = Task { [self, client] in
            defer { if current(scope, revision) { teamsRequest = nil } }
            do {
                let reply = try await client.request("/orchestration/teams", quiet: true)
                guard current(scope, revision), !Task.isCancelled else { return }
                guard let values = reply["teams"].optionalArray else { throw NaroProblem("电脑端返回的智能团队列表无效。") }
                let presets = values.map(TeamPreset.init).filter { !$0.id.isEmpty }
                if teams != presets { teams = presets }
                if bindingsRevision == self.bindingsRevision, let values = reply["bindings"].optionalArray {
                    let bindings = Dictionary(values.compactMap { binding -> (String, String)? in
                        guard let key = ConversationCollaboration.sessionKey(provider: binding["provider"].string,
                                                                            session: binding["session_id"].string),
                              let id = binding["team_id"].optionalString, !id.isEmpty else { return nil }
                        return (key, id)
                    }, uniquingKeysWith: { first, _ in first })
                    if sessionTeamBindings != bindings { sessionTeamBindings = bindings }
                }
                teamsError = nil
            } catch is CancellationError {
            } catch {
                if revoked(error, scope: scope, revision: revision) { return }
                if current(scope, revision) { teamsError = error.localizedDescription }
            }
        }
        teamsRequest = task
        await task.value
    }

    func bindTeam(provider: String, sessionID: String, teamID: String) async throws {
        resetScopeIfNeeded()
        guard client.paired, client.collaborationRemoteAccessAllowed != false else {
            throw NaroProblem(accessError ?? "无法访问智能团队。")
        }
        guard !mutating, !teamID.isEmpty,
              let key = ConversationCollaboration.sessionKey(provider: provider, session: sessionID) else {
            throw NaroProblem("暂时无法绑定团队，请稍后再试。")
        }
        mutating = true
        defer { mutating = false }
        let scope = scope, revision = accessRevision
        do {
            // The current host calls the conversation anchor session_id in this endpoint.
            let reply = try await client.request("/orchestration/teams/bind", body: [
                "provider": .text(provider), "session_id": .text(sessionID),
                "conversation_id": .text(sessionID), "team_id": .text(teamID)
            ])
            guard current(scope, revision) else { throw CancellationError() }
            guard reply["binding"]["team_id"].string == teamID else { throw NaroProblem("电脑端未确认团队绑定。") }
            bindingsRevision += 1
            sessionTeamBindings[key] = teamID
            await refresh(afterMutation: true)
        } catch {
            _ = revoked(error, scope: scope, revision: revision)
            throw error
        }
    }

    func teamRun(provider: String, conversationID: String?) -> TeamRunSnapshot? {
        guard let conversationID, !conversationID.isEmpty, scope == client.historyCacheScope, accessError == nil else { return nil }
        return teamRuns.first { $0.isTeamRun && $0.coordinatorProvider == provider && $0.coordinatorConversationID == conversationID }
            ?? teamRuns.first { $0.isTeamRun && $0.coordinatorConversationID == conversationID }
            ?? teamRuns.first { $0.isTeamRun && $0.coordinatorProvider == provider && $0.coordinatorSessionID == conversationID }
    }

    func effectiveTeamID(provider: String, conversationID: String?, selectedTeamID: String? = nil) -> String? {
        guard scope == client.historyCacheScope, accessError == nil else { return nil }
        if let selectedTeamID { return selectedTeamID }
        if let conversationID, !conversationID.isEmpty {
            // Naro conversation IDs are shared across engines; the provider can change mid-session.
            if let id = sessionTeamBindings["\(provider):\(conversationID)"] { return id }
            if let id = teamRun(provider: provider, conversationID: conversationID)?.teamID { return id }
            let matches = Set(sessionTeamBindings.lazy.filter { key, _ in
                key.split(separator: ":", maxSplits: 1).last.map(String.init) == conversationID
            }.map(\.value))
            return matches.count == 1 ? matches.first : nil
        }
        return nil
    }

    func effectiveTeam(provider: String, conversationID: String?, selectedTeamID: String? = nil) -> TeamPreset? {
        let id = effectiveTeamID(provider: provider, conversationID: conversationID, selectedTeamID: selectedTeamID)
        if let team = teams.first(where: { $0.id == id }) { return team }
        if let team = teamRun(provider: provider, conversationID: conversationID)?.team, team.id == id { return team }
        return nil
    }

    func teamRunSummary(provider: String, conversationID: String?) -> TeamRunSummary? {
        guard let run = teamRun(provider: provider, conversationID: conversationID) else { return nil }
        return TeamRunSummary(snapshot: run, teamName: effectiveTeam(provider: provider, conversationID: conversationID)?.name)
    }

    func trackOrgRoleStatuses(_ snapshots: [TeamRunSnapshot], now: Date = .now) {
        var tracker = orgRoleStatusTracker
        tracker.trackOrgRoleStatuses(snapshots, now: now)
        if tracker != orgRoleStatusTracker { orgRoleStatusTracker = tracker }
    }

    func orgReturnPulseDeadlines(runID: String) -> [TeamOrgRoleStatusTracker.Node: Date] {
        orgRoleStatusTracker.deadlines[runID] ?? [:]
    }

    func orgReturnPulseDeadlines(provider: String, conversationID: String) -> [TeamOrgRoleStatusTracker.Node: Date] {
        guard let run = teamRun(provider: provider, conversationID: conversationID) else { return [:] }
        return orgReturnPulseDeadlines(runID: run.id)
    }

    func approvePlan(runID: String, planID: String) async throws {
        try await teamAction("approve_plan", runID: runID, fields: ["plan_id": .text(planID)])
    }

    func rejectPlan(runID: String, planID: String, feedback: String) async throws {
        try await teamAction("reject_plan", runID: runID, fields: ["plan_id": .text(planID), "message": .text(feedback)])
    }

    func rejectMember(runID: String, dispatchID: String, feedback: String) async throws {
        try await teamAction("reject_member", runID: runID, dispatchID: dispatchID, fields: ["message": .text(feedback)])
    }

    func approveWorker(runID: String, dispatchID: String, approvalID: String, allow: Bool, optionID: String? = nil) async throws {
        var fields: [String: JSON] = ["approval_id": .text(approvalID), "allow": .flag(allow)]
        if let optionID { fields["option_id"] = .text(optionID) }
        try await teamAction("approve", runID: runID, dispatchID: dispatchID, fields: fields)
    }

    func answerWorker(runID: String, dispatchID: String, questionID: String, answers: [String: [String]]) async throws {
        try await teamAction("answer_question", runID: runID, dispatchID: dispatchID, fields: [
            "question_id": .text(questionID), "answers": .record(answers.mapValues { .list($0.map(JSON.text)) })
        ])
    }

    func stopWorker(runID: String, dispatchID: String) async throws {
        try await teamAction("stop_worker", runID: runID, dispatchID: dispatchID)
    }

    func sendWorkerMessage(runID: String, dispatchID: String, message: String, interrupt: Bool) async throws {
        try await teamAction("send_message", runID: runID, dispatchID: dispatchID, fields: [
            "message": .text(message), "interrupt": .flag(interrupt)
        ])
    }

    func worktreeDiff(runID: String, dispatchID: String) async throws -> JSON {
        try await teamAction("worktree_diff", runID: runID, dispatchID: dispatchID, readOnly: true)
    }

    func mergeWorktree(runID: String, dispatchID: String) async throws {
        try await teamAction("merge_worktree", runID: runID, dispatchID: dispatchID)
    }

    func cleanupWorktree(runID: String, dispatchID: String) async throws {
        try await teamAction("cleanup_worktree", runID: runID, dispatchID: dispatchID, fields: ["delete_branch": true])
    }

    @discardableResult
    private func teamAction(
        _ action: String, runID: String, dispatchID: String? = nil, fields: [String: JSON] = [:], readOnly: Bool = false
    ) async throws -> JSON {
        resetScopeIfNeeded()
        guard client.paired, client.collaborationRemoteAccessAllowed != false, accessError == nil else {
            throw NaroProblem(accessError ?? "无法访问智能团队。")
        }
        guard readOnly || !mutating else { throw NaroProblem("请等待当前操作完成") }
        let scope = scope, revision = accessRevision
        var body = fields
        body["action"] = .text(action)
        body["run_id"] = .text(runID)
        if let dispatchID { body["dispatch_id"] = .text(dispatchID) }
        if !readOnly { mutating = true }
        defer { if !readOnly { mutating = false } }
        do {
            let reply = try await client.request("/orchestration/actions", body: body)
            guard current(scope, revision) else { throw CancellationError() }
            if !readOnly { await refresh(afterMutation: true) }
            guard current(scope, revision) else { throw CancellationError() }
            return reply
        } catch {
            _ = revoked(error, scope: scope, revision: revision)
            throw error
        }
    }

    func loadConfiguration(refresh: Bool = false) async {
        resetScopeIfNeeded()
        guard client.paired, client.collaborationRemoteAccessAllowed != false else { return }
        let scope = scope, revision = accessRevision
        configurationRevision += 1
        let request = configurationRevision
        configurationError = nil
        do {
            let cfg = try await client.request("/orchestration/settings", quiet: true)
            guard current(scope, revision), request == configurationRevision, !Task.isCancelled else { return }
            self.capabilities = cfg
            self.permissions = cfg
        } catch is CancellationError {
        } catch {
            if revoked(error, scope: scope, revision: revision) { return }
            if current(scope, revision), request == configurationRevision { configurationError = error.localizedDescription }
        }
    }

    func loadSavedProfiles() async {
        profilesLoaded = true
    }

    private static func projectRunSnapshot(_ snap: JSON) -> ConversationCollaboration? {
        let run = snap["run"]
        let runID = run["id"].string
        guard !runID.isEmpty else { return nil }
        let dispatches = snap["dispatches"].array.filter { !$0["cleared"].bool }.map { d -> JSON in
            let title = d["title"].string.isEmpty ? d["spec"].string : d["title"].string
            let note = d["progress_note"].optionalString
            let goalText = (note != nil && !(note?.isEmpty ?? true)) ? "\(title)\n\(note!)" : title
            return [
                "id": d["id"],
                "status": d["status"],
                "goal": .text(goalText),
                "output": d["summary"].string.isEmpty ? d["output"] : d["summary"],
                "error": d["error"],
                "session_id": d["worker_session_id"],
                "run_id": d["worker_run_id"],
                "reported_model": d["reported_model"],
                "approval": d["approval"],
                "question": d["question"],
                "profile": [
                    "id": d["id"],
                    "name": d["title"],
                    "provider": d["provider"],
                    "model": d["model"],
                ],
                "attempts": .list([]),
            ]
        }
        return ConversationCollaboration(data: [
            "id": .text(runID),
            "parent_provider": run["coordinator_provider"],
            "parent_session_id": run["coordinator_session_id"],
            "parent_run_id": run["coordinator_run_id"],
            "cwd": run["cwd"],
            "scope": .text("session"),
            "status": run["status"],
            "revision": run["revision"],
            "authorization": ["enabled": true, "scope": .text("session"), "profiles": .list([])],
            "helpers": .list(dispatches),
        ])
    }

    func saveProfile(_ profile: ConversationHelperProfile) async throws {
        resetScopeIfNeeded()
        guard accessError == nil, !mutating else { throw NaroProblem("请稍后再试") }
        let scope = scope, revision = accessRevision
        let body: [String: JSON] = ["operation_id": .text(UUID().uuidString), "profile": profile.json]
        mutating = true
        defer { mutating = false }
        let reply = try await client.request("/helper-profiles", body: body)
        guard current(scope, revision), accessError == nil, !Task.isCancelled else { throw CancellationError() }
        let saved = ConversationHelperProfile(reply)
        savedProfiles.removeAll { $0.id == saved.id }
        savedProfiles.append(saved)
        profilesLoaded = true
        profileError = nil
    }

    func syncProfiles(_ profiles: [ConversationHelperProfile]) async throws -> [ConversationHelperProfile] {
        resetScopeIfNeeded()
        guard accessError == nil, !mutating else { throw NaroProblem("请稍后再试") }
        let scope = scope, revision = accessRevision
        let oldIDs = Set(savedProfiles.map(\.id))
        mutating = true
        defer { mutating = false }
        var persisted: [ConversationHelperProfile] = []
        for profile in profiles {
            let body: [String: JSON] = ["operation_id": .text(UUID().uuidString), "profile": profile.json]
            let reply = try await client.request("/helper-profiles", body: body)
            guard current(scope, revision), accessError == nil, !Task.isCancelled else { throw CancellationError() }
            persisted.append(ConversationHelperProfile(reply))
        }
        let keptIDs = Set(persisted.map(\.id))
        for removed in oldIDs where !keptIDs.contains(removed) {
            _ = try? await client.request("/helper-profiles/" + NaroClient.segment(removed) + "/delete", body: [:])
        }
        savedProfiles = persisted
        profilesLoaded = true
        profileError = nil
        return persisted
    }

    private func rememberMembers(_ snapshots: [TeamRunSnapshot]) {
        // The host returns a bounded window of runs. Keep identities of older
        // members, while letting an explicit cleared dispatch remove its keys.
        var known = knownMemberDispatches
        for dispatch in snapshots.lazy.flatMap(\.dispatches) where !dispatch.id.isEmpty {
            known[dispatch.id] = dispatch.cleared ? nil : MemberIdentity(sessionKey: dispatch.memberSessionKey, runID: dispatch.workerRunID)
        }
        knownMemberDispatches = known
        let keys = Set(known.values.compactMap(\.sessionKey))
        let ids = Set(known.values.compactMap(\.runID).filter { !$0.isEmpty })
        if memberSessionKeys != keys { memberSessionKeys = keys }
        if memberRunIDs != ids { memberRunIDs = ids }
    }

    func isMemberSession(provider: String, sessionID: String?, runID: String?) -> Bool {
        guard scope == client.historyCacheScope else { return false }
        if let runID, memberRunIDs.contains(runID) { return true }
        guard let sessionID, !sessionID.isEmpty else { return false }
        return memberSessionKeys.contains("\(provider):\(sessionID)")
    }

    @discardableResult
    func action(_ id: String, _ action: String, fields: [String: JSON] = [:]) async throws -> ConversationCollaboration {
        resetScopeIfNeeded()
        guard client.paired, !mutating else { throw NaroProblem("请等待当前操作完成") }
        let scope = scope, revision = accessRevision
        let payload = fields.merging(["action": .text(action)]) { _, value in value }
        let key = id + ":" + action + ":" + (fields["helper_id"]?.string ?? "") + ":" + (fields["approval_id"]?.string ?? fields["question_id"]?.string ?? "")
        let mutation = ConversationHelperMutation(payload: payload, previous: mutations[key])
        mutations[key] = mutation
        mutating = true
        defer { mutating = false }
        let mappedAction: String
        switch action {
        case "stop": mappedAction = "stop_run"
        case "stop_helper": mappedAction = "stop_worker"
        case "answer": mappedAction = "answer_question"
        default: mappedAction = action
        }
        var orchBody: [String: JSON] = ["action": .text(mappedAction), "run_id": .text(id)]
        if let hid = fields["helper_id"] { orchBody["dispatch_id"] = hid }
        if let aid = fields["approval_id"] { orchBody["approval_id"] = aid }
        if let allow = fields["allow"] { orchBody["allow"] = allow }
        if let opt = fields["option_id"] { orchBody["option_id"] = opt }
        if let qid = fields["question_id"] { orchBody["question_id"] = qid }
        if let ans = fields["answers"] { orchBody["answers"] = ans }
        do {
            _ = try await client.request("/orchestration/actions", body: orchBody)
            guard current(scope, revision), !Task.isCancelled else { throw CancellationError() }
            if action == "stop" { safetyControls.removeAll { $0.id == id } }
            mutations[key] = nil; error = nil
            await refresh(afterMutation: true)
            return record(id) ?? ConversationCollaboration(data: ["id": .text(id), "status": .text("active"), "helpers": .list([])])
        } catch {
            if revoked(error, scope: scope, revision: revision) { throw error }
            if current(scope, revision) {
                self.error = error.localizedDescription
                if let status = (error as? NaroProblem)?.status, (400..<500).contains(status) { mutations[key] = nil }
            }
            throw error
        }
    }
}
