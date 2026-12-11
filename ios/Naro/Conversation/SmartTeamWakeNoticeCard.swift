import SwiftUI

struct SmartTeamWakeNoticeCard: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme

    let notice: SmartTeamWakeNotice
    let searchTerm: String?
    let onFile: (String) -> Void

    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }

    var body: some View {
        let count = notice.reports.count
        VStack(alignment: .leading, spacing: 9) {
            HStack(spacing: 7) {
                Label(language("成员汇报 → Master", "Member reports → Master", "メンバー報告 → Master"), systemImage: "tray")
                    .font(.subheadline.weight(.semibold))
                    .accessibilityAddTraits(.isHeader)
                Text(count, format: .number)
                    .font(.caption2.weight(.semibold).monospacedDigit())
                    .padding(.horizontal, 7)
                    .padding(.vertical, 3)
                    .background(palette.tint, in: Capsule())
                    .accessibilityLabel(language("\(count) 条汇报", "\(count) reports", "報告 \(count) 件"))
            }
            .foregroundStyle(palette.muted)

            ForEach(Array(notice.reports.enumerated()), id: \.offset) { _, report in
                Divider()
                SmartTeamWakeReportRow(report: report, searchTerm: searchTerm, onFile: onFile)
            }
            if !notice.unlockedTasks.isEmpty {
                let titles = notice.unlockedTasks.joined(separator: language("、", ", ", "、"))
                Text(language("已解锁：\(titles)", "Unlocked: \(titles)", "解除済み：\(titles)"))
                    .font(.caption)
                    .foregroundStyle(palette.muted)
            }
        }
        .padding(.horizontal, 13)
        .padding(.vertical, 11)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(palette.soft.opacity(0.65), in: RoundedRectangle(cornerRadius: 12))
        .overlay { RoundedRectangle(cornerRadius: 12).strokeBorder(palette.line) }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("team.wakeNotice")
    }
}

private struct SmartTeamWakeReportRow: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    let report: SmartTeamWakeNotice.Report
    let searchTerm: String?
    let onFile: (String) -> Void

    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }

    var body: some View {
        if report.body.isEmpty && report.files.isEmpty && report.worktreeBranch == nil {
            label
        } else {
            SmartTeamDisclosure {
                label
            } summary: {
                let summary = report.summary
                if !summary.isEmpty {
                    Text(highlighted(summary))
                        .font(.footnote)
                        .foregroundStyle(palette.muted)
                        .lineLimit(2)
                }
            } detail: {
                VStack(alignment: .leading, spacing: 8) {
                    if !report.body.isEmpty {
                        ChatMarkdown(text: report.body, highlight: searchTerm, onFile: onFile)
                            .equatable()
                    }
                    if let branch = report.worktreeBranch {
                        Text(language("Worktree 分支：\(branch)", "Worktree branch: \(branch)", "Worktree ブランチ：\(branch)"))
                            .foregroundStyle(palette.muted)
                            .textSelection(.enabled)
                    }
                    ForEach(report.files, id: \.self) { path in
                        Label(path, systemImage: "doc")
                            .font(.caption.monospaced())
                            .foregroundStyle(palette.muted)
                            .textSelection(.enabled)
                    }
                }
                .font(.footnote)
                .foregroundStyle(palette.ink)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }

    private var label: some View {
        let (title, color) = status
        let count = report.files.count
        let fallbackName = report.fromUser && report.kind != .watchdogAlert
            ? language("用户", "User", "ユーザー") : language("成员", "Member", "メンバー")
        return VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 6) {
                Text(report.memberName ?? fallbackName)
                    .font(.caption.weight(.medium))
                    .foregroundStyle(palette.muted)
                SmartTeamStatusPill(title: title, color: color)
                    .fixedSize(horizontal: true, vertical: false)
            }
            if !report.title.isEmpty {
                Text(highlighted(report.title))
                    .font(.footnote.weight(.semibold))
                    .foregroundStyle(palette.ink)
            }
            if count > 0 {
                Text(language("\(count) 个文件", count == 1 ? "1 file" : "\(count) files", "ファイル \(count) 件"))
                    .font(.caption)
                    .foregroundStyle(palette.muted)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func highlighted(_ text: String) -> AttributedString {
        var value = AttributedString(text)
        if let searchTerm { highlightOccurrences(searchTerm, in: &value) }
        return value
    }

    private var status: (String, Color) {
        switch report.kind {
        case .completed: (language("已完成", "Completed", "完了"), palette.online)
        case .failed: (language("执行失败", "Failed", "実行失敗"), palette.danger)
        case .question: (language("成员提问", "Question", "メンバーからの質問"), palette.accent)
        case .escalation: (language("异常上报", "Issue reported", "問題報告"), palette.warning)
        case .planRejected: (language("方案驳回", "Plan rejected", "計画の却下"), palette.warning)
        case .userIntervention: (language("用户插话", "User intervention", "ユーザーの介入"), palette.accent)
        case .watchdogAlert: (language("超时提醒", "Timeout alert", "タイムアウト通知"), palette.warning)
        case .update: (language("状态更新", "Status update", "状態の更新"), palette.accent)
        }
    }
}

struct SmartTeamDisclosure<Heading: View, Summary: View, Detail: View>: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.conversationSwipeTapGuard) private var swipeTapGuard
    @State private var expanded = false

    @ViewBuilder let heading: () -> Heading
    @ViewBuilder let summary: () -> Summary
    @ViewBuilder let detail: () -> Detail

    var body: some View {
        VStack(alignment: .leading, spacing: 7) {
            header
                .frame(minHeight: 44, alignment: .topLeading)
                .overlay {
                    // Keep visible text outside the button's pressed-state styling.
                    Button(action: toggle) {
                        Color.clear.contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                }
                .accessibilityRepresentation {
                    Button(action: toggle) { header }
                        .accessibilityValue(expanded
                            ? language("已展开", "Expanded", "展開済み")
                            : language("已收起", "Collapsed", "折りたたみ済み"))
                }
            if expanded { detail() }
        }
    }

    private func toggle() {
        guard swipeTapGuard?.canActivate != false else { return }
        expanded.toggle()
    }

    private var header: some View {
        HStack(alignment: .top, spacing: 8) {
            VStack(alignment: .leading, spacing: 4) {
                heading()
                if !expanded { summary() }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            Image(systemName: "chevron.right")
                .font(.caption.weight(.semibold))
                .foregroundStyle(NaroWorkspacePalette(colorScheme).muted)
                .rotationEffect(.degrees(expanded ? 90 : 0))
                .animation(reduceMotion ? nil : .easeInOut(duration: 0.18), value: expanded)
                .accessibilityHidden(true)
        }
    }
}
