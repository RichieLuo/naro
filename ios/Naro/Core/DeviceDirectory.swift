import AuthenticationServices
import CryptoKit
import Foundation
import Observation
import UIKit

struct NaroDevice: Codable, Identifiable, Equatable {
    let address: URL
    var name: String
    var pairedUserID: String? = nil
    var owned: Bool? = nil
    var id: URL { address }

    func title(_ language: NaroLanguage) -> String {
        if name == "Naro 电脑" { return language(name) }
        if !name.isEmpty { return name }
        if address.path == "/", let host = address.host {
            return address.port.map { "\(host):\($0)" } ?? host
        }
        return language("设备 {id}", ["id": String(address.lastPathComponent.prefix(6))])
    }
}

enum RelayLoginProvider: String, CaseIterable, Identifiable {
    case google, github, apple, x

    var id: String { rawValue }

    var name: String {
        switch self {
        case .google: "Google"
        case .github: "GitHub"
        case .apple: "Apple"
        case .x: "X"
        }
    }
}

struct RelayCloudDevice: Identifiable, Equatable {
    let id: String
    let name: String
    let deviceURL: URL
    var online: Bool
    var owned = true
}

struct PendingIOSPairing: Equatable {
    let address: URL
    let requestID: String
    let verificationCode: String
}

@MainActor
@Observable
final class DeviceDirectory {
    private(set) var devices: [NaroDevice]
    private(set) var client: NaroClient?
    private(set) var connecting = false
    private(set) var account: RelayAccountSession?
    private(set) var linkedProviders: Set<String> = []
    private(set) var supportsAccountLinking = false
    private(set) var cloudDevices: [RelayCloudDevice] = []
    private(set) var cloudRefreshing = false
    private(set) var cloudRefreshFailed = false
    private(set) var pendingPairing: PendingIOSPairing?
    private(set) var authBusy = false
    private(set) var migrationNotice = ""
    private(set) var configuredProviders: [String]? = nil
    private(set) var providersLoading = false
    private(set) var providersError = ""
    var relayURLString: String

    private var connectedClients: [URL: NaroClient] = [:]

    func isConnected(_ address: URL) -> Bool {
        guard address.path == "/" || account != nil else { return false }
        if let cloud = cloudDevices.first(where: { $0.deviceURL == address }), !cloud.online { return false }
        guard let verified = connectedClients[address] else { return false }
        return verified.paired && verified.online
    }

    func refreshConnections() async {
        await refreshCloudAccount()
        let session = account
        let rows = listedDevices.filter { row in
            let address = row.device.address
            return address.path == "/" || (session != nil && (row.cloud?.online == true || row.cloud?.owned == false) &&
                (PairingCredential.read(for: address) != nil || savedClientID(for: address) != nil))
        }
        let addresses = Set(rows.map { $0.device.address })
        connectedClients = connectedClients.filter { addresses.contains($0.key) }
        await withTaskGroup(of: Void.self) { group in
            for row in rows {
                group.addTask { @MainActor in
                    let address = row.device.address
                    let target = self.savedClient(for: address)
                    do {
                        if let cloud = row.cloud {
                            let access = try await self.probeCloudDevice(cloud, using: target)
                            if !access.paired {
                                guard let id = self.savedClientID(for: address) else { throw NaroProblem("需要配对") }
                                try await self.renewAuthorized(address: address, clientID: id, using: target, select: false)
                                _ = try await target.request("/activity", preservePairing: true)
                            }
                        } else {
                            let access = try await target.request("/access", preservePairing: true)
                            guard access["paired"].bool, target.online else { throw NaroProblem("电脑未连接") }
                        }
                        guard !Task.isCancelled, self.account == session, self.listedDevices.contains(where: { $0.device.address == address }) else { return }
                        self.connectedClients[address] = target
                        if self.client?.paired != true && !self.connecting {
                            self.selectCloudClient(target, name: row.device.name)
                        }
                    } catch {
                        if !Task.isCancelled, self.account == session { self.connectedClients.removeValue(forKey: address) }
                    }
                }
            }
        }
    }

    @ObservationIgnored var workspaces: [URL: DeviceConversationSnapshot] = [:]
    @ObservationIgnored var openingSessionsFor: URL?
    @ObservationIgnored var openingReference: (address: URL, choice: SessionChoice)?

    func referenceDevices(for destination: NaroClient) -> [NaroDevice] {
        let current = savedDevice(at: destination.address) ?? NaroDevice(address: destination.address, name: "")
        guard destination.address.path != "/", let account else { return [current] }
        let otherDevices = listedDevices.map(\.device).filter { device in
            let address = device.address
            return address != destination.address && address.path != "/"
                && address.absoluteString.hasPrefix(account.relayURL + "/")
                && (PairingCredential.read(for: address)?.name == "naro_device_v2" || savedClientID(for: address) != nil)
        }
        return [current] + otherDevices
    }

    func requestReference(
        from address: URL, _ path: String, body: [String: JSON]? = nil
    ) async throws -> (NaroClient, JSON) {
        if let client, client.address == address {
            return (client, try await client.request(path, body: body))
        }
        guard let session = account, let client, referenceDevices(for: client)
            .dropFirst().contains(where: { $0.address == address }) else {
            throw NaroProblem("请先连接来源设备。")
        }
        let target = savedClient(for: address)
        let data: JSON
        do {
            data = try await target.request(path, body: body, preservePairing: true)
        } catch let error as NaroProblem where error.status == 401
            || (error.status == 404 && !target.paired) {
            guard let id = savedClientID(for: address) else { throw error }
            try await renewAuthorized(address: address, clientID: id, using: target, select: false)
            data = try await target.request(path, body: body, preservePairing: true)
        }
        try Task.checkCancellation()
        guard account == session, self.client === client else { throw CancellationError() }
        connectedClients[address] = target
        return (target, data)
    }

    func openReference(_ choice: SessionChoice, on target: NaroClient) {
        guard target.paired, target.address != client?.address, let current = client,
              let device = referenceDevices(for: current).first(where: { $0.address == target.address }) else { return }
        openingReference = (target.address, choice)
        selectCloudClient(target, name: device.name)
    }

    private func savedClient(for address: URL) -> NaroClient {
        if let client, client.address == address { return client }
        if let verified = connectedClients[address], isConnected(address),
           let credential = PairingCredential.read(for: address),
           verified.historyCacheScope == ConversationHistoryCache.scope(address: address, pairing: credential.header) {
            return verified
        }
        if let snapshot = workspaces[address], let credential = PairingCredential.read(for: address),
           snapshot.scope == ConversationHistoryCache.scope(address: address, pairing: credential.header),
           snapshot.inventory.client.historyCacheScope == snapshot.scope {
            return snapshot.inventory.client
        }
        workspaces.removeValue(forKey: address)
        return NaroClient(address: address)
    }

    private let selectedKey = "naro.ios.selected-device"
    private let directoryKey = "naro.ios.devices"
    private let clientIDsKey = "naro.ios.client-ids.v2"
    private let relayURLKey = "naro.ios.relay-url"
    @ObservationIgnored private var pairingTask: Task<Void, Never>?
    @ObservationIgnored private let authAnchor = AuthPresentationAnchor()
    @ObservationIgnored private var providersLoadedForURL: String?

    init() {
        let defaults = UserDefaults.standard
        devices = defaults.data(forKey: "naro.ios.devices")
            .flatMap { try? JSONDecoder().decode([NaroDevice].self, from: $0) } ?? []
        let savedAccount = RelayAccountSession.read()
        account = savedAccount
        if let savedAccount { linkedProviders = [savedAccount.provider] }
        let storedRelay = defaults.string(forKey: "naro.ios.relay-url")?.trimmingCharacters(in: .whitespacesAndNewlines)
        let migratedStoredRelay: String?
        if let storedRelay,
           !storedRelay.isEmpty,
           storedRelay.lowercased() != "https://naro.bato.chat",
           storedRelay.lowercased() != "https://naro.bato.chat/" {
            migratedStoredRelay = storedRelay
        } else {
            if storedRelay != nil {
                defaults.set("https://relay.naro.chat", forKey: "naro.ios.relay-url")
            }
            migratedStoredRelay = nil
        }
        relayURLString = savedAccount?.relayURL ?? migratedStoredRelay ?? "https://relay.naro.chat"
        var migratedLegacy = false
        for dev in devices where dev.address.path != "/" {
            if let cred = PairingCredential.read(for: dev.address), cred.name != "naro_device_v2" {
                PairingCredential.clear(for: dev.address)
                migratedLegacy = true
            }
        }
        if let selected = defaults.string(forKey: "naro.ios.selected-device"),
           let address = DevicePairingLink(selected)?.address {
            let isRemote = address.path != "/"
            if isRemote {
                let saved = devices.filter { $0.address == address }
                let matchesAccount = savedAccount.map { session in
                    address.absoluteString.hasPrefix(session.relayURL + "/") &&
                    (saved.isEmpty || saved.contains { $0.pairedUserID == nil || $0.pairedUserID == session.userID })
                } ?? false
                let validV2 = matchesAccount && PairingCredential.read(for: address)?.name == "naro_device_v2"
                if validV2 {
                    client = NaroClient(address: address)
                } else {
                    if let cred = PairingCredential.read(for: address), cred.name != "naro_device_v2" {
                        PairingCredential.clear(for: address)
                    }
                    defaults.removeObject(forKey: "naro.ios.selected-device")
                    migratedLegacy = true
                }
            } else {
                client = NaroClient(address: address)
            }
        }
        if migratedLegacy && savedAccount == nil {
            migrationNotice = "旧版远程配对已失效，请先登录 Naro 账号，并在目标电脑点击「添加设备」重新确认配对。"
        }
    }

    var currentDevice: NaroDevice? {
        guard let client else { return nil }
        return savedDevice(at: client.address) ?? NaroDevice(address: client.address, name: "")
    }

    private func canList(_ device: NaroDevice) -> Bool {
        if device.address.path == "/" { return true }
        guard let account, device.address.absoluteString.hasPrefix(account.relayURL + "/") else { return false }
        return device.pairedUserID == nil || device.pairedUserID == account.userID
    }

    private func savedDevice(at address: URL) -> NaroDevice? {
        devices.first { $0.address == address && canList($0) }
    }

    private func peekNormalizedRelayOrigin() -> String? {
        let trimmed = relayURLString.trimmingCharacters(in: .whitespacesAndNewlines)
        guard var parts = URLComponents(string: trimmed),
              let scheme = parts.scheme?.lowercased(),
              let host = parts.host?.lowercased(), !host.isEmpty,
              parts.user == nil, parts.password == nil,
              parts.query == nil, parts.fragment == nil,
              parts.path.isEmpty || parts.path == "/" else {
            return nil
        }
        let isLoopback = ["127.0.0.1", "[::1]", "::1"].contains(host)
        guard scheme == "https" || (scheme == "http" && isLoopback) else {
            return nil
        }
        parts.scheme = scheme
        parts.host = host
        parts.path = ""
        if (scheme == "https" && parts.port == 443) || (scheme == "http" && parts.port == 80) {
            parts.port = nil
        }
        return parts.string
    }

    func refreshAuthProviders(force: Bool = false) async {
        guard let origin = peekNormalizedRelayOrigin(),
              let url = URL(string: origin + "/api/auth/providers") else {
            supportsAccountLinking = false
            providersLoadedForURL = nil
            configuredProviders = nil
            providersLoading = false
            providersError = ""
            return
        }
        if !force && providersLoadedForURL == origin && (configuredProviders != nil || providersLoading) {
            return
        }
        if providersLoadedForURL != origin {
            configuredProviders = nil
            supportsAccountLinking = false
        }
        providersLoadedForURL = origin
        if configuredProviders == nil || force {
            providersLoading = true
        }
        providersError = ""
        do {
            var req = URLRequest(url: url)
            req.cachePolicy = .reloadIgnoringLocalCacheData
            let (data, resp) = try await URLSession.shared.data(for: req)
            guard peekNormalizedRelayOrigin() == origin else { return }
            guard let http = resp as? HTTPURLResponse,
                  (200..<300).contains(http.statusCode),
                  let json = try? JSONDecoder().decode(JSON.self, from: data) else {
                providersLoading = false
                configuredProviders = nil
                providersError = "无法获取支持的登录方式，请检查中继地址与网络。"
                return
            }
            let ids = json["providers"].array.compactMap { item -> String? in
                guard item["configured"].optionalBool == true else { return nil }
                return item["id"].optionalString
            }
            supportsAccountLinking = json["account_linking"].bool
            configuredProviders = ids
            providersLoading = false
            providersError = ""
        } catch {
            guard !Task.isCancelled, peekNormalizedRelayOrigin() == origin else { return }
            providersLoading = false
            configuredProviders = nil
            providersError = "无法获取支持的登录方式，请检查中继地址与网络。"
        }
    }

    func normalizedRelayOrigin() throws -> String {
        let trimmed = relayURLString.trimmingCharacters(in: .whitespacesAndNewlines)
        guard var parts = URLComponents(string: trimmed),
              let scheme = parts.scheme?.lowercased(),
              let host = parts.host?.lowercased(), !host.isEmpty,
              parts.user == nil, parts.password == nil,
              parts.query == nil, parts.fragment == nil,
              parts.path.isEmpty || parts.path == "/" else {
            throw NaroProblem("请输入有效的中继 HTTPS 地址。")
        }
        let isLoopback = ["127.0.0.1", "[::1]", "::1"].contains(host)
        guard scheme == "https" || (scheme == "http" && isLoopback) else {
            throw NaroProblem("公网中继地址必须使用 HTTPS。")
        }
        parts.scheme = scheme
        parts.host = host
        parts.path = ""
        if (scheme == "https" && parts.port == 443) || (scheme == "http" && parts.port == 80) {
            parts.port = nil
        }
        guard let origin = parts.string else { throw NaroProblem("请输入有效的中继 HTTPS 地址。") }
        UserDefaults.standard.set(origin, forKey: relayURLKey)
        relayURLString = origin
        return origin
    }

    func signIn(provider: String) async throws {
        try await authorize(provider: provider, linking: nil)
    }

    func linkAccount(provider: RelayLoginProvider) async throws {
        guard let account, supportsAccountLinking,
              configuredProviders?.contains(provider.id) == true else {
            throw NaroProblem("账号绑定失败，请重试。")
        }
        try await authorize(provider: provider.id, linking: account)
    }

    private func authorize(provider: String, linking existing: RelayAccountSession?) async throws {
        guard !authBusy else { return }
        authBusy = true
        defer { authBusy = false }

        let origin = try existing?.relayURL ?? normalizedRelayOrigin()
        let verifierData = Data((0..<36).map { _ in UInt8.random(in: 0...255) })
        let verifier = NaroClientIdentity.base64URL(verifierData)
        let challenge = NaroClientIdentity.base64URL(Data(SHA256.hash(data: Data(verifier.utf8))))

        let startPath = existing == nil ? "/api/auth/native/start" : "/api/account/link/native/start"
        let startURL = URL(string: origin + startPath)!
        var startReq = URLRequest(url: startURL)
        startReq.httpMethod = "POST"
        startReq.setValue("application/json", forHTTPHeaderField: "Content-Type")
        startReq.setValue(origin, forHTTPHeaderField: "Origin")
        if let existing { startReq.setValue("Bearer " + existing.sessionToken, forHTTPHeaderField: "Authorization") }
        startReq.httpBody = try JSONSerialization.data(withJSONObject: [
            "provider": provider,
            "client_type": "ios",
            "code_challenge": challenge,
            "callback_url": "naro://auth-callback",
        ])
        let (startData, startResp) = try await URLSession.shared.data(for: startReq)
        guard let startHTTP = startResp as? HTTPURLResponse else { throw NaroProblem("无法连接中继服务器。") }
        let startJSON = (try? JSONDecoder().decode(JSON.self, from: startData)) ?? .null
        guard (200..<300).contains(startHTTP.statusCode),
              let authURLString = startJSON["auth_url"].optionalString,
              let authURL = URL(string: authURLString),
              let pollID = startJSON["poll_id"].optionalString else {
            throw NaroProblem(startJSON["error"].optionalString ?? "无法启动第三方登录。")
        }

        let callbackURL = try await runWebAuthSession(url: authURL)
        let cbParts = URLComponents(url: callbackURL, resolvingAgainstBaseURL: false)
        if let errMsg = cbParts?.queryItems?.first(where: { $0.name == "error" })?.value, !errMsg.isEmpty {
            throw NaroProblem(errMsg)
        }
        let exchangeCode = cbParts?.queryItems?.first(where: { $0.name == "code" })?.value ?? ""
        guard cbParts?.scheme == "naro", cbParts?.host == "auth-callback", existing == account,
              existing == nil || !exchangeCode.isEmpty else { throw NaroProblem("登录校验失败。") }

        let exURL = URL(string: origin + "/api/auth/native/exchange")!
        var exReq = URLRequest(url: exURL)
        exReq.httpMethod = "POST"
        exReq.setValue("application/json", forHTTPHeaderField: "Content-Type")
        exReq.setValue(origin, forHTTPHeaderField: "Origin")
        if let existing { exReq.setValue("Bearer " + existing.sessionToken, forHTTPHeaderField: "Authorization") }
        exReq.httpBody = try JSONSerialization.data(withJSONObject: [
            "code": exchangeCode,
            "poll_id": pollID,
            "code_verifier": verifier,
        ])
        let (exData, exResp) = try await URLSession.shared.data(for: exReq)
        guard let exHTTP = exResp as? HTTPURLResponse else { throw NaroProblem("登录校验失败。") }
        let exJSON = (try? JSONDecoder().decode(JSON.self, from: exData)) ?? .null
        if let existing {
            guard (200..<300).contains(exHTTP.statusCode), account == existing,
                  exJSON["status"].string == "linked", exJSON["user_id"].string == existing.userID,
                  exJSON["provider"].string == provider else {
                throw NaroProblem(exJSON["error"].optionalString ?? "账号绑定失败，请重试。")
            }
            linkedProviders.insert(provider)
            await refreshCloudAccount()
            return
        }
        guard (200..<300).contains(exHTTP.statusCode),
              let token = exJSON["session_token"].optionalString,
              let userID = exJSON["user_id"].optionalString else {
            throw NaroProblem(exJSON["error"].optionalString ?? "登录未完成，请重试。")
        }

        let session = RelayAccountSession(
            relayURL: origin,
            userID: userID,
            provider: exJSON["provider"].optionalString ?? provider,
            sessionToken: token
        )
        try session.save()
        account = session
        linkedProviders = [session.provider]
        migrationNotice = ""
        await refreshCloudAccount()
    }

    private func runWebAuthSession(url: URL) async throws -> URL {
        try await withCheckedThrowingContinuation { continuation in
            let session = ASWebAuthenticationSession(url: url, callbackURLScheme: "naro") { callbackURL, error in
                if let callbackURL {
                    continuation.resume(returning: callbackURL)
                } else if let authErr = error as? ASWebAuthenticationSessionError, authErr.code == .canceledLogin {
                    continuation.resume(throwing: NaroProblem("已取消第三方登录授权。"))
                } else {
                    continuation.resume(throwing: NaroProblem("登录未完成，请重试。"))
                }
            }
            session.presentationContextProvider = authAnchor
            session.prefersEphemeralWebBrowserSession = false
            if !session.start() { continuation.resume(throwing: NaroProblem("无法启动第三方登录。")) }
        }
    }

    @discardableResult
    func refreshCloudAccount(rechecking device: RelayCloudDevice? = nil) async -> Bool {
        guard !cloudRefreshing, !connecting else { return false }
        guard let account, let url = URL(string: account.relayURL + "/api/account") else {
            cloudDevices = []
            cloudRefreshFailed = false
            return false
        }
        cloudRefreshing = true
        defer { cloudRefreshing = false }
        var req = URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 15)
        req.setValue("Bearer " + account.sessionToken, forHTTPHeaderField: "Authorization")
        do {
            let (data, resp) = try await URLSession.shared.data(for: req)
            guard self.account == account, !Task.isCancelled else { return false }
            guard let http = resp as? HTTPURLResponse else {
                cloudRefreshFailed = true
                return false
            }
            if http.statusCode == 401 {
                RelayAccountSession.clear()
                self.account = nil
                connectedClients = connectedClients.filter { $0.key.path == "/" }
                linkedProviders.removeAll()
                self.cloudDevices = []
                cloudRefreshFailed = false
                return false
            }
            guard (200..<300).contains(http.statusCode),
                  let json = try? JSONDecoder().decode(JSON.self, from: data),
                  !json["devices"].isNull else {
                cloudRefreshFailed = true
                return false
            }
            linkedProviders.formUnion(json["providers"].array.compactMap(\.optionalString))
            let list = json["devices"].array
            cloudDevices = list.compactMap { item in
                guard let id = item["id"].optionalString,
                      let rawURL = item["device_url"].optionalString,
                      let url = URL(string: rawURL) else { return nil }
                return RelayCloudDevice(
                    id: id,
                    name: item["name"].optionalString ?? id,
                    deviceURL: url,
                    online: item["online"].optionalBool ?? false
                )
            }
            cloudRefreshFailed = false
        } catch {
            if self.account == account, !Task.isCancelled { cloudRefreshFailed = true }
            return false
        }
        guard let device else { return true }
        guard listedDevices.contains(where: { $0.device.address == device.deviceURL }) else { return false }
        let desired = clientForCloudDevice(device)
        return (try? await probeCloudDevice(device, using: desired))?.paired == true
    }

    func logoutCloudAccount() async {
        if let account, let url = URL(string: account.relayURL + "/api/auth/logout") {
            var req = URLRequest(url: url)
            req.httpMethod = "POST"
            req.setValue("Bearer " + account.sessionToken, forHTTPHeaderField: "Authorization")
            req.setValue(account.relayURL, forHTTPHeaderField: "Origin")
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.httpBody = Data("{}".utf8)
            _ = try? await URLSession.shared.data(for: req)
        }
        cancelPendingPairing()
        workspaces = workspaces.filter { $0.key.path == "/" }
        for device in devices where device.address.path != "/" && canList(device) {
            PairingCredential.clear(for: device.address)
        }
        RelayAccountSession.clear()
        self.account = nil
        connectedClients = connectedClients.filter { $0.key.path == "/" }
        linkedProviders.removeAll()
        cloudDevices = []
        cloudRefreshFailed = false
        if let current = client, current.address.path != "/" {
            current.clearCredential()
            client = nil
            UserDefaults.standard.removeObject(forKey: selectedKey)
        }
    }

    func deleteCloudAccount() async throws {
        guard let account, let url = URL(string: account.relayURL + "/api/account/delete") else { return }
        var req = URLRequest(url: url)
        req.httpMethod = "POST"
        req.setValue("Bearer " + account.sessionToken, forHTTPHeaderField: "Authorization")
        req.setValue(account.relayURL, forHTTPHeaderField: "Origin")
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = Data("{\"confirm\":true}".utf8)
        let (data, resp) = try await URLSession.shared.data(for: req)
        guard let http = resp as? HTTPURLResponse, (200..<300).contains(http.statusCode) else {
            let parsed = (try? JSONDecoder().decode(JSON.self, from: data)) ?? .null
            throw NaroProblem(parsed["error"].optionalString ?? "删除账号失败，请稍后重试。")
        }
        guard self.account == account else { throw CancellationError() }
        cancelPendingPairing()
        workspaces.removeAll()
        let removed = devices.filter { canList($0) }
        for device in removed {
            PairingCredential.clear(for: device.address)
            saveClientID(nil, for: device.address)
        }
        let defaults = UserDefaults.standard
        if let ids = defaults.dictionary(forKey: clientIDsKey) as? [String: String] {
            let accountPrefix = account.userID + "|" + account.relayURL + "/"
            defaults.set(ids.filter { !$0.key.hasPrefix(accountPrefix) }, forKey: clientIDsKey)
        }
        RelayAccountSession.clear()
        self.account = nil
        connectedClients = connectedClients.filter { $0.key.path == "/" }
        linkedProviders.removeAll()
        cloudDevices = []
        cloudRefreshFailed = false
        devices.removeAll { removed.contains($0) }
        persist()
        defaults.removeObject(forKey: selectedKey)
        client = nil
    }

    func cancelPendingPairing() {
        pairingTask?.cancel()
        pairingTask = nil
        pendingPairing = nil
        connecting = false
    }

    func connect(to link: DevicePairingLink, code: String) async throws {
        guard !connecting else { return }
        connecting = true
        defer { if pendingPairing == nil { connecting = false } }

        // Remote v2 invite flow (requires cloud login + keypair proof + local desktop confirmation)
        if link.hasInvite, let inviteID = link.inviteID, let inviteSecret = link.inviteSecret {
            guard let account, link.address.absoluteString.hasPrefix(account.relayURL + "/") else {
                throw NaroProblem("请先登录目标电脑所属中继的 Naro 账号。")
            }
            try await startInvitePairing(address: link.address, inviteID: inviteID, inviteSecret: inviteSecret)
            return
        }

        // Already authorized remote device? Attempt seamless renewal with keypair!
        if link.isRemoteDevice {
            guard account != nil else {
                throw NaroProblem("请先登录 Naro 账号后再连接电脑。")
            }
            if let savedClientID = savedClientID(for: link.address) {
                try await renewAuthorized(address: link.address, clientID: savedClientID)
                return
            }
            throw NaroProblem("请扫描或粘贴目标电脑「添加设备」生成的一次性邀请链接。")
        }

        // Local loopback mode (no cloud account needed)
        let desired = NaroClient(address: link.address)
        let access: JSON
        if DevicePairingLink.isCode(code) {
            access = try await desired.request("/pair", body: ["code": .text(code)])
        } else if code.isEmpty {
            access = try await desired.request("/access")
            guard desired.paired else {
                if access["online"].optionalBool == false {
                    throw NaroProblem("目标电脑未连接，请在目标电脑上打开 Naro。")
                }
                throw NaroProblem("请输入电脑端显示的 8 位配对码。")
            }
        } else {
            throw NaroProblem("请输入电脑端显示的 8 位配对码。")
        }

        let existing = devices.first { $0.address == link.address }?.name ?? ""
        let name = await localDeviceName(client: desired, access: access, saved: existing)
        selectCloudClient(desired, name: name)
    }

    func connectCloudDevice(_ device: RelayCloudDevice) async throws {
        guard !connecting, let session = account else { throw CancellationError() }
        connecting = true
        defer { connecting = false }
        let desired = clientForCloudDevice(device)
        if connectedClients[device.deviceURL] === desired, isConnected(device.deviceURL) {
            selectCloudClient(desired, name: device.name)
            return
        }
        let access = try await probeCloudDevice(device, using: desired)
        guard account == session, !Task.isCancelled else { throw CancellationError() }
        if access.paired {
            selectCloudClient(desired, name: access.name)
            return
        }
        if let savedID = savedClientID(for: device.deviceURL) {
            do {
                try await renewAuthorized(address: device.deviceURL, clientID: savedID, fallbackName: access.name, using: desired)
                return
            } catch let error as NaroProblem where Self.requiresNewPairing(error) {
                // Previously revoked or cleared on host: request fresh local confirmation on the computer.
            }
        }
        guard account == session, !Task.isCancelled else { throw CancellationError() }
        guard device.owned else {
            throw NaroProblem("请扫描或粘贴目标电脑「添加设备」生成的一次性邀请链接。")
        }
        try await startInvitePairing(
            address: device.deviceURL,
            inviteID: "",
            inviteSecret: "",
            fallbackName: access.name
        )
    }

    private func clientForCloudDevice(_ device: RelayCloudDevice) -> NaroClient {
        if let client, client.address == device.deviceURL { return client }
        return savedClient(for: device.deviceURL)
    }

    private func probeCloudDevice(_ device: RelayCloudDevice, using desired: NaroClient) async throws -> (paired: Bool, name: String) {
        do {
            let access = try await desired.request("/access", preservePairing: true)
            guard let online = access["online"].optionalBool, let paired = access["paired"].optionalBool else {
                throw NaroProblem("电脑端响应无效")
            }
            updateCloudDevice(device, online: online)
            guard online else {
                throw NaroProblem("目标电脑未连接，请在目标电脑上打开 Naro。", offline: true)
            }
            let name = access["name"].optionalString ?? device.name
            guard paired else { return (false, name) }
            do {
                // Check a read on the computer itself. Access is answered by the relay.
                _ = try await desired.request("/activity", preservePairing: true)
                return (true, name)
            } catch let error as NaroProblem where error.status == 401
                && ["pairing_required", "reauth_required", "device_revoked"].contains(error.code ?? "") {
                return (false, name)
            }
        } catch let error as NaroProblem {
            if !device.owned && error.status == 404 { return (false, device.name) }
            if error.offline, error.status != nil { updateCloudDevice(device, online: false) }
            throw error
        }
    }

    private func updateCloudDevice(_ device: RelayCloudDevice, online: Bool) {
        if let index = cloudDevices.firstIndex(where: { $0.deviceURL == device.deviceURL }),
           cloudDevices[index].online != online {
            cloudDevices[index].online = online
        }
    }

    private func selectCloudClient(_ desired: NaroClient, name: String, owned: Bool? = nil) {
        if desired.paired && desired.online { connectedClients[desired.address] = desired }
        if owned == false { cloudDevices.removeAll { $0.deviceURL == desired.address } }
        let device = NaroDevice(
            address: desired.address,
            name: name,
            pairedUserID: desired.address.path == "/" ? nil : account?.userID,
            owned: owned ?? savedDevice(at: desired.address)?.owned
        )
        if !devices.contains(device) { save(device) }
        if client !== desired {
            client = desired
            UserDefaults.standard.set(desired.address.absoluteString, forKey: selectedKey)
        }
    }

    private static func requiresNewPairing(_ error: NaroProblem) -> Bool {
        error.status == 401 && ["pairing_required", "device_revoked", "invalid_signature"].contains(error.code ?? "")
    }

    private func startInvitePairing(
        address: URL,
        inviteID: String,
        inviteSecret: String,
        fallbackName: String = ""
    ) async throws {
        let session = account
        let desired = NaroClient(address: address)
        let key = try NaroClientIdentity.loadOrCreate()
        let pubBytes = NaroClientIdentity.uncompressedPublicKeyBytes(for: key)
        let pubB64 = NaroClientIdentity.base64URL(pubBytes)

        let ch = try await desired.request("/pair/challenge", body: [
            "invite_id": .text(inviteID),
            "invite_secret": .text(inviteSecret),
            "client_name": .text(UIDevice.current.name),
            "client_type": .text("ios"),
            "public_key_alg": .text("p256"),
            "public_key": .text(pubB64),
        ])
        guard let requestID = ch["request_id"].optionalString,
              let nonce = ch["challenge_nonce"].optionalString,
              let deviceID = ch["device_id"].optionalString else {
            throw NaroProblem("目标电脑返回的配对挑战无效。")
        }

        var signData = Data("naro-pair-v2\0\(deviceID)\0\(inviteID)\0\(nonce)\0".utf8)
        signData.append(pubBytes)
        let signature = try NaroClientIdentity.signBase64URL(signData, with: key)

        let req = try await desired.request("/pair/request", body: [
            "request_id": .text(requestID),
            "invite_id": .text(inviteID),
            "invite_secret": .text(inviteSecret),
            "signature": .text(signature),
        ])
        let verifyCode = req["verification_code"].optionalString ?? ""
        pendingPairing = PendingIOSPairing(address: address, requestID: requestID, verificationCode: verifyCode)
        defer {
            if pendingPairing?.requestID == requestID {
                pendingPairing = nil
            }
        }

        // Poll until desktop confirms Allow or Deny.
        let deadline = Date().addingTimeInterval(130)
        while Date() < deadline {
            try Task.checkCancellation()
            guard pendingPairing?.requestID == requestID else { return }
            try await Task.sleep(for: .milliseconds(1100))
            let ts = Int(Date().timeIntervalSince1970)
            let compMsg = Data("naro-pair-complete-v2\0\(requestID)\0\(ts)".utf8)
            let compSig = try NaroClientIdentity.signBase64URL(compMsg, with: key)
            let res = try await desired.request("/pair/complete", body: [
                "request_id": .text(requestID),
                "timestamp": .number(Double(ts)),
                "signature": .text(compSig),
            ])
            if res["status"].optionalString == "pending" {
                continue
            }
            try Task.checkCancellation()
            guard account == session else { throw CancellationError() }
            pendingPairing = nil
            connecting = false
            if let cid = res["client_id"].optionalString {
                saveClientID(cid, for: address)
            }
            let existing = savedDevice(at: address)?.name ?? fallbackName
            selectCloudClient(desired, name: res["name"].optionalString ?? existing, owned: res["owned"].optionalBool)
            return
        }
        pendingPairing = nil
        connecting = false
        throw NaroProblem("等待目标电脑确认超时，请重试。")
    }

    private func renewAuthorized(
        address: URL,
        clientID: String,
        fallbackName: String = "",
        using existingClient: NaroClient? = nil, select: Bool = true
    ) async throws {
        let session = account
        let desired = existingClient ?? NaroClient(address: address)
        let key = try NaroClientIdentity.loadOrCreate()
        let deviceID = address.lastPathComponent
        do {
            let ch = try await desired.request("/auth/renew/challenge", body: ["client_id": .text(clientID)])
            guard let challengeID = ch["challenge_id"].optionalString,
                  let nonce = ch["challenge_nonce"].optionalString else {
                throw NaroProblem("续期挑战无效。")
            }
            let msg = Data("naro-renew-v2\0\(deviceID)\0\(clientID)\0\(nonce)".utf8)
            let sig = try NaroClientIdentity.signBase64URL(msg, with: key)
            let res = try await desired.request("/auth/renew", body: [
                "client_id": .text(clientID),
                "challenge_id": .text(challengeID),
                "signature": .text(sig),
            ])
            try Task.checkCancellation()
            guard account == session else { throw CancellationError() }
            let existing = savedDevice(at: address)?.name ?? fallbackName
            if select {
                selectCloudClient(desired, name: res["name"].optionalString ?? existing, owned: res["owned"].optionalBool)
            }
        } catch let error as NaroProblem where Self.requiresNewPairing(error) {
            guard account == session, !Task.isCancelled else { throw CancellationError() }
            saveClientID(nil, for: address)
            throw error
        }
    }

    func select(_ device: NaroDevice) {
        guard client?.address != device.address else { return }
        if device.address.path != "/" {
            let validV2 = account != nil && PairingCredential.read(for: device.address)?.name == "naro_device_v2"
            if !validV2 {
                if let cred = PairingCredential.read(for: device.address), cred.name != "naro_device_v2" {
                    PairingCredential.clear(for: device.address)
                }
                client = nil
                UserDefaults.standard.removeObject(forKey: selectedKey)
                migrationNotice = "旧版远程配对已失效，请先登录 Naro 账号，并在目标电脑点击「添加设备」重新确认配对。"
                return
            }
        }
        client = savedClient(for: device.address)
        UserDefaults.standard.set(device.address.absoluteString, forKey: selectedKey)
    }

    private func localDeviceName(client: NaroClient, access: JSON, saved: String) async -> String {
        if let name = access["name"].optionalString, !name.isEmpty { return name }
        if !saved.isEmpty || client.address.path != "/" { return saved }
        let status = try? await client.request("/local/remote/status", quiet: true)
        return status?["device_name"].optionalString ?? saved
    }

    func refresh(_ target: NaroClient) async {
        do {
            let access = try await target.request("/access")
            guard client === target, target.paired else { return }
            let saved = currentDevice?.name ?? ""
            let name = await localDeviceName(client: target, access: access, saved: saved)
            if client === target, var device = currentDevice, name != saved {
                device.name = name
                save(device)
            }
        } catch {}
    }

    func disconnect(_ target: NaroClient) async throws {
        do {
            _ = try await target.request("/logout", body: [:])
        } catch let error as NaroProblem where error.status == 401 || error.status == 404 {}
        connectedClients.removeValue(forKey: target.address)
        saveClientID(nil, for: target.address)
        target.clearCredential()
        workspaces.removeValue(forKey: target.address)
        devices.removeAll { $0.address == target.address && canList($0) }
        persist()
        if client === target {
            client = nil
            UserDefaults.standard.removeObject(forKey: selectedKey)
        }
    }

    private func savedClientID(for address: URL) -> String? {
        guard let account, address.absoluteString.hasPrefix(account.relayURL + "/") else { return nil }
        let map = UserDefaults.standard.dictionary(forKey: clientIDsKey) as? [String: String]
        return map?[account.userID + "|" + address.absoluteString] ?? map?[address.absoluteString]
    }

    private func saveClientID(_ clientID: String?, for address: URL) {
        guard let account, address.absoluteString.hasPrefix(account.relayURL + "/") else { return }
        var map = (UserDefaults.standard.dictionary(forKey: clientIDsKey) as? [String: String]) ?? [:]
        map[account.userID + "|" + address.absoluteString] = clientID
        map[address.absoluteString] = nil
        UserDefaults.standard.set(map, forKey: clientIDsKey)
    }

    private func save(_ device: NaroDevice) {
        if let index = devices.firstIndex(where: { $0.address == device.address && canList($0) }) {
            devices[index] = device
        } else {
            devices.append(device)
        }
        persist()
    }

    private func persist() {
        if let data = try? JSONEncoder().encode(devices) {
            UserDefaults.standard.set(data, forKey: directoryKey)
        }
    }
}

private final class AuthPresentationAnchor: NSObject, ASWebAuthenticationPresentationContextProviding {
    func presentationAnchor(for session: ASWebAuthenticationSession) -> ASPresentationAnchor {
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        return scenes.flatMap(\.windows).first(where: \.isKeyWindow) ?? ASPresentationAnchor()
    }
}

extension DeviceDirectory {
    struct ListedDevice: Identifiable {
        let device: NaroDevice
        let cloud: RelayCloudDevice?

        var id: String { Self.identity(device.address) }
        var owned: Bool { cloud?.owned ?? device.owned ?? true }

        static func identity(_ address: URL) -> String {
            address.path == "/" ? address.absoluteString : address.lastPathComponent
        }
    }

    var listedDevices: [ListedDevice] {
        var seen = Set<String>()
        var rows = cloudDevices.compactMap { device -> ListedDevice? in
            let row = ListedDevice(device: NaroDevice(address: device.deviceURL, name: device.name), cloud: device)
            return seen.insert(row.id).inserted ? row : nil
        }
        let saved = (devices + (currentDevice.map { [$0] } ?? [])).filter { canList($0) }
        for device in saved where seen.insert(ListedDevice.identity(device.address)).inserted {
            let shared = device.owned == false ? RelayCloudDevice(
                id: device.address.lastPathComponent,
                name: device.name,
                deviceURL: device.address,
                online: isConnected(device.address),
                owned: false
            ) : nil
            rows.append(ListedDevice(device: device, cloud: shared))
        }
        return rows
    }
}
