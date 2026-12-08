import Foundation

struct ConversationHelperProfile: Identifiable, Equatable, Sendable {
    var id = UUID().uuidString
    var name = ""
    var provider = ""
    var model: String?
    var reasoningEffort: String?
    var fastMode: Bool?
    var permissionMode: String?
    var readOnly = false
    var purpose = ""

    var displayName: String {
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
        if !trimmed.isEmpty { return trimmed }
        switch provider {
        case "claude": return "Claude Code"
        case "codex": return "Codex"
        case "antigravity": return "Antigravity"
        case "grok": return "Grok Build"
        case "deepseek": return "DeepSeek Harness"
        case "": return "新成员"
        default: return provider
        }
    }

    var json: JSON {
        [
            "id": .text(id),
            "name": .text(name),
            "provider": .text(provider),
            "model": model.map(JSON.text) ?? .null,
            "reasoning_effort": reasoningEffort.map(JSON.text) ?? .null,
            "fast_mode": fastMode.map(JSON.flag) ?? .null,
            "permission_mode": readOnly ? .null : (permissionMode.map(JSON.text) ?? .null),
            "read_only": .flag(readOnly),
            "purpose": .text(purpose)
        ]
    }

    init(provider: String = "") { self.provider = provider }

    init(_ value: JSON) {
        id = value["id"].optionalString ?? UUID().uuidString
        name = value["name"].string
        provider = value["provider"].string
        model = value["model"].optionalString
        reasoningEffort = value["reasoning_effort"].optionalString
        fastMode = value["fast_mode"].optionalBool
        permissionMode = value["permission_mode"].optionalString
        readOnly = value["read_only"].optionalBool ?? false
        purpose = value["purpose"].string
    }

    mutating func selectProvider(_ value: String) {
        guard value != provider else { return }
        provider = value
        model = nil
        reasoningEffort = nil
        fastMode = nil
        permissionMode = nil
    }

    mutating func selectModel(_ id: String?, catalog: JSON?) {
        model = id
        let choice = selectedChoice(catalog)
        if let reasoningEffort, choice?.reasoningEfforts.contains(where: { $0.id == reasoningEffort }) != true {
            self.reasoningEffort = nil
        }
        if choice?.fastMode != true { fastMode = nil }
    }

    func selectedChoice(_ catalog: JSON?) -> ConversationHelperModelChoice? {
        let id = model ?? catalog?["default_model"].optionalString
        return ConversationHelperModelChoice.from(catalog).first { $0.id == id }
    }

    func problems(catalog: JSON?, capabilities: JSON?, permissions: JSON?) -> [String] {
        var problems: [String] = []
        if !SessionInventory.providers.contains(provider) {
            problems.append("provider")
        }
        if let catalog, catalog["models"] == .list(catalog["models"].array), let model, !model.isEmpty {
            if !ConversationHelperModelChoice.from(catalog).contains(where: { $0.id == model }) {
                problems.append("model")
            }
        }
        return problems
    }
}

struct ConversationHelperAuthorization: Equatable, Sendable {
    var enabled = true
    var scope = "session"
    var profiles: [ConversationHelperProfile] = []
    var maxHelpers = 6
    var maxAttempts = 24
    var timeoutSeconds = 1200

    init() {}

    init(_ value: JSON) {
        enabled = value["enabled"].optionalBool ?? true
        scope = value["scope"].optionalString ?? "session"
        profiles = value["profiles"].array.map(ConversationHelperProfile.init)
        maxHelpers = max(1, value["max_helpers"].int == 0 ? 6 : value["max_helpers"].int)
        maxAttempts = max(1, value["max_attempts"].int == 0 ? 24 : value["max_attempts"].int)
        timeoutSeconds = max(30, value["timeout_seconds"].int == 0 ? 1200 : value["timeout_seconds"].int)
    }

    static var disabled: Self {
        var value = Self()
        value.enabled = false
        value.scope = "session"
        return value
    }

    var json: JSON {
        [
            "enabled": .flag(enabled),
            "scope": .text(scope),
            "profiles": .list(profiles.map(\.json)),
            "max_helpers": .number(maxHelpers),
            "max_attempts": .number(maxAttempts),
            "timeout_seconds": .number(timeoutSeconds)
        ]
    }

    func valid(caller: String, catalogs: [String: JSON], capabilities: JSON?, permissions: JSON?) -> Bool {
        guard enabled, ["turn", "session"].contains(scope), !profiles.isEmpty,
              Set(profiles.map(\.id)).count == profiles.count,
              profiles.count <= 12 else { return false }
        return profiles.allSatisfy {
            !$0.id.isEmpty && $0.problems(catalog: catalogs[$0.provider], capabilities: capabilities, permissions: permissions).isEmpty
        }
    }
}

struct ConversationCollaborationSelection: Equatable, Sendable {
    let provider: String
    let sessionID: String?
    let runID: String?

    func contains(_ record: ConversationCollaboration) -> Bool {
        guard record.data["parent_provider"].string == provider else { return false }
        if let sessionID, !sessionID.isEmpty { return record.data["parent_session_id"].string == sessionID }
        guard let runID, !runID.isEmpty else { return false }
        return record.data["parent_run_id"].string == runID
    }
}

struct ConversationCollaboration: Equatable, Identifiable, Sendable {
    let data: JSON
    var id: String { data["id"].string }
    var revision: Int { data["revision"].int }
    var helpers: [JSON] { data["helpers"].array }
    var status: String { data["status"].string }
    var reusable: Bool {
        data["scope"].string == "session" && data["authorization"]["enabled"].optionalBool != false
            && !["stopping", "stopped"].contains(status)
    }
    var canStop: Bool { !["stopping", "stopped"].contains(status) }

    var memberSessionKeys: Set<String> {
        var result = Set<String>()
        for helper in helpers {
            let provider = helper["profile"]["provider"].string
            for value in [helper] + helper["attempts"].array {
                if let key = ConversationCollaboration.sessionKey(provider: provider, session: value["session_id"].string) { result.insert(key) }
                for agent in value["work"]["agents"].array {
                    if let key = ConversationCollaboration.sessionKey(provider: provider, session: agent["id"].string) { result.insert(key) }
                }
            }
        }
        return result
    }

    var memberRunIDs: Set<String> {
        Set(helpers.flatMap { [$0] + $0["attempts"].array }.compactMap { $0["run_id"].optionalString }.filter { !$0.isEmpty })
    }

    static func sessionKey(provider: String, session: String) -> String? {
        guard !provider.isEmpty, !session.isEmpty else { return nil }
        return provider + ":" + session
    }

    static func isNativeApprovalQuestion(_ question: JSON) -> Bool {
        question["id"].string.hasPrefix("mcp_tool_call_approval_")
    }

    static func oneTimeOptions(_ approval: JSON) -> [JSON] {
        approval["options"].array.filter { !$0["id"].string.isEmpty }
    }
}

struct ConversationHelperModelChoice: Identifiable, Equatable {
    let id: String
    let label: String
    let reasoningEfforts: [ConversationSettingOption]
    let defaultReasoningEffort: String?
    let fastMode: Bool
    let defaultFastMode: Bool?

    static func from(_ catalog: JSON?) -> [Self] {
        var seen = Set<String>()
        return (catalog?["models"].array ?? []).compactMap { item in
            let id = item["id"].string
            guard !id.isEmpty, id.lowercased() != "default", seen.insert(id).inserted else { return nil }
            return Self(
                id: id,
                label: item["label"].optionalString.flatMap { $0.isEmpty ? nil : $0 } ?? id,
                reasoningEfforts: ConversationSettingOption.from(item["reasoning_efforts"]),
                defaultReasoningEffort: item["default_reasoning_effort"].optionalString,
                fastMode: item["fast_mode"].bool,
                defaultFastMode: item["default_fast_mode"].optionalBool
            )
        }
    }
}

struct ConversationSettingOption: Identifiable, Equatable {
    let id: String
    let label: String

    static func from(_ values: JSON) -> [Self] {
        var seen = Set<String>()
        return values.array.compactMap { value in
            let id = value["id"].string
            guard !id.isEmpty, seen.insert(id).inserted else { return nil }
            return Self(id: id, label: value["label"].optionalString.flatMap { $0.isEmpty ? nil : $0 } ?? id)
        }
    }
}

struct ConversationHelperPermissionChoice: Identifiable, Equatable {
    let id: String
    let label: String
    let description: String
    let compatible: Bool
    let reason: String?

    static func from(_ catalog: JSON?, host: JSON?, provider: String) -> [Self] {
        ConversationSettingOption.from(catalog?["permission_modes"] ?? .null).map { choice in
            let item = catalog?["permission_modes"].array.first { $0["id"].string == choice.id }
            return Self(
                id: choice.id,
                label: choice.label,
                description: item?["description"].string ?? "",
                compatible: true,
                reason: nil
            )
        }
    }
}

struct ConversationHelperMutation: Equatable {
    let operationID: String
    let payload: [String: JSON]

    init(payload: [String: JSON], previous: Self?) {
        self.payload = payload
        if let previous, previous.payload == payload { operationID = previous.operationID }
        else { operationID = UUID().uuidString }
    }

    var body: [String: JSON] { payload.merging(["operation_id": .text(operationID)]) { _, value in value } }
}

extension JSON {
    var helperRecordID: String { self["id"].string }
    var helperDisplayText: String {
        if let text = optionalString { return text }
        guard !isNull, let data = try? JSONEncoder().encode(self) else { return "" }
        return String(decoding: data, as: UTF8.self)
    }
}
