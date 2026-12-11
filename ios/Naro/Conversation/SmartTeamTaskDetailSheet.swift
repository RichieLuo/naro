import SwiftUI

struct SmartTeamTaskDetailSheet: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.dismiss) private var dismiss

    let detail: SmartTeamTaskDetail
    let onLocateTask: (String, SmartTeamTaskLocator) -> Void

    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }
    private var task: LiveOrgTask { detail.task }
    private var status: String { SmartTeamLabels.task(task.status).localized(in: language) }

    var body: some View {
        VStack(spacing: 0) {
            heading
            Divider()
            ScrollView {
                VStack(alignment: .leading, spacing: 18) {
                    VStack(alignment: .leading, spacing: 5) {
                        Text(task.title)
                            .font(.title3.weight(.semibold))
                            .accessibilityAddTraits(.isHeader)
                        Text("\(detail.roleName) · \(task.taskID)")
                            .font(.footnote)
                            .foregroundStyle(palette.muted)
                    }
                    if !task.depsTitles.isEmpty {
                        section(language("前置依赖", "Dependencies", "前提タスク")) {
                            Text(task.depsTitles.joined(separator: "、"))
                                .foregroundStyle(palette.muted)
                        }
                    }
                    if let spec = task.spec, !spec.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                        section(language("任务说明", "Task notes", "タスクの説明")) {
                            Text(spec)
                                .textSelection(.enabled)
                                .padding(12)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .background(palette.soft, in: RoundedRectangle(cornerRadius: 10))
                        }
                    }
                    section(language("交付摘要", "Delivery summary", "成果の概要")) {
                        if let summary = task.resultSummary, !summary.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                            Text(summary).textSelection(.enabled)
                        } else {
                            Text(language("当前阶段：", "Current stage: ", "現在の段階：") + status)
                                .foregroundStyle(palette.muted)
                        }
                    }
                    if !task.filesModified.isEmpty {
                        section(language("改动文件", "Changed files", "変更されたファイル")) {
                            Text(task.filesModified.joined(separator: "\n"))
                                .font(.footnote.monospaced())
                                .textSelection(.enabled)
                                .padding(12)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .background(palette.soft, in: RoundedRectangle(cornerRadius: 10))
                        }
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(20)
            }
            Divider()
            actions
        }
        .foregroundStyle(palette.ink)
        .background(palette.paper)
    }

    private var heading: some View {
        let title = language("任务交付详情", "Task delivery details", "タスクの成果詳細")
        let color = SmartTeamStatusKind.org(task.status, needsAttention: false).color(in: palette)
        return HStack(spacing: 8) {
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) {
                    Text(title).font(.headline).accessibilityAddTraits(.isHeader)
                    SmartTeamStatusPill(title: status, color: color)
                }
                VStack(alignment: .leading, spacing: 5) {
                    Text(title).font(.headline).accessibilityAddTraits(.isHeader)
                    SmartTeamStatusPill(title: status, color: color)
                }
            }
            Spacer(minLength: 0)
            Button(language("关闭", "Close", "閉じる"), systemImage: "xmark") {
                dismiss()
            }
            .labelStyle(.iconOnly)
            .font(.subheadline.weight(.semibold))
            .foregroundStyle(palette.muted)
            .frame(width: 44, height: 44)
            .background(palette.soft, in: Circle())
            .contentShape(Circle())
            .buttonStyle(.plain)
            .accessibilityIdentifier("team.taskDetail.close")
        }
        .padding(.horizontal, 20)
        .padding(.top, 16)
        .padding(.bottom, 8)
    }

    private var actions: some View {
        VStack(spacing: 8) {
            Button {
                guard let dispatchID = detail.dispatchID else { return }
                onLocateTask(dispatchID, SmartTeamTaskLocator(taskID: task.taskID, title: task.title))
                dismiss()
            } label: {
                Text(language(
                    "在会话中定位此任务", "Find this task in the conversation", "会話内でこのタスクを表示"
                ))
                .font(.subheadline.weight(.semibold))
                .foregroundStyle(detail.dispatchID == nil ? palette.muted : palette.onAccent)
                .multilineTextAlignment(.center)
                .frame(maxWidth: .infinity, minHeight: 44)
            }
            .buttonStyle(.borderedProminent)
            .tint(palette.accent)
            .disabled(detail.dispatchID == nil)
            .accessibilityIdentifier("team.taskDetail.locate")
            if detail.dispatchID == nil {
                let explanation = detail.isUndispatched ? language(
                    "该任务尚未派发，正等待前置任务完成",
                    "This task will be dispatched after its prerequisites finish.",
                    "このタスクは前提タスクの完了後に割り当てられます。"
                ) : language(
                    "暂无可定位的成员会话记录",
                    "No member conversation is available to locate this task.",
                    "このタスクを表示できるメンバー会話がありません。"
                )
                Text(explanation)
                    .font(.footnote)
                    .foregroundStyle(palette.muted)
                    .multilineTextAlignment(.center)
            }
        }
        .padding(.horizontal, 20)
        .padding(.vertical, 12)
    }

    private func section<Content: View>(_ title: String, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title)
                .font(.subheadline.weight(.semibold))
                .accessibilityAddTraits(.isHeader)
            content()
                .font(.subheadline)
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}
