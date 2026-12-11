import SwiftUI
import UIKit

struct SmartTeamMemberRoute: Identifiable {
    let runID: String
    let dispatchID: String
    let locator: SmartTeamTaskLocator?
    let scope: String?
    let accessRevision: Int
    var id: String { "\(runID):\(dispatchID)" }

    @MainActor func canAccess(_ client: NaroClient) -> Bool {
        client.paired && scope == client.historyCacheScope
            && client.collaborationRemoteAccessAllowed != false
            && client.collaborations.accessRevision == accessRevision
            && client.collaborations.accessError == nil
    }
}

struct SmartTeamMemberDetailView: View {
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    @State private var model: ConversationModel
    @State private var sheet: MemberSheet?
    @State private var confirmsCleanup = false
    @State private var feedback = ""
    @State private var submittingAction = false
    @State private var actionError: String?

    let route: SmartTeamMemberRoute
    let directory: DeviceDirectory
    let inventory: SessionInventory
    let target: ConversationTarget
    let pendingBehavior: String
    let onBack: () -> Void
    let onOpenReference: (NaroClient, SessionChoice) -> Void

    private enum MemberSheet: String, Identifiable {
        case diff, rework
        var id: Self { self }
    }

    init(route: SmartTeamMemberRoute, run: TeamRunSnapshot, dispatch: TeamWorkerDispatch,
         directory: DeviceDirectory, inventory: SessionInventory, pendingBehavior: String,
         onBack: @escaping () -> Void, onOpenReference: @escaping (NaroClient, SessionChoice) -> Void) {
        self.route = route
        self.directory = directory
        self.inventory = inventory
        self.pendingBehavior = pendingBehavior
        self.onBack = onBack
        self.onOpenReference = onOpenReference
        let role = run.liveOrg?.roles.first { $0.memberID == dispatch.memberID }
        let target = ConversationTarget(
            id: route.id, provider: dispatch.provider, sessionID: dispatch.workerSessionID,
            cwd: dispatch.worktreePath ?? run.cwd, title: dispatch.memberName ?? role?.name ?? dispatch.title,
            initialRunID: dispatch.isLive ? dispatch.workerRunID : nil, activeProvider: dispatch.provider
        )
        self.target = target
        _model = State(initialValue: ConversationModel(
            client: inventory.client, target: target, inventory: inventory, memberRoute: route, memberDispatch: dispatch,
            onChange: { [weak inventory] in await inventory?.poll() }, onLiveActivity: { _ in }, onReplyCompleted: {}
        ))
    }

    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }
    private var store: ConversationCollaborationStore { model.helperStore }
    private var reworkTitle: String { language("打回重做", "Request rework", "やり直しを依頼") }
    private var diffTitle: String { language("查看 Diff", "View diff", "差分を表示") }

    var body: some View {
        Group {
            if let dispatch = model.memberDispatch {
                conversation(dispatch)
            } else {
                ContentUnavailableView {
                    Label(language("成员会话暂不可用", "Member conversation is unavailable", "メンバーの会話を利用できません"),
                          systemImage: "person.crop.circle.badge.exclamationmark")
                } description: {
                    Text(language("请返回团队架构后重试。", "Return to the team structure and try again.", "チーム構成に戻って再試行してください。"))
                }
            }
        }
        .navigationBarBackButtonHidden()
        .toolbar(.hidden, for: .navigationBar)
        .background(NaroAmbientBackdrop(lightBaseColor: palette.paper, intensity: 0.75))
        .tint(palette.accent)
        .task(id: scenePhase) {
            guard scenePhase == .active else { return }
            while !Task.isCancelled && route.canAccess(model.client) {
                async let activity: Void = inventory.poll()
                await store.refresh()
                await activity
                try? await Task.sleep(for: .seconds(model.client.online ? 2 : 4))
            }
        }
        .onChange(of: model.memberDispatch == nil, initial: true) { _, unavailable in
            guard unavailable else { return }
            sheet = nil
            confirmsCleanup = false
            if !route.canAccess(model.client) { model.clearMemberOutbox() }
            onBack()
        }
    }

    private func conversation(_ dispatch: TeamWorkerDispatch) -> some View {
        ConversationView(
            model: model, directory: directory, inventory: inventory, target: target,
            running: inventory.running, pendingBehavior: pendingBehavior,
            destination: SessionDestination(provider: dispatch.provider, cwd: target.cwd),
            canReadAttention: false, taskLocator: route.locator,
            onReturnToTeamOrg: sheet == nil && !confirmsCleanup && actionError == nil ? onBack : nil,
            onChooseDestination: { _ in },
            onOpenReference: onOpenReference
        )
        .naroSafeAreaBar(edge: .top, spacing: 0) { heading(dispatch) }
        .onChange(of: dispatch.conversationIdentity, initial: true) { _, _ in model.followMemberDispatch(dispatch) }
        .task(id: model.legacyMemberTranscript?.snapshotID) {
            await model.restoreLegacyMemberSnapshot()
        }
        .task(id: model.sessionID) {
            if let id = model.sessionID, id != target.sessionID { await model.loadHistory() }
        }
        .sheet(item: $sheet) { sheet in
            switch sheet {
            case .diff:
                SmartTeamWorktreeDiffSheet(title: diffTitle) {
                    try await store.worktreeDiff(runID: route.runID, dispatchID: route.dispatchID)
                }
            case .rework:
                reworkSheet
            }
        }
        .confirmationDialog(
            language("清理 Worktree", "Clean up worktree", "Worktree を削除"),
            isPresented: $confirmsCleanup, titleVisibility: .visible
        ) {
            Button(language("删除 Worktree 和分支", "Delete worktree and branch", "Worktree とブランチを削除"),
                   role: .destructive) {
                perform {
                    try requireIdleMember()
                    try await store.cleanupWorktree(runID: route.runID, dispatchID: route.dispatchID)
                }
            }
        } message: {
            Text(language("将删除独立 Worktree 和对应分支。此操作无法撤销。",
                          "This permanently removes the independent worktree and its branch.",
                          "独立した Worktree と対応するブランチが完全に削除されます。"))
        }
        .alert(language("操作失败", "Action failed", "操作に失敗しました"), isPresented: Binding(
            get: { actionError != nil && sheet == nil },
            set: { if !$0 { actionError = nil } }
        )) {
            Button(language("关闭"), role: .cancel) { actionError = nil }
        } message: {
            Text(actionError ?? "")
        }
    }

    private func heading(_ dispatch: TeamWorkerDispatch) -> some View {
        let status = memberStatus(dispatch)
        let kind = SmartTeamStatusKind.org(status, needsAttention: model.approval != nil || model.question != nil)
        let statusLabel = status == "stopped"
            ? SmartTeamLabels.stopped.localized(in: language)
            : SmartTeamLabels.role(status).localized(in: language)
        return NaroGlassContainer(spacing: 2) {
            HStack(spacing: 8) {
                Button(action: onBack) {
                    Image(systemName: "chevron.backward")
                        .font(.system(size: 18, weight: .semibold))
                        .foregroundStyle(palette.ink)
                        .frame(width: 44, height: 44)
                        .naroGlass(
                            in: Circle(),
                            interactive: true,
                            fallbackFill: palette.paper,
                            fallbackStroke: palette.line
                        )
                        .contentShape(Circle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(language("返回团队架构", "Back to team structure", "チーム構成に戻る"))
                .accessibilityIdentifier("team.member.back")
                VStack(alignment: .leading, spacing: 4) {
                    HStack(spacing: 6) {
                        ProviderLogo(provider: dispatch.provider, size: 18, announcesName: true)
                        Text(dispatch.memberName ?? target.title)
                            .font(.headline)
                            .lineLimit(1)
                            .accessibilityAddTraits(.isHeader)
                    }
                    ViewThatFits(in: .horizontal) {
                        HStack(spacing: 6) {
                            SmartTeamStatusPill(title: statusLabel, color: kind.color(in: palette))
                            branchLabel(dispatch)
                        }
                        VStack(alignment: .leading, spacing: 4) {
                            SmartTeamStatusPill(title: statusLabel, color: kind.color(in: palette))
                            branchLabel(dispatch)
                        }
                    }
                }
                Spacer(minLength: 0)
                actions(dispatch)
            }
            .foregroundStyle(palette.ink)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .frame(minHeight: 56)
    }

    @ViewBuilder private func branchLabel(_ dispatch: TeamWorkerDispatch) -> some View {
        if let branch = dispatch.worktreeBranch, !branch.isEmpty {
            Label(branch, systemImage: "arrow.triangle.branch")
                .font(.caption.monospaced())
                .foregroundStyle(palette.muted)
                .lineLimit(1)
                .accessibilityIdentifier("team.member.branch")
        }
    }

    private func memberStatus(_ dispatch: TeamWorkerDispatch) -> String {
        if model.approval != nil { return "waiting_approval" }
        if model.question != nil { return "waiting_answer" }
        switch dispatch.status {
        case "starting", "running": return dispatch.reworkCount > 0 ? "reworking" : "working"
        case "circuit_broken": return "failed"
        default: return model.runID != nil && model.runID != dispatch.workerRunID ? "working" : dispatch.status
        }
    }

    private func actions(_ dispatch: TeamWorkerDispatch) -> some View {
        let running = dispatch.isLive || model.runID != nil
        let unavailable = submittingAction || store.mutating || !model.client.online
        return Menu {
            if running {
                Button(role: .destructive) {
                    perform {
                        if model.runID != nil { await model.stop() }
                        else { try await store.stopWorker(runID: route.runID, dispatchID: route.dispatchID) }
                    }
                } label: {
                    Label(language("停止成员执行", "Stop member", "メンバーを停止"), systemImage: "stop.fill")
                }
                .disabled(model.stopping)
                .accessibilityIdentifier("team.member.stop")
            }
            if !running {
                Button {
                    feedback = ""
                    actionError = nil
                    sheet = .rework
                } label: {
                    Label(reworkTitle, systemImage: "arrow.uturn.backward")
                }
                .accessibilityIdentifier("team.member.rework")
            }
            if dispatch.worktreePath?.isEmpty == false {
                Button {
                    sheet = .diff
                } label: {
                    Label(diffTitle, systemImage: "doc.text.magnifyingglass")
                }
                .accessibilityIdentifier("team.member.diff")
                Button {
                    perform {
                        try requireIdleMember()
                        try await store.mergeWorktree(runID: route.runID, dispatchID: route.dispatchID)
                        model.notice = language("分支已合并", "Branch merged", "ブランチをマージしました")
                    }
                } label: {
                    Label(language("合并分支", "Merge branch", "ブランチをマージ"), systemImage: "arrow.triangle.merge")
                }
                .disabled(running)
                .accessibilityIdentifier("team.member.merge")
                Button(role: .destructive) {
                    confirmsCleanup = true
                } label: {
                    Label(language("清理 Worktree", "Clean up worktree", "Worktree を削除"), systemImage: "trash")
                }
                .disabled(running)
                .accessibilityIdentifier("team.member.cleanup")
            }
        } label: {
            Image(systemName: "ellipsis")
                .font(.system(size: 18, weight: .semibold))
                .foregroundStyle(palette.ink)
                .opacity(unavailable ? 0.5 : 1)
                .frame(width: 44, height: 44)
                .naroGlass(
                    in: Circle(),
                    interactive: true,
                    fallbackFill: palette.paper,
                    fallbackStroke: palette.line
                )
                .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .disabled(unavailable)
        .accessibilityLabel(language("成员操作", "Member actions", "メンバーの操作"))
        .accessibilityIdentifier("team.member.actions")
    }

    private var reworkSheet: some View {
        NavigationStack {
            Form {
                TextField(language("修改意见（选填）", "Feedback (optional)", "修正内容（任意）"), text: $feedback, axis: .vertical)
                    .lineLimit(4...8)
                    .accessibilityIdentifier("team.member.rework.feedback")
                if let actionError {
                    Text(actionError).foregroundStyle(palette.danger)
                }
            }
            .navigationTitle(reworkTitle)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(language("取消")) { sheet = nil }
                        .disabled(submittingAction)
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button(reworkTitle) {
                        let message = feedback.trimmingCharacters(in: .whitespacesAndNewlines)
                        perform {
                            try requireIdleMember()
                            try await store.rejectMember(
                                runID: route.runID, dispatchID: route.dispatchID,
                                feedback: message.isEmpty ? "用户未填写具体修改意见，请重新与用户确认需求。" : message
                            )
                            sheet = nil
                        }
                    }
                    .disabled(submittingAction || store.mutating || !model.client.online)
                    .accessibilityIdentifier("team.member.rework.submit")
                }
            }
        }
        .interactiveDismissDisabled(submittingAction)
    }

    private func requireIdleMember() throws {
        guard let dispatch = model.memberDispatch, !dispatch.isLive, model.runID == nil, !model.submitting else {
            throw NaroProblem(language("请等待成员结束当前执行", "Wait for the member’s current run to finish",
                                       "メンバーの現在の実行が終わるまでお待ちください"))
        }
    }

    private func perform(_ action: @escaping () async throws -> Void) {
        guard route.canAccess(model.client), !submittingAction else { return }
        submittingAction = true
        actionError = nil
        Task {
            defer { submittingAction = false }
            do { try await action() }
            catch is CancellationError {}
            catch { if route.canAccess(model.client) { actionError = error.localizedDescription } }
        }
    }
}

struct MemberInteractivePop: UIViewControllerRepresentable {
    let enabled: Bool

    func makeUIViewController(context: Context) -> Controller { Controller() }
    func updateUIViewController(_ controller: Controller, context: Context) {
        controller.allowsPop = enabled
    }

    static func dismantleUIViewController(_ controller: Controller, coordinator: ()) {
        controller.restoreGesture()
    }

    final class Controller: UIViewController, UIGestureRecognizerDelegate {
        var allowsPop = false
        private weak var gesture: UIGestureRecognizer?
        private weak var previousDelegate: (any UIGestureRecognizerDelegate)?
        private var wasEnabled = false

        override func viewDidLoad() {
            super.viewDidLoad()
            view.isUserInteractionEnabled = false
        }

        override func viewDidAppear(_ animated: Bool) {
            super.viewDidAppear(animated)
            guard let navigationController, navigationController.viewControllers.count > 1,
                  let pop = navigationController.interactivePopGestureRecognizer else { return }
            if pop.delegate !== self {
                previousDelegate = pop.delegate
                wasEnabled = pop.isEnabled
                pop.delegate = self
            }
            gesture = pop
            pop.isEnabled = true
        }

        override func viewDidDisappear(_ animated: Bool) {
            super.viewDidDisappear(animated)
            restoreGesture()
        }

        func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
            guard allowsPop, let navigationController, navigationController.viewControllers.count > 1,
                  navigationController.transitionCoordinator == nil,
                  navigationController.presentedViewController == nil,
                  let topView = navigationController.topViewController?.viewIfLoaded else { return false }
            return view.isDescendant(of: topView)
        }

        func restoreGesture() {
            // SwiftUI may have already configured the recognizer for the next screen.
            if let gesture, gesture.delegate === self {
                gesture.delegate = previousDelegate
                gesture.isEnabled = wasEnabled
            }
            gesture = nil
            previousDelegate = nil
        }
    }
}

private struct SmartTeamWorktreeDiffSheet: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.dismiss) private var dismiss
    @State private var diff: JSON?
    @State private var error: String?
    @State private var retry = 0

    let title: String
    let load: () async throws -> JSON

    var body: some View {
        NavigationStack {
            Group {
                if let diff {
                    diffContent(diff)
                } else if let error {
                    ContentUnavailableView {
                        Label(language("无法读取 Diff", "Could not load diff", "差分を読み込めません"), systemImage: "exclamationmark.circle")
                    } description: {
                        Text(error)
                    } actions: {
                        Button(language("重试")) { retry += 1 }
                    }
                } else {
                    ProgressView()
                }
            }
            .navigationTitle(title)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button(language("关闭")) { dismiss() } }
            }
        }
        .task(id: retry) {
            error = nil
            do {
                let result = try await load()
                try Task.checkCancellation()
                diff = result
            } catch is CancellationError {}
            catch { if !Task.isCancelled { self.error = error.localizedDescription } }
        }
    }

    private func diffContent(_ value: JSON) -> some View {
        let files = value["files"].array.compactMap(\.optionalString)
        let patch = value["diff"].string
        return ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                HStack {
                    Text(language("\(files.count) 个文件", "\(files.count) files", "\(files.count) ファイル"))
                    Text("+\(value["added"].int)").foregroundStyle(.green)
                    Text("−\(value["removed"].int)").foregroundStyle(.red)
                }
                .font(.subheadline.monospacedDigit())
                if !files.isEmpty {
                    Text(files.joined(separator: "\n"))
                        .font(.footnote.monospaced())
                        .textSelection(.enabled)
                }
                if value["truncated"].bool {
                    Text(language("Patch 已截断", "Patch truncated", "パッチは一部のみ表示されています"))
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
                if !patch.isEmpty {
                    Divider()
                    ScrollView(.horizontal) {
                        Text(patch)
                            .font(.caption.monospaced())
                            .fixedSize(horizontal: true, vertical: false)
                            .textSelection(.enabled)
                    }
                } else if files.isEmpty {
                    Text(language("没有文件改动", "No file changes", "ファイルの変更はありません"))
                        .foregroundStyle(.secondary)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding()
        }
        .accessibilityIdentifier("team.member.diff.content")
    }
}
