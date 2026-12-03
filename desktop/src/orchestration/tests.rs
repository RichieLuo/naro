//! Unit tests for Naro Orchestration store, DAG unlocking, mailbox, and worktree lifecycle.
use super::*;
use crate::engine::Provider;
use serde_json::json;
use std::path::PathBuf;

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "naro-orch-test-{name}-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn dag_tasks_unlock_and_worker_tools_settle_cleanly() {
    let dir = TempDir::new("dag");
    let service = crate::service::Service::default();
    let orch = Orchestrator::open_at(
        service,
        "http://127.0.0.1:9/api/local/orchestration-tools".into(),
        &dir.0,
    )
    .unwrap();

    // Prepare coordinator turn (default enabled, zero profile config required).
    let mut req: crate::engine::TurnRequest = serde_json::from_value(json!({
        "provider": "codex",
        "session_id": "coord-sess-1",
        "cwd": dir.0,
        "prompt": "Refactor auth module in phases"
    }))
    .unwrap();
    let coord_token = orch
        .prepare_coordinator(&mut req, "parent-run-1", None)
        .unwrap()
        .expect("coordinator should get orchestration token by default");
    assert!(req.helper_tools.is_some());
    assert_eq!(req.helper_tools.as_ref().unwrap().role, ToolRole::Coordinator);

    // Create two DAG tasks where task2 depends on task1.
    let t1 = orch
        .call_tool(
            &coord_token,
            "naro_task_create",
            json!({"title": "Phase 1", "spec": "Design schema", "request_id": "req-t1"}),
        )
        .unwrap();
    assert_eq!(t1["status"], "ready");
    let t1_id = t1["task_id"].as_str().unwrap().to_owned();

    // Idempotent replay returns same task_id.
    let t1_replay = orch
        .call_tool(
            &coord_token,
            "naro_task_create",
            json!({"title": "Phase 1", "spec": "Design schema", "request_id": "req-t1"}),
        )
        .unwrap();
    assert_eq!(t1_replay["task_id"], t1["task_id"]);

    let t2 = orch
        .call_tool(
            &coord_token,
            "naro_task_create",
            json!({"title": "Phase 2", "spec": "Implement API", "deps": [&t1_id]}),
        )
        .unwrap();
    assert_eq!(t2["status"], "pending");
    let t2_id = t2["task_id"].as_str().unwrap().to_owned();

    // Only t1 should appear in ready_only list.
    let ready = orch
        .call_tool(&coord_token, "naro_task_list", json!({"ready_only": true}))
        .unwrap();
    assert_eq!(ready["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(ready["tasks"][0]["task_id"], t1_id);

    // Simulate a dispatched worker for t1 and test worker progress, ask, and done.
    let run_id = t1["run_id"].as_str().unwrap().to_owned();
    let ts = store::now_unix();
    let disp_id = "disp_test001".to_owned();
    {
        let s = orch.0.store.lock().unwrap();
        s.upsert_dispatch(&WorkerDispatch {
            id: disp_id.clone(),
            run_id: run_id.clone(),
            task_id: t1_id.clone(),
            title: "Phase 1".into(),
            spec: "Design schema".into(),
            provider: Provider::Codex,
            model: None,
            reasoning_effort: None,
            permission_mode: None,
            worktree_mode: "current".into(),
            worktree_path: None,
            worktree_branch: None,
            base_commit: None,
            worker_session_id: None,
            worker_run_id: None,
            status: "running".into(),
            outcome: None,
            summary: String::new(),
            files_modified: vec![],
            output: String::new(),
            error: None,
            reported_model: None,
            progress_note: None,
            progress_updated_at: None,
            approval: None,
            question: None,
            retry_of_dispatch_id: None,
            failure_count: 0,
            depth: 1,
            keep_open: false,
            cleared: false,
            origin_client_id: None,
            created_at: ts,
            updated_at: ts,
            ended_at: None,
        })
        .unwrap();
    }
    let worker_tok = "w".repeat(64);
    orch.0.tokens.lock().unwrap().insert(
        worker_tok.clone(),
        runtime::TokenGrant::Worker {
            run_id: run_id.clone(),
            dispatch_id: disp_id.clone(),
        },
    );

    // Passive progress update.
    orch.call_tool(
        &worker_tok,
        "naro_progress",
        json!({"note": "Inspecting models"}),
    )
    .unwrap();
    let snap = orch.snapshot(&run_id).unwrap().unwrap();
    assert_eq!(
        snap.dispatches[0].progress_note.as_deref(),
        Some("Inspecting models")
    );

    // Worker asks coordinator a question.
    let ask_res = orch
        .call_tool(
            &worker_tok,
            "naro_ask",
            json!({"question": "Should IDs be UUID or ULID?"}),
        )
        .unwrap();
    assert_eq!(ask_res["status"], "waiting_answer");
    let snap = orch.snapshot(&run_id).unwrap().unwrap();
    assert_eq!(snap.pending_questions.len(), 1);

    // Worker finishes -> settles t1 and automatically unlocks t2!
    let done_res = orch
        .call_tool(
            &worker_tok,
            "naro_worker_done",
            json!({
                "outcome": "succeeded",
                "summary": "Schema designed and validated.",
                "files_modified": ["schema.sql"]
            }),
        )
        .unwrap();
    assert_eq!(done_res["settled"], true);
    assert_eq!(done_res["unblocked_tasks"], 1);

    let ready_after = orch
        .call_tool(&coord_token, "naro_task_list", json!({"ready_only": true}))
        .unwrap();
    assert_eq!(ready_after["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(ready_after["tasks"][0]["task_id"], t2_id);

    // Private keys are always rejected.
    let err = orch
        .call_tool(
            &coord_token,
            "naro_task_create",
            json!({"spec": "-----BEGIN RSA PRIVATE KEY-----\nabc\n-----END RSA PRIVATE KEY-----"}),
        )
        .unwrap_err();
    assert!(err.contains("私钥"));
}

#[test]
fn coordinator_turn_override_disables_orchestration_cleanly() {
    let dir = TempDir::new("disable");
    let service = crate::service::Service::default();
    let orch = Orchestrator::open_at(
        service,
        "http://127.0.0.1:9/api/local/orchestration-tools".into(),
        &dir.0,
    )
    .unwrap();

    let mut req: crate::engine::TurnRequest = serde_json::from_value(json!({
        "provider": "claude",
        "session_id": "s-off",
        "cwd": dir.0,
        "prompt": "Just answer directly",
        "orchestration": {"enabled": false}
    }))
    .unwrap();
    let token = orch.prepare_coordinator(&mut req, "r1", None).unwrap();
    assert!(token.is_none());
    assert!(req.helper_tools.is_none());
}

#[test]
fn git_worktree_create_diff_merge_and_cleanup_roundtrip() {
    let repo = TempDir::new("wt-repo");
    let wt_base = TempDir::new("wt-base");

    let run = |dir: &std::path::Path, args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(dir)
            .args(args)
            .output()
            .expect("git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    };

    run(&repo.0, &["init", "-b", "main"]);
    run(&repo.0, &["config", "user.name", "Naro Test"]);
    run(&repo.0, &["config", "user.email", "test@naro.local"]);
    run(&repo.0, &["config", "commit.gpgsign", "false"]);
    std::fs::write(repo.0.join("app.txt"), "v1\n").unwrap();
    run(&repo.0, &["add", "."]);
    run(&repo.0, &["commit", "-m", "init"]);

    // 1. Create isolated worktree
    let info = crate::git::worktree_create(&repo.0, "Fix Login Flow", &wt_base.0).unwrap();
    assert!(info.path.is_dir());
    assert!(info.branch.starts_with("naro/fix-login-flow-"));

    // 2. Worker edits inside isolated worktree without touching main repo
    std::fs::write(info.path.join("app.txt"), "v1\nv2-from-worker\n").unwrap();
    std::fs::write(info.path.join("new.txt"), "hello\n").unwrap();
    assert_eq!(std::fs::read_to_string(repo.0.join("app.txt")).unwrap(), "v1\n");

    // 3. Diff against base commit sees both modified and new files
    let diff = crate::git::worktree_diff(&info.path, &info.base_commit).unwrap();
    assert!(diff.files.iter().any(|f| f == "app.txt"));
    assert!(diff.files.iter().any(|f| f == "new.txt"));
    assert!(diff.added >= 1);
    assert!(diff.diff.contains("+v2-from-worker"));

    // 4. Merge worktree branch cleanly into main repo
    let merged = crate::git::worktree_merge(&info.repo_root, &info.path, &info.branch, "Worker merge")
        .unwrap();
    assert!(merged.contains(&info.branch));
    assert_eq!(
        std::fs::read_to_string(repo.0.join("app.txt")).unwrap(),
        "v1\nv2-from-worker\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo.0.join("new.txt")).unwrap(),
        "hello\n"
    );

    // 5. Cleanup worktree and branch
    crate::git::worktree_remove(&info.repo_root, &info.path, Some(&info.branch), true).unwrap();
    assert!(!info.path.exists());
}

#[test]
fn mcp_bridge_enforces_coordinator_vs_worker_tool_scoping() {
    let coord_tools = crate::orchestration_bridge::tool_definitions_for(ToolRole::Coordinator);
    let worker_tools = crate::orchestration_bridge::tool_definitions_for(ToolRole::Worker);
    assert_eq!(coord_tools.as_array().unwrap().len(), 8);
    assert_eq!(worker_tools.as_array().unwrap().len(), 4);

    assert!(crate::orchestration_bridge::is_allowed_tool(
        ToolRole::Coordinator,
        "naro_worker_start"
    ));
    assert!(!crate::orchestration_bridge::is_allowed_tool(
        ToolRole::Coordinator,
        "naro_worker_done"
    ));
    assert!(crate::orchestration_bridge::is_allowed_tool(
        ToolRole::Worker,
        "naro_worker_done"
    ));
    assert!(!crate::orchestration_bridge::is_allowed_tool(
        ToolRole::Worker,
        "naro_worker_start"
    ));
}
