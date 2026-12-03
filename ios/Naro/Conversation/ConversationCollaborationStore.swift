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
    private var refreshing = false
    private var configurationRevision = 0
    private var mutations: [String: ConversationHelperMutation] = [:]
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
        memberSessionKeys = []; memberRunIDs = []; safetyControls = []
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

    func refresh() async {
        resetScopeIfNeeded()
        guard client.paired, client.collaborationRemoteAccessAllowed != false, !refreshing else { return }
        let scope = scope, revision = accessRevision
        refreshing = true
        defer { refreshing = false }
        do {
            let reply = try await client.request("/orchestration/runs", quiet: true)
            guard current(scope, revision), !Task.isCancelled else { return }
            guard reply == .list(reply.array) else { return }
            let mapped: [ConversationCollaboration] = reply.array.compactMap { Self.projectRunSnapshot($0) }
            let previous = Dictionary(records.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
            records = mapped.map { next in
                if let old = previous[next.id], old.revision > next.revision { return old }
                return next
            }
            rememberMembers(); error = nil; accessError = nil
            profilesLoaded = true
        } catch is CancellationError {
        } catch {
            if revoked(error, scope: scope, revision: revision) { return }
            if current(scope, revision) { self.error = error.localizedDescription }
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

    private func rememberMembers() {
        memberSessionKeys.formUnion(records.flatMap(\.memberSessionKeys))
        memberRunIDs.formUnion(records.flatMap(\.memberRunIDs))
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
            await refresh()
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
