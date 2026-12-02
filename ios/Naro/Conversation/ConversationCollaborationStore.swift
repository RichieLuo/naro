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
            let reply = try await client.request("/collaborations", quiet: true)
            guard current(scope, revision), !Task.isCancelled else { return }
            guard reply == .list(reply.array), reply.array.allSatisfy({ !$0["id"].string.isEmpty }) else { return }
            let previous = Dictionary(records.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
            records = reply.array.map { value in
                let next = ConversationCollaboration(data: value)
                if let old = previous[next.id], old.revision > next.revision { return old }
                return next
            }
            rememberMembers(); error = nil; accessError = nil
            if !profilesLoaded {
                await loadSavedProfiles()
            }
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
            async let helpers = client.request("/collaboration-capabilities", quiet: true)
            async let native = client.request("/helper-options-capabilities", quiet: true)
            let (capabilities, permissions) = try await (helpers, native)
            guard current(scope, revision), request == configurationRevision, !Task.isCancelled else { return }
            self.capabilities = capabilities
            self.permissions = permissions
            var query = ["settings": "true"]
            if refresh { query["refresh"] = "true" }
            for provider in ["claude", "codex", "antigravity"] {
                if let result = try? await client.request("/models/" + NaroClient.segment(provider), query: query, quiet: true),
                   current(scope, revision), request == configurationRevision {
                    let catalog: JSON = result == .list(result.array) ? ["models": result] : result
                    if catalog["models"] == .list(catalog["models"].array) {
                        catalogs[provider] = catalog
                    }
                }
            }
        } catch is CancellationError {
        } catch {
            if revoked(error, scope: scope, revision: revision) { return }
            if current(scope, revision), request == configurationRevision { configurationError = error.localizedDescription }
        }
    }

    func loadSavedProfiles() async {
        resetScopeIfNeeded()
        guard client.paired, client.collaborationRemoteAccessAllowed != false else { return }
        let scope = scope, revision = accessRevision
        do {
            let reply = try await client.request("/helper-profiles", quiet: true)
            guard current(scope, revision), accessError == nil, !Task.isCancelled else { return }
            if reply == .list(reply.array) {
                savedProfiles = reply.array.map(ConversationHelperProfile.init)
                profilesLoaded = true
                profileError = nil
            }
        } catch {
            if revoked(error, scope: scope, revision: revision) { return }
            if current(scope, revision), !(error is CancellationError) { profileError = error.localizedDescription }
        }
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
        do {
            let reply = try await client.request("/collaborations/" + NaroClient.segment(id) + "/actions", body: mutation.body)
            guard current(scope, revision), !Task.isCancelled else { throw CancellationError() }
            let next = ConversationCollaboration(data: reply)
            if reply["redacted"].bool {
                invalidate(reply["error"].optionalString ?? "远程访问已关闭")
            }
            if accessError == nil {
                if let index = records.firstIndex(where: { $0.id == id }) {
                    if next.revision >= records[index].revision { records[index] = next }
                } else { records.append(next) }
                rememberMembers()
            }
            if action == "stop" { safetyControls.removeAll { $0.id == id } }
            mutations[key] = nil; error = nil
            return next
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
