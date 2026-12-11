//! Unit tests for Naro Orchestration store, DAG unlocking, mailbox, and worktree lifecycle.
use super::*;
use crate::engine::Provider;
use serde_json::json;
use tempfile::TempDir;

fn temp_dir(name: &str) -> TempDir {
    tempfile::Builder::new()
        .prefix(&format!("naro-orch-test-{name}-"))
        .tempdir()
        .unwrap()
}

#[test]
fn dag_tasks_unlock_and_worker_tools_settle_cleanly() {
    let dir = temp_dir("dag");
    let orch = test_orchestrator(&dir);

    // Prepare coordinator turn bound to a team (orchestration is team-only in 2A).
    let team = orch.save_team(team_fixture("", "研发团队")).unwrap();
    let mut req: crate::engine::TurnRequest = serde_json::from_value(json!({
        "provider": "codex",
        "session_id": "coord-sess-1",
        "cwd": dir.path(),
        "prompt": "Refactor auth module in phases"
    }))
    .unwrap();
    req.orchestration = Some(TurnOrchestration {
        enabled: true,
        team_id: Some(team.id.clone()),
    });
    let coord_token = orch
        .prepare_coordinator(&mut req, "parent-run-1", None)
        .unwrap()
        .expect("coordinator should get orchestration token for a team turn");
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
            member_id: None,
            member_name: None,
            wave_id: None,
            rework_count: 0,
            last_activity_at: None,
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
    let dir = temp_dir("disable");
    let orch = test_orchestrator(&dir);

    let mut req: crate::engine::TurnRequest = serde_json::from_value(json!({
        "provider": "claude",
        "session_id": "s-off",
        "cwd": dir.path(),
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
    let repo = temp_dir("wt-repo");
    let wt_base = temp_dir("wt-base");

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

    run(repo.path(), &["init", "-b", "main"]);
    run(repo.path(), &["config", "user.name", "Naro Test"]);
    run(repo.path(), &["config", "user.email", "test@naro.local"]);
    run(repo.path(), &["config", "commit.gpgsign", "false"]);
    run(repo.path(), &["config", "core.autocrlf", "false"]);
    run(repo.path(), &["config", "core.safecrlf", "false"]);
    std::fs::write(repo.path().join("app.txt"), "v1\n").unwrap();
    run(repo.path(), &["add", "."]);
    run(repo.path(), &["commit", "-m", "init"]);

    // 1. Create isolated worktree
    let info = crate::git::worktree_create(repo.path(), "Fix Login Flow", wt_base.path()).unwrap();
    assert!(info.path.is_dir());
    assert!(info.branch.starts_with("naro/fix-login-flow-"));

    // 2. Worker edits inside isolated worktree without touching main repo
    std::fs::write(info.path.join("app.txt"), "v1\nv2-from-worker\n").unwrap();
    std::fs::write(info.path.join("new.txt"), "hello\n").unwrap();
    assert_eq!(std::fs::read_to_string(repo.path().join("app.txt")).unwrap(), "v1\n");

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
        std::fs::read_to_string(repo.path().join("app.txt")).unwrap(),
        "v1\nv2-from-worker\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo.path().join("new.txt")).unwrap(),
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
    assert_eq!(coord_tools.as_array().unwrap().len(), 11);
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

fn team_member(id: &str, name: &str, is_manager: bool) -> TeamMemberPreset {
    TeamMemberPreset {
        id: id.to_owned(),
        name: name.to_owned(),
        role_description: String::new(),
        is_manager,
        provider: Provider::Codex,
        model: None,
        reasoning_effort: None,
        fast_mode: None,
        permission_mode: None,
        system_prompt: String::new(),
        sort_order: 0,
    }
}

fn team_fixture(id: &str, name: &str) -> TeamPreset {
    TeamPreset {
        id: id.to_owned(),
        name: name.to_owned(),
        description: String::new(),
        dispatch_mode: DispatchMode::ConfirmBeforeDispatch,
        default_workspace_policy: WorkspacePolicy::Shared,
        watchdog_timeout_secs: 300,
        members: vec![
            team_member("lead", "架构 Master", true),
            team_member("frontend", "前端开发", false),
        ],
        sort_order: 0,
        created_at: 0,
        updated_at: 0,
    }
}

fn test_orchestrator(dir: &TempDir) -> Orchestrator {
    let service = crate::service::Service::for_test(dir.path());
    Orchestrator::open_at(
        service,
        "http://127.0.0.1:9/api/local/orchestration-tools".into(),
        dir.path(),
    )
    .unwrap()
}

#[cfg(unix)]
#[test]
fn reported_worker_publishes_another_revision_after_each_turn_is_saved() {
    use crate::{
        engine::Role,
        service::{Service, Status, with_mock_multi_engine},
    };
    use std::time::{Duration, Instant};

    with_mock_multi_engine(
        "orchestration::tests::reported_worker_publishes_another_revision_after_each_turn_is_saved",
        |root| {
            let service = Service::for_cli_test(&root.join("state"));
            let orch = Orchestrator::open_at(
                service.clone(),
                "http://127.0.0.1:9/api/local/orchestration-tools".into(),
                &root.join("orchestration"),
            )
            .unwrap();
            service.set_orchestrator(orch.downgrade());
            let mut team = team_fixture("", "History test");
            team.dispatch_mode = DispatchMode::AutoDispatch;
            team.members[1].permission_mode = Some("request-approval".into());
            let team = orch.save_team(team).unwrap();
            let mut request = team_turn_request(&root.join("source"), &team.id);
            let coordinator = orch
                .prepare_coordinator(&mut request, "test-coordinator", None)
                .unwrap()
                .unwrap();
            let start = |title: &str, spec: &str| {
                orch.call_tool(
                    &coordinator,
                    "naro_worker_start",
                    json!({"title": title, "spec": spec, "member_id": "frontend"}),
                )
                .unwrap()
            };
            let first = start("Initial task", "Initial work WAIT_APPROVAL");
            let run_id = first["run_id"].as_str().unwrap();
            let dispatch_id = first["dispatch_id"].as_str().unwrap();
            let read_dispatch = || {
                let snapshot = orch.snapshot(run_id).unwrap().unwrap();
                let dispatch = snapshot
                    .dispatches
                    .into_iter()
                    .find(|row| row.id == dispatch_id)
                    .unwrap();
                (snapshot.run.revision, dispatch)
            };
            let conversation = read_dispatch().1.worker_session_id.unwrap();
            for (index, expected) in ["Initial work", "Rework", "New work"].into_iter().enumerate() {
                if index == 1 {
                    orch.call_tool(
                        &coordinator,
                        "naro_member_reject",
                        json!({"dispatch_id": dispatch_id, "feedback": "Rework WAIT_APPROVAL"}),
                    )
                    .unwrap();
                } else if index == 2 {
                    let next = start("New task", "New work WAIT_APPROVAL");
                    assert_eq!(next["dispatch_id"].as_str(), Some(dispatch_id));
                }
                let (_, dispatch) = read_dispatch();
                assert_eq!(
                    dispatch.worker_session_id.as_deref(),
                    Some(conversation.as_str())
                );
                let worker = service
                    .run(dispatch.worker_run_id.as_deref().unwrap())
                    .unwrap();
                let deadline = Instant::now() + Duration::from_secs(10);
                let approval = loop {
                    let snapshot = worker.snapshot();
                    assert_eq!(snapshot.status, Status::Running);
                    if let Some(approval) = snapshot.approval {
                        break approval.id;
                    }
                    assert!(Instant::now() < deadline, "fixture never requested approval");
                    std::thread::sleep(Duration::from_millis(10));
                };
                let worker_token = orch
                    .0
                    .tokens
                    .lock()
                    .unwrap()
                    .iter()
                    .find_map(|(token, grant)| match grant {
                        runtime::TokenGrant::Worker { dispatch_id: id, .. } if id == dispatch_id => {
                            Some(token.clone())
                        }
                        _ => None,
                    })
                    .unwrap();
                orch.call_tool(
                    &worker_token,
                    "naro_worker_done",
                    json!({"outcome": "succeeded", "summary": "Short worker report"}),
                )
                .unwrap();
                let (reported_revision, reported) = read_dispatch();
                assert_eq!(reported.status, "completed");
                assert_eq!(worker.snapshot().status, Status::Running);
                assert_eq!(
                    service.transcript(&conversation, true).unwrap().messages.len(),
                    index * 2
                );

                worker.approve(&approval, true).unwrap();
                let deadline = Instant::now() + Duration::from_secs(10);
                loop {
                    let (revision, finished) = read_dispatch();
                    if finished.updated_at > reported.updated_at {
                        assert!(revision > reported_revision);
                        assert_eq!(finished.status, "completed");
                        let terminal = worker.snapshot();
                        assert_eq!(terminal.status, Status::Complete);
                        let history = service.transcript(&conversation, true).unwrap();
                        assert_eq!(history.messages.len(), (index + 1) * 2);
                        assert!(terminal.appears_in(&history, index * 2));
                        assert_eq!(history.messages[index * 2].role, Role::User);
                        assert!(history.messages[index * 2].text.contains(expected));
                        let reply = history.messages.last().unwrap();
                        assert_eq!(reply.role, Role::Assistant);
                        assert!(!reply.text.is_empty());
                        assert!(!reply.work.is_empty());
                        break;
                    }
                    assert!(Instant::now() < deadline, "saved turn did not publish a new revision");
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
        },
    );
}

#[test]
fn orchestrator_fixture_persists_projects_only_in_its_temp_dir() {
    let dir = temp_dir("service-isolation");
    let path = dir.path().to_owned();
    let project = {
        let orch = test_orchestrator(&dir);
        orch.0
            .service
            .create_project("Fixture workspace", &[])
            .unwrap()
    };
    assert!(path.join("naro.sqlite3").is_file());
    assert!(project.root_path.starts_with(path.canonicalize().unwrap()));

    let other_dir = temp_dir("service-isolation");
    assert!(
        test_orchestrator(&other_dir)
            .0
            .service
            .projects(true)
            .unwrap()
            .is_empty()
    );
    let reopened = test_orchestrator(&dir);
    assert!(reopened.0.service.project(&project.id).unwrap().is_some());
    drop(reopened);
    drop(dir);
    assert!(!path.exists());
}

#[test]
fn team_crud_preserves_created_at_and_cascades_delete() {
    let dir = temp_dir("team-crud");
    let orch = test_orchestrator(&dir);

    // Create: id is generated with a `team_` prefix, timestamps are stamped.
    let saved = orch.save_team(team_fixture("", "研发团队")).unwrap();
    assert!(saved.id.starts_with("team_"));
    assert_eq!(saved.members.len(), 2);
    assert!(saved.created_at > 0);
    assert_eq!(saved.updated_at, saved.created_at);
    let created_at = saved.created_at;
    let team_id = saved.id.clone();

    // Query and list.
    let got = orch.get_team(&team_id).unwrap().unwrap();
    assert_eq!(got.id, team_id);
    assert_eq!(got.members.len(), 2);
    assert_eq!(orch.list_teams().unwrap().len(), 1);

    // Update: preserve created_at, member add/remove and order are respected.
    let mut updated = saved.clone();
    updated.name = "研发团队（改）".to_owned();
    updated.members = vec![
        team_member("lead", "架构 Master", true),
        team_member("backend", "后端开发", false),
        team_member("frontend", "前端开发", false),
    ];
    let saved2 = orch.save_team(updated).unwrap();
    assert_eq!(saved2.id, team_id);
    assert_eq!(saved2.created_at, created_at);
    assert!(saved2.updated_at >= saved2.created_at);
    let ids: Vec<&str> = saved2.members.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, vec!["lead", "backend", "frontend"]);

    // Bind a session to the team, then delete the team and verify cascading cleanup.
    let binding = orch
        .bind_session_team(Provider::Claude, "sess-1".to_owned(), team_id.clone())
        .unwrap();
    assert_eq!(binding.team_id, team_id);
    assert_eq!(orch.list_session_team_bindings().unwrap().len(), 1);

    assert!(orch.delete_team(&team_id).unwrap());
    assert!(orch.get_team(&team_id).unwrap().is_none());
    assert!(orch.list_session_team_bindings().unwrap().is_empty());
    assert!(!orch.delete_team(&team_id).unwrap());
}

#[test]
fn team_validation_rejects_bad_input_and_autofills_member_ids() {
    let dir = temp_dir("team-validation");
    let orch = test_orchestrator(&dir);

    // Empty (after trim) name.
    assert!(orch.save_team(team_fixture("", "   ")).is_err());

    // Zero managers.
    let mut no_manager = team_fixture("", "团队");
    no_manager.members = vec![team_member("lead", "成员", false)];
    assert!(orch.save_team(no_manager).unwrap_err().contains("Master"));

    // Multiple managers.
    let mut two_managers = team_fixture("", "团队");
    two_managers.members = vec![
        team_member("a", "甲", true),
        team_member("b", "乙", true),
    ];
    assert!(orch.save_team(two_managers).unwrap_err().contains("Master"));

    // Duplicate member id.
    let mut dup = team_fixture("", "团队");
    dup.members = vec![
        team_member("dup", "甲", true),
        team_member("dup", "乙", false),
    ];
    assert!(orch.save_team(dup).unwrap_err().contains("重复"));

    // Empty member ids are auto-generated to distinct stable short IDs.
    let mut auto = team_fixture("", "团队");
    auto.members = vec![
        team_member("", "架构 Master", true),
        team_member("", "前端开发", false),
    ];
    let saved = orch.save_team(auto).unwrap();
    assert!(saved.members[0].id.starts_with("m_"));
    assert_ne!(saved.members[0].id, saved.members[1].id);
}

#[test]
fn old_database_migrates_runs_team_id_column() {
    let dir = temp_dir("migrate");
    let db_path = dir.path().join("orchestration.db");

    // Simulate a pre-team-era database: `runs` table exists without `team_id`.
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE runs (
                id TEXT PRIMARY KEY,
                objective TEXT NOT NULL,
                coordinator_provider TEXT NOT NULL,
                coordinator_session_id TEXT,
                coordinator_run_id TEXT,
                coordinator_model TEXT,
                coordinator_reasoning_effort TEXT,
                coordinator_permission_mode TEXT,
                cwd TEXT NOT NULL,
                status TEXT NOT NULL,
                revision INTEGER NOT NULL DEFAULT 1,
                consumer_generation INTEGER NOT NULL DEFAULT 0,
                origin_client_id TEXT,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
             );",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO runs(id, objective, coordinator_provider, cwd, status, revision, consumer_generation, created_at, updated_at)
             VALUES('run-old', 'objective', 'codex', '/tmp', 'active', 1, 0, 1, 1)",
            [],
        )
        .unwrap();
    }

    // Opening the Store applies the idempotent migration.
    let store = store::Store::open(dir.path()).unwrap();

    // Existing rows survive and read back with `team_id = None`.
    let run = store.get_run("run-old").unwrap().unwrap();
    assert_eq!(run.id, "run-old");
    assert_eq!(run.team_id, None);

    // The new column is fully writable and readable.
    let mut with_team = run.clone();
    with_team.team_id = Some("team_x".to_owned());
    store.upsert_run(&with_team).unwrap();
    let back = store.get_run("run-old").unwrap().unwrap();
    assert_eq!(back.team_id.as_deref(), Some("team_x"));

    // Re-opening is a no-op (idempotent).
    let store2 = store::Store::open(dir.path()).unwrap();
    assert_eq!(store2.get_run("run-old").unwrap().unwrap().team_id.as_deref(), Some("team_x"));
}

#[test]
fn team_member_fast_mode_migrates_and_roundtrips() {
    let dir = temp_dir("fast-mode-migrate");
    let db_path = dir.path().join("orchestration.db");

    // Simulate an older database whose `team_members` table predates `fast_mode`.
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE teams (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                description TEXT NOT NULL DEFAULT '',
                dispatch_mode TEXT NOT NULL DEFAULT 'confirm_before_dispatch',
                default_workspace_policy TEXT NOT NULL DEFAULT 'shared',
                watchdog_timeout_secs INTEGER NOT NULL DEFAULT 300,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
             );
             CREATE TABLE team_members (
                id TEXT NOT NULL,
                team_id TEXT NOT NULL,
                name TEXT NOT NULL,
                role_description TEXT NOT NULL DEFAULT '',
                is_manager INTEGER NOT NULL DEFAULT 0,
                provider TEXT NOT NULL,
                model TEXT,
                reasoning_effort TEXT,
                permission_mode TEXT,
                system_prompt TEXT NOT NULL DEFAULT '',
                sort_order INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (team_id, id)
             );
             INSERT INTO teams(id, name, description, dispatch_mode,
                               default_workspace_policy, watchdog_timeout_secs,
                               created_at, updated_at)
             VALUES('team-old', '旧团队', '', 'confirm_before_dispatch', 'shared', 300, 1, 1);
             INSERT INTO team_members(id, team_id, name, role_description, is_manager,
                                      provider, model, reasoning_effort, permission_mode,
                                      system_prompt, sort_order)
             VALUES('lead', 'team-old', '架构 Master', '', 1, 'codex', NULL, NULL, NULL, '', 0);",
        )
        .unwrap();
    }

    // Opening the Store applies the idempotent migration.
    let store = store::Store::open(dir.path()).unwrap();

    // The new column is present and the legacy row survives with `None`.
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        let mut stmt = conn.prepare("PRAGMA table_info(team_members)").unwrap();
        let cols = stmt
            .query_map([], |row| row.get::<_, String>(1))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert!(cols.iter().any(|col| col == "fast_mode"));
    }
    let legacy = store.get_team("team-old").unwrap().unwrap();
    assert_eq!(legacy.members.len(), 1);
    assert_eq!(legacy.members[0].fast_mode, None);

    // None / Some(false) / Some(true) all roundtrip exactly.
    let mut none_member = team_member("none", "未设置", false);
    none_member.fast_mode = None;
    none_member.sort_order = 0;
    let mut off_member = team_member("lead", "关闭快模式", true);
    off_member.fast_mode = Some(false);
    off_member.sort_order = 1;
    let mut on_member = team_member("fast", "开启快模式", false);
    on_member.fast_mode = Some(true);
    on_member.sort_order = 2;
    let mut team = team_fixture("team-old", "旧团队");
    team.members = vec![none_member, off_member, on_member];
    store.save_team(&team).unwrap();

    let expected: Vec<Option<bool>> = vec![None, Some(false), Some(true)];
    let got = store.get_team("team-old").unwrap().unwrap();
    let actual: Vec<Option<bool>> = got.members.iter().map(|m| m.fast_mode).collect();
    assert_eq!(actual, expected);

    let listed = store.list_teams().unwrap();
    let listed_team = listed.iter().find(|t| t.id == "team-old").unwrap();
    let listed_modes: Vec<Option<bool>> = listed_team.members.iter().map(|m| m.fast_mode).collect();
    assert_eq!(listed_modes, expected);

    // Re-opening is a no-op (idempotent migration, values unchanged).
    drop(store);
    let store2 = store::Store::open(dir.path()).unwrap();
    let back = store2.get_team("team-old").unwrap().unwrap();
    let back_modes: Vec<Option<bool>> = back.members.iter().map(|m| m.fast_mode).collect();
    assert_eq!(back_modes, expected);
}

#[test]
fn team_member_fast_mode_serde_defaults_and_roundtrips() {
    let raw = json!({
        "id": "m1",
        "name": "成员",
        "is_manager": false,
        "provider": "codex"
    });
    let member: TeamMemberPreset = serde_json::from_value(raw).unwrap();
    assert_eq!(member.fast_mode, None);

    let fast = TeamMemberPreset {
        fast_mode: Some(true),
        ..member
    };
    let encoded = serde_json::to_value(&fast).unwrap();
    assert_eq!(encoded["fast_mode"], json!(true));
    let decoded: TeamMemberPreset = serde_json::from_value(encoded).unwrap();
    assert_eq!(decoded.fast_mode, Some(true));
}

#[test]
fn session_team_binding_override_and_unbind() {
    let dir = temp_dir("team-bindings");
    let orch = test_orchestrator(&dir);

    let team_a = orch.save_team(team_fixture("", "团队 A")).unwrap();
    let team_b = orch.save_team(team_fixture("", "团队 B")).unwrap();

    // Bind to a session.
    let b1 = orch
        .bind_session_team(Provider::Claude, "sess-override".to_owned(), team_a.id.clone())
        .unwrap();
    assert_eq!(b1.team_id, team_a.id);

    // Override (team takeover): same session rebinds to a different team.
    let b2 = orch
        .bind_session_team(Provider::Claude, "sess-override".to_owned(), team_b.id.clone())
        .unwrap();
    assert_eq!(b2.team_id, team_b.id);
    let bindings = orch.list_session_team_bindings().unwrap();
    assert_eq!(bindings.len(), 1);
    assert_eq!(bindings[0].team_id, team_b.id);

    // Query by session.
    let got = orch
        .get_session_team_binding(Provider::Claude, "sess-override")
        .unwrap()
        .unwrap();
    assert_eq!(got.team_id, team_b.id);

    // Unknown team is rejected.
    assert!(orch
        .bind_session_team(Provider::Claude, "sess-x".to_owned(), "team_missing".to_owned())
        .is_err());

    // Empty session id is rejected.
    assert!(orch
        .bind_session_team(Provider::Claude, "   ".to_owned(), team_a.id.clone())
        .is_err());

    // Unbind.
    assert!(orch
        .unbind_session_team(Provider::Claude, "sess-override")
        .unwrap());
    assert!(orch
        .get_session_team_binding(Provider::Claude, "sess-override")
        .unwrap()
        .is_none());
    assert!(!orch
        .unbind_session_team(Provider::Claude, "sess-override")
        .unwrap());
}

/// A team that exercises the first-wave dispatch path with the fixture's CLI disabled.
fn team_fixture_offline() -> TeamPreset {
    let mut team = team_fixture("", "研发团队");
    for m in &mut team.members {
        if !m.is_manager {
            m.provider = Provider::DeepSeek;
        }
    }
    team
}

fn member_dispatch(run_id: &str, member_id: &str) -> WorkerDispatch {
    let ts = store::now_unix();
    WorkerDispatch {
        id: format!("disp-{member_id}"),
        run_id: run_id.to_owned(),
        task_id: format!("task-{member_id}"),
        title: "任务".into(),
        spec: "自包含说明".into(),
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
        status: "completed".into(),
        outcome: Some("succeeded".into()),
        summary: String::new(),
        files_modified: vec![],
        output: "已完成".into(),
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
        ended_at: Some(ts),
        member_id: Some(member_id.to_owned()),
        member_name: None,
        wave_id: None,
        rework_count: 0,
        last_activity_at: None,
    }
}

fn team_turn_request(dir: &std::path::Path, team_id: &str) -> crate::engine::TurnRequest {
    let mut req: crate::engine::TurnRequest = serde_json::from_value(json!({
        "provider": "codex",
        "session_id": format!("sess-{}", team_id),
        "cwd": dir,
        "prompt": "请拆解任务"
    }))
    .unwrap();
    req.orchestration = Some(TurnOrchestration {
        enabled: true,
        team_id: Some(team_id.to_owned()),
    });
    req
}

#[test]
fn team_roster_prompt_includes_manager_prompt_and_mode_rules() {
    let mut team = TeamPreset {
        id: "team_x".into(),
        name: "研发团队".into(),
        description: "负责全栈研发".into(),
        dispatch_mode: DispatchMode::ConfirmBeforeDispatch,
        default_workspace_policy: WorkspacePolicy::Shared,
        watchdog_timeout_secs: 300,
        members: vec![
            TeamMemberPreset {
                id: "lead".into(),
                name: "架构 Master".into(),
                role_description: "统筹拆解与验收".into(),
                is_manager: true,
                provider: Provider::Claude,
                model: Some("claude-4".into()),
                reasoning_effort: None,
                fast_mode: None,
                permission_mode: None,
                system_prompt: "你是严苛的架构 Master。".into(),
                sort_order: 0,
            },
            TeamMemberPreset {
                id: "frontend".into(),
                name: "前端开发".into(),
                role_description: "负责 UI".into(),
                is_manager: false,
                provider: Provider::Codex,
                model: Some("codex-1".into()),
                reasoning_effort: None,
                fast_mode: None,
                permission_mode: None,
                system_prompt: String::new(),
                sort_order: 1,
            },
        ],
        sort_order: 0,
        created_at: 0,
        updated_at: 0,
    };

    let prompt = super::prompts::team_coordinator_instructions(&team, None, &[]);
    assert!(prompt.contains("架构 Master"));
    assert!(prompt.contains("你是严苛的架构 Master"));
    assert!(prompt.contains("frontend"));
    assert!(prompt.contains("前端开发"));
    assert!(prompt.contains("负责 UI"));
    assert!(prompt.contains("codex"));
    assert!(prompt.contains("先审后派"));
    assert!(prompt.contains("naro_team_propose_plan"));

    team.dispatch_mode = DispatchMode::AutoDispatch;
    let auto = super::prompts::team_coordinator_instructions(&team, None, &[]);
    assert!(auto.contains("自动派发"));
    assert!(!auto.contains("先审后派"));
    for instructions in [&prompt, &auto] {
        assert!(instructions.contains("名册中成员的引擎与模型能力"));
        assert!(instructions.contains("1～2 个可独立编译和测试的切片"));
        assert!(instructions.contains("每波验收后复用同一成员子会话"));
    }
}

#[test]
fn confirm_before_dispatch_gate_blocks_worker_start() {
    let dir = temp_dir("gate");
    let orch = test_orchestrator(&dir);
    let team = orch.save_team(team_fixture("", "研发团队")).unwrap();
    let mut req = team_turn_request(dir.path(), &team.id);
    let token = orch
        .prepare_coordinator(&mut req, "r1", None)
        .unwrap()
        .unwrap();
    let err = orch
        .call_tool(
            &token,
            "naro_worker_start",
            json!({"member_id": "frontend", "spec": "做点事"}),
        )
        .unwrap_err();
    assert!(err.contains("先审后派"));
}

#[test]
fn propose_plan_validates_member_task_key_and_cycles() {
    let dir = temp_dir("propose");
    let orch = test_orchestrator(&dir);
    let team = orch.save_team(team_fixture("", "研发团队")).unwrap();
    let mut req = team_turn_request(dir.path(), &team.id);
    let token = orch
        .prepare_coordinator(&mut req, "r1", None)
        .unwrap()
        .unwrap();

    // Unknown member.
    let err = orch
        .call_tool(
            &token,
            "naro_team_propose_plan",
            json!({"summary": "s", "items": [{"task_key": "t1", "member_id": "ghost", "title": "t", "spec": "s"}]}),
        )
        .unwrap_err();
    assert!(err.contains("名册"));

    // Manager cannot be a worker.
    let err = orch
        .call_tool(
            &token,
            "naro_team_propose_plan",
            json!({"summary": "s", "items": [{"task_key": "t1", "member_id": "lead", "title": "t", "spec": "s"}]}),
        )
        .unwrap_err();
    assert!(err.contains("Master"));

    // Duplicate task_key.
    let err = orch
        .call_tool(
            &token,
            "naro_team_propose_plan",
            json!({"summary": "s", "items": [
                {"task_key": "t1", "member_id": "frontend", "title": "a", "spec": "s"},
                {"task_key": "t1", "member_id": "frontend", "title": "b", "spec": "s"}
            ]}),
        )
        .unwrap_err();
    assert!(err.contains("重复"));

    // Dependency cycle.
    let err = orch
        .call_tool(
            &token,
            "naro_team_propose_plan",
            json!({"summary": "s", "items": [
                {"task_key": "t1", "member_id": "frontend", "title": "a", "spec": "s", "deps": ["t2"]},
                {"task_key": "t2", "member_id": "frontend", "title": "b", "spec": "s", "deps": ["t1"]}
            ]}),
        )
        .unwrap_err();
    assert!(err.contains("成环"));
}

#[test]
fn approve_plan_creates_dag_with_overrides_and_reject_plan_writes_mailbox() {
    let dir = temp_dir("plan");
    let orch = test_orchestrator(&dir);
    let mut team = team_fixture_offline();
    team.members.push(TeamMemberPreset {
        provider: Provider::DeepSeek,
        fast_mode: None,
        ..team_member("backend", "后端开发", false)
    });
    let team = orch.save_team(team).unwrap();
    let mut req = team_turn_request(dir.path(), &team.id);
    let token = orch
        .prepare_coordinator(&mut req, "r1", None)
        .unwrap()
        .unwrap();

    let proposed = orch
        .call_tool(
            &token,
            "naro_team_propose_plan",
            json!({
                "summary": "分两步",
                "items": [
                    {"task_key": "t1", "member_id": "frontend", "title": "UI", "spec": "做 UI"},
                    {"task_key": "t2", "member_id": "backend", "title": "API", "spec": "做 API", "deps": ["t1"]}
                ]
            }),
        )
        .unwrap();
    let run_id = proposed["run_id"].as_str().unwrap().to_owned();
    assert_eq!(proposed["status"], "pending");

    // Approve with workspace_policy / member_id overrides.
    let res = orch
        .ui_action(
            serde_json::from_value(json!({
                "action": "approve_plan",
                "run_id": run_id,
                "extra": {"overrides": {
                    "t1": {"workspace_policy": "worktree"},
                    "t2": {"member_id": "frontend"}
                }}
            }))
            .unwrap(),
        )
        .unwrap();
    assert_eq!(res["status"], "approved");

    let snap = orch.snapshot(&run_id).unwrap().unwrap();
    assert_eq!(snap.tasks.len(), 2);
    let t1 = snap.tasks.iter().find(|t| t.title == "UI").unwrap();
    let t2 = snap.tasks.iter().find(|t| t.title == "API").unwrap();
    assert_eq!(t1.status, "ready");
    assert_eq!(t2.status, "pending");
    assert_eq!(t2.deps, vec![t1.id.clone()]);
    assert_eq!(t1.workspace_policy, Some(WorkspacePolicy::Worktree));
    assert_eq!(t1.member_id.as_deref(), Some("frontend"));
    assert_eq!(t2.member_id.as_deref(), Some("frontend"));

    // Propose a second plan and reject it.
    let proposed2 = orch
        .call_tool(
            &token,
            "naro_team_propose_plan",
            json!({
                "summary": "二稿",
                "items": [{"task_key": "t1", "member_id": "frontend", "title": "X", "spec": "Y"}]
            }),
        )
        .unwrap();
    let plan_id = proposed2["plan_id"].as_str().unwrap().to_owned();
    let res2 = orch
        .ui_action(
            serde_json::from_value(json!({
                "action": "reject_plan",
                "run_id": run_id,
                "plan_id": plan_id,
                "message": "改一下"
            }))
            .unwrap(),
        )
        .unwrap();
    assert_eq!(res2["status"], "rejected");

    let snap2 = orch.snapshot(&run_id).unwrap().unwrap();
    assert!(snap2
        .messages
        .iter()
        .any(|m| m.msg_type == "plan_rejected" && m.body == "改一下"));
}

#[test]
fn old_database_migrates_dispatches_and_tasks_new_columns() {
    let dir = temp_dir("migrate-dt");
    let db_path = dir.path().join("orchestration.db");
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE tasks (
                id TEXT PRIMARY KEY,
                run_id TEXT NOT NULL,
                parent_task_id TEXT,
                title TEXT NOT NULL,
                spec TEXT NOT NULL,
                deps_json TEXT NOT NULL DEFAULT '[]',
                status TEXT NOT NULL,
                result_summary TEXT,
                created_at INTEGER NOT NULL,
                completed_at INTEGER
             );
             CREATE TABLE dispatches (
                id TEXT PRIMARY KEY,
                run_id TEXT NOT NULL,
                task_id TEXT NOT NULL,
                title TEXT NOT NULL,
                spec TEXT NOT NULL,
                provider TEXT NOT NULL,
                model TEXT,
                reasoning_effort TEXT,
                permission_mode TEXT,
                worktree_mode TEXT NOT NULL DEFAULT 'current',
                worktree_path TEXT,
                worktree_branch TEXT,
                base_commit TEXT,
                worker_session_id TEXT,
                worker_run_id TEXT,
                status TEXT NOT NULL,
                outcome TEXT,
                summary TEXT NOT NULL DEFAULT '',
                files_modified_json TEXT NOT NULL DEFAULT '[]',
                output TEXT NOT NULL DEFAULT '',
                error TEXT,
                reported_model TEXT,
                progress_note TEXT,
                progress_updated_at INTEGER,
                approval_json TEXT,
                question_json TEXT,
                retry_of_dispatch_id TEXT,
                failure_count INTEGER NOT NULL DEFAULT 0,
                depth INTEGER NOT NULL DEFAULT 1,
                keep_open INTEGER NOT NULL DEFAULT 0,
                cleared INTEGER NOT NULL DEFAULT 0,
                origin_client_id TEXT,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL,
                ended_at INTEGER
             );",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO tasks(id, run_id, title, spec, deps_json, status, created_at)
             VALUES('task-old','run-old','t','s','[]','ready',1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO dispatches(id, run_id, task_id, title, spec, provider, worktree_mode,
                                    status, summary, files_modified_json, output, failure_count,
                                    depth, keep_open, cleared, created_at, updated_at)
             VALUES('disp-old','run-old','task-old','t','s','codex','current','completed','','[]','',0,1,0,0,1,1)",
            [],
        )
        .unwrap();
    }

    let store = store::Store::open(dir.path()).unwrap();
    let d = store.get_dispatch("disp-old").unwrap().unwrap();
    assert_eq!(d.member_id, None);
    assert_eq!(d.rework_count, 0);
    assert_eq!(d.last_activity_at, None);
    let t = store.get_task("task-old").unwrap().unwrap();
    assert_eq!(t.member_id, None);
    assert_eq!(t.workspace_policy, None);

    let mut d2 = d.clone();
    d2.member_id = Some("frontend".into());
    d2.rework_count = 3;
    d2.last_activity_at = Some(9);
    store.upsert_dispatch(&d2).unwrap();
    assert_eq!(store.get_dispatch("disp-old").unwrap().unwrap().rework_count, 3);

    let mut t2 = t.clone();
    t2.member_id = Some("frontend".into());
    t2.workspace_policy = Some(WorkspacePolicy::Worktree);
    store.upsert_task(&t2).unwrap();
    assert_eq!(
        store.get_task("task-old").unwrap().unwrap().workspace_policy,
        Some(WorkspacePolicy::Worktree)
    );

    let store2 = store::Store::open(dir.path()).unwrap();
    assert_eq!(
        store2
            .get_dispatch("disp-old")
            .unwrap()
            .unwrap()
            .member_id
            .as_deref(),
        Some("frontend")
    );
}

#[test]
fn member_reject_increments_rework_and_inspect_reads() {
    let dir = temp_dir("rework");
    let orch = test_orchestrator(&dir);
    let team = orch.save_team(team_fixture("", "研发团队")).unwrap();
    let mut req = team_turn_request(dir.path(), &team.id);
    let token = orch
        .prepare_coordinator(&mut req, "r1", None)
        .unwrap()
        .unwrap();

    // Establish the run (task_create triggers ensure_run).
    let created = orch
        .call_tool(&token, "naro_task_create", json!({"spec": "build", "title": "Build"}))
        .unwrap();
    let run_id = created["run_id"].as_str().unwrap().to_owned();

    {
        let s = orch.0.store.lock().unwrap();
        s.upsert_dispatch(&member_dispatch(&run_id, "frontend"))
            .unwrap();
    }

    let rej = orch
        .call_tool(
            &token,
            "naro_member_reject",
            json!({"member_id": "frontend", "feedback": "重做 UI"}),
        )
        .unwrap();
    assert_eq!(rej["rework_count"], 1);

    let insp = orch
        .call_tool(&token, "naro_member_inspect", json!({"member_id": "frontend"}))
        .unwrap();
    assert_eq!(insp["member_id"], "frontend");
    assert_eq!(insp["rework_count"], 1);
    assert_eq!(insp["status"], "running");
}

#[test]
fn ui_action_reject_member_shares_rework_logic_and_resets_task() {
    let dir = temp_dir("ui-reject");
    let orch = test_orchestrator(&dir);
    let team = orch.save_team(team_fixture("", "研发团队")).unwrap();
    let mut req = team_turn_request(dir.path(), &team.id);
    let token = orch
        .prepare_coordinator(&mut req, "r1", None)
        .unwrap()
        .unwrap();
    let created = orch
        .call_tool(&token, "naro_task_create", json!({"spec": "build", "title": "Build"}))
        .unwrap();
    let run_id = created["run_id"].as_str().unwrap().to_owned();

    {
        let s = orch.0.store.lock().unwrap();
        let d = member_dispatch(&run_id, "frontend");
        // The dispatch's task already completed; the reject must reset it.
        s.upsert_task(&TaskNode {
            id: d.task_id.clone(),
            run_id: run_id.clone(),
            parent_task_id: None,
            title: "Build".into(),
            spec: "build".into(),
            deps: vec![],
            status: "completed".into(),
            result_summary: Some("done".into()),
            created_at: 1,
            completed_at: Some(1),
            member_id: Some("frontend".into()),
            workspace_policy: None,
        })
        .unwrap();
        s.upsert_dispatch(&d).unwrap();
    }

    let action: UiAction = serde_json::from_value(json!({
        "action": "reject_member",
        "dispatch_id": "disp-frontend",
        "message": "重做 UI"
    }))
    .unwrap();
    let res = orch.ui_action(action).unwrap();
    assert_eq!(res["rework_count"], 1);
    assert_eq!(res["status"], "running");
    assert_eq!(res["dispatch_id"], "disp-frontend");

    let s = orch.0.store.lock().unwrap();
    let d = s.get_dispatch("disp-frontend").unwrap().unwrap();
    assert_eq!(d.rework_count, 1);
    assert_eq!(d.status, "running");
    let t = s.get_task("task-frontend").unwrap().unwrap();
    assert_eq!(t.status, "dispatched");
    assert_eq!(t.result_summary, None);
    assert_eq!(t.completed_at, None);
}

#[test]
fn ui_action_reject_member_rolls_back_on_wake_failure() {
    let dir = temp_dir("ui-reject-rollback");
    let orch = test_orchestrator(&dir);
    {
        let s = orch.0.store.lock().unwrap();
        // Point at a non-existent run so `deliver_to_worker` -> `launch_worker_turn`
        // fails after the rework counters were already bumped.
        let mut d = member_dispatch("ghost-run", "frontend");
        d.status = "completed".into();
        d.outcome = Some("succeeded".into());
        s.upsert_dispatch(&d).unwrap();
    }

    let action: UiAction = serde_json::from_value(json!({
        "action": "reject_member",
        "dispatch_id": "disp-frontend",
        "message": "重做"
    }))
    .unwrap();
    let err = orch.ui_action(action).unwrap_err();
    assert!(err.contains("无法唤醒") || err.contains("未找到编排运行记录"), "{err}");

    // The fake "running" state must be rolled back to the original status.
    let s = orch.0.store.lock().unwrap();
    let d = s.get_dispatch("disp-frontend").unwrap().unwrap();
    assert_eq!(d.status, "completed");
    assert_eq!(d.rework_count, 1);
    assert!(d.error.as_deref().unwrap_or_default().contains("返工唤醒失败"));
}

#[test]
fn non_team_ordinary_conversation_prepare_returns_none() {
    let dir = temp_dir("zero");
    let orch = test_orchestrator(&dir);
    let mut req: crate::engine::TurnRequest = serde_json::from_value(json!({
        "provider": "codex",
        "session_id": "ordinary-sess",
        "cwd": dir.path(),
        "prompt": "帮我写首诗"
    }))
    .unwrap();
    let token = orch.prepare_coordinator(&mut req, "r1", None).unwrap();
    assert!(token.is_none());
    assert!(req.helper_tools.is_none());
}

#[test]
fn same_role_reuse_after_rework_resets_delivery_and_preserves_old_task() {
    let dir = temp_dir("reuse-task");
    let orch = test_orchestrator(&dir);
    let mut team = team_fixture("", "研发团队");
    team.dispatch_mode = DispatchMode::AutoDispatch;
    let team = orch.save_team(team).unwrap();
    let mut req = team_turn_request(dir.path(), &team.id);
    let token = orch
        .prepare_coordinator(&mut req, "r1", None)
        .unwrap()
        .unwrap();

    // Establish the run and a completed task_A.
    let created = orch
        .call_tool(
            &token,
            "naro_task_create",
            json!({"spec": "A", "title": "任务A"}),
        )
        .unwrap();
    let run_id = created["run_id"].as_str().unwrap().to_owned();
    let task_a = created["task_id"].as_str().unwrap().to_owned();
    {
        let s = orch.0.store.lock().unwrap();
        let mut t = s.get_task(&task_a).unwrap().unwrap();
        t.status = "completed".into();
        t.member_id = Some("frontend".into());
        s.upsert_task(&t).unwrap();
        let mut d = member_dispatch(&run_id, "frontend");
        d.task_id = task_a.clone();
        s.upsert_dispatch(&d).unwrap();
    }
    let reject = serde_json::from_value(json!({
        "action": "reject_member",
        "dispatch_id": "disp-frontend",
        "message": "重做任务 A"
    }))
    .unwrap();
    assert_eq!(orch.ui_action(reject).unwrap()["rework_count"], 1);
    let reworking = orch.snapshot(&run_id).unwrap().unwrap().live_org.unwrap();
    assert_eq!(reworking.roles[0].status, "reworking");
    assert_eq!(reworking.roles[0].tasks[0].status, "reworking");

    let worker_token = "reuse-task-worker".to_owned();
    orch.0.tokens.lock().unwrap().insert(
        worker_token.clone(),
        runtime::TokenGrant::Worker {
            run_id: run_id.clone(),
            dispatch_id: "disp-frontend".into(),
        },
    );
    orch.call_tool(
        &worker_token,
        "naro_worker_done",
        json!({
            "outcome": "succeeded",
            "summary": "任务 A 已完成返工",
            "files_modified": ["old.rs"]
        }),
    )
    .unwrap();
    {
        let s = orch.0.store.lock().unwrap();
        let mut d = s.get_dispatch("disp-frontend").unwrap().unwrap();
        assert_eq!(d.rework_count, 1);
        assert_eq!(d.files_modified, ["old.rs"]);
        d.output = "任务 A 的子会话输出".into();
        s.upsert_dispatch(&d).unwrap();
    }

    // Simulate worker_start marking the new task as dispatched before reuse.
    let created_b = orch
        .call_tool(
            &token,
            "naro_task_create",
            json!({"spec": "B", "title": "任务B"}),
        )
        .unwrap();
    let task_b = created_b["task_id"].as_str().unwrap().to_owned();
    let member = team
        .members
        .iter()
        .find(|m| m.id == "frontend")
        .unwrap()
        .clone();
    let task_b_node = {
        let s = orch.0.store.lock().unwrap();
        let mut task = s.get_task(&task_b).unwrap().unwrap();
        task.status = "dispatched".into();
        s.upsert_task(&task).unwrap();
        task
    };

    // Apply the same-role reuse (DB-only helper, no CLI launch).
    let reused = orch
        .apply_member_reuse(&run_id, &member, &task_b_node, None, None, None, None)
        .unwrap()
        .unwrap();
    assert_eq!(reused.task_id, task_b);

    // The persistence is durable: the member's dispatch now points at task_B.
    let persisted = orch
        .0
        .store
        .lock()
        .unwrap()
        .find_dispatch_by_member(&run_id, "frontend")
        .unwrap()
        .unwrap();
    assert_eq!(persisted.task_id, task_b);
    assert_eq!(persisted.rework_count, 0);
    assert!(persisted.summary.is_empty());
    assert!(persisted.output.is_empty());
    assert!(persisted.files_modified.is_empty());

    let org = orch.snapshot(&run_id).unwrap().unwrap().live_org.unwrap();
    let role = org
        .roles
        .iter()
        .find(|role| role.member_id == "frontend")
        .unwrap();
    assert_eq!(role.status, "working");
    assert_eq!(role.rework_count, 0);
    let current = role
        .tasks
        .iter()
        .find(|task| task.task_id == task_b)
        .unwrap();
    assert_eq!(current.status, "working");
    assert_eq!(current.rework_count, 0);
    assert!(current.files_modified.is_empty());

    // Old task_A is preserved as completed (never overwritten).
    let old = orch
        .0
        .store
        .lock()
        .unwrap()
        .get_task(&task_a)
        .unwrap()
        .unwrap();
    assert_eq!(old.status, "completed");
    assert_eq!(old.result_summary.as_deref(), Some("任务 A 已完成返工"));

    // New task_B is tagged to the member but keeps its own status.
    let newt = orch
        .0
        .store
        .lock()
        .unwrap()
        .get_task(&task_b)
        .unwrap()
        .unwrap();
    assert_eq!(newt.status, "dispatched");
    assert_eq!(newt.member_id.as_deref(), Some("frontend"));
}

#[test]
fn approve_and_reject_reject_non_pending_plans() {
    let dir = temp_dir("plan-gate");
    let orch = test_orchestrator(&dir);
    let team = orch.save_team(team_fixture_offline()).unwrap();
    let mut req = team_turn_request(dir.path(), &team.id);
    let token = orch
        .prepare_coordinator(&mut req, "r1", None)
        .unwrap()
        .unwrap();

    let proposed = orch
        .call_tool(
            &token,
            "naro_team_propose_plan",
            json!({"summary": "s", "items": [{"task_key": "t1", "member_id": "frontend", "title": "t", "spec": "s"}]}),
        )
        .unwrap();
    let run_id = proposed["run_id"].as_str().unwrap().to_owned();
    let plan_id = proposed["plan_id"].as_str().unwrap().to_owned();

    let res = orch
        .ui_action(
            serde_json::from_value(json!({"action": "approve_plan", "run_id": run_id, "plan_id": plan_id}))
                .unwrap(),
        )
        .unwrap();
    assert_eq!(res["status"], "approved");

    // Re-approving an already-approved plan is blocked.
    let err = orch
        .ui_action(
            serde_json::from_value(json!({"action": "approve_plan", "run_id": run_id, "plan_id": plan_id}))
                .unwrap(),
        )
        .unwrap_err();
    assert!(err.contains("pending"));

    // Rejecting an already-approved plan is blocked.
    let err = orch
        .ui_action(
            serde_json::from_value(json!({"action": "reject_plan", "run_id": run_id, "plan_id": plan_id, "message": "no"}))
                .unwrap(),
        )
        .unwrap_err();
    assert!(err.contains("pending"));

    // Reject a fresh plan once, then a second reject is blocked.
    let proposed2 = orch
        .call_tool(
            &token,
            "naro_team_propose_plan",
            json!({"summary": "s2", "items": [{"task_key": "t1", "member_id": "frontend", "title": "t", "spec": "s"}]}),
        )
        .unwrap();
    let plan_id2 = proposed2["plan_id"].as_str().unwrap().to_owned();
    let res2 = orch
        .ui_action(
            serde_json::from_value(json!({"action": "reject_plan", "run_id": run_id, "plan_id": plan_id2, "message": "no"}))
                .unwrap(),
        )
        .unwrap();
    assert_eq!(res2["status"], "rejected");
    let err = orch
        .ui_action(
            serde_json::from_value(json!({"action": "reject_plan", "run_id": run_id, "plan_id": plan_id2, "message": "again"}))
                .unwrap(),
        )
        .unwrap_err();
    assert!(err.contains("pending"));
}

#[test]
fn approve_plan_first_wave_does_not_double_open_same_member() {
    let dir = temp_dir("wave-dedup");
    let orch = test_orchestrator(&dir);
    let team = orch.save_team(team_fixture_offline()).unwrap();
    let mut req = team_turn_request(dir.path(), &team.id);
    let token = orch
        .prepare_coordinator(&mut req, "r1", None)
        .unwrap()
        .unwrap();

    let proposed = orch
        .call_tool(
            &token,
            "naro_team_propose_plan",
            json!({
                "summary": "两项",
                "items": [
                    {"task_key": "a", "member_id": "frontend", "title": "A", "spec": "A"},
                    {"task_key": "b", "member_id": "frontend", "title": "B", "spec": "B"}
                ]
            }),
        )
        .unwrap();
    let run_id = proposed["run_id"].as_str().unwrap().to_owned();

    let res = orch
        .ui_action(
            serde_json::from_value(json!({"action": "approve_plan", "run_id": run_id}))
                .unwrap(),
        )
        .unwrap();
    // Only the FIRST ready task of a member is attempted in the first wave.
    assert_eq!(res["first_wave_launched"].as_array().unwrap().len(), 1);

    let snap = orch.snapshot(&run_id).unwrap().unwrap();
    let frontend_dispatches = snap
        .dispatches
        .iter()
        .filter(|d| d.member_id.as_deref() == Some("frontend"))
        .count();
    // The same member must never be double-opened in the same wave.
    assert!(frontend_dispatches <= 1);
    let dispatched = snap
        .tasks
        .iter()
        .filter(|t| t.member_id.as_deref() == Some("frontend") && t.status == "dispatched")
        .count();
    let ready = snap
        .tasks
        .iter()
        .filter(|t| t.member_id.as_deref() == Some("frontend") && t.status == "ready")
        .count();
    assert!(dispatched <= 1);
    assert_eq!(dispatched + ready, 2);
}

fn mail(run_id: &str, from_actor: &str, msg_type: &str) -> MailMessage {
    MailMessage {
        id: format!("msg-{}-{msg_type}", from_actor.replace(':', "-")),
        run_id: run_id.to_owned(),
        from_actor: from_actor.to_owned(),
        to_actor: "coordinator".into(),
        msg_type: msg_type.to_owned(),
        subject: "subject".into(),
        body: "body".into(),
        thread_id: None,
        delivered_at: None,
        read_at: None,
        created_at: 0,
    }
}

#[test]
fn wave_barrier_holds_until_wave_settles_or_urgent_arrives() {
    let mut a = member_dispatch("run", "a");
    a.id = "disp-a".into();
    a.wave_id = Some("wave-1".into());
    a.status = "completed".into();

    let mut b = member_dispatch("run", "b");
    b.id = "disp-b".into();
    b.wave_id = Some("wave-1".into());
    b.status = "running".into();

    let done_a = mail("run", "dispatch:disp-a", "worker_done");
    let dispatches = vec![a.clone(), b.clone()];
    // First sibling done while the second is still running -> hold.
    assert!(runtime::should_hold_batch_for_wave(&[done_a.clone()], &dispatches));

    // Both settled -> deliver the whole wave in one go.
    let mut b_done = b.clone();
    b_done.status = "completed".into();
    let done_b = mail("run", "dispatch:disp-b", "worker_done");
    assert!(!runtime::should_hold_batch_for_wave(
        &[done_a, done_b],
        &[a.clone(), b_done]
    ));

    // Urgent / interrupt messages always bypass the barrier.
    for urgent in ["question", "escalation", "watchdog_alert", "user_intervention"] {
        let m = mail("run", "dispatch:disp-a", urgent);
        assert!(
            !runtime::should_hold_batch_for_wave(&[m], &dispatches),
            "{urgent} should bypass the wave barrier"
        );
    }

    // Empty wave_id (single dispatch) delivers immediately.
    let mut c = member_dispatch("run", "c");
    c.id = "disp-c".into();
    c.status = "completed".into();
    assert!(!runtime::should_hold_batch_for_wave(
        &[mail("run", "dispatch:disp-c", "worker_done")],
        &[c]
    ));
}

#[test]
fn direct_worker_turn_finished_writes_intervention_and_merges_files() {
    let dir = temp_dir("direct-cb");
    let orch = test_orchestrator(&dir);
    let team = orch.save_team(team_fixture("", "研发团队")).unwrap();
    let mut req = team_turn_request(dir.path(), &team.id);
    let token = orch
        .prepare_coordinator(&mut req, "r1", None)
        .unwrap()
        .unwrap();
    let created = orch
        .call_tool(&token, "naro_task_create", json!({"spec": "x", "title": "X"}))
        .unwrap();
    let run_id = created["run_id"].as_str().unwrap().to_owned();

    {
        let s = orch.0.store.lock().unwrap();
        let mut d = member_dispatch(&run_id, "frontend");
        d.worker_session_id = Some("conv-direct".into());
        d.member_name = Some("前端开发".into());
        d.files_modified = vec!["a.txt".into()];
        s.upsert_dispatch(&d).unwrap();
    }

    orch.on_direct_worker_turn_finished(
        Provider::Codex,
        "conv-direct",
        "把 a 改成 b",
        "已完成 b 修改",
        &["b.txt".into()],
        false,
    );

    let snap = orch.snapshot(&run_id).unwrap().unwrap();
    let d = snap
        .dispatches
        .iter()
        .find(|d| d.member_id.as_deref() == Some("frontend"))
        .unwrap();
    assert!(d.files_modified.contains(&"a.txt".to_owned()));
    assert!(d.files_modified.contains(&"b.txt".to_owned()));
    assert!(d.output.contains("已完成 b 修改"));
    let msg = snap
        .messages
        .iter()
        .find(|m| m.msg_type == "user_intervention")
        .unwrap();
    assert_eq!(msg.to_actor, "coordinator");
    assert!(msg.body.contains("前端开发"));
    assert!(msg.body.contains("把 a 改成 b"));
}

#[test]
fn direct_worker_turn_finished_ignores_cancelled_and_unknown_sessions() {
    let dir = temp_dir("direct-noop");
    let orch = test_orchestrator(&dir);
    let team = orch.save_team(team_fixture("", "研发团队")).unwrap();
    let mut req = team_turn_request(dir.path(), &team.id);
    let token = orch
        .prepare_coordinator(&mut req, "r1", None)
        .unwrap()
        .unwrap();
    let created = orch
        .call_tool(&token, "naro_task_create", json!({"spec": "x", "title": "X"}))
        .unwrap();
    let run_id = created["run_id"].as_str().unwrap().to_owned();

    {
        let s = orch.0.store.lock().unwrap();
        let mut d = member_dispatch(&run_id, "frontend");
        d.worker_session_id = Some("conv-a".into());
        s.upsert_dispatch(&d).unwrap();
    }

    orch.on_direct_worker_turn_finished(
        Provider::Codex,
        "conv-a",
        "x",
        "y",
        &["f.txt".into()],
        true,
    );
    orch.on_direct_worker_turn_finished(Provider::Codex, "conv-unknown", "x", "y", &[], false);
    orch.on_direct_worker_turn_finished(Provider::Codex, "", "x", "y", &[], false);

    let snap = orch.snapshot(&run_id).unwrap().unwrap();
    assert!(!snap.messages.iter().any(|m| m.msg_type == "user_intervention"));
}

#[test]
fn watchdog_flags_silent_running_member_with_cooldown_and_skips_waiting() {
    let dir = temp_dir("watchdog");
    let orch = test_orchestrator(&dir);
    let mut team = team_fixture("", "研发团队");
    team.watchdog_timeout_secs = 60;
    let team = orch.save_team(team).unwrap();
    let mut req = team_turn_request(dir.path(), &team.id);
    let token = orch
        .prepare_coordinator(&mut req, "r1", None)
        .unwrap()
        .unwrap();
    let created = orch
        .call_tool(&token, "naro_task_create", json!({"spec": "x", "title": "X"}))
        .unwrap();
    let run_id = created["run_id"].as_str().unwrap().to_owned();

    {
        let s = orch.0.store.lock().unwrap();
        let mut running = member_dispatch(&run_id, "frontend");
        running.id = "disp-run".into();
        running.status = "running".into();
        running.last_activity_at = Some(1000);
        running.updated_at = 1000;
        s.upsert_dispatch(&running).unwrap();

        // waiting_approval must never be flagged as silently stuck.
        let mut waiting = member_dispatch(&run_id, "frontend");
        waiting.id = "disp-wait".into();
        waiting.member_id = Some("qa".into());
        waiting.status = "waiting_approval".into();
        waiting.last_activity_at = Some(1000);
        waiting.updated_at = 1000;
        s.upsert_dispatch(&waiting).unwrap();
    }

    let emitted = orch.check_watchdog_at(1120);
    assert_eq!(emitted, 1);
    let snap = orch.snapshot(&run_id).unwrap().unwrap();
    assert_eq!(
        snap.messages
            .iter()
            .filter(|m| m.msg_type == "watchdog_alert")
            .count(),
        1
    );
    assert!(snap
        .messages
        .iter()
        .any(|m| m.msg_type == "watchdog_alert" && m.body.contains("frontend")));

    // Same cooldown window: no duplicate alert.
    assert_eq!(orch.check_watchdog_at(1121), 0);
}

#[test]
fn watchdog_timeout_zero_skips_sweep() {
    let dir = temp_dir("watchdog-off");
    let orch = test_orchestrator(&dir);
    let mut team = team_fixture("", "研发团队");
    team.watchdog_timeout_secs = 0;
    let team = orch.save_team(team).unwrap();
    let mut req = team_turn_request(dir.path(), &team.id);
    let token = orch
        .prepare_coordinator(&mut req, "r1", None)
        .unwrap()
        .unwrap();
    let created = orch
        .call_tool(&token, "naro_task_create", json!({"spec": "x", "title": "X"}))
        .unwrap();
    let run_id = created["run_id"].as_str().unwrap().to_owned();

    {
        let s = orch.0.store.lock().unwrap();
        let mut d = member_dispatch(&run_id, "frontend");
        d.status = "running".into();
        d.last_activity_at = Some(1000);
        d.updated_at = 1000;
        s.upsert_dispatch(&d).unwrap();
    }

    assert_eq!(orch.check_watchdog_at(2000), 0);
    let snap = orch.snapshot(&run_id).unwrap().unwrap();
    assert!(!snap.messages.iter().any(|m| m.msg_type == "watchdog_alert"));
}

#[test]
fn desktop_approval_overrides_serialize_into_backend_contract() {
    let dir = temp_dir("overrides-dt");
    let orch = test_orchestrator(&dir);
    let mut team = team_fixture_offline();
    team.members.push(TeamMemberPreset {
        provider: Provider::DeepSeek,
        fast_mode: None,
        ..team_member("backend", "后端开发", false)
    });
    let team = orch.save_team(team).unwrap();
    let mut req = team_turn_request(dir.path(), &team.id);
    let token = orch
        .prepare_coordinator(&mut req, "r1", None)
        .unwrap()
        .unwrap();

    let proposed = orch
        .call_tool(
            &token,
            "naro_team_propose_plan",
            json!({
                "summary": "s",
                "items": [
                    {"task_key": "t1", "member_id": "frontend", "title": "UI", "spec": "做 UI"},
                    {"task_key": "t2", "member_id": "backend", "title": "API", "spec": "做 API"}
                ]
            }),
        )
        .unwrap();
    let run_id = proposed["run_id"].as_str().unwrap().to_owned();

    // Mirrors the desktop approval card's `build_plan_overrides` output shape.
    let overrides = json!({
        "t1": {"member_id": "backend", "workspace_policy": "worktree"},
        "t2": {"workspace_policy": "shared"}
    });
    let res = orch
        .ui_action(
            serde_json::from_value(json!({
                "action": "approve_plan",
                "run_id": run_id,
                "extra": {"overrides": overrides}
            }))
            .unwrap(),
        )
        .unwrap();
    assert_eq!(res["status"], "approved");

    let snap = orch.snapshot(&run_id).unwrap().unwrap();
    let t1 = snap.tasks.iter().find(|t| t.title == "UI").unwrap();
    let t2 = snap.tasks.iter().find(|t| t.title == "API").unwrap();
    assert_eq!(t1.member_id.as_deref(), Some("backend"));
    assert_eq!(t1.workspace_policy, Some(WorkspacePolicy::Worktree));
    assert_eq!(t2.workspace_policy, Some(WorkspacePolicy::Shared));
}

fn e2e_worker(id: &str, name: &str, provider: Provider) -> TeamMemberPreset {
    let mut member = team_member(id, name, false);
    member.provider = provider;
    member
}

/// Full end-to-end state-machine loop over the real `Store` + `Orchestrator`,
/// chaining every phases-1–3 contract with simulated state advancement (no
/// external LLM network): team creation → session binding → coordinator roster
/// injection → the ConfirmBeforeDispatch hard gate → propose/approve a 3-item
/// DAG with overrides → wave aggregation + DAG unlock → direct-intervention
/// callback → rework rejection → watchdog silence sweep.
#[test]
fn end_to_end_team_collaboration_full_flow() {
    let dir = temp_dir("e2e-team");
    let orch = test_orchestrator(&dir);

    // (1) Custom 4-member team: 1 manager + frontend + backend + test.
    let team = orch
        .save_team(TeamPreset {
            id: String::new(),
            name: "端到端全栈团队".into(),
            description: "Master + 前端 + 后端 + 测试".into(),
            dispatch_mode: DispatchMode::ConfirmBeforeDispatch,
            default_workspace_policy: WorkspacePolicy::Shared,
            watchdog_timeout_secs: 300,
            members: vec![
                TeamMemberPreset {
                    id: "lead".into(),
                    name: "架构 Master".into(),
                    role_description: "统筹拆解与验收".into(),
                    is_manager: true,
                    provider: Provider::Claude,
                    model: Some("claude-4".into()),
                    reasoning_effort: None,
                    fast_mode: None,
                    permission_mode: None,
                    system_prompt: "你是严苛的架构 Master，先审后派。".into(),
                    sort_order: 0,
                },
                e2e_worker("frontend", "前端开发", Provider::Codex),
                e2e_worker("backend", "后端开发", Provider::DeepSeek),
                e2e_worker("test", "测试工程师", Provider::DeepSeek),
            ],
            sort_order: 0,
            created_at: 0,
            updated_at: 0,
        })
        .unwrap();
    assert_eq!(team.members.len(), 4);

    // (2) Bind the main session to the team, then prepare a coordinator turn.
    orch.bind_session_team(Provider::Claude, "sess-e2e".to_owned(), team.id.clone())
        .unwrap();
    let mut req: crate::engine::TurnRequest = serde_json::from_value(json!({
        "provider": "claude",
        "session_id": "sess-e2e",
        "cwd": dir.path(),
        "prompt": "请为登录功能拆解协作任务"
    }))
    .unwrap();
    let token = orch
        .prepare_coordinator(&mut req, "parent-run-1", None)
        .unwrap()
        .expect("bound session should resolve the team and inject coordinator tools");
    let instructions = req.helper_tools.as_ref().unwrap().instructions.clone();
    assert!(instructions.contains("架构 Master"));
    assert!(instructions.contains("你是严苛的架构 Master"));
    assert!(instructions.contains("前端开发"));
    assert!(instructions.contains("backend"));
    assert!(instructions.contains("测试工程师"));

    // An unbound ordinary single conversation stays 100% untouched.
    let mut ordinary: crate::engine::TurnRequest = serde_json::from_value(json!({
        "provider": "codex",
        "session_id": "ordinary-sess",
        "cwd": dir.path(),
        "prompt": "帮我写首诗"
    }))
    .unwrap();
    assert!(orch.prepare_coordinator(&mut ordinary, "r1", None).unwrap().is_none());
    assert!(ordinary.helper_tools.is_none());

    // (3) ConfirmBeforeDispatch hard gate blocks worker start before approval.
    let err = orch
        .call_tool(
            &token,
            "naro_worker_start",
            json!({"member_id": "frontend", "spec": "先做点事"}),
        )
        .unwrap_err();
    assert!(err.contains("先审后派"), "{err}");

    // (4) The manager proposes a 3-item DAG (frontend+backend wave 1, test wave 2).
    let proposed = orch
        .call_tool(
            &token,
            "naro_team_propose_plan",
            json!({
                "summary": "登录功能三波协作",
                "items": [
                    {"task_key": "fe", "member_id": "frontend", "title": "前端 UI", "spec": "实现登录页"},
                    {"task_key": "be", "member_id": "backend", "title": "后端 API", "spec": "实现登录接口"},
                    {"task_key": "qa", "member_id": "test", "title": "集成测试", "spec": "端到端验证", "deps": ["fe", "be"]}
                ]
            }),
        )
        .unwrap();
    let run_id = proposed["run_id"].as_str().unwrap().to_owned();
    assert_eq!(proposed["status"], "pending");

    // (5) User approves with overrides: `fe` -> worktree, `qa` reassigned to backend.
    let res = orch
        .ui_action(
            serde_json::from_value(json!({
                "action": "approve_plan",
                "run_id": run_id,
                "extra": {"overrides": {
                    "fe": {"workspace_policy": "worktree"},
                    "qa": {"member_id": "backend"}
                }}
            }))
            .unwrap(),
        )
        .unwrap();
    assert_eq!(res["status"], "approved");
    assert_eq!(res["tasks_created"], 3);
    let plan_id = res["plan_id"].as_str().unwrap().to_owned();

    // Three TaskNodes materialized with real deps and the overrides applied.
    let snap = orch.snapshot(&run_id).unwrap().unwrap();
    let t_fe = snap.tasks.iter().find(|t| t.title == "前端 UI").unwrap().clone();
    let t_be = snap.tasks.iter().find(|t| t.title == "后端 API").unwrap().clone();
    let t_qa = snap.tasks.iter().find(|t| t.title == "集成测试").unwrap().clone();
    assert_eq!(t_qa.deps, vec![t_fe.id.clone(), t_be.id.clone()]);
    assert_eq!(t_fe.workspace_policy, Some(WorkspacePolicy::Worktree));
    assert_eq!(t_fe.member_id.as_deref(), Some("frontend"));
    assert_eq!(t_be.member_id.as_deref(), Some("backend"));
    assert_eq!(t_qa.member_id.as_deref(), Some("backend"));

    // Re-approving the already-approved plan is rejected.
    let err = orch
        .ui_action(
            serde_json::from_value(json!({
                "action": "approve_plan",
                "run_id": run_id,
                "plan_id": plan_id
            }))
            .unwrap(),
        )
        .unwrap_err();
    assert!(err.contains("pending"), "{err}");

    // (6) Wave aggregation + DAG unlock, settled through the real `naro_worker_done`
    // path. The first-wave tasks are re-normalized to `ready` (the `approve_plan`
    // auto-dispatch may have already flipped them) and two member sub-sessions are
    // simulated deterministically.
    {
        let store = orch.0.store.lock().unwrap();
        for tid in [&t_fe.id, &t_be.id] {
            if let Some(mut t) = store.get_task(tid).unwrap() {
                t.status = "ready".into();
                store.upsert_task(&t).unwrap();
            }
        }
    }
    let ts = store::now_unix();
    let wave = "wave-1".to_owned();
    let mut fe_disp = member_dispatch(&run_id, "frontend");
    fe_disp.id = "disp-frontend".into();
    fe_disp.task_id = t_fe.id.clone();
    fe_disp.provider = Provider::Codex;
    fe_disp.member_name = Some("前端开发".into());
    fe_disp.status = "running".into();
    fe_disp.wave_id = Some(wave.clone());
    fe_disp.worker_session_id = Some("conv-frontend".into());
    fe_disp.last_activity_at = Some(ts);
    let mut be_disp = member_dispatch(&run_id, "backend");
    be_disp.id = "disp-backend".into();
    be_disp.task_id = t_be.id.clone();
    be_disp.provider = Provider::DeepSeek;
    be_disp.member_name = Some("后端开发".into());
    be_disp.status = "running".into();
    be_disp.wave_id = Some(wave.clone());
    be_disp.last_activity_at = Some(ts);
    {
        let store = orch.0.store.lock().unwrap();
        store.upsert_dispatch(&fe_disp).unwrap();
        store.upsert_dispatch(&be_disp).unwrap();
    }
    let fe_tok = "f".repeat(64);
    let be_tok = "b".repeat(64);
    {
        let mut tokens = orch.0.tokens.lock().unwrap();
        tokens.insert(fe_tok.clone(), runtime::TokenGrant::Worker {
            run_id: run_id.clone(),
            dispatch_id: "disp-frontend".into(),
        });
        tokens.insert(be_tok.clone(), runtime::TokenGrant::Worker {
            run_id: run_id.clone(),
            dispatch_id: "disp-backend".into(),
        });
    }

    // Frontend finishes while backend is still running -> the wave barrier holds.
    let fe_done = orch
        .call_tool(&fe_tok, "naro_worker_done", json!({
            "outcome": "succeeded",
            "summary": "登录页已实现",
            "files_modified": ["ui.rs"]
        }))
        .unwrap();
    assert_eq!(fe_done["unblocked_tasks"], 0);
    {
        let store = orch.0.store.lock().unwrap();
        let fe_now = store.get_dispatch("disp-frontend").unwrap().unwrap();
        let be_now = store.get_dispatch("disp-backend").unwrap().unwrap();
        assert!(runtime::should_hold_batch_for_wave(
            &[mail(&run_id, "dispatch:disp-frontend", "worker_done")],
            &[fe_now, be_now],
        ));
    }

    // Backend finishes -> the barrier releases and the wave-2 test node unlocks.
    let be_done = orch
        .call_tool(&be_tok, "naro_worker_done", json!({
            "outcome": "succeeded",
            "summary": "登录接口已实现",
            "files_modified": ["api.rs"]
        }))
        .unwrap();
    assert_eq!(be_done["unblocked_tasks"], 1);
    {
        let store = orch.0.store.lock().unwrap();
        let fe_now = store.get_dispatch("disp-frontend").unwrap().unwrap();
        let be_now = store.get_dispatch("disp-backend").unwrap().unwrap();
        assert!(!runtime::should_hold_batch_for_wave(
            &[
                mail(&run_id, "dispatch:disp-frontend", "worker_done"),
                mail(&run_id, "dispatch:disp-backend", "worker_done"),
            ],
            &[fe_now, be_now],
        ));
    }
    let snap = orch.snapshot(&run_id).unwrap().unwrap();
    assert_eq!(
        snap.tasks.iter().find(|t| t.title == "集成测试").unwrap().status,
        "ready"
    );

    // (7) A direct user steering of the frontend sub-session is auto-relayed.
    orch.on_direct_worker_turn_finished(
        Provider::Codex,
        "conv-frontend",
        "把密码登录改成邮箱登录",
        "已改为邮箱登录",
        &["email.rs".into()],
        false,
    );
    let snap = orch.snapshot(&run_id).unwrap().unwrap();
    let fe_disp = snap.dispatches.iter().find(|d| d.id == "disp-frontend").unwrap();
    assert!(fe_disp.files_modified.contains(&"ui.rs".to_owned()));
    assert!(fe_disp.files_modified.contains(&"email.rs".to_owned()));
    let msg = snap.messages.iter().find(|m| m.msg_type == "user_intervention").unwrap();
    assert_eq!(msg.to_actor, "coordinator");
    assert!(msg.body.contains("前端开发"));
    assert!(msg.body.contains("邮箱登录"));

    // (8) Rework rejection queues feedback on a simulated live worker.
    let worker_run_id = orch
        .0
        .service
        .test_active_orchestration_worker(dir.path().to_owned(), "conv-frontend");
    {
        let store = orch.0.store.lock().unwrap();
        let mut dispatch = store.get_dispatch("disp-frontend").unwrap().unwrap();
        dispatch.worker_run_id = Some(worker_run_id.clone());
        store.upsert_dispatch(&dispatch).unwrap();
    }
    let rej = orch
        .call_tool(&token, "naro_member_reject", json!({
            "dispatch_id": "disp-frontend",
            "feedback": "登录页样式重做"
        }))
        .unwrap();
    assert_eq!(rej["rework_count"], 1);
    let worker = orch.0.service.run(&worker_run_id).unwrap();
    let snapshot = worker.snapshot();
    assert_eq!(snapshot.follow_ups.len(), 1);
    assert!(snapshot.follow_ups[0].prompt.contains("登录页样式重做"));
    {
        let store = orch.0.store.lock().unwrap();
        assert_eq!(store.get_dispatch("disp-frontend").unwrap().unwrap().rework_count, 1);
        assert_eq!(store.get_task(&t_fe.id).unwrap().unwrap().status, "dispatched");
    }

    // A silent running member past the 300s timeout trips exactly one alert.
    {
        let store = orch.0.store.lock().unwrap();
        let mut stale = member_dispatch(&run_id, "test");
        stale.id = "disp-stale".into();
        stale.status = "running".into();
        stale.last_activity_at = Some(1000);
        stale.updated_at = 1000;
        store.upsert_dispatch(&stale).unwrap();
    }
    assert_eq!(orch.check_watchdog_at(1000 + 300 + 1), 1);
    let snap = orch.snapshot(&run_id).unwrap().unwrap();
    assert!(snap.messages.iter().any(|m| m.msg_type == "watchdog_alert"));
}

// ---------------------------------------------------------------------------
// Task 5A — live team org-chart projection
// ---------------------------------------------------------------------------

fn live_run(status: &str) -> OrchestrationRun {
    OrchestrationRun {
        id: "live-run".into(),
        objective: "实时组织架构".into(),
        coordinator_provider: Provider::Codex,
        coordinator_session_id: None,
        coordinator_run_id: None,
        coordinator_model: Some("master-model".into()),
        coordinator_reasoning_effort: None,
        coordinator_permission_mode: None,
        cwd: "/work".into(),
        status: status.into(),
        revision: 1,
        consumer_generation: 1,
        origin_client_id: None,
        created_at: 0,
        updated_at: 0,
        team_id: Some("team-live".into()),
        coordinator_conversation_id: Some("coord-conv".into()),
    }
}

fn live_team() -> TeamPreset {
    let mut team = team_fixture("team-live", "实时研发团队");
    team.members = vec![
        team_member("lead", "架构 Master", true),
        team_member("frontend", "前端开发", false),
        team_member("backend", "后端开发", false),
        team_member("test", "测试", false),
    ];
    for (order, member) in team.members.iter_mut().enumerate() {
        member.sort_order = order as i32;
    }
    team
}

fn live_task(id: &str, title: &str, member: &str, status: &str, deps: &[&str], created_at: i64) -> TaskNode {
    TaskNode {
        id: id.into(),
        run_id: "live-run".into(),
        parent_task_id: None,
        title: title.into(),
        spec: String::new(),
        deps: deps.iter().map(|dep| (*dep).to_owned()).collect(),
        status: status.into(),
        result_summary: None,
        created_at,
        completed_at: None,
        member_id: Some(member.into()),
        workspace_policy: None,
    }
}

fn live_dispatch(id: &str, task_id: &str, member: &str, status: &str, created_at: i64) -> WorkerDispatch {
    let mut dispatch = member_dispatch("live-run", member);
    dispatch.id = id.into();
    dispatch.task_id = task_id.into();
    dispatch.status = status.into();
    dispatch.outcome = None;
    dispatch.ended_at = None;
    dispatch.worker_session_id = Some(format!("conv-{id}"));
    dispatch.worktree_branch = Some(format!("feature/{member}"));
    dispatch.created_at = created_at;
    dispatch.updated_at = created_at;
    dispatch
}

#[test]
fn live_org_planning_stage_has_no_roles() {
    let team = live_team();
    let org = build_live_team_org(&live_run("active"), Some(&team), None, &[], &[]);
    assert_eq!(org.stage, "planning");
    assert!(org.roles.is_empty());
    assert_eq!(org.manager.name, "架构 Master");
    assert_eq!(org.manager.status, "planning");
    assert_eq!(org.manager.status_label, "需求沟通中");
    assert_eq!(org.team_name, "实时研发团队");

    // A cleared dispatch must not resurrect a role.
    let mut cleared = live_dispatch("d-fe", "t-fe", "frontend", "completed", 1);
    cleared.cleared = true;
    let org = build_live_team_org(&live_run("active"), Some(&team), None, &[], &[cleared]);
    assert!(org.roles.is_empty());

    let planning = LiveTeamOrg::planning_only(&team, true);
    assert!(planning.roles.is_empty());
    assert_eq!(planning.stage, "planning");
    assert_eq!(planning.manager.name, "架构 Master");
    assert_eq!(planning.manager.status_label, "需求沟通中");
    assert_eq!(LiveTeamOrg::planning_only(&team, false).manager.status_label, "等待开始");
    let mut empty_team = team_fixture("", "空团队");
    empty_team.members.clear();
    assert_eq!(LiveTeamOrg::planning_only(&empty_team, false).manager.name, "Master");
}

#[test]
fn live_org_full_battle_map_aggregates_roles_tasks_and_deps_titles() {
    let team = live_team();
    let tasks = vec![
        live_task("t-fe", "前端任务", "frontend", "dispatched", &[], 1),
        live_task("t-be", "后端任务", "backend", "dispatched", &[], 2),
        live_task("t-test", "联调测试", "test", "pending", &["t-fe", "t-be"], 3),
    ];
    let dispatches = vec![
        live_dispatch("d-fe", "t-fe", "frontend", "running", 1),
        live_dispatch("d-be", "t-be", "backend", "running", 2),
    ];
    let org = build_live_team_org(&live_run("active"), Some(&team), None, &tasks, &dispatches);

    assert_eq!(org.stage, "running");
    assert_eq!(org.manager.status, "coordinating");
    assert_eq!(org.manager.status_label, "协调推进中");
    let ids: Vec<&str> = org.roles.iter().map(|role| role.member_id.as_str()).collect();
    assert_eq!(ids, vec!["frontend", "backend", "test"]);

    let frontend = &org.roles[0];
    assert_eq!(frontend.name, "前端开发");
    assert_eq!(frontend.status, "working");
    assert_eq!(frontend.dispatch_id.as_deref(), Some("d-fe"));
    assert_eq!(frontend.conversation_id.as_deref(), Some("conv-d-fe"));
    assert_eq!(frontend.tasks.len(), 1);

    let testing = &org.roles[2];
    assert_eq!(testing.status, "waiting_deps");
    assert!(testing.dispatch_id.is_none());
    assert!(!testing.needs_attention);
    assert_eq!(testing.tasks.len(), 1);
    assert_eq!(testing.tasks[0].status, "waiting_deps");
    assert_eq!(testing.tasks[0].deps_titles, vec!["前端任务", "后端任务"]);

    // Unlisted roles follow roster members in appearance order.
    let extra = live_task("t-x", "额外任务", "contractor", "ready", &[], 4);
    let mut all = tasks.clone();
    all.push(extra);
    let org = build_live_team_org(&live_run("active"), Some(&team), None, &all, &dispatches);
    assert_eq!(org.roles.last().unwrap().member_id, "contractor");

    // Fallback dispatch without a TaskNode still produces a task card.
    let orphan = live_dispatch("d-orphan", "task-orphan", "frontend", "running", 9);
    let org = build_live_team_org(
        &live_run("active"),
        Some(&team),
        None,
        &tasks,
        &[dispatches[0].clone(), orphan],
    );
    let titles: Vec<&str> = org.roles[0].tasks.iter().map(|task| task.title.as_str()).collect();
    assert!(titles.contains(&"任务"));
}

#[test]
fn live_org_task_priority_keeps_critical_work_on_top() {
    let team = live_team();
    let tasks = vec![
        live_task("t-completed", "完工", "frontend", "completed", &[], 100),
        live_task("t-deps", "等待前置", "frontend", "pending", &[], 90),
        live_task("t-failed", "失败", "frontend", "failed", &[], 80),
        live_task("t-working", "进行中", "frontend", "dispatched", &[], 70),
        live_task("t-rework", "返工", "frontend", "dispatched", &[], 60),
        live_task("t-approval", "待审批", "frontend", "dispatched", &[], 50),
        live_task("t-user", "待提问", "frontend", "dispatched", &[], 40),
    ];
    let dispatches = vec![
        live_dispatch("d-approval", "t-approval", "frontend", "waiting_approval", 50),
        live_dispatch("d-user", "t-user", "frontend", "waiting_user", 40),
        {
            let mut d = live_dispatch("d-rework", "t-rework", "frontend", "running", 60);
            d.rework_count = 2;
            d
        },
        live_dispatch("d-working", "t-working", "frontend", "running", 70),
    ];
    let org = build_live_team_org(&live_run("active"), Some(&team), None, &tasks, &dispatches);
    let statuses: Vec<&str> = org.roles[0]
        .tasks
        .iter()
        .map(|task| task.status.as_str())
        .collect();
    assert_eq!(
        statuses,
        vec![
            "waiting_user",
            "waiting_approval",
            "reworking",
            "working",
            "failed",
            "waiting_deps",
            "completed",
        ]
    );
    assert!(org.roles[0].needs_attention);
    assert_eq!(org.stage, "waiting_attention");
}

#[test]
fn store_snapshot_and_list_snapshots_carry_live_org() {
    let dir = temp_dir("live-org-store");
    let orch = test_orchestrator(&dir);
    let team = orch.save_team(live_team()).unwrap();
    let run = live_run("active");
    {
        let store = orch.0.store.lock().unwrap();
        store.upsert_run(&run).unwrap();
        store.upsert_task(&live_task("t-fe", "前端任务", "frontend", "dispatched", &[], 1)).unwrap();
        store.upsert_dispatch(&live_dispatch("d-fe", "t-fe", "frontend", "running", 1)).unwrap();
    }

    let snapshot = orch.snapshot(&run.id).unwrap().unwrap();
    let live = snapshot.live_org.expect("snapshot carries live_org");
    assert_eq!(live.team_id.as_deref(), Some(team.id.as_str()));
    assert_eq!(live.roles.len(), 1);
    assert_eq!(live.roles[0].member_id, "frontend");

    let listed = orch.0.store.lock().unwrap().list_snapshots(10).unwrap();
    let live = listed[0].live_org.as_ref().expect("list_snapshots carries live_org");
    assert_eq!(live.roles.len(), 1);
    assert_eq!(live.roles[0].tasks[0].title, "前端任务");
}

// ---------------------------------------------------------------------------
// Task 5B — finished team runs must close out (backend + projection)
// ---------------------------------------------------------------------------

fn pending_plan(run_id: &str) -> DispatchPlan {
    DispatchPlan {
        id: format!("plan-{run_id}"),
        run_id: run_id.into(),
        team_id: "team-live".into(),
        summary: "待审批方案".into(),
        items: Vec::new(),
        status: "pending".into(),
        feedback: None,
        created_at: 1,
        updated_at: 1,
    }
}

#[test]
fn team_run_closes_out_when_coordinator_and_all_work_finish() {
    let dir = temp_dir("run-closeout");
    let orch = test_orchestrator(&dir);
    let run = live_run("active");
    let mut active = run.clone();
    active.coordinator_run_id = Some("coord-run".into());
    {
        let store = orch.0.store.lock().unwrap();
        store.upsert_run(&active).unwrap();
        store
            .upsert_task(&live_task("t-fe", "前端任务", "frontend", "completed", &[], 1))
            .unwrap();
        let mut dispatch = live_dispatch("d-fe", "t-fe", "frontend", "completed", 1);
        dispatch.ended_at = Some(10);
        store.upsert_dispatch(&dispatch).unwrap();
    }

    // While the coordinator turn is live the run must stay active.
    assert!(!runtime::run_fully_settled(&orch.0.store.lock().unwrap(), &active));

    let token = "c".repeat(64);
    orch.0.tokens.lock().unwrap().insert(
        token.clone(),
        runtime::TokenGrant::Coordinator(runtime::CoordinatorContext {
            run_id: Some(run.id.clone()),
            provider: Provider::Codex,
            session_id: None,
            conversation_id: None,
            parent_run_id: "coord-run".into(),
            cwd: std::path::PathBuf::from("/work"),
            model: None,
            reasoning_effort: None,
            permission_mode: None,
            origin_client_id: None,
            objective_hint: String::new(),
            team_id: None,
            turn_wave_id: None,
        }),
    );
    orch.coordinator_turn_finished(&token, false);

    let settled = orch
        .0
        .store
        .lock()
        .unwrap()
        .get_run(&run.id)
        .unwrap()
        .unwrap();
    assert!(settled.coordinator_run_id.is_none());
    assert_eq!(settled.status, "completed");

    // A pending plan blocks closeout even with no live work.
    let run2 = OrchestrationRun {
        id: "closeout-plan".into(),
        ..live_run("active")
    };
    {
        let store = orch.0.store.lock().unwrap();
        store.upsert_run(&run2).unwrap();
        let mut task = live_task("t-fe", "前端任务", "frontend", "completed", &[], 1);
        task.run_id = run2.id.clone();
        store.upsert_task(&task).unwrap();
        store
            .upsert_plan(&DispatchPlan {
                run_id: run2.id.clone(),
                ..pending_plan(&run2.id)
            })
            .unwrap();
    }
    orch.maybe_complete_run(&run2.id);
    assert_eq!(
        orch.0.store.lock().unwrap().get_run(&run2.id).unwrap().unwrap().status,
        "active",
        "pending approval must keep the run active"
    );

    // An unfinished (failed) dispatch also blocks closeout.
    let run3 = OrchestrationRun {
        id: "closeout-failed".into(),
        ..live_run("active")
    };
    {
        let store = orch.0.store.lock().unwrap();
        store.upsert_run(&run3).unwrap();
        let mut dispatch = live_dispatch("d-fe", "t-fe", "frontend", "failed", 1);
        dispatch.run_id = run3.id.clone();
        store.upsert_dispatch(&dispatch).unwrap();
    }
    orch.maybe_complete_run(&run3.id);
    assert_eq!(
        orch.0.store.lock().unwrap().get_run(&run3.id).unwrap().unwrap().status,
        "active"
    );
}

#[test]
fn live_org_fully_settled_run_projects_completed_stage_and_manager() {
    let team = live_team();
    let tasks = vec![live_task("t-fe", "前端任务", "frontend", "completed", &[], 1)];
    let dispatches = vec![live_dispatch("d-fe", "t-fe", "frontend", "completed", 1)];
    let mut run = live_run("active");
    run.coordinator_run_id = None;

    let org = build_live_team_org(&run, Some(&team), None, &tasks, &dispatches);
    assert_eq!(org.stage, "completed");
    assert_eq!(org.manager.status, "completed");
    assert_eq!(org.manager.status_label, "已完成");
    assert_eq!(org.roles[0].status, "completed");

    // Still awaiting plan approval → not completed, amber manager state.
    let org = build_live_team_org(
        &run,
        Some(&team),
        Some(&pending_plan(&run.id)),
        &tasks,
        &dispatches,
    );
    assert_eq!(org.manager.status, "pending_approval");
    assert_ne!(org.stage, "completed");

    // A live dispatch keeps the chart in the running stage.
    let org = build_live_team_org(
        &run,
        Some(&team),
        None,
        &tasks,
        &[live_dispatch("d-fe", "t-fe", "frontend", "running", 1)],
    );
    assert_eq!(org.stage, "running");
}

#[test]
fn live_org_task_projects_spec_and_files_modified() {
    let team = live_team();

    // TaskNode spec + the modified files of its bound WorkerDispatch.
    let mut task = live_task("t-spec", "带说明的任务", "frontend", "dispatched", &[], 1);
    task.spec = "实现前端页面".into();
    let mut dispatch = live_dispatch("d-spec", "t-spec", "frontend", "running", 1);
    dispatch.files_modified = vec!["src/a.rs".into(), "src/b.rs".into()];

    // A task with no dispatch at all: spec survives, files stay empty.
    let mut undispatcher = live_task("t-only", "仅 DAG 任务", "test", "ready", &[], 2);
    undispatcher.spec = "仅 TaskNode 提供说明".into();

    // An orphan dispatch with no TaskNode: its own spec/files feed the fallback card.
    let mut orphan = live_dispatch("d-orphan", "t-orphan", "backend", "running", 3);
    orphan.spec = "孤儿派发说明".into();
    orphan.files_modified = vec!["src/orphan.rs".into()];

    let org = build_live_team_org(
        &live_run("active"),
        Some(&team),
        None,
        &[task, undispatcher],
        &[dispatch, orphan],
    );
    let cards: Vec<&LiveOrgTask> = org
        .roles
        .iter()
        .flat_map(|role| role.tasks.iter())
        .collect();

    let bound = cards.iter().find(|t| t.task_id == "t-spec").unwrap();
    assert_eq!(bound.spec.as_deref(), Some("实现前端页面"));
    assert_eq!(bound.files_modified, vec!["src/a.rs", "src/b.rs"]);

    let unbound = cards.iter().find(|t| t.task_id == "t-only").unwrap();
    assert_eq!(unbound.spec.as_deref(), Some("仅 TaskNode 提供说明"));
    assert!(unbound.files_modified.is_empty());

    let orphan_card = cards.iter().find(|t| t.task_id == "t-orphan").unwrap();
    assert_eq!(orphan_card.spec.as_deref(), Some("孤儿派发说明"));
    assert_eq!(orphan_card.files_modified, vec!["src/orphan.rs"]);

    // Old snapshots predating the two new fields still deserialize with defaults.
    let old: LiveOrgTask = serde_json::from_value(json!({
        "task_id": "t-old",
        "title": "旧任务",
        "status": "completed",
        "deps_titles": ["前置"],
        "result_summary": null,
        "rework_count": 0
    }))
    .unwrap();
    assert_eq!(old.spec, None);
    assert!(old.files_modified.is_empty());
}

#[test]
fn team_sort_order_assigns_incrementally_reorders_and_survives_edits() {
    let dir = temp_dir("team-sort-order");
    let orch = test_orchestrator(&dir);

    let a = orch.save_team(team_fixture("", "团队 A")).unwrap();
    let b = orch.save_team(team_fixture("", "团队 B")).unwrap();
    let c = orch.save_team(team_fixture("", "团队 C")).unwrap();
    assert_eq!((a.sort_order, b.sort_order, c.sort_order), (0, 1, 2));

    let initial_ids: Vec<String> = orch
        .list_teams()
        .unwrap()
        .into_iter()
        .map(|t| t.id)
        .collect();
    assert_eq!(initial_ids, vec![a.id.clone(), b.id.clone(), c.id.clone()]);

    let reordered = orch
        .reorder_teams(vec![c.id.clone(), a.id.clone(), b.id.clone()])
        .unwrap();
    let reordered_ids: Vec<String> = reordered.iter().map(|t| t.id.clone()).collect();
    let reordered_orders: Vec<i32> = reordered.iter().map(|t| t.sort_order).collect();
    assert_eq!(reordered_ids, vec![c.id.clone(), a.id.clone(), b.id.clone()]);
    assert_eq!(reordered_orders, vec![0, 1, 2]);
    assert_eq!(reordered[0].updated_at, c.updated_at);
    assert_eq!(reordered[1].updated_at, a.updated_at);

    // Editing an existing team preserves its custom sort_order.
    let mut edited_a = orch.get_team(&a.id).unwrap().unwrap();
    edited_a.name = "团队 A（已修改）".into();
    let saved_a = orch.save_team(edited_a).unwrap();
    assert_eq!(saved_a.sort_order, 1);

    // Creating a new team appends it after the current maximum sort_order.
    let d = orch.save_team(team_fixture("", "团队 D")).unwrap();
    assert_eq!(d.sort_order, 3);
    let after_create: Vec<String> = orch
        .list_teams()
        .unwrap()
        .into_iter()
        .map(|t| t.id)
        .collect();
    assert_eq!(
        after_create,
        vec![c.id.clone(), a.id.clone(), b.id.clone(), d.id.clone()]
    );

    // Partial, duplicate, and unknown IDs are handled gracefully: valid IDs move
    // to the front in order, and remaining teams preserve their relative order.
    let partial = orch
        .reorder_teams(vec![
            d.id.clone(),
            d.id.clone(),
            "team_nonexistent".into(),
            b.id.clone(),
        ])
        .unwrap();
    let partial_ids: Vec<String> = partial.iter().map(|t| t.id.clone()).collect();
    assert_eq!(
        partial_ids,
        vec![d.id.clone(), b.id.clone(), c.id.clone(), a.id.clone()]
    );
}

#[test]
fn old_database_migrates_teams_sort_order_column() {
    let dir = temp_dir("migrate-team-sort-order");
    let db_path = dir.path().join("orchestration.db");

    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE teams (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                description TEXT NOT NULL DEFAULT '',
                dispatch_mode TEXT NOT NULL DEFAULT 'confirm_before_dispatch',
                default_workspace_policy TEXT NOT NULL DEFAULT 'shared',
                watchdog_timeout_secs INTEGER NOT NULL DEFAULT 300,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
             );
             INSERT INTO teams(id, name, created_at, updated_at) VALUES
                ('team_2', '第二团队', 200, 200),
                ('team_1', '第一团队', 100, 100),
                ('team_3', '第三团队', 300, 300);",
        )
        .unwrap();
    }

    let store = store::Store::open(dir.path()).unwrap();
    let listed = store.list_teams().unwrap();
    let ids: Vec<&str> = listed.iter().map(|t| t.id.as_str()).collect();
    let orders: Vec<i32> = listed.iter().map(|t| t.sort_order).collect();
    assert_eq!(ids, vec!["team_1", "team_2", "team_3"]);
    assert_eq!(orders, vec![0, 1, 2]);

    let reordered = store
        .reorder_teams(&["team_3".into(), "team_1".into(), "team_2".into()])
        .unwrap();
    let reordered_ids: Vec<&str> = reordered.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(reordered_ids, vec!["team_3", "team_1", "team_2"]);
}
