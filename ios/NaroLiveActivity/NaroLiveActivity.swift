import ActivityKit
import SwiftUI
import WidgetKit

@main
struct NaroLiveActivity: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: NaroActivityAttributes.self) { context in
            let view = ActivityPresentation(context: context, inDynamicIsland: false)
            view.lockScreen
                .widgetURL(view.conversationURL)
                .activityBackgroundTint(Color(uiColor: .systemBackground).opacity(0.52))
        } dynamicIsland: { context in
            let view = ActivityPresentation(context: context, inDynamicIsland: true)
            return DynamicIsland {
                DynamicIslandExpandedRegion(.leading) {
                    view.brand(size: 24)
                }
                DynamicIslandExpandedRegion(.trailing) {
                    view.indicator
                }
                DynamicIslandExpandedRegion(.bottom) {
                    view.details
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.top, 5)
                }
            } compactLeading: {
                view.brand(size: 22)
            } compactTrailing: {
                view.phaseIndicator
            } minimal: {
                view.minimal
            }
            .widgetURL(view.conversationURL)
            .keylineTint(view.tint)
        }
    }
}

private struct ActivityPresentation {
    let context: ActivityViewContext<NaroActivityAttributes>
    let inDynamicIsland: Bool

    private var foreground: Color { inDynamicIsland ? .white : .primary }
    private var subduedForeground: Color { inDynamicIsland ? .white.opacity(0.72) : .secondary }

    var conversationURL: URL? {
        context.attributes.conversationURL(state: context.state)
    }

    var lockScreen: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 8) {
                brand(size: 19)
                    .frame(width: 22)
                if let hostName {
                    Text(hostName)
                        .privacySensitive()
                } else {
                    Text(engineName ?? "Naro")
                }
                Spacer(minLength: 4)
                if taskTitle != nil {
                    statusLabel(status)
                        .foregroundStyle(subduedForeground)
                        .layoutPriority(1)
                }
            }
            .font(.footnote.weight(.medium))
            .foregroundStyle(foreground)
            .lineLimit(1)
            .minimumScaleFactor(0.82)

            HStack(spacing: 8) {
                lockScreenStageCue
                if let taskTitle {
                    Text(taskTitle)
                        .privacySensitive()
                        .accessibilityIdentifier("naro.live-activity.title")
                } else {
                    statusLabel(status)
                }
                Spacer(minLength: 0)
                if showsElapsedTime {
                    indicator
                }
            }
            .font(.callout.weight(.semibold))
            .foregroundStyle(foreground)
            .lineLimit(1)
            .minimumScaleFactor(0.82)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 9)
    }

    private var lockScreenStageCue: some View {
        let cueTint = showsElapsedTime ? Color(red: 1, green: 156.0 / 255, blue: 105.0 / 255) : tint
        return Image(systemName: symbol)
            .font(.system(size: 11, weight: .semibold))
            .foregroundStyle(foreground)
            .frame(width: 22, height: 22)
            .background(cueTint.opacity(0.19), in: RoundedRectangle(cornerRadius: 7))
            .accessibilityHidden(true)
    }

    var details: some View {
        VStack(alignment: .leading, spacing: 3) {
            if let taskTitle {
                Text(taskTitle)
                    .font(.headline)
                    .foregroundStyle(foreground)
                    .privacySensitive()
                    .accessibilityIdentifier("naro.live-activity.title")
                statusLabel(engineName.map { "\(status) · \($0)" } ?? status)
                    .font(.subheadline.weight(.medium))
                    .foregroundStyle(subduedForeground)
            } else {
                statusLabel(status)
                    .font(.headline)
                    .foregroundStyle(foreground)
                if let engineName {
                    Text(engineName)
                        .font(.subheadline.weight(.medium))
                        .foregroundStyle(subduedForeground)
                }
            }
        }
        .lineLimit(1)
        .minimumScaleFactor(0.82)
        .accessibilityElement(children: .combine)
    }

    private func statusLabel(_ text: String) -> some View {
        Text(text).accessibilityIdentifier("naro.live-activity.status")
    }

    var indicator: some View {
        Group {
            if showsElapsedTime {
                ActivityElapsedTime(start: context.attributes.startedAt,
                                    locale: Locale(identifier: context.state.language),
                                    accessibilityTitle: elapsedTimeLabel)
                    .monospacedDigit()
                    .foregroundStyle(foreground)
            } else {
                phaseIndicator
            }
        }
        .font(.subheadline.weight(.semibold))
    }

    private var showsElapsedTime: Bool {
        !context.isStale && context.state.phase == .running
    }

    var phaseIndicator: some View {
        Image(systemName: symbol)
            .font(.subheadline.weight(.semibold))
            .foregroundStyle(tint)
            .accessibilityLabel(status)
    }

    var minimal: some View {
        Group {
            if !context.isStale && (context.state.phase == .running || context.state.phase == .submitting) {
                brand(size: 22)
            } else {
                indicator
            }
        }
    }

    func brand(size: CGFloat) -> some View {
        NaroActivityMark(size: size, inDynamicIsland: inDynamicIsland)
    }

    var tint: Color {
        if context.isStale { return subduedForeground }
        switch context.state.phase {
        case .submitting, .running: return foreground.opacity(0.84)
        case .waitingForApproval: return .orange
        case .completed: return .green
        case .failed: return .red
        case .stopped: return subduedForeground
        }
    }

    private var symbol: String {
        if context.isStale { return "arrow.clockwise" }
        switch context.state.phase {
        case .submitting: return "hourglass"
        case .running: return operation?.symbol ?? "clock"
        case .waitingForApproval: return inputOperation?.symbol ?? "exclamationmark.circle.fill"
        case .completed: return "checkmark.circle.fill"
        case .failed: return "xmark.circle.fill"
        case .stopped: return "stop.circle.fill"
        }
    }

    private var engineName: String? {
        switch context.attributes.engine {
        case "codex": return "Codex"
        case "claude": return "Claude Code"
        case "antigravity": return "Antigravity"
        default: return nil
        }
    }

    private var status: String {
        if context.isStale {
            return localized("待同步", "Awaiting sync", "同期待ち")
        }
        switch context.state.phase {
        case .submitting: return localized("正在提交", "Submitting", "送信中")
        case .running: return operation?.label ?? localized("运行中", "Running", "実行中")
        case .waitingForApproval: return inputOperation?.label ?? localized("等待处理", "Action needed", "対応待ち")
        case .completed: return localized("已完成", "Completed", "完了")
        case .failed: return localized("运行失败", "Run failed", "実行に失敗")
        case .stopped: return localized("已停止", "Stopped", "停止済み")
        }
    }

    private var taskTitle: String? {
        nonEmpty(context.state.sessionTitle) ?? nonEmpty(context.state.taskTitle)
    }

    private var hostName: String? {
        nonEmpty(context.state.hostName)
    }

    private func nonEmpty(_ value: String?) -> String? {
        guard let value = value?.trimmingCharacters(in: .whitespacesAndNewlines), !value.isEmpty else { return nil }
        return value
    }

    private var operation: (label: String, symbol: String)? {
        if let inputOperation { return inputOperation }
        switch context.state.operation {
        case "starting": return (localized("正在启动", "Starting", "起動中"), "hourglass")
        case "thinking": return (localized("正在思考", "Thinking", "思考中"), "ellipsis")
        case "reading_files": return (localized("正在读取文件", "Reading files", "ファイルを読み込み中"), "doc.text")
        case "editing_files": return (localized("正在编辑文件", "Editing files", "ファイルを編集中"), "pencil")
        case "running_tests": return (localized("正在运行测试", "Running tests", "テストを実行中"), "checklist")
        case "running_command": return (localized("正在执行命令", "Running a command", "コマンドを実行中"), "terminal")
        case "using_tool": return (localized("正在调用工具", "Using a tool", "ツールを使用中"), "wrench")
        case "searching": return (localized("正在搜索", "Searching", "検索中"), "magnifyingglass")
        case "replying": return (localized("正在生成回复", "Writing a reply", "返信を作成中"), "text.bubble")
        case "stopping": return (localized("正在停止", "Stopping", "停止処理中"), "stop.circle")
        default: return nil
        }
    }

    private var inputOperation: (label: String, symbol: String)? {
        switch context.state.operation {
        case "waiting_for_approval": return (localized("等待确认", "Awaiting approval", "承認待ち"), "exclamationmark.circle.fill")
        case "waiting_for_answer": return (localized("等待回答", "Awaiting an answer", "回答待ち"), "questionmark.circle")
        default: return nil
        }
    }

    private var elapsedTimeLabel: String {
        localized("已运行时间", "Elapsed time", "経過時間")
    }

    private func localized(_ chinese: String, _ english: String, _ japanese: String) -> String {
        switch context.state.language {
        case "zh-CN": return chinese
        case "ja": return japanese
        default: return english
        }
    }
}

private struct ActivityElapsedTime: View {
    @Environment(\.isLuminanceReduced) private var isLuminanceReduced

    let start: Date
    let locale: Locale
    let accessibilityTitle: String

    var body: some View {
        let end = start.addingTimeInterval(8 * 60 * 60)
        if isLuminanceReduced {
            if #available(iOS 18.0, *) {
                Text(.currentDate, format: .timer(countingUpIn: start..<end, showsHours: false,
                                                  maxFieldCount: 1, maxPrecision: .seconds(60)).locale(locale))
                    .lineLimit(1)
                    .minimumScaleFactor(0.8)
                    .multilineTextAlignment(.trailing)
                    .frame(width: 90, alignment: .trailing)
                    .accessibilityHint(accessibilityTitle)
            } else {
                Image(systemName: "clock")
                    .accessibilityLabel(accessibilityTitle)
            }
        } else {
            Text(timerInterval: start...end, countsDown: false)
                .lineLimit(1)
                .minimumScaleFactor(0.8)
                .multilineTextAlignment(.trailing)
                .frame(width: 60, alignment: .trailing)
                .accessibilityHint(accessibilityTitle)
        }
    }
}
