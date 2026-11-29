import ImageIO
import SwiftUI
import UIKit

struct ConversationImageReference: Identifiable {
    let name: String
    var path: String? = nil
    var data: Data? = nil
    var localID: UUID? = nil
    var id: String { path ?? localID?.uuidString ?? name }
}

struct ConversationDeliveryNotice {
    let label: String
    var error: String? = nil
    var sending = false
}

struct ConversationMessage: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    @ScaledMetric(relativeTo: .body) private var proseSpacing = 7.0
    @State private var showFileChanges = true
    @State private var showMoreFiles = false
    let client: NaroClient
    let entry: JSON
    var searchTerm: String?
    var isRunning = false
    var localImages: [ConversationImageReference] = []
    var delivery: ConversationDeliveryNotice? = nil
    var onEdit: (() -> Void)? = nil
    var onImage: (ConversationImageReference) -> Void
    var onFile: (String) -> Void

    private var text: String { entry["text"].string }
    private var links: [String: String] { entry["rendered"]["file_links"].object.mapValues(\.string) }
    private var rendered: JSON { entry["rendered"] }
    private var work: JSON { entry["work"] }
    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }

    var body: some View {
        if entry["role"].string == "user" {
            userMessage
        } else {
            assistantMessage
        }
    }

    private var userMessage: some View {
        VStack(alignment: .trailing, spacing: 6) {
            let images = localImages + entry["attachments"].array.map {
                ConversationImageReference(name: $0["name"].string, path: $0["url"].optionalString)
            }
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
            let hasText = !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            if hasText || delivery != nil {
                VStack(alignment: .trailing, spacing: 6) {
                    if hasText { Text(userText).textSelection(.enabled) }
                    if let delivery { deliveryStatus(delivery) }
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
            if hasText { ConversationCopy(text: text) }
        }
        .frame(maxWidth: .infinity, alignment: .trailing)
        .padding(.leading, 26)
        .accessibilityElement(children: .contain)
        .accessibilityLabel(language("你的消息", "Your message", "あなたのメッセージ"))
    }

    private func deliveryStatus(_ notice: ConversationDeliveryNotice) -> some View {
        VStack(alignment: .trailing, spacing: 4) {
            HStack(spacing: 6) {
                if notice.sending { ProgressView().controlSize(.mini) }
                Text(language(notice.label))
                    .accessibilityIdentifier("conversation.sendStatus")
            }
            .foregroundStyle(notice.sending ? palette.muted : palette.danger)
            if let error = notice.error, !error.isEmpty {
                Text(language(error))
                    .foregroundStyle(palette.muted)
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
            }
            if let onEdit {
                Button(language("编辑消息"), action: onEdit)
                    .buttonStyle(.plain)
                    .foregroundStyle(palette.accent)
                    .padding(.vertical, 5)
            }
        }
        .font(.footnote)
        .multilineTextAlignment(.trailing)
    }

    private var userText: AttributedString {
        var value = AttributedString(text.replacingOccurrences(of: "\\s+$", with: "", options: .regularExpression))
        if let searchTerm { highlightOccurrences(searchTerm, in: &value) }
        return value
    }

    private var assistantMessage: some View {
        VStack(alignment: .leading, spacing: 11) {
            if !work["plan"].array.isEmpty { plan(work["plan"].array) }
            ForEach(Array(work["steps"].array.filter({ $0["kind"].string == "note" && !$0["text"].string.isEmpty }).enumerated()), id: \.offset) { _, note in
                ChatMarkdown(text: note["text"].string, links: links, highlight: searchTerm, onFile: onFile)
            }
            if !work["agents"].array.isEmpty { agents(work["agents"].array) }
            ForEach(Array(parts.enumerated()), id: \.offset) { _, part in
                switch part {
                case .text(let offset, let value):
                    let section = rendered["sections"].array.first { $0["offset"].int == offset }?["rendered"]
                    let html = entry["naro_streaming_text"].bool ? nil
                        : section?["html"].optionalString ?? (offset == 0 && value == text ? rendered["html"].optionalString : nil)
                    markdown(value, html: html)
                case .steps(let steps):
                    workSteps(steps)
                }
            }
            if !work["changes"].array.isEmpty {
                fileChanges(work["changes"].array)
            }
            let previews = entry["rendered"]["previews"].array.map {
                ConversationImageReference(name: $0["name"].string, path: $0["url"].optionalString)
            }
            if !previews.isEmpty {
                ConversationImageStrip(client: client, references: previews, anchor: .leading, onSelect: onImage)
            }
            if !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                ConversationCopy(text: text)
            }
        }
        .font(.body)
        .foregroundStyle(palette.ink)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private enum Part {
        case text(Int, String), steps([JSON])
    }

    private var parts: [Part] {
        let steps = work["steps"].array.filter {
            let kind = $0["kind"].string
            return ["command", "tool"].contains(kind) || (["reasoning", "thinking"].contains(kind) && !$0["text"].string.isEmpty)
        }
        var result: [Part] = []
        let characters = Array(text.unicodeScalars)
        var offset = 0
        var index = 0
        while index < steps.count {
            let end = min(max(steps[index]["text_offset"].int, offset), characters.count)
            if end > offset {
                result.append(.text(offset, String(String.UnicodeScalarView(characters[offset..<end]))))
            }
            let first = index
            index += 1
            while index < steps.count, steps[index]["text_offset"].int <= end { index += 1 }
            result.append(.steps(Array(steps[first..<index])))
            offset = end
        }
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

    private func agents(_ entries: [JSON]) -> some View {
        VStack(alignment: .leading, spacing: 7) {
            Label(language("子代理"), systemImage: "person.2")
                .font(.subheadline.weight(.semibold))
            ForEach(Array(entries.enumerated()), id: \.offset) { index, agent in
                let name = agent["name"].string
                let description = agent["description"].string
                let status = agent["status"].string
                HStack(alignment: .top) {
                    VStack(alignment: .leading, spacing: 3) {
                        Text(name.isEmpty ? (description.isEmpty ? "\(language("子代理")) \(index + 1)" : description) : name)
                            .font(.subheadline)
                        if !name.isEmpty, !description.isEmpty {
                            Text(description).font(.caption).foregroundStyle(.secondary)
                        }
                    }
                    Spacer(minLength: 6)
                    Text(language(statusName(status)))
                        .font(.caption.weight(.medium))
                        .foregroundStyle(status == "complete" ? Color.accentColor : .secondary)
                }
            }
        }
        .padding(11)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.quaternary.opacity(0.28), in: RoundedRectangle(cornerRadius: 12))
    }

    private func workSteps(_ entries: [JSON]) -> some View {
        let heading = entries.allSatisfy { ["thinking", "reasoning"].contains($0["kind"].string) } ? "思考"
            : entries.allSatisfy { $0["kind"].string == "command" } ? (isRunning ? "命令" : "运行了命令") : "工作过程"
        return DisclosureGroup {
            VStack(alignment: .leading, spacing: 0) {
                ForEach(Array(entries.enumerated()), id: \.offset) { index, step in
                    if index > 0 { palette.line.frame(height: 1) }
                    workStep(step)
                        .padding(.vertical, 6)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.leading, 12)
            .overlay(alignment: .leading) { palette.line.frame(width: 2) }
            .padding(.top, 4)
        } label: {
            Text(language(heading))
                .font(.footnote)
                .foregroundStyle(palette.muted)
        }
        .disclosureGroupStyle(TranscriptDisclosureStyle(.work))
    }

    private func workStep(_ step: JSON) -> some View {
        let kind = step["kind"].string
        let status = step["status"].string
        let label = ["thinking": "思考", "reasoning": "思考", "command": "命令", "tool": "工具"][kind] ?? "进度"
        return VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 7) {
                Text(language(label)).font(.footnote.weight(.semibold))
                if !status.isEmpty {
                    Text(language(statusName(status)))
                        .font(.caption)
                        .foregroundStyle(status == "running" ? palette.accent : status == "failed" ? palette.danger : palette.muted)
                }
                if let exit = step["exit_code"].optionalInt, exit != 0 {
                    Text("\(exit)").font(.caption.monospacedDigit()).foregroundStyle(palette.muted)
                }
            }
            .foregroundStyle(palette.muted)
            if !step["text"].string.isEmpty {
                if kind == "command" {
                    Text(step["text"].string)
                        .font(.footnote.monospaced())
                        .lineSpacing(3)
                        .textSelection(.enabled)
                } else {
                    markdown(step["text"].string, html: rendered["work_steps"][step["id"].string].optionalString)
                        .font(.footnote)
                }
            }
        }
    }

    @ViewBuilder
    private func markdown(_ text: String, html: String?) -> some View {
        if searchTerm == nil, let html, let document = FileMarkup.read(html) {
            FileMarkupBlock(node: document)
                .lineSpacing(proseSpacing)
                .textSelection(.enabled)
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
            ChatMarkdown(text: text, links: links, highlight: searchTerm, onFile: onFile)
        }
    }

    private func statusName(_ value: String) -> String {
        ["running": "进行中", "started": "已启动", "complete": "已完成",
         "failed": "未成功", "interrupted": "已中断"][value] ?? "状态待确认"
    }

    private func fileChanges(_ entries: [JSON]) -> some View {
        let added = entries.reduce(0) { $0 + $1["added"].int }
        let removed = entries.reduce(0) { $0 + $1["removed"].int }
        let remaining = entries.dropFirst(3)
        return DisclosureGroup(isExpanded: $showFileChanges) {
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

private struct ChangedFilePath: UIViewRepresentable {
    @Environment(\.fileDisclosureExpansion) private var disclosureExpansion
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
        let paragraph = NSMutableParagraphStyle()
        paragraph.lineBreakMode = .byCharWrapping
        let text = NSAttributedString(string: path, attributes: [
            .font: UIFont.systemFont(ofSize: fontSize),
            .foregroundColor: UIColor(color),
            .paragraphStyle: paragraph,
        ])
        if view.attributedText != text { view.attributedText = text }
        context.coordinator.disclosureExpansion = disclosureExpansion
    }

    func sizeThatFits(_ proposal: ProposedViewSize, uiView: UITextView, context: Context) -> CGSize? {
        guard let width = proposal.width, width.isFinite else { return nil }
        guard width > 0 else { return .zero }
        let size = uiView.sizeThatFits(CGSize(width: width, height: .greatestFiniteMagnitude))
        return CGSize(width: width, height: ceil(size.height))
    }

    final class Coordinator: NSObject, UIGestureRecognizerDelegate {
        var disclosureExpansion: Binding<Bool>?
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

private struct TranscriptDisclosureStyle: DisclosureGroupStyle {
    enum Kind: Equatable { case work, filesHeader, fileRow }

    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let kind: Kind

    init(_ kind: Kind) { self.kind = kind }

    func makeBody(configuration: Configuration) -> some View {
        let palette = NaroWorkspacePalette(colorScheme)
        let work = kind == .work
        let expansion = configuration.$isExpanded.animation(reduceMotion ? nil : .easeInOut(duration: 0.16))
        return VStack(alignment: .leading, spacing: 0) {
            Button {
                expansion.wrappedValue.toggle()
            } label: {
                HStack(spacing: work ? 6 : 8) {
                    Image(systemName: work ? "arrowtriangle.right.fill" : "chevron.right")
                        .font(.system(size: 8, weight: .semibold))
                        .frame(width: 8)
                        .rotationEffect(.degrees(configuration.isExpanded ? 90 : 0))
                        .foregroundStyle(!work && configuration.isExpanded ? palette.accent : palette.muted)
                        .accessibilityHidden(true)
                    configuration.label
                        .environment(\.fileDisclosureExpansion, kind == .fileRow ? expansion : nil)
                }
                .padding(.horizontal, work ? 0 : 11)
                .padding(.vertical, 5)
                .frame(minHeight: work ? 30 : 44)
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

private struct ConversationCopy: View {
    @Environment(\.naroLanguage) private var language
    let text: String
    @State private var copied = false

    var body: some View {
        Button {
            UIPasteboard.general.string = text
            copied = true
        } label: {
            Image(systemName: copied ? "checkmark" : "document.on.document")
                .font(.caption.weight(.medium))
                .frame(width: 38, height: 32)
                .contentShape(Rectangle())
                .foregroundStyle(.secondary)
        }
        .buttonStyle(.plain)
        .accessibilityLabel(language(copied ? "已复制" : "复制"))
        .onChange(of: text) { _, _ in copied = false }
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
                    if let path = reference.path, path.hasPrefix("/api/") {
                        Button { onSelect(reference) } label: {
                            ConversationThumbnail(client: client, path: path, name: reference.name)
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
        .defaultScrollAnchor(anchor)
    }
}

private struct ConversationThumbnail: View {
    let client: NaroClient
    let path: String
    let name: String
    @State private var image: UIImage?
    @State private var failed = false

    var body: some View {
        Group {
            if let image {
                Image(uiImage: image).resizable().scaledToFill()
            } else if failed {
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
        .task(id: path) {
            image = nil
            failed = false
            do {
                let (data, _) = try await client.data(path)
                try Task.checkCancellation()
                image = ConversationImageDecode.image(data, maxPixel: 256)
                failed = image == nil
            } catch {
                if !Task.isCancelled { failed = true }
            }
        }
    }
}

struct ConversationImagePreview: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.dismiss) private var dismiss
    let client: NaroClient
    let reference: ConversationImageReference

    @State private var image: UIImage?
    @State private var failure = ""
    @State private var magnification: CGFloat = 1
    @GestureState private var delta: CGFloat = 1

    var body: some View {
        NavigationStack {
            GeometryReader { size in
                ZStack {
                    Color(uiColor: .systemBackground).ignoresSafeArea()
                    if let image {
                        ScrollView([.horizontal, .vertical]) {
                            Image(uiImage: image)
                                .resizable()
                                .scaledToFit()
                                .frame(width: size.size.width * zoom, height: size.size.height * zoom)
                        }
                        .defaultScrollAnchor(.center)
                        .simultaneousGesture(MagnificationGesture()
                            .updating($delta) { value, state, _ in state = value }
                            .onEnded { value in magnification = min(4, max(1, magnification * value)) })
                        .onTapGesture(count: 2) {
                            withAnimation(.snappy) { magnification = magnification > 1 ? 1 : 2 }
                        }
                    } else if !failure.isEmpty {
                        ContentUnavailableView(language("图片不可预览", "Preview unavailable", "プレビューできません"),
                                               systemImage: "photo", description: Text(language(failure)))
                    } else {
                        ProgressView()
                    }
                }
            }
            .navigationTitle(reference.name)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button { dismiss() } label: { Image(systemName: "xmark") }
                        .accessibilityLabel(language("关闭"))
                }
                if let image {
                    ToolbarItem(placement: .primaryAction) {
                        ShareLink(item: Image(uiImage: image), preview: SharePreview(reference.name, image: Image(uiImage: image)))
                    }
                }
            }
            .task {
                do {
                    let data: Data
                    if let input = reference.data { data = input }
                    else if let path = reference.path { (data, _) = try await client.data(path) }
                    else { return }
                    try Task.checkCancellation()
                    image = ConversationImageDecode.image(data, maxPixel: 4096)
                    if image == nil { failure = reference.name }
                } catch {
                    if !Task.isCancelled { failure = error.localizedDescription }
                }
            }
        }
    }

    private var zoom: CGFloat { min(4, max(1, magnification * delta)) }
}

private enum ConversationImageDecode {
    static func image(_ data: Data, maxPixel: Int) -> UIImage? {
        guard let source = CGImageSourceCreateWithData(data as CFData, nil),
              let thumbnail = CGImageSourceCreateThumbnailAtIndex(source, 0, [
                kCGImageSourceCreateThumbnailFromImageAlways: true,
                kCGImageSourceCreateThumbnailWithTransform: true,
                kCGImageSourceThumbnailMaxPixelSize: maxPixel
              ] as CFDictionary) else { return nil }
        return UIImage(cgImage: thumbnail)
    }
}
