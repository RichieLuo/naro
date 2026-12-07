import SwiftUI

struct NaroSettingsView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.dismiss) private var dismiss
    @Binding var language: NaroLanguage
    @Binding var appearance: NaroAppearance
    @Binding var effortDisplay: NaroEffortDisplay
    @Binding var pendingBehavior: String
    @AppStorage private var storedSessionDefaults: Data
    let directory: DeviceDirectory
    @State private var expanded: Field?
    @State private var showPrivacy = false
    @State private var showLinkOptions = false
    @State private var changingAccount = false
    @State private var confirmDeleteAccount = false
    @State private var accountError = ""

    private enum Field: String {
        case language, appearance, defaultEngine, effortDisplay, sendMode
    }

    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }
    private var pageBackground: Color { colorScheme == .dark ? palette.canvas : palette.paper }

    init(
        language: Binding<NaroLanguage>, appearance: Binding<NaroAppearance>,
        effortDisplay: Binding<NaroEffortDisplay>, pendingBehavior: Binding<String>,
        directory: DeviceDirectory
    ) {
        _language = language
        _appearance = appearance
        _effortDisplay = effortDisplay
        _pendingBehavior = pendingBehavior
        self.directory = directory
        let key = directory.client.map { NewSessionDefaults.key(for: $0.address) } ?? "naro.ios.default-session-model"
        _storedSessionDefaults = AppStorage(wrappedValue: Data(), key)
    }

    private var sessionDefaults: NewSessionDefaults {
        get { NewSessionDefaults.decode(storedSessionDefaults) }
        nonmutating set {
            if let encoded = try? JSONEncoder().encode(newValue) { storedSessionDefaults = encoded }
        }
    }

    var body: some View {
        ScrollView {
            sections
                .frame(maxWidth: 480)
                .padding(.horizontal, 16)
                .padding(.vertical, 16)
                .frame(maxWidth: .infinity)
        }
        .foregroundStyle(palette.ink)
        .background(pageBackground.ignoresSafeArea())
        .modifier(SettingsDropdownMenu(
            identifier: expanded.map { "settings." + $0.rawValue },
            choices: expanded.map(choices) ?? [],
            selection: expanded.map(selectedID),
            onChoose: { id in
                guard let expanded else { return }
                select(id, in: expanded)
                self.expanded = nil
            }
        ))
        .navigationTitle(language("设置"))
        .navigationBarTitleDisplayMode(.inline)
        .toolbar(.visible, for: .navigationBar)
        .toolbarBackground(pageBackground, for: .navigationBar)
        .toolbarBackground(.visible, for: .navigationBar)
        .accessibilityElement(children: .contain)
        .accessibilityAction(.escape, close)
        .sheet(isPresented: $showPrivacy) {
            NaroPrivacySheet(relayURL: directory.relayURLString)
        }
    }

    private var sections: some View {
        VStack(spacing: 12) {
            section(language("通用")) {
                VStack(spacing: 16) {
                    field(.language, title: language("界面语言"))
                    field(.appearance, title: language("外观"),
                          hint: language("跟随当前设备的系统外观，切换后立即生效。"))
                }
            }
            section(language("会话")) {
                VStack(spacing: 16) {
                    if let client = directory.client, client.paired {
                        field(.defaultEngine, title: language("默认引擎"))
                        DefaultSessionModelSettings(
                            client: client,
                            defaults: Binding(get: { sessionDefaults }, set: { sessionDefaults = $0 })
                        )
                    }
                    field(.effortDisplay, title: language("思考强度显示"))
                    field(.sendMode, title: language("回复期间的发送方式"),
                          hint: language("加入队列会在当前回复结束后发送。引导会话会把消息送入正在回复的当前轮。"))
                }
            }
            section(language("登录与隐私")) {
                VStack(alignment: .leading, spacing: 10) {
                    if let account = directory.account {
                        accountSettings(account)
                    } else {
                        Text(language("尚未登录 Naro 账号。"))
                            .font(.system(size: 13))
                            .foregroundStyle(palette.muted)
                        RelayLoginSection(directory: directory, showPrivacy: { showPrivacy = true }, issue: $accountError)
                    }
                    if !accountError.isEmpty {
                        Text(language(accountError)).font(.caption).foregroundStyle(palette.danger)
                    }
                }
            }
        }
    }

    private func accountSettings(_ account: RelayAccountSession) -> some View {
        let linked = RelayLoginProvider.allCases.filter { directory.linkedProviders.contains($0.id) }
        let available = RelayLoginProvider.allCases.filter {
            directory.configuredProviders?.contains($0.id) == true && !directory.linkedProviders.contains($0.id)
        }
        return VStack(alignment: .leading, spacing: 0) {
            VStack(alignment: .leading, spacing: 5) {
                Text(language("当前登录方式：{provider}", ["provider": RelayLoginProvider(rawValue: account.provider)?.name ?? account.provider]))
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(palette.ink)
                if linked.count > 1 {
                    Text(language("已绑定：{providers}", ["providers": linked.map(\.name).formatted(.list(type: .and).locale(language.locale))]))
                }
                Text(language("名下电脑：{count} 台", ["count": String(directory.cloudDevices.count)]))
            }
            .font(.footnote)
            .foregroundStyle(palette.muted)
            .padding(.bottom, 10)

            if directory.supportsAccountLinking && !available.isEmpty {
                Divider()
                accountAction("绑定其他账号", icon: "link", disclosure: showLinkOptions ? "chevron.up" : "chevron.down") {
                    showLinkOptions.toggle()
                }
                .accessibilityIdentifier("settings.link")
                if showLinkOptions {
                    ForEach(available) { provider in
                        Button {
                            accountError = ""
                            Task {
                                do {
                                    try await directory.linkAccount(provider: provider)
                                    showLinkOptions = false
                                } catch { accountError = error.localizedDescription }
                            }
                        } label: {
                            Text(language("绑定 {provider}", ["provider": provider.name]))
                                .font(.subheadline.weight(.medium))
                                .foregroundStyle(palette.accent)
                                .padding(.leading, 30)
                                .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("settings.link." + provider.id)
                    }
                }
            } else if !directory.providersError.isEmpty {
                Button(language("重试")) { Task { await directory.refreshAuthProviders(force: true) } }
                    .font(.footnote)
                    .accessibilityHint(language(directory.providersError))
            }
            Divider()
            accountAction("数据与隐私", icon: "hand.raised", disclosure: "chevron.right") { showPrivacy = true }
                .accessibilityIdentifier("settings.privacy")
            Divider()
            if confirmDeleteAccount {
                Text(language("将立即删除云端内部用户 ID、第三方登录关联、名下电脑绑定与活跃会话，并立即切断所有远程接入。反代访问日志与备份将按对应中继部署的保留规则自然清除。本机项目文件与 CLI 历史不会被删除。"))
                    .font(.footnote)
                    .foregroundStyle(palette.muted)
                    .padding(.top, 10)
                accountAction("取消", icon: "xmark") { confirmDeleteAccount = false }
                accountAction("确认永久删除", icon: "trash", role: .destructive) {
                    changingAccount = true
                    Task {
                        do {
                            try await directory.deleteCloudAccount()
                            confirmDeleteAccount = false
                        } catch { accountError = error.localizedDescription }
                        changingAccount = false
                    }
                }
            } else {
                accountAction("删除 Naro 账号及云端数据", icon: "trash", role: .destructive) {
                    confirmDeleteAccount = true
                    accountError = ""
                }
                .accessibilityIdentifier("settings.delete")
            }
            Button(role: .destructive) {
                changingAccount = true
                Task {
                    await directory.logoutCloudAccount()
                    changingAccount = false
                }
            } label: {
                Label(language("退出登录"), systemImage: "rectangle.portrait.and.arrow.right")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(palette.danger)
                    .padding(.horizontal, 16)
                    .frame(maxWidth: .infinity, minHeight: 44)
                    .background(palette.dangerSurface, in: .rect(cornerRadius: 12))
                    .overlay { RoundedRectangle(cornerRadius: 12).strokeBorder(palette.danger) }
                    .contentShape(.rect(cornerRadius: 12))
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("settings.logout")
            .padding(.top, 8)
        }
        .disabled(changingAccount || directory.authBusy)
        .task(id: account) {
            accountError = ""
            confirmDeleteAccount = false
            showLinkOptions = false
            async let providers: Void = directory.refreshAuthProviders(force: true)
            await directory.refreshCloudAccount()
            await providers
        }
    }

    private func accountAction(_ title: String, icon: String, disclosure: String? = nil,
                               role: ButtonRole? = nil, action: @escaping () -> Void) -> some View {
        Button(role: role, action: action) {
            HStack(spacing: 10) {
                Image(systemName: icon).frame(width: 20)
                Text(language(title))
                Spacer(minLength: 0)
                if let disclosure {
                    Image(systemName: disclosure)
                        .font(.caption2.weight(.semibold)).foregroundStyle(palette.muted)
                }
            }
            .font(.subheadline.weight(.medium))
            .foregroundStyle(role == .destructive ? palette.danger : palette.ink)
            .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    private func section<Fields: View>(_ title: String, @ViewBuilder fields: () -> Fields) -> some View {
        VStack(alignment: .leading, spacing: 11) {
            Text(title)
                .font(.system(size: 14, weight: .semibold))
                .foregroundStyle(palette.muted)
                .accessibilityAddTraits(.isHeader)
            fields()
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(
            palette.ink.opacity(colorScheme == .dark ? 0.06 : 0.04),
            in: RoundedRectangle(cornerRadius: 18, style: .continuous)
        )
    }

    private func field(_ field: Field, title: String, hint: String? = nil) -> some View {
        let value = selectedID(field)
        let choice = choices(field).first { $0.id == value }
        let displayValue: String = {
            if let choice { return choice.title }
            if field == .defaultEngine, value != "automatic" {
                return "\(SessionInventory.providerName(value)) (\(language("不可用")))"
            }
            return value
        }()
        let displayProvider = choice?.provider ?? (field == .defaultEngine && value != "automatic" ? value : nil)
        return VStack(alignment: .leading, spacing: 8) {
            Text(title).font(.system(size: 14, weight: .semibold))
            SettingsDropdownButton(
                title: title, value: displayValue, identifier: "settings." + field.rawValue,
                expanded: expanded == field, provider: displayProvider
            ) {
                expanded = expanded == field ? nil : field
            }
            if let hint {
                Text(hint)
                    .font(.system(size: 13))
                    .lineSpacing(4)
                    .foregroundStyle(palette.muted)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private func choices(_ field: Field) -> [SettingsDropdownChoice] {
        switch field {
        case .language:
            NaroLanguage.allCases.map { SettingsDropdownChoice(id: $0.rawValue, title: $0.title) }
        case .appearance:
            NaroAppearance.allCases.map { SettingsDropdownChoice(id: $0.rawValue, title: $0.title(language)) }
        case .defaultEngine:
            [SettingsDropdownChoice(id: "automatic", title: language("自动选择"))] + (directory.client?.activeProviders ?? SessionInventory.providers).map {
                SettingsDropdownChoice(id: $0, title: SessionInventory.providerName($0), provider: $0)
            }
        case .effortDisplay:
            NaroEffortDisplay.allCases.map { SettingsDropdownChoice(id: $0.rawValue, title: $0.title(language)) }
        case .sendMode:
            [.init(id: "queue", title: language("加入队列")), .init(id: "steer", title: language("引导会话"))]
        }
    }

    private func selectedID(_ field: Field) -> String {
        switch field {
        case .language: language.rawValue
        case .appearance: appearance.rawValue
        case .defaultEngine: sessionDefaults.engine ?? "automatic"
        case .effortDisplay: effortDisplay.rawValue
        case .sendMode: pendingBehavior
        }
    }

    private func select(_ id: String, in field: Field) {
        switch field {
        case .language:
            if let choice = NaroLanguage(rawValue: id) { language = choice }
        case .appearance:
            if let choice = NaroAppearance(rawValue: id) { appearance = choice }
        case .defaultEngine:
            sessionDefaults.engine = id == "automatic" ? nil : id
        case .effortDisplay:
            if let choice = NaroEffortDisplay(rawValue: id) { effortDisplay = choice }
        case .sendMode:
            pendingBehavior = id
        }
    }

    private func close() {
        if expanded != nil { expanded = nil }
        else { dismiss() }
    }
}

private struct DefaultSessionModelSettings: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    let client: NaroClient
    @Binding var defaults: NewSessionDefaults
    @State private var showingPicker = false
    @State private var expandedDropdown: ModelPickerDropdown?
    @State private var panelHeight: CGFloat = 220
    @State private var provider = "codex"
    @State private var request: UUID?
    @State private var error = ""

    private var saved: NewSessionModel? { defaults.configs[provider] }
    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }
    private var model: JSON? {
        ConversationModel.availableModels(in: client.modelCatalogs.catalogs[provider])
            .first { $0["id"].string == saved?.model }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(language("引擎默认配置")).font(.system(size: 14, weight: .semibold))
            Button {
                provider = defaults.engine ?? "codex"
                showingPicker = true
            } label: {
                HStack(spacing: 6) {
                    Text(language("模型和思考强度")).font(.system(size: 14, weight: .semibold)).lineLimit(1)
                    Spacer(minLength: 0)
                    Image(systemName: "chevron.down")
                        .font(.system(size: 10, weight: .semibold))
                        .foregroundStyle(palette.muted)
                }
                .padding(.horizontal, 14)
                .frame(minHeight: 44)
                .background(palette.ink.opacity(colorScheme == .dark ? 0.09 : 0.05),
                            in: RoundedRectangle(cornerRadius: 13, style: .continuous))
                .contentShape(RoundedRectangle(cornerRadius: 13, style: .continuous))
            }
            .buttonStyle(.plain)
            .accessibilityLabel(language("引擎默认配置"))
            .accessibilityIdentifier("settings.defaultModel")
            Text(language("分别设置每个引擎的模型和思考强度。"))
                .font(.system(size: 13))
                .foregroundStyle(palette.muted)
        }
        .sheet(isPresented: $showingPicker, onDismiss: { expandedDropdown = nil }) {
            let picker = modelPicker
            ScrollView {
                panelContent(picker)
                    .padding(.horizontal, 18)
                    .padding(.top, 20)
                    .padding(.bottom, 12)
                    .onGeometryChange(for: CGFloat.self) { ceil($0.size.height) } action: {
                        panelHeight = $0
                    }
            }
            .modifier(picker.dropdownMenu(language: language))
            .scrollBounceBehavior(.basedOnSize)
            .presentationDetents([.height(panelHeight)])
            .presentationDragIndicator(.visible)
            .presentationContentInteraction(.scrolls)
            .accessibilityAction(.escape) {
                if expandedDropdown != nil { expandedDropdown = nil }
                else { showingPicker = false }
            }
            .task(id: provider) { await loadModels() }
        }
    }

    private var modelPicker: ConversationModelPicker {
        ConversationModelPicker(
            provider: provider, availableProviders: client.activeProviders,
            catalog: client.modelCatalogs.catalogs[provider],
            selectedModel: saved?.model,
            modelsLoading: request != nil, error: error,
            expandedDropdown: $expandedDropdown, allowsAutomatic: true, identifier: "settings.defaultModel",
            onProvider: {
                provider = $0
                error = ""
            },
            onModel: chooseModel,
            onRefresh: { Task { await loadModels(refresh: true) } }
        )
    }

    private func panelContent(_ picker: ConversationModelPicker) -> some View {
        let efforts = ConversationSettingOption.from(model?["reasoning_efforts"] ?? .null)
        return VStack(alignment: .leading, spacing: 10) {
            picker
            if !efforts.isEmpty {
                ConversationEffortControl(
                    efforts: efforts,
                    selection: saved?.effort ?? model?["default_reasoning_effort"].optionalString,
                    identifier: "settings.defaultModel.effort", selectionIdentifier: "settings.defaultModel.effortSelection",
                    onChoose: { defaults.configs[provider]?.effort = $0 }
                )
            }
        }
    }

    private func chooseModel(_ id: String?) {
        guard let id else {
            defaults.configs.removeValue(forKey: provider)
            return
        }
        guard let next = ConversationModel.availableModels(in: client.modelCatalogs.catalogs[provider])
            .first(where: { $0["id"].string == id }) else { return }
        let effort = saved?.effort.flatMap { choice in
            next["reasoning_efforts"].array.contains { $0["id"].string == choice } ? choice : nil
        }
        defaults.configs[provider] = NewSessionModel(model: id, effort: effort)
    }

    private func loadModels(refresh: Bool = false) async {
        let engine = provider
        let id = UUID()
        request = id
        error = ""
        defer { if request == id { request = nil } }
        do {
            _ = try await client.loadModelCatalog(engine, refresh: refresh)
        } catch {
            if !Task.isCancelled, request == id, provider == engine, client.modelCatalogs.catalogs[engine] == nil {
                self.error = error.localizedDescription
            }
        }
    }
}

struct SettingsDropdownChoice: Identifiable {
    let id: String
    let title: String
    var provider: String? = nil
}

struct SettingsDropdownButton: View {
    @Environment(\.colorScheme) private var colorScheme
    let title: String
    let value: String
    let identifier: String
    let expanded: Bool
    var provider: String? = nil
    let onTap: () -> Void

    var body: some View {
        let palette = NaroWorkspacePalette(colorScheme)
        let shape = RoundedRectangle(cornerRadius: 13, style: .continuous)
        Button(action: onTap) {
            HStack(spacing: 6) {
                if let provider { ProviderLogo(provider: provider) }
                Text(value).font(.system(size: 14, weight: .semibold)).lineLimit(1)
                Spacer(minLength: 0)
                Image(systemName: "chevron.down")
                    .font(.system(size: 10, weight: .semibold))
                    .rotationEffect(.degrees(expanded ? 180 : 0))
                    .foregroundStyle(palette.muted)
                    .accessibilityHidden(true)
            }
            .padding(.horizontal, 14)
            .frame(minHeight: 44)
            .foregroundStyle(palette.ink)
            .background(
                expanded
                    ? palette.accent.opacity(colorScheme == .dark ? 0.24 : 0.14)
                    : palette.ink.opacity(colorScheme == .dark ? 0.09 : 0.05),
                in: shape
            )
            .contentShape(shape)
        }
        .buttonStyle(.plain)
        .accessibilityLabel(title)
        .accessibilityValue(value)
        .accessibilityIdentifier(identifier)
        .anchorPreference(key: SettingsFieldBounds.self, value: .bounds) { [identifier: $0] }
    }
}

struct SettingsDropdownMenu: ViewModifier {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let identifier: String?
    let choices: [SettingsDropdownChoice]
    let selection: String?
    var optionIdentifier: String? = nil
    var prefersUpward = false
    var anchorFrame: CGRect? = nil
    var onDismiss: (() -> Void)? = nil
    let onChoose: (String) -> Void

    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }

    func body(content: Content) -> some View {
        content
            .overlayPreferenceValue(SettingsFieldBounds.self) { anchors in
                if let identifier {
                    GeometryReader { proxy in
                        if let bounds = anchors[identifier].map({ proxy[$0] }) ?? anchorFrame,
                           bounds.maxY > 0 && bounds.minY < proxy.size.height {
                            if let onDismiss {
                                Color.clear
                                    .contentShape(Rectangle())
                                    .onTapGesture(perform: onDismiss)
                                    .accessibilityHidden(true)
                            }
                            menu(in: bounds, viewportHeight: proxy.size.height, prefix: optionIdentifier ?? identifier)
                                .transition(.scale(scale: 0.94).combined(with: .opacity))
                        }
                    }
                }
            }
            .animation(reduceMotion ? nil : .snappy(duration: 0.24), value: identifier)
    }

    private func menu(in bounds: CGRect, viewportHeight: CGFloat, prefix: String) -> some View {
        let idealHeight = min(CGFloat(choices.count) * 46 + 10, 286)
        let gap: CGFloat = 6
        let edgeInset: CGFloat = 12
        let below = max(0, viewportHeight - bounds.maxY - edgeInset - gap)
        let above = max(0, bounds.minY - edgeInset - gap)
        let opensUp = (prefersUpward && above >= idealHeight) || (below < idealHeight && above > below)
        let height = max(1, min(idealHeight, opensUp ? above : below))
        return ScrollViewReader { scroll in
            ScrollView {
                VStack(spacing: 2) {
                    ForEach(choices) { choice in
                        option(choice, prefix: prefix)
                    }
                }
                .padding(5)
            }
            .scrollBounceBehavior(.basedOnSize)
            .onAppear {
                if let selection { scroll.scrollTo(selection) }
            }
        }
        .foregroundStyle(palette.ink)
        .frame(width: bounds.width, height: height)
        .naroGlass(
            in: RoundedRectangle(cornerRadius: 18, style: .continuous),
            fallbackFill: palette.paper,
            fallbackStroke: palette.line
        )
        .position(x: bounds.midX, y: opensUp ? bounds.minY - gap - height / 2 : bounds.maxY + gap + height / 2)
    }

    private func option(_ choice: SettingsDropdownChoice, prefix: String) -> some View {
        let selected = choice.id == selection
        let shape = RoundedRectangle(cornerRadius: 12, style: .continuous)
        return Button { onChoose(choice.id) } label: {
            HStack(spacing: 8) {
                if let provider = choice.provider { ProviderLogo(provider: provider) }
                Text(choice.title).font(.system(size: 14, weight: selected ? .semibold : .regular))
                Spacer(minLength: 0)
                if selected {
                    Image(systemName: "checkmark")
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(palette.accent)
                }
            }
            .padding(.horizontal, 12)
            .frame(minHeight: 44)
            .background(selected ? palette.accent.opacity(colorScheme == .dark ? 0.24 : 0.14) : .clear, in: shape)
            .contentShape(shape)
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(selected ? .isSelected : [])
        .accessibilityIdentifier(prefix + "." + (choice.id.isEmpty ? "automatic" : choice.id))
    }
}

private struct SettingsFieldBounds: PreferenceKey {
    static let defaultValue: [String: Anchor<CGRect>] = [:]
    static func reduce(value: inout [String: Anchor<CGRect>], nextValue: () -> [String: Anchor<CGRect>]) {
        value.merge(nextValue()) { _, new in new }
    }
}
