import SwiftUI

struct RemoteDirectoryPickerView: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }

    let client: NaroClient
    let inventory: SessionInventory?
    let currentCwd: String
    @Binding var selected: [String]
    var maxSelection: Int = ConversationSetup.maxPaths

    @State private var query = ""

    private var selectedSet: Set<String> { Set(selected) }

    private var projects: [NaroProject] {
        (inventory?.projects ?? []).filter { !$0.roots.isEmpty }
    }

    private var filteredProjects: [NaroProject] {
        projects.filter { project in
            matches(project.name) || project.roots.contains(where: matches)
        }
    }

    private var recentFolders: [String] {
        let projectRoots = Set(projects.flatMap(\.roots))
        return (inventory?.folders ?? []).filter { folder in
            folder != currentCwd && !projectRoots.contains(folder)
                && (matches(folder) || matches(SessionInventory.folderName(folder)))
        }
    }

    var body: some View {
        List {
            Section {
                NavigationLink {
                    RemoteDirectoryBrowserView(
                        client: client,
                        initialPath: currentCwd,
                        mode: .directories(selected: $selected, maxSelection: maxSelection)
                    )
                } label: {
                    Label {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(language("浏览电脑文件夹…"))
                                .foregroundStyle(.primary)
                            if !currentCwd.isEmpty {
                                Text(language("从当前工作区或主目录浏览"))
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                        }
                    } icon: {
                        Image(systemName: "folder.badge.plus")
                            .foregroundStyle(Color.accentColor)
                    }
                }
                .accessibilityIdentifier("setup.directories.browse")
            }

            if !selected.isEmpty && query.isEmpty {
                Section {
                    ForEach(selected, id: \.self) { path in
                        HStack(spacing: 10) {
                            Image(systemName: "folder.fill")
                                .foregroundStyle(Color.accentColor)
                                .frame(width: 22)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(SessionInventory.folderName(path))
                                Text(path)
                                    .font(.caption.monospaced())
                                    .foregroundStyle(.secondary)
                                    .lineLimit(2)
                            }
                            Spacer()
                            Button {
                                remove(path)
                            } label: {
                                Image(systemName: "minus.circle.fill")
                                    .foregroundStyle(.secondary)
                            }
                            .buttonStyle(.plain)
                            .accessibilityLabel(language("移除"))
                        }
                    }
                } header: {
                    Text(language("已选目录 ({count}/{max})", [
                        "count": String(selected.count),
                        "max": String(maxSelection)
                    ]))
                }
            }

            if !filteredProjects.isEmpty {
                Section(language("已知项目")) {
                    ForEach(filteredProjects) { project in
                        ForEach(project.roots.filter { $0 != currentCwd }, id: \.self) { root in
                            toggleRow(
                                title: project.roots.count > 1 ? "\(project.name) · \(SessionInventory.folderName(root))" : project.name,
                                path: root
                            )
                        }
                    }
                }
            }

            if !recentFolders.isEmpty {
                Section(language("最近的文件夹", "Recent Folders", "最近のフォルダー")) {
                    ForEach(recentFolders, id: \.self) { folder in
                        toggleRow(title: SessionInventory.folderName(folder), path: folder)
                    }
                }
            }
        }
        .navigationTitle(language("附加目录"))
        .navigationBarTitleDisplayMode(.inline)
        .searchable(
            text: $query,
            placement: .navigationBarDrawer(displayMode: .always),
            prompt: Text(language("搜索已知项目和文件夹")).foregroundColor(palette.placeholder)
        )
    }

    private func toggleRow(title: String, path: String) -> some View {
        let isSelected = selectedSet.contains(path)
        let disabled = !isSelected && selected.count >= maxSelection
        return Button {
            toggle(path)
        } label: {
            HStack(spacing: 10) {
                Image(systemName: isSelected ? "checkmark.circle.fill" : "circle")
                    .imageScale(.large)
                    .foregroundStyle(isSelected ? Color.accentColor : .secondary)
                VStack(alignment: .leading, spacing: 2) {
                    Text(title)
                        .foregroundStyle(disabled ? .secondary : .primary)
                    Text(path)
                        .font(.caption.monospaced())
                        .foregroundStyle(.secondary)
                        .lineLimit(2)
                }
                Spacer()
            }
            .contentShape(Rectangle())
        }
        .disabled(disabled)
        .accessibilityAddTraits(isSelected ? .isSelected : [])
    }

    private func toggle(_ path: String) {
        if let index = selected.firstIndex(of: path) {
            selected.remove(at: index)
        } else if selected.count < maxSelection {
            selected.append(path)
        }
    }

    private func remove(_ path: String) {
        selected.removeAll { $0 == path }
    }

    private func matches(_ value: String) -> Bool {
        let term = query.trimmingCharacters(in: .whitespacesAndNewlines)
        return term.isEmpty || value.localizedCaseInsensitiveContains(term)
    }
}

struct RemoteFilePickerView: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }

    let client: NaroClient
    let roots: [String]
    @Binding var selected: [String]
    var maxSelection: Int = ConversationSetup.maxPaths

    @State private var query = ""
    @State private var items: [JSON] = []
    @State private var truncated = false
    @State private var loading = false
    @State private var error = ""

    private var selectedSet: Set<String> { Set(selected) }
    private var validRoots: [String] {
        var seen = Set<String>()
        return roots.map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty && seen.insert($0).inserted }
    }

    var body: some View {
        List {
            Section {
                NavigationLink {
                    RemoteDirectoryBrowserView(
                        client: client,
                        initialPath: validRoots.first ?? "",
                        mode: .files(selected: $selected, maxSelection: maxSelection)
                    )
                } label: {
                    Label {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(language("按目录浏览电脑文件…"))
                                .foregroundStyle(.primary)
                            Text(language("从电脑目录树点选任意文件"))
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                    } icon: {
                        Image(systemName: "folder")
                            .foregroundStyle(Color.accentColor)
                    }
                }
                .accessibilityIdentifier("setup.files.browse")
            }

            if !selected.isEmpty && query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                Section {
                    ForEach(selected, id: \.self) { path in
                        HStack(spacing: 10) {
                            Image(systemName: "doc.text.fill")
                                .foregroundStyle(Color.accentColor)
                                .frame(width: 22)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(SessionInventory.folderName(path))
                                Text(displaySubtitle(for: path))
                                    .font(.caption.monospaced())
                                    .foregroundStyle(.secondary)
                                    .lineLimit(2)
                            }
                            Spacer()
                            Button {
                                selected.removeAll { $0 == path }
                            } label: {
                                Image(systemName: "minus.circle.fill")
                                    .foregroundStyle(.secondary)
                            }
                            .buttonStyle(.plain)
                            .accessibilityLabel(language("移除"))
                        }
                    }
                } header: {
                    Text(language("已选文件 ({count}/{max})", [
                        "count": String(selected.count),
                        "max": String(maxSelection)
                    ]))
                }
            }

            Section {
                if validRoots.isEmpty {
                    Text(language("尚未选择工作目录，可直接按目录浏览电脑文件。"))
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                } else if loading && items.isEmpty {
                    HStack(spacing: 10) {
                        ProgressView()
                        Text(language("正在搜索电脑文件…"))
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                    }
                } else if !error.isEmpty {
                    VStack(alignment: .leading, spacing: 8) {
                        Text(language(error))
                            .font(.footnote)
                            .foregroundStyle(.red)
                        Button(language("重试")) {
                            Task { await performSearch(immediate: true) }
                        }
                    }
                } else if items.isEmpty {
                    Text(query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                         ? language("当前工作区没有可选文件。")
                         : language("没有找到匹配的文件。"))
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                } else {
                    ForEach(Array(items.enumerated()), id: \.offset) { _, item in
                        fileRow(item)
                    }
                }
            } header: {
                HStack {
                    Text(query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                         ? language("工作区文件")
                         : language("搜索结果"))
                    Spacer()
                    if loading && !items.isEmpty {
                        ProgressView().controlSize(.small)
                    }
                }
            } footer: {
                if truncated {
                    Text(language("结果较多，输入关键词可进一步筛选。"))
                }
            }
        }
        .navigationTitle(language("文件上下文"))
        .navigationBarTitleDisplayMode(.inline)
        .searchable(
            text: $query,
            placement: .navigationBarDrawer(displayMode: .always),
            prompt: Text(language("搜索工作区中的文件名或路径")).foregroundColor(palette.placeholder)
        )
        .task(id: "\(validRoots.joined(separator: "\n"))|\(query)") {
            await performSearch(immediate: query.isEmpty)
        }
    }

    private func fileRow(_ item: JSON) -> some View {
        let path = item["path"].string
        let name = item["name"].string
        let relative = item["relative"].string
        let root = item["root"].string
        let size = item["size"].optionalInt ?? 0
        let tooLarge = item["too_large"].bool
        let isSelected = selectedSet.contains(path)
        let disabled = tooLarge || (!isSelected && selected.count >= maxSelection)
        let prefix = validRoots.count > 1 ? SessionInventory.folderName(root) + "/" : ""
        return Button {
            toggle(path)
        } label: {
            HStack(spacing: 10) {
                Image(systemName: isSelected ? "checkmark.circle.fill" : "circle")
                    .imageScale(.large)
                    .foregroundStyle(isSelected ? Color.accentColor : (tooLarge ? Color.secondary.opacity(0.45) : Color.secondary))
                VStack(alignment: .leading, spacing: 2) {
                    Text(name)
                        .foregroundStyle(disabled ? .secondary : .primary)
                        .lineLimit(1)
                    HStack(spacing: 6) {
                        Text(prefix + relative)
                            .font(.caption.monospaced())
                            .foregroundStyle(.secondary)
                            .lineLimit(1)
                        Spacer(minLength: 4)
                        if tooLarge {
                            Text(language("超过 1 MiB"))
                                .font(.caption2)
                                .foregroundStyle(.orange)
                        } else {
                            Text(formatBytes(size))
                                .font(.caption2)
                                .foregroundStyle(.secondary)
                        }
                    }
                }
            }
            .contentShape(Rectangle())
        }
        .disabled(disabled)
        .accessibilityAddTraits(isSelected ? .isSelected : [])
    }

    private func toggle(_ path: String) {
        if let index = selected.firstIndex(of: path) {
            selected.remove(at: index)
        } else if selected.count < maxSelection {
            selected.append(path)
        }
    }

    private func displaySubtitle(for path: String) -> String {
        for root in validRoots {
            let normalized = root.hasSuffix("/") ? root : root + "/"
            if path.hasPrefix(normalized) {
                return String(path.dropFirst(normalized.count))
            }
        }
        return path
    }

    private func performSearch(immediate: Bool) async {
        guard !validRoots.isEmpty else {
            items = []
            error = ""
            truncated = false
            return
        }
        if !immediate {
            try? await Task.sleep(for: .milliseconds(220))
            if Task.isCancelled { return }
        }
        loading = true
        error = ""
        defer { loading = false }
        do {
            let response = try await client.request("/fs/search", query: [
                "roots": validRoots.joined(separator: "\n"),
                "q": query.trimmingCharacters(in: .whitespacesAndNewlines),
                "limit": "80"
            ])
            guard !Task.isCancelled else { return }
            items = response["items"].array
            truncated = response["truncated"].bool
        } catch is CancellationError {
            return
        } catch {
            guard !Task.isCancelled else { return }
            if (error as? NaroProblem)?.remoteFileAccessDisabled == true {
                items = []
                truncated = false
            }
            self.error = error.localizedDescription
        }
    }
}

enum RemoteBrowserMode {
    case singleDirectory(onPick: (String) -> Void)
    case directories(selected: Binding<[String]>, maxSelection: Int)
    case files(selected: Binding<[String]>, maxSelection: Int)

    var onlyDirs: Bool {
        switch self {
        case .singleDirectory, .directories: true
        case .files: false
        }
    }
}

struct RemoteDirectoryBrowserView: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }
    @Environment(\.dismiss) private var dismiss

    let client: NaroClient
    let initialPath: String
    let mode: RemoteBrowserMode

    @State private var currentPath: String
    @State private var parentPath: String?
    @State private var homePath: String?
    @State private var entries: [JSON] = []
    @State private var truncated = false
    @State private var includeHidden = false
    @State private var filter = ""
    @State private var loading = false
    @State private var error: Error?

    init(client: NaroClient, initialPath: String, mode: RemoteBrowserMode) {
        self.client = client
        self.initialPath = initialPath.trimmingCharacters(in: .whitespacesAndNewlines)
        self.mode = mode
        _currentPath = State(initialValue: initialPath.trimmingCharacters(in: .whitespacesAndNewlines))
    }

    private var filteredEntries: [JSON] {
        let term = filter.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !term.isEmpty else { return entries }
        return entries.filter { $0["name"].string.localizedCaseInsensitiveContains(term) }
    }

    private var remoteFileAccessDisabled: Bool {
        (error as? NaroProblem)?.remoteFileAccessDisabled == true
    }

    var body: some View {
        List {
            Section {
                VStack(alignment: .leading, spacing: 6) {
                    Text(currentPath.isEmpty ? language("主目录") : SessionInventory.folderName(currentPath))
                        .font(.headline)
                    if !currentPath.isEmpty {
                        Text(currentPath)
                            .font(.caption.monospaced())
                            .foregroundStyle(.secondary)
                            .textSelection(.enabled)
                    }
                    HStack(spacing: 10) {
                        if let parent = parentPath, !parent.isEmpty {
                            Button {
                                navigate(to: parent)
                            } label: {
                                Label(language("上一级"), systemImage: "arrow.up")
                                    .font(.caption.weight(.medium))
                            }
                            .buttonStyle(.bordered)
                            .controlSize(.small)
                        }
                        if let home = homePath, !home.isEmpty, home != currentPath {
                            Button {
                                navigate(to: home)
                            } label: {
                                Label(language("主目录"), systemImage: "house")
                                    .font(.caption.weight(.medium))
                            }
                            .buttonStyle(.bordered)
                            .controlSize(.small)
                        }
                        if !remoteFileAccessDisabled, !initialPath.isEmpty, initialPath != currentPath {
                            Button {
                                navigate(to: initialPath)
                            } label: {
                                Label(language("工作区"), systemImage: "folder")
                                    .font(.caption.weight(.medium))
                            }
                            .buttonStyle(.bordered)
                            .controlSize(.small)
                        }
                    }
                    .padding(.top, 2)
                }
                .padding(.vertical, 2)

                if !remoteFileAccessDisabled {
                    currentDirectoryAction
                }
            }

            Section {
                if loading && entries.isEmpty {
                    HStack(spacing: 10) {
                        ProgressView()
                        Text(language("正在读取电脑目录…"))
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                    }
                } else if let error {
                    VStack(alignment: .leading, spacing: 8) {
                        Text(language(error.localizedDescription))
                            .font(.footnote)
                            .foregroundStyle(.red)
                        HStack(spacing: 12) {
                            Button(language("重试")) {
                                Task { await load() }
                            }
                            if !remoteFileAccessDisabled {
                                if let home = homePath, !home.isEmpty, home != currentPath {
                                    Button(language("回到主目录")) {
                                        navigate(to: home)
                                    }
                                } else if !currentPath.isEmpty {
                                    Button(language("回到主目录")) {
                                        navigate(to: "")
                                    }
                                }
                            }
                        }
                    }
                } else if filteredEntries.isEmpty {
                    Text(filter.isEmpty
                         ? (mode.onlyDirs ? language("此目录下没有子文件夹。") : language("空文件夹"))
                         : language("没有匹配项。"))
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                } else {
                    ForEach(Array(filteredEntries.enumerated()), id: \.offset) { _, entry in
                        entryRow(entry)
                    }
                }
            } footer: {
                if truncated {
                    Text(language("内容较多，仅显示前 500 项。"))
                }
            }
        }
        .navigationTitle(mode.onlyDirs ? language("浏览电脑文件夹") : language("浏览电脑文件"))
        .navigationBarTitleDisplayMode(.inline)
        .searchable(
            text: $filter,
            placement: .navigationBarDrawer(displayMode: .always),
            prompt: Text(language("筛选当前目录")).foregroundColor(palette.placeholder)
        )
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                Button {
                    includeHidden.toggle()
                } label: {
                    Image(systemName: includeHidden ? "eye.fill" : "eye.slash")
                }
                .accessibilityLabel(language("显示隐藏项"))
                .disabled(remoteFileAccessDisabled)
            }
        }
        .task(id: "\(currentPath)|\(includeHidden)") {
            await load()
        }
    }

    @ViewBuilder
    private var currentDirectoryAction: some View {
        switch mode {
        case .singleDirectory(let onPick):
            if !currentPath.isEmpty {
                Button {
                    onPick(currentPath)
                    dismiss()
                } label: {
                    Label(language("选择当前目录"), systemImage: "checkmark.circle.fill")
                        .fontWeight(.medium)
                }
            }
        case .directories(let selected, let maxSelection):
            if !currentPath.isEmpty {
                let isSelected = selected.wrappedValue.contains(currentPath)
                let disabled = !isSelected && selected.wrappedValue.count >= maxSelection
                Button {
                    toggleBinding(selected, path: currentPath, maxSelection: maxSelection)
                } label: {
                    Label(
                        isSelected ? language("已添加当前目录（点击移除）") : language("添加当前目录"),
                        systemImage: isSelected ? "checkmark.circle.fill" : "plus.circle.fill"
                    )
                    .fontWeight(.medium)
                }
                .disabled(disabled)
            }
        case .files:
            EmptyView()
        }
    }

    @ViewBuilder
    private func entryRow(_ entry: JSON) -> some View {
        let name = entry["name"].string
        let path = entry["path"].string
        let isDir = entry["dir"].bool
        if isDir {
            HStack(spacing: 10) {
                Button {
                    navigate(to: path)
                } label: {
                    HStack(spacing: 10) {
                        Image(systemName: "folder.fill")
                            .foregroundStyle(Color.accentColor)
                            .frame(width: 22)
                        Text(name)
                            .foregroundStyle(.primary)
                            .lineLimit(1)
                        Spacer()
                        Image(systemName: "chevron.right")
                            .font(.caption.weight(.semibold))
                            .foregroundStyle(.tertiary)
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)

                if case .directories(let selected, let maxSelection) = mode {
                    let isSelected = selected.wrappedValue.contains(path)
                    let disabled = !isSelected && selected.wrappedValue.count >= maxSelection
                    Button {
                        toggleBinding(selected, path: path, maxSelection: maxSelection)
                    } label: {
                        Image(systemName: isSelected ? "checkmark.circle.fill" : "plus.circle")
                            .imageScale(.large)
                            .foregroundStyle(isSelected ? Color.accentColor : .secondary)
                    }
                    .buttonStyle(.plain)
                    .disabled(disabled)
                    .accessibilityLabel(isSelected ? language("移除") : language("添加"))
                }
            }
        } else if case .files(let selected, let maxSelection) = mode {
            let size = entry["size"].optionalInt ?? 0
            let tooLarge = entry["too_large"].bool
            let isSelected = selected.wrappedValue.contains(path)
            let disabled = tooLarge || (!isSelected && selected.wrappedValue.count >= maxSelection)
            Button {
                toggleBinding(selected, path: path, maxSelection: maxSelection)
            } label: {
                HStack(spacing: 10) {
                    Image(systemName: isSelected ? "checkmark.circle.fill" : "doc.text")
                        .foregroundStyle(isSelected ? Color.accentColor : (tooLarge ? Color.secondary.opacity(0.45) : Color.secondary))
                        .frame(width: 22)
                    Text(name)
                        .foregroundStyle(disabled ? .secondary : .primary)
                        .lineLimit(1)
                    Spacer()
                    if tooLarge {
                        Text(language("超过 1 MiB"))
                            .font(.caption2)
                            .foregroundStyle(.orange)
                    } else {
                        Text(formatBytes(size))
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                    }
                }
                .contentShape(Rectangle())
            }
            .disabled(disabled)
            .accessibilityAddTraits(isSelected ? .isSelected : [])
        }
    }

    private func navigate(to path: String) {
        filter = ""
        currentPath = path
    }

    private func toggleBinding(_ binding: Binding<[String]>, path: String, maxSelection: Int) {
        if let index = binding.wrappedValue.firstIndex(of: path) {
            binding.wrappedValue.remove(at: index)
        } else if binding.wrappedValue.count < maxSelection {
            binding.wrappedValue.append(path)
        }
    }

    private func load() async {
        loading = true
        if !remoteFileAccessDisabled { error = nil }
        defer { loading = false }
        var query: [String: String] = [
            "only_dirs": mode.onlyDirs ? "true" : "false",
            "include_hidden": includeHidden ? "true" : "false"
        ]
        if !currentPath.isEmpty {
            query["path"] = currentPath
        }
        do {
            let response = try await client.request("/fs/list", query: query)
            guard !Task.isCancelled else { return }
            let resolved = response["path"].string
            if !resolved.isEmpty { currentPath = resolved }
            parentPath = response["parent"].optionalString
            homePath = response["home"].optionalString
            entries = response["entries"].array
            truncated = response["truncated"].bool
            error = nil
        } catch is CancellationError {
            return
        } catch {
            guard !Task.isCancelled else { return }
            if (error as? NaroProblem)?.remoteFileAccessDisabled == true {
                parentPath = nil
                homePath = nil
                entries = []
                truncated = false
            }
            self.error = error
        }
    }
}

struct RemoteAgentPickerView: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }
    @Environment(\.dismiss) private var dismiss

    let client: NaroClient
    let provider: String
    let cwd: String
    @Binding var selected: String

    @State private var agents: [JSON] = []
    @State private var loading = false
    @State private var error = ""
    @State private var customMode = false
    @State private var customText = ""

    var body: some View {
        List {
            Section {
                Button {
                    selected = ""
                    dismiss()
                } label: {
                    HStack {
                        Text(language("默认（不指定）"))
                            .foregroundStyle(.primary)
                        Spacer()
                        if selected.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                            Image(systemName: "checkmark")
                                .foregroundStyle(Color.accentColor)
                                .fontWeight(.semibold)
                        }
                    }
                }
            }

            Section(language("电脑上已配置的 Agent")) {
                if loading && agents.isEmpty {
                    HStack(spacing: 10) {
                        ProgressView()
                        Text(language("正在读取 Agent 列表…"))
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                    }
                } else if !error.isEmpty {
                    Text(language(error))
                        .font(.footnote)
                        .foregroundStyle(.red)
                } else if agents.isEmpty {
                    Text(language("未在当前工作区或全局目录中发现自定义 Agent。"))
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                } else {
                    ForEach(Array(agents.enumerated()), id: \.offset) { _, agent in
                        let name = agent["name"].string
                        let description = agent["description"].string
                        let scope = agent["scope"].string
                        let isSelected = selected == name
                        Button {
                            selected = name
                            dismiss()
                        } label: {
                            HStack(alignment: .top, spacing: 10) {
                                VStack(alignment: .leading, spacing: 3) {
                                    HStack(spacing: 6) {
                                        Text(name)
                                            .foregroundStyle(.primary)
                                        Text(scope == "project" ? language("项目") : language("全局"))
                                            .font(.caption2)
                                            .foregroundStyle(.secondary)
                                            .padding(.horizontal, 6)
                                            .padding(.vertical, 2)
                                            .background(.quaternary, in: Capsule())
                                    }
                                    if !description.isEmpty {
                                        Text(description)
                                            .font(.caption)
                                            .foregroundStyle(.secondary)
                                            .lineLimit(2)
                                    }
                                }
                                Spacer()
                                if isSelected {
                                    Image(systemName: "checkmark")
                                        .foregroundStyle(Color.accentColor)
                                        .fontWeight(.semibold)
                                }
                            }
                            .contentShape(Rectangle())
                        }
                    }
                }
            }

            Section(language("手动指定")) {
                if customMode || (!selected.isEmpty && !agents.contains { $0["name"].string == selected }) {
                    TextField(
                        language("输入 CLI 中已配置的 Agent 名称"), text: $customText,
                        prompt: Text(language("输入 CLI 中已配置的 Agent 名称")).foregroundColor(palette.placeholder)
                    )
                        .foregroundStyle(palette.ink)
                        .autocorrectionDisabled()
                        .textInputAutocapitalization(.never)
                    Button(language("应用此名称")) {
                        selected = customText.trimmingCharacters(in: .whitespacesAndNewlines)
                        dismiss()
                    }
                    .disabled(customText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                } else {
                    Button(language("输入其他名称…")) {
                        customText = selected
                        customMode = true
                    }
                }
            }
        }
        .navigationTitle(language("Agent 名称"))
        .navigationBarTitleDisplayMode(.inline)
        .task(id: "\(provider)|\(cwd)") {
            customText = selected
            await load()
        }
    }

    private func load() async {
        loading = true
        error = ""
        defer { loading = false }
        var query: [String: String] = [:]
        if !cwd.isEmpty { query["cwd"] = cwd }
        do {
            let response = try await client.request("/agents/" + NaroClient.segment(provider), query: query)
            guard !Task.isCancelled else { return }
            agents = response["agents"].array
        } catch is CancellationError {
            return
        } catch {
            guard !Task.isCancelled else { return }
            self.error = error.localizedDescription
        }
    }
}

private func formatBytes(_ bytes: Int) -> String {
    if bytes < 1024 { return "\(bytes) B" }
    let kb = Double(bytes) / 1024.0
    if kb < 1024.0 { return String(format: "%.1f KB", kb) }
    return String(format: "%.1f MB", kb / 1024.0)
}
