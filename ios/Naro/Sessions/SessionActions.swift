import SwiftUI

struct SessionActionsMenu: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme

    let inventory: SessionInventory
    let target: ConversationTarget
    let archived: Bool
    let busy: Bool
    let context: JSON?
    let onAction: (ConversationTarget, SessionActionKind, JSON) -> Void
    let onCommand: (String) -> Void
    let onSetup: () -> Void
    var onWorkspace: (() -> Void)? = nil
    var onTeamTakeover: (() -> Void)? = nil

    @State private var menuPresented = false
    @State private var pendingDestination: MenuDestination?
    @State private var contextPresented = false
    @State private var management = SessionManagement()

    private enum MenuDestination {
        case action(SessionActionKind)
        case setup
        case workspace
        case teamTakeover
    }

    private var unavailable: Bool { busy || inventory.isNativeBusy(target) || inventory.isMutating(target) }
    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }

    private var actions: [SessionActionKind] {
        [.context] + SessionActionKind.management(archived: archived)
    }

    private var advancedCount: Int {
        (onWorkspace == nil ? 0 : 1) + (onTeamTakeover == nil ? 0 : 1)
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
                .sheet(isPresented: $contextPresented) {
                    SessionContextSheet(
                        context: context, canCompact: !unavailable && ["codex", "claude"].contains(target.provider),
                        onCommand: onCommand
                    )
                }
                .sessionManagementAlerts(management, onAction: performManagement)
                .onChange(of: target.id) { _, _ in
                    menuPresented = false
                    pendingDestination = nil
                    contextPresented = false
                    management = SessionManagement()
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
                        choice(language(kind.rawValue), icon: kind.icon, destination: .action(kind), disabled: unavailable && kind != .context)
                    }
                    choice(language("本轮设置"), icon: "slider.horizontal.3", destination: .setup, disabled: unavailable)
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
                        if onTeamTakeover != nil {
                            choice(language("团队接管", "Team takeover", "チームに引き継ぐ"),
                                   icon: "person.2", destination: .teamTakeover, disabled: unavailable)
                                .accessibilityIdentifier("session.menu.teamTakeover")
                        }
                        if onWorkspace != nil {
                            choice(language("工作目录"), icon: "folder", destination: .workspace)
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

    private func choice(_ title: String, icon: String, destination: MenuDestination, disabled: Bool = false) -> some View {
        Button {
            pendingDestination = destination
            menuPresented = false
        } label: {
            HStack(spacing: 12) {
                Image(systemName: icon)
                    .font(.system(size: 15, weight: .medium))
                    .foregroundStyle(disabled ? palette.muted : palette.accent)
                    .frame(width: 22)
                Text(title)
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
        case .action(let kind):
            switch kind {
            case .context: contextPresented = true
            case .rename: management.beginRename(target)
            case .delete: management.deletion = target
            case .archive, .unarchive: performManagement(kind, for: target)
            }
        case .setup: onSetup()
        case .workspace: onWorkspace?()
        case .teamTakeover: if !unavailable { onTeamTakeover?() }
        case nil: break
        }
    }

    private func performManagement(_ kind: SessionActionKind, for session: ConversationTarget) {
        guard !unavailable, session.id == target.id else { return }
        management.perform(kind, target: session, inventory: inventory, onAction: onAction)
    }
}

enum SessionActionKind: String, Identifiable {
    case context = "上下文用量"
    case rename = "重命名"
    case archive = "归档"
    case unarchive = "恢复归档"
    case delete = "删除会话"

    var id: String { rawValue }

    static func management(archived: Bool) -> [Self] {
        [.rename, archived ? .unarchive : .archive, .delete]
    }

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

@MainActor @Observable
final class SessionManagement {
    struct Failure {
        let message: String
        let rename: (target: ConversationTarget, draft: String)?
    }

    var renameTarget: ConversationTarget?
    var name = ""
    var deletion: ConversationTarget?
    var problem: Failure?

    var trimmedName: String { name.trimmingCharacters(in: .whitespacesAndNewlines) }

    func beginRename(_ target: ConversationTarget, draft: String? = nil) {
        name = String((draft ?? target.title).prefix(150))
        renameTarget = target
    }

    func perform(
        _ kind: SessionActionKind, target: ConversationTarget, inventory: SessionInventory,
        onAction: @escaping (ConversationTarget, SessionActionKind, JSON) -> Void
    ) {
        let body: [String: JSON]?
        let renameDraft = kind == .rename ? name : nil
        switch kind {
        case .rename:
            guard !trimmedName.isEmpty else { return }
            body = ["title": .text(trimmedName)]
        case .archive, .unarchive: body = ["archived": .flag(kind == .archive)]
        case .delete: body = nil
        case .context: return
        }
        Task {
            do {
                let result = try await inventory.mutateSession(
                    target, method: kind == .delete ? "DELETE" : "PATCH", body: body
                )
                onAction(target, kind, result)
                await inventory.refresh(force: true)
            } catch {
                if !Task.isCancelled {
                    problem = Failure(message: error.localizedDescription, rename: renameDraft.map { (target, $0) })
                }
            }
        }
    }
}

private struct SessionManagementAlerts: ViewModifier {
    @Environment(\.naroLanguage) private var language
    let management: SessionManagement
    let onAction: (SessionActionKind, ConversationTarget) -> Void

    func body(content: Content) -> some View {
        content
            .alert(language("重命名"), isPresented: Binding(
                get: { management.renameTarget != nil }, set: { if !$0 { management.renameTarget = nil } }
            ), presenting: management.renameTarget) { session in
                TextField(language("会话名称"), text: Binding(
                    get: { management.name }, set: { management.name = String($0.prefix(150)) }
                ))
                .accessibilityIdentifier("session.rename.title")
                Button(language("取消"), role: .cancel) {}
                Button(language("保存")) { onAction(.rename, session) }
                    .disabled(management.trimmedName.isEmpty)
            }
            .alert(language("删除会话"), isPresented: Binding(
                get: { management.deletion != nil }, set: { if !$0 { management.deletion = nil } }
            ), presenting: management.deletion) { session in
                Button(language("取消"), role: .cancel) {}
                Button(language("确认删除"), role: .destructive) { onAction(.delete, session) }
            } message: { session in
                Text(language("「{title}」将从 Naro 中删除。")
                    .replacingOccurrences(of: "{title}", with: session.title.isEmpty ? language("未命名会话") : session.title))
            }
            .alert(language("操作失败"), isPresented: Binding(
                get: { management.problem != nil }, set: { if !$0 { management.problem = nil } }
            ), presenting: management.problem) { problem in
                Button(language("关闭"), role: .cancel) {}
                if let rename = problem.rename {
                    Button(language("重试")) { management.beginRename(rename.target, draft: rename.draft) }
                }
            } message: { problem in
                Text(language(problem.message))
            }
    }
}

extension View {
    func sessionManagementAlerts(
        _ management: SessionManagement, onAction: @escaping (SessionActionKind, ConversationTarget) -> Void
    ) -> some View {
        modifier(SessionManagementAlerts(management: management, onAction: onAction))
    }
}

private struct SessionContextSheet: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.dismiss) private var dismiss

    let context: JSON?
    let canCompact: Bool
    let onCommand: (String) -> Void

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    usageRow("已用", "used")
                    usageRow("上限", "limit")
                    usageRow("剩余", "remaining")
                } footer: {
                    Text(language("最近一次引擎报告"))
                }
                if canCompact {
                    Section {
                        Button(language("压缩上下文"), systemImage: "arrow.down.right.and.arrow.up.left") {
                            dismiss()
                            onCommand("/compact")
                        }
                    }
                }
            }
            .navigationTitle(language(SessionActionKind.context.rawValue))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(language("关闭")) { dismiss() }
                }
            }
        }
    }

    private func usageRow(_ label: String, _ key: String) -> some View {
        LabeledContent(language(label)) {
            Text(context?[key].optionalInt?.formatted() ?? language("引擎未报告"))
                .monospacedDigit()
        }
    }
}
