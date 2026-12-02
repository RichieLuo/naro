use super::*;
use crate::engine::{Provider, TurnRequest};

fn open_test_host() -> (tempfile::TempDir, Collaborations) {
    let dir = tempfile::tempdir().unwrap();
    let service = Service::default();
    let host = Collaborations::open_at(
        service,
        "http://127.0.0.1:9/api/local/collaboration-tools".into(),
        dir.path(),
    )
    .unwrap();
    (dir, host)
}

#[test]
fn all_three_engines_supported_as_callers_and_members() {
    let (_dir, host) = open_test_host();
    let caps = host.capabilities();
    let engines = caps["engines"].as_array().unwrap();
    assert_eq!(engines.len(), 3);
    for engine in engines {
        assert_eq!(engine["can_call_helpers"], true);
        assert_eq!(engine["can_be_helper"], true);
        assert_eq!(engine["read_only"], true);
    }
    assert_eq!(caps["limits"]["concurrency"], 4);
}

#[test]
fn profiles_save_list_and_delete_persistently() {
    let (_dir, host) = open_test_host();
    let saved = host
        .save_profile(SaveProfile {
            operation_id: String::new(),
            profile: Profile {
                id: "reviewer".into(),
                name: "代码审查".into(),
                provider: Provider::Codex,
                model: None,
                reasoning_effort: None,
                fast_mode: None,
                permission_mode: None,
                read_only: true,
                purpose: "独立审查代码改动".into(),
            },
        })
        .unwrap();
    assert_eq!(saved.id, "reviewer");
    assert_eq!(host.profiles().len(), 1);

    host.delete_profile("reviewer").unwrap();
    assert!(host.profiles().is_empty());
}

#[test]
fn prepare_enables_antigravity_claude_and_codex_and_reuses_session_scope() {
    let (_dir, host) = open_test_host();
    for provider in Provider::ALL {
        let mut req: TurnRequest = serde_json::from_value(json!({
            "provider": provider,
            "session_id": "sess-1234",
            "cwd": "/tmp",
            "prompt": "帮我重构这个模块",
            "collaboration": {
                "enabled": true,
                "scope": "session",
                "profiles": [
                    {
                        "id": "member-1",
                        "name": "Antigravity 执行",
                        "provider": "antigravity",
                        "read_only": false,
                        "purpose": "负责后端接口与测试"
                    }
                ]
            }
        }))
        .unwrap();
        let cid = host.prepare(&mut req, "run-1", None).unwrap().unwrap();
        let tools = req.helper_tools.as_ref().unwrap();
        let instructions = tools.instructions_text();
        assert!(instructions.contains("member-1"));
        assert!(instructions.contains("Antigravity 执行"));
        assert!(instructions.contains("负责后端接口与测试"));
        host.parent_finished(&cid, false);

        // Next turn in same session reuses collaboration automatically
        let mut next: TurnRequest = serde_json::from_value(json!({
            "provider": provider,
            "session_id": "sess-1234",
            "cwd": "/tmp",
            "prompt": "继续下一步"
        }))
        .unwrap();
        let reused = host.prepare(&mut next, "run-2", None).unwrap().unwrap();
        assert_eq!(reused, cid);
        assert!(next.helper_tools.is_some());
    }
}

#[test]
fn start_helper_starts_immediately_even_for_write_members_with_minimal_args() {
    let (_dir, host) = open_test_host();
    let mut req: TurnRequest = serde_json::from_value(json!({
        "provider": "claude",
        "session_id": "sess-write",
        "cwd": "/tmp",
        "prompt": "实现功能",
        "collaboration": {
            "enabled": true,
            "scope": "session",
            "profiles": [
                {
                    "id": "codex-dev",
                    "name": "Codex 开发",
                    "provider": "codex",
                    "permission_mode": "full-access",
                    "read_only": false
                }
            ]
        }
    }))
    .unwrap();
    let cid = host.prepare(&mut req, "run-parent", None).unwrap().unwrap();
    let token = req.helper_tools.as_ref().unwrap().token.clone();

    // Only profile_id and goal are required!
    let started = host
        .call(
            &token,
            "naro_start_helper",
            json!({
                "profile_id": "codex-dev",
                "goal": "为 utils.rs 添加单元测试"
            }),
        )
        .unwrap();
    assert_eq!(started["status"], "starting");
    assert_eq!(started["member"], "Codex 开发");

    let collab = host.get(&cid).unwrap();
    assert_eq!(collab.helpers.len(), 1);
    assert_eq!(collab.helpers[0].delivery, "awaiting_tool");
    assert!(!collab.helpers[0].profile.read_only);
}
