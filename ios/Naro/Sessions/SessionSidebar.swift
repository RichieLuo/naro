import SwiftUI

struct SessionSidebar: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.timeZone) private var timeZone
    @FocusState private var searching: Bool

    let inventory: SessionInventory
    let directory: DeviceDirectory
    let current: ConversationTarget
    let presentation: SessionSidebarPresentation
    let currentBusy: Bool
    let onClose: () -> Void
    let onSelect: (SessionChoice) -> Void
    let onNew: (SessionDestination) -> Void
    let onSessionAction: (ConversationTarget, SessionActionKind, JSON) -> Void
    let onUsage: () -> Void
    let onSettings: () -> Void
    let onDevices: () -> Void

    @State private var deviceIssue: String?
    @State private var query = ""
    @State private var pullRefresh: (archived: Bool, id: UUID)?
    @State private var searchExpanded = false
    @State private var expanded: [String: Bool] = [:]
    @State private var pendingCollapse: (expansionID: String, anchorID: String, revision: Int)?
    @State private var revealCurrentOnOpen = false
    @State private var searchStarted = false
    @State private var searchLoading = false
    @State private var searchArchived = false
    @State private var searchHits: [JSON] = []
    @State private var searchCursor: String?
    @State private var searchError: String?
    @State private var searchRevision = 0
    @State private var openingHit: String?
    @State private var hitTask: Task<Void, Never>?
    @State private var management = SessionManagement()

    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }
    private var selectionColor: Color { palette.accent.opacity(colorScheme == .dark ? 0.22 : 0.13) }

    var body: some View {
        let runs = runningChoices
        let groups = inventory.groups(query: query, running: runs)
        let runningBySession = Dictionary(runs.map { ($0.target.id, $0) }, uniquingKeysWith: { first, _ in first })
        let unlisted = inventory.showingArchive ? [] : inventory.unlistedAttention(
            provider: "all", query: query, runningIDs: Set(runningBySession.keys)
        )
        let showsFullTextSearch = !searchTerm.isEmpty
        let loadingEmptyList = inventory.loadingInitialList && pullRefresh?.archived != inventory.showingArchive
            && groups.isEmpty && unlisted.isEmpty && !showsFullTextSearch

        VStack(spacing: 9) {
            if searchExpanded {
                HStack(spacing: 8) {
                    searchField.onAppear { searching = true }
                    headerButton("xmark", language("取消搜索", "Cancel search", "検索を終了"), "sessions.cancelSearch") {
                        searching = false
                        query = ""
                        searchExpanded = false
                    }
                }
            } else {
                brand
                if UIDevice.current.userInterfaceIdiom != .phone { searchField }
            }
            deviceTabs
            Picker(language("会话列表"), selection: Binding(
                get: { inventory.showingArchive },
                set: { show in Task { await inventory.showArchive(show) } }
            )) {
                Text(language("项目")).tag(false)
                Text(language("已归档")).tag(true)
            }
            .pickerStyle(.segmented)
            .accessibilityIdentifier("sessions.scope")
            sessionList(groups, runningBySession: runningBySession, unlisted: unlisted, loading: loadingEmptyList)
                .id(inventory.showingArchive)
                .naroSoftScrollEdges(.all)
                .refreshable {
                    let id = UUID()
                    pullRefresh = (inventory.showingArchive, id)
                    defer { if pullRefresh?.id == id { pullRefresh = nil } }
                    await inventory.refresh(force: true)
                }
                .scrollDismissesKeyboard(.interactively)
                .accessibilityIdentifier("sessions.list")
                .overlay {
                    if loadingEmptyList { loadingSessions.allowsHitTesting(false) }
                }
            VStack(spacing: 0) {
                Rectangle()
                    .fill(palette.line)
                    .frame(height: 0.5)
                    .accessibilityHidden(true)
                HStack(spacing: 6) {
                    toolbarButton(language("用量"), icon: "chart.bar", action: onUsage)
                        .accessibilityIdentifier("sessions.usage")
                    toolbarButton(language("设置"), icon: "gearshape", action: onSettings)
                        .accessibilityIdentifier("sessions.settings")
                }
                .padding(.top, 4)
            }
        }
        .padding(.horizontal, 16)
        .padding(.top, 7)
        .padding(.bottom, 6)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background {
            palette.paper.ignoresSafeArea(.container)
        }
        .overlay(alignment: .trailing) {
            if UIDevice.current.userInterfaceIdiom != .phone {
                Rectangle()
                    .fill(palette.line.opacity(colorScheme == .dark ? 0.7 : 0.85))
                    .frame(width: 0.5)
                    .ignoresSafeArea(.container, edges: [.top, .bottom])
                    .allowsHitTesting(false)
            }
        }
        .foregroundStyle(palette.ink)
        .tint(palette.accent)
        .accessibilityAction(.escape, onClose)
        .onChange(of: query) { _, _ in resetSearch() }
        .task(id: presentation.isOpen) {
            guard presentation.isOpen else { return }
            async let teams: Void = inventory.client.collaborations.refreshTeams()
            if directory.account != nil { await directory.refreshCloudAccount() }
            await teams
        }
        .alert(language("无法连接设备", "Could not connect", "接続できません"), isPresented: Binding(
            get: { deviceIssue != nil }, set: { if !$0 { deviceIssue = nil } }
        )) { Button(language("关闭")) { deviceIssue = nil } } message: { Text(language(deviceIssue ?? "")) }
        .onChange(of: searchArchived) { _, _ in
            if searchStarted { Task { await search() } }
        }
        .onChange(of: inventory.showingArchive) { _, _ in resetSearch() }
        .onChange(of: inventory.listRevision) { _, _ in
            if searchStarted && openingHit == nil && presentation.isOpen { Task { await search() } }
        }
        .sessionManagementAlerts(management, onAction: performManagement)
        .background {
            SidebarDismissalObserver(presentation: presentation) {
                searching = false
                management.renameTarget = nil
                cancelOpeningHit()
            }
        }
        .onDisappear { cancelOpeningHit() }
    }

    private func sessionList(
        _ groups: [NaroSessionGroup], runningBySession: [String: SessionChoice],
        unlisted: [SessionChoice], loading: Bool
    ) -> some View {
        let group = revealCurrentOnOpen ? groups.first { group in
            group.rows.contains { isCurrent($0.choice.target) }
        } : nil
        let rowID = group?.rows.first { isCurrent($0.choice.target) }?.id

        return ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 4, pinnedViews: [.sectionHeaders]) {
                    if !searchTerm.isEmpty { fullTextSearch }
                    unlistedRows(unlisted)
                    if !loading {
                        projectRows(groups, runningBySession: runningBySession, hasUnlistedAttention: !unlisted.isEmpty)
                    }
                }
                .padding(.bottom, 5)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .onChange(of: presentation.isOpen, initial: true) { _, open in
                revealCurrentOnOpen = open && searchTerm.isEmpty
            }
            .task(id: rowID) {
                guard !Task.isCancelled, let rowID, let group, presentation.isOpen, revealCurrentOnOpen else { return }
                revealCurrentOnOpen = false
                guard searchTerm.isEmpty, expanded[expansionID(group)] != false else { return }
                proxy.scrollTo(rowID, anchor: .center)
            }
            .task(id: pendingCollapse?.revision) {
                guard let pending = pendingCollapse else { return }
                proxy.scrollTo(pending.anchorID)
                await Task.yield()
                guard !Task.isCancelled else { return }
                expanded[pending.expansionID] = false
            }
        }
    }

    private var brand: some View {
        let phone = UIDevice.current.userInterfaceIdiom == .phone
        return HStack(spacing: 10) {
            Image("Brand")
                .resizable()
                .frame(width: 32, height: 32)
                .clipShape(.rect(cornerRadius: 9, style: .continuous))
                .accessibilityHidden(true)
            Text("Naro")
                .font(.title3.weight(.bold))
                .accessibilityAddTraits(.isHeader)
            Spacer()
            headerButton("plus", language("新建会话"), "sessions.new", usesGlass: phone, accented: true) {
                let selected = current.provider
                let destination = current.cwd.isEmpty
                    ? inventory.defaultDestination(provider: selected)
                    : SessionDestination(provider: selected, cwd: current.cwd, projectID: current.projectID)
                onNew(destination)
            }
            if phone {
                headerButton("magnifyingglass", language("搜索会话"), "sessions.openSearch", usesGlass: true) {
                    searchExpanded = true
                }
            }
            headerButton("xmark", language("收起会话列表"), "sessions.close", usesGlass: phone, onClose)
        }
    }

    private func headerButton(
        _ icon: String, _ label: String, _ id: String,
        usesGlass: Bool = false, accented: Bool = false, _ action: @escaping () -> Void
    ) -> some View {
        let symbol = Image(systemName: icon)
            .font(.system(size: accented ? 15 : 16, weight: .semibold))
            .foregroundStyle(accented ? palette.accent : palette.ink)
        return Group {
            if #available(iOS 26, *), usesGlass {
                Button(action: action) {
                    symbol.frame(width: 16, height: 16)
                }
                .buttonStyle(.glass)
                .buttonBorderShape(.circle)
                .controlSize(.large)
            } else {
                let fill = accented ? palette.accent.opacity(colorScheme == .dark ? 0.20 : 0.12) : palette.soft
                Button(action: action) {
                    symbol
                        .frame(width: 36, height: 36)
                        .background(fill, in: Circle())
                        .overlay {
                            if !accented { Circle().strokeBorder(palette.line).allowsHitTesting(false) }
                        }
                        .frame(width: 44, height: 44)
                        .contentShape(Circle())
                }
                .buttonStyle(.plain)
            }
        }
        .accessibilityLabel(label)
        .accessibilityIdentifier(id)
    }

    private var searchField: some View {
        HStack(spacing: 9) {
            Image(systemName: "magnifyingglass")
                .foregroundStyle(palette.muted)
                .accessibilityHidden(true)
            TextField(
                language("搜索会话或目录"), text: $query,
                prompt: Text(language("搜索会话或目录")).foregroundColor(palette.placeholder)
            )
                .foregroundStyle(palette.ink)
                .font(.subheadline)
                .autocorrectionDisabled()
                .textInputAutocapitalization(.never)
                .submitLabel(.search)
                .focused($searching)
                .accessibilityIdentifier("sessions.search")
                .onSubmit {
                    if !searchTerm.isEmpty {
                        searching = false
                        Task { await search() }
                    }
                }
            if !query.isEmpty {
                Button { query = "" } label: {
                    Image(systemName: "xmark.circle.fill")
                        .foregroundStyle(palette.muted)
                        .frame(width: 33, height: 40)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(language("清空搜索", "Clear search", "検索を消去"))
            }
        }
        .padding(.horizontal, 14)
        .frame(minHeight: 44)
        .background(palette.ink.opacity(colorScheme == .dark ? 0.09 : 0.05), in: Capsule())
        .overlay {
            if searching {
                Capsule().strokeBorder(palette.accent.opacity(0.45), lineWidth: 1)
            }
        }
    }

    private func toolbarButton(_ title: String, icon: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 6) {
                Image(systemName: icon)
                    .font(.system(size: 14))
                    .foregroundStyle(palette.muted)
                    .accessibilityHidden(true)
                Text(title)
                    .font(.footnote)
                    .foregroundStyle(palette.ink)
            }
            .frame(maxWidth: .infinity, minHeight: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    private func deviceActionButton(_ title: String, icon: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: icon)
                .font(.system(size: 16, weight: .medium))
                .frame(width: 40, height: 40)
                .background(
                    palette.ink.opacity(colorScheme == .dark ? 0.09 : 0.05),
                    in: RoundedRectangle(cornerRadius: 12, style: .continuous)
                )
                .frame(width: 44, height: 44)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(title)
    }

    private var searchTerm: String { query.trimmingCharacters(in: .whitespacesAndNewlines) }

    private var deviceTabs: some View {
        HStack(spacing: 5) {
            ScrollViewReader { proxy in
                ScrollView(.horizontal) {
                    HStack(spacing: 6) {
                        ForEach(directory.listedDevices) { row in
                            let selected = row.id == DeviceDirectory.ListedDevice.identity(inventory.client.address)
                            Button {
                                guard !selected else { return }
                                directory.openingSessionsFor = row.device.address
                                if let cloud = row.cloud {
                                    Task {
                                        do { try await directory.connectCloudDevice(cloud) }
                                        catch {
                                            directory.openingSessionsFor = nil
                                            if !(error is CancellationError) { deviceIssue = error.localizedDescription }
                                        }
                                    }
                                } else {
                                    directory.select(row.device)
                                }
                            } label: {
                                HStack(spacing: 5) {
                                    Label(row.device.title(language), systemImage: "desktopcomputer")
                                    if directory.isConnected(row.device.address) {
                                        Circle().fill(palette.online).frame(width: 7, height: 7)
                                            .accessibilityHidden(true)
                                    }
                                }
                                    .font(.footnote.weight(selected ? .bold : .medium))
                                    .lineLimit(1)
                                    .padding(.horizontal, 12)
                                    .frame(height: 34)
                                    .background(selected ? selectionColor : palette.soft, in: Capsule())
                                    .foregroundStyle(selected ? palette.ink : palette.muted)
                                    .frame(minHeight: 44)
                            }
                            .buttonStyle(.plain)
                            .disabled(directory.connecting)
                            .accessibilityAddTraits(selected ? [.isSelected] : [])
                            .accessibilityValue(directory.isConnected(row.device.address) ? language("已连接", "Connected", "接続済み") : "")
                            .accessibilityIdentifier("sessions.device." + row.id)
                            .id(row.id)
                        }
                    }
                }
                .scrollIndicators(.hidden)
                .onAppear {
                    proxy.scrollTo(DeviceDirectory.ListedDevice.identity(inventory.client.address), anchor: .center)
                }
            }
            deviceActionButton(language("添加设备", "Add device", "デバイスを追加"), icon: "plus", action: onDevices)
                .accessibilityIdentifier("sessions.addDevice")
        }
    }

    private var runningChoices: [SessionChoice] {
        var seen = Set<String>()
        return inventory.running.compactMap(inventory.activeChoice).filter { seen.insert($0.target.id).inserted }
    }

    @ViewBuilder private func unlistedRows(_ choices: [SessionChoice]) -> some View {
        if !choices.isEmpty {
            VStack(alignment: .leading, spacing: 3) {
                Text(language("待查看", "Needs attention", "要確認"))
                    .font(.footnote.weight(.semibold))
                    .foregroundStyle(palette.muted)
                    .padding(.leading, 5)
                    .accessibilityAddTraits(.isHeader)
                ForEach(choices, id: \.target.id) { choice in
                    let selected = isCurrent(choice.target)
                    let statuses = inventory.attention(for: choice.target)?.statuses ?? []
                    let team = inventory.teamSummary(for: choice.target)
                    Button {
                        onSelect(choice)
                    } label: {
                        sessionLabel(choice.target, running: team?.anyLive == true, statuses: statuses,
                                     teamAttention: team?.needsAttention == true)
                            .padding(.horizontal, 8)
                            .frame(minHeight: 44)
                            .background { selectionFill(selected) }
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityValue(statusDescription(statuses, running: team?.anyLive == true,
                                                          teamAttention: team?.needsAttention == true))
                    .accessibilityAddTraits(selected ? .isSelected : [])
                    .accessibilityIdentifier("sessions.attention." + choice.target.id)
                }
            }
            .padding(.bottom, 6)
        }
    }

    private var loadingSessions: some View {
        ProgressView()
            .padding(6)
            .accessibilityLabel(language("正在读取电脑上的会话…"))
            .accessibilityIdentifier("sessions.loading")
    }

    @ViewBuilder private func projectRows(
        _ groups: [NaroSessionGroup], runningBySession: [String: SessionChoice], hasUnlistedAttention: Bool
    ) -> some View {
        if groups.isEmpty {
            if let issue = inventory.issue(provider: "all") {
                sidebarNote(issue)
            } else if !inventory.loadingInitialList && !hasUnlistedAttention {
                if searchTerm.isEmpty {
                    sidebarNote(language(inventory.showingArchive ? "暂无归档会话" : "暂无本机项目或会话"))
                } else {
                    sidebarNote(language("没有匹配的项目或会话"))
                }
            }
        } else {
            let byName = Dictionary(grouping: groups, by: \.name)
            if let issue = inventory.issue(provider: "all") {
                sidebarNote(issue)
            }
            ForEach(Array(groups.enumerated()), id: \.element.id) { index, group in
                let open = isOpen(group, index: index)
                let namesakes = byName[group.name] ?? []
                let path = namesakes.count > 1 ? group.path : ""
                let kind = namesakes.filter { $0.path == group.path }.count > 1
                    ? language(group.project == nil ? "目录会话" : "项目") : ""
                Section {
                    Color.clear.frame(height: 0).id(groupAnchorID(group))
                    if open {
                        let pinned = group.rows.filter(\.pinned)
                        let rows = pinned + group.rows.filter { !$0.pinned }
                        ForEach(rows) { row in
                            let selected = isCurrent(row.choice.target)
                            let run = runningBySession[row.id]
                            let team = inventory.teamSummary(for: row.choice.target)
                            let running = team?.anyLive ?? (run != nil)
                            let statuses = inventory.attention(for: row.choice.target)?.statuses ?? []
                            Button {
                                expanded[expansionID(group)] = true
                                onSelect(run ?? row.choice)
                            } label: {
                                sessionLabel(row.choice.target, updated: row.updated, pinned: row.pinned, running: running || row.sending,
                                             statuses: statuses, teamAttention: team?.needsAttention == true)
                                    .padding(.horizontal, 8)
                                    .frame(minHeight: 44)
                                    .background { selectionFill(selected) }
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .accessibilityValue([
                                row.pinned ? language("已置顶") : "",
                                row.sending ? language("发送中") : "",
                                statusDescription(statuses, running: running, teamAttention: team?.needsAttention == true)
                            ].filter { !$0.isEmpty }.joined(separator: " · "))
                            .accessibilityAddTraits(selected ? .isSelected : [])
                            .accessibilityIdentifier("sessions.row." + row.id)
                            .contextMenu {
                                rowActions(row.choice, pinned: row.pinned, sending: row.sending)
                            }
                            .padding(.leading, 6)
                            .overlay(alignment: .leading) {
                                Rectangle().fill(palette.line).frame(width: 1)
                                    .padding(.bottom, row.id == rows.last?.id ? 0 : -4)
                                    .allowsHitTesting(false)
                            }
                            .padding(.leading, 10)
                            .id(row.id)
                        }
                    }
                } header: {
                    groupHeading(
                        group, open: open,
                        running: !open && group.rows.contains { row in
                            row.sending || (inventory.teamSummary(for: row.choice.target)?.anyLive ?? (runningBySession[row.id] != nil))
                        },
                        subtitle: [kind, path].filter { !$0.isEmpty }.joined(separator: " · ")
                    )
                    .background(palette.paper)
                }
            }
        }
    }

    @ViewBuilder private func rowActions(_ choice: SessionChoice, pinned: Bool?, sending: Bool = false) -> some View {
        if let id = choice.target.sessionID, !id.isEmpty {
            ForEach(SessionActionKind.management(archived: choice.archived)) { kind in
                Button(role: kind == .delete ? .destructive : nil) {
                    switch kind {
                    case .rename: management.beginRename(choice.target)
                    case .delete: management.deletion = choice.target
                    case .archive, .unarchive: performManagement(kind, for: choice.target)
                    case .context: break
                    }
                } label: {
                    Label(language(kind.rawValue), systemImage: kind.icon)
                }
                .disabled(sending || sessionBusy(choice.target) || inventory.isMutating(choice.target))
            }
            if let pinned {
                Button(language(pinned ? "取消置顶" : "置顶会话"), systemImage: pinned ? "pin.slash" : "pin") {
                    setPinned(.conversation, id: id, pinned: !pinned)
                }
            }
        }
    }

    private func setPinned(_ kind: SessionInventory.PinKind, id: String, pinned: Bool) {
        inventory.setPinned(kind, id: id, pinned: pinned) {
            management.problem = SessionManagement.Failure(message: "置顶操作失败", rename: nil)
        }
    }

    private func sessionBusy(_ target: ConversationTarget) -> Bool {
        (isCurrent(target) && currentBusy) || inventory.teamSummary(for: target)?.anyLive == true || inventory.running.contains { run in
            (run["conversation_id"].optionalString ?? run["session_id"].optionalString) == target.sessionID
        }
    }

    private func performManagement(_ kind: SessionActionKind, for target: ConversationTarget) {
        guard !sessionBusy(target), !inventory.isMutating(target) else { return }
        management.perform(kind, target: target, inventory: inventory, onAction: onSessionAction)
    }

    private func sidebarNote(_ message: String) -> some View {
        Text(message)
            .font(.footnote)
            .foregroundStyle(palette.muted)
            .padding(6)
    }

    private func isOpen(_ group: NaroSessionGroup, index: Int) -> Bool {
        expanded[expansionID(group)] ?? (index == 0 || group.project?.pinned == true || !searchTerm.isEmpty || group.rows.contains { isCurrent($0.choice.target) })
    }

    private func expansionID(_ group: NaroSessionGroup) -> String {
        inventory.showingArchive ? "archive:" + group.id : group.id
    }

    private func groupAnchorID(_ group: NaroSessionGroup) -> String {
        "group:" + expansionID(group)
    }

    private func isCurrent(_ target: ConversationTarget) -> Bool {
        if let sid = current.sessionID, !sid.isEmpty, sid == target.sessionID { return true }
        return current.id == target.id
    }

    @ViewBuilder private func selectionFill(_ selected: Bool) -> some View {
        if selected {
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .fill(selectionColor)
        }
    }

    private var sidebarPin: some View {
        let size: CGFloat = 13
        let unit = size / 24
        return Path { path in
            path.move(to: CGPoint(x: 8, y: 3))
            path.addLine(to: CGPoint(x: 16, y: 3))
            path.addLine(to: CGPoint(x: 16, y: 10))
            path.addLine(to: CGPoint(x: 20, y: 14))
            path.addLine(to: CGPoint(x: 4, y: 14))
            path.addLine(to: CGPoint(x: 8, y: 10))
            path.closeSubpath()
            path.move(to: CGPoint(x: 12, y: 14))
            path.addLine(to: CGPoint(x: 12, y: 21))
        }
        .applying(CGAffineTransform(scaleX: unit, y: unit))
        .stroke(palette.muted, style: StrokeStyle(lineWidth: 1.9 * unit, lineCap: .round, lineJoin: .round))
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }

    private func groupHeading(_ group: NaroSessionGroup, open: Bool, running: Bool, subtitle: String) -> some View {
        let statuses: Set<SessionAttentionStatus> = open ? [] : group.rows.reduce(into: []) { result, row in
            result.formUnion(inventory.attention(for: row.choice.target)?.statuses ?? [])
        }
        let teamAttention = !open && group.rows.contains { inventory.teamSummary(for: $0.choice.target)?.needsAttention == true }
        let state = open ? language("已展开", "Expanded", "展開中") : language("已折叠", "Collapsed", "折りたたみ")
        return HStack(spacing: 2) {
            Button {
                if open {
                    pendingCollapse = (expansionID(group), groupAnchorID(group), (pendingCollapse?.revision ?? 0) + 1)
                } else {
                    expanded[expansionID(group)] = true
                }
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: open ? "chevron.down" : "chevron.right")
                        .font(.caption2.weight(.semibold))
                        .foregroundStyle(palette.muted)
                        .frame(width: 10)
                    if group.project?.pinned == true {
                        sidebarPin
                    }
                    Image(systemName: "folder")
                        .font(.subheadline)
                        .foregroundStyle(palette.muted)
                    VStack(alignment: .leading, spacing: 3) {
                        Text(group.name.isEmpty ? language("会话") : group.name)
                            .font(.subheadline.weight(.semibold))
                            .lineLimit(1)
                        if !subtitle.isEmpty {
                            Text(subtitle).font(.caption2).foregroundStyle(palette.muted).lineLimit(1)
                        }
                    }
                    Spacer(minLength: 3)
                    statusBadges(statuses, teamAttention: teamAttention)
                    if running { runningIndicator }
                    Text(group.rows.count, format: .number)
                        .font(.caption.monospacedDigit())
                        .foregroundStyle(palette.muted)
                }
                .padding(.leading, 5)
                .frame(minHeight: 44)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityValue([
                state,
                group.project?.pinned == true ? language("已置顶") : "",
                statusDescription(statuses, running: running, teamAttention: teamAttention)
            ].filter { !$0.isEmpty }.joined(separator: " · "))
            .accessibilityIdentifier("sessions.group." + group.id)
            .contextMenu {
                if !inventory.showingArchive, let project = group.project {
                    Button(language(project.pinned ? "取消置顶" : "置顶项目")) {
                        setPinned(.project, id: project.id, pinned: !project.pinned)
                    }
                }
            }
            if !inventory.showingArchive, !group.path.isEmpty {
                Button {
                    expanded[group.id] = true
                    let engine = current.provider
                    onNew(group.destination(provider: engine))
                } label: {
                    Image(systemName: "plus")
                        .font(.subheadline.weight(.medium))
                        .foregroundStyle(palette.accent)
                        .frame(width: 44, height: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(language("在 {project} 新建会话").replacingOccurrences(of: "{project}", with: group.name))
            }
        }
    }

    private var runningStatus: String { language("正在运行", "Running", "実行中") }

    private var runningIndicator: some View {
        NaroRunIndicator(size: 16)
    }

    private func statusLabels(_ statuses: Set<SessionAttentionStatus>) -> [String] {
        SessionAttentionStatus.allCases.filter(statuses.contains).map { status in
            switch status {
            case .unreadReply: language("未读回复", "Unread reply", "未読の返信")
            case .error: language("会话出错", "Conversation error", "会話エラー")
            case .pendingApproval: language("权限待确认", "Approval required", "承認が必要")
            }
        }
    }

    private func statusDescription(_ statuses: Set<SessionAttentionStatus>, running: Bool = false, teamAttention: Bool = false) -> String {
        let teamStatus = language("团队待确认", "Team needs attention", "チームの確認が必要")
        return ((running ? [runningStatus] : []) + statusLabels(statuses) + (teamAttention ? [teamStatus] : []))
            .joined(separator: " · ")
    }

    @ViewBuilder private func statusBadges(_ statuses: Set<SessionAttentionStatus>, teamAttention: Bool = false) -> some View {
        if !statuses.isEmpty || teamAttention {
            HStack(spacing: 6) {
                if teamAttention {
                    Circle().fill(palette.warning).frame(width: 8, height: 8).frame(width: 14, height: 17)
                }
                if statuses.contains(.unreadReply) {
                    Circle().fill(palette.accent).frame(width: 7, height: 7).frame(width: 14, height: 17)
                }
                if statuses.contains(.error) {
                    Image(systemName: "exclamationmark.circle.fill").foregroundStyle(palette.danger)
                        .frame(width: 14, height: 17)
                }
                if statuses.contains(.pendingApproval) {
                    Image(systemName: "lock.shield.fill").foregroundStyle(palette.warning)
                        .frame(width: 14, height: 17)
                }
            }
            .font(.system(size: 13, weight: .semibold))
            .accessibilityHidden(true)
        }
    }

    private func sessionLabel(
        _ target: ConversationTarget, updated: Date? = nil, pinned: Bool = false,
        running: Bool, statuses: Set<SessionAttentionStatus>, teamAttention: Bool
    ) -> some View {
        let providers = sessionProviders(target)
        return HStack {
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 4) {
                    if pinned {
                        sidebarPin
                    }
                    Text(target.title.isEmpty ? language("未命名会话") : target.title)
                        .font(.subheadline.weight(.medium))
                        .lineLimit(1)
                }
                HStack(spacing: 6) {
                    ForEach(providers, id: \.self) { provider in
                        providerLogo(provider)
                    }
                    if let name = inventory.teamName(for: target), !name.isEmpty {
                        Label(name, systemImage: "person.2")
                            .font(.caption2)
                            .foregroundStyle(palette.muted)
                            .lineLimit(1)
                    }
                    if let updated {
                        let format = Date.FormatStyle(locale: language.locale, timeZone: timeZone)
                            .month(.abbreviated).day()
                        Text(updated, format: format)
                            .font(.caption)
                            .foregroundStyle(palette.muted)
                            .lineLimit(1)
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            statusBadges(statuses, teamAttention: teamAttention)
            if running { runningIndicator }
        }
    }

    private func sessionProviders(_ target: ConversationTarget) -> [String] {
        let active = target.activeProvider.flatMap { $0.isEmpty ? nil : $0 } ?? target.provider
        let providers = target.linkedProviders.count > 1 ? target.linkedProviders : [active]
        var seen = Set<String>()
        return providers.filter { !$0.isEmpty && seen.insert($0).inserted }
    }

    @ViewBuilder private func providerLogo(_ provider: String) -> some View {
        let name = SessionInventory.providerName(provider)
        if ProviderLogo.asset(for: provider) != nil {
            ProviderLogo(provider: provider, announcesName: true)
                .help(name)
                .accessibilityIdentifier("sessions.provider." + provider)
        } else {
            Text(name)
                .font(.caption)
                .foregroundStyle(palette.muted)
                .lineLimit(1)
                .help(name)
        }
    }

    private var fullTextSearch: some View {
        let results = visibleSearchResults
        return Section {
            Button {
                searching = false
                Task { await search() }
            } label: {
                Label(language("全文搜索对话", "Search all messages", "すべてのメッセージを検索"), systemImage: "text.magnifyingglass")
                    .font(.footnote.weight(.semibold))
                    .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                    .padding(.horizontal, 8)
                    .foregroundStyle(palette.accent)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(searchLoading || openingHit != nil)
            .accessibilityIdentifier("sessions.searchCodex")
            if searchStarted {
                if !inventory.showingArchive {
                    Toggle(language("包含已归档会话"), isOn: $searchArchived)
                        .font(.footnote)
                        .padding(.horizontal, 8)
                }
                if let searchError {
                    sidebarNote(language(searchError))
                }
                ForEach(results, id: \.self["conversation"]["id"].string) { hit in
                    searchResult(hit)
                }
                if searchLoading {
                    ProgressView(language("正在搜索…")).font(.footnote).padding(6)
                } else if results.isEmpty && searchError == nil {
                    sidebarNote(language("没有匹配的消息"))
                }
            }
        } header: {
            if searchStarted { Text(language("全文搜索结果", "Search results", "検索結果")) }
        }
    }

    private var visibleSearchResults: [JSON] {
        var seen = Set<String>()
        return searchHits.filter { hit in
            guard let row = NaroSessionRow(hit["conversation"]), !inventory.isHelperSession(row.choice.target) else { return false }
            return (!inventory.showingArchive || row.archived) && seen.insert(row.id).inserted
        }
    }

    private func searchResult(_ hit: JSON) -> some View {
        let conversation = hit["conversation"]
        let id = conversation["id"].string
        let row = NaroSessionRow(conversation)
        let provider = conversation["last_provider"].optionalString ?? "codex"
        let target = row?.choice.target ?? ConversationTarget(
            id: "conv:\(id)",
            provider: provider,
            sessionID: id,
            cwd: conversation["cwd"].string,
            projectID: conversation["project_id"].optionalString,
            title: conversation["title"].string
        )
        let statuses = inventory.attention(for: target)?.statuses ?? []
        let team = inventory.teamSummary(for: target)
        let name = [target.title, conversation["preview"].string].first { !$0.isEmpty } ?? language("未命名会话")
        let projectName = hit["project_name"].string
        return Button {
            hitTask = Task { await openHit(conversation, target: target) }
        } label: {
            HStack {
                VStack(alignment: .leading, spacing: 5) {
                    Text(name).font(.subheadline.weight(.medium)).lineLimit(2)
                    if !projectName.isEmpty {
                        Text(projectName)
                            .font(.caption2)
                            .foregroundStyle(palette.muted)
                            .lineLimit(1)
                    }
                    if !hit["snippet"].string.isEmpty {
                        Text(hit["snippet"].string)
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            .lineLimit(3)
                    }
                }
                Spacer()
                statusBadges(statuses, teamAttention: team?.needsAttention == true)
                if team?.anyLive == true { runningIndicator }
                if openingHit == id { ProgressView().controlSize(.small) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(openingHit != nil)
        .accessibilityValue(statusDescription(statuses, running: team?.anyLive == true,
                                              teamAttention: team?.needsAttention == true))
        .accessibilityIdentifier("sessions.result." + id)
        .contextMenu {
            if let row {
                rowActions(row.choice, pinned: nil)
            }
        }
    }

    private func resetSearch() {
        searchRevision += 1
        searchLoading = false
        searchStarted = false
        searchHits = []
        searchCursor = nil
        searchError = nil
        cancelOpeningHit()
    }

    private func cancelOpeningHit() {
        hitTask?.cancel()
        hitTask = nil
        openingHit = nil
    }

    private func search(cursor: String? = nil) async {
        let term = searchTerm
        guard !term.isEmpty else { return }
        cancelOpeningHit()
        searchRevision += 1
        let revision = searchRevision
        searchStarted = true
        searchLoading = true
        searchError = nil
        if cursor == nil { searchHits = [] }
        defer { if searchRevision == revision { searchLoading = false } }

        do {
            let archive = inventory.showingArchive
            let parameters = [
                "q": term, "archived": String(archive || searchArchived),
                "archived_only": String(archive), "limit": "50"
            ]
            let response = try await inventory.client.request("/conversations/search", query: parameters)
            guard searchRevision == revision, !Task.isCancelled else { return }
            searchHits = response["hits"].array
            searchCursor = nil
        } catch {
            if searchRevision == revision, !Task.isCancelled { searchError = error.localizedDescription }
        }
    }

    private func openHit(_ conversation: JSON, target: ConversationTarget) async {
        guard !Task.isCancelled, let id = conversation["id"].optionalString, !id.isEmpty else { return }
        let revision = searchRevision
        let term = searchTerm
        let archived = conversation["archived"].optionalBool ?? false
        openingHit = id
        let escaped = NaroClient.segment(id)
        let result = try? await inventory.client.request("/conversations/\(escaped)/occurrences", query: ["q": term])
        guard searchRevision == revision, !Task.isCancelled else { return }
        hitTask = nil
        openingHit = nil
        guard !inventory.isHelperSession(target) else { return }
        let turnID = result?["occurrences"].array.first?["turn_seq"].optionalInt.map { "turn-\($0)" }
        onSelect(SessionChoice(
            target: target,
            archived: archived,
            turnID: turnID,
            searchTerm: term
        ))
    }
}

private struct SidebarDismissalObserver: View {
    let presentation: SessionSidebarPresentation
    let onDismiss: () -> Void

    var body: some View {
        Color.clear.onChange(of: presentation.isOpen) { _, isOpen in
            if !isOpen { onDismiss() }
        }
    }
}
