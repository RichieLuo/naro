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
    let updatedAt: Int
    var pinned: Bool
    let archived: Bool

    init?(_ data: JSON) {
        guard let id = data["id"].optionalString, !id.isEmpty else { return nil }
        self.id = id
        name = data["name"].optionalString ?? id
        var seen = Set<String>()
        let rootList = data["roots"].array.map(\.string)
        let primary = data["root_path"].optionalString.map { [$0] } ?? []
        roots = (primary + rootList).filter { !$0.isEmpty && seen.insert($0).inserted }
        pinned = false
        updatedAt = data["updated_at"].optionalInt ?? 0
        archived = data["archived"].optionalBool ?? false
    }
}

struct NaroSessionRow: Identifiable, Sendable {
    let choice: SessionChoice
    let updated: Date?
    var pinned: Bool
    let archived: Bool
    let bindingKeys: [String]
    var id: String { choice.target.id }

    init(choice: SessionChoice) {
        self.choice = choice
        updated = nil
        pinned = false
        archived = choice.archived
        bindingKeys = []
    }

    init?(_ data: JSON) {
        guard let conversationID = data["id"].optionalString, !conversationID.isEmpty else { return nil }
        let provider = data["last_provider"].optionalString
            ?? data["provider"].optionalString
            ?? "codex"
        let linked = data["linked_providers"].array.map(\.string).filter { !$0.isEmpty }
        let archivedFlag = data["archived"].optionalBool ?? false
        pinned = false
        archived = archivedFlag
        bindingKeys = []
        choice = SessionChoice(
            target: ConversationTarget(
                id: "conv:\(conversationID)",
                provider: provider,
                sessionID: conversationID,
                cwd: data["cwd"].string,
                projectID: data["project_id"].optionalString,
                title: data["title"].string,
                initialRunID: nil,
                activeProvider: provider,
                linkedProviders: linked
            ),
            archived: archivedFlag
        )
        let timestamp = data["updated_at"].optionalInt ?? data["updated"].optionalInt
        updated = timestamp.flatMap { $0 > 0 ? Date(timeIntervalSince1970: Double($0)) : nil }
    }
}

struct NaroSessionGroup: Identifiable {
    let id: String
    let project: NaroProject?
    let path: String
    var rows: [NaroSessionRow] = []
    var name: String { project?.name ?? SessionInventory.folderName(path) }

    func destination(provider: String) -> SessionDestination {
        SessionDestination(provider: provider, cwd: path, projectID: project?.id)
    }
}

@MainActor @Observable
final class SessionInventory {
    static let providers = ["codex", "claude", "antigravity"]
    let client: NaroClient

    private var workspaceIssue: String?
    private var inventoryRevision = 0
    private var activityInFlight = false
    private var attentionRevision = 0
    private var attentionByID: [String: SessionAttention] = [:]
    private var lastCompletion: String?
    private var titleRevision = 0
    @ObservationIgnored private var deferListUpdates = false
    @ObservationIgnored private var deferredWorkspace: WorkspaceReply?
    private var sessionsByID: [String: SessionChoice] = [:]
    private(set) var loading = false
    private var allRows: [NaroSessionRow] = []
    private var conversationPins: Set<String> = []
    var rows: [NaroSessionRow] { allRows }
    private(set) var projects: [NaroProject] = []
    private(set) var running: [JSON] = []
    private(set) var activityRequestedAt: ContinuousClock.Instant?
    private(set) var finished: [JSON] = []

    init(client: NaroClient) {
        self.client = client
        conversationPins = sidebarPins(.conversation)
    }

    func isHelperSession(provider: String, sessionID: String?, runID: String? = nil) -> Bool {
        false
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
        workspaceIssue
    }

    func session(provider: String, id: String) -> SessionChoice? {
        sessionsByID["conv:\(id)"] ?? sessionsByID[id]
    }

    func attention(for target: ConversationTarget, runID: String? = nil) -> SessionAttention? {
        if let sessionID = target.sessionID,
           let attention = attentionByID["conv:\(sessionID)"] ?? attentionByID[sessionID] {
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
        guard let id = run["id"].optionalString, !id.isEmpty,
              let provider = run["provider"].optionalString else { return nil }
        let convID = [run["conversation_id"].string, run["session_id"].string].first { !$0.isEmpty }
        let known = convID.flatMap { session(provider: provider, id: $0)?.target }
        var target = known ?? ConversationTarget(
            id: convID.map { "conv:\($0)" } ?? "run:\(id)",
            provider: provider,
            sessionID: convID,
            cwd: run["cwd"].string,
            projectID: run["project_id"].optionalString.flatMap { $0.isEmpty ? nil : $0 },
            title: run["title"].string
        )
        if known == nil, let title = run["title"].optionalString {
            target.title = title
        }
        target.initialRunID = id
        target.activeProvider = provider
        return SessionChoice(target: target)
    }

    func isNativeBusy(_ target: ConversationTarget) -> Bool {
        false
    }

    func projectTitle(projectID: String?, cwd: String, provider: String) -> String {
        if let projectID, let matched = projects.first(where: { $0.id == projectID }) { return matched.name }
        if let project = uniqueProject(for: cwd) { return project.name }
        return Self.folderName(cwd)
    }

    func uniqueProject(for path: String) -> NaroProject? {
        let matches = projects.filter { $0.roots.contains(path) }
        return matches.count == 1 ? matches.first : nil
    }

    func groups(query: String, running: [SessionChoice]) -> [NaroSessionGroup] {
        let term = query.trimmingCharacters(in: .whitespacesAndNewlines)
        let unlisted = running.filter { sessionsByID[$0.target.id] == nil }.map { choice in
            var row = NaroSessionRow(choice: choice)
            row.pinned = choice.target.sessionID.map(conversationPins.contains) ?? false
            return row
        }
        let projects = self.projects
        let catalog = Dictionary(projects.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        let ownership = Dictionary(grouping: projects.flatMap { project in
            project.roots.map { (path: $0, project: project) }
        }, by: \.path)
        var groups: [NaroSessionGroup] = []
        var slot: [String: Int] = [:]
        for row in rows + unlisted {
            let target = row.choice.target
            let owners = ownership[target.cwd] ?? []
            let project: NaroProject?
            if let id = target.projectID {
                project = catalog[id]
            } else {
                project = owners.count == 1 ? owners.first?.project : nil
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
        for project in projects {
            let id = "project:" + project.id
            guard slot[id] == nil, let root = project.roots.first,
                  term.isEmpty || project.name.localizedCaseInsensitiveContains(term) else { continue }
            slot[id] = groups.count
            groups.append(NaroSessionGroup(id: id, project: project, path: root))
        }
        let projectOrder = Dictionary(projects.enumerated().map { ($0.element.id, $0.offset) },
                                      uniquingKeysWith: { first, _ in first })
        return groups.sorted { lhs, rhs in
            let lhsPinned = lhs.project?.pinned == true
            let rhsPinned = rhs.project?.pinned == true
            if lhsPinned != rhsPinned { return lhsPinned }
            return projectOrder[lhs.project?.id ?? "", default: .max]
                < projectOrder[rhs.project?.id ?? "", default: .max]
        }
    }

    private var destinationKey: String { "naro.ios.lastDestination." + client.address.absoluteString }

    func defaultDestination(provider: String) -> SessionDestination {
        let remembered = UserDefaults.standard.stringArray(forKey: destinationKey) ?? []
        var destination = SessionDestination(provider: provider, cwd: remembered.first ?? "",
                                             projectID: remembered.count > 1 ? remembered[1] : nil)
        if !projects.isEmpty {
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
        let reply = await Self.fetchWorkspace(client: client)
        guard revision == inventoryRevision, !Task.isCancelled else { return }
        if deferListUpdates {
            if reply.projects == nil, var pending = deferredWorkspace {
                pending.problem = reply.problem
                deferredWorkspace = pending
            } else {
                deferredWorkspace = reply
            }
        } else {
            applyWorkspace(reply)
        }
    }

    private nonisolated static func fetchWorkspace(client: NaroClient) async -> WorkspaceReply {
        do {
            let (data, _) = try await client.data("/workspace", query: [:])
            let value = data.isEmpty ? JSON.null : try JSONDecoder().decode(JSON.self, from: data)
            let projects = value["projects"].array.compactMap(NaroProject.init)
            let rows = value["conversations"].array.compactMap(NaroSessionRow.init)
            return WorkspaceReply(projects: projects, rows: rows)
        } catch {
            return WorkspaceReply(problem: error.localizedDescription)
        }
    }

    func deferSessionListUpdates(_ deferred: Bool) {
        guard deferListUpdates != deferred else { return }
        deferListUpdates = deferred
        guard !deferred else { return }
        if let reply = deferredWorkspace {
            deferredWorkspace = nil
            applyWorkspace(reply)
        }
    }

    enum PinKind: String {
        case project
        case conversation
    }

    private func pinKey(_ kind: PinKind) -> String {
        "naro.ios.sidebarPins.v1.\(kind.rawValue)." + client.address.absoluteString
    }

    private func sidebarPins(_ kind: PinKind) -> Set<String> {
        Set(UserDefaults.standard.stringArray(forKey: pinKey(kind)) ?? [])
    }

    func setPinned(_ kind: PinKind, id: String, pinned: Bool) {
        let key = pinKey(kind)
        var ids = sidebarPins(kind)
        if pinned { ids.insert(id) } else { ids.remove(id) }
        UserDefaults.standard.set(Array(ids), forKey: key)

        switch kind {
        case .project:
            if let index = projects.firstIndex(where: { $0.id == id }) { projects[index].pinned = pinned }
        case .conversation:
            conversationPins = ids
            if let index = allRows.firstIndex(where: { $0.choice.target.sessionID == id }) {
                allRows[index].pinned = pinned
            }
        }
    }

    private func applyWorkspace(_ reply: WorkspaceReply) {
        workspaceIssue = reply.problem
        guard let loadedProjects = reply.projects else { return }
        let projectPins = sidebarPins(.project)
        conversationPins = sidebarPins(.conversation)
        projects = loadedProjects.map { project in
            var project = project
            project.pinned = projectPins.contains(project.id)
            return project
        }.sorted {
            if $0.updatedAt != $1.updatedAt { return $0.updatedAt > $1.updatedAt }
            return $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending
        }
        var seen = Set<String>()
        allRows = reply.rows
            .map { row in
                var row = row
                row.pinned = row.choice.target.sessionID.map(conversationPins.contains) ?? false
                return row
            }
            .sorted { ($0.updated ?? .distantPast) > ($1.updated ?? .distantPast) }
            .filter { seen.insert($0.id).inserted }
        sessionsByID = Dictionary(uniqueKeysWithValues: allRows.map { ($0.id, $0.choice) })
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
        let hasNewConversation = ordered.contains { run in
            !oldIDs.contains(run["id"].string) && [run["conversation_id"].string, run["session_id"].string]
                .contains { !$0.isEmpty && sessionsByID["conv:" + $0] == nil }
        }
        if ordered != running { running = ordered }
        activityRequestedAt = requestedAt
        let completed = activity["finished"].array
        if completed != finished { finished = completed }
        let newest = completed.first?["id"].optionalString
        let titles = activity["title_revision"].int
        if hasNewConversation || (!loading && (newest != lastCompletion || titles != titleRevision)) {
            lastCompletion = newest
            titleRevision = titles
            Task { await refresh() }
        }
    }

    private struct WorkspaceReply: Sendable {
        var projects: [NaroProject]?
        var rows: [NaroSessionRow] = []
        var problem: String?
    }
}
