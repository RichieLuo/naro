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
    let destinationTitle: String
    let sidebarSwipeEnabled: Bool
    let onSidebarDrag: (ConversationSidebarDrag) -> Void
    let onChooseDestination: () -> Void
    let onChooseProvider: (String) -> Void
    let onSession: (JSON) -> Void
    let onContext: (ConversationContext) -> Void

    @State private var model: ConversationModel
    @FocusState private var composing: Bool
    @State private var activeSheet: ConversationSheet?
    @State private var composerPanel: ComposerPanel?
    @State private var questionDraft = ConversationQuestionDraft()
    @State private var imagePreview: ConversationGallery?
    @State private var photoItems: [PhotosPickerItem] = []
    @State private var choosePhotos = false
    @State private var chooseFiles = false
    @State private var followLatest = true
    @State private var showJump = false
    @State private var search: ConversationStaging?
    @State private var positionedSearch = false
    @State private var viewportHeight: CGFloat = 600
    @State private var contentHeight: CGFloat = 0
    @State private var selectedProvider: String
    @State private var userScrolling = false

    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }

    init(
        client: NaroClient, inventory: SessionInventory? = nil, target: ConversationTarget, running: [JSON], pendingBehavior: String,
        staged: Binding<ConversationStaging?> = .constant(nil), refreshRevision: Int = 0,
        destinationTitle: String = "",
        sidebarSwipeEnabled: Bool = false,
        onSidebarDrag: @escaping (ConversationSidebarDrag) -> Void = { _ in },
        onChooseDestination: @escaping () -> Void = {},
        onChooseProvider: @escaping (String) -> Void = { _ in },
        onChange: @escaping () async -> Void = {},
        onLiveActivity: @escaping (ConversationLiveActivityEvent) -> Void = { _ in },
        onSession: @escaping (JSON) -> Void = { _ in },
        onContext: @escaping (ConversationContext) -> Void = { _ in }
    ) {
        self.client = client
        self.inventory = inventory
        self.target = target
        self.running = running
        self.pendingBehavior = pendingBehavior
        self._staged = staged
        self.refreshRevision = refreshRevision
        self.destinationTitle = destinationTitle
        self.sidebarSwipeEnabled = sidebarSwipeEnabled
        self.onSidebarDrag = onSidebarDrag
        self.onChooseDestination = onChooseDestination
        self.onChooseProvider = onChooseProvider
        self.onSession = onSession
        self.onContext = onContext
        _selectedProvider = State(initialValue: target.provider)
        _model = State(initialValue: ConversationModel(
            client: client, target: target, onChange: onChange, onLiveActivity: onLiveActivity
        ) {
            guard UIApplication.shared.applicationState == .active else { return }
            UINotificationFeedbackGenerator().notificationOccurred(.success)
        })
    }

    var body: some View {
        transcript
            .naroSafeAreaBar(edge: .bottom, spacing: 0) {
                composer
            }
            .foregroundStyle(palette.ink)
            .tint(palette.accent)
            .overlayPreferenceValue(ConversationComposerBounds.self) { anchor in
                if let composerPanel, let anchor {
                    GeometryReader { proxy in
                        let bounds = proxy[anchor]
                        let panelBottom = max(0, bounds.minY - 10)
                        ZStack(alignment: .topLeading) {
                            Color.clear
                                .frame(height: bounds.minY)
                                .contentShape(Rectangle())
                                .onTapGesture { self.composerPanel = nil }
                                .accessibilityHidden(true)
                            composerPanelView(composerPanel, maxHeight: min(496, max(1, panelBottom - 8)))
                                .frame(width: composerPanel == .models ? bounds.width : min(280, bounds.width))
                                .frame(height: panelBottom, alignment: .bottom)
                                .offset(x: bounds.minX)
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
            model.acceptRunning(running)
            consumeStaging()
            await model.load()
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
            if selectedProvider != value.provider { selectedProvider = value.provider }
            model.setDestination(value)
        }
        .onChange(of: running) { _, value in model.acceptRunning(value) }
        .onChange(of: client.online) { wasOnline, isOnline in
            if !wasOnline && isOnline {
                Task { await model.handleOnlineRecovered() }
            }
        }
        .onChange(of: refreshRevision) { _, _ in Task { await model.loadHistory(refresh: true) } }
        .onChange(of: model.context, initial: true) { _, value in onContext(value) }
        .onChange(of: model.session, initial: true) { _, value in if let value { onSession(value) } }
        .onChange(of: staged) { _, _ in consumeStaging() }
        .onChange(of: composing) { _, focused in if focused { composerPanel = nil } }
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
                            addImage(data, name: nil)
                        }
                    } catch { model.report(error) }
                }
            }
        }
        .fileImporter(isPresented: $chooseFiles, allowedContentTypes: [.image], allowsMultipleSelection: true) { result in
            do {
                for url in try result.get() {
                    let access = url.startAccessingSecurityScopedResource()
                    defer { if access { url.stopAccessingSecurityScopedResource() } }
                    let values = try url.resourceValues(forKeys: [.fileSizeKey])
                    if let size = values.fileSize, size > 12 * 1024 * 1024 {
                        model.notice = "图片总大小不能超过 12 MiB。"
                        continue
                    }
                    addImage(try Data(contentsOf: url), name: url.lastPathComponent)
                }
            } catch { model.report(error) }
        }
    }

    private var transcript: some View {
        ScrollViewReader { reader in
            ScrollView {
                VStack(spacing: 0) {
                    VStack(alignment: .leading, spacing: 17) {
                        let history = model.historyForDisplay
                        if history.isEmpty, model.snapshot == nil, model.outgoingMessages.isEmpty, model.earlierUnsent.isEmpty {
                            emptyTranscript(viewportHeight: viewportHeight)
                        }
                        // Measure the latest exchange and the active turn together. Estimating a
                        // new bubble from tall history rows can put the scroll target past the text.
                        let older = history.indices.dropLast(2)
                        if !older.isEmpty {
                            LazyVStack(alignment: .leading, spacing: 17) {
                                historyMessages(history, at: older)
                            }
                        }
                        historyMessages(history, at: history.indices.suffix(2))
                        if !model.historyWarning.isEmpty {
                            Text(language(model.historyWarning))
                                .font(.footnote)
                                .foregroundStyle(.secondary)
                                .textSelection(.enabled)
                        }
                        ForEach(model.earlierUnsent) { failed in
                            unsettledMessage(failed.entry, runID: failed.runID)
                        }
                        if let snapshot = model.snapshot { liveTranscript(snapshot) }
                        ForEach(model.outgoingMessages) { outgoing in
                            outgoingMessage(outgoing)
                        }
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
            .modifier(ConversationScrollAnchor(followLatest: followLatest && search == nil && !model.newConversation))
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
            .modifier(ConversationUserScrollTracker(userScrolling: $userScrolling) {
                followLatest = false
                showJump = true
            })
            .onPreferenceChange(ConversationBottomKey.self) { position in
                guard let position else { return }
                let distance = position - viewportHeight
                showJump = distance > 110
                if search == nil, distance < 26 { followLatest = true }
            }
            .overlay(alignment: .bottomTrailing) {
                if showJump && !model.newConversation {
                    Button {
                        search = nil
                        followLatest = true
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
            .animation(reduceMotion ? nil : .snappy(duration: 0.24), value: showJump)
            .onChange(of: model.historyForDisplay, initial: true) { _, _ in position(reader) }
            .onChange(of: model.snapshot) { _, _ in position(reader) }
            .onChange(of: model.outgoingMessages.map(\.delivery)) { _, _ in position(reader) }
            .onChange(of: search) { _, _ in position(reader) }
            .onChange(of: viewportHeight) { _, _ in if followLatest { position(reader) } }
            .onChange(of: contentHeight) { _, _ in
                // Lazy rows settle after the history update; keep following their actual layout,
                // but never pull someone away from a search result or a manual scroll.
                if followLatest, search == nil, !userScrolling { position(reader) }
            }
        }
    }

    private func emptyTranscript(viewportHeight: CGFloat) -> some View {
        VStack(alignment: .leading, spacing: 9) {
            if model.historyLoading || model.runID != nil {
                ProgressView().controlSize(.small)
                    .accessibilityLabel(language("正在读取原会话…"))
            } else if let preview = model.session?["preview"].optionalString, !preview.isEmpty {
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
            Button {
                composing = false
                activeSheet = .setup
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: "slider.horizontal.3")
                        .font(.caption.weight(.semibold))
                    Text(language("更多设置"))
                        .font(.footnote.weight(.medium))
                    Image(systemName: "chevron.right")
                        .font(.caption2.weight(.semibold))
                        .foregroundStyle(palette.muted)
                }
                .foregroundStyle(palette.ink)
                .padding(.horizontal, 14)
                .frame(minHeight: 40)
                .naroGlass(
                    in: Capsule(),
                    interactive: true,
                    fallbackFill: palette.soft,
                    fallbackStroke: palette.line
                )
                .contentShape(Capsule())
            }
            .buttonStyle(.plain)
            .padding(.top, 2)
            .accessibilityIdentifier("conversation.setup")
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
        Picker(language("引擎"), selection: $selectedProvider) {
            ForEach(SessionInventory.providers, id: \.self) { provider in
                Text(SessionInventory.providerName(provider))
                    .tag(provider)
                    .accessibilityIdentifier("conversation.engine." + provider)
            }
        }
        .pickerStyle(.segmented)
        .controlSize(.large)
        .onChange(of: selectedProvider) { _, next in
            if next != model.destination.provider {
                onChooseProvider(next)
            }
        }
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
                    .foregroundColor(palette.muted),
                axis: .vertical
            )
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
        .anchorPreference(key: ConversationComposerBounds.self, value: .bounds) { $0 }
        .padding(.horizontal, 12)
        .frame(maxWidth: .infinity)
        .padding(.top, 4)
        .padding(.bottom, 6)
    }

    private var fastButton: some View {
        Button {
            composerPanel = nil
            let wasFast = model.effectiveFast
            model.toggleFast()
            if model.effectiveFast != wasFast {
                UISelectionFeedbackGenerator().selectionChanged()
            }
        } label: {
            Image(systemName: model.effectiveFast ? "bolt.fill" : "bolt")
                .font(.system(size: 14.5, weight: .semibold))
                .foregroundStyle(model.effectiveFast ? palette.accent : palette.muted)
                .frame(width: 34, height: 34)
                .background(
                    model.effectiveFast
                        ? palette.accent.opacity(colorScheme == .dark ? 0.22 : 0.14)
                        : .clear,
                    in: Circle()
                )
                .frame(width: 34, height: 44)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(language(model.effectiveFast ? "快速模式" : "标准速度"))
        .accessibilityAddTraits(model.effectiveFast ? .isSelected : [])
        .accessibilityIdentifier("conversation.fast")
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

    private enum ComposerPanel { case models, permissions }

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
        let fallback = model.modelsLoading ? language("正在读取模型…") : language("选择模型")
        let title = model.currentModel?["label"].optionalString ?? model.selectedModel ?? fallback
        let effort = model.currentModel?["reasoning_efforts"].array.first {
            $0["id"].string == model.effectiveEffort
        }?["label"].optionalString
        let mode = model.collaboration == "plan" ? language("计划模式") : nil
        let summary = [title, effort.map { language($0) }, mode].compactMap { $0 }.joined(separator: " · ")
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
                followLatest = true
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

    private func liveTranscript(_ snapshot: JSON) -> some View {
        let turns = ConversationRunTurns(snapshot)
        let running = snapshot["status"].string == "running"
        let startupFailed = snapshot["status"].string == "failed" && snapshot["session_id"].isNull
        return VStack(alignment: .leading, spacing: 17) {
            liveTurn(snapshot, runID: turns.runID, reply: turns.reply(), running: running && turns.sent.isEmpty,
                     delivery: startupFailed ? ConversationDeliveryNotice(
                        label: "发送未确认", error: snapshot["error"].optionalString
                     ) : nil)
            ForEach(turns.sent, id: \.chatID) { entry in
                liveTurn(entry, runID: turns.runID, reply: turns.reply(after: entry["id"].optionalString),
                         running: running && entry.chatID == turns.sent.last?.chatID)
            }
            ForEach(turns.unsettled, id: \.chatID) { entry in
                unsettledMessage(entry, runID: turns.runID)
            }
            if snapshot["status"].string == "running" || snapshot["status"].string == "stopped" {
                HStack(spacing: 8) {
                    if snapshot["status"].string == "running" { ProgressView().controlSize(.mini) }
                    let label = snapshot["status"].string == "stopped" ? "已停止" : snapshot["activity"].optionalString ?? "正在回复"
                    Text(language(label.isEmpty ? "正在回复" : label))
                        .font(.footnote)
                        .foregroundStyle(palette.muted)
                }
                .accessibilityIdentifier("conversation.activity")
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

    private func unsettledMessage(_ entry: JSON, runID: String) -> some View {
        let waiting = entry["delivery"].string == "pending"
        let status = waiting ? "正在引导" : entry["mode"].string == "steer" ? "引导未确认" : "未发送"
        return liveTurn(entry, runID: runID, reply: nil, running: false,
                        delivery: ConversationDeliveryNotice(label: status, error: entry["error"].optionalString, sending: waiting))
    }

    private func liveTurn(
        _ entry: JSON, runID: String, reply: JSON?, running: Bool,
        delivery: ConversationDeliveryNotice? = nil
    ) -> some View {
        VStack(alignment: .leading, spacing: 16) {
            let attachments: [JSON] = runImages(runID, entry: entry).map { image in
                ["name": .text(image.name), "url": image.path.map(JSON.text) ?? .null]
            }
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
            delivery = ConversationDeliveryNotice(label: "发送中", sending: true)
        case .failed(let error):
            delivery = ConversationDeliveryNotice(label: "发送失败", error: error)
        case .unconfirmed(let error):
            delivery = ConversationDeliveryNotice(label: "发送未确认", error: error)
        }
        let images = outgoing.draft.images.map(ConversationImageReference.init)
        let onEdit: (() -> Void)? = delivery.sending || model.submitting ? nil : {
            model.editOutgoing(outgoing)
            composing = true
        }
        let files: [JSON] = outgoing.followUpRunID == nil ? outgoing.draft.setup.fileList.map {
            ["name": .text(URL(fileURLWithPath: $0).lastPathComponent), "directory": false]
        } : []
        return message(["role": "user", "text": .text(outgoing.draft.prompt), "local_files": .list(files)],
                       delivery: delivery, localImages: images, onEdit: onEdit)
    }

    private func message(
        _ entry: JSON, searchTerm: String? = nil, running: Bool = false,
        delivery: ConversationDeliveryNotice? = nil, localImages: [ConversationImageReference] = [],
        onEdit: (() -> Void)? = nil
    ) -> some View {
        ConversationMessage(
            client: client, entry: entry, searchTerm: searchTerm, isRunning: running,
            localImages: localImages, delivery: delivery, onEdit: onEdit,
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
        return VStack(alignment: .leading, spacing: 6) {
            if !entry["prompt"].string.isEmpty {
                Text(entry["prompt"].string).lineLimit(3).textSelection(.enabled)
            }
            let images = runImages(runID, entry: entry)
            if !images.isEmpty {
                ConversationImageStrip(client: client, references: images, anchor: .trailing) { showImage($0) }
            }
            Text([language(status), entry["error"].optionalString.map { language($0) }].compactMap { $0 }.joined(separator: " · "))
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
                    Button(language("引导会话")) { Task { await model.steer(id) } }
                }
                .naroGlassButton()
                .controlSize(.small)
                .disabled(model.submitting || model.acting != nil)
            }
        }
        .padding(.vertical, 4)
    }

    private func approvalCard(_ approval: JSON, snapshot: JSON) -> some View {
        VStack(alignment: .leading, spacing: 9) {
            Label(
                language("确认操作 · {title}", ["title": language(approval["title"].string)]),
                systemImage: "checkmark.shield"
            )
                .font(.headline)
            if let label = snapshot["active_permission_mode"]["label"].optionalString {
                Text(language(label)).font(.footnote).foregroundStyle(.secondary)
            }
            Text(approval["details"].string)
                .font(.footnote.monospaced())
                .textSelection(.enabled)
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
                        VStack(alignment: .leading, spacing: 8) { approvalButtons(options, approval: approval) }
                    }
                }
            }
            .disabled(model.acting != nil)
        }
        .padding(15)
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
        case .file(let path):
            NavigationStack {
                RemoteFilePreview(client: client, path: path)
            }
        }
    }

    private func consumeStaging() {
        guard let value = staged else { return }
        staged = nil
        if value.showTurnID != nil || value.searchTerm != nil {
            search = value
            positionedSearch = false
            followLatest = false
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

    private func historyMessages(_ history: [JSON], at indices: Range<Int>) -> some View {
        ForEach(indices, id: \.self) { index in
            let entry = history[index]
            message(entry, searchTerm: highlight(for: entry))
                .id(historyID(index))
        }
    }

    private func highlight(for entry: JSON) -> String? {
        guard let search, search.showTurnID == nil || entry["turn_id"].optionalString == search.showTurnID else { return nil }
        return search.searchTerm
    }

    private func position(_ reader: ScrollViewProxy) {
        guard !model.newConversation || !model.outgoingMessages.isEmpty else { return }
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
                followLatest = false
                reader.scrollTo(historyID(best), anchor: .center)
            }
        } else if followLatest, !userScrolling {
            scrollToLatest(reader)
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
                    if let data { addImage(data, name: "image.png") }
                    else if let error { model.report(error) }
                }
            }
        }
    }

    private func addImage(_ source: Data, name: String?) {
        guard model.draft.images.count < 4 else {
            model.notice = "最多可以附加四张图片。"
            return
        }
        let ext = UIImage.naroImageExtension(source)
        guard let image = UIImage(data: source) else {
            model.notice = "请选择 PNG、JPEG、GIF 或 WebP 图片。"
            return
        }
        let converted = ext == nil ? image.jpegData(compressionQuality: 0.92) : source
        guard let data = converted,
              model.draft.images.reduce(data.count, { $0 + $1.data.count }) <= 12 * 1024 * 1024 else {
            model.notice = "图片总大小不能超过 12 MiB。"
            return
        }
        let acceptedName = ext == nil ? "image.jpg" : name ?? "image.\(ext ?? "jpg")"
        model.draft.images.append(ConversationImage(name: acceptedName, data: data))
        model.notice = ""
    }
}

private struct ConversationGallery: Identifiable {
    let id = UUID()
    let images: [ConversationImageReference]
    let selected: Int
}

private struct ConversationRunTurns {
    let runID: String
    let sent: [JSON]
    let unsettled: [JSON]
    let queued: [JSON]
    private let replies: [JSON]

    init(_ snapshot: JSON) {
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
}

private enum ConversationSheet: Identifiable {
    case setup, question(String, JSON), file(String)

    var isQuestion: Bool {
        if case .question = self { return true }
        return false
    }

    var id: String {
        switch self {
        case .setup: "setup"
        case .question(let id, _): "question-\(id)"
        case .file(let path): "file-\(path)"
        }
    }
}

private struct ConversationComposerBounds: PreferenceKey {
    static let defaultValue: Anchor<CGRect>? = nil
    static func reduce(value: inout Anchor<CGRect>?, nextValue: () -> Anchor<CGRect>?) {
        value = nextValue() ?? value
    }
}

private struct ConversationBottomKey: PreferenceKey {
    static let defaultValue: CGFloat? = nil
    static func reduce(value: inout CGFloat?, nextValue: () -> CGFloat?) {
        value = nextValue() ?? value
    }
}

private struct ConversationScrollAnchor: ViewModifier {
    let followLatest: Bool

    func body(content: Content) -> some View {
        if #available(iOS 18, *) {
            content
                .defaultScrollAnchor(followLatest ? .bottom : nil, for: .initialOffset)
                .defaultScrollAnchor(followLatest ? .bottom : nil, for: .sizeChanges)
                .defaultScrollAnchor(.top, for: .alignment)
        } else {
            content
        }
    }
}

private struct ConversationUserScrollTracker: ViewModifier {
    @Binding var userScrolling: Bool
    let onScrollUp: () -> Void

    func body(content: Content) -> some View {
        if #available(iOS 18, *) {
            content
                .onScrollPhaseChange { _, phase in
                    userScrolling = phase == .interacting
                }
                .onScrollGeometryChange(for: CGFloat.self) { geometry in
                    geometry.contentOffset.y
                } action: { oldValue, newValue in
                    if userScrolling && newValue < oldValue - 6 {
                        onScrollUp()
                    }
                }
        } else {
            content
                .simultaneousGesture(DragGesture(minimumDistance: 16).onChanged { value in
                    if value.translation.height > 22, abs(value.translation.height) > abs(value.translation.width) {
                        onScrollUp()
                    }
                })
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
