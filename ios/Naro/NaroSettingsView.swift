import SwiftUI

struct NaroSettingsView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Binding var language: NaroLanguage
    @Binding var appearance: NaroAppearance
    @Binding var pendingBehavior: String
    let onDismiss: () -> Void
    @State private var expanded: Field?

    private enum Field: String {
        case language, appearance, sendMode
    }

    private struct Choice: Identifiable {
        let id: String
        let title: String
    }

    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }

    var body: some View {
        GeometryReader { viewport in
            ZStack {
                Rectangle()
                    .fill(palette.backdrop)
                    .ignoresSafeArea()
                    .onTapGesture(perform: close)
                    .accessibilityHidden(true)
                dialog(maxHeight: max(1, min(608, viewport.size.height - 32)))
                    .frame(width: max(1, min(400, viewport.size.width - 38)))
            }
            .foregroundStyle(palette.ink)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .overlayPreferenceValue(SettingsFieldBounds.self) { anchors in
                if let expanded, let anchor = anchors[expanded.rawValue] {
                    GeometryReader { proxy in
                        dropdown(expanded, in: proxy[anchor], viewportHeight: proxy.size.height)
                    }
                }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityAction(.escape, close)
    }

    private func dialog(maxHeight: CGFloat) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text(language("设置"))
                    .font(.system(size: 17, weight: .semibold))
                    .accessibilityAddTraits(.isHeader)
                Spacer(minLength: 0)
                Button(action: onDismiss) {
                    Image(systemName: "xmark")
                        .font(.system(size: 14, weight: .medium))
                        .foregroundStyle(palette.muted)
                        .frame(width: 44, height: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(language("关闭"))
                .accessibilityIdentifier("settings.done")
                .keyboardShortcut(.escape, modifiers: [])
            }
            .padding(.leading, 9)
            ViewThatFits(in: .vertical) {
                sections.fixedSize(horizontal: false, vertical: true)
                ScrollView { sections }
            }
        }
        .padding(19)
        .background(palette.paper, in: RoundedRectangle(cornerRadius: 16))
        .overlay {
            RoundedRectangle(cornerRadius: 16)
                .strokeBorder(palette.line)
                .allowsHitTesting(false)
        }
        .shadow(color: .black.opacity(colorScheme == .dark ? 0.31 : 0.10), radius: 27, y: 9)
        .frame(maxHeight: maxHeight)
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
                field(.sendMode, title: language("回复期间的发送方式"),
                      hint: language("加入队列会在当前回复结束后发送。引导会话会把消息送入正在回复的当前轮。"))
            }
        }
    }

    private func section<Fields: View>(_ title: String, @ViewBuilder fields: () -> Fields) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(title)
                .font(.system(size: 15, weight: .semibold))
                .accessibilityAddTraits(.isHeader)
            fields()
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .overlay {
            RoundedRectangle(cornerRadius: 10)
                .strokeBorder(palette.line)
                .allowsHitTesting(false)
        }
    }

    private func field(_ field: Field, title: String, hint: String? = nil) -> some View {
        let value = selectedID(field)
        let label = choices(field).first { $0.id == value }?.title ?? value
        return VStack(alignment: .leading, spacing: 8) {
            Text(title).font(.system(size: 14, weight: .semibold))
            Button {
                expanded = expanded == field ? nil : field
            } label: {
                HStack(spacing: 6) {
                    Text(label).font(.system(size: 14, weight: .semibold)).lineLimit(1)
                    Spacer(minLength: 0)
                    Image(systemName: "chevron.down")
                        .font(.system(size: 9, weight: .medium))
                        .rotationEffect(.degrees(expanded == field ? 180 : 0))
                        .foregroundStyle(palette.muted)
                }
                .padding(.horizontal, 14)
                .frame(minHeight: 44)
                .background(expanded == field ? palette.tint : palette.canvas, in: RoundedRectangle(cornerRadius: 10))
                .overlay {
                    RoundedRectangle(cornerRadius: 10)
                        .strokeBorder(expanded == field ? palette.tintLine : palette.line)
                        .allowsHitTesting(false)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(title)
            .accessibilityValue(label)
            .accessibilityIdentifier("settings." + field.rawValue)
            .anchorPreference(key: SettingsFieldBounds.self, value: .bounds) { [field.rawValue: $0] }
            if let hint {
                Text(hint)
                    .font(.system(size: 13))
                    .lineSpacing(4)
                    .foregroundStyle(palette.muted)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private func dropdown(_ field: Field, in bounds: CGRect, viewportHeight: CGFloat) -> some View {
        let options = choices(field)
        let selected = selectedID(field)
        let idealHeight = CGFloat(options.count) * 46 + 8
        let below = max(0, viewportHeight - bounds.maxY - 12)
        let above = max(0, bounds.minY - 12)
        let opensUp = below < idealHeight && above > below
        let height = max(1, min(idealHeight, opensUp ? above : below))
        return ScrollView {
            VStack(spacing: 2) {
                ForEach(options) { choice in
                    Button {
                        select(choice.id, in: field)
                        expanded = nil
                    } label: {
                        HStack(spacing: 8) {
                            Text(choice.title).font(.system(size: 14, weight: choice.id == selected ? .semibold : .regular))
                            Spacer(minLength: 0)
                            if choice.id == selected {
                                Image(systemName: "checkmark")
                                    .font(.system(size: 12, weight: .semibold))
                                    .foregroundStyle(palette.accent)
                            }
                        }
                        .padding(.horizontal, 10)
                        .frame(minHeight: 44)
                        .background(choice.id == selected ? palette.tint : .clear, in: RoundedRectangle(cornerRadius: 8))
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityAddTraits(choice.id == selected ? .isSelected : [])
                    .accessibilityIdentifier("settings." + field.rawValue + "." + choice.id)
                }
            }
            .padding(5)
        }
        .foregroundStyle(palette.ink)
        .frame(width: bounds.width, height: height)
        .background(palette.paper, in: RoundedRectangle(cornerRadius: 12))
        .overlay {
            RoundedRectangle(cornerRadius: 12)
                .strokeBorder(palette.line)
                .allowsHitTesting(false)
        }
        .shadow(color: .black.opacity(colorScheme == .dark ? 0.31 : 0.10), radius: 14, y: 5)
        .position(x: bounds.midX, y: opensUp ? bounds.minY - 6 - height / 2 : bounds.maxY + 6 + height / 2)
    }

    private func choices(_ field: Field) -> [Choice] {
        switch field {
        case .language:
            NaroLanguage.allCases.map { Choice(id: $0.rawValue, title: $0.title) }
        case .appearance:
            NaroAppearance.allCases.map { Choice(id: $0.rawValue, title: $0.title(language)) }
        case .sendMode:
            [Choice(id: "queue", title: language("加入队列")), Choice(id: "steer", title: language("引导会话"))]
        }
    }

    private func selectedID(_ field: Field) -> String {
        switch field {
        case .language: language.rawValue
        case .appearance: appearance.rawValue
        case .sendMode: pendingBehavior
        }
    }

    private func select(_ id: String, in field: Field) {
        switch field {
        case .language:
            if let choice = NaroLanguage(rawValue: id) { language = choice }
        case .appearance:
            if let choice = NaroAppearance(rawValue: id) { appearance = choice }
        case .sendMode:
            pendingBehavior = id
        }
    }

    private func close() {
        if expanded != nil { expanded = nil }
        else { onDismiss() }
    }
}

private struct SettingsFieldBounds: PreferenceKey {
    static let defaultValue: [String: Anchor<CGRect>] = [:]
    static func reduce(value: inout [String: Anchor<CGRect>], nextValue: () -> [String: Anchor<CGRect>]) {
        value.merge(nextValue()) { _, new in new }
    }
}
