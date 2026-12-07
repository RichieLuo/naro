import SwiftUI

struct ConversationHelperAuthorizationView: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.dismiss) private var dismiss
    @Environment(\.colorScheme) private var colorScheme
    let model: ConversationModel
    @State private var authorization: ConversationHelperAuthorization
    @State private var loaded = false
    @State private var refreshing = false
    @State private var saving = false
    @State private var error: String?
    private var store: ConversationCollaborationStore { model.helperStore }
    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }

    init(model: ConversationModel) {
        self.model = model
        if let existing = model.displayedHelperAuthorization, existing.enabled, !existing.profiles.isEmpty {
            _authorization = State(initialValue: existing)
        } else if !model.helperStore.savedProfiles.isEmpty {
            var auth = ConversationHelperAuthorization()
            auth.profiles = model.helperStore.savedProfiles
            _authorization = State(initialValue: auth)
        } else {
            _authorization = State(initialValue: .init())
        }
    }

    private func defaultNextProvider() -> String {
        let used = Set(authorization.profiles.map(\.provider))
        let order = model.client.activeProviders
        return order.first { $0 != model.destination.provider && !used.contains($0) }
            ?? order.first { $0 != model.destination.provider }
            ?? order.first
            ?? "claude"
    }

    var body: some View {
        VStack(spacing: 0) {
            header
            Divider()
            if let accessError = store.accessError {
                ContentUnavailableView(
                    language("远程访问已关闭", "Remote access disabled", "リモートアクセスが無効です"),
                    systemImage: "lock.shield",
                    description: Text(accessError)
                )
                .frame(maxHeight: .infinity)
            } else {
                members
                Divider()
                footer
            }
        }
        .background(palette.paper)
        .tint(palette.accent)
        .task {
            await store.loadConfiguration()
            await store.loadSavedProfiles()
            if authorization.profiles.isEmpty {
                if !store.savedProfiles.isEmpty {
                    authorization.profiles = store.savedProfiles
                } else {
                    authorization.profiles = [.init(provider: defaultNextProvider())]
                }
            }
            loaded = true
        }
        .onChange(of: store.accessRevision) { _, _ in dismiss() }
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(spacing: 0) {
                ConversationTeamMark().foregroundStyle(palette.accent).padding(.trailing, 8)
                Text(language("智能团队", "Smart Teams", "スマートチーム"))
                    .font(.headline)
                    .accessibilityAddTraits(.isHeader)
                Spacer(minLength: 4)
                Button {
                    refreshing = true
                    Task {
                        defer { refreshing = false }
                        await store.loadConfiguration(refresh: true)
                    }
                } label: {
                    Group {
                        if refreshing || !loaded {
                            ProgressView().controlSize(.small)
                        } else {
                            Image(systemName: "arrow.triangle.2.circlepath")
                        }
                    }
                    .frame(width: 44, height: 44)
                    .contentShape(Rectangle())
                }
                .disabled(refreshing || !loaded || store.accessError != nil)
                .accessibilityLabel(language("刷新模型"))
                Button { dismiss() } label: {
                    Image(systemName: "xmark")
                        .frame(width: 44, height: 44)
                        .contentShape(Rectangle())
                }
                .accessibilityLabel(language("关闭"))
            }
            .buttonStyle(.plain)
            Text(language(
                "主 AI 按需分配任务给团队成员，支持并行协作。",
                "The lead AI delegates tasks to team members, who can work in parallel.",
                "主担当の AI が必要に応じてタスクを振り分け、並行作業を進めます。"
            ))
            .font(.footnote)
            .foregroundStyle(palette.muted)
            .accessibilityIdentifier("collaboration.sourceNotice")
        }
        .foregroundStyle(palette.ink)
        .padding(.horizontal, 16)
        .padding(.bottom, 12)
    }

    private var members: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                ForEach($authorization.profiles) { $profile in
                    let profileID = profile.id
                    ConversationHelperProfileEditor(store: store, profile: $profile, onRemove: authorization.profiles.count > 1 ? {
                        authorization.profiles.removeAll { $0.id == profileID }
                    } : nil)
                }
                if loaded {
                    Button {
                        authorization.profiles.append(.init(provider: defaultNextProvider()))
                    } label: {
                        Label(language("添加团队成员", "Add team member", "メンバーを追加"), systemImage: "plus.circle")
                            .frame(maxWidth: .infinity, minHeight: 44)
                    }
                    .buttonStyle(.bordered)
                    .disabled(authorization.profiles.count >= 12)
                    .accessibilityIdentifier("collaboration.addProfile")
                }
                if let error = error ?? store.configurationError {
                    Text(error).font(.footnote).foregroundStyle(palette.danger)
                }
                if model.displayedHelperAuthorization?.enabled == true || !store.matching(model.helperSelection).isEmpty {
                    Button(language("关闭智能团队", "Disable Smart Teams", "スマートチームをオフにする"), role: .destructive) {
                        Task {
                            do { try await model.disableHelpers(); dismiss() }
                            catch { self.error = error.localizedDescription }
                        }
                    }
                    .frame(minHeight: 44)
                    .disabled(store.mutating || saving)
                    .accessibilityIdentifier("collaboration.disable")
                }
            }
            .padding(16)
            .frame(maxWidth: 660)
            .frame(maxWidth: .infinity)
        }
        .scrollDismissesKeyboard(.interactively)
        .background(palette.canvas)
        .disabled(saving)
    }

    private var footer: some View {
        HStack(spacing: 12) {
            Picker(language("生效范围", "Scope", "適用範囲"), selection: $authorization.scope) {
                Text(language("当前会话", "This session", "このセッション")).tag("session")
                Text(language("仅本轮", "This turn", "今回のみ")).tag("turn")
            }
            .pickerStyle(.segmented)
            .disabled(saving)
            .accessibilityIdentifier("collaboration.scope")
            Button(action: saveAndEnable) {
                Text(language("保存并启用", "Save & Enable", "保存して有効化"))
                    .lineLimit(1)
                    .minimumScaleFactor(0.8)
            }
            .buttonStyle(.borderedProminent)
            .disabled(saving || store.mutating || !loaded || !model.client.online || authorization.profiles.isEmpty)
            .accessibilityIdentifier("collaboration.authorize")
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 12)
        .frame(maxWidth: 660)
    }

    private func saveAndEnable() {
        saving = true
        error = nil
        Task {
            defer { saving = false }
            do {
                let persisted = try await store.syncProfiles(authorization.profiles)
                var next = authorization
                next.enabled = true
                next.profiles = persisted
                if let team = store.matching(model.helperSelection).first(where: {
                    ["active", "parent_finished"].contains($0.status) && $0.data["authorization"]["enabled"].bool
                }) {
                    _ = try await store.action(team.id, "update_profiles", fields: ["profiles": next.json["profiles"]])
                }
                model.authorizeHelpers(next)
                dismiss()
            } catch {
                self.error = error.localizedDescription
            }
        }
    }
}

private struct ConversationHelperProfileEditor: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    let store: ConversationCollaborationStore
    @Binding var profile: ConversationHelperProfile
    let onRemove: (() -> Void)?
    private var catalog: JSON? { store.catalogs[profile.provider] }
    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }
    private var cliDefault: ConversationSettingOption {
        .init(id: "", label: language("跟随 CLI 默认", "Use CLI default", "CLI のデフォルトに従う"))
    }

    var body: some View {
        let models = ConversationHelperModelChoice.from(catalog)
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                ProviderLogo(provider: profile.provider, size: 16)
                Text(profile.displayName)
                    .font(.subheadline.weight(.semibold))
                    .accessibilityAddTraits(.isHeader)
                Spacer(minLength: 4)
                if let onRemove {
                    Button(role: .destructive, action: onRemove) {
                        Image(systemName: "minus.circle")
                            .frame(width: 44, height: 44)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .foregroundStyle(palette.danger)
                    .accessibilityLabel(language("移除团队成员", "Remove team member", "メンバーを削除"))
                }
            }
            .frame(minHeight: 32)
            .accessibilityIdentifier("collaboration.profile.\(profile.id)")

            ConversationHelperChoices(
                title: language("引擎"), options: store.client.activeProviders.map {
                    .init(id: $0, label: SessionInventory.providerName($0))
                }, selection: profile.provider, identifier: "collaboration.profile.provider", showsProviderLogos: true
            ) { profile.selectProvider($0) }

            ConversationHelperChoices(
                title: language("模型"), options: [cliDefault] + models.map { .init(id: $0.id, label: language($0.label)) },
                selection: profile.model ?? "", identifier: "collaboration.profile.model"
            ) { profile.selectModel($0.isEmpty ? nil : $0, catalog: catalog) }

            Group {
                TextField(
                    language("成员名称（可选）", "Name (optional)", "メンバー名（任意）"), text: $profile.name,
                    prompt: Text(language("成员名称（可选）", "Name (optional)", "メンバー名（任意）")).foregroundColor(palette.placeholder)
                )
                    .foregroundStyle(palette.ink)
                TextField(
                    language("擅长 / 职责（可选）", "Specialty / role (optional)", "得意分野・役割（任意）"), text: $profile.purpose,
                    prompt: Text(language("擅长 / 职责（可选）", "Specialty / role (optional)", "得意分野・役割（任意）")).foregroundColor(palette.placeholder),
                    axis: .vertical
                )
                    .foregroundStyle(palette.ink)
            }
            .font(.subheadline)
            .padding(.horizontal, 10)
            .frame(minHeight: 40)
            .background(palette.soft, in: RoundedRectangle(cornerRadius: 10))

            Toggle(language("只读模式", "Read-only mode", "読み取り専用モード"), isOn: Binding(
                get: { profile.readOnly },
                set: { profile.readOnly = $0; if $0 { profile.permissionMode = nil } }
            ))
            .font(.subheadline)
            .padding(.horizontal, 7)
            .frame(minHeight: 44)
            .accessibilityIdentifier("collaboration.profile.readOnly")

            if !profile.readOnly {
                let permissions = ConversationHelperPermissionChoice.from(catalog, host: store.permissions, provider: profile.provider)
                ConversationHelperChoices(
                    title: language("权限模式", "Permission mode", "権限モード"),
                    options: [cliDefault] + permissions.map { .init(id: $0.id, label: language($0.label)) },
                    selection: profile.permissionMode ?? "", identifier: "collaboration.profile.permission"
                ) { profile.permissionMode = $0.isEmpty ? nil : $0 }
            }

            if let choice = profile.selectedChoice(catalog) {
                if !choice.reasoningEfforts.isEmpty {
                    Divider().padding(.vertical, 3)
                    ConversationEffortControl(
                        efforts: choice.reasoningEfforts, selection: profile.reasoningEffort ?? choice.defaultReasoningEffort,
                        identifier: "collaboration.profile.effort", selectionIdentifier: "collaboration.profile.effortSelection"
                    ) { profile.reasoningEffort = $0 }
                }
                if choice.fastMode {
                    let isFast = profile.fastMode ?? choice.defaultFastMode ?? false
                    ConversationFastControl(isOn: isFast, identifier: "collaboration.profile.fast", showsLabel: true) {
                        profile.fastMode = !isFast
                        UISelectionFeedbackGenerator().selectionChanged()
                    }
                }
            }
        }
        .foregroundStyle(palette.ink)
        .padding(12)
        .background(palette.paper, in: RoundedRectangle(cornerRadius: 14))
        .overlay { RoundedRectangle(cornerRadius: 14).strokeBorder(palette.line) }
    }
}

private struct ConversationHelperChoices: View {
    @Environment(\.colorScheme) private var colorScheme
    @State private var expanded = false
    let title: String
    let options: [ConversationSettingOption]
    let selection: String
    let identifier: String
    var showsProviderLogos = false
    let onChoose: (String) -> Void

    var body: some View {
        let palette = NaroWorkspacePalette(colorScheme)
        let selectedLabel = options.first { $0.id == selection }?.label ?? selection
        VStack(spacing: 2) {
            Button { expanded.toggle() } label: {
                HStack(spacing: 8) {
                    Text(title).foregroundStyle(palette.ink)
                    Spacer(minLength: 0)
                    if showsProviderLogos { ProviderLogo(provider: selection) }
                    Text(selectedLabel).lineLimit(1)
                    Image(systemName: expanded ? "chevron.up" : "chevron.down")
                        .font(.system(size: 10, weight: .semibold))
                        .accessibilityHidden(true)
                }
                .font(.subheadline)
                .foregroundStyle(palette.muted)
                .padding(.horizontal, 10)
                .frame(minHeight: 44)
                .background(palette.soft, in: RoundedRectangle(cornerRadius: 10))
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(title)
            .accessibilityValue(selectedLabel)
            .accessibilityIdentifier(identifier)

            if expanded {
                ForEach(options) { option in
                    ConversationSettingChoice(
                        label: option.label, selected: option.id == selection,
                        provider: showsProviderLogos ? option.id : nil
                    ) {
                        onChoose(option.id)
                        expanded = false
                    }
                    .accessibilityIdentifier("\(identifier).\(option.id.isEmpty ? "default" : option.id)")
                }
            }
        }
    }
}

struct ConversationTeamMark: View {
    var size: CGFloat = 16

    var body: some View {
        Canvas { context, surface in
            let scale = min(surface.width, surface.height) / 18
            func circle(_ horizontal: CGFloat, _ vertical: CGFloat, radius: CGFloat) -> Path {
                Path(ellipseIn: CGRect(
                    x: surface.width / 2 + (horizontal - radius) * scale,
                    y: surface.height / 2 + (vertical - radius) * scale,
                    width: radius * 2 * scale, height: radius * 2 * scale
                ))
            }
            for (horizontal, vertical) in [(-6.0, -4.0), (6, -4), (0, 5)] {
                context.stroke(circle(horizontal, vertical, radius: 2), with: .foreground, lineWidth: 1.25 * scale)
            }
            for (horizontal, vertical) in [(-2.1, -4.0), (0, -4), (2.1, -4), (-4, -0.3), (4, -0.3), (-2.5, 1.4), (2.5, 1.4)] {
                context.fill(circle(horizontal, vertical, radius: 0.7), with: .foreground)
            }
        }
        .frame(width: size + 2, height: size + 2)
        .accessibilityHidden(true)
    }
}
