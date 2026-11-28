import Observation
import SwiftUI
import UIKit

@Observable
private final class SidebarDragPosition {
    var distance: CGFloat?
}

struct ConnectedHome: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    let client: NaroClient
    let directory: DeviceDirectory
    let pendingBehavior: String
    let settingsPresented: Bool
    let openSettings: () -> Void

    @State private var inventory: SessionInventory
    @State private var target: ConversationTarget
    @State private var context = ConversationContext()
    @State private var staged: ConversationStaging?
    @State private var archived = false
    @State private var renamedTitle: String?
    @State private var refreshRevision = 0
    @State private var route: Route?
    @State private var notice: String?
    @State private var sidebarOpen = false
    @State private var sidebarWidth: CGFloat = 0
    @State private var sidebarDrag = SidebarDragPosition()

    private enum Route: String, Identifiable {
        case destination, devices, usage, git, workspace
        var id: Self { self }
    }

    init(
        client: NaroClient, directory: DeviceDirectory, pendingBehavior: String,
        settingsPresented: Bool, openSettings: @escaping () -> Void
    ) {
        self.client = client
        self.directory = directory
        self.pendingBehavior = pendingBehavior
        self.settingsPresented = settingsPresented
        self.openSettings = openSettings
        let inventory = SessionInventory(client: client)
        _inventory = State(initialValue: inventory)
        let destination = inventory.defaultDestination(provider: "codex")
        _target = State(initialValue: ConversationTarget(
            id: UUID().uuidString, provider: destination.provider, cwd: destination.cwd, projectID: destination.projectID
        ))
    }

    var body: some View {
        NavigationStack {
            VStack(spacing: 0) {
                topBar
                if !client.online {
                    Label(language("电脑未连接"), systemImage: "wifi.slash")
                        .font(.footnote.weight(.medium))
                        .foregroundStyle(.secondary)
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, 8)
                        .background(.thinMaterial)
                        .accessibilityIdentifier("home.offline")
                }
                ConversationView(
                    client: client, target: target, running: inventory.running, pendingBehavior: pendingBehavior,
                    staged: $staged, refreshRevision: refreshRevision,
                    destinationTitle: projectTitle,
                    sidebarSwipeEnabled: !sidebarOpen && route == nil && !settingsPresented,
                    onSidebarDrag: { handleSidebarDrag($0, opening: true) },
                    onChooseDestination: { route = .destination },
                    onChooseProvider: changeProvider,
                    onChange: { await inventory.poll() },
                    onSession: { session in
                        inventory.remember(SessionDestination(
                            provider: target.provider,
                            cwd: session["cwd"].optionalString ?? effective.cwd,
                            projectID: session["project_id"].optionalString ?? effective.projectID
                        ))
                    },
                    onContext: { context = $0 }
                )
                .id(target.id)
            }
            .background(palette.canvas.ignoresSafeArea())
            .toolbar(.hidden, for: .navigationBar)
            .sheet(item: $route, content: sheet)
            .overlay(alignment: .top) {
                if let notice {
                    Button { self.notice = nil } label: {
                        Label(language(notice), systemImage: "checkmark.circle.fill")
                            .font(.subheadline.weight(.medium))
                            .padding(12)
                            .background(.regularMaterial, in: Capsule())
                            .padding(.top, 8)
                            .padding(.horizontal, 12)
                    }
                    .buttonStyle(.plain)
                    .accessibilityHint(language("点按关闭", "Tap to dismiss", "タップして閉じる"))
                    .task(id: notice) {
                        try? await Task.sleep(for: .seconds(3))
                        if !Task.isCancelled { self.notice = nil }
                    }
                }
            }
            .accessibilityHidden(sidebarOpen)
        }
        .overlay(alignment: .leading) { sidebarOverlay }
        .tint(palette.accent)
        .task {
            await inventory.refresh()
        }
        .task(id: scenePhase) {
            guard scenePhase == .active else { return }
            await directory.refresh(client)
            while !Task.isCancelled && client.paired {
                if client.online {
                    await inventory.poll()
                } else {
                    await directory.refresh(client)
                }
                try? await Task.sleep(for: .seconds(client.online ? 2 : 4))
            }
        }
        .onChange(of: (context.sessionID ?? target.sessionID).flatMap { inventory.session(provider: target.provider, id: $0)?.target.title }) { _, title in
            if title == renamedTitle { renamedTitle = nil }
        }
        .onChange(of: inventory.finished.first?["id"].optionalString) { _, _ in
            guard !context.busy, let id = effective.sessionID,
                  inventory.finished.contains(where: {
                      $0["session_id"].string == id && $0["provider"].string == effective.provider
                  }) else { return }
            refreshRevision += 1
        }
    }

    private var sidebarOverlay: some View {
        GeometryReader { available in
            let width = Self.sidebarWidth(in: available.size.width)
            let distance = min(width, max(0, sidebarDrag.distance ?? (sidebarOpen ? width : 0)))
            let progress = width > 0 ? distance / width : 0
            ZStack(alignment: .leading) {
                palette.backdrop
                    .opacity(progress)
                    .ignoresSafeArea()
                    .onTapGesture { setSidebar(open: false) }
                    .accessibilityHidden(true)
                SessionSidebar(
                    inventory: inventory, current: effective, online: client.online, isPresented: sidebarOpen,
                    onClose: { setSidebar(open: false) },
                    onSelect: select, onNew: startNew,
                    onUsage: { openSidebarTool(.usage) },
                    onSettings: openSettings,
                    onDevices: { openSidebarTool(.devices) }
                )
                .frame(width: width)
                .shadow(color: .black.opacity(progress * (colorScheme == .dark ? 0.31 : 0.10)), radius: 20, x: 12)
                .offset(x: distance - width)
                .accessibilityHidden(!sidebarOpen)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
        }
        .onGeometryChange(for: CGFloat.self) { proxy in
            Self.sidebarWidth(in: proxy.size.width)
        } action: { width in
            sidebarWidth = width
        }
        .background {
            ConversationSidebarSwipe(
                enabled: sidebarOpen && route == nil && !settingsPresented, direction: .left, target: .container,
                onDrag: { handleSidebarDrag($0, opening: false) }
            )
        }
        .allowsHitTesting(sidebarOpen)
    }

    private static func sidebarWidth(in viewportWidth: CGFloat) -> CGFloat {
        min(viewportWidth * 0.88, 336)
    }

    private func handleSidebarDrag(_ drag: ConversationSidebarDrag, opening: Bool) {
        guard sidebarOpen != opening else { return }
        let settle = Animation.snappy(duration: 0.30, extraBounce: 0)
        switch drag {
        case .changed(let distance):
            sidebarDrag.distance = opening ? distance : sidebarWidth - distance
        case .ended(let distance, let velocity):
            guard sidebarDrag.distance != nil else { return }
            let traveled = min(sidebarWidth, max(0, distance))
            let momentum = min(sidebarWidth / 2, max(-sidebarWidth / 2, velocity * 0.18))
            let completionDistance = opening ? min(80, sidebarWidth * 0.28) : sidebarWidth / 2
            let completed = sidebarWidth > 0 && traveled >= 24 && traveled + momentum >= completionDistance
            setSidebar(open: completed ? opening : !opening, animation: settle)
        case .cancelled:
            guard sidebarDrag.distance != nil else { return }
            setSidebar(open: !opening, animation: settle)
        }
    }

    private func setSidebar(open: Bool, animation: Animation = .easeOut(duration: 0.26)) {
        guard open != sidebarOpen || sidebarDrag.distance != nil else { return }
        if open && !sidebarOpen {
            _ = UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
        }
        withAnimation(reduceMotion ? nil : animation) {
            sidebarOpen = open
            sidebarDrag.distance = nil
        }
    }

    private func openSidebarTool(_ tool: Route) {
        setSidebar(open: false)
        route = tool
    }

    private var effective: ConversationTarget {
        var selection = target
        selection.sessionID = context.sessionID ?? target.sessionID
        if !context.cwd.isEmpty { selection.cwd = context.cwd }
        selection.projectID = context.session?["project_id"].optionalString ?? target.projectID
        let indexedTitle = selection.sessionID.flatMap { inventory.session(provider: target.provider, id: $0)?.target.title }
        selection.title = renamedTitle ?? indexedTitle ?? context.session?["title"].optionalString ?? target.title
        return selection
    }

    private var destination: SessionDestination {
        if effective.cwd.isEmpty && effective.projectID == nil {
            return inventory.defaultDestination(provider: target.provider)
        }
        return SessionDestination(provider: target.provider, cwd: effective.cwd, projectID: effective.projectID)
    }

    private var projectTitle: String {
        inventory.projectTitle(projectID: effective.projectID, cwd: effective.cwd, provider: effective.provider)
    }

    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }

    private var topBar: some View {
        HStack(spacing: 5) {
            headerButton(language("打开会话列表"), icon: "line.3.horizontal", id: "home.sessions") {
                setSidebar(open: true)
            }
            header
                .padding(.horizontal, 5)
                .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
            if !effective.cwd.isEmpty {
                headerButton(language("Git 管理"), icon: "git", id: "home.git") {
                    route = .git
                }
            }
            if effective.sessionID != nil { sessionMenu }
            headerButton(language("新建会话"), icon: "plus", id: "home.new") {
                startNew(destination)
            }
        }
        .padding(.horizontal, 8)
        .frame(minHeight: 56)
        .background(alignment: .top) { palette.paper.ignoresSafeArea(edges: .top) }
        .overlay(alignment: .bottom) { Rectangle().fill(palette.line).frame(height: 1) }
    }

    private func headerButton(_ title: String, icon: String, id: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Group {
                switch icon {
                case "line.3.horizontal":
                    VStack(alignment: .leading, spacing: 5) {
                        Capsule().frame(width: 16, height: 1.7)
                        Capsule().frame(width: 12, height: 1.7)
                    }
                    .foregroundStyle(palette.ink)
                case "git":
                    gitGlyph
                        .frame(width: 34, height: 32)
                        .background(RoundedRectangle(cornerRadius: 9).strokeBorder(palette.line))
                default:
                    Image(systemName: icon)
                        .font(.system(size: 19, weight: .medium))
                        .foregroundStyle(palette.ink)
                }
            }
            .frame(width: 44, height: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(title)
        .accessibilityIdentifier(id)
    }

    private var gitGlyph: some View {
        // Use the same 16-point path as the mobile web Git button.
        Path { path in
            path.addEllipse(in: CGRect(x: 2.75, y: 1.75, width: 3.5, height: 3.5))
            path.addEllipse(in: CGRect(x: 2.75, y: 10.75, width: 3.5, height: 3.5))
            path.addEllipse(in: CGRect(x: 9.75, y: 3.75, width: 3.5, height: 3.5))
            path.move(to: CGPoint(x: 4.5, y: 5.25))
            path.addLine(to: CGPoint(x: 4.5, y: 10.75))
            path.move(to: CGPoint(x: 11.5, y: 7.25))
            path.addLine(to: CGPoint(x: 11.5, y: 8.85))
            path.addCurve(
                to: CGPoint(x: 9.6, y: 10.75),
                control1: CGPoint(x: 11.5, y: 9.9),
                control2: CGPoint(x: 10.65, y: 10.75)
            )
            path.addLine(to: CGPoint(x: 6.25, y: 10.75))
        }
        .stroke(palette.muted, style: StrokeStyle(lineWidth: 1.45, lineCap: .round, lineJoin: .round))
        .frame(width: 16, height: 16)
        .accessibilityHidden(true)
    }

    private var header: some View {
        let isDraft = effective.sessionID == nil && !context.busy
        let engine = SessionInventory.providerName(effective.provider)
        let title = isDraft || effective.sessionID == nil && effective.title.isEmpty
            ? "Naro"
            : effective.title.isEmpty ? language("未命名会话") : effective.title
        let detail = [engine, projectTitle].filter { !$0.isEmpty }.joined(separator: " · ")
        return VStack(alignment: .leading, spacing: 2) {
            Text(title)
                .font(.system(size: 16, weight: .semibold))
                .lineLimit(1)
                .truncationMode(.tail)
                .foregroundStyle(palette.ink)
                .accessibilityAddTraits(.isHeader)
                .accessibilityIdentifier("home.title")
            if !isDraft {
                Text(detail)
                    .font(.caption)
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .foregroundStyle(palette.muted)
            }
        }
        .frame(minWidth: 0, maxWidth: .infinity, minHeight: 44, alignment: .leading)
        .clipped()
    }

    @ViewBuilder private func sheet(_ route: Route) -> some View {
        switch route {
        case .destination:
            SessionDestinationPicker(inventory: inventory, selection: destination) { next in
                if effective.sessionID == nil && !context.busy {
                    applyDestination(next)
                } else {
                    startNew(next)
                }
            }
        case .devices:
            DeviceList(directory: directory)
        case .usage:
            toolSheet { UsageView(client: client, initialProvider: effective.provider) }
        case .git:
            toolSheet { GitWorkspaceView(client: client, cwd: effective.cwd, provider: effective.provider, model: context.model) }
        case .workspace:
            toolSheet { WorkspaceView(client: client, initialPath: effective.cwd, provider: effective.provider, inventory: inventory) }
        }
    }

    private func toolSheet<Content: View>(@ViewBuilder content: () -> Content) -> some View {
        NavigationStack {
            content()
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) {
                        Button(language("关闭"), systemImage: "xmark") { route = nil }
                            .labelStyle(.iconOnly)
                    }
                }
        }
    }

    private func startNew(_ destination: SessionDestination) {
        inventory.remember(destination)
        context = ConversationContext()
        archived = false
        renamedTitle = nil
        staged = nil
        target = ConversationTarget(
            id: UUID().uuidString, provider: destination.provider, cwd: destination.cwd, projectID: destination.projectID
        )
    }

    private func changeProvider(_ provider: String) {
        guard effective.sessionID == nil, !context.busy, provider != target.provider else { return }
        let current = destination
        let project = provider == "codex"
            ? current.projectID ?? inventory.uniqueProject(for: current.cwd)?.id
            : nil
        applyDestination(SessionDestination(provider: provider, cwd: current.cwd, projectID: project))
    }

    private func applyDestination(_ next: SessionDestination) {
        inventory.remember(next)
        var updated = target
        updated.provider = next.provider
        updated.cwd = next.cwd
        updated.projectID = next.projectID
        target = updated
    }

    private func select(_ choice: SessionChoice) {
        if effective.sessionID != choice.target.sessionID || target.provider != choice.target.provider
            || effective.sessionID == nil && target.id != choice.target.id {
            context = ConversationContext()
            renamedTitle = nil
            target = choice.target
        }
        archived = choice.archived
        if choice.turnID != nil || choice.searchTerm != nil {
            staged = ConversationStaging(showTurnID: choice.turnID, searchTerm: choice.searchTerm)
        }
    }

    private var sessionMenu: some View {
        SessionActionsMenu(
            client: client, inventory: inventory, target: effective, archived: archived,
            busy: context.busy || inventory.isNativeBusy(effective), context: context.usage,
            onSelect: select, onNew: startNew,
            onRename: { renamedTitle = $0 },
            onArchiveChange: { archived = $0 },
            onCommand: { staged = ConversationStaging(prompt: $0) },
            onSetup: { staged = ConversationStaging(showSetup: true) },
            onRefresh: { refreshRevision += 1 },
            onNotice: { notice = $0 },
            onWorkspace: { route = .workspace }
        )
    }
}
