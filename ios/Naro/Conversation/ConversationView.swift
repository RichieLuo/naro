import PhotosUI
import SwiftUI
import UniformTypeIdentifiers
import UIKit

struct ConversationView: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.naroEffortDisplay) private var effortDisplay
    @AppStorage("naro.ios.next-welcome-greeting") private var nextWelcomeGreetingIndex = 0
    let client: NaroClient
    let directory: DeviceDirectory
    let inventory: SessionInventory?
    let target: ConversationTarget
    var running: [JSON]
    var pendingBehavior: String
    @Binding var staged: ConversationStaging?
    var refreshRevision: Int
    var showLatestRevision: Int
    let destination: SessionDestination
    let destinationTitle: String
    let isVisible: Bool
    let canReadAttention: Bool
    let taskLocator: SmartTeamTaskLocator?
    let sidebarSwipeEnabled: Bool
    let onSidebarDrag: (ConversationSidebarDrag) -> Void
    let onShowTeamOrg: (() -> Void)?
    let onReturnToTeamOrg: (() -> Void)?
    let onChooseDestination: (SessionDestination) -> Void
    let onSession: (JSON) -> Void
    let onOpenReference: (NaroClient, SessionChoice) -> Void
    let onContext: (ConversationContext) -> Void

    let model: ConversationModel
    @FocusState private var composing: Bool
    @State private var keyboardVisible = false
    @State private var activeSheet: ConversationSheet?
    @State private var composerPanel: ComposerPanelChoice?
    @State private var agentActivityScope: [ConversationAgent]?
    @State private var questionDraft = ConversationQuestionDraft()
    @State private var imagePreview: ConversationGallery?
    @State private var photoItems: [PhotosPickerItem] = []
    @State private var choosePhotos = false
    @State private var chooseFiles = false
    @State private var referenceToOpen: ConversationReference?
    @State private var unavailableReferences: Set<String> = []
    @State private var scrollController = ConversationScrollController()
    @State private var swipeTapGuard = ConversationSwipeTapGuard()
    @State private var search: ConversationStaging?
    @State private var positionedSearch = false
    @State private var positionedTask = false
    @State private var reviewedFailure: SessionAttention.Failure?
    @State private var completionWithoutHistory: String?

    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }

    init(
        model: ConversationModel, directory: DeviceDirectory, inventory: SessionInventory? = nil, target: ConversationTarget, running: [JSON], pendingBehavior: String,
        staged: Binding<ConversationStaging?> = .constant(nil), refreshRevision: Int = 0,
        showLatestRevision: Int = 0,
        destination: SessionDestination,
        destinationTitle: String = "",
        isVisible: Bool = true,
        canReadAttention: Bool = true,
        sidebarSwipeEnabled: Bool = false,
        taskLocator: SmartTeamTaskLocator? = nil,
        onSidebarDrag: @escaping (ConversationSidebarDrag) -> Void = { _ in },
        onShowTeamOrg: (() -> Void)? = nil,
        onReturnToTeamOrg: (() -> Void)? = nil,
        onChooseDestination: @escaping (SessionDestination) -> Void,
        onSession: @escaping (JSON) -> Void = { _ in },
        onOpenReference: @escaping (NaroClient, SessionChoice) -> Void = { _, _ in },
        onContext: @escaping (ConversationContext) -> Void = { _ in }
    ) {
        self.client = model.client
        self.directory = directory
        self.model = model
        self.inventory = inventory
        self.target = target
        self.running = running
        self.pendingBehavior = pendingBehavior
        self._staged = staged
        self.refreshRevision = refreshRevision
        self.showLatestRevision = showLatestRevision
        self.destination = destination
        self.destinationTitle = destinationTitle
        self.isVisible = isVisible
        self.canReadAttention = canReadAttention
        self.taskLocator = taskLocator
        self.sidebarSwipeEnabled = sidebarSwipeEnabled
        self.onSidebarDrag = onSidebarDrag
        self.onShowTeamOrg = onShowTeamOrg
        self.onReturnToTeamOrg = onReturnToTeamOrg
        self.onChooseDestination = onChooseDestination
        self.onSession = onSession
        self.onOpenReference = onOpenReference
        self.onContext = onContext
    }

    private func conversation(composerBottomPadding: CGFloat, viewportHeight: CGFloat) -> some View {
        let transcriptAcceptsSwipes = composerPanel == nil && activeSheet == nil
            && imagePreview == nil && !choosePhotos && !chooseFiles
        return ConversationTranscriptView(
            client: client,
            model: model,
            scrollController: scrollController,
            pendingBehavior: pendingBehavior,
            search: $search,
            positionedSearch: $positionedSearch,
            taskLocator: taskLocator,
            positionedTask: $positionedTask,
            unavailableReferences: unavailableReferences,
            reviewedFailure: reviewedFailure,
            completionWithoutHistory: completionWithoutHistory,
            sidebarSwipeEnabled: sidebarSwipeEnabled && transcriptAcceptsSwipes,
            swipeTapGuard: swipeTapGuard,
            nextWelcomeGreetingIndex: $nextWelcomeGreetingIndex,
            onSidebarDrag: onSidebarDrag,
            onShowTeamOrg: transcriptAcceptsSwipes ? onShowTeamOrg : nil,
            onReturnToTeamOrg: transcriptAcceptsSwipes ? onReturnToTeamOrg : nil,
            onEditOutgoing: { outgoing in
                model.editOutgoing(outgoing)
                composing = true
            },
            onReference: { if swipeTapGuard.canActivate { referenceToOpen = $0 } },
            onAgentActivity: { agents in
                composing = false
                agentActivityScope = agents
                composerPanel = .agents
            },
            onImage: { if swipeTapGuard.canActivate { showImage($0) } },
            onFile: { path in
                guard swipeTapGuard.canActivate else { return }
                composing = false
                activeSheet = .file(path)
            },
            onOpenQuestion: { id, question in
                activeSheet = .question(id, question)
            },
            onOpenApproval: { approval, mode in
                composing = false
                activeSheet = .approval(approval, mode)
            },
            onWithdrawFocused: { composing = true }
        )
            .background {
                if model.memberRoute != nil {
                    MemberInteractivePop(enabled: transcriptAcceptsSwipes && onReturnToTeamOrg != nil)
                }
            }
            .environment(client.modelCatalogs)
            .naroSafeAreaBar(edge: .bottom, spacing: 0) {
                VStack(spacing: 0) {
                    if let run = model.teamRun, let plan = run.pendingPlan, plan.status == "pending" {
                        SmartTeamPlanCard(store: model.helperStore, runID: run.id, plan: plan,
                                          team: run.team ?? model.effectiveTeam, maxHeight: max(1, viewportHeight * 0.38))
                            .id("\(run.id):\(plan.id)")
                            .padding(.horizontal, 16)
                            .frame(maxWidth: 768)
                    } else if model.newConversation, !model.helperStore.teams.isEmpty {
                        SmartTeamChips(model: model)
                    }
                    ConversationComposerBar(
                        client: client,
                        model: model,
                        inventory: inventory,
                        pendingBehavior: pendingBehavior,
                        keyboardVisible: keyboardVisible,
                        composerBottomPadding: composerBottomPadding,
                        composing: $composing,
                        composerPanel: $composerPanel,
                        agentActivityScope: $agentActivityScope,
                        activeSheet: $activeSheet,
                        choosePhotos: $choosePhotos,
                        chooseFiles: $chooseFiles,
                        onShowImage: { image, refs in showImage(image, in: refs) },
                        onPaste: paste,
                        onSent: {
                            search = nil
                            positionedTask = true
                            scrollController.hasSearchPending = false
                            scrollController.resume()
                        }
                    )
                }
                .opacity(isVisible ? 1 : 0)
                .allowsHitTesting(isVisible)
                .accessibilityHidden(!isVisible)
                .disabled(!isVisible)
            }
            .background(alignment: .bottom) {
                ConversationEffortWaveBackdrop(model: model, effortDisplay: effortDisplay, isVisible: isVisible)
            }
            .overlayPreferenceValue(ConversationComposerBounds.self) { anchors in
                if let composerPanel, let anchor = composerPanel == .agents ? anchors.agents : anchors.composer {
                    GeometryReader { proxy in
                        let bounds = proxy[anchor]
                        let panelBottom = max(0, bounds.minY - (composerPanel == .agents ? 3 : 10))
                        let panelWidth = switch composerPanel {
                        case .models: bounds.width
                        case .permissions: min(280, bounds.width)
                        case .agents: min(352, max(0, proxy.size.width - 32))
                        }
                        ZStack(alignment: .topLeading) {
                            Color.clear
                                .frame(height: bounds.minY)
                                .contentShape(Rectangle())
                                .onTapGesture { self.composerPanel = nil }
                                .accessibilityHidden(true)
                            composerPanelView(composerPanel, viewportHeight: panelBottom)
                                .frame(width: panelWidth)
                                .frame(height: panelBottom, alignment: .bottom)
                                .offset(x: composerPanel == .agents ? bounds.midX - panelWidth / 2 : bounds.minX)
                                .transition(
                                    .scale(scale: 0.94, anchor: .bottom)
                                        .combined(with: .opacity)
                                )
                        }
                    }
                }
            }
            .animation(reduceMotion ? nil : .snappy(duration: 0.28), value: composerPanel)
    }

    var body: some View {
        GeometryReader { geometry in
            let isPhone = UIDevice.current.userInterfaceIdiom == .phone
            let bottomPadding = isPhone ? DeviceCorner.composerInset : 2
            conversation(composerBottomPadding: bottomPadding, viewportHeight: geometry.size.height)
                .ignoresSafeArea(.container, edges: isPhone ? .bottom : [])
                .opacity(isVisible ? 1 : 0)
                .allowsHitTesting(isVisible)
                .accessibilityHidden(!isVisible)
        }
        // Keep session observers and run tasks attached when the transcript is offscreen.
        .background {
            ConversationSideEffectsObserver(
                model: model,
                inventory: inventory,
                target: target,
                running: running,
                isVisible: isVisible,
                canReadAttention: canReadAttention,
                scenePhase: scenePhase,
                activeSheet: $activeSheet,
                composerPanel: $composerPanel,
                questionDraft: $questionDraft,
                composing: $composing,
                reviewedFailure: $reviewedFailure,
                completionWithoutHistory: $completionWithoutHistory,
                imagePreviewActive: imagePreview != nil,
                choosePhotos: choosePhotos,
                chooseFiles: chooseFiles,
                onContext: onContext,
                onSession: onSession
            )
        }
        .foregroundStyle(palette.ink)
        .tint(palette.accent)
        .onChange(of: isVisible) { _, visible in
            if !visible {
                composing = false
                composerPanel = nil
            }
        }
        .task(id: target.provider) {
            model.setDestination(target)
            model.acceptRunning(running, requestedAt: inventory?.activityRequestedAt)
            consumeStaging()
            await model.load()
        }
        .task(id: target.id) {
            if model.memberRoute == nil { await model.helperStore.refreshTeams() }
        }
        .task(id: model.runID) {
            if let id = model.runID { await model.watch(id) }
        }
        .task(id: scenePhase) {
            guard scenePhase == .active else { return }
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(3))
                if !Task.isCancelled, model.runID == nil, !model.submitting { await model.loadHistory() }
            }
        }
        .onChange(of: target) { _, value in
            composerPanel = nil
            agentActivityScope = nil
            switch activeSheet {
            case .agent, .approval: activeSheet = nil
            default: break
            }
            model.setDestination(value)
        }
        .onChange(of: model.helperStore.accessRevision) { _, _ in
            model.clearHelperAuthorization()
            model.clearTeamSelection()
            if case .helpers = activeSheet { activeSheet = nil }
        }
        .onChange(of: client.online) { wasOnline, isOnline in
            if !wasOnline && isOnline {
                Task {
                    async let refresh: Void = model.memberRoute == nil
                        ? model.helperStore.refreshTeams() : model.helperStore.refresh()
                    await model.handleOnlineRecovered()
                    await refresh
                }
            }
        }
        .onChange(of: refreshRevision) { _, _ in Task { await model.loadHistory(refresh: true) } }
        .onChange(of: showLatestRevision) { _, _ in
            search = nil
            positionedSearch = false
            scrollController.hasSearchPending = false
            scrollController.resume()
            scrollController.requestPosition()
        }
        .onChange(of: staged) { _, _ in consumeStaging() }
        .onChange(of: composing) { _, focused in
            guard focused else { return }
            if !isVisible { composing = false }
            composerPanel = nil
        }
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillShowNotification)) { note in
            guard UIDevice.current.userInterfaceIdiom == .phone else { return }
            let frame = (note.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect) ?? .zero
            guard frame.height > 100 else { return }
            let duration = (note.userInfo?[UIResponder.keyboardAnimationDurationUserInfoKey] as? Double) ?? 0.25
            withAnimation(reduceMotion ? nil : .easeOut(duration: duration)) {
                keyboardVisible = true
            }
        }
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillHideNotification)) { note in
            guard keyboardVisible else { return }
            let duration = (note.userInfo?[UIResponder.keyboardAnimationDurationUserInfoKey] as? Double) ?? 0.25
            withAnimation(reduceMotion ? nil : .easeOut(duration: duration)) {
                keyboardVisible = false
            }
        }
        .onChange(of: activeSheet?.id) { _, id in if id != nil { composerPanel = nil } }
        .sheet(item: $activeSheet, content: sheet)
        .task(id: referenceToOpen?.id) {
            guard let reference = referenceToOpen else { return }
            defer { if referenceToOpen == reference { referenceToOpen = nil } }
            do {
                let id = reference.conversationID ?? reference.id
                let address: URL
                if let deviceID = reference.deviceID {
                    guard let source = directory.referenceDevices(for: client).first(where: {
                        $0.address.lastPathComponent == deviceID
                    }) else { throw NaroProblem("请先连接来源设备。") }
                    address = source.address
                } else {
                    address = client.address
                }
                let (source, data) = try await directory.requestReference(
                    from: address, "/conversation-references/\(NaroClient.segment(id))"
                )
                try Task.checkCancellation()
                guard let row = NaroSessionRow(data), row.choice.target.sessionID == id else {
                    throw NaroProblem(ConversationReference.unavailable, status: 404)
                }
                composing = false
                onOpenReference(source, row.choice)
            } catch {
                guard !Task.isCancelled else { return }
                if let status = (error as? NaroProblem)?.status, [404, 410].contains(status) {
                    unavailableReferences.insert(reference.id)
                    model.notice = ConversationReference.unavailable
                } else {
                    model.report(error)
                }
            }
        }
        .fullScreenCover(item: $imagePreview) { gallery in
            ConversationImageViewer(client: client, references: gallery.images, initialIndex: gallery.selected)
        }
        .photosPicker(isPresented: $choosePhotos, selection: $photoItems, maxSelectionCount: 4, matching: .images)
        .onChange(of: photoItems) { _, values in
            guard !values.isEmpty else { return }
            photoItems = []
            Task {
                for item in values {
                    do {
                        if let data = try await item.loadTransferable(type: Data.self) {
                            await addImage(data, name: nil)
                        }
                    } catch { model.report(error) }
                }
            }
        }
        .fileImporter(isPresented: $chooseFiles, allowedContentTypes: [.image], allowsMultipleSelection: true) { result in
            Task {
                do {
                    for url in try result.get() {
                        let access = url.startAccessingSecurityScopedResource()
                        defer { if access { url.stopAccessingSecurityScopedResource() } }
                        let values = try url.resourceValues(forKeys: [.fileSizeKey])
                        if let size = values.fileSize, size > 12 * 1024 * 1024 {
                            model.notice = "图片总大小不能超过 12 MiB。"
                            continue
                        }
                        await addImage(try Data(contentsOf: url), name: url.lastPathComponent)
                    }
                } catch { model.report(error) }
            }
        }
    }

    private var composerCornerRadius: CGFloat {
        Self.composerCornerRadius(keyboardVisible: keyboardVisible)
    }

    fileprivate static func composerCornerRadius(keyboardVisible: Bool) -> CGFloat {
        let isPhone = UIDevice.current.userInterfaceIdiom == .phone
        if isPhone {
            return keyboardVisible ? 26 : DeviceCorner.composerRadius
        }
        return 30
    }

    private var agentPanelAgents: [ConversationAgent] {
        if composerPanel == .agents, let scope = agentActivityScope {
            return scope.map { ConversationAgent.current($0, in: model) }
        }
        return ConversationAgent.forComposer(in: model)
    }

    @ViewBuilder private func composerPanelView(_ panel: ComposerPanelChoice, viewportHeight: CGFloat) -> some View {
        let maxHeight = min(496, max(1, viewportHeight - 8))
        switch panel {
        case .models:
            ConversationModelPanel(
                model: model,
                maxHeight: maxHeight,
                viewportHeight: viewportHeight,
                cornerRadius: UIDevice.current.userInterfaceIdiom == .phone ? composerCornerRadius : 24,
                onDismiss: { composerPanel = nil }
            )
        case .permissions:
            ConversationPermissionPanel(model: model, maxHeight: maxHeight, onDismiss: { composerPanel = nil })
        case .agents:
            ConversationAgentPanel(agents: agentPanelAgents, maxHeight: maxHeight, onDismiss: { composerPanel = nil }) { agent in
                composerPanel = nil
                activeSheet = .agent(agent)
            }
        }
    }

    @ViewBuilder
    private func sheet(_ sheet: ConversationSheet) -> some View {
        switch sheet {
        case .references:
            ConversationReferencePicker(
                client: client, directory: directory, currentID: model.sessionID,
                currentProject: model.destination.projectID ?? destination.projectID, attached: model.draft.references
            ) {
                guard model.draft.references.count < ConversationReference.limit else { return }
                model.draft.references.append($0)
                activeSheet = nil
            }
            .presentationDetents([.large])
        case .setup:
            ConversationSetupSheet(model: model, inventory: inventory, destination: destination,
                                   destinationTitle: destinationTitle, onChooseDestination: onChooseDestination)
        case .destination:
            if let inventory {
                NavigationStack {
                    SessionDestinationPicker(inventory: inventory, selection: destination, onChoose: onChooseDestination)
                        .toolbar {
                            ToolbarItem(placement: .cancellationAction) {
                                Button(language("取消")) { activeSheet = nil }
                            }
                        }
                }
            }
        case .question(let id, let request):
            ConversationQuestionSheet(id: id, request: request, submit: model.answer, draft: $questionDraft)
        case .approval(let approval, let mode):
            ApprovalDetailsSheet(approval: approval, mode: mode)
        case .file(let path):
            NavigationStack {
                RemoteFilePreview(client: client, path: path)
            }
        case .agent(let agent):
            ConversationAgentDetailSheet(model: model, selected: agent, destinationTitle: destinationTitle)
        case .helpers:
            ConversationHelperAuthorizationView(model: model)
        case .helperActivity:
            if model.effectiveTeamID == nil {
                ConversationCollaborationView(store: model.helperStore, selection: model.helperSelection)
            }
        }
    }

    private func consumeStaging() {
        guard let value = staged else { return }
        staged = nil
        if value.showTurnID != nil || value.searchTerm != nil {
            search = value
            positionedSearch = false
            scrollController.hasSearchPending = true
            scrollController.pause()
        }
        if value.showSetup {
            composing = false
            activeSheet = .setup
        } else if value.prompt != nil, isVisible {
            composing = true
        }
        Task {
            await model.stage(value)
            if value.showTurnID != nil || value.searchTerm != nil { await model.loadHistory() }
        }
    }

    private func showImage(_ image: ConversationImageReference, in references: [ConversationImageReference]? = nil) {
        composing = false
        var seen: Set<String> = []
        var images = (references ?? transcriptImages()).filter { $0.canPreview && seen.insert($0.id).inserted }
        let selected = images.firstIndex { $0.id == image.id } ?? images.count
        if selected == images.count { images.append(image) }
        imagePreview = ConversationGallery(images: images, selected: selected)
    }

    private func transcriptImages() -> [ConversationImageReference] {
        var images = model.historyForDisplay.flatMap(ConversationImageReference.inMessage)
        for failed in model.earlierUnsent {
            images += conversationRunImages(failed.runID, entry: failed.entry)
        }
        if let snapshot = model.snapshot {
            let turns = ConversationRunTurns(snapshot)
            images += conversationRunImages(turns.runID, entry: snapshot)
            if let reply = turns.reply() { images += ConversationImageReference.inMessage(reply) }
            for entry in turns.sent {
                images += conversationRunImages(turns.runID, entry: entry)
                if let reply = turns.reply(after: entry["id"].optionalString) {
                    images += ConversationImageReference.inMessage(reply)
                }
            }
            for entry in turns.unsettled + turns.queued {
                images += conversationRunImages(turns.runID, entry: entry)
            }
        }
        for outgoing in model.outgoingMessages {
            images += outgoing.draft.images.map(ConversationImageReference.init)
        }
        return images
    }

    private func paste(_ providers: [NSItemProvider]) {
        for provider in providers where provider.canLoadObject(ofClass: UIImage.self) {
            _ = provider.loadObject(ofClass: UIImage.self) { value, error in
                let data = (value as? UIImage)?.pngData()
                Task { @MainActor in
                    if let data { await addImage(data, name: "image.png") }
                    else if let error { model.report(error) }
                }
            }
        }
    }

    private func addImage(_ source: Data, name: String?) async {
        let prepared = await Task.detached(priority: .userInitiated) {
            ConversationAttachmentImage.prepare(source)
        }.value
        guard !Task.isCancelled else { return }
        guard model.draft.images.count < 4 else {
            model.notice = "最多可以附加四张图片。"
            return
        }
        guard let (data, format) = prepared, UIImage(data: data) != nil else {
            model.notice = source.count >= ConversationAttachmentImage.uploadLimit
                ? ConversationAttachmentImage.compressionFailed : "请选择 PNG、JPEG、GIF 或 WebP 图片。"
            return
        }
        model.draft.images.append(ConversationImage(name: name ?? "image.\(format)", data: data))
        model.notice = ""
    }
}

fileprivate enum ComposerPanelChoice { case models, permissions, agents }

@MainActor
fileprivate func conversationRunImages(_ id: String, entry: JSON) -> [ConversationImageReference] {
    entry["images"].array.enumerated().map { index, name in
        ConversationImageReference(
            name: name.string,
            path: "/api/runs/\(NaroClient.segment(id))/images/\(entry["image_start"].int + index)"
        )
    }
}

@MainActor
@Observable
fileprivate final class ConversationScrollUIState {
    var showsJumpToLatest = false
    var isNearBottom = true
    var isLatestVisible = false
    var canReadAttention = true
    var positionRequest = 0
}

@MainActor
fileprivate final class ConversationScrollController {
    var state = ConversationScrollState()
    var bottomPosition: CGFloat?
    var directBottomDistance: CGFloat?
    var contentHeight: CGFloat = 0
    var viewportHeight: CGFloat = 600
    var hasSearchPending = false
    let ui = ConversationScrollUIState()

    var bottomDistance: CGFloat? { directBottomDistance ?? bottomPosition.map { $0 - viewportHeight } }

    private func syncUI() {
        let distance = bottomDistance
        let nearBottom = distance.map { $0 <= ConversationScrollState.bottomTolerance } == true
        let latestVisible = nearBottom && !state.userScrolling
        let showsJump = !state.followLatest && contentHeight > viewportHeight
            && (distance ?? 0) > ConversationScrollState.bottomTolerance
        let canRead = !state.userScrolling && (state.followLatest || latestVisible)
        if ui.isNearBottom != nearBottom { ui.isNearBottom = nearBottom }
        if ui.isLatestVisible != latestVisible { ui.isLatestVisible = latestVisible }
        if ui.showsJumpToLatest != showsJump { ui.showsJumpToLatest = showsJump }
        if ui.canReadAttention != canRead { ui.canReadAttention = canRead }
    }

    func updateCoarseGeometry(
        nearBottom: Bool,
        needsFollowSnap: Bool,
        isScrollable: Bool,
        contentHeight: CGFloat
    ) {
        directBottomDistance = nearBottom
            ? (needsFollowSnap ? 2 : 0)
            : ConversationScrollState.bottomTolerance + 1
        self.contentHeight = isScrollable ? max(contentHeight, viewportHeight + 1) : min(contentHeight, viewportHeight)
        let latestVisible = nearBottom && !state.userScrolling
        let showsJump = !state.followLatest && isScrollable && !nearBottom
        let canRead = !state.userScrolling && (state.followLatest || latestVisible)
        if ui.isNearBottom != nearBottom { ui.isNearBottom = nearBottom }
        if ui.isLatestVisible != latestVisible { ui.isLatestVisible = latestVisible }
        if ui.showsJumpToLatest != showsJump { ui.showsJumpToLatest = showsJump }
        if ui.canReadAttention != canRead { ui.canReadAttention = canRead }
        if needsFollowSnap { requestPosition() }
    }

    func updateBottomPosition(_ position: CGFloat?) {
        bottomPosition = position
        syncUI()
    }

    func updateContentHeight(_ height: CGFloat) {
        guard contentHeight != height else { return }
        contentHeight = height
        syncUI()
        requestPosition()
    }

    func updateViewportHeight(_ height: CGFloat) {
        guard viewportHeight != height else { return }
        viewportHeight = height
        syncUI()
        requestPosition()
    }

    func beginInteraction(offset: Double) {
        let hadPendingFollow = state.followLatest || hasSearchPending
        state.beginInteraction(offset: offset)
        syncUI()
        if hadPendingFollow {
            // Cancel any follow request queued before this touch without touching transcript state.
            ui.positionRequest &+= 1
        }
    }

    func endInteraction(offset: Double, distanceFromBottom: Double? = nil) {
        if let distanceFromBottom {
            directBottomDistance = CGFloat(distanceFromBottom)
        }
        state.endInteraction(offset: offset, distanceFromBottom: distanceFromBottom ?? Double(bottomDistance ?? .infinity))
        syncUI()
        if state.followLatest { requestPosition() }
    }

    func pause() {
        let hadPendingFollow = state.followLatest || hasSearchPending
        state.pause()
        syncUI()
        if hadPendingFollow { ui.positionRequest &+= 1 }
    }

    func resume() {
        state.resume()
        syncUI()
    }

    func requestPosition() {
        guard !state.userScrolling, state.followLatest || hasSearchPending else { return }
        ui.positionRequest &+= 1
    }

    func scrollToLatest(_ reader: ScrollViewProxy) {
        // An explicit anchor pins long threads to the end instead of merely revealing the
        // sentinel's estimated frame. Leave short threads at the top.
        let anchor: UnitPoint? = contentHeight > viewportHeight ? .bottom : nil
        reader.scrollTo("conversation-bottom", anchor: anchor)
    }
}

private struct TeamTranscriptTopEdge: ViewModifier {
    let isActive: Bool

    func body(content: Content) -> some View {
        if #available(iOS 27, *) {
            content
                .naroSoftScrollEdges([.horizontal, .bottom])
                .scrollEdgeEffectStyle(isActive ? .hard : .soft, for: .top)
        } else {
            content.naroSoftScrollEdges(.all)
        }
    }
}

private struct ConversationTranscriptView: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    let client: NaroClient
    let model: ConversationModel
    let scrollController: ConversationScrollController
    let pendingBehavior: String
    @Binding var search: ConversationStaging?
    @Binding var positionedSearch: Bool
    let taskLocator: SmartTeamTaskLocator?
    @Binding var positionedTask: Bool
    let unavailableReferences: Set<String>
    let reviewedFailure: SessionAttention.Failure?
    let completionWithoutHistory: String?
    let sidebarSwipeEnabled: Bool
    let swipeTapGuard: ConversationSwipeTapGuard
    @Binding var nextWelcomeGreetingIndex: Int
    let onSidebarDrag: (ConversationSidebarDrag) -> Void
    let onShowTeamOrg: (() -> Void)?
    let onReturnToTeamOrg: (() -> Void)?
    let onEditOutgoing: (ConversationOutgoing) -> Void
    let onReference: (ConversationReference) -> Void
    let onAgentActivity: ([ConversationAgent]) -> Void
    let onImage: (ConversationImageReference) -> Void
    let onFile: (String) -> Void
    let onOpenQuestion: (String, JSON) -> Void
    let onOpenApproval: (JSON, String?) -> Void
    let onWithdrawFocused: () -> Void

    @State private var emptyViewportHeight: CGFloat = 600
    @State private var highlightedTaskRow: String?

    private var taskAnchor: String? {
        guard !positionedTask, let taskLocator, !model.historyLoading else { return nil }
        return taskLocator.messageID(history: model.history, snapshot: model.snapshot)
    }

    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }

    var body: some View {
        let rows = model.historyRows
        let legacyTranscript = model.legacyMemberTranscript
        let archivedDispatch = legacyTranscript == .summary ? model.memberDispatch : nil
        let transcriptIsEmpty = rows.isEmpty && !model.hasSnapshot && model.outgoingMessages.isEmpty
            && model.earlierUnsent.isEmpty && reviewedFailure == nil && completionWithoutHistory == nil
            && archivedDispatch == nil
        let loadingTranscript = transcriptIsEmpty && (model.showHistoryLoading || legacyTranscript?.snapshotID != nil)

        ScrollViewReader { reader in
            ScrollView {
                // Render history rows in a non-lazy VStack so tall variable-height replies
                // never remain unrealized (blank) or shift estimated heights after jumping to bottom.
                VStack(alignment: .leading, spacing: 17) {
                    if let archivedDispatch {
                        archivedMemberSummary(archivedDispatch)
                    } else if transcriptIsEmpty && !loadingTranscript {
                        emptyTranscript(viewportHeight: emptyViewportHeight)
                    }
                    ForEach(rows) { row in
                        ConversationHistoryRowView(
                            client: client,
                            row: row,
                            searchTerm: highlight(for: row.entry),
                            showsMasterDirectives: model.memberRoute != nil,
                            unavailableReferences: row.entry["conversation_references"].array.isEmpty ? [] : unavailableReferences,
                            onReference: onReference,
                            findAgent: { ConversationAgent.find($0, in: model) },
                            onAgentActivity: onAgentActivity,
                            onImage: onImage,
                            onFile: onFile
                        )
                        .equatable()
                        .modifier(ConversationTaskPulse(active: highlightedTaskRow == row.id))
                        .id(row.id)
                    }
                    if !model.historyWarning.isEmpty {
                        Text(language(model.historyWarning))
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                            .textSelection(.enabled)
                    }
                    ConversationLiveSection(
                        client: client,
                        model: model,
                        highlightedTaskRow: highlightedTaskRow,
                        pendingBehavior: pendingBehavior,
                        unavailableReferences: unavailableReferences,
                        reviewedFailure: reviewedFailure,
                        completionWithoutHistory: completionWithoutHistory,
                        onEditOutgoing: onEditOutgoing,
                        onReference: onReference,
                        onAgentActivity: onAgentActivity,
                        onImage: onImage,
                        onFile: onFile,
                        onOpenQuestion: onOpenQuestion,
                        onOpenApproval: onOpenApproval,
                        onWithdrawFocused: onWithdrawFocused
                    )
                    // Keep the bottom sentinel inside the LazyVStack so scrollTo realizes
                    // tail rows instead of jumping past the lazy container to an empty viewport.
                    Color.clear
                        .frame(maxWidth: .infinity)
                        .frame(height: 14)
                        .id("conversation-bottom")
                        .modifier(LegacyBottomAnchorReporter())
                }
                .padding(.horizontal, 16)
                .padding(.top, 12)
                .frame(maxWidth: 760)
                .frame(maxWidth: .infinity)
                .modifier(LegacyContentHeightReporter(scrollController: scrollController))
                .environment(\.conversationSwipeTapGuard, swipeTapGuard)
                .background {
                    ConversationSidebarSwipe(
                        enabled: sidebarSwipeEnabled,
                        onDrag: onSidebarDrag
                    )
                    if let switchTeamPane = onReturnToTeamOrg ?? onShowTeamOrg {
                        let isReturning = onReturnToTeamOrg != nil
                        ConversationSidebarSwipe(
                            enabled: true, direction: isReturning ? .right : .left, cancelsTouchesInScrollView: true,
                            yieldsToLeftEdgePan: isReturning,
                            onTouchBegan: swipeTapGuard.begin
                        ) { event in
                            swipeTapGuard.handle(event)
                            if event.completesTeamPaneSwitch { switchTeamPane() }
                        }
                    }
                }
            }
            // Recreate the ScrollView when transitioning from an empty pre-load placeholder
            // to populated content so `.defaultScrollAnchor(.bottom, for: .initialOffset)`
            // lands directly at the bottom without animating from the empty top offset.
            .id(!transcriptIsEmpty)
            .modifier(ConversationScrollAnchor())
            .modifier(TeamTranscriptTopEdge(isActive: !model.newConversation && model.teamOrg != nil))
            .accessibilityIdentifier("conversation.transcript")
            .coordinateSpace(name: "conversation-scroll")
            .scrollDismissesKeyboard(.interactively)
            .onGeometryChange(for: CGFloat.self) { proxy in
                proxy.size.height
            } action: { height in
                scrollController.updateViewportHeight(height)
                if transcriptIsEmpty && abs(emptyViewportHeight - height) > 1 {
                    emptyViewportHeight = height
                }
            }
            .refreshable {
                if model.sessionID != nil { await model.loadHistory(refresh: true) }
                else { await model.loadModels(refresh: true) }
            }
            .modifier(ConversationUserScrollTracker(
                scrollController: scrollController
            ))
            .modifier(LegacyBottomPreferenceReceiver(scrollController: scrollController))
            .overlay {
                if loadingTranscript {
                    ProgressView().controlSize(.small)
                        .accessibilityLabel(language("正在读取原会话…"))
                        .accessibilityIdentifier("conversation.historyLoading")
                        .allowsHitTesting(false)
                }
            }
            .overlay(alignment: .bottomTrailing) {
                ConversationJumpToLatestOverlay(
                    scrollUI: scrollController.ui,
                    transcriptIsEmpty: transcriptIsEmpty
                ) {
                    search = nil
                    positionedTask = true
                    scrollController.hasSearchPending = false
                    scrollController.resume()
                    withAnimation(.snappy) { scrollController.scrollToLatest(reader) }
                }
            }
            .background {
                ConversationScrollPositionDriver(
                    reader: reader,
                    model: model,
                    scrollController: scrollController,
                    scrollUI: scrollController.ui,
                    search: search,
                    positionedSearch: $positionedSearch,
                    taskPending: taskLocator != nil && !positionedTask,
                    taskAnchor: taskAnchor,
                    onPositionTask: {
                        positionedTask = true
                        highlightedTaskRow = $0
                    },
                    reviewedFailure: reviewedFailure,
                    completionWithoutHistory: completionWithoutHistory
                )
            }
        }
    }

    private func highlight(for entry: JSON) -> String? {
        guard let search, search.showTurnID == nil || entry["turn_id"].optionalString == search.showTurnID else { return nil }
        return search.searchTerm
    }

    private func emptyTranscript(viewportHeight: CGFloat) -> some View {
        Group {
            if let preview = model.session?["preview"].optionalString, !preview.isEmpty {
                Text(preview)
                    .foregroundStyle(.secondary)
                    .textSelection(.enabled)
                    .padding(.vertical, 16)
            } else if model.newConversation {
                newConversationWelcome
                    .frame(maxWidth: 408)
                    .frame(maxWidth: .infinity, minHeight: viewportHeight * 0.75)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func archivedMemberSummary(_ dispatch: TeamWorkerDispatch) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Label(language("派发摘要", "Dispatch summary", "派遣の概要"), systemImage: "doc.text")
                .font(.subheadline.weight(.semibold))
            Text(dispatch.title)
                .font(.headline)
                .accessibilityAddTraits(.isHeader)
            archivedMemberSection(language("任务说明", "Task description", "タスクの説明"), text: dispatch.spec)
            archivedMemberSection(language("交付摘要", "Delivery summary", "成果の概要"), text: dispatch.summary)
            if dispatch.output != dispatch.summary {
                archivedMemberSection(language("执行输出", "Run output", "実行出力"), text: dispatch.output)
            }
            archivedMemberSection(language("改动文件", "Changed files", "変更ファイル"),
                                  text: dispatch.filesModified.joined(separator: "\n"))
            Text(language("该历史派发未保存独立会话记录，以上为已记录的交付内容",
                          "This dispatch has no saved conversation. The recorded delivery is shown above.",
                          "この派遣には個別の会話履歴がありません。上記は記録された成果です。"))
                .font(.footnote)
                .foregroundStyle(palette.muted)
        }
        .textSelection(.enabled)
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(palette.soft, in: RoundedRectangle(cornerRadius: 16))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("team.member.archivedSummary")
    }

    @ViewBuilder private func archivedMemberSection(_ title: String, text: String) -> some View {
        if !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            VStack(alignment: .leading, spacing: 4) {
                Text(title).font(.caption.weight(.semibold)).foregroundStyle(palette.muted)
                Text(text).font(.subheadline)
            }
        }
    }

    private static let welcomeGreetings = [
        "想让什么跑起来？",
        "来，把点子做成第一版。",
        "卡住了？一起看看。",
        "给我一句话，我们开工。",
        "有个大胆的想法？说来听听。",
        "这次想从哪儿落笔？",
        "最棘手的是哪一块？",
        "遇到报错了？从第一行看起。",
        "哪段代码值得再读一遍？",
        "换个写法试试？",
        "有张草图？一起做成原型。",
        "哪一步慢了？一起找原因。",
        "哪件重复的事可以自动做？",
        "先试个最小的办法。",
        "把需求摊开，我们理一理。",
        "要不要先写个测试？",
        "从你最想改的那处开始。",
        "想给项目添点什么？",
        "有个猜想？来验证一下。",
        "把没做完的接着做吧。",
    ]

    private var nextGreetingIndex: Int {
        Self.welcomeGreetings.indices.contains(nextWelcomeGreetingIndex) ? nextWelcomeGreetingIndex : 0
    }

    private var newConversationWelcome: some View {
        let greeting = Self.welcomeGreetings[model.welcomeGreetingIndex ?? nextGreetingIndex]
        return VStack(spacing: 18) {
            Image("Brand")
                .resizable()
                .frame(width: 52, height: 52)
                .clipShape(.rect(cornerRadius: 14, style: .continuous))
                .shadow(color: palette.accent.opacity(colorScheme == .dark ? 0.28 : 0.16), radius: 12, y: 4)
                .accessibilityHidden(true)
            Text(language(greeting))
                .font(.title.weight(.semibold))
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityAddTraits(.isHeader)
                .accessibilityIdentifier("conversation.welcome")
        }
        .onAppear {
            guard model.welcomeGreetingIndex == nil else { return }
            let index = nextGreetingIndex
            model.welcomeGreetingIndex = index
            nextWelcomeGreetingIndex = (index + 1) % Self.welcomeGreetings.count
        }
    }
}

private struct ConversationHistoryRowView: View, Equatable {
    let client: NaroClient
    let row: ConversationHistoryRow
    let searchTerm: String?
    let showsMasterDirectives: Bool
    let unavailableReferences: Set<String>
    let onReference: (ConversationReference) -> Void
    let findAgent: (String) -> ConversationAgent?
    let onAgentActivity: ([ConversationAgent]) -> Void
    let onImage: (ConversationImageReference) -> Void
    let onFile: (String) -> Void

    static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.client === rhs.client
            && lhs.row == rhs.row
            && lhs.searchTerm == rhs.searchTerm
            && lhs.showsMasterDirectives == rhs.showsMasterDirectives
            && lhs.unavailableReferences == rhs.unavailableReferences
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 17) {
            if let change = row.modelChange {
                change.equatable()
            }
            ConversationMessage(
                client: client,
                entry: row.entry,
                rowToken: row.token,
                searchTerm: searchTerm,
                unavailableReferences: unavailableReferences,
                onReference: onReference,
                findAgent: findAgent,
                onAgentActivity: onAgentActivity,
                showsMasterDirectives: showsMasterDirectives,
                onImage: onImage,
                onFile: onFile
            )
            .equatable()
        }
    }
}

private struct ConversationJumpToLatestOverlay: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    let scrollUI: ConversationScrollUIState
    let transcriptIsEmpty: Bool
    let onJump: () -> Void

    var body: some View {
        if !transcriptIsEmpty && scrollUI.showsJumpToLatest {
            let palette = NaroWorkspacePalette(colorScheme)
            Button(action: onJump) {
                Image(systemName: "arrow.down")
                    .font(.system(size: 16, weight: .semibold))
                    .foregroundStyle(palette.ink)
                    .frame(width: 44, height: 44)
                    .naroGlass(
                        in: Circle(),
                        interactive: true,
                        fallbackStroke: palette.line
                    )
                    .contentShape(Circle())
            }
            .buttonStyle(.plain)
            .padding(.trailing, 16)
            .padding(.bottom, 12)
            .transition(.scale(scale: 0.8).combined(with: .opacity))
            .accessibilityLabel(language("滚动到底部", "Jump to latest", "最新に移動"))
        }
    }
}

private struct ConversationScrollPositionDriver: View {
    let reader: ScrollViewProxy
    let model: ConversationModel
    let scrollController: ConversationScrollController
    let scrollUI: ConversationScrollUIState
    let search: ConversationStaging?
    @Binding var positionedSearch: Bool
    let taskPending: Bool
    let taskAnchor: String?
    let onPositionTask: (String) -> Void
    let reviewedFailure: SessionAttention.Failure?
    let completionWithoutHistory: String?

    var body: some View {
        Color.clear
            .frame(width: 0, height: 0)
            .allowsHitTesting(false)
            .accessibilityHidden(true)
            // Bottom-distance changes must not animate the growing transcript's
            // layout or its automatic scroll correction.
            .onChange(of: model.historyVersion, initial: true) { _, _ in scrollController.requestPosition() }
            .onChange(of: model.snapshotVersion) { _, _ in scrollController.requestPosition() }
            .onChange(of: reviewedFailure) { _, _ in scrollController.requestPosition() }
            .onChange(of: completionWithoutHistory) { _, _ in scrollController.requestPosition() }
            .onChange(of: model.outgoingMessages.map(\.delivery)) { _, _ in scrollController.requestPosition() }
            .onChange(of: search) { _, value in
                scrollController.hasSearchPending = taskPending || (value != nil && !positionedSearch)
                scrollController.requestPosition()
            }
            .onChange(of: taskAnchor, initial: true) { _, _ in
                if taskPending {
                    scrollController.hasSearchPending = true
                    scrollController.requestPosition()
                }
            }
            .task(id: scrollUI.positionRequest) {
                // Let this layout pass settle and collapse concurrent model/height
                // notifications into one scroll, never a second anchoring mechanism.
                await Task.yield()
                guard !Task.isCancelled, !scrollController.state.userScrolling else { return }
                position()
            }
    }

    private func position() {
        guard !scrollController.state.userScrolling, !model.newConversation || !model.outgoingMessages.isEmpty else { return }
        if taskPending, let taskAnchor {
            onPositionTask(taskAnchor)
            scrollController.hasSearchPending = false
            scrollController.pause()
            reader.scrollTo(taskAnchor, anchor: .center)
        } else if let search, !positionedSearch {
            let matches = model.history.indices.filter { index in
                search.showTurnID == nil || model.history[index]["turn_id"].optionalString == search.showTurnID
            }
            let best = matches.first {
                guard let term = search.searchTerm, !term.isEmpty else { return false }
                return model.history[$0]["text"].string.localizedCaseInsensitiveContains(term)
            } ?? matches.first
            if let best {
                positionedSearch = true
                scrollController.hasSearchPending = false
                scrollController.pause()
                reader.scrollTo("history-\(best)", anchor: .center)
            }
        } else if scrollController.state.followLatest,
                  let bottomDistance = scrollController.bottomDistance, bottomDistance > 1 {
            var transaction = Transaction()
            transaction.disablesAnimations = true
            withTransaction(transaction) { scrollController.scrollToLatest(reader) }
        }
    }
}

private struct ConversationTaskPulse: ViewModifier {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.colorScheme) private var colorScheme
    @State private var opacity = 0.0
    let active: Bool

    func body(content: Content) -> some View {
        let accent = NaroWorkspacePalette(colorScheme).accent
        let shape = RoundedRectangle(cornerRadius: 12)
        content.background {
            if active {
                shape.fill(accent.opacity(0.19))
                    .overlay { shape.strokeBorder(accent.opacity(0.65), lineWidth: 2) }
                    .padding(-4)
                    .opacity(opacity)
                    .accessibilityHidden(true)
                    .task {
                        opacity = 1
                        do {
                            if !reduceMotion {
                                withAnimation(.easeInOut(duration: 0.32).repeatCount(4, autoreverses: true)) { opacity = 0.42 }
                            }
                            try await Task.sleep(for: .seconds(1.35))
                            withAnimation(.easeOut(duration: 0.6)) { opacity = 0 }
                        } catch {}
                    }
            }
        }
    }
}

private struct ConversationLiveSection: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    let client: NaroClient
    let model: ConversationModel
    let highlightedTaskRow: String?
    let pendingBehavior: String
    let unavailableReferences: Set<String>
    let reviewedFailure: SessionAttention.Failure?
    let completionWithoutHistory: String?
    let onEditOutgoing: (ConversationOutgoing) -> Void
    let onReference: (ConversationReference) -> Void
    let onAgentActivity: ([ConversationAgent]) -> Void
    let onImage: (ConversationImageReference) -> Void
    let onFile: (String) -> Void
    let onOpenQuestion: (String, JSON) -> Void
    let onOpenApproval: (JSON, String?) -> Void
    let onWithdrawFocused: () -> Void

    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }

    private var liveFailureRunID: String? {
        model.snapshot?["error"].optionalString == nil ? nil : model.snapshot?["id"].optionalString
    }

    private var displayedFailure: SessionAttention.Failure? {
        guard let reviewedFailure else { return nil }
        if liveFailureRunID == reviewedFailure.runID { return nil }
        return reviewedFailure
    }

    var body: some View {
        let snapshot = model.snapshot
        let provider = model.destination.provider
        var lastModel = model.historyLastModel
        let turns = snapshot.map(ConversationRunTurns.init)
        let liveChanges = turns?.modelChanges(provider: provider, lastModel: &lastModel) ?? [:]
        let recordedModel = lastModel
        let preview = model.previewModelChange
            ? ConversationTurnModel(model.targetProvider, model.selectedModel).change(from: recordedModel)
            : nil
        let outgoingMessages = model.outgoingMessages
        let earlierUnsent = model.earlierUnsent

        Group {
            ForEach(earlierUnsent) { failed in
                unsettledMessage(failed.entry, runID: failed.runID)
            }
            if let snapshot, let turns {
                liveTranscript(snapshot, turns: turns, modelChanges: liveChanges)
            } else if let approval = model.approval {
                approvalCard(approval, snapshot: .null)
            } else if model.runID == nil, let elapsed = model.finishedTurnElapsed {
                elapsedText(elapsed / 1000, running: false)
            }
            if let failure = displayedFailure {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Image(systemName: "exclamationmark.circle.fill").accessibilityHidden(true)
                    Text(language(failure.message))
                        .textSelection(.enabled)
                        .accessibilityIdentifier("conversation.runError")
                }
                .font(.footnote)
                .foregroundStyle(palette.danger)
            }
            if completionWithoutHistory != nil {
                Text(language("回复已完成，原会话未保存。", "Reply complete. The original conversation was not saved.", "返信は完了しました。元の会話は保存されていません。"))
                    .font(.footnote)
                    .foregroundStyle(palette.muted)
            }
            ForEach(outgoingMessages) { outgoing in
                if outgoing.delivery == .sending,
                   let change = ConversationTurnModel(outgoing.targetProvider, outgoing.options["model"]?.optionalString)
                    .change(from: recordedModel) {
                    change.equatable()
                }
                outgoingMessage(outgoing)
            }
            if let preview { preview.equatable() }
            if let question = model.question {
                Button {
                    onOpenQuestion(question["id"].string, question)
                } label: {
                    Label(language("需要你的回答", "Answer requested", "回答が必要です"), systemImage: "questionmark.bubble")
                        .frame(maxWidth: .infinity)
                }
                .naroGlassButton(prominent: true)
            }
        }
    }

    private func liveTranscript(
        _ snapshot: JSON, turns: ConversationRunTurns, modelChanges: [String: ConversationModelChange]
    ) -> some View {
        let running = model.runID == turns.runID && snapshot["status"].string == "running"
        let stopped = snapshot["status"].string == "stopped"
        let elapsed = snapshot["turn_elapsed_ms"].optionalInt
        let startupFailed = snapshot["status"].string == "failed"
            && snapshot["conversation_id"].isNull && snapshot["session_id"].isNull
        return VStack(alignment: .leading, spacing: 17) {
            liveTurn(snapshot, runID: turns.runID, reply: turns.reply(), running: running && turns.sent.isEmpty,
                     modelChange: modelChanges[""],
                     delivery: startupFailed ? ConversationDeliveryNotice(
                        label: "发送未确认", error: snapshot["error"].optionalString
                     ) : nil)
            ForEach(turns.sent, id: \.chatID) { entry in
                liveTurn(entry, runID: turns.runID, reply: turns.reply(after: entry["id"].optionalString),
                         running: running && entry.chatID == turns.sent.last?.chatID,
                         modelChange: modelChanges[entry.chatID])
            }
            ForEach(turns.unsettled, id: \.chatID) { entry in
                unsettledMessage(entry, runID: turns.runID)
            }
            if running {
                HStack(alignment: .top, spacing: 8) {
                    NaroRunIndicator(size: 14)
                        .padding(.top, 1)
                    VStack(alignment: .leading, spacing: 3) {
                        let activity = snapshot["activity"].string
                        let activityText = language(activity.isEmpty ? "正在回复" : activity)
                            .replacingOccurrences(of: #"\s+"#, with: " ", options: .regularExpression)
                            .trimmingCharacters(in: .whitespacesAndNewlines)
                        Text(activityText)
                            .font(.footnote)
                            .foregroundStyle(palette.muted)
                            .lineLimit(1)
                            .truncationMode(.tail)
                            .accessibilityIdentifier("conversation.activity")
                        if model.runID == turns.runID, let start = model.turnClockStartedAt {
                            TimelineView(.periodic(from: .now, by: 1)) { _ in
                                elapsedText(Int(start.duration(to: .now).components.seconds), running: true)
                            }
                        }
                    }
                }
            } else if stopped || elapsed != nil {
                VStack(alignment: .leading, spacing: 3) {
                    if stopped {
                        Text(language("已停止"))
                            .font(.footnote)
                            .foregroundStyle(palette.muted)
                            .lineLimit(1)
                            .truncationMode(.tail)
                            .accessibilityIdentifier("conversation.activity")
                    }
                    if let elapsed {
                        elapsedText(elapsed / 1000, running: false)
                    }
                }
            }
            if !startupFailed, let error = snapshot["error"].optionalString {
                Text(language(error))
                    .font(.footnote)
                    .foregroundStyle(.red)
                    .textSelection(.enabled)
            }
            if let approval = model.approval { approvalCard(approval, snapshot: snapshot) }
            if !turns.queued.isEmpty {
                VStack(alignment: .leading, spacing: 7) {
                    Label(language("发送队列"), systemImage: "list.bullet")
                        .font(.subheadline.weight(.semibold))
                    ForEach(turns.queued, id: \.chatID) { entry in
                        queueRow(entry, runID: turns.runID)
                    }
                }
                .padding(14)
                .frame(maxWidth: .infinity, alignment: .leading)
                .naroGlass(
                    in: RoundedRectangle(cornerRadius: 20, style: .continuous),
                    fallbackFill: palette.canvas,
                    fallbackStroke: palette.line
                )
            }
        }
    }

    private func elapsedText(_ seconds: Int, running: Bool) -> some View {
        Text(language.elapsedLabel(seconds, running: running))
            .font((running ? Font.caption : .footnote).monospacedDigit())
            .foregroundStyle(palette.muted)
            .lineLimit(1)
            .truncationMode(.tail)
            .layoutPriority(1)
            .accessibilityIdentifier("conversation.elapsed")
    }

    private func unsettledMessage(_ entry: JSON, runID: String) -> some View {
        let waiting = entry["delivery"].string == "pending"
        let status = waiting ? "正在引导" : entry["mode"].string == "steer" ? "引导未确认" : "未发送"
        return liveTurn(entry, runID: runID, reply: nil, running: false,
                        delivery: ConversationDeliveryNotice(label: status, error: entry["error"].optionalString, activity: waiting ? .steering : nil))
    }

    private func liveTurn(
        _ entry: JSON, runID: String, reply: JSON?, running: Bool,
        modelChange: ConversationModelChange? = nil,
        delivery: ConversationDeliveryNotice? = nil
    ) -> some View {
        VStack(alignment: .leading, spacing: 16) {
            let attachments: [JSON] = conversationRunImages(runID, entry: entry).map { image in
                ["name": .text(image.name), "url": image.path.map(JSON.text) ?? .null]
            }
            if let modelChange { modelChange.equatable() }
            message([
                "role": "user",
                "text": entry["prompt"],
                "local_files": entry["local_files"],
                "conversation_references": entry["conversation_references"],
                "attachments": .list(attachments)
            ], delivery: delivery, showsMasterDirectives: model.memberRoute != nil)
            .modifier(ConversationTaskPulse(active: highlightedTaskRow == SmartTeamTaskLocator.liveMessageID(entry)))
            .id(SmartTeamTaskLocator.liveMessageID(entry))
            if let reply {
                message(reply, running: running)
            }
        }
    }

    private func outgoingMessage(_ outgoing: ConversationOutgoing) -> some View {
        let delivery: ConversationDeliveryNotice
        switch outgoing.delivery {
        case .sending:
            delivery = ConversationDeliveryNotice(label: "发送中", activity: .sending)
        case .failed(let error):
            delivery = ConversationDeliveryNotice(label: "发送失败", error: error)
        case .unconfirmed(let error):
            delivery = ConversationDeliveryNotice(label: "发送未确认", error: error)
        }
        let images = outgoing.draft.images.map(ConversationImageReference.init)
        let onEdit: (() -> Void)? = delivery.activity == .sending || model.submitting ? nil : {
            onEditOutgoing(outgoing)
        }
        let onRetry: (() -> Void)? = delivery.activity == .sending || model.submitting || model.stopping ? nil : {
            Task { await model.retryOutgoing(outgoing, behavior: pendingBehavior) }
        }
        let files: [JSON] = outgoing.followUpRunID == nil ? outgoing.draft.setup.fileList.map {
            ["name": .text(URL(fileURLWithPath: $0).lastPathComponent), "directory": false]
        } : []
        return message(["role": "user", "text": .text(outgoing.draft.prompt), "local_files": .list(files),
                        "conversation_references": .list(outgoing.draft.references.map(\.json))],
                       delivery: delivery, localImages: images, onEdit: onEdit, onRetry: onRetry)
    }

    private func message(
        _ entry: JSON, running: Bool = false,
        delivery: ConversationDeliveryNotice? = nil, localImages: [ConversationImageReference] = [],
        onEdit: (() -> Void)? = nil, onRetry: (() -> Void)? = nil,
        showsMasterDirectives: Bool = false
    ) -> some View {
        ConversationMessage(
            client: client, entry: entry, isRunning: running,
            localImages: localImages, delivery: delivery,
            onEdit: onEdit, onRetry: onRetry,
            unavailableReferences: unavailableReferences,
            onReference: onReference,
            findAgent: { ConversationAgent.find($0, in: model) },
            onAgentActivity: onAgentActivity,
            showsMasterDirectives: showsMasterDirectives,
            onImage: onImage,
            onFile: onFile
        )
        .equatable()
    }

    private func queueRow(_ entry: JSON, runID: String) -> some View {
        let id = entry["id"].string
        let waiting = entry["delivery"].string == "pending"
        let steering = entry["mode"].string == "steer"
        let status = waiting ? (steering ? "正在引导" : "队列中") : (steering ? "引导未确认" : "未发送")
        let entryProvider = entry["provider"].optionalString ?? model.activeRunProvider
        let entryModel = entry["model"].optionalString
        let references = entry["conversation_references"].array.compactMap(ConversationReference.init)
        let canSteer = SessionInventory.supportsSteering(entryProvider) && entryProvider == model.activeRunProvider
            && references.isEmpty
        let detail = [
            SessionInventory.providerName(entryProvider),
            entryModel,
            language(status),
            entry["error"].optionalString.map { language($0) }
        ].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · ")
        return VStack(alignment: .leading, spacing: 6) {
            if !entry["prompt"].string.isEmpty {
                Text(entry["prompt"].string).lineLimit(3).textSelection(.enabled)
            }
            let images = conversationRunImages(runID, entry: entry)
            if !images.isEmpty {
                ConversationImageStrip(client: client, references: images, anchor: .trailing, onSelect: onImage)
            }
            ForEach(references) { reference in
                ConversationReferenceLink(reference: reference, unavailable: unavailableReferences.contains(reference.id)) {
                    onReference(reference)
                }
            }
            HStack(spacing: 5) {
                ProviderLogo(provider: entryProvider, size: 12)
                Text(detail)
            }
                .font(.footnote)
                .foregroundStyle(waiting ? Color.secondary : Color.orange)
            if waiting, !steering, model.runID != nil, !model.stopping {
                HStack {
                    Button(language("撤回修改")) {
                        Task {
                            await model.withdraw(id)
                            if model.draft.withdrawn { onWithdrawFocused() }
                        }
                    }
                    if canSteer {
                        Button(language("引导会话")) { Task { await model.steer(id) } }
                    }
                }
                .naroGlassButton()
                .controlSize(.small)
                .disabled(model.submitting || model.acting != nil)
                .frame(maxWidth: .infinity, alignment: .trailing)
            }
        }
        .padding(.vertical, 4)
    }

    private func approvalCard(_ approval: JSON, snapshot: JSON) -> some View {
        let preview = ApprovalPreview(approval)
        return VStack(alignment: .leading, spacing: 7) {
            Label(
                preview.isCommand ? language("运行命令") :
                    language("确认操作 · {title}", ["title": language(approval["title"].string)]),
                systemImage: "checkmark.shield"
            )
            .font(.headline)
            .lineLimit(1)

            Button {
                onOpenApproval(approval, snapshot["active_permission_mode"]["label"].optionalString)
            } label: {
                HStack(spacing: 8) {
                    Text(preview.summary ?? language("查看审批详情"))
                        .font(preview.isCommand ? .footnote.monospaced() : .footnote)
                        .lineLimit(2)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    Image(systemName: "chevron.right")
                        .font(.caption.weight(.semibold))
                        .accessibilityHidden(true)
                }
                .foregroundStyle(palette.accent)
                .padding(.vertical, 4)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityHint(language("查看审批详情"))
            .accessibilityIdentifier("conversation.approval.summary")

            let options = approval["options"].array
            Group {
                if options.isEmpty {
                    HStack(spacing: 10) {
                        Button(language("允许一次")) { Task { await model.decide(.allow(true), approval: approval) } }
                            .naroGlassButton(prominent: true)
                        Button(language("拒绝"), role: .destructive) { Task { await model.decide(.allow(false), approval: approval) } }
                            .naroGlassButton()
                    }
                } else {
                    ViewThatFits(in: .horizontal) {
                        HStack(spacing: 10) { approvalButtons(options, approval: approval) }
                            .fixedSize(horizontal: true, vertical: false)
                        VStack(alignment: .leading, spacing: 7) {
                            ForEach(Array(stride(from: 0, to: options.count, by: 2)), id: \.self) { start in
                                HStack(spacing: 7) {
                                    approvalButtons(Array(options[start..<min(start + 2, options.count)]), approval: approval)
                                }
                            }
                        }
                        .fixedSize(horizontal: true, vertical: false)
                        VStack(alignment: .leading, spacing: 8) { approvalButtons(options, approval: approval) }
                    }
                }
            }
            .disabled(model.acting != nil)
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .naroGlass(
            in: RoundedRectangle(cornerRadius: 20, style: .continuous),
            tint: palette.accent.opacity(colorScheme == .dark ? 0.16 : 0.10),
            fallbackFill: palette.tint,
            fallbackStroke: palette.tintLine
        )
    }

    private func approvalButtons(_ options: [JSON], approval: JSON) -> some View {
        ForEach(Array(options.enumerated()), id: \.offset) { _, option in
            let kind = option["kind"].string
            Button(language(option["label"].string), role: kind.hasPrefix("reject_") ? .destructive : nil) {
                Task { await model.decide(.option(option["id"].string), approval: approval) }
            }
            .naroGlassButton(prominent: kind == "allow_once")
        }
    }
}

private struct ConversationComposerBar: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.naroEffortDisplay) private var effortDisplay
    let client: NaroClient
    let model: ConversationModel
    let inventory: SessionInventory?
    let pendingBehavior: String
    let keyboardVisible: Bool
    let composerBottomPadding: CGFloat
    var composing: FocusState<Bool>.Binding
    @Binding var composerPanel: ComposerPanelChoice?
    @Binding var agentActivityScope: [ConversationAgent]?
    @Binding var activeSheet: ConversationSheet?
    @Binding var choosePhotos: Bool
    @Binding var chooseFiles: Bool
    let onShowImage: (ConversationImageReference, [ConversationImageReference]) -> Void
    let onPaste: ([NSItemProvider]) -> Void
    let onSent: () -> Void

    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }

    var body: some View {
        VStack(spacing: 0) {
            ConversationAgentPill(
                model: model,
                composerPanel: $composerPanel,
                agentActivityScope: $agentActivityScope,
                composing: composing
            )
            composer
        }
        .padding(.bottom, composerBottomPadding)
    }

    private func togglePanel(_ panel: ComposerPanelChoice) {
        composing.wrappedValue = false
        composerPanel = composerPanel == panel ? nil : panel
    }

    private var composer: some View {
        @Bindable var model = model
        // 手机上静止时输入框与屏幕圆角同心：半径 = 屏幕圆角 - 边距；打开输入法后离开屏幕底角，恢复 26pt 圆角。
        let isPhone = UIDevice.current.userInterfaceIdiom == .phone
        let phoneConcentric = isPhone && !keyboardVisible
        let sideInset = isPhone ? DeviceCorner.composerInset : 18
        let cornerRadius = ConversationView.composerCornerRadius(keyboardVisible: keyboardVisible)
        let shape = RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
        // 文字左上角离圆角弧线的斜向距离要和边上的留白接近，所以圆角越大，文字越往里缩。
        let textInset = phoneConcentric ? max(0, (cornerRadius - (cornerRadius - 12) / 2.0.squareRoot()).rounded() - 18) : 0
        let highlighted = composing.wrappedValue || composerPanel != nil
        let placeholder = if model.memberRoute != nil {
            language("对「\(model.destination.title)」发言 · 完成后自动汇报 Master",
                     "Message \(model.destination.title) · Reports back to Master when done",
                     "「\(model.destination.title)」に発言 · 完了後に Master へ自動報告")
        } else {
            language("输入消息…", "Enter a message…", "メッセージを入力…")
        }
        return VStack(alignment: .leading, spacing: 0) {
            if model.draft.withdrawn || !model.parkedDrafts.isEmpty {
                HStack(spacing: 6) {
                    if model.draft.withdrawn {
                        Label(language("正在修改已撤回的消息"), systemImage: "pencil.line")
                            .font(.caption)
                            .foregroundStyle(palette.muted)
                    }
                    Spacer()
                    if !model.parkedDrafts.isEmpty {
                        Button(language("切换草稿")) { model.switchDraft() }
                            .font(.caption)
                            .frame(minHeight: 44)
                            .disabled(model.submitting || model.acting != nil)
                    }
                }
                .padding(.horizontal, 9)
            }
            if !model.draft.images.isEmpty { draftImages }
            if !model.draft.references.isEmpty { draftReferences }
            TextField(
                language("消息", "Message", "メッセージ"),
                text: $model.draft.text,
                prompt: Text(placeholder)
                    .foregroundColor(palette.placeholder),
                axis: .vertical
            )
                .foregroundStyle(palette.ink)
                .font(.system(size: isPhone ? 17 : 16))
                .lineLimit(2...5)
                .focused(composing)
                .padding(.horizontal, isPhone ? textInset : 4)
                .padding(.top, isPhone ? 3 + textInset : 7)
                .padding(.bottom, isPhone ? 8 - min(textInset, 4) : 6)
                .accessibilityLabel(language("消息", "Message", "メッセージ"))
                .accessibilityIdentifier("conversation.composer")
            HStack(spacing: 0) {
                HStack(spacing: 6) {
                    attachButton
                    if !model.permissions.isEmpty { permissionButton }
                }
                .fixedSize()
                Spacer(minLength: 4)
                HStack(spacing: 5) {
                    if model.supportsFast { fastButton }
                    modelButton.layoutPriority(1)
                    composeAction
                }
                .layoutPriority(1)
            }
            if !model.notice.isEmpty {
                HStack(alignment: .top) {
                    Text(language(model.notice))
                        .font(.footnote)
                        .textSelection(.enabled)
                    Spacer()
                    Button { model.notice = "" } label: {
                        Image(systemName: "xmark")
                            .font(.caption.weight(.semibold))
                            .padding(3)
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(language("关闭"))
                }
                .foregroundStyle(palette.danger)
                .padding(.horizontal, 6)
                .padding(.top, 5)
            }
        }
        // 静止时底部 36pt 圆形按钮按 44pt 触控区居中，可见内边距 = 18 贴合大圆角；键盘弹起恢复 26pt 圆角时收紧到 14。
        .padding(.horizontal, phoneConcentric ? 18 : (isPhone ? 14 : 12))
        .padding(.top, phoneConcentric ? 12 : (isPhone ? 10 : 8))
        .padding(.bottom, phoneConcentric ? 14 : (isPhone ? 10 : 8))
        .frame(maxWidth: 736)
        .background {
            if effortDisplay == .color { shape.fill(palette.paper) }
        }
        .naroGlass(
            in: shape,
            tint: highlighted ? palette.accent.opacity(colorScheme == .dark ? 0.08 : 0.04) : nil,
            fallbackFill: palette.paper,
            fallbackStroke: highlighted ? palette.tintLine : palette.line
        )
        .anchorPreference(key: ConversationComposerBounds.self, value: .bounds) { .init(composer: $0) }
        .padding(.horizontal, sideInset)
        .frame(maxWidth: .infinity)
        .padding(.top, 4)
    }

    private var fastButton: some View {
        ConversationFastControl(isOn: model.effectiveFast, identifier: "conversation.fast") {
            composerPanel = nil
            let wasFast = model.effectiveFast
            model.toggleFast()
            if model.effectiveFast != wasFast {
                UISelectionFeedbackGenerator().selectionChanged()
            }
        }
    }

    private var permissionButton: some View {
        let permission = ConversationPermissionPresentation(model: model, language: language)
        let danger = permission.icon == "lock.open"
        let expanded = composerPanel == .permissions
        let pillFill: Color = expanded
            ? palette.accent.opacity(colorScheme == .dark ? 0.22 : 0.14)
            : (danger ? palette.danger.opacity(colorScheme == .dark ? 0.20 : 0.12) : .clear)
        return Button {
            togglePanel(.permissions)
        } label: {
            Image(systemName: permission.icon)
                .font(.system(size: 14.5, weight: .semibold))
                .foregroundStyle(danger ? palette.danger : (expanded ? palette.accent : palette.muted))
                .frame(width: 36, height: 36)
                .background(pillFill, in: Circle())
                .frame(width: 36, height: 44)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(model.permissionLoading)
        .accessibilityLabel(permission.accessibilityLabel)
        .accessibilityIdentifier("conversation.permissions")
    }

    private var attachButton: some View {
        Menu {
            Button {
                composerPanel = nil
                choosePhotos = true
            } label: {
                Label(language("照片图库", "Photo Library", "写真ライブラリ"), systemImage: "photo.on.rectangle")
            }
            Button {
                composerPanel = nil
                chooseFiles = true
            } label: {
                Label(language("从文件选取", "Choose File", "ファイルを選択"), systemImage: "folder")
            }
            PasteButton(supportedContentTypes: [.image]) { providers in
                composerPanel = nil
                onPaste(providers)
            }
            .labelStyle(.titleAndIcon)
            Button {
                composing.wrappedValue = false
                composerPanel = nil
                activeSheet = .references
            } label: {
                Label(language("引用会话"), systemImage: "bubble.left.and.text.bubble.right")
            }
            .disabled(model.submitting || model.draft.references.count >= ConversationReference.limit
                      || model.memberDispatch?.isLive == true)
            .accessibilityIdentifier("conversation.addReference")
            if model.memberRoute == nil {
                Button {
                    composing.wrappedValue = false
                    activeSheet = .setup
                } label: {
                    Label(language("会话配置", "Session setup", "セッション設定"), systemImage: "slider.horizontal.3")
                }
                .accessibilityIdentifier("conversation.setup")
            }
        } label: {
            Image(systemName: "plus")
                .font(.system(size: 16, weight: .semibold))
                .foregroundStyle(palette.ink)
                .frame(width: 36, height: 36)
                .background(palette.ink.opacity(colorScheme == .dark ? 0.10 : 0.06), in: Circle())
                .frame(width: 36, height: 44)
                .contentShape(Rectangle())
        }
        .menuOrder(.fixed)
        .accessibilityLabel(language("附件与会话配置", "Attachments and setup", "添付ファイルと設定"))
        .accessibilityIdentifier("conversation.attach")
    }

    private var modelButton: some View {
        let fallback = model.modelsLoading
            ? language("正在读取模型…")
            : (model.needsModelReselect != nil ? language("请重新选择模型") : language("选择模型"))
        let title = model.currentModel?["label"].optionalString ?? model.selectedModel ?? fallback
        let effort = model.reasoningEfforts.first { $0.id == model.effectiveEffort }?.label
        let summary = [title, effort.map { language($0) }].compactMap { $0 }.joined(separator: " · ")
        let expanded = composerPanel == .models
        return Button {
            togglePanel(.models)
        } label: {
            HStack(spacing: 4) {
                Text(effortDisplay == .text ? summary : title)
                    .font(.system(size: 13.5, weight: .semibold))
                    .lineLimit(1)
                    .allowsTightening(true)
                    .minimumScaleFactor(0.82)
                Image(systemName: "chevron.down")
                    .font(.system(size: 9, weight: .bold))
                    .rotationEffect(.degrees(expanded ? 180 : 0))
            }
            .foregroundStyle(expanded ? palette.ink : palette.muted)
            .padding(.horizontal, 9)
            .frame(height: 36)
            .background(
                expanded
                    ? palette.accent.opacity(colorScheme == .dark ? 0.24 : 0.14)
                    : palette.ink.opacity(colorScheme == .dark ? 0.08 : 0.05),
                in: Capsule()
            )
            .frame(minHeight: 44)
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(language("模型设置"))
        .accessibilityValue(summary)
        .accessibilityIdentifier("conversation.models")
    }

    private var composeAction: some View {
        let stop = model.runID != nil && !model.draft.hasContent
        let inProgress = model.submitting || model.stopping
        let chooseDestination = model.newConversation && model.needsWorkingDirectory && inventory != nil
        let canSend = model.canSend || (chooseDestination && model.canSubmitDraft)
        let foreground = stop ? palette.danger : (canSend ? palette.onAccent : palette.muted)
        let background = stop
            ? palette.danger.opacity(colorScheme == .dark ? 0.24 : 0.16)
            : (canSend ? palette.accent : palette.ink.opacity(colorScheme == .dark ? 0.10 : 0.06))
        return Button {
            composerPanel = nil
            if stop {
                Task { await model.stop() }
            } else if chooseDestination {
                composing.wrappedValue = false
                activeSheet = .destination
            } else {
                composing.wrappedValue = false
                onSent()
                model.send(behavior: pendingBehavior)
            }
        } label: {
            Group {
                if inProgress {
                    ProgressView().tint(foreground).controlSize(.small)
                } else if stop {
                    RoundedRectangle(cornerRadius: 2.5).frame(width: 11, height: 11)
                } else {
                    Image(systemName: "arrow.up").font(.system(size: 15.5, weight: .bold))
                }
            }
            .foregroundStyle(foreground)
            .frame(width: 36, height: 36)
            .background(background, in: Circle())
            .overlay {
                if canSend && !stop {
                    Circle()
                        .strokeBorder(.white.opacity(colorScheme == .dark ? 0.22 : 0.35), lineWidth: 0.75)
                }
            }
            .frame(width: 36, height: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(inProgress || (!stop && !canSend))
        .accessibilityLabel(language(stop ? "停止" : "发送"))
        .accessibilityIdentifier(stop ? "conversation.stop" : "conversation.send")
        .keyboardShortcut(stop ? nil : KeyboardShortcut(.return, modifiers: .command))
    }

    private var draftReferences: some View {
        ScrollView(.horizontal) {
            HStack(spacing: 6) {
                ForEach(model.draft.references) { reference in
                    Button {
                        model.draft.references.removeAll { $0.id == reference.id }
                    } label: {
                        HStack(spacing: 6) {
                            Image(systemName: "bubble.left")
                            Text(reference.title).lineLimit(1)
                            Image(systemName: "xmark")
                        }
                        .font(.footnote)
                        .padding(.horizontal, 9)
                        .padding(.vertical, 7)
                        .background(palette.soft, in: Capsule())
                        .frame(minHeight: 44)
                    }
                    .buttonStyle(.plain)
                    .foregroundStyle(palette.ink)
                    .accessibilityLabel(language("移除 {name}", ["name": reference.title]))
                }
            }
        }
        .scrollIndicators(.hidden)
    }

    private var draftImages: some View {
        ScrollView(.horizontal) {
            HStack(spacing: 8) {
                ForEach(model.draft.images) { item in
                    let reference = ConversationImageReference(item)
                    ZStack(alignment: .topTrailing) {
                        Button {
                            onShowImage(reference, model.draft.images.map(ConversationImageReference.init))
                        } label: {
                            if let image = UIImage(data: item.data) {
                                Image(uiImage: image)
                                    .resizable()
                                    .scaledToFill()
                                    .frame(width: 62, height: 62)
                                    .clipped()
                                    .clipShape(RoundedRectangle(cornerRadius: 9))
                            }
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel(item.name)
                        Button {
                            model.draft.images.removeAll { $0.id == item.id }
                        } label: {
                            Image(systemName: "xmark.circle.fill")
                                .symbolRenderingMode(.palette)
                                .foregroundStyle(.white, .black.opacity(0.7))
                                .font(.system(size: 19))
                                .padding(2)
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel(language("移除图片", "Remove image", "画像を削除"))
                    }
                }
            }
            .padding(.horizontal, 12)
            .padding(.top, 9)
        }
        .scrollIndicators(.hidden)
    }
}

private struct ConversationAgentPill: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    let model: ConversationModel
    @Binding var composerPanel: ComposerPanelChoice?
    @Binding var agentActivityScope: [ConversationAgent]?
    var composing: FocusState<Bool>.Binding

    var body: some View {
        let team = ConversationAgent.forComposer(in: model)
        let agents: [ConversationAgent] = if !team.isEmpty {
            team
        } else if composerPanel == .agents, let scope = agentActivityScope {
            scope.map { ConversationAgent.current($0, in: model) }
        } else {
            []
        }
        if !agents.isEmpty {
            let palette = NaroWorkspacePalette(colorScheme)
            let expanded = composerPanel == .agents
            Button {
                agentActivityScope = nil
                composing.wrappedValue = false
                composerPanel = composerPanel == .agents ? nil : .agents
            } label: {
                Label(ConversationAgent.countLabel(agents.count, language), systemImage: ConversationAgent.icon)
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(expanded ? palette.accent : palette.muted)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 6)
                    .naroGlass(
                        in: Capsule(),
                        interactive: true,
                        tint: expanded ? palette.accent.opacity(colorScheme == .dark ? 0.24 : 0.13) : nil,
                        fallbackFill: expanded ? palette.tint : nil,
                        fallbackStroke: expanded ? palette.tintLine : palette.line
                    )
                    .frame(minHeight: 44)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("conversation.agents")
            .accessibilityAddTraits(expanded ? .isSelected : [])
            .anchorPreference(key: ConversationComposerBounds.self, value: .bounds) { .init(agents: $0) }
        }
    }
}

private struct ConversationEffortWaveBackdrop: View {
    let model: ConversationModel
    let effortDisplay: NaroEffortDisplay
    let isVisible: Bool

    var body: some View {
        if effortDisplay == .color,
           let color = ConversationEffortControl.color(for: model.reasoningEfforts, selection: model.effectiveEffort) {
            ComposerEffortWave(color: color, isVisible: isVisible)
        }
    }
}

private struct ConversationSideEffectsObserver: View {
    let model: ConversationModel
    let inventory: SessionInventory?
    let target: ConversationTarget
    let running: [JSON]
    let isVisible: Bool
    let canReadAttention: Bool
    let scenePhase: ScenePhase
    @Binding var activeSheet: ConversationSheet?
    @Binding var composerPanel: ComposerPanelChoice?
    @Binding var questionDraft: ConversationQuestionDraft
    var composing: FocusState<Bool>.Binding
    @Binding var reviewedFailure: SessionAttention.Failure?
    @Binding var completionWithoutHistory: String?
    let imagePreviewActive: Bool
    let choosePhotos: Bool
    let chooseFiles: Bool
    let onContext: (ConversationContext) -> Void
    let onSession: (JSON) -> Void

    private var attentionTarget: ConversationTarget {
        var current = target
        current.provider = model.destination.provider
        current.sessionID = model.sessionID ?? target.sessionID
        return current
    }

    private var attentionToRead: SessionAttention.Receipt? {
        inventory?.attention(for: attentionTarget, runID: model.runID ?? model.snapshot?["id"].optionalString)?.receipt
    }

    private var attentionToDisplay: SessionAttention.Receipt? {
        guard canReadAttention, scenePhase == .active,
              activeSheet == nil, !imagePreviewActive, !choosePhotos, !chooseFiles else { return nil }
        if let unread = attentionToRead { return unread }
        let id = attentionTarget.sessionID.map { "conv:\($0)" } ?? target.id
        guard let read = inventory?.lastRead, read.id == id else { return nil }
        return read
    }

    var body: some View {
        Color.clear
            .frame(width: 0, height: 0)
            .allowsHitTesting(false)
            .accessibilityHidden(true)
            .onChange(of: inventory?.activityRequestedAt) { _, requestedAt in
                model.acceptRunning(running, requestedAt: requestedAt)
            }
            .onChange(of: model.context, initial: true) { _, value in onContext(value) }
            .onChange(of: model.session, initial: true) { _, value in if let value { onSession(value) } }
            .task(id: attentionToDisplay) {
                if let receipt = attentionToDisplay { await displayAttention(receipt) }
            }
            .onChange(of: isVisible ? model.question?["id"].optionalString : nil, initial: model.memberRoute != nil) { _, id in
                questionDraft = ConversationQuestionDraft()
                if let id, let request = model.question {
                    if activeSheet == nil || activeSheet?.isQuestion == true {
                        composing.wrappedValue = false
                        activeSheet = .question(id, request)
                    }
                } else if activeSheet?.isQuestion == true {
                    activeSheet = nil
                }
            }
            .onChange(of: model.approval?["id"].optionalString) { _, id in
                if case .approval(let approval, _) = activeSheet, approval["id"].string != id {
                    activeSheet = nil
                }
            }
            .onChange(of: composerPanel == .agents ? ConversationAgent.forComposer(in: model).isEmpty : false) { _, empty in
                if empty && composerPanel == .agents { composerPanel = nil }
            }
    }

    private func displayAttention(_ receipt: SessionAttention.Receipt) async {
        if let failure = receipt.failure {
            reviewedFailure = failure
            if let unread = attentionToRead, unread.id == receipt.id, unread.failure == failure {
                var read = unread
                read.reply = nil
                inventory?.acknowledge(read)
            }
        }
        guard let reply = receipt.reply else { return }
        while !Task.isCancelled {
            switch await model.displayCompletedReply(reply) {
            case .displayed: break
            case .expiredUnbound: completionWithoutHistory = reply
            case .unavailable:
                try? await Task.sleep(for: .seconds(2))
                continue
            }
            break
        }
        if !Task.isCancelled, let unread = attentionToRead, unread.id == receipt.id, unread.reply == reply {
            var read = unread
            read.failure = nil
            inventory?.acknowledge(read)
        }
    }
}

private struct ConversationRunTurns {
    let runID: String
    let sent: [JSON]
    let unsettled: [JSON]
    let queued: [JSON]
    private let snapshot: JSON
    private let replies: [JSON]

    init(_ snapshot: JSON) {
        self.snapshot = snapshot
        runID = snapshot["id"].string
        let followUps = snapshot["follow_ups"].array
        sent = followUps.filter { $0["delivery"].string == "sent" }
        unsettled = followUps.filter { $0["delivery"].string == "unsent"
            || ($0["delivery"].string == "pending" && $0["mode"].string == "steer") }
        queued = followUps.filter { $0["delivery"].string == "pending" && $0["mode"].string == "queue" }
        replies = snapshot["replies"].array
    }

    func reply(after id: String? = nil) -> JSON? {
        replies.first { $0["after"].optionalString == id }
    }

    func modelChanges(provider: String, lastModel: inout ConversationTurnModel?) -> [String: ConversationModelChange] {
        var changes: [String: ConversationModelChange] = [:]
        let firstReply = reply()
        if snapshot["status"].string != "failed" || firstReply != nil || !sent.isEmpty
            || !snapshot["output"].string.isEmpty || !snapshot["draft"].string.isEmpty {
            let initialProvider = snapshot["initial_provider"].optionalString
                ?? (sent.isEmpty ? snapshot["active_provider"].optionalString : nil)
                ?? snapshot["provider"].optionalString ?? provider
            let initialModel = snapshot["initial_model"].optionalString
                ?? (sent.isEmpty ? snapshot["reported_model"].optionalString ?? snapshot["model"].optionalString : nil)
            let engine = firstReply?["provider"].optionalString ?? initialProvider
            let identity = ConversationTurnModel(engine, firstReply?["model"].optionalString, fallback: initialModel)
            changes[""] = identity.record(after: &lastModel)
        }
        for entry in sent {
            let reply = reply(after: entry["id"].optionalString)
            let engine = reply?["provider"].optionalString ?? entry["provider"].optionalString
                ?? snapshot["provider"].optionalString ?? provider
            let identity = ConversationTurnModel(engine, reply?["model"].optionalString, fallback: entry["model"].optionalString)
            changes[entry.chatID] = identity.record(after: &lastModel)
        }
        return changes
    }
}

fileprivate enum ConversationSheet: Identifiable {
    case setup, references, destination, helpers, helperActivity, question(String, JSON), file(String), agent(ConversationAgent)
    case approval(JSON, String?)

    var isQuestion: Bool {
        if case .question = self { return true }
        return false
    }

    var id: String {
        switch self {
        case .setup: "setup"
        case .references: "references"
        case .destination: "destination"
        case .helpers: "helpers"
        case .helperActivity: "helperActivity"
        case .question(let id, _): "question-\(id)"
        case .approval(let approval, _): "approval-\(approval["id"].string)"
        case .file(let path): "file-\(path)"
        case .agent(let agent): "agent-\(agent.id)"
        }
    }
}

private struct ApprovalPreview {
    let isCommand: Bool
    let summary: String?

    init(_ approval: JSON) {
        let title = approval["title"].string
        let details = approval["details"].string.trimmingCharacters(in: .whitespacesAndNewlines)
        let structured = details.first == "{" || details.first == "["
        let input = structured ? (try? JSONDecoder().decode(JSON.self, from: Data(details.utf8))) ?? .null : .null
        let raw = input["rawInput"]
        let command = Self.firstText([raw["CommandLine"], raw["command"], input["CommandLine"], input["command"]])
        isCommand = command != nil || input["kind"].string == "execute" || input["name"].string == "run_command"
            || title == "Bash" || title == "Codex 请求执行命令"
        let plain = details.hasPrefix("命令\n") ? String(details.dropFirst("命令\n".count)) : details
        let excerpt = command ?? Self.firstText([
            raw["toolSummary"], raw["description"], input["description"], input["file_path"],
            input["path"], input["pattern"], input["url"], input["plan"]
        ]) ?? (structured ? nil : plain.components(separatedBy: "\n\n").first)
        if let excerpt, !excerpt.isEmpty {
            summary = excerpt.count > 240 ? String(excerpt.prefix(240)) + "…" : excerpt
        } else {
            summary = nil
        }
    }

    private static func firstText(_ values: [JSON]) -> String? {
        values.lazy.map { $0.string.trimmingCharacters(in: .whitespacesAndNewlines) }.first { !$0.isEmpty }
    }
}

private struct ApprovalDetailsSheet: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.dismiss) private var dismiss
    let approval: JSON
    let mode: String?

    var body: some View {
        let title = approval["title"].string
        let details = approval["details"].string
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 10) {
                    if !title.isEmpty && !details.contains(title) {
                        Text(language(title)).font(.headline)
                    }
                    if let mode {
                        Text(language("当前回复使用{mode}。", ["mode": language(mode)]))
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                    }
                    if !details.isEmpty {
                        Text(details)
                            .font(.footnote.monospaced())
                            .accessibilityIdentifier("conversation.approval.details")
                    }
                }
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(18)
            }
            .navigationTitle(language("审批详情"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button(language("关闭")) { dismiss() }
                        .accessibilityIdentifier("conversation.approval.close")
                }
            }
        }
        .presentationDetents([.medium, .large])
    }
}

/// 屏幕物理圆角（pt）。系统没有公开 API，按屏幕尺寸对照 iPhone 机型；未知机型取宽度最接近的机型。
private enum DeviceCorner {
    static let composerInset: CGFloat = 16

    static var screenRadius: CGFloat {
        let screen = UIApplication.shared.connectedScenes
            .compactMap { ($0 as? UIWindowScene)?.screen }.first ?? UIScreen.main
        let width = min(screen.bounds.width, screen.bounds.height)
        let table: [(width: CGFloat, radius: CGFloat)] = [
            (375, 39),     // X / XS / 11 Pro
            (390, 47.33),  // 12 / 13 / 14 / 16e
            (393, 55),     // 14 Pro / 15 / 16 / 15 Pro
            (402, 62),     // 16 Pro / 17 / 17 Pro
            (414, 41.5),   // XR / 11 / XS Max
            (420, 62),     // Air
            (428, 53.33),  // 12 / 13 Pro Max / 14 Plus
            (430, 55),     // 14 Pro Max / 15 Plus / 15 Pro Max / 16 Plus
            (440, 62),     // 16 Pro Max / 17 Pro Max
        ]
        return table.min { abs($0.width - width) < abs($1.width - width) }?.radius ?? 47.33
    }

    static var composerRadius: CGFloat { max(20, screenRadius - composerInset) }
}

private struct ConversationComposerBounds: PreferenceKey {
    struct Value {
        var composer: Anchor<CGRect>?
        var agents: Anchor<CGRect>?
    }

    static let defaultValue = Value()
    static func reduce(value: inout Value, nextValue: () -> Value) {
        let next = nextValue()
        value.composer = next.composer ?? value.composer
        value.agents = next.agents ?? value.agents
    }
}

private struct ConversationBottomKey: PreferenceKey {
    static let defaultValue: CGFloat? = nil
    static func reduce(value: inout CGFloat?, nextValue: () -> CGFloat?) {
        value = nextValue() ?? value
    }
}

private struct ConversationScrollAnchor: ViewModifier {
    func body(content: Content) -> some View {
        if #available(iOS 18, *) {
            content
                // Start long transcripts from the bottom so LazyVStack realizes tail rows
                // first, while keeping short threads at the top, preserving the reader's
                // viewport offset on size changes, and letting ScrollViewReader own following.
                .defaultScrollAnchor(.bottom, for: .initialOffset)
                .defaultScrollAnchor(.top, for: .sizeChanges)
                .defaultScrollAnchor(.top, for: .alignment)
        } else {
            content
        }
    }
}

private struct LegacyBottomAnchorReporter: ViewModifier {
    func body(content: Content) -> some View {
        if #available(iOS 18, *) {
            content
        } else {
            content.background {
                GeometryReader { anchor in
                    Color.clear.preference(key: ConversationBottomKey.self, value: anchor.frame(in: .named("conversation-scroll")).maxY)
                }
            }
        }
    }
}

private struct LegacyContentHeightReporter: ViewModifier {
    let scrollController: ConversationScrollController

    func body(content: Content) -> some View {
        if #available(iOS 18, *) {
            content
        } else {
            content.onGeometryChange(for: CGFloat.self) { proxy in
                proxy.size.height
            } action: { height in
                scrollController.updateContentHeight(height)
            }
        }
    }
}

private struct LegacyBottomPreferenceReceiver: ViewModifier {
    let scrollController: ConversationScrollController

    func body(content: Content) -> some View {
        if #available(iOS 18, *) {
            content
        } else {
            content.onPreferenceChange(ConversationBottomKey.self) { position in
                scrollController.updateBottomPosition(position)
            }
        }
    }
}

private struct ConversationUserScrollTracker: ViewModifier {
    private struct CoarseGeometry: Equatable {
        let nearBottom: Bool
        let needsFollowSnap: Bool
        let isScrollable: Bool
        let contentHeight: Int
    }

    let scrollController: ConversationScrollController
    @State private var fallbackCoastingToBottom = false

    func body(content: Content) -> some View {
        if #available(iOS 18, *) {
            content
                .onScrollGeometryChange(for: CoarseGeometry.self) { geometry in
                    let metrics = ConversationScrollState.metrics(
                        contentHeight: geometry.contentSize.height,
                        viewportHeight: geometry.containerSize.height,
                        insetTop: geometry.contentInsets.top,
                        offsetY: geometry.contentOffset.y
                    )
                    return CoarseGeometry(
                        nearBottom: metrics.nearBottom,
                        needsFollowSnap: metrics.needsFollowSnap,
                        isScrollable: metrics.isScrollable,
                        contentHeight: Int(geometry.contentSize.height.rounded())
                    )
                } action: { _, next in
                    scrollController.updateCoarseGeometry(
                        nearBottom: next.nearBottom,
                        needsFollowSnap: next.needsFollowSnap,
                        isScrollable: next.isScrollable,
                        contentHeight: CGFloat(next.contentHeight)
                    )
                }
                .onScrollPhaseChange { _, phase, context in
                    let geometry = context.geometry
                    switch phase {
                    case .tracking, .interacting:
                        // Pause on touch-down, not after a per-frame delta passes
                        // an arbitrary threshold. Keep it paused during inertia.
                        scrollController.beginInteraction(offset: geometry.contentOffset.y)
                    case .idle:
                        let metrics = ConversationScrollState.metrics(
                            contentHeight: geometry.contentSize.height,
                            viewportHeight: geometry.containerSize.height,
                            insetTop: geometry.contentInsets.top,
                            offsetY: geometry.contentOffset.y
                        )
                        scrollController.endInteraction(
                            offset: geometry.contentOffset.y,
                            distanceFromBottom: metrics.distanceFromBottom
                        )
                    default:
                        break
                    }
                }
        } else {
            content
                .simultaneousGesture(DragGesture(minimumDistance: 3).onChanged { value in
                    if abs(value.translation.height) > abs(value.translation.width) {
                        fallbackCoastingToBottom = false
                        scrollController.pause()
                    }
                }.onEnded { value in
                    guard value.translation.height < -abs(value.translation.width),
                          let bottomDistance = scrollController.bottomDistance else { return }
                    if bottomDistance <= ConversationScrollState.bottomTolerance {
                        scrollController.resume()
                        scrollController.requestPosition()
                    } else {
                        let remainingTravel = value.translation.height - value.predictedEndTranslation.height
                        fallbackCoastingToBottom = bottomDistance - remainingTravel <= ConversationScrollState.bottomTolerance
                    }
                })
                .background {
                    FallbackBottomReturnObserver(
                        scrollUI: scrollController.ui,
                        coastingToBottom: $fallbackCoastingToBottom
                    ) {
                        scrollController.resume()
                        scrollController.requestPosition()
                    }
                }
        }
    }
}

private struct FallbackBottomReturnObserver: View {
    let scrollUI: ConversationScrollUIState
    @Binding var coastingToBottom: Bool
    let onReturn: () -> Void

    var body: some View {
        Color.clear
            .frame(width: 0, height: 0)
            .allowsHitTesting(false)
            .onChange(of: scrollUI.isNearBottom) { _, reachedBottom in
                if reachedBottom && coastingToBottom {
                    coastingToBottom = false
                    onReturn()
                }
            }
    }
}

extension JSON {
    fileprivate var chatID: String { self["id"].string }
}

private struct ComposerEffortWave: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.colorScheme) private var colorScheme
    let color: Color
    let isVisible: Bool

    // The ambient wave moves slowly (47-73s periods) under a wide blur, so
    // rendering at 1/4 resolution and 10 fps looks identical while cutting GPU cost dramatically.
    private static let renderScale: CGFloat = 0.25

    var body: some View {
        let moving = isVisible && !reduceMotion && scenePhase == .active
        let dark = colorScheme == .dark
        GeometryReader { proxy in
            let height = min(proxy.size.height, min(320, max(180, proxy.size.height * 0.38)))
            let scaledWidth = max(1, (proxy.size.width * Self.renderScale).rounded(.up))
            let scaledHeight = max(1, (height * Self.renderScale).rounded(.up))
            TimelineView(.animation(minimumInterval: 1.0 / 10, paused: !moving)) { timeline in
                let seconds = moving ? timeline.date.timeIntervalSinceReferenceDate : 0
                Canvas { context, size in
                    let longWave = phase(seconds, period: 61)
                    let shortWave = phase(seconds, period: 47)
                    let swell = phase(seconds, period: 73)

                    context.drawLayer { layer in
                        layer.addFilter(.blur(radius: size.height * 0.08))
                        let wave = contour(in: size) { x in
                            0.40
                                - 0.16 * sin(x * 6.6 + longWave + 0.55)
                                - 0.09 * sin(x * 13.7 - shortWave + 1.4)
                                - 0.04 * sin(swell)
                        }
                        layer.fill(wave, with: .linearGradient(
                            Gradient(colors: [.clear, color.opacity(dark ? 0.29 : 0.17)]),
                            startPoint: CGPoint(x: 0, y: size.height * 0.05),
                            endPoint: CGPoint(x: 0, y: size.height)
                        ))
                    }

                    context.drawLayer { layer in
                        layer.addFilter(.blur(radius: size.height * 0.06))
                        let wave = contour(in: size) { x in
                            0.66
                                - 0.13 * sin(x * 5.4 - swell + 2.5)
                                - 0.07 * sin(x * 14.0 + longWave + 0.4)
                        }
                        layer.fill(wave, with: .linearGradient(
                            Gradient(colors: [.clear, color.opacity(dark ? 0.24 : 0.15)]),
                            startPoint: CGPoint(x: 0, y: size.height * 0.30),
                            endPoint: CGPoint(x: 0, y: size.height)
                        ))
                    }
                }
                .frame(width: scaledWidth, height: scaledHeight)
                .scaleEffect(1 / Self.renderScale, anchor: .bottom)
                .frame(width: proxy.size.width, height: height, alignment: .bottom)
                .clipped()
                .frame(maxHeight: .infinity, alignment: .bottom)
            }
        }
        .ignoresSafeArea(.container, edges: .bottom)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }

    private func phase(_ seconds: TimeInterval, period: TimeInterval) -> Double {
        seconds.truncatingRemainder(dividingBy: period) * 2 * .pi / period
    }

    private func contour(in size: CGSize, crest: (Double) -> Double) -> Path {
        // Extend outside the canvas so the blur softens the crest and keeps the edges filled.
        let inset = size.height * 0.3
        let span = size.width + 2 * inset
        let steps = 40
        let bottom = size.height + inset
        var path = Path()
        path.move(to: CGPoint(x: -inset, y: bottom))
        for step in 0...steps {
            let x = span * CGFloat(step) / CGFloat(steps) - inset
            let y = crest(x / max(1, size.width)) * size.height
            path.addLine(to: CGPoint(x: x, y: y))
        }
        path.addLine(to: CGPoint(x: size.width + inset, y: bottom))
        path.closeSubpath()
        return path
    }
}
