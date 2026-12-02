import Foundation

/// User intent, not layout estimates, owns automatic following. In particular,
/// shrinking lazy content or a bottom-sentinel update must never resume following.
struct ConversationScrollState {
    static let bottomTolerance: CGFloat = 26
    private(set) var followLatest = true
    private(set) var userScrolling = false
    private var startOffset: Double?
    private var followedBeforeInteraction = false

    mutating func beginInteraction(offset: Double) {
        guard !userScrolling else { return }
        followedBeforeInteraction = followLatest
        startOffset = offset
        userScrolling = true
        followLatest = false
    }

    mutating func endInteraction(offset: Double, distanceFromBottom: Double) {
        guard userScrolling else { return }
        let movement = offset - (startOffset ?? offset)
        // Reaching the bottom manually may resume following. A layout update,
        // programmatic scroll or an upward gesture near the bottom may not.
        let towardLatest = movement > 1 || (followedBeforeInteraction && abs(movement) <= 1)
        followLatest = towardLatest && distanceFromBottom.isFinite && distanceFromBottom <= Self.bottomTolerance
        userScrolling = false
        startOffset = nil
    }

    mutating func pause() {
        followLatest = false
        followedBeforeInteraction = false
    }

    mutating func resume() {
        followLatest = true
    }
}
