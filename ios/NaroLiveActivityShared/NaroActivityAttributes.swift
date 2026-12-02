import ActivityKit
import Foundation

struct NaroActivityAttributes: ActivityAttributes {
    enum Phase: String, Codable, Hashable, Sendable {
        case submitting
        case running
        case waitingForApproval
        case completed
        case failed
        case stopped
    }

    struct ContentState: Codable, Hashable, Sendable {
        let phase: Phase
        let runID: String?
        let sessionID: String?
        let language: String
        let taskTitle: String?
        let operation: String?
        let hostName: String?
        let sessionTitle: String?

        init(phase: Phase, runID: String?, sessionID: String?, language: String,
             taskTitle: String? = nil, operation: String? = nil,
             hostName: String? = nil, sessionTitle: String? = nil) {
            self.phase = phase
            self.runID = runID
            self.sessionID = sessionID
            self.language = language
            self.taskTitle = taskTitle
            self.operation = operation
            self.hostName = hostName
            self.sessionTitle = sessionTitle
        }
    }

    let deviceID: String
    // Activities created before the submitting state stored the server run ID here.
    let taskID: String?
    let clientMessageID: String?
    let engine: String
    let startedAt: Date

    func conversationURL(state: ContentState) -> URL? {
        NaroActivityLink(deviceID: deviceID, taskID: state.runID ?? taskID, engine: engine, sessionID: state.sessionID).url
    }
}

struct NaroActivityLink: Equatable {
    let deviceID: String
    let taskID: String?
    let engine: String
    let sessionID: String?

    init(deviceID: String, taskID: String?, engine: String, sessionID: String?) {
        self.deviceID = deviceID
        self.taskID = taskID
        self.engine = engine
        self.sessionID = sessionID
    }

    init?(url: URL) {
        guard url.absoluteString.utf8.count <= 2_048,
              let parts = URLComponents(url: url, resolvingAgainstBaseURL: false),
              parts.scheme?.lowercased() == "naro", parts.host?.lowercased() == "activity",
              parts.path.isEmpty, parts.user == nil, parts.password == nil,
              parts.port == nil, parts.fragment == nil else { return nil }
        var values: [String: String] = [:]
        for item in parts.queryItems ?? [] {
            guard ["device", "task", "engine", "session"].contains(item.name),
                  let value = item.value, !value.isEmpty, values[item.name] == nil else { return nil }
            values[item.name] = value
        }
        guard let deviceID = values["device"], let engine = values["engine"] else { return nil }
        let taskID = values["task"]
        let sessionID = values["session"]
        guard Self.isValid(deviceID: deviceID, taskID: taskID, engine: engine, sessionID: sessionID) else { return nil }
        self.init(deviceID: deviceID, taskID: taskID, engine: engine, sessionID: sessionID)
    }

    var url: URL? {
        let sessionID = sessionID.flatMap { $0.isEmpty ? nil : $0 }
        guard Self.isValid(deviceID: deviceID, taskID: taskID, engine: engine, sessionID: sessionID) else { return nil }
        var parts = URLComponents()
        parts.scheme = "naro"
        parts.host = "activity"
        var items = [
            URLQueryItem(name: "device", value: deviceID),
            URLQueryItem(name: "engine", value: engine)
        ]
        if let taskID {
            items.append(URLQueryItem(name: "task", value: taskID))
        }
        if let sessionID {
            items.append(URLQueryItem(name: "session", value: sessionID))
        }
        parts.queryItems = items
        return parts.url
    }

    private static func isValid(deviceID: String, taskID: String?, engine: String, sessionID: String?) -> Bool {
        isOpaqueID(deviceID) && (taskID.map(isOpaqueID) ?? (sessionID != nil)) &&
            ["codex", "claude", "antigravity"].contains(engine) &&
            (sessionID.map {
                $0.utf8.count <= 512 && $0.rangeOfCharacter(from: .controlCharacters) == nil
            } ?? true)
    }

    private static func isOpaqueID(_ value: String) -> Bool {
        !value.isEmpty && value.utf8.count <= 128 && value.utf8.allSatisfy { byte in
            switch byte {
            case 45, 48...57, 65...90, 95, 97...122: true
            default: false
            }
        }
    }
}
