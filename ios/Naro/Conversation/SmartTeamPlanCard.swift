import SwiftUI

struct SmartTeamPlanCard: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    @State private var feedback = ""
    @State private var editingFeedback = false
    @State private var submitting = false
    @State private var submitted = false
    @State private var failure: String?

    let store: ConversationCollaborationStore
    let runID: String
    let plan: TeamDispatchPlan
    let team: TeamPreset?
    let maxHeight: CGFloat

    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }
    private var trimmedFeedback: String { feedback.trimmingCharacters(in: .whitespacesAndNewlines) }
    private var unavailable: Bool { submitting || submitted || store.mutating }

    var body: some View {
        Group {
            if maxHeight < 150 {
                // Keep all controls reachable in landscape with a keyboard open.
                ScrollView {
                    VStack(alignment: .leading, spacing: 8) { heading; details; controls }
                        .padding(12)
                }
            } else {
                VStack(alignment: .leading, spacing: 8) {
                    heading
                    ViewThatFits(in: .vertical) {
                        details.fixedSize(horizontal: false, vertical: true)
                        ScrollView { details }
                    }
                    controls.fixedSize(horizontal: false, vertical: true)
                }
                .padding(12)
            }
        }
        .frame(maxHeight: maxHeight, alignment: .top)
        .background(palette.paper, in: RoundedRectangle(cornerRadius: 16))
        .overlay {
            RoundedRectangle(cornerRadius: 16).strokeBorder(palette.warning.opacity(0.42))
                .allowsHitTesting(false)
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("conversation.teamPlan")
    }

    private var heading: some View {
        HStack(spacing: 6) {
            Label(language("方案审批", "Review plan", "計画の承認"), systemImage: "checklist")
                .font(.subheadline.weight(.semibold))
                .accessibilityAddTraits(.isHeader)
            Spacer(minLength: 0)
            if submitting { ProgressView().controlSize(.small) }
        }
    }

    private var details: some View {
        let members = Dictionary((team?.members ?? []).map { ($0.id, $0.name) }, uniquingKeysWith: { first, _ in first })
        let titles = Dictionary(plan.items.map { ($0.taskKey, $0.title) }, uniquingKeysWith: { first, _ in first })
        return VStack(alignment: .leading, spacing: 7) {
            if !plan.summary.isEmpty {
                Text(plan.summary)
                    .font(.footnote)
                    .textSelection(.enabled)
            }
            ForEach(plan.items) { item in
                VStack(alignment: .leading, spacing: 3) {
                    let name = members[item.memberID].flatMap { $0.isEmpty ? nil : $0 } ?? item.memberID
                    if !name.isEmpty {
                        Text(name).font(.caption.weight(.semibold)).foregroundStyle(palette.muted)
                    }
                    Text(item.title).font(.footnote.weight(.medium))
                    if !item.deps.isEmpty {
                        let upstream = item.deps.map { titles[$0] ?? $0 }.joined(separator: " · ")
                        Text(language("依赖：", "Depends on: ", "依存先：") + upstream)
                            .font(.caption).foregroundStyle(palette.muted)
                    }
                }
                .accessibilityElement(children: .combine)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var controls: some View {
        VStack(alignment: .leading, spacing: 6) {
            if editingFeedback {
                TextField(language("填写修改意见", "Enter feedback", "修正内容を入力"), text: $feedback, axis: .vertical)
                    .font(.footnote)
                    .lineLimit(1...2)
                    .padding(8)
                    .background(palette.soft, in: RoundedRectangle(cornerRadius: 8))
                    .disabled(unavailable)
                    .accessibilityIdentifier("conversation.teamPlan.feedback")
            }
            if let failure {
                Label(failure, systemImage: "exclamationmark.circle")
                    .font(.caption)
                    .foregroundStyle(palette.danger)
                    .lineLimit(2)
                    .accessibilityIdentifier("conversation.teamPlan.error")
            }
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) { buttons }.fixedSize(horizontal: true, vertical: false)
                VStack(alignment: .leading, spacing: 4) { buttons }
            }
            .controlSize(.small)
            .disabled(unavailable)
        }
    }

    @ViewBuilder private var buttons: some View {
        Button { submit(rejection: nil) } label: {
            Text(language("确认开工", "Approve plan", "承認して開始"))
                .fontWeight(.semibold)
                .foregroundStyle(unavailable ? palette.ink : palette.onAccent)
        }
        .naroGlassButton(prominent: true)
        .tint(unavailable ? palette.soft : palette.accent)
        .accessibilityIdentifier("conversation.teamPlan.approve")
        if editingFeedback {
            Button(language("提交修改意见", "Send feedback", "修正内容を送信")) { submit(rejection: trimmedFeedback) }
                .naroGlassButton()
                .disabled(trimmedFeedback.isEmpty)
                .accessibilityIdentifier("conversation.teamPlan.rejectSubmit")
            Button(language("取消")) { editingFeedback = false }
                .accessibilityIdentifier("conversation.teamPlan.rejectCancel")
        } else {
            Button(language("打回修改", "Request changes", "修正を依頼")) { editingFeedback = true }
                .naroGlassButton()
                .accessibilityIdentifier("conversation.teamPlan.reject")
        }
    }

    private func submit(rejection: String?) {
        guard !unavailable else { return }
        submitting = true
        failure = nil
        Task {
            defer { submitting = false }
            do {
                if let rejection { try await store.rejectPlan(runID: runID, planID: plan.id, feedback: rejection) }
                else { try await store.approvePlan(runID: runID, planID: plan.id) }
                submitted = true
            } catch is CancellationError {
            } catch {
                failure = language(error.localizedDescription)
            }
        }
    }
}
