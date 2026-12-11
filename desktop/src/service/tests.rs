use super::*;
use crate::engine::work::{Step, StepKind};
use std::sync::mpsc;

fn model_catalog(id: &str) -> ModelCatalog {
    ModelCatalog {
        default_model: Some(id.into()),
        ..ModelCatalog::default()
    }
}

fn model_catalog_id(result: Result<ModelCatalog, String>) -> String {
    result.unwrap().default_model.unwrap()
}

fn expire_model_error(cache: &ModelCatalogCache, provider: Provider) {
    cache
        .state
        .lock()
        .unwrap()
        .entries
        .get_mut(&provider)
        .unwrap()
        .error
        .as_mut()
        .unwrap()
        .0 = Instant::now() - MODEL_ERROR_RETRY - Duration::from_secs(1);
}

const MODEL_TEST_TIMEOUT: Duration = Duration::from_secs(10);

fn wait_for_model_load_waiters(loading: &Arc<ModelCatalogLoad>, waiters: usize) {
    let deadline = Instant::now() + MODEL_TEST_TIMEOUT;
    // The cache, loader and this test own three references. Each joined caller
    // retains one more, making overlap deterministic without sleeps or real CLIs.
    while Arc::strong_count(loading) < 3 + waiters {
        assert!(
            Instant::now() < deadline,
            "model requests did not join the load"
        );
        std::thread::yield_now();
    }
}

#[test]
fn model_catalog_cache_reuses_success_until_force_or_invalidation() {
    let service = Service::default();
    let cache = &service.0.models;
    assert_eq!(
        model_catalog_id(cache.get(Provider::Codex, false, |_| Ok(model_catalog("first")))),
        "first"
    );
    for _ in 0..3 {
        assert_eq!(
            model_catalog_id(cache.get(Provider::Codex, false, |_| panic!("cache miss"))),
            "first"
        );
    }
    assert_eq!(
        model_catalog_id(cache.get(Provider::Antigravity, false, |_| Ok(model_catalog("other")))),
        "other"
    );
    assert_eq!(
        model_catalog_id(cache.get(Provider::Codex, true, |_| Ok(model_catalog("forced")))),
        "forced"
    );
    assert_eq!(
        model_catalog_id(cache.get(Provider::Codex, false, |_| panic!("cache miss"))),
        "forced"
    );
    service.invalidate_cli_catalogs();
    assert_eq!(
        model_catalog_id(cache.get(Provider::Codex, false, |_| Ok(model_catalog(
            "new settings"
        )))),
        "new settings"
    );
}

#[test]
fn model_catalog_cache_retains_success_on_failed_refresh_and_retries_after_backoff() {
    let cache = ModelCatalogCache::default();
    cache
        .get(Provider::Codex, false, |_| Ok(model_catalog("saved")))
        .unwrap();
    assert_eq!(
        model_catalog_id(cache.get(Provider::Codex, true, |_| Err("offline".into()))),
        "saved"
    );
    for refresh in [false, true] {
        assert_eq!(
            model_catalog_id(cache.get(Provider::Codex, refresh, |_| panic!("error backoff"))),
            "saved"
        );
    }
    expire_model_error(&cache, Provider::Codex);
    // A failed refresh does not give the successful catalog a timer: ordinary
    // reads still reuse it; only another explicit refresh retries the CLI.
    assert_eq!(
        model_catalog_id(cache.get(Provider::Codex, false, |_| panic!("unexpected retry"))),
        "saved"
    );
    assert_eq!(
        model_catalog_id(cache.get(Provider::Codex, true, |_| Ok(model_catalog("recovered")))),
        "recovered"
    );
    assert!(
        cache.state.lock().unwrap().entries[&Provider::Codex]
            .error
            .is_none()
    );
    assert_eq!(
        model_catalog_id(cache.get(Provider::Codex, false, |_| panic!("cache miss"))),
        "recovered"
    );
}

#[test]
fn model_catalog_cache_briefly_caches_cold_errors() {
    let cache = ModelCatalogCache::default();
    assert_eq!(
        cache
            .get(Provider::Codex, false, |_| Err("offline".into()))
            .unwrap_err(),
        "offline"
    );
    for refresh in [false, true] {
        assert_eq!(
            cache
                .get(Provider::Codex, refresh, |_| panic!("error backoff"))
                .unwrap_err(),
            "offline"
        );
    }
    expire_model_error(&cache, Provider::Codex);
    assert_eq!(
        model_catalog_id(cache.get(Provider::Codex, false, |_| Ok(model_catalog("recovered")))),
        "recovered"
    );
}

fn check_model_catalog_single_flight(refresh: bool, fail: bool) {
    let cache = &ModelCatalogCache::default();
    if refresh {
        cache
            .get(Provider::Codex, false, |_| Ok(model_catalog("saved")))
            .unwrap();
    }
    let reads = &AtomicU64::new(0);
    let (started, started_rx) = mpsc::channel();
    let (release, release_rx) = mpsc::channel();
    std::thread::scope(|scope| {
        let first = scope.spawn(move || {
            cache.get(Provider::Codex, refresh, |_| {
                reads.fetch_add(1, Ordering::SeqCst);
                started.send(()).unwrap();
                release_rx.recv_timeout(MODEL_TEST_TIMEOUT).unwrap();
                if fail {
                    Err("offline".into())
                } else {
                    Ok(model_catalog("fresh"))
                }
            })
        });
        started_rx.recv_timeout(MODEL_TEST_TIMEOUT).unwrap();
        let loading = cache.state.lock().unwrap().entries[&Provider::Codex]
            .loading
            .clone()
            .unwrap();
        let followers: Vec<_> = [false, true, true, false]
            .into_iter()
            .map(|refresh| {
                scope.spawn(move || {
                    cache.get(Provider::Codex, refresh, |_| {
                        reads.fetch_add(1, Ordering::SeqCst);
                        panic!("duplicate model load");
                    })
                })
            })
            .collect();
        wait_for_model_load_waiters(&loading, followers.len());
        assert!(loading.result.lock().unwrap().is_none());
        // Another provider can complete while this one is blocked on the CLI.
        assert_eq!(
            model_catalog_id(
                cache.get(Provider::Antigravity, true, |_| Ok(model_catalog("other")))
            ),
            "other"
        );
        release.send(()).unwrap();
        let expected = if fail { "saved" } else { "fresh" };
        assert_eq!(model_catalog_id(first.join().unwrap()), expected);
        for follower in followers {
            assert_eq!(model_catalog_id(follower.join().unwrap()), expected);
        }
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        if fail {
            assert_eq!(
                model_catalog_id(cache.get(Provider::Codex, true, |_| panic!("error backoff"))),
                "saved"
            );
        }
    });
}

#[test]
fn model_catalog_cache_concurrent_cold_requests_share_one_load() {
    check_model_catalog_single_flight(false, false);
}

#[test]
fn model_catalog_cache_concurrent_forced_requests_wait_for_one_fresh_load() {
    check_model_catalog_single_flight(true, false);
}

#[test]
fn model_catalog_cache_concurrent_failed_refresh_preserves_success() {
    check_model_catalog_single_flight(true, true);
}

#[test]
fn model_catalog_cache_invalidation_isolates_in_flight_generations() {
    let service = Service::default();
    let cache = &service.0.models;
    cache
        .get(Provider::Codex, false, |_| Ok(model_catalog("saved")))
        .unwrap();
    let (old_started, old_started_rx) = mpsc::channel();
    let (old_release, old_release_rx) = mpsc::channel();
    let (new_started, new_started_rx) = mpsc::channel();
    let (new_release, new_release_rx) = mpsc::channel();
    std::thread::scope(|scope| {
        let old = scope.spawn(move || {
            cache.get(Provider::Codex, true, |_| {
                old_started.send(()).unwrap();
                old_release_rx.recv_timeout(MODEL_TEST_TIMEOUT).unwrap();
                Ok(model_catalog("outdated"))
            })
        });
        old_started_rx.recv_timeout(MODEL_TEST_TIMEOUT).unwrap();
        let old_loading = cache.state.lock().unwrap().entries[&Provider::Codex]
            .loading
            .clone()
            .unwrap();
        let old_follower =
            scope.spawn(|| cache.get(Provider::Codex, true, |_| panic!("duplicate old load")));
        wait_for_model_load_waiters(&old_loading, 1);
        service.invalidate_cli_catalogs();
        let new = scope.spawn(move || {
            cache.get(Provider::Codex, false, |_| {
                new_started.send(()).unwrap();
                new_release_rx.recv_timeout(MODEL_TEST_TIMEOUT).unwrap();
                Ok(model_catalog("new settings"))
            })
        });
        new_started_rx.recv_timeout(MODEL_TEST_TIMEOUT).unwrap();
        let new_loading = cache.state.lock().unwrap().entries[&Provider::Codex]
            .loading
            .clone()
            .unwrap();
        assert!(!Arc::ptr_eq(&old_loading, &new_loading));
        old_release.send(()).unwrap();
        // Pre-invalidation callers may finish with their old outcome, but cannot
        // overwrite the new generation or clear its independent in-flight load.
        assert_eq!(model_catalog_id(old.join().unwrap()), "outdated");
        assert_eq!(model_catalog_id(old_follower.join().unwrap()), "outdated");
        {
            let state = cache.state.lock().unwrap();
            let entry = &state.entries[&Provider::Codex];
            assert!(entry.value.is_none());
            assert!(entry.error.is_none());
            assert!(Arc::ptr_eq(entry.loading.as_ref().unwrap(), &new_loading));
        }
        let new_follower =
            scope.spawn(|| cache.get(Provider::Codex, true, |_| panic!("duplicate new load")));
        wait_for_model_load_waiters(&new_loading, 1);
        new_release.send(()).unwrap();
        assert_eq!(model_catalog_id(new.join().unwrap()), "new settings");
        assert_eq!(
            model_catalog_id(new_follower.join().unwrap()),
            "new settings"
        );
    });
    assert_eq!(
        model_catalog_id(cache.get(Provider::Codex, false, |_| panic!("cache miss"))),
        "new settings"
    );
}

#[test]
fn model_catalog_cache_invalidation_discards_success_and_error_backoff() {
    let service = Service::default();
    let cache = &service.0.models;
    cache
        .get(Provider::Codex, false, |_| Ok(model_catalog("saved")))
        .unwrap();
    cache
        .get(Provider::Codex, true, |_| Err("old error".into()))
        .unwrap();
    service.invalidate_cli_catalogs();
    assert_eq!(
        cache
            .get(Provider::Codex, false, |_| Err("new error".into()))
            .unwrap_err(),
        "new error"
    );
}

fn snapshot() -> Snapshot {
    Snapshot {
        run: RunSummary {
            id: "run".into(),
            client_message_id: None,
            conversation_id: String::new(),
            project_id: String::new(),
            provider: Provider::Claude,
            title: "Test".into(),
            model: None,
            routing: None,
        },
        initial_provider: None,
        initial_model: None,
        initial_routing: None,
        status: Status::Running,
        prompt: "Original prompt".into(),
        output: "Original reply".into(),
        draft: String::new(),
        text_preview: String::new(),
        work: Work::default(),
        images: vec![],
        conversation_references: Vec::new(),
        local_files: vec![],
        activity: String::new(),
        turn_elapsed_ms: None,
        active_permission_mode: None,
        reported_model: None,
        model_source: None,
        error: None,
        approval: None,
        question: None,
        follow_ups: vec![],
        saved_turn_seqs: Vec::new(),
    }
}

#[test]
fn saved_turn_handoff_uses_turn_identity_even_when_history_already_loaded() {
    let mut run = snapshot();
    run.status = Status::Complete;
    run.saved_turn_seqs = vec![2];
    let mut history = Transcript {
        messages: serde_json::from_value(serde_json::json!([
            {"role": "user", "text": run.prompt, "turn_id": "turn-1"},
            {"role": "assistant", "text": "Earlier reply", "turn_id": "turn-1"}
        ]))
        .unwrap(),
        ..Transcript::default()
    };
    assert!(!run.appears_in(&history, 0));
    assert!(!run.renders_saved_message(&history.messages[1]));

    let mut user = history.messages[0].clone();
    user.turn_id = Some("turn-2".into());
    let mut assistant = history.messages[1].clone();
    assistant.turn_id = user.turn_id.clone();
    assistant.text.clone_from(&run.output);
    history.messages.extend([user, assistant]);
    assert!(run.appears_in(&history, history.messages.len()));
    assert!(run.renders_saved_message(&history.messages[2]));
    assert!(run.renders_saved_message(&history.messages[3]));
}

pub(super) fn follow_up(id: &str, mode: SendMode) -> FollowUp {
    FollowUp {
        id: id.into(),
        client_message_id: None,
        provider: None,
        model: None,
        routing: None,
        mode,
        delivery: Delivery::Sent,
        prompt: id.into(),
        output: format!("Reply to {id}"),
        work: Work::default(),
        images: vec![],
        conversation_references: Vec::new(),
        local_files: vec![],
        image_start: 0,
        options: None,
        routing_enabled: None,
        routing_mode: None,
        routing_group_id: None,
        default_provider: None,
        default_options: None,
        origin_client_id: None,
        user_intervention: false,
        error: None,
    }
}

pub(super) fn test_run(cwd: PathBuf) -> Run {
    Run {
        workspace: workspace::Workspace::default(),
        helper_lease_id: None,
        kind: RunKind::Interactive,
        orchestration_token: None,
        orchestrator: Default::default(),
        cwd,
        origin_client_id: None,
        view: Mutex::new(State {
            info: snapshot(),
            composer_permission: None,
            images: HashMap::new(),
            next_image_index: 0,
            sent: 0,
            output_bytes: 0,
            approvals: VecDeque::new(),
            questions: VecDeque::new(),
            turn_started: Instant::now(),
            finished: None,
        }),
        cancel: AtomicBool::new(false),
        revision: watch::Sender::new(RunRevision::default()),
    }
}

impl Service {
    pub(crate) fn test_active_orchestration_worker(&self, cwd: PathBuf, conversation_id: &str) -> String {
        let mut run = test_run(cwd);
        run.kind = RunKind::OrchestrationWorker;
        let run_id = uuid::Uuid::new_v4().to_string();
        {
            let mut state = run.edit(false);
            state.info.run.id.clone_from(&run_id);
            state.info.run.conversation_id = conversation_id.to_owned();
            state.info.run.provider = Provider::Codex;
        }
        self.0.runs.lock().unwrap().insert(run_id.clone(), Arc::new(run));
        run_id
    }
}

#[test]
fn elapsed_time_tracks_native_turns_and_freezes_at_completion() {
    let run = test_run(PathBuf::from("/tmp"));
    let started = Instant::now() - Duration::from_secs(60);
    {
        let mut state = run.edit(false);
        state.turn_started = started;
        state.info.follow_ups = vec![
            follow_up("steer", SendMode::Steer),
            follow_up("next", SendMode::Queue),
        ];
        for entry in &mut state.info.follow_ups {
            entry.delivery = Delivery::Pending;
        }
        state.mark_sent(0);
        assert_eq!(state.turn_started, started);
    }
    assert!(run.snapshot().turn_elapsed_ms.unwrap() >= 60_000);
    {
        let mut state = run.edit(false);
        state.mark_sent(1);
        assert!(state.turn_started > started);
        state.finish(Ok(()), false);
        let elapsed = state.finished.unwrap().duration_since(state.turn_started);
        assert_eq!(
            run.snapshot_from(&state).turn_elapsed_ms,
            Some(elapsed.as_millis() as u64),
        );
    }
    let completed = run.snapshot();
    assert_eq!(completed.status, Status::Complete);
    assert_eq!(completed.turn_elapsed_ms, run.snapshot().turn_elapsed_ms);
}

#[test]
fn conversation_attention_survives_restart_and_only_clears_observed_results() {
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("naro.sqlite3");
    let open = || {
        let service = Service::default();
        let connection = rusqlite::Connection::open(&database).unwrap();
        store::init_schema(&connection).unwrap();
        *service.0.store.lock().unwrap() = Some(connection);
        service
    };
    let service = open();
    let project = service.ensure_project(directory.path(), Some("Demo")).unwrap();
    let conv = service
        .create_conversation(
            &project.id,
            directory.path(),
            None,
            "Test",
            true,
            Provider::Claude,
            None,
            None,
            None,
            crate::routing::SessionRoutingMode::Inherit,
            None,
            Provider::Claude,
            None,
            None,
            None,
            None,
            false,
        )
        .unwrap()
        .conversation;
    let mut result = snapshot();
    result.run.conversation_id = conv.id.clone();
    result.run.project_id = project.id.clone();
    result.status = Status::Complete;
    service.record_attention(&result).unwrap();
    let first_reply = result.run.id.clone();
    result.run.id = "failure".into();
    result.status = Status::Failed;
    result.error = Some("CLI timed out".into());
    service.record_attention(&result).unwrap();
    result.run.id = "new-reply".into();
    result.status = Status::Complete;
    service.record_attention(&result).unwrap();
    drop(service);

    let service = open();
    let activity = service.activity();
    assert!(activity.finished.is_empty());
    let [item] = activity.attention.as_slice() else {
        panic!("expected one conversation with unread results");
    };
    assert_eq!(item.conversation_id.as_str(), conv.id.as_str());
    assert_eq!(item.unread_reply.as_deref(), Some("new-reply"));
    assert_eq!(item.unread_error.as_ref().unwrap().message, "CLI timed out");
    let read = AttentionRead {
        unread_reply: Some(first_reply),
        unread_error: Some("failure".into()),
    };
    service.acknowledge_attention(&conv.id, &read).unwrap();
    let activity = service.activity();
    assert_eq!(
        activity.attention[0].unread_reply.as_deref(),
        Some("new-reply")
    );
    assert!(activity.attention[0].unread_error.is_none());
    service
        .acknowledge_attention(
            &conv.id,
            &AttentionRead {
                unread_reply: Some("new-reply".into()),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(open().activity().attention.is_empty());
}

#[test]
fn conversation_attention_for_unbound_run_tracks_approval_and_failure_independently() {
    let service = Service::default();
    let connection = rusqlite::Connection::open_in_memory().unwrap();
    store::init_schema(&connection).unwrap();
    *service.0.store.lock().unwrap() = Some(connection);
    let run = Arc::new(test_run(PathBuf::from("/tmp")));
    let id = uuid::Uuid::new_v4().to_string();
    let (send, receive) = mpsc::sync_channel(1);
    {
        let mut state = run.edit(false);
        state.info.run.id.clone_from(&id);
        state.approvals.push_back(PendingApproval {
            display: Approval {
                id: "approval".into(),
                title: "Tool approval".into(),
                details: "Permission details".into(),
                options: vec![],
            },
            reply: PendingApprovalReply::Binary(send),
            task_index: None,
        });
    }
    service.0.runs.lock().unwrap().insert(id.clone(), run.clone());
    let attention = service.activity().attention.pop().unwrap();
    assert!(attention.conversation_id.is_empty());
    assert_eq!(attention.run_id, id);
    assert_eq!(attention.pending_approval.unwrap().approval_id, "approval");
    let read = AttentionRead {
        unread_error: Some(id.clone()),
        ..Default::default()
    };
    service.acknowledge_run_attention(&id, &read).unwrap();
    assert!(service.activity().attention[0].pending_approval.is_some());
    assert!(run.approve("wrong-approval", true).is_err());
    assert!(service.activity().attention[0].pending_approval.is_some());
    run.approve("approval", false).unwrap();
    assert!(!receive.try_recv().unwrap());
    assert!(service.activity().attention.is_empty());

    {
        let mut state = run.edit(false);
        state.finish(Err("CLI exited before creating a session".into()), false);
        service.record_attention(&state.info).unwrap();
    }
    service.0.runs.lock().unwrap().clear();
    let activity = service.activity();
    assert_eq!(
        activity.attention[0].unread_error.as_ref().unwrap().run_id,
        id
    );
    service.acknowledge_run_attention(&id, &read).unwrap();
    assert!(service.activity().attention.is_empty());
}

#[test]
fn pending_question_is_reported_in_activity_attention() {
    let service = Service::default();
    let connection = rusqlite::Connection::open_in_memory().unwrap();
    store::init_schema(&connection).unwrap();
    *service.0.store.lock().unwrap() = Some(connection);
    let run = Arc::new(test_run(PathBuf::from("/tmp")));
    let id = uuid::Uuid::new_v4().to_string();
    {
        let mut state = run.edit(false);
        state.info.run.id.clone_from(&id);
        state.questions.push_back(PendingQuestion {
            request_id: serde_json::json!(1),
            display: QuestionRequest {
                id: "question-1".into(),
                questions: vec![Question {
                    id: "q".into(),
                    header: "Deployment".into(),
                    text: "Deploy to staging?".into(),
                    options: vec![],
                    multiple: false,
                    allow_custom: true,
                    secret: false,
                }],
            },
            reply: Box::new(|_| Ok(())),
            task_index: None,
        });
    }
    service.0.runs.lock().unwrap().insert(id.clone(), run.clone());
    let attention = service.activity().attention.pop().unwrap();
    assert_eq!(attention.run_id, id);
    let question = attention.pending_question.unwrap();
    assert_eq!(question.question_id, "question-1");
    assert_eq!(question.prompt.as_deref(), Some("Deploy to staging?"));
}

#[test]
fn run_activity_status_tracks_pending_input_without_exposing_contents() {
    let run = test_run(PathBuf::new());
    let activity = || serde_json::to_value(run.activity_status()).unwrap();
    assert_eq!(
        activity(),
        serde_json::json!({
            "id": "run",
            "conversation_id": "",
            "status": "running",
            "waiting_for_input": false,
            "task_title": "Original prompt",
        })
    );
    run.edit(false).approvals.push_back(PendingApproval {
        display: Approval {
            id: "approval".into(),
            title: "Private command".into(),
            details: "Private arguments".into(),
            options: vec![],
        },
        reply: PendingApprovalReply::Binary(mpsc::sync_channel(1).0),
        task_index: None,
    });
    assert_eq!(activity()["waiting_for_input"], true);
    assert_eq!(activity()["operation"], "waiting_for_approval");
    {
        let mut state = run.edit(false);
        state.approvals.clear();
        state.questions.push_back(PendingQuestion {
            request_id: Value::Null,
            display: QuestionRequest {
                id: "question".into(),
                questions: vec![],
            },
            reply: Box::new(|_| Ok(())),
            task_index: None,
        });
        state.info.run.conversation_id = "conv-1".into();
    }
    assert_eq!(
        activity(),
        serde_json::json!({
            "id": "run",
            "conversation_id": "conv-1",
            "status": "running",
            "waiting_for_input": true,
            "task_title": "Original prompt",
            "operation": "waiting_for_answer",
        })
    );
    run.stop();
    assert_eq!(activity()["waiting_for_input"], false);
    assert_eq!(activity()["operation"], "stopping");
    run.edit(false).finish(Ok(()), true);
    assert_eq!(activity()["status"], "stopped");
    assert!(activity().get("operation").is_none());
}

#[test]
fn run_activity_status_projects_the_dispatched_task_and_operation_only() {
    use crate::engine::work::Step;

    let run = test_run(PathBuf::new());
    let activity = || serde_json::to_value(run.activity_status()).unwrap();
    let mut queued = follow_up("queued", SendMode::Queue);
    queued.prompt = "\n  Recheck\t the tests  \nMore details stay in the conversation".into();
    queued.delivery = Delivery::Pending;
    run.edit(false).info.follow_ups.push(queued);
    assert_eq!(activity()["task_title"], "Original prompt");

    {
        let mut state = run.edit(false);
        state.mark_sent(0);
        state.work().record(Step {
            id: "test".into(),
            kind: StepKind::Command,
            status: StepStatus::Running,
            after: None,
            text_offset: None,
            text: "Private command and arguments".into(),
            exit_code: None,
            operation: Some(RunOperation::RunningTests),
        });
    }
    let view = activity();
    assert_eq!(view["task_title"], "Recheck the tests");
    assert_eq!(view["operation"], "running_tests");
    assert_eq!(view.as_object().unwrap().len(), 6);
    assert!(!view.to_string().contains("Private command"));
    assert!(!view.to_string().contains("Original reply"));
    assert!(!view.to_string().contains("More details"));
    assert!(
        !serde_json::to_value(&run.snapshot().follow_ups[0].work.steps[0])
            .unwrap()
            .as_object()
            .unwrap()
            .contains_key("operation")
    );
}

#[test]
fn update_restart_waits_for_hosted_work_and_then_closes_admission() {
    let directory = tempfile::tempdir().unwrap();
    let service = Service::default();
    let run = Arc::new(test_run(directory.path().to_owned()));
    service
        .0
        .runs
        .lock()
        .unwrap()
        .insert("run".into(), run.clone());
    assert!(!service.reserve_update_restart());
    run.edit(false).finish(Ok(()), false);
    assert!(service.reserve_update_restart());
    assert!(!service.reserve_update_restart());
    let request: TurnRequest = serde_json::from_value(serde_json::json!({
        "provider": "codex",
        "cwd": directory.path(),
        "prompt": "New browser request",
    }))
    .unwrap();
    assert_eq!(
        service.start(request).unwrap_err(),
        "Naro 正在重启更新，请稍后重试"
    );
    service.release_update_restart();
    assert!(service.reserve_update_restart());
}

#[test]
fn shutdown_waits_for_interrupted_worker_to_finish() {
    let service = Service::default();
    let run = Arc::new(test_run(PathBuf::new()));
    service.0.runs.lock().unwrap().insert("run".into(), run.clone());
    let worker = run.clone();
    let thread = std::thread::spawn(move || {
        let mut revision = worker.subscribe();
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(async {
                while !worker.is_cancelled() {
                    revision.changed().await.unwrap();
                }
            });
        worker.edit(false).finish(Ok(()), true);
    });

    service.shutdown();
    assert_eq!(run.snapshot().status, Status::Stopped);
    thread.join().unwrap();
}

#[test]
fn live_snapshot_exposes_only_the_labels_of_local_files() {
    let mut snapshot = snapshot();
    snapshot.local_files.push(attachments::LocalAttachment {
        path: "/private/work/notes.md".into(),
        directory: false,
    });
    let mut follow_up = follow_up("queued", SendMode::Queue);
    follow_up.local_files.push(attachments::LocalAttachment {
        path: r"C:\private\assets".into(),
        directory: true,
    });
    snapshot.follow_ups.push(follow_up);

    let public = serde_json::to_value(snapshot).unwrap();
    assert_eq!(
        public["local_files"],
        serde_json::json!([{"name": "notes.md", "directory": false}])
    );
    assert_eq!(
        public["follow_ups"][0]["local_files"],
        serde_json::json!([{"name": "assets", "directory": true}])
    );
}

#[test]
fn repeated_steering_keeps_previous_replies_before_their_follow_up() {
    let mut snapshot = snapshot();
    snapshot.follow_ups = vec![
        follow_up("steer-1", SendMode::Steer),
        follow_up("steer-2", SendMode::Steer),
        follow_up("queue", SendMode::Queue),
    ];
    snapshot.draft = "Streaming continuation".into();
    let replies = snapshot.replies();
    assert_eq!(replies.len(), 4);
    assert_eq!(replies[0].after, None);
    assert_eq!(replies[0].text, "Original reply");
    assert_eq!(replies[1].after, Some("steer-1"));
    assert_eq!(replies[1].text, "Reply to steer-1");
    assert_eq!(replies[2].after, Some("steer-2"));
    assert_eq!(replies[2].text, "Reply to steer-2");
    assert_eq!(replies[3].after, Some("queue"));
    assert_eq!(replies[3].text, "Reply to queue\n\nStreaming continuation");
}

#[test]
fn native_text_preview_extends_the_current_reply_without_changing_committed_text() {
    let mut snapshot = snapshot();
    snapshot.output = "First paragraph".into();
    snapshot.text_preview = " continues…".into();
    assert_eq!(snapshot.replies()[0].text, "First paragraph continues…");
    assert_eq!(snapshot.output, "First paragraph");

    // A remote desktop gets the same provisional text from the wire snapshot.
    let wire = serde_json::to_value(&snapshot).unwrap();
    let restored: Snapshot = serde_json::from_value(wire).unwrap();
    assert_eq!(restored.replies()[0].text, "First paragraph continues…");

    snapshot.follow_ups.push(follow_up("queued", SendMode::Queue));
    let replies = snapshot.replies();
    assert_eq!(replies[0].text, "First paragraph");
    assert_eq!(replies[1].text, "Reply to queued continues…");
}

#[test]
fn tool_finishing_after_steering_updates_its_original_reply() {
    let mut info = snapshot();
    info.work.record(Step {
        id: "tool".into(),
        kind: StepKind::Tool,
        status: StepStatus::Running,
        after: None,
        text_offset: Some(3),
        text: "Read".into(),
        exit_code: None,
        operation: None,
    });
    info.follow_ups.push(follow_up("steer", SendMode::Steer));
    let mut state = State {
        info,
        composer_permission: None,
        images: HashMap::new(),
        next_image_index: 0,
        sent: 1,
        output_bytes: 0,
        approvals: VecDeque::new(),
        questions: VecDeque::new(),
        turn_started: Instant::now(),
        finished: None,
    };
    let mut step = state.info.work.steps[0].clone();
    step.status = StepStatus::Complete;
    step.after = Some("steer".into());
    step.text_offset = Some(20);
    state.work_for_step("tool").record(step);
    assert_eq!(state.info.work.steps[0].status, StepStatus::Complete);
    assert_eq!(state.info.work.steps[0].text_offset, Some(3));
    assert_eq!(state.info.work.steps[0].after, None);
    assert!(state.work().steps.is_empty());
    assert!(state.work_for_step("new-tool").steps.is_empty());
}

#[test]
fn revoking_client_cancels_queue_approvals_and_stops_runs_without_affecting_other_clients() {
    let service = Service::default();
    let (approval_tx, approval_rx) = mpsc::sync_channel(1);
    let mut run_a = test_run(PathBuf::from("/tmp"));
    run_a.origin_client_id = Some("phone-a".into());
    {
        let mut s = run_a.edit(false);
        s.info.run.id = "run-a".into();
        s.approvals.push_back(PendingApproval {
            display: Approval {
                id: "app-1".into(),
                title: "Run cmd".into(),
                details: "rm -rf".into(),
                options: vec![],
            },
            reply: PendingApprovalReply::Binary(approval_tx),
            task_index: None,
        });
        let mut q = follow_up("q-a", SendMode::Queue);
        q.delivery = Delivery::Pending;
        q.origin_client_id = Some("phone-a".into());
        s.info.follow_ups.push(q);
    }

    let mut run_b = test_run(PathBuf::from("/tmp"));
    run_b.origin_client_id = Some("phone-b".into());
    {
        let mut s = run_b.edit(false);
        s.info.run.id = "run-b".into();
        let mut q_from_a = follow_up("q-a-on-b", SendMode::Queue);
        q_from_a.delivery = Delivery::Pending;
        q_from_a.origin_client_id = Some("phone-a".into());
        let mut q_from_b = follow_up("q-b-on-b", SendMode::Queue);
        q_from_b.delivery = Delivery::Pending;
        q_from_b.origin_client_id = Some("phone-b".into());
        s.info.follow_ups.push(q_from_a);
        s.info.follow_ups.push(q_from_b);
    }

    let run_a = Arc::new(run_a);
    let run_b = Arc::new(run_b);
    {
        let mut runs = service.0.runs.lock().unwrap();
        runs.insert("run-a".into(), run_a.clone());
        runs.insert("run-b".into(), run_b.clone());
    }

    let report = service.revoke_client_work("phone-a");
    assert_eq!(report.cancelled_queued, 2);
    assert_eq!(report.cancelled_approvals, 1);
    assert_eq!(report.stopped_runs.len(), 1);
    assert_eq!(report.stopped_runs[0].run_id, "run-a");
    assert!(report.stopped_runs[0].stop_requested);
    assert!(run_a.cancel.load(Ordering::Acquire));
    assert_eq!(approval_rx.try_recv().unwrap(), false);

    // Client B's run and queued follow-up are completely untouched!
    assert!(!run_b.cancel.load(Ordering::Acquire));
    let snap_b = run_b.snapshot();
    assert_eq!(snap_b.follow_ups[0].delivery, Delivery::Unsent);
    assert_eq!(snap_b.follow_ups[1].delivery, Delivery::Pending);
}

fn helper_request(cwd: &Path, provider: Provider) -> TurnRequest {
    serde_json::from_value(serde_json::json!({
        "provider":provider, "cwd":cwd, "prompt":"host materials", "model":null,
        "reasoning_effort":null,"fast_mode":null,"permission_mode":null,
        "approval_policy":null,"collaboration_mode":null
    }))
    .unwrap()
}

#[test]
fn live_snapshot_serializes_conversation_and_provider_once() {
    let mut snapshot = snapshot();
    snapshot.run.conversation_id = "conv-1".into();
    snapshot.run.project_id = "proj-1".into();
    snapshot.run.provider = Provider::Antigravity;
    let wire = serde_json::to_string(&snapshot).unwrap();
    assert_eq!(wire.matches("\"provider\"").count(), 1);
    assert_eq!(wire.matches("\"conversation_id\"").count(), 1);
    let decoded: Snapshot = serde_json::from_str(&wire).unwrap();
    assert_eq!(decoded.run.provider, Provider::Antigravity);
    assert_eq!(decoded.run.conversation_id, "conv-1");
}

#[test]
fn reported_model_is_native_only_not_requested_or_old_history() {
    let mut snapshot = snapshot();
    snapshot.run.model = Some("configured-alias".into());
    let serialized = serde_json::to_value(&snapshot).unwrap();
    assert!(serialized.get("reported_model").is_none());
    assert!(serialized.get("model_source").is_none());
    snapshot.record_reported_model(
        "native-resolved-id".into(),
        "claude.assistant.message.model".into(),
    );
    assert_eq!(snapshot.run.model.as_deref(), Some("configured-alias"));
    assert_eq!(
        snapshot.reported_model.as_deref(),
        Some("native-resolved-id")
    );
    assert_eq!(
        snapshot.model_source.as_deref(),
        Some("claude.assistant.message.model")
    );
    let decoded: Snapshot = serde_json::from_value(serialized).unwrap();
    assert_eq!(decoded.reported_model, None);
    assert_eq!(decoded.model_source, None);
}

#[test]
fn serialized_materials_flag_is_not_a_remote_capability() {
    let mut request = helper_request(Path::new("/tmp"), Provider::Claude);
    let mut json = serde_json::to_value(&request).unwrap();
    json["materials_only"] = serde_json::json!(true);
    let decoded: TurnRequest = serde_json::from_value(json).unwrap();
    assert!(!decoded.materials_only);
    request.materials_only = true;
    assert!(
        serde_json::to_value(request)
            .unwrap()
            .get("materials_only")
            .is_none()
    );
}

#[test]
fn leases_block_active_queue_and_survive_member_completion_and_stop_request() {
    let directory = tempfile::tempdir().unwrap();
    let service = Service::default();
    let mut ordinary = test_run(directory.path().to_owned());
    ordinary.workspace = workspace::Workspace::resolve(directory.path(), &[]).unwrap();
    service
        .0
        .runs
        .lock()
        .unwrap()
        .insert("ordinary".into(), Arc::new(ordinary));
    assert!(
        service
            .acquire_helper_workspace(directory.path(), "helper")
            .is_err()
    );
    service.0.runs.lock().unwrap().remove("ordinary");
    service
        .acquire_helper_workspace(directory.path(), "helper")
        .unwrap();
    assert!(
        service
            .start(helper_request(directory.path(), Provider::Codex))
            .unwrap_err()
            .contains("leased")
    );
    let mut member = test_run(directory.path().to_owned());
    member.workspace = workspace::Workspace::resolve(directory.path(), &[]).unwrap();
    member.helper_lease_id = Some("helper".into());
    let member = Arc::new(member);
    service
        .0
        .runs
        .lock()
        .unwrap()
        .insert("member".into(), member.clone());
    member.stop();
    assert!(service.release_helper_workspace("helper").is_err());
    member.edit(false).finish(Err("stopped".into()), true);
    assert!(
        service
            .start(helper_request(directory.path(), Provider::Codex))
            .is_err()
    );
    service.release_helper_workspace("helper").unwrap();
}

#[test]
fn helper_run_cannot_use_ordinary_followups_or_persistent_approval_options() {
    let mut member = test_run(PathBuf::from("/tmp"));
    member.helper_lease_id = Some("helper".into());
    assert!(
        member
            .follow_up(FollowUpRequest {
                mode: SendMode::Queue,
                provider: None,
                client_message_id: None,
                prompt: "bypass".into(),
                options: None,
                routing_enabled: None,
                routing_mode: None,
                routing_group_id: None,
                images: vec![],
                conversation_reference_ids: Vec::new(),
            })
            .is_err()
    );
    let selected = Arc::new(Mutex::new(None));
    let captured = selected.clone();
    member.edit(false).approvals.push_back(PendingApproval {
        display: Approval {
            id: "approval".into(),
            title: "tool".into(),
            details: "".into(),
            options: vec![
                ApprovalOption {
                    id: "session".into(),
                    label: "persistent".into(),
                    kind: "allow_session".into(),
                },
                ApprovalOption {
                    id: "once".into(),
                    label: "once".into(),
                    kind: "allow_once".into(),
                },
            ],
        },
        reply: PendingApprovalReply::Options {
            request_id: Value::String("native".into()),
            reply: Box::new(move |choice| {
                *captured.lock().unwrap() = Some(choice.to_owned());
                Ok(())
            }),
        },
        task_index: None,
    });
    member.approve_option("approval", "session").unwrap();
    assert_eq!(selected.lock().unwrap().as_deref(), Some("session"));
}

#[cfg(any(unix, windows))]
fn wait_for_fixture_turn(run: &Arc<Run>, expect_approval: bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut approved = false;
    loop {
        let snapshot = run.snapshot();
        if let Some(approval) = snapshot.approval {
            assert!(expect_approval);
            assert!(!approved);
            if approval.options.is_empty() {
                run.approve(&approval.id, true).unwrap();
            } else {
                run.approve_option(&approval.id, "accept").unwrap();
            }
            approved = true;
        }
        if snapshot.status != Status::Running {
            assert_eq!(snapshot.status, Status::Complete, "{:?}", snapshot.error);
            assert_eq!(approved, expect_approval);
            return;
        }
        if Instant::now() >= deadline {
            run.stop();
            panic!("mock CLI did not complete: {:?}", snapshot.error);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(unix)]
#[test]
fn multi_engine_switch_queue_permissions_retry_dedup_and_restart_recovery() {
    with_mock_multi_engine(
        "service::tests::multi_engine_switch_queue_permissions_retry_dedup_and_restart_recovery",
        run_multi_engine_acceptance,
    );
}

#[cfg(unix)]
#[test]
fn orchestration_worker_persists_and_resumes_member_conversation() {
    with_mock_multi_engine(
        "service::tests::orchestration_worker_persists_and_resumes_member_conversation",
        check_worker_conversation_reuse,
    );
}

#[cfg(unix)]
fn with_mock_multi_engine(test: &str, check: fn(&Path)) {
    const PROBE: &str = "NAROLINK_MULTI_ENGINE_TEST_ROOT";
    if let Ok(root) = std::env::var(PROBE) {
        check(Path::new(&root));
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let native = root.join("native");
    std::fs::create_dir_all(root.join("source")).unwrap();
    std::fs::create_dir_all(root.join("state")).unwrap();
    std::fs::create_dir_all(&native).unwrap();
    for name in ["claude.mjs", "codex.mjs", "antigravity.mjs"] {
        let script = root.join(name);
        std::fs::write(&script, MULTI_ENGINE_TEST_CLI).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755));
        }
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture"])
        .env(PROBE, root)
        .env("HOME", root)
        .env("NAROLINK_STATE_DIR", root.join("state"))
        .env("CLAUDE_CONFIG_DIR", &native)
        .env("CODEX_HOME", &native)
        .env("ANTIGRAVITY_DATA_DIR", &native)
        .env("NAROLINK_CLAUDE_CLI", root.join("claude.mjs"))
        .env("NAROLINK_CODEX_CLI", root.join("codex.mjs"))
        .env("NAROLINK_AGY_CLI", root.join("antigravity.mjs"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(unix)]
fn check_worker_conversation_reuse(root: &Path) {
    use crate::engine::Role;
    use crate::orchestration::{Orchestrator, WorkerDispatch};
    use serde_json::json;

    let service = Service::default();
    service
        .save_routing_config(
            serde_json::from_value(json!({
                "active_group_id": "global",
                "groups": [{
                    "id": "global", "name": "Global route",
                    "classifier": {"provider": "codex", "model": "gpt-5.4-mini"},
                    "rules": [{"id": "worker", "kind": "intent", "label": "Review code",
                               "provider": "claude", "model": "claude-opus-4-6"}]
                }]
            }))
            .unwrap(),
        )
        .unwrap();
    let host = Orchestrator::open_at(
        service.clone(),
        "http://127.0.0.1:9/api/local/orchestration-tools".into(),
        &root.join("orchestration"),
    )
    .unwrap();
    service.set_orchestrator(host.downgrade());
    let team = host
        .save_team(
            serde_json::from_value(json!({
                "name": "Persistence test",
                "dispatch_mode": "auto_dispatch",
                "members": [
                    {"id": "lead", "name": "Lead", "is_manager": true, "provider": "codex"},
                    {"id": "worker", "name": "Worker", "is_manager": false, "provider": "codex",
                     "model": "gpt-5.4", "permission_mode": "request-approval"}
                ]
            }))
            .unwrap(),
        )
        .unwrap();
    let mut coordinator = serde_json::from_value(json!({
        "provider": "codex",
        "cwd": root.join("source"),
        "prompt": "Coordinate two tasks",
        "orchestration": {"enabled": true, "team_id": team.id}
    }))
    .unwrap();
    let token = host
        .prepare_coordinator(&mut coordinator, "test-coordinator", None)
        .unwrap()
        .unwrap();

    let dispatch = |title: &str, spec: &str| -> (String, WorkerDispatch) {
        let result = host
            .call_tool(
                &token,
                "naro_worker_start",
                json!({
                    "title": title,
                    "spec": spec,
                    "member_id": "worker",
                    "model": "ignored-model",
                }),
            )
            .unwrap();
        let run_id = result["run_id"].as_str().unwrap().to_owned();
        let dispatch = host
            .snapshot(&run_id)
            .unwrap()
            .unwrap()
            .dispatches
            .into_iter()
            .find(|d| Some(d.id.as_str()) == result["dispatch_id"].as_str())
            .unwrap();
        (run_id, dispatch)
    };
    let wait_for_dispatch = |run_id: &str, dispatch_id: &str| {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let snap = host.snapshot(run_id).unwrap().unwrap();
            let row = snap
                .dispatches
                .iter()
                .find(|d| d.id == dispatch_id)
                .unwrap();
            if row.status == "completed" {
                assert!(
                    !snap
                        .messages
                        .iter()
                        .any(|m| m.msg_type == "user_intervention")
                );
                break;
            }
            assert!(
                Instant::now() < deadline,
                "worker did not settle: {}",
                row.status
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    };

    let first_prompt = "Complete task A WAIT_APPROVAL";
    let (orch_id, first) = dispatch("Task A", first_prompt);
    let conv_id = first
        .worker_session_id
        .as_deref()
        .filter(|id| !id.is_empty())
        .unwrap();
    let run = service
        .run(first.worker_run_id.as_deref().unwrap())
        .unwrap();
    let active = service.active_run(conv_id).unwrap();
    assert_eq!(active.provider, Provider::Codex);
    assert_eq!(active.model.as_deref(), Some("gpt-5.4"));
    assert!(active.routing.is_none());
    assert!(service.running().is_empty());
    assert!(service.activity().running.is_empty());
    assert!(
        service
            .workspace_snapshot(false)
            .unwrap()
            .conversations
            .is_empty()
    );
    let nested_reference = serde_json::from_value(json!({
        "provider": "codex",
        "cwd": root.join("source"),
        "prompt": "Nested reference",
        "conversation_reference_ids": [conv_id]
    }))
    .unwrap();
    assert!(
        service
            .start_orchestration_worker(nested_reference, None)
            .unwrap_err()
            .contains("无法引用其他会话")
    );
    wait_for_fixture_turn(&run, true);
    wait_for_dispatch(&orch_id, &first.id);

    let first_history = service.transcript(conv_id, false).unwrap();
    assert_eq!(first_history.messages.len(), 2);
    assert_eq!(first_history.messages[0].role, Role::User);
    assert!(first_history.messages[0].text.ends_with(first_prompt));
    assert_eq!(first_history.messages[1].role, Role::Assistant);
    assert!(first_history.messages[1].text.ends_with(first_prompt));
    let first_record = service.conversation_record(conv_id).unwrap().unwrap();
    let native_id = &first_record.bindings[&Provider::Codex].session_id;

    let second_prompt = "Complete task B";
    let (second_orch_id, second) = dispatch("Task B", second_prompt);
    assert_eq!(second_orch_id, orch_id);
    assert_eq!(second.id, first.id);
    assert_ne!(second.task_id, first.task_id);
    assert_ne!(second.worker_run_id, first.worker_run_id);
    assert_eq!(second.worker_session_id.as_deref(), Some(conv_id));
    let run = service
        .run(second.worker_run_id.as_deref().unwrap())
        .unwrap();
    assert_eq!(run.snapshot().run.conversation_id, conv_id);
    wait_for_fixture_turn(&run, false);
    wait_for_dispatch(&orch_id, &second.id);
    let activity = service.activity();
    assert!(activity.finished.is_empty());
    assert!(activity.attention.is_empty());
    assert!(service.reference_candidates().unwrap().is_empty());

    let reopened_service = Service::default();
    let history = reopened_service.transcript(conv_id, false).unwrap();
    assert_eq!(history.messages.len(), 4);
    for (pair, prompt) in history
        .messages
        .chunks_exact(2)
        .zip([first_prompt, second_prompt])
    {
        assert_eq!(pair[0].role, Role::User);
        assert!(pair[0].text.ends_with(prompt));
        assert_eq!(pair[1].role, Role::Assistant);
        assert!(pair[1].text.ends_with(prompt));
    }
    let record = reopened_service
        .conversation_record(conv_id)
        .unwrap()
        .unwrap();
    assert_eq!(record.latest_turn_seq, 2);
    assert_eq!(
        record.conversation.routing_mode,
        crate::routing::SessionRoutingMode::Off
    );
    assert_eq!(&record.bindings[&Provider::Codex].session_id, native_id);
    let log = std::fs::read_to_string(root.join("native/multi.jsonl")).unwrap();
    assert!(
        log.lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .any(|row| {
                row["frame"]["method"] == "thread/resume"
                    && row["frame"]["params"]["threadId"].as_str() == Some(native_id.as_str())
            })
    );

    let (_, third) = dispatch("Task C", "Complete task C WAIT_APPROVAL");
    let live = service.run(third.worker_run_id.as_deref().unwrap()).unwrap();
    let direct_prompt = "User intervention";
    let request = serde_json::from_value(json!({
        "mode": "queue",
        "prompt": direct_prompt,
        "provider": "claude",
        "routing_enabled": true
    })).unwrap();
    service.follow_up_for_client(&live, request, None).unwrap();
    wait_for_fixture_turn(&live, true);
    let history = service.transcript(conv_id, false).unwrap();
    assert_eq!(history.messages.len(), 8);
    assert_eq!(history.messages[6].text, direct_prompt);
    assert_eq!(history.messages[7].provider, Some(Provider::Codex));
    assert_eq!(history.messages[7].model.as_deref(), Some("gpt-5.4"));
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let snapshot = host.snapshot(&orch_id).unwrap().unwrap();
        let intervention: Vec<_> = snapshot
            .messages
            .iter()
            .filter(|message| message.msg_type == "user_intervention")
            .collect();
        if let Some(message) = intervention.first() {
            assert_eq!(intervention.len(), 1);
            assert!(message.body.contains(direct_prompt));
            break;
        }
        assert!(
            Instant::now() < deadline,
            "direct member message did not reach the coordinator"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(unix)]
const MULTI_ENGINE_TEST_CLI: &str = r#"#!/usr/bin/env node
import {createInterface} from 'node:readline';
import {appendFileSync, mkdirSync, readFileSync} from 'node:fs';
import {randomUUID} from 'node:crypto';
const args = process.argv.slice(2);
const provider = args.includes('app-server') ? 'codex' : args.includes('acp') ? 'antigravity' : 'claude';
const log = value => appendFileSync(process.env.CODEX_HOME + '/multi.jsonl', JSON.stringify({provider,...value}) + '\n');
const send = value => process.stdout.write(JSON.stringify(value) + '\n');
const rpc = (frame, result) => send({id:frame.id,result});
const notify = (method, params) => send({method,params});
const arg = name => {
  const i = args.indexOf(name);
  return i >= 0 ? args[i + 1] : null;
};
log({args, cwd: process.cwd()});
if (args.includes('--version')) {
  console.log(provider === 'codex' ? 'codex-cli 0.169.0 (MOCK)' : '2.1.325 (MOCK)');
  process.exit(0);
}
if (args.includes('agents')) { console.log('[]'); process.exit(0); }
let sid = arg('--resume') || (provider === 'codex' ? 'codex-' + randomUUID() : provider === 'antigravity' ? 'agy-' + randomUUID() : randomUUID());
const historyFile = id => process.env.CODEX_HOME + '/' + id + '-history.jsonl';
const history = id => {
  try { return readFileSync(historyFile(id), 'utf8').trim().split('\n').map(line => JSON.parse(line)); }
  catch (error) { if (error.code === 'ENOENT') return []; throw error; }
};
const saveTurn = (id, entry) => appendFileSync(historyFile(id), JSON.stringify(entry) + '\n');
const textContent = text => ({type:'text',text});
const finishClaude = (prompt) => {
  const projDir = process.env.CLAUDE_CONFIG_DIR + '/projects/test';
  mkdirSync(projDir, {recursive: true});
  appendFileSync(projDir + '/' + sid + '.jsonl', JSON.stringify({
    uuid: randomUUID(), type: 'user', cwd: process.cwd(),
    message: {role: 'user', content: prompt}
  }) + '\n' + JSON.stringify({
    uuid: randomUUID(), type: 'assistant', cwd: process.cwd(),
    message: {role: 'assistant', model: arg('--model') || 'claude-sonnet-4-6', content: [{type: 'text', text: 'claude reply'}]}
  }) + '\n');
  send({type:'result',subtype:'success',result:'claude reply: ' + prompt.slice(-40),session_id:sid});
};
const finishCodex = (prompt) => {
  notify('item/completed',{threadId:sid,item:{id:'cmd-1',type:'commandExecution',command:'cargo test',status:'completed',exitCode:0}});
  notify('item/completed',{threadId:sid,item:{id:'diff-1',type:'fileChange',changes:[{path:'src/lib.rs',diff:'@@ -1 +1 @@\n-a\n+b\n'}]}});
  notify('item/completed',{threadId:sid,item:{id:'answer',type:'agentMessage',text:'codex reply: ' + prompt.slice(-40)}});
  saveTurn(sid, {id:randomUUID(),items:[
    {type:'userMessage',id:randomUUID(),content:[textContent(prompt)]},
    {type:'agentMessage',id:randomUUID(),text:'codex reply: ' + prompt.slice(-40)},
  ]});
  notify('turn/completed',{threadId:sid,turn:{id:'turn-1',status:'completed'}});
};
let pendingPrompt = '';
const configOptions = [
  {id:'model',category:'model',currentValue:'agy-pro',options:[{value:'agy-pro',name:'Agy Pro'}]},
  {id:'mode',category:'mode',currentValue:'default',options:[{value:'default',name:'Default'},{value:'accept-edits',name:'Accept edits'}]},
];
for await (const line of createInterface({input:process.stdin})) {
  const frame = JSON.parse(line), p = frame.params || {};
  log({frame});
  if (provider === 'claude') {
    if (frame.type === 'control_request') send({type:'control_response',response:{subtype:'success',request_id:frame.request_id,response:{}}});
    if (frame.type === 'user') {
      const text = frame.message.content.find(c => c.type === 'text')?.text || '';
      if (text.endsWith('NARO_TEST_REVIEW_EARLY_FAIL')) {
        process.stdout.write('', () => process.exit(17));
        continue;
      }
      send({type:'system',subtype:'init',session_id:sid,model:arg('--model') || 'claude-sonnet-4-6',tools:[],permissionMode:arg('--permission-mode')});
      if (text.endsWith('NARO_TEST_REVIEW_STOP') || text.endsWith('NARO_TEST_REVIEW_FAIL')) {
        const content = [{type:'tool_use',id:'review-skill',name:'Skill',input:{skill:'code-review'}}];
        if (text.endsWith('NARO_TEST_REVIEW_FAIL')) content.unshift({type:'text',text:'Review started, not completed.'});
        send({type:'assistant',message:{role:'assistant',model:arg('--model') || 'claude-sonnet-4-6',content}});
        if (text.endsWith('NARO_TEST_REVIEW_FAIL')) process.stdout.write('', () => process.exit(17));
        continue;
      }
      finishClaude(text);
    }
    continue;
  }
  if (!frame.method && frame.id === 'multi-approval') { finishCodex(pendingPrompt); continue; }
  switch (frame.method) {
    case 'initialize': rpc(frame,{protocolVersion:1}); break;
    case 'config/read': rpc(frame,{config:{}}); break;
    case 'project/list': rpc(frame,{data:[]}); break;
    case 'thread/list': rpc(frame,{data:[]}); break;
    case 'thread/search': {
      const hit = id => ({thread:{id,name:'Native Codex title'},snippet:'matching text'});
      rpc(frame,{data:[hit(p.searchTerm),hit(p.searchTerm),hit('unbound-codex')],nextCursor:'next'});
      break;
    }
    case 'thread/items/list': {
      if (p.threadId === 'codex-no-history') {
        send({id:frame.id,error:{code:-32000,message:'history unavailable'}});
        break;
      }
      const turns = history(p.threadId);
      rpc(frame,{data:turns.reverse().flatMap(turn =>
        turn.items.reverse().map(item => ({turnId:turn.id,item}))
      )});
      break;
    }
    case 'thread/read':
      send({id:frame.id,error:{code:-32000,message:'history unavailable'}});
      break;
    case 'session/list': rpc(frame,{sessions:[]}); break;
    case 'thread/start':
      sid = 'codex-' + randomUUID();
      rpc(frame,{thread:{id:sid,model:p.model || 'gpt-5.4'},model:p.model || 'gpt-5.4',approvalPolicy:p.approvalPolicy,sandbox:{type:'workspaceWrite'}});
      break;
    case 'thread/resume':
      sid = p.threadId;
      rpc(frame,{thread:{id:sid,model:p.model || 'gpt-5.4'},model:p.model || 'gpt-5.4',approvalPolicy:p.approvalPolicy,sandbox:{type:'workspaceWrite'}});
      break;
    case 'turn/start':
      pendingPrompt = (p.input || []).map(x => x.text || '').join('\n');
      rpc(frame,{turn:{id:'turn-1'}});
      if (pendingPrompt.includes('WAIT_APPROVAL')) {
        send({id:'multi-approval',method:'item/commandExecution/requestApproval',params:{threadId:sid,
          turnId:'turn-1',command:'echo verify',availableDecisions:['accept','decline']}});
      } else {
        finishCodex(pendingPrompt);
      }
      break;
    case 'session/new':
      sid = 'agy-' + randomUUID();
      rpc(frame,{sessionId:sid,configOptions});
      break;
    case 'session/resume':
      sid = p.sessionId;
      rpc(frame,{sessionId:sid,configOptions});
      break;
    case 'session/load':
      for (const turn of history(p.sessionId)) {
        notify('session/update',{sessionId:p.sessionId,update:{sessionUpdate:'user_message_chunk',content:textContent(turn.prompt)}});
        notify('session/update',{sessionId:p.sessionId,update:{sessionUpdate:'agent_message_chunk',content:textContent(turn.reply)}});
      }
      rpc(frame,{configOptions});
      break;
    case 'session/set_config_option':
      configOptions.find(x => x.id === p.configId).currentValue = p.value;
      rpc(frame,{configOptions});
      break;
    case 'session/prompt': {
      const text = (p.prompt || []).map(x => x.text || '').join('\n');
      const reply = 'agy reply: ' + text.slice(-40);
      saveTurn(sid, {prompt:text,reply});
      notify('session/update',{sessionId:sid,update:{sessionUpdate:'agent_message_chunk',content:textContent(reply)}});
      rpc(frame,{stopReason:'end_turn'});
      break;
    }
    default: if (frame.id !== undefined) rpc(frame,{});
  }
}
"#;

#[cfg(unix)]
fn run_multi_engine_acceptance(root: &Path) {
    let cwd = root.join("source");
    let log_path = root.join("native/multi.jsonl");
    let read_log = || -> Vec<Value> {
        std::fs::read_to_string(&log_path)
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    };
    let service = Service::default();

    // Configure distinct default permissions per engine to prove each engine uses its own.
    service
        .save_permission_mode(
            Provider::Codex,
            &PermissionTarget {
                conversation_id: None,
                run_id: None,
            },
            Some("request-approval"),
        )
        .unwrap();
    service
        .save_permission_mode(
            Provider::Claude,
            &PermissionTarget {
                conversation_id: None,
                run_id: None,
            },
            Some("acceptEdits"),
        )
        .unwrap();
    service
        .save_permission_mode(
            Provider::Antigravity,
            &PermissionTarget {
                conversation_id: None,
                run_id: None,
            },
            Some("accept-edits"),
        )
        .unwrap();

    // Seed an existing Codex native session and import it into Naro via CliImportCandidate.
    let codex_sid = "codex-existing-1".to_owned();
    let seed_codex_history = |sid: &str| {
        let prior_turn = serde_json::json!({
            "id": "turn-initial",
            "items": [
                {"id":"initial-user","type":"userMessage","content":[
                    {"type":"text","text":"Fix token refresh bug and keep backward compat"}
                ]},
                {"id":"cmd-initial","type":"commandExecution","command":"cargo test auth","status":"completed","exitCode":0},
                {"id":"diff-initial","type":"fileChange","status":"completed","changes":[
                    {"path":"src/auth.rs","diff":"@@ -1 +1 @@\n-a\n+b\n"}
                ]},
                {"id":"initial-reply","type":"agentMessage","text":"Updated src/auth.rs. Add edge-case tests next."}
            ]
        });
        std::fs::write(
            root.join("native").join(format!("{sid}-history.jsonl")),
            format!("{prior_turn}\n"),
        )
        .unwrap();
    };
    seed_codex_history(&codex_sid);
    let make_codex_candidate = |sid: &str| CliImportCandidate {
        provider: Provider::Codex,
        native_session_id: sid.to_owned(),
        title: "Refactor auth middleware".into(),
        named: true,
        cwd: cwd.clone(),
        model: Some("gpt-5.4".into()),
        preview: Some("Fix token refresh bug".into()),
        worktree: None,
        updated_at: 1_700_000_000,
        already_imported: false,
        imported_conversation_id: None,
        rollout: None,
        native_project_id: None,
    };
    let imported_conv = service
        .import_cli_session(&make_codex_candidate(&codex_sid))
        .unwrap();
    let conv_id = imported_conv.id.clone();
    // Importing the same native session again deduplicates and returns the same Naro conversation.
    let imported_again = service
        .import_cli_session(&make_codex_candidate(&codex_sid))
        .unwrap();
    assert_eq!(imported_again.id, conv_id);

    // 1. Switch imported Naro conversation -> Claude Code (first switch).
    let claude_msg_id = uuid::Uuid::new_v4();
    let req_claude: TurnRequest = serde_json::from_value(serde_json::json!({
        "provider": "claude",
        "conversation_id": conv_id,
        "client_message_id": claude_msg_id,
        "cwd": cwd,
        "model": "claude-sonnet-4-6",
        "prompt": "Now add edge-case tests",
        "images": []
    }))
    .unwrap();

    let summary_claude = service.start(req_claude.clone()).unwrap();
    assert_eq!(summary_claude.provider, Provider::Claude);
    assert_eq!(summary_claude.conversation_id, conv_id);
    let run_claude = service.run(&summary_claude.id).unwrap();
    wait_for_fixture_turn(&run_claude, false);

    // Retry deduplication: submitting same client_message_id again must NOT spawn a second turn.
    let dedup = service.start(req_claude).unwrap();
    assert_eq!(dedup.id, summary_claude.id);

    let log = read_log();
    let claude_user_frame = log
        .iter()
        .find(|row| row["provider"] == "claude" && row["frame"]["type"] == "user")
        .expect("claude user frame");
    let claude_sent_text = claude_user_frame["frame"]["message"]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert!(claude_sent_text.contains("[Naro 跨引擎会话交接]"));
    assert!(claude_sent_text.contains("任务目标"));
    assert!(claude_sent_text.contains("用户约束"));
    assert!(claude_sent_text.contains("src/auth.rs"));
    assert!(claude_sent_text.contains("cargo test auth"));
    assert!(claude_sent_text.contains("Add edge-case tests"));
    assert!(claude_sent_text.ends_with("Now add edge-case tests"));
    // Verify Claude used Claude's OWN permission mode ("acceptEdits"), not Codex's!
    let claude_args = log
        .iter()
        .find(|row| row["provider"] == "claude" && row["args"].is_array())
        .unwrap()["args"]
        .as_array()
        .unwrap();
    let perm_pos = claude_args
        .iter()
        .position(|v| v == "--permission-mode")
        .unwrap();
    assert_eq!(claude_args[perm_pos + 1], "acceptEdits");

    // Verify Naro conversation metadata & internal bindings.
    let conv_record = service.conversation_record(&conv_id).unwrap().unwrap();
    assert_eq!(conv_record.conversation.last_provider, Provider::Claude);
    assert_eq!(conv_record.conversation.project_id, imported_conv.project_id);
    let claude_native_sid = conv_record
        .bindings
        .get(&Provider::Claude)
        .unwrap()
        .session_id
        .clone();

    // 2. Switch back to Codex (WAIT_APPROVAL) and while running queue Antigravity + Claude Code!
    let log_before_codex = read_log().len();
    let req_codex: TurnRequest = serde_json::from_value(serde_json::json!({
        "provider": "codex",
        "conversation_id": conv_id,
        "client_message_id": uuid::Uuid::new_v4(),
        "cwd": cwd,
        "model": "gpt-5.4",
        "prompt": "WAIT_APPROVAL run final check",
        "images": []
    }))
    .unwrap();
    let summary_codex = service.start(req_codex).unwrap();
    let run_codex = service.run(&summary_codex.id).unwrap();
    // Wait until Codex pauses on approval.
    let deadline = Instant::now() + Duration::from_secs(15);
    let approval_id = loop {
        let snap = run_codex.snapshot();
        if let Some(approval) = snap.approval {
            break approval.id;
        }
        assert!(Instant::now() < deadline, "timed out waiting for codex approval");
        std::thread::sleep(Duration::from_millis(10));
    };

    // Queue Antigravity message while Codex is waiting on approval (even with mode=Steer, host forces Queue!).
    let agy_cmid = uuid::Uuid::new_v4();
    run_codex
        .follow_up(FollowUpRequest {
            mode: SendMode::Steer,
            provider: Some(Provider::Antigravity),
            client_message_id: Some(agy_cmid),
            prompt: "Review with Antigravity".into(),
            options: Some(ModelOptions {
                model: Some("agy-pro".into()),
                reasoning_effort: None,
                fast_mode: None,
                permission_mode: None,
                approval_policy: None,
                collaboration_mode: None,
            }),
            routing_enabled: None,
            routing_mode: None,
            routing_group_id: None,
            images: vec![],
            conversation_reference_ids: Vec::new(),
        })
        .unwrap();
    // Duplicate follow-up with same client_message_id must deduplicate!
    run_codex
        .follow_up(FollowUpRequest {
            mode: SendMode::Queue,
            provider: Some(Provider::Antigravity),
            client_message_id: Some(agy_cmid),
            prompt: "Review with Antigravity".into(),
            options: None,
            routing_enabled: None,
            routing_mode: None,
            routing_group_id: None,
            images: vec![],
            conversation_reference_ids: Vec::new(),
        })
        .unwrap();
    // Queue another Claude Code turn right after Antigravity!
    run_codex
        .follow_up(FollowUpRequest {
            mode: SendMode::Queue,
            provider: Some(Provider::Claude),
            client_message_id: Some(uuid::Uuid::new_v4()),
            prompt: "Polish docs with Claude".into(),
            options: Some(ModelOptions {
                model: Some("claude-sonnet-4-6".into()),
                reasoning_effort: None,
                fast_mode: None,
                permission_mode: None,
                approval_policy: None,
                collaboration_mode: None,
            }),
            routing_enabled: None,
            routing_mode: None,
            routing_group_id: None,
            images: vec![],
            conversation_reference_ids: Vec::new(),
        })
        .unwrap();
    let snap_queued = run_codex.snapshot();
    assert_eq!(snap_queued.follow_ups.len(), 2, "duplicate follow-up must be deduplicated");
    assert_eq!(snap_queued.follow_ups[0].mode, SendMode::Queue);
    assert_eq!(snap_queued.follow_ups[0].provider, Some(Provider::Antigravity));
    assert_eq!(snap_queued.follow_ups[1].provider, Some(Provider::Claude));
    // Steering a cross-engine queued message must be rejected.
    assert!(run_codex.steer_queued(&snap_queued.follow_ups[0].id).is_err());

    // Approve Codex turn -> Codex finishes, then Antigravity runs, then Claude resumes!
    run_codex.approve_option(&approval_id, "accept").unwrap();
    wait_for_fixture_turn(&run_codex, false);

    let log_after = &read_log()[log_before_codex..];
    // Codex resumed its ORIGINAL native thread (thread/resume with codex_sid) and received delta sync!
    assert!(log_after.iter().any(|row| {
        row["provider"] == "codex"
            && row["frame"]["method"] == "thread/resume"
            && row["frame"]["params"]["threadId"] == codex_sid
    }));
    let codex_turn_text = log_after
        .iter()
        .find(|row| row["provider"] == "codex" && row["frame"]["method"] == "turn/start")
        .unwrap()["frame"]["params"]["input"][0]["text"]
        .as_str()
        .unwrap();
    assert!(codex_turn_text.contains("[Naro 跨引擎进展同步]"));
    assert!(codex_turn_text.contains("Claude Code"));

    // Antigravity created a new native session with handoff and its own mode ("accept-edits")!
    assert!(log_after.iter().any(|row| {
        row["provider"] == "antigravity" && row["frame"]["method"] == "session/new"
    }));
    assert!(log_after.iter().any(|row| {
        row["provider"] == "antigravity"
            && row["frame"]["method"] == "session/set_config_option"
            && row["frame"]["params"]["value"] == "accept-edits"
    }));

    // Claude resumed its ORIGINAL native session (--resume claude_native_sid) with delta sync!
    let claude_resume_args = log_after
        .iter()
        .find(|row| row["provider"] == "claude" && row["args"].is_array())
        .unwrap()["args"]
        .as_array()
        .unwrap();
    let resume_pos = claude_resume_args
        .iter()
        .position(|v| v == "--resume")
        .expect("claude should resume existing native session");
    assert_eq!(claude_resume_args[resume_pos + 1], claude_native_sid);
    let claude_delta_text = log_after
        .iter()
        .find(|row| row["provider"] == "claude" && row["frame"]["type"] == "user")
        .unwrap()["frame"]["message"]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert!(claude_delta_text.contains("[Naro 跨引擎进展同步]"));

    // 3. Restart recovery: drop Service and create a brand-new Service pointing at same state dir!
    drop(service);
    let restarted = Service::default();
    let restored_record = restarted.conversation_record(&conv_id).unwrap().unwrap();
    assert_eq!(restored_record.bindings.len(), 3);
    let candidates = restarted.reference_candidates().unwrap();
    let reference = candidates
        .iter()
        .find(|candidate| candidate.reference.id == conv_id)
        .unwrap();
    let listed = restarted
        .conversations(None, true)
        .unwrap()
        .into_iter()
        .find(|row| row.id == conv_id)
        .unwrap();
    assert_eq!(reference.provider, listed.last_provider);
    assert_eq!(reference.linked_providers, listed.linked_providers);
    assert_eq!(reference.linked_providers.len(), 3);
    assert_eq!(
        restored_record
            .bindings
            .get(&Provider::Claude)
            .map(|b| b.session_id.as_str()),
        Some(claude_native_sid.as_str())
    );
    let agy_native_sid = restored_record
        .bindings
        .get(&Provider::Antigravity)
        .unwrap()
        .session_id
        .clone();
    let transcript = restarted.transcript(&conv_id, true).unwrap();
    let cached = restarted.cached_transcript(&conv_id).unwrap();
    assert_eq!(cached.revision, transcript.revision);
    assert_eq!(cached.messages.len(), transcript.messages.len());
    let assistant_providers: Vec<Option<Provider>> = transcript
        .messages
        .iter()
        .filter(|m| m.role == Role::Assistant)
        .map(|m| m.provider)
        .collect();
    assert_eq!(
        assistant_providers,
        vec![
            Some(Provider::Codex),
            Some(Provider::Claude),
            Some(Provider::Codex),
            Some(Provider::Antigravity),
            Some(Provider::Claude),
        ]
    );
    // Clean user prompts (no internal handoff preamble leaked into history)!
    assert!(
        transcript
            .messages
            .iter()
            .filter(|m| m.role == Role::User)
            .all(|m| !m.text.contains("[Naro 跨引擎"))
    );

    // Unified cross-engine full-text search finds turns across Codex / Claude / Antigravity!
    let search_hits = restarted
        .search_conversations("Polish docs with Claude", ConversationSearchScope::Active, 20)
        .unwrap();
    assert_eq!(search_hits.hits.len(), 1);
    assert_eq!(search_hits.hits[0].conversation.id, conv_id);
    let occ = restarted
        .conversation_occurrences(&conv_id, "Polish docs with Claude")
        .unwrap();
    assert!(!occ.occurrences.is_empty());

    // Continuing on Antigravity after restart resumes the persisted agy_native_sid!
    let log_before_restart_agy = read_log().len();
    let req_agy_resume: TurnRequest = serde_json::from_value(serde_json::json!({
        "provider": "antigravity",
        "conversation_id": conv_id,
        "client_message_id": uuid::Uuid::new_v4(),
        "cwd": cwd,
        "model": "agy-pro",
        "prompt": "Continue after restart",
        "images": []
    }))
    .unwrap();
    let summary_agy = restarted.start(req_agy_resume).unwrap();
    let run_agy = restarted.run(&summary_agy.id).unwrap();
    wait_for_fixture_turn(&run_agy, false);
    let updated = restarted.transcript(&conv_id, false).unwrap();
    assert_ne!(updated.revision, cached.revision);
    assert_eq!(updated.messages.len(), cached.messages.len() + 2);
    let log_restart = &read_log()[log_before_restart_agy..];
    assert!(log_restart.iter().any(|row| {
        row["provider"] == "antigravity"
            && row["frame"]["method"] == "session/resume"
            && row["frame"]["params"]["sessionId"] == agy_native_sid
    }));

    // 4. Worktree continuity: imported Claude Code worktree session -> switch to Codex runs in same worktree cwd & preserves worktree after restart.
    let wt_cwd = root.join("worktrees/feat-auth");
    std::fs::create_dir_all(&wt_cwd).unwrap();
    let claude_wt_sid = uuid::Uuid::new_v4().to_string();
    let project_dir = root.join("native/projects/test");
    std::fs::create_dir_all(&project_dir).unwrap();
    let wt_history = [
        serde_json::json!({
            "uuid": "worktree-user", "type": "user", "cwd": wt_cwd,
            "message": {"role": "user", "content": "Work inside feat-auth worktree"}
        }),
        serde_json::json!({
            "uuid": "worktree-reply", "parentUuid": "worktree-user", "type": "assistant",
            "cwd": wt_cwd, "message": {"role": "assistant", "model": "claude-sonnet-4-6",
            "content": [{"type":"text","text":"Updated worktree files."}]}
        }),
    ];
    std::fs::write(
        project_dir.join(format!("{claude_wt_sid}.jsonl")),
        format!("{}\n{}\n", wt_history[0], wt_history[1]),
    )
    .unwrap();
    let wt_conv = restarted
        .import_cli_session(&CliImportCandidate {
            provider: Provider::Claude,
            native_session_id: claude_wt_sid.clone(),
            title: "Worktree refactor".into(),
            named: true,
            cwd: wt_cwd.clone(),
            model: Some("claude-sonnet-4-6".into()),
            preview: Some("Initial worktree change".into()),
            worktree: Some("feat-auth".into()),
            updated_at: 1_700_000_100,
            already_imported: false,
            imported_conversation_id: None,
            rollout: None,
            native_project_id: None,
        })
        .unwrap();
    let log_before_wt = read_log().len();
    let req_wt_codex: TurnRequest = serde_json::from_value(serde_json::json!({
        "provider": "codex",
        "conversation_id": wt_conv.id,
        "client_message_id": uuid::Uuid::new_v4(),
        "cwd": wt_cwd,
        "model": "gpt-5.4",
        "prompt": "Continue in same worktree with Codex",
        "images": []
    }))
    .unwrap();
    let sum_wt = restarted.start(req_wt_codex).unwrap();
    let run_wt = restarted.run(&sum_wt.id).unwrap();
    wait_for_fixture_turn(&run_wt, false);
    let log_wt = &read_log()[log_before_wt..];
    let wt_canon = std::fs::canonicalize(&wt_cwd).unwrap();
    assert!(log_wt.iter().any(|row| {
        row["provider"] == "codex"
            && row["cwd"]
                .as_str()
                .and_then(|p| std::fs::canonicalize(p).ok())
                .is_some_and(|p| p == wt_canon)
    }));
    let restarted2 = Service::default();
    let restored_wt = restarted2.conversation(&wt_conv.id).unwrap().unwrap();
    assert_eq!(restored_wt.worktree.as_deref(), Some("feat-auth"));
    assert_eq!(restored_wt.cwd, wt_cwd);
    assert_eq!(restored_wt.title, "Worktree refactor");

    // 5. Antigravity start + engine unavailable failure -> retry with same client_message_id & preserved image!
    let agy_start_req: TurnRequest = serde_json::from_value(serde_json::json!({
        "provider": "antigravity",
        "client_message_id": uuid::Uuid::new_v4(),
        "cwd": cwd,
        "model": "agy-pro",
        "prompt": "Start from Antigravity",
        "images": []
    }))
    .unwrap();
    let sum_agy0 = restarted2.start(agy_start_req).unwrap();
    let run_agy0 = restarted2.run(&sum_agy0.id).unwrap();
    wait_for_fixture_turn(&run_agy0, false);
    let agy_conv_id = sum_agy0.conversation_id.clone();

    // Temporarily move claude.mjs away so Claude Code is unavailable.
    let claude_bin = root.join("claude.mjs");
    let claude_backup = root.join("claude.mjs.disabled");
    std::fs::rename(&claude_bin, &claude_backup).unwrap();

    let png_bytes = vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
        0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
        0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78,
        0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00,
        0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    let image =
        crate::engine::attachments::ImageAttachment::from_bytes("diagram.png", &png_bytes).unwrap();
    let retry_cmid = uuid::Uuid::new_v4();
    let req_fail_then_retry: TurnRequest = serde_json::from_value(serde_json::json!({
        "provider": "claude",
        "conversation_id": agy_conv_id,
        "client_message_id": retry_cmid,
        "cwd": cwd,
        "model": "claude-sonnet-4-6",
        "prompt": "Inspect this screenshot",
        "images": []
    }))
    .unwrap();
    let unavailable_err = restarted2
        .start_with_images(req_fail_then_retry.clone(), vec![image.clone()])
        .unwrap_err();
    assert!(
        unavailable_err.contains("Claude Code") || unavailable_err.contains("claude"),
        "expected unavailable engine error, got: {unavailable_err}"
    );

    // Restore claude.mjs and retry with the SAME client_message_id & image!
    std::fs::rename(&claude_backup, &claude_bin).unwrap();
    let sum_retry = restarted2
        .start_with_images(req_fail_then_retry.clone(), vec![image.clone()])
        .unwrap();
    let run_retry = restarted2.run(&sum_retry.id).unwrap();
    wait_for_fixture_turn(&run_retry, false);

    // Duplicate retry after success must deduplicate cleanly.
    let dedup_retry = restarted2
        .start_with_images(req_fail_then_retry, vec![image])
        .unwrap();
    assert_eq!(dedup_retry.id, sum_retry.id);

    // Unified transcript includes the stored image on the retried Claude turn!
    let agy_transcript = restarted2.transcript(&agy_conv_id, true).unwrap();
    assert!(
        agy_transcript
            .messages
            .iter()
            .any(|m| m.role == Role::User && m.text.contains("Inspect this screenshot") && !m.attachments.is_empty()),
        "retried turn should preserve attached image in unified transcript"
    );

    // 6. Interrupted reviews must remain durable before a later successful message,
    // including tool-only replies, early CLI EOF, and a queued engine switch.
    for (index, marker, expected_status, stored_status, queued) in [
        (0, "NARO_TEST_REVIEW_STOP", Status::Stopped, "stopped", false),
        (1, "NARO_TEST_REVIEW_FAIL", Status::Failed, "failed", false),
        (2, "NARO_TEST_REVIEW_EARLY_FAIL", Status::Failed, "failed", false),
        (3, "NARO_TEST_REVIEW_STOP", Status::Stopped, "stopped", true),
    ] {
        let sid = format!("codex-interrupted-review-{index}");
        seed_codex_history(&sid);
        let review_conv = restarted2
            .import_cli_session(&make_codex_candidate(&sid))
            .unwrap();
        let review = format!("你来审查一下这一轮的代码 {marker}");
        let review_id = uuid::Uuid::new_v4();
        let request: TurnRequest = serde_json::from_value(serde_json::json!({
            "provider": if queued { "codex" } else { "claude" },
            "conversation_id": review_conv.id,
            "client_message_id": if queued { uuid::Uuid::new_v4() } else { review_id },
            "cwd": cwd,
            "permission_mode": if queued { "request-approval" } else { "acceptEdits" },
            "prompt": if queued { "WAIT_APPROVAL before queued review" } else { &review },
        }))
        .unwrap();
        let summary = restarted2.start(request).unwrap();
        let run = restarted2.run(&summary.id).unwrap();
        if queued {
            run.follow_up(FollowUpRequest {
                mode: SendMode::Queue,
                provider: Some(Provider::Claude),
                client_message_id: Some(review_id),
                prompt: review.clone(),
                options: None,
                routing_enabled: None,
                routing_mode: None,
                routing_group_id: None,
                images: Vec::new(),
                conversation_reference_ids: Vec::new(),
            })
            .unwrap();
        }
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let snapshot = run.snapshot();
            if let Some(approval) = snapshot.approval {
                assert!(queued);
                run.approve_option(&approval.id, "accept").unwrap();
            }
            if expected_status == Status::Stopped
                && snapshot
                    .work
                    .steps
                    .iter()
                    .chain(snapshot.follow_ups.iter().flat_map(|entry| &entry.work.steps))
                    .any(|step| step.id == "review-skill")
            {
                run.stop();
            }
            if snapshot.status != Status::Running {
                assert_eq!(snapshot.status, expected_status, "{:?}", snapshot.error);
                break;
            }
            if Instant::now() >= deadline {
                run.stop();
                panic!("interrupted review fixture timed out: {marker}");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let reopened = Service::default();
        let linked = reopened
            .conversation_record(&review_conv.id)
            .unwrap()
            .unwrap();
        let review_native = linked
            .bindings
            .get(&Provider::Claude)
            .map(|binding| binding.session_id.clone());
        let transcript = reopened.transcript(&review_conv.id, true).unwrap();
        assert!(
            transcript
                .messages
                .iter()
                .any(|message| message.role == Role::User && message.text == review),
            "{marker}: interrupted user prompt vanished"
        );
        if marker != "NARO_TEST_REVIEW_EARLY_FAIL" {
            assert!(
                transcript.messages.iter().any(|message| {
                    message.work.steps.iter().any(|step| {
                        step.id == "review-skill"
                            && step.status == engine::work::StepStatus::Interrupted
                    })
                }),
                "{marker}: partial tool work vanished"
            );
        }
        let (status, error): (String, Option<String>) = {
            let db = reopened.db().unwrap();
            db.as_ref()
                .unwrap()
                .query_row(
                    "SELECT status, error FROM conversation_turns WHERE conversation_id = ?1 AND client_message_id = ?2",
                    rusqlite::params![&review_conv.id, review_id.to_string()],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap()
        };
        assert_eq!(status, stored_status);
        assert_eq!(error.is_some(), expected_status == Status::Failed);
        let next: TurnRequest = serde_json::from_value(serde_json::json!({
            "provider": "claude",
            "conversation_id": review_conv.id,
            "client_message_id": uuid::Uuid::new_v4(),
            "cwd": cwd,
            "prompt": "显示UTC时间做什么？",
        }))
        .unwrap();
        let next_summary = reopened.start(next).unwrap();
        wait_for_fixture_turn(&reopened.run(&next_summary.id).unwrap(), false);
        let fresh = Service::default();
        let rec = fresh.conversation_record(&review_conv.id).unwrap().unwrap();
        if let Some(native_sid) = review_native {
            assert_eq!(
                rec.bindings
                    .get(&Provider::Claude)
                    .map(|b| b.session_id.as_str()),
                Some(native_sid.as_str())
            );
        }
        let history = fresh.transcript(&review_conv.id, true).unwrap();
        let prompts: Vec<_> = history
            .messages
            .iter()
            .filter(|message| message.role == Role::User)
            .map(|message| message.text.as_str())
            .collect();
        assert_eq!(
            prompts[prompts.len() - 2..],
            [review.as_str(), "显示UTC时间做什么？"]
        );
        assert_eq!(
            prompts.iter().filter(|prompt| **prompt == review).count(),
            1
        );
        assert_eq!(
            fresh.transcript(&review_conv.id, false).unwrap().messages.len(),
            history.messages.len()
        );
    }

    // 7. First cross-engine message queued on an imported conversation with no UI history cached.
    let queue_sid = "codex-queue-first-switch";
    seed_codex_history(queue_sid);
    let queue_conv = restarted2
        .import_cli_session(&make_codex_candidate(queue_sid))
        .unwrap();
    assert!(restarted2.cached_transcript(&queue_conv.id).is_none());
    let origin_message_id = uuid::Uuid::new_v4();
    let queue_source: TurnRequest = serde_json::from_value(serde_json::json!({
        "provider": "codex",
        "conversation_id": queue_conv.id,
        "client_message_id": origin_message_id,
        "cwd": cwd,
        "model": "gpt-5.4",
        "permission_mode": "request-approval",
        "prompt": "WAIT_APPROVAL latest source requirement"
    }))
    .unwrap();
    let queue_summary = restarted2.start(queue_source).unwrap();
    let queue_run = restarted2.run(&queue_summary.id).unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    let approval = loop {
        let snapshot = queue_run.snapshot();
        if let Some(approval) = snapshot.approval {
            break approval;
        }
        assert_eq!(snapshot.status, Status::Running, "{:?}", snapshot.error);
        assert!(
            Instant::now() < deadline,
            "waiting for first-switch queued fixture"
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    let queued_log_start = read_log().len();
    queue_run
        .follow_up(FollowUpRequest {
            mode: SendMode::Queue,
            provider: Some(Provider::Claude),
            client_message_id: Some(uuid::Uuid::new_v4()),
            prompt: "Continue the previous work".into(),
            options: None,
            routing_enabled: None,
            routing_mode: None,
            routing_group_id: None,
            images: Vec::new(),
            conversation_reference_ids: Vec::new(),
        })
        .unwrap();
    queue_run.approve_option(&approval.id, "accept").unwrap();
    wait_for_fixture_turn(&queue_run, false);
    assert_eq!(queue_run.snapshot().run.conversation_id, queue_conv.id);
    let queued_log = read_log();
    let queued_prompt = queued_log[queued_log_start..]
        .iter()
        .find(|row| row["provider"] == "claude" && row["frame"]["type"] == "user")
        .unwrap()["frame"]["message"]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert!(queued_prompt.contains("Fix token refresh bug and keep backward compat"));
    assert!(queued_prompt.contains("latest source requirement"));
    let persisted = Service::default();
    assert!(
        persisted
            .completed_client_message(&queue_conv.id, origin_message_id)
            .unwrap()
            .is_some()
    );
    let messages = persisted.transcript(&queue_conv.id, false).unwrap().messages;
    assert_eq!(
        messages
            .iter()
            .filter(|message| message.role == Role::User)
            .count(),
        3
    );
}

#[test]
fn project_roots_patch_sets_primary_and_extra_folders() {
    let dir = tempfile::tempdir().unwrap();
    let make = |name: &str| {
        let path = dir.path().join(name);
        std::fs::create_dir_all(&path).unwrap();
        std::fs::canonicalize(path).unwrap()
    };
    let (app, ops, other) = (make("app"), make("server-ops"), make("other"));
    let service = Service::default();
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    store::init_schema(&conn).unwrap();
    *service.0.store.lock().unwrap() = Some(conn);
    let project = service.ensure_project(&app, None).unwrap();
    let patch = |roots: Vec<PathBuf>| ProjectPatch {
        roots: Some(roots),
        ..Default::default()
    };

    let updated = service
        .update_project(&project.id, &patch(vec![app.clone(), ops.clone()]))
        .unwrap();
    assert_eq!(updated.root_path, app);
    assert_eq!(updated.extra_roots, vec![ops.clone()]);

    let swapped = service
        .update_project(&project.id, &patch(vec![ops.clone(), app.clone()]))
        .unwrap();
    assert_eq!(swapped.root_path, ops);
    assert_eq!(swapped.extra_roots, vec![app.clone()]);
    assert_eq!(service.project(&project.id).unwrap().unwrap().root_path, ops);

    let second = service.ensure_project(&other, None).unwrap();
    assert!(service
        .update_project(&project.id, &patch(vec![other.clone(), ops.clone()]))
        .is_err());
    assert_eq!(second.root_path, other);
    assert!(service
        .update_project(&project.id, &patch(vec![ops, dir.path().join("missing")]))
        .is_err());
}

#[test]
fn naro_store_resolves_git_worktree_to_main_project_root_and_supports_crud() {
    let dir = tempfile::tempdir().unwrap();
    let main_repo = dir.path().join("my-repo");
    let git_dir = main_repo.join(".git");
    let wt_git_dir = git_dir.join("worktrees").join("feat-x");
    let wt_dir = dir.path().join("my-repo-feat-x");
    std::fs::create_dir_all(&wt_git_dir).unwrap();
    std::fs::create_dir_all(&wt_dir).unwrap();
    std::fs::write(wt_git_dir.join("commondir"), "../..\n").unwrap();
    std::fs::write(
        wt_dir.join(".git"),
        format!("gitdir: {}\n", wt_git_dir.display()),
    )
    .unwrap();

    let resolved_main = store::resolve_project_root(&main_repo);
    let resolved_wt = store::resolve_project_root(&wt_dir);
    assert_eq!(resolved_main, resolved_wt);

    let service = Service::default();
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    store::init_schema(&conn).unwrap();
    *service.0.store.lock().unwrap() = Some(conn);

    let p1 = service.ensure_project(&main_repo, None).unwrap();
    let p2 = service.ensure_project(&wt_dir, None).unwrap();
    assert_eq!(p1.id, p2.id, "worktree must group into main repo project");
    assert_eq!(p1.name, "my-repo");

    let renamed = service
        .update_project(
            &p1.id,
            &ProjectPatch {
                name: Some("Renamed Repo".into()),
                pinned: Some(true),
                archived: None,
                roots: None,
            },
        )
        .unwrap();
    assert_eq!(renamed.name, "Renamed Repo");
    assert!(renamed.pinned);

    let conv = service
        .create_conversation(
            &p1.id,
            &wt_dir,
            Some("feat-x"),
            "Feature work",
            true,
            Provider::Codex,
            Some("gpt-5.4"),
            None,
            None,
            crate::routing::SessionRoutingMode::Inherit,
            None,
            Provider::Codex,
            Some("gpt-5.4"),
            None,
            None,
            None,
            false,
        )
        .unwrap()
        .conversation;
    let patched = service
        .update_conversation(
            &conv.id,
            &ConversationPatch {
                title: Some("Renamed feature".into()),
                pinned: Some(true),
                archived: None,
                cwd: None,
                worktree: None,
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(patched.title, "Renamed feature");
    assert!(patched.pinned);

    // Deleting a project cascades to its conversations without touching disk files!
    service.delete_project(&p1.id).unwrap();
    assert!(service.projects(true).unwrap().is_empty());
    assert!(service.conversation(&conv.id).unwrap().is_none());
    assert!(main_repo.exists());
    assert!(wt_dir.exists());
}

#[test]
fn saved_history_confirms_only_completed_message_ids() {
    let dir = tempfile::tempdir().unwrap();
    let service = Service::default();
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    store::init_schema(&conn).unwrap();
    *service.0.store.lock().unwrap() = Some(conn);
    let project = service.ensure_project(dir.path(), None).unwrap();
    let conv = service
        .create_conversation(
            &project.id,
            dir.path(),
            None,
            "Delivery recovery",
            true,
            Provider::Codex,
            None,
            None,
            None,
            crate::routing::SessionRoutingMode::Inherit,
            None,
            Provider::Codex,
            None,
            None,
            None,
            None,
            false,
        )
        .unwrap()
        .conversation;
    let completed_id = uuid::Uuid::new_v4();
    for (status, id) in [
        ("completed", completed_id),
        ("failed", uuid::Uuid::new_v4()),
        ("stopped", uuid::Uuid::new_v4()),
    ] {
        service
            .record_conversation_turn(
                &conv.id,
                store::NewTurnRecord {
                    provider: Provider::Codex,
                    native_session_id: "native",
                    model: None,
                    reasoning_effort: None,
                    fast_mode: None,
                    default_provider: Provider::Codex,
                    default_model: None,
                    default_reasoning_effort: None,
                    default_fast_mode: None,
                    routing: None,
                    client_message_id: Some(id),
                    user_text: "Same prompt",
                    conversation_references: &[],
                    local_files: &[],
                    images: &[],
                    assistant_text: "Saved output",
                    assistant_work: &Work::default(),
                    status,
                    error: None,
                },
                None,
            )
            .unwrap();
    }
    let history = service.transcript(&conv.id, true).unwrap();
    let wire = serde_json::to_value(&history).unwrap();
    let messages = wire["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 6);
    assert_eq!(messages[0]["client_message_id"], completed_id.to_string());
    assert!(messages[1..].iter().all(|message| message.get("client_message_id").is_none()));
}

#[test]
fn interrupted_checkpoints_are_recovered_once_in_delivery_order() {
    let state = tempfile::tempdir().unwrap();
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    store::init_schema(&conn).unwrap();
    let service = Service::default();
    *service.0.store.lock().unwrap() = Some(conn);
    let project = service.ensure_project(state.path(), None).unwrap();
    let conversation = service
        .create_conversation(
            &project.id,
            state.path(),
            None,
            "Recovered conversation",
            false,
            Provider::Codex,
            None,
            None,
            None,
            crate::routing::SessionRoutingMode::Off,
            None,
            Provider::Codex,
            None,
            None,
            None,
            None,
            false,
        )
        .unwrap()
        .conversation;
    let id = &conversation.id;
    let segment = |prompt: &str, reply: &str| TurnSegmentToPersist {
        provider: Provider::Codex,
        model: None,
        reasoning_effort: None,
        fast_mode: None,
        default_provider: Provider::Codex,
        default_model: None,
        default_reasoning_effort: None,
        default_fast_mode: None,
        routing: None,
        client_message_id: Some(uuid::Uuid::new_v4()),
        user_text: prompt.into(),
        user_intervention: false,
        references: Vec::new(),
        local_files: Vec::new(),
        images: Vec::new(),
        assistant_text: reply.into(),
        assistant_work: Work::default(),
    };
    let finished_id = uuid::Uuid::new_v4().to_string();
    let finished = segment("Earlier question", "Earlier reply");
    service
        .save_turn_checkpoints(id, &finished_id, 0, "native", std::slice::from_ref(&finished))
        .unwrap();
    service
        .record_conversation_turn(
            id,
            finished.record("native", "completed", None),
            Some((&finished_id, 0)),
        )
        .unwrap();
    let run_id = uuid::Uuid::new_v4().to_string();
    let lease = checkpoints::Lease::new(state.path(), &run_id).unwrap();
    let mut turns = [
        segment("Sent question", ""),
        segment("Sent follow-up", "Partial answer"),
    ];
    turns[1]
        .assistant_work
        .record(Step::thinking("step".into(), StepStatus::Running, "Working"));
    service
        .save_turn_checkpoints(id, &run_id, 0, "native", &turns[..1])
        .unwrap();
    service
        .save_turn_checkpoints(id, &run_id, 0, "native", &turns)
        .unwrap();
    let recover = || {
        let mut db = service.0.store.lock().unwrap();
        store::recover_turn_checkpoints(db.as_mut().unwrap(), state.path()).unwrap();
    };
    recover();
    assert_eq!(service.transcript(id, false).unwrap().messages.len(), 2);
    drop(lease);
    recover();
    recover();
    let history = service.transcript(id, false).unwrap();
    assert_eq!(
        history
            .messages
            .iter()
            .map(|entry| entry.text.as_str())
            .collect::<Vec<_>>(),
        [
            "Earlier question",
            "Earlier reply",
            "Sent question",
            "Sent follow-up",
            "Partial answer",
        ],
    );
    assert_eq!(history.messages[4].work.steps[0].status, StepStatus::Interrupted);
    assert!(history.warning.is_some());
    assert!(
        service
            .completed_client_message(id, turns[0].client_message_id.unwrap())
            .unwrap()
            .is_none()
    );
}

#[test]
fn naro_store_supports_chinese_english_full_text_search_occurrences_and_cascade_delete() {
    let dir = tempfile::tempdir().unwrap();
    let service = Service::default();
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    store::init_schema(&conn).unwrap();
    *service.0.store.lock().unwrap() = Some(conn);

    let project = service.ensure_project(dir.path(), Some("搜索测试")).unwrap();
    let conv = service
        .create_conversation(
            &project.id,
            dir.path(),
            None,
            "多引擎联调",
            true,
            Provider::Codex,
            None,
            None,
            None,
            crate::routing::SessionRoutingMode::Inherit,
            None,
            Provider::Codex,
            None,
            None,
            None,
            None,
            false,
        )
        .unwrap()
        .conversation;
    service
        .record_conversation_turn(
            &conv.id,
            store::NewTurnRecord {
                provider: Provider::Codex,
                native_session_id: "native-codex-1",
                model: Some("gpt-5.4"),
                reasoning_effort: None,
                fast_mode: None,
                default_provider: Provider::Codex,
                default_model: Some("gpt-5.4"),
                default_reasoning_effort: None,
                default_fast_mode: None,
                routing: None,
                client_message_id: Some(uuid::Uuid::new_v4()),
                user_text: "请帮我排查登录态刷新失败的原因",
                conversation_references: &[],
                local_files: &[],
                images: &[],
                assistant_text: "已定位到 token 过期窗口计算错误，并修复了 refreshAuthMiddleware。",
                assistant_work: &Work::default(),
                status: "complete",
                error: None,
            },
            None,
        )
        .unwrap();
    service
        .save_permission_mode(
            Provider::Codex,
            &PermissionTarget {
                conversation_id: Some(conv.id.clone()),
                run_id: None,
            },
            Some("full-access"),
        )
        .unwrap();

    let zh_hits = service.search_conversations("登录态刷新", ConversationSearchScope::Active, 10).unwrap();
    assert_eq!(zh_hits.hits.len(), 1);
    assert_eq!(zh_hits.hits[0].conversation.id, conv.id);
    assert_eq!(zh_hits.hits[0].project_name, "搜索测试");

    let en_hits = service
        .search_conversations("refreshauthmiddleware", ConversationSearchScope::Active, 10)
        .unwrap();
    assert_eq!(en_hits.hits.len(), 1);

    let occ = service
        .conversation_occurrences(&conv.id, "refreshAuthMiddleware")
        .unwrap();
    assert_eq!(occ.occurrences.len(), 1);
    assert_eq!(occ.occurrences[0].turn_seq, 1);

    let mut finished = snapshot();
    finished.run.conversation_id = conv.id.clone();
    finished.status = Status::Complete;
    service.record_attention(&finished).unwrap();
    assert_eq!(service.activity().attention.len(), 1);

    // Archived conversations stay out of the active inventory and attention list.
    service
        .update_conversation(
            &conv.id,
            &ConversationPatch {
                archived: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(
        service
            .search_conversations("登录态刷新", ConversationSearchScope::Active, 10)
            .unwrap()
            .hits
            .is_empty()
    );
    assert_eq!(
        service
            .search_conversations("登录态刷新", ConversationSearchScope::Archived, 10)
            .unwrap()
            .hits
            .len(),
        1
    );
    assert!(service.workspace_snapshot(false).unwrap().conversations.is_empty());
    assert!(service.workspace_snapshot(true).unwrap().conversations[0].archived);
    assert!(service.activity().attention.is_empty());
    let restored = service.update_conversation(&conv.id, &ConversationPatch {
        title: Some("重新命名的会话".into()),
        archived: Some(false),
        ..Default::default()
    }).unwrap();
    assert!(!restored.archived);
    assert_eq!(service.workspace_snapshot(false).unwrap().conversations[0].title, restored.title);
    assert_eq!(service.activity().attention[0].title, restored.title);
    assert!(service.search_conversations("登录态刷新", ConversationSearchScope::Archived, 10).unwrap().hits.is_empty());
    assert_eq!(service.transcript(&conv.id, false).unwrap().messages.len(), 2);

    // Cascade delete removes conversation, turns, and per-conversation permissions.
    let revision = service.activity().title_revision;
    service.delete_conversation(&conv.id).unwrap();
    assert!(service.activity().title_revision > revision);
    assert!(service.workspace_snapshot(true).unwrap().conversations.is_empty());
    assert!(service.conversation(&conv.id).unwrap().is_none());
    let perm_rows: i64 = service
        .db()
        .unwrap()
        .as_ref()
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM conversation_permissions WHERE scope = ?1",
            [&conv.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(perm_rows, 0);
}

#[cfg(any(unix, windows))]
#[test]
fn routing_group_json_import_persists_new_groups_without_changing_global_selection() {
    use crate::routing::{RoutingConfig, RoutingGroup};

    const PROBE: &str = "NAROLINK_ROUTING_IMPORT_PROBE";
    if std::env::var_os(PROBE).is_none() {
        run_task_routing_fixture(PROBE, "routing_group_json_import_persists_new_groups_without_changing_global_selection");
        return;
    }
    let service = Service::default();
    let original = RoutingGroup::default();
    service.save_routing_config(RoutingConfig {
        active_group_id: Some(original.id.clone()),
        groups: vec![original.clone()],
        ..Default::default()
    }).unwrap();
    let json = RoutingGroup { name: "Imported".into(), ..original.clone() }.export_json().unwrap();
    let imported = service.import_routing_group(&json).unwrap();
    assert_ne!(imported.group_id, original.id);
    assert_eq!(imported.config.active_group(), Some(&original));
    let reopened = Service::default().routing_settings().unwrap().config;
    assert_eq!(reopened, imported.config);
    let exported = serde_json::to_value(service.export_routing_group(&imported.group_id).unwrap()).unwrap();
    assert_eq!(exported["group"]["id"], imported.group_id);
    assert_eq!(exported["group"]["name"], "Imported");

    assert!(service.import_routing_group("invalid").is_err());
    assert_eq!(service.routing_settings().unwrap().config, reopened);
}

#[cfg(unix)]
#[test]
fn task_model_routing_end_to_end_cross_engine_fallbacks_tools_compact_and_live_edits() {
    const PROBE: &str = "NAROLINK_TASK_ROUTING_PROBE";
    if let Some(root) = std::env::var_os(PROBE) {
        run_task_routing_acceptance(Path::new(&root));
        return;
    }
    run_task_routing_fixture(PROBE, "task_model_routing_end_to_end_cross_engine_fallbacks_tools_compact_and_live_edits");
}

#[cfg(any(unix, windows))]
fn run_task_routing_fixture(probe: &str, test_name: &str) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let native = root.join("native");
    let source = root.join("source");
    std::fs::create_dir_all(&native).unwrap();
    std::fs::create_dir_all(&source).unwrap();
    for name in ["claude.mjs", "codex.mjs", "antigravity.mjs"] {
        let script = root.join(name);
        std::fs::write(&script, TASK_ROUTING_TEST_CLI).unwrap();
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            &format!("service::tests::{test_name}"),
            "--nocapture",
        ])
        .env(probe, root)
        .env("HOME", root)
        .env("NAROLINK_STATE_DIR", root.join("state"))
        .env("CLAUDE_CONFIG_DIR", &native)
        .env("CODEX_HOME", &native)
        .env("ANTIGRAVITY_DATA_DIR", &native)
        .env("NAROLINK_CLAUDE_CLI", root.join("claude.mjs"))
        .env("NAROLINK_CODEX_CLI", root.join("codex.mjs"))
        .env("NAROLINK_AGY_CLI", root.join("antigravity.mjs"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(any(unix, windows))]
const TASK_ROUTING_TEST_CLI: &str = r#"#!/usr/bin/env node
import {createInterface} from 'node:readline';
import {appendFileSync, mkdirSync} from 'node:fs';
import {randomUUID} from 'node:crypto';

const args = process.argv.slice(2);
const provider = args.includes('app-server') ? 'codex' : args.includes('acp') ? 'antigravity' : 'claude';
const log = value => appendFileSync(process.env.CODEX_HOME + '/routing.jsonl', JSON.stringify({provider, ...value}) + '\n');
const send = value => process.stdout.write(JSON.stringify(value) + '\n');
const rpc = (frame, result) => send({id: frame.id, result});
const notify = (method, params) => send({method, params});
const arg = name => {
  const i = args.indexOf(name);
  return i >= 0 ? args[i + 1] : null;
};

log({args, cwd: process.cwd()});
if (args.includes('--version')) {
  console.log(provider === 'codex' ? 'codex-cli 0.169.0 (MOCK)' : '2.1.325 (MOCK)');
  process.exit(0);
}
if (args.includes('agents')) { console.log('[]'); process.exit(0); }

let sid = arg('--resume') || (provider === 'codex' ? 'codex-' + randomUUID() : provider === 'antigravity' ? 'agy-' + randomUUID() : randomUUID());
let ephemeral = false;
let pendingPrompt = '';
let activeModel = arg('--model') || (provider === 'codex' ? 'gpt-5.4' : provider === 'claude' ? 'claude-sonnet-4-6' : 'agy-pro');

const agyConfigOptions = [
  {id: 'model', category: 'model', currentValue: 'agy-pro', options: [
    {value: 'agy-pro', name: 'Agy Pro'},
    {value: 'agy-flash', name: 'Agy Flash'},
  ]},
  {id: 'mode', category: 'mode', currentValue: 'default', options: [
    {value: 'default', name: 'Default'},
    {value: 'accept-edits', name: 'Accept edits'},
  ]},
];

const finishCodexTurn = (prompt) => {
  notify('item/completed', {threadId: sid, item: {id: 'cmd-1', type: 'commandExecution', command: 'echo routed', status: 'completed', exitCode: 0}});
  notify('item/completed', {threadId: sid, item: {id: 'answer', type: 'agentMessage', text: `codex(${activeModel}): ${prompt.slice(-60)}`}});
  notify('turn/completed', {threadId: sid, turn: {id: 'turn-1', status: 'completed'}});
};

for await (const line of createInterface({input: process.stdin})) {
  const frame = JSON.parse(line), p = frame.params || {};
  log({frame});

  if (provider === 'claude') {
    if (frame.type === 'control_request') {
      const sub = frame.request?.subtype;
      if (sub === 'initialize') {
        send({
          type: 'control_response',
          response: {
            subtype: 'success',
            request_id: frame.request_id,
            response: {
              models: [
                {value: 'claude-sonnet-4-6', displayName: 'Claude Sonnet 4.6'},
                {value: 'claude-opus-4-6', displayName: 'Claude Opus 4.6'},
              ],
            },
          },
        });
      } else {
        send({type: 'control_response', response: {subtype: 'success', request_id: frame.request_id, response: {}}});
      }
      continue;
    }
    if (frame.type === 'user') {
      const text = frame.message.content.find(c => c.type === 'text')?.text || '';
      send({type: 'system', subtype: 'init', session_id: sid, model: activeModel, tools: [], permissionMode: arg('--permission-mode')});
      const projDir = process.env.CLAUDE_CONFIG_DIR + '/projects/test';
      mkdirSync(projDir, {recursive: true});
      appendFileSync(projDir + '/' + sid + '.jsonl', JSON.stringify({
        uuid: randomUUID(), type: 'user', cwd: process.cwd(), message: {role: 'user', content: text}
      }) + '\n');
      send({type: 'result', subtype: 'success', result: `claude(${activeModel}): ${text.slice(-60)}`, session_id: sid});
    }
    continue;
  }

  if (!frame.method && frame.id === 'routing-approval') {
    finishCodexTurn(pendingPrompt);
    continue;
  }

  switch (frame.method) {
    case 'initialize': rpc(frame, {protocolVersion: 1}); break;
    case 'config/read': rpc(frame, {config: {}}); break;
    case 'project/list': rpc(frame, {data: []}); break;
    case 'model/list':
      rpc(frame, {
        data: [
          {model: 'gpt-5.4', displayName: 'GPT-5.4', isDefault: true},
          {model: 'gpt-5.4-mini', displayName: 'GPT-5.4 Mini', isDefault: false},
        ],
      });
      break;
    case 'thread/start':
      ephemeral = Boolean(p.ephemeral);
      activeModel = p.model || 'gpt-5.4';
      sid = 'codex-' + randomUUID();
      rpc(frame, {thread: {id: sid, model: activeModel}, model: activeModel, approvalPolicy: p.approvalPolicy, sandbox: {type: 'workspaceWrite'}});
      break;
    case 'thread/resume':
      ephemeral = false;
      if (p.threadId === 'codex-expired-split-fixture') {
        send({id: frame.id, error: {code: -32602, message: 'session missing'}});
        break;
      }
      sid = p.threadId;
      activeModel = p.model || 'gpt-5.4';
      rpc(frame, {thread: {id: sid, model: activeModel}, model: activeModel, approvalPolicy: p.approvalPolicy, sandbox: {type: 'workspaceWrite'}});
      break;
    case 'thread/compact/start':
      log({event: 'codex_compact', threadId: p.threadId, model: activeModel});
      rpc(frame, {});
      notify('thread/compacted', {threadId: p.threadId});
      break;
    case 'turn/start': {
      pendingPrompt = (p.input || []).map(x => x.text || '').join('\n');
      if (p.model) activeModel = p.model;
      rpc(frame, {turn: {id: 'turn-1'}});
      if (ephemeral && p.outputSchema) {
        if (p.outputSchema?.properties?.title) {
          notify('item/completed', {threadId: sid, item: {id: 't1', type: 'agentMessage', text: JSON.stringify({title: 'Routed test'})}});
          notify('turn/completed', {threadId: sid, turn: {id: 'turn-1', status: 'completed'}});
          break;
        }
        log({event: 'classify_call', model: activeModel, payload: JSON.parse(pendingPrompt)});
        const parsed = JSON.parse(pendingPrompt);
        const msg = parsed.user_message || '';
        if (msg.includes('CLASSIFY_TIMEOUT')) {
          setTimeout(() => {
            notify('item/completed', {threadId: sid, item: {id: 'c1', type: 'agentMessage', text: JSON.stringify({rule_id: 'simple'})}});
            notify('turn/completed', {threadId: sid, turn: {id: 'turn-1', status: 'completed'}});
          }, 900);
          break;
        }
        if (msg.includes('CLASSIFY_ERROR')) {
          notify('turn/completed', {threadId: sid, turn: {id: 'turn-1', status: 'failed'}});
          break;
        }
        let ruleId = 'none';
        if (msg.includes('NO_MATCH')) ruleId = 'none';
        else if (msg.includes('UNAVAILABLE_RULE')) ruleId = 'broken';
        else if (msg.includes('HARD_TASK')) ruleId = 'hard';
        else if (msg.includes('DESIGN_CUSTOM')) ruleId = 'custom_design';
        else if (msg.includes('SIMPLE_TASK')) ruleId = 'simple';
        const choice = {rule_id: ruleId};
        if (p.outputSchema?.properties?.tasks) {
          choice.tasks = msg.includes('SPLIT_LOOKUP') ? [
            {task: msg.includes('SPLIT_INVALID') ? 'unrequested task' : 'SPLIT_LOOKUP read docs', rule_id: 'simple'},
            {task: 'SPLIT_REVIEW review code', rule_id: 'hard'},
          ] : [];
        }
        notify('thread/tokenUsage/updated', {threadId: sid, tokenUsage: {last: {inputTokens: 120, outputTokens: 8, totalTokens: 128}}});
        notify('item/completed', {threadId: sid, item: {id: 'c1', type: 'agentMessage', text: JSON.stringify(choice)}});
        notify('turn/completed', {threadId: sid, turn: {id: 'turn-1', status: 'completed'}});
        break;
      }
      if (pendingPrompt.includes('WAIT_APPROVAL')) {
        send({
          id: 'routing-approval',
          method: 'item/commandExecution/requestApproval',
          params: {threadId: sid, turnId: 'turn-1', command: 'echo routed', availableDecisions: ['accept', 'decline']},
        });
      } else {
        finishCodexTurn(pendingPrompt);
      }
      break;
    }
    case 'session/new':
      sid = 'agy-' + randomUUID();
      rpc(frame, {sessionId: sid, configOptions: agyConfigOptions});
      break;
    case 'session/resume':
      sid = p.sessionId;
      rpc(frame, {sessionId: sid, configOptions: agyConfigOptions});
      break;
    case 'session/set_config_option': {
      const opt = agyConfigOptions.find(x => x.id === p.configId);
      if (opt) opt.currentValue = p.value;
      if (p.configId === 'model') activeModel = p.value;
      rpc(frame, {configOptions: agyConfigOptions});
      break;
    }
    case 'session/prompt': {
      const text = (p.prompt || []).map(x => x.text || '').join('\n');
      notify('session/update', {sessionId: sid, update: {sessionUpdate: 'agent_message_chunk', content: {type: 'text', text: `agy(${activeModel}): ${text.slice(-60)}`}}});
      rpc(frame, {stopReason: 'end_turn'});
      break;
    }
    default:
      if (frame.id !== undefined) rpc(frame, {});
  }
}
"#;

#[cfg(any(unix, windows))]
#[test]
fn compound_task_routing_uses_each_model_and_saves_one_turn() {
    use crate::routing::{RoutedTaskStatus, RoutingConfig, RoutingOutcome};
    use serde_json::json;

    const PROBE: &str = "NAROLINK_COMPOUND_ROUTING_PROBE";
    let Some(root) = std::env::var_os(PROBE) else {
        run_task_routing_fixture(PROBE, "compound_task_routing_uses_each_model_and_saves_one_turn");
        return;
    };
    let root = Path::new(&root);
    let cwd = root.join("source");
    let service = Service::default();
    let mut config: RoutingConfig = serde_json::from_value(json!({
        "active_group_id": "split",
        "groups": [{
            "id": "split", "name": "Split test",
            "classifier": {"provider": "codex", "model": "gpt-5.4-mini"},
            "rules": [
                {"id": "simple", "kind": "intent", "label": "Look up docs", "provider": "codex", "model": "gpt-5.4-mini"},
                {"id": "hard", "kind": "intent", "label": "Review code", "provider": "claude", "model": "claude-opus-4-6"}
            ]
        }]
    })).unwrap();
    assert!(!config.groups[0].split_tasks);
    service.save_routing_config(config.clone()).unwrap();
    let send = |conversation_id: Option<&str>, prompt: &str| {
        let request = serde_json::from_value(json!({
            "provider": "codex", "model": "gpt-5.4", "cwd": cwd,
            "conversation_id": conversation_id, "prompt": prompt,
        })).unwrap();
        service.start(request).unwrap()
    };
    let original = "SPLIT_LOOKUP read docs, then SPLIT_REVIEW review code";
    let off = send(None, original);
    assert!(off.routing.as_ref().unwrap().tasks.is_empty());
    wait_for_fixture_turn(&service.run(&off.id).unwrap(), false);

    config.groups[0].split_tasks = true;
    service.save_routing_config(config).unwrap();
    assert!(crate::settings::task_routing_config().unwrap().groups[0].split_tasks);
    let summary = send(Some(&off.conversation_id), original);
    let plan = &summary.routing.as_ref().unwrap().tasks;
    assert_eq!(plan.len(), 2);
    assert_eq!(plan[0].target.model.as_deref(), Some("gpt-5.4-mini"));
    assert_eq!(plan[1].target.model.as_deref(), Some("claude-opus-4-6"));
    assert_eq!(summary.provider, Provider::Claude);
    let run = service.run(&summary.id).unwrap();
    wait_for_fixture_turn(&run, false);
    assert_eq!(run.snapshot().initial_routing.unwrap().tasks[0].status, Some(RoutedTaskStatus::Complete));

    let read_log = || -> Vec<Value> {
        std::fs::read_to_string(root.join("native/routing.jsonl")).unwrap()
            .lines().map(|line| serde_json::from_str(line).unwrap()).collect()
    };
    let records = read_log();
    let internal_turns: Vec<_> = records.iter().filter(|row| {
        row["frame"]["method"] == "turn/start"
            && row["frame"]["params"]["input"][0]["text"].as_str().is_some_and(|input| input.contains("\"assigned_task\":\"SPLIT_LOOKUP read docs\""))
    }).collect();
    assert_eq!(internal_turns.len(), 1);
    assert_eq!(internal_turns[0]["frame"]["params"]["model"], "gpt-5.4-mini");
    assert!(records.iter().any(|row| row["provider"] == "claude"
        && row["frame"]["message"]["content"][0]["text"].as_str().is_some_and(|input| {
            input.contains("\"assigned_task\":\"SPLIT_REVIEW review code\"")
                && input.contains("codex(gpt-5.4-mini)")
        })));

    let reopened = Service::default();
    let transcript = reopened.transcript(&off.conversation_id, true).unwrap();
    assert_eq!(transcript.messages.len(), 4);
    assert_eq!(transcript.messages[2].text, original);
    let decision = transcript.messages[3].routing.as_ref().unwrap();
    assert_eq!(decision.tasks.len(), 2);
    assert!(decision.tasks.iter().all(|task| task.status == Some(RoutedTaskStatus::Complete)));

    let invalid = send(Some(&off.conversation_id), &format!("{original} SPLIT_INVALID"));
    let decision = invalid.routing.as_ref().unwrap();
    assert!(decision.tasks.is_empty());
    assert_eq!(decision.outcome, RoutingOutcome::NoMatch);
    wait_for_fixture_turn(&service.run(&invalid.id).unwrap(), false);

    // The same provider can run different models without replacing the conversation binding.
    let codex_binding = |service: &Service| {
        service.conversation_record(&off.conversation_id).unwrap().unwrap()
            .bindings[&Provider::Codex].session_id.clone()
    };
    let previous_binding = codex_binding(&service);
    let mut config = crate::settings::task_routing_config().unwrap();
    config.groups[0].rules[1].provider = Provider::Codex;
    config.groups[0].rules[1].model = "gpt-5.4".into();
    service.save_routing_config(config).unwrap();
    let same_engine = send(Some(&off.conversation_id), original);
    assert_eq!(same_engine.provider, Provider::Codex);
    assert_eq!(same_engine.model.as_deref(), Some("gpt-5.4"));
    let run = service.run(&same_engine.id).unwrap();
    wait_for_fixture_turn(&run, false);
    let snapshot = run.snapshot();
    let tasks = &snapshot.initial_routing.as_ref().unwrap().tasks;
    assert_eq!(tasks[0].target.model.as_deref(), Some("gpt-5.4-mini"));
    assert_eq!(tasks[1].target.model.as_deref(), Some("gpt-5.4"));
    assert_eq!(codex_binding(&service), previous_binding);
    let record = service.conversation_record(&off.conversation_id).unwrap().unwrap();
    let handoff = service.build_handoff_prompt(&record, Provider::Codex, record.bindings.get(&Provider::Codex)).unwrap().unwrap();
    assert!(handoff.contains("### SPLIT_LOOKUP read docs"));
    assert!(handoff.contains("### SPLIT_REVIEW review code"));

    service.upsert_conversation_binding(
        &off.conversation_id, Provider::Codex, "codex-expired-split-fixture", None, Some("gpt-5.4"),
    ).unwrap();
    let before_retry = read_log().len();
    let recovered = send(Some(&off.conversation_id), "SIMPLE_TASK Continue from the two results");
    wait_for_fixture_turn(&service.run(&recovered.id).unwrap(), false);
    let retry_log = read_log();
    let child_calls = retry_log[before_retry..].iter().filter(|row| {
        row["frame"]["method"] == "turn/start"
            && row["frame"]["params"]["input"][0]["text"].as_str().is_some_and(|input| {
                input.contains("\"assigned_task\":\"SPLIT_LOOKUP read docs\"")
            })
    }).count();
    assert_eq!(child_calls, 0, "reopening the binding must reuse the stored subtask results");
    assert_ne!(codex_binding(&service), "codex-expired-split-fixture");
}

#[cfg(unix)]
fn run_task_routing_acceptance(root: &Path) {
    use crate::routing::{
        ClassifierConfig, CustomIntent, RoutingConfig, RoutingEvent, RoutingGroup, RoutingOutcome,
        RoutingRule, RoutingRuleKind, SessionRoutingMode,
    };

    let cwd = root.join("source");
    let log_path = root.join("native/routing.jsonl");
    let read_log = || -> Vec<Value> {
        std::fs::read_to_string(&log_path)
            .unwrap_or_default()
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    };
    let classify_calls = || -> Vec<Value> {
        read_log()
            .into_iter()
            .filter(|row| row["event"] == "classify_call")
            .collect()
    };

    let service = Service::default();
    // Distinct per-engine permissions to verify target engine permissions are applied.
    service
        .save_permission_mode(Provider::Codex, &PermissionTarget::default(), Some("request-approval"))
        .unwrap();
    service
        .save_permission_mode(Provider::Claude, &PermissionTarget::default(), Some("acceptEdits"))
        .unwrap();
    service
        .save_permission_mode(Provider::Antigravity, &PermissionTarget::default(), Some("accept-edits"))
        .unwrap();

    // Configure multiple routing groups: main group + alternate dedicated group.
    let base_config = RoutingConfig {
        active_group_id: None,
        groups: vec![
            RoutingGroup {
                id: "g-main".into(),
                name: "难易分流-主组".into(),
                split_tasks: false,
                classifier: ClassifierConfig {
                    provider: Some(Provider::Codex),
                    model: Some("gpt-5.4-mini".into()),
                    timeout_ms: 300,
                },
                rules: vec![
                    RoutingRule {
                        id: "compact".into(),
                        kind: RoutingRuleKind::Event,
                        event: Some(RoutingEvent::CompactContext),
                        preset_id: Some("compact_context".into()),
                        label: "压缩上下文".into(),
                        description: "压缩当前会话上下文".into(),
                        provider: Provider::Codex,
                        model: "gpt-5.4-mini".into(),
                        enabled: true,
                    },
                    RoutingRule {
                        id: "hard".into(),
                        kind: RoutingRuleKind::Intent,
                        event: None,
                        preset_id: Some("hard_task".into()),
                        label: "难题".into(),
                        description: "方案设计与根因排查".into(),
                        provider: Provider::Claude,
                        model: "claude-opus-4-6".into(),
                        enabled: true,
                    },
                    RoutingRule {
                        id: "simple".into(),
                        kind: RoutingRuleKind::Intent,
                        event: None,
                        preset_id: Some("simple_task".into()),
                        label: "简单任务".into(),
                        description: "快问快答和小改动".into(),
                        provider: Provider::Codex,
                        model: "gpt-5.4-mini".into(),
                        enabled: true,
                    },
                    RoutingRule {
                        id: "custom_design".into(),
                        kind: RoutingRuleKind::Intent,
                        event: None,
                        preset_id: Some("custom-ui".into()),
                        label: "前端样式审查".into(),
                        description: "检查前端布局和样式".into(),
                        provider: Provider::Antigravity,
                        model: "agy-pro".into(),
                        enabled: true,
                    },
                    RoutingRule {
                        id: "broken".into(),
                        kind: RoutingRuleKind::Intent,
                        event: None,
                        preset_id: None,
                        label: "已下线模型规则".into(),
                        description: "指向不存在模型".into(),
                        provider: Provider::Claude,
                        model: "claude-retired-99".into(),
                        enabled: true,
                    },
                ],
            },
            RoutingGroup {
                id: "g-alt".into(),
                name: "轻量专线组".into(),
                split_tasks: false,
                classifier: ClassifierConfig {
                    provider: Some(Provider::Codex),
                    model: Some("gpt-5.4-mini".into()),
                    timeout_ms: 300,
                },
                rules: vec![RoutingRule {
                    id: "simple".into(),
                    kind: RoutingRuleKind::Intent,
                    event: None,
                    preset_id: Some("simple_task".into()),
                    label: "简单任务".into(),
                    description: "快问快答和小改动".into(),
                    provider: Provider::Antigravity,
                    model: "agy-pro".into(),
                    enabled: true,
                }],
            },
        ],
        custom_intents: vec![CustomIntent {
            id: "custom-ui".into(),
            label: "前端样式审查".into(),
            description: "检查前端布局和样式".into(),
        }],
        ..Default::default()
    };
    service.save_routing_config(base_config.clone()).unwrap();

    // 1. Turn 1: New conversation with default Codex gpt-5.4 + routing ON -> routes to Codex gpt-5.4-mini!
    let turn1_req: TurnRequest = serde_json::from_value(serde_json::json!({
        "provider": "codex",
        "cwd": cwd,
        "model": "gpt-5.4",
        "routing_enabled": true,
        "prompt": "SIMPLE_TASK generate token ALPHA-77",
        "images": []
    }))
    .unwrap();
    let s1 = service.start(turn1_req).unwrap();
    assert_eq!(s1.provider, Provider::Codex);
    assert_eq!(s1.model.as_deref(), Some("gpt-5.4-mini"));
    assert_eq!(s1.routing.as_ref().unwrap().outcome, RoutingOutcome::Matched);
    assert_eq!(s1.routing.as_ref().unwrap().rule_id.as_deref(), Some("simple"));
    let conv_id = s1.conversation_id.clone();
    wait_for_fixture_turn(&service.run(&s1.id).unwrap(), false);
    assert_eq!(classify_calls().len(), 1);
    let conv_after_1 = service.conversation(&conv_id).unwrap().unwrap();
    assert!(conv_after_1.routing_enabled);
    assert_eq!(conv_after_1.default_provider, Some(Provider::Codex));
    assert_eq!(conv_after_1.default_model.as_deref(), Some("gpt-5.4"));

    // 2. Turn 2: Routes to Claude Code (claude-opus-4-6), receives handoff + Claude's own permission mode!
    let turn2_req: TurnRequest = serde_json::from_value(serde_json::json!({
        "provider": "codex",
        "conversation_id": conv_id,
        "cwd": cwd,
        "model": "gpt-5.4",
        "prompt": "HARD_TASK design architecture using ALPHA-77",
        "images": []
    }))
    .unwrap();
    let s2 = service.start(turn2_req).unwrap();
    assert_eq!(s2.provider, Provider::Claude);
    assert_eq!(s2.model.as_deref(), Some("claude-opus-4-6"));
    assert_eq!(s2.routing.as_ref().unwrap().rule_label.as_deref(), Some("难题"));
    wait_for_fixture_turn(&service.run(&s2.id).unwrap(), false);
    assert_eq!(classify_calls().len(), 2);
    // Classifier received recent context from Turn 1!
    assert_eq!(classify_calls()[1]["payload"]["recent_context"].as_array().unwrap().len(), 1);
    let claude_entry = read_log()
        .into_iter()
        .find(|row| row["provider"] == "claude" && row["args"].as_array().is_some_and(|a| a.iter().any(|v| v == "--permission-mode")))
        .unwrap();
    let claude_args = claude_entry["args"].as_array().unwrap();
    let perm_pos = claude_args.iter().position(|v| v == "--permission-mode").unwrap();
    assert_eq!(claude_args[perm_pos + 1], "acceptEdits");

    // 3. Turn 3: Routes to Antigravity (agy-pro) via saved custom intent!
    let turn3_req: TurnRequest = serde_json::from_value(serde_json::json!({
        "provider": "codex",
        "conversation_id": conv_id,
        "cwd": cwd,
        "model": "gpt-5.4",
        "prompt": "DESIGN_CUSTOM review layout for ALPHA-77",
        "images": []
    }))
    .unwrap();
    let s3 = service.start(turn3_req).unwrap();
    assert_eq!(s3.provider, Provider::Antigravity);
    assert_eq!(s3.model.as_deref(), Some("agy-pro"));
    assert_eq!(s3.routing.as_ref().unwrap().rule_label.as_deref(), Some("前端样式审查"));
    wait_for_fixture_turn(&service.run(&s3.id).unwrap(), false);
    assert_eq!(classify_calls().len(), 3);
    assert!(read_log().iter().any(|row| {
        row["provider"] == "antigravity"
            && row["frame"]["method"] == "session/set_config_option"
            && row["frame"]["params"]["value"] == "accept-edits"
    }));

    // 4. Turn 4: Routes back to Codex with tool approval (WAIT_APPROVAL) + queued Turn 5 with MID-RUN RULE EDIT!
    let calls_before_t4 = classify_calls().len();
    let turn4_req: TurnRequest = serde_json::from_value(serde_json::json!({
        "provider": "codex",
        "conversation_id": conv_id,
        "cwd": cwd,
        "model": "gpt-5.4",
        "prompt": "SIMPLE_TASK WAIT_APPROVAL verify tool continuity",
        "images": []
    }))
    .unwrap();
    let s4 = service.start(turn4_req).unwrap();
    assert_eq!(s4.provider, Provider::Codex);
    assert_eq!(s4.model.as_deref(), Some("gpt-5.4-mini"));
    let run4 = service.run(&s4.id).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let approval_id = loop {
        if let Some(approval) = run4.snapshot().approval {
            break approval.id;
        }
        assert!(Instant::now() < deadline, "timed out waiting for routed Codex approval");
        std::thread::sleep(Duration::from_millis(10));
    };
    // Queue Turn 5 while Turn 4 is paused on approval, then EDIT `simple` rule to Claude Sonnet 4.6 mid-run!
    run4.follow_up(FollowUpRequest {
        mode: SendMode::Steer, // routing enabled -> host forces Queue!
        provider: Some(Provider::Codex),
        client_message_id: Some(uuid::Uuid::new_v4()),
        prompt: "SIMPLE_TASK next turn uses edited rule".into(),
        options: Some(ModelOptions {
            model: Some("gpt-5.4".into()),
            reasoning_effort: None,
            fast_mode: None,
            permission_mode: None,
            approval_policy: None,
            collaboration_mode: None,
        }),
        routing_enabled: Some(true),
        routing_mode: None,
        routing_group_id: None,
        images: vec![],
        conversation_reference_ids: Vec::new(),
    })
    .unwrap();
    assert_eq!(run4.snapshot().follow_ups[0].mode, SendMode::Queue);

    // Edit rule `simple` while Turn 4 is still running!
    let mut edited_config = base_config.clone();
    edited_config.groups[0].rules[2].provider = Provider::Claude;
    edited_config.groups[0].rules[2].model = "claude-sonnet-4-6".into();
    service.save_routing_config(edited_config).unwrap();

    // Approve Turn 4 -> Turn 4 finishes on Codex gpt-5.4-mini (ONLY 1 classify call for Turn 4!),
    // then Turn 5 starts and routes via edited rule to Claude claude-sonnet-4-6!
    run4.approve_option(&approval_id, "accept").unwrap();
    wait_for_fixture_turn(&run4, false);
    assert_eq!(
        classify_calls().len(),
        calls_before_t4 + 2,
        "Turn 4 (with tool approval) and queued Turn 5 must each classify at most once"
    );

    // Restore original config for fallback tests.
    service.save_routing_config(base_config.clone()).unwrap();

    // 5. Fallback tests: NoMatch, ClassifierTimeout, ClassifierError, TargetUnavailable, and Routing OFF!
    for (prompt, expected_outcome) in [
        ("NO_MATCH ambiguous question", RoutingOutcome::NoMatch),
        ("CLASSIFY_TIMEOUT slow classifier", RoutingOutcome::ClassifierTimeout),
        ("CLASSIFY_ERROR broken classifier", RoutingOutcome::ClassifierError),
        ("UNAVAILABLE_RULE retired model", RoutingOutcome::TargetUnavailable),
    ] {
        let req: TurnRequest = serde_json::from_value(serde_json::json!({
            "provider": "codex",
            "conversation_id": conv_id,
            "cwd": cwd,
            "model": "gpt-5.4",
            "prompt": prompt,
            "images": []
        }))
        .unwrap();
        let summary = service.start(req).unwrap();
        assert_eq!(summary.provider, Provider::Codex, "fallback must return to user default provider for {prompt}");
        assert_eq!(summary.model.as_deref(), Some("gpt-5.4"), "fallback must return to user default model for {prompt}");
        assert_eq!(summary.routing.as_ref().unwrap().outcome, expected_outcome);
        wait_for_fixture_turn(&service.run(&summary.id).unwrap(), false);
    }

    // 6. Known event `/compact`: direct match WITHOUT invoking classifier!
    let calls_before_compact = classify_calls().len();
    let compact_req: TurnRequest = serde_json::from_value(serde_json::json!({
        "provider": "codex",
        "conversation_id": conv_id,
        "cwd": cwd,
        "model": "gpt-5.4",
        "prompt": "/compact",
        "images": []
    }))
    .unwrap();
    let s_compact = service.start(compact_req).unwrap();
    assert_eq!(s_compact.provider, Provider::Codex);
    assert_eq!(s_compact.model.as_deref(), Some("gpt-5.4-mini"));
    assert_eq!(s_compact.routing.as_ref().unwrap().outcome, RoutingOutcome::DirectEvent);
    assert_eq!(s_compact.routing.as_ref().unwrap().event, Some(RoutingEvent::CompactContext));
    wait_for_fixture_turn(&service.run(&s_compact.id).unwrap(), false);
    assert_eq!(classify_calls().len(), calls_before_compact, "/compact must not invoke classifier");
    assert!(read_log().iter().any(|row| {
        row["event"] == "codex_compact" && row["model"] == "gpt-5.4-mini"
    }));

    // 7. Routing OFF: classifier not called, executes directly on user default, routing metadata is None!
    let calls_before_off = classify_calls().len();
    let off_req: TurnRequest = serde_json::from_value(serde_json::json!({
        "provider": "codex",
        "conversation_id": conv_id,
        "cwd": cwd,
        "model": "gpt-5.4",
        "routing_enabled": false,
        "prompt": "HARD_TASK but routing is off",
        "images": []
    }))
    .unwrap();
    let s_off = service.start(off_req).unwrap();
    assert_eq!(s_off.provider, Provider::Codex);
    assert_eq!(s_off.model.as_deref(), Some("gpt-5.4"));
    assert!(s_off.routing.is_none());
    wait_for_fixture_turn(&service.run(&s_off.id).unwrap(), false);
    assert_eq!(classify_calls().len(), calls_before_off, "disabled routing must not call classifier");

    // 7b. Multi-group tests: Global active group vs Per-session dedicated group vs Session Off vs Missing group!
    let mut global_on_config = base_config.clone();
    global_on_config.active_group_id = Some("g-main".into());
    service.save_routing_config(global_on_config).unwrap();

    // New conversation with default Inherit mode automatically uses global active group `g-main`!
    let global_req: TurnRequest = serde_json::from_value(serde_json::json!({
        "provider": "codex",
        "cwd": cwd,
        "model": "gpt-5.4",
        "prompt": "SIMPLE_TASK inherited from global group",
        "images": []
    }))
    .unwrap();
    let s_global = service.start(global_req).unwrap();
    assert_eq!(s_global.provider, Provider::Codex);
    assert_eq!(s_global.model.as_deref(), Some("gpt-5.4-mini"));
    assert_eq!(s_global.routing.as_ref().unwrap().group_id.as_deref(), Some("g-main"));
    assert_eq!(s_global.routing.as_ref().unwrap().group_name.as_deref(), Some("难易分流-主组"));
    let gconv_id = s_global.conversation_id.clone();
    wait_for_fixture_turn(&service.run(&s_global.id).unwrap(), false);

    // Override that same conversation to dedicated group `g-alt` -> routes SIMPLE_TASK to Antigravity agy-pro!
    let dedicated_req: TurnRequest = serde_json::from_value(serde_json::json!({
        "provider": "codex",
        "conversation_id": gconv_id,
        "cwd": cwd,
        "model": "gpt-5.4",
        "routing_mode": "group",
        "routing_group_id": "g-alt",
        "prompt": "SIMPLE_TASK routed by dedicated group",
        "images": []
    }))
    .unwrap();
    let s_ded = service.start(dedicated_req).unwrap();
    assert_eq!(s_ded.provider, Provider::Antigravity);
    assert_eq!(s_ded.model.as_deref(), Some("agy-pro"));
    assert_eq!(s_ded.routing.as_ref().unwrap().group_id.as_deref(), Some("g-alt"));
    assert_eq!(s_ded.routing.as_ref().unwrap().group_name.as_deref(), Some("轻量专线组"));
    wait_for_fixture_turn(&service.run(&s_ded.id).unwrap(), false);

    // Explicit per-session Off overrides global active group!
    let calls_before_sess_off = classify_calls().len();
    let sess_off_req: TurnRequest = serde_json::from_value(serde_json::json!({
        "provider": "codex",
        "conversation_id": gconv_id,
        "cwd": cwd,
        "model": "gpt-5.4",
        "routing_mode": "off",
        "prompt": "SIMPLE_TASK session explicitly off",
        "images": []
    }))
    .unwrap();
    let s_soff = service.start(sess_off_req).unwrap();
    assert_eq!(s_soff.provider, Provider::Codex);
    assert_eq!(s_soff.model.as_deref(), Some("gpt-5.4"));
    assert!(s_soff.routing.is_none());
    wait_for_fixture_turn(&service.run(&s_soff.id).unwrap(), false);
    assert_eq!(classify_calls().len(), calls_before_sess_off);

    // Deleted / missing dedicated group falls back cleanly with GroupNotFound!
    let missing_req: TurnRequest = serde_json::from_value(serde_json::json!({
        "provider": "codex",
        "conversation_id": gconv_id,
        "cwd": cwd,
        "model": "gpt-5.4",
        "routing_mode": "group",
        "routing_group_id": "g-deleted",
        "prompt": "SIMPLE_TASK missing group",
        "images": []
    }))
    .unwrap();
    let s_miss = service.start(missing_req).unwrap();
    assert_eq!(s_miss.provider, Provider::Codex);
    assert_eq!(s_miss.model.as_deref(), Some("gpt-5.4"));
    assert_eq!(s_miss.routing.as_ref().unwrap().outcome, RoutingOutcome::GroupNotFound);
    wait_for_fixture_turn(&service.run(&s_miss.id).unwrap(), false);
    let gconv = service.conversation(&gconv_id).unwrap().unwrap();
    assert_eq!(gconv.routing_mode, SessionRoutingMode::Group);
    assert_eq!(gconv.routing_group_id.as_deref(), Some("g-deleted"));

    // 8. Verify historical transcript preserves exact rule & execution metadata for every turn after restart!
    drop(service);
    let restarted = Service::default();
    let transcript = restarted.transcript(&conv_id, true).unwrap();
    let assistant_turns: Vec<&Message> = transcript
        .messages
        .iter()
        .filter(|m| m.role == Role::Assistant)
        .collect();
    assert_eq!(assistant_turns.len(), 11);
    // Turn 1: Codex gpt-5.4-mini (simple)
    assert_eq!(assistant_turns[0].provider, Some(Provider::Codex));
    assert_eq!(assistant_turns[0].model.as_deref(), Some("gpt-5.4-mini"));
    assert_eq!(assistant_turns[0].routing.as_ref().unwrap().rule_id.as_deref(), Some("simple"));
    // Turn 2: Claude claude-opus-4-6 (hard)
    assert_eq!(assistant_turns[1].provider, Some(Provider::Claude));
    assert_eq!(assistant_turns[1].model.as_deref(), Some("claude-opus-4-6"));
    // Turn 3: Antigravity agy-pro (custom_design)
    assert_eq!(assistant_turns[2].provider, Some(Provider::Antigravity));
    assert_eq!(assistant_turns[2].model.as_deref(), Some("agy-pro"));
    // Turn 4: Codex gpt-5.4-mini (old simple rule before mid-run edit)
    assert_eq!(assistant_turns[3].provider, Some(Provider::Codex));
    assert_eq!(assistant_turns[3].model.as_deref(), Some("gpt-5.4-mini"));
    // Turn 5: Claude claude-sonnet-4-6 (new simple rule after mid-run edit!)
    assert_eq!(assistant_turns[4].provider, Some(Provider::Claude));
    assert_eq!(assistant_turns[4].model.as_deref(), Some("claude-sonnet-4-6"));
    // Turns 6-9: Fallbacks to Codex gpt-5.4
    for idx in 5..=8 {
        assert_eq!(assistant_turns[idx].provider, Some(Provider::Codex));
        assert_eq!(assistant_turns[idx].model.as_deref(), Some("gpt-5.4"));
    }
    // Turn 10: /compact direct event on Codex gpt-5.4-mini
    assert_eq!(assistant_turns[9].provider, Some(Provider::Codex));
    assert_eq!(assistant_turns[9].model.as_deref(), Some("gpt-5.4-mini"));
    assert_eq!(assistant_turns[9].routing.as_ref().unwrap().outcome, RoutingOutcome::DirectEvent);
    // Turn 11: Routing OFF -> Codex gpt-5.4, no routing metadata
    assert_eq!(assistant_turns[10].provider, Some(Provider::Codex));
    assert_eq!(assistant_turns[10].model.as_deref(), Some("gpt-5.4"));
    assert!(assistant_turns[10].routing.is_none());
}

#[cfg(unix)]
#[test]
#[ignore = "calls real Codex, Claude Code, and Antigravity CLIs"]
fn real_engine_task_routing_acceptance() {
    use crate::routing::{
        ClassifierConfig, CustomIntent, RoutingConfig, RoutingEvent, RoutingGroup, RoutingOutcome,
        RoutingRule, RoutingRuleKind,
    };

    const PROBE: &str = "NAROLINK_REAL_ROUTING_PROBE";
    if std::env::var_os(PROBE).is_none() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let state = root.join("state");
        let work = root.join("work");
        std::fs::create_dir_all(&state).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "service::tests::real_engine_task_routing_acceptance",
                "--ignored",
                "--nocapture",
            ])
            .env(PROBE, &work)
            .env("NAROLINK_STATE_DIR", &state)
            .output()
            .unwrap();
        println!("{}", String::from_utf8_lossy(&output.stdout));
        eprintln!("{}", String::from_utf8_lossy(&output.stderr));
        assert!(output.status.success(), "real_engine_task_routing_acceptance failed");
        return;
    }

    let cwd = PathBuf::from(std::env::var_os(PROBE).unwrap());
    let service = Service::default();

    // Warm model catalogs for all 3 real engines.
    let codex_models = service.models(Provider::Codex, true).unwrap();
    let claude_models = service.models(Provider::Claude, true).unwrap();
    let agy_models = service.models(Provider::Antigravity, true).unwrap();
    println!(
        "CATALOGS: codex={} claude={} agy={}",
        codex_models.models.len(),
        claude_models.models.len(),
        agy_models.models.len()
    );
    assert!(codex_models.models.iter().any(|m| m.id == "gpt-6.1-terra"));
    assert!(codex_models.models.iter().any(|m| m.id == "gpt-6.2-sol"));
    assert!(claude_models.models.iter().any(|m| m.id == "claude-sonnet-5-5"));
    assert!(claude_models.models.iter().any(|m| m.id == "claude-haiku-5-5"));
    assert!(agy_models.models.iter().any(|m| m.id == "gemini-4-hydrogen"));

    // Distinct permissions per engine.
    service
        .save_permission_mode(Provider::Codex, &PermissionTarget::default(), Some("request-approval"))
        .unwrap();
    service
        .save_permission_mode(Provider::Claude, &PermissionTarget::default(), Some("acceptEdits"))
        .unwrap();
    service
        .save_permission_mode(Provider::Antigravity, &PermissionTarget::default(), Some("accept-edits"))
        .unwrap();

    let base_config = RoutingConfig {
        active_group_id: Some("real-default".into()),
        groups: vec![RoutingGroup {
            id: "real-default".into(),
            name: "实测默认路由组".into(),
            split_tasks: false,
            classifier: ClassifierConfig {
                provider: Some(Provider::Codex),
                model: Some("gpt-6.1-terra".into()),
                timeout_ms: 20_000,
            },
            rules: vec![
                RoutingRule {
                    id: "compact".into(),
                    kind: RoutingRuleKind::Event,
                    event: Some(RoutingEvent::CompactContext),
                    preset_id: Some("compact_context".into()),
                    label: "压缩上下文".into(),
                    description: "压缩当前会话上下文".into(),
                    provider: Provider::Codex,
                    model: "gpt-6.1-terra".into(),
                    enabled: true,
                },
                RoutingRule {
                    id: "hard".into(),
                    kind: RoutingRuleKind::Intent,
                    event: None,
                    preset_id: Some("hard_task".into()),
                    label: "难题".into(),
                    description: "方案设计、排查根因、需要协调多个文件的改动、架构重构或制定复杂计划；症状虽短但需要定位根因也归入难题".into(),
                    provider: Provider::Claude,
                    model: "claude-sonnet-5-5".into(),
                    enabled: true,
                },
                RoutingRule {
                    id: "ui_review".into(),
                    kind: RoutingRuleKind::Intent,
                    event: None,
                    preset_id: Some("custom-ui-review".into()),
                    label: "前端 UI 与视觉审查".into(),
                    description: "涉及前端界面设计、UI 文案建议、布局或视觉审查的任务".into(),
                    provider: Provider::Antigravity,
                    model: "gemini-4-hydrogen".into(),
                    enabled: true,
                },
                RoutingRule {
                    id: "simple".into(),
                    kind: RoutingRuleKind::Intent,
                    event: None,
                    preset_id: Some("simple_task".into()),
                    label: "简单任务".into(),
                    description: "快问快答、简单计算、范围明确的小改动或运行指定 shell 命令".into(),
                    provider: Provider::Codex,
                    model: "gpt-6.1-terra".into(),
                    enabled: true,
                },
            ],
        }],
        custom_intents: vec![CustomIntent {
            id: "custom-ui-review".into(),
            label: "前端 UI 与视觉审查".into(),
            description: "涉及前端界面设计、UI 文案建议、布局或视觉审查的任务".into(),
        }],
        ..Default::default()
    };
    service.save_routing_config(base_config.clone()).unwrap();

    let wait_real_turn = |run: &Arc<Run>, approve_all: bool| -> (Snapshot, usize) {
        let deadline = Instant::now() + Duration::from_secs(120);
        let mut approvals_handled = 0usize;
        let mut seen_approvals = HashSet::new();
        loop {
            let snap = run.snapshot();
            if approve_all
                && let Some(approval) = snap.approval.as_ref()
                && seen_approvals.insert(approval.id.clone())
            {
                println!("APPROVAL REQUESTED: title={} details={}", approval.title, engine::short(&approval.details, 160));
                if let Some(opt) = approval
                    .options
                    .iter()
                    .find(|o| o.kind == "allow_once" || o.id == "accept" || o.id == "allow")
                {
                    let _ = run.approve_option(&approval.id, &opt.id);
                } else {
                    let _ = run.approve(&approval.id, true);
                }
                approvals_handled += 1;
            }
            if snap.status != Status::Running {
                return (snap, approvals_handled);
            }
            assert!(Instant::now() < deadline, "real engine turn timed out: activity={}", snap.activity);
            std::thread::sleep(Duration::from_millis(100));
        }
    };

    // === ACCEPTANCE 1: Codex -> Claude Code -> Antigravity -> Codex (with tool + approval) ===
    // Turn 1 -> Codex (gpt-6.1-terra)
    let t1_req: TurnRequest = serde_json::from_value(serde_json::json!({
        "provider": "codex",
        "cwd": cwd,
        "model": "gpt-6.2-sol",
        "routing_enabled": true,
        "prompt": "简单算一下 17 * 23 等于多少，并按格式 NARO-CODE-<结果> 输出这个代号。只需一行回答。",
        "images": []
    }))
    .unwrap();
    let s1 = service.start(t1_req).unwrap();
    println!("TURN1 SUMMARY: provider={:?} model={:?} routing={:?}", s1.provider, s1.model, s1.routing);
    assert_eq!(s1.provider, Provider::Codex);
    assert_eq!(s1.model.as_deref(), Some("gpt-6.1-terra"));
    assert_eq!(s1.routing.as_ref().unwrap().outcome, RoutingOutcome::Matched);
    let conv_id = s1.conversation_id.clone();
    let (snap1, _) = wait_real_turn(&service.run(&s1.id).unwrap(), true);
    assert_eq!(snap1.status, Status::Complete, "Turn 1 error: {:?}", snap1.error);
    println!("TURN1 OUTPUT: {}", snap1.output.trim());
    assert!(snap1.output.contains("391"), "Turn 1 should compute 17*23=391");

    // Turn 2 -> Claude Code (claude-sonnet-5-5): hard multi-file design depending on Turn 1!
    let t2_req: TurnRequest = serde_json::from_value(serde_json::json!({
        "provider": "codex",
        "conversation_id": conv_id,
        "cwd": cwd,
        "model": "gpt-6.2-sol",
        "prompt": "基于上一轮生成的代号，帮我做一份跨 auth.rs、store.rs、router.rs 三个模块的故障排查与重构方案设计（分两步），标题里必须带上上一轮的完整代号。只需简明输出方案，不要修改文件。",
        "images": []
    }))
    .unwrap();
    let s2 = service.start(t2_req).unwrap();
    println!("TURN2 SUMMARY: provider={:?} model={:?} routing={:?}", s2.provider, s2.model, s2.routing);
    assert_eq!(s2.provider, Provider::Claude);
    assert_eq!(s2.model.as_deref(), Some("claude-sonnet-5-5"));
    assert_eq!(s2.routing.as_ref().unwrap().outcome, RoutingOutcome::Matched);
    let (snap2, _) = wait_real_turn(&service.run(&s2.id).unwrap(), true);
    assert_eq!(snap2.status, Status::Complete, "Turn 2 error: {:?}", snap2.error);
    println!("TURN2 OUTPUT: {}", engine::short(&snap2.output, 220));
    assert!(snap2.output.contains("NARO-CODE-391"), "Claude turn must preserve Turn 1 codename");

    // Turn 3 -> Antigravity (gemini-4-hydrogen): custom UI review intent depending on Turn 1 & 2!
    let t3_req: TurnRequest = serde_json::from_value(serde_json::json!({
        "provider": "codex",
        "conversation_id": conv_id,
        "cwd": cwd,
        "model": "gpt-6.2-sol",
        "prompt": "请从前端 UI 与视觉审查角度，为上一轮的两步重构方案给出 2 条简短的界面提示文案与排版审查建议，并在第一行明确复述我们前面定好的代号。",
        "images": []
    }))
    .unwrap();
    let s3 = service.start(t3_req).unwrap();
    println!("TURN3 SUMMARY: provider={:?} model={:?} routing={:?}", s3.provider, s3.model, s3.routing);
    assert_eq!(s3.provider, Provider::Antigravity);
    assert_eq!(s3.model.as_deref(), Some("gemini-4-hydrogen"));
    assert_eq!(s3.routing.as_ref().unwrap().outcome, RoutingOutcome::Matched);
    let (snap3, _) = wait_real_turn(&service.run(&s3.id).unwrap(), true);
    assert_eq!(snap3.status, Status::Complete, "Turn 3 error: {:?}", snap3.error);
    println!("TURN3 OUTPUT: {}", engine::short(&snap3.output, 220));
    assert!(snap3.output.contains("NARO-CODE-391"), "Antigravity turn must preserve codename");

    // Turn 4 -> Codex (gpt-6.1-terra) WITH TOOL CALL + APPROVAL!
    let t4_req: TurnRequest = serde_json::from_value(serde_json::json!({
        "provider": "codex",
        "conversation_id": conv_id,
        "cwd": cwd,
        "model": "gpt-6.2-sol",
        "prompt": "请立即在当前工作目录运行这条 shell 命令把前面定好的完整代号写入 token.txt 并读取确认：printf 'NARO-CODE-391\\n' > token.txt && cat token.txt",
        "images": []
    }))
    .unwrap();
    let s4 = service.start(t4_req).unwrap();
    println!("TURN4 SUMMARY: provider={:?} model={:?} routing={:?}", s4.provider, s4.model, s4.routing);
    assert_eq!(s4.provider, Provider::Codex);
    assert_eq!(s4.model.as_deref(), Some("gpt-6.1-terra"));
    assert_eq!(s4.routing.as_ref().unwrap().outcome, RoutingOutcome::Matched);
    let (snap4, approvals4) = wait_real_turn(&service.run(&s4.id).unwrap(), true);
    assert_eq!(snap4.status, Status::Complete, "Turn 4 error: {:?}", snap4.error);
    println!("TURN4 OUTPUT: {} | approvals={} | steps={}", engine::short(&snap4.output, 200), approvals4, snap4.work.steps.len());
    assert!(cwd.join("token.txt").is_file(), "Codex tool execution should create token.txt");
    let token_content = std::fs::read_to_string(cwd.join("token.txt")).unwrap();
    assert!(token_content.contains("NARO-CODE-391"));

    // === ACCEPTANCE 3: Timeout, NoMatch, TargetUnavailable, Routing OFF, Mid-run Rule Edit ===
    // 3a. Classifier Timeout (timeout_ms = 100ms) -> fallback to Codex gpt-6.2-sol
    let mut timeout_cfg = base_config.clone();
    timeout_cfg.groups[0].classifier.timeout_ms = 100;
    service.save_routing_config(timeout_cfg).unwrap();
    let t5_req: TurnRequest = serde_json::from_value(serde_json::json!({
        "provider": "codex",
        "conversation_id": conv_id,
        "cwd": cwd,
        "model": "gpt-6.2-sol",
        "prompt": "简单回答：1+1等于几？只答数字。",
        "images": []
    }))
    .unwrap();
    let s5 = service.start(t5_req).unwrap();
    println!("TURN5 (TIMEOUT) SUMMARY: provider={:?} model={:?} routing={:?}", s5.provider, s5.model, s5.routing);
    assert_eq!(s5.provider, Provider::Codex);
    assert_eq!(s5.model.as_deref(), Some("gpt-6.2-sol"));
    assert_eq!(s5.routing.as_ref().unwrap().outcome, RoutingOutcome::ClassifierTimeout);
    let (snap5, _) = wait_real_turn(&service.run(&s5.id).unwrap(), true);
    assert_eq!(snap5.status, Status::Complete);

    // 3b. NoMatch -> fallback to Codex gpt-6.2-sol
    let nomatch_cfg = RoutingConfig {
        active_group_id: Some("real-default".into()),
        groups: vec![RoutingGroup {
            id: "real-default".into(),
            name: "实测默认路由组".into(),
            split_tasks: false,
            classifier: base_config.groups[0].classifier.clone(),
            rules: vec![RoutingRule {
                id: "quantum_only".into(),
                kind: RoutingRuleKind::Intent,
                event: None,
                preset_id: None,
                label: "量子力学公式推导".into(),
                description: "仅当用户明确要求推导量子力学薛定谔方程或量子场论公式时匹配".into(),
                provider: Provider::Claude,
                model: "claude-sonnet-5-5".into(),
                enabled: true,
            }],
        }],
        custom_intents: vec![],
        ..Default::default()
    };
    service.save_routing_config(nomatch_cfg).unwrap();
    let t6_req: TurnRequest = serde_json::from_value(serde_json::json!({
        "provider": "codex",
        "conversation_id": conv_id,
        "cwd": cwd,
        "model": "gpt-6.2-sol",
        "prompt": "用三个字打个招呼。",
        "images": []
    }))
    .unwrap();
    let s6 = service.start(t6_req).unwrap();
    println!("TURN6 (NO_MATCH) SUMMARY: provider={:?} model={:?} routing={:?}", s6.provider, s6.model, s6.routing);
    assert_eq!(s6.provider, Provider::Codex);
    assert_eq!(s6.model.as_deref(), Some("gpt-6.2-sol"));
    assert_eq!(s6.routing.as_ref().unwrap().outcome, RoutingOutcome::NoMatch);
    let (snap6, _) = wait_real_turn(&service.run(&s6.id).unwrap(), true);
    assert_eq!(snap6.status, Status::Complete);

    // 3c. TargetUnavailable -> fallback to Codex gpt-6.2-sol
    let unavail_cfg = RoutingConfig {
        active_group_id: Some("real-default".into()),
        groups: vec![RoutingGroup {
            id: "real-default".into(),
            name: "实测默认路由组".into(),
            split_tasks: false,
            classifier: base_config.groups[0].classifier.clone(),
            rules: vec![RoutingRule {
                id: "simple_broken".into(),
                kind: RoutingRuleKind::Intent,
                event: None,
                preset_id: Some("simple_task".into()),
                label: "简单任务".into(),
                description: "快问快答或简单算术".into(),
                provider: Provider::Claude,
                model: "claude-retired-999".into(),
                enabled: true,
            }],
        }],
        custom_intents: vec![],
        ..Default::default()
    };
    service.save_routing_config(unavail_cfg).unwrap();
    let t7_req: TurnRequest = serde_json::from_value(serde_json::json!({
        "provider": "codex",
        "conversation_id": conv_id,
        "cwd": cwd,
        "model": "gpt-6.2-sol",
        "prompt": "2+2等于几？只答数字。",
        "images": []
    }))
    .unwrap();
    let s7 = service.start(t7_req).unwrap();
    println!("TURN7 (UNAVAILABLE) SUMMARY: provider={:?} model={:?} routing={:?}", s7.provider, s7.model, s7.routing);
    assert_eq!(s7.provider, Provider::Codex);
    assert_eq!(s7.model.as_deref(), Some("gpt-6.2-sol"));
    assert_eq!(s7.routing.as_ref().unwrap().outcome, RoutingOutcome::TargetUnavailable);
    let (snap7, _) = wait_real_turn(&service.run(&s7.id).unwrap(), true);
    assert_eq!(snap7.status, Status::Complete);

    // 3d. Mid-run rule edit: start Turn 8 on Codex (gpt-6.1-terra), queue Turn 9, edit rule to Claude Haiku 5.5 mid-run!
    service.save_routing_config(base_config.clone()).unwrap();
    let t8_req: TurnRequest = serde_json::from_value(serde_json::json!({
        "provider": "codex",
        "conversation_id": conv_id,
        "cwd": cwd,
        "model": "gpt-6.2-sol",
        "prompt": "运行指定 shell 命令：printf 'step8\\n' > step8.txt && cat step8.txt",
        "images": []
    }))
    .unwrap();
    let s8 = service.start(t8_req).unwrap();
    assert_eq!(s8.provider, Provider::Codex);
    assert_eq!(s8.model.as_deref(), Some("gpt-6.1-terra"));
    let run8 = service.run(&s8.id).unwrap();
    // Queue Turn 9 right away while Turn 8 is running, then edit `simple` rule to Claude Haiku 5.5!
    run8.follow_up(FollowUpRequest {
        mode: SendMode::Queue,
        provider: Some(Provider::Codex),
        client_message_id: Some(uuid::Uuid::new_v4()),
        prompt: "简单算一下 3 + 5 等于几？只答数字。".into(),
        options: Some(ModelOptions {
            model: Some("gpt-6.2-sol".into()),
            reasoning_effort: None,
            fast_mode: None,
            permission_mode: None,
            approval_policy: None,
            collaboration_mode: None,
        }),
        routing_enabled: Some(true),
        routing_mode: None,
        routing_group_id: None,
        images: vec![],
        conversation_reference_ids: Vec::new(),
    })
    .unwrap();
    let mut edited_cfg = base_config.clone();
    edited_cfg.groups[0].rules[3].provider = Provider::Claude;
    edited_cfg.groups[0].rules[3].model = "claude-haiku-5-5".into();
    service.save_routing_config(edited_cfg).unwrap();
    let (snap8, _) = wait_real_turn(&run8, true);
    assert_eq!(snap8.status, Status::Complete, "Turn 8/9 error: {:?}", snap8.error);
    println!(
        "TURN8+9: initial={:?}/{:?} followup={:?}/{:?} routing={:?}",
        snap8.initial_provider,
        snap8.initial_model,
        snap8.follow_ups[0].provider,
        snap8.follow_ups[0].model,
        snap8.follow_ups[0].routing
    );
    assert_eq!(snap8.initial_provider, Some(Provider::Codex));
    assert_eq!(snap8.follow_ups[0].provider, Some(Provider::Claude));
    assert_eq!(snap8.follow_ups[0].model.as_deref(), Some("claude-haiku-5-5"));

    // 3e. Routing OFF -> runs on default Codex gpt-6.2-sol without classifier
    let t10_req: TurnRequest = serde_json::from_value(serde_json::json!({
        "provider": "codex",
        "conversation_id": conv_id,
        "cwd": cwd,
        "model": "gpt-6.2-sol",
        "routing_enabled": false,
        "prompt": "用一句话复述我们最初定好的代号。",
        "images": []
    }))
    .unwrap();
    let s10 = service.start(t10_req).unwrap();
    println!("TURN10 (OFF) SUMMARY: provider={:?} model={:?} routing={:?}", s10.provider, s10.model, s10.routing);
    assert_eq!(s10.provider, Provider::Codex);
    assert_eq!(s10.model.as_deref(), Some("gpt-6.2-sol"));
    assert!(s10.routing.is_none());
    let (snap10, _) = wait_real_turn(&service.run(&s10.id).unwrap(), true);
    assert_eq!(snap10.status, Status::Complete);
    assert!(snap10.output.contains("NARO-CODE-391"));

    // Final transcript audit
    let transcript = service.transcript(&conv_id, true).unwrap();
    let assistants: Vec<&Message> = transcript.messages.iter().filter(|m| m.role == Role::Assistant).collect();
    println!("FINAL TRANSCRIPT ASSISTANT TURNS: {}", assistants.len());
    for (idx, msg) in assistants.iter().enumerate() {
        println!(
            "  Turn {}: provider={:?} model={:?} outcome={:?} rule={:?} classify_ms={:?} usage={:?}",
            idx + 1,
            msg.provider,
            msg.model,
            msg.routing.as_ref().map(|r| r.outcome),
            msg.routing.as_ref().and_then(|r| r.rule_label.as_deref()),
            msg.routing.as_ref().and_then(|r| r.classifier_duration_ms),
            msg.routing.as_ref().and_then(|r| r.classifier_usage.as_ref()),
        );
    }
    assert_eq!(assistants.len(), 10);
    assert_eq!(assistants[0].provider, Some(Provider::Codex));
    assert_eq!(assistants[1].provider, Some(Provider::Claude));
    assert_eq!(assistants[2].provider, Some(Provider::Antigravity));
    assert_eq!(assistants[3].provider, Some(Provider::Codex));
    assert_eq!(assistants[7].provider, Some(Provider::Codex));
    assert_eq!(assistants[8].provider, Some(Provider::Claude));
    assert_eq!(assistants[9].provider, Some(Provider::Codex));
    assert!(assistants[9].routing.is_none());
}
