import SwiftUI
import UIKit

@main
struct NaroApp: App {
    @AppStorage("naro.ios.language") private var language = NaroLanguage.chinese
    @AppStorage("naro.ios.appearance") private var appearance = NaroAppearance.system
    @AppStorage("naro.ios.effort-display") private var effortDisplay = NaroEffortDisplay.color
    @AppStorage("naro.ios.send-mode") private var pendingBehavior = "queue"
    @Environment(\.scenePhase) private var scenePhase
    @State private var timeZone = TimeZone.current
    @State private var directory = DeviceDirectory()
    @State private var liveActivities = ConversationLiveActivities()
    @State private var activityLink: NaroActivityLink?
    @State private var showSettings = false

    var body: some Scene {
        WindowGroup {
            NavigationStack {
                Group {
                    if let client = directory.client, client.paired {
                        ConnectedHome(
                            client: client, directory: directory,
                            pendingBehavior: pendingBehavior, settingsPresented: showSettings,
                            activityLink: $activityLink, liveActivities: liveActivities,
                            openSettings: openSettings
                        )
                        .id(ObjectIdentifier(client))
                        .id(client.historyCacheScope)
                    } else {
                        PairingHome(directory: directory, openSettings: openSettings)
                            .id(directory.client?.address)
                    }
                }
                .navigationDestination(isPresented: $showSettings) {
                    NaroSettingsView(
                        language: $language, appearance: $appearance,
                        effortDisplay: $effortDisplay, pendingBehavior: $pendingBehavior,
                        directory: directory
                    )
                    .id(directory.client?.address)
                }
            }
            .tint(Color("AccentColor"))
            .environment(\.naroLanguage, language)
            .environment(\.naroEffortDisplay, effortDisplay)
            .environment(\.locale, language.locale)
            .environment(\.timeZone, timeZone)
            .preferredColorScheme(appearance.colorScheme)
            .onOpenURL(perform: openLiveActivity)
            .onChange(of: language, initial: true) { _, value in liveActivities.language = value }
            .onChange(of: scenePhase, initial: true) { _, phase in
                if phase == .active {
                    timeZone = .current
                    resumeLiveActivities()
                }
            }
            .onReceive(NotificationCenter.default.publisher(for: .NSSystemTimeZoneDidChange).receive(on: RunLoop.main)) { _ in
                timeZone = .current
            }
            .onChange(of: directory.devices) { _, _ in
                if scenePhase == .active { resumeLiveActivities() }
            }
            .onChange(of: directory.client.map(ObjectIdentifier.init)) { _, _ in
                if scenePhase == .active { resumeLiveActivities() }
            }
            .task(id: directory.client.map(ObjectIdentifier.init)) {
                if let client = directory.client, client.paired { await client.warmModelCatalogs() }
            }
            .task(id: scenePhase) {
                guard scenePhase == .active else { return }
                while !Task.isCancelled {
                    await directory.refreshConnections()
                    try? await Task.sleep(for: .seconds(10))
                }
            }
            #if DEBUG && targetEnvironment(simulator)
            .task {
                if let fixture = ProcessInfo.processInfo.environment["NARO_UI_TEST_LOOPBACK_PAIRING"],
                   let link = DevicePairingLink(fixture), link.address.scheme == "http",
                   link.address.host == "127.0.0.1", !link.isRemoteDevice, let code = link.code {
                    try? await directory.connect(to: link, code: code)
                }
            }
            #endif
        }
    }

    private func resumeLiveActivities() {
        liveActivities.language = language
        liveActivities.resume(devices: directory.devices, current: directory.client)
    }

    private func openLiveActivity(_ url: URL) {
        guard let link = NaroActivityLink(url: url) else { return }
        let devices = directory.devices + [directory.currentDevice].compactMap { $0 }
        guard let device = devices.first(where: {
            ConversationLiveActivities.deviceID(for: $0.address) == link.deviceID
        }) else { return }
        if directory.client?.address != device.address {
            guard PairingCredential.read(for: device.address) != nil else { return }
            directory.select(device)
        }
        guard directory.client?.paired == true else { return }
        showSettings = false
        activityLink = link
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

enum NaroEffortDisplay: String, CaseIterable {
    case color, text

    func title(_ language: NaroLanguage) -> String {
        switch self {
        case .color: language("颜色")
        case .text: language("文字")
        }
    }
}

private struct NaroEffortDisplayKey: EnvironmentKey {
    static let defaultValue = NaroEffortDisplay.color
}

extension EnvironmentValues {
    var naroEffortDisplay: NaroEffortDisplay {
        get { self[NaroEffortDisplayKey.self] }
        set { self[NaroEffortDisplayKey.self] = newValue }
    }
}
