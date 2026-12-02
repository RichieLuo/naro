import SwiftUI

struct SessionSidebar: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @FocusState private var searching: Bool

    let inventory: SessionInventory
    let current: ConversationTarget
    let online: Bool
    let presentation: SessionSidebarPresentation
    let onClose: () -> Void
    let onSelect: (SessionChoice) -> Void
    let onNew: (SessionDestination) -> Void
    let onUsage: () -> Void
    let onSettings: () -> Void
    let onDevices: () -> Void

    @State private var provider = "all"
    @State private var query = ""
    @State private var expanded: [String: Bool] = [:]
    @State private var searchStarted = false
    @State private var searchLoading = false
    @State private var searchArchived = false
    @State private var searchHits: [JSON] = []
    @State private var searchCursor: String?
    @State private var searchError: String?
    @State private var searchRevision = 0
    @State private var openingHit: String?
    @State private var hitTask: Task<Void, Never>?

    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }

    var body: some View {
        let groups = inventory.groups(provider: provider, query: query)
        let runs = runningChoices
        let runningSessionIDs = Set(runs.map(\.target.id))
        let unlisted = inventory.unlistedAttention(provider: provider, query: query, runningIDs: runningSessionIDs)
        let showsFullTextSearch = !searchTerm.isEmpty && (provider == "all" || provider == "codex")
        let loadingEmptyList = inventory.loading && groups.isEmpty && runs.isEmpty && unlisted.isEmpty && !showsFullTextSearch

        VStack(spacing: 9) {
            brand
            searchField
            providerFilter
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 4) {
                    if showsFullTextSearch { fullTextSearch }
                    runningRows(runs)
                    unlistedRows(unlisted)
                    if !loadingEmptyList {
                        projectRows(groups, runningSessionIDs: runningSessionIDs, hasUnlistedAttention: !unlisted.isEmpty)
                    }
                }
                .padding(.bottom, 5)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .animation(.easeInOut(duration: 0.18), value: expanded)
            .naroSoftScrollEdges(.all)
            .refreshable { await inventory.refresh(force: true) }
            .scrollDismissesKeyboard(.interactively)
            .accessibilityIdentifier("sessions.list")
            .overlay {
                if loadingEmptyList { loadingSessions.allowsHitTesting(false) }
            }
            if !searching { footer }
        }
        .padding(.horizontal, 16)
        .padding(.top, 7)
        .padding(.bottom, 6)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background {
            palette.paper.ignoresSafeArea(.container, edges: [.top, .bottom, .leading])
        }
        .overlay(alignment: .trailing) {
            Rectangle()
                .fill(palette.line.opacity(colorScheme == .dark ? 0.7 : 0.85))
                .frame(width: 0.5)
                .ignoresSafeArea(.container, edges: [.top, .bottom])
                .allowsHitTesting(false)
        }
        .foregroundStyle(palette.ink)
        .tint(palette.accent)
        .accessibilityAction(.escape, onClose)
        .onChange(of: query) { _, _ in resetSearch() }
        .onChange(of: provider) { _, _ in resetSearch() }
        .onChange(of: searchArchived) { _, _ in
            if searchStarted { Task { await search() } }
        }
        .background {
            SidebarDismissalObserver(presentation: presentation) {
                searching = false
                searchRevision += 1
                cancelOpeningHit()
            }
        }
        .onDisappear { cancelOpeningHit() }
    }

    private var brand: some View {
        HStack(spacing: 10) {
            Image("Brand")
                .resizable()
                .frame(width: 34, height: 34)
                .clipShape(.rect(cornerRadius: 10, style: .continuous))
                .accessibilityHidden(true)
            Text("Naro")
                .font(.title3.weight(.bold))
                .accessibilityAddTraits(.isHeader)
            Spacer()
            newSessionButton
            Button(action: onClose) {
                Image(systemName: "xmark")
                    .font(.system(size: 14, weight: .semibold))
                    .foregroundStyle(palette.ink)
                    .frame(width: 36, height: 36)
                    .background(palette.soft, in: Circle())
                    .overlay { Circle().strokeBorder(palette.line).allowsHitTesting(false) }
                    .frame(width: 44, height: 44)
                    .contentShape(Circle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(language("收起会话列表"))
            .accessibilityIdentifier("sessions.close")
        }
    }

    private var newSessionButton: some View {
        Button {
            let selected = provider == "all" ? current.provider : provider
            let destination = current.cwd.isEmpty
                ? inventory.defaultDestination(provider: selected)
                : SessionDestination(provider: selected, cwd: current.cwd, projectID: selected == "codex" ? current.projectID : nil)
            onNew(destination)
        } label: {
            Image(systemName: "plus")
                .font(.system(size: 15, weight: .semibold))
                .foregroundStyle(palette.accent)
                .frame(width: 36, height: 36)
                .background(
                    palette.accent.opacity(colorScheme == .dark ? 0.20 : 0.12),
                    in: Circle()
                )
                .frame(width: 44, height: 44)
                .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(language("新建会话"))
        .accessibilityIdentifier("sessions.new")
    }

    private var searchField: some View {
        HStack(spacing: 9) {
            Image(systemName: "magnifyingglass")
                .foregroundStyle(palette.muted)
                .accessibilityHidden(true)
            TextField(language("搜索会话或目录"), text: $query)
                .font(.subheadline)
                .autocorrectionDisabled()
                .textInputAutocapitalization(.never)
                .submitLabel(.search)
                .focused($searching)
                .accessibilityIdentifier("sessions.search")
                .onSubmit {
                    if (provider == "all" || provider == "codex") && !searchTerm.isEmpty {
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

    private var footer: some View {
        VStack(spacing: 4) {
            Rectangle()
                .fill(palette.line.opacity(0.6))
                .frame(height: 1)
                .accessibilityHidden(true)
            HStack(spacing: 6) {
                footerIcon(language("用量"), icon: "chart.bar", action: onUsage)
                    .accessibilityIdentifier("sessions.usage")
                footerIcon(language("设置"), icon: "slider.horizontal.3", action: onSettings)
                    .accessibilityIdentifier("sessions.settings")
                Circle()
                    .fill(online ? palette.online : palette.muted)
                    .frame(width: 7, height: 7)
                    .padding(.leading, 4)
                    .accessibilityHidden(true)
                Text(language(online ? "已连接电脑" : "电脑未连接"))
                    .font(.footnote.weight(.medium))
                    .lineLimit(1)
                    .minimumScaleFactor(0.8)
                Spacer(minLength: 0)
                Button(action: onDevices) {
                    Text(language("切换设备"))
                        .font(.footnote.weight(.semibold))
                        .lineLimit(1)
                        .foregroundStyle(palette.accent)
                        .padding(.horizontal, 6)
                        .frame(minHeight: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("sessions.devices")
            }
        }
    }

    private func footerIcon(_ title: String, icon: String, action: @escaping () -> Void) -> some View {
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

    private var providerFilter: some View { providerChips }

    private var providerChips: some View {
        ScrollView(.horizontal) {
            HStack(spacing: 5) {
                ForEach(["all"] + SessionInventory.providers, id: \.self) { value in
                    let selected = provider == value
                    Button {
                        withAnimation(reduceMotion ? nil : .snappy(duration: 0.22)) {
                            provider = value
                        }
                    } label: {
                        Text(value == "all" ? language("全部") : SessionInventory.providerName(value, short: true))
                            .font(.footnote.weight(selected ? .semibold : .medium))
                            .lineLimit(1)
                            .padding(.horizontal, 12)
                            .frame(height: 34)
                            .background(
                                selected
                                    ? palette.accent.opacity(colorScheme == .dark ? 0.24 : 0.14)
                                    : palette.ink.opacity(colorScheme == .dark ? 0.06 : 0.04),
                                in: Capsule()
                            )
                            .foregroundStyle(selected ? palette.ink : palette.muted)
                            .frame(minHeight: 44)
                            .contentShape(Capsule())
                    }
                    .buttonStyle(.plain)
                    .accessibilityAddTraits(selected ? [.isSelected] : [])
                    .accessibilityIdentifier("sessions.filter." + value)
                }
            }
        }
        .scrollIndicators(.hidden)
    }

    private var runningChoices: [SessionChoice] {
        inventory.running.compactMap(inventory.activeChoice)
            .filter { provider == "all" || provider == $0.target.provider }
    }

    @ViewBuilder private func runningRows(_ runs: [SessionChoice]) -> some View {
        if !runs.isEmpty {
            VStack(alignment: .leading, spacing: 3) {
                Text(language("运行中", "Running", "実行中"))
                    .font(.footnote.weight(.semibold))
                    .foregroundStyle(palette.muted)
                    .padding(.leading, 5)
                    .accessibilityAddTraits(.isHeader)
                ForEach(runs, id: \.target.initialRunID) { choice in
                    let selected = isCurrent(choice.target)
                    let statuses = inventory.attention(for: choice.target)?.statuses ?? []
                    Button {
                        onSelect(choice)
                    } label: {
                        sessionLabel(choice.target, running: true, statuses: statuses)
                            .padding(.horizontal, 8)
                            .frame(minHeight: 44)
                            .background { selectionFill(selected) }
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityValue(statusDescription(statuses, running: true))
                    .accessibilityAddTraits(selected ? .isSelected : [])
                    .accessibilityIdentifier("sessions.running." + (choice.target.initialRunID ?? choice.target.id))
                }
            }
            .padding(.bottom, 6)
        }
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
                    Button {
                        onSelect(choice)
                    } label: {
                        sessionLabel(choice.target, running: false, statuses: statuses)
                            .padding(.horizontal, 8)
                            .frame(minHeight: 44)
                            .background { selectionFill(selected) }
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityValue(statusDescription(statuses))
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
        _ groups: [NaroSessionGroup], runningSessionIDs: Set<String>, hasUnlistedAttention: Bool
    ) -> some View {
        if groups.isEmpty {
            if inventory.loading {
                loadingSessions.frame(maxWidth: .infinity)
            } else if let issue = inventory.issue(provider: provider) {
                sidebarNote(issue)
            } else if !hasUnlistedAttention && (!searchTerm.isEmpty || runningSessionIDs.isEmpty) {
                sidebarNote(searchTerm.isEmpty ? language("暂无本机项目或会话") : language("没有匹配的项目或会话"))
            }
        } else {
            let byName = Dictionary(grouping: groups, by: \.name)
            if let issue = inventory.issue(provider: provider) {
                sidebarNote(issue)
            }
            ForEach(Array(groups.enumerated()), id: \.element.id) { index, group in
                let open = expanded[group.id] ?? (index == 0 || !searchTerm.isEmpty || group.rows.contains(where: { isCurrent($0.choice.target) }))
                let namesakes = byName[group.name] ?? []
                let path = namesakes.count > 1 ? group.path : ""
                let kind = namesakes.filter { $0.path == group.path }.count > 1
                    ? language(group.project == nil ? "目录会话" : "Codex 项目") : ""
                Section {
                    if open {
                        ForEach(group.rows) { row in
                            let selected = isCurrent(row.choice.target)
                            let running = runningSessionIDs.contains(row.id)
                            let statuses = inventory.attention(for: row.choice.target)?.statuses ?? []
                            Button {
                                expanded[group.id] = true
                                onSelect(row.choice)
                            } label: {
                                sessionLabel(row.choice.target, updated: row.updated, running: running, statuses: statuses)
                                    .padding(.horizontal, 8)
                                    .frame(minHeight: 44)
                                    .background { selectionFill(selected) }
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .accessibilityValue(statusDescription(statuses, running: running))
                            .accessibilityAddTraits(selected ? .isSelected : [])
                            .accessibilityIdentifier("sessions.row." + row.id)
                            .padding(.leading, 6)
                            .overlay(alignment: .leading) {
                                Rectangle().fill(palette.line).frame(width: 1)
                                    .padding(.bottom, row.id == group.rows.last?.id ? 0 : -4)
                                    .allowsHitTesting(false)
                            }
                            .padding(.leading, 10)
                        }
                    }
                } header: {
                    groupHeading(group, open: open, subtitle: [kind, path].filter { !$0.isEmpty }.joined(separator: " · "))
                }
            }
        }
    }

    private func sidebarNote(_ message: String) -> some View {
        Text(message)
            .font(.footnote)
            .foregroundStyle(palette.muted)
            .padding(6)
    }

    private func isCurrent(_ target: ConversationTarget) -> Bool {
        current.provider == target.provider && (current.id == target.id ||
            (current.sessionID != nil && current.sessionID == target.sessionID))
    }

    @ViewBuilder private func selectionFill(_ selected: Bool) -> some View {
        if selected {
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .fill(palette.accent.opacity(colorScheme == .dark ? 0.22 : 0.13))
        }
    }

    private func groupHeading(_ group: NaroSessionGroup, open: Bool, subtitle: String) -> some View {
        let statuses: Set<SessionAttentionStatus> = open ? [] : group.rows.reduce(into: []) { result, row in
            result.formUnion(inventory.attention(for: row.choice.target)?.statuses ?? [])
        }
        let state = open ? language("已展开", "Expanded", "展開中") : language("已折叠", "Collapsed", "折りたたみ")
        return HStack(spacing: 2) {
            Button {
                expanded[group.id] = !open
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: open ? "chevron.down" : "chevron.right")
                        .font(.caption2.weight(.semibold))
                        .foregroundStyle(palette.muted)
                        .frame(width: 10)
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
                    statusBadges(statuses)
                    Text(group.rows.count, format: .number)
                        .font(.caption.monospacedDigit())
                        .foregroundStyle(palette.muted)
                }
                .padding(.leading, 5)
                .frame(minHeight: 44)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityValue(([state] + statusLabels(statuses)).joined(separator: " · "))
            if !group.path.isEmpty {
                Button {
                    let engine = provider == "all" ? current.provider : provider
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

    private func statusLabels(_ statuses: Set<SessionAttentionStatus>) -> [String] {
        SessionAttentionStatus.allCases.filter(statuses.contains).map { status in
            switch status {
            case .unreadReply: language("未读回复", "Unread reply", "未読の返信")
            case .error: language("会话出错", "Conversation error", "会話エラー")
            case .pendingApproval: language("权限待确认", "Approval required", "承認が必要")
            }
        }
    }

    private func statusDescription(_ statuses: Set<SessionAttentionStatus>, running: Bool = false) -> String {
        ((running ? [runningStatus] : []) + statusLabels(statuses)).joined(separator: " · ")
    }

    @ViewBuilder private func statusBadges(_ statuses: Set<SessionAttentionStatus>) -> some View {
        if !statuses.isEmpty {
            HStack(spacing: 6) {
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
        _ target: ConversationTarget, updated: Date? = nil, running: Bool, statuses: Set<SessionAttentionStatus>
    ) -> some View {
        HStack {
            VStack(alignment: .leading, spacing: 4) {
                Text(target.title.isEmpty ? language("未命名会话") : target.title)
                    .font(.subheadline.weight(.medium))
                    .lineLimit(1)
                let engineLabel = target.linkedProviders.count > 1
                    ? target.linkedProviders.map { SessionInventory.providerName($0) }.joined(separator: " · ")
                    : SessionInventory.providerName(target.activeProvider ?? target.provider)
                HStack(spacing: 5) {
                    Text(engineLabel)
                    if let updated {
                        Text("·")
                        Text(updated, format: .dateTime.month(.abbreviated).day())
                    }
                }
                .font(.caption)
                .foregroundStyle(palette.muted)
                .lineLimit(1)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            statusBadges(statuses)
            if running {
                ProgressView().controlSize(.small).tint(palette.accent)
                    .accessibilityHidden(true)
            }
        }
    }

    private var fullTextSearch: some View {
        Section {
            Button {
                searching = false
                Task { await search() }
            } label: {
                Label(language("在 Codex 消息中搜索"), systemImage: "text.magnifyingglass")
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
                Toggle(language("仅搜索归档会话", "Search archived sessions", "アーカイブ済みのセッションを検索"), isOn: $searchArchived)
                    .font(.footnote)
                    .padding(.horizontal, 8)
                if let searchError {
                    sidebarNote(language(searchError))
                }
                ForEach(searchHits.filter { !inventory.isHelperSession(provider: "codex", sessionID: $0["thread"]["id"].optionalString) }, id: \.self["thread"]["id"].string) { hit in
                    searchResult(hit)
                }
                if searchLoading {
                    ProgressView(language("正在搜索…")).font(.footnote).padding(6)
                } else if searchHits.isEmpty && searchError == nil {
                    sidebarNote(language("没有匹配的消息"))
                } else if let searchCursor {
                    Button(language("加载更多", "Load more", "さらに読み込む")) {
                        Task { await search(cursor: searchCursor) }
                    }
                }
            }
        } header: {
            if searchStarted { Text(language("Codex 原生全文搜索")) }
        }
    }

    private func searchResult(_ hit: JSON) -> some View {
        let thread = hit["thread"]
        let id = thread["id"].string
        let statuses = inventory.attention(for: ConversationTarget(id: "codex:\(id)", provider: "codex", sessionID: id))?.statuses ?? []
        let name = [thread["name"].string, thread["preview"].string].first { !$0.isEmpty } ?? language("未命名会话")
        return Button {
            hitTask = Task { await openHit(thread, title: name) }
        } label: {
            HStack {
                VStack(alignment: .leading, spacing: 5) {
                    Text(name).font(.subheadline.weight(.medium)).lineLimit(2)
                    Text(hit["snippet"].string)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(3)
                }
                Spacer()
                statusBadges(statuses)
                if openingHit == id { ProgressView().controlSize(.small) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(openingHit != nil)
        .accessibilityValue(statusDescription(statuses))
        .accessibilityIdentifier("sessions.result." + id)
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
            var parameters = ["q": term, "archived": String(searchArchived)]
            parameters["cursor"] = cursor
            let response = try await inventory.client.request("/search/codex", query: parameters)
            guard searchRevision == revision, !Task.isCancelled else { return }
            var seen = Set(searchHits.map { $0["thread"]["id"].string })
            searchHits += response["data"].array.filter { seen.insert($0["thread"]["id"].string).inserted }
            searchCursor = response["nextCursor"].optionalString
        } catch {
            if searchRevision == revision, !Task.isCancelled { searchError = error.localizedDescription }
        }
    }

    private func openHit(_ thread: JSON, title: String) async {
        guard !Task.isCancelled, let id = thread["id"].optionalString, !id.isEmpty else { return }
        let revision = searchRevision
        let term = searchTerm
        let archived = searchArchived
        openingHit = id
        let escaped = NaroClient.segment(id)
        let result = try? await inventory.client.request("/sessions/codex/\(escaped)/occurrences", query: ["q": term])
        guard searchRevision == revision, !Task.isCancelled else { return }
        hitTask = nil
        openingHit = nil
        onSelect(SessionChoice(
            target: ConversationTarget(id: "codex:" + id, provider: "codex", sessionID: id,
                                       cwd: thread["cwd"].string, projectID: thread["projectId"].optionalString,
                                       title: title, initialRunID: nil),
            archived: archived, turnID: result?["data"].array.first?["turnId"].optionalString, searchTerm: term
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
