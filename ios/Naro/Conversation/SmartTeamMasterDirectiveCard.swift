import SwiftUI

struct SmartTeamMasterDirectiveCard: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme

    let directive: SmartTeamMasterDirective
    let searchTerm: String?
    let onFile: (String) -> Void

    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }

    var body: some View {
        Group {
            if directive.body.isEmpty {
                heading
            } else {
                SmartTeamDisclosure {
                    heading
                } summary: {
                    Text(highlighted(directive.summary))
                        .font(.footnote)
                        .foregroundStyle(palette.muted)
                        .lineLimit(2)
                } detail: {
                    ChatMarkdown(text: directive.body, highlight: searchTerm, onFile: onFile)
                        .equatable()
                        .font(.footnote)
                        .foregroundStyle(palette.ink)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        }
        .padding(.horizontal, 13)
        .padding(.vertical, 11)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(palette.soft.opacity(0.65), in: RoundedRectangle(cornerRadius: 12))
        .overlay { RoundedRectangle(cornerRadius: 12).strokeBorder(palette.line) }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("team.masterDirective")
    }

    private var heading: some View {
        VStack(alignment: .leading, spacing: 4) {
            Label(language("Master → 成员", "Master → Member", "Master → メンバー"), systemImage: "tray.and.arrow.down")
                .font(.caption.weight(.medium))
                .foregroundStyle(palette.muted)
            SmartTeamStatusPill(title: statusTitle, color: directive.kind == .rework ? palette.warning : palette.accent)
            if let title = directive.title, !title.isEmpty {
                Text(highlighted(title))
                    .font(.footnote.weight(.semibold))
                    .foregroundStyle(palette.ink)
            }
        }
    }

    private var statusTitle: String {
        switch directive.kind {
        case .dispatch: language("Master 派发任务", "Master assigned a task", "Master がタスクを割り当て")
        case .rework: language("Master 打回返工", "Master requested rework", "Master がやり直しを依頼")
        case .instruction: language("Master 追加指令", "Master sent instructions", "Master からの追加指示")
        case .answer: language("Master 回复提问", "Master answered a question", "Master が質問に回答")
        }
    }

    private func highlighted(_ text: String) -> AttributedString {
        var value = AttributedString(text)
        if let searchTerm { highlightOccurrences(searchTerm, in: &value) }
        return value
    }
}
