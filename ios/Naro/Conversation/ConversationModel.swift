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
    var directories = ""
    var files = ""
    var agent = ""
    var worktree = ""

    var parameters: [String: JSON] {
        [
            "additional_directories": .list(paths(directories)),
            "context_files": .list(paths(files))
        ]
    }

    private func paths(_ input: String) -> [JSON] {
        input.split(whereSeparator: \.isNewline)
            .map { String($0).trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
            .map(JSON.text)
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
    var catalog: JSON?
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
    var historyWarning = ""
    var dismissedApproval: String?
    var submittedQuestion: String?
    var transcriptRevision: String?
    private var historyModel: String?
    private var permissionLoaded = false
    private var permissionPersistent = true
    private var lastFinished: String?
    private var locallyStartedRun: String?
    private var localHistoryCount = 0
    private var historyEpoch = 0
    private var optionsRevision = 0
    private var setupsByLocation: [String: ConversationSetup] = [:]

    let onChange: () async -> Void

    init(client: NaroClient, target: ConversationTarget, onChange: @escaping () async -> Void) {
        self.client = client
        self.destination = target
        self.sessionID = target.sessionID
        self.runID = target.initialRunID
        self.onChange = onChange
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

    var canSend: Bool {
        draft.hasContent && (runID != nil || sessionID != nil || !cwd.isEmpty)
            && !submitting && !stopping && acting == nil && !permissionLoading && !permissionWriting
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
        catalog = nil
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
        notice = ""
        restoreModel()
    }

    func acceptRunning(_ running: [JSON]) {
        guard runID == nil, !submitting, let sessionID else { return }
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
        _ = await (models, permissions)
    }

    func loadModels(refresh: Bool = false) async {
        guard !modelsLoading else { return }
        let revision = optionsRevision
        modelsLoading = true
        defer { if revision == optionsRevision { modelsLoading = false } }
        var query = ["settings": "true"]
        if refresh { query["refresh"] = "true" }
        do {
            let response = try await client.request("/models/\(destination.provider)", query: query)
            try Task.checkCancellation()
            guard revision == optionsRevision else { return }
            catalog = response.array.isEmpty ? response : ["models": response]
            if newConversation {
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
            if revision == optionsRevision { report(error) }
        }
    }

    func loadHistory(refresh: Bool = false) async {
        guard let id = sessionID, !historyLoading || refresh else { return }
        historyEpoch += 1
        let epoch = historyEpoch
        historyLoading = true
        defer { if epoch == historyEpoch { historyLoading = false } }
        var query: [String: String] = [:]
        if refresh { query["refresh"] = "true" }
        else if let transcriptRevision { query["since"] = transcriptRevision }
        do {
            let value = try await client.request("/sessions/\(destination.provider)/\(NaroClient.segment(id))", query: query)
            try Task.checkCancellation()
            guard epoch == historyEpoch, id == sessionID else { return }
            session = value["session"]
            let report = value["transcript"]
            if !report.isNull {
                historyWarning = report["warning"].string
                historyModel = report["model"].optionalString
                reconcile(report["messages"].array, revision: report["revision"].optionalString)
            }
            let active = value["active"]
            if !active.isNull, runID == nil, !submitting, active["id"].string != lastFinished {
                attach(active)
            }
        } catch {
            if !(error is CancellationError), !Task.isCancelled, epoch == historyEpoch {
                historyWarning = error.localizedDescription
            }
        }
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
        if !permissionLoaded, !(await loadPermission()) { return }
        guard canSend else { return }
        notice = ""
        let outgoing = draft
        let activeRun = runID
        let options: [String: JSON] = [
            "model": selectedModel.map(JSON.text) ?? .null,
            "reasoning_effort": effort.map(JSON.text) ?? .null,
            "fast_mode": supportsFast ? fast.map(JSON.flag) ?? .null : .null,
            "permission_mode": (permission ?? (destination.provider == "codex" ? effectivePermission : nil)).map(JSON.text) ?? .null,
            "collaboration_mode": collaboration.map(JSON.text) ?? .null
        ]
        let message: [String: JSON] = [
            "prompt": .text(outgoing.prompt),
            "images": .list(outgoing.images.map(\.upload))
        ]
        submitting = true
        draft.clearContent()
        defer { submitting = false }
        do {
            if let activeRun {
                let mode = behavior == "steer" && !outgoing.withdrawn ? "steer" : "queue"
                var payload = message
                payload["mode"] = .text(mode)
                if mode == "queue" { payload["options"] = .record(options) }
                _ = try await client.request(runPath(activeRun) + "/messages", body: payload)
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
                if sessionID == nil { startupDraft = outgoing }
                localHistoryCount = historyCount
                locallyStartedRun = run["id"].optionalString
                attach(run)
                Task { await onChange() }
            }
            if !draft.hasContent, !parkedDrafts.isEmpty { draft = parkedDrafts.removeFirst() }
        } catch {
            var recovered = outgoing
            if draft.hasContent {
                if recovered.images.count + draft.images.count <= 4,
                   (recovered.images + draft.images).reduce(0, { $0 + $1.data.count }) <= 12 * 1024 * 1024 {
                    recovered.text = [outgoing.text, draft.text].filter { !$0.isEmpty }.joined(separator: "\n\n")
                    recovered.images += draft.images
                    draft = recovered
                } else {
                    insertDraft(recovered)
                }
            } else {
                draft = recovered
            }
            report(error)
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
                        if let original = startupDraft {
                            startupDraft = nil
                            if sessionID == nil { insertDraft(original) }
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
        let hadSession = sessionID != nil
        let wasFirst = snapshot == nil
        snapshot = value
        runModel = value["model"].optionalString ?? runModel
        if sessionID == nil, let id = value["session_id"].optionalString {
            sessionID = id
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
        if wasFirst, locallyStartedRun != value["id"].optionalString, !history.isEmpty {
            reconcile(history, revision: transcriptRevision)
        }
        if let original = startupDraft, sessionID != nil || value["status"].string != "running" {
            startupDraft = nil
            if sessionID == nil { insertDraft(original) }
        }
        if !hadSession, sessionID != nil {
            Task { await onChange() }
        }
        if value["status"].string != "running" {
            lastFinished = value["id"].optionalString
            runID = nil
            stopping = false
            Task {
                await loadHistory(refresh: true)
                await onChange()
            }
        }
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

    func decide(_ allow: Bool, approval: JSON) async {
        guard let runID, acting == nil else { return }
        let id = approval["id"].string
        acting = id
        defer { acting = nil }
        do {
            _ = try await client.request(runPath(runID) + "/approval", body: ["approval_id": .text(id), "allow": .flag(allow)])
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

    func report(_ error: Error) {
        if !(error is CancellationError), !Task.isCancelled { notice = error.localizedDescription }
    }

    private static func status(_ error: Error) -> Int? {
        (error as? NaroProblem)?.status
    }
}
