import PhotosUI
import SwiftUI
import UniformTypeIdentifiers
import UIKit

struct ConversationView: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let client: NaroClient
    let inventory: SessionInventory?
    let target: ConversationTarget
    var running: [JSON]
    var pendingBehavior: String
    @Binding var staged: ConversationStaging?
    var refreshRevision: Int
    var showLatestRevision: Int
    let destinationTitle: String
    let canReadAttention: Bool
    let sidebarSwipeEnabled: Bool
    let onSidebarDrag: (ConversationSidebarDrag) -> Void
    let onChooseDestination: () -> Void
    let onChooseProvider: (String) -> Void
    let onSession: (JSON) -> Void
    let onContext: (ConversationContext) -> Void

    let model: ConversationModel
    @FocusState private var composing: Bool
    @State private var activeSheet: ConversationSheet?
    @State private var composerPanel: ComposerPanel?
    @State private var agentActivityScope: [ConversationAgent]?
    @State private var questionDraft = ConversationQuestionDraft()
    @State private var imagePreview: ConversationGallery?
    @State private var photoItems: [PhotosPickerItem] = []
    @State private var choosePhotos = false
    @State private var chooseFiles = false
    @State private var scrollState = ConversationScrollState()
    @State private var bottomPosition: CGFloat?
    @State private var positionRequest = 0
    @State private var search: ConversationStaging?
    @State private var positionedSearch = false
    @State private var viewportHeight: CGFloat = 600
    @State private var contentHeight: CGFloat = 0
    @State private var reviewedFailure: SessionAttention.Failure?
    @State private var shownFailureRunID: String?
    @State private var completionWithoutHistory: String?
    @State private var shownCompletionRunID: String?

    private var followLatest: Bool { scrollState.followLatest }
    private var userScrolling: Bool { scrollState.userScrolling }
    private var bottomDistance: CGFloat? { bottomPosition.map { $0 - viewportHeight } }
    private var latestVisible: Bool {
        bottomDistance.map { $0 <= ConversationScrollState.bottomTolerance } == true && !userScrolling
    }

    private var showsJumpToLatest: Bool {
        !followLatest && contentHeight > viewportHeight && (bottomDistance ?? 0) > ConversationScrollState.bottomTolerance
    }

    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }

    init(
        model: ConversationModel, inventory: SessionInventory? = nil, target: ConversationTarget, running: [JSON], pendingBehavior: String,
        staged: Binding<ConversationStaging?> = .constant(nil), refreshRevision: Int = 0,
        showLatestRevision: Int = 0,
        destinationTitle: String = "",
        canReadAttention: Bool = true,
        sidebarSwipeEnabled: Bool = false,
        onSidebarDrag: @escaping (ConversationSidebarDrag) -> Void = { _ in },
        onChooseDestination: @escaping () -> Void = {},
        onChooseProvider: @escaping (String) -> Void = { _ in },
        onSession: @escaping (JSON) -> Void = { _ in },
        onContext: @escaping (ConversationContext) -> Void = { _ in }
    ) {
        self.client = model.client
        self.model = model
        self.inventory = inventory
        self.target = target
        self.running = running
        self.pendingBehavior = pendingBehavior
        self._staged = staged
        self.refreshRevision = refreshRevision
        self.showLatestRevision = showLatestRevision
        self.destinationTitle = destinationTitle
        self.canReadAttention = canReadAttention
        self.sidebarSwipeEnabled = sidebarSwipeEnabled
        self.onSidebarDrag = onSidebarDrag
        self.onChooseDestination = onChooseDestination
        self.onChooseProvider = onChooseProvider
        self.onSession = onSession
        self.onContext = onContext
    }

    var body: some View {
        transcript
            .environment(client.modelCatalogs)
            .naroSafeAreaBar(edge: .bottom, spacing: 0) {
                VStack(spacing: 0) {
                    agentPill
                    composer
                }
            }
            .foregroundStyle(palette.ink)
            .tint(palette.accent)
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
                            composerPanelView(composerPanel, maxHeight: min(496, max(1, panelBottom - 8)))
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
        .task(id: target.provider) {
            model.setDestination(target)
            model.acceptRunning(running, requestedAt: inventory?.activityRequestedAt)
            consumeStaging()
            await model.load()
        }
        .task(id: model.runID) {
            if let id = model.runID { await model.watch(id) }
        }
        .onChange(of: attentionToRead?.failure, initial: true) { _, failure in
            if let failure { reviewedFailure = failure }
        }
        .task(id: visibleAttention) {
            if let receipt = visibleAttention { await readAttention(receipt) }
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
        .onChange(of: inventory?.activityRequestedAt) { _, requestedAt in
            model.acceptRunning(running, requestedAt: requestedAt)
        }
        .onChange(of: model.helperStore.accessRevision) { _, _ in
            model.clearHelperAuthorization()
            if case .helpers = activeSheet { activeSheet = nil }
        }
        .onChange(of: client.online) { wasOnline, isOnline in
            if !wasOnline && isOnline {
                Task { await model.handleOnlineRecovered() }
            }
        }
        .onChange(of: refreshRevision) { _, _ in Task { await model.loadHistory(refresh: true) } }
        .onChange(of: showLatestRevision) { _, _ in
            search = nil
            positionedSearch = false
            scrollState.resume()
            requestPosition()
        }
        .onChange(of: model.context, initial: true) { _, value in onContext(value) }
        .onChange(of: model.session, initial: true) { _, value in if let value { onSession(value) } }
        .onChange(of: staged) { _, _ in consumeStaging() }
        .onChange(of: composing) { _, focused in if focused { composerPanel = nil } }
        .onChange(of: agentPanelAgents.isEmpty) { _, empty in
            if empty && composerPanel == .agents { composerPanel = nil }
        }
        .onChange(of: activeSheet?.id) { _, id in if id != nil { composerPanel = nil } }
        .onChange(of: model.question?["id"].optionalString) { _, id in
            questionDraft = ConversationQuestionDraft()
            if let id, let request = model.question {
                if activeSheet == nil || activeSheet?.isQuestion == true {
                    composing = false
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
        .sheet(item: $activeSheet, content: sheet)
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

    private var attentionToRead: SessionAttention.Receipt? {
        guard canReadAttention, scenePhase == .active, client.online, !userScrolling,
              followLatest || latestVisible,
              activeSheet == nil, imagePreview == nil, !choosePhotos, !chooseFiles else { return nil }
        var current = target
        current.provider = model.destination.provider
        current.sessionID = model.sessionID
        return inventory?.attention(for: current, runID: model.runID ?? model.snapshot?["id"].optionalString)?.receipt
    }

    private var displayedFailure: SessionAttention.Failure? {
        guard let reviewedFailure else { return nil }
        if liveFailureRunID == reviewedFailure.runID { return nil }
        return reviewedFailure
    }

    private var liveFailureRunID: String? {
        model.snapshot?["error"].optionalString == nil ? nil : model.snapshot?["id"].optionalString
    }

    private var visibleAttention: SessionAttention.Receipt? {
        guard var receipt = attentionToRead else { return nil }
        if let failure = receipt.failure, failure.runID != shownFailureRunID, failure.runID != liveFailureRunID {
            receipt.failure = nil
        }
        if receipt.reply == completionWithoutHistory, completionWithoutHistory != shownCompletionRunID {
            receipt.reply = nil
        }
        return receipt.payload.isEmpty ? nil : receipt
    }

    private func readAttention(_ receipt: SessionAttention.Receipt) async {
        guard let inventory else { return }
        while !Task.isCancelled, visibleAttention == receipt {
            var read = receipt
            if receipt.failure != nil {
                read.reply = nil
            } else if let reply = receipt.reply, shownCompletionRunID != reply {
                switch await model.displayCompletedReply(reply) {
                case .displayed: break
                case .expiredUnbound:
                    completionWithoutHistory = reply
                    return
                case .unavailable: read.reply = nil
                }
            }
            guard !Task.isCancelled, visibleAttention == receipt else { return }
            if !read.payload.isEmpty, latestVisible {
                // The reader may reopen the sidebar after the content has appeared.
                let acknowledgement = Task { await inventory.acknowledge(read) }
                if await acknowledgement.value { return }
            } else if !latestVisible {
                try? await Task.sleep(for: .milliseconds(100))
                continue
            }
            try? await Task.sleep(for: .seconds(2))
        }
    }

    private var transcript: some View {
        let history = model.historyForDisplay
        let snapshot = model.snapshot
        let provider = model.destination.provider
        var lastModel: ConversationTurnModel?
        let historyChanges = historyModelChanges(history, provider: provider, lastModel: &lastModel)
        let turns = snapshot.map(ConversationRunTurns.init)
        let liveChanges = turns?.modelChanges(provider: provider, lastModel: &lastModel) ?? [:]
        let recordedModel = lastModel
        let preview = model.previewModelChange
            ? ConversationTurnModel(model.targetProvider, model.selectedModel).change(from: recordedModel)
            : nil
        let outgoingMessages = model.outgoingMessages
        let earlierUnsent = model.earlierUnsent
        let transcriptIsEmpty = history.isEmpty && snapshot == nil && outgoingMessages.isEmpty && earlierUnsent.isEmpty
            && displayedFailure == nil && completionWithoutHistory == nil
        let loadingTranscript = transcriptIsEmpty && model.showHistoryLoading

        return ScrollViewReader { reader in
            ScrollView {
                VStack(spacing: 0) {
                    VStack(alignment: .leading, spacing: 17) {
                        if transcriptIsEmpty && !loadingTranscript {
                            emptyTranscript(viewportHeight: viewportHeight)
                        }
                        // One measured history container: a nested LazyVStack can
                        // replace the height of long offscreen Markdown replies with
                        // estimates when scrolling in the opposite direction. Its
                        // eager tail then moves underneath the current viewport,
                        // trapping the reader around the lazy/eager boundary. Keep
                        // rows in the same parent as history grows, with real heights.
                        historyMessages(history, modelChanges: historyChanges)
                        if !model.historyWarning.isEmpty {
                            Text(language(model.historyWarning))
                                .font(.footnote)
                                .foregroundStyle(.secondary)
                                .textSelection(.enabled)
                        }
                        ForEach(earlierUnsent) { failed in
                            unsettledMessage(failed.entry, runID: failed.runID)
                        }
                        if let snapshot, let turns {
                            liveTranscript(snapshot, turns: turns, modelChanges: liveChanges)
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
                            .task(id: failure.runID) { shownFailureRunID = failure.runID }
                        }
                        if let completionWithoutHistory {
                            Text(language("回复已完成，原会话未保存。", "Reply complete. The original conversation was not saved.", "返信は完了しました。元の会話は保存されていません。"))
                                .font(.footnote)
                                .foregroundStyle(palette.muted)
                                .task(id: completionWithoutHistory) { shownCompletionRunID = completionWithoutHistory }
                        }
                        ForEach(outgoingMessages) { outgoing in
                            if outgoing.delivery == .sending,
                               let change = ConversationTurnModel(outgoing.targetProvider, outgoing.options["model"]?.optionalString)
                                .change(from: recordedModel) {
                                change
                            }
                            outgoingMessage(outgoing)
                        }
                        if let preview { preview }
                        if let question = model.question {
                            Button {
                                activeSheet = .question(question["id"].string, question)
                            } label: {
                                Label(language("需要你的回答", "Answer requested", "回答が必要です"), systemImage: "questionmark.bubble")
                                    .frame(maxWidth: .infinity)
                            }
                            .naroGlassButton(prominent: true)
                        }
                    }
                    .padding(.horizontal, 16)
                    .padding(.top, 12)
                    .padding(.bottom, 17)
                    .frame(maxWidth: 760)
                    .frame(maxWidth: .infinity)

                    Color.clear
                        .frame(maxWidth: .infinity)
                        .frame(height: 14)
                        .id("conversation-bottom")
                        .background {
                            GeometryReader { anchor in
                                Color.clear.preference(key: ConversationBottomKey.self, value: anchor.frame(in: .named("conversation-scroll")).maxY)
                            }
                        }
                }
                .onGeometryChange(for: CGFloat.self) { proxy in
                    proxy.size.height
                } action: { height in
                    contentHeight = height
                }
                .background {
                    ConversationSidebarSwipe(
                        enabled: sidebarSwipeEnabled && composerPanel == nil && activeSheet == nil
                            && imagePreview == nil && !choosePhotos && !chooseFiles,
                        onDrag: onSidebarDrag
                    )
                }
            }
            .modifier(ConversationScrollAnchor())
            .naroSoftScrollEdges(.all)
            .accessibilityIdentifier("conversation.transcript")
            .coordinateSpace(name: "conversation-scroll")
            .scrollDismissesKeyboard(.interactively)
            .onGeometryChange(for: CGFloat.self) { proxy in
                proxy.size.height
            } action: { height in
                viewportHeight = height
            }
            .refreshable {
                if model.sessionID != nil { await model.loadHistory(refresh: true) }
                else { await model.loadModels(refresh: true) }
            }
            .modifier(ConversationUserScrollTracker(
                bottomDistance: bottomDistance,
                onBegin: { offset in
                    scrollState.beginInteraction(offset: offset)
                    positionRequest += 1 // Cancel any follow request queued before this touch.
                },
                onEnd: { offset in
                    // The bottom marker and viewport share a coordinate space that already excludes the bars.
                    scrollState.endInteraction(offset: offset, distanceFromBottom: bottomDistance ?? .infinity)
                    if followLatest { requestPosition() }
                },
                onFallbackDrag: {
                    scrollState.pause()
                    positionRequest += 1
                },
                onFallbackReturn: {
                    scrollState.resume()
                    requestPosition()
                }
            ))
            .onPreferenceChange(ConversationBottomKey.self) { position in
                bottomPosition = position
            }
            .overlay {
                if loadingTranscript {
                    ProgressView().controlSize(.small)
                        .accessibilityLabel(language("正在读取原会话…"))
                        .accessibilityIdentifier("conversation.historyLoading")
                        .allowsHitTesting(false)
                }
            }
            .overlay(alignment: .bottomTrailing) {
                if !transcriptIsEmpty && showsJumpToLatest {
                    Button {
                        search = nil
                        scrollState.resume()
                        withAnimation(.snappy) { scrollToLatest(reader) }
                    } label: {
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
            // Bottom-distance changes must not animate the growing transcript's
            // layout or its automatic scroll correction.
            .onChange(of: model.historyForDisplay, initial: true) { _, _ in requestPosition() }
            .onChange(of: model.snapshot) { _, _ in requestPosition() }
            .onChange(of: displayedFailure) { _, _ in requestPosition() }
            .onChange(of: completionWithoutHistory) { _, _ in requestPosition() }
            .onChange(of: model.outgoingMessages.map(\.delivery)) { _, _ in requestPosition() }
            .onChange(of: search) { _, _ in requestPosition() }
            .onChange(of: viewportHeight) { _, _ in requestPosition() }
            .onChange(of: contentHeight) { _, _ in requestPosition() }
            .task(id: positionRequest) {
                // Let this layout pass settle and collapse concurrent model/height
                // notifications into one scroll, never a second anchoring mechanism.
                await Task.yield()
                guard !Task.isCancelled, !userScrolling else { return }
                position(reader)
            }
        }
    }

    private func emptyTranscript(viewportHeight: CGFloat) -> some View {
        VStack(alignment: .leading, spacing: 9) {
            if let preview = model.session?["preview"].optionalString, !preview.isEmpty {
                Text(preview).foregroundStyle(.secondary).textSelection(.enabled)
            } else if model.newConversation {
                newConversationWelcome
                    .frame(maxWidth: 408)
                    .frame(maxWidth: .infinity)
                    .padding(.top, viewportHeight < 260 ? 8 : min(76, viewportHeight * 0.12))
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.vertical, model.newConversation ? 6 : 16)
    }

    private var newConversationWelcome: some View {
        VStack(alignment: .leading, spacing: 18) {
            HStack(spacing: 12) {
                Image("Brand")
                    .resizable()
                    .frame(width: 40, height: 40)
                    .clipShape(.rect(cornerRadius: 11, style: .continuous))
                    .shadow(color: palette.accent.opacity(colorScheme == .dark ? 0.28 : 0.16), radius: 12, y: 4)
                    .accessibilityHidden(true)
                Text(language("新建会话"))
                    .font(.title.weight(.bold))
                    .accessibilityAddTraits(.isHeader)
            }
            .padding(.bottom, 2)
            VStack(alignment: .leading, spacing: 8) {
                welcomeLabel(language("工作目录"))
                destinationButton
            }
            VStack(alignment: .leading, spacing: 8) {
                welcomeLabel(language("引擎"))
                engineChoices
            }
        }
        .disabled(model.submitting)
    }

    private func welcomeLabel(_ title: String) -> some View {
        Text(title)
            .font(.footnote.weight(.semibold))
            .foregroundStyle(palette.muted)
            .padding(.leading, 4)
    }

    private var destinationButton: some View {
        let name = destinationTitle.isEmpty ? SessionInventory.folderName(model.cwd) : destinationTitle
        return Button {
            composing = false
            onChooseDestination()
        } label: {
            HStack(spacing: 10) {
                Image(systemName: "folder.fill")
                    .font(.subheadline)
                    .foregroundStyle(palette.accent)
                Text(name.isEmpty ? language("选择项目或文件夹") : name)
                    .font(.subheadline.weight(.medium))
                    .foregroundStyle(name.isEmpty ? palette.muted : palette.ink)
                    .lineLimit(1)
                Spacer(minLength: 0)
                Image(systemName: "chevron.up.chevron.down")
                    .font(.caption2.weight(.semibold))
                    .foregroundStyle(palette.muted)
            }
            .padding(.horizontal, 16)
            .frame(minHeight: 48)
            .naroGlass(
                in: RoundedRectangle(cornerRadius: 16, style: .continuous),
                interactive: true,
                fallbackFill: palette.paper,
                fallbackStroke: palette.line
            )
            .contentShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(language("工作目录"))
        .accessibilityValue(name.isEmpty ? language("选择项目或文件夹") : name)
        .accessibilityIdentifier("conversation.destination")
    }

    private var engineChoices: some View {
        Picker(language("引擎"), selection: Binding(get: { model.destination.provider }, set: onChooseProvider)) {
            ForEach(SessionInventory.providers, id: \.self) { provider in
                Text(SessionInventory.providerName(provider))
                    .tag(provider)
                    .accessibilityIdentifier("conversation.engine." + provider)
            }
        }
        .pickerStyle(.segmented)
        .controlSize(.large)
    }

    @ViewBuilder
    private var smartTeamsFeatureBar: some View {
        let enabled = model.displayedHelperAuthorization?.enabled == true
        if enabled {
            let profiles = model.displayedHelperAuthorization?.profiles ?? []
            HStack(spacing: 8) {
                Button {
                    composing = false
                    composerPanel = nil
                    activeSheet = .helpers
                } label: {
                    HStack(spacing: 6) {
                        ConversationTeamMark(size: 14)
                            .foregroundStyle(palette.accent)
                        Text(language("智能团队", "Smart Teams", "スマートチーム"))
                            .font(.system(size: 12.5, weight: .semibold))
                            .foregroundStyle(palette.accent)
                        ScrollView(.horizontal, showsIndicators: false) {
                            HStack(spacing: 4) {
                                ForEach(profiles.prefix(4)) { profile in
                                    Text(profile.displayName)
                                        .font(.system(size: 11, weight: .medium))
                                        .foregroundStyle(palette.ink)
                                        .lineLimit(1)
                                        .padding(.horizontal, 7)
                                        .padding(.vertical, 2)
                                        .background(palette.paper, in: Capsule())
                                        .overlay {
                                            Capsule().strokeBorder(palette.tintLine, lineWidth: 0.5)
                                        }
                                }
                                if profiles.count > 4 {
                                    Text("+\(profiles.count - 4)")
                                        .font(.system(size: 11, weight: .medium))
                                        .foregroundStyle(palette.muted)
                                }
                            }
                        }
                        Text(language("管理", "Edit", "管理"))
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundStyle(palette.accent)
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("conversation.helpers.strip")

                Button {
                    composing = false
                    composerPanel = nil
                    Task { try? await model.disableHelpers() }
                } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(palette.muted)
                        .frame(width: 24, height: 24)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(language("关闭智能团队", "Disable Smart Teams", "スマートチームをオフ"))
                .accessibilityIdentifier("conversation.helpers.toggle")
            }
            .padding(.horizontal, 10)
            .frame(maxWidth: .infinity, minHeight: 34)
            .background(palette.tint, in: RoundedRectangle(cornerRadius: 11, style: .continuous))
            .overlay {
                RoundedRectangle(cornerRadius: 11, style: .continuous)
                    .strokeBorder(palette.tintLine, lineWidth: 0.5)
            }
            .frame(maxWidth: 736)
            .padding(.horizontal, 12)
            .frame(maxWidth: .infinity)
            .padding(.top, 4)
            .padding(.bottom, 2)
        }
    }

    private var smartTeamsToolbarButton: some View {
        let enabled = model.displayedHelperAuthorization?.enabled == true
        let count = max(model.displayedHelperAuthorization?.profiles.count ?? 0, 1)
        return Button {
            composing = false
            composerPanel = nil
            activeSheet = .helpers
        } label: {
            HStack(spacing: 3) {
                ConversationTeamMark()
                if enabled {
                    Text("\(count)")
                        .font(.system(size: 12, weight: .semibold))
                }
            }
            .foregroundStyle(enabled ? palette.accent : palette.muted)
            .padding(.horizontal, enabled ? 8 : 0)
            .frame(minWidth: 34, minHeight: 34)
            .background(
                enabled ? palette.tint : Color.clear,
                in: RoundedRectangle(cornerRadius: 10, style: .continuous)
            )
            .overlay {
                if enabled {
                    RoundedRectangle(cornerRadius: 10, style: .continuous)
                        .strokeBorder(palette.tintLine, lineWidth: 0.5)
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(language("智能团队", "Smart Teams", "スマートチーム"))
        .accessibilityIdentifier("conversation.helpers")
    }

    private var composer: some View {
        @Bindable var model = model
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
            TextField(
                language("消息", "Message", "メッセージ"),
                text: $model.draft.text,
                prompt: Text(language("输入消息…", "Enter a message…", "メッセージを入力…"))
                    .foregroundColor(palette.placeholder),
                axis: .vertical
            )
                .foregroundStyle(palette.ink)
                .font(.system(size: 16))
                .lineLimit(2...5)
                .focused($composing)
                .padding(.horizontal, 8)
                .padding(.top, 12)
                .padding(.bottom, 11)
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
        .padding(.horizontal, 10)
        .padding(.top, 6)
        .padding(.bottom, 6)
        .frame(maxWidth: 736)
        .naroGlass(
            in: RoundedRectangle(cornerRadius: 26, style: .continuous),
            tint: composing || composerPanel != nil ? palette.accent.opacity(colorScheme == .dark ? 0.08 : 0.04) : nil,
            fallbackFill: palette.paper,
            fallbackStroke: composing || composerPanel != nil ? palette.tintLine : palette.line
        )
        .anchorPreference(key: ConversationComposerBounds.self, value: .bounds) { .init(composer: $0) }
        .padding(.horizontal, 12)
        .frame(maxWidth: .infinity)
        .padding(.top, 4)
        .padding(.bottom, 6)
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
                .frame(width: 34, height: 34)
                .background(pillFill, in: Circle())
                .frame(width: 34, height: 44)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(model.permissionLoading)
        .accessibilityLabel(permission.accessibilityLabel)
        .accessibilityIdentifier("conversation.permissions")
    }

    private enum ComposerPanel { case models, permissions, agents }

    private var agentPanelAgents: [ConversationAgent] {
        if composerPanel == .agents, let scope = agentActivityScope {
            return scope.map { ConversationAgent.current($0, in: model) }
        }
        return ConversationAgent.forComposer(in: model)
    }

    @ViewBuilder
    private var agentPill: some View {
        let team = ConversationAgent.forComposer(in: model)
        let agents = team.isEmpty ? agentPanelAgents : team
        if !agents.isEmpty {
            let expanded = composerPanel == .agents
            Button {
                agentActivityScope = nil
                togglePanel(.agents)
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

    private func togglePanel(_ panel: ComposerPanel) {
        composing = false
        composerPanel = composerPanel == panel ? nil : panel
    }

    @ViewBuilder private func composerPanelView(_ panel: ComposerPanel, maxHeight: CGFloat) -> some View {
        switch panel {
        case .models:
            ConversationModelPanel(model: model, maxHeight: maxHeight, onDismiss: { composerPanel = nil })
        case .permissions:
            ConversationPermissionPanel(model: model, maxHeight: maxHeight, onDismiss: { composerPanel = nil })
        case .agents:
            ConversationAgentPanel(agents: agentPanelAgents, maxHeight: maxHeight, onDismiss: { composerPanel = nil }) { agent in
                composerPanel = nil
                activeSheet = .agent(agent)
            }
        }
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
                paste(providers)
            }
            .labelStyle(.titleAndIcon)
            Button {
                composing = false
                activeSheet = .setup
            } label: {
                Label(language("会话配置", "Session setup", "セッション設定"), systemImage: "slider.horizontal.3")
            }
        } label: {
            Image(systemName: "plus")
                .font(.system(size: 16, weight: .semibold))
                .foregroundStyle(palette.ink)
                .frame(width: 34, height: 34)
                .background(palette.ink.opacity(colorScheme == .dark ? 0.10 : 0.06), in: Circle())
                .frame(width: 34, height: 44)
                .contentShape(Rectangle())
        }
        .accessibilityLabel(language("附件与会话配置", "Attachments and setup", "添付ファイルと設定"))
        .accessibilityIdentifier("conversation.attach")
    }

    private var modelButton: some View {
        let fallback = model.modelsLoading
            ? language("正在读取模型…")
            : (model.needsModelReselect != nil ? language("请重新选择模型") : language("选择模型"))
        let title = model.currentModel?["label"].optionalString ?? model.selectedModel ?? fallback
        let effort = model.currentModel?["reasoning_efforts"].array.first {
            $0["id"].string == model.effectiveEffort
        }?["label"].optionalString
        let summary = [title, effort.map { language($0) }].compactMap { $0 }.joined(separator: " · ")
        let expanded = composerPanel == .models
        return Button {
            togglePanel(.models)
        } label: {
            HStack(spacing: 4) {
                Text(summary)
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
            .frame(height: 34)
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
        let foreground = stop ? palette.danger : (model.canSend ? palette.onAccent : palette.muted)
        let background = stop
            ? palette.danger.opacity(colorScheme == .dark ? 0.24 : 0.16)
            : (model.canSend ? palette.accent : palette.ink.opacity(colorScheme == .dark ? 0.10 : 0.06))
        return Button {
            composerPanel = nil
            if stop {
                Task { await model.stop() }
            } else {
                composing = false
                search = nil
                scrollState.resume()
                Task { await model.send(behavior: pendingBehavior) }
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
                if model.canSend && !stop {
                    Circle()
                        .strokeBorder(.white.opacity(colorScheme == .dark ? 0.22 : 0.35), lineWidth: 0.75)
                }
            }
            .frame(width: 36, height: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(inProgress || (!stop && !model.canSend))
        .accessibilityLabel(language(stop ? "停止" : "发送"))
        .accessibilityIdentifier(stop ? "conversation.stop" : "conversation.send")
        .keyboardShortcut(stop ? nil : KeyboardShortcut(.return, modifiers: .command))
    }

    private var draftImages: some View {
        ScrollView(.horizontal) {
            HStack(spacing: 8) {
                ForEach(model.draft.images) { item in
                    let reference = ConversationImageReference(item)
                    ZStack(alignment: .topTrailing) {
                        Button {
                            showImage(reference, in: model.draft.images.map(ConversationImageReference.init))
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
                    ProgressView()
                        .controlSize(.mini)
                        .padding(.top, 2)
                        .accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: 3) {
                        let activity = snapshot["activity"].string
                        Text(language(activity.isEmpty ? "正在回复" : activity))
                            .font(.footnote)
                            .foregroundStyle(palette.muted)
                            .accessibilityIdentifier("conversation.activity")
                        if model.runID == turns.runID, let start = model.turnClockStartedAt {
                            TimelineView(.periodic(from: .now, by: 1)) { _ in
                                elapsedText(Int(start.duration(to: .now).components.seconds), running: true)
                            }
                        }
                    }
                }
            } else if stopped || elapsed != nil {
                HStack(spacing: 8) {
                    if stopped {
                        Text(language("已停止"))
                            .font(.footnote)
                            .foregroundStyle(palette.muted)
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
            let attachments: [JSON] = runImages(runID, entry: entry).map { image in
                ["name": .text(image.name), "url": image.path.map(JSON.text) ?? .null]
            }
            if let modelChange { modelChange }
            message([
                "role": "user",
                "text": entry["prompt"],
                "local_files": entry["local_files"],
                "attachments": .list(attachments)
            ], delivery: delivery)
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
            model.editOutgoing(outgoing)
            composing = true
        }
        let onRetry: (() -> Void)? = delivery.activity == .sending || model.submitting || model.stopping ? nil : {
            Task { await model.retryOutgoing(outgoing, behavior: pendingBehavior) }
        }
        let files: [JSON] = outgoing.followUpRunID == nil ? outgoing.draft.setup.fileList.map {
            ["name": .text(URL(fileURLWithPath: $0).lastPathComponent), "directory": false]
        } : []
        return message(["role": "user", "text": .text(outgoing.draft.prompt), "local_files": .list(files)],
                       delivery: delivery, localImages: images, onEdit: onEdit, onRetry: onRetry)
    }

    private func message(
        _ entry: JSON, searchTerm: String? = nil, running: Bool = false,
        delivery: ConversationDeliveryNotice? = nil, localImages: [ConversationImageReference] = [],
        onEdit: (() -> Void)? = nil, onRetry: (() -> Void)? = nil
    ) -> some View {
        ConversationMessage(
            client: client, entry: entry, searchTerm: searchTerm, isRunning: running,
            localImages: localImages, delivery: delivery,
            onEdit: onEdit, onRetry: onRetry,
            findAgent: { ConversationAgent.find($0, in: model) },
            onAgentActivity: { agents in
                composing = false
                agentActivityScope = agents
                composerPanel = .agents
            },
            onImage: { showImage($0) },
            onFile: { path in
                composing = false
                activeSheet = .file(path)
            }
        )
    }

    private func queueRow(_ entry: JSON, runID: String) -> some View {
        let id = entry["id"].string
        let waiting = entry["delivery"].string == "pending"
        let steering = entry["mode"].string == "steer"
        let status = waiting ? (steering ? "正在引导" : "队列中") : (steering ? "引导未确认" : "未发送")
        let entryProvider = entry["provider"].optionalString ?? model.activeRunProvider
        let entryModel = entry["model"].optionalString
        let canSteer = entryProvider == model.activeRunProvider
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
            let images = runImages(runID, entry: entry)
            if !images.isEmpty {
                ConversationImageStrip(client: client, references: images, anchor: .trailing) { showImage($0) }
            }
            Text(detail)
                .font(.footnote)
                .foregroundStyle(waiting ? Color.secondary : Color.orange)
            if waiting, !steering, model.runID != nil, !model.stopping {
                HStack {
                    Button(language("撤回修改")) {
                        Task {
                            await model.withdraw(id)
                            if model.draft.withdrawn { composing = true }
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
                composing = false
                activeSheet = .approval(approval, snapshot["active_permission_mode"]["label"].optionalString)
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

    @ViewBuilder
    private func sheet(_ sheet: ConversationSheet) -> some View {
        switch sheet {
        case .setup:
            ConversationSetupSheet(model: model, inventory: inventory)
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
            ConversationCollaborationView(store: model.helperStore, selection: model.helperSelection)
        }
    }

    private func consumeStaging() {
        guard let value = staged else { return }
        staged = nil
        if value.showTurnID != nil || value.searchTerm != nil {
            search = value
            positionedSearch = false
            scrollState.pause()
        }
        if value.showSetup {
            composing = false
            activeSheet = .setup
        } else if value.prompt != nil {
            composing = true
        }
        Task {
            await model.stage(value)
            if value.showTurnID != nil || value.searchTerm != nil { await model.loadHistory() }
        }
    }

    private func historyID(_ index: Int) -> String { "history-\(index)" }

    private func historyMessages(_ history: [JSON], modelChanges: [Int: ConversationModelChange]) -> some View {
        ForEach(history.indices, id: \.self) { index in
            let entry = history[index]
            if let change = modelChanges[index] { change }
            message(entry, searchTerm: highlight(for: entry))
                .id(historyID(index))
        }
    }

    private func historyModelChanges(
        _ history: [JSON], provider: String, lastModel: inout ConversationTurnModel?
    ) -> [Int: ConversationModelChange] {
        var changes: [Int: ConversationModelChange] = [:]
        for (index, entry) in history.enumerated() {
            let role = entry["role"].string
            if role == "assistant", index > 0, history[index - 1]["role"].string == "user" { continue }
            let next = index + 1
            let reply: JSON? = role == "user" && next < history.count && history[next]["role"].string == "assistant"
                ? history[next] : nil
            let engine = reply?["provider"].optionalString ?? entry["provider"].optionalString ?? provider
            let identity = ConversationTurnModel(engine, reply?["model"].optionalString, fallback: entry["model"].optionalString)
            changes[index] = identity.record(after: &lastModel)
        }
        return changes
    }

    private func highlight(for entry: JSON) -> String? {
        guard let search, search.showTurnID == nil || entry["turn_id"].optionalString == search.showTurnID else { return nil }
        return search.searchTerm
    }

    private func requestPosition() {
        guard !userScrolling, followLatest || (search != nil && !positionedSearch) else { return }
        positionRequest += 1
    }

    private func position(_ reader: ScrollViewProxy) {
        guard !userScrolling, !model.newConversation || !model.outgoingMessages.isEmpty else { return }
        if let search, !positionedSearch {
            let matches = model.history.indices.filter { index in
                search.showTurnID == nil || model.history[index]["turn_id"].optionalString == search.showTurnID
            }
            let best = matches.first {
                guard let term = search.searchTerm, !term.isEmpty else { return false }
                return model.history[$0]["text"].string.localizedCaseInsensitiveContains(term)
            } ?? matches.first
            if let best {
                positionedSearch = true
                scrollState.pause()
                reader.scrollTo(historyID(best), anchor: .center)
            }
        } else if followLatest, let bottomDistance, bottomDistance > 1 {
            var transaction = Transaction()
            transaction.disablesAnimations = true
            withTransaction(transaction) { scrollToLatest(reader) }
        }
    }

    private func scrollToLatest(_ reader: ScrollViewProxy) {
        // An explicit anchor pins long threads to the end instead of merely revealing the
        // sentinel's estimated frame. Leave short threads at the top.
        let anchor: UnitPoint? = contentHeight > viewportHeight ? .bottom : nil
        reader.scrollTo("conversation-bottom", anchor: anchor)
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
            images += runImages(failed.runID, entry: failed.entry)
        }
        if let snapshot = model.snapshot {
            let turns = ConversationRunTurns(snapshot)
            images += runImages(turns.runID, entry: snapshot)
            if let reply = turns.reply() { images += ConversationImageReference.inMessage(reply) }
            for entry in turns.sent {
                images += runImages(turns.runID, entry: entry)
                if let reply = turns.reply(after: entry["id"].optionalString) {
                    images += ConversationImageReference.inMessage(reply)
                }
            }
            for entry in turns.unsettled + turns.queued {
                images += runImages(turns.runID, entry: entry)
            }
        }
        for outgoing in model.outgoingMessages {
            images += outgoing.draft.images.map(ConversationImageReference.init)
        }
        return images
    }

    private func runImages(_ id: String, entry: JSON) -> [ConversationImageReference] {
        entry["images"].array.enumerated().map { index, name in
            ConversationImageReference(
                name: name.string,
                path: "/api/runs/\(NaroClient.segment(id))/images/\(entry["image_start"].int + index)"
            )
        }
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
        let ext = UIImage.naroImageExtension(source)
        let prepared = await Task.detached(priority: .userInitiated) {
            ConversationAttachmentImage.prepare(source, originalExtension: ext)
        }.value
        guard !Task.isCancelled else { return }
        guard model.draft.images.count < 4 else {
            model.notice = "最多可以附加四张图片。"
            return
        }
        guard let (data, format) = prepared, UIImage(data: data) != nil else {
            model.notice = "请选择 PNG、JPEG、GIF 或 WebP 图片。"
            return
        }
        guard model.draft.images.reduce(data.count, { $0 + $1.data.count }) <= 12 * 1024 * 1024 else {
            model.notice = "图片总大小不能超过 12 MiB。"
            return
        }
        let stem = name.map { ($0 as NSString).deletingPathExtension } ?? "image"
        let acceptedName = format == ext ? name ?? "image.\(format)" : "\(stem).\(format)"
        model.draft.images.append(ConversationImage(name: acceptedName, data: data))
        model.notice = ""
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

private enum ConversationSheet: Identifiable {
    case setup, helpers, helperActivity, question(String, JSON), file(String), agent(ConversationAgent)
    case approval(JSON, String?)

    var isQuestion: Bool {
        if case .question = self { return true }
        return false
    }

    var id: String {
        switch self {
        case .setup: "setup"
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
                // ScrollViewReader is the sole owner of following. Changing a
                // system size-change anchor while dragging fights its corrections.
                .defaultScrollAnchor(nil, for: .sizeChanges)
                .defaultScrollAnchor(.top, for: .alignment)
        } else {
            content
        }
    }
}

private struct ConversationUserScrollTracker: ViewModifier {
    let bottomDistance: CGFloat?
    let onBegin: (Double) -> Void
    let onEnd: (Double) -> Void
    let onFallbackDrag: () -> Void
    let onFallbackReturn: () -> Void
    @State private var fallbackCoastingToBottom = false

    func body(content: Content) -> some View {
        if #available(iOS 18, *) {
            content
                .onScrollPhaseChange { _, phase, context in
                    let geometry = context.geometry
                    switch phase {
                    case .tracking, .interacting:
                        // Pause on touch-down, not after a per-frame delta passes
                        // an arbitrary threshold. Keep it paused during inertia.
                        onBegin(geometry.contentOffset.y)
                    case .idle:
                        onEnd(geometry.contentOffset.y)
                    default:
                        break
                    }
                }
        } else {
            content
                .simultaneousGesture(DragGesture(minimumDistance: 3).onChanged { value in
                    if abs(value.translation.height) > abs(value.translation.width) {
                        fallbackCoastingToBottom = false
                        onFallbackDrag()
                    }
                }.onEnded { value in
                    guard value.translation.height < -abs(value.translation.width), let bottomDistance else { return }
                    if bottomDistance <= ConversationScrollState.bottomTolerance {
                        onFallbackReturn()
                    } else {
                        let remainingTravel = value.translation.height - value.predictedEndTranslation.height
                        fallbackCoastingToBottom = bottomDistance - remainingTravel <= ConversationScrollState.bottomTolerance
                    }
                })
                .onChange(of: (bottomDistance ?? .infinity) <= ConversationScrollState.bottomTolerance) { _, reachedBottom in
                    if reachedBottom && fallbackCoastingToBottom {
                        fallbackCoastingToBottom = false
                        onFallbackReturn()
                    }
                }
        }
    }
}

extension JSON {
    fileprivate var chatID: String { self["id"].string }
}

private extension UIImage {
    static func naroImageExtension(_ data: Data) -> String? {
        let header = [UInt8](data.prefix(12))
        if header.starts(with: [137, 80, 78, 71, 13, 10, 26, 10]) { return "png" }
        if header.starts(with: [255, 216, 255]) { return "jpg" }
        if header.starts(with: [71, 73, 70, 56]) { return "gif" }
        if header.count == 12, header.starts(with: [82, 73, 70, 70]),
           Array(header.suffix(4)) == [87, 69, 66, 80] { return "webp" }
        return nil
    }
}
