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
    @Environment(\.displayScale) private var displayScale
    @Environment(\.layoutDirection) private var layoutDirection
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
    @State private var memberPresentation: MemberPresentation?
    @State private var notice: String?
    @State private var sidebar: SessionSidebarPresentation
    @State private var orgChartSessions: Set<String> = []
    @State private var teamSwitcherWidth: CGFloat = 0
    @State private var teamSegmentImages = TeamSegmentImageCache()

    private enum TeamPane: Hashable { case master, org }

    private final class TeamSegmentImageCache {
        enum Content: Equatable {
            case master(name: String, provider: String, needsAttention: Bool)
            case org(title: String, status: SmartTeamOrgTabStatus, statusTitle: String, count: Int?)
        }

        struct Key: Equatable {
            let content: Content
            let width: CGFloat
            let colorScheme: ColorScheme
            let displayScale: CGFloat
            let layoutDirection: LayoutDirection
        }

        private struct Entry {
            let key: Key
            let selected: UIImage?
            let unselected: UIImage?
        }

        private var entries: [Entry] = []

        func image(for key: Key, selected: Bool, render: (Bool) -> UIImage?) -> UIImage? {
            if let entry = entries.first(where: { $0.key == key }) {
                return selected ? entry.selected : entry.unselected
            }
            // Render both weights before a pane change so the native slider can reuse them.
            let entry = Entry(key: key, selected: render(true), unselected: render(false))
            if entries.count == 16 { entries.removeFirst() }
            entries.append(entry)
            return selected ? entry.selected : entry.unselected
        }
    }

    private struct MemberPresentation {
        let route: SmartTeamMemberRoute
        let run: TeamRunSnapshot
        let dispatch: TeamWorkerDispatch
    }

    private enum Route: String, Identifiable {
        case devices, usage, git, workspace, teamTakeover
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
        let org = conversation.newConversation ? nil : conversation.teamOrg
        let showOrg = org != nil && orgChartSessions.contains(teamWorkspaceID)
        conversationPane(isVisible: !showOrg, hasTeam: org != nil)
        .overlay {
            if showOrg, let org {
                SmartTeamOrgChartView(
                    org: org, run: conversation.teamRun, store: conversation.helperStore,
                    masterAttention: masterAttention(in: org),
                    isInteractive: !sidebar.isOpen && route == nil && memberPresentation == nil && !settingsPresented,
                    onMaster: showMaster,
                    onSelectRole: { openMember($0) },
                    onLocateTask: { openMember($0, locator: $1) },
                    onNotice: { notice = $0 }
                )
                .id(teamWorkspaceID)
            }
        }
        .naroSafeAreaBar(edge: .top, spacing: 0) {
            VStack(spacing: 6) {
                topBar
                if let org { teamSwitcher(org, showOrg: showOrg) }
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
        .navigationDestination(isPresented: Binding(
            get: { memberPresentation != nil },
            set: { if !$0 { memberPresentation = nil } }
        )) {
            if let memberPresentation { memberPage(memberPresentation) }
        }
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
        .task(id: scenePhase) {
            guard scenePhase == .active else { return }
            while !Task.isCancelled && client.paired {
                if client.online { await client.collaborations.refresh() }
                try? await Task.sleep(for: .seconds(2))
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

    private func conversationPane(isVisible: Bool, hasTeam: Bool) -> some View {
        let canInteract = isVisible && !sidebar.isOpen && route == nil && memberPresentation == nil && !settingsPresented
        return ConversationView(
            model: conversation, directory: directory, inventory: inventory, target: target, running: inventory.running, pendingBehavior: pendingBehavior,
            staged: $staged, refreshRevision: refreshRevision,
            showLatestRevision: showLatestRevision,
            destination: destination,
            destinationTitle: projectTitle,
            isVisible: isVisible,
            canReadAttention: canInteract,
            sidebarSwipeEnabled: canInteract,
            onSidebarDrag: { sidebar.handleDrag($0, opening: true) },
            onShowTeamOrg: canInteract && hasTeam ? showTeamOrg : nil,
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
    }

    private func openMember(_ dispatchID: String, locator: SmartTeamTaskLocator? = nil) {
        guard let run = conversation.teamRun,
              let dispatch = run.dispatches.first(where: { $0.id == dispatchID && !$0.cleared }) else {
            notice = language("成员会话暂不可用", "Member conversation is unavailable", "メンバーの会話を利用できません")
            return
        }
        let route = SmartTeamMemberRoute(
            runID: run.id, dispatchID: dispatchID, locator: locator,
            scope: client.historyCacheScope, accessRevision: client.collaborations.accessRevision
        )
        memberPresentation = MemberPresentation(route: route, run: run, dispatch: dispatch)
    }

    private func memberPage(_ presentation: MemberPresentation) -> some View {
        SmartTeamMemberDetailView(
            route: presentation.route, run: presentation.run, dispatch: presentation.dispatch, directory: directory,
            inventory: inventory, pendingBehavior: pendingBehavior, onBack: { memberPresentation = nil },
            onOpenReference: { source, choice in
                memberPresentation = nil
                if source.address == client.address { select(choice) }
                else { directory.openReference(choice, on: source) }
            }
        )
    }

    private var teamWorkspaceID: String {
        conversation.sessionID.map { "conv:\($0)" } ?? target.id
    }

    private func showMaster() {
        orgChartSessions.remove(teamWorkspaceID)
    }

    private func showTeamOrg() {
        orgChartSessions.insert(teamWorkspaceID)
    }

    private func masterAttention(in org: LiveTeamOrg) -> SmartTeamLabels? {
        let status = org.manager.status
        if conversation.teamRun?.pendingPlan?.status == "pending" || conversation.approval != nil
            || status == "pending_approval" || status == "waiting_approval" { return .awaitingApproval }
        if conversation.question != nil || status == "waiting_user" || status == "waiting_answer" { return .awaitingAnswer }
        return nil
    }

    private func teamSwitcher(_ org: LiveTeamOrg, showOrg: Bool) -> some View {
        let attention = masterAttention(in: org)
        let status = SmartTeamOrgTabStatus.resolve(org)
        let orgTitle = language("团队架构", "Team structure", "チーム構成")
        let (statusTitle, count, statusColor, showsDot) = orgTabStatus(status)
        let spokenStatus = count.map { statusTitle + " " + $0.formatted() } ?? statusTitle
        let masterLabel = attention.map { org.manager.name + ", " + $0.localized(in: language) } ?? org.manager.name
        return Picker(orgTitle, selection: Binding(
            get: { showOrg ? TeamPane.org : .master },
            set: { pane in
                if pane == .org { showTeamOrg() }
                else { showMaster() }
            }
        )) {
            teamSegment(
                title: masterLabel, selected: !showOrg,
                content: .master(name: org.manager.name, provider: org.manager.provider, needsAttention: attention != nil)
            ) { selected in
                HStack(spacing: 5) {
                    ProviderLogo(provider: org.manager.provider, size: 14)
                    Text(org.manager.name)
                        .font(.system(size: 14, weight: selected ? .semibold : .medium))
                        .lineLimit(2)
                        .minimumScaleFactor(0.75)
                    if attention != nil { SmartTeamStatusDot(color: palette.warning) }
                }
            }
            .tag(TeamPane.master)
            .accessibilityIdentifier("team.tab.master")

            teamSegment(
                title: orgTitle + ", " + spokenStatus, selected: showOrg,
                content: .org(title: orgTitle, status: status, statusTitle: statusTitle, count: count)
            ) { selected in
                VStack(spacing: 1) {
                    Text(orgTitle)
                        .font(.system(size: 14, weight: selected ? .semibold : .medium))
                    HStack(spacing: 4) {
                        if showsDot { SmartTeamStatusDot(color: statusColor) }
                        Text(statusTitle)
                        if let count {
                            Text(count, format: .number)
                                .fontWeight(.semibold)
                                .padding(.horizontal, 5)
                                .background(statusColor.opacity(0.12), in: Capsule())
                        }
                    }
                    .font(.caption2)
                    .foregroundStyle(statusColor)
                }
                .lineLimit(1)
                .minimumScaleFactor(0.75)
            }
            .tag(TeamPane.org)
            .accessibilityIdentifier("team.tab.org")
        }
        .pickerStyle(.segmented)
        .controlSize(.large)
        .accessibilityIdentifier("team.switcher")
        .onGeometryChange(for: CGFloat.self, of: { $0.size.width }) { teamSwitcherWidth = $0 }
        .background {
            if #available(iOS 26, *), colorScheme == .dark {
                TeamSwitcherDarkAppearance()
            }
        }
        .naroGlass(
            in: Capsule(),
            tint: colorScheme == .dark ? .black.opacity(0.50) : nil,
            fallbackFill: palette.paper.opacity(0.92)
        )
        .frame(maxWidth: 448)
        .padding(.horizontal, 16)
    }

    @ViewBuilder private func teamSegment<Label: View>(
        title: String, selected: Bool, content: TeamSegmentImageCache.Content,
        @ViewBuilder label: (Bool) -> Label
    ) -> some View {
        let key = TeamSegmentImageCache.Key(
            content: content, width: teamSwitcherWidth, colorScheme: colorScheme,
            displayScale: displayScale, layoutDirection: layoutDirection
        )
        let image = teamSegmentImages.image(for: key, selected: selected) { selected in
            teamSegmentImage(label(selected), selected: selected)
        }
        if let image {
            Image(uiImage: image)
                .renderingMode(.original)
                .accessibilityLabel(title)
        } else {
            Text(title)
        }
    }

    private func teamSegmentImage(_ label: some View, selected: Bool) -> UIImage? {
        let renderer = ImageRenderer(
            content: label
                .foregroundStyle(selected ? palette.ink : palette.muted)
                // The native control adds its capsule insets around the image.
                .frame(height: 32)
                .environment(\.colorScheme, colorScheme)
                .environment(\.layoutDirection, layoutDirection)
        )
        renderer.scale = displayScale
        if teamSwitcherWidth > 0 {
            renderer.proposedSize.width = max(1, teamSwitcherWidth / 2 - 16)
        }
        return renderer.uiImage?.withRenderingMode(.alwaysOriginal)
    }

    private func orgTabStatus(_ status: SmartTeamOrgTabStatus) -> (title: String, count: Int?, color: Color, showsDot: Bool) {
        switch status {
        case .waiting(let count):
            (language("待处理", "Needs attention", "要対応"), count, palette.warning, true)
        case .completed:
            (language("已完成", "Completed", "完了"), nil, palette.online, true)
        case .working(let count):
            (language("\(count) 执行中", "\(count) working", "\(count) 件実行中"), nil, palette.accent, false)
        case .coordinating:
            (language("协调中", "Coordinating", "調整中"), nil, palette.muted, false)
        case .planning:
            (language("规划中", "Planning", "計画中"), nil, palette.muted, false)
        }
    }

    private func openActivityConversation(_ link: NaroActivityLink) {
        guard ConversationLiveActivities.deviceID(for: client.address) == link.deviceID else { return }
        activityLink = nil
        route = nil
        memberPresentation = nil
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
        showMaster()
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
        let teamName = conversation.effectiveTeam?.name ?? conversation.teamRun?.liveOrg?.teamName ?? ""
        let detail = [teamName, engine, projectTitle].filter { !$0.isEmpty }.joined(separator: " · ")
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
        case .teamTakeover:
            if let id = effective.sessionID {
                SmartTeamTakeoverSheet(model: conversation, conversationID: id).id(id)
            }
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
        inventory.readOnOpen(choice.target)
        if effective.sessionID != choice.target.sessionID
            || (effective.sessionID == nil && (effective.provider != choice.target.provider || target.id != choice.target.id)) {
            context = ConversationContext()
            renamedTitle = nil
            openConversation(choice.target)
        }
        conversation.acceptRunning(inventory.running, requestedAt: inventory.activityRequestedAt)
        archived = choice.archived
        if choice.turnID != nil || choice.searchTerm != nil {
            showMaster()
            staged = ConversationStaging(showTurnID: choice.turnID, searchTerm: choice.searchTerm)
        }
    }

    private var sessionMenu: some View {
        let current = effective
        let indexed = current.sessionID.flatMap { inventory.session(provider: current.provider, id: $0) }
        let isArchived = indexed?.archived ?? archived
        let canTakeOver = !isArchived && client.collaborationRemoteAccessAllowed != false
            && conversation.effectiveTeamID == nil && !inventory.isHelperSession(current)
        return SessionActionsMenu(
            inventory: inventory, target: current, archived: isArchived,
            busy: context.busy || conversation.submitting, context: context.usage,
            onAction: handleSessionAction,
            onCommand: { showMaster(); staged = ConversationStaging(prompt: $0) },
            onSetup: { showMaster(); staged = ConversationStaging(showSetup: true) },
            onWorkspace: { route = .workspace },
            onTeamTakeover: canTakeOver ? { route = .teamTakeover } : nil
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
                orgChartSessions.remove("conv:\(id)")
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

private struct TeamSwitcherDarkAppearance: UIViewRepresentable {
    func makeUIView(context: Context) -> Attachment {
        let view = Attachment()
        view.isUserInteractionEnabled = false
        return view
    }

    func updateUIView(_ view: Attachment, context: Context) {}

    static func dismantleUIView(_ view: Attachment, coordinator: ()) {
        view.restoreAppearance()
    }

    final class Attachment: UIView {
        private weak var picker: UISegmentedControl?
        private var originalSelection: UIColor?

        override func layoutSubviews() {
            super.layoutSubviews()
            guard picker == nil, window != nil else { return }
            // The SwiftUI picker retains its UIKit control and native selection gesture.
            var ancestor = superview
            while let view = ancestor {
                if let control = teamPicker(in: view) {
                    picker = control
                    originalSelection = control.selectedSegmentTintColor
                    control.selectedSegmentTintColor = UIColor(white: 1, alpha: 0.10)
                    return
                }
                ancestor = view.superview
            }
        }

        private func teamPicker(in view: UIView) -> UISegmentedControl? {
            if let control = view as? UISegmentedControl, control.accessibilityIdentifier == "team.switcher" {
                return control
            }
            for child in view.subviews {
                if let control = teamPicker(in: child) { return control }
            }
            return nil
        }

        func restoreAppearance() {
            picker?.selectedSegmentTintColor = originalSelection
        }
    }
}
