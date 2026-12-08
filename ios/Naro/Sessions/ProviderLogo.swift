import SwiftUI

struct ProviderLogo: View {
    @Environment(\.colorScheme) private var colorScheme
    let provider: String
    var size: CGFloat = 14
    var announcesName = false

    var body: some View {
        if let asset = Self.asset(for: provider) {
            Image(asset)
                .renderingMode(["codex", "grok"].contains(provider) ? .template : .original)
                .resizable()
                .scaledToFit()
                .frame(width: size, height: size)
                .foregroundStyle(NaroWorkspacePalette(colorScheme).ink)
                .accessibilityLabel(SessionInventory.providerName(provider))
                .accessibilityHidden(!announcesName)
        }
    }

    static func asset(for provider: String) -> String? {
        switch provider {
        case "codex": "ProviderOpenAI"
        case "claude": "ProviderClaude"
        case "antigravity": "ProviderAntigravity"
        case "grok": "ProviderGrok"
        case "deepseek": "ProviderDeepSeek"
        default: nil
        }
    }
}

struct ProviderPicker: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.naroLanguage) private var language
    let title: String
    let selection: String
    let identifier: String
    let expanded: Bool
    var providers: [String] = SessionInventory.providers
    let onTap: () -> Void

    var body: some View {
        let palette = NaroWorkspacePalette(colorScheme)
        if providers.isEmpty {
            Text(language("未检测到可用 CLI，请在 Naro 桌面端安装或配置 CLI 路径。"))
                .font(.system(size: 13))
                .foregroundStyle(palette.danger)
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityIdentifier(identifier + ".empty")
        } else {
            let available = providers.contains(selection)
            let caption = available
                ? SessionInventory.providerName(selection)
                : "\(SessionInventory.providerName(selection)) (\(language("不可用")))"
            SettingsDropdownButton(
                title: title,
                value: caption,
                identifier: identifier,
                expanded: expanded,
                provider: selection,
                onTap: onTap
            )
        }
    }

    static func choices(for providers: [String]) -> [SettingsDropdownChoice] {
        providers.map {
            SettingsDropdownChoice(
                id: $0,
                title: SessionInventory.providerName($0),
                provider: $0
            )
        }
    }
}
