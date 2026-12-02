import SwiftUI

struct ConversationModelPanel: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    let model: ConversationModel
    let maxHeight: CGFloat
    let onDismiss: () -> Void

    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }

    var body: some View {
        ConversationComposerPanel(maxHeight: maxHeight, onDismiss: onDismiss) {
            contents
        }
    }

    private var contents: some View {
        let choices = modelChoices
        let modes = model.catalog?["collaboration_modes"].array.map(\.string) ?? []
        let efforts = ConversationSettingOption.from(model.currentModel?["reasoning_efforts"] ?? .null)
        let missingModel: String? = model.needsModelReselect
            ?? (model.catalog != nil && !model.modelsLoading && !model.availableModels.isEmpty
                && model.selectedModel != nil && model.currentModel == nil ? model.selectedModel : nil)
        return VStack(alignment: .leading, spacing: 11) {
            header
            VStack(alignment: .leading, spacing: 6) {
                sectionTitle(language("引擎"))
                HStack(spacing: 5) {
                    ForEach(SessionInventory.providers, id: \.self, content: engineChoice)
                }
                .padding(.horizontal, 3)
            }
            if !model.targetModelError.isEmpty {
                Text(language(model.targetModelError))
                    .font(.system(size: 13))
                    .foregroundStyle(palette.danger)
                    .padding(.horizontal, 7)
                    .accessibilityIdentifier("conversation.modelErrorNotice")
            }
            if let missingModel {
                Text(language("模型「{model}」当前不可用，请重新选择模型。", ["model": missingModel]))
                    .font(.system(size: 13, weight: .medium))
                    .foregroundStyle(palette.danger)
                    .padding(.horizontal, 7)
                    .accessibilityIdentifier("conversation.modelReselectNotice")
            } else if model.catalog != nil && !model.modelsLoading && !model.availableModels.isEmpty && model.currentModel == nil {
                Text(language("请重新选择模型"))
                    .font(.system(size: 13, weight: .medium))
                    .foregroundStyle(palette.danger)
                    .padding(.horizontal, 7)
                    .accessibilityIdentifier("conversation.modelReselectNotice")
            }
            if !choices.isEmpty {
                VStack(alignment: .leading, spacing: 6) {
                    sectionTitle(language("模型"))
                    modelMenu(choices)
                }
            }
            if !model.notice.isEmpty && model.notice != model.targetModelError {
                Text(language(model.notice))
                    .font(.system(size: 13))
                    .foregroundStyle(palette.muted)
                    .padding(.horizontal, 7)
            }
            if !modes.isEmpty {
                VStack(alignment: .leading, spacing: 6) {
                    sectionTitle(language("协作模式"))
                    HStack(spacing: 4) {
                        ForEach(modes, id: \.self, content: collaborationChoice)
                    }
                    .accessibilityIdentifier("conversation.collaboration")
                }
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
        .padding(.horizontal, 11)
        .padding(.top, 6)
        .padding(.bottom, 11)
    }

    private func engineChoice(_ provider: String) -> some View {
        let selected = model.targetProvider == provider
        return Button {
            Task { await model.selectTargetProvider(provider) }
        } label: {
            Text(SessionInventory.providerName(provider))
                .font(.system(size: 13, weight: selected ? .semibold : .medium))
                .lineLimit(1)
                .minimumScaleFactor(0.8)
                .foregroundStyle(selected ? palette.accent : palette.ink)
                .frame(maxWidth: .infinity, minHeight: 34)
                .padding(.horizontal, 6)
                .background(
                    selected
                        ? palette.accent.opacity(colorScheme == .dark ? 0.24 : 0.15)
                        : palette.ink.opacity(colorScheme == .dark ? 0.08 : 0.05),
                    in: RoundedRectangle(cornerRadius: 10, style: .continuous)
                )
                .overlay {
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .strokeBorder(selected ? palette.tintLine : palette.line, lineWidth: 1)
                }
                .contentShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(selected ? .isSelected : [])
        .accessibilityIdentifier("conversation.modelPanel.engine.\(provider)")
    }

    private var header: some View {
        HStack(spacing: 8) {
            Text(language("模型设置"))
                .font(.system(size: 16, weight: .semibold))
                .foregroundStyle(palette.ink)
                .accessibilityAddTraits(.isHeader)
                .accessibilityIdentifier("conversation.modelPanelTitle")
            Spacer(minLength: 0)
            Button {
                Task { await model.loadModels(refresh: true) }
            } label: {
                Group {
                    if model.modelsLoading {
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
            .disabled(model.modelsLoading)
            .accessibilityLabel(language("刷新模型"))
            .accessibilityIdentifier("conversation.refreshModels")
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

    private struct ModelChoice: Identifiable {
        let id: String
        let label: String
    }

    private var modelChoices: [ModelChoice] {
        var seen: Set<String> = []
        var choices = model.availableModels.compactMap { item -> ModelChoice? in
            let id = item["id"].string
            guard seen.insert(id).inserted else { return nil }
            let label = item["label"].string
            return ModelChoice(id: id, label: label.isEmpty ? id : label)
        }
        if let id = model.selectedModel, !seen.contains(id) {
            choices.append(ModelChoice(id: id, label: id))
        }
        return choices
    }

    private func modelMenu(_ choices: [ModelChoice]) -> some View {
        let selection = model.selectedModel
        let title = choices.first { $0.id == selection }?.label ?? language("选择模型")
        return Menu {
            ForEach(choices) { choice in
                Button {
                    model.chooseModel(choice.id)
                } label: {
                    if choice.id == selection {
                        Label(choice.label, systemImage: "checkmark")
                    } else {
                        Text(choice.label)
                    }
                }
                .accessibilityIdentifier("conversation.model.\(choice.id)")
            }
        } label: {
            HStack(spacing: 8) {
                Text(title)
                    .font(.system(size: 14, weight: .semibold))
                    .lineLimit(1)
                    .foregroundStyle(palette.ink)
                Spacer(minLength: 0)
                Image(systemName: "chevron.down")
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(palette.accent)
                    .accessibilityHidden(true)
            }
            .padding(.horizontal, 11)
            .frame(minHeight: 44)
            .background(palette.tint, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
            .contentShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        }
        .menuOrder(.fixed)
        .buttonStyle(.plain)
        .padding(.horizontal, 3)
        .accessibilityLabel(language("模型"))
        .accessibilityValue(title)
        .accessibilityIdentifier("conversation.modelDropdown")
    }

    private func collaborationChoice(_ id: String) -> some View {
        let selected = (model.collaboration ?? "default") == id
        return Button {
            model.collaboration = id
        } label: {
            Text(language(id == "plan" ? "计划模式" : "执行"))
                .font(.system(size: 14, weight: selected ? .semibold : .medium))
                .foregroundStyle(selected ? palette.ink : palette.muted)
                .padding(.horizontal, 14)
                .frame(minHeight: 40)
                .background(
                    selected
                        ? palette.accent.opacity(colorScheme == .dark ? 0.24 : 0.15)
                        : palette.ink.opacity(colorScheme == .dark ? 0.08 : 0.05),
                    in: Capsule()
                )
                .frame(minHeight: 44)
                .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(selected ? .isSelected : [])
        .accessibilityIdentifier("conversation.collaboration.\(id)")
    }
}

struct ConversationComposerPanel<Content: View>: View {
    @Environment(\.colorScheme) private var colorScheme
    let maxHeight: CGFloat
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
            in: RoundedRectangle(cornerRadius: 24, style: .continuous),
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
    let action: () -> Void

    var body: some View {
        let palette = NaroWorkspacePalette(colorScheme)
        Button(action: action) {
            HStack(spacing: 8) {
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
                    .frame(width: 34, height: 34)
                    .background(
                        isOn ? palette.accent.opacity(colorScheme == .dark ? 0.22 : 0.14) : .clear,
                        in: Circle()
                    )
                    .frame(width: 34, height: 44)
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
        let paletteIndex = effortPaletteIndex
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
                            ConversationEffortParticles(
                                duration: 5.6 - Double(paletteIndex) * 0.6,
                                hasFill: progress > 0
                            )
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
                        value = index(at: drag.location.x, width: width)
                    }
                    .onEnded { drag in
                        choose(index(at: drag.location.x, width: width))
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
        onChoose(efforts[index].id)
    }

    private var effortPaletteIndex: Int {
        guard let index = visibleIndex else { return 0 }
        switch efforts[index].id {
        case "none", "minimal", "low": return 0
        case "medium": return 1
        case "high": return 2
        case "xhigh": return 3
        case "max": return 4
        default: return Int((Double(index) / Double(max(efforts.count - 1, 1)) * 4).rounded())
        }
    }

    // Keep the shared track colors and custom-tier mapping in sync with web/public/app.js.
    private static let effortColors = [
        ConversationEffortGradient(0x0d645d, 0x21a78d, 0x83e6c3),
        ConversationEffortGradient(0x164b91, 0x3484e5, 0x91cafa),
        ConversationEffortGradient(0x322173, 0x6450d6, 0xab9cf4),
        ConversationEffortGradient(0x4c1687, 0x8e2be4, 0xc290f9),
        ConversationEffortGradient(0x681580, 0xaf2deb, 0xe0a0fb),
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
    @State private var startedAt = Date.now

    let duration: TimeInterval
    let hasFill: Bool

    var body: some View {
        let paused = !hasFill || reduceMotion || lowPower || scenePhase != .active
        TimelineView(.animation(minimumInterval: 1.0 / 30, paused: paused)) { timeline in
            Canvas { context, size in
                guard !paused, size.width > 1 else { return }
                let elapsed = timeline.date.timeIntervalSince(startedAt) / duration
                for index in 0..<22 {
                    let lap = elapsed + Double(index) / 22
                    let phase = lap - floor(lap)
                    let radius = CGFloat(index % 5 == 0 ? 1.4 : 0.75)
                    let center = CGPoint(
                        x: size.width * (1 - phase) + radius,
                        y: size.height * Double(18 + index * 37 % 65) / 100 + radius
                    )
                    let opacity: Double
                    let scale: CGFloat
                    if phase < 0.12 {
                        let arrival = phase / 0.12
                        opacity = 0.85 * arrival
                        scale = 0.6 + 0.4 * arrival
                    } else {
                        opacity = phase < 0.80 ? 0.85 - 0.15 * (phase - 0.12) / 0.68 : 0.7 * (1 - phase) / 0.2
                        scale = 1 - 0.5 * (phase - 0.12) / 0.88
                    }
                    let scaledRadius = radius * scale
                    let dot = CGRect(x: center.x - scaledRadius, y: center.y - scaledRadius,
                                     width: scaledRadius * 2, height: scaledRadius * 2)
                    context.fill(
                        Path(ellipseIn: dot.insetBy(dx: -3, dy: -3)),
                        with: .radialGradient(Gradient(colors: [.white.opacity(opacity * 0.65), .clear]),
                                              center: center, startRadius: scaledRadius, endRadius: scaledRadius + 3)
                    )
                    context.fill(Path(ellipseIn: dot), with: .color(.white.opacity(opacity)))
                }
            }
        }
        .onReceive(NotificationCenter.default.publisher(for: .NSProcessInfoPowerStateDidChange)) { _ in
            lowPower = ProcessInfo.processInfo.isLowPowerModeEnabled
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}
