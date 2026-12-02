use super::*;

#[test]
fn remembered_usage_skips_fresh_reopens_and_survives_a_failed_refresh() {
    let mut usage = UsageData::default();
    assert!(usage.start(false));
    assert!(!usage.start(false));
    usage.finish(Ok(42));
    assert!(!usage.start(false));
    assert!(usage.start(true));
    assert_eq!(usage.value, Some(42));
    assert!(!usage.start(true));
    usage.finish(Err("Connection interrupted".into()));
    assert_eq!(usage.value, Some(42));
    assert_eq!(usage.error.as_deref(), Some("Connection interrupted"));
    usage.updated = Some(Instant::now() - Duration::from_secs(31));
    assert!(usage.start(false));
    usage.finish(Ok(43));
    assert_eq!(usage.value, Some(43));
    assert!(usage.error.is_none());
}

#[test]
fn visible_attention_read_only_acknowledges_the_displayed_outcome() {
    let mut view = View::new(Provider::Codex);
    view.history_attention_reply = Some("previous-reply".into());
    view.attention_error = Some(AttentionError {
        run_id: "previous-error".into(),
        message: "Previous error".into(),
    });
    let entry = serde_json::from_value::<SessionAttention>(serde_json::json!({
        "provider": "codex",
        "session_id": "session",
        "run_id": "current-reply",
        "title": "Conversation",
        "unread_reply": "current-reply",
        "unread_error": {"run_id": "current-error", "message": "Current error"},
        "pending_approval": {"run_id": "approval-run", "approval_id": "approval"}
    }))
    .unwrap();

    let read = view.visible_attention_read(&entry);
    assert!(read.unread_reply.is_none());
    assert!(read.unread_error.is_none());

    view.attention_error = entry.unread_error.clone();
    let read = view.visible_attention_read(&entry);
    assert!(read.unread_reply.is_none());
    assert_eq!(read.unread_error.as_deref(), Some("current-error"));

    view.unavailable_attention_reply = entry.unread_reply.clone();
    let read = view.visible_attention_read(&entry);
    assert_eq!(read.unread_reply.as_deref(), Some("current-reply"));
    assert_eq!(read.unread_error.as_deref(), Some("current-error"));
}

#[derive(Default)]
struct CatalogStorage(HashMap<String, String>);

impl eframe::Storage for CatalogStorage {
    fn get_string(&self, key: &str) -> Option<String> {
        self.0.get(key).cloned()
    }

    fn set_string(&mut self, key: &str, value: String) {
        self.0.insert(key.to_owned(), value);
    }

    fn flush(&mut self) {}
}

fn test_catalog(label: &str) -> ModelCatalog {
    ModelCatalog {
        models: vec![engine::Model {
            id: "chosen".into(),
            label: label.into(),
            reasoning_efforts: vec!["high".into()],
            default_reasoning_effort: Some("high".into()),
            fast_mode: true,
            default_fast_mode: Some(false),
        }],
        default_model: Some("chosen".into()),
        permission_modes: vec![engine::PermissionChoice {
            id: "manual".into(),
            label: "Manual".into(),
            description: "Ask first".into(),
        }],
        default_permission_mode: Some("manual"),
        collaboration_modes: vec![CollaborationMode::Default, CollaborationMode::Plan],
    }
}

#[test]
fn model_catalog_cache_restores_immediately_and_validates_all_providers_once_per_launch() {
    let scope = ModelCatalogScope::Local;
    let mut cache = ModelCatalogCache::default();
    for provider in Provider::ALL {
        let id = cache.start(&scope, provider, false).unwrap();
        assert!(cache.start(&scope, provider, false).is_none());
        assert_eq!(
            cache.complete(&scope, provider, id, Ok(test_catalog(provider.label()))),
            Some(true)
        );
        assert!(
            cache.start(&scope, provider, false).is_none(),
            "navigation must not re-read"
        );
    }
    let mut storage = CatalogStorage::default();
    cache.persist(&mut storage);
    assert!(!cache.dirty);
    let mut restored = ModelCatalogCache::restore(Some(&storage));
    assert_eq!(restored.catalogs(&scope).len(), Provider::ALL.len());
    for provider in Provider::ALL {
        let catalog = restored
            .entry(&scope, provider)
            .unwrap()
            .catalog
            .as_ref()
            .unwrap();
        assert_eq!(
            serde_json::to_value(catalog).unwrap(),
            serde_json::to_value(test_catalog(provider.label())).unwrap()
        );
        let id = restored.start(&scope, provider, false).unwrap();
        let models = restored
            .entry(&scope, provider)
            .unwrap()
            .catalog
            .as_ref()
            .unwrap()
            .models
            .as_ptr();
        assert_eq!(
            restored.complete(&scope, provider, id, Ok(test_catalog(provider.label()))),
            Some(false)
        );
        assert_eq!(
            restored
                .entry(&scope, provider)
                .unwrap()
                .catalog
                .as_ref()
                .unwrap()
                .models
                .as_ptr(),
            models,
            "identical refresh must not replace the list"
        );
        assert!(restored.start(&scope, provider, false).is_none());
    }
    assert!(
        !restored.dirty,
        "unchanged validation must not rewrite persistence"
    );
    let snapshot = storage.0.clone();
    restored.persist(&mut storage);
    assert_eq!(storage.0, snapshot);
}

#[test]
fn model_catalog_cache_refresh_retains_stale_data_and_automatic_errors_are_silent() {
    let scope = ModelCatalogScope::Local;
    let provider = Provider::Codex;
    let mut cache = ModelCatalogCache::default();
    let id = cache.start(&scope, provider, false).unwrap();
    cache.complete(&scope, provider, id, Err("offline".into()));
    assert_eq!(
        cache.entry(&scope, provider).unwrap().error.as_deref(),
        Some("offline")
    );
    assert!(
        cache.start(&scope, provider, false).is_none(),
        "failed launch checks must not loop"
    );
    let id = cache.start(&scope, provider, true).unwrap();
    cache.complete(&scope, provider, id, Ok(test_catalog("Saved")));
    let mut storage = CatalogStorage::default();
    cache.persist(&mut storage);
    let mut cache = ModelCatalogCache::restore(Some(&storage));
    let id = cache.start(&scope, provider, false).unwrap();
    cache.complete(&scope, provider, id, Err("automatic offline".into()));
    assert!(cache.entry(&scope, provider).unwrap().error.is_none());
    assert_eq!(
        cache
            .entry(&scope, provider)
            .unwrap()
            .catalog
            .as_ref()
            .unwrap()
            .models[0]
            .label,
        "Saved"
    );
    let id = cache.start(&scope, provider, true).unwrap();
    assert_eq!(
        cache
            .entry(&scope, provider)
            .unwrap()
            .catalog
            .as_ref()
            .unwrap()
            .models[0]
            .label,
        "Saved",
        "manual refresh keeps the visible list"
    );
    assert_eq!(
        cache.complete(&scope, provider, id, Err("offline".into())),
        Some(false)
    );
    let entry = cache.entry(&scope, provider).unwrap();
    assert_eq!(entry.error.as_deref(), Some("offline"));
    assert_eq!(entry.catalog.as_ref().unwrap().models[0].label, "Saved");
    let id = cache.start(&scope, provider, true).unwrap();
    assert_eq!(
        cache.complete(&scope, provider, id, Ok(test_catalog("Changed"))),
        Some(true)
    );
    assert!(cache.entry(&scope, provider).unwrap().error.is_none());
}

#[test]
fn model_catalog_cache_manual_refresh_joins_launch_validation() {
    let scope = ModelCatalogScope::Local;
    let mut cache = ModelCatalogCache::default();
    let id = cache.start(&scope, Provider::Codex, false).unwrap();
    assert!(cache.start(&scope, Provider::Codex, true).is_none());
    let request = cache
        .entry(&scope, Provider::Codex)
        .unwrap()
        .request
        .as_ref()
        .unwrap();
    assert_eq!(request.id, id);
    assert!(request.manual);
    cache.complete(&scope, Provider::Codex, id, Err("manual feedback".into()));
    assert_eq!(
        cache
            .entry(&scope, Provider::Codex)
            .unwrap()
            .error
            .as_deref(),
        Some("manual feedback")
    );
}

#[test]
fn model_catalog_cache_scopes_pairings_and_rejects_obsolete_completions() {
    let address = "https://relay.example/devices/first/";
    let first = ModelCatalogScope::remote(address, b"old-cookie");
    let paired_again = ModelCatalogScope::remote(address, b"new-cookie");
    let other_device =
        ModelCatalogScope::remote("https://relay.example/devices/second/", b"old-cookie");
    assert_ne!(first, paired_again);
    assert_ne!(first, other_device);
    assert_eq!(first, ModelCatalogScope::remote(address, b"old-cookie"));
    let mut cache = ModelCatalogCache::default();
    cache.activate(&first);
    let old = cache.start(&first, Provider::Codex, false).unwrap();
    let other = cache.start(&other_device, Provider::Codex, false).unwrap();
    cache.activate(&paired_again);
    let new = cache.start(&paired_again, Provider::Codex, false).unwrap();
    assert_eq!(
        cache.complete(
            &first,
            Provider::Codex,
            old,
            Ok(test_catalog("Old identity"))
        ),
        None
    );
    assert_eq!(
        cache.complete(
            &paired_again,
            Provider::Codex,
            old,
            Ok(test_catalog("Wrong request"))
        ),
        None
    );
    assert_eq!(
        cache.complete(
            &other_device,
            Provider::Codex,
            other,
            Ok(test_catalog("Other device"))
        ),
        Some(true)
    );
    assert_eq!(
        cache.complete(
            &paired_again,
            Provider::Codex,
            new,
            Ok(test_catalog("Current"))
        ),
        Some(true)
    );
    cache.activate(&other_device);
    assert!(
        cache.start(&other_device, Provider::Codex, false).is_none(),
        "returning to a device reuses this launch's validation"
    );
    assert_eq!(cache.catalogs(&ModelCatalogScope::Local).len(), 0);
    let mut storage = CatalogStorage::default();
    cache.persist(&mut storage);
    let serialized = storage.0.get(MODEL_CATALOG_STORAGE_KEY).unwrap();
    assert!(!serialized.contains("old-cookie") && !serialized.contains("new-cookie"));

    let scope = ModelCatalogScope::Local;
    let old = cache.start(&scope, Provider::Codex, false).unwrap();
    cache.invalidate(&scope);
    let new = cache.start(&scope, Provider::Codex, false).unwrap();
    assert_eq!(
        cache.complete(&scope, Provider::Codex, old, Ok(test_catalog("Old CLI"))),
        None
    );
    assert_eq!(
        cache
            .entry(&scope, Provider::Codex)
            .unwrap()
            .request
            .as_ref()
            .unwrap()
            .id,
        new
    );
    assert_eq!(
        cache.complete(&scope, Provider::Codex, new, Ok(test_catalog("New CLI"))),
        Some(true)
    );
}

#[test]
fn model_catalog_cache_compares_settings_not_only_model_ids() {
    let scope = ModelCatalogScope::Local;
    let provider = Provider::Codex;
    let mut cache = ModelCatalogCache::default();
    let id = cache.start(&scope, provider, false).unwrap();
    cache.complete(&scope, provider, id, Ok(test_catalog("Saved")));
    let mut changed = test_catalog("Saved");
    changed.models[0].default_fast_mode = Some(true);
    let id = cache.start(&scope, provider, true).unwrap();
    assert_eq!(
        cache.complete(&scope, provider, id, Ok(changed)),
        Some(true)
    );
    let mut changed = cache
        .entry(&scope, provider)
        .unwrap()
        .catalog
        .clone()
        .unwrap();
    changed.default_permission_mode = Some("request-approval");
    let id = cache.start(&scope, provider, true).unwrap();
    assert_eq!(
        cache.complete(&scope, provider, id, Ok(changed)),
        Some(true)
    );
}

#[test]
fn outgoing_message_survives_failure_until_its_own_follow_up_is_delivered() {
    let id = uuid::Uuid::new_v4();
    let mut view = View::new(Provider::Codex);
    view.outgoing.push(OutgoingMessage {
        id,
        provider: Provider::Codex,
        options: ModelOptions {
            model: None,
            reasoning_effort: None,
            fast_mode: None,
            permission_mode: None,
            approval_policy: None,
            collaboration_mode: None,
        },
        draft: ComposerDraft {
            text: "same prompt".into(),
            images: Vec::new(),
            local_files: Vec::new(),
            startup: StartupDraft::default(),
            withdrawn: false,
            provider: Some(Provider::Codex),
            selection: None,
        },
        run: Some("run".into()),
        follow_up: true,
        previous_follow_ups: HashSet::new(),
        follow_up_id: None,
        accepted: false,
        failure: None,
    });
    OutgoingMessage::record_result(
        &mut view.outgoing,
        id,
        &Err(SendFailure::unconfirmed("Lost response".into())),
    );
    assert!(view.outgoing[0].failure.as_ref().unwrap().unconfirmed);
    assert_eq!(view.outgoing[0].draft.text, "same prompt");

    let mut snapshot = serde_json::from_value::<Snapshot>(serde_json::json!({
        "id": "run", "provider": "codex", "title": "Session",
        "status": "running", "prompt": "start", "output": "", "images": [],
        "activity": "thinking",
        "follow_ups": [{
            "id": "other", "client_message_id": uuid::Uuid::new_v4(),
            "mode": "queue", "delivery": "sent", "prompt": "same prompt",
            "images": [], "image_start": 0, "output": ""
        }, {
            "id": "ours", "client_message_id": id,
            "mode": "queue", "delivery": "pending", "prompt": "same prompt",
            "images": [], "image_start": 0, "output": ""
        }]
    }))
    .unwrap();
    View::reconcile_messages(&mut view.outgoing, &snapshot);
    assert_eq!(view.outgoing.len(), 1);
    assert_eq!(view.outgoing[0].follow_up_id.as_deref(), Some("ours"));
    assert!(view.outgoing[0].failure.is_none());

    snapshot.follow_ups[1].delivery = crate::service::Delivery::Unsent;
    snapshot.follow_ups[1].error = Some("Run stopped".into());
    View::reconcile_messages(&mut view.outgoing, &snapshot);
    let failure = view.outgoing[0].failure.as_ref().unwrap();
    assert!(!failure.unconfirmed);
    assert_eq!(failure.detail, "Run stopped");

    snapshot.follow_ups[1].delivery = crate::service::Delivery::Sent;
    View::reconcile_messages(&mut view.outgoing, &snapshot);
    assert!(view.outgoing.is_empty());
}

#[test]
fn native_results_require_the_same_provider_session_and_navigation_epoch() {
    let mut view = View::new(Provider::Codex);
    view.id = Some("origin".into());
    let request = NativeRequest {
        serial: 4,
        dialog: 3,
        epoch: 8,
        session: Session {
            provider: Provider::Codex,
            id: "origin".into(),
            title: "Original".into(),
            named: true,
            cwd: PathBuf::from("/workspace"),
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
        },
        action: engine::SessionAction::Fork,
    };
    assert!(request.is_current(&view, 8));
    assert!(
        !request.is_current(&view, 9),
        "returning to origin is a different view"
    );
    view.id = Some("other".into());
    assert!(!request.is_current(&view, 8));
    view.id = Some("origin".into());
    view.provider = Provider::Claude;
    assert!(!request.is_current(&view, 8));
}

#[test]
fn startup_settings_follow_the_draft_and_new_views_start_clean() {
    let mut view = View::new(Provider::Claude);
    view.draft = "original".into();
    view.startup.agent = "original-agent".into();
    view.startup.additional_directories = "/first".into();
    let replacement = StartupDraft {
        agent: "replacement-agent".into(),
        ..Default::default()
    };
    view.show_draft(ComposerDraft {
        text: "replacement".into(),
        images: Vec::new(),
        local_files: Vec::new(),
        startup: replacement.clone(),
        withdrawn: false,
        provider: None,
        selection: None,
    });
    assert_eq!(view.startup, replacement);
    let previous = view.other_drafts.pop_front().unwrap();
    assert_eq!(previous.startup.agent, "original-agent");
    assert_eq!(previous.startup.additional_directories, "/first");
    view.show_draft(previous);
    assert_eq!(view.startup.agent, "original-agent");
    view.clear_startup_settings();
    assert_eq!(view.startup, StartupDraft::default());
    assert!(
        view.other_drafts
            .iter()
            .all(|draft| draft.startup == StartupDraft::default())
    );
    assert_eq!(View::new(Provider::Claude).startup, StartupDraft::default());
    assert_eq!(View::new(Provider::Codex).startup, StartupDraft::default());
}

#[test]
fn session_context_uses_the_newest_report_without_inventing_numbers() {
    let mut view = View::new(Provider::Codex);
    assert!(view.latest_context().is_none());
    let mut old = engine::Message::new(engine::Role::Assistant, "old".into());
    old.work.context = Some(engine::work::ContextUsage::new(Some(10), Some(100)));
    let mut recent = engine::Message::new(engine::Role::Assistant, "recent".into());
    recent.work.context = Some(engine::work::ContextUsage::new(Some(30), Some(100)));
    view.transcript.messages = vec![
        old,
        recent,
        engine::Message::new(engine::Role::User, "next".into()),
    ];
    assert_eq!(view.latest_context().unwrap().used, Some(30));
    view.context_report = Some(engine::work::ContextUsage::default());
    assert_eq!(
        view.latest_context().unwrap().used,
        None,
        "new unknown report must not reuse older numbers"
    );
}

#[test]
fn remembered_model_selection_keeps_supported_options() {
    let mut selection = ModelSelection {
        model: Some("chosen".into()),
        reasoning_effort: Some("high".into()),
        fast_mode: Some(false),
    };
    let mut catalog = ModelCatalog {
        models: vec![engine::Model {
            id: "chosen".into(),
            label: "Chosen".into(),
            reasoning_efforts: vec!["high".into()],
            default_reasoning_effort: None,
            fast_mode: true,
            default_fast_mode: Some(true),
        }],
        ..Default::default()
    };

    selection.retain_supported(&catalog);
    assert_eq!(selection.reasoning_effort.as_deref(), Some("high"));
    assert_eq!(selection.fast_mode, Some(false));

    catalog.models[0].reasoning_efforts.clear();
    selection.retain_supported(&catalog);
    assert_eq!(selection.model.as_deref(), Some("chosen"));
    assert_eq!(selection.reasoning_effort, None);
    assert_eq!(selection.fast_mode, Some(false));

    catalog.models.clear();
    selection.retain_supported(&catalog);
    assert_eq!(selection.model, None);
    assert_eq!(selection.fast_mode, None);
}

#[test]
fn conversation_speed_moves_to_the_assigned_session_and_keeps_standard() {
    let scope = ModelCatalogScope::Local;
    let remote = ModelCatalogScope::remote("https://device.example", b"pairing");
    let mut run = RunSummary {
        id: "run".into(),
        client_message_id: None,
        provider: Provider::Codex,
        active_provider: None,
        session_id: None,
        title: "Conversation".into(),
        model: Some("chosen".into()),
    };
    let run_key = OutgoingConversation::for_run(scope.clone(), &run);
    let mut speeds = ConversationSpeeds::default();
    speeds.save(run_key.clone(), Provider::Codex, "chosen".into(), true);
    run.session_id = Some("session".into());
    speeds.associate_session(&remote, &run);
    assert_eq!(speeds.get(&run_key, Provider::Codex, "chosen"), Some(true));
    speeds.associate_session(&scope, &run);
    let session_key = OutgoingConversation::for_run(scope, &run);
    assert_eq!(speeds.get(&run_key, Provider::Codex, "chosen"), None);
    assert_eq!(
        speeds.get(&session_key, Provider::Codex, "chosen"),
        Some(true)
    );
    assert_eq!(speeds.get(&session_key, Provider::Codex, "other"), None);
    assert_eq!(speeds.get(&session_key, Provider::Claude, "chosen"), None);

    speeds.save(session_key.clone(), Provider::Codex, "chosen".into(), false);
    let mut storage = CatalogStorage::default();
    eframe::set_value(&mut storage, CONVERSATION_SPEEDS_STORAGE_KEY, &speeds);
    let restored: ConversationSpeeds =
        eframe::get_value(&storage, CONVERSATION_SPEEDS_STORAGE_KEY).unwrap();
    assert_eq!(
        restored.get(&session_key, Provider::Codex, "chosen"),
        Some(false)
    );
}

#[test]
fn live_run_cache_restores_the_visible_reply_by_session_before_refresh() {
    let snapshot: Snapshot = serde_json::from_value(serde_json::json!({
        "id": "run", "provider": "codex", "session_id": "session", "title": "Conversation",
        "status": "running", "prompt": "Hello", "output": "Partial reply", "images": [],
        "activity": "Working"
    }))
    .unwrap();
    let scope = ModelCatalogScope::Local;
    let mut cache = RecentRunSnapshots::default();
    cache.remember(scope.clone(), snapshot, 3);
    let mut view = View::new(Provider::Codex);
    view.id = Some("other".into());
    assert!(cache.take(&scope, &view).is_none());
    view.id = Some("session".into());
    assert!(
        cache
            .take(&ModelCatalogScope::remote("device", b"pairing"), &view)
            .is_none()
    );
    view.run = Some("newer-run".into());
    assert!(cache.take(&scope, &view).is_none());
    view.run = None;
    let cached = cache.take(&scope, &view).unwrap();
    assert_eq!(cached.history_count, 3);
    assert_eq!(cached.snapshot.output, "Partial reply");
    assert_eq!(cached.snapshot.status, Status::Running);
}

#[test]
fn activity_replaces_only_the_finished_run_in_the_same_conversation() {
    for provider in Provider::ALL {
        let previous: Snapshot = serde_json::from_value(serde_json::json!({
            "id": "previous", "provider": provider, "session_id": "session", "title": "Conversation",
            "status": "running", "prompt": "Old prompt", "output": "Old reply",
            "images": [], "activity": "Working"
        }))
        .unwrap();
        let current = RunSummary {
            id: "current".into(),
            model: Some("new-model".into()),
            ..previous.run.clone()
        };
        let unrelated = RunSummary {
            id: "unrelated".into(),
            session_id: Some("elsewhere".into()),
            ..previous.run.clone()
        };
        let mut view = View::new(provider);
        view.id = Some("session".into());
        view.draft = "Unsent draft".into();
        view.track_run(&previous.run);
        view.snapshot = Some(previous.clone());

        let running = [unrelated, current];
        assert!(view.activity_run(&running, &[]).is_none());
        let active = view
            .activity_run(&running, std::slice::from_ref(&previous.run))
            .unwrap();
        assert_eq!(active.id, "current");
        assert!(view.track_run(active));
        assert!(view.snapshot.is_none());
        assert_eq!(view.run_model.as_deref(), Some("new-model"));
        assert_eq!(view.draft, "Unsent draft");

        assert!(
            view.activity_run(std::slice::from_ref(&previous.run), &[])
                .is_none()
        );
    }
}

#[test]
fn switching_target_provider_preserves_draft_and_flags_unavailable_saved_model() {
    let mut view = View::new(Provider::Codex);
    view.id = Some("codex-thread-1".into());
    view.draft = "Keep this draft text".into();
    view.local_files.push(LocalAttachment {
        path: "/work/spec.md".into(),
        directory: false,
    });
    let claude_catalog = ModelCatalog {
        models: vec![engine::Model {
            id: "claude-sonnet-4-6".into(),
            label: "Claude Sonnet 4.6".into(),
            reasoning_efforts: vec!["high".into()],
            default_reasoning_effort: Some("high".into()),
            fast_mode: true,
            default_fast_mode: Some(false),
        }],
        default_model: Some("claude-sonnet-4-6".into()),
        ..Default::default()
    };
    view.target_provider = Provider::Claude;
    view.needs_model_reselect = Some("claude-retired".into());
    assert_eq!(view.draft, "Keep this draft text");
    assert_eq!(view.local_files.len(), 1);
    assert_eq!(
        view.selected_model(Some(&claude_catalog)),
        None,
        "stale saved model must require re-selection"
    );
    view.needs_model_reselect = None;
    view.selection.model = Some("claude-sonnet-4-6".into());
    assert_eq!(
        view.selected_model(Some(&claude_catalog)),
        Some("claude-sonnet-4-6")
    );
}
