import SwiftUI

struct ConversationSetupSheet: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.dismiss) private var dismiss
    let model: ConversationModel

    var body: some View {
        @Bindable var model = model
        return NavigationStack {
            Form {
                Section(language("附加目录")) {
                    TextField(language("电脑上的绝对路径，每行一个目录"), text: $model.draft.setup.directories, axis: .vertical)
                        .lineLimit(2...6)
                        .autocorrectionDisabled()
                        .textInputAutocapitalization(.never)
                }
                Section(language("文件上下文")) {
                    TextField(language("电脑上的绝对路径，每行一个文件"), text: $model.draft.setup.files, axis: .vertical)
                        .lineLimit(2...6)
                        .autocorrectionDisabled()
                        .textInputAutocapitalization(.never)
                }
                if model.destination.provider != "codex" {
                    Section(language("Agent 名称")) {
                        TextField(language("可选，使用 CLI 中已配置的名称"), text: $model.draft.setup.agent)
                            .autocorrectionDisabled()
                            .textInputAutocapitalization(.never)
                    }
                }
                if model.destination.provider == "claude", model.newConversation {
                    Section(language("独立 Worktree")) {
                        TextField(language("可选，输入新 Worktree 名称"), text: $model.draft.setup.worktree)
                            .autocorrectionDisabled()
                            .textInputAutocapitalization(.never)
                    }
                }
            }
            .navigationTitle(language("会话配置", "Session setup", "セッション設定"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button(language("完成", "Done", "完了")) { dismiss() }
                }
            }
        }
    }
}

struct ConversationQuestionDraft {
    var choices: [String: Set<String>] = [:]
    var customEnabled: Set<String> = []
    var customText: [String: String] = [:]
}

struct ConversationQuestionSheet: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.dismiss) private var dismiss
    let id: String
    let request: JSON
    let submit: ([String: [String]], String) async throws -> Void
    @Binding var draft: ConversationQuestionDraft
    @State private var sending = false
    @State private var error = ""

    var body: some View {
        NavigationStack {
            Form {
                ForEach(Array(request["questions"].array.enumerated()), id: \.offset) { _, question in
                    field(question)
                }
                if !error.isEmpty {
                    Text(language(error)).font(.footnote).foregroundStyle(.red)
                }
            }
            .navigationTitle(language("回答问题"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(language("稍后回答")) { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button {
                        Task { await send() }
                    } label: {
                        if sending { ProgressView() }
                        else { Text(language("提交答案")) }
                    }
                    .disabled(sending || answers.values.contains(where: \.isEmpty))
                }
            }
        }
    }

    private func field(_ question: JSON) -> some View {
        let key = question["id"].string
        let options = question["options"].array
        let allowsMultiple = question["multiple"].bool
        return Section {
            if !question["header"].string.isEmpty, question["header"] != question["text"] {
                Text(question["text"].string)
                    .font(.subheadline)
            }
            ForEach(Array(options.enumerated()), id: \.offset) { _, option in
                let label = option["label"].string
                let selected = draft.choices[key]?.contains(label) == true
                choice(label, description: option["description"].string, multiple: allowsMultiple, selected: selected) {
                    if allowsMultiple {
                        if selected { draft.choices[key]?.remove(label) }
                        else { draft.choices[key, default: []].insert(label) }
                    } else {
                        draft.choices[key] = [label]
                        draft.customEnabled.remove(key)
                    }
                }
            }
            if question["allow_custom"].bool {
                if !options.isEmpty {
                    let selected = draft.customEnabled.contains(key)
                    choice(language("自定义答案"), description: "", multiple: allowsMultiple, selected: selected) {
                        if selected, allowsMultiple {
                            draft.customEnabled.remove(key)
                        } else {
                            draft.customEnabled.insert(key)
                            if !allowsMultiple { draft.choices[key] = [] }
                        }
                    }
                }
                if options.isEmpty || draft.customEnabled.contains(key) {
                    let binding = Binding(
                        get: { draft.customText[key] ?? "" },
                        set: { draft.customText[key] = $0 }
                    )
                    if question["secret"].bool {
                        SecureField(language("输入答案"), text: binding)
                    } else {
                        TextField(language("输入答案"), text: binding)
                    }
                }
            }
        } header: {
            Text(question["header"].string.isEmpty ? question["text"].string : question["header"].string)
        }
    }

    private func choice(_ title: String, description: String, multiple: Bool, selected: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(alignment: .top, spacing: 11) {
                Image(systemName: multiple ? (selected ? "checkmark.square.fill" : "square") : (selected ? "largecircle.fill.circle" : "circle"))
                    .imageScale(.large)
                    .foregroundStyle(selected ? Color.accentColor : .secondary)
                VStack(alignment: .leading, spacing: 4) {
                    Text(title).foregroundStyle(.primary)
                    if !description.isEmpty { Text(description).font(.footnote).foregroundStyle(.secondary) }
                }
                Spacer()
            }
            .contentShape(Rectangle())
        }
        .accessibilityAddTraits(selected ? [.isSelected] : [])
    }

    private var answers: [String: [String]] {
        var result: [String: [String]] = [:]
        for question in request["questions"].array {
            let id = question["id"].string
            let options = question["options"].array.map { $0["label"].string }
            var values = options.filter { draft.choices[id]?.contains($0) == true }
            if question["allow_custom"].bool, options.isEmpty || draft.customEnabled.contains(id) {
                let custom = draft.customText[id]?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                if custom.isEmpty {
                    result[id] = []
                    continue
                }
                if !values.contains(custom) { values.append(custom) }
            }
            result[id] = values
        }
        return result
    }

    private func send() async {
        let payload = answers
        guard !sending, !payload.values.contains(where: \.isEmpty) else { return }
        sending = true
        defer { sending = false }
        do {
            try await submit(payload, id)
            dismiss()
        } catch {
            self.error = error.localizedDescription
        }
    }
}
