import SwiftUI

struct DeviceConversationSnapshot {
    let scope: String
    let inventory: SessionInventory
    let target: ConversationTarget
    let conversation: ConversationModel
    let recent: [ConversationModel]
    let context: ConversationContext
    let archived: Bool
    let title: String?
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
    @Binding var activityLink: NaroActivityLink?
    let liveActivities: ConversationLiveActivities
    let openSettings: () -> Void

    @State private var pairingScope: String?
    @State private var inventory: SessionInventory
    @State private var target: ConversationTarget
    @State private var conversation: ConversationModel
    @State private var recentConversations: [ConversationModel] = []
    @State private var context = ConversationContext()
    @State private var staged: ConversationStaging?
    @State private var archived = false
    @State private var renamedTitle: String?
    @State private var refreshRevision = 0
    @State private var showLatestRevision = 0
    @State private var route: Route?
    @State private var notice: String?
    @State private var sidebar: SessionSidebarPresentation

    private enum Route: String, Identifiable {
        case devices, usage, git, workspace
        var id: Self { self }
    }

    init(
        client: NaroClient, directory: DeviceDirectory, pendingBehavior: String,
        settingsPresented: Bool, activityLink: Binding<NaroActivityLink?>,
        liveActivities: ConversationLiveActivities, openSettings: @escaping () -> Void
    ) {
        self.client = client
        self.directory = directory
        self.pendingBehavior = pendingBehavior
        self.settingsPresented = settingsPresented
        self._activityLink = activityLink
        self.liveActivities = liveActivities
        self.openSettings = openSettings
        _pairingScope = State(initialValue: client.historyCacheScope)
        let saved = directory.workspaces[client.address].flatMap {
            $0.inventory.client === client && $0.scope == client.historyCacheScope ? $0 : nil
        }
        let inventory = saved?.inventory ?? SessionInventory(client: client)
        _inventory = State(initialValue: inventory)
        _sidebar = State(initialValue: SessionSidebarPresentation(inventory: inventory, open: directory.openingSessionsFor == client.address))
        let configured = NewSessionDefaults.load(for: client.address)
        let destination = inventory.defaultDestination(provider: configured.engine ?? "codex")
        let target = saved?.target ?? ConversationTarget(
            id: UUID().uuidString, provider: destination.provider, cwd: destination.cwd, projectID: destination.projectID
        )
        _target = State(initialValue: target)
        _conversation = State(initialValue: saved?.conversation ?? Self.makeConversation(
            target, client: client, directory: directory, inventory: inventory, liveActivities: liveActivities
        ))
        _recentConversations = State(initialValue: saved?.recent ?? [])
        _context = State(initialValue: saved?.context ?? ConversationContext())
        _archived = State(initialValue: saved?.archived ?? false)
        _renamedTitle = State(initialValue: saved?.title)
    }

    var body: some View {
        ConversationView(
            model: conversation, directory: directory, inventory: inventory, target: target, running: inventory.running, pendingBehavior: pendingBehavior,
            staged: $staged, refreshRevision: refreshRevision,
            showLatestRevision: showLatestRevision,
            destination: destination,
            destinationTitle: projectTitle,
            canReadAttention: !sidebar.isOpen && route == nil && !settingsPresented,
            sidebarSwipeEnabled: !sidebar.isOpen && route == nil && !settingsPresented,
            onSidebarDrag: { sidebar.handleDrag($0, opening: true) },
            onChooseDestination: applyDestination,
            onSession: { session in
                inventory.remember(SessionDestination(
                    provider: conversation.destination.provider,
                    cwd: session["cwd"].optionalString ?? effective.cwd,
                    projectID: session["project_id"].optionalString ?? effective.projectID
                ))
            },
            onOpenReference: { source, choice in
                if source.address == client.address {
                    select(choice)
                } else {
                    directory.openReference(choice, on: source)
                }
            },
            onContext: { context = $0 }
        )
        .id(target.id)
        .naroSafeAreaBar(edge: .top, spacing: 0) {
            VStack(spacing: 6) {
                topBar
                if !client.online {
                    Label(language("电脑未连接"), systemImage: "wifi.slash")
                        .font(.footnote.weight(.medium))
                        .foregroundStyle(palette.danger)
                        .padding(.horizontal, 14)
                        .padding(.vertical, 7)
                        .naroGlass(
                            in: Capsule(),
                            tint: palette.danger.opacity(0.14),
                            fallbackFill: palette.dangerSurface,
                            fallbackStroke: palette.danger.opacity(0.25)
                        )
                        .accessibilityIdentifier("home.offline")
                }
            }
            .padding(.bottom, 4)
        }
        .background(NaroAmbientBackdrop(lightBaseColor: palette.paper, intensity: 0.75))
        .toolbar(.hidden, for: .navigationBar)
        .sheet(item: $route, content: sheet)
        .overlay(alignment: .top) {
            if let notice {
                Button { self.notice = nil } label: {
                    Label(language(notice), systemImage: "checkmark.circle.fill")
                        .font(.subheadline.weight(.medium))
                        .foregroundStyle(palette.ink)
                        .symbolRenderingMode(.hierarchical)
                        .padding(.horizontal, 16)
                        .padding(.vertical, 11)
                        .naroGlass(
                            in: Capsule(),
                            interactive: true,
                            tint: palette.accent.opacity(0.14),
                            fallbackStroke: palette.line
                        )
                        .padding(.top, 10)
                        .padding(.horizontal, 12)
                }
                .buttonStyle(.plain)
                .transition(.move(edge: .top).combined(with: .opacity))
                .accessibilityHint(language("点按关闭", "Tap to dismiss", "タップして閉じる"))
                .task(id: notice) {
                    try? await Task.sleep(for: .seconds(3))
                    if !Task.isCancelled { self.notice = nil }
                }
            }
        }
        .animation(reduceMotion ? nil : .snappy(duration: 0.28), value: notice)
        .accessibilityHidden(sidebar.isOpen)
        .overlay(alignment: .leading) { sidebarOverlay }
        .tint(palette.accent)
        .onAppear {
            if directory.openingSessionsFor == client.address { directory.openingSessionsFor = nil }
            if let reference = directory.openingReference, reference.address == client.address {
                directory.openingReference = nil
                setSidebar(open: false)
                select(reference.choice)
            }
        }
        .onDisappear {
            guard let scope = pairingScope, scope == client.historyCacheScope, client.paired,
                  directory.devices.contains(where: { $0.address == client.address }),
                  client.address.path == "/" || directory.account != nil else { return }
            directory.workspaces[client.address] = DeviceConversationSnapshot(
                scope: scope, inventory: inventory,
                target: conversation.newConversation ? conversation.destination : target, conversation: conversation,
                recent: recentConversations, context: context, archived: archived, title: renamedTitle
            )
        }
        .onChange(of: directory.pendingPairing) { _, pending in
            if pending != nil { route = .devices }
        }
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
                      ($0["conversation_id"].optionalString ?? $0["session_id"].optionalString) == id
                  }) else { return }
            refreshRevision += 1
        }
        .onChange(of: activityLink, initial: true) { _, link in
            if let link { openActivityConversation(link) }
        }
    }

    private func openActivityConversation(_ link: NaroActivityLink) {
        guard ConversationLiveActivities.deviceID(for: client.address) == link.deviceID else { return }
        activityLink = nil
        route = nil
        setSidebar(open: false)
        if let taskID = link.taskID, let run = inventory.running.first(where: {
            $0["id"].string == taskID && $0["provider"].string == link.engine
        }), let choice = inventory.activeChoice(run) {
            select(choice)
        } else if let sessionID = link.sessionID {
            select(inventory.session(provider: link.engine, id: sessionID) ?? SessionChoice(target: ConversationTarget(
                id: "conv:\(sessionID)", provider: link.engine, sessionID: sessionID
            )))
        } else if let taskID = link.taskID, context.runID != taskID {
            select(SessionChoice(target: ConversationTarget(
                id: "run:\(taskID)", provider: link.engine, initialRunID: taskID
            )))
        }
    }

    private var sidebarOverlay: some View {
        SessionSidebarOverlay(sidebar: SessionSidebar(
            inventory: inventory, directory: directory, current: effective, presentation: sidebar,
            currentBusy: context.busy || conversation.submitting,
            onClose: { setSidebar(open: false, feedback: true) },
            onSelect: { choice in
                if choice.turnID == nil, choice.searchTerm == nil,
                   choice.target.initialRunID != nil || inventory.attention(for: choice.target)?.receipt != nil {
                    showLatestRevision += 1
                }
                select(choice)
                setSidebar(open: false)
            },
            onNew: { destination in
                startNew(destination)
                setSidebar(open: false)
            },
            onSessionAction: handleSessionAction,
            onUsage: { openSidebarTool(.usage) },
            onSettings: openSettings,
            onDevices: { openSidebarTool(.devices) }
        ))
        .ignoresSafeArea(.container)
        .background {
            ConversationSidebarSwipe(
                enabled: sidebar.isOpen && route == nil && !settingsPresented, direction: .left, target: .container,
                onDrag: { sidebar.handleDrag($0, opening: false) }
            )
        }
        .allowsHitTesting(sidebar.isOpen && !settingsPresented && route == nil)
        .accessibilityHidden(!sidebar.isOpen || settingsPresented || route != nil)
    }

    private func setSidebar(open: Bool, feedback: Bool = false) {
        sidebar.setOpen(open, feedback: feedback)
    }

    private func openSidebarTool(_ tool: Route) {
        setSidebar(open: false)
        route = tool
    }

    private var effective: ConversationTarget {
        var selection = target
        selection.provider = conversation.destination.provider
        selection.sessionID = conversation.sessionID ?? target.sessionID
        if !context.cwd.isEmpty { selection.cwd = context.cwd }
        selection.projectID = context.session?["project_id"].optionalString ?? target.projectID
        let indexedTitle = selection.sessionID.flatMap { inventory.session(provider: selection.provider, id: $0)?.target.title }
        selection.title = renamedTitle ?? indexedTitle ?? context.session?["title"].optionalString
            ?? conversation.localConversationTitle ?? target.title
        return selection
    }

    private var destination: SessionDestination {
        if effective.cwd.isEmpty && effective.projectID == nil {
            return inventory.defaultDestination(provider: effective.provider)
        }
        return SessionDestination(provider: effective.provider, cwd: effective.cwd, projectID: effective.projectID)
    }

    private var projectTitle: String {
        inventory.projectTitle(projectID: effective.projectID, cwd: effective.cwd, provider: effective.provider)
    }

    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }

    private var topBar: some View {
        NaroGlassContainer(spacing: 2) {
            HStack(spacing: 8) {
                headerButton(language("打开会话列表"), icon: "line.3.horizontal", id: "home.sessions") {
                    setSidebar(open: true, feedback: true)
                }
                header
                    .padding(.horizontal, 6)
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
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .frame(minHeight: 56)
    }

    private func headerButton(
        _ title: String,
        icon: String,
        id: String,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            Group {
                switch icon {
                case "line.3.horizontal":
                    VStack(alignment: .leading, spacing: 5) {
                        Capsule().frame(width: 16, height: 1.8)
                        Capsule().frame(width: 11, height: 1.8)
                    }
                    .foregroundStyle(palette.ink)
                case "git":
                    gitGlyph
                default:
                    Image(systemName: icon)
                        .font(.system(size: 18, weight: .semibold))
                        .foregroundStyle(palette.ink)
                }
            }
            .frame(width: 44, height: 44)
            .naroGlass(
                in: Circle(),
                interactive: true,
                fallbackFill: palette.paper,
                fallbackStroke: palette.line
            )
            .contentShape(Circle())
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
        .stroke(palette.ink, style: StrokeStyle(lineWidth: 1.5, lineCap: .round, lineJoin: .round))
        .frame(width: 16, height: 16)
        .accessibilityHidden(true)
    }

    private var header: some View {
        let isDraft = effective.sessionID == nil && conversation.localConversationTitle == nil
            && !context.busy && !target.id.hasPrefix("run:")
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
                HStack(spacing: 4) {
                    ProviderLogo(provider: effective.provider, size: 11)
                    Text(detail)
                        .lineLimit(1)
                        .truncationMode(.tail)
                }
                .font(.caption)
                .foregroundStyle(palette.muted)
            }
        }
        .frame(minWidth: 0, maxWidth: .infinity, minHeight: 44, alignment: .leading)
        .clipped()
    }

    @ViewBuilder private func sheet(_ route: Route) -> some View {
        switch route {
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
        let configured = NewSessionDefaults.load(for: client.address)
        let provider = configured.engine ?? destination.provider
        inventory.remember(destination)
        context = ConversationContext()
        archived = false
        renamedTitle = nil
        staged = nil
        openConversation(ConversationTarget(
            id: UUID().uuidString, provider: provider, cwd: destination.cwd, projectID: destination.projectID
        ))
    }

    private static func makeConversation(
        _ target: ConversationTarget, client: NaroClient, directory: DeviceDirectory,
        inventory: SessionInventory, liveActivities: ConversationLiveActivities
    ) -> ConversationModel {
        ConversationModel(client: client, target: target, inventory: inventory,
                          onChange: { [weak inventory] in await inventory?.poll() }, onLiveActivity: { [weak directory] event in
            let hostName = directory?.devices.first { $0.address == client.address }?.name
            liveActivities.handle(event, client: client, hostName: hostName)
        }) {
            guard UIApplication.shared.applicationState == .active else { return }
            UINotificationFeedbackGenerator().notificationOccurred(.success)
        }
    }

    private func openConversation(_ next: ConversationTarget) {
        func matches(_ model: ConversationModel) -> Bool {
            if next.id == model.destination.id { return true }
            if let id = next.sessionID, !id.isEmpty, id == model.sessionID { return true }
            return model.destination.provider == next.provider
                && (next.initialRunID.map { $0 == model.runID } ?? false)
        }
        if matches(conversation) {
            target = next
            return
        }
        let cached = inventory.localConversation(for: next) ?? recentConversations.last(where: matches)
        recentConversations.removeAll(where: matches)
        if conversation.sessionID != nil || conversation.runID != nil || conversation.submitting {
            recentConversations.append(conversation)
            if recentConversations.count > 8 { recentConversations.removeFirst() }
        }
        conversation = cached ?? Self.makeConversation(
            next, client: client, directory: directory, inventory: inventory, liveActivities: liveActivities
        )
        target = next
    }

    private func applyDestination(_ next: SessionDestination) {
        guard conversation.newConversation else { return }
        inventory.remember(next)
        var updated = target
        updated.cwd = next.cwd
        updated.projectID = next.projectID
        target = updated
    }

    private func select(_ choice: SessionChoice) {
        if effective.sessionID != choice.target.sessionID
            || (effective.sessionID == nil && (effective.provider != choice.target.provider || target.id != choice.target.id)) {
            context = ConversationContext()
            renamedTitle = nil
            openConversation(choice.target)
        }
        conversation.acceptRunning(inventory.running, requestedAt: inventory.activityRequestedAt)
        archived = choice.archived
        if choice.turnID != nil || choice.searchTerm != nil {
            staged = ConversationStaging(showTurnID: choice.turnID, searchTerm: choice.searchTerm)
        }
    }

    private var sessionMenu: some View {
        let current = effective
        let indexed = current.sessionID.flatMap { inventory.session(provider: current.provider, id: $0) }
        return SessionActionsMenu(
            inventory: inventory, target: current, archived: indexed?.archived ?? archived,
            busy: context.busy || conversation.submitting, context: context.usage,
            onAction: handleSessionAction,
            onCommand: { staged = ConversationStaging(prompt: $0) },
            onSetup: { staged = ConversationStaging(showSetup: true) },
            onWorkspace: { route = .workspace }
        )
    }

    private func handleSessionAction(_ session: ConversationTarget, _ kind: SessionActionKind, _ result: JSON) {
        guard let id = session.sessionID else { return }
        let selected = effective.sessionID == id
        switch kind {
        case .rename:
            if selected { renamedTitle = result["title"].optionalString }
            notice = language("会话名称已更新")
        case .archive, .delete:
            if selected {
                startNew(SessionDestination(provider: session.provider, cwd: session.cwd, projectID: session.projectID))
            }
            if kind == .delete {
                recentConversations.removeAll { $0.sessionID == id }
            }
            notice = language(kind == .archive ? "会话已归档" : "会话已删除")
        case .unarchive:
            if selected { archived = false }
            notice = language("会话已恢复")
        case .context:
            break
        }
    }
}
