import SwiftUI

struct SmartTeamOrgChartView: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    @State private var expandedMembers: Set<String> = []
    @State private var selectedTask: SmartTeamTaskDetail?
    @State private var pendingTaskLocation: (String, SmartTeamTaskLocator)?
    @State private var cardTouch = ConversationSwipeTapGuard()

    private func openLocatedTask() {
        guard let (dispatchID, locator) = pendingTaskLocation else { return }
        pendingTaskLocation = nil
        onLocateTask(dispatchID, locator)
    }


    let org: LiveTeamOrg
    let run: TeamRunSnapshot?
    let store: ConversationCollaborationStore
    let masterAttention: SmartTeamLabels?
    let isInteractive: Bool
    let onMaster: () -> Void
    let onSelectRole: (String) -> Void
    let onLocateTask: (String, SmartTeamTaskLocator) -> Void
    let onNotice: (String) -> Void

    private static let previewLimit = 3
    private static let cardLeadingInset: CGFloat = 38
    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }

    var body: some View {
        ScrollView {
            VStack(spacing: 0) {
                masterCard
                if org.roles.isEmpty {
                    Text(language(
                        "需求定型并派发后，执行角色与任务将在此动态出现",
                        "Roles and tasks will appear here after the plan is finalized and dispatched.",
                        "要件が確定し、タスクが割り当てられると、役割とタスクがここに表示されます。"
                    ))
                    .font(.footnote)
                    .foregroundStyle(palette.muted)
                    .multilineTextAlignment(.center)
                    .frame(maxWidth: 330)
                    .padding(.horizontal, 24)
                    .padding(.top, 24)
                } else {
                    VStack(spacing: 16) {
                        ForEach(org.roles) { role in
                            roleGroup(role)
                        }
                    }
                    .padding(.leading, Self.cardLeadingInset)
                    .padding(.trailing, 16)
                    .padding(.top, 28)
                }
            }
            .padding(.top, 16)
            .padding(.bottom, 24)
            .frame(maxWidth: 640)
            .backgroundPreferenceValue(OrgChartFrames.self) { frames in
                SmartTeamOrgConnections(
                    frames: frames,
                    roles: org.roles,
                    deadlines: run.map { store.orgReturnPulseDeadlines(runID: $0.id) } ?? [:],
                    motionEnabled: isInteractive && selectedTask == nil,
                    palette: palette
                )
                .allowsHitTesting(false)
                .accessibilityHidden(true)
            }
            .coordinateSpace(name: OrgChartFrames.space)
            .frame(maxWidth: .infinity)
            .background {
                ConversationSidebarSwipe(
                    enabled: isInteractive && selectedTask == nil, cancelsTouchesInScrollView: true,
                    onTouchBegan: cardTouch.begin
                ) { event in
                    cardTouch.handle(event)
                    if event.completesTeamPaneSwitch { onMaster() }
                }
            }
        }
        .scrollBounceBehavior(.always)
        .naroSoftScrollEdges(.all)
        .refreshable { await store.refresh() }
        .accessibilityIdentifier("team.orgChart")
        .sheet(item: $selectedTask, onDismiss: openLocatedTask) { detail in
            SmartTeamTaskDetailSheet(detail: detail) { dispatchID, locator in
                pendingTaskLocation = (dispatchID, locator)
            }
            .presentationDetents([.large])
            .presentationDragIndicator(.visible)
        }
    }

    private var masterCard: some View {
        let master = org.manager
        let engine = SessionInventory.providerName(master.provider)
        let engineModel = [engine, master.model].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · ")
        let kind = SmartTeamStatusKind.org(master.status, needsAttention: masterAttention != nil)
        let status = masterAttention?.localized(in: language)
            ?? (master.statusLabel.isEmpty ? SmartTeamLabels.role(master.status).localized(in: language) : language(master.statusLabel))
        return Button {
            guard cardTouch.canActivate else { return }
            onMaster()
        } label: {
            VStack(alignment: .leading, spacing: 5) {
                HStack(spacing: 7) {
                    ProviderLogo(provider: master.provider, size: 17)
                    Text(master.name)
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(palette.ink)
                        .lineLimit(2)
                    Spacer(minLength: 4)
                    Image(systemName: "bubble.left")
                        .font(.caption)
                        .foregroundStyle(palette.muted)
                        .accessibilityHidden(true)
                }
                SmartTeamStatusPill(title: status, color: kind.color(in: palette))
                Text(engineModel)
                    .font(.caption)
                    .foregroundStyle(palette.muted)
                if !org.teamName.isEmpty {
                    Text(org.teamName)
                        .font(.caption)
                        .foregroundStyle(palette.muted)
                }
            }
            .padding(12)
            .frame(maxWidth: 280, alignment: .leading)
            .background(palette.tint, in: RoundedRectangle(cornerRadius: 14))
            .overlay {
                RoundedRectangle(cornerRadius: 14)
                    .strokeBorder(masterAttention == nil ? palette.tintLine : palette.warning.opacity(0.65))
            }
            .contentShape(RoundedRectangle(cornerRadius: 14))
        }
        .buttonStyle(.plain)
        .accessibilityHint(language("返回 Master 会话", "Return to the Master conversation", "Master の会話に戻る"))
        .accessibilityIdentifier("team.org.master")
        .background { OrgChartFrames.measure(.master) }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.leading, Self.cardLeadingInset)
        .padding(.trailing, 16)
    }

    private func roleGroup(_ role: LiveOrgRole) -> some View {
        let expanded = expandedMembers.contains(role.memberID)
        let tasks = expanded ? role.tasks[...] : role.tasks.prefix(Self.previewLimit)
        return VStack(spacing: 0) {
            roleCard(role)
                .background { OrgChartFrames.measure(.role(role.id)) }

            VStack(spacing: 6) {
                if tasks.isEmpty {
                    Text(language("等待任务派发", "Waiting for tasks", "タスクの割り当て待ち"))
                        .font(.caption)
                        .foregroundStyle(palette.muted)
                        .frame(maxWidth: .infinity, minHeight: 34, alignment: .leading)
                        .padding(.horizontal, 10)
                        .background(palette.soft, in: RoundedRectangle(cornerRadius: 9))
                        .background { OrgChartFrames.measure(.placeholder(role.id)) }
                } else {
                    ForEach(tasks) { task in
                        taskCard(task, role: role)
                            .background { OrgChartFrames.measure(.task(role.id, task.id)) }
                    }
                }
                if role.tasks.count > Self.previewLimit {
                    Button {
                        guard cardTouch.canActivate else { return }
                        if expanded { expandedMembers.remove(role.memberID) }
                        else { expandedMembers.insert(role.memberID) }
                    } label: {
                        Text(expanded ? language("收起", "Show less", "折りたたむ") : language(
                            "查看更多 (+\(role.tasks.count - Self.previewLimit))",
                            "Show more (+\(role.tasks.count - Self.previewLimit))",
                            "さらに表示 (+\(role.tasks.count - Self.previewLimit))"
                        ))
                        .font(.footnote.weight(.medium))
                        .foregroundStyle(palette.accent)
                        .frame(maxWidth: .infinity, minHeight: 44)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(.leading, 24)
            .padding(.top, 8)
        }
    }

    private func roleCard(_ role: LiveOrgRole) -> some View {
        let kind = SmartTeamStatusKind.org(role.status, needsAttention: role.needsAttention)
        let color = kind.color(in: palette)
        let attention = role.needsAttention || kind == .waiting
        let model = role.model.flatMap { $0.isEmpty ? nil : $0 } ?? SessionInventory.providerName(role.provider)
        return Button {
            guard cardTouch.canActivate else { return }
            if let dispatchID = role.dispatchID, !dispatchID.isEmpty {
                onSelectRole(dispatchID)
            } else {
                onNotice(language(
                    "角色「\(role.name)」正在等待前置任务完成后派发",
                    "Tasks for “\(role.name)” will be dispatched after their prerequisites finish.",
                    "「\(role.name)」は前提タスクの完了後に割り当てられます。"
                ))
            }
        } label: {
            VStack(alignment: .leading, spacing: 5) {
                HStack(spacing: 7) {
                    ProviderLogo(provider: role.provider, size: 16)
                    Text(role.name)
                        .font(.subheadline.weight(.semibold))
                        .foregroundStyle(palette.ink)
                        .lineLimit(2)
                    Spacer(minLength: 0)
                    if attention {
                        SmartTeamStatusDot(color: palette.warning)
                            .accessibilityHidden(true)
                    }
                    if role.dispatchID?.isEmpty == false {
                        Image(systemName: "chevron.right")
                            .font(.caption2.weight(.semibold))
                            .foregroundStyle(palette.muted)
                            .accessibilityHidden(true)
                    }
                }
                HStack(spacing: 6) {
                    SmartTeamStatusDot(color: color)
                    Text(SmartTeamLabels.role(role.status).localized(in: language))
                        .fontWeight(.medium)
                        .foregroundStyle(color)
                        .fixedSize(horizontal: true, vertical: false)
                    Text(model)
                        .foregroundStyle(palette.muted)
                        .lineLimit(1)
                }
                .font(.caption)
                if role.worktreeBranch?.isEmpty == false || role.reworkCount > 0 {
                    HStack(spacing: 6) {
                        if let branch = role.worktreeBranch, !branch.isEmpty {
                            Text(branch)
                                .font(.caption.monospaced())
                                .foregroundStyle(palette.muted)
                                .lineLimit(1)
                                .truncationMode(.middle)
                        }
                        if role.reworkCount > 0 {
                            let count = role.reworkCount
                            Text(language("返工 \(count) 次", "Reworked \(count)×", "手戻り \(count) 回"))
                                .font(.caption2.weight(.semibold))
                                .foregroundStyle(palette.warning)
                                .padding(.horizontal, 7)
                                .padding(.vertical, 3)
                                .background(palette.warning.opacity(0.12), in: Capsule())
                                .fixedSize(horizontal: true, vertical: false)
                        }
                    }
                }
            }
            .padding(12)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(palette.paper, in: RoundedRectangle(cornerRadius: 12))
            .overlay {
                RoundedRectangle(cornerRadius: 12)
                    .strokeBorder(attention || kind == .failed ? color.opacity(0.65) : palette.line)
            }
            .contentShape(RoundedRectangle(cornerRadius: 12))
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("team.org.role.\(role.id)")
    }

    private func taskCard(_ task: LiveOrgTask, role: LiveOrgRole) -> some View {
        let color = SmartTeamStatusKind.org(task.status, needsAttention: false).color(in: palette)
        return Button {
            guard cardTouch.canActivate else { return }
            selectedTask = SmartTeamTaskDetail(role: role, task: task, dispatches: run?.dispatches ?? [])
        } label: {
            HStack(spacing: 6) {
                SmartTeamStatusDot(color: color)
                Text(SmartTeamLabels.task(task.status).localized(in: language))
                    .font(.caption2.weight(.semibold))
                    .foregroundStyle(color)
                    .fixedSize(horizontal: true, vertical: false)
                VStack(alignment: .leading, spacing: 3) {
                    Text(task.title)
                        .font(.footnote.weight(.medium))
                        .foregroundStyle(palette.ink)
                        .lineLimit(2)
                    if task.status == "waiting_deps", !task.depsTitles.isEmpty {
                        Text(language("等待：", "Waiting: ", "待機：") + task.depsTitles.joined(separator: "、"))
                            .font(.caption2)
                            .foregroundStyle(palette.muted)
                            .lineLimit(1)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 5)
            .frame(minHeight: 44)
            .background(palette.paper, in: RoundedRectangle(cornerRadius: 9))
            .overlay { RoundedRectangle(cornerRadius: 9).strokeBorder(palette.line) }
            .contentShape(RoundedRectangle(cornerRadius: 9))
        }
        .buttonStyle(.plain)
        .accessibilityHint(language("查看交付详情", "View delivery details", "成果の詳細を表示"))
        .accessibilityIdentifier("team.org.task.\(task.id)")
    }
}

private struct OrgChartFrames: PreferenceKey {
    enum Node: Hashable {
        case master
        case role(String)
        case task(String, String)
        case placeholder(String)
    }

    static let space = "smart-team-chart"
    static let defaultValue: [Node: CGRect] = [:]

    static func reduce(value: inout [Node: CGRect], nextValue: () -> [Node: CGRect]) {
        value.merge(nextValue(), uniquingKeysWith: { _, latest in latest })
    }

    static func measure(_ node: Node) -> some View {
        GeometryReader { geometry in
            Color.clear.preference(key: Self.self, value: [node: geometry.frame(in: .named(space))])
        }
    }
}

private struct SmartTeamOrgConnections: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.scenePhase) private var scenePhase
    @State private var expiredThrough = Date.distantPast

    let frames: [OrgChartFrames.Node: CGRect]
    let roles: [LiveOrgRole]
    let deadlines: [TeamOrgRoleStatusTracker.Node: Date]
    let motionEnabled: Bool
    let palette: NaroWorkspacePalette

    private struct Branch {
        let role: Connection
        let tasks: [Connection]
    }

    private struct Connection {
        let index: Int
        let path: SmartTeamPulsePath
        let status: String
        let deadline: Date?
        let period: TimeInterval

        var isExecuting: Bool { status == "working" || status == "reworking" }
    }

    var body: some View {
        let branches = branches()
        let lines = lines(for: branches)
        let connections = branches.flatMap { [$0.role] + $0.tasks }
        let motionAllowed = motionEnabled && !reduceMotion && scenePhase == .active
        let now = max(Date.now, expiredThrough)
        let returnDeadline = motionAllowed ? connections.compactMap(\.deadline).filter { $0 > now }.max() : nil
        let animating = motionAllowed && (returnDeadline != nil || connections.contains(where: \.isExecuting))

        TimelineView(.animation(minimumInterval: 1.0 / 30, paused: !animating)) { timeline in
            Canvas { context, _ in
                context.stroke(lines, with: .color(palette.line), style: StrokeStyle(lineWidth: 1.25, lineCap: .round, lineJoin: .round))
                guard animating else { return }
                for connection in connections {
                    if connection.isExecuting {
                        let progress = SmartTeamPulsePath.downProgress(
                            at: timeline.date.timeIntervalSinceReferenceDate, index: connection.index, period: connection.period
                        )
                        let color = connection.status == "reworking" ? palette.warning : palette.accent
                        drawPulse(at: connection.path.sample(at: progress), color: color, in: context)
                    }
                    if let deadline = connection.deadline,
                       let progress = SmartTeamPulsePath.returnProgress(at: timeline.date, deadline: deadline) {
                        drawPulse(at: connection.path.sample(at: progress), color: palette.online, in: context)
                    }
                }
            }
        }
        .task(id: returnDeadline) {
            guard let returnDeadline else { return }
            let delay = max(0, returnDeadline.timeIntervalSinceNow)
            do {
                try await Task.sleep(for: .seconds(delay))
                try Task.checkCancellation()
                expiredThrough = returnDeadline
            } catch {}
        }
    }

    private func branches() -> [Branch] {
        guard let master = frames[.master] else { return [] }
        let roleLeading = roles.compactMap { frames[.role($0.id)]?.minX }.min() ?? master.minX
        let trunkX = min(master.minX, roleLeading) - 18
        return roles.enumerated().compactMap { index, role in
            guard let frame = frames[.role(role.id)] else { return nil }
            let roleConnection = Connection(
                index: index, path: SmartTeamPulsePath(master: master, role: frame, trunkX: trunkX),
                status: role.status, deadline: deadlines[.role(role.id)], period: 1.4
            )
            let taskTrunkX = frame.minX + 11
            var tasks: [Connection] = role.tasks.enumerated().compactMap { taskIndex, task in
                guard let taskFrame = frames[.task(role.id, task.id)] else { return nil }
                return Connection(
                    index: taskIndex, path: SmartTeamPulsePath(role: frame, task: taskFrame, trunkX: taskTrunkX),
                    status: task.status, deadline: deadlines[.task(task.id)], period: 1.3
                )
            }
            if let placeholder = frames[.placeholder(role.id)] {
                tasks.append(Connection(index: 0, path: SmartTeamPulsePath(role: frame, task: placeholder, trunkX: taskTrunkX),
                                        status: "", deadline: nil, period: 1.3))
            }
            return Branch(role: roleConnection, tasks: tasks)
        }
    }

    private func lines(for branches: [Branch]) -> Path {
        var lines = Path()
        if let last = branches.last {
            lines.addLines(Array(last.role.path.points.dropLast()))
        }
        for branch in branches {
            lines.addLines(Array(branch.role.path.points.suffix(2)))
            if let last = branch.tasks.last {
                lines.addLines(Array(last.path.points.dropLast()))
            }
            for task in branch.tasks {
                lines.addLines(Array(task.path.points.suffix(2)))
            }
        }
        return lines
    }

    private func drawPulse(at point: CGPoint, color: Color, in context: GraphicsContext) {
        let layers: [(radius: CGFloat, opacity: Double)] = [(7, 0.18), (4.2, 0.42), (2.1, 1)]
        for (radius, opacity) in layers {
            let rect = CGRect(x: point.x - radius, y: point.y - radius, width: radius * 2, height: radius * 2)
            context.fill(Path(ellipseIn: rect), with: .color(color.opacity(opacity)))
        }
    }
}

struct SmartTeamStatusDot: View {
    let color: Color

    var body: some View {
        Circle().fill(color).frame(width: 6, height: 6).accessibilityHidden(true)
    }
}

struct SmartTeamStatusPill: View {
    let title: String
    let color: Color

    var body: some View {
        HStack(spacing: 5) {
            SmartTeamStatusDot(color: color)
            Text(title).font(.caption.weight(.semibold))
        }
        .foregroundStyle(color)
        .padding(.horizontal, 8)
        .padding(.vertical, 4)
        .background(color.opacity(0.12), in: Capsule())
    }
}

extension SmartTeamStatusKind {
    func color(in palette: NaroWorkspacePalette) -> Color {
        switch self {
        case .working, .reworking: palette.accent
        case .waiting: palette.warning
        case .failed: palette.danger
        case .completed: palette.online
        case .idle: palette.muted
        }
    }
}

extension SmartTeamLabels {
    func localized(in language: NaroLanguage) -> String {
        switch self {
        case .working: language(rawValue, "Working", "作業中")
        case .reworking: language(rawValue, "Reworking", "修正中")
        case .awaitingApproval: language(rawValue, "Awaiting approval", "承認待ち")
        case .awaitingAnswer: language(rawValue, "Awaiting answer", "回答待ち")
        case .awaitingPrerequisites, .pendingPrerequisites: language(rawValue, "Waiting on dependencies", "前提タスク待ち")
        case .failed: language(rawValue, "Failed", "エラー")
        case .completed, .done: language(rawValue, "Completed", "完了")
        case .idle: language(rawValue, "Idle", "待機中")
        case .inProgress: language(rawValue, "In progress", "進行中")
        case .ready: language(rawValue, "Ready", "準備完了")
        case .stopped: language(rawValue, "Stopped", "停止")
        }
    }
}
