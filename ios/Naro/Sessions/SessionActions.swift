import SwiftUI

struct SessionActionsMenu: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme

    let client: NaroClient
    let inventory: SessionInventory
    let target: ConversationTarget
    let archived: Bool
    let busy: Bool
    let context: JSON?
    let onSelect: (SessionChoice) -> Void
    let onNew: (SessionDestination) -> Void
    let onRename: (String) -> Void
    let onArchiveChange: (Bool) -> Void
    let onCommand: (String) -> Void
    let onSetup: () -> Void
    let onRefresh: () -> Void
    let onNotice: (String) -> Void
    var onWorkspace: (() -> Void)? = nil

    @State private var menuPresented = false
    @State private var pendingDestination: MenuDestination?
    @State private var action: SessionActionKind?
    @State private var loadedContext: JSON?

    private enum MenuDestination {
        case action(SessionActionKind)
        case setup
        case workspace
    }

    private var unavailable: Bool { busy || inventory.isNativeBusy(target) }
    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }

    private var actions: [SessionActionKind] {
        switch target.provider {
        case "codex": [.context, .rename, .fork, .goal, .review, archived ? .unarchive : .archive]
        case "claude": [.context, .rename, .fork, .rewind]
        default: [.context]
        }
    }

    private var advancedCount: Int {
        (target.provider == "antigravity" ? 0 : 1) + (onWorkspace == nil ? 0 : 1)
    }

    private var menuHeight: CGFloat {
        let rows = actions.count + 1 + advancedCount
        return 68 + CGFloat(rows) * 50 + (advancedCount == 0 ? 0 : 31) + (unavailable ? 30 : 0)
    }

    var body: some View {
        if target.sessionID != nil {
            menuButton
                .sheet(isPresented: $menuPresented, onDismiss: presentDestination) {
                    menu
                        .presentationDetents([.height(menuHeight)])
                        .naroGlassSheetBackground(fallback: palette.paper)
                        .presentationCornerRadius(28)
                        .presentationDragIndicator(.visible)
                }
                .sheet(item: $action) { kind in
                    SessionActionSheet(
                        kind: kind, client: client, target: target, busy: unavailable, context: loadedContext ?? context,
                        onContext: { loadedContext = $0 }, onAction: finish, onCommand: onCommand
                    )
                }
                .onChange(of: target.id) { _, _ in
                    menuPresented = false
                    pendingDestination = nil
                    action = nil
                    loadedContext = nil
                }
        }
    }

    private var menuButton: some View {
        Button {
            menuPresented = true
        } label: {
            Image(systemName: "ellipsis")
                .font(.system(size: 18, weight: .semibold))
                .foregroundStyle(menuPresented ? palette.accent : palette.ink)
                .frame(width: 44, height: 44)
                .naroGlass(
                    in: Circle(),
                    interactive: true,
                    tint: menuPresented ? palette.accent.opacity(0.22) : nil,
                    fallbackFill: menuPresented ? palette.soft : palette.paper,
                    fallbackStroke: palette.line
                )
                .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(language("更多会话操作"))
        .accessibilityIdentifier("home.sessionActions")
    }

    private var menu: some View {
        VStack(spacing: 0) {
            HStack {
                Text(language("会话"))
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundStyle(palette.muted)
                    .padding(.leading, 12)
                    .accessibilityAddTraits(.isHeader)
                    .accessibilityIdentifier("session.menu.title")
                Spacer()
                Button { menuPresented = false } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(palette.ink)
                        .frame(width: 34, height: 34)
                        .naroGlass(
                            in: Circle(),
                            interactive: true,
                            fallbackFill: palette.soft,
                            fallbackStroke: palette.line
                        )
                        .frame(width: 44, height: 44)
                        .contentShape(Circle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(language("关闭"))
            }
            .padding(.top, 6)
            ScrollView {
                VStack(alignment: .leading, spacing: 2) {
                    ForEach(actions) { kind in
                        choice(kind.rawValue, icon: kind.icon, destination: .action(kind), disabled: unavailable && kind != .context)
                    }
                    choice("本轮设置", icon: "slider.horizontal.3", destination: .setup, disabled: unavailable)
                    if advancedCount > 0 {
                        VStack(alignment: .leading, spacing: 8) {
                            Rectangle().fill(palette.line.opacity(0.6)).frame(height: 1)
                            Text(language("高级操作"))
                                .font(.system(size: 12, weight: .semibold))
                                .foregroundStyle(palette.muted)
                                .accessibilityAddTraits(.isHeader)
                        }
                        .padding(.horizontal, 12)
                        .frame(height: 29, alignment: .bottomLeading)
                        if target.provider != "antigravity" {
                            choice(SessionActionKind.extensions.rawValue, icon: SessionActionKind.extensions.icon, destination: .action(.extensions), disabled: unavailable)
                        }
                        if onWorkspace != nil {
                            choice("工作目录", icon: "folder", destination: .workspace)
                        }
                    }
                    if unavailable {
                        Text(language("运行结束后可用"))
                            .font(.system(size: 13))
                            .foregroundStyle(palette.muted)
                            .padding(.horizontal, 12)
                            .frame(minHeight: 28, alignment: .leading)
                    }
                }
            }
            .scrollBounceBehavior(.basedOnSize)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .accessibilityAction(.escape) { menuPresented = false }
    }

    private func choice(_ source: String, icon: String, destination: MenuDestination, disabled: Bool = false) -> some View {
        Button {
            pendingDestination = destination
            menuPresented = false
        } label: {
            HStack(spacing: 12) {
                Image(systemName: icon)
                    .font(.system(size: 15, weight: .medium))
                    .foregroundStyle(disabled ? palette.muted : palette.accent)
                    .frame(width: 22)
                Text(language(source))
                    .font(.system(size: 15, weight: .medium))
                    .foregroundStyle(disabled ? palette.muted : palette.ink)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 12)
            .frame(maxWidth: .infinity, minHeight: 48, alignment: .leading)
            .contentShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        }
        .buttonStyle(.plain)
        .disabled(disabled)
    }

    private func presentDestination() {
        let destination = pendingDestination
        pendingDestination = nil
        switch destination {
        case .action(let kind): action = kind
        case .setup: onSetup()
        case .workspace: onWorkspace?()
        case nil: break
        }
    }

    private func finish(kind: SessionActionKind, payload: String?, result: JSON) async throws {
        switch kind {
        case .rename:
            guard let payload else { return }
            onRename(payload)
            action = nil
            onNotice(language("会话名称已更新"))
            await inventory.refresh(force: true)
        case .fork:
            guard let id = result["session_id"].optionalString, !id.isEmpty else {
                throw SessionActionError(message: language("引擎未返回新会话，请刷新历史确认。"))
            }
            await inventory.refresh(force: true)
            let newSession = inventory.session(provider: target.provider, id: id) ??
                SessionChoice(target: ConversationTarget(id: "\(target.provider):\(id)", provider: target.provider,
                                                         sessionID: id, cwd: target.cwd, projectID: target.projectID,
                                                         title: language("会话分支"), initialRunID: nil))
            action = nil
            onSelect(newSession)
        case .archive, .unarchive:
            if kind == .archive {
                onNew(SessionDestination(provider: target.provider, cwd: target.cwd, projectID: target.projectID))
                onNotice(language("会话已归档", "Session archived", "セッションをアーカイブしました"))
            } else {
                onArchiveChange(false)
                onNotice(language("会话已恢复", "Session restored", "セッションを復元しました"))
            }
            action = nil
            await inventory.refresh(force: true)
        case .goal:
            action = nil
            onNotice(language(payload == "clear" ? "目标已清除" : "目标已保存"))
        case .rewind:
            action = nil
            onNotice(language("文件已回退，对话记录保留。"))
            onRefresh()
        case .extensions:
            action = nil
            onNotice(language("MCP 已重新加载"))
        case .context, .review:
            break
        }
    }
}

private enum SessionActionKind: String, Identifiable {
    case context = "上下文用量"
    case rename = "重命名"
    case fork = "创建分支"
    case goal = "目标"
    case review = "审查改动"
    case archive = "归档"
    case unarchive = "恢复归档"
    case rewind = "回退文件"
    case extensions = "MCP 与扩展"

    var id: String { rawValue }

    var icon: String {
        switch self {
        case .context: "gauge.with.dots.needle.33percent"
        case .rename: "pencil"
        case .fork: "arrow.triangle.branch"
        case .goal: "target"
        case .review: "doc.text.magnifyingglass"
        case .archive: "archivebox"
        case .unarchive: "tray.and.arrow.up"
        case .rewind: "clock.arrow.circlepath"
        case .extensions: "puzzlepiece.extension"
        }
    }
}

private struct SessionActionError: LocalizedError {
    let message: String
    var errorDescription: String? { message }
}

private struct SessionActionSheet: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openURL) private var openURL

    let kind: SessionActionKind
    let client: NaroClient
    let target: ConversationTarget
    let busy: Bool
    let context: JSON?
    let onContext: (JSON) -> Void
    let onAction: (SessionActionKind, String?, JSON) async throws -> Void
    let onCommand: (String) -> Void

    @State private var loaded: JSON?
    @State private var turns: [JSON] = []
    @State private var problem: String?
    @State private var loading = false
    @State private var pending = false
    @State private var name = ""
    @State private var objective = ""
    @State private var budget = ""
    @State private var reviewBranch = false
    @State private var branchName = ""
    @State private var checkpoint = ""
    @State private var rewindPreview: JSON?
    @State private var authorizeLinks: [String: URL] = [:]

    var body: some View {
        NavigationStack {
            Form {
                content
                if let problem {
                    Section {
                        Label(language(problem), systemImage: "exclamationmark.circle")
                            .font(.callout)
                            .foregroundStyle(.red)
                            .textSelection(.enabled)
                    }
                }
                if pending {
                    Section { ProgressView(language("正在处理…")) }
                }
            }
            .navigationTitle(language(kind.rawValue))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(language("关闭")) { dismiss() }.disabled(pending)
                }
            }
        }
        .interactiveDismissDisabled(pending)
        .task {
            name = target.title
            await load()
        }
    }

    @ViewBuilder private var content: some View {
        if loading {
            ProgressView(language("正在读取…"))
        } else if loaded == nil && [.goal, .extensions, .rewind].contains(kind) {
            Button(language("重试")) { Task { await load() } }
        } else {
            switch kind {
            case .context: contextContent
            case .rename: renameContent
            case .fork, .archive, .unarchive: confirmationContent
            case .goal: goalContent
            case .review: reviewContent
            case .rewind: rewindContent
            case .extensions: extensionsContent
            }
        }
    }

    private var activeContext: JSON? { loaded ?? context }

    private var contextContent: some View {
        Group {
            Section {
                usageRow("已用", "used")
                usageRow("上限", "limit")
                usageRow("剩余", "remaining")
            } footer: {
                Text(language("最近一次引擎报告"))
            }
            if !busy && target.provider != "antigravity" {
                Section {
                    if target.provider == "claude" {
                        Button(language("刷新上下文"), systemImage: "arrow.clockwise") { Task { await refreshContext() } }
                            .disabled(pending)
                    }
                    Button(language("压缩上下文"), systemImage: "arrow.down.right.and.arrow.up.left") { stage("/compact") }
                        .disabled(pending)
                }
            }
        }
    }

    private func usageRow(_ label: String, _ key: String) -> some View {
        LabeledContent(language(label)) {
            Text(activeContext?[key].optionalInt?.formatted() ?? language("引擎未报告"))
                .monospacedDigit()
        }
    }

    private var renameContent: some View {
        Group {
            Section(language("会话名称")) {
                TextField(language("会话名称"), text: $name)
                    .textInputAutocapitalization(.sentences)
                    .submitLabel(.done)
                    .onChange(of: name) { _, value in
                        if value.count > 150 { name = String(value.prefix(150)) }
                    }
                    .accessibilityIdentifier("session.rename.title")
            }
            actionButton(language("保存"), disabled: name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty) {
                let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
                await submit(["action": "rename", "name": .text(trimmed)], payload: trimmed)
            }
        }
    }

    private var confirmationContent: some View {
        let title: String
        let method: String
        let note: String
        switch kind {
        case .fork:
            title = language("创建分支")
            method = "fork"
            note = language("从当前记录创建独立会话。", "Start a separate session from this history.", "現在の履歴から別のセッションを作成します。")
        case .archive:
            title = language("归档")
            method = "archive"
            note = language("归档后可从侧栏的 Codex 搜索中找到并恢复。")
        default:
            title = language("恢复归档")
            method = "unarchive"
            note = language("恢复后，此会话将重新出现在历史列表中。")
        }
        return Group {
            Section { Text(note).foregroundStyle(.secondary) }
            actionButton(title) { await submit(["action": .text(method)]) }
        }
    }

    private var goal: JSON? {
        guard let goal = loaded?["goal"], !goal.isNull else { return nil }
        return goal
    }

    private var goalContent: some View {
        Group {
            Section(language("目标")) {
                TextField(language("说明希望达成的结果"), text: $objective, axis: .vertical)
                    .lineLimit(3...8)
                TextField(language("Token 预算"), text: $budget)
                    .keyboardType(.numberPad)
            }
            if let goal {
                Section {
                    LabeledContent(language("目标状态"), value: goalStatus(goal["status"].string))
                    if let used = goal["tokensUsed"].optionalInt {
                        LabeledContent(language("已用"), value: used.formatted() + " Token")
                    }
                }
            }
            let validBudget = budget.isEmpty || (Int(budget) ?? 0) > 0
            actionButton(language("保存目标"), disabled: objective.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || !validBudget) {
                let trimmed = objective.trimmingCharacters(in: .whitespacesAndNewlines)
                await submit(["action": "goal_set", "objective": .text(trimmed),
                              "token_budget": Int(budget).map(JSON.number) ?? .null])
            }
            if goal != nil {
                actionButton(language("清除目标"), role: .destructive) {
                    await submit(["action": "goal_clear"], payload: "clear")
                }
            }
        }
    }

    private func goalStatus(_ key: String) -> String {
        let statuses = ["active": "进行中", "paused": "已暂停", "blocked": "等待处理",
                        "usageLimited": "用量受限", "budgetLimited": "预算已用完", "complete": "已完成"]
        return language(statuses[key] ?? "引擎未报告")
    }

    private var reviewContent: some View {
        Group {
            Section(language("审查范围")) {
                Picker(language("审查范围"), selection: $reviewBranch) {
                    Text(language("未提交改动")).tag(false)
                    Text(language("指定分支")).tag(true)
                }
                .pickerStyle(.inline)
                if reviewBranch {
                    TextField(language("分支名称"), text: $branchName)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                }
            }
            Section {
                Button(language("准备审查")) {
                    stage(reviewBranch ? "/review " + branchName.trimmingCharacters(in: .whitespacesAndNewlines) : "/review")
                }
                .disabled(busy || (reviewBranch && branchName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty))
            } footer: {
                Text(language("返回输入框确认发送"))
            }
        }
    }

    private var rewindContent: some View {
        Group {
            if turns.isEmpty {
                Text(language("暂无可回退的用户消息")).foregroundStyle(.secondary)
            } else {
                Section {
                    Picker(language("回退到"), selection: $checkpoint) {
                        Text(language("选择一条用户消息")).tag("")
                        ForEach(Array(turns.enumerated()), id: \.offset) { index, turn in
                            Text("\(index + 1). " + checkpointTitle(turn)).tag(turn["turn_id"].string)
                        }
                    }
                    .pickerStyle(.navigationLink)
                    .onChange(of: checkpoint) { _, _ in rewindPreview = nil; problem = nil }
                    .disabled(pending)
                } footer: {
                    Text(language("回退工作区文件并保留对话记录。", "Rewind workspace files and keep the conversation.", "会話を保持し、作業フォルダのファイルを巻き戻します。"))
                }
                if let rewindPreview {
                    Section(language("将回退的文件", "Files to rewind", "巻き戻すファイル")) {
                        ForEach(rewindPreview["filesChanged"].array.map(\.string), id: \.self) { path in
                            Text(path).font(.footnote.monospaced())
                        }
                        Text(language("新增 {added} 行，删除 {removed} 行")
                            .replacingOccurrences(of: "{added}", with: rewindPreview["insertions"].int.formatted())
                            .replacingOccurrences(of: "{removed}", with: rewindPreview["deletions"].int.formatted()))
                            .foregroundStyle(.secondary)
                    }
                    actionButton(language("确认文件回退"), role: .destructive) {
                        await submit(["action": "checkpoint_rewind", "message_id": .text(checkpoint)])
                    }
                } else {
                    actionButton(language("预览文件回退"), disabled: checkpoint.isEmpty) { await previewCheckpoint() }
                }
            }
        }
    }

    private var servers: [JSON] {
        let choices = [loaded?["mcp"]["data"], loaded?["data"], loaded?["mcpServers"]]
        return choices.compactMap { $0 }.first(where: { !$0.isNull })?.array ?? []
    }

    private var extensionsContent: some View {
        Group {
            if servers.isEmpty {
                Section(language("MCP 服务器")) {
                    Text(language("当前引擎未报告可读条目")).foregroundStyle(.secondary)
                }
            }
            ForEach(Array(servers.enumerated()), id: \.offset) { _, server in
                serverSection(server)
            }
            extensionSection("hooks", "Hooks")
            extensionSection("plugins", "Plugins")
            extensionSection("apps", "Apps")
            if target.provider == "codex" {
                actionButton(language("重新加载 MCP")) {
                    await submit(["action": "mcp_reconnect"])
                }
            }
        }
    }

    private func serverSection(_ server: JSON) -> some View {
        let serverName = server["name"].optionalString ?? server["serverName"].string
        let status = server["runtimeStatus"].optionalString ?? server["status"].string
        let names = ["connected": "已连接", "connecting": "连接中", "failed": "连接失败",
                     "disconnected": "未连接", "pending": "等待处理"]
        let rawTools = server["tools"].array.isEmpty ? server["tools"].object.values.sorted { $0["name"].string < $1["name"].string } : server["tools"].array
        let tools = rawTools.compactMap { $0.optionalString ?? $0["name"].optionalString ?? $0["title"].optionalString }
        return Section(serverName.isEmpty ? language("MCP 服务器") : serverName) {
            Text(language(names[status] ?? "引擎未报告"))
                .foregroundStyle(.secondary)
            if !tools.isEmpty {
                DisclosureGroup(language("已加载 {count} 个工具").replacingOccurrences(of: "{count}", with: String(tools.count))) {
                    ForEach(Array(tools.enumerated()), id: \.offset) { _, tool in
                        Text(tool).font(.callout)
                    }
                }
            }
            if let error = server["toolsError"].optionalString {
                Text(error).font(.footnote).foregroundStyle(.secondary)
            }
            if target.provider == "codex" && !serverName.isEmpty && ["notLoggedIn", "unauthenticated"].contains(server["authStatus"].string) {
                Button(language("MCP 授权")) { Task { await authorize(serverName) } }
                    .disabled(pending || busy)
                if let url = authorizeLinks[serverName] {
                    Link(language("打开授权页面"), destination: url)
                    Button(language("刷新状态", "Refresh status", "状態を更新")) { Task { await load() } }
                }
            }
        }
    }

    @ViewBuilder private func extensionSection(_ key: String, _ title: String) -> some View {
        if let loaded, loaded.contains(key) || loaded.contains(key + "_error") {
            Section(title) {
                if let error = loaded[key + "_error"].optionalString {
                    Text(error).font(.footnote).foregroundStyle(.secondary)
                } else {
                    let value = loaded[key]
                    let items = extensionItems(value, key: key)
                    if items.isEmpty {
                        Text(language("未报告已加载条目")).foregroundStyle(.secondary)
                    }
                    ForEach(Array(items.enumerated()), id: \.offset) { _, item in
                        Text(item["name"].optionalString ?? item["displayName"].optionalString ?? item["eventName"].optionalString ?? language("已配置"))
                    }
                }
            }
        }
    }

    private func extensionItems(_ value: JSON, key: String) -> [JSON] {
        switch key {
        case "hooks": value["data"].array.flatMap { $0["hooks"].array }
        case "plugins": value["marketplaces"].array.flatMap { $0["plugins"].array }
        default: (value["data"].isNull ? value["apps"] : value["data"]).array
        }
    }

    private func actionButton(_ title: String, role: ButtonRole? = nil, disabled: Bool = false,
                              action: @escaping () async -> Void) -> some View {
        Section {
            Button(title, role: role) { Task { await action() } }
                .disabled(disabled || pending || busy)
        }
    }

    private func load() async {
        guard !loading else { return }
        let method: String
        switch kind {
        case .goal: method = "goal_get"
        case .extensions: method = target.provider == "codex" ? "extensions" : "mcp_status"
        case .rewind: method = ""
        default: return
        }

        loading = true
        problem = nil
        defer { loading = false }
        do {
            if kind == .rewind {
                guard let id = target.sessionID else { return }
                let response = try await client.request("/sessions/\(target.provider)/\(NaroClient.segment(id))")
                turns = response["transcript"]["messages"].array.filter {
                    $0["role"].string == "user" && UUID(uuidString: $0["turn_id"].string) != nil
                }
                loaded = response
            } else {
                let response = try await request(["action": .text(method)])
                loaded = response
                if kind == .goal {
                    objective = response["goal"]["objective"].string
                    budget = response["goal"]["tokenBudget"].optionalInt.map(String.init) ?? ""
                }
            }
        } catch {
            if !Task.isCancelled { problem = error.localizedDescription }
        }
    }

    private func refreshContext() async {
        await perform {
            let response = try await request(["action": "context"])
            let used = response["totalTokens"].optionalInt
            let limit = response["maxTokens"].optionalInt
            let remaining = used.flatMap { used in limit.map { max(0, $0 - used) } }
            let value: JSON = .record([
                "used": used.map(JSON.number) ?? .null,
                "limit": limit.map(JSON.number) ?? .null,
                "remaining": remaining.map(JSON.number) ?? .null
            ])
            loaded = value
            onContext(value)
        }
    }

    private func previewCheckpoint() async {
        let chosen = checkpoint
        await perform {
            let response = try await request(["action": "checkpoint_preview", "message_id": .text(chosen)])
            guard checkpoint == chosen else { return }
            guard response["canRewind"].bool else {
                throw SessionActionError(message: language("这条消息没有可用的文件检查点。"))
            }
            rewindPreview = response
        }
    }

    private func authorize(_ name: String) async {
        await perform {
            let result = try await request(["action": "mcp_authorize", "name": .text(name)])
            guard let url = URL(string: result["authorizationUrl"].string),
                  let scheme = url.scheme, ["https", "http"].contains(scheme.lowercased()), url.host != nil else {
                throw SessionActionError(message: language("引擎未返回授权地址"))
            }
            authorizeLinks[name] = url
            openURL(url)
        }
    }

    private func checkpointTitle(_ turn: JSON) -> String {
        let title = turn["text"].string.split(whereSeparator: { $0.isWhitespace }).joined(separator: " ")
        return title.isEmpty ? language("图片消息") : String(title.prefix(90))
    }

    private func stage(_ command: String) {
        guard !busy && !pending else { return }
        dismiss()
        onCommand(command)
    }

    private func submit(_ body: [String: JSON], payload: String? = nil) async {
        await perform {
            let response = try await request(body)
            try await onAction(kind, payload, response)
        }
    }

    private func perform(_ operation: () async throws -> Void) async {
        guard !busy && !pending else { return }
        pending = true
        problem = nil
        defer { pending = false }
        do { try await operation() }
        catch { if !Task.isCancelled { problem = error.localizedDescription } }
    }

    private func request(_ body: [String: JSON]) async throws -> JSON {
        guard let id = target.sessionID else { throw SessionActionError(message: language("未命名会话")) }
        return try await client.request("/sessions/\(target.provider)/\(NaroClient.segment(id))/actions", body: body)
    }
}
