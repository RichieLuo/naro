import SwiftUI

struct ConversationHelperPublicReply: View {
    let client: NaroClient
    let text: String
    var work: JSON = .null
    let cwd: String
    @State private var file: HelperFile?
    @State private var image: ConversationGallery?
    private struct HelperFile: Identifiable { let path: String; var id: String { path } }

    var body: some View {
        ConversationMessage(
            client: client,
            entry: ["role": "assistant", "text": .text(text), "work": work],
            onImage: { image = ConversationGallery(images: [$0], selected: 0) },
            onFile: { path in file = HelperFile(path: path.hasPrefix("/") ? path : cwd + "/" + path) }
        )
        .sheet(item: $file) { selected in NavigationStack { RemoteFilePreview(client: client, path: selected.path) } }
        .fullScreenCover(item: $image) { gallery in
            ConversationImageViewer(client: client, references: gallery.images, initialIndex: gallery.selected)
        }
    }
}

struct ConversationHelperDiffView: View {
    @Environment(\.naroLanguage) private var language
    let diff: JSON

    var body: some View {
        List {
            if !diff["before"].isNull {
                Section(language("修改前", "Before", "変更前")) {
                    Text(diff["before"].helperDisplayText)
                        .font(.caption.monospaced())
                        .textSelection(.enabled)
                }
            }
            if !diff["after"].isNull {
                Section(language("修改后", "After", "変更後")) {
                    Text(diff["after"].helperDisplayText)
                        .font(.caption.monospaced())
                        .textSelection(.enabled)
                }
            }
        }
        .navigationTitle(diff["path"].string)
        .navigationBarTitleDisplayMode(.inline)
    }
}

enum ConversationHelperLabels {
    static func engineColor(_ provider: String) -> Color {
        switch provider {
        case "claude": Color(red: 0.85, green: 0.47, blue: 0.34)
        case "codex": Color(red: 0.06, green: 0.64, blue: 0.50)
        case "antigravity": Color(red: 0.26, green: 0.52, blue: 0.96)
        default: .accentColor
        }
    }

    static func statusColor(_ status: String) -> Color {
        switch status {
        case "completed": .green
        case "failed": .red
        case "waiting_approval", "waiting_question": .orange
        case "running", "starting": .accentColor
        default: .secondary
        }
    }

    static func status(_ status: String, _ language: NaroLanguage) -> String {
        switch status {
        case "active": language("协作中", "Active", "連携中")
        case "parent_finished": language("已完成", "Done", "完了")
        case "queued_until_parent_idle": language("准备中", "Queued", "準備中")
        case "starting": language("启动中", "Starting", "起動中")
        case "running": language("工作中", "Working", "作業中")
        case "collecting_evidence": language("整理结果", "Finishing", "整理中")
        case "waiting_approval": language("等待审批", "Needs approval", "承認待ち")
        case "waiting_question": language("等待回答", "Needs answer", "回答待ち")
        case "completed": language("已完成", "Completed", "完了")
        case "failed": language("执行失败", "Failed", "失敗")
        case "stopping": language("停止中", "Stopping", "停止中")
        case "stopped": language("已停止", "Stopped", "停止済み")
        default: status
        }
    }
}
