import SwiftUI

struct GitWorkspaceView: View {
    let client: NaroClient
    let cwd: String
    var provider: String? = nil
    var model: String? = nil

    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }
    @State private var status: JSON?
    @State private var error: String?
    @State private var notice: String?
    @State private var operation: Operation?
    @State private var tab = Tab.changes
    @State private var message = ""
    @State private var amend = false
    @State private var newBranch = ""
    @State private var discard: Discard?

    private enum Operation: Equatable {
        case reading, mutating, generating
    }

    private enum Tab: String, CaseIterable {
        case changes = "变更"
        case branches = "分支"
        case history = "历史"
    }

    private enum FileGroup: String, CaseIterable {
        case conflicted, staged, unstaged, untracked

        var title: String {
            switch self {
            case .conflicted: "合并冲突"
            case .staged: "已暂存"
            case .unstaged: "更改"
            case .untracked: "未跟踪"
            }
        }

        var scope: String {
            self == .conflicted ? "unstaged" : rawValue
        }
    }

    private struct Discard {
        let path: String
        let untracked: Bool
    }

    private var changeCount: Int {
        FileGroup.allCases.reduce(0) { $0 + (status?[$1.rawValue].array.count ?? 0) }
    }

    private var busy: Bool { operation != nil }

    var body: some View {
        List {
            if let status, status["is_repo"].bool {
                header(status)
                feedback
                switch tab {
                case .changes:
                    changes(status)
                case .branches:
                    branches(status)
                case .history:
                    history(status)
                }
            } else {
                feedback
                if cwd.isEmpty {
                    Text(language("请先选择工作目录。"))
                } else if operation == .reading || status == nil && error == nil {
                    ProgressView(language("正在读取 Git 状态…"))
                } else if status != nil {
                    ContentUnavailableView(language("当前工作目录不是 Git 仓库。"), systemImage: "folder")
                }
            }
        }
        .navigationTitle(status?["repo_name"].optionalString ?? "Git")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            if operation == .reading || operation == .mutating {
                ToolbarItem(placement: .topBarTrailing) { ProgressView() }
            }
            ToolbarItem(placement: .topBarTrailing) {
                Menu {
                    Button {
                        Task { await refresh() }
                    } label: {
                        Label(language("刷新"), systemImage: "arrow.clockwise")
                    }
                    .disabled(busy)
                    if let status, !status["remotes"].array.isEmpty {
                        Button { perform("fetch") } label: {
                            Label(language("获取"), systemImage: "arrow.down.circle")
                        }
                        .accessibilityIdentifier("git.fetch")
                        Button { perform("pull") } label: {
                            Label(language("拉取"), systemImage: "arrow.down")
                        }
                        .accessibilityIdentifier("git.pull")
                        Button { perform("push") } label: {
                            Label(language("推送"), systemImage: "arrow.up")
                        }
                        .accessibilityIdentifier("git.push")
                    }
                } label: {
                    Image(systemName: "ellipsis.circle")
                        .accessibilityLabel(language("Git 操作", "Git Actions", "Git 操作"))
                }
                .disabled(busy)
                .accessibilityIdentifier("git.actions")
            }
        }
        .task { await refresh() }
        .refreshable { await refresh() }
        .confirmationDialog(
            language("丢弃更改"),
            isPresented: Binding(get: { discard != nil }, set: { if !$0 { discard = nil } }),
            titleVisibility: .visible,
            presenting: discard
        ) { selection in
            Button(language("确认丢弃"), role: .destructive) {
                perform("discard", fields: ["paths": .list([.text(selection.path)]), "untracked": .flag(selection.untracked)])
            }
            Button(language("取消"), role: .cancel) {}
        } message: { selection in
            Text(selection.path)
        }
    }

    @ViewBuilder
    private var feedback: some View {
        if let error {
            Label(language(error), systemImage: "exclamationmark.circle")
                .foregroundStyle(.red)
        } else if let notice, !notice.isEmpty {
            Label(language(notice), systemImage: "checkmark.circle")
                .foregroundStyle(.secondary)
        }
    }

    private func header(_ status: JSON) -> some View {
        Section {
            LabeledContent {
                Text(branchTracking(status)).monospacedDigit()
                    .foregroundStyle(.secondary)
            } label: {
                let branch = status["detached"].bool
                    ? "HEAD \(status["head_short"].string)"
                    : (status["branch"].optionalString ?? "HEAD")
                Label(branch, systemImage: "point.3.connected.trianglepath.dotted")
            }
            if let root = status["root"].optionalString {
                Text(root).font(.caption.monospaced()).foregroundStyle(.secondary).textSelection(.enabled)
            }
            Picker("Git", selection: $tab) {
                ForEach(Tab.allCases, id: \.self) { tab in
                    Text(language(tab.rawValue)).tag(tab)
                        .accessibilityIdentifier("git.tab." + String(describing: tab))
                }
            }
            .pickerStyle(.segmented)
            .accessibilityIdentifier("git.tabs")
            .listRowInsets(EdgeInsets(top: 10, leading: 14, bottom: 10, trailing: 14))
        }
    }

    @ViewBuilder
    private func changes(_ status: JSON) -> some View {
        let staged = status["staged"].array
        let hasHistory = !status["commits"].array.isEmpty
        Section {
            TextField(
                language("输入提交信息…"), text: $message,
                prompt: Text(language("输入提交信息…")).foregroundColor(palette.placeholder),
                axis: .vertical
            )
                .foregroundStyle(palette.ink)
                .lineLimit(2...7)
                .accessibilityIdentifier("git.message")
                .disabled(busy)
            Toggle(language("修正上次提交"), isOn: $amend)
                .accessibilityIdentifier("git.amend")
                .disabled(busy || !hasHistory)
            HStack {
                Button {
                    Task { await generateMessage() }
                } label: {
                    if operation == .generating {
                        ProgressView()
                    } else {
                        Label(language("AI 生成"), systemImage: "sparkles")
                    }
                }
                .buttonStyle(.borderless)
                .accessibilityIdentifier("git.generateMessage")
                .disabled(busy || changeCount == 0 && !(amend && hasHistory))
                Spacer()
                Button(language("提交")) {
                    perform("commit", fields: ["message": .text(message), "amend": .flag(amend)])
                }
                .naroGlassButton(prominent: true)
                .accessibilityIdentifier("git.commit")
                .disabled(busy || !amend && (staged.isEmpty || message.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty))
            }
        } footer: {
            if staged.isEmpty && !amend && changeCount > 0 {
                Text(language("暂存更改后再提交。"))
            }
        }

        if changeCount == 0 {
            ContentUnavailableView(language("工作区干净，没有未提交更改。"), systemImage: "checkmark.circle")
        }
        if status["truncated"].bool {
            Text(language("更改文件较多，仅显示部分条目。")).foregroundStyle(.secondary)
        }
        ForEach(FileGroup.allCases, id: \.self) { group in
            let files = status[group.rawValue].array
            if !files.isEmpty {
                fileSection(group, files: files)
            }
        }
    }

    private func fileSection(_ group: FileGroup, files: [JSON]) -> some View {
        Section {
            ForEach(Array(files.enumerated()), id: \.offset) { _, file in
                let path = file["path"].string
                let title = file["orig_path"].optionalString.map { "\($0) → \(path)" } ?? path
                NavigationLink {
                    GitDiffView(client: client, cwd: cwd, scope: group.scope, path: path, title: title)
                } label: {
                    HStack(alignment: .firstTextBaseline, spacing: 9) {
                        Text(file["status"].string)
                            .font(.caption2.bold().monospaced())
                            .foregroundStyle(statusColor(file["status"].string))
                            .frame(minWidth: 22)
                        Text(title).font(.subheadline).lineLimit(2)
                    }
                }
                .accessibilityIdentifier("git.file." + group.rawValue + "." + path)
                .contextMenu { fileActions(group, path: path) }
                .swipeActions(edge: .trailing, allowsFullSwipe: false) {
                    fileActions(group, path: path)
                }
            }
            if group != .conflicted {
                Button {
                    let paths: [JSON] = group == .staged ? [] : files.map { $0["path"] }
                    perform(group == .staged ? "unstage" : "stage", fields: ["paths": .list(paths)])
                } label: {
                    Label(language(group == .staged ? "全部取消暂存" : "全部暂存"),
                          systemImage: group == .staged ? "minus.circle" : "plus.circle")
                }
                .disabled(busy)
                .accessibilityIdentifier("git.all." + group.rawValue)
            }
        } header: {
            Text("\(language(group.title)) (\(files.count))")
        }
    }

    @ViewBuilder
    private func fileActions(_ group: FileGroup, path: String) -> some View {
        Button {
            perform(group == .staged ? "unstage" : "stage", fields: ["paths": .list([.text(path)])])
        } label: {
            Label(language(group == .staged ? "取消暂存" : "暂存"),
                  systemImage: group == .staged ? "minus.circle" : "plus.circle")
        }
        .disabled(busy)
        if group == .unstaged || group == .untracked {
            Button(role: .destructive) {
                discard = Discard(path: path, untracked: group == .untracked)
            } label: {
                Label(language("丢弃更改"), systemImage: "arrow.uturn.backward")
            }
            .disabled(busy)
        }
    }

    @ViewBuilder
    private func branches(_ status: JSON) -> some View {
        let branches = status["branches"].array
        Section(language("新建分支")) {
            TextField(
                language("输入新分支名称"), text: $newBranch,
                prompt: Text(language("输入新分支名称")).foregroundColor(palette.placeholder)
            )
                .foregroundStyle(palette.ink)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .accessibilityIdentifier("git.branchName")
                .disabled(busy)
            Button(language("创建并切换")) {
                perform("create_branch", fields: [
                    "name": .text(newBranch.trimmingCharacters(in: .whitespacesAndNewlines)), "checkout": true
                ])
            }
            .accessibilityIdentifier("git.createBranch")
            .disabled(busy || newBranch.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
        }

        Section(language("分支")) {
            if branches.isEmpty {
                Text(language("暂无分支。")).foregroundStyle(.secondary)
            }
            ForEach(Array(branches.enumerated()), id: \.offset) { _, branch in
                HStack {
                    VStack(alignment: .leading, spacing: 5) {
                        Text(branch["name"].string).font(.headline)
                        let tracking = [branch["commit_short"].string, branchTracking(branch)].filter { !$0.isEmpty }
                        if !tracking.isEmpty {
                            Text(tracking.joined(separator: "  ")).font(.caption.monospaced()).foregroundStyle(.secondary)
                        }
                        if !branch["subject"].string.isEmpty {
                            Text(branch["subject"].string).font(.subheadline).foregroundStyle(.secondary)
                        }
                    }
                    Spacer()
                    if branch["current"].bool {
                        Image(systemName: "checkmark.circle.fill")
                            .foregroundStyle(Color.accentColor)
                            .accessibilityLabel(language("当前分支"))
                    } else {
                        Button(language("切换")) {
                            perform("checkout", fields: ["branch": branch["name"]])
                        }
                        .naroGlassButton()
                        .disabled(busy)
                    }
                }
            }
        }
    }

    private func history(_ status: JSON) -> some View {
        Section(language("历史")) {
            if status["commits"].array.isEmpty {
                Text(language("暂无提交记录。")).foregroundStyle(.secondary)
            }
            ForEach(Array(status["commits"].array.enumerated()), id: \.offset) { _, commit in
                NavigationLink {
                    GitDiffView(client: client, cwd: cwd, scope: "commit", commit: commit["hash"].string,
                                title: commit["short_hash"].string)
                } label: {
                    VStack(alignment: .leading, spacing: 5) {
                        Text(commit["subject"].optionalString ?? commit["short_hash"].string)
                        Text([commit["short_hash"].string, commit["author"].string, commit["relative_date"].string]
                            .filter { !$0.isEmpty }.joined(separator: " · "))
                            .font(.caption).foregroundStyle(.secondary)
                    }
                }
            }
        }
    }

    private func branchTracking(_ value: JSON) -> String {
        var details = [value["upstream"].string]
        if value["ahead"].int > 0 { details.append("↑\(value["ahead"].int)") }
        if value["behind"].int > 0 { details.append("↓\(value["behind"].int)") }
        return details.filter { !$0.isEmpty }.joined(separator: " ")
    }

    private func statusColor(_ value: String) -> Color {
        if value == "A" || value == "?" { return .green }
        if value == "D" { return .red }
        return .orange
    }

    private func refresh() async {
        guard !cwd.isEmpty, !busy else { return }
        operation = .reading
        error = nil
        defer { operation = nil }
        do {
            status = try await client.request("/git/status", query: ["cwd": cwd])
        } catch {
            if !Task.isCancelled { showError(error) }
        }
    }

    private func perform(_ action: String, fields: [String: JSON] = [:]) {
        guard !busy else { return }
        operation = .mutating
        error = nil
        notice = nil
        Task {
            defer { operation = nil }
            do {
                var body = fields
                body["cwd"] = .text(cwd)
                body["action"] = .text(action)
                let result = try await client.request("/git/action", body: body)
                status = result["status"]
                notice = result["summary"].optionalString
                if action == "commit" {
                    message = ""
                    amend = false
                } else if action == "create_branch" {
                    newBranch = ""
                }
            } catch {
                showError(error)
            }
        }
    }

    private func generateMessage() async {
        guard !busy else { return }
        operation = .generating
        error = nil
        notice = nil
        defer { operation = nil }
        do {
            let result = try await client.request("/git/commit-message", body: [
                "cwd": .text(cwd), "amend": .flag(amend),
                "provider": provider.map(JSON.text) ?? .null,
                "model": model.map(JSON.text) ?? .null,
                "language": .text(language.rawValue)
            ])
            message = result["message"].string
            notice = "已生成提交信息"
        } catch {
            showError(error)
        }
    }

    private func showError(_ error: Error) {
        if (error as? NaroProblem)?.remoteGitAccessDisabled == true {
            status = nil
            notice = nil
        }
        self.error = error.localizedDescription
    }
}

struct GitDiffView: View {
    let client: NaroClient
    let cwd: String
    let scope: String
    var path: String? = nil
    var commit: String? = nil
    let title: String

    @Environment(\.naroLanguage) private var language
    @State private var diff: JSON?
    @State private var error: String?
    @State private var loading = true

    var body: some View {
        Group {
            if let diff {
                VStack(alignment: .leading, spacing: 0) {
                    HStack {
                        Text(diff["title"].optionalString ?? title).font(.subheadline.weight(.medium)).textSelection(.enabled)
                        Spacer()
                        Text("+\(diff["added"].int)").foregroundStyle(.green)
                        Text("−\(diff["removed"].int)").foregroundStyle(.red)
                    }
                    .font(.caption.monospacedDigit())
                    .padding()
                    Divider()
                    if diff["binary"].bool {
                        ContentUnavailableView(language("二进制文件，无法显示文本差异。"), systemImage: "doc")
                    } else if diff["diff"].string.isEmpty {
                        ContentUnavailableView(language("没有文本差异。"), systemImage: "doc")
                    } else {
                        ScrollView([.horizontal, .vertical]) {
                            GitDiffText(diff: diff["diff"].string, added: diff["added"].int, removed: diff["removed"].int)
                                .padding()
                        }
                        if diff["truncated"].bool {
                            Text(language("仅显示部分变更")).font(.caption).foregroundStyle(.secondary).padding(.bottom, 10)
                        }
                    }
                }
            } else if let error {
                ContentUnavailableView(language("无法读取文件差异"), systemImage: "exclamationmark.circle",
                                       description: Text(language(error)))
            } else {
                ProgressView(language("正在加载差异…"))
            }
        }
        .navigationTitle(language("差异", "Diff", "差分"))
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            Button { Task { await load() } } label: {
                Image(systemName: "arrow.clockwise").accessibilityLabel(language("刷新"))
            }
            .disabled(loading)
        }
        .task { await load() }
    }

    private func load() async {
        loading = true
        error = nil
        defer { loading = false }
        var query = ["cwd": cwd, "scope": scope]
        query["path"] = path
        query["commit"] = commit
        do {
            diff = try await client.request("/git/diff", query: query)
        } catch {
            if !Task.isCancelled {
                diff = nil
                self.error = error.localizedDescription
            }
        }
    }
}

struct GitDiffText: View {
    let diff: String
    let added: Int
    let removed: Int

    var body: some View {
        Text(highlighted)
            .font(.system(.caption, design: .monospaced))
            .textSelection(.enabled)
            .fixedSize(horizontal: true, vertical: false)
            .accessibilityLabel(Text(diff))
    }

    private var highlighted: AttributedString {
        let lines = diff.split(separator: "\n", omittingEmptySubsequences: false)
        let hasHunks = lines.contains { $0.hasPrefix("@@ ") }
        let addedFile = !hasHunks && added > 0 && removed == 0
        let removedFile = !hasHunks && removed > 0 && added == 0
        let metadata = ["--- ", "+++ ", "index ", "old mode ", "new mode ", "new file mode ",
                        "deleted file mode ", "rename ", "copy ", "similarity index ", "dissimilarity index ",
                        "Binary files ", "*** "]
        var inHunk = false
        var content = AttributedString()
        for (index, line) in lines.enumerated() {
            var part = AttributedString(String(line))
            if addedFile || removedFile {
                part.foregroundColor = addedFile ? .green : .red
            } else if line.hasPrefix("@@ ") {
                inHunk = true
                part.foregroundColor = .secondary
            } else if line.hasPrefix("diff --git ") {
                inHunk = false
                part.foregroundColor = .secondary
            } else if line.hasPrefix("\\ ") || !inHunk && metadata.contains(where: { line.hasPrefix($0) }) {
                part.foregroundColor = .secondary
            } else if line.hasPrefix("+") {
                part.foregroundColor = .green
            } else if line.hasPrefix("-") {
                part.foregroundColor = .red
            }
            if index > 0 { content += AttributedString("\n") }
            content += part
        }
        return content
    }
}
