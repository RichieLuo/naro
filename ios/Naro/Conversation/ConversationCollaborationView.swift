import SwiftUI

struct ConversationCollaborationActivity: View {
    @Environment(\.naroLanguage) private var language
    let store: ConversationCollaborationStore
    let selection: ConversationCollaborationSelection
    let onOpen: () -> Void

    var body: some View {
        let helpers = store.matching(selection).flatMap(\.helpers)
        if !helpers.isEmpty {
            let pending = helpers.filter { !$0["approval"].isNull || !$0["question"].isNull }.count
            let active = helpers.filter { !["completed", "failed", "stopped"].contains($0["status"].string) }.count
            Button(action: onOpen) {
                HStack(spacing: 10) {
                    ConversationTeamMark()
                        .foregroundStyle(pending > 0 ? Color.orange : Color.accentColor)
                    VStack(alignment: .leading, spacing: 3) {
                        Text(language("智能团队动态", "Smart Team Activity", "スマートチームの状況"))
                            .font(.subheadline.weight(.semibold))
                        Text(
                            pending > 0
                                ? language("待你处理 \(pending) 项", "\(pending) awaiting your input", "\(pending) 件の対応待ち")
                                : active > 0
                                    ? language("\(active) 位成员正在协作", "\(active) active", "\(active) 名が作業中")
                                    : language("\(helpers.count) 项协作已完成", "\(helpers.count) completed", "\(helpers.count) 件完了")
                        )
                        .font(.caption)
                        .foregroundStyle(.secondary)
                    }
                    Spacer()
                    Image(systemName: "chevron.right")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.tertiary)
                }
                .padding(12)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .background(.quaternary.opacity(0.45), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
            .accessibilityIdentifier("collaboration.activity")
        }
    }
}

struct ConversationCollaborationView: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var scenePhase
    let store: ConversationCollaborationStore
    let selection: ConversationCollaborationSelection
    @State private var pending: HelperPending?
    @State private var error: String?

    private struct HelperPending: Identifiable {
        let record: String; let helper: String; let question: Bool
        var id: String { record + ":" + helper + ":" + String(question) }
    }

    var body: some View {
        NavigationStack {
            List {
                let records = store.matching(selection).filter { !$0.helpers.isEmpty || !$0.data["error"].string.isEmpty }
                if records.isEmpty {
                    ContentUnavailableView {
                        Label {
                            Text(language("暂无团队动态", "No team activity yet", "まだ活動はありません"))
                        } icon: {
                            ConversationTeamMark(size: 32)
                        }
                    } description: {
                        Text(language("当主 AI 将子任务分配给团队成员时，进度与结果会实时显示在这里。", "Delegated member tasks and results appear here in real time.", "割り当てられた作業と結果がここに表示されます。"))
                    }
                } else {
                    ForEach(records) { record in
                        Section {
                            ForEach(record.helpers, id: \.helperRecordID) { helper in
                                helperRow(helper, record: record)
                            }
                            if !record.data["error"].string.isEmpty {
                                Text(record.data["error"].string).foregroundStyle(.red)
                            }
                        } header: {
                            HStack {
                                Text(language("智能团队", "Smart Team", "スマートチーム"))
                                Spacer()
                                if record.helpers.contains(where: { !["completed", "failed", "stopped"].contains($0["status"].string) }) && record.canStop {
                                    Button(language("全部停止", "Stop all", "すべて停止"), role: .destructive) {
                                        perform(record.id, "stop")
                                    }
                                    .font(.caption)
                                }
                            }
                        }
                    }
                }
                if let error = error ?? store.error {
                    Section {
                        Text(error).font(.footnote).foregroundStyle(.red)
                    }
                }
            }
            .navigationTitle(language("智能团队动态", "Smart Team Activity", "スマートチーム"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button(language("关闭")) { dismiss() } } }
            .refreshable { await store.refresh() }
            .sheet(item: $pending) { request in
                ConversationHelperPendingView(store: store, collaborationID: request.record, helperID: request.helper, isQuestion: request.question)
                    .id(store.accessRevision)
            }
            .task(id: scenePhase) {
                guard scenePhase == .active else { return }
                while !Task.isCancelled && store.client.paired {
                    await store.refresh()
                    try? await Task.sleep(for: .seconds(2))
                }
            }
            .onChange(of: store.accessRevision) { _, _ in pending = nil; error = nil }
        }
        .id(store.accessRevision)
    }

    private func helperRow(_ helper: JSON, record: ConversationCollaboration) -> some View {
        let provider = helper["profile"]["provider"].string
        let name = helper["profile"]["name"].optionalString.flatMap { $0.isEmpty ? nil : $0 } ?? SessionInventory.providerName(provider)
        let modelID = [helper["reported_model"], helper["profile"]["model"]]
            .compactMap(\.optionalString)
            .first { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
        let modelName = modelID.map { store.client.modelCatalogs.displayLabel(for: $0, provider: provider) }
            ?? SessionInventory.providerName(provider)
        let status = helper["status"].string
        let changes = helper["attempts"].array.last?["changes"].array ?? []

        return VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                Circle()
                    .fill(ConversationHelperLabels.engineColor(provider))
                    .frame(width: 8, height: 8)
                Text(name).font(.subheadline.weight(.semibold))
                Text(modelName)
                    .font(.caption2)
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, 6)
                    .padding(.vertical, 2)
                    .background(.quaternary, in: Capsule())
                    .accessibilityIdentifier("collaboration.model.\(helper["id"].string)")
                Spacer()
                Text(ConversationHelperLabels.status(status, language))
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(ConversationHelperLabels.statusColor(status))
            }

            if !helper["goal"].string.isEmpty {
                Text(helper["goal"].string)
                    .font(.subheadline)
                    .textSelection(.enabled)
            }

            if !helper["error"].string.isEmpty {
                Text(helper["error"].string).font(.footnote).foregroundStyle(.red)
            }

            if !helper["approval"]["id"].string.isEmpty {
                Button {
                    pending = .init(record: record.id, helper: helper["id"].string, question: false)
                } label: {
                    Text(language("处理审批请求", "Review approval", "承認を確認"))
                        .font(.subheadline.weight(.semibold))
                        .multilineTextAlignment(.center)
                        .frame(maxWidth: .infinity, alignment: .center)
                }
                .buttonStyle(.borderedProminent)
                .accessibilityIdentifier("collaboration.approval.\(helper["id"].string)")
            }

            if !helper["question"]["id"].string.isEmpty {
                Button {
                    pending = .init(record: record.id, helper: helper["id"].string, question: true)
                } label: {
                    Label(language("回答成员提问", "Answer question", "質問に回答"), systemImage: "questionmark.bubble")
                        .font(.subheadline.weight(.semibold))
                }
                .buttonStyle(.borderedProminent)
                .accessibilityIdentifier("collaboration.question.\(helper["id"].string)")
            }

            if !helper["output"].string.isEmpty {
                ConversationHelperPublicReply(
                    client: store.client,
                    text: helper["output"].string,
                    work: helper["work"],
                    cwd: record.data["cwd"].string
                )
            }

            if !changes.isEmpty {
                DisclosureGroup(language("文件改动（\(changes.count)）", "Changed files (\(changes.count))", "変更ファイル（\(changes.count)）")) {
                    ForEach(changes, id: \.self["path"].string) { diff in
                        NavigationLink(diff["path"].string) {
                            ConversationHelperDiffView(diff: diff)
                        }
                    }
                }
                .font(.caption)
            }

            if !["completed", "failed", "stopped", "stopping"].contains(status) {
                Button(language("停止此成员", "Stop member", "停止"), role: .destructive) {
                    perform(record.id, "stop_helper", fields: ["helper_id": helper["id"]])
                }
                .font(.caption)
                .disabled(store.mutating || !store.client.online)
                .accessibilityIdentifier("collaboration.stopHelper.\(helper["id"].string)")
            }
        }
        .buttonStyle(.borderless)
        .padding(.vertical, 6)
    }

    private func perform(_ id: String, _ action: String, fields: [String: JSON] = [:]) {
        Task {
            do { try await store.action(id, action, fields: fields); error = nil }
            catch { self.error = error.localizedDescription }
        }
    }
}

private struct ConversationHelperPendingView: View {
    @Environment(\.naroLanguage) private var language
    @Environment(\.dismiss) private var dismiss
    let store: ConversationCollaborationStore
    let collaborationID: String
    let helperID: String
    let isQuestion: Bool
    @State private var questionDraft = ConversationQuestionDraft()
    @State private var expectedID: String?
    @State private var error: String?
    private var helper: JSON? { store.record(collaborationID)?.helpers.first { $0["id"].string == helperID } }
    private var request: JSON { helper?[isQuestion ? "question" : "approval"] ?? .null }

    var body: some View {
        Group {
            if let expectedID, request["id"].string == expectedID, store.accessError == nil {
                if isQuestion {
                    ConversationQuestionSheet(id: expectedID, request: request, submit: { values, id in
                        try await store.action(
                            collaborationID,
                            "answer",
                            fields: [
                                "helper_id": .text(helperID),
                                "question_id": .text(id),
                                "answers": .record(values.mapValues { .list($0.map(JSON.text)) })
                            ]
                        )
                    }, draft: $questionDraft)
                    .disabled(store.mutating || !store.client.online)
                } else {
                    NavigationStack {
                        Form {
                            Text(request["title"].string).font(.headline)
                            if !request["details"].string.isEmpty {
                                Text(request["details"].string).font(.footnote.monospaced()).textSelection(.enabled)
                            }
                            let options = ConversationCollaboration.oneTimeOptions(request)
                            if options.isEmpty {
                                Button(language("允许", "Allow", "許可")) { approve(["allow": true]) }
                                    .accessibilityIdentifier("collaboration.approval.allowOnce")
                                Button(language("拒绝", "Deny", "拒否"), role: .destructive) { approve(["allow": false]) }
                                    .accessibilityIdentifier("collaboration.approval.deny")
                            } else {
                                ForEach(options, id: \.helperRecordID) { option in
                                    Button(
                                        option["label"].string,
                                        role: ["reject_once", "reject_always"].contains(option["kind"].string) ? .destructive : nil
                                    ) {
                                        approve(["option_id": option["id"]])
                                    }
                                    .accessibilityIdentifier("collaboration.approval.option.\(option["id"].string)")
                                }
                            }
                            if let error { Text(error).font(.footnote).foregroundStyle(.red) }
                        }
                        .disabled(store.mutating || !store.client.online)
                        .navigationTitle(language("审批请求", "Approval", "承認"))
                        .toolbar { ToolbarItem(placement: .cancellationAction) { Button(language("关闭")) { dismiss() } } }
                    }
                }
            } else {
                ContentUnavailableView(
                    language("请求已结束", "Request completed", "要求は終了しました"),
                    systemImage: "checkmark.circle"
                )
            }
        }
        .task { expectedID = request["id"].optionalString }
        .onChange(of: store.accessRevision) { _, _ in questionDraft = .init(); dismiss() }
        .onChange(of: request["id"].optionalString) { _, value in if expectedID != nil && value != expectedID { dismiss() } }
        .interactiveDismissDisabled(store.mutating)
    }

    private func approve(_ fields: [String: JSON]) {
        guard let expectedID, request["id"].string == expectedID else { return }
        Task {
            do {
                try await store.action(
                    collaborationID,
                    "approve",
                    fields: fields.merging(["helper_id": .text(helperID), "approval_id": .text(expectedID)]) { _, value in value }
                )
                dismiss()
            } catch {
                self.error = error.localizedDescription
                await store.refresh()
            }
        }
    }
}
