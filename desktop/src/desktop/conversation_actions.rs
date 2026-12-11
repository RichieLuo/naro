use super::*;

impl PendingAttentionRead {
    pub(super) fn hide_markers(&self, attention: &mut Vec<SessionAttention>) {
        attention.retain_mut(|entry| {
            if entry.conversation_id != self.target.conversation_id
                || (entry.conversation_id.is_empty() && entry.run_id != self.target.run_id)
            {
                return true;
            }
            if entry.unread_reply == self.read.unread_reply {
                entry.unread_reply = None;
            }
            if entry.unread_error.as_ref().map(|error| &error.run_id)
                == self.read.unread_error.as_ref()
            {
                entry.unread_error = None;
            }
            entry.unread_reply.is_some()
                || entry.unread_error.is_some()
                || entry.pending_approval.is_some()
                || entry.pending_question.is_some()
        });
    }
}

impl Desktop {
    pub(super) fn new_view(
        &mut self,
        ctx: &egui::Context,
        folder: Option<PathBuf>,
        project_id: Option<String>,
    ) {
        if !self.can_navigate_in_workspace() {
            return;
        }
        let provider = self.view.target_provider;
        self.park_conversation();
        if let Some(folder) = folder {
            self.folder = folder;
        }
        self.begin_navigation();
        self.initialize_draft(provider);
        self.view.project_id = project_id;
        self.restore_outgoing(ctx);
        self.note = None;
        self.restore_permission_mode(ctx);
        self.load_models(ctx, self.view.target_provider, false);
    }

    pub(super) fn effective_routing_group(&self) -> Option<&crate::routing::RoutingGroup> {
        match self.routing_config.resolve_group(
            self.view.routing_mode,
            self.view.routing_group_id.as_deref(),
        ) {
            crate::routing::ResolvedSessionRouting::Active(group) => Some(group),
            _ => None,
        }
    }

    pub(super) fn is_routing_active(&self) -> bool {
        !matches!(
            self.routing_config.resolve_group(
                self.view.routing_mode,
                self.view.routing_group_id.as_deref(),
            ),
            crate::routing::ResolvedSessionRouting::Disabled
        )
    }

    /// Resolve the team that should take over the next turn: the session's explicit
    /// selection wins, otherwise fall back to the persisted session binding.
    pub(super) fn effective_team_id(
        &self,
        provider: Provider,
        session_id: Option<&str>,
    ) -> Option<String> {
        session_id.and_then(|sid| {
            super::resolve_team_id(
                self.view.selected_team_id.as_deref(),
                &self.collaborations.team_bindings,
                provider,
                sid,
            )
        })
    }

    /// Persist a brand-new session's chosen team once a real `session_id` arrives.
    pub(super) fn maybe_bind_selected_team(&mut self, ctx: &egui::Context) {
        if self.view.team_bind_sent {
            return;
        }
        let Some(team_id) = self.view.selected_team_id.clone() else {
            return;
        };
        let Some(session_id) = self.view.id.clone() else {
            return;
        };
        self.view.team_bind_sent = true;
        self.collaborations.bind_session_team(
            ctx,
            self.view.target_provider,
            session_id,
            Some(team_id),
        );
    }

    pub(super) fn open(&mut self, ctx: &egui::Context, conversation: NaroConversation) {
        if !self.can_navigate_in_workspace() {
            return;
        }
        let scope = self.model_catalog_scope();
        if let Some((&local_id, _)) = self.local_conversations.iter().find(|(_, local)| {
            local.scope == scope && local.view.id.as_deref() == Some(conversation.id.as_str())
        }) {
            self.open_local_conversation(ctx, local_id);
            return;
        }
        self.park_conversation();
        self.begin_navigation();
        self.note = None;
        self.view = View::new(conversation.last_provider);
        self.view.routing_mode = conversation.routing_mode;
        self.view.routing_group_id = conversation.routing_group_id.clone();
        self.view.title = Some(conversation.title.clone());
        let active_run = if self.remote.is_some() {
            self.running
                .iter()
                .find(|run| run.conversation_id == conversation.id)
                .cloned()
        } else {
            self.service.active_run(&conversation.id)
        };
        self.view
            .adopt_conversation(&conversation, active_run.as_ref());
        if let Some(run) = active_run {
            self.view.track_run(&run);
        }
        self.view.session = Some(conversation);
        self.restore_conversation(ctx);
        self.acknowledge_opened_attention(ctx);
    }

    pub(super) fn open_run(&mut self, ctx: &egui::Context, run: RunSummary) {
        if !self.can_navigate_in_workspace() {
            return;
        }
        let scope = self.model_catalog_scope();
        if let Some((&local_id, _)) = self.local_conversations.iter().find(|(_, local)| {
            local.scope == scope
                && (local.view.matches_run(&run) || local.view.run.as_ref() == Some(&run.id))
        }) {
            self.open_local_conversation(ctx, local_id);
            return;
        }
        self.park_conversation();
        self.begin_navigation();
        self.note = None;
        self.view = View::new(run.provider);
        self.view.target_provider = run
            .routing
            .as_ref()
            .filter(|routing| routing.enabled)
            .map_or(run.provider, |routing| routing.default_provider);
        self.view.track_run(&run);
        self.view.title = Some(run.title);
        self.restore_conversation(ctx);
        self.acknowledge_opened_attention(ctx);
    }

    pub(super) fn open_local_conversation(&mut self, ctx: &egui::Context, id: uuid::Uuid) {
        if !self.can_navigate_in_workspace() {
            return;
        }
        if self.view.local_id == Some(id) {
            self.acknowledge_opened_attention(ctx);
            return;
        }
        let Some(local) = self.local_conversations.remove(&id) else {
            return;
        };
        self.park_conversation();
        self.begin_navigation();
        self.view = local.view;
        self.folder = local.folder;
        self.note = None;
        if let Some(known) = self
            .conversations
            .iter()
            .find(|row| Some(&row.id) == self.view.id.as_ref())
        {
            self.view.session = Some(known.clone());
        }
        self.restore_conversation(ctx);
        self.acknowledge_opened_attention(ctx);
    }

    pub(super) fn open_attention(&mut self, ctx: &egui::Context, attention: SessionAttention) {
        if !self.can_navigate_in_workspace() {
            return;
        }
        if let Some(conv) = self
            .conversations
            .iter()
            .find(|c| c.id == attention.conversation_id)
            .cloned()
        {
            self.open(ctx, conv);
            return;
        }
        let run = self
            .running
            .iter()
            .find(|run| run.id == attention.run_id)
            .cloned()
            .unwrap_or(RunSummary {
                id: attention.run_id.clone(),
                client_message_id: None,
                conversation_id: attention.conversation_id.clone(),
                project_id: String::new(),
                provider: attention.provider,
                title: attention.title,
                model: None,
                routing: None,
            });
        self.open_run(ctx, run);
        if attention.conversation_id.is_empty() {
            self.view.attention_run = Some(attention.run_id);
        }
    }

    pub(super) fn matches_attention_view(view: &View, entry: &SessionAttention) -> bool {
        if !entry.conversation_id.is_empty() {
            view.id.as_deref() == Some(entry.conversation_id.as_str())
        } else {
            [
                view.run.as_deref(),
                view.last_finished.as_deref(),
                view.attention_run.as_deref(),
            ]
            .into_iter()
            .any(|id| id == Some(entry.run_id.as_str()))
        }
    }

    pub(super) fn active_attention(&self) -> Option<&SessionAttention> {
        self.attention
            .iter()
            .find(|entry| Self::matches_attention_view(&self.view, entry))
    }

    pub(super) fn open_notification_target(
        &mut self,
        ctx: &egui::Context,
        target: notifications::NotificationTarget,
    ) {
        self.settings_page = None;
        self.scheduled_tasks.open = false;
        self.teams_page.open = false;
        self.pair_dialog = false;
        self.quota_dialog = false;
        self.privacy_dialog = false;
        if let Some(entry) = self
            .attention
            .iter()
            .find(|entry| {
                (!target.conversation_id.is_empty()
                    && entry.conversation_id == target.conversation_id)
                    || (!target.run_id.is_empty() && entry.run_id == target.run_id)
            })
            .cloned()
        {
            self.open_attention(ctx, entry);
            return;
        }
        if !target.conversation_id.is_empty()
            && let Some(conv) = self
                .conversations
                .iter()
                .find(|c| c.id == target.conversation_id)
                .cloned()
        {
            self.open(ctx, conv);
            return;
        }
        if !target.run_id.is_empty()
            && let Some(run) = self
                .running
                .iter()
                .find(|run| run.id == target.run_id)
                .cloned()
        {
            self.open_run(ctx, run);
        }
    }

    pub(super) fn acknowledge_visible_attention(&mut self, ctx: &egui::Context) {
        if !ctx.input(|input| input.focused && input.viewport().minimized != Some(true))
            || ctx.memory(|memory| memory.top_modal_layer().is_some())
        {
            return;
        }
        let Some(entry) = self.active_attention().cloned() else {
            return;
        };
        let read = self.view.visible_attention_read(&entry);
        self.queue_attention_read(ctx, entry, read);
    }

    fn acknowledge_opened_attention(&mut self, ctx: &egui::Context) {
        let Some(entry) = self.active_attention().cloned() else {
            return;
        };
        if let Some(error) = &entry.unread_error {
            self.view.attention_error = Some(error.clone());
        }
        if entry.conversation_id.is_empty() {
            self.view.detached_attention_reply.clone_from(&entry.unread_reply);
        }
        let read = AttentionRead {
            unread_reply: entry.unread_reply.clone(),
            unread_error: entry.unread_error.as_ref().map(|error| error.run_id.clone()),
        };
        self.queue_attention_read(ctx, entry, read);
    }

    fn queue_attention_read(
        &mut self,
        ctx: &egui::Context,
        target: SessionAttention,
        read: AttentionRead,
    ) {
        if read.unread_reply.is_none() && read.unread_error.is_none() {
            return;
        }
        let pending = PendingAttentionRead {
            id: uuid::Uuid::new_v4(),
            scope: self.model_catalog_scope(),
            target,
            read,
            retry_at: Some(Instant::now()),
        };
        pending.hide_markers(&mut self.attention);
        self.attention_reads.push(pending);
        self.flush_attention_reads(ctx);
        ctx.request_repaint();
    }

    pub(super) fn flush_attention_reads(&mut self, ctx: &egui::Context) {
        if self.attention_reads.is_empty() {
            return;
        }
        let scope = self.model_catalog_scope();
        let now = Instant::now();
        let ready: Vec<_> = self
            .attention_reads
            .iter_mut()
            .filter_map(|pending| {
                if pending.scope != scope || !pending.retry_at.is_some_and(|at| now >= at) {
                    return None;
                }
                pending.retry_at = None;
                Some((pending.id, pending.target.clone(), pending.read.clone()))
            })
            .collect();
        for (id, target, read) in ready {
            self.background(ctx, move |workspace| {
                Update::AttentionRead(id, workspace.acknowledge_attention(&target, &read).is_ok())
            });
        }
    }

    pub(super) fn finish_attention_read(&mut self, id: uuid::Uuid, succeeded: bool) {
        let Some(index) = self.attention_reads.iter().position(|read| read.id == id) else {
            return;
        };
        if succeeded {
            self.attention_reads.swap_remove(index);
            // An activity read started before the POST finished can still contain the old marker.
            self.attention_read_revision += 1;
        } else {
            self.attention_reads[index].retry_at = Some(Instant::now() + Duration::from_secs(2));
        }
    }

    pub(super) fn restore_cached_history(&mut self) {
        if let Some(id) = &self.view.id
            && let Some(transcript) = self.workspace().cached_transcript(id)
        {
            self.view.transcript = transcript;
            self.view.history_loaded = true;
        }
    }

    pub(super) fn restore_conversation(&mut self, ctx: &egui::Context) {
        let cached = self
            .recent_run_snapshots
            .take(&self.model_catalog_scope(), &self.view);
        if let Some(entry) = &cached {
            if self.view.id.is_none() && !entry.snapshot.run.conversation_id.is_empty() {
                self.view.provider = entry.snapshot.run.provider;
                self.view.id = Some(entry.snapshot.run.conversation_id.clone());
            }
        }
        self.restore_cached_history();
        if let Some(RecentRunSnapshot {
            snapshot,
            history_count,
            ..
        }) = cached
        {
            if snapshot.status == Status::Running {
                self.view.track_run(&snapshot.run);
            } else {
                self.view.run = None;
                self.view.last_finished = Some(snapshot.run.id.clone());
            }
            if snapshot.status == Status::Running
                || !snapshot.appears_in(&self.view.transcript, history_count)
            {
                self.view.run_provider = Some(snapshot.run.provider);
                self.view.run_model.clone_from(&snapshot.run.model);
                self.view.snapshot = Some(snapshot);
            } else {
                self.view.finished_turn_elapsed_ms = snapshot.turn_elapsed_ms;
            }
        }
        self.restore_outgoing(ctx);
        let scope = self.conversation_layout_scope();
        self.conversation_preferences
            .restore_layout(&scope, &mut self.view);
        self.files
            .restore_for_conversation(ctx, self.view.id.as_deref());
        self.restore_permission_mode(ctx);
        self.load_models(ctx, self.view.target_provider, false);
        if self.remote.is_some() || !self.view.history_loaded || !self.view.busy() {
            let refresh = self.view.run.is_none() && self.view.snapshot.is_some();
            self.read_history(ctx, refresh);
        }
    }

    pub(super) fn read_history(&mut self, ctx: &egui::Context, refresh: bool) {
        self.request_history(ctx, refresh, None);
    }

    pub(super) fn request_history(&mut self, ctx: &egui::Context, refresh: bool, search: Option<String>) {
        let Some(id) = self.view.id.clone() else {
            return;
        };
        if self.view.history_loading && !refresh {
            return;
        }
        self.history_serial += 1;
        let serial = self.history_serial;
        let snapshot_serial = self.snapshot_serial;
        self.view.history_loading = true;
        let unread_reply = self
            .active_attention()
            .and_then(|entry| entry.unread_reply.clone());
        let reload = refresh || unread_reply.is_some() || search.is_some();
        let since = self.view.transcript.revision.clone();
        self.background(ctx, move |workspace| {
            let result = workspace
                .history(&id, reload, since.as_deref())
                .map(|(conversation, transcript, active)| {
                    let first_message = search
                        .as_deref()
                        .and_then(|query| {
                            let messages = &transcript.as_ref()?.messages;
                            let occ = workspace.occurrences(&conversation.id, query).ok()?;
                            let turn = occ.occurrences.first()?;
                            let turn_id = format!("turn-{}", turn.turn_seq);
                            messages
                                .iter()
                                .position(|message| message.turn_id.as_deref() == Some(&turn_id))
                        })
                        .unwrap_or_default();
                    HistoryRead {
                        conversation,
                        transcript,
                        active,
                        snapshot_serial,
                        first_message,
                    }
                });
            Update::Transcript(serial, result, refresh, unread_reply)
        });
    }

    pub(super) fn discard_cached_history(&mut self, warning: String) {
        if let Some(id) = &self.view.id {
            if let Some(remote) = &self.remote {
                remote.forget_history(id);
            } else {
                self.service.forget_transcript(id);
            }
        }
        self.view.transcript = Transcript::default();
        self.view.history_loaded = false;
        self.view.history_attention_reply = None;
        self.view.history_request_warning = Some(warning);
        self.view.finished_turn_elapsed_ms = None;
        self.view.context_report = None;
    }

    pub(super) fn apply_history(&mut self, history: Transcript, refresh: bool, unread_reply: Option<String>) {
        let finished_snapshot = self
            .view
            .snapshot
            .as_ref()
            .filter(|snapshot| snapshot.status != Status::Running);
        let history_includes_snapshot = finished_snapshot.is_some_and(|snapshot| {
            snapshot.appears_in(&history, self.view.transcript.messages.len())
        });
        if refresh && finished_snapshot.is_some() && !history_includes_snapshot {
            self.view.history_request_warning = history.warning;
            return;
        }
        if self.view.transcript.revision != history.revision
            || self.view.transcript.messages.len() != history.messages.len()
        {
            self.view.finished_turn_elapsed_ms = None;
        }
        // Opening the conversation (and loading its transcript) counts as reading it:
        // the unread reply is acknowledged regardless of whether the transcript happens to
        // contain an assistant message, so runs whose reply produced no text still clear.
        if unread_reply.is_some() {
            self.view.history_attention_reply = unread_reply;
        }
        View::reconcile_saved_messages(&mut self.view.outgoing, &history);
        self.view.transcript = history;
        self.view.history_loaded = true;
        self.view.context_report = None;
        if (refresh || history_includes_snapshot) && !self.view.busy() {
            if let Some(snapshot) = self.view.snapshot.take() {
                self.view.finished_turn_elapsed_ms = snapshot.turn_elapsed_ms;
            }
            self.view.run_model = None;
        }
    }

    pub(super) fn add_files(&mut self, paths: Vec<PathBuf>) {
        if self.view.pending() {
            return;
        }
        let (images, references) = paths.into_iter().partition::<Vec<_>, _>(|path| {
            path.extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| {
                    matches!(
                        ext.to_ascii_lowercase().as_str(),
                        "png" | "jpg" | "jpeg" | "gif" | "webp"
                    )
                })
                && path.is_file()
        });
        if self.remote.is_some() && !references.is_empty() {
            self.note = Some("远程会话支持从本机发送图片。".into());
        }
        for path in references.into_iter().filter(|_| self.remote.is_none()) {
            let directory = path.is_dir();
            let Ok(path) = path.into_os_string().into_string() else {
                self.note = Some("附件路径包含无法显示的字符。".into());
                continue;
            };
            if !self.view.local_files.iter().any(|file| file.path == path) {
                self.view
                    .local_files
                    .push(LocalAttachment { path, directory });
            }
        }
        if !images.is_empty() {
            self.add_images(images);
        }
    }

    pub(super) fn add_images(&mut self, paths: Vec<PathBuf>) {
        let mut images = self.view.attachments.clone();
        for path in paths {
            if images.len() >= MAX_IMAGE_ATTACHMENTS {
                self.note = Some("最多可以附加四张图片".into());
                break;
            }
            match ImageAttachment::from_file(path) {
                Ok(image) => images.push(image),
                Err(error) => {
                    self.note = Some(error.to_string());
                    break;
                }
            }
        }
        match validate_image_attachments(&images) {
            Ok(()) => self.view.attachments = images,
            Err(error) => self.note = Some(error.to_string()),
        }
    }

    pub(super) fn add_clipboard_image(&mut self, image: Result<ImageAttachment, String>) {
        let result = image.and_then(|image| {
            if self.view.pending() {
                return Err("消息正在发送，请稍后再粘贴图片。".into());
            }
            if self.view.attachments.len() >= MAX_IMAGE_ATTACHMENTS {
                return Err("最多可以附加四张图片".into());
            }
            self.view.attachments.push(image);
            if let Err(error) = validate_image_attachments(&self.view.attachments) {
                self.view.attachments.pop();
                return Err(error.to_string());
            }
            Ok(())
        });
        self.note = result.err();
    }

    pub(super) fn submit(&mut self, ctx: &egui::Context) {
        if self.view.pending()
            || self.view.stopping
            || self.permission_pending
            || self.run_command_pending
            || self.native_pending()
            || !self.view.has_draft()
        {
            return;
        }
        let target_provider = self.view.target_provider;
        let catalog = self.models.get(&target_provider);
        if self.view.needs_model_reselect.is_some()
            && self.view.selection.model.is_none()
        {
            self.note = Some("请先在模型设置面板中重新选择可用模型。".into());
            return;
        }
        let message_id = uuid::Uuid::new_v4();
        let options = ModelOptions {
            model: self.view.selected_model(catalog).map(str::to_owned),
            reasoning_effort: self.selected_reasoning_effort(catalog).map(str::to_owned),
            fast_mode: self.selected_fast_mode(catalog),
            permission_mode: self
                .view
                .selected_permission(catalog)
                .or_else(|| {
                    if target_provider == Provider::Codex {
                        catalog?.default_permission_mode
                    } else {
                        None
                    }
                })
                .map(str::to_owned),
            approval_policy: None,
            collaboration_mode: None,
        };
        let routing_active = self.is_routing_active();
        let request: TurnRequest = match conversation_request(
            serde_json::json!({
                "provider": target_provider,
                "conversation_id": self.view.id,
                "materials_only": false,
                "client_message_id": message_id,
                "project_id": self.view.project_id,
                "routing_mode": self.view.routing_mode,
                "routing_group_id": self.view.routing_group_id,
                "additional_directories": self.view.startup.additional_directories.lines()
                    .map(str::trim).filter(|s| !s.is_empty()).map(PathBuf::from).collect::<Vec<_>>(),
                "context_files": self.view.startup.context_files.lines()
                    .map(str::trim).filter(|s| !s.is_empty()).map(PathBuf::from).collect::<Vec<_>>(),
                "agent": (target_provider != Provider::Codex && !self.view.startup.agent.trim().is_empty())
                    .then(|| self.view.startup.agent.trim()),
                "worktree": (self.view.id.is_none() && target_provider == Provider::Claude
                    && !self.view.startup.worktree.trim().is_empty()).then(|| self.view.startup.worktree.trim()),
                "options": options,
                "cwd": self.view.session.as_ref().map(|session| &session.cwd).unwrap_or(&self.folder),
                "prompt": self.view.draft,
                "conversation_reference_ids": self.view.references.iter().map(|reference| &reference.id).collect::<Vec<_>>(),
                "images": [],
                "local_files": self.view.local_files,
                "orchestration": self
                    .effective_team_id(target_provider, self.view.id.as_deref())
                    .map(|team_id| serde_json::json!({ "enabled": true, "team_id": team_id })),
            }),
            self.view.local_files.clone(),
        ) {
            Ok(request) => request,
            Err(error) => {
                self.note = Some(format!("无法构建会话请求：{error}"));
                return;
            }
        };
        let run = self.view.run.clone();
        if self.view.id.is_none() && run.is_none() && self.view.local_id.is_none() {
            let time = ctx.input(|input| input.time);
            if self.effort_wave.trigger_launch_pulse(&self.view, time) {
                ctx.request_repaint();
            }
            self.view.local_id = Some(message_id);
            let prompt = self.view.draft.trim();
            let title = if prompt.is_empty() {
                self.view.attachments.first().map(ImageAttachment::name)
                    .or_else(|| self.view.references.first().map(|reference| reference.title.as_str()))
                    .unwrap_or_default()
            } else {
                prompt
            };
            self.view.title = Some(engine::short(title, 120));
        }
        let active_run_provider = self.view.active_run_provider();
        let mode = if run.is_some()
            && !routing_active
            && target_provider == active_run_provider
            && target_provider.supports_steering()
            && !self.view.editing_withdrawn
            && self.view.references.is_empty()
        {
            self.send_mode
        } else {
            SendMode::Queue
        };
        let previous_follow_ups = self
            .view
            .snapshot
            .as_ref()
            .filter(|snapshot| run.as_ref() == Some(&snapshot.run.id))
            .into_iter()
            .flat_map(|snapshot| snapshot.follow_ups.iter().map(|entry| entry.id.clone()))
            .collect();
        let images = std::mem::take(&mut self.view.attachments);
        let mut selection_snapshot = self.view.selection.clone();
        if options.fast_mode.is_some() || options.reasoning_effort.is_some() {
            selection_snapshot.reasoning_effort.clone_from(&options.reasoning_effort);
            selection_snapshot.model.clone_from(&options.model);
            selection_snapshot.fast_mode = options.fast_mode;
        }
        self.view.outgoing.push(OutgoingMessage {
            id: message_id,
            provider: target_provider,
            options,
            draft: ComposerDraft {
                text: std::mem::take(&mut self.view.draft),
                images: images.clone(),
                local_files: std::mem::take(&mut self.view.local_files),
                references: std::mem::take(&mut self.view.references),
                startup: self.view.startup.clone(),
                withdrawn: std::mem::take(&mut self.view.editing_withdrawn),
                provider: Some(target_provider),
                selection: Some(selection_snapshot),
            },
            run: run.clone(),
            follow_up: run.is_some(),
            previous_follow_ups,
            follow_up_id: None,
            accepted: false,
            failure: None,
        });
        self.view.preview_model_change = false;
        self.view.submission = Some(message_id);
        self.view.reveal_outgoing = true;
        self.note = None;
        self.background(ctx, move |workspace| {
            Update::Submitted(
                message_id,
                workspace.submit(run.as_deref(), mode, request, images),
            )
        });
    }

    pub(super) fn retry_outgoing(&mut self, ctx: &egui::Context, message_id: uuid::Uuid) {
        if self.view.pending() || self.view.stopping || self.permission_pending {
            return;
        }
        let Some(index) = self
            .view
            .outgoing
            .iter()
            .position(|message| message.id == message_id)
        else {
            return;
        };
        let run = self.view.run.clone();
        let active_run_provider = self.view.active_run_provider();
        let target_provider = self.view.outgoing[index].provider;
        let options = self.view.outgoing[index].options.clone();
        let draft = self.view.outgoing[index].draft.clone();
        let routing_active = self.is_routing_active();
        let request: TurnRequest = match conversation_request(
            serde_json::json!({
                "provider": target_provider,
                "conversation_id": self.view.id,
                "materials_only": false,
                "client_message_id": message_id,
                "project_id": self.view.project_id,
                "routing_mode": self.view.routing_mode,
                "routing_group_id": self.view.routing_group_id,
                "additional_directories": draft.startup.additional_directories.lines()
                    .map(str::trim).filter(|s| !s.is_empty()).map(PathBuf::from).collect::<Vec<_>>(),
                "context_files": draft.startup.context_files.lines()
                    .map(str::trim).filter(|s| !s.is_empty()).map(PathBuf::from).collect::<Vec<_>>(),
                "agent": (target_provider != Provider::Codex && !draft.startup.agent.trim().is_empty())
                    .then(|| draft.startup.agent.trim()),
                "worktree": (self.view.id.is_none() && target_provider == Provider::Claude
                    && !draft.startup.worktree.trim().is_empty()).then(|| draft.startup.worktree.trim()),
                "options": options,
                "cwd": self.view.session.as_ref().map(|session| &session.cwd).unwrap_or(&self.folder),
                "prompt": draft.text,
                "conversation_reference_ids": draft.references.iter().map(|reference| &reference.id).collect::<Vec<_>>(),
                "images": [],
                "local_files": draft.local_files,
                "orchestration": self
                    .effective_team_id(target_provider, self.view.id.as_deref())
                    .map(|team_id| serde_json::json!({ "enabled": true, "team_id": team_id })),
            }),
            draft.local_files.clone(),
        ) {
            Ok(request) => request,
            Err(error) => {
                self.note = Some(format!("无法重试发送：{error}"));
                return;
            }
        };
        let mode = if run.is_some()
            && !routing_active
            && target_provider == active_run_provider
            && target_provider.supports_steering()
            && !draft.withdrawn
            && draft.references.is_empty()
        {
            self.send_mode
        } else {
            SendMode::Queue
        };
        let previous_follow_ups = self
            .view
            .snapshot
            .as_ref()
            .filter(|snapshot| run.as_ref() == Some(&snapshot.run.id))
            .into_iter()
            .flat_map(|snapshot| snapshot.follow_ups.iter().map(|entry| entry.id.clone()))
            .collect();
        let entry = &mut self.view.outgoing[index];
        entry.run = run.clone();
        entry.follow_up = run.is_some();
        entry.previous_follow_ups = previous_follow_ups;
        entry.follow_up_id = None;
        entry.accepted = false;
        entry.failure = None;
        self.view.submission = Some(message_id);
        self.view.reveal_outgoing = true;
        self.note = None;
        let images = draft.images;
        self.background(ctx, move |workspace| {
            Update::Submitted(
                message_id,
                workspace.submit(run.as_deref(), mode, request, images),
            )
        });
    }

    pub(super) fn run_command(&mut self, ctx: &egui::Context, id: String, command: RunCommand) {
        if self.run_command_pending {
            return;
        }
        if matches!(command, RunCommand::Stop) {
            self.view.stopping = true;
        }
        if self.remote.is_some() {
            self.run_command_pending = true;
            self.reset_snapshot_poll();
            self.background(ctx, move |workspace| {
                let result = workspace.run_command(&id, &command);
                Update::RunCommand(id, command, result)
            });
        } else {
            let result = self.workspace().run_command(&id, &command);
            self.finish_run_command(ctx, &id, command, result);
        }
    }

    pub(super) fn finish_run_command(
        &mut self,
        ctx: &egui::Context,
        id: &str,
        command: RunCommand,
        result: Result<Option<ComposerDraft>, String>,
    ) {
        self.run_command_pending = false;
        let same_run =
            self.view.run.as_deref() == Some(id) || self.view.last_finished.as_deref() == Some(id);
        if !same_run {
            return;
        }
        self.last_snapshot = Instant::now() - Duration::from_secs(1);
        match result {
            Ok(draft) => {
                if matches!(
                    command,
                    RunCommand::Approve { .. } | RunCommand::ApproveOption { .. }
                ) {
                    self.last_runs = Instant::now() - Duration::from_secs(2);
                }
                if let Some(draft) = draft {
                    if let RunCommand::Withdraw(message_id) = &command {
                        self.view
                            .outgoing
                            .retain(|message| message.follow_up_id.as_ref() != Some(message_id));
                        if let Some(snapshot) = &mut self.view.snapshot {
                            snapshot.follow_ups.retain(|entry| entry.id != *message_id);
                        }
                    }
                    self.view.show_draft(draft);
                    if let Some(editor) = self.composer_focus {
                        ctx.memory_mut(|memory| memory.request_focus(editor));
                    }
                }
                if let Some(snapshot) = &mut self.view.snapshot {
                    match command {
                        RunCommand::Approve { approval_id, .. }
                        | RunCommand::ApproveOption { approval_id, .. }
                            if snapshot
                                .approval
                                .as_ref()
                                .is_some_and(|request| request.id == approval_id) =>
                        {
                            snapshot.approval = None;
                        }
                        RunCommand::Answer { question_id, .. }
                            if snapshot
                                .question
                                .as_ref()
                                .is_some_and(|request| request.id == question_id) =>
                        {
                            self.view.question_form = None;
                            snapshot.question = None;
                        }
                        _ => {}
                    }
                }
            }
            Err(problem) => match command {
                RunCommand::Stop => {
                    self.view.stopping = false;
                    self.note = Some(problem);
                }
                RunCommand::Answer { question_id, .. } => {
                    if let Some(form) = &mut self.view.question_form
                        && form.id == question_id
                    {
                        form.error = Some(problem);
                    }
                }
                _ => self.note = Some(problem),
            },
        }
    }

    pub(super) fn native_pending(&self) -> bool {
        self.action_pending
    }

    pub(super) fn set_session_routing(
        &mut self,
        ctx: &egui::Context,
        mode: crate::routing::SessionRoutingMode,
        group_id: Option<String>,
    ) {
        let group_id = match mode {
            crate::routing::SessionRoutingMode::Group => group_id,
            _ => None,
        };
        self.view.routing_mode = mode;
        self.view.routing_group_id = group_id.clone();
        if let Some(session) = &mut self.view.session {
            session.routing_mode = mode;
            session.routing_group_id = group_id.clone();
            session.routing_enabled = mode == crate::routing::SessionRoutingMode::Group;
        }
        if let Some(id) = self.view.id.clone() {
            let patch = ConversationPatch {
                routing_mode: Some(mode),
                routing_group_id: group_id,
                ..Default::default()
            };
            self.background(ctx, move |workspace| {
                Update::ConversationUpdated(0, false, workspace.update_conversation(&id, &patch))
            });
        }
    }

    pub(super) fn open_action(&mut self, body: ActionBody) {
        self.action_serial += 1;
        self.action_dialog = Some(ActionDialog {
            id: self.action_serial,
            epoch: self.epoch,
            body,
            pending: false,
            error: None,
            status: None,
        });
    }

    pub(super) fn submit_conversation_patch(
        &mut self,
        ctx: &egui::Context,
        conversation_id: String,
        patch: ConversationPatch,
    ) {
        if self.action_pending {
            return;
        }
        let dialog_id = self.action_dialog.as_ref().map_or(0, |d| d.id);
        if let Some(dialog) = &mut self.action_dialog {
            dialog.pending = true;
            dialog.error = None;
        }
        self.action_pending = true;
        self.background(ctx, move |workspace| {
            Update::ConversationUpdated(
                dialog_id,
                patch.archived == Some(true),
                workspace.update_conversation(&conversation_id, &patch),
            )
        });
    }

    pub(super) fn submit_delete_conversation(
        &mut self,
        ctx: &egui::Context,
        conversation_id: String,
    ) {
        if self.action_pending {
            return;
        }
        let dialog_id = self.action_dialog.as_ref().map_or(0, |d| d.id);
        if let Some(dialog) = &mut self.action_dialog {
            dialog.pending = true;
            dialog.error = None;
        }
        self.action_pending = true;
        self.background(ctx, move |workspace| {
            let result = workspace.delete_conversation(&conversation_id);
            Update::ConversationDeleted(dialog_id, conversation_id, result)
        });
    }

    pub(super) fn submit_project_patch(
        &mut self,
        ctx: &egui::Context,
        project_id: String,
        patch: ProjectPatch,
    ) {
        if self.action_pending {
            return;
        }
        let dialog_id = self.action_dialog.as_ref().map_or(0, |d| d.id);
        if let Some(dialog) = &mut self.action_dialog {
            dialog.pending = true;
            dialog.error = None;
        }
        self.action_pending = true;
        self.background(ctx, move |workspace| {
            Update::ProjectUpdated(dialog_id, workspace.update_project(&project_id, &patch))
        });
    }

    pub(super) fn submit_delete_project(&mut self, ctx: &egui::Context, project_id: String) {
        if self.action_pending {
            return;
        }
        let dialog_id = self.action_dialog.as_ref().map_or(0, |d| d.id);
        if let Some(dialog) = &mut self.action_dialog {
            dialog.pending = true;
            dialog.error = None;
        }
        self.action_pending = true;
        self.background(ctx, move |workspace| {
            let result = workspace.delete_project(&project_id);
            Update::ProjectDeleted(dialog_id, project_id, result)
        });
    }

    pub(super) fn finish_submission(
        &mut self,
        message_id: uuid::Uuid,
        result: Result<Option<RunSummary>, SendFailure>,
    ) {
        if self.view.submission != Some(message_id) {
            if let Some(local) = self
                .local_conversations
                .values_mut()
                .find(|local| local.view.submission == Some(message_id))
            {
                let view = &mut local.view;
                view.submission = None;
                OutgoingMessage::record_result(&mut view.outgoing, message_id, &result);
                if let Ok(Some(run)) = &result {
                    if view.id.is_none()
                        && let Some(message) = view.outgoing.iter().find(|item| item.id == message_id)
                    {
                        let key = OutgoingConversation::for_run(local.scope.clone(), run);
                        self.conversation_preferences.remember_submission(
                            &key,
                            message.provider,
                            &message.options,
                        );
                    }
                    if view.last_finished.as_deref() != Some(run.id.as_str()) {
                        view.track_run(run);
                        view.title = Some(run.title.clone());
                    }
                }
                self.last_runs = Instant::now() - Duration::from_secs(2);
                self.merge_confirmed_local_conversations();
                return;
            }
            if let Some((key, parked)) = self
                .parked_outgoing
                .iter_mut()
                .find(|(_, parked)| parked.submission == Some(message_id))
            {
                parked.submission = None;
                OutgoingMessage::record_result(&mut parked.messages, message_id, &result);
                if matches!(key.target, OutgoingTarget::New(..))
                    && let Ok(Some(run)) = &result
                    && let Some(index) = parked
                        .messages
                        .iter()
                        .position(|item| item.id == message_id)
                {
                    let destination = OutgoingConversation::for_run(key.scope.clone(), run);
                    let item = parked.messages.remove(index);
                    self.conversation_preferences
                        .remember_submission(&destination, item.provider, &item.options);
                    self.parked_outgoing
                        .entry(destination)
                        .or_default()
                        .messages
                        .push(item);
                }
            }
            return;
        }
        self.view.submission = None;
        OutgoingMessage::record_result(&mut self.view.outgoing, message_id, &result);
        if let Ok(run) = result {
            if let Some(run) = run {
                self.last_runs = Instant::now() - Duration::from_secs(2);
                if self.view.id.is_none()
                    && let Some(message) =
                        self.view.outgoing.iter().find(|item| item.id == message_id)
                {
                    let key = OutgoingConversation::for_run(self.model_catalog_scope(), &run);
                    self.conversation_preferences.remember_submission(&key, message.provider, &message.options);
                }
                if self.view.last_finished.as_deref() != Some(run.id.as_str()) {
                    self.view.track_run(&run);
                    self.view.title = Some(run.title);
                }
            } else {
                self.view.reconcile_outgoing();
            }
            if !self.view.has_draft()
                && let Some(draft) = self.view.other_drafts.pop_front()
            {
                self.view.show_draft(draft);
            }
        } else {
            self.last_runs = Instant::now() - Duration::from_secs(2);
        }
        self.reset_snapshot_poll();
    }

}
