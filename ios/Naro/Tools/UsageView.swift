import SwiftUI

struct UsageView: View {
    let client: NaroClient

    @Environment(\.naroLanguage) private var language
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.timeZone) private var timeZone
    @State private var page = Page.quota
    @State private var period = Period.day
    @State private var provider: String
    @State private var providerDropdownExpanded = false
    @State private var providerButtonFrame: CGRect?
    @State private var requestID: UUID?
    @State private var loading = false
    @State private var manualRefresh = false
    @State private var error: String?
    @State private var confirmation = false
    @State private var resetID: String?
    @State private var resetting = false
    @State private var resetNotice: String?

    init(client: NaroClient, initialProvider: String = "codex") {
        self.client = client
        _provider = State(initialValue: Self.providers.contains(initialProvider) ? initialProvider : "codex")
    }

    private enum Page: String, CaseIterable {
        case quota = "账号额度"
        case tokens = "Token 用量"
    }

    private enum Period: String, CaseIterable {
        case day = "24h"
        case week = "7d"
        case month = "30d"

        var title: String {
            switch self {
            case .day: "最近 24 小时"
            case .week: "最近 7 天"
            case .month: "最近 30 天"
            }
        }
    }

    private static let providers = SessionInventory.providers

    private var selectedRequest: String {
        page == .tokens ? "/usage" : "/quotas/\(provider)"
    }

    private var tokenWindow: JSON? {
        client.usageReport("/usage")?["windows"].array.first { $0["period"].string == period.rawValue }
    }

    private var selectedQuota: JSON? { client.usageReport("/quotas/\(provider)") }

    private var hasSelectedReport: Bool {
        page == .tokens ? tokenWindow != nil : selectedQuota != nil
    }

    private var resetKey: String {
        "naro.ios.quota-reset." + client.address.absoluteString
    }

    var body: some View {
        List {
            Section {
                Picker(language("用量"), selection: $page) {
                    ForEach(Page.allCases, id: \.self) { page in
                        Text(language(page.rawValue)).tag(page)
                            .accessibilityIdentifier("usage.page." + String(describing: page))
                    }
                }
                .pickerStyle(.segmented)
                .accessibilityIdentifier("usage.page")

                if page == .tokens {
                    Picker(language("统计时段"), selection: $period) {
                        ForEach(Period.allCases, id: \.self) { period in
                            Text(language(period.title)).tag(period)
                                .accessibilityIdentifier("usage.period." + period.rawValue)
                        }
                    }
                    .pickerStyle(.segmented)
                    .accessibilityIdentifier("usage.period")
                } else {
                    ProviderPicker(
                        title: language("选择额度引擎"),
                        selection: provider,
                        identifier: "usage.provider",
                        expanded: providerDropdownExpanded,
                        providers: client.activeProviders
                    ) {
                        providerDropdownExpanded.toggle()
                    }
                    .onGeometryChange(for: CGRect.self) {
                        $0.frame(in: .named("usage.dropdownSpace"))
                    } action: {
                        providerButtonFrame = $0
                    }
                }
            }
            if let updated = client.usageUpdatedAt(selectedRequest) {
                let time = updated.formatted(localDateTime.year().month().day().hour().minute())
                Text(language("最近更新 {time}", ["time": time]))
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                    .accessibilityIdentifier("usage.updated")
            }
            if let error {
                Label(language(error), systemImage: "exclamationmark.circle").foregroundStyle(.red)
            }
            if page == .tokens {
                tokenSections
            } else {
                quotaSections
            }
        }
        .coordinateSpace(name: "usage.dropdownSpace")
        .modifier(SettingsDropdownMenu(
            identifier: providerDropdownExpanded && page == .quota ? "usage.provider" : nil,
            choices: ProviderPicker.choices(for: client.activeProviders),
            selection: provider,
            optionIdentifier: "usage.provider",
            anchorFrame: providerButtonFrame,
            onDismiss: { providerDropdownExpanded = false },
            onChoose: { nextProvider in
                providerDropdownExpanded = false
                provider = nextProvider
            }
        ))
        .onChange(of: page) { _, _ in
            providerDropdownExpanded = false
        }
        .navigationTitle(language("用量"))
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                if loading && manualRefresh && hasSelectedReport {
                    ProgressView()
                } else {
                    Button {
                        Task { await load(force: true) }
                    } label: {
                        Image(systemName: "arrow.clockwise")
                            .accessibilityLabel(language(page == .tokens ? "刷新用量" : "刷新额度"))
                    }
                    .disabled((loading && !hasSelectedReport) || (page == .quota && provider == "codex" && resetting))
                }
            }
        }
        .onChange(of: client.activeProviders, initial: true) { _, available in
            if let first = available.first, !available.contains(provider) {
                provider = first
            }
        }
        .task(id: scenePhase == .active ? selectedRequest : nil) {
            if scenePhase == .active && (page == .tokens || !client.activeProviders.isEmpty) {
                await load()
            }
        }
        .task(id: client.address) {
            resetID = UserDefaults.standard.string(forKey: resetKey)
            if resetID != nil { resetNotice = "上一次重置结果尚未确认。" }
        }
        .refreshable { await load(force: true) }
        .confirmationDialog(language("重置 Codex 额度"), isPresented: $confirmation, titleVisibility: .visible) {
            Button(language("确认重置")) {
                reset(id: UUID().uuidString)
            }
            .accessibilityIdentifier("usage.confirmReset")
            Button(language("取消"), role: .cancel) {}
        } message: {
            Text(language("使用 1 次重置机会，立即重置符合条件的 Codex 额度。"))
        }
    }

    @ViewBuilder
    private var tokenSections: some View {
        if let window = tokenWindow {
            let counts = window["total"]
            let providers = window["providers"].array
            let total = tokenTotal(counts)
            Section {
                VStack(alignment: .leading, spacing: 14) {
                    HStack(alignment: .firstTextBaseline, spacing: 7) {
                        Text(tokenCount(total)).font(.system(.largeTitle, design: .rounded, weight: .bold))
                            .monospacedDigit()
                        Text("Tokens").font(.subheadline).foregroundStyle(.secondary)
                    }
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel("\(exactCount(total)) Tokens")
                    .accessibilityIdentifier("usage.total")
                    if total > 0 {
                        shareBar(providers, total: total)
                    }
                    Divider()
                    metrics(counts)
                }
                .padding(.vertical, 5)
            } header: {
                Text(language("总消耗"))
            }
            Section {
                ForEach(Array(providers.enumerated()), id: \.offset) { _, engine in
                    providerRow(engine, total: total)
                }
            } header: {
                Text(language("各引擎明细"))
            } footer: {
                Text(language("统计所连接电脑上的 CLI 历史。输入含缓存读取和写入。"))
            }
        } else if loading {
            loadingRow("正在读取 Token 用量…")
        }
    }

    private func loadingRow(_ title: String) -> some View {
        let label = language(title)
        return HStack(spacing: 10) {
            ProgressView()
                .controlSize(.small)
            Text(label)
                .font(.subheadline)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(label)
        .accessibilityIdentifier("usage.loading")
        .frame(maxWidth: .infinity)
        .padding(.vertical, 10)
    }

    private func shareBar(_ providers: [JSON], total: Double) -> some View {
        GeometryReader { proxy in
            HStack(spacing: 0) {
                ForEach(Array(providers.enumerated()), id: \.offset) { _, engine in
                    let count = tokenTotal(engine["counts"])
                    if count > 0 {
                        Rectangle().fill(providerColor(engine["provider"].string))
                            .frame(width: proxy.size.width * count / total)
                    }
                }
            }
        }
        .frame(height: 7)
        .clipShape(Capsule())
        .accessibilityHidden(true)
    }

    private func providerRow(_ engine: JSON, total: Double) -> some View {
        let id = engine["provider"].string
        let counts = engine["counts"]
        let count = tokenTotal(counts)
        return VStack(alignment: .leading, spacing: 11) {
            HStack {
                Circle().fill(providerColor(id)).frame(width: 8, height: 8).accessibilityHidden(true)
                ProviderLogo(provider: id, size: 16)
                Text(SessionInventory.providerName(id)).font(.headline)
                Spacer()
                Text(tokenCount(count))
                    .monospacedDigit()
                    .accessibilityLabel("\(exactCount(count)) Tokens")
            }
            if total > 0 {
                let share = count / total
                ProgressView(value: min(1, share))
                    .tint(providerColor(id))
                    .accessibilityLabel(language("用量占比", "Share of tokens", "使用量の割合"))
                    .accessibilityValue(share.formatted(.percent.precision(.fractionLength(0...1)).locale(language.locale)))
            }
            metrics(counts)
        }
        .padding(.vertical, 5)
    }

    private func metrics(_ counts: JSON) -> some View {
        let items = [
            ("输入 Token", "input_tokens"),
            ("输出 Token", "output_tokens"),
            ("缓存读取", "cache_read_tokens"),
            ("缓存写入", "cache_write_tokens")
        ]
        return Grid(alignment: .leading, horizontalSpacing: 12, verticalSpacing: 8) {
            ForEach(items, id: \.1) { name, field in
                GridRow {
                    Text(language(name)).foregroundStyle(.secondary)
                    Color.clear.frame(width: 0, height: 0).frame(maxWidth: .infinity)
                    Text(tokenCount(counts[field].double))
                        .monospacedDigit()
                        .gridColumnAlignment(.trailing)
                        .accessibilityLabel(exactCount(counts[field].double))
                }
                .accessibilityElement(children: .combine)
            }
        }
        .font(.subheadline)
    }

    @ViewBuilder
    private var quotaSections: some View {
        let quota = selectedQuota
        if let quota {
            let limits = quota["limits"].array
            if limits.isEmpty {
                Text(language("暂未返回用量窗口。")).foregroundStyle(.secondary)
            }
            ForEach(Array(limits.enumerated()), id: \.offset) { _, limit in
                Section(language(limit["name"].string)) {
                    ForEach(Array(limit["windows"].array.enumerated()), id: \.offset) { _, window in
                        quotaRow(window)
                    }
                }
            }
            if quota["unlimited_credits"].bool {
                LabeledContent(language("积分余额"), value: language("不限"))
            } else if let balance = quota["credit_balance"].optionalString {
                LabeledContent(language("积分余额"), value: balance)
            }
        } else if loading {
            loadingRow("正在读取额度…")
        }
        if provider == "codex", quota?["reset_credits"].optionalInt != nil || resetID != nil || resetNotice != nil {
            resetSection(quota?["reset_credits"].optionalInt)
        }
    }

    private func quotaRow(_ window: JSON) -> some View {
        let percent = window["remaining_percent"].optionalInt
        let amount = percent.map { "\($0)%" } ?? exactCount(window["remaining_amount"].double, decimals: 2)
        return VStack(alignment: .leading, spacing: 9) {
            ViewThatFits(in: .horizontal) {
                HStack {
                    Text(quotaWindow(window["label"].string))
                    Spacer()
                    Text(language("剩余 {amount}", ["amount": amount])).fontWeight(.semibold).fixedSize()
                }
                VStack(alignment: .leading, spacing: 4) {
                    Text(quotaWindow(window["label"].string))
                    Text(language("剩余 {amount}", ["amount": amount])).fontWeight(.semibold)
                }
            }
            .font(.subheadline)
            if let percent {
                ProgressView(value: Double(max(0, min(100, percent))), total: 100)
                    .accessibilityHidden(true)
            }
            if let timestamp = window["resets_at"].optionalInt {
                let date = Date(timeIntervalSince1970: TimeInterval(timestamp))
                let time = date.formatted(localDateTime.month().day().hour().minute())
                Text(language("{time} 重置", ["time": time]))
                    .font(.caption).foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, alignment: .trailing)
            }
        }
        .accessibilityElement(children: .combine)
        .padding(.vertical, 3)
    }

    private var localDateTime: Date.FormatStyle {
        Date.FormatStyle(locale: language.locale, timeZone: timeZone)
    }

    private func resetSection(_ credits: Int?) -> some View {
        Section {
            if let credits {
                Text(language("可用重置次数 {count}", ["count": credits.formatted(.number.locale(language.locale))]))
            }
            if resetting {
                ProgressView(language("正在重置…"))
            } else if let resetID {
                Button(language("重试重置")) { reset(id: resetID) }
                    .accessibilityIdentifier("usage.retryReset")
            } else if let credits {
                Button(language("重置额度")) { confirmation = true }
                    .accessibilityIdentifier("usage.reset")
                    .disabled(credits <= 0 || loading || error != nil)
            }
            if let resetNotice {
                Text(language(resetNotice)).font(.footnote).foregroundStyle(.secondary)
            }
        } header: {
            Label {
                Text(language("重置 Codex 额度"))
            } icon: {
                ProviderLogo(provider: "codex", size: 12)
            }
        }
    }

    private func providerColor(_ id: String) -> Color {
        switch id {
        case "codex": .accentColor
        case "claude": .orange
        case "grok": Color(red: 137 / 255, green: 114 / 255, blue: 190 / 255)
        case "deepseek": Color(red: 77 / 255, green: 107 / 255, blue: 254 / 255)
        default: .blue
        }
    }

    private func quotaWindow(_ label: String) -> String {
        let parts = label.components(separatedBy: " · ")
        let words = parts.last?.split(separator: " ") ?? []
        guard words.count == 2, Int(words[0]) != nil, ["分钟", "小时", "天"].contains(String(words[1])) else {
            return language(label)
        }
        let duration = language("{count} " + words[1], ["count": String(words[0])])
        return (parts.dropLast().map { language($0) } + [duration]).joined(separator: " · ")
    }

    private func tokenTotal(_ counts: JSON) -> Double {
        counts["input_tokens"].double + counts["output_tokens"].double
    }

    private func exactCount(_ value: Double, decimals: Int = 0) -> String {
        value.formatted(.number.precision(.fractionLength(0...decimals)).locale(language.locale))
    }

    private func tokenCount(_ value: Double) -> String {
        if value < 1_000_000 { return exactCount(value) }
        if value >= 999_995_000 { return exactCount(value / 1_000_000_000, decimals: 2) + "B" }
        return exactCount(value / 1_000_000, decimals: 2) + "M"
    }

    private func load(force: Bool = false) async {
        guard !Task.isCancelled else { return }
        let endpoint = selectedRequest
        if !force && resetting && endpoint == "/quotas/codex" { return }
        let request = UUID()
        requestID = request
        // Keep the last successful snapshot visible while lifecycle loads revalidate it.
        loading = true
        manualRefresh = force
        error = nil
        defer { if requestID == request { loading = false } }
        do {
            try await client.loadUsageReport(endpoint, quiet: !force && hasSelectedReport)
        } catch {
            guard requestID == request, selectedRequest == endpoint, !Task.isCancelled else { return }
            if endpoint == "/usage", (error as? NaroProblem)?.status == 404 {
                self.error = "请更新目标电脑上的 Naro 以查看 Token 用量。"
            } else {
                self.error = error.localizedDescription
            }
        }
    }

    private func reset(id: String) {
        guard !resetting else { return }
        resetting = true
        resetNotice = nil
        resetID = id
        UserDefaults.standard.set(id, forKey: resetKey)
        Task {
            defer { resetting = false }
            do {
                let result = try await client.request("/quotas/codex/reset", body: ["idempotency_key": .text(id)])
                if UserDefaults.standard.string(forKey: resetKey) == id {
                    UserDefaults.standard.removeObject(forKey: resetKey)
                }
                resetID = nil
                resetNotice = result["message"].optionalString
                client.invalidateCodexQuota()
                if page == .quota && provider == "codex" { await load(force: true) }
            } catch {
                resetNotice = error.localizedDescription
            }
        }
    }
}
