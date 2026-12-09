import SwiftUI

struct ConversationReferencePicker: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.dismiss) private var dismiss
    @Environment(\.colorScheme) private var colorScheme
    @FocusState private var searching: Bool
    let client: NaroClient
    let directory: DeviceDirectory
    let currentID: String?
    let currentProject: String?
    let attached: [ConversationReference]
    let onChoose: (ConversationReference) -> Void
    @State private var query = ""
    @State private var source: URL?
    @State private var candidates: [ReferenceRow]?
    @State private var warning: String?
    @State private var picking: ConversationReference?
    @State private var expanded: [String: Bool] = [:]
    @State private var searchExpanded: [String: Bool] = [:]
    @State private var pendingCollapse: (groupID: String, anchorID: String, inSearch: Bool, revision: Int)?

    private var address: URL { source ?? client.address }
    private var term: String { query.trimmingCharacters(in: .whitespacesAndNewlines) }
    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }
    private var horizontalInset: CGFloat { 20 }

    private struct Group: Identifiable {
        let id: String
        let name: String
        let rows: [ReferenceRow]
    }

    private var groups: [Group] {
        let sameDevice = address == client.address
        let visible = (candidates ?? []).filter { item in
            let id = item.id
            return (!sameDevice || id != currentID)
                && !attached.contains { reference in
                    sameDevice ? reference.id == id :
                        reference.deviceID == address.lastPathComponent && reference.conversationID == id
                }
                && (term.isEmpty || item.reference.title.localizedCaseInsensitiveContains(term)
                    || item.project.localizedCaseInsensitiveContains(term))
        }
        let byProject = Dictionary(grouping: visible, by: \.projectID)
        var seen: Set<String> = []
        var groups = visible.compactMap { item -> Group? in
            let id = item.projectID
            guard seen.insert(id).inserted, let rows = byProject[id] else { return nil }
            return Group(id: id, name: item.project, rows: rows)
        }
        if sameDevice, let index = groups.firstIndex(where: { $0.id == currentProject }), index > 0 {
            let current = groups.remove(at: index)
            groups.insert(current, at: 0)
        }
        return groups
    }

    var body: some View {
        VStack(spacing: 0) {
            header
            let devices = directory.referenceDevices(for: client)
            if devices.count > 1 { deviceTabs(devices) }
            searchField
                .padding(.horizontal, horizontalInset)
                .padding(.top, 4)
                .padding(.bottom, 14)
                .disabled(picking != nil)
            if let warning, candidates != nil {
                Text(language(warning)).font(.footnote).foregroundStyle(palette.danger)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, horizontalInset)
                    .padding(.bottom, 10)
            }
            Rectangle().fill(palette.line).frame(height: 0.5).accessibilityHidden(true)
            projectList
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .background { palette.paper.ignoresSafeArea(.container) }
        .presentationBackground(palette.paper)
        .presentationDragIndicator(.visible)
        .onChange(of: query) { _, _ in
            searchExpanded = [:]
            pendingCollapse = nil
        }
        .task(id: address) { await loadCandidates(from: address) }
        .task(id: picking?.id) {
            guard let reference = picking else { return }
            await attach(reference, from: address)
        }
    }

    private var header: some View {
        HStack(spacing: 12) {
            Text(language("引用会话"))
                .font(.title2.weight(.semibold))
                .foregroundStyle(palette.ink)
                .accessibilityAddTraits(.isHeader)
                .accessibilityIdentifier("conversation.referencePickerTitle")
            Spacer(minLength: 0)
            Button { dismiss() } label: {
                Image(systemName: "xmark")
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(palette.muted)
                    .frame(width: 32, height: 32)
                    .background(palette.soft, in: Circle())
                    .frame(width: 44, height: 44)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(language("关闭"))
        }
        .padding(.leading, horizontalInset)
        .padding(.trailing, 14)
        .padding(.top, 12)
        .padding(.bottom, 8)
    }

    private func deviceTabs(_ devices: [NaroDevice]) -> some View {
        ScrollView(.horizontal) {
            HStack(spacing: 6) {
                ForEach(devices) { device in
                    let selected = device.address == address
                    Button {
                        guard !selected else { return }
                        searching = false
                        candidates = nil
                        warning = nil
                        source = device.address
                    } label: {
                        HStack(spacing: 6) {
                            Image(systemName: "desktopcomputer").font(.footnote)
                                .accessibilityHidden(true)
                            Text(device.title(language)).font(.subheadline.weight(selected ? .semibold : .medium))
                                .lineLimit(1)
                                .frame(maxWidth: 184, alignment: .leading)
                        }
                        .foregroundStyle(selected ? palette.ink : palette.muted)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 7)
                        .background(
                            selected ? palette.accent.opacity(colorScheme == .dark ? 0.22 : 0.13) : palette.soft,
                            in: Capsule()
                        )
                        .frame(minHeight: 44)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityAddTraits(selected ? .isSelected : [])
                }
            }
            .padding(.horizontal, horizontalInset)
        }
        .scrollIndicators(.hidden)
        .disabled(picking != nil)
        .padding(.bottom, 6)
    }

    private var searchField: some View {
        let prompt = language("搜索会话或项目")
        return HStack(spacing: 10) {
            Image(systemName: "magnifyingglass")
                .font(.system(size: 15, weight: .medium))
                .foregroundStyle(palette.muted)
                .accessibilityHidden(true)
            TextField(prompt, text: $query, prompt: Text(prompt).foregroundColor(palette.placeholder))
                .font(.subheadline)
                .foregroundStyle(palette.ink)
                .autocorrectionDisabled()
                .textInputAutocapitalization(.never)
                .focused($searching)
                .submitLabel(.search)
                .onSubmit { searching = false }
                .accessibilityIdentifier("conversation.referenceSearch")
            if !query.isEmpty {
                Button { query = "" } label: {
                    Image(systemName: "xmark.circle.fill")
                        .font(.system(size: 14))
                        .foregroundStyle(palette.muted)
                        .frame(width: 44, height: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(language("清空搜索"))
            }
        }
        .padding(.leading, 14)
        .padding(.trailing, query.isEmpty ? 14 : 0)
        .frame(minHeight: 46)
        .background(palette.soft, in: RoundedRectangle(cornerRadius: 13))
        .overlay {
            if searching {
                RoundedRectangle(cornerRadius: 13).strokeBorder(palette.accent.opacity(0.55), lineWidth: 1)
                    .allowsHitTesting(false)
            }
        }
    }

    private var projectList: some View {
        let groups = groups
        return ScrollViewReader { scroll in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0, pinnedViews: [.sectionHeaders]) {
                    Color.clear.frame(height: 0).id("reference-list-top")
                    if let warning, candidates == nil {
                        status(language(warning), icon: "exclamationmark.circle", color: palette.danger)
                    } else if candidates == nil {
                        HStack(spacing: 10) {
                            ProgressView().controlSize(.small).accessibilityHidden(true)
                            Text(language("正在加载会话…")).font(.subheadline)
                        }
                        .foregroundStyle(palette.muted)
                        .frame(maxWidth: .infinity)
                        .padding(.top, 36)
                    } else if groups.isEmpty && warning == nil {
                        status(language(term.isEmpty ? "没有可引用的会话" : "没有匹配的会话"),
                               icon: term.isEmpty ? "bubble.left.and.bubble.right" : "magnifyingglass", color: palette.muted)
                    }
                    ForEach(groups) { group in
                        let open = term.isEmpty ? expanded[group.id] ?? (group.id == groups.first?.id)
                            : searchExpanded[group.id] ?? true
                        let anchorID = "reference-group:" + group.id
                        Section {
                            Color.clear.frame(height: 0).id(anchorID)
                            if open {
                                ForEach(group.rows, content: sessionRow)
                            }
                        } header: {
                            projectHeader(group, open: open) {
                                if open {
                                    pendingCollapse = (group.id, anchorID, !term.isEmpty, (pendingCollapse?.revision ?? 0) + 1)
                                } else if term.isEmpty {
                                    expanded[group.id] = true
                                } else {
                                    searchExpanded[group.id] = true
                                }
                            }
                        }
                    }
                }
                .padding(.horizontal, horizontalInset)
                .padding(.bottom, 14)
            }
            .scrollDismissesKeyboard(.interactively)
            .accessibilityIdentifier("conversation.referenceList")
            .onChange(of: term) { _, _ in scroll.scrollTo("reference-list-top", anchor: .top) }
            .onChange(of: address) { _, _ in scroll.scrollTo("reference-list-top", anchor: .top) }
            .task(id: pendingCollapse?.revision) {
                guard let pending = pendingCollapse else { return }
                scroll.scrollTo(pending.anchorID)
                await Task.yield()
                guard !Task.isCancelled else { return }
                if pending.inSearch { searchExpanded[pending.groupID] = false }
                else { expanded[pending.groupID] = false }
            }
        }
    }

    private func projectHeader(_ group: Group, open: Bool, toggle: @escaping () -> Void) -> some View {
        let current = address == client.address && group.id == currentProject
        let title = group.name.isEmpty ? language("会话") : group.name
        let state = open ? language("已展开", "Expanded", "展開中") : language("已折叠", "Collapsed", "折りたたみ")
        return Button(action: toggle) {
            HStack(spacing: 11) {
                Image(systemName: current ? "folder.fill" : "folder")
                    .font(.subheadline)
                    .foregroundStyle(current ? palette.accent : palette.muted)
                    .frame(width: 20)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text(title).font(.subheadline.weight(.semibold)).foregroundStyle(palette.ink)
                        .lineLimit(2)
                    if current {
                        Text(language("当前项目")).font(.caption2).foregroundStyle(palette.accent)
                    }
                }
                Spacer(minLength: 6)
                Text(group.rows.count, format: .number).font(.caption.monospacedDigit())
                    .foregroundStyle(palette.muted)
                Image(systemName: open ? "chevron.down" : "chevron.right")
                    .font(.system(size: 10, weight: .semibold))
                    .foregroundStyle(palette.muted).frame(width: 12).accessibilityHidden(true)
            }
            .padding(.horizontal, 4)
            .padding(.vertical, 8)
            .frame(minHeight: 49)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .background(palette.paper)
        .overlay(alignment: .bottom) {
            Rectangle().fill(palette.line).frame(height: 0.5).allowsHitTesting(false).accessibilityHidden(true)
        }
        .disabled(picking != nil)
        .accessibilityValue(state)
        .accessibilityIdentifier("conversation.referenceProject." + group.id)
    }

    private func sessionRow(_ row: ReferenceRow) -> some View {
        let waiting = picking?.id == row.id
        return Button {
            searching = false
            if address == client.address { onChoose(row.reference) }
            else { picking = row.reference }
        } label: {
            HStack(spacing: 11) {
                VStack(alignment: .leading, spacing: 4) {
                    Text(row.reference.title.isEmpty ? language("未命名会话") : row.reference.title)
                        .font(.subheadline).foregroundStyle(palette.ink).lineLimit(2)
                    if !row.providers.isEmpty {
                        HStack(spacing: 6) {
                            ForEach(row.providers, id: \.self) { provider in
                                if ProviderLogo.asset(for: provider) != nil {
                                    ProviderLogo(provider: provider)
                                } else {
                                    Text(SessionInventory.providerName(provider))
                                        .font(.caption2).foregroundStyle(palette.muted).lineLimit(1)
                                }
                            }
                        }
                        .accessibilityHidden(true)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                if waiting {
                    ProgressView().controlSize(.small).frame(width: 20)
                } else {
                    Image(systemName: "plus")
                        .font(.system(size: 14, weight: .medium)).frame(width: 20)
                }
            }
            .foregroundStyle(palette.accent)
            .padding(.leading, 12)
            .padding(.trailing, 4)
            .padding(.vertical, 8)
            .frame(minHeight: 52)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(picking != nil)
        .accessibilityValue(waiting ? language("正在添加会话引用…")
                            : row.providers.map { SessionInventory.providerName($0) }.joined(separator: ", "))
        .accessibilityIdentifier("conversation.referenceOption." + row.id)
    }

    private func status(_ text: String, icon: String, color: Color) -> some View {
        VStack(spacing: 10) {
            Image(systemName: icon).font(.title3).accessibilityHidden(true)
            Text(text).font(.subheadline).multilineTextAlignment(.center)
        }
        .foregroundStyle(color)
        .frame(maxWidth: .infinity)
        .padding(.vertical, 30)
    }

    private struct ReferenceRow: Identifiable {
        let reference: ConversationReference
        let providers: [String]
        let projectID: String
        let project: String
        var id: String { reference.id }

        init?(_ item: JSON) {
            guard let reference = ConversationReference(item) else { return nil }
            self.reference = reference
            var seen = Set<String>()
            providers = (item["linked_providers"].array.map(\.string) + [item["provider"].string])
                .filter { !$0.isEmpty && seen.insert($0).inserted }
            project = item["project"].string
            projectID = item["project_id"].optionalString ?? project
        }
    }

    private func loadCandidates(from address: URL) async {
        candidates = nil
        warning = nil
        expanded = [:]
        searchExpanded = [:]
        pendingCollapse = nil
        do {
            let (_, data) = try await directory.requestReference(from: address, "/conversation-references")
            try Task.checkCancellation()
            candidates = data["items"].array.compactMap(ReferenceRow.init)
        } catch {
            if !Task.isCancelled {
                warning = (error as? NaroProblem)?.status == 404
                    ? "电脑端版本暂不支持引用会话。" : error.localizedDescription
            }
        }
    }

    private func attach(_ reference: ConversationReference, from address: URL) async {
        warning = nil
        defer { if picking == reference { picking = nil } }
        do {
            let identity = try await client.request("/conversation-references/context")
            guard let destination = identity["device_id"].optionalString else {
                throw NaroProblem("请先连接来源设备。")
            }
            let (_, authorization) = try await directory.requestReference(
                from: address, "/conversation-references/\(NaroClient.segment(reference.id))/grant",
                body: ["destination_device_id": .text(destination)]
            )
            guard let grant = authorization["grant"].optionalString else {
                throw NaroProblem("会话引用授权已失效。")
            }
            let result = try await client.request("/conversation-references/link", body: [
                "device_id": .text(address.lastPathComponent), "grant": .text(grant),
            ])
            try Task.checkCancellation()
            guard let linked = ConversationReference(result) else { throw NaroProblem(ConversationReference.unavailable) }
            onChoose(linked)
        } catch {
            if !Task.isCancelled { warning = error.localizedDescription }
        }
    }
}
