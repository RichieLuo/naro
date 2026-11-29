import Foundation
import Observation

struct ConversationTarget: Identifiable, Equatable {
    var id: String
    var provider: String
    var sessionID: String? = nil
    var cwd: String = ""
    var projectID: String? = nil
    var title: String = ""
    var initialRunID: String? = nil
}

struct ConversationStaging: Equatable {
    var prompt: String? = nil
    var directories: String? = nil
    var files: String? = nil
    var agent: String? = nil
    var worktree: String? = nil
    var model: String? = nil
    var effort: String? = nil
    var fast: Bool? = nil
    var permission: String? = nil
    var showTurnID: String? = nil
    var searchTerm: String? = nil
    var showSetup = false
}

struct ConversationContext: Equatable {
    var session: JSON? = nil
    var sessionID: String? = nil
    var cwd: String = ""
    var runID: String? = nil
    var usage: JSON? = nil
    var starting = false
    var model: String? = nil

    var busy: Bool { runID != nil || starting }
}

struct ConversationImage: Identifiable, Equatable {
    let id = UUID()
    let name: String
    let data: Data
    var normalized = false

    var upload: JSON {
        if normalized {
            return ["name": "image.png", "display_name": .text(name), "data": .text(data.base64EncodedString())]
        }
        return ["name": .text(name), "data": .text(data.base64EncodedString())]
    }
}

struct ConversationSetup: Equatable {
    static let maxPaths = 16

    var directories = ""
    var files = ""
    var agent = ""
    var worktree = ""

    var directoryList: [String] {
        get { Self.parsePaths(directories) }
        set { directories = Self.normalized(newValue).joined(separator: "\n") }
    }

    var fileList: [String] {
        get { Self.parsePaths(files) }
        set { files = Self.normalized(newValue).joined(separator: "\n") }
    }

    var parameters: [String: JSON] {
        [
            "additional_directories": .list(directoryList.map(JSON.text)),
            "context_files": .list(fileList.map(JSON.text))
        ]
    }

    static func parsePaths(_ input: String) -> [String] {
        normalized(
            input.split(whereSeparator: \.isNewline)
                .map { String($0).trimmingCharacters(in: .whitespacesAndNewlines) }
        )
    }

    static func normalized(_ items: [String]) -> [String] {
        var seen = Set<String>()
        var result: [String] = []
        for item in items {
            let trimmed = item.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmed.isEmpty, seen.insert(trimmed).inserted else { continue }
            result.append(trimmed)
            if result.count >= maxPaths { break }
        }
        return result
    }
}

struct ConversationDraft: Equatable {
    var text = ""
    var images: [ConversationImage] = []
    var setup = ConversationSetup()
    var withdrawn = false

    var prompt: String { text.trimmingCharacters(in: .whitespacesAndNewlines) }
    var hasContent: Bool { !prompt.isEmpty || !images.isEmpty }

    mutating func clearContent() {
        text = ""
        images = []
        withdrawn = false
    }
}

struct ConversationOutgoing: Identifiable, Equatable {
    enum Delivery: Equatable {
        case sending
        case failed(String)
        case unconfirmed(String)
    }

    let id = UUID().uuidString.lowercased()
    let draft: ConversationDraft
    let followUpRunID: String?
    var priorFollowUps: Set<String>
    var delivery = Delivery.sending
    var acknowledged = false
    var startedRunID: String?
}

struct ConversationOutboxKey: Hashable {
    let provider: String
    let sessionID: String?
    let draftID: String?
}

struct ConversationUnsentFollowUp: Identifiable {
    let runID: String
    let entry: JSON
    var id: String { entry["id"].string }
}

@MainActor
@Observable
final class ConversationModel {
    let client: NaroClient
    private(set) var destination: ConversationTarget
    var sessionID: String?
    var session: JSON?
    var runID: String?
    var runModel: String?
    var draft = ConversationDraft()
    var parkedDrafts: [ConversationDraft] = []
    var startupDraft: ConversationDraft?
    var snapshot: JSON?
    var history: [JSON] = []
    var historyLoading = false
    var catalog: JSON? { client.modelCatalogs.catalogs[destination.provider] }
    var model: String?
    var effort: String?
    var fast: Bool?
    var collaboration: String?
    var permission: String?
    var permissionLoading = false
    var permissionWriting = false
    var modelsLoading = false
    var submitting = false
    var stopping = false
    var acting: String?
    var notice = ""
    var historyWarning: String { historyRequestWarning.isEmpty ? transcriptWarning : historyRequestWarning }
    var dismissedApproval: String?
    var submittedQuestion: String?
    var transcriptRevision: String?
    private var historyModel: String?
    private var transcriptWarning = ""
    private var historyRequestWarning = ""
    @ObservationIgnored private var cachedHistoryReport: JSON?
    private var permissionLoaded = false
    private var permissionPersistent = true
    private var lastFinished: String?
    private var locallyStartedRun: String?
    private var localHistoryCount = 0
    private var historyEpoch = 0
    private var restoredHistory = false
    private var optionsRevision = 0
    @ObservationIgnored private var modelsRequestRevision: Int?
    private var setupsByLocation: [String: ConversationSetup] = [:]
    private var offlineNotice = false

    let onChange: () async -> Void
    private let onLiveActivity: (ConversationLiveActivityEvent) -> Void
    private let onReplyCompleted: () -> Void

    init(client: NaroClient, target: ConversationTarget, onChange: @escaping () async -> Void,
         onLiveActivity: @escaping (ConversationLiveActivityEvent) -> Void,
         onReplyCompleted: @escaping () -> Void) {
        self.client = client
        self.destination = target
        self.sessionID = target.sessionID
        self.runID = target.initialRunID
        self.onChange = onChange
        self.onLiveActivity = onLiveActivity
        self.onReplyCompleted = onReplyCompleted
        if target.sessionID == nil {
            restoreModel()
        }
    }

    var cwd: String {
        session?["cwd"].optionalString ?? destination.cwd
    }

    var context: ConversationContext {
        let liveUsage = snapshot?["replies"].array.reversed().lazy.compactMap {
            $0["work"]["context"].isNull ? nil : $0["work"]["context"]
        }.first
        let historyUsage = history.reversed().lazy.compactMap {
            $0["work"]["context"].isNull ? nil : $0["work"]["context"]
        }.first
        return ConversationContext(
            session: session,
            sessionID: sessionID,
            cwd: cwd,
            runID: runID,
            usage: liveUsage ?? historyUsage,
            starting: submitting,
            model: selectedModel
        )
    }

    var availableModels: [JSON] {
        let choices = catalog?["models"].array ?? []
        return choices.filter { !$0["id"].string.isEmpty && $0["id"].string.lowercased() != "default" }
    }

    var selectedModel: String? {
        [model, runModel, historyModel, session?["model"].optionalString,
         sessionID == nil && runID == nil ? catalog?["default_model"].optionalString : nil]
            .compactMap { $0 }
            .first { !$0.isEmpty && $0.lowercased() != "default" }
    }

    var currentModel: JSON? { availableModels.first { $0["id"].string == selectedModel } }
    var effectiveEffort: String? { effort ?? currentModel?["default_reasoning_effort"].optionalString }
    var supportsFast: Bool { currentModel?["fast_mode"].bool == true }
    var effectiveFast: Bool { fast ?? currentModel?["default_fast_mode"].bool ?? false }
    var permissions: [JSON] { catalog?["permission_modes"].array ?? [] }
    var effectivePermission: String? { permission ?? catalog?["default_permission_mode"].optionalString }
    var newConversation: Bool { runID == nil && sessionID == nil && snapshot == nil }

    private var outboxKey: ConversationOutboxKey {
        ConversationOutboxKey(provider: destination.provider, sessionID: sessionID, draftID: sessionID == nil ? destination.id : nil)
    }

    var outgoingMessages: [ConversationOutgoing] { client.conversationOutbox[outboxKey] ?? [] }

    var earlierUnsent: [ConversationUnsentFollowUp] {
        let current = snapshot?["id"].optionalString
        return (client.unsentFollowUps[outboxKey] ?? []).filter { $0.runID != current }
    }

    var canSend: Bool {
        draft.hasContent && (runID != nil || sessionID != nil || !cwd.isEmpty)
            && !submitting && !stopping && acting == nil && !permissionLoading && !permissionWriting
            && !outgoingMessages.contains { $0.delivery == .sending && !$0.acknowledged && $0.startedRunID == nil }
    }

    var hasPending: Bool {
        snapshot?["follow_ups"].array.contains { $0["delivery"].string != "sent" } == true
    }

    var approval: JSON? {
        guard let value = snapshot?["approval"], !value.isNull, value["id"].string != dismissedApproval else { return nil }
        return value
    }

    var question: JSON? {
        guard !stopping, runID != nil,
              let value = snapshot?["question"], !value.isNull,
              value["id"].string != submittedQuestion else { return nil }
        return value
    }

    func setDestination(_ value: ConversationTarget) {
        let providerChanged = destination.provider != value.provider
        if value.cwd != destination.cwd, sessionID == nil, runID == nil {
            setupsByLocation[destination.cwd] = draft.setup
            draft.setup = setupsByLocation[value.cwd] ?? ConversationSetup()
        }
        destination = value
        guard providerChanged else { return }
        optionsRevision += 1
        model = nil
        effort = nil
        fast = nil
        collaboration = nil
        permission = nil
        permissionLoading = false
        permissionWriting = false
        permissionLoaded = false
        permissionPersistent = true
        modelsLoading = false
        modelsRequestRevision = nil
        notice = ""
        restoreModel()
    }

    func acceptRunning(_ running: [JSON]) {
        guard runID == nil, !submitting else { return }
        if attachMatchingOutgoingRun(running) { return }
        guard let sessionID else { return }
        if let run = running.first(where: {
            $0["provider"].string == destination.provider && $0["session_id"].string == sessionID
                && $0["id"].string != lastFinished
        }) {
            attach(run)
        }
    }

    func load() async {
        async let models: Void = loadModels()
        async let permissions: Bool = loadPermission()
        await loadHistory()
        await recoverOutgoingRuns()
        _ = await (models, permissions)
    }

    func loadModels(refresh: Bool = false) async {
        let revision = optionsRevision
        if modelsRequestRevision == revision {
            if refresh { modelsLoading = true }
            return
        }
        modelsRequestRevision = revision
        let previous = catalog
        // A warm automatic refresh is invisible. Only cold loads and the small manual
        // refresh control show progress; the current list remains interactive.
        modelsLoading = refresh || previous == nil
        defer {
            if revision == optionsRevision {
                modelsLoading = false
                modelsRequestRevision = nil
            }
        }
        do {
            let response = try await client.loadModelCatalog(destination.provider, refresh: refresh)
            try Task.checkCancellation()
            guard revision == optionsRevision, response != previous else { return }
            if newConversation, previous == nil {
                if let model, !availableModels.contains(where: { $0["id"].string == model }) {
                    self.model = nil
                    effort = nil
                    fast = nil
                }
                if let effort, !(currentModel?["reasoning_efforts"].array.contains { $0["id"].string == effort } ?? false) {
                    self.effort = nil
                }
                if !supportsFast { fast = nil }
            }
        } catch {
            if revision == optionsRevision, catalog == nil { report(error) }
        }
    }

    func loadHistory(refresh: Bool = false) async {
        guard let id = sessionID, !historyLoading || refresh else { return }
        historyEpoch += 1
        let epoch = historyEpoch
        let provider = destination.provider
        let scope = client.historyCacheScope
        let key = scope.map { ConversationHistoryCache.Key(scope: $0, provider: provider, sessionID: id) }
        let cache = ConversationHistoryCache.shared
        historyLoading = true
        defer { if epoch == historyEpoch { historyLoading = false } }
        if !restoredHistory, let key {
            let cached = await cache.read(key)
            guard !Task.isCancelled, epoch == historyEpoch, id == sessionID, client.historyCacheScope == scope else { return }
            restoredHistory = true
            if let cached {
                cachedHistoryReport = cached
                historyModel = cached["model"].optionalString
                transcriptWarning = cached["warning"].string
                reconcile(cached["messages"].array, revision: cached["revision"].optionalString)
            }
        }
        let cacheRequest: UUID?
        if let key { cacheRequest = await cache.begin(key) }
        else { cacheRequest = nil }
        var update = ConversationHistoryCache.Update.unchanged
        var query: [String: String] = [:]
        if refresh { query["refresh"] = "true" }
        else if let transcriptRevision { query["since"] = transcriptRevision }
        do {
            try Task.checkCancellation()
            if epoch != historyEpoch || client.historyCacheScope != scope { throw CancellationError() }
            let value = try await client.request("/sessions/\(provider)/\(NaroClient.segment(id))", query: query)
            try Task.checkCancellation()
            if epoch != historyEpoch || sessionID != id || client.historyCacheScope != scope { throw CancellationError() }
            clearOfflineNotice()
            session = value["session"]
            let report = value["transcript"]
            let active = value["active"]
            historyRequestWarning = ""
            if !report.isNull {
                let messages = report["messages"].array
                let revision = report["revision"].optionalString
                let warning = report["warning"].string
                // An active run or a failed history read can return an empty report.
                if messages.isEmpty, warning == "Claude Code 的原始会话文件已经移动或清理" {
                    clearHistory()
                    historyRequestWarning = warning
                    update = .remove
                } else if !messages.isEmpty || revision != nil || (warning.isEmpty && active.isNull) {
                    historyModel = report["model"].optionalString
                    transcriptWarning = warning
                    reconcile(messages, revision: revision)
                    if report != cachedHistoryReport {
                        cachedHistoryReport = report
                        update = .replace(report)
                    }
                } else {
                    historyRequestWarning = warning
                }
            }
            if !active.isNull, runID == nil, !submitting, active["id"].string != lastFinished {
                attach(active)
            }
        } catch {
            if !(error is CancellationError), !Task.isCancelled, epoch == historyEpoch,
               sessionID == id, client.historyCacheScope == scope {
                historyRequestWarning = error.localizedDescription
                let status = Self.status(error)
                if status == 404 || status == 410 ||
                    (status == 400 && historyRequestWarning == "找不到这个原始会话，请刷新历史") {
                    clearHistory()
                    update = .remove
                }
            }
        }
        if let key, let cacheRequest { await cache.finish(key, request: cacheRequest, update: update) }
    }

    private func clearHistory() {
        cachedHistoryReport = nil
        history = []
        historyModel = nil
        transcriptWarning = ""
        transcriptRevision = nil
    }

    private func reconcile(_ messages: [JSON], revision: String?) {
        guard let snapshot else {
            history = messages
            transcriptRevision = revision
            return
        }
        let followUps = snapshot["follow_ups"].array
        let sent = followUps.filter { $0["delivery"].string == "sent" }
        let prompts = [snapshot["prompt"].string] + sent.map { $0["prompt"].string }
        let firstCandidate = snapshot["id"].optionalString == locallyStartedRun ? min(localHistoryCount, messages.count) : 0
        guard let index = messages.indices.dropFirst(firstCandidate).first(where: {
            matchesPrompt(messages[$0], prompts[0])
                && matchesPrompts(prompts, in: messages[$0...], allowPartial: runID != nil)
        }) else {
            if runID != nil {
                history = messages
                transcriptRevision = revision
            }
            return
        }
        let suffix = Array(messages[index...])
        if runID == nil,
           followUps.allSatisfy({ $0["delivery"].string == "sent" }),
           containsReplies(snapshot["replies"].array, in: suffix, stopped: snapshot["status"].string == "stopped") {
            self.snapshot = nil
            runModel = nil
            history = messages
            transcriptRevision = revision
        } else {
            history = Array(messages[..<index])
            if runID != nil { transcriptRevision = revision }
        }
    }

    private func matchesPrompt(_ entry: JSON, _ prompt: String) -> Bool {
        guard entry["role"].string == "user" else { return false }
        let value = entry["text"].string.trimmingCharacters(in: .whitespacesAndNewlines)
        return value == prompt || value.replacingOccurrences(
            of: "(?:\\n?\\[图片\\])+$", with: "", options: .regularExpression
        ).trimmingCharacters(in: .whitespacesAndNewlines) == prompt
    }

    private func matchesPrompts(_ prompts: [String], in messages: ArraySlice<JSON>, allowPartial: Bool) -> Bool {
        var next = 0
        for entry in messages where entry["role"].string == "user" {
            guard next < prompts.count, matchesPrompt(entry, prompts[next]) else { return false }
            next += 1
        }
        return allowPartial || next == prompts.count
    }

    private func containsReplies(_ replies: [JSON], in messages: [JSON], stopped: Bool) -> Bool {
        let assistants = messages.filter { $0["role"].string == "assistant" }
        let agents = assistants.flatMap { $0["work"]["agents"].array }
        let notes = assistants.flatMap { $0["work"]["steps"].array }.filter { $0["kind"].string == "note" }
        let allText = assistants.map { $0["text"].string }.joined(separator: "\n\n")
        return replies.allSatisfy { reply in
            let text = reply["text"].string
            return (text.isEmpty || allText.contains(text))
                && reply["work"]["agents"].array.allSatisfy { expected in
                    agents.contains {
                        $0["id"] == expected["id"]
                            && (stopped || expected["status"].isNull || expected["status"] == $0["status"])
                    }
                }
                && reply["work"]["steps"].array.filter { $0["kind"].string == "note" }.allSatisfy { expected in
                    notes.contains { $0["text"] == expected["text"] }
                }
        }
    }

    private func permissionQuery() -> [String: String] {
        if let sessionID { return ["session_id": sessionID] }
        if let runID { return ["run_id": runID] }
        return [:]
    }

    @discardableResult
    func loadPermission() async -> Bool {
        guard !permissionLoading, !permissionWriting else { return permissionLoaded }
        let revision = optionsRevision
        permissionLoading = true
        defer { if revision == optionsRevision { permissionLoading = false } }
        let query = permissionQuery()
        do {
            let value = try await client.request("/permissions/\(destination.provider)", query: query)
            try Task.checkCancellation()
            guard revision == optionsRevision, query == permissionQuery() else { return permissionLoaded }
            permission = value.optionalString
            permissionLoaded = true
            return true
        } catch {
            guard revision == optionsRevision else { return false }
            if Self.status(error) == 404 {
                permissionPersistent = false
                permissionLoaded = true
                return true
            }
            report(error)
            return false
        }
    }

    func setPermission(_ id: String?) async {
        guard !permissionLoading, !permissionWriting, !submitting else { return }
        guard permissionPersistent else {
            permission = id
            return
        }
        let revision = optionsRevision
        permissionWriting = true
        defer { if revision == optionsRevision { permissionWriting = false } }
        var payload = permissionQuery().mapValues(JSON.text)
        payload["permission_mode"] = id.map(JSON.text) ?? .null
        do {
            _ = try await client.request("/permissions/\(destination.provider)", body: payload)
            guard revision == optionsRevision else { return }
            permission = id
            permissionLoaded = true
        } catch {
            if revision == optionsRevision { report(error) }
        }
    }

    func chooseModel(_ id: String) {
        if id != selectedModel {
            effort = nil
            fast = nil
        }
        model = id
        saveModel()
    }

    func chooseEffort(_ id: String) {
        model = selectedModel
        effort = id
        saveModel()
    }

    func toggleFast() {
        guard supportsFast else { return }
        model = selectedModel
        fast = !effectiveFast
        saveModel()
    }

    private struct SavedModel: Codable {
        var id: String?
        var effort: String?
        var fast: Bool?
    }

    private var modelKey: String { "naro.ios.models.\(client.address.absoluteString).\(destination.provider)" }

    private func restoreModel() {
        if let data = UserDefaults.standard.data(forKey: modelKey),
           let preference = try? JSONDecoder().decode(SavedModel.self, from: data) {
            model = preference.id
            effort = preference.effort
            fast = preference.fast
        }
    }

    private func saveModel() {
        if let data = try? JSONEncoder().encode(SavedModel(id: model, effort: effort, fast: fast)) {
            UserDefaults.standard.set(data, forKey: modelKey)
        }
    }

    func stage(_ input: ConversationStaging) async {
        if let prompt = input.prompt {
            var replacement = ConversationDraft()
            replacement.text = prompt
            replacement.setup = draft.setup
            insertDraft(replacement)
        }
        if let value = input.directories { draft.setup.directories = value }
        if let value = input.files { draft.setup.files = value }
        if let value = input.agent { draft.setup.agent = value }
        if let value = input.worktree { draft.setup.worktree = value }
        if let value = input.model { chooseModel(value) }
        if let value = input.effort { chooseEffort(value) }
        if let value = input.fast {
            fast = value
            saveModel()
        }
        if let value = input.permission { await setPermission(value) }
    }

    func insertDraft(_ replacement: ConversationDraft) {
        if draft.hasContent || draft.withdrawn { parkedDrafts.append(draft) }
        draft = replacement
    }

    func switchDraft() {
        guard !parkedDrafts.isEmpty, !submitting, acting == nil else { return }
        insertDraft(parkedDrafts.removeFirst())
    }

    func send(behavior: String) async {
        guard canSend else { return }
        notice = ""
        let outgoing = draft
        let activeRun = runID
        let key = outboxKey
        let attempt = ConversationOutgoing(
            draft: outgoing, followUpRunID: activeRun,
            priorFollowUps: Set(snapshot?["follow_ups"].array.map { $0["id"].string } ?? [])
        )
        let scope = client.historyCacheScope
        client.conversationOutbox[key, default: []].append(attempt)
        submitting = true
        draft.clearContent()
        onLiveActivity(.submitted(
            messageID: attempt.id, provider: destination.provider, sessionID: sessionID, activeRunID: activeRun,
            taskTitle: activeRun == nil ? outgoing.prompt : snapshot?["prompt"].optionalString
        ))
        defer { submitting = false }
        if !permissionLoaded, !(await loadPermission()) {
            updateOutgoing(attempt.id, scope: scope) { $0.delivery = .failed(notice) }
            if activeRun == nil { onLiveActivity(.rejected(messageID: attempt.id)) }
            notice = ""
            return
        }
        let options: [String: JSON] = [
            "model": selectedModel.map(JSON.text) ?? .null,
            "reasoning_effort": effort.map(JSON.text) ?? .null,
            "fast_mode": supportsFast ? fast.map(JSON.flag) ?? .null : .null,
            "permission_mode": (permission ?? (destination.provider == "codex" ? effectivePermission : nil)).map(JSON.text) ?? .null,
            "collaboration_mode": collaboration.map(JSON.text) ?? .null
        ]
        let message: [String: JSON] = [
            "client_message_id": .text(attempt.id),
            "prompt": .text(outgoing.prompt),
            "images": .list(outgoing.images.map(\.upload))
        ]
        do {
            if let activeRun {
                let mode = behavior == "steer" && !outgoing.withdrawn ? "steer" : "queue"
                var payload = message
                payload["mode"] = .text(mode)
                if mode == "queue" { payload["options"] = .record(options) }
                _ = try await client.request(runPath(activeRun) + "/messages", body: payload)
                updateOutgoing(attempt.id, scope: scope) { $0.acknowledged = true }
                if let snapshot, snapshot["id"].string == activeRun {
                    reconcileOutgoing(snapshot)
                } else if runID != activeRun {
                    await recoverOutgoingRuns()
                }
            } else {
                var payload = message.merging(options) { first, _ in first }
                for (key, value) in outgoing.setup.parameters { payload[key] = value }
                payload["provider"] = .text(destination.provider)
                payload["session_id"] = sessionID.map(JSON.text) ?? .null
                payload["cwd"] = .text(cwd)
                if sessionID == nil { payload["project_id"] = destination.projectID.map(JSON.text) ?? .null }
                if destination.provider != "codex", !outgoing.setup.agent.isEmpty { payload["agent"] = .text(outgoing.setup.agent) }
                if destination.provider == "claude", sessionID == nil, !outgoing.setup.worktree.isEmpty {
                    payload["worktree"] = .text(outgoing.setup.worktree)
                }
                let historyCount = history.count
                let run = try await client.request("/runs", body: payload)
                guard let id = run["id"].optionalString else { throw NaroProblem("电脑端响应无效") }
                if sessionID == nil { startupDraft = outgoing }
                localHistoryCount = historyCount
                locallyStartedRun = id
                updateOutgoing(attempt.id, scope: scope) { $0.startedRunID = id }
                attach(run)
                onLiveActivity(.accepted(messageID: attempt.id, run: run))
                Task { await onChange() }
            }
            if !draft.hasContent, !parkedDrafts.isEmpty { draft = parkedDrafts.removeFirst() }
        } catch {
            let status = Self.status(error)
            let unconfirmed = status == nil || status == 408 || status == 502 || status == 504
                || (status == 503 && (error as? NaroProblem)?.offline != true)
            updateOutgoing(attempt.id, scope: scope) {
                $0.delivery = unconfirmed ? .unconfirmed(error.localizedDescription) : .failed(error.localizedDescription)
            }
            if unconfirmed, activeRun == nil, let activity = try? await client.request("/activity") {
                _ = attachMatchingOutgoingRun(activity["running"].array + activity["finished"].array)
            } else if !unconfirmed, activeRun == nil {
                onLiveActivity(.rejected(messageID: attempt.id))
            }
        }
    }

    private func updateOutgoing(_ id: String, scope: String?, _ update: (inout ConversationOutgoing) -> Void) {
        guard client.historyCacheScope == scope else { return }
        let key = outboxKey
        guard let index = client.conversationOutbox[key]?.firstIndex(where: { $0.id == id }) else { return }
        if var item = client.conversationOutbox[key]?[index] {
            update(&item)
            client.conversationOutbox[key]?[index] = item
        }
    }

    func editOutgoing(_ message: ConversationOutgoing) {
        guard message.delivery != .sending, !submitting else { return }
        client.conversationOutbox[outboxKey]?.removeAll { $0.id == message.id }
        insertDraft(message.draft)
    }

    private func attachMatchingOutgoingRun(_ summaries: [JSON]) -> Bool {
        guard let run = summaries.first(where: { summary in
            let id = summary["id"].optionalString
            let token = summary["client_message_id"].optionalString
            return id != nil && outgoingMessages.contains { item in
                item.followUpRunID == nil && (item.id == token || item.startedRunID == id)
            }
        }) else { return false }
        localHistoryCount = history.count
        locallyStartedRun = run["id"].optionalString
        if let token = run["client_message_id"].optionalString {
            let newlyAccepted = outgoingMessages.contains { $0.id == token && $0.startedRunID == nil }
            updateOutgoing(token, scope: client.historyCacheScope) { $0.startedRunID = locallyStartedRun }
            if newlyAccepted { onLiveActivity(.accepted(messageID: token, run: run)) }
        }
        attach(run)
        return true
    }

    private func reconcileOutgoing(_ value: JSON) {
        let run = value["id"].optionalString
        let token = value["client_message_id"].optionalString
        let followUps = value["follow_ups"].array
        let finished = value["status"].string != "running"
        let key = outboxKey
        guard var entries = client.conversationOutbox[key], !entries.isEmpty else { return }
        var claimed = Set<String>()
        entries.removeAll { item in
            if let expected = item.followUpRunID {
                guard expected == run else { return false }
                if followUps.contains(where: { $0["client_message_id"].string == item.id }) { return true }
                guard item.acknowledged else { return false }
                // Older hosts omit the request ID. Wait for their acknowledgement before matching a new entry.
                let prompt = item.draft.prompt.isEmpty ? "请查看所附图片。" : item.draft.prompt
                guard let legacy = followUps.first(where: {
                    $0["client_message_id"].isNull && !item.priorFollowUps.contains($0["id"].string)
                        && !claimed.contains($0["id"].string) && $0["prompt"].string == prompt
                        && $0["images"].array.map(\.string) == item.draft.images.map(\.name)
                }) else { return false }
                claimed.insert(legacy["id"].string)
                return true
            }
            return token == item.id || (item.startedRunID != nil && item.startedRunID == run)
        }
        for index in entries.indices where entries[index].followUpRunID == run {
            entries[index].priorFollowUps.formUnion(claimed)
            if finished, entries[index].acknowledged, entries[index].delivery == .sending {
                entries[index].delivery = .unconfirmed("")
            }
        }
        client.conversationOutbox[key] = entries.isEmpty ? nil : entries
    }

    private func recoverOutgoingRuns() async {
        var checked = Set<String>()
        for message in outgoingMessages.reversed() {
            if case .failed = message.delivery { continue }
            guard let id = message.followUpRunID ?? message.startedRunID, id != runID,
                  checked.insert(id).inserted else { continue }
            do {
                let value = try await client.request(runPath(id))
                try Task.checkCancellation()
                guard value["id"].string == id, id != runID else { continue }
                if runID == nil, snapshot == nil, id != lastFinished {
                    if value["status"].string == "running" { attach(value) }
                    applySnapshot(value)
                } else {
                    reconcileOutgoing(value)
                    rememberUnsent(value, runID: id)
                }
            } catch {
                if Self.status(error) == 404 {
                    markRunUnavailable(id, error: error)
                }
            }
        }
    }

    private func markRunUnavailable(_ id: String, error: Error) {
        let key = outboxKey
        guard var entries = client.conversationOutbox[key] else { return }
        for index in entries.indices where entries[index].startedRunID == id || entries[index].followUpRunID == id {
            if entries[index].delivery == .sending { entries[index].delivery = .unconfirmed(error.localizedDescription) }
        }
        client.conversationOutbox[key] = entries
    }

    private func rememberUnsent(_ value: JSON, runID: String) {
        let key = outboxKey
        let known = Set(client.unsentFollowUps[key]?.map(\.id) ?? [])
        let unsent = value["follow_ups"].array.filter {
            $0["delivery"].string == "unsent" && !known.contains($0["id"].string)
        }
        if !unsent.isEmpty {
            client.unsentFollowUps[key, default: []].append(contentsOf: unsent.map {
                ConversationUnsentFollowUp(runID: runID, entry: $0)
            })
        }
    }

    private func attach(_ run: JSON) {
        guard let id = run["id"].optionalString else { return }
        if snapshot?["id"].optionalString != id {
            snapshot = nil
            dismissedApproval = nil
            submittedQuestion = nil
        }
        runID = id
        runModel = run["model"].optionalString
    }

    private func runPath(_ id: String) -> String { "/runs/\(NaroClient.segment(id))" }

    func watch(_ id: String) async {
        guard runID == id else { return }
        let endpoint = runPath(id)
        while runID == id && !Task.isCancelled {
            var ready = false
            let stream = Task { @MainActor in
                for try await event in client.events(endpoint + "/events") {
                    try Task.checkCancellation()
                    guard runID == id else { break }
                    if event.name == "snapshot", event.data["id"].string == id {
                        ready = true
                        applySnapshot(event.data)
                    } else if event.name == "delta", ready {
                        applyDelta(event.data)
                    }
                }
            }
            let initial = Task { @MainActor in
                try await Task.sleep(for: .seconds(3.5))
                if !ready { stream.cancel() }
            }
            let result = await withTaskCancellationHandler {
                await stream.result
            } onCancel: {
                stream.cancel()
                initial.cancel()
            }
            initial.cancel()
            if case .failure(let error) = result, Self.status(error) == 401 { report(error) }
            guard runID == id, !Task.isCancelled else { break }
            // Fall back to snapshots when a relay cannot deliver server-sent events.
            let retries = ready ? 2 : 9
            for _ in 0..<retries {
                guard runID == id, !Task.isCancelled else { break }
                do {
                    let response = try await client.request(endpoint)
                    try Task.checkCancellation()
                    if runID == id, response["id"].string == id { applySnapshot(response) }
                } catch {
                    if Self.status(error) == 404, runID == id {
                        lastFinished = id
                        runID = nil
                        stopping = false
                        markRunUnavailable(id, error: error)
                        if let original = startupDraft {
                            startupDraft = nil
                            if sessionID == nil, !outgoingMessages.contains(where: { $0.startedRunID == id }) {
                                insertDraft(original)
                            }
                        }
                        Task { await onChange() }
                    }
                    report(error)
                }
                if runID == id { try? await Task.sleep(for: .seconds(0.75)) }
            }
        }
    }

    private func applySnapshot(_ value: JSON) {
        let previous = snapshot
        let id = value["id"].optionalString
        let status = value["status"].string
        let hadSession = sessionID != nil
        snapshot = value
        reconcileOutgoing(value)
        runModel = value["model"].optionalString ?? runModel
        if sessionID == nil, let id = value["session_id"].optionalString {
            let draftKey = outboxKey
            sessionID = id
            if let messages = client.conversationOutbox.removeValue(forKey: draftKey) {
                client.conversationOutbox[outboxKey, default: []].append(contentsOf: messages)
            }
            if let messages = client.unsentFollowUps.removeValue(forKey: draftKey) {
                client.unsentFollowUps[outboxKey, default: []].append(contentsOf: messages)
            }
            var metadata = session?.object ?? [:]
            metadata["id"] = .text(id)
            metadata["provider"] = .text(destination.provider)
            metadata["cwd"] = .text(cwd)
            metadata["title"] = value["title"]
            if let projectID = destination.projectID { metadata["project_id"] = .text(projectID) }
            session = .record(metadata)
        }
        if hadSession, var metadata = session?.object, !value["title"].string.isEmpty, metadata["title"] != value["title"] {
            metadata["title"] = value["title"]
            session = .record(metadata)
        }
        if previous == nil, locallyStartedRun != id, !history.isEmpty {
            reconcile(history, revision: transcriptRevision)
        }
        if let original = startupDraft, sessionID != nil || status != "running" {
            startupDraft = nil
            if sessionID == nil { insertDraft(original) }
        }
        if !hadSession, sessionID != nil {
            Task { await onChange() }
        }
        if let id {
            rememberUnsent(value, runID: id)
            let wasRunning = previous?["id"].optionalString == id && previous?["status"].string == "running"
            if status == "complete", wasRunning || locallyStartedRun == id {
                onReplyCompleted()
            } else if status == "running", wasRunning, let previous,
                      Self.sentQueueCount(value) > Self.sentQueueCount(previous) {
                // The service only dispatches a queued message after the preceding reply succeeds.
                onReplyCompleted()
            }
        }
        if status != "running" {
            if ["complete", "failed", "stopped"].contains(status) {
                onLiveActivity(.finished(snapshot: value))
            }
            lastFinished = id
            runID = nil
            stopping = false
            Task {
                await loadHistory(refresh: true)
                await onChange()
            }
        }
    }

    private static func sentQueueCount(_ snapshot: JSON) -> Int {
        snapshot["follow_ups"].array.filter { entry in
            entry["mode"].string == "queue" && entry["delivery"].string == "sent"
        }.count
    }

    private func applyDelta(_ value: JSON) {
        guard var state = snapshot?.object else { return }
        state["activity"] = value["activity"]
        var replies = state["replies"]?.array ?? []
        if !value["text"].string.isEmpty {
            if let index = replies.firstIndex(where: { $0["after"] == value["after"] }) {
                var reply = replies[index].object
                reply["text"] = .text(replies[index]["text"].string + value["text"].string)
                reply["naro_streaming_text"] = true
                replies[index] = .record(reply)
            } else {
                replies.append(["after": value["after"], "text": value["text"]])
            }
            state["replies"] = .list(replies)
        }
        snapshot = .record(state)
    }

    func stop() async {
        guard let runID, !stopping else { return }
        stopping = true
        notice = ""
        do {
            _ = try await client.request(runPath(runID) + "/stop", body: [:])
        } catch {
            stopping = false
            report(error)
        }
    }

    func withdraw(_ id: String) async {
        guard let runID, acting == nil, !submitting, !stopping else { return }
        acting = id
        notice = ""
        defer { acting = nil }
        do {
            let response = try await client.request(
                runPath(runID) + "/messages/\(NaroClient.segment(id))/withdraw", body: [:]
            )
            var replacement = ConversationDraft()
            replacement.text = response["prompt"].string
            replacement.withdrawn = true
            replacement.setup = draft.setup
            replacement.images = response["images"].array.compactMap {
                guard let data = Data(base64Encoded: $0["data"].string) else { return nil }
                return ConversationImage(name: $0["name"].string, data: data, normalized: true)
            }
            insertDraft(replacement)
            if var value = snapshot?.object {
                value["follow_ups"] = .list(value["follow_ups"]?.array.filter { $0["id"].string != id } ?? [])
                snapshot = .record(value)
            }
        } catch {
            report(error)
        }
    }

    func steer(_ id: String) async {
        guard let runID, acting == nil, !stopping else { return }
        acting = id
        defer { acting = nil }
        do {
            _ = try await client.request(runPath(runID) + "/messages/\(NaroClient.segment(id))/steer", body: [:])
        } catch {
            report(error)
        }
    }

    enum ApprovalDecision {
        case allow(Bool)
        case option(String)
    }

    func decide(_ decision: ApprovalDecision, approval: JSON) async {
        guard let runID, acting == nil else { return }
        let id = approval["id"].string
        acting = id
        defer { acting = nil }
        let body: [String: JSON] = switch decision {
        case .allow(let allow): ["approval_id": .text(id), "allow": .flag(allow)]
        case .option(let option): ["approval_id": .text(id), "option_id": .text(option)]
        }
        do {
            _ = try await client.request(runPath(runID) + "/approval", body: body)
            dismissedApproval = id
        } catch {
            report(error)
        }
    }

    func answer(_ values: [String: [String]], questionID: String) async throws {
        guard let runID else { return }
        let answers = values.mapValues { JSON.list($0.map(JSON.text)) }
        _ = try await client.request(
            runPath(runID) + "/answer", body: ["question_id": .text(questionID), "answers": .record(answers)]
        )
        submittedQuestion = questionID
    }

    var historyForDisplay: [JSON] { history }

    func handleOnlineRecovered() async {
        clearOfflineNotice()
        if runID == nil, !submitting {
            if outgoingMessages.contains(where: { $0.followUpRunID == nil }),
               let activity = try? await client.request("/activity") {
                _ = attachMatchingOutgoingRun(activity["running"].array + activity["finished"].array)
            }
            await loadHistory()
            await recoverOutgoingRuns()
        }
        if catalog == nil { await loadModels() }
        if !permissionLoaded { _ = await loadPermission() }
    }

    private func clearOfflineNotice() {
        if offlineNotice {
            notice = ""
            offlineNotice = false
        }
    }

    func report(_ error: Error) {
        if !(error is CancellationError), !Task.isCancelled {
            notice = error.localizedDescription
            offlineNotice = (error as? NaroProblem)?.offline == true
        }
    }

    private static func status(_ error: Error) -> Int? {
        (error as? NaroProblem)?.status
    }
}
