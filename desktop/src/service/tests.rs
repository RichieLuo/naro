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
            session_id: None,
            title: "Test".into(),
            model: None,
        },
        status: Status::Running,
        prompt: "Original prompt".into(),
        output: "Original reply".into(),
        draft: String::new(),
        work: Work::default(),
        images: vec![],
        local_files: vec![],
        activity: String::new(),
        active_permission_mode: None,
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
            finished: None,
        }),
        cancel: AtomicBool::new(false),
        revision: watch::Sender::new(RunRevision::default()),
    }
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
