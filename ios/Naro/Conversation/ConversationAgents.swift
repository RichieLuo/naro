import SwiftUI

struct ConversationAgent: Identifiable, Equatable {
    let entry: JSON
    let ordinal: Int

    var id: String { entry["id"].string }
    var status: String { entry["status"].string }
    var isRunning: Bool { status == "running" }
    var description: String { entry["description"].string }

    func name(_ language: NaroLanguage) -> String {
        let name = entry["name"].string
        return name.isEmpty ? language("智能体 \(ordinal)", "Agent \(ordinal)", "エージェント \(ordinal)") : name
    }

    func statusLabel(_ language: NaroLanguage) -> String {
        switch status {
        case "running": language("正在处理", "Working", "作業中")
        case "started": language("已启动", "Started", "開始済み")
        case "complete": language("已完成", "Completed", "完了")
        case "failed": language("未成功", "Failed", "失敗")
        case "interrupted": language("已中断", "Interrupted", "中断")
        default: language("状态待确认", "Status unconfirmed", "状態未確認")
        }
    }

    static func inWork(_ work: JSON) -> [Self] {
        decode(work["agents"].array)
    }

    private static func decode(_ entries: [JSON]) -> [Self] {
        entries.enumerated().compactMap { index, entry in
            entry["id"].string.isEmpty ? nil : Self(entry: entry, ordinal: index + 1)
        }
    }

    static func inRun(_ snapshot: JSON?) -> [Self] {
        inReplies(snapshot?["replies"].array ?? [])
    }

    static func inLatestTurn(_ history: [JSON]) -> [Self] {
        guard let latest = history.indices.reversed().first(where: { !history[$0]["work"]["agents"].array.isEmpty }) else { return [] }
        guard let turn = history[latest]["turn_id"].optionalString else { return inWork(history[latest]["work"]) }
        // Steering adds user entries between assistant fragments of the same Codex turn.
        let replies = history[...latest].reversed().prefix { message in
            message["role"].string == "user" || message["turn_id"].optionalString == turn
        }
        return inReplies(replies.reversed())
    }

    private static func inReplies(_ replies: some Sequence<JSON>) -> [Self] {
        distinct(replies.flatMap { inWork($0["work"]) })
    }

    private static func distinct(_ agents: [Self]) -> [Self] {
        var orderedIDs: [String] = []
        var latest: [String: Self] = [:]
        for agent in agents {
            if let previous = latest[agent.id] {
                latest[agent.id] = previous.updating(with: agent)
            } else {
                orderedIDs.append(agent.id)
                latest[agent.id] = agent
            }
        }
        return orderedIDs.enumerated().compactMap { index, id in
            latest[id].map { Self(entry: $0.entry, ordinal: index + 1) }
        }
    }

    private func updating(with newer: Self) -> Self {
        let updates = newer.entry.object.filter { !$0.value.isNull && $0.value.optionalString != "" }
        let fields = entry.object.merging(updates) { _, value in value }
        return Self(entry: .record(fields), ordinal: newer.ordinal)
    }

    @MainActor static func forComposer(in model: ConversationModel) -> [Self] {
        let live = inRun(model.snapshot)
        if model.destination.provider == "codex" {
            let recorded = model.recordedAgents.map(decode) ?? inReplies(model.historyForDisplay)
            return distinct(recorded + live)
        }
        if !live.isEmpty || model.runID != nil { return live }
        return inLatestTurn(model.historyForDisplay)
    }

    @MainActor static func find(_ id: String, in model: ConversationModel) -> Self? {
        let saved = model.recordedAgents.flatMap { decode($0).first { $0.id == id } }
            ?? model.historyForDisplay.reversed().lazy.compactMap { message in
                inWork(message["work"]).first { $0.id == id }
            }.first
        guard let live = inRun(model.snapshot).first(where: { $0.id == id }) else { return saved }
        return saved?.updating(with: live) ?? live
    }

    @MainActor static func current(_ selected: Self, in model: ConversationModel) -> Self {
        guard let recent = find(selected.id, in: model) else { return selected }
        return Self(entry: recent.entry, ordinal: selected.ordinal)
    }

    static func countLabel(_ count: Int, _ language: NaroLanguage) -> String {
        language("\(count) 个智能体", "\(count) \(count == 1 ? "agent" : "agents")", "\(count) 件のエージェント")
    }

    static let icon = "point.3.connected.trianglepath.dotted"
}

struct ConversationAgentActivity {
    let action: String
    let agents: [ConversationAgent]

    func title(_ language: NaroLanguage) -> String {
        let count = agents.count
        let english = ConversationAgent.countLabel(count, .english)
        return switch action {
        case "spawn": language("已创建 \(count) 个智能体", "Spawned \(english)", "\(count) 件のエージェントを起動")
        case "message": language("已向 \(count) 个智能体发送消息", "Messaged \(english)", "\(count) 件のエージェントにメッセージを送信")
        case "resume": language("已恢复 \(count) 个智能体", "Resumed \(english)", "\(count) 件のエージェントを再開")
        case "wait": language("等待 \(count) 个智能体", "Waited for \(english)", "\(count) 件のエージェントを待機")
        case "close": language("已关闭 \(count) 个智能体", "Closed \(english)", "\(count) 件のエージェントを終了")
        default: ConversationAgent.countLabel(count, language)
        }
    }
}

struct ConversationAgentPanel: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    let agents: [ConversationAgent]
    let maxHeight: CGFloat
    let onDismiss: () -> Void
    let onSelect: (ConversationAgent) -> Void

    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }

    var body: some View {
        ConversationComposerPanel(maxHeight: maxHeight, onDismiss: onDismiss) {
            VStack(alignment: .leading, spacing: 2) {
                let running = agents.filter(\.isRunning)
                let other = agents.filter { !$0.isRunning }
                if !running.isEmpty {
                    group(language("进行中", "In progress", "作業中"), agents: running)
                }
                if !other.isEmpty {
                    group(running.isEmpty ? language("智能体", "Agents", "エージェント")
                          : language("其他智能体", "Other agents", "その他のエージェント"), agents: other)
                }
            }
            .padding(10)
        }
    }

    private func group(_ title: String, agents: [ConversationAgent]) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title)
                .font(.caption.weight(.semibold))
                .foregroundStyle(palette.muted)
                .accessibilityAddTraits(.isHeader)
                .padding(.horizontal, 9)
                .padding(.vertical, 5)
            ForEach(agents) { agent in
                Button { onSelect(agent) } label: {
                    HStack(spacing: 10) {
                        Image(systemName: ConversationAgent.icon)
                            .font(.system(size: 14, weight: .semibold))
                            .foregroundStyle(agent.isRunning ? palette.accent : palette.muted)
                            .frame(width: 31, height: 31)
                            .background(agent.isRunning ? palette.tint : palette.soft, in: RoundedRectangle(cornerRadius: 9))
                            .accessibilityHidden(true)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(agent.name(language)).font(.subheadline.weight(.semibold))
                                .foregroundStyle(palette.ink).lineLimit(1)
                            Text(agent.statusLabel(language)).font(.caption)
                                .foregroundStyle(palette.muted)
                        }
                        Spacer(minLength: 4)
                        ConversationAgentStatusMark(agent: agent)
                        Image(systemName: "chevron.right")
                            .font(.caption2.weight(.semibold))
                            .foregroundStyle(palette.muted)
                            .accessibilityHidden(true)
                    }
                    .padding(.horizontal, 9)
                    .padding(.vertical, 6)
                    .frame(minHeight: 46)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("conversation.agent.\(agent.id)")
            }
        }
    }
}

private struct ConversationAgentStatusMark: View {
    @Environment(\.colorScheme) private var colorScheme
    let agent: ConversationAgent

    var body: some View {
        let palette = NaroWorkspacePalette(colorScheme)
        Group {
            switch agent.status {
            case "running": ProgressView().controlSize(.small).tint(palette.accent)
            case "complete": Image(systemName: "checkmark.circle.fill").foregroundStyle(palette.online)
            case "failed": Image(systemName: "exclamationmark.circle").foregroundStyle(palette.danger)
            case "interrupted": Image(systemName: "stop.circle").foregroundStyle(palette.muted)
            default: Image(systemName: "circle.dotted").foregroundStyle(palette.muted)
            }
        }
        .font(.subheadline)
        .frame(width: 19, height: 19)
        .accessibilityHidden(true)
    }
}

struct ConversationAgentDetailSheet: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.dismiss) private var dismiss
    @State private var report: JSON?
    @State private var loading = false
    @State private var filePreview: AgentFilePreview?
    @State private var imagePreview: ConversationGallery?
    let model: ConversationModel
    let selected: ConversationAgent
    let destinationTitle: String

    private var current: ConversationAgent { ConversationAgent.current(selected, in: model) }
    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }

    private var agent: ConversationAgent {
        var fields = report?["agent"].object ?? [:]
        // The parent run updates independently of the child request.
        fields.merge(current.entry.object, uniquingKeysWith: { _, parentValue in parentValue })
        return ConversationAgent(entry: .record(fields), ordinal: current.ordinal)
    }

    private var messages: [JSON] { report?["messages"].array ?? [] }

    private var indicator: some View {
        HStack(spacing: 7) {
            ConversationAgentStatusMark(agent: agent)
            Text(agent.statusLabel(language)).accessibilityIdentifier("conversation.agentDetailStatus")
            Spacer()
            if agent.isRunning, let start = report?["started_at"].optionalDouble {
                TimelineView(.periodic(from: .now, by: 1)) { context in
                    Text(language.elapsedLabel(Int(max(0, context.date.timeIntervalSince1970 - start)), running: true))
                }
            } else if let elapsed = report?["elapsed_seconds"].optionalInt {
                Text(language.elapsedLabel(elapsed, running: true))
            }
        }
        .font(.footnote)
        .foregroundStyle(palette.muted)
    }

    var body: some View {
        let path = model.destination.provider == "codex" ? model.sessionID.map {
            "/sessions/codex/\(NaroClient.segment($0))/agents/\(NaroClient.segment(selected.id))"
        } : nil
        VStack(spacing: 0) {
            header
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    indicator
                    Divider()
                    let firstPrompt = messages.first?["role"].string == "user" ? messages.first?["text"].string : nil
                    if !agent.description.isEmpty, firstPrompt?.hasPrefix(agent.description) != true {
                        VStack(alignment: .leading, spacing: 4) {
                            Text(language("分派任务", "Assigned task", "割り当てたタスク"))
                                .font(.caption.weight(.semibold))
                                .foregroundStyle(palette.muted)
                            ChatMarkdown(text: agent.description, links: [:], onFile: { _ in })
                        }
                    }
                    ForEach(Array(messages.enumerated()), id: \.offset) { _, entry in
                        ConversationMessage(client: model.client, entry: entry, isRunning: agent.isRunning,
                            userMessageAccessibilityLabel: language("给智能体的消息", "Message to agent", "エージェントへのメッセージ"),
                            onImage: openImage, onFile: { filePreview = AgentFilePreview(path: $0) })
                    }
                    if messages.isEmpty {
                        if loading {
                            ProgressView().controlSize(.small)
                        } else {
                            Text(language("暂无对话记录", "No conversation yet", "会話履歴はまだありません"))
                                .font(.footnote).foregroundStyle(palette.muted)
                        }
                    }
                }
                .padding(.horizontal, 19)
                .padding(.bottom, 21)
                .frame(maxWidth: 760)
                .frame(maxWidth: .infinity)
            }
        }
        .foregroundStyle(palette.ink)
        .background(palette.paper)
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
        .task(id: "\(path ?? "")-\(current.status)-\(scenePhase)") {
            guard scenePhase == .active, let path else { return }
            await loadConversation(path, repeatWhileRunning: current.isRunning)
        }
        .sheet(item: $filePreview) { file in
            NavigationStack { RemoteFilePreview(client: model.client, path: file.path) }
        }
        .fullScreenCover(item: $imagePreview) { gallery in
            ConversationImageViewer(client: model.client, references: gallery.images, initialIndex: gallery.selected)
        }
    }

    private var header: some View {
        HStack(spacing: 11) {
            Image(systemName: ConversationAgent.icon)
                .font(.system(size: 18, weight: .semibold))
                .foregroundStyle(palette.accent)
                .frame(width: 40, height: 40)
                .background(palette.tint, in: RoundedRectangle(cornerRadius: 12))
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 3) {
                Text(agent.name(language))
                    .font(.headline).lineLimit(1)
                    .accessibilityAddTraits(.isHeader)
                    .accessibilityIdentifier("conversation.agentDetailTitle")
                let project = model.cwd.isEmpty ? "" : SessionInventory.folderName(model.cwd)
                let subtitle = [project, destinationTitle].filter { !$0.isEmpty }.joined(separator: " · ")
                if !subtitle.isEmpty {
                    Text(subtitle).font(.footnote).foregroundStyle(palette.muted).lineLimit(1)
                }
            }
            Spacer(minLength: 4)
            Button { dismiss() } label: {
                Image(systemName: "xmark")
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundStyle(palette.muted)
                    .frame(width: 44, height: 44)
                    .naroGlass(in: Circle(), interactive: true, fallbackFill: palette.soft, fallbackStroke: palette.line)
            }
            .buttonStyle(.plain)
            .accessibilityLabel(language("关闭", "Close", "閉じる"))
        }
        .padding(.horizontal, 19)
        .padding(.top, 19)
        .padding(.bottom, 13)
    }

    private func loadConversation(_ path: String, repeatWhileRunning: Bool) async {
        let scope = model.client.historyCacheScope
        loading = report == nil
        repeat {
            do {
                let response = try await model.client.request(path, quiet: true)
                guard !Task.isCancelled, scope == model.client.historyCacheScope else { return }
                report = response
            } catch {
                guard !Task.isCancelled else { return }
                // Saved activity remains visible on older hosts and while a trace is being created.
                if let status = (error as? NaroProblem)?.status, status == 404 || status == 405 {
                    loading = false
                    return
                }
            }
            loading = false
            guard repeatWhileRunning else { return }
            try? await Task.sleep(for: .seconds(2))
        } while !Task.isCancelled
    }

    private func openImage(_ image: ConversationImageReference) {
        var seen: Set<String> = []
        var images = messages.flatMap(ConversationImageReference.inMessage).filter { $0.canPreview && seen.insert($0.id).inserted }
        let index = images.firstIndex { $0.id == image.id } ?? images.count
        if index == images.count { images.append(image) }
        imagePreview = ConversationGallery(images: images, selected: index)
    }

    private struct AgentFilePreview: Identifiable {
        let path: String
        var id: String { path }
    }
}
