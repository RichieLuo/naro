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
        Self.symbolName(for: activeMode?["id"].optionalString ?? selectedMode?["id"].optionalString)
    }

    static func symbolName(for id: String?) -> String {
        switch id {
        case nil, "request-approval", "workspace-write", "manual", "default": "lock"
        case "full-access", "danger-full-access", "bypassPermissions", "turbo": "lock.open"
        case "approve-for-me", "auto": "checkmark.shield"
        case "acceptEdits", "accept-edits": "pencil.line"
        case "plan": "list.bullet.clipboard"
        case "read-only": "eye"
        case "dontAsk": "hand.raised.slash"
        default: "slider.horizontal.3"
        }
    }

    static func isHighRisk(_ id: String?) -> Bool {
        matchesHighRisk(id)
    }
}

private func matchesHighRisk(_ id: String?) -> Bool {
    switch id {
    case "full-access", "danger-full-access", "bypassPermissions", "turbo": true
    default: false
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
            VStack(alignment: .leading, spacing: 9) {
                Text(permission.title)
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(palette.muted)
                    .padding(.horizontal, 6)
                    .accessibilityAddTraits(.isHeader)
                    .accessibilityIdentifier("conversation.permissionPanelTitle")
                Divider().overlay(palette.line)
                if permission.activeReplyLabel != nil || model.runID != nil {
                    VStack(alignment: .leading, spacing: 3) {
                        if let active = permission.activeReplyLabel { hint(active) }
                        if model.runID != nil {
                            hint(language("下条开启新回复的消息使用此设置。"))
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 8)
                    .background(RoundedRectangle(cornerRadius: 9, style: .continuous).fill(palette.soft))
                }
                VStack(spacing: 5) {
                    if permission.followsSession {
                        choice(nil, label: language("跟随会话"), description: nil)
                    }
                    ForEach(model.permissions, id: \.permissionModeID) { option in
                        let desc = option["description"].optionalString.flatMap {
                            $0.isEmpty ? nil : language($0)
                        }
                        choice(option.permissionModeID, label: language(option["label"].string), description: desc)
                    }
                }
                .disabled(model.permissionLoading || model.permissionWriting || model.submitting)
                if !model.notice.isEmpty { hint(language(model.notice)).padding(.horizontal, 6) }
            }
            .padding(10)
        }
    }

    private func choice(_ id: String?, label: String, description: String?) -> some View {
        let selected = id == model.effectivePermission
        let highRisk = ConversationPermissionPresentation.isHighRisk(id)
        let symbol = id == nil ? "slider.horizontal.3" : ConversationPermissionPresentation.symbolName(for: id)
        let badgeBackground: Color = if highRisk && selected {
            palette.danger.opacity(0.14)
        } else if selected {
            palette.accent.opacity(0.14)
        } else {
            palette.soft
        }
        let iconColor: Color = if highRisk {
            palette.danger
        } else if selected {
            palette.accent
        } else {
            palette.muted
        }
        let rowFill: Color = if selected && highRisk {
            palette.dangerSurface
        } else if selected {
            palette.tint
        } else {
            .clear
        }
        let rowStroke: Color = if selected && highRisk {
            palette.danger.opacity(0.32)
        } else if selected {
            palette.tintLine
        } else {
            .clear
        }
        let checkColor = highRisk ? palette.danger : palette.accent

        return Button {
            Task { await model.setPermission(id) }
        } label: {
            HStack(alignment: description == nil ? .center : .top, spacing: 10) {
                ZStack {
                    RoundedRectangle(cornerRadius: 8, style: .continuous)
                        .fill(badgeBackground)
                        .frame(width: 28, height: 28)
                    Image(systemName: symbol)
                        .font(.system(size: 13, weight: .medium))
                        .foregroundStyle(iconColor)
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text(label)
                        .font(.system(size: 14, weight: selected ? .semibold : .medium))
                        .foregroundStyle(palette.ink)
                        .fixedSize(horizontal: false, vertical: true)
                    if let description {
                        Text(description)
                            .font(.system(size: 12))
                            .foregroundStyle(palette.muted)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                Spacer(minLength: 4)
                if selected && model.permissionWriting {
                    ProgressView()
                        .controlSize(.small)
                        .padding(.top, description == nil ? 0 : 2)
                } else if selected {
                    Image(systemName: "checkmark")
                        .font(.system(size: 12, weight: .bold))
                        .foregroundStyle(checkColor)
                        .padding(.top, description == nil ? 0 : 2)
                }
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 9)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(
                RoundedRectangle(cornerRadius: 11, style: .continuous)
                    .fill(rowFill)
                    .overlay(
                        RoundedRectangle(cornerRadius: 11, style: .continuous)
                            .strokeBorder(rowStroke, lineWidth: 1)
                    )
            )
            .contentShape(RoundedRectangle(cornerRadius: 11, style: .continuous))
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(selected ? .isSelected : [])
        .accessibilityIdentifier("conversation.permission.\(id ?? "session")")
    }

    private func hint(_ text: String) -> some View {
        Text(text)
            .font(.system(size: 12))
            .foregroundStyle(palette.muted)
            .fixedSize(horizontal: false, vertical: true)
    }
}

private extension JSON {
    var permissionModeID: String? { self["id"].optionalString }
}
