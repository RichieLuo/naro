import Foundation
import Observation

struct SessionDestination: Equatable {
    var provider: String = "codex"
    var cwd = ""
    var projectID: String?
}

struct SessionChoice: Sendable {
    let target: ConversationTarget
    var archived = false
    var turnID: String?
    var searchTerm: String?
}

struct NaroProject: Identifiable, Equatable {
    let id: String
    let name: String
    let roots: [String]

    init?(_ data: JSON) {
        guard let id = data["id"].optionalString, !id.isEmpty else { return nil }
        self.id = id
        name = data["name"].optionalString ?? id
        var seen = Set<String>()
        roots = data["roots"].array.map(\.string).filter { !$0.isEmpty && seen.insert($0).inserted }
    }
}

struct NaroSessionRow: Identifiable, Sendable {
    let choice: SessionChoice
    let updated: Date?
    var id: String { choice.target.id }

    init?(_ data: JSON) {
        guard let provider = data["provider"].optionalString,
              let sessionID = data["id"].optionalString, !sessionID.isEmpty else { return nil }
        let linked = data["linked_providers"].array.map(\.string).filter { !$0.isEmpty }
        choice = SessionChoice(target: ConversationTarget(
            id: "\(provider):\(sessionID)",
            provider: provider,
            sessionID: sessionID,
            cwd: data["cwd"].string,
            projectID: data["project_id"].optionalString,
            title: data["title"].string,
            initialRunID: nil,
            activeProvider: data["active_provider"].optionalString,
            linkedProviders: linked
        ))
        updated = data["updated"].optionalInt.flatMap { $0 > 0 ? Date(timeIntervalSince1970: Double($0)) : nil }
    }
}

struct NaroSessionGroup: Identifiable {
    let id: String
    let project: NaroProject?
    let path: String
    var rows: [NaroSessionRow] = []
    var name: String { project?.name ?? SessionInventory.folderName(path) }

    func destination(provider: String) -> SessionDestination {
        SessionDestination(provider: project == nil ? provider : "codex", cwd: path, projectID: project?.id)
    }
}

@MainActor @Observable
final class SessionInventory {
    static let providers = ["codex", "claude", "antigravity"]
    let client: NaroClient

    private var lists: [String: JSON] = [:]
    private var issues: [String: String] = [:]
    private var inventoryRevision = 0
    private var activityInFlight = false
    private var attentionRevision = 0
    private var attentionByID: [String: SessionAttention] = [:]
    private var lastCompletion: String?
    private var titleRevision = 0
    @ObservationIgnored private var rowsBySource: [String: [NaroSessionRow]] = [:]
    @ObservationIgnored private var deferListUpdates = false
    @ObservationIgnored private var deferredReplies: [String: InventoryReply] = [:]
    private var sessionsByID: [String: SessionChoice] = [:]
    private(set) var loading = false
    private var allRows: [NaroSessionRow] = []
    var rows: [NaroSessionRow] {
        allRows.filter { !isHelperSession(provider: $0.choice.target.provider, sessionID: $0.choice.target.sessionID) }
    }
    private(set) var projects: [NaroProject] = []
    private(set) var running: [JSON] = []
    private(set) var activityRequestedAt: ContinuousClock.Instant?
    private(set) var finished: [JSON] = []

    init(client: NaroClient) {
        self.client = client
    }

    func isHelperSession(provider: String, sessionID: String?, runID: String? = nil) -> Bool {
        if let runID, client.collaborations.memberRunIDs.contains(runID) { return true }
        guard let sessionID, let key = ConversationCollaboration.sessionKey(provider: provider, session: sessionID) else { return false }
        return client.collaborations.memberSessionKeys.contains(key)
    }

    var folders: [String] {
        var seen = Set<String>()
        let paths = rows.map(\.choice.target.cwd)
        return Array(paths.lazy.filter { !$0.isEmpty && seen.insert($0).inserted }.prefix(150))
    }

    nonisolated static func providerName(_ provider: String, short: Bool = false) -> String {
        switch provider {
        case "codex": "Codex"
        case "claude": short ? "Claude" : "Claude Code"
        case "antigravity": "Antigravity"
        default: provider
        }
    }

    nonisolated static func folderName(_ path: String) -> String {
        path.split(whereSeparator: { $0 == "/" || $0 == "\\" }).last.map(String.init) ?? path
    }

    func issue(provider: String) -> String? {
        (provider == "all" ? Self.providers : [provider]).compactMap { id in
            issues[id].map { Self.providerName(id) + " · " + $0 } ?? lists[id]?["warning"].optionalString
        }.first
    }

    func session(provider: String, id: String) -> SessionChoice? {
        sessionsByID["\(provider):\(id)"]
    }

    func attention(for target: ConversationTarget, runID: String? = nil) -> SessionAttention? {
        if let sessionID = target.sessionID, let attention = attentionByID["\(target.provider):\(sessionID)"] {
            return attention
        }
        if let runID = runID ?? target.initialRunID, let attention = attentionByID["run:\(runID)"] {
            return attention
        }
        return attentionByID[target.id]
    }

    func unlistedAttention(provider: String, query: String, runningIDs: Set<String>) -> [SessionChoice] {
        let term = query.trimmingCharacters(in: .whitespacesAndNewlines)
        return attentionByID.values.filter { item in
            (provider == "all" || item.provider == provider) && sessionsByID[item.id] == nil
                && !runningIDs.contains(item.id)
                && !isHelperSession(provider: item.provider, sessionID: item.sessionID, runID: item.runID)
                && (term.isEmpty || item.title.localizedCaseInsensitiveContains(term)
                    || Self.providerName(item.provider).localizedCaseInsensitiveContains(term))
        }.sorted { ($0.title, $0.id) < ($1.title, $1.id) }.map(\.choice)
    }

    func acknowledge(_ receipt: SessionAttention.Receipt) async -> Bool {
        do {
            _ = try await client.request(receipt.endpoint, body: receipt.payload, quiet: true)
        } catch {
            return false
        }
        attentionRevision += 1
        if var current = attentionByID[receipt.id] {
            if current.unreadReply == receipt.reply { current.unreadReply = nil }
            if current.unreadError?.runID == receipt.failure?.runID { current.unreadError = nil }
            attentionByID[receipt.id] = current.statuses.isEmpty ? nil : current
        }
        return true
    }

    func activeChoice(_ run: JSON) -> SessionChoice? {
        guard !isHelperSession(provider: run["provider"].string, sessionID: run["session_id"].optionalString, runID: run["id"].optionalString),
              let id = run["id"].optionalString, !id.isEmpty,
              let provider = run["provider"].optionalString else { return nil }
        let sessionID = run["session_id"].optionalString
        let known = sessionID.flatMap { session(provider: provider, id: $0)?.target }
        return SessionChoice(target: ConversationTarget(
            id: known?.id ?? (sessionID.map { "\(provider):\($0)" } ?? "run:\(id)"),
            provider: provider,
            sessionID: sessionID,
            cwd: known?.cwd ?? "",
            projectID: known?.projectID,
            title: run["title"].optionalString ?? known?.title ?? "",
            initialRunID: id,
            activeProvider: run["active_provider"].optionalString ?? known?.activeProvider,
            linkedProviders: known?.linkedProviders ?? []
        ))
    }

    func isNativeBusy(_ target: ConversationTarget) -> Bool {
        guard let id = target.sessionID else { return false }
        return lists[target.provider]?["native_sessions"].array.contains {
            $0["sessionId"].string == id && $0["status"].string == "busy"
        } ?? false
    }

    func projectTitle(projectID: String?, cwd: String, provider: String) -> String {
        if let projectID, let matched = projects.first(where: { $0.id == projectID }) { return matched.name }
        if provider == "codex", let project = uniqueProject(for: cwd) { return project.name }
        return Self.folderName(cwd)
    }

    func uniqueProject(for path: String) -> NaroProject? {
        let matches = projects.filter { $0.roots.contains(path) }
        return matches.count == 1 ? matches.first : nil
    }

    func groups(provider: String, query: String) -> [NaroSessionGroup] {
        let term = query.trimmingCharacters(in: .whitespacesAndNewlines)
        let projects = self.projects
        let catalog = Dictionary(projects.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        let ownership = Dictionary(grouping: projects.flatMap { project in
            project.roots.map { (path: $0, project: project) }
        }, by: \.path)
        var groups: [NaroSessionGroup] = []
        var slot: [String: Int] = [:]
        for row in rows {
            let target = row.choice.target
            guard provider == "all" || provider == target.provider || target.linkedProviders.contains(provider) else { continue }
            let owners = ownership[target.cwd] ?? []
            let project: NaroProject?
            if let id = target.projectID {
                project = catalog[id]
            } else {
                project = (target.provider == "codex" || provider == "all") && owners.count == 1 ? owners.first?.project : nil
            }
            if !term.isEmpty {
                let fields = [target.title, target.cwd, project?.name ?? "", Self.providerName(target.provider)]
                    + target.linkedProviders.map { Self.providerName($0) }
                guard fields.contains(where: { $0.localizedCaseInsensitiveContains(term) }) else { continue }
            }

            let root = project?.roots.first ?? target.cwd
            let id = project.map { "project:" + $0.id } ?? "folder:" + root
            if let index = slot[id] {
                groups[index].rows.append(row)
            } else {
                slot[id] = groups.count
                groups.append(NaroSessionGroup(id: id, project: project, path: root, rows: [row]))
            }
        }
        if provider == "all" || provider == "codex" {
            for project in projects {
                let id = "project:" + project.id
                guard slot[id] == nil, let root = project.roots.first,
                      term.isEmpty || project.name.localizedCaseInsensitiveContains(term) else { continue }
                slot[id] = groups.count
                groups.append(NaroSessionGroup(id: id, project: project, path: root))
            }
        }
        return groups
    }

    private var destinationKey: String { "naro.ios.lastDestination." + client.address.absoluteString }

    func defaultDestination(provider: String) -> SessionDestination {
        let remembered = UserDefaults.standard.stringArray(forKey: destinationKey) ?? []
        var destination = SessionDestination(provider: provider, cwd: remembered.first ?? "",
                                             projectID: provider == "codex" && remembered.count > 1 ? remembered[1] : nil)
        if provider == "codex", lists["codex"] != nil {
            let saved = projects.first { $0.id == destination.projectID && !$0.roots.isEmpty }
            let project = saved ?? uniqueProject(for: destination.cwd)
            destination.projectID = project?.id
            if let project, !project.roots.contains(destination.cwd), let root = project.roots.first {
                destination.cwd = root
            }
        }
        return destination
    }

    func remember(_ value: SessionDestination) {
        let stored = [value.cwd] + (value.projectID.map { [$0] } ?? [])
        UserDefaults.standard.set(stored, forKey: destinationKey)
    }

    func refresh(force: Bool = false) async {
        inventoryRevision += 1
        let revision = inventoryRevision
        loading = true
        defer { if revision == inventoryRevision { loading = false } }
        await withTaskGroup(of: InventoryReply.self) { group in
            for provider in Self.providers {
                group.addTask { [client] in
                    await Self.fetchList(client: client, provider: provider, force: force)
                }
            }
            for await reply in group where revision == inventoryRevision && !Task.isCancelled {
                if deferListUpdates {
                    if reply.data == nil, var pending = deferredReplies[reply.provider] {
                        pending.problem = reply.problem
                        deferredReplies[reply.provider] = pending
                    } else {
                        deferredReplies[reply.provider] = reply
                    }
                } else {
                    updateList(reply)
                }
            }
        }
    }

    private nonisolated static func fetchList(client: NaroClient, provider: String, force: Bool) async -> InventoryReply {
        do {
            let (data, _) = try await client.data("/sessions/" + provider, query: force ? ["refresh": "true"] : [:])
            let value = data.isEmpty ? JSON.null : try JSONDecoder().decode(JSON.self, from: data)
            let rows = value["sessions"].array.compactMap(NaroSessionRow.init)
            return InventoryReply(provider: provider, data: value, rows: rows)
        } catch {
            return InventoryReply(provider: provider, problem: error.localizedDescription)
        }
    }

    func deferSessionListUpdates(_ deferred: Bool) {
        guard deferListUpdates != deferred else { return }
        deferListUpdates = deferred
        guard !deferred else { return }
        for provider in Self.providers {
            if let reply = deferredReplies.removeValue(forKey: provider) { updateList(reply) }
        }
    }

    private func updateList(_ reply: InventoryReply) {
        let provider = reply.provider
        issues[provider] = reply.problem
        guard let data = reply.data else { return }
        lists[provider] = data
        if provider == "codex" { projects = data["projects"].array.compactMap(NaroProject.init) }
        rowsBySource[provider] = reply.rows
        allRows = Self.providers.flatMap { rowsBySource[$0] ?? [] }
            .sorted { ($0.updated ?? .distantPast) > ($1.updated ?? .distantPast) }
        sessionsByID = Dictionary(allRows.map { ($0.id, $0.choice) }, uniquingKeysWith: { first, _ in first })
    }

    func poll() async {
        guard !activityInFlight else { return }
        activityInFlight = true
        defer { activityInFlight = false }
        let revision = attentionRevision
        let requestedAt = ContinuousClock.now
        guard let activity = try? await client.request("/activity"), !Task.isCancelled else { return }
        if revision == attentionRevision {
            let entries = activity["attention"].array.compactMap(SessionAttention.init)
            let attention = Dictionary(entries.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
            if attention != attentionByID { attentionByID = attention }
        }
        let next = activity["running"].array
        let oldOrder = running.map { $0["id"].string }
        let byID = Dictionary(next.map { ($0["id"].string, $0) }, uniquingKeysWith: { first, _ in first })
        let oldIDs = Set(oldOrder)
        let ordered = oldOrder.compactMap { byID[$0] } + next.filter { !oldIDs.contains($0["id"].string) }
        if ordered != running { running = ordered }
        activityRequestedAt = requestedAt
        let completed = activity["finished"].array
        if completed != finished { finished = completed }
        let newest = completed.first?["id"].optionalString
        let titles = activity["title_revision"].int
        if !loading && (newest != lastCompletion || titles != titleRevision) {
            lastCompletion = newest
            titleRevision = titles
            Task { await refresh() }
        }
    }

    private struct InventoryReply: Sendable {
        let provider: String
        var data: JSON?
        var rows: [NaroSessionRow] = []
        var problem: String?
    }
}
