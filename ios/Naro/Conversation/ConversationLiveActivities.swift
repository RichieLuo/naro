import ActivityKit
import CryptoKit
import Foundation
import OSLog
import UIKit

enum ConversationLiveActivityEvent {
    case submitted(messageID: String, provider: String, sessionID: String?, activeRunID: String?,
                   taskTitle: String?, sessionTitle: String?)
    case accepted(messageID: String, run: JSON)
    case rejected(messageID: String)
    case sessionNamed(runID: String, sessionID: String, title: String)
    case finished(snapshot: JSON)
}

@MainActor
final class ConversationLiveActivities {
    private typealias LiveActivity = Activity<NaroActivityAttributes>
    private static let log = Logger(subsystem: "chat.bato.naro.ios", category: "LiveActivities")
    private var monitors: [String: Task<Void, Never>] = [:]
    private var acceptedRuns: [String: RunReference] = [:]
    private var finishing = Set<String>()
    private var backgroundTask: UIBackgroundTaskIdentifier = .invalid
    var language: NaroLanguage = .chinese

    private struct RunReference {
        let id: String
        let sessionID: String?
        let title: String?

        init(id: String, sessionID: String?, title: String?) {
            self.id = id
            self.sessionID = sessionID
            self.title = title
        }

        init?(_ run: JSON) {
            guard let id = run["id"].optionalString, !id.isEmpty else { return nil }
            let convID = run["conversation_id"].optionalString ?? run["session_id"].optionalString
            self.init(id: id, sessionID: convID, title: run["title"].optionalString)
        }
    }

    static func deviceID(for address: URL) -> String {
        SHA256.hash(data: Data(address.absoluteString.utf8)).map { String(format: "%02x", $0) }.joined()
    }

    func handle(_ event: ConversationLiveActivityEvent, client: NaroClient, hostName: String?) {
        let deviceID = Self.deviceID(for: client.address)
        switch event {
        case let .submitted(messageID, provider, sessionID, activeRunID, taskTitle, sessionTitle):
            start(messageID: messageID, provider: provider, sessionID: sessionID,
                  activeRunID: activeRunID, taskTitle: taskTitle, sessionTitle: sessionTitle,
                  deviceID: deviceID, client: client, hostName: hostName)
        case let .accepted(messageID, run):
            guard let activity = submittingActivity(messageID: messageID, deviceID: deviceID),
                  let reference = RunReference(run) else { return }
            acceptedRuns[activity.id] = reference
            monitor(activity, client: client, hostName: hostName)
        case let .rejected(messageID):
            guard let activity = submittingActivity(messageID: messageID, deviceID: deviceID) else { return }
            monitors[activity.id]?.cancel()
            Task {
                await activity.end(nil, dismissalPolicy: .immediate)
                removeMonitor(activity.id)
            }
        case let .sessionNamed(runID, sessionID, title):
            guard let activity = activity(for: runID, on: deviceID),
                  let title = Self.titlePreview(title) else { return }
            acceptedRuns[activity.id] = RunReference(id: runID, sessionID: sessionID, title: title)
        case let .finished(snapshot):
            guard let id = snapshot["id"].optionalString,
                  let activity = activity(for: id, on: deviceID),
                  finishing.insert(activity.id).inserted else { return }
            monitors[activity.id]?.cancel()
            Task {
                _ = await apply(snapshot, to: activity, hostName: hostName, finishClaimed: true)
                removeMonitor(activity.id)
            }
        }
    }

    private func activity(for runID: String, on deviceID: String) -> LiveActivity? {
        LiveActivity.activities.first {
            $0.attributes.deviceID == deviceID && runReference(for: $0)?.id == runID
        }
    }

    private func submittingActivity(messageID: String, deviceID: String) -> LiveActivity? {
        LiveActivity.activities.first {
            $0.attributes.deviceID == deviceID && $0.attributes.clientMessageID == messageID
                && $0.content.state.phase == .submitting
        }
    }

    private func start(messageID: String, provider: String, sessionID: String?, activeRunID: String?, taskTitle: String?,
                       sessionTitle: String?, deviceID: String, client: NaroClient, hostName: String?) {
        guard UIApplication.shared.applicationState == .active, client.paired,
              ActivityAuthorizationInfo().areActivitiesEnabled else { return }
        guard !LiveActivity.activities.contains(where: { activity in
            activity.attributes.deviceID == deviceID && (
                activity.attributes.clientMessageID == messageID ||
                activeRunID.map { $0 == runReference(for: activity)?.id } == true
            )
        }) else { return }
        let attributes = NaroActivityAttributes(
            deviceID: deviceID, taskID: activeRunID, clientMessageID: activeRunID == nil ? messageID : nil,
            engine: provider, startedAt: .now
        )
        let state = NaroActivityAttributes.ContentState(
            phase: activeRunID == nil ? .submitting : .running,
            runID: activeRunID, sessionID: sessionID, language: language.rawValue,
            taskTitle: Self.titlePreview(taskTitle), hostName: Self.titlePreview(hostName, limit: 48),
            sessionTitle: Self.titlePreview(sessionTitle)
        )
        do {
            let activity = try LiveActivity.request(attributes: attributes, content: content(state), pushType: nil)
            Self.log.info("Started Live Activity")
            monitor(activity, client: client, hostName: hostName)
        } catch {
            Self.log.debug("Live Activity request failed: \(error.localizedDescription, privacy: .private)")
        }
    }

    func resume(devices: [NaroDevice], current: NaroClient?) {
        endBackgroundTask()
        cancelMonitors()
        let activities = LiveActivity.activities
        let activeIDs = Set(activities.map(\.id))
        acceptedRuns = acceptedRuns.filter { activeIDs.contains($0.key) }
        var addresses = Dictionary(devices.map { (Self.deviceID(for: $0.address), $0.address) },
                                   uniquingKeysWith: { address, _ in address })
        var clients: [String: NaroClient] = [:]
        if let current, current.paired {
            let deviceID = Self.deviceID(for: current.address)
            addresses[deviceID] = current.address
            clients[deviceID] = current
        }
        for activity in activities where !finishing.contains(activity.id) {
            let deviceID = activity.attributes.deviceID
            if let address = addresses[deviceID] {
                let client = clients[deviceID] ?? NaroClient(address: address)
                if client.paired {
                    clients[deviceID] = client
                    monitor(activity, client: client, hostName: devices.first { $0.address == address }?.name)
                    continue
                }
            }
            Task { await activity.end(nil, dismissalPolicy: .immediate) }
        }
    }

    private func requestBackgroundTime() {
        guard backgroundTask == .invalid else { return }
        // Request the assertion before the app can be suspended.
        backgroundTask = UIApplication.shared.beginBackgroundTask(withName: "Naro Live Activity") { [weak self] in
            Self.log.info("Live Activity background execution expired")
            self?.cancelMonitors()
            self?.endBackgroundTask()
        }
    }

    private func runReference(for activity: LiveActivity) -> RunReference? {
        if let reference = acceptedRuns[activity.id] { return reference }
        let state = activity.content.state
        guard let id = state.runID ?? activity.attributes.taskID else { return nil }
        return RunReference(id: id, sessionID: state.sessionID, title: state.taskTitle)
    }

    private func resolveRun(for activity: LiveActivity, client: NaroClient) async throws -> RunReference? {
        if let reference = runReference(for: activity) { return reference }
        guard let messageID = activity.attributes.clientMessageID else { return nil }
        let inventory = try await client.request("/activity", quiet: true)
        try Task.checkCancellation()
        let runs = inventory["running"].array + inventory["finished"].array
        return runs.first(where: {
            $0["client_message_id"].string == messageID && $0["provider"].string == activity.attributes.engine
        }).flatMap(RunReference.init)
    }

    private func monitor(_ activity: LiveActivity, client: NaroClient, hostName: String?) {
        requestBackgroundTime()
        monitors[activity.id]?.cancel()
        monitors[activity.id] = Task { [weak self] in
            while !Task.isCancelled, activity.activityState == .active || activity.activityState == .stale {
                guard let self else { break }
                do {
                    if let run = try await resolveRun(for: activity, client: client) {
                        try Task.checkCancellation()
                        if activity.content.state.phase == .submitting {
                            let previous = activity.content.state
                            let state = NaroActivityAttributes.ContentState(
                                phase: .running, runID: run.id,
                                sessionID: run.sessionID ?? previous.sessionID, language: language.rawValue,
                                taskTitle: previous.taskTitle ?? Self.titlePreview(run.title),
                                hostName: previous.hostName,
                                sessionTitle: previous.sessionTitle
                                    ?? (run.sessionID == nil ? nil : Self.titlePreview(run.title))
                            )
                            await activity.update(content(state))
                            try Task.checkCancellation()
                        }
                        let endpoint = "/runs/\(NaroClient.segment(run.id))"
                        var snapshot = try await client.request(endpoint, query: ["view": "activity"], quiet: true)
                        if snapshot["status"].string == "running", snapshot.contains("waiting_for_input"),
                           !snapshot.contains("operation"), !snapshot.contains("task_title") {
                            // Older compact projections only carry the run's coarse status.
                            snapshot = try await client.request(endpoint, quiet: true)
                        }
                        try Task.checkCancellation()
                        if snapshot["id"].string == run.id,
                           await apply(snapshot, to: activity, hostName: hostName) { break }
                    }
                } catch let error as NaroProblem where error.status == 401 || error.status == 404 {
                    guard !Task.isCancelled else { break }
                    await activity.end(nil, dismissalPolicy: .immediate)
                    break
                } catch {
                    // The stale date covers interruptions until a successful response revalidates the state.
                }
                guard !Task.isCancelled else { break }
                if runReference(for: activity) == nil, Date.now.timeIntervalSince(activity.attributes.startedAt) > 120 {
                    await activity.end(nil, dismissalPolicy: .immediate)
                    break
                }
                try? await Task.sleep(for: .seconds(2))
            }
            if !Task.isCancelled { self?.removeMonitor(activity.id) }
        }
    }

    private func apply(_ snapshot: JSON, to activity: LiveActivity, hostName: String?,
                       finishClaimed: Bool = false) async -> Bool {
        let phase: NaroActivityAttributes.Phase
        switch snapshot["status"].string {
        case "running":
            let waiting = snapshot["waiting_for_input"].optionalBool
                ?? (!snapshot["approval"].isNull || !snapshot["question"].isNull)
            phase = waiting ? .waitingForApproval : .running
        case "complete": phase = .completed
        case "failed": phase = .failed
        case "stopped": phase = .stopped
        default: return false
        }
        let old = activity.content
        let followUpPrompt = snapshot["follow_ups"].array.last {
            $0["delivery"].string == "sent"
        }?["prompt"].optionalString
        let sessionID = snapshot["conversation_id"].optionalString ?? snapshot["session_id"].optionalString ?? old.state.sessionID
        let namedSession = acceptedRuns[activity.id].flatMap { $0.sessionID == nil ? nil : $0.title }
        let state = NaroActivityAttributes.ContentState(
            phase: phase, runID: snapshot["id"].optionalString ?? old.state.runID,
            sessionID: sessionID,
            language: language.rawValue,
            taskTitle: Self.titlePreview(snapshot["task_title"].optionalString ?? followUpPrompt)
                ?? old.state.taskTitle ?? Self.titlePreview(snapshot["title"].optionalString),
            operation: Self.operation(in: snapshot),
            hostName: Self.titlePreview(hostName, limit: 48) ?? old.state.hostName,
            sessionTitle: (sessionID == nil ? nil : Self.titlePreview(snapshot["title"].optionalString))
                ?? namedSession ?? old.state.sessionTitle
        )
        switch phase {
        case .submitting, .running, .waitingForApproval:
            if old.state != state || (old.staleDate ?? .distantPast).timeIntervalSinceNow < 12 {
                await activity.update(content(state))
                if old.state.phase != phase { Self.log.info("Live Activity phase: \(phase.rawValue, privacy: .public)") }
            }
            return false
        case .completed, .failed, .stopped:
            guard finishClaimed || finishing.insert(activity.id).inserted else { return true }
            defer { finishing.remove(activity.id) }
            let final = ActivityContent(state: state, staleDate: nil)
            await activity.end(final, dismissalPolicy: .after(.now.addingTimeInterval(60)))
            Self.log.info("Live Activity phase: \(phase.rawValue, privacy: .public)")
            return true
        }
    }

    private static func titlePreview(_ text: String?, limit: Int = 80) -> String? {
        guard let line = text?.split(whereSeparator: \.isNewline).first(where: {
            !$0.trimmingCharacters(in: .whitespaces).isEmpty
        }) else { return nil }
        let clean = line.unicodeScalars.lazy
            .filter { !CharacterSet.controlCharacters.contains($0) }
            .prefix(limit)
        let title = String(String.UnicodeScalarView(Array(clean))).trimmingCharacters(in: .whitespaces)
        return title.isEmpty ? nil : title
    }

    private static func operation(in snapshot: JSON) -> String? {
        let supported = [
            "starting", "thinking", "reading_files", "editing_files", "searching", "running_tests",
            "running_command", "using_tool", "replying", "waiting_for_approval", "waiting_for_answer", "stopping"
        ]
        guard snapshot["status"].string == "running" else { return nil }
        if let operation = snapshot["operation"].optionalString, supported.contains(operation) { return operation }
        if !snapshot["approval"].isNull { return "waiting_for_approval" }
        if !snapshot["question"].isNull { return "waiting_for_answer" }
        if let step = snapshot["replies"].array.reversed().lazy.compactMap({ reply in
            reply["work"]["steps"].array.last { $0["status"].string == "running" }
        }).first {
            switch step["kind"].string {
            case "reasoning", "thinking": return "thinking"
            case "command": return "running_command"
            case "tool":
                let name = step["text"].string.components(separatedBy: " · ").first
                switch name {
                case "Read": return "reading_files"
                case "Write", "Edit", "MultiEdit", "NotebookEdit", "修改文件": return "editing_files"
                case "Glob", "Grep", "WebSearch", "WebFetch", "搜索网页": return "searching"
                default: return "using_tool"
                }
            default: break
            }
        }
        let label = snapshot["activity"].string
        switch label {
        case "正在回复": return "replying"
        case "正在思考", "正在等待 Codex 回复": return "thinking"
        case "正在连接 CLI", "正在连接 Codex", "正在打开 Codex 会话", "正在创建 Codex 会话",
             "正在提交消息给 Codex", "正在发送队列中的消息": return "starting"
        case "正在运行命令": return "running_command"
        case "正在使用工具": return "using_tool"
        default: return label.hasPrefix("Antigravity · ") ? "using_tool" : nil
        }
    }

    private func content(_ state: NaroActivityAttributes.ContentState) -> ActivityContent<NaroActivityAttributes.ContentState> {
        ActivityContent(state: state, staleDate: .now.addingTimeInterval(20),
                        relevanceScore: state.phase == .waitingForApproval ? 100 : 50)
    }

    private func removeMonitor(_ id: String) {
        monitors[id] = nil
        acceptedRuns[id] = nil
        if monitors.isEmpty { endBackgroundTask() }
    }

    private func cancelMonitors() {
        for task in monitors.values { task.cancel() }
        monitors.removeAll()
    }

    private func endBackgroundTask() {
        guard backgroundTask != .invalid else { return }
        UIApplication.shared.endBackgroundTask(backgroundTask)
        backgroundTask = .invalid
    }
}
