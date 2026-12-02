use super::*;
use crate::engine::work::Step;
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
            provider: Provider::Claude,
            active_provider: None,
            session_id: None,
            title: "Test".into(),
            model: None,
        },
        initial_provider: None,
        initial_model: None,
        status: Status::Running,
        prompt: "Original prompt".into(),
        output: "Original reply".into(),
        draft: String::new(),
        work: Work::default(),
        images: vec![],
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
    }
}

fn follow_up(id: &str, mode: SendMode) -> FollowUp {
    FollowUp {
        id: id.into(),
        client_message_id: None,
        provider: None,
        model: None,
        mode,
        delivery: Delivery::Sent,
        prompt: id.into(),
        output: format!("Reply to {id}"),
        work: Work::default(),
        images: vec![],
        local_files: vec![],
        image_start: 0,
        options: None,
        origin_client_id: None,
        error: None,
    }
}

fn test_run(cwd: PathBuf) -> Run {
    Run {
        workspace: workspace::Workspace::default(),
        helper_lease_id: None,
        helper_run: false,
        collaboration_id: None,
        collaborations: Default::default(),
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
    let database = directory.path().join("attention.sqlite3");
    let open = || {
        let service = Service::default();
        let connection = rusqlite::Connection::open(&database).unwrap();
        attention::init(&connection).unwrap();
        *service.0.attention.lock().unwrap() = Some(connection);
        service
    };
    let mut result = snapshot();
    let session = "session-a";
    result.run.session_id = Some(session.into());
    result.status = Status::Complete;
    let service = open();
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
        panic!("expected one session with unread results");
    };
    assert_eq!(item.session_id.as_deref(), Some(session));
    assert_eq!(item.unread_reply.as_deref(), Some("new-reply"));
    assert_eq!(item.unread_error.as_ref().unwrap().message, "CLI timed out");
    let read = AttentionRead {
        unread_reply: Some(first_reply),
        unread_error: Some("failure".into()),
    };
    service
        .acknowledge_attention(Provider::Codex, session, &read)
        .unwrap();
    assert!(service.activity().attention[0].unread_error.is_some());
    service
        .acknowledge_attention(Provider::Claude, session, &read)
        .unwrap();
    let activity = service.activity();
    assert_eq!(activity.attention[0].unread_reply.as_deref(), Some("new-reply"));
    assert!(activity.attention[0].unread_error.is_none());
    service
        .acknowledge_attention(
            Provider::Claude,
            session,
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
    attention::init(&connection).unwrap();
    *service.0.attention.lock().unwrap() = Some(connection);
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
        });
    }
    service.0.runs.lock().unwrap().insert(id.clone(), run.clone());
    let attention = service.activity().attention.pop().unwrap();
    assert!(attention.session_id.is_none());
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
    assert_eq!(activity.attention[0].unread_error.as_ref().unwrap().run_id, id);
    service.acknowledge_run_attention(&id, &read).unwrap();
    assert!(service.activity().attention.is_empty());
}

#[test]
fn run_activity_status_tracks_pending_input_without_exposing_contents() {
    let run = test_run(PathBuf::new());
    let activity = || serde_json::to_value(run.activity_status()).unwrap();
    assert_eq!(
        activity(),
        serde_json::json!({
            "id": "run",
            "session_id": null,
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
        });
        state.info.run.session_id = Some("session".into());
    }
    assert_eq!(
        activity(),
        serde_json::json!({
            "id": "run",
            "session_id": "session",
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
fn helper_service_rejects_unknown_permissions_before_launch() {
    let directory = tempfile::tempdir().unwrap();
    let service = Service::default();
    for provider in [Provider::Claude, Provider::Codex] {
        let mut request = helper_request(directory.path(), provider);
        request.options.permission_mode = Some("totally-unknown-mode".into());
        let error = service
            .start_collaboration_helper(request, Some("not-acquired"), None)
            .unwrap_err();
        assert!(!error.contains("not-acquired"), "must fail before lease/CLI: {error}");
        assert!(service.0.runs.lock().unwrap().is_empty());
    }
}

#[test]
fn live_snapshot_serializes_active_provider_once() {
    let mut snapshot = snapshot();
    snapshot.run.active_provider = Some(Provider::Antigravity);
    let wire = serde_json::to_string(&snapshot).unwrap();
    assert_eq!(wire.matches("\"active_provider\"").count(), 1);
    let decoded: Snapshot = serde_json::from_str(&wire).unwrap();
    assert_eq!(decoded.run.provider, Provider::Claude);
    assert_eq!(decoded.run.active_provider, Some(Provider::Antigravity));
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
    assert!(
        service
            .start_collaboration_helper(
                helper_request(directory.path(), Provider::Codex),
                Some("missing"),
                None
            )
            .unwrap_err()
            .contains("missing")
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
                images: vec![]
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
    });
    member.approve_option("approval", "session").unwrap();
    assert_eq!(selected.lock().unwrap().as_deref(), Some("session"));
}

/// Run the real Service/native adapters against a local protocol fixture in a
/// child test process. No global env mutation, account access or model requests.
#[cfg(unix)]
#[test]
fn helper_member_options_reach_native_protocols_without_changing_ordinary_defaults() {
    const PROBE: &str = "NAROLINK_TEST_MEMBER_OPTIONS";
    if let Some(root) = std::env::var_os(PROBE).map(PathBuf::from) {
        check_helper_member_protocols(&root);
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().canonicalize().unwrap();
    let native = root.join("native");
    std::fs::create_dir(&native).unwrap();
    std::fs::create_dir(root.join("source")).unwrap();
    std::fs::write(
        native.join("models_cache.json"),
        r#"{"models":[{"slug":"fixture-model","tool_mode":"code","multi_agent_version":"v2"}]}"#,
    )
    .unwrap();
    for name in ["claude.mjs", "codex.mjs", "antigravity.mjs"] {
        std::fs::write(root.join(name), MEMBER_OPTIONS_CLI).unwrap();
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "service::tests::helper_member_options_reach_native_protocols_without_changing_ordinary_defaults",
            "--nocapture",
        ])
        .env(PROBE, &root)
        .env("HOME", &root)
        .env("NAROLINK_STATE_DIR", root.join("state"))
        .env("CLAUDE_CONFIG_DIR", &native)
        .env("CODEX_HOME", &native)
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
const MEMBER_OPTIONS_CLI: &str = r#"
import {createInterface} from 'node:readline';
import {appendFileSync} from 'node:fs';
import {randomUUID} from 'node:crypto';
const args = process.argv.slice(2);
const provider = args.includes('app-server') ? 'codex' : args.includes('acp') ? 'antigravity' : 'claude';
const log = value => appendFileSync(process.env.CODEX_HOME + '/protocol.jsonl', JSON.stringify({provider,...value}) + '\n');
const send = value => process.stdout.write(JSON.stringify(value) + '\n');
const rpc = (frame, result) => send({id:frame.id,result});
const notify = (method, params) => send({method,params});
const arg = name => args[args.indexOf(name) + 1];
log({args, cwd: process.cwd()});
if (args.includes('--version')) {
  console.log(process.argv[1].endsWith('/codex.mjs') ? 'codex-cli 0.169.0 (MOCK)' : '2.1.325 (MOCK)');
  process.exit(0);
}
if (args.includes('agents')) { console.log('[]'); process.exit(0); }
let sid = args.includes('--resume') ? arg('--resume') : randomUUID();
let opened;
const finish = () => {
  if (provider === 'claude') send({type:'result',subtype:'success',result:'fixture complete',session_id:sid});
  else {
    notify('item/completed',{threadId:sid,item:{id:'answer',type:'agentMessage',text:'fixture complete'}});
    notify('turn/completed',{threadId:sid,turn:{id:'fixture-turn',status:'completed'}});
  }
};
const configOptions = [
  {id:'model',category:'model',currentValue:'fixture-model',options:[{value:'fixture-model',name:'Fixture'}]},
  {id:'effort',category:'thought_level',currentValue:'low',options:[{value:'high',name:'High'}]},
  {id:'speed',category:'speed',currentValue:'standard',options:[{value:'fast',name:'Fast'},{value:'standard',name:'Standard'}]},
  {id:'mode',category:'mode',currentValue:'default',options:[{value:'default',name:'Default'},{value:'accept-edits',name:'Accept edits'}]},
];
for await (const line of createInterface({input:process.stdin})) {
  const frame = JSON.parse(line), p = frame.params || {};
  log({frame});
  if (provider === 'claude') {
    if (frame.type === 'control_request') send({type:'control_response',response:{subtype:'success',request_id:frame.request_id,response:{}}});
    if (frame.type === 'user') {
      send({type:'system',subtype:'init',session_id:sid,model:'fixture-reported-model',tools:[],permissionMode:arg('--permission-mode')});
      if (frame.message.content[0].text.includes('request approval')) {
        send({type:'control_request',request_id:'fixture-approval',request:{subtype:'can_use_tool',tool_name:'Edit',input:{file_path:'fixture.txt'}}});
      } else finish();
    }
    if (frame.type === 'control_response') finish();
    continue;
  }
  if (!frame.method && frame.id === 'fixture-approval') { finish(); continue; }
  switch (frame.method) {
    case 'initialize': rpc(frame,{protocolVersion:1}); break;
    case 'config/read': rpc(frame,{config:{}}); break;
    case 'project/list': rpc(frame,{data:[]}); break;
    case 'thread/start': case 'thread/resume':
      sid = p.threadId || sid;
      opened = {thread:{id:sid,model:'fixture-model'},model:'fixture-model',approvalPolicy:p.approvalPolicy,
        sandbox:{type:p.sandbox === 'read-only' ? 'readOnly' : 'workspaceWrite'}};
      rpc(frame,opened); break;
    case 'turn/start':
      rpc(frame,{turn:{id:'fixture-turn'}});
      if (p.input.some(x => x.text?.includes('request approval'))) {
        send({id:'fixture-approval',method:'item/commandExecution/requestApproval',params:{threadId:sid,
          turnId:'fixture-turn',command:'fixture command',availableDecisions:['acceptForSession','accept','decline']}});
      } else finish();
      break;
    case 'session/new': case 'session/resume':
      sid = p.sessionId || sid;
      rpc(frame,{sessionId:sid,configOptions}); break;
    case 'session/set_config_option':
      configOptions.find(x => x.id === p.configId).currentValue = p.value;
      rpc(frame,{configOptions}); break;
    case 'session/prompt': rpc(frame,{stopReason:'end_turn'}); break;
    default: if (frame.id !== undefined) rpc(frame,{});
  }
}
"#;

#[cfg(unix)]
fn check_helper_member_protocols(root: &Path) {
    let cwd = root.join("source");
    let log_path = root.join("native/protocol.jsonl");
    let read_log = || -> Vec<Value> {
        std::fs::read_to_string(&log_path)
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    };
    let service = Service::default();
    service.acquire_helper_workspace(&cwd, "helper").unwrap();
    // Materials tests exercise the existing inherited sandbox, never replace it.
    let materials_available = engine::materials_only_supported();
    for provider in Provider::ALL {
        let modes: &[Option<&str>] = match provider {
            Provider::Claude => &[None, Some("manual"), Some("acceptEdits"), Some("dontAsk")],
            Provider::Codex => &[None, Some("request-approval")],
            Provider::Antigravity => &[None, Some("default"), Some("accept-edits")],
        };
        for materials in [false, true] {
            if materials && (provider == Provider::Antigravity || !materials_available) {
                continue;
            }
            for &selected in modes {
                let mut request = helper_request(&cwd, provider);
                request.materials_only = materials;
                request.options.model = Some("fixture-model".into());
                request.options.reasoning_effort = Some("high".into());
                request.options.fast_mode = Some(true);
                request.options.permission_mode = selected.map(str::to_owned);
                // Even conflicting supplied approval policy must not expand the
                // helper's host-owned native approval boundary.
                request.options.approval_policy =
                    (provider == Provider::Codex).then(|| "never".into());
                let asks =
                    !materials && matches!(selected, Some("acceptEdits" | "request-approval"));
                if asks {
                    request.prompt = "request approval".into();
                }
                let start = read_log().len();
                let summary = service
                    .start_collaboration_helper(request, Some("helper"), None)
                    .unwrap();
                let run = service.run(&summary.id).unwrap();
                wait_for_fixture_turn(&run, asks);
                let log = read_log();
                let entries = &log[start..];
                match provider {
                    Provider::Claude => {
                        let args = entries
                            .iter()
                            .filter_map(|row| row["args"].as_array())
                            .find(|args| args.iter().any(|v| v == "--permission-mode"))
                            .unwrap();
                        let arg =
                            |name: &str| &args[args.iter().position(|v| v == name).unwrap() + 1];
                        assert_eq!(
                            arg("--permission-mode"),
                            if materials {
                                "dontAsk"
                            } else {
                                selected.unwrap_or("manual")
                            }
                        );
                        assert_eq!(arg("--model"), "fixture-model");
                        assert_eq!(arg("--effort"), "high");
                        let settings: Value =
                            serde_json::from_str(arg("--settings").as_str().unwrap()).unwrap();
                        assert_eq!(settings["fastMode"], true);
                        if materials {
                            assert_eq!(arg("--tools"), "");
                        }
                        if asks {
                            let reply = entries
                                .iter()
                                .find(|v| v["frame"]["type"] == "control_response")
                                .unwrap();
                            assert_eq!(reply["frame"]["response"]["response"]["behavior"], "allow");
                            assert!(
                                reply["frame"]["response"]["response"]
                                    .get("updatedPermissions")
                                    .is_none()
                            );
                        }
                    }
                    Provider::Codex => {
                        for method in ["thread/start", "turn/start"] {
                            let p = entries
                                .iter()
                                .find(|v| v["frame"]["method"] == method)
                                .unwrap()["frame"]["params"]
                                .clone();
                            assert_eq!(p["model"], "fixture-model");
                            if selected == Some("request-approval") && !materials {
                                assert_eq!(p["approvalPolicy"], "on-request");
                            } else if materials {
                                assert_eq!(p["approvalPolicy"], "never");
                            }
                            if method == "thread/start" {
                                assert_eq!(
                                    p["sandbox"],
                                    if materials {
                                        "read-only"
                                    } else {
                                        "workspace-write"
                                    }
                                );
                            } else {
                                assert_eq!(p["effort"], "high");
                                assert_eq!(p["serviceTier"], "priority");
                                assert_eq!(
                                    p["sandboxPolicy"]["type"],
                                    if materials {
                                        "readOnly"
                                    } else {
                                        "workspaceWrite"
                                    }
                                );
                            }
                            if !materials && selected == Some("request-approval") {
                                assert_eq!(p["approvalsReviewer"], "user");
                            }
                        }
                        if asks {
                            let reply = entries
                                .iter()
                                .find(|v| v["frame"]["id"] == "fixture-approval")
                                .unwrap();
                            assert_eq!(reply["frame"]["result"]["decision"], "accept");
                        }
                    }
                    Provider::Antigravity => {
                        for (id, value) in [("effort", "high"), ("speed", "fast")] {
                            assert!(
                                entries
                                    .iter()
                                    .any(|v| v["frame"]["method"] == "session/set_config_option"
                                        && v["frame"]["params"]["configId"] == id
                                        && v["frame"]["params"]["value"] == value)
                            );
                        }
                        let expected = selected.unwrap_or("default");
                        let mode = entries.iter().find(|v| {
                            v["frame"]["method"] == "session/set_config_option"
                                && v["frame"]["params"]["configId"] == "mode"
                        });
                        if expected != "default" {
                            assert_eq!(mode.unwrap()["frame"]["params"]["value"], expected);
                        }
                    }
                }
            }
        }
    }
    service.release_helper_workspace("helper").unwrap();
    // Plain sessions keep None/default options; helper starts resolve their own native approval ceiling.
    for provider in Provider::ALL {
        let start = read_log().len();
        let session_id = uuid::Uuid::new_v4().to_string();
        service.0.recent_sessions.lock().unwrap().insert(
            (provider, session_id.clone()),
            Session {
                provider,
                id: session_id.clone(),
                title: "existing fixture session".into(),
                named: true,
                cwd: cwd.clone(),
                project_id: None,
                model: None,
                updated: 0,
                preview: None,
                rollout: Some(root.join("native/rollout.jsonl")),
                conversation_id: None,
                active_provider: None,
                linked_providers: Vec::new(),
                bindings: Default::default(),
                worktree: None,
            },
        );
        let mut request = helper_request(&cwd, provider);
        request.session_id = Some(session_id);
        let summary = service.start(request).unwrap();
        let run = service.run(&summary.id).unwrap();
        wait_for_fixture_turn(&run, false);
        let log = read_log();
        let entries = &log[start..];
        assert!(run.view.lock().unwrap().composer_permission.is_none());
        match provider {
            Provider::Claude => {
                let args = entries
                    .iter()
                    .filter_map(|v| v["args"].as_array())
                    .find(|args| args.iter().any(|v| v == "--permission-mode"))
                    .unwrap();
                let pos = args.iter().position(|v| v == "--permission-mode").unwrap();
                assert_eq!(args[pos + 1], "manual");
                assert!(!args.iter().any(|v| v == "--effort" || v == "--model"));
            }
            Provider::Codex => {
                let p = &entries
                    .iter()
                    .find(|v| v["frame"]["method"] == "turn/start")
                    .unwrap()["frame"]["params"];
                assert_eq!(p["approvalPolicy"], "never");
                assert!(p.get("approvalsReviewer").is_none());
                assert!(p.get("effort").is_none());
                assert!(p.get("serviceTier").is_none());
            }
            Provider::Antigravity => assert!(
                !entries
                    .iter()
                    .any(|v| v["frame"]["method"] == "session/set_config_option")
            ),
        }
    }
}

#[cfg(unix)]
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

#[test]
fn native_session_cwd_and_additional_roots_cannot_bypass_helper_lease() {
    let root = tempfile::tempdir().unwrap();
    let leased = root.path().join("leased");
    let elsewhere = root.path().join("elsewhere");
    std::fs::create_dir(&leased).unwrap();
    std::fs::create_dir(&elsewhere).unwrap();
    let service = Service::default();
    service.acquire_helper_workspace(&leased, "helper").unwrap();
    let session = Session {
        provider: Provider::Antigravity,
        id: "native-member".into(),
        title: "member".into(),
        named: false,
        cwd: leased.clone(),
        project_id: None,
        model: None,
        updated: 0,
        preview: None,
        rollout: None,
        conversation_id: None,
        active_provider: None,
        linked_providers: Vec::new(),
        bindings: Default::default(),
        worktree: None,
    };
    service
        .0
        .recent_sessions
        .lock()
        .unwrap()
        .insert((session.provider, session.id.clone()), session.clone());
    let mut request = helper_request(&elsewhere, session.provider);
    request.session_id = Some(session.id.clone());
    assert!(service.start(request).unwrap_err().contains("leased"));
    let mut request = helper_request(&elsewhere, Provider::Codex);
    request.additional_directories.push(leased.clone());
    assert!(service.start(request).unwrap_err().contains("leased"));
    let mut request = helper_request(&elsewhere, session.provider);
    request.session_id = Some(session.id);
    assert!(
        service
            .start_collaboration_helper(request, Some("helper"), None)
            .unwrap_err()
            .contains("different workspace")
    );
}

#[cfg(unix)]
#[test]
fn multi_engine_switch_queue_permissions_retry_dedup_and_restart_recovery() {
    const PROBE: &str = "NAROLINK_MULTI_ENGINE_TEST_ROOT";
    if let Ok(root) = std::env::var(PROBE) {
        run_multi_engine_acceptance(Path::new(&root));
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
        .args([
            "--exact",
            "service::tests::multi_engine_switch_queue_permissions_retry_dedup_and_restart_recovery",
            "--nocapture",
        ])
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
const MULTI_ENGINE_TEST_CLI: &str = r#"#!/usr/bin/env node
import {createInterface} from 'node:readline';
import {appendFileSync, mkdirSync, writeFileSync} from 'node:fs';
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
      send({type:'system',subtype:'init',session_id:sid,model:arg('--model') || 'claude-sonnet-4-6',tools:[],permissionMode:arg('--permission-mode')});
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
    case 'session/set_config_option':
      configOptions.find(x => x.id === p.configId).currentValue = p.value;
      rpc(frame,{configOptions});
      break;
    case 'session/prompt': {
      const text = (p.prompt || []).map(x => x.text || '').join('\n');
      notify('session/update',{sessionId:sid,update:{sessionUpdate:'agent_message_chunk',content:{type:'text',text:'agy reply: ' + text.slice(-40)}}});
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
                session_id: None,
                run_id: None,
            },
            Some("request-approval"),
        )
        .unwrap();
    service
        .save_permission_mode(
            Provider::Claude,
            &PermissionTarget {
                session_id: None,
                run_id: None,
            },
            Some("acceptEdits"),
        )
        .unwrap();
    service
        .save_permission_mode(
            Provider::Antigravity,
            &PermissionTarget {
                session_id: None,
                run_id: None,
            },
            Some("accept-edits"),
        )
        .unwrap();

    // Seed an existing Codex historical session (with changes & verification evidence).
    let codex_sid = "codex-existing-1".to_owned();
    let existing = Session {
        provider: Provider::Codex,
        id: codex_sid.clone(),
        title: "Refactor auth middleware".into(),
        named: true,
        cwd: cwd.clone(),
        project_id: Some("proj-auth".into()),
        model: Some("gpt-5.4".into()),
        updated: 1_700_000_000,
        preview: Some("Fix token refresh bug".into()),
        rollout: None,
        conversation_id: None,
        active_provider: None,
        linked_providers: Vec::new(),
        bindings: Default::default(),
        worktree: None,
    };
    service
        .0
        .recent_sessions
        .lock()
        .unwrap()
        .insert((Provider::Codex, codex_sid.clone()), existing.clone());
    let mut turn1_work = Work::default();
    turn1_work.changes.push(crate::engine::work::FileChange {
        path: "src/auth.rs".into(),
        added: 12,
        removed: 3,
        diff: String::new(),
        truncated: false,
    });
    turn1_work.steps.push(crate::engine::work::Step {
        id: "cmd-initial".into(),
        kind: StepKind::Command,
        status: StepStatus::Complete,
        after: None,
        text_offset: None,
        text: "cargo test auth".into(),
        exit_code: Some(0),
        operation: None,
    });
    turn1_work.plan.push(crate::engine::work::PlanStep {
        step: "Add edge-case tests".into(),
        status: "pending".into(),
    });
    let mut msg1_user = crate::engine::Message::new(Role::User, "Fix token refresh bug and keep backward compat".into());
    msg1_user.provider = Some(Provider::Codex);
    let mut msg1_asst = crate::engine::Message::new(Role::Assistant, "Updated src/auth.rs and ran cargo test auth.".into());
    msg1_asst.provider = Some(Provider::Codex);
    msg1_asst.model = Some("gpt-5.4".into());
    msg1_asst.work = turn1_work;
    service.0.transcripts.lock().unwrap().insert(
        (Provider::Codex, codex_sid.clone()),
        (
            Instant::now(),
            Transcript {
                messages: vec![msg1_user, msg1_asst],
                agents: None,
                model: Some("gpt-5.4".into()),
                warning: None,
                revision: None,
            },
        ),
    );

    // 1. Switch existing Codex session -> Claude Code (first switch).
    let claude_msg_id = uuid::Uuid::new_v4();
    let req_claude: TurnRequest = serde_json::from_value(serde_json::json!({
        "provider": "claude",
        "conversation_provider": "codex",
        "conversation_session_id": codex_sid,
        "client_message_id": claude_msg_id,
        "cwd": cwd,
        "model": "claude-sonnet-4-6",
        "prompt": "Now add edge-case tests",
        "images": []
    }))
    .unwrap();
    let summary_claude = service.start(req_claude.clone()).unwrap();
    assert_eq!(summary_claude.provider, Provider::Codex);
    assert_eq!(summary_claude.active_provider, Some(Provider::Claude));
    assert_eq!(summary_claude.session_id.as_deref(), Some(codex_sid.as_str()));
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

    // Verify conversation bindings & single sidebar record (secondary Claude session hidden!).
    let conv_session = service.session(Provider::Codex, &codex_sid).unwrap();
    assert_eq!(conv_session.active_provider, Some(Provider::Claude));
    assert_eq!(conv_session.project_id.as_deref(), Some("proj-auth"));
    let claude_native_sid = conv_session.bindings.get(&Provider::Claude).unwrap().clone();
    let claude_inv = service.inventory(Provider::Claude, true).unwrap();
    assert!(
        !claude_inv.sessions.iter().any(|s| s.id == claude_native_sid),
        "secondary bound Claude session must not duplicate sidebar"
    );

    // 2. Switch back to Codex (WAIT_APPROVAL) and while running queue Antigravity + Claude Code!
    let log_before_codex = read_log().len();
    let req_codex: TurnRequest = serde_json::from_value(serde_json::json!({
        "provider": "codex",
        "conversation_provider": "codex",
        "conversation_session_id": codex_sid,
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
            images: vec![],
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
            images: vec![],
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
            images: vec![],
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
    let restored_session = restarted.session(Provider::Codex, &codex_sid).unwrap();
    assert_eq!(restored_session.bindings.len(), 3);
    assert_eq!(
        restored_session.bindings.get(&Provider::Claude).map(String::as_str),
        Some(claude_native_sid.as_str())
    );
    let agy_native_sid = restored_session
        .bindings
        .get(&Provider::Antigravity)
        .unwrap()
        .clone();
    let transcript = restarted.transcript(&restored_session, true).unwrap();
    let cached = restarted.cached_transcript(Provider::Codex, &codex_sid).unwrap();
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

    // Continuing on Antigravity after restart resumes the persisted agy_native_sid!
    let log_before_restart_agy = read_log().len();
    let req_agy_resume: TurnRequest = serde_json::from_value(serde_json::json!({
        "provider": "antigravity",
        "conversation_provider": "codex",
        "conversation_session_id": codex_sid,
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
    let updated = restarted.transcript(&restored_session, false).unwrap();
    assert_ne!(updated.revision, cached.revision);
    assert_eq!(updated.messages.len(), cached.messages.len() + 2);
    let log_restart = &read_log()[log_before_restart_agy..];
    assert!(log_restart.iter().any(|row| {
        row["provider"] == "antigravity"
            && row["frame"]["method"] == "session/resume"
            && row["frame"]["params"]["sessionId"] == agy_native_sid
    }));

    // 4. Worktree continuity: existing Claude Code worktree session -> switch to Codex runs in same worktree cwd & preserves worktree after restart.
    let wt_cwd = root.join("worktrees/feat-auth");
    std::fs::create_dir_all(&wt_cwd).unwrap();
    let claude_wt_sid = "claude-wt-existing-1".to_owned();
    let wt_session = Session {
        provider: Provider::Claude,
        id: claude_wt_sid.clone(),
        title: "Worktree refactor".into(),
        named: true,
        cwd: wt_cwd.clone(),
        project_id: Some("proj-auth".into()),
        model: Some("claude-sonnet-4-6".into()),
        updated: 1_700_000_100,
        preview: Some("Initial worktree change".into()),
        rollout: None,
        conversation_id: None,
        active_provider: None,
        linked_providers: Vec::new(),
        bindings: Default::default(),
        worktree: Some("feat-auth".into()),
    };
    restarted
        .0
        .recent_sessions
        .lock()
        .unwrap()
        .insert((Provider::Claude, claude_wt_sid.clone()), wt_session);
    let mut wt_u = crate::engine::Message::new(Role::User, "Work inside feat-auth worktree".into());
    wt_u.provider = Some(Provider::Claude);
    let mut wt_a = crate::engine::Message::new(Role::Assistant, "Updated worktree files.".into());
    wt_a.provider = Some(Provider::Claude);
    wt_a.model = Some("claude-sonnet-4-6".into());
    restarted.0.transcripts.lock().unwrap().insert(
        (Provider::Claude, claude_wt_sid.clone()),
        (
            Instant::now(),
            Transcript {
                messages: vec![wt_u, wt_a],
                agents: None,
                model: Some("claude-sonnet-4-6".into()),
                warning: None,
                revision: None,
            },
        ),
    );
    let log_before_wt = read_log().len();
    let req_wt_codex: TurnRequest = serde_json::from_value(serde_json::json!({
        "provider": "codex",
        "conversation_provider": "claude",
        "conversation_session_id": claude_wt_sid,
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
    let restored_wt = restarted2.session(Provider::Claude, &claude_wt_sid).unwrap();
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
    let agy_root_sid = run_agy0.snapshot().run.session_id.expect("antigravity session id");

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
    let image = crate::engine::attachments::ImageAttachment::from_bytes(
        "diagram.png",
        &png_bytes,
    )
    .unwrap();
    let retry_cmid = uuid::Uuid::new_v4();
    let req_fail_then_retry: TurnRequest = serde_json::from_value(serde_json::json!({
        "provider": "claude",
        "conversation_provider": "antigravity",
        "conversation_session_id": agy_root_sid,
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
    let agy_session = restarted2.session(Provider::Antigravity, &agy_root_sid).unwrap();
    let agy_transcript = restarted2.transcript(&agy_session, true).unwrap();
    assert!(
        agy_transcript
            .messages
            .iter()
            .any(|m| m.role == Role::User && m.text.contains("Inspect this screenshot") && !m.attachments.is_empty()),
        "retried turn should preserve attached image in unified transcript"
    );
}
