import Observation
import SwiftUI
import UIKit

@Observable
@MainActor
final class SessionSidebarPresentation {
    private(set) var isOpen = false
    private(set) var resetRevision = 0

    @ObservationIgnored fileprivate weak var controller: SessionSidebarController?
    @ObservationIgnored fileprivate var reduceMotion = false
    private let inventory: SessionInventory
    @ObservationIgnored private var dragStart: CGFloat?
    @ObservationIgnored private let feedbackGenerator = UIImpactFeedbackGenerator(style: .light)

    init(inventory: SessionInventory, open: Bool = false) {
        self.isOpen = open
        self.inventory = inventory
    }

    func handleDrag(_ drag: ConversationSidebarDrag, opening: Bool) {
        guard isOpen != opening, let controller, controller.panelWidth > 0 else { return }
        let width = controller.panelWidth
        switch drag {
        case .changed(let distance):
            if dragStart == nil {
                feedbackGenerator.prepare()
                inventory.deferSessionListUpdates(true)
                dragStart = controller.interruptAnimation()
            }
            guard let dragStart else { return }
            controller.applyProgress(dragStart + (opening ? distance : -distance) / width)
        case .ended(let distance, let velocity):
            guard dragStart != nil else { return }
            let traveled = min(width, max(0, distance))
            let momentum = min(width / 2, max(-width / 2, velocity * 0.18))
            // Measure commitment against the original gesture distance even on a full-width phone page.
            let gestureWidth = controller.usesFullPage ? min(width * 0.88, 336) : width
            let threshold = opening ? min(80, gestureWidth * 0.28) : gestureWidth / 2
            let minimumTravel: CGFloat = opening ? 36 : 24
            let completed = traveled >= minimumTravel && traveled + momentum >= threshold
            setOpen(completed ? opening : !opening, feedback: true, duration: 0.30)
        case .cancelled:
            setOpen(isOpen, duration: 0.30)
        }
    }

    func setOpen(_ open: Bool, feedback: Bool = false, duration: TimeInterval = 0.26) {
        let changed = open != isOpen
        guard changed || dragStart != nil else { return }
        dragStart = nil
        if feedback && changed { feedbackGenerator.impactOccurred() }
        if open && changed {
            UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
        }
        isOpen = open
        guard let controller else { return }
        controller.setInteractive(open)
        inventory.deferSessionListUpdates(true)
        controller.animate(to: open ? 1 : 0, duration: reduceMotion ? 0 : duration) { [weak self] in
            guard let self else { return }
            inventory.deferSessionListUpdates(false)
            if !open && !controller.usesFullPage { resetRevision += 1 }
        }
    }
}

struct SessionSidebarOverlay: UIViewControllerRepresentable {
    @Environment(\.naroLanguage) private var language
    @Environment(\.locale) private var locale
    @Environment(\.timeZone) private var timeZone
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    let sidebar: SessionSidebar

    private var content: SidebarContent {
        SidebarContent(sidebar: sidebar, language: language, locale: locale, timeZone: timeZone,
                       colorScheme: colorScheme, dynamicTypeSize: dynamicTypeSize)
    }

    func makeUIViewController(context: Context) -> SessionSidebarController {
        let controller = SessionSidebarController(content: content)
        sidebar.presentation.controller = controller
        sidebar.presentation.reduceMotion = reduceMotion
        return controller
    }

    func updateUIViewController(_ controller: SessionSidebarController, context: Context) {
        sidebar.presentation.reduceMotion = reduceMotion
        controller.update(content: content)
    }
}

fileprivate struct SidebarContent: View {
    let sidebar: SessionSidebar
    let language: NaroLanguage
    let locale: Locale
    let timeZone: TimeZone
    let colorScheme: ColorScheme
    let dynamicTypeSize: DynamicTypeSize

    var body: some View {
        sidebar
            .id(sidebar.presentation.resetRevision)
            .environment(\.naroLanguage, language)
            .environment(\.locale, locale)
            .environment(\.timeZone, timeZone)
            .environment(\.colorScheme, colorScheme)
            .environment(\.dynamicTypeSize, dynamicTypeSize)
    }

    func hasSameInputs(as other: Self) -> Bool {
        sidebar.inventory === other.sidebar.inventory && sidebar.presentation === other.sidebar.presentation &&
        sidebar.current == other.sidebar.current &&
        language == other.language && locale == other.locale && timeZone == other.timeZone &&
        colorScheme == other.colorScheme && dynamicTypeSize == other.dynamicTypeSize
    }
}

// UIKit keeps the sidebar laid out while closed and moves its layer without rebuilding the list.
final class SessionSidebarController: UIViewController {
    private let host: UIHostingController<SidebarContent>
    private let panel = UIView()
    private let scrim = UIView()
    private let shadowView = UIView()
    private let shadow = CAGradientLayer()
    private var animator: UIViewPropertyAnimator?
    private var progress: CGFloat
    private var laidOutBounds: CGRect?
    private var onClose: () -> Void
    private(set) var panelWidth: CGFloat = 0
    fileprivate var usesFullPage: Bool { traitCollection.userInterfaceIdiom == .phone }

    fileprivate init(content: SidebarContent) {
        host = UIHostingController(rootView: content)
        progress = content.sidebar.presentation.isOpen ? 1 : 0
        onClose = content.sidebar.onClose
        super.init(nibName: nil, bundle: nil)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError() }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .clear
        view.clipsToBounds = true
        scrim.isAccessibilityElement = false
        scrim.isHidden = usesFullPage
        scrim.addGestureRecognizer(UITapGestureRecognizer(target: self, action: #selector(close)))
        view.addSubview(scrim)
        view.addSubview(panel)
        shadowView.isUserInteractionEnabled = false
        shadowView.isHidden = usesFullPage
        panel.addSubview(shadowView)
        shadowView.layer.addSublayer(shadow)
        shadow.startPoint = CGPoint(x: 0, y: 0.5)
        shadow.endPoint = CGPoint(x: 1, y: 0.5)
        addChild(host)
        panel.addSubview(host.view)
        host.didMove(toParent: self)
        updateColors(host.rootView.colorScheme)
        applyProgress(progress)
        setInteractive(host.rootView.sidebar.presentation.isOpen)
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        guard laidOutBounds != view.bounds else { return }
        laidOutBounds = view.bounds
        let width = usesFullPage ? view.bounds.width : min(view.bounds.width * 0.88, 336)
        let resized = panelWidth != width
        panelWidth = width
        scrim.frame = view.bounds
        panel.bounds = CGRect(x: 0, y: 0, width: width, height: view.bounds.height)
        panel.center = CGPoint(x: width / 2, y: view.bounds.midY)
        host.view.frame = panel.bounds
        shadowView.frame = CGRect(x: width, y: 0, width: 34, height: panel.bounds.height)
        shadow.frame = shadowView.bounds
        if resized && animator == nil { applyProgress(progress) }
    }

    fileprivate func update(content: SidebarContent) {
        onClose = content.sidebar.onClose
        guard !content.hasSameInputs(as: host.rootView) else { return }
        if content.colorScheme != host.rootView.colorScheme { updateColors(content.colorScheme) }
        host.rootView = content
    }

    func applyProgress(_ value: CGFloat) {
        progress = min(1, max(0, value))
        // Drag samples only change the composited transform, without invalidating hosted layout.
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        panel.layer.setAffineTransform(panelTransform(at: progress))
        scrim.alpha = progress
        shadowView.alpha = progress
        CATransaction.commit()
    }

    func setInteractive(_ interactive: Bool) {
        view.isUserInteractionEnabled = interactive
        view.accessibilityElementsHidden = !interactive
        host.view.accessibilityElementsHidden = !interactive
    }

    func interruptAnimation() -> CGFloat {
        if let animator {
            let visible = panelWidth > 0
                ? panel.layer.presentation().map { 1 + $0.affineTransform().tx / panelWidth } ?? progress
                : progress
            animator.stopAnimation(true)
            self.animator = nil
            applyProgress(visible)
        }
        return progress
    }

    func animate(to destination: CGFloat, duration: TimeInterval, completion: @escaping () -> Void) {
        _ = interruptAnimation()
        guard duration > 0, progress != destination else {
            applyProgress(destination)
            completion()
            return
        }
        let animator = UIViewPropertyAnimator(duration: duration, curve: .easeOut) { [weak self] in
            guard let self else { return }
            panel.transform = panelTransform(at: destination)
            scrim.alpha = destination
            shadowView.alpha = destination
        }
        let identity = ObjectIdentifier(animator)
        animator.addCompletion { [weak self] position in
            guard let self, let animator = self.animator, ObjectIdentifier(animator) == identity else { return }
            self.animator = nil
            guard position == .end else { return }
            applyProgress(destination)
            completion()
        }
        self.animator = animator
        animator.startAnimation()
    }

    private func panelTransform(at progress: CGFloat) -> CGAffineTransform {
        CGAffineTransform(translationX: (progress - 1) * panelWidth, y: 0)
    }

    private func updateColors(_ colorScheme: ColorScheme) {
        let palette = NaroWorkspacePalette(colorScheme)
        host.view.backgroundColor = UIColor(palette.paper)
        scrim.backgroundColor = UIColor(palette.backdrop)
        shadow.colors = [UIColor.black.withAlphaComponent(colorScheme == .dark ? 0.24 : 0.08).cgColor, UIColor.clear.cgColor]
    }

    @objc private func close() { onClose() }
}
