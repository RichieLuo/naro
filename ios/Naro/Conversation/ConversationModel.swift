import Foundation
import Observation

struct NewSessionModel: Codable {
    let model: String
    var effort: String?
}

struct NewSessionDefaults: Codable {
    var engine: String?
    var configs: [String: NewSessionModel] = [:]

    static func key(for address: URL) -> String {
        "naro.ios.default-session-model." + address.absoluteString
    }

    static func load(for address: URL) -> Self {
        decode(UserDefaults.standard.data(forKey: key(for: address)) ?? Data())
    }

    static func decode(_ data: Data) -> Self {
        if let saved = try? JSONDecoder().decode(Self.self, from: data) { return saved }
        struct Legacy: Decodable { let provider: String; let model: String }
        if let old = try? JSONDecoder().decode(Legacy.self, from: data) {
            return Self(engine: old.provider, configs: [old.provider: NewSessionModel(model: old.model)])
        }
        return Self()
    }
}

struct ConversationTarget: Identifiable, Equatable {
    var id: String
    var provider: String
    var sessionID: String? = nil
    var cwd: String = ""
    var projectID: String? = nil
    var title: String = ""
    var initialRunID: String? = nil
    var activeProvider: String? = nil
    var linkedProviders: [String] = []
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

struct ConversationImage: Identifiable, Equatable, Sendable {
    let id = UUID()
    let name: String
    let data: Data
    func upload() throws -> JSON {
        guard let (bytes, ext) = ConversationAttachmentImage.prepare(data) else {
            throw NaroProblem(ConversationAttachmentImage.compressionFailed)
        }
        return ["name": .text("image.\(ext)"), "display_name": .text(name), "data": .text(bytes.base64EncodedString())]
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

struct ConversationReference: Identifiable, Equatable {
    static let limit = 5
    static let unavailable = "引用的会话已删除或不可用。"
    let id: String
    let title: String
    let deviceID: String?
    let deviceName: String?
    let conversationID: String?

    init?(_ value: JSON) {
        guard let id = value["id"].optionalString, !id.isEmpty else { return nil }
        self.id = id
        title = value["title"].string
        deviceID = value["device_id"].optionalString
        deviceName = value["device_name"].optionalString
        conversationID = value["conversation_id"].optionalString
    }

    var json: JSON {
        var fields: [String: JSON] = ["id": .text(id), "title": .text(title)]
        if let deviceID { fields["device_id"] = .text(deviceID) }
        if let deviceName { fields["device_name"] = .text(deviceName) }
        if let conversationID { fields["conversation_id"] = .text(conversationID) }
        return .record(fields)
    }
}

struct ConversationDraft: Equatable {
    var text = ""
    var images: [ConversationImage] = []
    var references: [ConversationReference] = []
    var setup = ConversationSetup()
    var withdrawn = false
    var targetProvider: String? = nil
    var modelID: String? = nil
    var effort: String? = nil
    var fast: Bool? = nil
    var collaboration: String? = nil

    var prompt: String { text.trimmingCharacters(in: .whitespacesAndNewlines) }
    var hasContent: Bool { !prompt.isEmpty || !images.isEmpty || !references.isEmpty }

    mutating func clearContent() {
        text = ""
        images = []
        references = []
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
    let targetProvider: String
    let options: [String: JSON]
    let draft: ConversationDraft
    var followUpRunID: String?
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

struct ConversationHistoryRow: Identifiable, Equatable {
    let id: String
    let index: Int
    let token: Int
    let entry: JSON
    let modelChange: ConversationModelChange?

    static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.id == rhs.id && lhs.token == rhs.token && lhs.modelChange == rhs.modelChange
    }
}

@MainActor
@Observable
final class ConversationModel {
    let client: NaroClient
    let memberRoute: SmartTeamMemberRoute?
    private var memberOptionsOverridden = false
    private(set) var destination: ConversationTarget
    @ObservationIgnored private weak var inventory: SessionInventory?
    private var localConversationCreatedAt: Date?
    private(set) var localConversationTitle: String?
    var sessionID: String?
    var session: JSON?
    var runID: String?
    var runModel: String?
    var welcomeGreetingIndex: Int?
    var draft = ConversationDraft()
    var parkedDrafts: [ConversationDraft] = []
    var startupDraft: ConversationDraft?
    var snapshot: JSON? {
        didSet {
            snapshotVersion &+= 1
            let present = snapshot != nil
            if hasSnapshot != present { hasSnapshot = present }
        }
    }
    private(set) var hasSnapshot = false
    private(set) var snapshotVersion = 0
    private(set) var turnClockStartedAt: ContinuousClock.Instant?
    private(set) var finishedTurnElapsed: Int?
    var history: [JSON] = []
    private(set) var historyRows: [ConversationHistoryRow] = []
    private(set) var historyLastModel: ConversationTurnModel?
    private(set) var historyVersion = 0
    @ObservationIgnored private var nextRowToken = 1
    @ObservationIgnored private var latestHistoryUsage: JSON?
    private(set) var recordedAgents: [JSON]?
    var historyLoading = false
    @ObservationIgnored private var historyRequestInFlight = false
    var showHistoryLoading: Bool {
        (restoredHistory || sessionID == nil || client.historyCacheScope == nil)
            && !cachedHistoryHasMessages && (historyLoading || (runID != nil && !hasSnapshot))
    }
    var catalog: JSON? { client.modelCatalogs.catalogs[targetProvider] }
    var targetProvider: String
    var needsModelReselect: String?
    var targetModelError = ""
    private var userSwitchedProvider = false
    private(set) var previewModelChange = false
    var model: String?
    private var initialDefaultModel: String?
    var effort: String?
    private var fast: Bool?
    private var savedEfforts: [String: [String: String]] = [:]
    private var savedSessionSpeed: SavedSessionSpeed?
    var collaboration: String?
    private var helperAuthorization: ConversationHelperAuthorization?
    private var helperAccessRevision = -1
    private var helperPairingScope: String?
    func clearHelperAuthorization() {
        helperAuthorization = nil; helperAccessRevision = -1; helperPairingScope = nil
    }
    var helperStore: ConversationCollaborationStore { client.collaborations }
    private(set) var selectedTeamID: String?
    private var singleConversationProvider: String?
    private var startingTeamID: String?

    var memberDispatch: TeamWorkerDispatch? {
        guard let memberRoute, memberAccessIsCurrent else { return nil }
        return helperStore.teamRuns.first { $0.id == memberRoute.runID }?
            .dispatches.first { $0.id == memberRoute.dispatchID && !$0.cleared }
    }

    private var attemptedLegacyMemberRunID: String?

    var legacyMemberTranscript: TeamWorkerDispatch.LegacyTranscript? {
        memberDispatch?.legacyTranscript(
            hasHistory: !history.isEmpty, hasSnapshot: hasSnapshot,
            historyLoading: historyLoading, attemptedRunID: attemptedLegacyMemberRunID
        )
    }

    private var memberAccessIsCurrent: Bool {
        guard let memberRoute else { return true }
        return memberRoute.canAccess(client)
    }

    var teamRun: TeamRunSnapshot? {
        guard memberRoute == nil else { return nil }
        return helperStore.teamRun(provider: destination.provider, conversationID: sessionID)
    }

    var effectiveTeamID: String? {
        guard memberRoute == nil else { return nil }
        return helperStore.effectiveTeamID(provider: destination.provider, conversationID: sessionID,
                                    selectedTeamID: selectedTeamID ?? startingTeamID)
    }

    var effectiveTeam: TeamPreset? {
        helperStore.effectiveTeam(provider: destination.provider, conversationID: sessionID,
                                  selectedTeamID: selectedTeamID ?? startingTeamID)
    }

    var teamOrg: LiveTeamOrg? {
        if let org = teamRun?.liveOrg { return org }
        guard !newConversation, let team = effectiveTeam else { return nil }
        return .planningOnly(team: team, managerActive: runID != nil || submitting)
    }

    func selectTeam(_ team: TeamPreset?) async {
        guard newConversation, selectedTeamID != team?.id else { return }
        if let team {
            guard let master = team.manager, !master.provider.isEmpty else { return }
            if singleConversationProvider == nil { singleConversationProvider = targetProvider }
            selectedTeamID = team.id
            applyTargetProviderSwitch(master.provider, preferSavedModel: false)
            initialDefaultModel = nil
            model = master.model
            effort = master.reasoningEffort
            fast = master.fastMode
            permission = master.permissionMode
            // This is a per-turn choice before a conversation exists, never a host-wide write.
            permissionLoaded = true
            permissionPersistent = false
            previewModelChange = false
            if catalog != nil { validateModelSelection() }
            await loadModels()
        } else {
            restoreSoloSelection()
            await loadSoloOptions()
        }
    }

    private func restoreSoloSelection() {
        let provider = singleConversationProvider ?? targetProvider
        selectedTeamID = nil
        singleConversationProvider = nil
        applyTargetProviderSwitch(provider, preferSavedModel: true, validateLoaded: true)
    }

    private func loadSoloOptions() async {
        async let models: Void = loadModels()
        async let permissions: Bool = loadPermission()
        _ = await (models, permissions)
    }

    func clearTeamSelection() {
        startingTeamID = nil
        guard selectedTeamID != nil else { return }
        if newConversation {
            restoreSoloSelection()
            Task { await loadSoloOptions() }
        } else {
            selectedTeamID = nil
            singleConversationProvider = nil
        }
    }
    var helperSelection: ConversationCollaborationSelection {
        .init(provider: destination.provider, sessionID: sessionID, runID: runID ?? snapshot?["id"].optionalString)
    }
    var pendingHelperAuthorization: ConversationHelperAuthorization? {
        helperPairingScope == client.historyCacheScope && helperAccessRevision == helperStore.accessRevision ? helperAuthorization : nil
    }
    var displayedHelperAuthorization: ConversationHelperAuthorization? {
        pendingHelperAuthorization ?? helperStore.reusable(helperSelection)
    }
    func authorizeHelpers(_ value: ConversationHelperAuthorization) {
        helperAuthorization = value
        helperAccessRevision = helperStore.accessRevision
        helperPairingScope = client.historyCacheScope
    }
    func disableHelpers() async throws {
        authorizeHelpers(.disabled)
        for record in helperStore.matching(helperSelection) where record.canStop {
            try await helperStore.action(record.id, "stop")
        }
    }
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
    private var historyEffort: String?
    private var transcriptWarning = ""
    private var historyRequestWarning = ""
    @ObservationIgnored private var cachedHistoryReport: JSON?
    private var cachedHistoryHasMessages = false
    private var permissionLoaded = false
    @ObservationIgnored private var permissionPersistent = true
    @ObservationIgnored private var permissionRevision = 0
    @ObservationIgnored private var retiredRunIDs: Set<String> = []
    @ObservationIgnored private var runSelectedAt: ContinuousClock.Instant?
    @ObservationIgnored private var completedReplyRunID: String?
    @ObservationIgnored private var unavailableRunID: String?
    @ObservationIgnored private var checkingRunID: String?
    @ObservationIgnored private var locallyStartedRun: String?
    @ObservationIgnored private var localHistoryCount = 0
    @ObservationIgnored private var historyEpoch = 0
    private var restoredHistory = false
    @ObservationIgnored private var optionsRevision = 0
    @ObservationIgnored private var modelsRequestRevision: Int?
    @ObservationIgnored private var setupsByLocation: [String: ConversationSetup] = [:]
    @ObservationIgnored private var offlineNotice = false

    let onChange: () async -> Void
    private let onLiveActivity: (ConversationLiveActivityEvent) -> Void
    private let onReplyCompleted: () -> Void

    init(client: NaroClient, target: ConversationTarget, inventory: SessionInventory,
         memberRoute: SmartTeamMemberRoute? = nil, memberDispatch: TeamWorkerDispatch? = nil,
         onChange: @escaping () async -> Void,
         onLiveActivity: @escaping (ConversationLiveActivityEvent) -> Void,
         onReplyCompleted: @escaping () -> Void) {
        self.client = client
        self.destination = target
        self.inventory = inventory
        self.memberRoute = memberRoute
        self.targetProvider = target.activeProvider ?? target.provider
        self.sessionID = target.sessionID
        self.runID = target.initialRunID
        self.onChange = onChange
        self.onLiveActivity = onLiveActivity
        self.onReplyCompleted = onReplyCompleted
        if let memberDispatch {
            model = memberDispatch.model
            effort = memberDispatch.reasoningEffort
            permission = memberDispatch.permissionMode
            fast = client.collaborations.teamRuns.first { $0.id == memberRoute?.runID }?
                .team?.members.first { $0.id == memberDispatch.memberID }?.fastMode
            permissionLoaded = true
        } else {
            restoreSessionEfforts()
        }
        if memberRoute == nil, target.sessionID == nil && target.initialRunID == nil {
            restoreDraftModel(validateLoaded: false)
        } else if memberRoute == nil {
            restoreSessionSpeed()
        }
    }

    func followMemberDispatch(_ dispatch: TeamWorkerDispatch) {
        guard memberAccessIsCurrent, !Task.isCancelled else { return }
        if !memberOptionsOverridden {
            model = dispatch.model
            effort = dispatch.reasoningEffort
            permission = dispatch.permissionMode
        }
        if sessionID == nil, let id = dispatch.workerSessionID, !id.isEmpty {
            adoptSessionIdentity(id, provider: dispatch.provider)
        }
        if dispatch.isLive, let id = dispatch.workerRunID, !id.isEmpty {
            adoptActiveRun(["id": .text(id), "provider": .text(dispatch.provider)], requestedAt: .now)
        }
    }

    func restoreLegacyMemberSnapshot() async {
        guard case let .fetchSnapshot(id) = legacyMemberTranscript else { return }
        let value = try? await client.request(runPath(id), quiet: true)
        // Prefer history or stream data that arrived while the archived run was being read.
        guard !Task.isCancelled, memberDispatch?.workerSessionID == nil,
              memberDispatch?.workerRunID == id else { return }
        let shouldApply = legacyMemberTranscript == .fetchSnapshot(id)
        attemptedLegacyMemberRunID = id
        guard shouldApply, let value, value["id"].optionalString == id,
              runID == nil || runID == id else { return }
        if value["status"].string == "running", runID == nil {
            guard adoptActiveRun(value, requestedAt: .now) else { return }
        }
        applySnapshot(value)
    }

    func clearMemberOutbox() {
        if memberRoute != nil {
            client.conversationOutbox[outboxKey] = nil
            client.unsentFollowUps[outboxKey] = nil
        }
    }

    var cwd: String {
        session?["cwd"].optionalString ?? destination.cwd
    }

    var context: ConversationContext {
        let liveUsage = snapshot?["replies"].array.reversed().lazy.compactMap {
            $0["work"]["context"].isNull ? nil : $0["work"]["context"]
        }.first
        return ConversationContext(
            session: session,
            sessionID: sessionID,
            cwd: cwd,
            runID: runID,
            usage: liveUsage ?? latestHistoryUsage,
            starting: submitting,
            model: selectedModel
        )
    }

    static func availableModels(in catalog: JSON?) -> [JSON] {
        let choices = catalog?["models"].array ?? []
        return choices.filter { !$0["id"].string.isEmpty && $0["id"].string.lowercased() != "default" }
    }

    var availableModels: [JSON] { Self.availableModels(in: catalog) }

    var activeRunProvider: String {
        let live = snapshot?["provider"].optionalString ?? snapshot?["active_provider"].optionalString
        if runID != nil, let live { return live }
        return session?["last_provider"].optionalString
            ?? session?["active_provider"].optionalString
            ?? live
            ?? destination.activeProvider
            ?? destination.provider
    }

    var selectedModel: String? {
        if needsModelReselect != nil { return nil }
        if let model, !model.isEmpty, model.lowercased() != "default" { return model }
        let matchesActive = targetProvider == activeRunProvider
        let liveEngine = snapshot?["provider"].optionalString ?? snapshot?["active_provider"].optionalString
        let recordedEngine = session?["last_provider"].optionalString ?? session?["active_provider"].optionalString ?? destination.activeProvider ?? destination.provider
        let candidates: [String?] = matchesActive
            ? [liveEngine == nil || liveEngine == targetProvider ? runModel : nil,
               recordedEngine == targetProvider ? historyModel : nil,
               recordedEngine == targetProvider ? (session?["last_model"].optionalString ?? session?["model"].optionalString) : nil,
               sessionID == nil && runID == nil ? catalog?["default_model"].optionalString : nil]
            : [catalog?["default_model"].optionalString]
        return candidates
            .compactMap { $0 }
            .first { !$0.isEmpty && $0.lowercased() != "default" }
    }

    var currentModel: JSON? { availableModels.first { $0["id"].string == selectedModel } }
    private var configuredEffort: String? {
        guard let selected = selectedModel else { return nil }
        let recorded = targetProvider == "codex" && activeRunProvider == targetProvider && selected == historyModel
            ? historyEffort : nil
        let restored = savedEfforts[targetProvider]?[selected] ?? recorded
        guard let choice = effort ?? (draft.withdrawn ? nil : restored) else { return nil }
        if let catalog, !catalog["models"].array.contains(where: {
            $0["id"].string == selected && $0["reasoning_efforts"].array.contains { $0["id"].string == choice }
        }) { return nil }
        return choice
    }
    var reasoningEfforts: [ConversationSettingOption] {
        ConversationSettingOption.from(currentModel?["reasoning_efforts"] ?? .null)
    }

    var effectiveEffort: String? { configuredEffort ?? currentModel?["default_reasoning_effort"].optionalString }
    var supportsFast: Bool { currentModel?["fast_mode"].bool == true }
    private var configuredFast: Bool? {
        if let fast { return fast }
        guard !draft.withdrawn, let savedSessionSpeed, savedSessionSpeed.model == selectedModel else { return nil }
        return savedSessionSpeed.fast
    }
    var effectiveFast: Bool { configuredFast ?? currentModel?["default_fast_mode"].bool ?? false }
    var permissions: [JSON] { catalog?["permission_modes"].array ?? [] }
    var effectivePermission: String? { permission ?? catalog?["default_permission_mode"].optionalString }
    var newConversation: Bool {
        memberRoute == nil && localConversationCreatedAt == nil && !submitting && runID == nil && sessionID == nil && snapshot == nil
            && outgoingMessages.allSatisfy {
                if case .failed = $0.delivery { return true }
                return false
            }
    }

    var localSessionRow: NaroSessionRow? {
        guard let createdAt = localConversationCreatedAt, let title = localConversationTitle else { return nil }
        var target = destination
        target.id = sessionID.map { "conv:" + $0 } ?? destination.id
        target.sessionID = sessionID
        target.title = session?["title"].optionalString ?? title
        target.cwd = cwd
        target.projectID = session?["project_id"].optionalString ?? destination.projectID
        target.initialRunID = runID
        target.activeProvider = targetProvider
        return NaroSessionRow(choice: SessionChoice(target: target), updated: createdAt, sending: submitting && runID == nil)
    }

    private var outboxKey: ConversationOutboxKey {
        ConversationOutboxKey(
            provider: sessionID == nil ? destination.provider : "naro",
            sessionID: sessionID,
            draftID: sessionID == nil ? destination.id : nil
        )
    }

    var outgoingMessages: [ConversationOutgoing] { client.conversationOutbox[outboxKey] ?? [] }

    var earlierUnsent: [ConversationUnsentFollowUp] {
        let current = snapshot?["id"].optionalString
        return (client.unsentFollowUps[outboxKey] ?? []).filter { $0.runID != current }
    }

    var needsWorkingDirectory: Bool { runID == nil && sessionID == nil && cwd.isEmpty }

    var canSubmitDraft: Bool {
        draft.hasContent && !submitting && !stopping && acting == nil && !permissionLoading && !permissionWriting
            && !outgoingMessages.contains { $0.delivery == .sending && !$0.acknowledged && $0.startedRunID == nil }
    }

    var canSend: Bool {
        canSubmitDraft && !needsWorkingDirectory
            && (memberRoute == nil || (memberDispatch != nil && sessionID != nil && !helperStore.mutating))
    }

    var hasPending: Bool {
        snapshot?["follow_ups"].array.contains { $0["delivery"].string != "sent" } == true
    }

    var approval: JSON? {
        let value = snapshot?["approval"] ?? memberDispatch?.approval
        guard runID != nil, let value, !value.isNull, value["id"].string != dismissedApproval else { return nil }
        return value
    }

    var question: JSON? {
        let value = snapshot?["question"] ?? memberDispatch?.question
        guard !stopping, runID != nil,
              let value, !value.isNull,
              value["id"].string != submittedQuestion else { return nil }
        return value
    }

    func setDestination(_ target: ConversationTarget) {
        var value = target
        value.provider = destination.provider
        if !newConversation { value.sessionID = sessionID }
        if sessionID == nil, value.cwd != destination.cwd {
            clearHelperAuthorization()
            if runID == nil {
                setupsByLocation[destination.cwd] = draft.setup
                draft.setup = setupsByLocation[value.cwd] ?? ConversationSetup()
            }
        }
        let previousKey = outboxKey
        destination = value
        moveOutgoing(from: previousKey)
    }

    private func applyTargetProviderSwitch(_ provider: String, preferSavedModel: Bool, validateLoaded: Bool = false) {
        targetProvider = provider
        if newConversation {
            clearHelperAuthorization()
            let previousKey = outboxKey
            destination.provider = provider
            moveOutgoing(from: previousKey)
        }
        optionsRevision += 1
        model = nil
        effort = nil
        fast = nil
        needsModelReselect = nil
        targetModelError = ""
        if provider != "codex" { collaboration = nil }
        resetPermission()
        modelsLoading = false
        modelsRequestRevision = nil
        notice = ""
        if preferSavedModel {
            if newConversation { restoreDraftModel(validateLoaded: validateLoaded) }
            else { restoreModel(validateLoaded: validateLoaded) }
        }
        restoreSessionSpeed()
    }

    func selectTargetProvider(_ provider: String) async {
        guard memberRoute == nil, effectiveTeamID == nil, provider != targetProvider else { return }
        userSwitchedProvider = true
        previewModelChange = true
        applyTargetProviderSwitch(provider, preferSavedModel: true, validateLoaded: true)
        async let models: Void = loadModels(refresh: false)
        async let permissions: Bool = loadPermission()
        _ = await (models, permissions)
    }

    private func followActiveProvider(_ provider: String?) {
        guard memberRoute == nil, !userSwitchedProvider, let provider, SessionInventory.providers.contains(provider),
              provider != targetProvider else { return }
        applyTargetProviderSwitch(provider, preferSavedModel: false)
        Task {
            async let models: Void = loadModels()
            async let permissions: Bool = loadPermission()
            _ = await (models, permissions)
        }
    }

    func acceptRunning(_ running: [JSON], requestedAt: ContinuousClock.Instant?) {
        guard let requestedAt, requestedAt >= (runSelectedAt ?? requestedAt), !submitting else { return }
        if runID == nil, attachMatchingOutgoingRun(running) { return }
        if let sessionID, let run = running.first(where: {
            ($0["conversation_id"].optionalString ?? $0["session_id"].optionalString) == sessionID
                && !retiredRunIDs.contains($0["id"].string)
        }), adoptActiveRun(run, requestedAt: requestedAt) {
            Task { await loadHistory() }
        }
        // A stream can keep delivering heartbeats after its last useful event.
        // Confirm a missing run against its own endpoint before changing the UI.
        guard let id = runID, !running.contains(where: { $0["id"].string == id }),
              checkingRunID != id, legacyMemberTranscript != .fetchSnapshot(id) else { return }
        checkingRunID = id
        let scope = client.historyCacheScope
        Task {
            defer { if checkingRunID == id { checkingRunID = nil } }
            do {
                let value = try await client.request(runPath(id), quiet: true)
                guard runID == id, client.historyCacheScope == scope, value["id"].string == id,
                      ["complete", "stopped", "failed"].contains(value["status"].string) else { return }
                applySnapshot(value)
            } catch {
                if client.historyCacheScope == scope, Self.status(error) == 404 { retireUnavailableRun(id, error: error) }
            }
        }
    }

    @discardableResult
    private func adoptActiveRun(_ run: JSON, requestedAt: ContinuousClock.Instant) -> Bool {
        guard let id = run["id"].optionalString, id != runID, !retiredRunIDs.contains(id), !submitting,
              requestedAt >= (runSelectedAt ?? requestedAt) else { return false }
        let superseded = runID
        let recoverPending = hasPending || outgoingMessages.contains { $0.followUpRunID == superseded }
        if let superseded { retiredRunIDs.insert(superseded) }
        attach(run, selectedAt: requestedAt)
        if let superseded, recoverPending {
            let scope = client.historyCacheScope
            let session = sessionID
            Task {
                guard let previous = try? await client.request(runPath(superseded), quiet: true),
                      client.historyCacheScope == scope, sessionID == session,
                      previous["id"].string == superseded, previous["status"].string != "running" else { return }
                reconcileOutgoing(previous)
                rememberUnsent(previous, runID: superseded)
            }
        }
        return true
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
            let response = try await client.loadModelCatalog(targetProvider, refresh: refresh)
            try Task.checkCancellation()
            guard revision == optionsRevision else { return }
            targetModelError = ""
            if newConversation, let initialDefaultModel, model == initialDefaultModel, currentModel == nil {
                validateModelSelection()
                return
            }
            guard response != previous else { return }
            if previous == nil, newConversation || targetProvider != destination.provider {
                validateModelSelection(requireReselection: targetProvider != destination.provider)
            }
        } catch {
            if revision == optionsRevision, catalog == nil {
                targetModelError = error.localizedDescription
                report(error)
            }
        }
    }

    @discardableResult
    func loadHistory(refresh: Bool = false) async -> Bool {
        guard memberAccessIsCurrent, let id = sessionID, !historyRequestInFlight || refresh else { return false }
        historyEpoch += 1
        let epoch = historyEpoch
        let provider = destination.provider
        let scope = client.historyCacheScope
        let key = memberRoute == nil ? scope.map { ConversationHistoryCache.Key(scope: $0, provider: provider, sessionID: id) } : nil
        if memberRoute != nil { restoredHistory = true }
        let cache = ConversationHistoryCache.shared
        historyRequestInFlight = true
        if history.isEmpty && !cachedHistoryHasMessages && !historyLoading {
            historyLoading = true
        }
        defer {
            if epoch == historyEpoch {
                historyRequestInFlight = false
                if historyLoading { historyLoading = false }
            }
        }
        if !restoredHistory, let key {
            let cached = await cache.read(key)
            guard !Task.isCancelled, epoch == historyEpoch, id == sessionID, client.historyCacheScope == scope else { return false }
            restoredHistory = true
            if let cached {
                let cachedMessages = cached["messages"].array
                cachedHistoryReport = cached
                cachedHistoryHasMessages = !cachedMessages.isEmpty
                let nextModel = cached["model"].optionalString
                if historyModel != nextModel { historyModel = nextModel }
                let nextEffort = cached["reasoning_effort"].optionalString
                if historyEffort != nextEffort { historyEffort = nextEffort }
                let nextWarning = cached["warning"].string
                if transcriptWarning != nextWarning { transcriptWarning = nextWarning }
                let nextAgents = cached["agents"].isNull ? nil : cached["agents"].array
                if recordedAgents != nextAgents { recordedAgents = nextAgents }
                reconcile(cachedMessages, revision: cached["revision"].optionalString)
            }
        }
        let cacheRequest: UUID?
        if let key { cacheRequest = await cache.begin(key) }
        else { cacheRequest = nil }
        var update = ConversationHistoryCache.Update.unchanged
        var loadedReply = false
        var loadedSessionID = id
        var query: [String: String] = [:]
        // The host can reuse a cached revision while the final turn is still being written.
        let awaitingSavedReply = unavailableRunID != nil && snapshot?["id"].optionalString == unavailableRunID
        if refresh || awaitingSavedReply { query["refresh"] = "true" }
        else if let transcriptRevision { query["since"] = transcriptRevision }
        do {
            try Task.checkCancellation()
            if epoch != historyEpoch || client.historyCacheScope != scope { throw CancellationError() }
            let requestedAt = ContinuousClock.now
            let value = try await client.request("/conversations/\(NaroClient.segment(id))", query: query)
            try Task.checkCancellation()
            if epoch != historyEpoch || sessionID != id || client.historyCacheScope != scope || !memberAccessIsCurrent {
                throw CancellationError()
            }
            clearOfflineNotice()
            let previousPermissionQuery = permissionQuery()
            let conversation = value["conversation"].isNull ? value["session"] : value["conversation"]
            if session != conversation { session = conversation }
            if let owner = conversation["last_provider"].optionalString ?? conversation["provider"].optionalString,
               let convID = conversation["id"].optionalString,
               SessionInventory.providers.contains(owner), !convID.isEmpty {
                adoptSessionIdentity(convID, provider: owner)
                loadedSessionID = convID
            }
            let report = value["transcript"]
            let active = value["active"]
            adoptActiveRun(active, requestedAt: requestedAt)
            if runID == nil || active["id"].optionalString == runID {
                followActiveProvider(active["provider"].optionalString ?? conversation["last_provider"].optionalString ?? destination.provider)
            }
            refreshPermission(ifChangedFrom: previousPermissionQuery)
            if !historyRequestWarning.isEmpty { historyRequestWarning = "" }
            if !report.isNull {
                let messages = report["messages"].array
                let revision = report["revision"].optionalString
                let warning = report["warning"].string
                // An active run or a failed history read can return an empty report.
                if messages.isEmpty, warning == "Claude Code 的原始会话文件已经移动或清理" {
                    clearHistory()
                    if historyRequestWarning != warning { historyRequestWarning = warning }
                    update = .remove
                } else if !messages.isEmpty || revision != nil || (warning.isEmpty && active.isNull) {
                    let nextModel = report["model"].optionalString
                    if historyModel != nextModel { historyModel = nextModel }
                    let nextEffort = report["reasoning_effort"].optionalString
                    if historyEffort != nextEffort { historyEffort = nextEffort }
                    if transcriptWarning != warning { transcriptWarning = warning }
                    let nextAgents = report["agents"].isNull ? nil : report["agents"].array
                    if recordedAgents != nextAgents { recordedAgents = nextAgents }
                    reconcile(messages, revision: revision, authoritative: warning.isEmpty && active.isNull)
                    loadedReply = warning.isEmpty && active.isNull && history.contains { $0["role"].string == "assistant" }
                    // Avoid caching an empty transcript while the first turn is still running,
                    // which would suppress the loading indicator on reopen.
                    if (!messages.isEmpty || active.isNull), report != cachedHistoryReport {
                        cachedHistoryReport = report
                        cachedHistoryHasMessages = !messages.isEmpty
                        update = .replace(report)
                    }
                } else {
                    if historyRequestWarning != warning { historyRequestWarning = warning }
                }
            }
        } catch {
            if !(error is CancellationError), !Task.isCancelled, memberAccessIsCurrent, epoch == historyEpoch,
               sessionID == id, client.historyCacheScope == scope {
                let message = error.localizedDescription
                if historyRequestWarning != message { historyRequestWarning = message }
                let status = Self.status(error)
                if status == 404 || status == 410 ||
                    (status == 400 && historyRequestWarning == "找不到这个原始会话，请刷新历史") {
                    clearHistory()
                    update = .remove
                }
            }
        }
        if let key, let cacheRequest { await cache.finish(key, request: cacheRequest, update: update) }
        return loadedReply && epoch == historyEpoch && loadedSessionID == sessionID && client.historyCacheScope == scope
    }

    enum CompletedReplyDisplay { case displayed, expiredUnbound, unavailable }

    func displayCompletedReply(_ id: String) async -> CompletedReplyDisplay {
        if completedReplyRunID == id { return .displayed }
        guard !submitting, runID == nil || runID == id else { return .unavailable }
        let selectedAt = runSelectedAt
        if retiredRunIDs.contains(id) {
            return await displaySavedReply(id, selectedAt: selectedAt)
        }
        do {
            let value = try await client.request(runPath(id), quiet: true)
            guard !Task.isCancelled, !submitting, runID == nil || runID == id,
                  runSelectedAt == selectedAt, !retiredRunIDs.contains(id),
                  value["id"].string == id,
                  (value["conversation_id"].optionalString ?? value["session_id"].optionalString) == sessionID,
                  value["status"].string == "complete" else { return .unavailable }
            applySnapshot(value)
            return .displayed
        } catch {
            guard !Task.isCancelled, runSelectedAt == selectedAt,
                  let status = Self.status(error), status == 404 || status == 410 else { return .unavailable }
            if runID == id {
                retireUnavailableRun(id, error: error)
                return sessionID == nil ? .expiredUnbound : .unavailable
            }
            return await displaySavedReply(id, selectedAt: selectedAt)
        }
    }

    private func displaySavedReply(_ id: String, selectedAt: ContinuousClock.Instant?) async -> CompletedReplyDisplay {
        guard sessionID != nil else { return .expiredUnbound }
        guard !historyRequestInFlight, await loadHistory(refresh: true), !Task.isCancelled,
              !submitting, runID == nil, runSelectedAt == selectedAt else { return .unavailable }
        // While the expired run's partial snapshot remains on screen, its reply on disk
        // has yet to match the displayed turn.
        guard unavailableRunID != id || snapshot?["id"].optionalString != id else { return .unavailable }
        completedReplyRunID = id
        return .displayed
    }

    private func updateHistory(_ messages: [JSON], forceRowsRebuild: Bool = false) {
        let changed = history != messages
        guard changed || forceRowsRebuild else { return }
        if changed {
            history = messages
            latestHistoryUsage = messages.reversed().lazy.compactMap {
                $0["work"]["context"].isNull ? nil : $0["work"]["context"]
            }.first
            historyVersion &+= 1
        }
        let previous = historyRows
        let provider = destination.provider
        var lastModel: ConversationTurnModel?
        var rows: [ConversationHistoryRow] = []
        rows.reserveCapacity(messages.count)
        for index in messages.indices {
            let entry = messages[index]
            let role = entry["role"].string
            let modelChange: ConversationModelChange?
            if role == "assistant", index > 0, messages[index - 1]["role"].string == "user" {
                modelChange = nil
            } else {
                let next = index + 1
                let reply: JSON? = role == "user" && next < messages.count && messages[next]["role"].string == "assistant"
                    ? messages[next] : nil
                let engine = reply?["provider"].optionalString ?? entry["provider"].optionalString ?? provider
                let identity = ConversationTurnModel(engine, reply?["model"].optionalString, fallback: entry["model"].optionalString)
                modelChange = identity.record(after: &lastModel)
            }
            let token: Int
            if index < previous.count, previous[index].entry == entry {
                token = previous[index].token
            } else {
                token = nextRowToken
                nextRowToken &+= 1
            }
            rows.append(ConversationHistoryRow(
                id: "history-\(index)",
                index: index,
                token: token,
                entry: entry,
                modelChange: modelChange
            ))
        }
        if historyRows != rows { historyRows = rows }
        if historyLastModel != lastModel { historyLastModel = lastModel }
    }

    private func clearHistory() {
        cachedHistoryReport = nil
        cachedHistoryHasMessages = false
        updateHistory([])
        if finishedTurnElapsed != nil { finishedTurnElapsed = nil }
        if recordedAgents != nil { recordedAgents = nil }
        if historyModel != nil { historyModel = nil }
        if historyEffort != nil { historyEffort = nil }
        if !transcriptWarning.isEmpty { transcriptWarning = "" }
        if transcriptRevision != nil { transcriptRevision = nil }
    }

    private func reconcile(_ messages: [JSON], revision: String?, authoritative: Bool = false) {
        guard let snapshot else {
            if transcriptRevision != revision || history.count != messages.count {
                if finishedTurnElapsed != nil { finishedTurnElapsed = nil }
            }
            updateHistory(messages)
            if transcriptRevision != revision { transcriptRevision = revision }
            return
        }
        let followUps = snapshot["follow_ups"].array
        let sent = followUps.filter { $0["delivery"].string == "sent" }
        let prompts = [snapshot["prompt"].string] + sent.map { $0["prompt"].string }
        let firstCandidate = snapshot["id"].optionalString == locallyStartedRun ? min(localHistoryCount, messages.count) : 0
        let unavailable = unavailableRunID != nil && snapshot["id"].optionalString == unavailableRunID
        guard let index = messages.indices.dropFirst(firstCandidate).first(where: {
            matchesPrompt(messages[$0], prompts[0])
                && matchesPrompts(prompts, in: messages[$0...], allowPartial: runID != nil)
        }) else {
            if runID != nil || unavailable || (memberRoute != nil && !messages.isEmpty) {
                updateHistory(messages)
                if transcriptRevision != revision { transcriptRevision = revision }
            }
            return
        }
        let suffix = Array(messages[index...])
        if unavailable, authoritative, let lastPrompt = suffix.lastIndex(where: { $0["role"].string == "user" }),
           suffix.dropFirst(lastPrompt + 1).contains(where: { $0["role"].string == "assistant" && !$0["text"].string.isEmpty }) {
            // The ordered prompts identify this turn even when the last partial
            // snapshot's tool and agent states differ from the saved answer.
            self.snapshot = nil
            runModel = nil
            completedReplyRunID = unavailableRunID
            updateHistory(messages)
            if transcriptRevision != revision { transcriptRevision = revision }
            return
        }
        if runID == nil, !unavailable,
           followUps.allSatisfy({ $0["delivery"].string == "sent" }),
           containsReplies(snapshot["replies"].array, in: suffix, stopped: snapshot["status"].string == "stopped") {
            finishedTurnElapsed = snapshot["turn_elapsed_ms"].optionalInt
            self.snapshot = nil
            runModel = nil
            updateHistory(messages)
            if transcriptRevision != revision { transcriptRevision = revision }
        } else {
            updateHistory(Array(messages[..<index]))
            if (runID != nil || unavailable), transcriptRevision != revision { transcriptRevision = revision }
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
        if let sessionID { return ["conversation_id": sessionID] }
        if let runID { return ["run_id": runID] }
        return [:]
    }

    private func resetPermission() {
        permissionRevision += 1
        permission = nil
        permissionLoading = false
        permissionWriting = false
        permissionLoaded = false
        permissionPersistent = true
    }

    private func refreshPermission(ifChangedFrom previous: [String: String]) {
        guard memberRoute == nil, permissionQuery() != previous else { return }
        resetPermission()
        Task { await loadPermission() }
    }

    @discardableResult
    func loadPermission() async -> Bool {
        if memberRoute != nil { return memberAccessIsCurrent }
        guard !permissionLoading, !permissionWriting else { return permissionLoaded }
        let revision = permissionRevision
        let provider = targetProvider
        permissionLoading = true
        defer { if revision == permissionRevision { permissionLoading = false } }
        let query = permissionQuery()
        do {
            let value = try await client.request("/permissions/\(provider)", query: query)
            try Task.checkCancellation()
            guard revision == permissionRevision, query == permissionQuery() else { return false }
            permission = value.optionalString
            permissionLoaded = true
            return true
        } catch {
            guard revision == permissionRevision, query == permissionQuery() else { return false }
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
        if memberRoute != nil {
            permission = id
            memberOptionsOverridden = true
            return
        }
        guard permissionPersistent, effectiveTeamID == nil || sessionID != nil else {
            permission = id
            return
        }
        let revision = permissionRevision
        let provider = targetProvider
        permissionWriting = true
        defer { if revision == permissionRevision { permissionWriting = false } }
        let query = permissionQuery()
        var payload = query.mapValues(JSON.text)
        payload["permission_mode"] = id.map(JSON.text) ?? .null
        do {
            _ = try await client.request("/permissions/\(provider)", body: payload)
            guard revision == permissionRevision, query == permissionQuery() else { return }
            permission = id
            permissionLoaded = true
        } catch {
            if revision == permissionRevision, query == permissionQuery() { report(error) }
        }
    }

    func chooseModel(_ id: String) {
        if memberRoute != nil { memberOptionsOverridden = true }
        let changed = id != selectedModel
        let previousEffort = changed ? effectiveEffort : nil
        model = id
        needsModelReselect = nil
        if changed {
            previewModelChange = true
            effort = nil
            if let previousEffort,
               currentModel?["reasoning_efforts"].array.contains(where: { $0["id"].string == previousEffort }) == true {
                effort = previousEffort
                saveSessionEffort(previousEffort, model: id, provider: targetProvider)
            }
            fast = nil
            saveSessionSpeed(nil, for: targetProvider)
        }
        saveModel()
    }

    func chooseEffort(_ id: String) {
        if memberRoute != nil { memberOptionsOverridden = true }
        model = selectedModel
        effort = id
        if let model { saveSessionEffort(id, model: model, provider: targetProvider) }
        needsModelReselect = nil
        saveModel()
    }

    func setFast(_ value: Bool) {
        guard supportsFast else { return }
        if memberRoute != nil { memberOptionsOverridden = true }
        model = selectedModel
        fast = value
        needsModelReselect = nil
        if let model { saveSessionSpeed(.init(model: model, fast: value), for: targetProvider) }
        saveModel(preserveEffort: true)
    }

    func toggleFast() {
        setFast(!effectiveFast)
    }

    private struct SavedModel: Codable {
        var id: String?
        var effort: String?
        var fast: Bool?
    }

    private var sessionEffortsKey: String? {
        guard memberRoute == nil else { return nil }
        guard let scope = client.historyCacheScope else { return nil }
        let identity = sessionID.map { "session.\($0)" } ?? runID.map { "run.\($0)" }
        return identity.map { "naro.ios.session-efforts.\(scope).\(destination.provider).\($0)" }
    }

    private func restoreSessionEfforts() {
        savedEfforts = sessionEffortsKey.flatMap {
            UserDefaults.standard.dictionary(forKey: $0) as? [String: [String: String]]
        } ?? [:]
    }

    private func saveSessionEffort(_ choice: String, model: String, provider: String) {
        savedEfforts[provider, default: [:]][model] = choice
        if let key = sessionEffortsKey { UserDefaults.standard.set(savedEfforts, forKey: key) }
    }

    private struct SavedSessionSpeed: Codable {
        let model: String
        let fast: Bool
    }

    private func sessionSpeedKey(for provider: String) -> String? {
        guard memberRoute == nil, let scope = client.historyCacheScope, let sessionID else { return nil }
        return "naro.ios.session-speed.\(scope).\(destination.provider).\(sessionID).\(provider)"
    }

    private func restoreSessionSpeed() {
        savedSessionSpeed = sessionSpeedKey(for: targetProvider)
            .flatMap { UserDefaults.standard.data(forKey: $0) }
            .flatMap { try? JSONDecoder().decode(SavedSessionSpeed.self, from: $0) }
    }

    private func saveSessionSpeed(_ speed: SavedSessionSpeed?, for provider: String) {
        guard let key = sessionSpeedKey(for: provider) else { return }
        if let speed, let data = try? JSONEncoder().encode(speed) {
            UserDefaults.standard.set(data, forKey: key)
        } else {
            UserDefaults.standard.removeObject(forKey: key)
        }
        if provider == targetProvider { savedSessionSpeed = speed }
    }

    private var modelKey: String { "naro.ios.models.\(client.address.absoluteString).\(targetProvider)" }

    private func restoreDraftModel(validateLoaded: Bool) {
        if let configured = NewSessionDefaults.load(for: client.address).configs[targetProvider] {
            initialDefaultModel = configured.model
            model = configured.model
            effort = configured.effort
            if catalog != nil { validateModelSelection() }
        } else {
            initialDefaultModel = nil
            restoreModel(validateLoaded: validateLoaded)
        }
    }

    private func restoreModel(validateLoaded: Bool = false) {
        needsModelReselect = nil
        if let data = UserDefaults.standard.data(forKey: modelKey),
           let preference = try? JSONDecoder().decode(SavedModel.self, from: data) {
            model = preference.id
            effort = configuredEffort ?? preference.effort
            if sessionID == nil { fast = preference.fast }
        }
        if validateLoaded, catalog != nil { validateModelSelection() }
    }

    private func validateModelSelection(requireReselection: Bool = true) {
        if let saved = model, currentModel == nil {
            if requireReselection { needsModelReselect = saved }
            model = nil
            effort = nil
            fast = nil
        } else {
            if let effort, !(currentModel?["reasoning_efforts"].array.contains { $0["id"].string == effort } ?? false) {
                self.effort = nil
            }
            if !supportsFast { fast = nil }
        }
    }

    private func saveModel(preserveEffort: Bool = false) {
        guard memberRoute == nil, effectiveTeamID == nil else { return }
        var preference = SavedModel(id: model, effort: configuredEffort, fast: configuredFast)
        if preserveEffort, let data = UserDefaults.standard.data(forKey: modelKey),
           let previous = try? JSONDecoder().decode(SavedModel.self, from: data), previous.id == model {
            preference.effort = previous.effort
        }
        if let data = try? JSONEncoder().encode(preference) {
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
            if let model = selectedModel { saveSessionSpeed(.init(model: model, fast: value), for: targetProvider) }
            saveModel(preserveEffort: true)
        }
        if let value = input.permission { await setPermission(value) }
    }

    func insertDraft(_ replacement: ConversationDraft) {
        if draft.hasContent || draft.withdrawn {
            var current = draft
            current.targetProvider = targetProvider
            current.modelID = model ?? (configuredFast != nil || configuredEffort != nil ? selectedModel : nil)
            current.effort = configuredEffort
            current.fast = configuredFast
            current.collaboration = collaboration
            parkedDrafts.append(current)
        }
        draft = replacement
        if let provider = replacement.targetProvider, !provider.isEmpty, provider != targetProvider {
            targetProvider = provider
            fast = nil
            restoreSessionSpeed()
            if newConversation { destination.provider = provider }
            Task { await loadModels(refresh: false) }
        }
        if replacement.modelID != nil || replacement.effort != nil || replacement.fast != nil || replacement.collaboration != nil {
            model = replacement.modelID
            effort = replacement.effort
            fast = replacement.fast
            collaboration = replacement.collaboration
            needsModelReselect = nil
        }
    }

    func switchDraft() {
        guard !parkedDrafts.isEmpty, !submitting, acting == nil else { return }
        insertDraft(parkedDrafts.removeFirst())
    }

    func send(behavior: String) {
        guard canSend else { return }
        if needsModelReselect != nil && model == nil {
            notice = "请先在模型设置面板中重新选择可用模型。"
            return
        }
        notice = ""
        if let memberRoute, let dispatch = memberDispatch,
           !memberOptionsOverridden, draft.images.isEmpty, draft.references.isEmpty,
           runID == nil || runID == dispatch.workerRunID {
            let text = draft.prompt
            let interrupt = behavior == "steer" && !draft.withdrawn
            submitting = true
            Task {
                defer { submitting = false }
                do {
                    try await helperStore.sendWorkerMessage(
                        runID: memberRoute.runID, dispatchID: memberRoute.dispatchID, message: text,
                        interrupt: interrupt
                    )
                    guard memberAccessIsCurrent else { return }
                    if draft.prompt == text, draft.images.isEmpty, draft.references.isEmpty { draft.clearContent() }
                    // This acknowledgement may have launched a new worker run.
                    submitting = false
                    if let dispatch = memberDispatch { followMemberDispatch(dispatch) }
                } catch { report(error) }
            }
            return
        }
        let targetEngine = targetProvider
        let selected = selectedModel
        let speed = supportsFast ? configuredFast : nil
        var outgoing = draft
        outgoing.targetProvider = targetEngine
        outgoing.modelID = model ?? (speed != nil || configuredEffort != nil ? selected : nil)
        outgoing.effort = configuredEffort
        outgoing.fast = speed
        outgoing.collaboration = collaboration
        let activeRun = runID
        let key = outboxKey
        var initialOptions: [String: JSON] = [
            "model": selected.map(JSON.text) ?? .null,
            "reasoning_effort": outgoing.effort.map(JSON.text) ?? .null,
            "fast_mode": speed.map(JSON.flag) ?? .null,
            "permission_mode": (permission ?? (targetEngine == "codex" ? effectivePermission : nil)).map(JSON.text) ?? .null,
            "collaboration_mode": .null
        ]
        if activeRun == nil, let teamID = effectiveTeamID {
            initialOptions["team_id"] = .text(teamID)
        }
        let attempt = ConversationOutgoing(
            targetProvider: targetEngine, options: initialOptions,
            draft: outgoing, followUpRunID: activeRun,
            priorFollowUps: Set(snapshot?["follow_ups"].array.map { $0["id"].string } ?? [])
        )
        let scope = client.historyCacheScope
        client.conversationOutbox[key, default: []].append(attempt)
        previewModelChange = false
        submitting = true
        if sessionID == nil, activeRun == nil, localConversationCreatedAt == nil {
            localConversationCreatedAt = .now
            let title = outgoing.prompt.isEmpty ? outgoing.images.first?.name ?? outgoing.references.first?.title ?? "" : outgoing.prompt
            localConversationTitle = String(title.prefix(120))
            inventory?.retainLocalConversation(self)
        }
        draft.clearContent()
        onLiveActivity(.submitted(
            messageID: attempt.id, provider: destination.provider, sessionID: sessionID, activeRunID: activeRun,
            taskTitle: activeRun == nil ? outgoing.prompt : snapshot?["prompt"].optionalString,
            sessionTitle: sessionID == nil ? nil : session?["title"].optionalString ?? destination.title
        ))
        Task {
            defer { submitting = false }
            if !permissionLoaded, !(await loadPermission()) {
                updateOutgoing(attempt.id, scope: scope) { $0.delivery = .failed(notice) }
                if activeRun == nil { onLiveActivity(.rejected(messageID: attempt.id)) }
                notice = ""
                return
            }
            var options = initialOptions
            options["permission_mode"] = (permission ?? (targetEngine == "codex" ? effectivePermission : nil)).map(JSON.text) ?? .null
            await dispatchOutgoing(attempt: attempt, options: options, behavior: behavior, activeRun: activeRun, scope: scope, isRetry: false)
        }
    }

    func retryOutgoing(_ outgoing: ConversationOutgoing, behavior: String = "queue") async {
        guard outgoing.delivery != .sending, !submitting, !stopping else { return }
        notice = ""
        let activeRun = runID
        let scope = client.historyCacheScope
        var updated = outgoing
        updated.followUpRunID = activeRun
        updated.priorFollowUps = Set(snapshot?["follow_ups"].array.map { $0["id"].string } ?? [])
        updated.delivery = .sending
        updated.acknowledged = false
        updated.startedRunID = nil
        updateOutgoing(outgoing.id, scope: scope) { $0 = updated }
        submitting = true
        defer { submitting = false }
        await dispatchOutgoing(attempt: updated, options: outgoing.options, behavior: behavior, activeRun: activeRun, scope: scope, isRetry: true)
    }

    private func dispatchOutgoing(
        attempt: ConversationOutgoing, options: [String: JSON], behavior: String,
        activeRun: String?, scope: String?, isRetry: Bool
    ) async {
        let outgoing = attempt.draft
        let targetEngine = attempt.targetProvider
        let images = outgoing.images
        var requested = false
        guard memberAccessIsCurrent else { return }
        do {
            let uploads = images.isEmpty ? [] : try await Task.detached(priority: .userInitiated) {
                try images.map { try $0.upload() }
            }.value
            guard client.historyCacheScope == scope, memberAccessIsCurrent else { return }
            let message: [String: JSON] = [
                "client_message_id": .text(attempt.id),
                "prompt": .text(outgoing.prompt),
                "images": .list(uploads),
                "conversation_reference_ids": .list(outgoing.references.map { .text($0.id) })
            ]
            requested = true
            if let activeRun {
                let mode = (!memberOptionsOverridden && SessionInventory.supportsSteering(targetEngine) && targetEngine == activeRunProvider
                            && behavior == "steer" && !outgoing.withdrawn && outgoing.references.isEmpty) ? "steer" : "queue"
                var payload = message
                payload["mode"] = .text(mode)
                payload["provider"] = .text(targetEngine)
                if memberRoute != nil { payload["routing_enabled"] = false }
                if mode == "queue" {
                    payload["options"] = .record(options.filter { $0.key != "team_id" })
                }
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
                if memberRoute != nil {
                    payload["routing_enabled"] = false
                    payload["orchestration"] = ["enabled": false]
                }
                payload["provider"] = .text(targetEngine)
                if let teamID = options["team_id"] {
                    // The host TurnRequest reads the nested override; keep the top-level team_id too.
                    payload["orchestration"] = ["enabled": true, "team_id": teamID]
                    if sessionID == nil { payload["routing_enabled"] = false }
                }
                if let sessionID {
                    payload["conversation_id"] = .text(sessionID)
                } else if let projectID = destination.projectID {
                    payload["project_id"] = .text(projectID)
                }
                payload["cwd"] = .text(cwd)
                if targetEngine != "codex", !outgoing.setup.agent.isEmpty { payload["agent"] = .text(outgoing.setup.agent) }
                if targetEngine == "claude", sessionID == nil, !outgoing.setup.worktree.isEmpty {
                    payload["worktree"] = .text(outgoing.setup.worktree)
                }
                let historyCount = max(history.count, cachedHistoryReport?["messages"].array.count ?? 0)
                let run = try await client.request("/runs", body: payload)
                guard run["id"].optionalString != nil else { throw NaroProblem("电脑端响应无效") }
                guard client.historyCacheScope == scope, memberAccessIsCurrent else { return }
                acceptSubmittedRun(run, attempt: attempt, historyCount: historyCount)
            }
            if !isRetry, !draft.hasContent, !parkedDrafts.isEmpty { draft = parkedDrafts.removeFirst() }
        } catch {
            if activeRun == nil, !outgoingMessages.contains(where: { $0.id == attempt.id && $0.startedRunID == nil }) {
                return
            }
            let status = Self.status(error)
            let unconfirmed = requested && (status == nil || status == 408 || status == 502 || status == 504
                || (status == 503 && (error as? NaroProblem)?.offline != true))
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

    private func acceptSubmittedRun(_ run: JSON, attempt: ConversationOutgoing, historyCount: Int) {
        guard let id = run["id"].optionalString, !retiredRunIDs.contains(id),
              outgoingMessages.contains(where: { $0.id == attempt.id && $0.startedRunID != id }) else { return }
        let previousPermissionQuery = permissionQuery()
        if sessionID == nil {
            startingTeamID = attempt.options["team_id"]?.optionalString
            selectedTeamID = nil
            singleConversationProvider = nil
            startupDraft = attempt.draft
            let provider = attempt.targetProvider
            if let model = attempt.draft.modelID, let effort = attempt.draft.effort, savedEfforts[provider]?[model] == nil {
                savedEfforts[provider, default: [:]][model] = effort
            }
        }
        localHistoryCount = historyCount
        locallyStartedRun = id
        updateOutgoing(attempt.id, scope: client.historyCacheScope) {
            $0.startedRunID = id
            $0.delivery = .sending
        }
        attach(run)
        if sessionID == nil, let key = sessionEffortsKey, !savedEfforts.isEmpty {
            UserDefaults.standard.set(savedEfforts, forKey: key)
        }
        bindInitialSession(run)
        refreshPermission(ifChangedFrom: previousPermissionQuery)
        onLiveActivity(.accepted(messageID: attempt.id, run: run))
        Task { await onChange() }
    }

    func observeLocalSubmission(_ summaries: [JSON]) {
        guard sessionID == nil, localConversationCreatedAt != nil else { return }
        _ = attachMatchingOutgoingRun(summaries)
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
        for run in summaries {
            guard let id = run["id"].optionalString, !retiredRunIDs.contains(id) else { continue }
            let token = run["client_message_id"].optionalString
            guard let attempt = outgoingMessages.first(where: {
                $0.followUpRunID == nil && ($0.id == token || $0.startedRunID == id)
            }) else { continue }
            if attempt.startedRunID == id {
                let previousPermissionQuery = permissionQuery()
                attach(run)
                bindInitialSession(run)
                refreshPermission(ifChangedFrom: previousPermissionQuery)
            } else {
                acceptSubmittedRun(run, attempt: attempt, historyCount: history.count)
            }
            return true
        }
        return false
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
                let prompt = item.draft.prompt.isEmpty
                    ? (item.draft.images.isEmpty ? "已引用其他会话。" : "请查看所附图片。") : item.draft.prompt
                guard let legacy = followUps.first(where: {
                    $0["client_message_id"].isNull && !item.priorFollowUps.contains($0["id"].string)
                        && !claimed.contains($0["id"].string) && $0["prompt"].string == prompt
                        && $0["images"].array.map(\.string) == item.draft.images.map(\.name)
                        && $0["conversation_references"].array.map { $0["id"].string } == item.draft.references.map(\.id)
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
                let selectedAt = runSelectedAt
                let value = try await client.request(runPath(id))
                try Task.checkCancellation()
                guard value["id"].string == id, id != runID else { continue }
                if runID == nil, snapshot == nil, runSelectedAt == selectedAt, !retiredRunIDs.contains(id) {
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

    private func adoptSessionIdentity(_ id: String, provider: String) {
        guard id != sessionID || provider != destination.provider else { return }
        let previous = outboxKey
        let previousEffortsKey = sessionEffortsKey
        let previousEfforts = savedEfforts
        let providerChanged = destination.provider != provider
        sessionID = id
        destination.provider = provider
        destination.sessionID = id
        if providerChanged && !history.isEmpty {
            updateHistory(history, forceRowsRebuild: true)
        }
        restoreSessionEfforts()
        if let key = sessionEffortsKey, let previousEffortsKey, previousEffortsKey != key, !previousEfforts.isEmpty {
            for (engine, choices) in previousEfforts {
                savedEfforts[engine, default: [:]].merge(choices) { _, previous in previous }
            }
            UserDefaults.standard.set(savedEfforts, forKey: key)
            UserDefaults.standard.removeObject(forKey: previousEffortsKey)
        }
        restoreSessionSpeed()
        moveOutgoing(from: previous)
    }

    private func moveOutgoing(from previous: ConversationOutboxKey) {
        guard previous != outboxKey else { return }
        if let messages = client.conversationOutbox.removeValue(forKey: previous) {
            client.conversationOutbox[outboxKey, default: []].append(contentsOf: messages)
        }
        if let messages = client.unsentFollowUps.removeValue(forKey: previous) {
            client.unsentFollowUps[outboxKey, default: []].append(contentsOf: messages)
        }
    }

    private func attach(_ run: JSON, selectedAt: ContinuousClock.Instant = .now) {
        guard let id = run["id"].optionalString else { return }
        if snapshot?["id"].optionalString != id {
            // A live snapshot can temporarily cover its persisted history suffix.
            // Restore that suffix as soon as a newer run takes its place.
            if snapshot != nil, let cachedHistoryReport {
                updateHistory(cachedHistoryReport["messages"].array)
                let rev = cachedHistoryReport["revision"].optionalString
                if transcriptRevision != rev { transcriptRevision = rev }
            }
            if snapshot != nil { snapshot = nil }
            turnClockStartedAt = nil
            finishedTurnElapsed = nil
            dismissedApproval = nil
            submittedQuestion = nil
            stopping = false
        }
        unavailableRunID = nil
        runID = id
        runSelectedAt = selectedAt
        runModel = run["model"].optionalString
    }

    private func bindInitialSession(_ value: JSON) {
        guard sessionID == nil else { return }
        let fallbackID = memberRoute == nil ? value["session_id"].string : memberDispatch?.workerSessionID ?? ""
        guard let id = [value["conversation_id"].string, fallbackID].first(where: { !$0.isEmpty }) else { return }
        adoptSessionIdentity(id, provider: value["provider"].optionalString ?? destination.provider)
        if let original = startupDraft, let provider = original.targetProvider {
            if provider == targetProvider, let model = selectedModel, let speed = fast, supportsFast {
                saveSessionSpeed(.init(model: model, fast: speed), for: provider)
            } else if let model = original.modelID, let speed = original.fast {
                saveSessionSpeed(.init(model: model, fast: speed), for: provider)
            }
        }
        var metadata = session?.object ?? [:]
        metadata["id"] = .text(id)
        metadata["last_provider"] = .text(destination.provider)
        metadata["provider"] = .text(destination.provider)
        metadata["cwd"] = .text(value["cwd"].optionalString ?? cwd)
        metadata["title"] = value["title"].optionalString.map(JSON.text) ?? localConversationTitle.map(JSON.text)
        if let projectID = value["project_id"].optionalString.flatMap({ $0.isEmpty ? nil : $0 }) ?? destination.projectID {
            metadata["project_id"] = .text(projectID)
        }
        session = .record(metadata)
        if let teamID = startingTeamID {
            let provider = destination.provider
            Task {
                do {
                    // Persist the choice even if the first turn never creates an orchestration run.
                    try await helperStore.bindTeam(provider: provider, sessionID: id, teamID: teamID)
                    if sessionID == id { startingTeamID = nil }
                } catch { report(error) }
            }
        }
    }

    private func runPath(_ id: String) -> String { "/runs/\(NaroClient.segment(id))" }

    func watch(_ id: String) async {
        guard runID == id else { return }
        let endpoint = runPath(id)
        let textUpdates = ConversationStreamBuffer()
        defer { textUpdates.discard() }
        while runID == id && memberAccessIsCurrent && !Task.isCancelled {
            var ready = false
            let stream = Task { @MainActor in
                for try await event in client.events(endpoint + "/events") {
                    try Task.checkCancellation()
                    guard runID == id, memberAccessIsCurrent else { break }
                    if event.name == "snapshot", event.data["id"].string == id {
                        ready = true
                        textUpdates.discard()
                        applySnapshot(event.data)
                    } else if event.name == "delta", ready {
                        textUpdates.append(event.data, to: snapshot) { [weak self] value in
                            guard let self, self.runID == id else { return }
                            self.snapshot = value
                        }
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
            if Task.isCancelled { textUpdates.discard() }
            else { textUpdates.flush() }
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
                    guard !Task.isCancelled, runID == id else { break }
                    if Self.status(error) == 404 { retireUnavailableRun(id, error: error) }
                    else { report(error) }
                }
                if runID == id { try? await Task.sleep(for: .seconds(0.75)) }
            }
        }
    }

    private func retireUnavailableRun(_ id: String, error: Error) {
        guard runID == id else { return }
        retiredRunIDs.insert(id)
        unavailableRunID = id
        runID = nil
        stopping = false
        turnClockStartedAt = nil
        markRunUnavailable(id, error: error)
        if let original = startupDraft {
            startupDraft = nil
            if sessionID == nil, !outgoingMessages.contains(where: { $0.startedRunID == id }) { insertDraft(original) }
        }
        if sessionID == nil { report(error) }
        Task {
            await loadHistory(refresh: true)
            await onChange()
        }
    }

    private func applySnapshot(_ value: JSON) {
        guard memberAccessIsCurrent else { return }
        let previous = snapshot
        let id = value["id"].optionalString
        let status = value["status"].string
        let hadSession = sessionID != nil
        let previousPermissionQuery = permissionQuery()
        turnClockStartedAt = status == "running" ? value["turn_elapsed_ms"].optionalInt.map {
            ContinuousClock.now - .milliseconds($0)
        } : nil
        finishedTurnElapsed = nil
        snapshot = value
        reconcileOutgoing(value)
        runModel = value["model"].optionalString ?? runModel
        let resolvedConvID = value["conversation_id"].optionalString ?? value["session_id"].optionalString
        bindInitialSession(value)
        followActiveProvider(value["provider"].optionalString ?? value["active_provider"].optionalString)
        refreshPermission(ifChangedFrom: previousPermissionQuery)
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
        let previousConvID = previous?["conversation_id"].optionalString ?? previous?["session_id"].optionalString
        if status == "running", let id, let convID = resolvedConvID,
           let title = value["title"].optionalString,
           previousConvID != convID || previous?["title"].optionalString != title {
            onLiveActivity(.sessionNamed(runID: id, sessionID: convID, title: title))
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
            if status == "complete" { completedReplyRunID = id }
            if ["complete", "failed", "stopped"].contains(status) {
                onLiveActivity(.finished(snapshot: value))
            }
            if let id { retiredRunIDs.insert(id) }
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

    func stop() async {
        guard memberAccessIsCurrent, let runID, !stopping else { return }
        authorizeHelpers(.disabled)
        stopping = true
        notice = ""
        do {
            if let memberRoute, memberDispatch?.workerRunID == runID {
                try await helperStore.stopWorker(runID: memberRoute.runID, dispatchID: memberRoute.dispatchID)
            } else {
                _ = try await client.request(runPath(runID) + "/stop", body: [:])
            }
        } catch {
            guard self.runID == runID else { return }
            stopping = false
            if Self.status(error) == 404 { retireUnavailableRun(runID, error: error) }
            else { report(error) }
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
            replacement.references = response["conversation_references"].array.compactMap(ConversationReference.init)
            replacement.withdrawn = true
            replacement.setup = draft.setup
            replacement.targetProvider = response["provider"].optionalString
            replacement.modelID = response["options"]["model"].optionalString
            replacement.effort = response["options"]["reasoning_effort"].optionalString
            replacement.fast = response["options"]["fast_mode"].optionalBool
            replacement.collaboration = response["options"]["collaboration_mode"].optionalString
            replacement.images = response["images"].array.compactMap {
                guard let data = Data(base64Encoded: $0["data"].string) else { return nil }
                return ConversationImage(name: $0["name"].string, data: data)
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
        guard memberAccessIsCurrent, let runID, acting == nil else { return }
        let id = approval["id"].string
        acting = id
        defer { acting = nil }
        let body: [String: JSON] = switch decision {
        case .allow(let allow): ["approval_id": .text(id), "allow": .flag(allow)]
        case .option(let option): ["approval_id": .text(id), "option_id": .text(option)]
        }
        do {
            if let memberRoute, memberDispatch?.workerRunID == runID {
                try await helperStore.approveWorker(
                    runID: memberRoute.runID, dispatchID: memberRoute.dispatchID, approvalID: id,
                    allow: body["allow"]?.bool ?? false, optionID: body["option_id"]?.optionalString
                )
            } else {
                _ = try await client.request(runPath(runID) + "/approval", body: body)
            }
            dismissedApproval = id
            await onChange()
        } catch {
            report(error)
        }
    }

    func answer(_ values: [String: [String]], questionID: String) async throws {
        guard memberAccessIsCurrent else { throw CancellationError() }
        guard let runID else { return }
        if let memberRoute, memberDispatch?.workerRunID == runID {
            try await helperStore.answerWorker(
                runID: memberRoute.runID, dispatchID: memberRoute.dispatchID, questionID: questionID, answers: values
            )
        } else {
            let answers = values.mapValues { JSON.list($0.map(JSON.text)) }
            _ = try await client.request(
                runPath(runID) + "/answer", body: ["question_id": .text(questionID), "answers": .record(answers)]
            )
        }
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
