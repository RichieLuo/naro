import SwiftUI

struct ProviderLogo: View {
    @Environment(\.colorScheme) private var colorScheme
    let provider: String
    var size: CGFloat = 14
    var announcesName = false

    var body: some View {
        if let asset = Self.asset(for: provider) {
            Image(asset)
                .renderingMode(provider == "codex" ? .template : .original)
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
        default: nil
        }
    }
}

struct ProviderPicker: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.displayScale) private var displayScale
    @Environment(\.layoutDirection) private var layoutDirection
    let title: String
    @Binding var selection: String
    let identifier: String

    var body: some View {
        Picker(title, selection: $selection) {
            ForEach(SessionInventory.providers, id: \.self) { provider in
                label(for: provider)
                    .tag(provider)
                    .accessibilityIdentifier(identifier + "." + provider)
            }
        }
        .pickerStyle(.segmented)
        .accessibilityIdentifier(identifier)
    }

    @ViewBuilder
    private func label(for provider: String) -> some View {
        let name = SessionInventory.providerName(provider)
        if let image = segmentImage(for: provider, name: name) {
            Image(uiImage: image)
                .renderingMode(.original)
                .accessibilityLabel(name)
        } else {
            Text(name)
        }
    }

    private func segmentImage(for provider: String, name: String) -> UIImage? {
        // The system control takes one image or one title per segment.
        let renderer = ImageRenderer(content: HStack(spacing: 4) {
            ProviderLogo(provider: provider, size: 12)
            Text(name)
                .font(.system(size: 13, weight: selection == provider ? .semibold : .medium))
                .foregroundStyle(.primary)
        }
        .fixedSize()
        .environment(\.colorScheme, colorScheme)
        .environment(\.layoutDirection, layoutDirection))
        renderer.scale = displayScale
        return renderer.uiImage?.withRenderingMode(.alwaysOriginal)
    }
}
