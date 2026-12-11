import SwiftUI

struct SmartTeamChips: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    let model: ConversationModel

    var body: some View {
        ScrollView(.horizontal) {
            HStack(spacing: 6) {
                chip(title: language("单对话", "Solo", "単独の会話"), team: nil)
                ForEach(model.helperStore.teams) { team in
                    chip(title: team.name, team: team)
                        .disabled(team.manager == nil)
                }
            }
            .padding(.horizontal, 16)
        }
        .scrollIndicators(.hidden)
        .frame(maxWidth: 768)
        .accessibilityIdentifier("conversation.teamChoices")
    }

    private func chip(title: String, team: TeamPreset?) -> some View {
        let palette = NaroWorkspacePalette(colorScheme)
        let selected = model.selectedTeamID == team?.id
        return Button {
            Task { await model.selectTeam(team) }
        } label: {
            HStack(spacing: 5) {
                if let provider = team?.manager?.provider, ProviderLogo.asset(for: provider) != nil {
                    ProviderLogo(provider: provider, size: 13)
                } else {
                    Image(systemName: team == nil ? "bubble.left" : "person.2")
                        .accessibilityHidden(true)
                }
                Text(title).lineLimit(1)
            }
            .font(.footnote.weight(selected ? .semibold : .medium))
            .foregroundStyle(selected ? palette.accent : palette.muted)
            .padding(.horizontal, 11)
            .padding(.vertical, 6)
            .background(selected ? palette.tint : palette.soft, in: Capsule())
            .frame(minHeight: 38)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(selected ? .isSelected : [])
        .accessibilityIdentifier("conversation.teamChoice." + (team?.id ?? "solo"))
    }
}

struct SmartTeamTakeoverSheet: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.dismiss) private var dismiss
    @Environment(\.colorScheme) private var colorScheme
    @State private var loading = true
    @State private var bindingTeamID: String?
    @State private var failure: String?

    let model: ConversationModel
    let conversationID: String

    private var store: ConversationCollaborationStore { model.helperStore }
    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }

    var body: some View {
        NavigationStack {
            List {
                if let failure {
                    Label(failure, systemImage: "exclamationmark.circle")
                        .foregroundStyle(palette.danger)
                        .accessibilityIdentifier("conversation.teamTakeover.error")
                }
                ForEach(store.teams) { team in
                    Button { bind(team) } label: { teamRow(team) }
                        .buttonStyle(.plain)
                        .disabled(bindingTeamID != nil || team.manager == nil)
                        .accessibilityIdentifier("conversation.teamTakeover." + team.id)
                }
            }
            .overlay {
                if loading && store.teams.isEmpty {
                    ProgressView()
                } else if store.teams.isEmpty && failure == nil {
                    ContentUnavailableView(language("暂无智能团队", "No smart teams", "スマートチームがありません"),
                                           systemImage: "person.2")
                }
            }
            .refreshable { await refresh() }
            .navigationTitle(language("团队接管", "Team takeover", "チームに引き継ぐ"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(language("关闭")) { dismiss() }.disabled(bindingTeamID != nil)
                }
            }
        }
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
        .interactiveDismissDisabled(bindingTeamID != nil)
        .task { await refresh() }
    }

    private func teamRow(_ team: TeamPreset) -> some View {
        HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 5) {
                Text(team.name).font(.headline)
                if !team.description.isEmpty {
                    Text(team.description).font(.footnote).foregroundStyle(palette.muted)
                }
                HStack(spacing: 6) {
                    ForEach(team.providers, id: \.self) { provider in
                        if ProviderLogo.asset(for: provider) != nil {
                            ProviderLogo(provider: provider, announcesName: true)
                        } else {
                            Text(SessionInventory.providerName(provider, short: true))
                        }
                    }
                    let count = team.members.count
                    Text(language("\(count) 名成员", count == 1 ? "1 member" : "\(count) members", "メンバー \(count) 人"))
                }
                .font(.caption)
                .foregroundStyle(palette.muted)
            }
            Spacer(minLength: 0)
            if bindingTeamID == team.id { ProgressView().controlSize(.small) }
            else { Image(systemName: "chevron.right").font(.caption).foregroundStyle(palette.muted).accessibilityHidden(true) }
        }
        .padding(.vertical, 4)
        .contentShape(Rectangle())
    }

    private func refresh() async {
        await store.refreshTeams()
        failure = store.teamsError ?? store.accessError
        loading = false
    }

    private func bind(_ team: TeamPreset) {
        guard bindingTeamID == nil, model.sessionID == conversationID, model.effectiveTeamID == nil else { return }
        bindingTeamID = team.id
        failure = nil
        Task {
            defer { bindingTeamID = nil }
            do {
                try await store.bindTeam(provider: model.destination.provider, sessionID: conversationID, teamID: team.id)
                dismiss()
            } catch is CancellationError {
            } catch {
                failure = language(error.localizedDescription)
            }
        }
    }
}
