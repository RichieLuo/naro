import SwiftUI
import VisionKit

struct PairingHome: View {
    @Environment(\.naroLanguage) private var language
    @AppStorage("naro.ios.language") private var storedLanguage = NaroLanguage.chinese
    let directory: DeviceDirectory
    var openSettings: () -> Void
    @State private var showDevices = false
    @State private var showScanner = false
    @State private var showPrivacy = false
    @State private var issue = ""

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 24) {
                VStack(alignment: .leading, spacing: 14) {
                    Image("Brand")
                        .resizable()
                        .scaledToFit()
                        .frame(width: 64, height: 64)
                        .clipShape(.rect(cornerRadius: 18, style: .continuous))
                        .shadow(color: Color.accentColor.opacity(0.24), radius: 16, y: 6)
                        .accessibilityHidden(true)
                    Text(language("连接你的电脑", "Connect your computer", "コンピュータに接続"))
                        .font(.system(.largeTitle, design: .default, weight: .bold))
                        .accessibilityAddTraits(.isHeader)
                    Text(directory.account == nil
                         ? language(
                            "登录你的 Naro 账号以访问名下远程电脑；首次控制新电脑时，需要在目标电脑本机点击确认。",
                            "Sign in to your Naro account to reach your computers. First-time control requires local confirmation on the target computer.",
                            "Naro アカウントにログインして自分の PC に接続します。初回接続時は対象 PC での承認が必要です。"
                         )
                         : language(
                            "点击下方电脑即可连接；首次连接会在目标电脑弹出授权确认。",
                            "Tap a computer below to connect. First-time access prompts for confirmation on that computer.",
                            "下のコンピューターをタップして接続します。初回は接続先 PC で承認ダイアログが表示されます。"
                         ))
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                }

                if !directory.migrationNotice.isEmpty {
                    Text(language(directory.migrationNotice))
                        .font(.footnote)
                        .foregroundStyle(.orange)
                        .padding(14)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(Color.orange.opacity(0.12), in: .rect(cornerRadius: 16, style: .continuous))
                }

                if directory.account == nil {
                    RelayLoginSection(directory: directory, showPrivacy: { showPrivacy = true }, issue: $issue)
                } else {
                    if let pending = directory.pendingPairing {
                        VStack(alignment: .leading, spacing: 10) {
                            Text(language("等待目标电脑确认…"))
                                .font(.headline)
                            Text(pending.verificationCode)
                                .font(.system(size: 28, weight: .bold, design: .monospaced))
                                .foregroundStyle(Color.accentColor)
                            Text(language("请在目标电脑核对上方验证码并点击「允许」。"))
                                .font(.footnote)
                                .foregroundStyle(.secondary)
                            Button(language("取消")) {
                                directory.cancelPendingPairing()
                            }
                            .naroGlassButton()
                            .buttonBorderShape(.capsule)
                        }
                        .padding(16)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(Color(uiColor: .secondarySystemGroupedBackground), in: .rect(cornerRadius: 20, style: .continuous))
                    } else {
                        VStack(alignment: .leading, spacing: 10) {
                            HStack {
                                Text(language("我的电脑")).font(.footnote.weight(.semibold)).foregroundStyle(.secondary)
                                Spacer()
                                Button {
                                    Task { await directory.refreshCloudAccount() }
                                } label: {
                                    Label(language("刷新"), systemImage: "arrow.clockwise")
                                        .font(.footnote.weight(.medium))
                                }
                                .buttonStyle(.plain)
                                .foregroundStyle(Color.accentColor)
                            }
                            if directory.cloudDevices.isEmpty {
                                Text(language(
                                    "暂无已绑定电脑。请在目标电脑打开 Naro，前往「设备连接」使用同一账号登录。",
                                    "No linked computers yet. Open Naro on your computer and sign in with the same account under Device connection.",
                                    "紐付けられた PC がありません。接続先 PC で Naro を開き、同じアカウントでログインしてください。"
                                ))
                                .font(.subheadline)
                                .foregroundStyle(.secondary)
                                .padding(16)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .background(Color(uiColor: .secondarySystemGroupedBackground), in: .rect(cornerRadius: 20, style: .continuous))
                            } else {
                                VStack(spacing: 0) {
                                    ForEach(directory.cloudDevices) { dev in
                                        Button {
                                            issue = ""
                                            Task {
                                                do { try await directory.connectCloudDevice(dev) }
                                                catch { issue = error.localizedDescription }
                                            }
                                        } label: {
                                            HStack(spacing: 12) {
                                                Image(systemName: "desktopcomputer").foregroundStyle(dev.online ? Color.accentColor : .secondary)
                                                VStack(alignment: .leading, spacing: 2) {
                                                    Text(dev.name).font(.body.weight(.medium))
                                                    Text(language(dev.online ? "在线" : "离线"))
                                                        .font(.caption).foregroundStyle(dev.online ? .green : .secondary)
                                                }
                                                Spacer()
                                                if directory.connecting {
                                                    ProgressView()
                                                } else {
                                                    Image(systemName: "chevron.right").font(.caption).foregroundStyle(.secondary)
                                                }
                                            }
                                            .padding(14)
                                            .contentShape(Rectangle())
                                        }
                                        .buttonStyle(.plain)
                                        .disabled(!dev.online || directory.connecting)
                                        if dev.id != directory.cloudDevices.last?.id { Divider().padding(.leading, 44) }
                                    }
                                }
                                .background(Color(uiColor: .secondarySystemGroupedBackground), in: .rect(cornerRadius: 20, style: .continuous))
                            }
                        }
                    }
                }

                if directory.account != nil && !directory.devices.isEmpty {
                    Button { showDevices = true } label: {
                        Label(language("设备列表"), systemImage: "desktopcomputer")
                            .frame(maxWidth: .infinity, minHeight: 34)
                    }
                    .naroGlassButton()
                    .buttonBorderShape(.capsule)
                    .accessibilityIdentifier("pairing.savedDevices")
                }
                if !issue.isEmpty {
                    Text(language(issue)).font(.footnote).foregroundStyle(.red)
                }
            }
            .frame(maxWidth: 460)
            .padding(.horizontal, 24)
            .padding(.vertical, 22)
            .frame(maxWidth: .infinity)
        }
        .naroSoftScrollEdges(.all)
        .background(NaroAmbientBackdrop(intensity: 1.1))
        .scrollDismissesKeyboard(.interactively)
        .navigationTitle("Naro")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                if directory.account == nil {
                    Menu {
                        ForEach(NaroLanguage.allCases) { choice in
                            Button {
                                storedLanguage = choice
                            } label: {
                                if choice == storedLanguage {
                                    Label(choice.title, systemImage: "checkmark")
                                } else {
                                    Text(choice.title)
                                }
                            }
                        }
                    } label: {
                        Label(language("界面语言"), systemImage: "globe")
                    }
                    .accessibilityIdentifier("pairing.language")
                } else {
                    Button(action: openSettings) {
                        Label(language("设置"), systemImage: "gearshape")
                    }
                    .accessibilityIdentifier("pairing.settings")
                }
            }
        }
        .task {
            if directory.account != nil {
                await directory.refreshCloudAccount()
            }
        }
        .sheet(isPresented: $showDevices) {
            DeviceList(directory: directory)
        }
        .sheet(isPresented: $showPrivacy) {
            NaroPrivacySheet(relayURL: directory.relayURLString)
        }
        .fullScreenCover(isPresented: $showScanner) {
            ScannerScreen { link in
                showScanner = false
                Task {
                    do { try await directory.connect(to: link, code: link.code ?? "") }
                    catch { issue = error.localizedDescription }
                }
            }
        }
    }
}

struct RelayLoginSection: View {
    @Environment(\.naroLanguage) private var language
    let directory: DeviceDirectory
    let showPrivacy: () -> Void
    @Binding var issue: String

    private static let allProviders: [(id: String, label: String)] = [
        ("google", "使用 Google 继续"),
        ("github", "使用 GitHub 继续"),
        ("apple", "使用 Apple 继续"),
        ("x", "使用 X 继续"),
    ]

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            TextField(language("中继服务器地址"), text: Bindable(directory).relayURLString)
                .textContentType(.URL)
                .keyboardType(.URL)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .padding(14)
                .background(Color(uiColor: .secondarySystemGroupedBackground), in: .rect(cornerRadius: 16, style: .continuous))

            if directory.providersLoading && directory.configuredProviders == nil {
                HStack(spacing: 8) {
                    ProgressView()
                    Text(language("正在加载支持的登录方式…"))
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
                .padding(.vertical, 6)
            } else if !directory.providersError.isEmpty && directory.configuredProviders == nil {
                VStack(alignment: .leading, spacing: 8) {
                    Text(language(directory.providersError))
                        .font(.footnote)
                        .foregroundStyle(.red)
                    Button(language("重试")) {
                        Task { await directory.refreshAuthProviders(force: true) }
                    }
                    .naroGlassButton()
                    .buttonBorderShape(.capsule)
                }
            } else if let configured = directory.configuredProviders {
                let supported = Self.allProviders.filter { configured.contains($0.id) }
                if supported.isEmpty {
                    Text(language("当前中继服务器未配置任何登录方式。"))
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                } else {
                    ForEach(supported, id: \.id) { provider in
                        Button {
                            issue = ""
                            Task {
                                do { try await directory.signIn(provider: provider.id) }
                                catch { issue = error.localizedDescription }
                            }
                        } label: {
                            Text(language(provider.label))
                                .font(.headline)
                                .frame(maxWidth: .infinity, minHeight: 40)
                        }
                        .naroGlassButton()
                        .buttonBorderShape(.capsule)
                        .disabled(directory.authBusy)
                    }
                }
            }

            Button(language("数据与隐私"), action: showPrivacy)
                .font(.footnote)
                .foregroundStyle(.secondary)
        }
        .task(id: directory.relayURLString) {
            if directory.configuredProviders != nil {
                try? await Task.sleep(for: .milliseconds(300))
                guard !Task.isCancelled else { return }
            }
            await directory.refreshAuthProviders()
        }
    }
}

struct NaroPrivacySheet: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.dismiss) private var dismiss
    let relayURL: String

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    Text(language("Naro 会保存你的登录方式和平台提供的用户标识，用于识别你。连接电脑后，还会保存这台电脑与你的关联。"))
                        .font(.body.weight(.semibold))
                    Text(language("中继服务器：{url}", ["url": relayURL]))
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                    Group {
                        Text(language("• 云端保存：内部用户 ID、第三方登录方式与稳定用户标识（默认不保存邮箱、姓名或头像）、名下电脑归属与可撤销接入凭证哈希、活跃登录会话哈希。"))
                        Text(language("• 会话内容转发：任务提示词、回复、附件与文件预览仅通过 WSS 内存转发，不写入中继存储，但中继服务器在转发过程中可读取明文流量。"))
                        Text(language("• 代理访问日志：官方与自托管反向代理按各自配置保留访问日志；应用与代理不记录密码、令牌、Cookie、授权码、邀请秘密、任务正文或附件内容。"))
                        Text(language("• 账号删除：可在「设置 → 登录与隐私」中随时删除 Naro 账号及云端数据并切断远程连接；本机项目文件与 CLI 历史不受影响。"))
                    }
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                }
                .padding(22)
            }
            .navigationTitle(language("数据与隐私"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(language("关闭")) { dismiss() }
                }
            }
        }
    }
}

struct DeviceList: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.dismiss) private var dismiss
    let directory: DeviceDirectory
    @State private var showScanner = false
    @State private var showPrivacy = false
    @State private var confirmDisconnect = false
    @State private var issue = ""

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 24) {
                    if directory.account == nil {
                        RelayLoginSection(directory: directory, showPrivacy: { showPrivacy = true }, issue: $issue)
                    } else if let pending = directory.pendingPairing {
                        VStack(alignment: .leading, spacing: 10) {
                            Text(language("等待目标电脑确认…"))
                                .font(.headline)
                            Text(pending.verificationCode)
                                .font(.system(size: 28, weight: .bold, design: .monospaced))
                                .foregroundStyle(Color.accentColor)
                            Text(language("请在目标电脑核对上方验证码并点击「允许」。"))
                                .font(.footnote)
                                .foregroundStyle(.secondary)
                            Button(language("取消")) {
                                directory.cancelPendingPairing()
                            }
                            .naroGlassButton()
                            .buttonBorderShape(.capsule)
                        }
                        .padding(16)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(Color(uiColor: .secondarySystemGroupedBackground), in: .rect(cornerRadius: 20, style: .continuous))
                    } else {
                        if directory.cloudDevices.isEmpty {
                            Text(language(
                                "暂无已绑定电脑。请在目标电脑打开 Naro 并登录同一账号。",
                                "No linked computers yet. Open Naro on your computer and sign in with the same account.",
                                "紐付けられた PC がありません。接続先 PC で Naro を開き、同じアカウントでログインしてください。"
                            ))
                            .font(.subheadline)
                            .foregroundStyle(.secondary)
                            .padding(16)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(Color(uiColor: .secondarySystemGroupedBackground), in: .rect(cornerRadius: 20, style: .continuous))
                        } else {
                            VStack(alignment: .leading, spacing: 8) {
                                HStack {
                                    Text(language("我的电脑")).font(.footnote.weight(.semibold)).foregroundStyle(.secondary)
                                    Spacer()
                                    Button {
                                        Task { await directory.refreshCloudAccount() }
                                    } label: {
                                        Label(language("刷新"), systemImage: "arrow.clockwise")
                                            .font(.footnote.weight(.medium))
                                    }
                                    .buttonStyle(.plain)
                                    .foregroundStyle(Color.accentColor)
                                }
                                VStack(spacing: 0) {
                                    ForEach(directory.cloudDevices) { dev in
                                        Button {
                                            issue = ""
                                            Task {
                                                do { try await directory.connectCloudDevice(dev); dismiss() }
                                                catch { issue = error.localizedDescription }
                                            }
                                        } label: {
                                            HStack(spacing: 12) {
                                                Image(systemName: "desktopcomputer").foregroundStyle(dev.online ? Color.accentColor : .secondary)
                                                VStack(alignment: .leading, spacing: 2) {
                                                    Text(dev.name).font(.body.weight(.medium))
                                                    Text(language(dev.online ? "在线" : "离线"))
                                                        .font(.caption).foregroundStyle(dev.online ? .green : .secondary)
                                                }
                                                Spacer()
                                                if directory.client?.address == dev.deviceURL {
                                                    Image(systemName: "checkmark.circle.fill").foregroundStyle(Color.accentColor)
                                                } else {
                                                    Image(systemName: "chevron.right").font(.caption).foregroundStyle(.secondary)
                                                }
                                            }
                                            .padding(14)
                                            .contentShape(Rectangle())
                                        }
                                        .buttonStyle(.plain)
                                        .disabled(!dev.online || directory.connecting)
                                        if dev.id != directory.cloudDevices.last?.id { Divider().padding(.leading, 44) }
                                    }
                                }
                                .background(Color(uiColor: .secondarySystemGroupedBackground), in: .rect(cornerRadius: 20, style: .continuous))
                            }
                        }
                    }
                    if !directory.devices.isEmpty {
                        VStack(spacing: 0) {
                            ForEach(directory.devices) { device in
                                Button {
                                    directory.select(device)
                                    dismiss()
                                } label: {
                                    HStack(spacing: 12) {
                                        Image(systemName: "desktopcomputer")
                                            .font(.title3)
                                            .foregroundStyle(Color.accentColor)
                                        VStack(alignment: .leading, spacing: 3) {
                                            Text(device.title(language)).font(.body.weight(.medium))
                                            Text(device.address.host ?? "")
                                                .font(.caption).foregroundStyle(.secondary)
                                        }
                                        Spacer()
                                        if directory.client?.address == device.address {
                                            Image(systemName: "checkmark.circle.fill").foregroundStyle(Color.accentColor)
                                        }
                                    }
                                    .padding(15)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                    .contentShape(Rectangle())
                                }
                                .buttonStyle(.plain)
                                .accessibilityIdentifier("devices.saved." + device.address.lastPathComponent)
                                if device.id != directory.devices.last?.id { Divider().padding(.leading, 48) }
                            }
                        }
                        .background(
                            Color(uiColor: .secondarySystemGroupedBackground),
                            in: .rect(cornerRadius: 20, style: .continuous)
                        )
                    }
                    if let client = directory.client, client.paired {
                        Button(role: .destructive) { confirmDisconnect = true } label: {
                            Label(language("解除配对", "Unpair", "ペアリングを解除"), systemImage: "link.badge.minus")
                                .frame(maxWidth: .infinity, minHeight: 34)
                        }
                        .naroGlassButton()
                        .buttonBorderShape(.capsule)
                    }
                    if !issue.isEmpty {
                        Text(language(issue)).font(.footnote).foregroundStyle(.red)
                    }
                }
                .frame(maxWidth: 520)
                .padding(22)
                .frame(maxWidth: .infinity)
            }
            .naroSoftScrollEdges(.all)
            .background(NaroAmbientBackdrop(intensity: 0.7))
            .scrollDismissesKeyboard(.interactively)
            .navigationTitle(language("设备列表"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(language("关闭")) { dismiss() }
                }
            }
            .task {
                if directory.account != nil {
                    await directory.refreshCloudAccount()
                }
            }
            .sheet(isPresented: $showPrivacy) {
                NaroPrivacySheet(relayURL: directory.relayURLString)
            }
            .confirmationDialog(language("解除配对", "Unpair", "ペアリングを解除"), isPresented: $confirmDisconnect, titleVisibility: .visible) {
                Button(language("解除配对", "Unpair", "ペアリングを解除"), role: .destructive) {
                    guard let client = directory.client else { return }
                    Task {
                        do { try await directory.disconnect(client); dismiss() }
                        catch { issue = error.localizedDescription }
                    }
                }
            }
            .fullScreenCover(isPresented: $showScanner) {
                ScannerScreen { link in
                    showScanner = false
                    Task {
                        do { try await directory.connect(to: link, code: link.code ?? ""); dismiss() }
                        catch { issue = error.localizedDescription }
                    }
                }
            }
        }
    }
}

private struct DeviceConnectForm: View {
    @Environment(\.naroLanguage) private var language
    let directory: DeviceDirectory
    let scan: () -> Void
    let onConnect: () -> Void
    @State private var address: String
    @State private var code = ""
    @State private var issue = ""
    @FocusState private var editing: Field?

    private enum Field: Hashable { case address, code }

    init(directory: DeviceDirectory, initialAddress: URL?, scan: @escaping () -> Void, onConnect: @escaping () -> Void = {}) {
        self.directory = directory
        self.scan = scan
        self.onConnect = onConnect
        _address = State(initialValue: initialAddress?.absoluteString ?? "")
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Button(action: scan) {
                Label(language("扫码连接"), systemImage: "qrcode.viewfinder")
                    .font(.headline)
                    .frame(maxWidth: .infinity, minHeight: 42)
            }
            .naroGlassButton(prominent: true)
            .buttonBorderShape(.capsule)
            .accessibilityIdentifier("pairing.scan")

            VStack(alignment: .leading, spacing: 0) {
                TextField(language("完整邀请链接或本机地址"), text: $address)
                    .textContentType(.URL)
                    .keyboardType(.URL)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .submitLabel(.done)
                    .focused($editing, equals: .address)
                    .padding(14)
                    .accessibilityIdentifier("pairing.address")
            }
            .background(
                Color(uiColor: .secondarySystemGroupedBackground),
                in: .rect(cornerRadius: 20, style: .continuous)
            )
            Button(action: connect) {
                HStack {
                    if directory.connecting { ProgressView() }
                    Label(language("申请配对连接"), systemImage: "link")
                }
                .frame(maxWidth: .infinity, minHeight: 34)
            }
            .naroGlassButton()
            .buttonBorderShape(.capsule)
            .disabled(address.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || directory.connecting)
            .accessibilityIdentifier("pairing.connect")
            if !issue.isEmpty {
                Text(language(issue)).font(.footnote).foregroundStyle(.red)
            }
        }
    }

    private func connect() {
        guard let link = DevicePairingLink(address) else {
            issue = "请粘贴目标电脑「添加设备」生成的完整邀请链接。"
            return
        }
        issue = ""
        editing = nil
        Task {
            do {
                try await directory.connect(to: link, code: link.code ?? code)
                code = ""
                address = link.address.absoluteString
                onConnect()
            } catch {
                issue = error.localizedDescription
            }
        }
    }
}

private struct ScannerScreen: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.dismiss) private var dismiss
    let onScan: (DevicePairingLink) -> Void
    @State private var problem = ""
    @State private var completed = false

    var body: some View {
        NavigationStack {
            Group {
                if DataScannerViewController.isSupported && DataScannerViewController.isAvailable {
                    NaroQRScanner { scanned in
                        guard !completed else { return }
                        guard let link = DevicePairingLink(scanned), link.hasInvite || link.code != nil else {
                            problem = "请扫描 Naro 电脑端「设备连接 → 添加设备」里的配对二维码。"
                            return
                        }
                        completed = true
                        onScan(link)
                    } failed: {
                        problem = "相机无法使用，请检查相机权限或手动连接。"
                    }
                    .overlay(alignment: .bottom) {
                        Text(language(problem.isEmpty ? "将电脑「添加设备」里的二维码对准取景框。" : problem))
                            .font(.subheadline.weight(.medium))
                            .multilineTextAlignment(.center)
                            .padding(.horizontal, 18)
                            .padding(.vertical, 13)
                            .naroGlass(in: RoundedRectangle(cornerRadius: 20, style: .continuous))
                            .padding(20)
                            .allowsHitTesting(false)
                    }
                } else {
                    ContentUnavailableView(
                        language("相机无法使用", "Camera unavailable", "カメラを利用できません"),
                        systemImage: "camera.viewfinder",
                        description: Text(language("请检查相机权限或手动连接。", "Check camera access or connect manually.", "カメラへのアクセスを確認するか、手動で接続してください。"))
                    )
                }
            }
            .navigationTitle(language("扫码连接"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button(language("关闭")) { dismiss() } }
            }
        }
    }
}

private struct NaroQRScanner: UIViewControllerRepresentable {
    let scanned: (String) -> Void
    let failed: () -> Void

    func makeCoordinator() -> Coordinator { Coordinator(scanned: scanned, failed: failed) }

    func makeUIViewController(context: Context) -> DataScannerViewController {
        let scanner = DataScannerViewController(
            recognizedDataTypes: [.barcode(symbologies: [.qr])],
            qualityLevel: .balanced, recognizesMultipleItems: false, isHighlightingEnabled: true
        )
        scanner.delegate = context.coordinator
        do { try scanner.startScanning() }
        catch { Task { @MainActor in failed() } }
        return scanner
    }

    func updateUIViewController(_ scanner: DataScannerViewController, context: Context) {}

    static func dismantleUIViewController(_ scanner: DataScannerViewController, coordinator: Coordinator) {
        scanner.stopScanning()
    }

    final class Coordinator: NSObject, DataScannerViewControllerDelegate {
        let scanned: (String) -> Void
        let failed: () -> Void

        init(scanned: @escaping (String) -> Void, failed: @escaping () -> Void) {
            self.scanned = scanned
            self.failed = failed
        }

        func dataScanner(_ scanner: DataScannerViewController, didAdd addedItems: [RecognizedItem], allItems: [RecognizedItem]) {
            for case .barcode(let barcode) in addedItems {
                if let value = barcode.payloadStringValue { scanned(value) }
            }
        }

        func dataScanner(_ scanner: DataScannerViewController, becameUnavailableWithError error: DataScannerViewController.ScanningUnavailable) {
            failed()
        }
    }
}
