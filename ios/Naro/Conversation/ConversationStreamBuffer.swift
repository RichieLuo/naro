import Foundation

/// Coalesces text-only SSE updates without delaying approvals or terminal snapshots.
/// Only the latest unpublished state is retained, not every streamed prefix.
@MainActor
final class ConversationStreamBuffer {
    private var pending: JSON?
    private var publish: ((JSON) -> Void)?
    private var update: Task<Void, Never>?
    private let interval: Duration

    init(interval: Duration = .milliseconds(80)) {
        self.interval = interval
    }

    func append(_ delta: JSON, to snapshot: JSON?, publish: @escaping (JSON) -> Void) {
        guard var state = (pending ?? snapshot)?.object else { return }
        state["activity"] = delta["activity"]
        let text = delta["text"].string
        if !text.isEmpty {
            var replies = state["replies"]?.array ?? []
            if let index = replies.firstIndex(where: { $0["after"] == delta["after"] }) {
                var reply = replies[index].object
                reply["text"] = .text(replies[index]["text"].string + text)
                reply["naro_streaming_text"] = true
                replies[index] = .record(reply)
            } else {
                replies.append(["after": delta["after"], "text": .text(text), "naro_streaming_text": true])
            }
            state["replies"] = .list(replies)
        }
        pending = .record(state)
        self.publish = publish
        guard update == nil else { return }
        let interval = interval
        update = Task { [weak self] in
            do { try await Task.sleep(for: interval) }
            catch { return }
            guard !Task.isCancelled else { return }
            self?.flush()
        }
    }

    func flush() {
        let value = pending
        let deliver = publish
        discard()
        if let value { deliver?(value) }
    }

    /// A full snapshot is authoritative, including all text preceding it.
    func discard() {
        update?.cancel()
        update = nil
        pending = nil
        publish = nil
    }
}
