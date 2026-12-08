import SwiftUI

struct ConversationReferencePicker: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.dismiss) private var dismiss
    let client: NaroClient
    let excluding: Set<String>
    let onChoose: (ConversationReference) -> Void
    @State private var query = ""
    @State private var candidates: [JSON]?
    @State private var warning: String?

    var body: some View {
        NavigationStack {
            let term = query.trimmingCharacters(in: .whitespacesAndNewlines)
            let rows = (candidates ?? []).filter { item in
                !excluding.contains(item["id"].string)
                    && (term.isEmpty || item["title"].string.localizedCaseInsensitiveContains(term)
                        || item["project"].string.localizedCaseInsensitiveContains(term))
            }
            List {
                if let warning {
                    Text(language(warning)).foregroundStyle(.secondary)
                } else if candidates == nil {
                    ProgressView(language("正在加载会话…"))
                } else if rows.isEmpty {
                    Text(language("没有可引用的会话")).foregroundStyle(.secondary)
                } else {
                    ForEach(rows.indices, id: \.self) { index in
                        let row = rows[index]
                        if let reference = ConversationReference(row) {
                            Button {
                                onChoose(reference)
                            } label: {
                                HStack(spacing: 10) {
                                    ProviderLogo(provider: row["provider"].string, size: 20)
                                    VStack(alignment: .leading, spacing: 4) {
                                        Text(reference.title).foregroundStyle(.primary).lineLimit(2)
                                        Text(row["project"].string)
                                            .font(.footnote).foregroundStyle(.secondary).lineLimit(1)
                                    }
                                }
                            }
                        }
                    }
                }
            }
            .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always), prompt: language("搜索会话或项目"))
            .navigationTitle(language("引用会话"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(language("关闭")) { dismiss() }
                }
            }
            .task {
                do {
                    candidates = try await client.request("/conversation-references")["items"].array
                } catch {
                    if !Task.isCancelled {
                        warning = (error as? NaroProblem)?.status == 404
                            ? "电脑端版本暂不支持引用会话。" : error.localizedDescription
                    }
                }
            }
        }
    }
}

struct ConversationSetupSheet: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }
    @Environment(\.dismiss) private var dismiss
    let model: ConversationModel
    let inventory: SessionInventory?
    let destination: SessionDestination
    let destinationTitle: String
    let onChooseDestination: (SessionDestination) -> Void

    private var fileSearchRoots: [String] {
        var roots: [String] = []
        if !model.cwd.isEmpty { roots.append(model.cwd) }
        roots.append(contentsOf: model.draft.setup.directoryList)
        return roots
    }

    var body: some View {
        @Bindable var model = model
        let directoriesBinding = Binding<[String]>(
            get: { model.draft.setup.directoryList },
            set: { model.draft.setup.directoryList = $0 }
        )
        let filesBinding = Binding<[String]>(
            get: { model.draft.setup.fileList },
            set: { model.draft.setup.fileList = $0 }
        )
        return NavigationStack {
            Form {
                if model.newConversation, let inventory {
                    Section(language("工作目录")) {
                        NavigationLink {
                            SessionDestinationPicker(inventory: inventory, selection: destination, onChoose: onChooseDestination)
                        } label: {
                            Label(destinationTitle.isEmpty ? language("选择项目或文件夹") : destinationTitle, systemImage: "folder")
                                .foregroundStyle(.primary)
                        }
                        .accessibilityIdentifier("setup.destination")
                    }
                }
                Section {
                    ForEach(model.draft.setup.directoryList, id: \.self) { path in
                        selectedPathRow(
                            icon: "folder.fill",
                            title: SessionInventory.folderName(path),
                            subtitle: path
                        ) {
                            var list = model.draft.setup.directoryList
                            list.removeAll { $0 == path }
                            model.draft.setup.directoryList = list
                        }
                    }
                    NavigationLink {
                        RemoteDirectoryPickerView(
                            client: model.client,
                            inventory: inventory,
                            currentCwd: model.cwd,
                            selected: directoriesBinding
                        )
                    } label: {
                        HStack {
                            Label(language("选择电脑上的目录"), systemImage: "folder.badge.plus")
                                .foregroundStyle(.primary)
                            Spacer()
                            if !model.draft.setup.directoryList.isEmpty {
                                Text("\(model.draft.setup.directoryList.count)")
                                    .font(.footnote)
                                    .foregroundStyle(.secondary)
                            }
                        }
                    }
                    .accessibilityIdentifier("setup.directories.pick")
                } header: {
                    Text(language("附加目录"))
                } footer: {
                    Text(language("让引擎可访问当前工作区之外的电脑目录。"))
                }

                Section {
                    ForEach(model.draft.setup.fileList, id: \.self) { path in
                        selectedPathRow(
                            icon: "doc.text.fill",
                            title: SessionInventory.folderName(path),
                            subtitle: relativeDisplay(for: path)
                        ) {
                            var list = model.draft.setup.fileList
                            list.removeAll { $0 == path }
                            model.draft.setup.fileList = list
                        }
                    }
                    NavigationLink {
                        RemoteFilePickerView(
                            client: model.client,
                            roots: fileSearchRoots,
                            selected: filesBinding
                        )
                    } label: {
                        HStack {
                            Label(language("选择电脑上的文件"), systemImage: "doc.badge.plus")
                                .foregroundStyle(.primary)
                            Spacer()
                            if !model.draft.setup.fileList.isEmpty {
                                Text("\(model.draft.setup.fileList.count)")
                                    .font(.footnote)
                                    .foregroundStyle(.secondary)
                            }
                        }
                    }
                    .accessibilityIdentifier("setup.files.pick")
                } header: {
                    Text(language("文件上下文"))
                } footer: {
                    Text(language("在电脑工作区中搜索或浏览文件作为上下文，单个不超过 1 MiB。"))
                }

                if model.destination.provider != "codex" {
                    Section(language("Agent 名称")) {
                        NavigationLink {
                            RemoteAgentPickerView(
                                client: model.client,
                                provider: model.destination.provider,
                                cwd: model.cwd,
                                selected: $model.draft.setup.agent
                            )
                        } label: {
                            HStack {
                                Label(language("Agent"), systemImage: "person.crop.circle")
                                    .foregroundStyle(.primary)
                                Spacer()
                                Text(model.draft.setup.agent.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                                     ? language("默认")
                                     : model.draft.setup.agent)
                                    .foregroundStyle(.secondary)
                                    .lineLimit(1)
                            }
                        }
                        .accessibilityIdentifier("setup.agent.pick")
                    }
                }
                if model.destination.provider == "claude", model.newConversation {
                    Section(language("独立 Worktree")) {
                        TextField(
                            language("可选，输入新 Worktree 名称"), text: $model.draft.setup.worktree,
                            prompt: Text(language("可选，输入新 Worktree 名称")).foregroundColor(palette.placeholder)
                        )
                            .foregroundStyle(palette.ink)
                            .autocorrectionDisabled()
                            .textInputAutocapitalization(.never)
                    }
                }
            }
            .navigationTitle(language("会话配置", "Session setup", "セッション設定"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button(language("完成", "Done", "完了")) { dismiss() }
                        .accessibilityIdentifier("setup.done")
                }
            }
        }
    }

    private func selectedPathRow(
        icon: String,
        title: String,
        subtitle: String,
        onRemove: @escaping () -> Void
    ) -> some View {
        HStack(spacing: 10) {
            Image(systemName: icon)
                .foregroundStyle(Color.accentColor)
                .frame(width: 22)
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                    .lineLimit(1)
                Text(subtitle)
                    .font(.caption.monospaced())
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
            Spacer()
            Button(action: onRemove) {
                Image(systemName: "xmark.circle.fill")
                    .foregroundStyle(.secondary)
            }
            .buttonStyle(.plain)
            .accessibilityLabel(language("移除"))
        }
    }

    private func relativeDisplay(for path: String) -> String {
        for root in fileSearchRoots {
            let normalized = root.hasSuffix("/") ? root : root + "/"
            if path.hasPrefix(normalized) {
                return String(path.dropFirst(normalized.count))
            }
        }
        return path
    }
}

struct ConversationQuestionDraft {
    var choices: [String: Set<String>] = [:]
    var customEnabled: Set<String> = []
    var customText: [String: String] = [:]
}

struct ConversationQuestionSheet: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }
    @Environment(\.dismiss) private var dismiss
    let id: String
    let request: JSON
    let submit: ([String: [String]], String) async throws -> Void
    @Binding var draft: ConversationQuestionDraft
    @State private var sending = false
    @State private var error = ""

    var body: some View {
        NavigationStack {
            Form {
                ForEach(Array(request["questions"].array.enumerated()), id: \.offset) { _, question in
                    field(question)
                }
                if !error.isEmpty {
                    Text(language(error)).font(.footnote).foregroundStyle(.red)
                }
            }
            .navigationTitle(language("回答问题"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(language("稍后回答")) { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button {
                        Task { await send() }
                    } label: {
                        if sending { ProgressView() }
                        else { Text(language("提交答案")) }
                    }
                    .disabled(sending || answers.values.contains(where: \.isEmpty))
                }
            }
        }
    }

    private func field(_ question: JSON) -> some View {
        let key = question["id"].string
        let options = question["options"].array
        let allowsMultiple = question["multiple"].bool
        return Section {
            if !question["header"].string.isEmpty, question["header"] != question["text"] {
                Text(question["text"].string)
                    .font(.subheadline)
            }
            ForEach(Array(options.enumerated()), id: \.offset) { _, option in
                let label = option["label"].string
                let selected = draft.choices[key]?.contains(label) == true
                choice(label, description: option["description"].string, multiple: allowsMultiple, selected: selected) {
                    if allowsMultiple {
                        if selected { draft.choices[key]?.remove(label) }
                        else { draft.choices[key, default: []].insert(label) }
                    } else {
                        draft.choices[key] = [label]
                        draft.customEnabled.remove(key)
                    }
                }
            }
            if question["allow_custom"].bool {
                if !options.isEmpty {
                    let selected = draft.customEnabled.contains(key)
                    choice(language("自定义答案"), description: "", multiple: allowsMultiple, selected: selected) {
                        if selected, allowsMultiple {
                            draft.customEnabled.remove(key)
                        } else {
                            draft.customEnabled.insert(key)
                            if !allowsMultiple { draft.choices[key] = [] }
                        }
                    }
                }
                if options.isEmpty || draft.customEnabled.contains(key) {
                    let binding = Binding(
                        get: { draft.customText[key] ?? "" },
                        set: { draft.customText[key] = $0 }
                    )
                    if question["secret"].bool {
                        SecureField(
                            language("输入答案"), text: binding,
                            prompt: Text(language("输入答案")).foregroundColor(palette.placeholder)
                        )
                            .foregroundStyle(palette.ink)
                    } else {
                        TextField(
                            language("输入答案"), text: binding,
                            prompt: Text(language("输入答案")).foregroundColor(palette.placeholder)
                        )
                            .foregroundStyle(palette.ink)
                    }
                }
            }
        } header: {
            Text(question["header"].string.isEmpty ? question["text"].string : question["header"].string)
        }
    }

    private func choice(_ title: String, description: String, multiple: Bool, selected: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(alignment: .top, spacing: 11) {
                Image(systemName: multiple ? (selected ? "checkmark.square.fill" : "square") : (selected ? "largecircle.fill.circle" : "circle"))
                    .imageScale(.large)
                    .foregroundStyle(selected ? Color.accentColor : .secondary)
                VStack(alignment: .leading, spacing: 4) {
                    Text(title).foregroundStyle(.primary)
                    if !description.isEmpty { Text(description).font(.footnote).foregroundStyle(.secondary) }
                }
                Spacer()
            }
            .contentShape(Rectangle())
        }
        .accessibilityAddTraits(selected ? [.isSelected] : [])
    }

    private var answers: [String: [String]] {
        var result: [String: [String]] = [:]
        for question in request["questions"].array {
            let id = question["id"].string
            let options = question["options"].array.map { $0["label"].string }
            var values = options.filter { draft.choices[id]?.contains($0) == true }
            if question["allow_custom"].bool, options.isEmpty || draft.customEnabled.contains(id) {
                let custom = draft.customText[id]?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                if custom.isEmpty {
                    result[id] = []
                    continue
                }
                if !values.contains(custom) { values.append(custom) }
            }
            result[id] = values
        }
        return result
    }

    private func send() async {
        let payload = answers
        guard !sending, !payload.values.contains(where: \.isEmpty) else { return }
        sending = true
        defer { sending = false }
        do {
            try await submit(payload, id)
            dismiss()
        } catch {
            self.error = error.localizedDescription
        }
    }
}
