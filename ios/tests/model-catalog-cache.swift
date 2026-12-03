import Foundation
import Observation

@MainActor
private final class ReadGate {
    var calls = 0
    var continuation: CheckedContinuation<JSON, Error>?

    func read() async throws -> JSON {
        calls += 1
        return try await withCheckedThrowingContinuation { continuation = $0 }
    }
}

@main
struct ModelCatalogCacheTests {
    @MainActor
    static func main() async throws {
        let suite = "naro-model-cache-tests-" + UUID().uuidString
        let defaults = UserDefaults(suiteName: suite)!
        defer { defaults.removePersistentDomain(forName: suite) }
        let first: JSON = ["models": [["id": "first", "label": "First"]], "default_model": "first"]
        let second: JSON = ["models": [["id": "second", "label": "Second"]], "default_model": "second"]
        let cache = ModelCatalogCache(scope: "device-pairing", defaults: defaults)
        var calls = 0
        let initial = try await cache.load("codex") { calls += 1; return first }
        precondition(initial == first && cache.catalogs["codex"] == first)
        let reused = try await cache.load("codex") { calls += 1; return second }
        precondition(reused == first && calls == 1, "Opening another conversation must not fetch again")
        _ = try await cache.load("claude") {
            ["models": [["id": "first", "label": "Claude First"], ["id": "blank", "label": " "]]]
        }
        precondition(cache.displayLabel(for: "first", provider: "codex") == "First")
        precondition(cache.displayLabel(for: "first", provider: "claude") == "Claude First")
        precondition(cache.displayLabel(for: "first", provider: "antigravity") == "first")
        precondition(cache.displayLabel(for: "unlisted", provider: "codex") == "unlisted")
        precondition(cache.displayLabel(for: "blank", provider: "claude") == "blank")

        let cold = ModelCatalogCache(scope: nil, defaults: defaults)
        precondition(cold.displayLabel(for: "claude-opus-5-5", provider: "claude") == "Opus 5.5")
        precondition(cold.displayLabel(for: "claude-sonnet-4-6", provider: "claude") == "Sonnet 4.6")
        precondition(cold.displayLabel(for: "claude-haiku-4-5-20251001", provider: "claude") == "Haiku 4.5")
        precondition(cold.displayLabel(for: "claude-opus-4-20250514", provider: "claude") == "Opus 4")
        for id in ["company/claude-opus-5-5", "claude-opus-5-5-custom", "my-model", "Opus 5.5", "opus", "default"] {
            precondition(cold.displayLabel(for: id, provider: "claude") == id, "Never guess custom models or aliases")
        }
        precondition(cold.displayLabel(for: "claude-opus-5-5", provider: "codex") == "claude-opus-5-5")
        _ = try await cold.load("claude") {
            ["models": [
                ["id": "claude-opus-5-5", "label": "claude-opus-5-5"],
                ["id": "claude-sonnet-4-6", "label": " "],
                ["id": "claude-haiku-4-5", "label": "  Custom Haiku deployment  "],
                ["id": "company/claude-opus-5-5", "label": "Company Opus"],
                ["id": "raw-only-custom", "label": "raw-only-custom"]
            ]]
        }
        precondition(cold.displayLabel(for: "claude-opus-5-5", provider: "claude") == "Opus 5.5")
        precondition(cold.displayLabel(for: "claude-sonnet-4-6", provider: "claude") == "Sonnet 4.6")
        precondition(cold.displayLabel(for: "claude-haiku-4-5", provider: "claude") == "Custom Haiku deployment")
        precondition(cold.displayLabel(for: "company/claude-opus-5-5", provider: "claude") == "Company Opus")
        precondition(cold.displayLabel(for: "raw-only-custom", provider: "claude") == "raw-only-custom")

        let nextLaunch = ModelCatalogCache(scope: "device-pairing", defaults: defaults)
        precondition(nextLaunch.catalogs["codex"] == first, "Restore before any network request")
        let gate = ReadGate()
        let refresh = Task { try await nextLaunch.load("codex") { try await gate.read() } }
        while gate.continuation == nil { await Task.yield() }
        let joined = Task { try await nextLaunch.load("codex", refresh: true) { preconditionFailure("Duplicate request") } }
        for _ in 0..<10 { await Task.yield() }
        precondition(nextLaunch.catalogs["codex"] == first, "Keep old catalog during background refresh")
        gate.continuation!.resume(returning: second)
        let refreshed = try await refresh.value
        let joinedValue = try await joined.value
        precondition(refreshed == second && joinedValue == second && gate.calls == 1)

        let changed = ChangeFlag()
        withObservationTracking {
            _ = nextLaunch.catalogs
        } onChange: {
            changed.set()
        }
        _ = try await nextLaunch.load("codex", refresh: true) { second }
        precondition(!changed.value, "Identical refresh must not trigger observation")

        do {
            _ = try await nextLaunch.load("codex", refresh: true) { throw TestError.offline }
            preconditionFailure("Expected refresh error")
        } catch TestError.offline {}
        precondition(nextLaunch.catalogs["codex"] == second, "Failed refresh keeps last good catalog")
        let offlineLaunch = ModelCatalogCache(scope: "device-pairing", defaults: defaults)
        do {
            _ = try await offlineLaunch.load("codex") { throw TestError.offline }
            preconditionFailure("Expected launch check error")
        } catch TestError.offline {}
        let offlineReuse = try await offlineLaunch.load("codex") { preconditionFailure("Warm failures must not retry on navigation") }
        precondition(offlineReuse == second)

        let otherDevice = ModelCatalogCache(scope: "other-pairing", defaults: defaults)
        precondition(otherDevice.catalogs.isEmpty, "Never reuse another pairing's models")
        var failedCalls = 0
        for _ in 0..<2 {
            do {
                _ = try await otherDevice.load("claude") { failedCalls += 1; throw TestError.offline }
                preconditionFailure("Expected cold error")
            } catch TestError.offline {}
        }
        precondition(failedCalls == 1, "Cold failures must back off")
        let empty = try await otherDevice.load("claude", refresh: true) { .list([]) }
        precondition(empty == ["models": []], "Legacy empty lists must normalize correctly")

        let invalidated = ModelCatalogCache(scope: "invalidated", defaults: defaults)
        let late = ReadGate()
        let pending = Task { try await invalidated.load("codex") { try await late.read() } }
        while late.continuation == nil { await Task.yield() }
        invalidated.remove()
        late.continuation!.resume(returning: first)
        do {
            _ = try await pending.value
            preconditionFailure("Invalidated request must not complete successfully")
        } catch is CancellationError {}
        precondition(invalidated.catalogs.isEmpty)
        precondition(ModelCatalogCache(scope: "invalidated", defaults: defaults).catalogs.isEmpty)

        nextLaunch.remove()
        precondition(ModelCatalogCache(scope: "device-pairing", defaults: defaults).catalogs.isEmpty,
                     "Unpairing must erase persisted models")
        print("Model catalog cache tests passed")
    }

    private enum TestError: Error { case offline }
}

private final class ChangeFlag: @unchecked Sendable {
    private let lock = NSLock()
    private var changed = false
    var value: Bool { lock.lock(); defer { lock.unlock() }; return changed }
    func set() { lock.lock(); defer { lock.unlock() }; changed = true }
}
