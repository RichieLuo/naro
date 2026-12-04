import SwiftUI

struct SessionDestinationPicker: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }
    @Environment(\.dismiss) private var dismiss

    let inventory: SessionInventory
    let onChoose: (SessionDestination) -> Void

    @State private var working: SessionDestination
    @State private var custom = false

    init(inventory: SessionInventory, selection: SessionDestination, onChoose: @escaping (SessionDestination) -> Void) {
        self.inventory = inventory
        self.onChoose = onChoose
        _working = State(initialValue: selection)
    }

    var body: some View {
        NavigationStack {
            Form {
                Section(language("引擎")) {
                    ForEach(SessionInventory.providers, id: \.self) { provider in
                        Button {
                            working.provider = provider
                        } label: {
                            option(SessionInventory.providerName(provider), icon: providerIcon(provider),
                                   selected: working.provider == provider)
                        }
                        .accessibilityIdentifier("destination.engine." + provider)
                    }
                }

                Section(language("项目或文件夹", "Project or folder", "プロジェクトまたはフォルダ")) {
                    NavigationLink {
                        SessionLocationPicker(inventory: inventory, working: $working, custom: $custom)
                    } label: {
                        Label {
                            Text(destinationLabel).foregroundStyle(Color.primary)
                        } icon: {
                            Image(systemName: "folder").foregroundStyle(Color.secondary)
                        }
                        .lineLimit(2)
                    }
                    .accessibilityIdentifier("destination.location")
                    if let project = matchingProject, project.roots.count > 1 {
                        Picker(language("项目目录", "Project folder", "プロジェクトフォルダ"), selection: $working.cwd) {
                            ForEach(project.roots, id: \.self) { path in
                                Text(path).tag(path)
                            }
                        }
                        .tint(Color.secondary)
                        .accessibilityIdentifier("destination.root")
                    }
                    if custom {
                        TextField(
                            language("电脑上的文件夹路径"), text: $working.cwd,
                            prompt: Text(language("电脑上的文件夹路径")).foregroundColor(palette.placeholder),
                            axis: .vertical
                        )
                            .foregroundStyle(palette.ink)
                            .textContentType(.URL)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                            .accessibilityIdentifier("destination.path")
                    }
                }
            }
            .navigationTitle(language("新建会话"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(language("取消")) { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button(language("完成", "Done", "完了")) {
                        working.cwd = working.cwd.trimmingCharacters(in: .whitespacesAndNewlines)
                        onChoose(working)
                        dismiss()
                    }
                    .accessibilityIdentifier("destination.done")
                }
            }
            .onChange(of: inventory.projects, initial: true) { _, _ in normalizeProject() }
        }
        .tint(Color.primary)
    }

    private var matchingProject: NaroProject? {
        inventory.projects.first { $0.id == working.projectID }
    }

    private var destinationLabel: String {
        if custom { return language("输入其他路径…") }
        if let project = matchingProject { return project.name }
        if !working.cwd.isEmpty { return SessionInventory.folderName(working.cwd) }
        return language("选择项目或文件夹")
    }

    private func normalizeProject() {
        guard let project = matchingProject, !project.roots.contains(working.cwd),
              let root = project.roots.first else { return }
        working.cwd = root
    }

    private func option(_ title: String, icon: String, selected: Bool) -> some View {
        HStack {
            Label {
                Text(title).foregroundStyle(Color.primary)
            } icon: {
                Image(systemName: icon).foregroundStyle(Color.secondary)
            }
            Spacer()
            if selected {
                Image(systemName: "checkmark").foregroundStyle(Color.accentColor)
                    .fontWeight(.semibold)
            }
        }
        .frame(minHeight: 31)
        .contentShape(Rectangle())
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    private func providerIcon(_ provider: String) -> String {
        switch provider {
        case "codex": "terminal"
        case "claude": "asterisk"
        default: "sparkle"
        }
    }
}

private struct SessionLocationPicker: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }
    @Environment(\.dismiss) private var dismiss

    let inventory: SessionInventory
    @Binding var working: SessionDestination
    @Binding var custom: Bool
    @State private var query = ""

    var body: some View {
        List {
            Section {
                if matches(language("浏览电脑文件夹…")) {
                    NavigationLink {
                        RemoteDirectoryBrowserView(
                            client: inventory.client,
                            initialPath: working.cwd,
                            mode: .singleDirectory { path in
                                choose(path: path, projectID: nil)
                            }
                        )
                    } label: {
                        Label {
                            Text(language("浏览电脑文件夹…")).foregroundStyle(Color.primary)
                        } icon: {
                            Image(systemName: "folder.badge.plus").foregroundStyle(Color.accentColor)
                        }
                    }
                    .accessibilityIdentifier("destination.browse")
                }
                if matches(language("输入其他路径…")) {
                    Button {
                        working.projectID = nil
                        custom = true
                        dismiss()
                    } label: {
                        row(language("输入其他路径…"), "keyboard", selected: custom)
                    }
                    .accessibilityIdentifier("destination.custom")
                }
                if (!working.cwd.isEmpty || working.projectID != nil) && query.isEmpty {
                    Button {
                        choose(path: "", projectID: nil)
                    } label: {
                        Label {
                            Text(language("清空选择")).foregroundStyle(Color.primary)
                        } icon: {
                            Image(systemName: "xmark.circle").foregroundStyle(Color.secondary)
                        }
                    }
                }
            }
            let projects = inventory.projects.filter { !$0.roots.isEmpty }
            let projectRoots = Set(projects.flatMap(\.roots))
            let visibleProjects = projects.filter { matches($0.name) || $0.roots.contains(where: matches) }
            if !visibleProjects.isEmpty {
                Section(language("项目", "Projects", "プロジェクト")) {
                    ForEach(visibleProjects) { project in
                        Button {
                            let path = project.roots.contains(working.cwd) ? working.cwd : project.roots[0]
                            choose(path: path, projectID: project.id)
                        } label: {
                            row(project.name, "folder.fill", path: project.roots[0], selected: working.projectID == project.id)
                        }
                    }
                }
            }
            let paths = folderPaths(excluding: projectRoots)
            if !paths.isEmpty {
                Section(language("文件夹", "Folders", "フォルダ")) {
                    ForEach(paths, id: \.self) { path in
                        Button {
                            choose(path: path, projectID: nil)
                        } label: {
                            row(SessionInventory.folderName(path), "folder", path: path,
                                selected: !custom && working.projectID == nil && working.cwd == path)
                        }
                    }
                }
            }
        }
        .navigationTitle(language("选择项目或文件夹"))
        .navigationBarTitleDisplayMode(.inline)
        .searchable(
            text: $query, placement: .navigationBarDrawer(displayMode: .always),
            prompt: Text(language("搜索")).foregroundColor(palette.placeholder)
        )
    }

    private func matches(_ value: String) -> Bool {
        let term = query.trimmingCharacters(in: .whitespacesAndNewlines)
        return term.isEmpty || value.localizedCaseInsensitiveContains(term)
    }

    private func folderPaths(excluding roots: Set<String>) -> [String] {
        var paths = inventory.folders
        if !working.cwd.isEmpty && !paths.contains(working.cwd) { paths.insert(working.cwd, at: 0) }
        return paths.filter { path in
            let current = path == working.cwd && working.projectID == nil
            return (current || !roots.contains(path)) && (matches(path) || matches(SessionInventory.folderName(path)))
        }
    }

    private func choose(path: String, projectID: String?) {
        working.cwd = path
        working.projectID = projectID
        custom = false
        dismiss()
    }

    private func row(_ title: String, _ icon: String, path: String? = nil, selected: Bool) -> some View {
        HStack(spacing: 10) {
            Image(systemName: icon)
                .foregroundStyle(Color.secondary)
                .frame(width: 22)
            VStack(alignment: .leading, spacing: 3) {
                Text(title).foregroundStyle(Color.primary)
                if let path {
                    Text(path).font(.caption).foregroundStyle(Color.secondary).lineLimit(2)
                }
            }
            Spacer()
            if selected {
                Image(systemName: "checkmark").foregroundStyle(Color.accentColor)
            }
        }
        .frame(minHeight: 35)
        .contentShape(Rectangle())
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}
