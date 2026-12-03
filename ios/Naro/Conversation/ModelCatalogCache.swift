import Foundation
import Observation

/// A pairing-scoped, launch-lifetime catalog. Restoring it never waits for the network.
@MainActor
@Observable
final class ModelCatalogCache {
    static let providers = ["codex", "claude", "antigravity"]
    private static var shared: [String: ModelCatalogCache] = [:]

    static func forScope(_ scope: String?) -> ModelCatalogCache {
        guard let scope else { return ModelCatalogCache(scope: nil) }
        if let cache = shared[scope] { return cache }
        let cache = ModelCatalogCache(scope: scope)
        shared[scope] = cache
        return cache
    }

    private(set) var catalogs: [String: JSON] = [:]

    @ObservationIgnored private let scope: String?
    @ObservationIgnored private let defaults: UserDefaults
    @ObservationIgnored private var validated: Set<String> = []
    @ObservationIgnored private var requests: [String: Task<JSON, Error>] = [:]
    @ObservationIgnored private var failures: [String: (Date, Error)] = [:]
    @ObservationIgnored private var generation = 0

    init(scope: String?, defaults: UserDefaults = .standard) {
        self.scope = scope
        self.defaults = defaults
        if let key = storageKey, let data = defaults.data(forKey: key), data.count <= 2 * 1024 * 1024,
           let saved = try? JSONDecoder().decode([String: JSON].self, from: data) {
            catalogs = saved.filter { Self.providers.contains($0.key) && Self.normalized($0.value) != nil }
        }
    }

    func displayLabel(for id: String, provider: String) -> String {
        let model = catalogs[provider]?["models"].array.first { $0["id"].string == id }
        let label = model?["label"].string.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if !label.isEmpty, label != id { return label }
        // Only canonical Claude IDs are safe to humanize without a catalog. Keep custom
        // IDs (including provider/proxy prefixes and suffixes) exactly as reported.
        if provider == "claude",
           let match = id.wholeMatch(of: /^claude-(opus|sonnet|haiku)-([0-9]+)(?:-([0-9]{1,2}))?(?:-[0-9]{8})?$/) {
            let family = String(match.1).capitalized
            let version = String(match.2) + (match.3.map { "." + String($0) } ?? "")
            return family + " " + version
        }
        return id
    }

    func load(_ provider: String, refresh: Bool = false,
              read: @escaping @MainActor () async throws -> JSON) async throws -> JSON {
        // No timed expiry: validate once per launch, then reuse until an explicit refresh.
        if !refresh, validated.contains(provider), let catalog = catalogs[provider] { return catalog }
        if let request = requests[provider] { return try await request.value }
        if !refresh, let (at, error) = failures[provider], Date.now.timeIntervalSince(at) < 30 {
            if let catalog = catalogs[provider] { return catalog }
            throw error
        }
        let revision = generation
        let request = Task { @MainActor in
            do {
                let response = try await read()
                try Task.checkCancellation()
                guard revision == self.generation else { throw CancellationError() }
                guard let catalog = Self.normalized(response) else { throw CatalogError.invalidResponse }
                if self.catalogs[provider] != catalog {
                    self.catalogs[provider] = catalog
                    self.persist()
                }
                self.validated.insert(provider)
                self.failures.removeValue(forKey: provider)
                self.requests.removeValue(forKey: provider)
                return catalog
            } catch {
                if revision == self.generation {
                    self.requests.removeValue(forKey: provider)
                    if !(error is CancellationError) {
                        self.failures[provider] = (.now, error)
                        // A failed launch check must not turn every navigation into a retry.
                        if self.catalogs[provider] != nil { self.validated.insert(provider) }
                    }
                }
                throw error
            }
        }
        requests[provider] = request
        return try await request.value
    }

    func remove() {
        generation += 1
        requests.values.forEach { $0.cancel() }
        requests.removeAll()
        validated.removeAll()
        failures.removeAll()
        if !catalogs.isEmpty { catalogs.removeAll() }
        if let key = storageKey { defaults.removeObject(forKey: key) }
        if let scope, Self.shared[scope] === self { Self.shared.removeValue(forKey: scope) }
    }

    private var storageKey: String? { scope.map { "naro.ios.model-catalogs.v1.\($0)" } }

    private func persist() {
        guard let key = storageKey, let data = try? JSONEncoder().encode(catalogs), data.count <= 2 * 1024 * 1024 else { return }
        defaults.set(data, forKey: key)
    }

    private static func normalized(_ response: JSON) -> JSON? {
        let catalog: JSON = response == .list(response.array) ? ["models": response] : response
        guard catalog["models"] == .list(catalog["models"].array) else { return nil }
        return catalog
    }

    private enum CatalogError: LocalizedError {
        case invalidResponse
        var errorDescription: String? { "无法读取模型列表" }
    }
}
