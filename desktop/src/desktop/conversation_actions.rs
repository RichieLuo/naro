use super::*;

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
        let provider = if project_id.is_some() {
            Provider::Codex
        } else if folder.is_some() {
            self.filters.unwrap_or(self.view.provider)
        } else {
            self.view.provider
        };
        self.park_conversation();
        if let Some(folder) = folder {
            self.folder = folder;
        }
        self.begin_navigation();
        self.view = View::new(provider);
        self.restore_model_preference();
        self.view.project_id = project_id;
        self.restore_outgoing(ctx);
        self.note = None;
        self.restore_permission_mode(ctx);
        self.load_models(ctx, self.view.provider, false);
    }

    pub(super) fn open(&mut self, ctx: &egui::Context, session: Session) {
        if !self.can_navigate_in_workspace() {
            return;
        }
        self.park_conversation();
        self.begin_navigation();
        self.note = None;
        self.view = View::new(session.provider);
        self.view.target_provider = session.active_provider.unwrap_or(session.provider);
        self.view.id = Some(session.id.clone());
        self.view.title = Some(session.title.clone());
        let active_run = if self.remote.is_some() {
            self.running
                .iter()
                .find(|run| self.view.matches_run(run))
                .cloned()
        } else {
            self.service.active_run(session.provider, &session.id)
        };
        if let Some(run) = active_run {
            self.view.track_run(&run);
            if let Some(active) = run.active_provider {
                self.view.target_provider = active;
            }
        }
        self.view.session = Some(session);
        self.restore_conversation(ctx);
    }

    pub(super) fn open_run(&mut self, ctx: &egui::Context, run: RunSummary) {
        if !self.can_navigate_in_workspace() {
            return;
        }
        self.park_conversation();
        self.begin_navigation();
        self.note = None;
        self.view = View::new(run.provider);
        self.view.target_provider = run.active_provider.unwrap_or(run.provider);
        self.view.track_run(&run);
        self.view.title = Some(run.title);
        self.view.id = run.session_id;
        self.restore_conversation(ctx);
    }

    pub(super) fn open_attention(&mut self, ctx: &egui::Context, attention: SessionAttention) {
        if !self.can_navigate_in_workspace() {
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
                provider: attention.provider,
                active_provider: None,
                session_id: attention.session_id.clone(),
                title: attention.title,
                model: None,
            });
        self.open_run(ctx, run);
        if attention.session_id.is_none() {
            self.view.attention_run = Some(attention.run_id);
        }
    }

    pub(super) fn active_attention(&self) -> Option<&SessionAttention> {
        self.attention.iter().find(|entry| {
            entry.provider == self.view.provider
                && match entry.session_id.as_deref() {
                    Some(id) => self.view.id.as_deref() == Some(id),
                    None => [
                        self.view.run.as_deref(),
                        self.view.last_finished.as_deref(),
                        self.view.attention_run.as_deref(),
                    ]
                    .into_iter()
                    .any(|id| id == Some(entry.run_id.as_str())),
                }
        })
    }

    pub(super) fn acknowledge_visible_attention(&mut self, ctx: &egui::Context) {
        if self.activity_pending
            || self.attention_read_pending
            || Instant::now() < self.attention_read_retry
            || !ctx.input(|input| input.focused && input.viewport().minimized != Some(true))
            || ctx.memory(|memory| memory.top_modal_layer().is_some())
        {
            return;
        }
        let Some(entry) = self.active_attention() else {
            return;
        };
        let read = self.view.visible_attention_read(entry);
        if read.unread_reply.is_none() && read.unread_error.is_none() {
            return;
        }
        let entry = entry.clone();
        self.attention_read_pending = true;
        self.background(ctx, move |workspace| {
            let succeeded = workspace.acknowledge_attention(&entry, &read).is_ok();
            Update::AttentionRead(entry, read, succeeded)
        });
    }

    pub(super) fn restore_cached_history(&mut self) {
        if let Some(id) = &self.view.id
            && let Some(transcript) = self.workspace().cached_transcript(self.view.provider, id)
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
            if self.view.id.is_none() {
                self.view.id.clone_from(&entry.snapshot.run.session_id);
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
                self.view.run = Some(snapshot.run.id.clone());
            } else {
                self.view.run = None;
                self.view.last_finished = Some(snapshot.run.id.clone());
            }
            if snapshot.status == Status::Running
                || !snapshot.appears_in(&self.view.transcript, history_count)
            {
                self.view.run_model.clone_from(&snapshot.run.model);
                self.view.snapshot = Some(snapshot);
            } else {
                self.view.finished_turn_elapsed_ms = snapshot.turn_elapsed_ms;
            }
        }
        self.restore_outgoing(ctx);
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
        let provider = self.view.provider;
        let unread_reply = self
            .active_attention()
            .and_then(|entry| entry.unread_reply.clone());
        let reload = refresh || unread_reply.is_some() || search.is_some();
        let since = self.view.transcript.revision.clone();
        self.background(ctx, move |workspace| {
            let result = workspace
                .history(provider, &id, reload, since.as_deref())
                .map(|(session, transcript, active)| {
                    let first_message = search
                        .as_deref()
                        .and_then(|query| {
                            let messages = &transcript.as_ref()?.messages;
                            let occurrence = workspace.occurrences(&session, query).ok()?;
                            let turn = occurrence["data"][0]["turnId"].as_str()?;
                            messages
                                .iter()
                                .position(|message| message.turn_id.as_deref() == Some(turn))
                        })
                        .unwrap_or_default();
                    HistoryRead {
                        session,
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
                remote.forget_history(self.view.provider, id);
            } else {
                self.service.forget_transcript(self.view.provider, id);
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
        if refresh
            && self.view.snapshot.as_ref().is_some_and(|snapshot| {
                snapshot.status != Status::Running
                    && !snapshot.appears_in(&history, self.view.transcript.messages.len())
            })
        {
            self.view.history_request_warning = history.warning;
            return;
        }
        if self.view.transcript.revision != history.revision
            || self.view.transcript.messages.len() != history.messages.len()
        {
            self.view.finished_turn_elapsed_ms = None;
        }
        if unread_reply.is_some() {
            self.view.history_attention_reply = unread_reply.filter(|_| {
                history.messages.iter().any(|entry| entry.role == engine::Role::Assistant)
            });
        }
        self.view.transcript = history;
        self.view.history_loaded = true;
        self.view.context_report = None;
        if refresh && !self.view.busy() {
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
        if self.collaborations.disabled_for(
            target_provider,
            self.view.id.as_deref(),
            self.view.run.as_deref(),
        ) {
            self.view.helper_authorization.disable_next_turn = true;
        }
        let authorization = self
            .view
            .helper_authorization
            .request_value(self.view.run.is_some());
        if authorization
            .as_ref()
            .is_some_and(|value| value["enabled"] != false)
        {
            if let Err(error) = self.collaborations.validate(
                &self.view.helper_authorization.authorization,
                target_provider,
            ) {
                self.view.helper_authorization.error = Some(error);
                self.view.helper_authorization.open = true;
                return;
            }
        }
        let options = ModelOptions {
            model: self.view.selected_model(catalog).map(str::to_owned),
            reasoning_effort: self.view.selection.reasoning_effort.clone(),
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
            collaboration_mode: (target_provider == Provider::Codex)
                .then_some(self.view.collaboration_mode)
                .flatten(),
        };
        let target_session_id = if target_provider == self.view.provider {
            self.view.id.clone()
        } else {
            self.view
                .session
                .as_ref()
                .and_then(|session| session.bindings.get(&target_provider).cloned())
        };
        // Deserialize the optional wire authorization at the boundary; helper_tools is host-only.
        let request: TurnRequest = match conversation_request(
            serde_json::json!({
                "provider": target_provider,
                "conversation_provider": self.view.id.is_some().then_some(self.view.provider),
                "conversation_session_id": self.view.id,
                "materials_only": false,
                "client_message_id": message_id,
                "session_id": target_session_id,
                "project_id": (target_provider == Provider::Codex).then_some(self.view.project_id.clone()).flatten(),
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
                "images": [],
                "local_files": self.view.local_files,
                "collaboration": authorization,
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
        self.view.helper_authorization.sent(run.is_some());
        let active_run_provider = self.view.active_run_provider();
        let mode = if run.is_some()
            && target_provider == active_run_provider
            && target_provider.supports_steering()
            && !self.view.editing_withdrawn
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
        if options.fast_mode.is_some() {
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
        let target_session_id = if target_provider == self.view.provider {
            self.view.id.clone()
        } else {
            self.view
                .session
                .as_ref()
                .and_then(|session| session.bindings.get(&target_provider).cloned())
        };
        let request: TurnRequest = match conversation_request(
            serde_json::json!({
                "provider": target_provider,
                "conversation_provider": self.view.id.is_some().then_some(self.view.provider),
                "conversation_session_id": self.view.id,
                "materials_only": false,
                "client_message_id": message_id,
                "session_id": target_session_id,
                "project_id": (target_provider == Provider::Codex).then_some(self.view.project_id.clone()).flatten(),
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
                "images": [],
                "local_files": draft.local_files,
                "collaboration": null,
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
            && target_provider == active_run_provider
            && target_provider.supports_steering()
            && !draft.withdrawn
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
        self.view.id.as_ref().is_some_and(|id| {
            self.action_pending
                .contains_key(&(self.view.provider, id.clone()))
        })
    }

    pub(super) fn open_action(&mut self, body: ActionBody) {
        let Some(session) = self.view.session.clone() else {
            return;
        };
        self.action_serial += 1;
        self.action_dialog = Some(ActionDialog {
            id: self.action_serial,
            epoch: self.epoch,
            session,
            body,
            pending: false,
            error: None,
            status: None,
        });
    }

    pub(super) fn request_native_action(&mut self, ctx: &egui::Context, action: engine::SessionAction) {
        if self.view.busy() || self.native_pending() {
            return;
        }
        let Some(dialog) = &mut self.action_dialog else {
            return;
        };
        if dialog.pending || dialog.epoch != self.epoch {
            return;
        }
        self.action_serial += 1;
        let request = NativeRequest {
            serial: self.action_serial,
            dialog: dialog.id,
            epoch: dialog.epoch,
            session: dialog.session.clone(),
            action,
        };
        dialog.pending = true;
        dialog.error = None;
        dialog.status = None;
        self.action_pending.insert(
            (request.session.provider, request.session.id.clone()),
            request.serial,
        );
        self.background(ctx, move |service| {
            let result = service.session_action(&request.session, &request.action);
            Update::NativeAction(request, result)
        });
    }

    pub(super) fn finish_native_action(
        &mut self,
        ctx: &egui::Context,
        request: NativeRequest,
        result: Result<serde_json::Value, String>,
    ) {
        use engine::SessionAction as A;
        let key = (request.session.provider, request.session.id.clone());
        if self.action_pending.get(&key) != Some(&request.serial) {
            return;
        }
        self.action_pending.remove(&key);
        let current = request.is_current(&self.view, self.epoch);
        let visible = current
            && self
                .action_dialog
                .as_ref()
                .is_some_and(|dialog| dialog.id == request.dialog && dialog.epoch == request.epoch);
        let mutation = matches!(
            request.action,
            A::Rename { .. }
                | A::Fork
                | A::Archive
                | A::Unarchive
                | A::GoalSet { .. }
                | A::GoalClear
                | A::CheckpointRewind { .. }
        );
        if mutation && result.is_ok() {
            self.refresh_inventory(ctx, true);
        }
        if let Ok(value) = &result {
            match &request.action {
                A::Rename { name } => {
                    if let Some(Ok(inventory)) = self.inventories.get_mut(&request.session.provider)
                        && let Some(session) = inventory
                            .sessions
                            .iter_mut()
                            .find(|row| row.id == request.session.id)
                    {
                        session.title = name.clone();
                    }
                    if current {
                        self.view.title = Some(name.clone());
                        if let Some(session) = &mut self.view.session {
                            session.title = name.clone();
                        }
                    }
                }
                A::Fork if current => {
                    if let Some(id) = value["session_id"].as_str() {
                        let mut session = request.session.clone();
                        session.id = id.into();
                        session.title =
                            format!("{} ({})", session.title, self.language.text("创建分支"));
                        self.action_dialog = None;
                        self.open(ctx, session);
                        self.restore_composer_focus = true;
                        return;
                    }
                }
                A::Archive if current => {
                    self.action_dialog = None;
                    self.new_view(ctx, None, None);
                    self.restore_composer_focus = true;
                    return;
                }
                A::CheckpointRewind { .. } if current => self.read_history(ctx, true),
                _ => {}
            }
        }
        if !visible {
            return;
        }
        let dialog = self.action_dialog.as_mut().unwrap();
        dialog.pending = false;
        match result {
            Err(error) => dialog.error = Some(error),
            Ok(value) => {
                dialog.status = Some("操作完成");
                match (&mut dialog.body, request.action) {
                    (
                        ActionBody::Goal {
                            objective,
                            budget,
                            loaded,
                        },
                        A::GoalGet,
                    ) => {
                        *objective = value["goal"]["objective"]
                            .as_str()
                            .unwrap_or_default()
                            .into();
                        *budget = value["goal"]["tokenBudget"]
                            .as_u64()
                            .map(|n| n.to_string())
                            .unwrap_or_default();
                        *loaded = true;
                        dialog.status = None;
                    }
                    (
                        ActionBody::Goal {
                            objective, budget, ..
                        },
                        A::GoalClear,
                    ) => {
                        objective.clear();
                        budget.clear();
                    }
                    (ActionBody::Context, A::Context) => {
                        self.view.context_report = Some(engine::work::ContextUsage::new(
                            value["totalTokens"].as_u64(),
                            value["maxTokens"].as_u64(),
                        ));
                        dialog.status = None;
                    }
                    (
                        ActionBody::Rewind { selected, preview },
                        A::CheckpointPreview { message_id },
                    ) if selected.as_deref() == Some(&message_id) => {
                        *preview = (value["canRewind"] == true).then_some((message_id, value));
                        dialog.status = preview
                            .is_none()
                            .then_some("引擎未确认可回退，未执行文件更改。");
                    }
                    (ActionBody::Rewind { preview, .. }, A::CheckpointRewind { .. }) => {
                        *preview = None
                    }
                    (ActionBody::Extensions { result, .. }, A::Extensions | A::McpStatus) => {
                        *result = Some(value);
                        dialog.status = None;
                    }
                    (ActionBody::Rename { .. }, A::Rename { .. }) => {
                        self.action_dialog = None;
                        self.restore_composer_focus = true;
                    }
                    (ActionBody::Confirm { .. }, A::Fork) => {
                        dialog.error = Some("引擎未返回新会话，未切换页面。".into());
                    }
                    _ => {}
                }
            }
        }
    }

    pub(super) fn finish_submission(
        &mut self,
        message_id: uuid::Uuid,
        result: Result<Option<RunSummary>, SendFailure>,
    ) {
        if self.view.submission != Some(message_id) {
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
                    self.conversation_speeds
                        .remember_submission(&destination, &item);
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
                if self.view.is_new()
                    && let Some(message) =
                        self.view.outgoing.iter().find(|item| item.id == message_id)
                {
                    let key = OutgoingConversation::for_run(self.model_catalog_scope(), &run);
                    self.conversation_speeds.remember_submission(&key, message);
                }
                self.view.track_run(&run);
                self.view.title = Some(run.title);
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
