import SwiftUI

struct WorkspaceView: View {
    let client: NaroClient
    let provider: String?

    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }
    @State private var inventory: SessionInventory
    @State private var path: String
    @State private var search = ""

    init(client: NaroClient, initialPath: String? = nil, provider: String? = nil,
         inventory: SessionInventory? = nil) {
        self.client = client
        self.provider = provider
        _inventory = State(initialValue: inventory ?? SessionInventory(client: client))
        _path = State(initialValue: initialPath ?? "")
    }

    private var projects: [NaroProject] {
        guard provider == nil || provider == "codex" else { return [] }
        return inventory.projects.filter { !$0.roots.isEmpty }
    }

    private var folders: [String] {
        let roots = Set(projects.flatMap(\.roots))
        return inventory.folders.filter { !roots.contains($0) }
    }

    var body: some View {
        List {
            Section {
                TextField(
                    language("输入文件夹路径"), text: $path,
                    prompt: Text(language("输入文件夹路径")).foregroundColor(palette.placeholder)
                )
                    .foregroundStyle(palette.ink)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .font(.body.monospaced())
                let enteredPath = path.trimmingCharacters(in: .whitespacesAndNewlines)
                if !enteredPath.isEmpty {
                    NavigationLink {
                        GitWorkspaceView(client: client, cwd: enteredPath, provider: provider)
                    } label: {
                        Label("Git", systemImage: "point.3.connected.trianglepath.dotted")
                    }
                }
            } header: {
                Text(language("电脑上的文件夹路径"))
            }

            ForEach(projects.filter(matchesProject)) { project in
                Section {
                    ForEach(project.roots, id: \.self) { folder in
                        directoryRow(folder)
                    }
                } header: {
                    Text(project.name)
                }
            }

            let recent = folders.filter(matchesFolder)
            if !recent.isEmpty {
                Section {
                    ForEach(recent, id: \.self) { folder in
                        directoryRow(folder)
                    }
                } header: {
                    Text(language("最近的文件夹", "Recent Folders", "最近のフォルダー"))
                }
            }

            if inventory.loading {
                ProgressView()
            } else if projects.isEmpty && folders.isEmpty, let issue = inventory.issue(provider: "all") {
                Text(language(issue)).foregroundStyle(.secondary)
            }
        }
        .navigationTitle(language("工作目录"))
        .navigationBarTitleDisplayMode(.inline)
        .searchable(
            text: $search,
            prompt: Text(language("搜索项目和文件夹", "Search projects and folders", "プロジェクトとフォルダーを検索"))
                .foregroundColor(palette.placeholder)
        )
        .task(id: client.address) {
            if inventory.folders.isEmpty && inventory.projects.isEmpty && !inventory.loading {
                await inventory.refresh()
            }
        }
        .refreshable { await inventory.refresh(force: true) }
    }

    private func directoryRow(_ folder: String) -> some View {
        NavigationLink {
            GitWorkspaceView(client: client, cwd: folder, provider: provider)
        } label: {
            directoryLabel(folder)
        }
    }

    private func directoryLabel(_ folder: String) -> some View {
        Label {
            VStack(alignment: .leading, spacing: 4) {
                Text(SessionInventory.folderName(folder))
                Text(folder)
                    .font(.caption.monospaced())
                    .foregroundStyle(.secondary)
                    .lineLimit(2)
            }
        } icon: {
            Image(systemName: "folder").foregroundStyle(Color.accentColor)
        }
    }

    private func matchesFolder(_ folder: String) -> Bool {
        search.isEmpty || folder.localizedStandardContains(search)
    }

    private func matchesProject(_ project: NaroProject) -> Bool {
        search.isEmpty || project.name.localizedStandardContains(search)
            || project.roots.contains(where: matchesFolder)
    }
}
