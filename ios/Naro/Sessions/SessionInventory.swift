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
        pinned = data["pinned"].bool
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
    var sending = false
    var id: String { choice.target.id }

    init(choice: SessionChoice, updated: Date? = nil, sending: Bool = false) {
        self.choice = choice
        self.updated = updated
        self.sending = sending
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
        pinned = data["pinned"].bool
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
    nonisolated static let providers = ["codex", "claude", "antigravity", "grok", "deepseek"]
    let client: NaroClient

    private var workspaceIssue: String?
    private var inventoryRevision = 0
    private var activityInFlight = false
    private var attentionRevision = 0
    private var attentionByID: [String: SessionAttention] = [:]
    @ObservationIgnored private var pendingReads: [SessionAttention.Receipt: Bool] = [:]
    private(set) var lastRead: SessionAttention.Receipt?
    private var lastCompletion: String?
    private var titleRevision = 0
    @ObservationIgnored private var deferListUpdates = false
    @ObservationIgnored private var deferredWorkspace: WorkspaceReply?
    private var sessionsByID: [String: SessionChoice] = [:]
    private var mutatingSessions: Set<String> = []
    private var projectsLoaded = false
    private var archiveLoaded = false
    private(set) var loading = false
    private(set) var showingArchive = false
    private(set) var listRevision = 0
    private var listLoaded: Bool { showingArchive ? archiveLoaded : projectsLoaded }
    var loadingInitialList: Bool { loading && !listLoaded }
    private var allRows: [NaroSessionRow] = []
    private var localConversations: [String: ConversationModel] = [:]
    private var pendingPins: [PinTarget: Bool] = [:]
    var rows: [NaroSessionRow] {
        let local = localConversations.values.compactMap(\.localSessionRow).filter { sessionsByID[$0.id] == nil }
        return (local.sorted { ($0.updated ?? .distantPast) > ($1.updated ?? .distantPast) }
            + allRows.filter { !$0.archived }).filter { !isHelperSession($0.choice.target) }.map(withPin)
    }
    private var savedProjects: [NaroProject] = []
    var projects: [NaroProject] {
        guard !pendingPins.isEmpty else { return savedProjects }
        return savedProjects.map { project in
            var project = project
            if let pinned = pendingPins[PinTarget(kind: .project, id: project.id)] { project.pinned = pinned }
            return project
        }
    }
    private(set) var running: [JSON] = []
    private(set) var activityRequestedAt: ContinuousClock.Instant?
    private(set) var finished: [JSON] = []

    init(client: NaroClient) {
        self.client = client
    }

    func isHelperSession(provider: String, sessionID: String?, runID: String? = nil) -> Bool {
        client.collaborations.isMemberSession(provider: provider, sessionID: sessionID, runID: runID)
    }

    func isHelperSession(_ target: ConversationTarget) -> Bool {
        ([target.provider, target.activeProvider].compactMap { $0 } + target.linkedProviders).contains { provider in
            isHelperSession(provider: provider, sessionID: target.sessionID, runID: target.initialRunID)
        }
    }

    func teamSummary(for target: ConversationTarget) -> TeamRunSummary? {
        client.collaborations.teamRunSummary(provider: target.provider, conversationID: target.sessionID)
    }

    func teamName(for target: ConversationTarget) -> String? {
        if let summary = teamSummary(for: target) { return summary.teamName }
        if let local = localConversation(for: target), let team = local.effectiveTeam { return team.name }
        return client.collaborations.effectiveTeam(provider: target.provider, conversationID: target.sessionID)?.name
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
        case "grok": short ? "Grok" : "Grok Build"
        case "deepseek": short ? "DeepSeek" : "DeepSeek Harness"
        default: provider
        }
    }

    nonisolated static func supportsSteering(_ provider: String) -> Bool {
        ["codex", "claude", "antigravity"].contains(provider)
    }

    nonisolated static func folderName(_ path: String) -> String {
        path.split(whereSeparator: { $0 == "/" || $0 == "\\" }).last.map(String.init) ?? path
    }

    func issue(provider: String) -> String? {
        workspaceIssue
    }

    func session(provider: String, id: String) -> SessionChoice? {
        sessionsByID["conv:\(id)"] ?? sessionsByID[id] ??
            localConversations.values.first { $0.sessionID == id }?.localSessionRow?.choice
    }

    func retainLocalConversation(_ model: ConversationModel) {
        localConversations[model.destination.id] = model
    }

    func localConversation(for target: ConversationTarget) -> ConversationModel? {
        if let id = target.sessionID {
            return localConversations.values.first { $0.sessionID == id }
        }
        return localConversations[target.id]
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
        let localIDs = Set(localConversations.values.compactMap { $0.localSessionRow?.id })
        return attentionByID.values.filter { item in
            (provider == "all" || item.provider == provider) && sessionsByID[item.id] == nil
                && !localIDs.contains(item.id) && !runningIDs.contains(item.id)
                && (term.isEmpty || item.title.localizedCaseInsensitiveContains(term)
                    || Self.providerName(item.provider).localizedCaseInsensitiveContains(term))
        }.sorted { ($0.title, $0.id) < ($1.title, $1.id) }.map(\.choice).filter { !isHelperSession($0.target) }
    }

    func readOnOpen(_ target: ConversationTarget) {
        if let receipt = attention(for: target)?.receipt {
            acknowledge(receipt)
        } else if lastRead?.id != target.id {
            lastRead = nil
        }
    }

    func acknowledge(_ receipt: SessionAttention.Receipt) {
        guard pendingReads[receipt] == nil else { return }
        pendingReads[receipt] = false
        lastRead = receipt
        if var current = attentionByID[receipt.id] {
            receipt.hide(from: &current)
            attentionByID[receipt.id] = current.statuses.isEmpty ? nil : current
        }
        sendRead(receipt)
    }

    private func sendRead(_ receipt: SessionAttention.Receipt) {
        guard pendingReads[receipt] == false else { return }
        pendingReads[receipt] = true
        let scope = client.historyCacheScope
        Task {
            do {
                _ = try await client.request(receipt.endpoint, body: receipt.payload, quiet: true)
                pendingReads[receipt] = nil
                // An activity read started before the POST finished can still contain the old marker.
                attentionRevision += 1
            } catch {
                pendingReads[receipt] = scope == client.historyCacheScope ? false : nil
            }
        }
    }

    func activeChoice(_ run: JSON) -> SessionChoice? {
        guard let id = run["id"].optionalString, !id.isEmpty,
              let provider = run["provider"].optionalString else { return nil }
        let convID = [run["conversation_id"].string, run["session_id"].string].first { !$0.isEmpty }
        let choice = convID.flatMap { session(provider: provider, id: $0) }
        let known = choice?.target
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
        guard !isHelperSession(target) else { return nil }
        return SessionChoice(target: target, archived: choice?.archived ?? false)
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
        let rows = showingArchive ? allRows.filter(\.archived).map(withPin) : self.rows
        let listedIDs = Set(rows.map(\.id))
        let unlisted = running.filter { !showingArchive && !$0.archived && !listedIDs.contains($0.target.id) }
            .map { withPin(NaroSessionRow(choice: $0)) }
        let projects = self.projects
        let catalog = Dictionary(projects.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        let ownership = Dictionary(grouping: projects.flatMap { project in
            project.roots.map { (path: $0, project: project) }
        }, by: \.path)
        var groups: [NaroSessionGroup] = []
        var slot: [String: Int] = [:]
        for row in rows + unlisted {
            let target = row.choice.target
            guard !isHelperSession(target) else { continue }
            let owners = ownership[target.cwd] ?? []
            let project: NaroProject?
            if let id = target.projectID {
                project = catalog[id]
            } else {
                project = owners.count == 1 ? owners.first?.project : nil
            }
            if !term.isEmpty {
                let fields = [target.title, target.cwd, project?.name ?? "", Self.providerName(target.provider), teamName(for: target) ?? ""]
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
        for project in projects where !showingArchive {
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
        workspaceIssue = nil
        defer { if revision == inventoryRevision { loading = false } }
        async let snapshots: Void = client.collaborations.refresh()
        var reply = await Self.fetchWorkspace(client: client, includeArchived: showingArchive)
        guard revision == inventoryRevision, !Task.isCancelled else { return }
        if reply.accessDenied {
            deferredWorkspace = nil
            applyWorkspace(reply)
            return
        }
        if !force && listLoaded { reply.problem = nil }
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
        if revision == inventoryRevision { loading = false }
        await snapshots
    }

    func showArchive(_ show: Bool) async {
        guard showingArchive != show else { return }
        showingArchive = show
        deferredWorkspace = nil
        await refresh()
    }

    func isMutating(_ target: ConversationTarget) -> Bool {
        target.sessionID.map(mutatingSessions.contains) ?? false
    }

    func mutateSession(_ target: ConversationTarget, method: String, body: [String: JSON]?) async throws -> JSON {
        guard let id = target.sessionID, !id.isEmpty else { throw NaroProblem("找不到该会话") }
        guard mutatingSessions.insert(id).inserted else { throw NaroProblem("正在处理…") }
        defer { mutatingSessions.remove(id) }
        let response = try await client.request("/conversations/\(NaroClient.segment(id))", method: method, body: body)
        if method == "DELETE" {
            applySessionChange(id: id, row: nil)
        } else if let row = NaroSessionRow(response) {
            applySessionChange(id: id, row: row)
        }
        return response
    }

    private func applySessionChange(id: String, row: NaroSessionRow?) {
        inventoryRevision += 1
        loading = false
        deferredWorkspace = nil
        let key = "conv:" + id
        allRows.removeAll { $0.id == key }
        if let row {
            allRows.append(row)
            allRows.sort { ($0.updated ?? .distantPast) > ($1.updated ?? .distantPast) }
            sessionsByID[key] = row.choice
            if row.archived {
                attentionByID[key] = nil
                attentionByID[id] = nil
            }
        } else {
            sessionsByID[key] = nil
            attentionByID[key] = nil
            attentionByID[id] = nil
        }
        localConversations = localConversations.filter { $0.value.sessionID != id }
        attentionRevision += 1
    }

    private nonisolated static func fetchWorkspace(client: NaroClient, includeArchived: Bool) async -> WorkspaceReply {
        do {
            let (data, _) = try await client.data("/workspace", query: includeArchived ? ["archived": "true"] : [:])
            let value = data.isEmpty ? JSON.null : try JSONDecoder().decode(JSON.self, from: data)
            let projects = value["projects"].array.compactMap(NaroProject.init)
            let rows = value["conversations"].array.compactMap(NaroSessionRow.init)
            let availableProviders: [String]? = {
                if let items = value["available_engines"].optionalArray {
                    return items.compactMap(\.optionalString).filter { SessionInventory.providers.contains($0) }
                }
                return nil
            }()
            return WorkspaceReply(includesArchived: includeArchived, projects: projects, rows: rows,
                                  availableProviders: availableProviders)
        } catch {
            let status = (error as? NaroProblem)?.status
            return WorkspaceReply(includesArchived: includeArchived, problem: error.localizedDescription,
                                  accessDenied: status == 401 || status == 403)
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
        case project = "projects"
        case conversation = "conversations"
    }

    private struct PinTarget: Hashable {
        let kind: PinKind
        let id: String
    }

    private func withPin(_ row: NaroSessionRow) -> NaroSessionRow {
        guard let id = row.choice.target.sessionID,
              let pinned = pendingPins[PinTarget(kind: .conversation, id: id)] else { return row }
        var row = row
        row.pinned = pinned
        return row
    }

    func setPinned(_ kind: PinKind, id: String, pinned: Bool, onFailure: @escaping () -> Void) {
        let key = PinTarget(kind: kind, id: id)
        guard pendingPins.updateValue(pinned, forKey: key) == nil else { return }
        let scope = client.historyCacheScope
        Task {
            while let desired = pendingPins[key] {
                let response = try? await client.request("/\(kind.rawValue)/\(NaroClient.segment(id))",
                    method: "PATCH", body: ["pinned": .flag(desired)], quiet: true)
                guard scope == client.historyCacheScope else { pendingPins[key] = nil; return }
                let saved = response?["id"].optionalString == id ? response?["pinned"].optionalBool : nil
                if let saved {
                    switch kind {
                    case .project:
                        if let index = savedProjects.firstIndex(where: { $0.id == id }) { savedProjects[index].pinned = saved }
                    case .conversation:
                        if let index = allRows.firstIndex(where: { $0.choice.target.sessionID == id }) { allRows[index].pinned = saved }
                    }
                }
                if pendingPins[key] != desired { continue }
                pendingPins[key] = nil
                if saved == nil { onFailure() }
                deferredWorkspace = nil
                await refresh()
                break
            }
        }
    }

    private func applyWorkspace(_ reply: WorkspaceReply) {
        workspaceIssue = reply.problem
        if reply.accessDenied {
            projectsLoaded = false
            archiveLoaded = false
            savedProjects = []
            allRows = []
            sessionsByID = [:]
        }
        if let availableProviders = reply.availableProviders {
            client.availableProviders = availableProviders
        }
        guard let loadedProjects = reply.projects else { return }
        savedProjects = loadedProjects.filter { !$0.archived }.sorted {
            if $0.updatedAt != $1.updatedAt { return $0.updatedAt > $1.updatedAt }
            return $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending
        }
        var seen = Set<String>()
        let returnedIDs = Set(reply.rows.map(\.id))
        let cachedArchive = reply.includesArchived ? [] : allRows.filter { $0.archived && !returnedIDs.contains($0.id) }
        allRows = (reply.rows + cachedArchive)
            .sorted { ($0.updated ?? .distantPast) > ($1.updated ?? .distantPast) }
            .filter { seen.insert($0.id).inserted }
        projectsLoaded = true
        if reply.includesArchived { archiveLoaded = true }
        sessionsByID = Dictionary(uniqueKeysWithValues: allRows.map { ($0.id, $0.choice) })
        localConversations = localConversations.filter { _, model in
            guard let id = model.sessionID else { return true }
            return sessionsByID["conv:\(id)"] == nil
        }
        listRevision += 1
    }

    func poll() async {
        guard !activityInFlight else { return }
        activityInFlight = true
        defer { activityInFlight = false }
        let revision = attentionRevision
        let requestedAt = ContinuousClock.now
        guard let activity = try? await client.request("/activity"), !Task.isCancelled else { return }
        if revision == attentionRevision {
            let entries = activity["attention"].array.compactMap(SessionAttention.init).compactMap { entry -> SessionAttention? in
                var entry = entry
                for receipt in pendingReads.keys { receipt.hide(from: &entry) }
                return entry.statuses.isEmpty ? nil : entry
            }
            let attention = Dictionary(entries.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
            if attention != attentionByID { attentionByID = attention }
        }
        for read in Array(pendingReads.keys) { sendRead(read) }
        let next = activity["running"].array
        let completed = activity["finished"].array
        if !localConversations.isEmpty {
            let summaries = next + completed
            for model in localConversations.values { model.observeLocalSubmission(summaries) }
        }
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
        let includesArchived: Bool
        var projects: [NaroProject]?
        var rows: [NaroSessionRow] = []
        var availableProviders: [String]?
        var problem: String?
        var accessDenied = false
    }
}
