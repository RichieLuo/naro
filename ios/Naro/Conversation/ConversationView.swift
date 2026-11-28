import PhotosUI
import SwiftUI
import UniformTypeIdentifiers
import UIKit

struct ConversationView: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.colorScheme) private var colorScheme
    let client: NaroClient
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
    @State private var imagePreview: ConversationImageReference?
    @State private var photoItems: [PhotosPickerItem] = []
    @State private var choosePhotos = false
    @State private var chooseFiles = false
    @State private var followLatest = true
    @State private var showJump = false
    @State private var search: ConversationStaging?
    @State private var positionedSearch = false

    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }

    init(
        client: NaroClient, target: ConversationTarget, running: [JSON], pendingBehavior: String,
        staged: Binding<ConversationStaging?> = .constant(nil), refreshRevision: Int = 0,
        destinationTitle: String = "",
        sidebarSwipeEnabled: Bool = false,
        onSidebarDrag: @escaping (ConversationSidebarDrag) -> Void = { _ in },
        onChooseDestination: @escaping () -> Void = {},
        onChooseProvider: @escaping (String) -> Void = { _ in },
        onChange: @escaping () async -> Void = {},
        onSession: @escaping (JSON) -> Void = { _ in },
        onContext: @escaping (ConversationContext) -> Void = { _ in }
    ) {
        self.client = client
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
        _model = State(initialValue: ConversationModel(client: client, target: target, onChange: onChange))
    }

    var body: some View {
        VStack(spacing: 0) {
            transcript
            composer
        }
        .foregroundStyle(palette.ink)
        .tint(palette.accent)
        .background(palette.paper)
        .overlayPreferenceValue(ConversationComposerBounds.self) { anchor in
            if let composerPanel, let anchor {
                GeometryReader { proxy in
                    let bounds = proxy[anchor]
                    let panelBottom = max(0, bounds.minY - 8)
                    ZStack(alignment: .topLeading) {
                        Color.clear
                            .frame(height: bounds.minY)
                            .contentShape(Rectangle())
                            .onTapGesture { self.composerPanel = nil }
                            .accessibilityHidden(true)
                        composerPanelView(composerPanel, maxHeight: min(496, max(1, panelBottom - 8)))
                        .frame(width: composerPanel == .models ? bounds.width : min(272, bounds.width))
                        .frame(height: panelBottom, alignment: .bottom)
                        .offset(x: bounds.minX)
                    }
                }
            }
        }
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
            model.setDestination(value)
        }
        .onChange(of: running) { _, value in model.acceptRunning(value) }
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
        .fullScreenCover(item: $imagePreview) { reference in
            ConversationImagePreview(client: client, reference: reference)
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
        GeometryReader { viewport in
            ScrollViewReader { reader in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 17) {
                        if model.history.isEmpty, model.snapshot == nil {
                            emptyTranscript(viewportHeight: viewport.size.height)
                        }
                        ForEach(Array(model.historyForDisplay.enumerated()), id: \.offset) { index, entry in
                            message(entry, searchTerm: highlight(for: entry))
                                .id(historyID(index))
                        }
                        if !model.historyWarning.isEmpty {
                            Text(language(model.historyWarning))
                                .font(.footnote)
                                .foregroundStyle(.secondary)
                                .textSelection(.enabled)
                        }
                        if let snapshot = model.snapshot { liveTranscript(snapshot) }
                        if let question = model.question {
                            Button {
                                activeSheet = .question(question["id"].string, question)
                            } label: {
                                Label(language("需要你的回答", "Answer requested", "回答が必要です"), systemImage: "questionmark.bubble")
                                    .frame(maxWidth: .infinity)
                            }
                            .buttonStyle(.borderedProminent)
                        }
                        Color.clear
                            .frame(height: 2)
                            .id("conversation-bottom")
                            .background {
                                GeometryReader { anchor in
                                    Color.clear.preference(key: ConversationBottomKey.self, value: anchor.frame(in: .named("conversation-scroll")).maxY)
                                }
                            }
                    }
                    .padding(.horizontal, 16)
                    .padding(.top, 12)
                    .padding(.bottom, 9)
                    .frame(maxWidth: 760)
                    .frame(maxWidth: .infinity)
                    .background {
                        ConversationSidebarSwipe(
                            enabled: sidebarSwipeEnabled && composerPanel == nil && activeSheet == nil
                                && imagePreview == nil && !choosePhotos && !chooseFiles,
                            onDrag: onSidebarDrag
                        )
                    }
                }
                .accessibilityIdentifier("conversation.transcript")
                .coordinateSpace(name: "conversation-scroll")
                .scrollDismissesKeyboard(.interactively)
                .refreshable {
                    if model.sessionID != nil { await model.loadHistory(refresh: true) }
                    else { await model.loadModels(refresh: true) }
                }
                .simultaneousGesture(DragGesture(minimumDistance: 16).onChanged { value in
                    if value.translation.height > 22, abs(value.translation.height) > abs(value.translation.width) {
                        followLatest = false
                        showJump = true
                    }
                })
                .onPreferenceChange(ConversationBottomKey.self) { position in
                    guard let position else { return }
                    let distance = position - viewport.size.height
                    showJump = distance > 110
                    if search == nil, distance < 26 { followLatest = true }
                }
                .overlay(alignment: .bottomTrailing) {
                    if showJump && !model.newConversation {
                        Button {
                            search = nil
                            followLatest = true
                            withAnimation(.snappy) { reader.scrollTo("conversation-bottom", anchor: .bottom) }
                        } label: {
                            Image(systemName: "arrow.down")
                                .font(.headline)
                                .frame(width: 44, height: 44)
                                .background(.regularMaterial, in: Circle())
                                .overlay(Circle().strokeBorder(.quaternary))
                        }
                        .padding()
                        .accessibilityLabel(language("滚动到底部", "Jump to latest", "最新に移動"))
                    }
                }
                .onChange(of: model.historyForDisplay, initial: true) { _, _ in position(reader) }
                .onChange(of: model.snapshot) { _, _ in position(reader) }
                .onChange(of: search) { _, _ in position(reader) }
                .onChange(of: viewport.size.height) { _, _ in if followLatest { position(reader) } }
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
        VStack(alignment: .leading, spacing: 16) {
            Text(language("新建会话"))
                .font(.title.weight(.semibold))
                .accessibilityAddTraits(.isHeader)
                .padding(.bottom, 3)
            VStack(alignment: .leading, spacing: 7) {
                welcomeLabel(language("工作目录"))
                destinationButton
            }
            VStack(alignment: .leading, spacing: 7) {
                welcomeLabel(language("引擎"))
                engineChoices
            }
            Button {
                composing = false
                activeSheet = .setup
            } label: {
                HStack(spacing: 7) {
                    Image(systemName: "chevron.right")
                        .font(.caption2.weight(.semibold))
                    Text(language("更多设置"))
                        .font(.footnote)
                }
                .foregroundStyle(palette.muted)
                .frame(minHeight: 44)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("conversation.setup")
        }
        .disabled(model.submitting)
    }

    private func welcomeLabel(_ title: String) -> some View {
        Text(title)
            .font(.footnote.weight(.semibold))
            .foregroundStyle(palette.muted)
    }

    private var destinationButton: some View {
        let name = destinationTitle.isEmpty ? SessionInventory.folderName(model.cwd) : destinationTitle
        return Button {
            composing = false
            onChooseDestination()
        } label: {
            HStack(spacing: 10) {
                Image(systemName: "folder")
                    .font(.subheadline)
                    .foregroundStyle(palette.muted)
                Text(name.isEmpty ? language("选择项目或文件夹") : name)
                    .font(.subheadline)
                    .foregroundStyle(name.isEmpty ? palette.muted : palette.ink)
                    .lineLimit(1)
                Spacer(minLength: 0)
                Image(systemName: "chevron.down")
                    .font(.caption2.weight(.semibold))
                    .foregroundStyle(palette.muted)
            }
            .padding(.horizontal, 13)
            .frame(minHeight: 46)
            .background(palette.paper, in: .rect(cornerRadius: 10))
            .overlay { RoundedRectangle(cornerRadius: 10).strokeBorder(palette.line) }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(language("工作目录"))
        .accessibilityValue(name.isEmpty ? language("选择项目或文件夹") : name)
        .accessibilityIdentifier("conversation.destination")
    }

    private var engineChoices: some View {
        HStack(spacing: 4) {
            ForEach(SessionInventory.providers, id: \.self) { provider in
                let selected = model.destination.provider == provider
                Button {
                    if !selected { onChooseProvider(provider) }
                } label: {
                    Text(SessionInventory.providerName(provider))
                        .font(.footnote.weight(.semibold))
                        .lineLimit(1)
                        .minimumScaleFactor(0.75)
                        .padding(.horizontal, 4)
                        .frame(maxWidth: .infinity, minHeight: 44)
                        .foregroundStyle(selected ? palette.ink : palette.muted)
                        .background(selected ? palette.paper : .clear, in: .rect(cornerRadius: 9))
                        .overlay {
                            RoundedRectangle(cornerRadius: 9)
                                .strokeBorder(selected ? palette.tintLine : .clear)
                        }
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(selected ? .isSelected : [])
                .accessibilityIdentifier("conversation.engine." + provider)
            }
        }
        .padding(4)
        .background(palette.soft, in: .rect(cornerRadius: 12))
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
                .padding(.horizontal, 9)
                .padding(.top, 12)
                .padding(.bottom, 11)
                .accessibilityLabel(language("消息", "Message", "メッセージ"))
                .accessibilityIdentifier("conversation.composer")
            HStack(spacing: 5) {
                attachButton
                if !model.permissions.isEmpty { permissionButton }
                Spacer(minLength: 0)
                if model.supportsFast {
                    Button {
                        composerPanel = nil
                        model.toggleFast()
                    } label: {
                        Image(systemName: model.effectiveFast ? "bolt.fill" : "bolt")
                            .font(.system(size: 15, weight: .medium))
                            .foregroundStyle(model.effectiveFast ? palette.accent : palette.muted)
                            .frame(width: 44, height: 44)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(language(model.effectiveFast ? "快速模式" : "标准速度"))
                    .accessibilityAddTraits(model.effectiveFast ? .isSelected : [])
                    .accessibilityIdentifier("conversation.fast")
                }
                modelButton.layoutPriority(1)
                composeAction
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
        .padding(.horizontal, 7)
        .padding(.top, 5)
        .padding(.bottom, 7)
        .frame(maxWidth: 736)
        .background(palette.paper, in: RoundedRectangle(cornerRadius: 22))
        .overlay {
            RoundedRectangle(cornerRadius: 22)
                .strokeBorder(composing || composerPanel != nil ? palette.tintLine : palette.line)
                .allowsHitTesting(false)
        }
        .shadow(color: composing ? palette.focusShadow : palette.shadowFaint, radius: composing ? 10 : 8, y: 3)
        .anchorPreference(key: ConversationComposerBounds.self, value: .bounds) { $0 }
        .padding(.horizontal, 11)
        .frame(maxWidth: .infinity)
        .padding(.top, 6)
        .padding(.bottom, 5)
        .background(palette.paper)
    }

    private var permissionButton: some View {
        let permission = ConversationPermissionPresentation(model: model, language: language)
        return Button {
            togglePanel(.permissions)
        } label: {
            Image(systemName: permission.icon)
                .font(.system(size: 15, weight: .medium))
                .foregroundStyle(permission.icon == "lock.open" ? palette.danger : palette.muted)
                .frame(width: 44, height: 44)
                .background(composerPanel == .permissions ? palette.soft : .clear, in: RoundedRectangle(cornerRadius: 9))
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
                .font(.system(size: 17, weight: .medium))
                .foregroundStyle(palette.muted)
                .frame(width: 44, height: 44)
                .background(Circle().strokeBorder(palette.line))
                .contentShape(Circle())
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
            HStack(spacing: 5) {
                Text(summary)
                    .font(.subheadline.weight(.semibold))
                    .lineLimit(1)
                Image(systemName: "chevron.down")
                    .font(.system(size: 8, weight: .semibold))
                    .rotationEffect(.degrees(expanded ? 180 : 0))
            }
            .foregroundStyle(expanded ? palette.ink : palette.muted)
            .padding(.horizontal, 6)
            .frame(minHeight: 44)
            .background(expanded ? palette.soft : .clear, in: RoundedRectangle(cornerRadius: 9))
            .contentShape(Rectangle())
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
        let background = stop ? palette.dangerSurface : (model.canSend ? palette.accent : palette.soft)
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
                    RoundedRectangle(cornerRadius: 2).frame(width: 11, height: 11)
                } else {
                    Image(systemName: "arrow.up").font(.system(size: 17, weight: .semibold))
                }
            }
            .foregroundStyle(foreground)
            .frame(width: 44, height: 44)
            .background(background, in: Circle())
            .contentShape(Circle())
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
                    let reference = ConversationImageReference(name: item.name, data: item.data)
                    ZStack(alignment: .topTrailing) {
                        Button { imagePreview = reference } label: {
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
        let runID = snapshot["id"].string
        let followUps = snapshot["follow_ups"].array
        let sent = followUps.filter { $0["delivery"].string == "sent" }
        let queued = followUps.filter { $0["delivery"].string != "sent" }
        let replies = snapshot["replies"].array
        let running = snapshot["status"].string == "running"
        return VStack(alignment: .leading, spacing: 17) {
            liveTurn(snapshot, after: nil, runID: runID, replies: replies, running: running && sent.isEmpty)
            ForEach(sent, id: \.chatID) { entry in
                liveTurn(entry, after: entry["id"].optionalString, runID: runID, replies: replies,
                         running: running && entry.chatID == sent.last?.chatID)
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
            if let error = snapshot["error"].optionalString {
                Text(language(error))
                    .font(.footnote)
                    .foregroundStyle(.red)
                    .textSelection(.enabled)
            }
            if let approval = model.approval { approvalCard(approval, snapshot: snapshot) }
            if !queued.isEmpty {
                VStack(alignment: .leading, spacing: 7) {
                    Label(language("发送队列"), systemImage: "list.bullet")
                        .font(.subheadline.weight(.semibold))
                    ForEach(queued, id: \.chatID) { entry in
                        queueRow(entry, runID: runID)
                    }
                }
                .padding(12)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(palette.canvas, in: RoundedRectangle(cornerRadius: 16))
            }
        }
    }

    private func liveTurn(_ entry: JSON, after: String?, runID: String, replies: [JSON], running: Bool) -> some View {
        VStack(alignment: .leading, spacing: 16) {
            let attachments: [JSON] = runImages(runID, entry: entry).map { image in
                ["name": .text(image.name), "url": image.path.map(JSON.text) ?? .null]
            }
            message([
                "role": "user",
                "text": entry["prompt"],
                "local_files": entry["local_files"],
                "attachments": .list(attachments)
            ])
            if let reply = replies.first(where: { $0["after"].optionalString == after }) {
                message(reply, running: running)
            }
        }
    }

    private func message(_ entry: JSON, searchTerm: String? = nil, running: Bool = false) -> some View {
        ConversationMessage(
            client: client, entry: entry, searchTerm: searchTerm, isRunning: running,
            onImage: { imagePreview = $0 },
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
                ConversationImageStrip(client: client, references: images, anchor: .trailing) { imagePreview = $0 }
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
                .buttonStyle(.bordered)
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
            HStack(spacing: 10) {
                Button(language("允许一次")) { Task { await model.decide(true, approval: approval) } }
                    .buttonStyle(.borderedProminent)
                Button(language("拒绝"), role: .destructive) { Task { await model.decide(false, approval: approval) } }
                    .buttonStyle(.bordered)
            }
            .disabled(model.acting != nil)
        }
        .padding(13)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(palette.tint, in: RoundedRectangle(cornerRadius: 15))
    }

    @ViewBuilder
    private func sheet(_ sheet: ConversationSheet) -> some View {
        switch sheet {
        case .setup:
            ConversationSetupSheet(model: model)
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

    private func highlight(for entry: JSON) -> String? {
        guard let search, search.showTurnID == nil || entry["turn_id"].optionalString == search.showTurnID else { return nil }
        return search.searchTerm
    }

    private func position(_ reader: ScrollViewProxy) {
        guard !model.newConversation else { return }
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
        } else if followLatest {
            reader.scrollTo("conversation-bottom", anchor: .bottom)
        }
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
