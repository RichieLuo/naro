import Foundation
import Observation

struct NaroProblem: LocalizedError, Sendable {
    let status: Int?
    let code: String?
    let message: String
    let offline: Bool

    init(_ message: String, status: Int? = nil, code: String? = nil, offline: Bool = false) {
        self.status = status
        self.code = code
        self.message = message
        self.offline = offline
    }

    var remoteFileAccessDisabled: Bool {
        status == 403 && code == "remote_file_access_disabled"
    }

    var remoteGitAccessDisabled: Bool {
        status == 403 && code == "remote_git_access_disabled"
    }

    var errorDescription: String? {
        if remoteFileAccessDisabled {
            return "远程文件访问已关闭。请在被连接的电脑上打开 Naro，前往「设置 → 登录与隐私 → 允许远程访问文件」。"
        }
        if remoteGitAccessDisabled {
            return "远程 Git 访问已关闭。请在被连接的电脑上打开 Naro，前往「设置 → 登录与隐私 → 允许远程访问 Git」。"
        }
        return message
    }
}

struct NaroEvent: Sendable {
    let name: String
    let data: JSON
    let id: String?
}

@MainActor
@Observable
final class NaroClient {
    let address: URL
    private(set) var online = false
    private(set) var paired = false
    var conversationOutbox: [ConversationOutboxKey: [ConversationOutgoing]] = [:]
    var unsentFollowUps: [ConversationOutboxKey: [ConversationUnsentFollowUp]] = [:]
    private(set) var historyCacheScope: String?
    @ObservationIgnored private var credential: PairingCredential?
    @ObservationIgnored private var authenticationRevision = 0
    @ObservationIgnored private let session: URLSession
    @ObservationIgnored private let attachmentSession: URLSession
    private(set) var modelCatalogs: ModelCatalogCache
    var availableProviders: [String]?
    var activeProviders: [String] { availableProviders ?? SessionInventory.providers }
    private static let usagePaths = ["/usage"] + ModelCatalogCache.providers.map { "/quotas/\($0)" }
    private var usageReports: [String: UsageSnapshot] = [:]
    @ObservationIgnored private var usageStorageKey: String?
    @ObservationIgnored private var usageRequests: [String: Task<Void, Error>] = [:]
    @ObservationIgnored private(set) var conversationImages: ConversationImages
    @ObservationIgnored private var collaborationStorage: ConversationCollaborationStore?
    private(set) var collaborationRemoteAccessAllowed: Bool?
    var collaborations: ConversationCollaborationStore {
        if let collaborationStorage { return collaborationStorage }
        let store = ConversationCollaborationStore(client: self)
        collaborationStorage = store
        return store
    }

    init(address: URL) {
        self.address = address
        let saved = PairingCredential.read(for: address)
        credential = saved
        paired = saved != nil
        let scope = saved.map { ConversationHistoryCache.scope(address: address, pairing: $0.header) }
        historyCacheScope = scope
        let usageKey = Self.usageKey(address: address, pairingScope: scope)
        usageStorageKey = usageKey
        usageReports = Self.restoreUsageReports(usageKey)
        modelCatalogs = ModelCatalogCache.forScope(scope)
        conversationImages = ConversationImages(scope: scope)
        let config = URLSessionConfiguration.ephemeral
        config.httpShouldSetCookies = false
        config.httpCookieStorage = nil
        config.urlCache = nil
        config.requestCachePolicy = .reloadIgnoringLocalCacheData
        config.timeoutIntervalForRequest = 42
        config.timeoutIntervalForResource = 120
        session = URLSession(configuration: config, delegate: NoRedirects(), delegateQueue: nil)
        config.timeoutIntervalForRequest = 260
        config.timeoutIntervalForResource = 260
        attachmentSession = URLSession(configuration: config, delegate: NoRedirects(), delegateQueue: nil)
    }

    deinit {
        session.invalidateAndCancel()
        attachmentSession.invalidateAndCancel()
    }

    static func segment(_ value: String) -> String {
        let allowed = CharacterSet(charactersIn: "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-._~")
        return value.addingPercentEncoding(withAllowedCharacters: allowed) ?? ""
    }

    func request(
        _ path: String,
        method: String? = nil,
        body: [String: JSON]? = nil,
        query: [String: String] = [:],
        quiet: Bool = false,
        preservePairing: Bool = false
    ) async throws -> JSON {
        let revision = authenticationRevision
        let (data, _) = try await response(path, method: method, body: body, query: query, quiet: quiet, preservePairing: preservePairing)
        let result: JSON = data.isEmpty ? .null : try JSONDecoder().decode(JSON.self, from: data)
        if revision == authenticationRevision, path == "/activity",
           let allowed = result["remote_file_access"].optionalBool {
            conversationImages.setFileAccess(allowed)
        }
        if revision == authenticationRevision, path == "/activity" {
            if result["remote_file_access"].optionalBool == false || result["remote_git_access"].optionalBool == false {
                if collaborationRemoteAccessAllowed != false {
                    collaborationStorage?.invalidate("远程文件或 Git 访问已关闭，帮手内容已清除。")
                }
                collaborationRemoteAccessAllowed = false
            } else if result["remote_file_access"].optionalBool == true && result["remote_git_access"].optionalBool != false {
                collaborationRemoteAccessAllowed = true
            }
        }
        return result
    }

    func loadModelCatalog(_ provider: String, refresh: Bool = false) async throws -> JSON {
        let scope = historyCacheScope
        let cache = modelCatalogs
        let response = try await cache.load(provider, refresh: refresh) { [self] in
            // The service also caches indefinitely; each app launch must actually revalidate it.
            try await request("/models/\(provider)", query: ["settings": "true", "refresh": "true"], quiet: true)
        }
        guard scope == historyCacheScope, cache === modelCatalogs else { throw CancellationError() }
        return response
    }

    func warmModelCatalogs() async {
        guard paired else { return }
        await withTaskGroup(of: Void.self) { group in
            for provider in ModelCatalogCache.providers {
                group.addTask { @MainActor [self] in
                    _ = try? await loadModelCatalog(provider)
                }
            }
        }
    }

    func usageReport(_ path: String) -> JSON? {
        usageReports[path]?.value
    }

    func usageUpdatedAt(_ path: String) -> Date? {
        usageReports[path]?.updated
    }

    func loadUsageReport(_ path: String, quiet: Bool) async throws {
        if let pending = usageRequests[path] {
            return try await pending.value
        }
        let revision = authenticationRevision
        let task = Task {
            defer { if !Task.isCancelled { usageRequests[path] = nil } }
            let report = try await request(path, quiet: quiet)
            try Task.checkCancellation()
            guard revision == authenticationRevision else { throw CancellationError() }
            guard Self.usagePaths.contains(path), UsageSnapshot.valid(report, at: path) else {
                throw NaroProblem("电脑端返回的数据无效，请更新目标电脑上的 Naro。")
            }
            saveUsageReport(UsageSnapshot(value: report, updated: .now), at: path)
        }
        usageRequests[path] = task
        try await task.value
    }

    func invalidateCodexQuota() {
        let path = "/quotas/codex"
        usageRequests.removeValue(forKey: path)?.cancel()
        if var quota = usageReport(path)?.object {
            quota.removeValue(forKey: "reset_credits")
            saveUsageReport(UsageSnapshot(value: .record(quota), updated: usageUpdatedAt(path)), at: path)
        }
    }

    private struct UsageSnapshot: Codable {
        let value: JSON
        let updated: Date?

        static func valid(_ report: JSON, at path: String) -> Bool {
            let windows = report[path == "/usage" ? "windows" : "limits"]
            return windows == .list(windows.array)
        }
    }

    private static func usageKey(address: URL, pairingScope: String?) -> String? {
        guard let pairingScope else { return nil }
        let prefix = "naro.ios.usage-reports.v1." + pairingScope
        if address.path == "/" { return prefix }
        guard let account = RelayAccountSession.read() else { return nil }
        return prefix + "." + account.userID
    }

    private static func restoreUsageReports(_ key: String?) -> [String: UsageSnapshot] {
        guard let key else { return [:] }
        let decoder = JSONDecoder()
        var reports: [String: UsageSnapshot] = [:]
        for path in usagePaths {
            if let data = UserDefaults.standard.data(forKey: key + path),
               let snapshot = try? decoder.decode(UsageSnapshot.self, from: data),
               UsageSnapshot.valid(snapshot.value, at: path) {
                reports[path] = snapshot
            }
        }
        return reports
    }

    private func saveUsageReport(_ snapshot: UsageSnapshot, at path: String) {
        usageReports[path] = snapshot
        guard let key = usageStorageKey, let data = try? JSONEncoder().encode(snapshot) else { return }
        UserDefaults.standard.set(data, forKey: key + path)
    }

    func data(_ path: String, query: [String: String] = [:]) async throws -> (Data, HTTPURLResponse) {
        try await response(path, body: nil, query: query)
    }

    func events(_ path: String, query: [String: String] = [:]) -> AsyncThrowingStream<NaroEvent, Error> {
        AsyncThrowingStream { continuation in
            do {
                var request = try makeRequest(path, body: nil, query: query)
                request.timeoutInterval = 12
                request.setValue("text/event-stream", forHTTPHeaderField: "Accept")
                let revision = authenticationRevision
                let delegate = EventStreamDelegate(continuation: continuation) { [weak self] response, data in
                    guard let self else { throw CancellationError() }
                    _ = try self.checked(response, data: data, path: path, revision: revision)
                    guard response.mimeType == "text/event-stream" else {
                        throw NaroProblem("无法读取实时回复")
                    }
                }
                let dataTask = session.dataTask(with: request)
                dataTask.delegate = delegate
                continuation.onTermination = { _ in
                    dataTask.cancel()
                }
                dataTask.resume()
            } catch {
                continuation.finish(throwing: error)
            }
        }
    }

    private func response(
        _ path: String,
        method: String? = nil,
        body: [String: JSON]?,
        query: [String: String],
        quiet: Bool = false,
        preservePairing: Bool = false
    ) async throws -> (Data, HTTPURLResponse) {
        let revision = authenticationRevision
        var urlRequest = try makeRequest(path, method: method, body: body, query: query)
        let endpoint = path.hasPrefix("/api/") ? String(path.dropFirst(4)) : path
        let sendsMessage = endpoint == "/runs" || (endpoint.hasPrefix("/runs/") && endpoint.hasSuffix("/messages"))
        let isRead = urlRequest.httpMethod == "GET"
        let sendsAttachments = sendsMessage && body?["images"]?.array.isEmpty == false
        let requestSession = sendsAttachments ? attachmentSession : session
        if sendsAttachments { urlRequest.timeoutInterval = 260 }
        // The relay reports offline before dispatch. Busy responses are retried only for reads.
        let retryDelays: [Duration] = endpoint == "/access" || endpoint == "/logout"
            ? []
            : [.milliseconds(700), .milliseconds(1200)]
        var attempt = 0
        while true {
            let (data, response): (Data, URLResponse)
            do {
                (data, response) = try await requestSession.data(for: urlRequest)
            } catch {
                if Task.isCancelled || (error as? URLError)?.code == .cancelled { throw CancellationError() }
                if body == nil, (error as? URLError)?.code == .networkConnectionLost, attempt == 0 {
                    attempt += 1
                    try await Task.sleep(for: .milliseconds(300))
                    continue
                }
                if !quiet, revision == authenticationRevision && online { online = false }
                throw NaroProblem("无法连接电脑。请确认 Naro 和远程网络仍在运行。", offline: true)
            }
            if let http = response as? HTTPURLResponse,
               http.statusCode == 503,
               attempt < retryDelays.count,
               let problem = try? JSONDecoder().decode(JSON.self, from: data),
               problem["online"].optionalBool == false || (isRead && Self.isRelayBusy(problem)) {
                let delay = retryDelays[attempt]
                attempt += 1
                try await Task.sleep(for: delay)
                continue
            }
            let http = try checked(
                response, data: data, path: path, revision: revision, quiet: quiet, preservePairing: preservePairing
            )
            return (data, http)
        }
    }

    private static func isRelayBusy(_ problem: JSON) -> Bool {
        if problem["code"].optionalString == "relay_busy" { return true }
        switch problem["error"].optionalString {
        case "该电脑请求较多，请稍后重试", "电脑请求较多，请稍后重试": return true
        default: return false
        }
    }

    private func makeRequest(_ path: String, method: String? = nil, body: [String: JSON]?, query: [String: String]) throws -> URLRequest {
        guard path.hasPrefix("/"), !path.hasPrefix("//"), !path.contains("#"),
              var components = URLComponents(url: address, resolvingAgainstBaseURL: false),
              let target = URLComponents(string: path),
              target.scheme == nil, target.host == nil,
              !target.path.split(separator: "/").contains(where: { $0 == "." || $0 == ".." }) else {
            throw NaroProblem("请求地址无效")
        }
        let prefix = String(components.percentEncodedPath.dropLast())
        let apiPath = target.percentEncodedPath
        components.percentEncodedPath = prefix + (apiPath.hasPrefix("/api/") ? apiPath : "/api" + apiPath)
        let extra = query.sorted(by: { $0.key < $1.key }).map { URLQueryItem(name: $0.key, value: $0.value) }
        if extra.isEmpty {
            components.percentEncodedQuery = target.percentEncodedQuery
        } else {
            // The Rust and Go APIs use form-style query decoding, where a raw plus denotes a space.
            components.queryItems = (target.queryItems ?? []) + extra
            components.percentEncodedQuery = components.percentEncodedQuery?.replacingOccurrences(of: "+", with: "%2B")
        }
        guard let url = components.url else { throw NaroProblem("请求地址无效") }
        var request = URLRequest(url: url)
        if let account = RelayAccountSession.read(),
           let relayOrigin = URL(string: account.relayURL),
           relayOrigin.scheme == address.scheme,
           relayOrigin.host?.lowercased() == address.host?.lowercased(),
           relayOrigin.port == address.port {
            request.setValue("Bearer " + account.sessionToken, forHTTPHeaderField: "Authorization")
        }
        if let credential { request.setValue(credential.header, forHTTPHeaderField: "Cookie") }
        if let body {
            request.httpMethod = method ?? "POST"
            request.httpBody = try JSONEncoder().encode(body)
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
            components.path = ""
            components.query = nil
            request.setValue(components.string, forHTTPHeaderField: "Origin")
        } else if let method, method != "GET" {
            request.httpMethod = method
            components.path = ""
            components.query = nil
            request.setValue(components.string, forHTTPHeaderField: "Origin")
        }
        return request
    }

    private func checked(
        _ response: URLResponse,
        data: Data,
        path: String,
        revision: Int,
        quiet: Bool = false,
        preservePairing: Bool = false
    ) throws -> HTTPURLResponse {
        guard let http = response as? HTTPURLResponse else { throw NaroProblem("电脑端响应无效") }
        let endpoint = path.hasPrefix("/api/") ? String(path.dropFirst(4)) : path
        let succeeded = (200..<300).contains(http.statusCode)
        let decodeBody = endpoint == "/access"
            || endpoint == "/pair/complete"
            || endpoint == "/auth/renew"
            || !succeeded
        let result: JSON = decodeBody
            ? (try? JSONDecoder().decode(JSON.self, from: data)) ?? .null
            : .null
        if revision == authenticationRevision {
            if !quiet {
                if let available = result["online"].optionalBool {
                    online = available
                } else if succeeded && (endpoint != "/access" || address.path == "/") {
                    online = true
                } else if http.statusCode == 502 || http.statusCode == 504 {
                    online = false
                }
            }
            let isAuthPath = endpoint == "/pair" || endpoint.hasPrefix("/pair/") || endpoint.hasPrefix("/auth/")
            let code = result["code"].optionalString
            let pairingRejected = address.path == "/"
                || ["pairing_required", "reauth_required", "device_revoked", "owner_mismatch"].contains(code ?? "")
            if http.statusCode == 401 && !isAuthPath && !preservePairing && pairingRejected {
                clearCredential()
            }
            if http.statusCode == 401 && !isAuthPath || ["remote_file_access_disabled", "remote_git_access_disabled"].contains(code ?? "") {
                collaborationRemoteAccessAllowed = false
                collaborationStorage?.invalidate(result["error"].optionalString ?? "帮手访问已撤销")
            }
            if result["code"].optionalString == "remote_file_access_disabled" {
                conversationImages.setFileAccess(false)
            }
        }
        guard succeeded else {
            let fallback = "电脑端返回错误（" + String(http.statusCode) + "）"
            let offline = result["online"].optionalBool == false
            throw NaroProblem(
                result["error"].optionalString ?? fallback,
                status: http.statusCode,
                code: result["code"].optionalString,
                offline: offline
            )
        }
        if revision == authenticationRevision {
            if endpoint == "/pair" || endpoint == "/pair/complete" || endpoint == "/auth/renew" {
                let isPending = endpoint == "/pair/complete" && result["status"].optionalString == "pending"
                if !isPending {
                    let headers = http.allHeaderFields.reduce(into: [String: String]()) { fields, entry in
                        if let name = entry.key as? String, let value = entry.value as? String {
                            if name.lowercased() == "set-cookie" {
                                fields["Set-Cookie"] = value
                            } else {
                                fields[name] = value
                            }
                        }
                    }
                    let cookieName = address.path == "/" ? "narolink" : "naro_device_v2"
                    let cookies = HTTPCookie.cookies(withResponseHeaderFields: headers, for: http.url ?? address)
                    guard let cookie = cookies.first(where: { $0.name == cookieName && !$0.value.isEmpty }) else {
                        throw NaroProblem("电脑没有完成配对")
                    }
                    let newCredential = PairingCredential(
                        name: cookie.name, value: cookie.value,
                        expires: cookie.expiresDate ?? .now.addingTimeInterval(30 * 24 * 60 * 60),
                        clientID: result["client_id"].optionalString ?? credential?.clientID
                    )
                    try newCredential.save(for: address)
                    let scope = ConversationHistoryCache.scope(address: address, pairing: newCredential.header)
                    if scope != historyCacheScope {
                        removeCachedHistory()
                        modelCatalogs.remove()
                        modelCatalogs = ModelCatalogCache.forScope(scope)
                        conversationImages.remove()
                        conversationImages = ConversationImages(scope: scope)
                        usageStorageKey = Self.usageKey(address: address, pairingScope: scope)
                        usageReports = Self.restoreUsageReports(usageStorageKey)
                    }
                    historyCacheScope = scope
                    collaborationRemoteAccessAllowed = nil
                    credential = newCredential
                    authenticationRevision += 1
                    paired = true
                }
            } else if endpoint == "/logout" {
                clearCredential()
            } else if endpoint == "/access", let confirmed = result["paired"].optionalBool {
                if confirmed {
                    paired = true
                } else if !preservePairing && (result["online"].optionalBool == true || address.path == "/"
                           || credential == nil || (credential?.expires ?? .distantPast) < .now) {
                    clearCredential()
                }
            }
        }
        return http
    }

    func clearCredential() {
        collaborationStorage?.invalidate("配对授权已撤销，帮手内容已清除。")
        authenticationRevision += 1
        PairingCredential.clear(for: address)
        removeCachedHistory()
        modelCatalogs.remove()
        modelCatalogs = ModelCatalogCache.forScope(nil)
        conversationImages.remove()
        conversationImages = ConversationImages(scope: nil)
        conversationOutbox.removeAll()
        unsentFollowUps.removeAll()
        credential = nil
        paired = false
    }

    private func removeCachedHistory() {
        for task in usageRequests.values { task.cancel() }
        usageRequests.removeAll()
        usageReports.removeAll()
        if let key = usageStorageKey {
            for path in Self.usagePaths { UserDefaults.standard.removeObject(forKey: key + path) }
        }
        usageStorageKey = nil
        guard let scope = historyCacheScope else { return }
        historyCacheScope = nil
        Task { await ConversationHistoryCache.shared.remove(scope: scope) }
    }
}

private struct EventPacket {
    private var name = "message"
    private var id: String?
    private var data: [String] = []
    private var line = Data()

    // Parse SSE chunks directly off the URLSession delegate queue instead of
    // iterating AsyncBytes one byte at a time, so large snapshots decode in <1 ms.
    mutating func consume(
        _ chunk: Data,
        into continuation: AsyncThrowingStream<NaroEvent, Error>.Continuation
    ) throws {
        var cursor = chunk.startIndex
        while cursor < chunk.endIndex {
            guard let newline = chunk[cursor...].firstIndex(of: 10) else {
                line.append(contentsOf: chunk[cursor...])
                break
            }
            let slice: Data.SubSequence
            if line.isEmpty {
                slice = chunk[cursor..<newline]
            } else {
                line.append(contentsOf: chunk[cursor..<newline])
                slice = line[...]
            }
            let trimmed = slice.last == 13 ? slice.dropLast() : slice
            if trimmed.isEmpty {
                if let event = try take() { continuation.yield(event) }
            } else {
                append(String(decoding: trimmed, as: UTF8.self))
            }
            if !line.isEmpty { line.removeAll(keepingCapacity: true) }
            cursor = chunk.index(after: newline)
        }
    }

    mutating func append(_ line: String) {
        let fields = line.split(separator: ":", maxSplits: 1, omittingEmptySubsequences: false)
        let raw = fields.count == 2 ? fields[1] : ""
        let value = String(raw.first == " " ? raw.dropFirst() : raw)
        switch fields.first {
        case "event": name = value.isEmpty ? "message" : value
        case "id": if !value.contains("\0") { id = value }
        case "data": data.append(value)
        default: break
        }
    }

    mutating func take() throws -> NaroEvent? {
        defer { name = "message"; data.removeAll(keepingCapacity: true) }
        guard !data.isEmpty else { return nil }
        let payload = try JSONDecoder().decode(JSON.self, from: Data(data.joined(separator: "\n").utf8))
        return NaroEvent(name: name, data: payload, id: id)
    }
}

private final class EventStreamDelegate: NSObject, URLSessionDataDelegate, @unchecked Sendable {
    private let continuation: AsyncThrowingStream<NaroEvent, Error>.Continuation
    private let validate: @MainActor @Sendable (URLResponse, Data) throws -> Void
    private var parser = EventPacket()
    private var accepted = false
    private var finished = false
    private var receivedResponse: URLResponse?
    private var errorBody = Data()

    init(
        continuation: AsyncThrowingStream<NaroEvent, Error>.Continuation,
        validate: @escaping @MainActor @Sendable (URLResponse, Data) throws -> Void
    ) {
        self.continuation = continuation
        self.validate = validate
    }

    func urlSession(
        _ session: URLSession,
        task: URLSessionTask,
        willPerformHTTPRedirection response: HTTPURLResponse,
        newRequest request: URLRequest,
        completionHandler: @escaping (URLRequest?) -> Void
    ) {
        completionHandler(nil)
    }

    func urlSession(
        _ session: URLSession,
        dataTask: URLSessionDataTask,
        didReceive response: URLResponse,
        completionHandler: @escaping (URLSession.ResponseDisposition) -> Void
    ) {
        receivedResponse = response
        if let http = response as? HTTPURLResponse,
           (200..<300).contains(http.statusCode),
           http.mimeType == "text/event-stream" {
            accepted = true
            let validate = self.validate
            Task { @MainActor in _ = try? validate(response, Data()) }
        }
        completionHandler(.allow)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        guard !finished else { return }
        if !accepted {
            let remaining = 65_536 - errorBody.count
            if remaining > 0 { errorBody.append(data.prefix(remaining)) }
            return
        }
        do {
            try parser.consume(data, into: continuation)
        } catch {
            finished = true
            dataTask.cancel()
            continuation.finish(throwing: error)
        }
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        guard !finished else { return }
        finished = true
        if let error {
            continuation.finish(throwing: error)
            return
        }
        if !accepted {
            let response = receivedResponse
            let body = errorBody
            let validate = self.validate
            let continuation = self.continuation
            Task { @MainActor in
                do {
                    if let response { try validate(response, body) }
                    continuation.finish(throwing: NaroProblem("无法读取实时回复"))
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            return
        }
        continuation.finish()
    }
}

private final class NoRedirects: NSObject, URLSessionTaskDelegate {
    func urlSession(
        _ session: URLSession,
        task: URLSessionTask,
        willPerformHTTPRedirection response: HTTPURLResponse,
        newRequest request: URLRequest
    ) async -> URLRequest? { nil }
}
