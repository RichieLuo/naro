import Foundation

@main
struct ConversationCollaborationTypesTests {
    static func main() throws {
        let catalog: JSON = [
            "default_model": "cli-one",
            "models": [
                ["id": "cli-one", "label": "One", "reasoning_efforts": [["id": "deep", "label": "Deep"]], "default_reasoning_effort": "deep", "fast_mode": true, "default_fast_mode": true],
                ["id": "cli-two", "label": "Two", "reasoning_efforts": [], "fast_mode": false]
            ],
            "permission_modes": [
                ["id": "ask", "label": "Ask"],
                ["id": "bypass", "label": "Bypass"]
            ]
        ]
        let capabilities: JSON = [
            "engines": [
                ["provider": "codex", "can_call_helpers": true, "can_be_helper": true, "read_only": true],
                ["provider": "claude", "can_call_helpers": true, "can_be_helper": true, "read_only": true],
                ["provider": "antigravity", "can_call_helpers": true, "can_be_helper": true, "read_only": true]
            ],
            "limits": ["max_helpers": 12, "max_attempts": 48, "concurrency": 4, "timeout_seconds": 1800]
        ]
        let permissions: JSON = [
            "permission_modes": [
                ["provider": "codex", "id": "ask", "compatible": true],
                ["provider": "codex", "id": "bypass", "compatible": true]
            ]
        ]

        var authorization = ConversationHelperAuthorization()
        precondition(authorization.scope == "session")
        authorization.profiles = [.init(provider: "codex"), .init(provider: "antigravity")]
        precondition(authorization.valid(caller: "codex", catalogs: ["codex": catalog], capabilities: capabilities, permissions: permissions))
        precondition(authorization.valid(caller: "antigravity", catalogs: ["codex": catalog], capabilities: capabilities, permissions: permissions))

        let profile = authorization.profiles[0]
        precondition(!profile.readOnly && profile.model == nil && profile.permissionMode == nil)
        precondition(profile.selectedChoice(catalog)?.defaultReasoningEffort == "deep")
        precondition(profile.selectedChoice(catalog)?.defaultFastMode == true)
        precondition(profile.json["reasoning_effort"].isNull && profile.json["fast_mode"].isNull)
        precondition(ConversationHelperAuthorization(authorization.json) == authorization)

        var explicit = profile
        explicit.selectModel("cli-one", catalog: catalog)
        explicit.reasoningEffort = "deep"
        explicit.fastMode = false
        explicit.permissionMode = "bypass"
        precondition(explicit.problems(catalog: catalog, capabilities: capabilities, permissions: permissions).isEmpty)

        explicit.selectModel("cli-two", catalog: catalog)
        precondition(explicit.reasoningEffort == nil && explicit.fastMode == nil && explicit.permissionMode == "bypass")
        explicit.selectProvider("antigravity")
        precondition(explicit.model == nil && explicit.permissionMode == nil && !explicit.readOnly)

        let disabled = ConversationHelperAuthorization.disabled
        precondition(!disabled.enabled && disabled.scope == "session" && disabled.profiles.isEmpty)

        let data: JSON = [
            "id": "record", "parent_provider": "codex", "parent_session_id": "parent", "parent_run_id": "run",
            "scope": "session", "status": "active", "revision": 7,
            "authorization": authorization.json,
            "helpers": [[
                "id": "helper", "profile": ["provider": "claude"], "session_id": "current", "run_id": "helper-run",
                "attempts": [["id": "attempt", "session_id": "older", "run_id": "older-run", "work": ["agents": [["id": "native-child"]]]]]
            ]]
        ]
        let record = ConversationCollaboration(data: data)
        precondition(record.reusable && record.revision == 7)
        precondition(record.memberSessionKeys == ["claude:current", "claude:older", "claude:native-child"])
        precondition(record.memberRunIDs == ["helper-run", "older-run"])

        let options: JSON = ["options": [["id": "once", "kind": "allow_once"], ["id": "deny", "kind": "reject_once"], ["id": "always", "kind": "allow_always"]]]
        precondition(ConversationCollaboration.oneTimeOptions(options).map { $0["id"].string } == ["once", "deny", "always"])

        let permissionChoices = ConversationHelperPermissionChoice.from(catalog, host: permissions, provider: "codex")
        precondition(permissionChoices.filter(\.compatible).map(\.id) == ["ask", "bypass"])

        print("Smart Teams iOS types tests passed")
    }
}
