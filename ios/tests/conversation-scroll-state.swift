import Foundation

@main
struct ConversationScrollStateTests {
    static func main() {
        var state = ConversationScrollState()
        precondition(state.followLatest && !state.userScrolling)
        state.beginInteraction(offset: 1_000)
        precondition(!state.followLatest && state.userScrolling, "Touch-down must pause follow before scrolling begins")
        // SwiftUI sends tracking then interacting. Do not reset the gesture origin.
        state.beginInteraction(offset: 995)
        state.endInteraction(offset: 990, distanceFromBottom: 10)
        precondition(!state.followLatest && !state.userScrolling,
                     "A small upward drag near the bottom must not resume following")

        state.beginInteraction(offset: 990)
        state.endInteraction(offset: 995, distanceFromBottom: 100)
        precondition(!state.followLatest, "Scrolling toward the bottom but not reaching it must stay paused")
        state.beginInteraction(offset: 995)
        state.endInteraction(offset: 1_100, distanceFromBottom: 0)
        precondition(state.followLatest, "Manually reaching latest may resume following")

        state.beginInteraction(offset: 1_100)
        precondition(state.userScrolling && !state.followLatest,
                     "Tracking, dragging and deceleration must all block queued follow requests")
        state.endInteraction(offset: 700, distanceFromBottom: 400)
        precondition(!state.followLatest)
        state.endInteraction(offset: 1_100, distanceFromBottom: 0)
        precondition(!state.followLatest, "A later programmatic idle or layout update must not resume follow")
        state.resume()
        precondition(state.followLatest)
        state.pause()
        state.beginInteraction(offset: 600)
        state.endInteraction(offset: 600, distanceFromBottom: 0)
        precondition(!state.followLatest, "Touching without scrolling at an estimated bottom must not resume follow")
        state.resume()
        state.beginInteraction(offset: 600)
        state.endInteraction(offset: 600, distanceFromBottom: 0)
        precondition(state.followLatest, "A stationary touch at the real bottom may preserve follow")
        print("Conversation scroll state tests passed: touch, inertia, upward drag, manual resume and programmatic idle")
    }
}
