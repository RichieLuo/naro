import Foundation

@main
struct ConversationStreamBufferTests {
    @MainActor
    static func main() async throws {
        let initial: JSON = ["id": "run", "status": "running", "replies": [["after": nil, "text": "Before "],
            ["after": "follow-up", "text": "Other reply"]], "follow_ups": [["id": "queued", "delivery": "pending"]]]
        let buffer = ConversationStreamBuffer(interval: .seconds(60))
        var published: [JSON] = []
        for fragment in ["```markdown\n", "中文🙂\n", "# Requirements\n", "```"] {
            buffer.append(["after": nil, "text": .text(fragment), "activity": "Writing"], to: initial) { published.append($0) }
        }
        precondition(published.isEmpty, "Text-only bursts must not publish once per fragment")
        buffer.flush()
        precondition(published.count == 1)
        let combined = published[0]
        precondition(combined["replies"].array[0]["text"].string == "Before ```markdown\n中文🙂\n# Requirements\n```")
        precondition(combined["replies"].array[0]["naro_streaming_text"].bool)
        precondition(combined["replies"].array[1] == initial["replies"].array[1], "Other replies must stay unchanged")
        precondition(combined["follow_ups"] == initial["follow_ups"])
        precondition(combined["activity"].string == "Writing")

        buffer.append(["after": "new", "text": "New🙂", "activity": "Replying"], to: combined) { published.append($0) }
        buffer.flush()
        precondition(published.last?["replies"].array.last?["text"].string == "New🙂")
        precondition(published.last?["replies"].array.last?["naro_streaming_text"].bool == true,
                     "New reply deltas must use streaming markup too")

        buffer.append(["after": nil, "text": "stale", "activity": "Old"], to: initial) { _ in
            preconditionFailure("A pending delta must not overwrite an authoritative snapshot or a cancelled watch")
        }
        buffer.discard()
        buffer.flush()
        precondition(published.count == 2)

        let timed = ConversationStreamBuffer(interval: .milliseconds(15))
        var delivered: JSON?
        timed.append(["after": nil, "text": "first", "activity": "Writing"], to: initial) { delivered = $0 }
        timed.append(["after": nil, "text": "second", "activity": "Writing"], to: initial) { delivered = $0 }
        for _ in 0..<100 where delivered == nil { try await Task.sleep(for: .milliseconds(5)) }
        precondition(delivered?["replies"].array[0]["text"].string == "Before firstsecond", "Timed updates must preserve order")

        let cancelled = ConversationStreamBuffer(interval: .milliseconds(5))
        cancelled.append(["after": nil, "text": "cancelled"], to: initial) { _ in
            preconditionFailure("Cancelled buffers must not publish late")
        }
        cancelled.discard()
        try await Task.sleep(for: .milliseconds(20))
        print("Conversation stream buffer tests passed: coalescing, Unicode, reply routing, flush and cancellation")
    }
}
