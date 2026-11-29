import CryptoKit
import ImageIO
import Observation
import UIKit

@MainActor
@Observable
final class ConversationImages {
    private let scope: String?
    private let decoded = NSCache<NSString, UIImage>()
    private(set) var canReadFiles = true
    private var fileAccessRevision = 0
    private var valid = true

    init(scope: String?) {
        self.scope = scope
        decoded.totalCostLimit = 48 * 1024 * 1024
        decoded.countLimit = 160
    }

    func cached(_ path: String, maxPixel: Int) -> UIImage? {
        guard valid, canReadFiles || !Self.isFilePreview(path) else { return nil }
        return decoded.object(forKey: key(path, maxPixel))
    }

    func image(_ path: String, maxPixel: Int, fetch: @escaping @Sendable () async throws -> Data) async throws -> UIImage {
        if let image = cached(path, maxPixel: maxPixel) { return image }
        guard valid else { throw CancellationError() }
        let filePreview = Self.isFilePreview(path)
        let revision = fileAccessRevision
        let data: Data
        if let scope, canReadFiles || !filePreview {
            data = try await ConversationImageBytes.shared.data(scope: scope, path: path, fetch: fetch)
        } else {
            data = try await fetch()
        }
        try Task.checkCancellation()
        guard let image = await Task.detached(priority: .userInitiated, operation: {
            ConversationImageDecode.image(data, maxPixel: maxPixel)
        }).value else { throw NaroProblem("图片无法预览。") }
        try Task.checkCancellation()
        guard valid, !filePreview || revision == fileAccessRevision else { throw CancellationError() }
        if (canReadFiles || !filePreview), let pixels = image.cgImage {
            decoded.setObject(image, forKey: key(path, maxPixel), cost: pixels.bytesPerRow * pixels.height)
        }
        return image
    }

    func setFileAccess(_ allowed: Bool) {
        guard canReadFiles != allowed else { return }
        fileAccessRevision += 1
        canReadFiles = allowed
        if !allowed {
            decoded.removeAllObjects()
            if let scope { Task { await ConversationImageBytes.shared.remove(scope: scope, filesOnly: true) } }
        }
    }

    func remove() {
        valid = false
        decoded.removeAllObjects()
        if let scope { Task { await ConversationImageBytes.shared.remove(scope: scope) } }
    }

    nonisolated static func isFilePreview(_ path: String) -> Bool {
        path.hasPrefix("/api/previews/") && !path.hasPrefix("/api/previews/inline-")
    }

    private func key(_ path: String, _ maxPixel: Int) -> NSString { "\(maxPixel):\(path)" as NSString }
}

private actor ConversationImageBytes {
    static let shared = ConversationImageBytes()

    private struct Key: Hashable {
        let scope: String
        let path: String
        var filePreview: Bool { ConversationImages.isFilePreview(path) }
        var filename: String {
            SHA256.hash(data: Data(path.utf8)).map { String(format: "%02x", $0) }.joined() + ".image"
        }
    }

    private struct Download {
        let id: UUID
        let task: Task<Data, Error>
    }

    private let directory = URL.cachesDirectory.appending(path: "NaroConversationImages-v1", directoryHint: .isDirectory)
    private let files = FileManager.default
    private var downloads: [Key: Download] = [:]
    private let maxEntryBytes = 12 * 1024 * 1024
    private let maxBytes = 96 * 1024 * 1024
    private let maxEntries = 160

    func data(scope: String, path: String, fetch: @escaping @Sendable () async throws -> Data) async throws -> Data {
        let key = Key(scope: scope, path: path)
        if let download = downloads[key] { return try await download.task.value }
        let url = file(for: key)
        if let size = try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize, size <= maxEntryBytes,
           let data = try? Data(contentsOf: url) {
            try? files.setAttributes([.modificationDate: Date.now], ofItemAtPath: url.path)
            return data
        }
        let id = UUID()
        // The thumbnail and preview share this request even if one of their views goes away.
        let task = Task {
            defer { if downloads[key]?.id == id { downloads.removeValue(forKey: key) } }
            let data = try await fetch()
            try Task.checkCancellation()
            if data.count <= maxEntryBytes,
               let source = CGImageSourceCreateWithData(data as CFData, nil),
               CGImageSourceGetStatus(source) == .statusComplete {
                store(data, at: url)
            }
            return data
        }
        downloads[key] = Download(id: id, task: task)
        return try await task.value
    }

    func remove(scope: String, filesOnly: Bool = false) {
        for (key, download) in downloads.filter({ $0.key.scope == scope && (!filesOnly || $0.key.filePreview) }) {
            download.task.cancel()
            downloads.removeValue(forKey: key)
        }
        let folder = directory.appending(path: scope, directoryHint: .isDirectory)
        try? files.removeItem(at: filesOnly ? folder.appending(path: "files", directoryHint: .isDirectory) : folder)
    }

    private func file(for key: Key) -> URL {
        directory.appending(path: key.scope, directoryHint: .isDirectory)
            .appending(path: key.filePreview ? "files" : "attachments", directoryHint: .isDirectory)
            .appending(path: key.filename)
    }

    private func store(_ data: Data, at url: URL) {
        do {
            try files.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
            try data.write(to: url, options: [.atomic, .completeFileProtection])
            trim()
        } catch {
            // A storage failure still leaves the downloaded image available to its current views.
        }
    }

    private func trim() {
        let keys: [URLResourceKey] = [.fileSizeKey, .contentModificationDateKey]
        guard let urls = files.enumerator(at: directory, includingPropertiesForKeys: keys) else { return }
        let entries = urls.compactMap { item -> (url: URL, bytes: Int, date: Date)? in
            guard let url = item as? URL, url.pathExtension == "image",
                  let values = try? url.resourceValues(forKeys: Set(keys)) else { return nil }
            return (url, values.fileSize ?? 0, values.contentModificationDate ?? .distantPast)
        }.sorted { $0.date > $1.date }
        var bytes = 0
        for (index, entry) in entries.enumerated() {
            bytes += entry.bytes
            if index >= maxEntries || bytes > maxBytes { try? files.removeItem(at: entry.url) }
        }
    }
}

enum ConversationImageDecode {
    static func image(_ data: Data, maxPixel: Int) -> UIImage? {
        guard let source = CGImageSourceCreateWithData(data as CFData, nil),
              let thumbnail = CGImageSourceCreateThumbnailAtIndex(source, 0, [
                kCGImageSourceCreateThumbnailFromImageAlways: true,
                kCGImageSourceCreateThumbnailWithTransform: true,
                kCGImageSourceThumbnailMaxPixelSize: maxPixel
              ] as CFDictionary) else { return nil }
        return UIImage(cgImage: thumbnail)
    }
}
