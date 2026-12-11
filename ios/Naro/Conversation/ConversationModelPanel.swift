import SwiftUI

enum ModelPickerDropdown: Equatable {
    case engine
    case model
}

struct ConversationModelPanel: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    @State private var expandedDropdown: ModelPickerDropdown?
    let model: ConversationModel
    let maxHeight: CGFloat
    let viewportHeight: CGFloat
    var cornerRadius: CGFloat = 24
    let onDismiss: () -> Void

    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }

    var body: some View {
        let picker = ConversationModelPicker(
            provider: model.targetProvider, availableProviders: model.client.activeProviders,
            catalog: model.catalog, selectedModel: model.selectedModel,
            modelsLoading: model.modelsLoading, error: model.targetModelError,
            expandedDropdown: $expandedDropdown, needsModelReselect: model.needsModelReselect,
            engineIsFixed: model.effectiveTeamID != nil || model.memberRoute != nil,
            onProvider: { provider in Task { await model.selectTargetProvider(provider) } },
            onModel: { if let id = $0 { model.chooseModel(id) } },
            onRefresh: { Task { await model.loadModels(refresh: true) } }
        )
        ConversationComposerPanel(maxHeight: maxHeight, cornerRadius: cornerRadius, onDismiss: dismiss) {
            contents(picker)
        }
        .frame(height: viewportHeight, alignment: .bottom)
        .modifier(picker.dropdownMenu(language: language, prefersUpward: true))
    }

    private func dismiss() {
        if expandedDropdown != nil { expandedDropdown = nil }
        else { onDismiss() }
    }

    private func contents(_ picker: ConversationModelPicker) -> some View {
        let efforts = model.reasoningEfforts
        let extra = max(0, ((cornerRadius - 24) * 0.32).rounded())
        return VStack(alignment: .leading, spacing: 11) {
            picker
            if !model.notice.isEmpty && model.notice != model.targetModelError {
                Text(language(model.notice))
                    .font(.system(size: 13))
                    .foregroundStyle(palette.muted)
                    .padding(.horizontal, 7)
            }
            if !efforts.isEmpty {
                Rectangle().fill(palette.line).frame(height: 1)
                    .accessibilityHidden(true)
                ConversationEffortControl(
                    efforts: efforts, selection: model.effectiveEffort,
                    identifier: "conversation.effort", selectionIdentifier: "conversation.effortSelection",
                    onChoose: model.chooseEffort
                )
            }
        }
        .padding(.horizontal, 11 + extra)
        .padding(.top, 6 + extra)
        .padding(.bottom, 11 + extra)
    }
}

struct ConversationModelPicker: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme

    let provider: String
    var availableProviders: [String] = SessionInventory.providers
    let catalog: JSON?
    let selectedModel: String?
    let modelsLoading: Bool
    let error: String
    @Binding var expandedDropdown: ModelPickerDropdown?
    var needsModelReselect: String? = nil
    var engineIsFixed = false
    var allowsAutomatic = false
    var identifier = "conversation"
    let onProvider: (String) -> Void
    let onModel: (String?) -> Void
    let onRefresh: () -> Void

    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }
    private var engineDropdownID: String { identifier + ".modelPanel.engine" }
    private var dropdownID: String { identifier + ".modelDropdown" }

    var body: some View {
        let choices = modelChoices(language: language)
        let hasSelection = availableModels.contains { $0["id"].string == selectedModel }
        let canValidate = catalog != nil && !modelsLoading && (allowsAutomatic || !availableModels.isEmpty)
        let missingModel = needsModelReselect ?? (canValidate && !hasSelection ? selectedModel : nil)
        return VStack(alignment: .leading, spacing: 11) {
            header
            VStack(alignment: .leading, spacing: 6) {
                sectionTitle(language("引擎"))
                if engineIsFixed {
                    HStack(spacing: 6) {
                        ProviderLogo(provider: provider)
                        Text(SessionInventory.providerName(provider)).font(.subheadline)
                    }
                    .padding(.horizontal, 7)
                    .accessibilityIdentifier(engineDropdownID)
                } else {
                    ProviderPicker(
                        title: language("引擎"),
                        selection: provider,
                        identifier: engineDropdownID,
                        expanded: expandedDropdown == .engine,
                        providers: availableProviders
                    ) {
                        expandedDropdown = expandedDropdown == .engine ? nil : .engine
                    }
                }
            }
            if !error.isEmpty {
                Text(language(error))
                    .font(.system(size: 13))
                    .foregroundStyle(palette.danger)
                    .padding(.horizontal, 7)
                    .accessibilityIdentifier(identifier + ".modelErrorNotice")
            }
            if let missingModel {
                reselectionNotice(language("模型「{model}」当前不可用，请重新选择模型。", ["model": missingModel]))
            } else if canValidate && !hasSelection && !allowsAutomatic {
                reselectionNotice(language("请重新选择模型"))
            }
            if !choices.isEmpty {
                VStack(alignment: .leading, spacing: 6) {
                    sectionTitle(language("模型"))
                    let choice = choices.first { $0.id == selection }
                    SettingsDropdownButton(
                        title: language("模型"), value: choice?.title ?? language("选择模型"),
                        identifier: dropdownID, expanded: expandedDropdown == .model
                    ) {
                        expandedDropdown = expandedDropdown == .model ? nil : .model
                    }
                }
            }
        }
    }

    private func reselectionNotice(_ text: String) -> some View {
        Text(text)
            .font(.system(size: 13, weight: .medium))
            .foregroundStyle(palette.danger)
            .padding(.horizontal, 7)
            .accessibilityIdentifier(identifier + ".modelReselectNotice")
    }

    private var header: some View {
        HStack(spacing: 8) {
            Text(language(allowsAutomatic ? "引擎默认配置" : "模型设置"))
                .font(.system(size: 16, weight: .semibold))
                .foregroundStyle(palette.ink)
                .accessibilityAddTraits(.isHeader)
                .accessibilityIdentifier(identifier + ".modelPanelTitle")
            Spacer(minLength: 0)
            Button(action: onRefresh) {
                Group {
                    if modelsLoading {
                        ProgressView().controlSize(.small)
                    } else {
                        Image(systemName: "arrow.triangle.2.circlepath")
                            .font(.system(size: 16, weight: .medium))
                    }
                }
                .foregroundStyle(palette.muted)
                .frame(width: 44, height: 44)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(modelsLoading)
            .accessibilityLabel(language("刷新模型"))
            .accessibilityIdentifier(identifier + ".refreshModels")
        }
        .padding(.leading, 7)
    }

    private func sectionTitle(_ title: String) -> some View {
        Text(title)
            .font(.system(size: 12.5, weight: .semibold))
            .foregroundStyle(palette.muted)
            .padding(.horizontal, 7)
            .accessibilityAddTraits(.isHeader)
    }

    private var availableModels: [JSON] { ConversationModel.availableModels(in: catalog) }

    private var selection: String? { selectedModel ?? (allowsAutomatic ? "" : nil) }

    private func modelChoices(language: NaroLanguage) -> [SettingsDropdownChoice] {
        var seen: Set<String> = []
        var choices = availableModels.compactMap { item -> SettingsDropdownChoice? in
            let id = item["id"].string
            guard seen.insert(id).inserted else { return nil }
            let label = item["label"].string
            return SettingsDropdownChoice(id: id, title: label.isEmpty ? id : label)
        }
        if let id = selectedModel, !seen.contains(id) {
            choices.append(SettingsDropdownChoice(id: id, title: id))
        }
        if allowsAutomatic {
            choices.insert(SettingsDropdownChoice(id: "", title: language("自动选择")), at: 0)
        }
        return choices
    }

    func dropdownMenu(language: NaroLanguage, prefersUpward: Bool = false) -> SettingsDropdownMenu {
        switch engineIsFixed && expandedDropdown == .engine ? nil : expandedDropdown {
        case .engine:
            SettingsDropdownMenu(
                identifier: engineDropdownID,
                choices: ProviderPicker.choices(for: availableProviders),
                selection: provider,
                optionIdentifier: engineDropdownID,
                prefersUpward: prefersUpward,
                onDismiss: { expandedDropdown = nil },
                onChoose: { nextProvider in
                    expandedDropdown = nil
                    if nextProvider != provider { onProvider(nextProvider) }
                }
            )
        case .model:
            SettingsDropdownMenu(
                identifier: dropdownID,
                choices: modelChoices(language: language),
                selection: selection,
                optionIdentifier: identifier + ".model",
                prefersUpward: prefersUpward,
                onDismiss: { expandedDropdown = nil },
                onChoose: { id in
                    expandedDropdown = nil
                    onModel(id.isEmpty ? nil : id)
                }
            )
        case nil:
            SettingsDropdownMenu(
                identifier: nil,
                choices: [],
                selection: nil,
                prefersUpward: prefersUpward,
                onDismiss: { expandedDropdown = nil },
                onChoose: { _ in }
            )
        }
    }
}

struct ConversationComposerPanel<Content: View>: View {
    @Environment(\.colorScheme) private var colorScheme
    let maxHeight: CGFloat
    var cornerRadius: CGFloat = 24
    let onDismiss: () -> Void
    @ViewBuilder let content: () -> Content

    var body: some View {
        let palette = NaroWorkspacePalette(colorScheme)
        ViewThatFits(in: .vertical) {
            content().fixedSize(horizontal: false, vertical: true)
            ScrollView { content() }
        }
        .frame(maxWidth: .infinity)
        .naroGlass(
            in: RoundedRectangle(cornerRadius: cornerRadius, style: .continuous),
            fallbackFill: palette.paper,
            fallbackStroke: palette.line
        )
        .frame(maxHeight: maxHeight, alignment: .bottom)
        .accessibilityAction(.escape, onDismiss)
    }
}

struct ConversationSettingChoice: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.isEnabled) private var enabled
    let label: String
    let selected: Bool
    var showsProgress = false
    var provider: String? = nil
    let action: () -> Void

    var body: some View {
        let palette = NaroWorkspacePalette(colorScheme)
        Button(action: action) {
            HStack(spacing: 8) {
                if let provider { ProviderLogo(provider: provider) }
                Text(label).lineLimit(1)
                Spacer(minLength: 0)
                if showsProgress {
                    ProgressView().controlSize(.small).accessibilityHidden(true)
                } else if selected {
                    Image(systemName: "checkmark")
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(palette.accent)
                        .accessibilityHidden(true)
                }
            }
            .font(.system(size: 14, weight: selected ? .semibold : .regular))
            .foregroundStyle(palette.ink)
            .padding(.horizontal, 11)
            .frame(height: 44)
            .background(
                selected ? palette.accent.opacity(colorScheme == .dark ? 0.24 : 0.14) : .clear,
                in: RoundedRectangle(cornerRadius: 12, style: .continuous)
            )
            .contentShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        }
        .buttonStyle(.plain)
        .opacity(enabled ? 1 : 0.55)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

struct ConversationFastControl: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    let isOn: Bool
    let identifier: String
    var showsLabel = false
    let onToggle: () -> Void

    var body: some View {
        let palette = NaroWorkspacePalette(colorScheme)
        Button {
            onToggle()
        } label: {
            HStack(spacing: 4) {
                if showsLabel {
                    Text(language("快速模式"))
                        .font(.subheadline)
                        .foregroundStyle(palette.ink)
                        .padding(.leading, 7)
                    Spacer(minLength: 0)
                }
                Image(systemName: isOn ? "bolt.fill" : "bolt")
                    .font(.system(size: 14.5, weight: .semibold))
                    .foregroundStyle(isOn ? palette.accent : palette.muted)
                    .frame(width: 36, height: 36)
                    .background(
                        isOn ? palette.accent.opacity(colorScheme == .dark ? 0.22 : 0.14) : .clear,
                        in: Circle()
                    )
                    .frame(width: 36, height: 44)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(language(isOn ? "快速模式" : "标准速度"))
        .accessibilityAddTraits(isOn ? .isSelected : [])
        .accessibilityIdentifier(identifier)
    }
}

struct ConversationEffortControl: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @GestureState private var preview: Int?
    let efforts: [ConversationSettingOption]
    let selection: String?
    let identifier: String
    let selectionIdentifier: String
    let onChoose: (String) -> Void

    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }

    private var selectedIndex: Int? {
        efforts.firstIndex { $0.id == selection }
    }

    private var visibleIndex: Int? { preview ?? selectedIndex }
    private var valueLabel: String { visibleIndex.map(label) ?? "—" }

    var body: some View {
        let paletteIndex = Self.effortPaletteIndex(efforts, index: visibleIndex)
        let colors = Self.effortColors[paletteIndex]
        let valueColor = colors.primary.mixed(with: colorScheme == .dark ? 0xe6edf5 : 0x11161d, amount: 0.3)
        return VStack(spacing: 4) {
            HStack {
                Text(language("思考强度"))
                    .foregroundStyle(palette.muted)
                    .accessibilityAddTraits(.isHeader)
                Spacer(minLength: 4)
                Text(valueLabel)
                    .foregroundStyle(valueColor)
                    .accessibilityIdentifier(selectionIdentifier)
            }
            .font(.system(size: 12.5, weight: .semibold))
            .padding(.horizontal, 7)
            rail(colors: colors, paletteIndex: paletteIndex)
            HStack(spacing: 0) {
                ForEach(efforts.indices, id: \.self) { index in
                    Button {
                        choose(index)
                    } label: {
                        Text(label(index))
                            .font(.system(size: 12, weight: visibleIndex == index ? .semibold : .regular))
                            .foregroundStyle(visibleIndex == index ? valueColor : palette.muted)
                            .lineLimit(1)
                            .minimumScaleFactor(0.75)
                            .frame(maxWidth: .infinity, minHeight: 36)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityAddTraits(selectedIndex == index ? .isSelected : [])
                }
            }
        }
    }

    private func rail(colors: ConversationEffortGradient, paletteIndex: Int) -> some View {
        let dark = colorScheme == .dark
        let positionAnimation = reduceMotion ? nil : Animation.timingCurve(0.22, 1, 0.36, 1, duration: 0.28)
        let colorAnimation = reduceMotion ? nil : Animation.timingCurve(0.2, 0.8, 0.2, 1, duration: 0.30)
        return GeometryReader { geometry in
            let width = geometry.size.width
            let fillWidth = width * progress
            let thumbInset = min(14, width / 2)
            let thumbX = min(max(thumbInset, fillWidth), width - thumbInset)
            ZStack(alignment: .leading) {
                Capsule()
                    .fill(colors.primary.mixed(with: dark ? 0x283141 : 0xf3f4f8, amount: 0.92))
                    .frame(height: 22)
                    .animation(colorAnimation, value: paletteIndex)
                if visibleIndex != nil {
                    colors
                        .animation(colorAnimation, value: paletteIndex)
                        .overlay {
                            ConversationEffortParticles(hasFill: progress > 0)
                        }
                        .clipShape(Capsule())
                        .frame(width: fillWidth, height: 22)
                    Circle()
                        .fill(.clear)
                        .frame(width: 26, height: 26)
                        .naroGlass(
                            in: Circle(),
                            interactive: true,
                            tint: colors.primary.color.opacity(preview == nil ? 0.14 : 0.24),
                            fallbackFill: ConversationEffortColor(hex: dark ? 0xdce5f0 : 0xffffff).color,
                            fallbackStroke: ConversationEffortColor(hex: dark ? 0x53677f : 0xe4e0ef).color
                        )
                        .shadow(color: .black.opacity(0.15), radius: 4, y: 2)
                        .scaleEffect(preview == nil ? 1 : 1.08)
                        .animation(reduceMotion ? nil : .easeOut(duration: 0.20), value: preview != nil)
                        .offset(x: thumbX - 13)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
            .contentShape(Rectangle())
            .gesture(
                DragGesture(minimumDistance: 0)
                    .updating($preview) { drag, value, _ in
                        let next = index(at: drag.location.x, width: width)
                        if next != (value ?? selectedIndex) {
                            UISelectionFeedbackGenerator().selectionChanged()
                        }
                        value = next
                    }
                    .onEnded { drag in
                        onChoose(efforts[index(at: drag.location.x, width: width)].id)
                    }
            )
            .animation(positionAnimation, value: progress)
        }
        .frame(height: 32)
        .padding(.horizontal, 3)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(language("思考强度"))
        .accessibilityValue(selectedIndex.map(label) ?? "—")
        .accessibilityIdentifier(identifier)
        .accessibilityAdjustableAction { direction in
            switch direction {
            case .increment: choose(min(efforts.count - 1, (selectedIndex ?? -1) + 1))
            case .decrement: choose(max(0, (selectedIndex ?? 1) - 1))
            @unknown default: break
            }
        }
    }

    private var progress: CGFloat {
        guard let index = visibleIndex else { return 0 }
        return efforts.count == 1 ? 1 : CGFloat(index) / CGFloat(efforts.count - 1)
    }

    private func index(at location: CGFloat, width: CGFloat) -> Int {
        let fraction = min(1, max(0, location / max(1, width)))
        return Int((fraction * CGFloat(efforts.count - 1)).rounded())
    }

    private func label(_ index: Int) -> String { language(efforts[index].label) }

    private func choose(_ index: Int) {
        if index != selectedIndex {
            UISelectionFeedbackGenerator().selectionChanged()
        }
        onChoose(efforts[index].id)
    }

    static func color(for efforts: [ConversationSettingOption], selection: String?) -> Color? {
        guard let index = efforts.firstIndex(where: { $0.id == selection }) else { return nil }
        return effortColors[effortPaletteIndex(efforts, index: index)].primary.color
    }

    private static func effortPaletteIndex(_ efforts: [ConversationSettingOption], index: Int?) -> Int {
        guard let index else { return 0 }
        switch efforts[index].id {
        case "none", "minimal", "low": return 0
        case "medium": return 1
        case "high": return 2
        case "xhigh": return 3
        case "max": return 4
        case "ultra": return 5
        case "ultracode": return 6
        default:
            let fraction = Double(index) / Double(max(efforts.count - 1, 1))
            return Int((fraction * Double(effortColors.count - 1)).rounded())
        }
    }

    // Keep the shared track colors and custom-tier mapping in sync with web/public/app/models.js.
    private static let effortColors = [
        ConversationEffortGradient(0x0d645d, 0x21a78d, 0x83e6c3),
        ConversationEffortGradient(0x164b91, 0x3484e5, 0x91cafa),
        ConversationEffortGradient(0x322173, 0x6450d6, 0xab9cf4),
        ConversationEffortGradient(0x4c1687, 0x8e2be4, 0xc290f9),
        ConversationEffortGradient(0x681580, 0xaf2deb, 0xe0a0fb),
        ConversationEffortGradient(0x863300, 0xe87518, 0xffc480),
        ConversationEffortGradient(0x890d3c, 0xdf3859, 0xff9a9f),
    ]
}

private struct ConversationEffortColor: VectorArithmetic {
    var rgb: SIMD3<Double>

    init(hex: UInt32) {
        rgb = SIMD3(Double((hex >> 16) & 0xff), Double((hex >> 8) & 0xff), Double(hex & 0xff)) / 255
    }

    var color: Color { Color(red: rgb.x, green: rgb.y, blue: rgb.z) }
    static let zero = Self(hex: 0)
    var magnitudeSquared: Double { (rgb * rgb).sum() }

    mutating func scale(by amount: Double) { rgb *= amount }

    static func + (lhs: Self, rhs: Self) -> Self {
        var result = lhs
        result.rgb += rhs.rgb
        return result
    }

    static func - (lhs: Self, rhs: Self) -> Self {
        var result = lhs
        result.rgb -= rhs.rgb
        return result
    }

    func mixed(with hex: UInt32, amount: Double) -> Color {
        let background = Self(hex: hex).rgb
        let result = rgb + (background - rgb) * amount
        return Color(red: result.x, green: result.y, blue: result.z)
    }
}

private struct ConversationEffortGradient: View, Animatable {
    var dark: ConversationEffortColor
    var primary: ConversationEffortColor
    var light: ConversationEffortColor

    init(_ dark: UInt32, _ primary: UInt32, _ light: UInt32) {
        self.dark = ConversationEffortColor(hex: dark)
        self.primary = ConversationEffortColor(hex: primary)
        self.light = ConversationEffortColor(hex: light)
    }

    var animatableData: AnimatablePair<ConversationEffortColor, AnimatablePair<ConversationEffortColor, ConversationEffortColor>> {
        get { AnimatablePair(dark, AnimatablePair(primary, light)) }
        set {
            dark = newValue.first
            primary = newValue.second.first
            light = newValue.second.second
        }
    }

    var body: some View {
        GeometryReader { geometry in
            // CSS 100deg points 10deg below the horizontal axis. Its end stops
            // project onto opposite corners even as the filled width changes.
            let angle = Double.pi / 18
            let width = max(1, geometry.size.width)
            let height = max(1, geometry.size.height)
            let halfLength = (width * cos(angle) + height * sin(angle)) / 2
            let x = halfLength * cos(angle) / width
            let y = halfLength * sin(angle) / height
            LinearGradient(
                stops: [
                    .init(color: dark.color, location: 0),
                    .init(color: primary.color, location: 0.58),
                    .init(color: light.color, location: 1),
                ],
                startPoint: UnitPoint(x: 0.5 - x, y: 0.5 - y),
                endPoint: UnitPoint(x: 0.5 + x, y: 0.5 + y)
            )
        }
    }
}

private struct ConversationEffortParticles: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.scenePhase) private var scenePhase
    @State private var lowPower = ProcessInfo.processInfo.isLowPowerModeEnabled
    @State private var motion = (time: Date.now, distance: CGFloat.zero, speed: CGFloat(24))

    private static let spacing: CGFloat = 14
    private static let patternCount = 22

    let hasFill: Bool

    private func distance(at time: Date) -> CGFloat {
        let elapsed = max(0, time.timeIntervalSince(motion.time))
        return (motion.distance + elapsed * motion.speed)
            .truncatingRemainder(dividingBy: Self.spacing * CGFloat(Self.patternCount))
    }

    var body: some View {
        let paused = !hasFill || reduceMotion || lowPower || scenePhase != .active
        TimelineView(.animation(minimumInterval: 1.0 / 30, paused: paused)) { timeline in
            Canvas { context, size in
                guard !paused, size.width > 1 else { return }
                let distance = distance(at: timeline.date)
                let firstX = Self.spacing - distance.truncatingRemainder(dividingBy: Self.spacing)
                let firstIndex = Int(distance / Self.spacing) + 1
                for (slot, x) in stride(from: firstX, to: size.width, by: Self.spacing).enumerated() {
                    let index = (firstIndex + slot) % Self.patternCount
                    let radius = CGFloat(index % 5 == 0 ? 1.4 : 0.75)
                    let center = CGPoint(
                        x: x,
                        y: size.height * CGFloat(18 + index * 37 % 65) / 100
                    )
                    let opacity = 0.85 * min(x / 14, (size.width - x) / 10, 1)
                    let dot = CGRect(x: center.x - radius, y: center.y - radius,
                                     width: radius * 2, height: radius * 2)
                    context.fill(
                        Path(ellipseIn: dot.insetBy(dx: -3, dy: -3)),
                        with: .radialGradient(Gradient(colors: [.white.opacity(opacity * 0.65), .clear]),
                                              center: center, startRadius: radius, endRadius: radius + 3)
                    )
                    context.fill(Path(ellipseIn: dot), with: .color(.white.opacity(opacity)))
                }
            }
        }
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width in
            let time = Date.now
            motion = (time, distance(at: time), 24 + 48 * min(width / 300, 1))
        }
        .onReceive(NotificationCenter.default.publisher(for: .NSProcessInfoPowerStateDidChange)) { _ in
            lowPower = ProcessInfo.processInfo.isLowPowerModeEnabled
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}
