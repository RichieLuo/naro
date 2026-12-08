use super::*;

#[test]
fn switching_devices_restores_each_workspace_inventory_including_empty_and_archived() {
    let project = |id: &str, archived| NaroProject {
        id: id.into(),
        name: id.into(),
        root_path: PathBuf::from("/fixture").join(id),
        managed_workspace: false,
        extra_roots: Vec::new(),
        pinned: false,
        archived,
        created_at: 0,
        updated_at: 0,
    };
    let conversation = |id: &str, archived: bool| -> NaroConversation {
        serde_json::from_value(serde_json::json!({
            "id": id, "title": id, "project_id": id, "cwd": "/fixture",
            "last_provider": "codex", "archived": archived, "created_at": 0, "updated_at": 0
        }))
        .unwrap()
    };
    let mut projects = vec![project("local", false)];
    let mut conversations = vec![conversation("local", false)];
    let mut projects_loaded = true;
    let mut archive_loaded = false;
    let mut remote_a = WorkspaceInventory::default();
    let mut remote_b = WorkspaceInventory::default();

    // Enter a device for the first time: it cannot show the local device's rows.
    remote_a.swap_with(
        &mut projects, &mut conversations, &mut projects_loaded, &mut archive_loaded,
    );
    assert!(projects.is_empty() && conversations.is_empty());
    assert!(!projects_loaded && !archive_loaded);
    projects = vec![project("remote-a", false), project("remote-a-archive", true)];
    conversations = vec![
        conversation("remote-a", false),
        conversation("remote-a-archive", true),
    ];
    projects_loaded = true;
    archive_loaded = true;

    // A second device successfully returns an empty list, which is still cached.
    remote_b.swap_with(
        &mut projects, &mut conversations, &mut projects_loaded, &mut archive_loaded,
    );
    assert!(projects.is_empty() && conversations.is_empty());
    assert!(!projects_loaded && !archive_loaded);
    projects_loaded = true;

    // Returning immediately restores A's active and archived rows and loaded flags.
    remote_b.swap_with(
        &mut projects, &mut conversations, &mut projects_loaded, &mut archive_loaded,
    );
    assert_eq!(
        projects.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),
        ["remote-a", "remote-a-archive"]
    );
    assert_eq!(
        conversations.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
        ["remote-a", "remote-a-archive"]
    );
    assert!(projects_loaded && archive_loaded);

    // Return to local, then back to A after a simulated background update.
    projects[0].name = "refreshed".into();
    remote_a.swap_with(
        &mut projects, &mut conversations, &mut projects_loaded, &mut archive_loaded,
    );
    assert_eq!(projects[0].id, "local");
    assert_eq!(conversations[0].id, "local");
    assert!(projects_loaded && !archive_loaded);
    remote_a.swap_with(
        &mut projects, &mut conversations, &mut projects_loaded, &mut archive_loaded,
    );
    assert_eq!(projects[0].name, "refreshed");
    remote_b.swap_with(
        &mut projects, &mut conversations, &mut projects_loaded, &mut archive_loaded,
    );
    assert!(projects.is_empty() && conversations.is_empty());
    assert!(projects_loaded && !archive_loaded);
}

#[test]
fn active_workspace_refresh_preserves_archive_and_prefers_restored_rows() {
    let project = |id: &str, archived| NaroProject {
        id: id.into(),
        name: id.into(),
        root_path: PathBuf::from("/fixture").join(id),
        managed_workspace: false,
        extra_roots: Vec::new(),
        pinned: false,
        archived,
        created_at: 0,
        updated_at: 0,
    };
    let conversation = |id: &str, archived: bool| -> NaroConversation {
        serde_json::from_value(serde_json::json!({
            "id": id, "title": id, "project_id": id, "cwd": "/fixture",
            "last_provider": "codex", "archived": archived, "created_at": 0, "updated_at": 0
        }))
        .unwrap()
    };
    let mut projects = vec![project("archive", true), project("restored", true), project("removed", false)];
    let mut conversations = vec![
        conversation("archive", true),
        conversation("restored", true),
        conversation("removed", false),
    ];
    let mut snapshot = WorkspaceSnapshot {
        projects: vec![project("restored", false)],
        conversations: vec![conversation("restored", false)],
        available_engines: None,
    };

    snapshot.retain_cached_archive(&mut projects, &mut conversations);

    let expected = vec![("restored", false), ("archive", true)];
    assert_eq!(
        snapshot.projects.iter().map(|row| (row.id.as_str(), row.archived)).collect::<Vec<_>>(),
        expected
    );
    assert_eq!(
        snapshot.conversations.iter().map(|row| (row.id.as_str(), row.archived)).collect::<Vec<_>>(),
        expected
    );
}

#[test]
fn remembered_usage_revalidates_without_hiding_cached_values_or_dates() {
    let mut usage = UsageData::default();
    assert!(usage.start(false).is_some());
    assert!(usage.spinning());
    assert!(usage.start(false).is_none());
    usage.finish(Ok(42));
    usage.updated = usage.updated.map(|at| at - 365 * 86400);
    let updated = usage.updated;
    assert!(usage.start(false).is_some());
    assert!(usage.pending());
    assert!(!usage.spinning());
    assert_eq!(usage.value, Some(42));
    assert_eq!(usage.updated, updated);
    assert!(usage.start(false).is_none());
    assert!(usage.start(true).is_none());
    assert!(usage.spinning());
    usage.finish(Err("Connection interrupted".into()));
    assert_eq!(usage.value, Some(42));
    assert_eq!(usage.updated, updated);
    assert_eq!(usage.error.as_deref(), Some("Connection interrupted"));
    assert!(usage.start(false).is_some());
    assert!(!usage.spinning());
    usage.finish(Ok(43));
    assert_eq!(usage.value, Some(43));
    assert!(usage.updated > updated);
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
        "conversation_id": "session",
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

#[test]
fn usage_reports_restore_after_restart_and_stay_with_their_pairing() {
    let mut storage = CatalogStorage::default();
    let mut cache = UsageCache::restore(Some(&storage));
    let id = cache.current_mut().tokens.start(false).unwrap();
    let report = UsageReport {
        windows: UsagePeriod::ALL.map(|period| engine::usage::UsageWindow {
            period,
            total: None,
            providers: Provider::ALL.into_iter().map(|provider| engine::usage::ProviderUsage {
                provider,
                counts: None,
                partial: false,
            }).collect(),
        }),
    };
    cache.complete(|usage| &mut usage.tokens, id, Ok(report));

    let first = ModelCatalogScope::remote("device", b"first pairing");
    cache.activate(Some(first.clone()));
    assert!(cache.current().tokens.value.is_none());
    for provider in Provider::ALL {
        let id = cache.current_mut().quota_mut(provider).start(false).unwrap();
        cache.complete(
            |usage| usage.quota_mut(provider),
            id,
            Ok(Quota {
                limits: vec![engine::QuotaLimit {
                    name: provider.label().into(),
                    windows: vec![engine::QuotaWindow {
                        label: "7 天".into(),
                        remaining_percent: Some(63),
                        remaining_amount: None,
                        resets_at: None,
                    }],
                }],
                ..Quota::default()
            }),
        );
    }
    cache.persist(&mut storage);

    let mut restored = UsageCache::restore(Some(&storage));
    assert!(restored.current().tokens.value.is_some());
    assert!(restored.current_mut().tokens.start(false).is_some());
    assert!(!restored.current().tokens.spinning());
    assert!(restored.current().quotas.is_empty());
    restored.activate(Some(first.clone()));
    for provider in Provider::ALL {
        let entry = restored.current_mut().quota_mut(provider);
        assert_eq!(
            entry.value.as_ref().unwrap().limits[0].name,
            provider.label()
        );
        assert!(entry.start(false).is_some());
        assert!(!entry.spinning());
    }
    restored.activate(Some(first.clone()));
    let id = restored
        .current_mut()
        .quota_mut(Provider::Codex)
        .start(true)
        .unwrap();
    restored.complete(
        |usage| usage.quota_mut(Provider::Codex),
        id,
        Err("401 · Device revoked".into()),
    );
    assert!(restored.current().quotas[&Provider::Codex].value.is_none());
    restored.persist(&mut storage);
    let mut restored = UsageCache::restore(Some(&storage));
    restored.activate(Some(first));
    assert!(restored.current().quotas[&Provider::Codex].value.is_none());
    restored.activate(None);
    assert!(restored.current().tokens.value.is_some());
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
fn welcome_greetings_cycle_once_per_draft() {
    let mut next = 0;
    let mut seen = Vec::new();
    for _ in 0..20 {
        let mut view = View::new_draft(Provider::Codex, None);
        let greeting = view.welcome_greeting(&mut next);
        view.draft = "Keep this draft".to_owned();
        assert_eq!(view.welcome_greeting(&mut next), greeting);
        assert!(!seen.contains(&greeting));
        assert!(!greeting.contains("今天"));
        seen.push(greeting);
    }
    let mut view = View::new_draft(Provider::Codex, None);
    assert_eq!(view.welcome_greeting(&mut next), seen[0]);
}

#[test]
fn new_draft_selects_the_configured_engine_and_model() {
    let configured = NewSessionDefaults {
        engine: Some(Provider::Claude),
        models: HashMap::from([(Provider::Claude, ModelSelection {
            model: Some("chosen".into()),
            reasoning_effort: Some("high".into()),
            fast_mode: None,
        })]),
    };
    let catalog = test_catalog("Chosen model");
    let mut view = View::new_draft(Provider::Codex, Some(&configured));
    assert_eq!(view.provider, Provider::Claude);
    assert_eq!(view.target_provider, Provider::Claude);
    view.select_initial_model(&catalog);
    assert_eq!(view.selected_model(Some(&catalog)), Some("chosen"));

    let unavailable = ModelCatalog { models: vec![], ..catalog };
    view.select_initial_model(&unavailable);
    assert_eq!(view.needs_model_reselect.as_deref(), Some("chosen"));
    assert_eq!(view.selected_model(Some(&unavailable)), None);
    assert_eq!(View::new_draft(Provider::Codex, None).provider, Provider::Codex);
}

#[test]
fn model_catalog_cache_restores_immediately_and_validates_all_providers_once_per_launch() {
    let scope = ModelCatalogScope::Local;
    let mut cache = ModelCatalogCache::default();
    for provider in Provider::ALL {
        let id = cache.start(&scope, provider, false).unwrap();
        assert!(cache.start(&scope, provider, false).is_none());
        let mut catalog = test_catalog(provider.label());
        if provider == Provider::Codex {
            catalog.models[0].default_fast_mode = Some(true);
        }
        assert_eq!(
            cache.complete(&scope, provider, id, Ok(catalog)),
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

fn outgoing_follow_up(id: uuid::Uuid) -> OutgoingMessage {
    OutgoingMessage {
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
            references: Vec::new(),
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
    }
}

#[test]
fn outgoing_message_survives_failure_until_its_own_follow_up_is_delivered() {
    let id = uuid::Uuid::new_v4();
    let mut view = View::new(Provider::Codex);
    view.outgoing.push(outgoing_follow_up(id));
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
fn local_conversation_binds_only_to_its_own_first_message() {
    let id = uuid::Uuid::new_v4();
    let mut view = View::new(Provider::Codex);
    view.local_id = Some(id);
    view.submission = Some(id);
    let mut outgoing = outgoing_follow_up(id);
    outgoing.follow_up = false;
    outgoing.run = None;
    view.outgoing.push(outgoing);
    let mut run = RunSummary {
        id: "remote-run".into(),
        client_message_id: Some(uuid::Uuid::new_v4()),
        conversation_id: "saved-conversation".into(),
        project_id: "project".into(),
        provider: Provider::Codex,
        title: "same prompt".into(),
        model: None,
        routing: None,
    };
    assert!(!view.is_new());
    assert!(view.observe_local_submission(&run).is_none());
    assert!(view.id.is_none());
    run.client_message_id = Some(id);
    assert!(view.observe_local_submission(&run).is_some());
    assert!(view.observe_local_submission(&run).is_none());
    assert_eq!(view.id.as_deref(), Some("saved-conversation"));
    assert_eq!(view.outgoing[0].draft.text, "same prompt");
    OutgoingMessage::record_result(
        &mut view.outgoing,
        id,
        &Err(SendFailure::unconfirmed("Lost HTTP acknowledgement".into())),
    );
    assert!(view.outgoing[0].failure.is_none());
}

#[test]
fn missing_run_recovers_only_the_outgoing_messages_confirmed_in_saved_history() {
    let initial_id = uuid::Uuid::new_v4();
    let follow_up_id = uuid::Uuid::new_v4();
    let unsent_id = uuid::Uuid::new_v4();
    let mut initial = outgoing_follow_up(initial_id);
    initial.follow_up = false;
    initial.accepted = true;
    let mut view = View::new(Provider::Codex);
    view.outgoing = vec![
        initial,
        outgoing_follow_up(follow_up_id),
        outgoing_follow_up(unsent_id),
    ];

    view.transcript.messages = serde_json::from_value(serde_json::json!([
        {"role": "user", "text": "same prompt", "client_message_id": initial_id},
        {"role": "assistant", "text": "First saved reply"},
        {"role": "user", "text": "same prompt", "client_message_id": uuid::Uuid::new_v4()},
        {"role": "assistant", "text": "Older reply to the same prompt"}
    ]))
    .unwrap();
    view.mark_missing_run("run", "Snapshot unavailable");
    assert_eq!(view.outgoing.len(), 2);
    assert!(view.outgoing.iter().all(|message| {
        message.failure.as_ref().is_some_and(|failure| failure.unconfirmed)
    }));

    let recovered: Vec<engine::Message> = serde_json::from_value(serde_json::json!([
        {"role": "user", "text": "same prompt", "client_message_id": follow_up_id},
        {"role": "assistant", "text": "Recovered reply"}
    ]))
    .unwrap();
    let mut history = view.transcript.clone();
    history.messages.extend(recovered);
    View::reconcile_saved_messages(&mut view.outgoing, &history);
    assert_eq!(view.outgoing.len(), 1);
    assert_eq!(view.outgoing[0].id, unsent_id);
    assert!(view.outgoing[0].failure.as_ref().unwrap().unconfirmed);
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
        references: Vec::new(),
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
        conversation_id: String::new(),
        project_id: "proj-1".into(),
        provider: Provider::Codex,
        title: "Conversation".into(),
        model: Some("chosen".into()),
        routing: None,
    };
    let run_key = OutgoingConversation::for_run(scope.clone(), &run);
    let mut prefs = ConversationPreferences::default();
    prefs.speeds.save(run_key.clone(), Provider::Codex, "chosen".into(), true);
    run.conversation_id = "session".into();
    prefs.associate_session(&remote, &run);
    assert_eq!(prefs.speeds.get(&run_key, Provider::Codex, "chosen"), Some(true));
    prefs.associate_session(&scope, &run);
    let session_key = OutgoingConversation::for_run(scope, &run);
    assert_eq!(prefs.speeds.get(&run_key, Provider::Codex, "chosen"), None);
    assert_eq!(
        prefs.speeds.get(&session_key, Provider::Codex, "chosen"),
        Some(true)
    );
    assert_eq!(prefs.speeds.get(&session_key, Provider::Codex, "other"), None);
    assert_eq!(prefs.speeds.get(&session_key, Provider::Claude, "chosen"), None);

    prefs.speeds.save(session_key.clone(), Provider::Codex, "chosen".into(), false);
    let mut storage = CatalogStorage::default();
    eframe::set_value(&mut storage, CONVERSATION_SPEEDS_STORAGE_KEY, &prefs.speeds);
    let restored: ConversationSpeeds =
        eframe::get_value(&storage, CONVERSATION_SPEEDS_STORAGE_KEY).unwrap();
    assert_eq!(
        restored.get(&session_key, Provider::Codex, "chosen"),
        Some(false)
    );
}

#[test]
fn conversation_effort_survives_reopen_restart_and_model_changes() {
    let provider = Provider::Codex;
    let mut run = RunSummary {
        id: "run".into(),
        client_message_id: None,
        conversation_id: String::new(),
        project_id: "proj-1".into(),
        provider,
        title: "Conversation".into(),
        model: Some("chosen".into()),
        routing: None,
    };
    let scope = ModelCatalogScope::Local;
    let run_key = OutgoingConversation::for_run(scope.clone(), &run);
    let mut prefs = ConversationPreferences::default();
    let options: ModelOptions = serde_json::from_value(serde_json::json!({
        "model": "chosen", "reasoning_effort": "ultra"
    }))
    .unwrap();
    prefs.remember_submission(&run_key, provider, &options);
    run.conversation_id = "session".into();
    prefs.associate_session(&scope, &run);
    let key = OutgoingConversation::for_run(scope, &run);
    prefs.save_effort(key.clone(), provider, "other".into(), "low".into());

    let mut storage = CatalogStorage::default();
    prefs.persist(&mut storage);
    let prefs = ConversationPreferences::restore(Some(&storage));
    let mut view = View::new(provider);
    view.id = Some(run.conversation_id.clone());
    view.transcript.model = Some("chosen".into());
    view.transcript.reasoning_effort = Some("high".into());
    let mut catalog = test_catalog("Chosen");
    catalog.models[0].reasoning_efforts.push("ultra".into());
    catalog.models[0].default_reasoning_effort = Some("medium".into());
    assert_eq!(
        prefs.selected_effort(&key, &view, "chosen", Some(&catalog)),
        Some("ultra")
    );
    assert_eq!(
        prefs.selected_effort(&key, &view, "other", None),
        Some("low")
    );
    let legacy = ConversationPreferences::default();
    assert_eq!(
        legacy.selected_effort(&key, &view, "chosen", Some(&catalog)),
        Some("high")
    );
    assert_eq!(legacy.selected_effort(&key, &view, "other", None), None);
    view.selection.reasoning_effort = Some("high".into());
    assert_eq!(
        prefs.selected_effort(&key, &view, "chosen", Some(&catalog)),
        Some("high")
    );
    view.selection.reasoning_effort = None;
    catalog.models[0]
        .reasoning_efforts
        .retain(|effort| effort.id != "ultra");
    assert_eq!(
        prefs.selected_effort(&key, &view, "chosen", Some(&catalog)),
        None
    );
    view.target_provider = Provider::Claude;
    assert_eq!(prefs.selected_effort(&key, &view, "chosen", None), None);
}

#[test]
fn conversation_layout_survives_switching_and_restart() {
    let scope = ModelCatalogScope::Local;
    let mut prefs = ConversationPreferences::default();
    let mut first = View::new(Provider::Codex);
    first.id = Some("first".into());
    first
        .conversation_tabs
        .dock(ConversationTab::Routing, ConversationSide::Right);
    *first.conversation_tabs.split_ratio(ConversationSide::Right) = Some(0.625);
    prefs.remember_layout(scope.clone(), &first);

    let mut second = View::new(Provider::Codex);
    second.id = Some("second".into());
    prefs.restore_layout(&scope, &mut second);
    assert_eq!(second.conversation_tabs, ConversationTabs::default());
    second.conversation_tabs.close(ConversationTab::Routing);
    prefs.remember_layout(scope.clone(), &second);

    let mut storage = CatalogStorage::default();
    prefs.persist(&mut storage);
    let prefs = ConversationPreferences::restore(Some(&storage));
    let mut reopened = View::new(Provider::Codex);
    reopened.id.clone_from(&first.id);
    let remote = ModelCatalogScope::remote("device", b"pairing");
    prefs.restore_layout(&remote, &mut reopened);
    assert_eq!(reopened.conversation_tabs, ConversationTabs::default());
    prefs.restore_layout(&scope, &mut reopened);
    assert_eq!(reopened.conversation_tabs, first.conversation_tabs);
    assert!(reopened.reset_chat_scroll);

    let mut reopened_second = View::new(Provider::Codex);
    reopened_second.id.clone_from(&second.id);
    prefs.restore_layout(&scope, &mut reopened_second);
    assert_eq!(
        reopened_second.conversation_tabs.open,
        vec![ConversationTab::Chat]
    );
}

#[test]
fn missing_routing_data_only_temporarily_hides_the_saved_layout() {
    let mut tabs = ConversationTabs::default();
    tabs.dock(ConversationTab::Routing, ConversationSide::Right);
    assert_eq!(tabs.visible_panes(false), (ConversationTab::Chat, None));
    assert_eq!(
        tabs.visible_panes(true),
        (ConversationTab::Routing, Some(ConversationSide::Right))
    );

    tabs.close(ConversationTab::Chat);
    assert_eq!(tabs.visible_panes(false), (ConversationTab::Chat, None));
    assert_eq!(tabs.visible_panes(true), (ConversationTab::Routing, None));
    assert_eq!(tabs.open, vec![ConversationTab::Routing]);
}

#[test]
fn live_run_cache_restores_the_visible_reply_by_session_before_refresh() {
    let snapshot: Snapshot = serde_json::from_value(serde_json::json!({
        "id": "run", "conversation_id": "session", "project_id": "proj-1", "provider": "codex",
        "title": "Conversation",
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
            "id": "previous", "conversation_id": "session", "project_id": "proj-1",
            "provider": provider, "title": "Conversation",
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
            conversation_id: "elsewhere".into(),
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

#[test]
fn pending_first_turn_keeps_its_anchor_and_tracks_its_actual_engine() {
    let mut view = View::new(Provider::Codex);
    view.submission = Some(uuid::Uuid::new_v4());
    view.show_draft(ComposerDraft {
        text: "Next message".into(),
        images: Vec::new(),
        local_files: Vec::new(),
        references: Vec::new(),
        startup: StartupDraft::default(),
        withdrawn: false,
        provider: Some(Provider::Claude),
        selection: None,
    });
    assert_eq!(view.provider, Provider::Codex);
    assert_eq!(view.target_provider, Provider::Claude);

    view.submission = None;
    let run = RunSummary {
        id: "run".into(),
        client_message_id: None,
        conversation_id: "codex-anchor".into(),
        project_id: "proj-1".into(),
        provider: Provider::Antigravity,
        title: "One conversation".into(),
        model: Some("gemini".into()),
        routing: None,
    };
    assert!(view.track_run(&run));
    assert_eq!(view.id.as_deref(), Some("codex-anchor"));
    assert_eq!(view.active_run_provider(), Provider::Antigravity);
    assert_eq!(view.target_provider, Provider::Claude);
    assert_eq!(
        view.selected_model(Some(&test_catalog("Claude"))),
        Some("chosen")
    );
    assert_eq!(view.draft, "Next message");
}

#[test]
fn history_from_a_naro_conversation_restores_identity_and_last_provider() {
    let conversation: crate::service::NaroConversation = serde_json::from_value(serde_json::json!({
        "id": "conv-1",
        "project_id": "proj-1",
        "title": "One conversation",
        "named": true,
        "cwd": "/workspace",
        "last_provider": "antigravity",
        "linked_providers": ["claude", "codex", "antigravity"],
        "pinned": false,
        "archived": false,
        "turn_count": 3,
        "created_at": 1,
        "updated_at": 2
    }))
    .unwrap();
    let mut view = View::new(Provider::Codex);
    view.id = Some("other".into());
    assert!(view.adopt_conversation(&conversation, None));
    assert_eq!(view.id.as_deref(), Some("conv-1"));
    assert_eq!(view.provider, Provider::Antigravity);
    assert_eq!(view.target_provider, Provider::Antigravity);

    view.target_provider = Provider::Codex;
    view.target_provider_explicit = true;
    assert!(!view.adopt_conversation(&conversation, None));
    assert_eq!(view.target_provider, Provider::Codex);
}

#[test]
fn fresh_history_updates_the_inferred_engine_for_an_existing_sidebar_row() {
    let mut conversation: crate::service::NaroConversation =
        serde_json::from_value(serde_json::json!({
            "id": "conv-1",
            "project_id": "proj-1",
            "title": "One conversation",
            "named": true,
            "cwd": "/workspace",
            "last_provider": "codex",
            "linked_providers": ["codex"],
            "pinned": false,
            "archived": false,
            "turn_count": 1,
            "created_at": 1,
            "updated_at": 1
        }))
        .unwrap();
    let mut view = View::new(conversation.last_provider);
    view.id = Some(conversation.id.clone());
    view.session = Some(conversation.clone());

    conversation.last_provider = Provider::Claude;
    assert!(!view.adopt_conversation(&conversation, None));
    assert_eq!(view.target_provider, Provider::Claude);

    view.target_provider = Provider::Antigravity;
    view.target_provider_explicit = true;
    assert!(!view.adopt_conversation(&conversation, None));
    assert_eq!(view.target_provider, Provider::Antigravity);
}
