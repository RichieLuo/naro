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
        [.context, .rename, archived ? .unarchive : .archive, .delete]
    }

    private var advancedCount: Int {
        onWorkspace == nil ? 0 : 1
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
        case .delete:
            onNew(SessionDestination(provider: target.provider, cwd: target.cwd, projectID: target.projectID))
            action = nil
            onNotice(language("会话已删除", "Conversation deleted", "会話を削除しました"))
            await inventory.refresh(force: true)
        case .context:
            break
        }
    }
}

private enum SessionActionKind: String, Identifiable {
    case context = "上下文用量"
    case rename = "重命名"
    case archive = "归档"
    case unarchive = "恢复归档"
    case delete = "删除会话"

    var id: String { rawValue }

    var icon: String {
        switch self {
        case .context: "gauge.with.dots.needle.33percent"
        case .rename: "pencil"
        case .archive: "archivebox"
        case .unarchive: "tray.and.arrow.up"
        case .delete: "trash"
        }
    }
}

private struct SessionActionError: LocalizedError {
    let message: String
    var errorDescription: String? { message }
}

private struct SessionActionSheet: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }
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

    @State private var problem: String?
    @State private var pending = false
    @State private var name = ""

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
        }
    }

    @ViewBuilder private var content: some View {
        switch kind {
        case .context: contextContent
        case .rename: renameContent
        case .archive, .unarchive, .delete: confirmationContent
        }
    }

    private var activeContext: JSON? { context }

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
                TextField(
                    language("会话名称"), text: $name,
                    prompt: Text(language("会话名称")).foregroundColor(palette.placeholder)
                )
                    .foregroundStyle(palette.ink)
                    .textInputAutocapitalization(.sentences)
                    .submitLabel(.done)
                    .onChange(of: name) { _, value in
                        if value.count > 150 { name = String(value.prefix(150)) }
                    }
                    .accessibilityIdentifier("session.rename.title")
            }
            actionButton(language("保存"), disabled: name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty) {
                let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
                await submit(method: "PATCH", body: ["title": .text(trimmed)], payload: trimmed)
            }
        }
    }

    private var confirmationContent: some View {
        let title: String
        let role: ButtonRole?
        let note: String
        switch kind {
        case .archive:
            title = language("归档")
            role = nil
            note = language("归档后可从侧栏的全文搜索中找到并恢复。")
        case .unarchive:
            title = language("恢复归档")
            role = nil
            note = language("恢复后，此会话将重新出现在历史列表中。")
        default:
            title = language("删除会话")
            role = .destructive
            note = language("仅从 Naro 中移除该会话记录，不会删除电脑上的项目代码或 CLI 原始记录。")
        }
        return Group {
            Section { Text(note).foregroundStyle(.secondary) }
            actionButton(title, role: role) {
                if kind == .delete {
                    await submit(method: "DELETE", body: nil)
                } else {
                    await submit(method: "PATCH", body: ["archived": .flag(kind == .archive)])
                }
            }
        }
    }

    private func actionButton(_ title: String, role: ButtonRole? = nil, disabled: Bool = false,
                              action: @escaping () async -> Void) -> some View {
        Section {
            Button(title, role: role) { Task { await action() } }
                .disabled(disabled || pending || busy)
        }
    }

    private func stage(_ command: String) {
        guard !busy && !pending else { return }
        dismiss()
        onCommand(command)
    }

    private func submit(method: String, body: [String: JSON]?, payload: String? = nil) async {
        await perform {
            guard let id = target.sessionID else { throw SessionActionError(message: language("未命名会话")) }
            let response = try await client.request(
                "/conversations/\(NaroClient.segment(id))",
                method: method,
                body: body
            )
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
}
