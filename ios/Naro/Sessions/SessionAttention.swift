import Foundation

enum SessionAttentionStatus: CaseIterable {
    case unreadReply, error, pendingApproval
}

struct SessionAttention: Identifiable, Equatable {
    struct Failure: Hashable {
        let runID: String
        let message: String
    }

    struct Receipt: Hashable {
        let id: String
        let endpoint: String
        var reply: String?
        var failure: Failure?

        var payload: [String: JSON] {
            var fields: [String: JSON] = [:]
            if let reply { fields["unread_reply"] = .text(reply) }
            if let failure { fields["unread_error"] = .text(failure.runID) }
            return fields
        }

        func hide(from entry: inout SessionAttention) {
            guard entry.id == id else { return }
            if entry.unreadReply == reply { entry.unreadReply = nil }
            if entry.unreadError?.runID == failure?.runID { entry.unreadError = nil }
        }
    }

    let provider: String
    let sessionID: String?
    let runID: String
    let title: String
    var unreadReply: String?
    var unreadError: Failure?
    let pendingApprovalRunID: String?

    var id: String { sessionID.map { "conv:\($0)" } ?? "run:\(runID)" }

    var statuses: Set<SessionAttentionStatus> {
        var result: Set<SessionAttentionStatus> = []
        if unreadReply != nil { result.insert(.unreadReply) }
        if unreadError != nil { result.insert(.error) }
        if pendingApprovalRunID != nil { result.insert(.pendingApproval) }
        return result
    }

    init?(_ data: JSON) {
        guard let provider = data["provider"].optionalString,
              let runID = data["run_id"].optionalString, !runID.isEmpty else { return nil }
        self.provider = provider
        self.runID = runID
        sessionID = data["conversation_id"].optionalString ?? data["session_id"].optionalString
        title = data["title"].string
        unreadReply = data["unread_reply"].optionalString
        let error = data["unread_error"]
        unreadError = error["run_id"].optionalString.map { Failure(runID: $0, message: error["message"].string) }
        pendingApprovalRunID = data["pending_approval"]["run_id"].optionalString
        if statuses.isEmpty { return nil }
    }

    var choice: SessionChoice {
        SessionChoice(target: ConversationTarget(
            id: id, provider: provider, sessionID: sessionID, title: title, initialRunID: pendingApprovalRunID
        ))
    }

    @MainActor var receipt: Receipt? {
        guard unreadReply != nil || unreadError != nil else { return nil }
        let endpoint = sessionID.map { "/conversations/\(NaroClient.segment($0))/attention" }
            ?? "/runs/\(NaroClient.segment(runID))/attention"
        return Receipt(id: id, endpoint: endpoint, reply: unreadReply, failure: unreadError)
    }
}
