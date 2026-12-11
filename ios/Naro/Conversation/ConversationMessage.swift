import SwiftUI
import UIKit

struct ConversationImageReference: Identifiable, Equatable {
    let name: String
    var path: String? = nil
    var data: Data? = nil
    var localID: UUID? = nil
    var id: String { path ?? localID?.uuidString ?? name }
    var canPreview: Bool { data != nil || path?.hasPrefix("/api/") == true }

    static func inMessage(_ entry: JSON) -> [Self] {
        let images = entry["role"].string == "user"
            ? entry["attachments"].array : entry["rendered"]["previews"].array
        return images.map { Self(name: $0["name"].string, path: $0["url"].optionalString) }
    }

    init(name: String, path: String? = nil, data: Data? = nil, localID: UUID? = nil) {
        self.name = name
        self.path = path
        self.data = data
        self.localID = localID
    }

    init(_ image: ConversationImage) {
        self.init(name: image.name, data: image.data, localID: image.id)
    }
}

struct ConversationDeliveryNotice: Equatable {
    enum Activity: Equatable { case sending, steering }

    let label: String
    var error: String? = nil
    var activity: Activity? = nil
}

struct ConversationTurnModel: Equatable {
    let provider: String
    let model: String?

    init(_ provider: String, _ model: String?, fallback: String? = nil) {
        self.provider = provider
        func concreteModel(_ value: String?) -> String? {
            let model = value?.trimmingCharacters(in: .whitespacesAndNewlines)
            return model.flatMap { $0.isEmpty || $0.lowercased() == "default" ? nil : $0 }
        }
        self.model = concreteModel(model) ?? concreteModel(fallback)
    }

    func change(from previous: Self?) -> ConversationModelChange? {
        guard let previous else { return nil }
        guard let model, let from = previous.model, from != model else { return nil }
        return .init(fromProvider: previous.provider, from: from, toProvider: provider, to: model)
    }

    func record(after previous: inout Self?) -> ConversationModelChange? {
        let change = change(from: previous)
        if model != nil || previous?.provider != provider { previous = self }
        return change
    }
}

struct ConversationModelChange: View, Equatable {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    @Environment(ModelCatalogCache.self) private var catalogs
    let fromProvider: String
    let from: String
    let toProvider: String
    let to: String

    static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.fromProvider == rhs.fromProvider && lhs.from == rhs.from
            && lhs.toProvider == rhs.toProvider && lhs.to == rhs.to
    }

    var body: some View {
        let palette = NaroWorkspacePalette(colorScheme)
        let line = Rectangle().fill(palette.line).frame(height: 1)
            .frame(minWidth: 12, maxWidth: 64)
            .accessibilityHidden(true)
        HStack(spacing: 8) {
            line
            Text(language("模型已从 {from} 切换为 {to}", [
                "from": catalogs.displayLabel(for: from, provider: fromProvider),
                "to": catalogs.displayLabel(for: to, provider: toProvider),
            ]))
                .font(.caption)
                .foregroundStyle(palette.muted)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
                .layoutPriority(1)
                .accessibilityIdentifier("conversation.modelChange")
            line
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 4)
    }
}

struct ConversationMessage: View, Equatable {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    @ScaledMetric(relativeTo: .body) private var proseSpacing = 7.0
    let client: NaroClient
    let entry: JSON
    var rowToken: Int? = nil
    var searchTerm: String?
    var isRunning = false
    var localImages: [ConversationImageReference] = []
    var delivery: ConversationDeliveryNotice? = nil
    var onEdit: (() -> Void)? = nil
    var onRetry: (() -> Void)? = nil
    var unavailableReferences: Set<String> = []
    var onReference: ((ConversationReference) -> Void)? = nil
    var findAgent: ((String) -> ConversationAgent?)? = nil
    var onAgentActivity: (([ConversationAgent]) -> Void)? = nil
    var userMessageAccessibilityLabel: String? = nil
    var showsMasterDirectives = false
    var onImage: (ConversationImageReference) -> Void
    var onFile: (String) -> Void

    static func == (lhs: Self, rhs: Self) -> Bool {
        guard lhs.client === rhs.client,
              lhs.searchTerm == rhs.searchTerm,
              lhs.isRunning == rhs.isRunning,
              lhs.localImages == rhs.localImages,
              lhs.delivery == rhs.delivery,
              lhs.unavailableReferences == rhs.unavailableReferences,
              lhs.userMessageAccessibilityLabel == rhs.userMessageAccessibilityLabel,
              lhs.showsMasterDirectives == rhs.showsMasterDirectives,
              (lhs.onEdit != nil) == (rhs.onEdit != nil),
              (lhs.onRetry != nil) == (rhs.onRetry != nil),
              (lhs.onReference != nil) == (rhs.onReference != nil),
              (lhs.onAgentActivity != nil) == (rhs.onAgentActivity != nil) else {
            return false
        }
        if let leftToken = lhs.rowToken, let rightToken = rhs.rowToken {
            return leftToken == rightToken
        }
        return lhs.entry == rhs.entry
    }

    private var text: String { entry["text"].string }
    private var links: [String: String] { entry["rendered"]["file_links"].object.mapValues(\.string) }
    private var rendered: JSON { entry["rendered"] }
    private var work: JSON { entry["work"] }
    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }

    var body: some View {
        if entry["role"].string == "user" {
            if showsMasterDirectives, let directive = SmartTeamMasterDirective.parse(text) {
                SmartTeamMasterDirectiveCard(directive: directive, searchTerm: searchTerm, onFile: onFile)
            } else if let notice = SmartTeamWakeNotice.parse(text) {
                SmartTeamWakeNoticeCard(notice: notice, searchTerm: searchTerm, onFile: onFile)
            } else {
                userMessage
            }
        } else {
            assistantMessage
        }
    }

    private var userMessage: some View {
        VStack(alignment: .trailing, spacing: 6) {
            let images = localImages + ConversationImageReference.inMessage(entry)
            if !images.isEmpty {
                ConversationImageStrip(client: client, references: images, anchor: .trailing, onSelect: onImage)
            }
            ForEach(Array(entry["local_files"].array.enumerated()), id: \.offset) { _, file in
                Label(file["name"].string, systemImage: file["directory"].bool ? "folder" : "doc")
                    .font(.footnote)
                    .lineLimit(2)
                    .padding(.horizontal, 9)
                    .padding(.vertical, 6)
                    .background(.quaternary, in: Capsule())
                    .textSelection(.enabled)
            }
            if let onReference {
                ForEach(entry["conversation_references"].array.compactMap(ConversationReference.init)) { reference in
                    ConversationReferenceLink(reference: reference, unavailable: unavailableReferences.contains(reference.id)) {
                        onReference(reference)
                    }
                }
            }
            let hasText = !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            let bubbleNotice = delivery.flatMap { $0.activity == .sending ? nil : $0 }
            if hasText || bubbleNotice != nil {
                VStack(alignment: .trailing, spacing: 6) {
                    if hasText { Text(userText).textSelection(.enabled) }
                    if let bubbleNotice { deliveryStatus(bubbleNotice) }
                }
                .padding(.horizontal, 15)
                .padding(.vertical, 11)
                .background(
                    palette.soft,
                    in: UnevenRoundedRectangle(
                        topLeadingRadius: 17, bottomLeadingRadius: 17,
                        bottomTrailingRadius: 5, topTrailingRadius: 17
                    )
                )
            }
            if hasText || delivery?.activity == .sending {
                HStack(spacing: 6) {
                    if let delivery, delivery.activity == .sending { deliveryStatus(delivery) }
                    if hasText { copyButton }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .trailing)
        .padding(.leading, 26)
        .accessibilityElement(children: .contain)
        .accessibilityLabel(userMessageAccessibilityLabel ?? language("你的消息", "Your message", "あなたのメッセージ"))
    }

    private func deliveryStatus(_ notice: ConversationDeliveryNotice) -> some View {
        VStack(alignment: .trailing, spacing: 4) {
            HStack(spacing: 6) {
                if notice.activity != nil { ProgressView().controlSize(.mini) }
                Text(language(notice.label))
                    .accessibilityIdentifier("conversation.sendStatus")
            }
            .foregroundStyle(notice.activity != nil ? palette.muted : palette.danger)
            if let error = notice.error, !error.isEmpty {
                Text(language(error))
                    .foregroundStyle(palette.muted)
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
            }
            if onRetry != nil || onEdit != nil {
                HStack(spacing: 12) {
                    if let onRetry {
                        Button(language("重试"), action: onRetry)
                            .buttonStyle(.plain)
                            .foregroundStyle(palette.accent)
                            .padding(.vertical, 5)
                            .accessibilityIdentifier("conversation.retryMessage")
                    }
                    if let onEdit {
                        Button(language("编辑消息"), action: onEdit)
                            .buttonStyle(.plain)
                            .foregroundStyle(palette.accent)
                            .padding(.vertical, 5)
                    }
                }
            }
        }
        .font(.footnote)
        .multilineTextAlignment(.trailing)
    }

    private var userText: AttributedString {
        var end = text.endIndex
        while end > text.startIndex {
            let before = text.index(before: end)
            if text[before].isWhitespace {
                end = before
            } else {
                break
            }
        }
        var value = AttributedString(String(text[..<end]))
        if let searchTerm { highlightOccurrences(searchTerm, in: &value) }
        return value
    }

    private var assistantMessage: some View {
        let activitySplitsText = work["agent_activity"].array.contains { $0["text_offset"].int > 0 }
        return VStack(alignment: .leading, spacing: 11) {
            if !work["plan"].array.isEmpty { plan(work["plan"].array) }
            ForEach(Array(work["steps"].array.filter({ $0["kind"].string == "note" && !$0["text"].string.isEmpty }).enumerated()), id: \.offset) { _, note in
                ChatMarkdown(text: note["text"].string, links: links, highlight: searchTerm, onFile: onFile)
                    .equatable()
            }
            ForEach(parts) { part in
                switch part {
                case .text(let offset, let value):
                    let section = rendered["sections"].array.first { $0["offset"].int == offset }?["rendered"]
                    // Structural snapshots carry HTML, while text deltas do not. Keep the
                    // active reply on one renderer instead of replacing its entire view tree.
                    let html = isRunning || entry["naro_streaming_text"].bool || (activitySplitsText && value != text) ? nil
                        : section?["html"].optionalString ?? (offset == 0 && value == text ? rendered["html"].optionalString : nil)
                    replyMarkdown(value, html: html, offset: offset)
                case .steps(let steps):
                    workSteps(steps)
                case .agentActivity(_, let activity):
                    agentActivity(activity)
                }
            }
            if !work["changes"].array.isEmpty {
                ConversationFileChangesView(entries: work["changes"].array)
                    .equatable()
            }
            let previews = ConversationImageReference.inMessage(entry)
            if !previews.isEmpty {
                ConversationImageStrip(client: client, references: previews, anchor: .leading, onSelect: onImage)
            }
            if !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                copyButton
            }
        }
        .font(.body)
        .foregroundStyle(palette.ink)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var copyButton: some View {
        ConversationCopy(text: text) { image in
            image.font(.caption.weight(.medium))
                .frame(width: 44, height: 38)
                .contentShape(Rectangle())
                .foregroundStyle(.secondary)
        }
        .accessibilityIdentifier("conversation.messageCopy")
    }

    private enum Part: Identifiable {
        case text(Int, String), steps([JSON]), agentActivity(String, ConversationAgentActivity)

        var id: String {
            switch self {
            case .text(let offset, _): "text:\(offset)"
            case .steps(let entries): "steps:\(entries.first?["id"].string ?? "")"
            case .agentActivity(let id, _): "agents:\(id)"
            }
        }
    }

    private var parts: [Part] {
        let agents = ConversationAgent.inWork(work)
        let steps = work["steps"].array
        var events: [(offset: Int, position: Int, content: Part)] = steps.enumerated().compactMap { index, step in
            let kind = step["kind"].string
            let show = ["command", "tool"].contains(kind) || (["reasoning", "thinking"].contains(kind) && !step["text"].string.isEmpty)
            return show ? (step["text_offset"].int, index * 2 + 1, .steps([step])) : nil
        }
        var listedAgents: Set<String> = []
        for entry in work["agent_activity"].array {
            var seen: Set<String> = []
            let ids = entry["agent_ids"].array.map(\.string).filter { !$0.isEmpty && seen.insert($0).inserted }
            let selected = ids.enumerated().map { index, id in
                agents.first { $0.id == id } ?? findAgent?(id)
                    ?? ConversationAgent(entry: ["id": .text(id)], ordinal: index + 1)
            }
            guard !selected.isEmpty else { continue }
            listedAgents.formUnion(ids)
            let position = min(max(0, entry["step_index"].optionalInt ?? steps.count), steps.count) * 2
            let id = entry["id"].optionalString ?? "\(entry["text_offset"].int):\(position):\(entry["action"].string):\(ids.joined(separator: ","))"
            events.append((entry["text_offset"].int, position, .agentActivity(id, .init(action: entry["action"].string, agents: selected))))
        }
        let unlisted = agents.filter { !listedAgents.contains($0.id) }
        if !unlisted.isEmpty {
            events.append((0, 0, .agentActivity("unlisted", .init(action: "", agents: unlisted))))
        }
        if events.isEmpty {
            return text.isEmpty ? [] : [.text(0, text)]
        }
        events.sort { ($0.offset, $0.position) < ($1.offset, $1.position) }
        var result: [Part] = []
        let characters = Array(text.unicodeScalars)
        var offset = 0
        var pendingSteps: [JSON] = []
        for event in events {
            let end = min(max(event.offset, offset), characters.count)
            if end > offset {
                if !pendingSteps.isEmpty {
                    result.append(.steps(pendingSteps))
                    pendingSteps.removeAll(keepingCapacity: true)
                }
                result.append(.text(offset, String(String.UnicodeScalarView(characters[offset..<end]))))
            }
            switch event.content {
            case .steps(let entries): pendingSteps.append(contentsOf: entries)
            case .agentActivity(_, let activity):
                if !pendingSteps.isEmpty {
                    result.append(.steps(pendingSteps))
                    pendingSteps.removeAll(keepingCapacity: true)
                }
                if case .agentActivity(let id, let previous) = result.last, previous.action == activity.action {
                    var seen = Set(previous.agents.map(\.id))
                    let agents = previous.agents + activity.agents.filter { seen.insert($0.id).inserted }
                    result[result.count - 1] = .agentActivity(id, .init(action: activity.action, agents: agents))
                } else {
                    result.append(event.content)
                }
            case .text: break
            }
            offset = end
        }
        if !pendingSteps.isEmpty { result.append(.steps(pendingSteps)) }
        if offset < characters.count {
            result.append(.text(offset, String(String.UnicodeScalarView(characters[offset...]))))
        }
        return result
    }

    private func plan(_ entries: [JSON]) -> some View {
        DisclosureGroup {
            VStack(alignment: .leading, spacing: 7) {
                ForEach(Array(entries.enumerated()), id: \.offset) { _, step in
                    let status = step["status"].string
                    let label = ["pending": "待办", "inProgress": "进行中", "completed": "已完成"][status] ?? status
                    Label {
                        Text(step["step"].string).textSelection(.enabled)
                    } icon: {
                        Image(systemName: status == "completed" ? "checkmark.circle.fill" : status == "inProgress" ? "circle.lefthalf.filled" : "circle")
                            .foregroundStyle(status == "completed" ? Color.accentColor : .secondary)
                            .accessibilityLabel(language(label))
                    }
                }
            }
            .padding(.top, 7)
        } label: {
            Label(language("计划"), systemImage: "list.bullet.clipboard")
                .font(.subheadline.weight(.semibold))
        }
        .padding(10)
        .background(.quaternary.opacity(0.28), in: RoundedRectangle(cornerRadius: 12))
    }

    @ViewBuilder
    private func agentActivity(_ activity: ConversationAgentActivity) -> some View {
        if let onAgentActivity {
            Button { onAgentActivity(activity.agents) } label: {
                HStack(spacing: 7) {
                    agentActivityLabel(activity)
                    Image(systemName: "chevron.right")
                        .font(.caption2.weight(.semibold))
                        .accessibilityHidden(true)
                }
                .frame(minHeight: 28)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .foregroundStyle(palette.muted)
            .accessibilityIdentifier("conversation.agentActivity.\(activity.action)")
        } else {
            agentActivityLabel(activity)
        }
    }

    private func agentActivityLabel(_ activity: ConversationAgentActivity) -> some View {
        Label {
            Text(activity.title(language)).lineLimit(1)
        } icon: {
            Image(systemName: ConversationAgent.icon).foregroundStyle(palette.accent)
        }
        .font(.subheadline)
        .foregroundStyle(palette.muted)
    }

    private func isEditStep(_ step: JSON) -> Bool {
        step["kind"].string == "tool" && step["text"].string.hasPrefix("已编辑")
    }

    private func workSteps(_ entries: [JSON]) -> some View {
        let onlyCommands = entries.allSatisfy { $0["kind"].string == "command" }
        let runningKind = entries.last { $0["status"].string == "running" }?["kind"].string
        let heading = switch runningKind {
        case "command": "正在运行命令"
        case "tool": "正在使用工具"
        case "reasoning", "thinking": "正在思考"
        case _ where entries.contains(where: isEditStep) && entries.contains(where: { $0["kind"].string == "command" }): "编辑了文件运行了命令"
        case _ where entries.contains(where: isEditStep) && entries.allSatisfy({ $0["kind"].string == "tool" }): "编辑了文件"
        case _ where onlyCommands: "运行了命令"
        case _ where entries.allSatisfy({ ["thinking", "reasoning"].contains($0["kind"].string) }): "思考"
        default: "工作过程"
        }
        return WorkStepsPanel(heading: language(heading), count: entries.count, running: runningKind != nil,
                              followsThinking: runningKind == "reasoning" || runningKind == "thinking") {
            VStack(alignment: .leading, spacing: 6) {
                ForEach(Array(entries.enumerated()), id: \.offset) { _, step in
                    workStep(step)
                }
            }
            .padding(.vertical, 6)
            .padding(.leading, 4)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private func workStep(_ step: JSON) -> some View {
        let kind = step["kind"].string
        let status = step["status"].string
        let thinking = kind == "thinking" || kind == "reasoning"
        let text = step["text"].string
        let tint: Color = status == "failed" ? palette.danger : status == "interrupted" ? palette.warning : palette.muted
        return Group {
            if text.isEmpty {
                EmptyView()
            } else if thinking {
                markdown(text, html: rendered["work_steps"][step["id"].string].optionalString)
                    .font(.footnote)
            } else {
                WorkCommandRow(
                    text: text,
                    edit: isEditStep(step),
                    tint: tint,
                    title: isEditStep(step) ? language("文件") : "Shell",
                    status: status.isEmpty ? "" : language(statusName(status)) + (step["exit_code"].optionalInt.map { $0 != 0 ? " · \($0)" : "" } ?? ""),
                    statusTint: status == "running" ? palette.accent : tint,
                    palette: palette
                )
            }
        }
    }

    @ViewBuilder
    private func replyMarkdown(_ text: String, html: String?, offset: Int) -> some View {
        let parts = ConversationMarkupPart.split(text, offset: offset, references: rendered["references"].array)
        if parts.count == 1, let part = parts.first, case .markdown(let content) = part.content {
            markdown(content, html: html)
        } else {
            ForEach(parts) { part in
                switch part.content {
                case .markdown(let content):
                    markdown(content, html: nil)
                case .visualization(let path, let title):
                    ConversationVisualization(client: client, path: path, title: title, onFile: onFile)
                }
            }
        }
    }

    @ViewBuilder
    private func markdown(_ text: String, html: String?) -> some View {
        if searchTerm == nil, let html, let document = FileMarkup.render(html) {
            FileMarkupBlock(rendered: document)
                .equatable()
                .lineSpacing(proseSpacing)
                .environment(\.openURL, OpenURLAction { url in
                    if url.scheme == "naro-preview" {
                        switch url.host {
                        case "file":
                            onFile(url.path)
                            return .handled
                        case "image":
                            let previews = rendered["previews"].array
                            let name = previews.first { $0["url"].string == url.path }?["name"].string
                            onImage(ConversationImageReference(name: name ?? language("图片", "Image", "画像"), path: url.path))
                            return .handled
                        default:
                            return .discarded
                        }
                    }
                    return .systemAction
                })
        } else {
            ChatMarkdown(text: text, links: links, highlight: searchTerm,
                         isStreaming: isRunning || entry["naro_streaming_text"].bool, onFile: onFile)
                .equatable()
        }
    }

    private func statusName(_ value: String) -> String {
        ["running": "进行中", "started": "已启动", "complete": "已完成",
         "failed": "未成功", "interrupted": "已中断"][value] ?? "状态待确认"
    }
}

private struct ConversationFileChangesView: View, Equatable {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    @State private var showFileChanges = true
    @State private var showMoreFiles = false
    let entries: [JSON]

    static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.entries == rhs.entries
    }

    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }

    var body: some View {
        let added = entries.reduce(0) { $0 + $1["added"].int }
        let removed = entries.reduce(0) { $0 + $1["removed"].int }
        let remaining = entries.dropFirst(3)
        DisclosureGroup(isExpanded: $showFileChanges) {
            VStack(spacing: 0) {
                changedFileRows(entries.prefix(3))
                if !remaining.isEmpty {
                    palette.line.frame(height: 1)
                    DisclosureGroup(isExpanded: $showMoreFiles) {
                        VStack(spacing: 0) { changedFileRows(remaining) }
                    } label: {
                        Text(language(showMoreFiles ? "收起另外 {count} 个文件" : "查看另外 {count} 个文件",
                                      ["count": String(remaining.count)]))
                            .font(.footnote)
                            .foregroundStyle(palette.muted)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .disclosureGroupStyle(TranscriptDisclosureStyle(.fileRow))
                }
            }
        } label: {
            HStack(spacing: 6) {
                Text(language("已更改 {count} 个文件", ["count": String(entries.count)]))
                Spacer(minLength: 4)
                lineCounts(added: added, removed: removed)
            }
            .font(.footnote.weight(.semibold))
        }
        .disclosureGroupStyle(TranscriptDisclosureStyle(.filesHeader))
        .background(palette.canvas)
        .clipShape(.rect(cornerRadius: 12))
        .overlay { RoundedRectangle(cornerRadius: 12).strokeBorder(palette.line) }
    }

    private func changedFileRows(_ entries: ArraySlice<JSON>) -> some View {
        ForEach(Array(entries.enumerated()), id: \.offset) { _, file in
            palette.line.frame(height: 1)
            if file["diff"].string.isEmpty {
                fileLabel(file)
                    .padding(.leading, 26)
                    .padding(.trailing, 11)
                    .padding(.vertical, 5)
                    .frame(minHeight: 44)
            } else {
                DisclosureGroup {
                    palette.line.frame(height: 1)
                    ChatDiff(file: file)
                        .background(palette.paper)
                } label: {
                    fileLabel(file)
                }
                .disclosureGroupStyle(TranscriptDisclosureStyle(.fileRow))
            }
        }
    }

    private func fileLabel(_ file: JSON) -> some View {
        let path = file["path"].string
        return HStack(spacing: 7) {
            ChangedFilePath(path: path, color: palette.ink)
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityRepresentation { Text(verbatim: path) }
            lineCounts(added: file["added"].int, removed: file["removed"].int)
        }
    }

    private func lineCounts(added: Int, removed: Int) -> some View {
        HStack(spacing: 6) {
            Text("+\(added)").foregroundStyle(palette.online)
            Text("−\(removed)").foregroundStyle(palette.danger)
        }
        .font(.footnote.monospacedDigit())
        .fixedSize()
    }
}

struct ConversationReferenceLink: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    let reference: ConversationReference
    let unavailable: Bool
    let open: () -> Void

    var body: some View {
        let palette = NaroWorkspacePalette(colorScheme)
        Button(action: open) {
            HStack(spacing: 12) {
                Image(systemName: "bubble.left.and.bubble.right")
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 3) {
                    Text(reference.title).lineLimit(1).foregroundStyle(palette.ink)
                    Text(unavailable ? language(ConversationReference.unavailable) : reference.deviceName ?? language("引用会话"))
                        .font(.caption2).foregroundStyle(palette.muted).lineLimit(1)
                }
                Spacer(minLength: 0)
                Image(systemName: unavailable ? "link" : "arrow.up.right")
                    .accessibilityHidden(true)
            }
            .font(.footnote)
            .padding(.horizontal, 12)
            .frame(minHeight: 52)
            .frame(maxWidth: 310)
            .background(palette.soft, in: RoundedRectangle(cornerRadius: 12))
        }
        .buttonStyle(.plain)
        .foregroundStyle(unavailable ? palette.muted : palette.accent)
        .disabled(unavailable)
        .accessibilityLabel(language("打开引用的会话 {name}", ["name": reference.title]))
        .accessibilityHint(unavailable ? language(ConversationReference.unavailable) : "")
        .accessibilityIdentifier("conversation.reference.\(reference.id)")
    }
}

private struct ChangedFilePath: UIViewRepresentable {
    @Environment(\.fileDisclosureExpansion) private var disclosureExpansion
    @Environment(\.colorScheme) private var colorScheme
    @ScaledMetric(relativeTo: .footnote) private var fontSize = 13.0
    let path: String
    let color: Color

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeUIView(context: Context) -> UITextView {
        let view = UITextView()
        view.backgroundColor = .clear
        view.isEditable = false
        view.isSelectable = true
        view.isScrollEnabled = false
        view.textContainerInset = .zero
        view.textContainer.lineFragmentPadding = 0
        view.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)

        let tap = UITapGestureRecognizer(target: context.coordinator, action: #selector(Coordinator.tapPath))
        tap.cancelsTouchesInView = false
        tap.delegate = context.coordinator
        view.addGestureRecognizer(tap)
        return view
    }

    func updateUIView(_ view: UITextView, context: Context) {
        let signature = Coordinator.Signature(path: path, fontSize: fontSize, colorScheme: colorScheme)
        if context.coordinator.lastSignature != signature {
            let paragraph = NSMutableParagraphStyle()
            paragraph.lineBreakMode = .byCharWrapping
            view.attributedText = NSAttributedString(string: path, attributes: [
                .font: UIFont.systemFont(ofSize: fontSize),
                .foregroundColor: UIColor(color),
                .paragraphStyle: paragraph,
            ])
            context.coordinator.lastSignature = signature
        }
        context.coordinator.disclosureExpansion = disclosureExpansion
    }

    func sizeThatFits(_ proposal: ProposedViewSize, uiView: UITextView, context: Context) -> CGSize? {
        guard let width = proposal.width, width.isFinite else { return nil }
        guard width > 0 else { return .zero }
        let size = uiView.sizeThatFits(CGSize(width: width, height: .greatestFiniteMagnitude))
        return CGSize(width: width, height: ceil(size.height))
    }

    final class Coordinator: NSObject, UIGestureRecognizerDelegate {
        struct Signature: Equatable {
            let path: String
            let fontSize: CGFloat
            let colorScheme: ColorScheme
        }

        var disclosureExpansion: Binding<Bool>?
        var lastSignature: Signature?
        private var touchStart: TimeInterval = 0

        @objc func tapPath() {
            // The text view also handles long presses for selection.
            guard ProcessInfo.processInfo.systemUptime - touchStart < 0.5 else { return }
            disclosureExpansion?.wrappedValue.toggle()
        }

        func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
            guard let textView = gestureRecognizer.view as? UITextView else { return false }
            touchStart = touch.timestamp
            return disclosureExpansion != nil && textView.selectedRange.length == 0
        }

        func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer,
                               shouldRecognizeSimultaneouslyWith otherGestureRecognizer: UIGestureRecognizer) -> Bool {
            otherGestureRecognizer.view === gestureRecognizer.view
        }
    }
}

private extension EnvironmentValues {
    @Entry var fileDisclosureExpansion: Binding<Bool>? = nil
}

private struct WorkCommandRow: View {
    let text: String
    let edit: Bool
    let tint: Color
    let title: String
    let status: String
    let statusTint: Color
    let palette: NaroWorkspacePalette
    @State private var open = false

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Button {
                open.toggle()
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: edit ? "pencil" : "terminal").font(.caption).foregroundStyle(tint)
                    Text(text.split(whereSeparator: \.isNewline).first { !$0.trimmingCharacters(in: .whitespaces).isEmpty }.map(String.init) ?? "")
                        .font(.caption.monospaced())
                        .foregroundStyle(tint)
                        .lineLimit(1)
                        .truncationMode(.tail)
                    Spacer(minLength: 0)
                    Image(systemName: "chevron.down")
                        .font(.caption2.weight(.semibold))
                        .foregroundStyle(palette.muted)
                        .rotationEffect(.degrees(open ? 180 : 0))
                        .animation(.easeOut(duration: 0.15), value: open)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            if open {
                VStack(alignment: .leading, spacing: 6) {
                    Text(title).font(.caption).foregroundStyle(palette.muted)
                    Text(edit ? text : "$ " + text)
                        .font(.caption.monospaced())
                        .foregroundStyle(palette.ink)
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    if !status.isEmpty {
                        Text(status)
                            .font(.caption)
                            .foregroundStyle(statusTint)
                            .frame(maxWidth: .infinity, alignment: .trailing)
                    }
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 10)
                .background(palette.soft, in: RoundedRectangle(cornerRadius: 10))
                .overlay(RoundedRectangle(cornerRadius: 10).stroke(palette.line, lineWidth: 1))
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}
private struct WorkStepsPanel<Content: View>: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var expanded = false
    let heading: String
    let count: Int
    let running: Bool
    let followsThinking: Bool
    @ViewBuilder let content: Content

    var body: some View {
        let palette = NaroWorkspacePalette(colorScheme)
        VStack(alignment: .leading, spacing: 4) {
            Button {
                expanded.toggle()
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: "arrowtriangle.right.fill")
                        .font(.system(size: 8, weight: .semibold))
                        .rotationEffect(.degrees(expanded ? 90 : 0))
                        .animation(reduceMotion ? nil : .easeInOut(duration: 0.16), value: expanded)
                        .accessibilityHidden(true)
                    if running {
                        ProgressView().controlSize(.mini).accessibilityHidden(true)
                    }
                    Text(heading).fontWeight(.semibold)
                    if count > 1 {
                        Text(language("{count} 项", ["count": String(count)]))
                            .font(.caption)
                            .padding(.horizontal, 7)
                            .padding(.vertical, 1)
                            .background(palette.soft, in: Capsule())
                    }
                }
                .font(.footnote)
                .foregroundStyle(running ? palette.ink : palette.muted)
                .padding(.horizontal, 10)
                .padding(.vertical, 5)
                .overlay {
                    if !running {
                        Capsule().stroke(palette.line, lineWidth: 1)
                    }
                }
                .frame(minHeight: 36)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityValue(expanded
                ? language("已展开", "Expanded", "展開中")
                : language("已折叠", "Collapsed", "折りたたみ"))
            if expanded {
                WorkStepsScroll(followsThinking: followsThinking) { content }
                    .padding(.leading, 12)
                    .overlay(alignment: .leading) { palette.line.frame(width: 2) }
            }
        }
    }
}

private struct WorkStepsScroll<Content: View>: View {
    let followsThinking: Bool
    @ViewBuilder let content: Content

    var body: some View {
        if #available(iOS 18, *) {
            ModernWorkStepsScroll(followsThinking: followsThinking) { content }
        } else {
            LegacyWorkStepsScroll(followsThinking: followsThinking) { content }
        }
    }
}

@available(iOS 18, *)
private struct ModernWorkStepsScroll<Content: View>: View {
    private struct ScrollSnapshot: Equatable {
        let contentHeight: Int
        let isAtBottom: Bool
    }

    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    @State private var scrollPosition: ScrollPosition
    @State private var measuredHeight: CGFloat?
    @State private var snapshot = ScrollSnapshot(contentHeight: 0, isAtBottom: true)
    @State private var followBottom: Bool
    @State private var userScrolling = false
    let followsThinking: Bool
    @ViewBuilder let content: Content

    init(followsThinking: Bool, @ViewBuilder content: () -> Content) {
        self.followsThinking = followsThinking
        self.content = content()
        _scrollPosition = State(initialValue: ScrollPosition(edge: followsThinking ? .bottom : .top))
        _followBottom = State(initialValue: followsThinking)
    }

    var body: some View {
        let palette = NaroWorkspacePalette(colorScheme)
        ScrollView(.vertical) {
            content
                .onGeometryChange(for: CGFloat.self) { proxy in
                    ceil(proxy.size.height)
                } action: { height in
                    if measuredHeight != height {
                        measuredHeight = height
                    }
                }
        }
        .scrollPosition($scrollPosition)
        .defaultScrollAnchor(followsThinking ? .bottom : .top, for: .initialOffset)
        .defaultScrollAnchor(.top, for: .sizeChanges)
        .scrollBounceBehavior(.basedOnSize, axes: .vertical)
        .frame(height: measuredHeight.map { min(200, $0) })
        .accessibilityIdentifier("conversation.workSteps")
        .onScrollGeometryChange(for: ScrollSnapshot.self) { geometry in
            let height = Int(ceil(geometry.contentSize.height))
            let distance = geometry.contentSize.height - geometry.visibleRect.maxY
            return ScrollSnapshot(contentHeight: height, isAtBottom: distance <= 2)
        } action: { _, next in
            snapshot = next
        }
        .onScrollPhaseChange { _, phase, context in
            switch phase {
            case .tracking, .interacting:
                userScrolling = true
                followBottom = false
            case .idle:
                userScrolling = false
                let distance = context.geometry.contentSize.height - context.geometry.visibleRect.maxY
                followBottom = followsThinking && distance <= 2
            default:
                break
            }
        }
        .overlay(alignment: .bottomTrailing) {
            if followsThinking && !followBottom && !snapshot.isAtBottom {
                Button {
                    followBottom = true
                    scrollToBottom()
                } label: {
                    Image(systemName: "arrow.down")
                        .font(.system(size: 14, weight: .semibold))
                        .foregroundStyle(palette.ink)
                        .frame(width: 44, height: 44)
                        .background(palette.paper, in: Circle())
                        .overlay(Circle().strokeBorder(palette.line))
                        .contentShape(Circle())
                }
                .buttonStyle(.plain)
                .padding(.trailing, 8)
                .padding(.bottom, 6)
                .accessibilityLabel(language("回到底部"))
                .accessibilityIdentifier("conversation.workSteps.scrollToBottom")
            }
        }
        .task(id: snapshot.contentHeight) {
            await Task.yield()
            guard !Task.isCancelled, followsThinking, followBottom, !userScrolling, !snapshot.isAtBottom else { return }
            scrollToBottom()
        }
    }

    private func scrollToBottom() {
        var transaction = Transaction()
        transaction.disablesAnimations = true
        withTransaction(transaction) {
            scrollPosition.scrollTo(edge: .bottom)
        }
    }
}

private struct LegacyWorkStepsScroll<Content: View>: View {
    private struct Measurement: Equatable {
        let height: CGFloat
        let offset: CGFloat
        var visibleHeight: CGFloat { min(200, height) }
        var isAtBottom: Bool { height - visibleHeight - offset <= 1 }
    }

    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    @State private var measurement: Measurement?
    @State private var followPending = false
    let followsThinking: Bool
    @ViewBuilder let content: Content

    var body: some View {
        let palette = NaroWorkspacePalette(colorScheme)
        ScrollViewReader { reader in
            ScrollView(.vertical) {
                content
                    .id("work-steps-content")
                    .onGeometryChange(for: Measurement.self) { proxy in
                        Measurement(height: ceil(proxy.size.height), offset: -proxy.frame(in: .scrollView(axis: .vertical)).minY)
                    } action: { next in
                        let grewAtBottom = measurement.map { previous in
                            next.height > previous.height && next.offset >= previous.offset - 1
                                && (previous.isAtBottom || followPending)
                        } ?? true
                        followPending = followsThinking && !next.isAtBottom && grewAtBottom
                        measurement = next
                    }
            }
            .scrollBounceBehavior(.basedOnSize, axes: .vertical)
            .frame(height: measurement?.visibleHeight)
            .accessibilityIdentifier("conversation.workSteps")
            .overlay(alignment: .bottomTrailing) {
                if followsThinking && !followPending && measurement?.isAtBottom == false {
                    Button { scrollToBottom(reader) } label: {
                        Image(systemName: "arrow.down")
                            .font(.system(size: 14, weight: .semibold))
                            .foregroundStyle(palette.ink)
                            .frame(width: 44, height: 44)
                            .background(palette.paper, in: Circle())
                            .overlay(Circle().strokeBorder(palette.line))
                            .contentShape(Circle())
                    }
                    .buttonStyle(.plain)
                    .padding(.trailing, 8)
                    .padding(.bottom, 6)
                    .accessibilityLabel(language("回到底部"))
                    .accessibilityIdentifier("conversation.workSteps.scrollToBottom")
                }
            }
            .task(id: measurement?.height) {
                await Task.yield()
                guard !Task.isCancelled, followsThinking, followPending else { return }
                scrollToBottom(reader)
            }
        }
    }

    private func scrollToBottom(_ reader: ScrollViewProxy) {
        var transaction = Transaction()
        transaction.disablesAnimations = true
        withTransaction(transaction) { reader.scrollTo("work-steps-content", anchor: .bottom) }
    }
}

private struct TranscriptDisclosureStyle: DisclosureGroupStyle {
    enum Kind: Equatable { case filesHeader, fileRow }

    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let kind: Kind

    init(_ kind: Kind) { self.kind = kind }

    func makeBody(configuration: Configuration) -> some View {
        let palette = NaroWorkspacePalette(colorScheme)
        let expansion = configuration.$isExpanded.animation(reduceMotion ? nil : .easeInOut(duration: 0.16))
        return VStack(alignment: .leading, spacing: 0) {
            Button {
                expansion.wrappedValue.toggle()
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: "chevron.right")
                        .font(.system(size: 8, weight: .semibold))
                        .frame(width: 8)
                        .rotationEffect(.degrees(configuration.isExpanded ? 90 : 0))
                        .foregroundStyle(configuration.isExpanded ? palette.accent : palette.muted)
                        .accessibilityHidden(true)
                    configuration.label
                        .environment(\.fileDisclosureExpansion, kind == .fileRow ? expansion : nil)
                }
                .padding(.horizontal, 11)
                .padding(.vertical, 5)
                .frame(minHeight: 44)
                .background(kind == .filesHeader ? palette.soft : .clear)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityValue(configuration.isExpanded
                ? language("已展开", "Expanded", "展開中")
                : language("已折叠", "Collapsed", "折りたたみ"))
            if configuration.isExpanded { configuration.content }
        }
    }
}

private struct ChatDiff: View {
    @Environment(\.naroLanguage) private var language
    let file: JSON

    var body: some View {
        ScrollView(.horizontal) {
            Text(styled)
                .font(.caption.monospaced())
                .fixedSize()
                .padding(9)
                .textSelection(.enabled)
        }
    }

    private var styled: AttributedString {
        let text = file["diff"].string
        let lines = text.components(separatedBy: "\n")
        let hasHunks = lines.contains { $0.hasPrefix("@@") }
        var value = AttributedString()
        for (index, line) in lines.enumerated() {
            var colored = AttributedString(line)
            if line.hasPrefix("@@") || line.hasPrefix("+++ ") || line.hasPrefix("--- ") || line.hasPrefix("diff --git ") {
                colored.foregroundColor = .secondary
            } else if line.hasPrefix("+") || (!hasHunks && file["added"].int > 0 && file["removed"].int == 0) {
                colored.foregroundColor = .green
            } else if line.hasPrefix("-") || (!hasHunks && file["removed"].int > 0 && file["added"].int == 0) {
                colored.foregroundColor = .red
            }
            value.append(colored)
            if index + 1 < lines.count { value.append(AttributedString("\n")) }
        }
        if file["truncated"].bool {
            value.append(AttributedString("\n… " + language("仅显示部分变更")))
        }
        return value
    }
}

struct ConversationCopy<Label: View>: View {
    @Environment(\.naroLanguage) private var language
    let text: String
    @ViewBuilder let label: (Image) -> Label
    @State private var resetAt: ContinuousClock.Instant?

    var body: some View {
        Button {
            UIPasteboard.general.string = text
            resetAt = .now + .seconds(3)
        } label: {
            label(Image(systemName: resetAt == nil ? "document.on.document" : "checkmark"))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(language(resetAt == nil ? "复制" : "已复制"))
        .onChange(of: text) { _, _ in resetAt = nil }
        .task(id: resetAt) { [resetAt] in
            guard let resetAt else { return }
            try? await Task.sleep(until: resetAt, clock: .continuous)
            if !Task.isCancelled, self.resetAt == resetAt { self.resetAt = nil }
        }
    }
}

struct ConversationImageStrip: View {
    @Environment(\.naroLanguage) private var language
    let client: NaroClient
    let references: [ConversationImageReference]
    let anchor: UnitPoint
    let onSelect: (ConversationImageReference) -> Void

    var body: some View {
        ScrollView(.horizontal) {
            HStack(spacing: 7) {
                ForEach(Array(references.enumerated()), id: \.offset) { _, reference in
                    if reference.canPreview {
                        Button { onSelect(reference) } label: {
                            if let path = reference.path {
                                ConversationThumbnail(client: client, path: path, name: reference.name)
                                    .id(path)
                            } else if let data = reference.data, let image = UIImage(data: data) {
                                Image(uiImage: image)
                                    .resizable()
                                    .scaledToFill()
                                    .frame(width: 74, height: 74)
                                    .clipShape(RoundedRectangle(cornerRadius: 10))
                            }
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel(reference.name)
                    } else {
                        Label(reference.name, systemImage: "photo")
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .padding(8)
                            .background(.quaternary, in: RoundedRectangle(cornerRadius: 8))
                            .accessibilityHint(language("图片不可预览", "Preview unavailable", "プレビューできません"))
                    }
                }
            }
        }
        .scrollIndicators(.hidden)
        // Keep the transcript's sidebar swipe available when the thumbnails fit.
        .scrollBounceBehavior(.basedOnSize, axes: .horizontal)
        .defaultScrollAnchor(anchor)
    }
}

private struct ConversationThumbnail: View {
    let client: NaroClient
    let path: String
    let name: String
    @State private var loadedImage: UIImage?
    @State private var failed = false
    private let maxPixel = 256

    private var canReadImage: Bool {
        !ConversationImages.isFilePreview(path) || client.conversationImages.canReadFiles
    }

    var body: some View {
        Group {
            if canReadImage, let image = loadedImage ?? client.conversationImages.cached(path, maxPixel: maxPixel) {
                Image(uiImage: image).resizable().scaledToFill()
            } else if failed || !canReadImage {
                VStack(spacing: 4) {
                    Image(systemName: "photo")
                    Text(name).font(.caption2).lineLimit(1)
                }
                .foregroundStyle(.secondary)
                .padding(4)
            } else {
                ProgressView().controlSize(.small)
            }
        }
        .frame(width: 74, height: 74)
        .background(.quaternary)
        .clipShape(RoundedRectangle(cornerRadius: 10))
        .task(id: canReadImage) {
            guard canReadImage else {
                loadedImage = nil
                return
            }
            guard loadedImage == nil else { return }
            failed = false
            do {
                loadedImage = try await client.conversationImages.image(path, maxPixel: maxPixel) { [client, path] in
                    try await client.data(path).0
                }
            } catch {
                if !Task.isCancelled { failed = true }
            }
        }
    }
}
