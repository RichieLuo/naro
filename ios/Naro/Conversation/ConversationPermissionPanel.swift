import SwiftUI

@MainActor
struct ConversationPermissionPresentation {
    let model: ConversationModel
    let language: NaroLanguage

    var title: String { language(model.targetProvider == "antigravity" ? "CLI 执行模式" : "权限") }

    var followsSession: Bool {
        model.catalog?["default_permission_mode"].isNull != false && model.targetProvider != "codex"
    }

    var selectedMode: JSON? {
        model.permissions.first { $0["id"].optionalString == model.effectivePermission }
    }

    private var activeMode: JSON? {
        guard model.runID != nil, model.snapshot?["status"].string == "running",
              model.activeRunProvider == model.targetProvider else { return nil }
        return model.snapshot?["active_permission_mode"]
    }

    var activeReplyLabel: String? {
        guard let label = activeMode?["label"].optionalString else { return nil }
        return language("当前回复使用{mode}。", ["mode": language(label)])
    }

    var accessibilityLabel: String {
        if let activeReplyLabel { return activeReplyLabel }
        let label = selectedMode?["label"].optionalString ?? (followsSession ? "跟随会话" : nil)
        guard let label else { return title }
        return language("{category}：{mode}", ["category": title, "mode": language(label)])
    }

    var icon: String {
        switch activeMode?["id"].optionalString ?? selectedMode?["id"].optionalString {
        case nil, "request-approval", "manual", "default": "lock"
        case "full-access", "bypassPermissions", "turbo": "lock.open"
        case "approve-for-me", "auto": "checkmark.shield"
        case "acceptEdits", "accept-edits": "pencil.line"
        case "plan": "list.bullet.clipboard"
        case "dontAsk": "hand.raised.slash"
        default: "slider.horizontal.3"
        }
    }
}

struct ConversationPermissionPanel: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.colorScheme) private var colorScheme
    let model: ConversationModel
    let maxHeight: CGFloat
    let onDismiss: () -> Void

    private var palette: NaroWorkspacePalette { NaroWorkspacePalette(colorScheme) }

    var body: some View {
        let permission = ConversationPermissionPresentation(model: model, language: language)
        ConversationComposerPanel(maxHeight: maxHeight, onDismiss: onDismiss) {
            VStack(alignment: .leading, spacing: 11) {
                Text(permission.title)
                    .font(.system(size: 16, weight: .semibold))
                    .foregroundStyle(palette.ink)
                    .padding(.horizontal, 7)
                    .accessibilityAddTraits(.isHeader)
                    .accessibilityIdentifier("conversation.permissionPanelTitle")
                if let active = permission.activeReplyLabel { hint(active) }
                if model.runID != nil {
                    hint(language("下条开启新回复的消息使用此设置。"))
                }
                VStack(spacing: 2) {
                    if permission.followsSession {
                        choice(nil, label: language("跟随会话"))
                    }
                    ForEach(model.permissions, id: \.permissionModeID) { option in
                        choice(option.permissionModeID, label: language(option["label"].string))
                    }
                }
                .disabled(model.permissionLoading || model.permissionWriting || model.submitting)
                if let description = permission.selectedMode?["description"].optionalString, !description.isEmpty {
                    hint(language(description))
                }
                if !model.notice.isEmpty { hint(language(model.notice)) }
            }
            .padding(11)
        }
    }

    private func choice(_ id: String?, label: String) -> some View {
        let selected = id == model.effectivePermission
        return ConversationSettingChoice(label: label, selected: selected, showsProgress: selected && model.permissionWriting) {
            Task { await model.setPermission(id) }
        }
        .accessibilityIdentifier("conversation.permission.\(id ?? "session")")
    }

    private func hint(_ text: String) -> some View {
        Text(text)
            .font(.system(size: 13))
            .foregroundStyle(palette.muted)
            .padding(.horizontal, 7)
            .fixedSize(horizontal: false, vertical: true)
    }
}

private extension JSON {
    var permissionModeID: String? { self["id"].optionalString }
}
