import SwiftUI
import UIKit
import UIKit.UIGestureRecognizerSubclass

enum ConversationSidebarDrag {
    case changed(distance: CGFloat)
    case ended(distance: CGFloat, velocity: CGFloat)
    case cancelled

    var completesTeamPaneSwitch: Bool {
        guard case .ended(let distance, let velocity) = self else { return false }
        return distance >= 72 || (distance >= 28 && velocity >= 550)
    }
}

final class ConversationSwipeTapGuard {
    private var dragging = false
    private var suppressUntil = ContinuousClock.Instant.now

    var canActivate: Bool { !dragging && .now >= suppressUntil }

    func begin() {
        dragging = false
        suppressUntil = .now
    }

    func handle(_ event: ConversationSidebarDrag) {
        switch event {
        case .changed:
            dragging = true
        case .ended, .cancelled:
            dragging = false
            // SwiftUI can deliver a button or link action after UIKit finishes the drag.
            suppressUntil = .now.advanced(by: .milliseconds(250))
        }
    }
}

extension EnvironmentValues {
    @Entry var conversationSwipeTapGuard: ConversationSwipeTapGuard? = nil
}

struct ConversationSidebarSwipe: UIViewRepresentable {
    enum Direction {
        case right, left

        func distance(_ displacement: CGFloat) -> CGFloat {
            self == .right ? displacement : -displacement
        }
    }

    enum Target {
        case scrollView, container
    }

    let enabled: Bool
    let direction: Direction
    let target: Target
    let cancelsTouchesInScrollView: Bool
    let yieldsToLeftEdgePan: Bool
    let onTouchBegan: (() -> Void)?
    let onDrag: (ConversationSidebarDrag) -> Void

    init(enabled: Bool, direction: Direction = .right, target: Target = .scrollView,
         cancelsTouchesInScrollView: Bool = false,
         yieldsToLeftEdgePan: Bool = false,
         onTouchBegan: (() -> Void)? = nil,
         onDrag: @escaping (ConversationSidebarDrag) -> Void) {
        self.enabled = enabled
        self.direction = direction
        self.target = target
        self.cancelsTouchesInScrollView = cancelsTouchesInScrollView
        self.yieldsToLeftEdgePan = yieldsToLeftEdgePan
        self.onTouchBegan = onTouchBegan
        self.onDrag = onDrag
    }

    func makeUIView(context: Context) -> Attachment {
        let view = Attachment()
        view.isUserInteractionEnabled = false
        return view
    }

    func updateUIView(_ view: Attachment, context: Context) {
        view.target = target
        view.recognizer.direction = direction
        view.recognizer.container = target == .container ? view : nil
        view.recognizer.cancelsTouchesInView = target == .container || cancelsTouchesInScrollView
        view.recognizer.yieldsToLeftEdgePan = yieldsToLeftEdgePan
        view.recognizer.onTouchBegan = onTouchBegan
        view.recognizer.onDrag = onDrag
        if view.recognizer.isEnabled != enabled {
            view.recognizer.isEnabled = enabled
        }
        view.updateAttachment()
    }

    static func dismantleUIView(_ view: Attachment, coordinator: ()) {
        view.recognizer.view?.removeGestureRecognizer(view.recognizer)
    }

    // A transcript marker observes its scroll view, including its empty space.
    // A container marker observes only touches inside its bounds in the window.
    final class Attachment: UIView {
        fileprivate let recognizer = SidebarSwipeRecognizer()
        fileprivate var target: Target = .scrollView

        override func didMoveToSuperview() {
            super.didMoveToSuperview()
            updateAttachment()
        }

        override func didMoveToWindow() {
            super.didMoveToWindow()
            updateAttachment()
        }

        fileprivate func updateAttachment() {
            let ancestor = target == .container ? window : enclosingScrollView
            if let scroll = ancestor as? UIScrollView, scroll.delaysContentTouches {
                scroll.delaysContentTouches = false
            }
            guard recognizer.view !== ancestor else { return }
            recognizer.view?.removeGestureRecognizer(recognizer)
            ancestor?.addGestureRecognizer(recognizer)
        }

        private var enclosingScrollView: UIView? {
            var ancestor = window == nil ? nil : superview
            while let candidate = ancestor, !(candidate is UIScrollView) {
                ancestor = candidate.superview
            }
            return ancestor
        }
    }
}

private final class SidebarSwipeRecognizer: UIGestureRecognizer {
    var direction: ConversationSidebarSwipe.Direction = .right
    weak var container: UIView?
    var yieldsToLeftEdgePan = false
    var onTouchBegan: (() -> Void)?
    var onDrag: ((ConversationSidebarDrag) -> Void)?
    private weak var tracking: UITouch?
    private var origin: CGPoint = .zero
    private var dragging = false
    private var samples: [Sample] = []
    private let horizontalRatio: CGFloat = 1.5

    private struct Sample {
        let x: CGFloat
        let time: TimeInterval
    }

    init() {
        super.init(target: nil, action: nil)
        cancelsTouchesInView = false
        delaysTouchesBegan = false
        delaysTouchesEnded = false
    }

    override func shouldRequireFailure(of otherGestureRecognizer: UIGestureRecognizer) -> Bool {
        if yieldsToLeftEdgePan,
           let edgePan = otherGestureRecognizer as? UIScreenEdgePanGestureRecognizer,
           edgePan.edges.contains(.left) {
            return true
        }
        return super.shouldRequireFailure(of: otherGestureRecognizer)
    }

    override func canPrevent(_ preventedGestureRecognizer: UIGestureRecognizer) -> Bool {
        guard cancelsTouchesInView else { return false }
        if let scroll = preventedGestureRecognizer.view as? UIScrollView,
           preventedGestureRecognizer === scroll.panGestureRecognizer {
            return false
        }
        return super.canPrevent(preventedGestureRecognizer)
    }

    override func canBePrevented(by preventingGestureRecognizer: UIGestureRecognizer) -> Bool {
        if let owner = preventingGestureRecognizer.view, isControlHierarchy(owner) {
            return true
        }
        // Keep text selection available until a transcript or chart drag starts.
        return preventingGestureRecognizer is UILongPressGestureRecognizer && (isDismissingSidebar || !dragging)
    }

    private func isControlHierarchy(_ view: UIView) -> Bool {
        var current: UIView? = view
        while let node = current, node !== self.view {
            if node is UIControl { return true }
            current = node.superview
        }
        return false
    }

    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent) {
        guard tracking == nil, touches.count == 1, let touch = touches.first, touch.type == .direct,
              !hasOtherActiveTouches(in: event, besides: touch), accepts(touch),
              !textSelectionOwns(touch) else {
            failDrag()
            return
        }
        tracking = touch
        origin = touch.location(in: nil)
        recordPosition(origin.x, at: touch.timestamp)
        onTouchBegan?()
    }

    override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent) {
        guard state == .possible || isRecognizing, let tracking, touches.contains(tracking) else { return }
        let point = tracking.location(in: nil)
        let dx = direction.distance(point.x - origin.x)
        let dy = abs(point.y - origin.y)
        let isHorizontal = dx >= horizontalRatio * dy
        // Once a pane drag claims the touch, keep suppressing taps until release.
        let claimedScrollTouch = isRecognizing && container == nil
        let followsDirection = dx > -12 && (dy < 12 || (isDismissingSidebar ? dy < dx : isHorizontal))
        guard !hasOtherActiveTouches(in: event, besides: tracking), claimedScrollTouch || followsDirection else {
            failDrag()
            return
        }
        recordPosition(point.x, at: tracking.timestamp)
        let minimumDistance: CGFloat = isDismissingSidebar ? 12 : 16
        guard dragging || (dx >= minimumDistance && isHorizontal) else { return }
        if !isDismissingSidebar, !dragging, textSelectionOwns(tracking) ||
            view?.window.map({ hasSelectionHandle(near: origin, in: $0) }) == true {
            failDrag()
            return
        }
        let wasDragging = dragging
        dragging = true
        if cancelsTouchesInView {
            // Begin immediately to cancel pending taps, even if the drag falls short on release.
            state = wasDragging ? .changed : .began
        }
        onDrag?(.changed(distance: max(0, dx)))
    }

    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent) {
        guard state == .possible || isRecognizing, let tracking, touches.contains(tracking) else { return }
        let point = tracking.location(in: nil)
        let dx = direction.distance(point.x - origin.x)
        let dy = abs(point.y - origin.y)
        guard dragging, !hasOtherActiveTouches(in: event, besides: tracking), dx > 0,
              dx >= horizontalRatio * dy else {
            failDrag()
            return
        }
        let velocity = direction.distance(velocity(endingAt: point.x, time: tracking.timestamp))
        dragging = false
        state = .recognized
        onDrag?(.ended(distance: dx, velocity: velocity))
    }

    override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent) {
        failDrag()
    }

    override func reset() {
        super.reset()
        cancelDrag()
        tracking = nil
        samples.removeAll(keepingCapacity: true)
    }

    private var isRecognizing: Bool { state == .began || state == .changed }
    private var isDismissingSidebar: Bool { direction == .left && container != nil }

    private func failDrag() {
        cancelDrag()
        state = isRecognizing ? .cancelled : .failed
    }

    private func cancelDrag() {
        guard dragging else { return }
        dragging = false
        onDrag?(.cancelled)
    }

    private func hasOtherActiveTouches(in event: UIEvent, besides touch: UITouch) -> Bool {
        event.allTouches?.contains { $0 !== touch && $0.phase != .ended && $0.phase != .cancelled } ?? false
    }

    private func recordPosition(_ x: CGFloat, at time: TimeInterval) {
        // Keep one sample before the window for events arriving at low frame rates.
        samples.append(Sample(x: x, time: time))
        let cutoff = time - 0.12
        if let first = samples.lastIndex(where: { $0.time <= cutoff }), first > 0 {
            samples.removeFirst(first)
        }
    }

    private func velocity(endingAt x: CGFloat, time: TimeInterval) -> CGFloat {
        guard let latest = samples.last, time - latest.time <= 0.08 else { return 0 }
        let earliest = samples.first {
            (0.008...0.15).contains(time - $0.time)
        }
        guard let earliest else { return 0 }
        return (x - earliest.x) / CGFloat(time - earliest.time)
    }

    private func accepts(_ touch: UITouch) -> Bool {
        guard let touchedView = touch.view else { return false }
        if let container {
            guard touchedView.window === container.window,
                  container.bounds.contains(touch.location(in: container)),
                  presentationRoot(of: touchedView) === presentationRoot(of: container) else { return false }
        }
        var ancestor: UIView? = touchedView
        while let target = ancestor, target !== view {
            if isEditingControl(target) { return false }
            if let scroll = target as? UIScrollView,
               scroll.alwaysBounceHorizontal || scroll.contentSize.width > scroll.bounds.width + 1 {
                return false
            }
            ancestor = target.superview
        }
        return ancestor != nil
    }

    private func isEditingControl(_ view: UIView) -> Bool {
        if view is UIControl || view is any UITextSelectionHandleView { return true }
        let name = NSStringFromClass(type(of: view))
        if name.contains("Segmented") || name.contains("Slider") { return true }
        guard let input = view as? UITextInput else { return false }
        if isDismissingSidebar || input.selectedTextRange?.isEmpty == false { return true }
        if let textView = view as? UITextView { return textView.isEditable }
        return view.isFirstResponder
    }

    private func textSelectionOwns(_ touch: UITouch) -> Bool {
        guard !isDismissingSidebar else { return false }
        // SwiftUI and UIKit can route a handle's touch through another view in the text interaction.
        var candidates = touch.gestureRecognizers?.compactMap(\.view) ?? []
        if let touchedView = touch.view { candidates.append(touchedView) }
        var visited = Set<ObjectIdentifier>()
        for candidate in candidates {
            var ancestor: UIView? = candidate
            while let view = ancestor, visited.insert(ObjectIdentifier(view)).inserted {
                if view is any UITextSelectionHandleView { return true }
                if let input = view as? any UITextInput, input.selectedTextRange?.isEmpty == false { return true }
                for interaction in view.interactions {
                    if let selection = interaction as? UITextSelectionDisplayInteraction,
                       selection.isActivated,
                       selection.handleViews.contains(where: { handle in
                           !handle.isHidden && handle.window != nil &&
                           handle.bounds.insetBy(dx: -12, dy: -12).contains(touch.location(in: handle))
                       }) { return true }
                    if let text = interaction as? UITextInteraction,
                       text.textInput?.selectedTextRange?.isEmpty == false { return true }
                }
                ancestor = view.superview
            }
        }
        return false
    }

    private func hasSelectionHandle(near point: CGPoint, in view: UIView) -> Bool {
        // A visible handle can be a sibling of the view UIKit returned for this touch.
        guard !view.isHidden, view.alpha > 0.01,
              view.bounds.insetBy(dx: -12, dy: -12).contains(view.convert(point, from: nil)) else { return false }
        if view is any UITextSelectionHandleView { return true }
        return view.subviews.contains { hasSelectionHandle(near: point, in: $0) }
    }

    private func presentationRoot(of view: UIView) -> UIViewController? {
        var responder = view.next
        while let candidate = responder, !(candidate is UIViewController) {
            responder = candidate.next
        }
        var controller = responder as? UIViewController
        while let parent = controller?.parent {
            controller = parent
        }
        return controller
    }
}
