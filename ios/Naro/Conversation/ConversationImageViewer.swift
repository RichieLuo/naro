import SwiftUI
import UIKit

struct ConversationGallery: Identifiable {
    let id = UUID()
    let images: [ConversationImageReference]
    let selected: Int
}

struct ConversationImageViewer: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.dismiss) private var dismiss
    let client: NaroClient
    let references: [ConversationImageReference]
    @State private var index: Int
    @State private var image: UIImage?

    init(client: NaroClient, references: [ConversationImageReference], initialIndex: Int) {
        self.client = client
        self.references = references
        _index = State(initialValue: initialIndex)
    }

    var body: some View {
        NavigationStack {
            if references.indices.contains(index) {
                imageViewer
            }
        }
    }

    private var imageViewer: some View {
        let canReadFiles = client.conversationImages.canReadFiles
        let workspaceFile = references[index].isWorkspaceFile
        return ConversationImagePager(
            client: client, references: references, initialIndex: index, language: language,
            canReadFiles: canReadFiles,
            didShow: { index, image in
                self.index = index
                self.image = image
            },
            dismiss: { dismiss() }
        )
        .background(Color.black.ignoresSafeArea())
        .overlay(alignment: .bottom) {
            if references.count > 1 {
                Text("\(index + 1) / \(references.count)")
                    .font(.footnote.monospacedDigit().weight(.medium))
                    .foregroundStyle(.white)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 6)
                    .background(.black.opacity(0.7), in: Capsule())
                    .padding(.bottom, 6)
                    .accessibilityIdentifier("conversation.imagePosition")
                    .allowsHitTesting(false)
            }
        }
        .navigationTitle(references[index].name)
        .navigationBarTitleDisplayMode(.inline)
        .toolbarBackground(.black, for: .navigationBar)
        .toolbarBackground(.visible, for: .navigationBar)
        .toolbarColorScheme(.dark, for: .navigationBar)
        .tint(.white)
        .toolbar {
            ToolbarItem(placement: .cancellationAction) {
                Button { dismiss() } label: { Image(systemName: "xmark") }
                    .accessibilityLabel(language("关闭"))
            }
            if let image, canReadFiles || !workspaceFile {
                ToolbarItem(placement: .primaryAction) {
                    ShareLink(item: Image(uiImage: image), preview: SharePreview(references[index].name, image: Image(uiImage: image)))
                }
            }
        }
    }
}

private extension ConversationImageReference {
    var isWorkspaceFile: Bool { path.map(ConversationImages.isFilePreview) == true }
}

private struct ConversationImagePager: UIViewControllerRepresentable {
    let client: NaroClient
    let references: [ConversationImageReference]
    let initialIndex: Int
    let language: NaroLanguage
    let canReadFiles: Bool
    let didShow: (Int, UIImage?) -> Void
    let dismiss: () -> Void

    func makeUIViewController(context: Context) -> ImagePagerController {
        ImagePagerController(
            client: client, references: references, index: initialIndex, language: language, canReadFiles: canReadFiles
        )
    }

    func updateUIViewController(_ controller: ImagePagerController, context: Context) {
        controller.didShow = didShow
        controller.dismissViewer = dismiss
        controller.updateFileAccess(canReadFiles)
    }
}

private final class ImagePagerController: UIViewController, UIScrollViewDelegate, UIGestureRecognizerDelegate {
    private let client: NaroClient
    private let references: [ConversationImageReference]
    private let language: NaroLanguage
    private let pager = PagingImageScrollView()
    private var pages: [Int: ZoomingImagePage] = [:]
    private var index: Int
    private var pageSize = CGSize.zero
    private var canReadFiles: Bool
    var didShow: ((Int, UIImage?) -> Void)?
    var dismissViewer: (() -> Void)?

    init(client: NaroClient, references: [ConversationImageReference], index: Int, language: NaroLanguage, canReadFiles: Bool) {
        self.client = client
        self.references = references
        self.index = index
        self.language = language
        self.canReadFiles = canReadFiles
        super.init(nibName: nil, bundle: nil)
    }

    required init?(coder: NSCoder) { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .black
        pager.frame = view.bounds
        pager.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        pager.isPagingEnabled = true
        pager.showsHorizontalScrollIndicator = false
        pager.showsVerticalScrollIndicator = false
        pager.contentInsetAdjustmentBehavior = .never
        pager.bounces = references.count > 1
        pager.panGestureRecognizer.maximumNumberOfTouches = 1
        pager.accessibilityIdentifier = "conversation.imagePager"
        pager.delegate = self
        pager.accessiblePage = { [weak self] direction in self?.movePage(by: direction) ?? false }
        view.addSubview(pager)

        let pull = UIPanGestureRecognizer(target: self, action: #selector(pullDown(_:)))
        pull.maximumNumberOfTouches = 1
        pull.delegate = self
        view.addGestureRecognizer(pull)
        pager.panGestureRecognizer.require(toFail: pull)
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        guard pageSize != pager.bounds.size, pager.bounds.width > 0, pager.bounds.height > 0 else { return }
        pageSize = pager.bounds.size
        pager.contentSize = CGSize(width: pageSize.width * CGFloat(references.count), height: pageSize.height)
        configurePages()
        pager.setContentOffset(CGPoint(x: CGFloat(index) * pageSize.width, y: 0), animated: false)
    }

    private func configurePages() {
        let visible = max(0, index - 1)...min(references.count - 1, index + 1)
        for key in pages.keys where !visible.contains(key) {
            pages.removeValue(forKey: key)?.removeFromSuperview()
        }
        for key in visible {
            let page = pages[key] ?? addPage(at: key)
            page.frame = CGRect(origin: CGPoint(x: CGFloat(key) * pageSize.width, y: 0), size: pageSize)
            page.accessibilityElementsHidden = key != index
        }
        pages[index]?.load()
        for key in visible where key != index { pages[key]?.load() }
    }

    private func addPage(at index: Int) -> ZoomingImagePage {
        let reference = references[index]
        let blocked = !canReadFiles && reference.isWorkspaceFile
        let page = ZoomingImagePage(client: client, reference: reference, language: language, blocked: blocked)
        page.imageChanged = { [weak self] in
            guard let self, index == self.index else { return }
            publishPage()
        }
        page.zoomChanged = { [weak self] zoomed in
            guard let self, index == self.index else { return }
            pager.atBaseZoom = !zoomed
        }
        pages[index] = page
        pager.addSubview(page)
        return page
    }

    func updateFileAccess(_ allowed: Bool) {
        guard canReadFiles != allowed else { return }
        canReadFiles = allowed
        guard pageSize != .zero else { return }
        for key in pages.keys where references[key].isWorkspaceFile {
            pages.removeValue(forKey: key)?.removeFromSuperview()
        }
        configurePages()
        pager.atBaseZoom = pages[index]?.zoomed != true
        publishPage()
    }

    func scrollViewDidEndDecelerating(_ scrollView: UIScrollView) { settlePage() }
    func scrollViewDidEndScrollingAnimation(_ scrollView: UIScrollView) { settlePage() }
    func scrollViewDidEndDragging(_ scrollView: UIScrollView, willDecelerate decelerate: Bool) {
        if !decelerate { settlePage() }
    }

    private func settlePage() {
        guard pageSize.width > 0 else { return }
        let next = Int((pager.contentOffset.x / pageSize.width).rounded())
        guard references.indices.contains(next), next != index else { return }
        index = next
        configurePages()
        pager.atBaseZoom = pages[index]?.zoomed != true
        publishPage()
    }

    private func publishPage() {
        Task { @MainActor [weak self] in
            guard let self else { return }
            didShow?(index, pages[index]?.image)
        }
    }

    private func movePage(by direction: Int) -> Bool {
        let next = index + direction
        guard pager.atBaseZoom, references.indices.contains(next) else { return false }
        pager.setContentOffset(CGPoint(x: CGFloat(next) * pageSize.width, y: 0), animated: false)
        settlePage()
        UIAccessibility.post(notification: .pageScrolled, argument: references[index].name)
        return true
    }

    func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
        guard pager.atBaseZoom, !pager.isDecelerating, let pan = gestureRecognizer as? UIPanGestureRecognizer else { return false }
        let velocity = pan.velocity(in: view)
        return velocity.y > abs(velocity.x)
    }

    @objc private func pullDown(_ gesture: UIPanGestureRecognizer) {
        let distance = max(0, gesture.translation(in: view).y)
        switch gesture.state {
        case .changed:
            pager.transform = CGAffineTransform(translationX: 0, y: distance)
        case .ended where distance > 110 || (distance > 30 && gesture.velocity(in: view).y > 750):
            dismissViewer?()
        case .ended, .cancelled, .failed:
            UIView.animate(withDuration: UIAccessibility.isReduceMotionEnabled ? 0 : 0.23) {
                self.pager.transform = .identity
            }
        default:
            break
        }
    }
}

private final class PagingImageScrollView: UIScrollView {
    var atBaseZoom = true
    var accessiblePage: ((Int) -> Bool)?

    override func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
        if gestureRecognizer === panGestureRecognizer {
            let velocity = panGestureRecognizer.velocity(in: self)
            guard atBaseZoom, abs(velocity.x) > abs(velocity.y) else { return false }
        }
        return super.gestureRecognizerShouldBegin(gestureRecognizer)
    }

    override func accessibilityScroll(_ direction: UIAccessibilityScrollDirection) -> Bool {
        switch direction {
        case .left, .next: return accessiblePage?(1) ?? false
        case .right, .previous: return accessiblePage?(-1) ?? false
        default: return super.accessibilityScroll(direction)
        }
    }
}

private final class ZoomingImagePage: UIScrollView, UIScrollViewDelegate {
    private let client: NaroClient
    private let reference: ConversationImageReference
    private let language: NaroLanguage
    private let blocked: Bool
    private let picture = UIImageView()
    private let progress = UIActivityIndicatorView(style: .medium)
    private let failure = UILabel()
    private let maxPixel = 4096
    private var loading: Task<Void, Never>?
    private var viewport = CGSize.zero
    private(set) var image: UIImage?
    var imageChanged: (() -> Void)?
    var zoomChanged: ((Bool) -> Void)?
    var zoomed: Bool { zoomScale > minimumZoomScale + 0.01 }

    init(client: NaroClient, reference: ConversationImageReference, language: NaroLanguage, blocked: Bool) {
        self.client = client
        self.reference = reference
        self.language = language
        self.blocked = blocked
        super.init(frame: .zero)

        delegate = self
        minimumZoomScale = 1
        maximumZoomScale = 4
        contentInsetAdjustmentBehavior = .never
        showsHorizontalScrollIndicator = false
        showsVerticalScrollIndicator = false
        picture.contentMode = .scaleAspectFit
        picture.accessibilityLabel = reference.name
        picture.accessibilityIdentifier = "conversation.previewImage"
        picture.accessibilityValue = "100%"
        picture.accessibilityTraits = .image
        picture.isAccessibilityElement = false
        addSubview(picture)

        progress.color = .white
        failure.textColor = .lightGray
        failure.textAlignment = .center
        failure.font = .preferredFont(forTextStyle: .body)
        failure.numberOfLines = 0
        for status in [progress, failure] {
            status.translatesAutoresizingMaskIntoConstraints = false
            addSubview(status)
            NSLayoutConstraint.activate([
                status.centerXAnchor.constraint(equalTo: frameLayoutGuide.centerXAnchor),
                status.centerYAnchor.constraint(equalTo: frameLayoutGuide.centerYAnchor),
                status.widthAnchor.constraint(lessThanOrEqualTo: frameLayoutGuide.widthAnchor, constant: -40)
            ])
        }
        let doubleTap = UITapGestureRecognizer(target: self, action: #selector(toggleZoom(_:)))
        doubleTap.numberOfTapsRequired = 2
        addGestureRecognizer(doubleTap)
    }

    required init?(coder: NSCoder) { nil }

    deinit { loading?.cancel() }

    func load() {
        guard image == nil, loading == nil else { return }
        if blocked {
            let error = NaroProblem("图片无法预览。", status: 403, code: "remote_file_access_disabled")
            failure.text = language(error.localizedDescription)
            return
        }
        if let path = reference.path, let cached = client.conversationImages.cached(path, maxPixel: maxPixel) {
            show(cached)
            return
        }

        failure.text = nil
        progress.startAnimating()
        loading = Task { [weak self, client, reference, maxPixel] in
            do {
                let image: UIImage
                if let input = reference.data {
                    guard let decoded = await Task.detached(priority: .userInitiated, operation: {
                        ConversationImageDecode.image(input, maxPixel: maxPixel)
                    }).value else { throw NaroProblem("图片无法预览。") }
                    image = decoded
                } else if let path = reference.path {
                    image = try await client.conversationImages.image(path, maxPixel: maxPixel) {
                        try await client.data(path).0
                    }
                } else {
                    throw NaroProblem("图片无法预览。")
                }
                try Task.checkCancellation()
                self?.show(image)
            } catch {
                guard !Task.isCancelled, let self else { return }
                progress.stopAnimating()
                failure.text = language(error.localizedDescription)
            }
            self?.loading = nil
        }
    }

    private func show(_ image: UIImage) {
        self.image = image
        picture.image = image
        picture.isAccessibilityElement = true
        progress.stopAnimating()
        fitImage()
        imageChanged?()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        guard bounds.size != viewport else { return }
        viewport = bounds.size
        fitImage()
    }

    private func fitImage() {
        guard let image, bounds.width > 0, bounds.height > 0 else { return }
        setZoomScale(minimumZoomScale, animated: false)
        let fit = min(bounds.width / image.size.width, bounds.height / image.size.height)
        let size = CGSize(width: image.size.width * fit, height: image.size.height * fit)
        picture.frame = CGRect(origin: .zero, size: size)
        contentSize = size
        centerImage()
        setContentOffset(CGPoint(x: -contentInset.left, y: -contentInset.top), animated: false)
    }

    func viewForZooming(in scrollView: UIScrollView) -> UIView? { image == nil ? nil : picture }

    func scrollViewDidZoom(_ scrollView: UIScrollView) {
        centerImage()
        picture.accessibilityValue = "\(Int((zoomScale * 100).rounded()))%"
        zoomChanged?(zoomed)
    }

    private func centerImage() {
        let horizontal = max(0, (bounds.width - contentSize.width) / 2)
        let vertical = max(0, (bounds.height - contentSize.height) / 2)
        let centered = UIEdgeInsets(top: vertical, left: horizontal, bottom: vertical, right: horizontal)
        if contentInset != centered { contentInset = centered }
    }

    override func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
        if gestureRecognizer === panGestureRecognizer && !zoomed { return false }
        return super.gestureRecognizerShouldBegin(gestureRecognizer)
    }

    @objc private func toggleZoom(_ gesture: UITapGestureRecognizer) {
        guard image != nil else { return }
        let animated = !UIAccessibility.isReduceMotionEnabled
        if zoomed {
            setZoomScale(minimumZoomScale, animated: animated)
        } else {
            let point = gesture.location(in: picture)
            let width = bounds.width / 2.5
            let height = bounds.height / 2.5
            zoom(to: CGRect(x: point.x - width / 2, y: point.y - height / 2, width: width, height: height), animated: animated)
        }
    }
}
