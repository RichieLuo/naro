import CryptoKit
import Foundation

actor ConversationHistoryCache {
    static let shared = ConversationHistoryCache()

    struct Key: Hashable, Sendable {
        let scope: String
        let provider: String
        let sessionID: String

        fileprivate var filename: String {
            ConversationHistoryCache.digest(provider + "\0" + sessionID) + ".json"
        }
    }

    enum Update: Sendable {
        case unchanged
        case replace(JSON)
        case remove
    }

    private let directory = URL.cachesDirectory.appending(path: "NaroConversationHistory-v1", directoryHint: .isDirectory)
    private let fileManager = FileManager.default
    private let maxEntryBytes = 24 * 1024 * 1024
    private let maxBytes = 96 * 1024 * 1024
    private let maxEntries = 64
    private var requests: [Key: UUID] = [:]

    nonisolated static func scope(address: URL, pairing: String) -> String {
        digest(address.absoluteString + "\0" + pairing)
    }

    private nonisolated static func digest(_ value: String) -> String {
        SHA256.hash(data: Data(value.utf8)).map { String(format: "%02x", $0) }.joined()
    }

    func read(_ key: Key) -> JSON? {
        let url = file(for: key)
        guard let size = try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize, size <= maxEntryBytes,
              let data = try? Data(contentsOf: url), let report = try? JSONDecoder().decode(JSON.self, from: data) else {
            return nil
        }
        touch(url)
        return report
    }

    func begin(_ key: Key) -> UUID {
        let request = UUID()
        requests[key] = request
        return request
    }

    func finish(_ key: Key, request: UUID, update: Update) {
        guard requests[key] == request else { return }
        requests.removeValue(forKey: key)
        let url = file(for: key)
        switch update {
        case .unchanged:
            break
        case .remove:
            try? fileManager.removeItem(at: url)
        case .replace(let report):
            let encoder = JSONEncoder()
            encoder.outputFormatting = .withoutEscapingSlashes
            guard let data = try? encoder.encode(report) else { return }
            guard data.count <= maxEntryBytes else {
                try? fileManager.removeItem(at: url)
                return
            }
            do {
                try fileManager.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
                try data.write(to: url, options: [.atomic, .completeFileProtection])
                trim()
            } catch {
                // Disk access is optional. The current conversation still has the response.
            }
        }
    }

    func remove(scope: String) {
        requests = requests.filter { $0.key.scope != scope }
        try? fileManager.removeItem(at: directory.appending(path: scope, directoryHint: .isDirectory))
    }

    private func file(for key: Key) -> URL {
        directory.appending(path: key.scope, directoryHint: .isDirectory).appending(path: key.filename)
    }

    private func touch(_ url: URL) {
        try? fileManager.setAttributes([.modificationDate: Date.now], ofItemAtPath: url.path)
    }

    private func trim() {
        let properties: Set<URLResourceKey> = [.fileSizeKey, .contentModificationDateKey, .isRegularFileKey]
        guard let files = fileManager.enumerator(at: directory, includingPropertiesForKeys: Array(properties)) else { return }
        let entries = files.compactMap { item -> (url: URL, bytes: Int, date: Date)? in
            guard let url = item as? URL, url.pathExtension == "json",
                  let values = try? url.resourceValues(forKeys: properties), values.isRegularFile == true else { return nil }
            return (url, values.fileSize ?? 0, values.contentModificationDate ?? .distantPast)
        }.sorted { $0.date > $1.date }
        var bytes = 0
        for (index, entry) in entries.enumerated() {
            bytes += entry.bytes
            if index >= maxEntries || bytes > maxBytes { try? fileManager.removeItem(at: entry.url) }
        }
    }
}
