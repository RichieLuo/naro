import SwiftUI
import UIKit

@main
struct NaroApp: App {
    @AppStorage("naro.ios.language") private var language = NaroLanguage.chinese
    @AppStorage("naro.ios.appearance") private var appearance = NaroAppearance.system
    @AppStorage("naro.ios.send-mode") private var pendingBehavior = "queue"
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var directory = DeviceDirectory()
    @State private var showSettings = false

    var body: some Scene {
        WindowGroup {
            Group {
                if let client = directory.client, client.paired {
                    ConnectedHome(
                        client: client, directory: directory,
                        pendingBehavior: pendingBehavior, settingsPresented: showSettings,
                        openSettings: openSettings
                    )
                    .id(ObjectIdentifier(client))
                } else {
                    NavigationStack {
                        PairingHome(directory: directory, openSettings: openSettings)
                            .id(directory.client?.address)
                    }
                }
            }
            .accessibilityHidden(showSettings)
            .overlay {
                if showSettings {
                    NaroSettingsView(
                        language: $language, appearance: $appearance, pendingBehavior: $pendingBehavior,
                        onDismiss: { showSettings = false }
                    )
                    .transition(.opacity.combined(with: .scale(scale: 0.96)))
                }
            }
            .animation(reduceMotion ? nil : .snappy(duration: 0.24), value: showSettings)
            .tint(Color("AccentColor"))
            .environment(\.naroLanguage, language)
            .environment(\.locale, language.locale)
            .preferredColorScheme(appearance.colorScheme)
            .task(id: directory.client.map(ObjectIdentifier.init)) {
                if let client = directory.client, client.paired { await client.warmModelCatalogs() }
            }
            .task(id: scenePhase) {
                if scenePhase == .active, let client = directory.client { await directory.refresh(client) }
            }
        }
    }

    private func openSettings() {
        UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
        showSettings = true
    }
}

enum NaroAppearance: String, CaseIterable, Identifiable {
    case system, light, dark

    var id: Self { self }

    var colorScheme: ColorScheme? {
        switch self {
        case .system: nil
        case .light: .light
        case .dark: .dark
        }
    }

    func title(_ language: NaroLanguage) -> String {
        switch self {
        case .system: language("跟随系统")
        case .light: language("浅色")
        case .dark: language("深色")
        }
    }
}

