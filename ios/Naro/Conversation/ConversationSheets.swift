import SwiftUI

struct ConversationReferencePicker: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.dismiss) private var dismiss
    let client: NaroClient
    let directory: DeviceDirectory
    let currentID: String?
    let currentProject: String?
    let attached: [ConversationReference]
    let onChoose: (ConversationReference) -> Void
    @State private var query = ""
    @State private var source: URL?
    @State private var candidates: [JSON]?
    @State private var warning: String?
    @State private var picking: ConversationReference?
    @State private var expanded: [String: Bool] = [:]
    @State private var searchExpanded: [String: Bool] = [:]

    private var address: URL { source ?? client.address }
    private var term: String { query.trimmingCharacters(in: .whitespacesAndNewlines) }

    private struct Group: Identifiable {
        let id: String
        let name: String
        let rows: [JSON]
    }

    private var groups: [Group] {
        let sameDevice = address == client.address
        let visible = (candidates ?? []).filter { item in
            let id = item["id"].string
            return !id.isEmpty && (!sameDevice || id != currentID)
                && !attached.contains { reference in
                    sameDevice ? reference.id == id :
                        reference.deviceID == address.lastPathComponent && reference.conversationID == id
                }
                && (term.isEmpty || item["title"].string.localizedCaseInsensitiveContains(term)
                    || item["project"].string.localizedCaseInsensitiveContains(term))
        }
        func key(_ item: JSON) -> String { item["project_id"].optionalString ?? item["project"].string }
        let byProject = Dictionary(grouping: visible, by: key)
        var seen: Set<String> = []
        var groups = visible.compactMap { item -> Group? in
            let id = key(item)
            guard seen.insert(id).inserted, let rows = byProject[id] else { return nil }
            return Group(id: id, name: item["project"].string, rows: rows)
        }
        if sameDevice, let index = groups.firstIndex(where: { $0.id == currentProject }), index > 0 {
            let current = groups.remove(at: index)
            groups.insert(current, at: 0)
        }
        return groups
    }

    var body: some View {
        NavigationStack {
            let devices = directory.referenceDevices(for: client)
            let groups = groups
            List {
                if devices.count > 1 {
                    ScrollView(.horizontal) {
                        HStack(spacing: 8) {
                            ForEach(devices) { device in
                                Button {
                                    if device.address != address {
                                        source = device.address
                                        candidates = nil
                                    }
                                } label: {
                                    Text(device.title(language)).lineLimit(1).font(.subheadline)
                                        .padding(.horizontal, 12).padding(.vertical, 8)
                                        .background(.tint.opacity(device.address == address ? 0.18 : 0.06),
                                                    in: RoundedRectangle(cornerRadius: 8))
                                }
                                .buttonStyle(.borderless)
                                .accessibilityAddTraits(device.address == address ? .isSelected : [])
                            }
                        }
                    }
                    .scrollIndicators(.hidden)
                    .disabled(picking != nil)
                }
                if let warning {
                    Text(language(warning)).foregroundStyle(.secondary)
                }
                if picking != nil {
                    ProgressView(language("正在添加会话引用…"))
                } else if candidates == nil && warning == nil {
                    ProgressView(language("正在加载会话…"))
                } else if groups.isEmpty && warning == nil {
                    Text(language(term.isEmpty ? "没有可引用的会话" : "没有匹配的会话")).foregroundStyle(.secondary)
                } else {
                    ForEach(groups) { group in
                        DisclosureGroup(isExpanded: Binding(
                            get: { term.isEmpty ? expanded[group.id] ?? (group.id == groups.first?.id)
                                : searchExpanded[group.id] ?? true },
                            set: { if term.isEmpty { expanded[group.id] = $0 } else { searchExpanded[group.id] = $0 } }
                        )) {
                            ForEach(group.rows.compactMap { item in ConversationReference(item).map {
                                ReferenceRow(reference: $0, provider: item["provider"].string)
                            } }) { row in
                                Button {
                                    if address == client.address { onChoose(row.reference) }
                                    else { picking = row.reference }
                                } label: {
                                    HStack(spacing: 10) {
                                        ProviderLogo(provider: row.provider, size: 20)
                                        Text(row.reference.title.isEmpty ? language("未命名会话") : row.reference.title)
                                            .foregroundStyle(.primary).lineLimit(2)
                                    }
                                }
                                .buttonStyle(.borderless)
                            }
                        } label: {
                            Text(group.name).font(.subheadline.weight(.semibold)).foregroundStyle(.primary)
                        }
                    }
                }
            }
            .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always), prompt: language("搜索会话或项目"))
            .onChange(of: query) { _, _ in searchExpanded = [:] }
            .navigationTitle(language("引用会话"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(language("关闭")) { dismiss() }
                }
            }
            .task(id: address) {
                candidates = nil
                warning = nil
                expanded = [:]
                searchExpanded = [:]
                do {
                    let (_, data) = try await directory.requestReference(from: address, "/conversation-references")
                    try Task.checkCancellation()
                    candidates = data["items"].array
                } catch {
                    if !Task.isCancelled {
                        warning = (error as? NaroProblem)?.status == 404
                            ? "电脑端版本暂不支持引用会话。" : error.localizedDescription
                    }
                }
            }
            .task(id: picking?.id) {
                guard let reference = picking else { return }
                await attach(reference, from: address)
            }
        }
    }

    private struct ReferenceRow: Identifiable {
        let reference: ConversationReference
        let provider: String
        var id: String { reference.id }
    }

    private func attach(_ reference: ConversationReference, from address: URL) async {
        warning = nil
        defer { if picking == reference { picking = nil } }
        do {
            let identity = try await client.request("/conversation-references/context")
            guard let destination = identity["device_id"].optionalString else {
                throw NaroProblem("请先连接来源设备。")
            }
            let (_, authorization) = try await directory.requestReference(
                from: address, "/conversation-references/\(NaroClient.segment(reference.id))/grant",
                body: ["destination_device_id": .text(destination)]
            )
            guard let grant = authorization["grant"].optionalString else {
                throw NaroProblem("会话引用授权已失效。")
            }
            let result = try await client.request("/conversation-references/link", body: [
                "device_id": .text(address.lastPathComponent), "grant": .text(grant),
            ])
            try Task.checkCancellation()
            guard let linked = ConversationReference(result) else { throw NaroProblem(ConversationReference.unavailable) }
            onChoose(linked)
        } catch {
            if !Task.isCancelled { warning = error.localizedDescription }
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
