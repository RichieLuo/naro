import SwiftUI
import VisionKit

struct PairingHome: View {
    @Environment(\.naroLanguage) private var language
    let directory: DeviceDirectory
    var openSettings: () -> Void
    @State private var showDevices = false
    @State private var showScanner = false
    @State private var issue = ""

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 28) {
                VStack(alignment: .leading, spacing: 18) {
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
                    Text(language(
                        "在电脑上的 Naro 打开「设备连接」，扫描二维码或输入配对码。",
                        "Open Device Connection in Naro on your computer, then scan its QR code or enter a pairing code.",
                        "コンピュータの Naro で「デバイス接続」を開き、QR コードを読み取るか、ペアリングコードを入力してください。"
                    ))
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                }
                DeviceConnectForm(directory: directory, initialAddress: directory.client?.address, scan: {
                    showScanner = true
                })
                if !directory.devices.isEmpty {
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
                Button(action: openSettings) {
                    Label(language("设置"), systemImage: "gearshape")
                }
                .accessibilityIdentifier("pairing.settings")
            }
        }
        .sheet(isPresented: $showDevices) {
            DeviceList(directory: directory)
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

struct DeviceList: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.dismiss) private var dismiss
    let directory: DeviceDirectory
    @State private var showScanner = false
    @State private var confirmDisconnect = false
    @State private var issue = ""

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 24) {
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
                    DeviceConnectForm(directory: directory, initialAddress: nil, scan: { showScanner = true }) { dismiss() }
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
                TextField(language("设备地址", "Device address", "デバイスのアドレス"), text: $address)
                    .textContentType(.URL)
                    .keyboardType(.URL)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .submitLabel(.next)
                    .focused($editing, equals: .address)
                    .onSubmit { editing = .code }
                    .padding(14)
                    .accessibilityIdentifier("pairing.address")
                Divider().padding(.leading, 14)
                TextField(language("8 位配对码", "8-digit pairing code", "8 桁のペアリングコード"), text: $code)
                    .textContentType(.oneTimeCode)
                    .keyboardType(.numberPad)
                    .focused($editing, equals: .code)
                    .onChange(of: code) { _, value in
                        let digits = String(value.utf8.filter { (48...57).contains($0) }.prefix(8).map { Character(UnicodeScalar($0)) })
                        if digits != value { code = digits }
                    }
                    .padding(14)
                    .accessibilityIdentifier("pairing.code")
            }
            .background(
                Color(uiColor: .secondarySystemGroupedBackground),
                in: .rect(cornerRadius: 20, style: .continuous)
            )
            Button(action: connect) {
                HStack {
                    if directory.connecting { ProgressView() }
                    Label(language("手动连接", "Connect manually", "手動で接続"), systemImage: "link")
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
            issue = "请粘贴目标电脑上的设备地址。"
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
                        guard let link = DevicePairingLink(scanned), link.code != nil else {
                            problem = "请扫描 Naro 电脑端「设备连接」里的配对二维码。"
                            return
                        }
                        completed = true
                        onScan(link)
                    } failed: {
                        problem = "相机无法使用，请检查相机权限或手动连接。"
                    }
                    .overlay(alignment: .bottom) {
                        Text(language(problem.isEmpty ? "将电脑「设备连接」里的二维码对准取景框。" : problem))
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
