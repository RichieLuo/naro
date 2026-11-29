import SwiftUI

struct SessionSidebar: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @FocusState private var searching: Bool

    let inventory: SessionInventory
    let current: ConversationTarget
    let online: Bool
    let isPresented: Bool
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
        VStack(spacing: 9) {
            brand
            searchField
            providerFilter
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 4) {
                    if !searchTerm.isEmpty && (provider == "all" || provider == "codex") { fullTextSearch }
                    runningRows
                    projectRows
                }
                .padding(.bottom, 5)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .animation(.easeInOut(duration: 0.18), value: expanded)
            .naroSoftScrollEdges(.all)
            .refreshable { await inventory.refresh(force: true) }
            .scrollDismissesKeyboard(.interactively)
            .accessibilityIdentifier("sessions.list")
            if !searching { footer }
        }
        .padding(.horizontal, 16)
        .padding(.top, 7)
        .padding(.bottom, 6)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .modifier(SidebarGlassSurface(palette: palette, colorScheme: colorScheme))
        .foregroundStyle(palette.ink)
        .tint(palette.accent)
        .accessibilityAction(.escape, onClose)
        .onChange(of: query) { _, _ in resetSearch() }
        .onChange(of: provider) { _, _ in resetSearch() }
        .onChange(of: searchArchived) { _, _ in
            if searchStarted { Task { await search() } }
        }
        .onChange(of: isPresented) { _, presented in
            if !presented {
                searching = false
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
                    .naroGlass(
                        in: Circle(),
                        interactive: true,
                        fallbackFill: palette.paper,
                        fallbackStroke: palette.line
                    )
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

    @ViewBuilder private var runningRows: some View {
        let runs = runningChoices
        if !runs.isEmpty {
            VStack(alignment: .leading, spacing: 3) {
                Text(language("运行中", "Running", "実行中"))
                    .font(.footnote.weight(.semibold))
                    .foregroundStyle(palette.muted)
                    .padding(.leading, 5)
                    .accessibilityAddTraits(.isHeader)
                ForEach(runs, id: \.target.initialRunID) { choice in
                    let selected = isCurrent(choice.target)
                    Button {
                        onSelect(choice)
                    } label: {
                        HStack {
                            sessionLabel(choice.target)
                            ProgressView().controlSize(.small).tint(palette.accent)
                                .accessibilityLabel(language("正在运行", "Running", "実行中"))
                        }
                        .padding(.horizontal, 8)
                        .frame(minHeight: 44)
                        .background { selectionFill(selected) }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityAddTraits(selected ? .isSelected : [])
                    .accessibilityIdentifier("sessions.running." + (choice.target.initialRunID ?? choice.target.id))
                }
            }
            .padding(.bottom, 6)
        }
    }

    @ViewBuilder private var projectRows: some View {
        let groups = inventory.groups(provider: provider, query: query)
        let byName = Dictionary(grouping: groups, by: \.name)
        if groups.isEmpty {
            if inventory.loading {
                ProgressView(language("正在读取电脑上的会话…"))
                    .font(.footnote)
                    .padding(6)
            } else if let issue = inventory.issue(provider: provider) {
                sidebarNote(issue)
            } else if !searchTerm.isEmpty || runningChoices.isEmpty {
                sidebarNote(searchTerm.isEmpty ? language("暂无本机项目或会话") : language("没有匹配的项目或会话"))
            }
        } else {
            if let issue = inventory.issue(provider: provider) {
                sidebarNote(issue)
            }
            ForEach(Array(groups.enumerated()), id: \.element.id) { index, group in
                VStack(spacing: 2) {
                    let open = expanded[group.id] ?? (index == 0 || group.rows.contains(where: { isCurrent($0.choice.target) }) || !searchTerm.isEmpty)
                    let namesakes = byName[group.name] ?? []
                    let path = namesakes.count > 1 ? group.path : ""
                    let kind = namesakes.filter { $0.path == group.path }.count > 1
                        ? language(group.project == nil ? "目录会话" : "Codex 项目") : ""
                    groupHeading(group, open: open, subtitle: [kind, path].filter { !$0.isEmpty }.joined(separator: " · "))
                    if open {
                        VStack(spacing: 2) {
                            ForEach(group.rows) { row in
                                let selected = isCurrent(row.choice.target)
                                Button {
                                    expanded[group.id] = true
                                    onSelect(row.choice)
                                } label: {
                                    sessionLabel(row.choice.target, updated: row.updated)
                                        .padding(.horizontal, 8)
                                        .frame(minHeight: 44)
                                        .background { selectionFill(selected) }
                                        .contentShape(Rectangle())
                                }
                                .buttonStyle(.plain)
                                .accessibilityAddTraits(selected ? .isSelected : [])
                                .accessibilityIdentifier("sessions.row." + row.id)
                            }
                        }
                        .padding(.leading, 6)
                        .overlay(alignment: .leading) {
                            Rectangle().fill(palette.line).frame(width: 1)
                        }
                        .padding(.leading, 10)
                        .padding(.bottom, 3)
                    }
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
        HStack(spacing: 2) {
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
                    Text(group.rows.count, format: .number)
                        .font(.caption.monospacedDigit())
                        .foregroundStyle(palette.muted)
                }
                .padding(.leading, 5)
                .frame(minHeight: 44)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityValue(open ? language("已展开", "Expanded", "展開中") : language("已折叠", "Collapsed", "折りたたみ"))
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

    private func sessionLabel(_ target: ConversationTarget, updated: Date? = nil) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(target.title.isEmpty ? language("未命名会话") : target.title)
                .font(.subheadline.weight(.medium))
                .lineLimit(1)
            HStack(spacing: 5) {
                Text(SessionInventory.providerName(target.provider))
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
                ForEach(searchHits, id: \.self["thread"]["id"].string) { hit in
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
                if openingHit == thread["id"].string { ProgressView().controlSize(.small) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(openingHit != nil)
        .accessibilityIdentifier("sessions.result." + thread["id"].string)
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

private struct SidebarGlassSurface: ViewModifier {
    let palette: NaroWorkspacePalette
    let colorScheme: ColorScheme

    func body(content: Content) -> some View {
        content
            .background {
                Group {
                    if colorScheme == .dark {
                        ZStack {
                            Rectangle().fill(.ultraThinMaterial)
                            palette.canvas.opacity(0.42)
                        }
                    } else {
                        palette.paper
                    }
                }
                .ignoresSafeArea(.container, edges: [.top, .bottom, .leading])
            }
            .overlay(alignment: .trailing) {
                Rectangle()
                    .fill(palette.line.opacity(colorScheme == .dark ? 0.7 : 0.85))
                    .frame(width: 0.5)
                    .ignoresSafeArea(.container, edges: [.top, .bottom])
                    .allowsHitTesting(false)
            }
    }
}
