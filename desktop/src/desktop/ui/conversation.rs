use super::*;

impl Desktop {
    pub(super) fn new_session_form(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let palette = Palette::of(ui);
        let language = Language::in_ui(ui);
        ui.label(RichText::new(language.text("新建会话")).size(31.));
        ui.label(
            RichText::new("选择项目目录和执行引擎，直接发送即可开始对话；对话过程中可随时切换引擎与模型。")
                .small()
                .color(palette.muted),
        );
        ui.add_space(16.);
        ui.add_enabled_ui(!self.view.pending(), |ui| {
            ui.label(
                RichText::new(language.text(if self.remote.is_some() {
                    "目标电脑的工作目录"
                } else {
                    "工作目录"
                }))
                .color(palette.muted)
                .size(12.5),
            );
            if self.remote.is_some() {
                let mut directory = self.folder.to_string_lossy().into_owned();
                if input::text_edit(
                    ui,
                    TextEdit::singleline(&mut directory)
                        .desired_width(f32::INFINITY)
                        .margin(Margin::symmetric(9, 7))
                        .hint_text(input::hint_text(language.text("目标电脑的工作目录"))),
                    false,
                )
                .changed()
                {
                    self.folder = PathBuf::from(directory);
                    self.view.project_id = None;
                    self.view.clear_startup_settings();
                }
            } else {
                let path = self.folder.display().to_string();
                let name = self.folder.file_name().map(|name| name.to_string_lossy());
                let project = self
                    .view
                    .project_id
                    .as_deref()
                    .and_then(|id| self.project_by_id(id));
                let title = project
                    .map(|project| project.name.as_str())
                    .or(name.as_deref())
                    .unwrap_or(if path.is_empty() {
                        language.text("选择文件夹")
                    } else {
                        &path
                    });
                let (rect, response) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 60.), egui::Sense::click());
                response.widget_info(|| {
                    WidgetInfo::labeled(
                        WidgetType::Button,
                        response.enabled(),
                        language.text("选择工作目录"),
                    )
                });
                let visuals = ui.style().interact(&response);
                let painter = ui.painter();
                painter.rect(
                    rect,
                    10,
                    visuals.weak_bg_fill,
                    visuals.bg_stroke,
                    StrokeKind::Inside,
                );
                let badge = Rect::from_center_size(
                    egui::pos2(rect.left() + 29., rect.center().y),
                    vec2(32., 32.),
                );
                painter.rect_filled(badge, 8, palette.tint);
                Icon::Folder.paint(painter, badge.center(), palette.accent);
                Icon::Right.paint(painter, rect.right_center() - vec2(17., 0.), palette.muted);
                let x = rect.left() + 53.;
                let width = (rect.width() - 85.).max(1.);
                let show_path = !path.is_empty() && title != path;
                if show_path {
                    paint_line(
                        ui,
                        egui::pos2(x, rect.top() + 31.),
                        &path,
                        11.5,
                        palette.muted,
                        width,
                    );
                }
                let top = rect.top() + if show_path { 10. } else { 18. };
                paint_line(ui, egui::pos2(x, top), title, 14., palette.ink, width);
                if response
                    .on_hover_text(if path.is_empty() {
                        language.text("选择工作目录")
                    } else {
                        path.as_str()
                    })
                    .clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .set_title(language.text("选择 Naro 的工作目录"))
                        .pick_folder()
                {
                    if !project.is_some_and(|project| path.starts_with(&project.root_path)) {
                        self.view.project_id = None;
                    }
                    self.view.clear_startup_settings();
                    self.folder = path;
                }
            }

            ui.add_space(12.);
            ui.label(
                RichText::new(language.text("引擎"))
                    .color(palette.muted)
                    .size(12.5),
            );
            ui.horizontal(|ui| {
                let width = (ui.available_width() - 2. * ui.spacing().item_spacing.x) / 3.;
                for provider in Provider::ALL {
                    let active = self.view.provider == provider;
                    let button = ui.add(
                        Button::new(RichText::new(provider.label()).color(palette.ink))
                            .min_size(vec2(width, 39.))
                            .selected(active),
                    );
                    if button.clicked() && !active {
                        self.view.clear_startup_settings();
                        self.select_target_provider(ctx, provider);
                    }
                }
            });
            ui.add_space(14.);
        });
        self.render_routing_monitor(ui);
    }

    pub(super) fn conversation(&mut self, ui: &mut Ui) {
        let palette = Palette::of(ui);
        let language = Language::in_ui(ui);
        self.render_routing_monitor(ui);
        let cwd = self
            .view
            .session
            .as_ref()
            .map_or(self.folder.as_path(), |session| session.cwd.as_path());
        if let Some(warning) = self
            .view
            .history_request_warning
            .as_ref()
            .or(self.view.transcript.warning.as_ref())
        {
            ui.label(
                RichText::new(language.text(warning))
                    .color(palette.warn)
                    .size(13.),
            );
            if self.view.transcript.messages.is_empty()
                && let Some(session) = &self.view.session
                && let Some(preview) = &session.preview
            {
                render_prompt(ui, preview);
            }
        }
        let shown = self.view.transcript.messages.len().saturating_sub(300);
        if shown > 0 {
            ui.label(
                RichText::new(language.text("显示本会话最近 300 条消息。"))
                    .color(palette.muted)
                    .size(12.),
            );
        }
        let agents = self.view.agents();
        let mut selected_agent = None;
        let mut models = ConversationModels::default();
        let history = &self.view.transcript.messages;
        for (index, entry) in history.iter().enumerate() {
            if self
                .view
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.renders_saved_message(entry))
            {
                continue;
            }
            let change = models.record_history(history, index, self.view.provider);
            if index < shown {
                continue;
            }
            if let Some(change) = change.filter(|_| index > shown) {
                render_model_change(ui, &self.models, change);
            }
            if entry.role == Role::User
                && let Some(routing) = entry.routing.as_ref()
            {
                render_routing_decision(ui, &self.models, routing);
            }
            ui.push_id(("message", index), |ui| match entry.role {
                Role::User => {
                    self.thumbnails.show(
                        ui,
                        &history_images(&entry.attachments, self.remote.as_ref()),
                        Role::User,
                    );
                    render_prompt_files(ui, &entry.local_files);
                    render_prompt(ui, &entry.text);
                }
                Role::Assistant => {
                    let file_links = ReplyFileLinks::new(cwd, self.remote.as_ref(), &entry.work);
                    for step in entry
                        .work
                        .steps
                        .iter()
                        .filter(|step| step.kind == StepKind::Note)
                    {
                        render_progress_note(
                            ui,
                            &mut self.markdown,
                            &mut self.files,
                            &step.id,
                            &step.text,
                            file_links,
                        );
                    }
                    if let Some(agent) = render_reply(
                        ui,
                        &mut self.markdown,
                        &mut self.files,
                        &entry.text,
                        &entry.work,
                        file_links,
                        Some(&agents),
                    ) {
                        selected_agent = Some(agent);
                    }
                    if let Some(client) = &self.remote {
                        self.thumbnails.show(
                            ui,
                            &history_images(&entry.work.remote_previews, Some(client)),
                            Role::Assistant,
                        );
                    }
                }
            });
            ui.add_space(10.);
        }
        if let Some(agent) = selected_agent {
            self.view.agent_inspection = Some(AgentInspection::new(agent));
        }
        self.render_live(ui, &mut models);
        if self.view.unavailable_attention_reply.is_some() {
            ui.label(
                RichText::new(language.text("回复已完成，原会话未保存"))
                    .color(palette.muted)
                    .size(13.),
            );
        }
        if let Some(error) = &self.view.attention_error
            && !self
                .view
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.run.id == error.run_id && snapshot.error.is_some())
        {
            ui.label(RichText::new(language.text(&error.message)).color(palette.danger));
        }
        self.render_outgoing(ui, &models);
        if self.view.run.is_some() && self.view.snapshot.is_none() {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(14.).color(palette.accent));
                ui.label(
                    RichText::new(language.text("正在回复"))
                        .color(palette.muted)
                        .size(13.),
                );
            });
        }
        // Smart Teams / Orchestration dock hidden in this version.
        if self.view.preview_model_change
            && let Some(change) = models.change_to(
                self.view.target_provider,
                self.view
                    .selected_model(self.models.get(&self.view.target_provider)),
            )
        {
            render_model_change(ui, &self.models, change);
        }
    }

    pub(super) fn render_outgoing(&mut self, ui: &mut Ui, models: &ConversationModels) {
        let mut edit = None;
        let mut retry = None;
        for message in &self.view.outgoing {
            // Once the host publishes a queued message, its snapshot supplies the bubble.
            if message.failure.is_none()
                && self
                    .view
                    .snapshot
                    .as_ref()
                    .is_some_and(|snapshot| message.visible_in(snapshot))
            {
                continue;
            }
            if message.failure.is_none()
                && let Some(change) =
                    models.change_to(message.provider, message.options.model.as_deref())
            {
                render_model_change(ui, &self.models, change);
            }
            ui.push_id(("outgoing", message.id), |ui| {
                let images: Vec<_> = message
                    .draft
                    .images
                    .iter()
                    .map(|image| PromptImage {
                        name: image.name(),
                        source: Some(ThumbnailSource::Sent(image.clone())),
                    })
                    .collect();
                self.thumbnails.show(ui, &images, Role::User);
                render_prompt_files(ui, &message.draft.local_files);
                let status = match &message.failure {
                    Some(failure) => PromptDelivery::Notice {
                        label: failure.label(),
                        detail: Some(&failure.detail),
                        failed: true,
                        editable: !self.view.pending(),
                        retryable: !self.view.pending() && !self.view.stopping,
                    },
                    None => PromptDelivery::Sending,
                };
                match render_prompt_with_delivery(ui, &message.draft.text, Some(status)) {
                    PromptDeliveryAction::Edit => edit = Some(message.draft.clone()),
                    PromptDeliveryAction::Retry => retry = Some(message.id),
                    PromptDeliveryAction::None => {}
                }
            });
            ui.add_space(10.);
        }
        if let Some(id) = retry {
            self.retry_outgoing(ui.ctx(), id);
        } else if let Some(mut draft) = edit {
            draft.startup.clone_from(&self.view.startup);
            self.view.show_draft(draft);
            self.restore_composer_focus = true;
        }
    }

    fn render_live(&mut self, ui: &mut Ui, models: &mut ConversationModels) {
        let palette = Palette::of(ui);
        let language = Language::in_ui(ui);
        let Some(snapshot) = &self.view.snapshot else {
            if let Some(elapsed_ms) = self.view.finished_turn_elapsed_ms
                && !self.view.busy()
            {
                ui.label(
                    RichText::new(language.elapsed(elapsed_ms / 1000, false))
                        .color(palette.muted)
                        .size(13.),
                );
            }
            return;
        };
        let remote = self
            .remote
            .as_ref()
            .map(|client| (client, snapshot.run.id.as_str()));
        let cwd = self
            .view
            .session
            .as_ref()
            .map_or(self.folder.as_path(), |session| session.cwd.as_path());
        let replies = snapshot.replies();
        let run = if remote.is_none() {
            self.service.run(&snapshot.run.id).ok()
        } else {
            None
        };
        let follow_ups = snapshot
            .follow_ups
            .iter()
            .filter(|entry| entry.delivery == Delivery::Sent)
            .map(|entry| {
                (
                    Some(entry.id.as_str()),
                    entry.prompt.as_str(),
                    entry.images.as_slice(),
                    entry.local_files.as_slice(),
                    entry.image_start,
                )
            });
        let first = (
            None,
            snapshot.prompt.as_str(),
            snapshot.images.as_slice(),
            snapshot.local_files.as_slice(),
            0,
        );
        let agents = self.view.agents();
        let mut selected_agent = None;
        for (after, prompt, images, files, image_start) in std::iter::once(first).chain(follow_ups)
        {
            let reply = replies.iter().find(|reply| reply.after == after);
            if let Some(reply) = reply
                && !(after.is_none() && initial_delivery_unconfirmed(snapshot))
                && let Some(change) = models.record(
                    reply.provider.unwrap_or(snapshot.run.provider),
                    reply.model.as_deref(),
                )
            {
                render_model_change(ui, &self.models, change);
            }
            if let Some(routing) = reply.and_then(|r| r.routing.as_ref()) {
                render_routing_decision(ui, &self.models, routing);
            }
            ui.push_id((&snapshot.run.id, after), |ui| {
                let delivery_unconfirmed =
                    after.is_none() && initial_delivery_unconfirmed(snapshot);
                if !delivery_unconfirmed
                    || !self.view.outgoing.iter().any(|message| {
                        !message.follow_up
                            && message.failure.is_some()
                            && message.visible_in(snapshot)
                    })
                {
                    self.thumbnails.show(
                        ui,
                        &run_images(run.as_deref(), remote, images, image_start),
                        Role::User,
                    );
                    render_prompt_files(ui, files);
                    render_prompt_with_delivery(
                        ui,
                        prompt,
                        delivery_unconfirmed.then_some(PromptDelivery::Notice {
                            label: "发送未确认",
                            detail: snapshot.error.as_deref(),
                            failed: true,
                            editable: false,
                            retryable: false,
                        }),
                    );
                }
                for reply in &replies {
                    let file_links = ReplyFileLinks::new(cwd, self.remote.as_ref(), reply.work);
                    for step in reply.work.steps.iter().filter(|step| {
                        step.kind == StepKind::Note && step.after.as_deref() == after
                    }) {
                        render_progress_note(
                            ui,
                            &mut self.markdown,
                            &mut self.files,
                            &step.id,
                            &step.text,
                            file_links,
                        );
                    }
                }
                if let Some(reply) = reply {
                    if let Some(agent) = render_reply(
                        ui,
                        &mut self.markdown,
                        &mut self.files,
                        &reply.text,
                        reply.work,
                        ReplyFileLinks::new(cwd, self.remote.as_ref(), reply.work),
                        Some(&agents),
                    ) {
                        selected_agent = Some(agent);
                    }
                    if let Some((client, _)) = remote {
                        self.thumbnails.show(
                            ui,
                            &history_images(&reply.work.remote_previews, Some(client)),
                            Role::Assistant,
                        );
                    }
                }
            });
        }
        if let Some(agent) = selected_agent {
            self.view.agent_inspection = Some(AgentInspection::new(agent));
        }
        for entry in snapshot
            .follow_ups
            .iter()
            .filter(|entry| entry.delivery != Delivery::Sent)
        {
            if entry.delivery == Delivery::Unsent
                && self.view.outgoing.iter().any(|message| {
                    message.failure.is_some() && message.follow_up_id.as_ref() == Some(&entry.id)
                })
            {
                continue;
            }
            ui.push_id((&snapshot.run.id, &entry.id, "delivery"), |ui| {
                self.thumbnails.show(
                    ui,
                    &run_images(run.as_deref(), remote, &entry.images, entry.image_start),
                    Role::User,
                );
                render_prompt_files(ui, &entry.local_files);
                let label = match (entry.delivery, entry.mode) {
                    (Delivery::Unsent, SendMode::Steer) => "引导未确认",
                    (Delivery::Unsent, SendMode::Queue) => "发送失败",
                    (_, SendMode::Queue) => "队列中",
                    (_, SendMode::Steer) => "正在引导",
                };
                render_prompt_with_delivery(
                    ui,
                    &entry.prompt,
                    Some(PromptDelivery::Notice {
                        label,
                        detail: entry.error.as_deref(),
                        failed: entry.delivery == Delivery::Unsent,
                        editable: false,
                        retryable: false,
                    }),
                );
            });
            ui.add_space(10.);
        }
        let running = snapshot.status == Status::Running;
        let activity = match snapshot.status {
            Status::Running if snapshot.activity.is_empty() => Some("正在回复"),
            Status::Running => Some(snapshot.activity.as_str()),
            Status::Stopped => Some("已停止"),
            _ => None,
        };
        if activity.is_some() || snapshot.turn_elapsed_ms.is_some() {
            ui.horizontal_wrapped(|ui| {
                if running {
                    ui.add(egui::Spinner::new().size(14.).color(palette.accent));
                }
                if let Some(activity) = activity {
                    ui.label(
                        RichText::new(language.text(activity))
                            .color(palette.muted)
                            .size(13.),
                    );
                }
                if let Some(elapsed_ms) = snapshot.turn_elapsed_ms {
                    ui.label(
                        RichText::new(language.elapsed(elapsed_ms / 1000, running))
                            .color(palette.muted)
                            .size(13.),
                    );
                }
            });
        }
        if !initial_delivery_unconfirmed(snapshot)
            && let Some(error) = &snapshot.error
        {
            ui.label(RichText::new(language.text(error)).color(palette.warn));
        }
        if let Some(approval) = &snapshot.approval
            && let Some(command) = render_approval(ui, approval, self.run_command_pending)
        {
            self.run_command(ui.ctx(), snapshot.run.id.clone(), command);
        }
    }

    pub(super) fn follow_up_queue(&mut self, ui: &mut Ui) {
        let palette = Palette::of(ui);
        enum Action {
            Withdraw,
            Steer,
        }

        let language = Language::in_ui(ui);
        let Some(snapshot) = &self.view.snapshot else {
            return;
        };
        let entries = snapshot
            .follow_ups
            .iter()
            .filter(|entry| entry.delivery == Delivery::Pending && entry.mode == SendMode::Queue)
            .collect::<Vec<_>>();
        if entries.is_empty() {
            return;
        }
        let run_id = &snapshot.run.id;
        let remote = self.remote.as_ref().map(|client| (client, run_id.as_str()));
        let run = if remote.is_none() {
            self.service.run(run_id).ok()
        } else {
            None
        };
        let running = snapshot.status == Status::Running && !self.view.stopping;
        let active_provider = snapshot.run.provider;
        let can_steer = active_provider.supports_steering();
        let mut action = None;
        surface(palette, palette.soft, Margin::symmetric(11, 7))
            .corner_radius(12)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(language.text("发送队列"))
                        .size(12.)
                        .strong()
                        .color(palette.muted),
                );
                egui::ScrollArea::vertical()
                    .id_salt(("follow-up queue", run_id))
                    .max_height(135.)
                    .show(ui, |ui| {
                        for entry in entries {
                            ui.push_id(&entry.id, |ui| {
                                ui.separator();
                                let entry_provider = entry.provider.unwrap_or(active_provider);
                                let entry_can_steer = can_steer && entry_provider == active_provider;
                                ui.horizontal(|ui| {
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if running {
                                            if ui
                                                .add_enabled(
                                                    !self.view.pending()
                                                        && !self.run_command_pending,
                                                    Button::new(language.text("撤回修改")).small(),
                                                )
                                                .clicked()
                                            {
                                                action =
                                                    Some((entry.id.as_str(), Action::Withdraw));
                                            }
                                            if entry_can_steer
                                                && ui
                                                    .add_enabled(
                                                        !self.run_command_pending,
                                                        Button::new(
                                                            language.text(SendMode::Steer.label()),
                                                        )
                                                        .small(),
                                                    )
                                                    .clicked()
                                            {
                                                action = Some((entry.id.as_str(), Action::Steer));
                                            }
                                        }
                                        ui.vertical(|ui| {
                                            ui.set_width(ui.available_width());
                                            let preview = engine::cut(&entry.prompt, 320)
                                                .split_whitespace()
                                                .collect::<Vec<_>>()
                                                .join(" ");
                                            ui.add(Label::new(preview).truncate())
                                                .on_hover_text(engine::cut(&entry.prompt, 1200));
                                            let mut detail_parts =
                                                vec![entry_provider.label().to_owned()];
                                            if let Some(model) = &entry.model {
                                                detail_parts.push(model.clone());
                                            }
                                            detail_parts.push(language.text("队列中").to_owned());
                                            for name in
                                                entry.local_files.iter().map(LocalAttachment::name)
                                            {
                                                detail_parts.push(name.to_owned());
                                            }
                                            let details = detail_parts.join(" · ");
                                            ui.add(
                                                Label::new(
                                                    RichText::new(&details)
                                                        .size(11.)
                                                        .color(palette.muted),
                                                )
                                                .truncate(),
                                            )
                                            .on_hover_text(details);
                                        });
                                    });
                                });
                                self.thumbnails.show(
                                    ui,
                                    &run_images(
                                        run.as_deref(),
                                        remote,
                                        &entry.images,
                                        entry.image_start,
                                    ),
                                    Role::User,
                                );
                            });
                        }
                    });
            });
        ui.add_space(5.);
        if let Some((message_id, action)) = action {
            let command = match action {
                Action::Steer => RunCommand::Steer(message_id.to_owned()),
                Action::Withdraw => RunCommand::Withdraw(message_id.to_owned()),
            };
            self.run_command(ui.ctx(), run_id.clone(), command);
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum ReplyFileLinks<'a> {
    Local(&'a Path),
    Remote(&'a remote::RemoteClient, &'a BTreeMap<String, String>),
}

impl<'a> ReplyFileLinks<'a> {
    pub(super) fn new(
        cwd: &'a Path,
        client: Option<&'a remote::RemoteClient>,
        work: &'a Work,
    ) -> Self {
        match client {
            Some(client) => Self::Remote(client, &work.remote_file_links),
            None => Self::Local(cwd),
        }
    }
}

pub(super) fn render_progress_note(
    ui: &mut Ui,
    cache: &mut egui_commonmark::CommonMarkCache,
    files: &mut files::FileViewer,
    id: &str,
    text: &str,
    links: ReplyFileLinks<'_>,
) {
    if !text.is_empty() {
        ui.add_space(8.);
        ui.push_id(("progress", id), |ui| {
            render_document(ui, cache, files, text, links)
        });
    }
}

pub(super) fn render_document(
    ui: &mut Ui,
    cache: &mut egui_commonmark::CommonMarkCache,
    files: &mut files::FileViewer,
    text: &str,
    links: ReplyFileLinks<'_>,
) {
    match links {
        ReplyFileLinks::Local(cwd) => {
            if let Some(path) = markdown::render(ui, cache, text, cwd) {
                files.open(ui.ctx(), path, cwd);
            }
        }
        ReplyFileLinks::Remote(client, links) => {
            if let Some(key) = markdown::render_remote(ui, cache, text, links) {
                files.open_remote(ui.ctx(), client, key);
            }
        }
    }
}

pub(super) fn local_file_chip(
    ui: &mut Ui,
    file: &LocalAttachment,
    removable: bool,
) -> egui::Response {
    let palette = Palette::of(ui);
    let icon = if file.directory {
        Icon::Folder
    } else {
        Icon::Document
    };
    let mut atoms = Atoms::new((icon.atom(), RichText::new(file.name()).size(12.)));
    if removable {
        atoms.push_right(Icon::Close.atom());
    }
    let button = Button::new(atoms).truncate();
    let button = if removable {
        button.small().min_size(vec2(0., 25.)).corner_radius(7.)
    } else {
        button
            .min_size(vec2(0., 30.))
            .corner_radius(9.)
            .fill(palette.canvas)
            .stroke(Stroke::new(1., palette.line))
            .sense(egui::Sense::hover())
    };
    let button = button.atom_ui(ui);
    icon.paint_in(ui, &button, palette.muted);
    if removable {
        Icon::Close.paint_in(ui, &button, palette.muted);
        let language = Language::in_ui(ui);
        button.response.widget_info(|| {
            WidgetInfo::labeled(
                WidgetType::Button,
                button.response.enabled(),
                format!("{} · {}", file.name(), language.text("点击移除")),
            )
        });
    }
    button.response.on_hover_text(&file.path)
}

pub(super) fn history_images<'a>(
    attachments: &'a [UserAttachment],
    remote: Option<&'a remote::RemoteClient>,
) -> Vec<PromptImage<'a>> {
    attachments
        .iter()
        .map(|attachment| PromptImage {
            name: &attachment.name,
            source: attachment
                .image
                .as_ref()
                .and_then(|image| ThumbnailSource::history(image, remote)),
        })
        .collect()
}

pub(super) fn run_images<'a>(
    run: Option<&Run>,
    remote: Option<(&'a remote::RemoteClient, &'a str)>,
    names: &'a [String],
    start: usize,
) -> Vec<PromptImage<'a>> {
    names
        .iter()
        .enumerate()
        .map(|(index, name)| PromptImage {
            name,
            source: start.checked_add(index).and_then(|index| {
                if let Some((client, id)) = remote {
                    Some(ThumbnailSource::Remote(client, RemoteImage::Run(id, index)))
                } else {
                    run.and_then(|run| run.image(index))
                        .map(ThumbnailSource::Sent)
                }
            }),
        })
        .collect()
}

pub(super) fn render_prompt_files(ui: &mut Ui, files: &[LocalAttachment]) {
    if !files.is_empty() {
        ui.with_layout(
            Layout::right_to_left(Align::Min).with_main_wrap(true),
            |ui| {
                ui.spacing_mut().item_spacing = vec2(6., 5.);
                for file in files.iter().rev() {
                    local_file_chip(ui, file, false);
                }
            },
        );
    }
}

#[derive(Default)]
pub(super) struct ConversationModels(Option<(Provider, Option<String>)>);

#[derive(Debug, PartialEq)]
struct ModelChange {
    from: (Provider, String),
    to: (Provider, String),
}

impl ConversationModels {
    fn record_history(
        &mut self,
        history: &[engine::Message],
        index: usize,
        provider: Provider,
    ) -> Option<ModelChange> {
        let entry = &history[index];
        if entry.role == Role::Assistant && index > 0 && history[index - 1].role == Role::User {
            return None;
        }
        let reply = history
            .get(index + 1)
            .filter(|reply| entry.role == Role::User && reply.role == Role::Assistant);
        let provider = reply
            .and_then(|reply| reply.provider)
            .or(entry.provider)
            .unwrap_or(provider);
        let model = reply
            .and_then(|reply| concrete_model(reply.model.as_deref()))
            .or(entry.model.as_deref());
        self.record(provider, model)
    }

    fn record(&mut self, provider: Provider, model: Option<&str>) -> Option<ModelChange> {
        let model = concrete_model(model);
        let change = self.change_to(provider, model);
        if model.is_some() || self.0.as_ref().is_none_or(|(last, _)| *last != provider) {
            self.0 = Some((provider, model.map(str::to_owned)));
        }
        change
    }

    fn change_to(&self, provider: Provider, model: Option<&str>) -> Option<ModelChange> {
        let (previous_provider, previous_model) = self.0.as_ref()?;
        let from = previous_model.as_deref()?;
        let to = concrete_model(model)?;
        (from != to).then(|| ModelChange {
            from: (*previous_provider, from.to_owned()),
            to: (provider, to.to_owned()),
        })
    }
}

#[cfg(test)]
mod model_change_tests {
    use super::*;

    #[test]
    fn notices_only_show_model_names_within_and_across_engines() {
        for provider in Provider::ALL {
            let mut models = ConversationModels::default();
            assert!(
                models
                    .record(Provider::Codex, Some(" model-one "))
                    .is_none()
            );
            assert_eq!(
                models.record(provider, Some("model-two")),
                Some(ModelChange {
                    from: (Provider::Codex, "model-one".into()),
                    to: (provider, "model-two".into()),
                })
            );
        }
    }

    #[test]
    fn model_change_uses_its_provider_catalog_and_preserves_unknown_ids() {
        let catalog = ModelCatalog {
            models: vec![
                serde_json::from_value(serde_json::json!({
                    "id": "shared", "label": "Codex display name"
                }))
                .unwrap(),
            ],
            ..Default::default()
        };
        let catalogs = HashMap::from([(Provider::Codex, catalog)]);
        assert_eq!(
            model_change_name(&catalogs, &(Provider::Codex, "shared".into())),
            "Codex display name"
        );
        assert_eq!(
            model_change_name(&catalogs, &(Provider::Claude, "shared".into())),
            "shared"
        );
        assert_eq!(
            model_change_name(&catalogs, &(Provider::Codex, "archived".into())),
            "archived"
        );
    }

    #[test]
    fn same_model_or_unknown_model_does_not_show_an_engine_notice() {
        let mut models = ConversationModels::default();
        assert!(models.record(Provider::Codex, Some("model-one")).is_none());
        assert!(models.record(Provider::Claude, Some("model-one")).is_none());
        assert!(
            models
                .record(Provider::Antigravity, Some("default"))
                .is_none()
        );
        assert!(
            models
                .record(Provider::Antigravity, Some("model-two"))
                .is_none()
        );
    }

    #[test]
    fn preview_does_not_replace_the_recorded_model() {
        let mut models = ConversationModels::default();
        models.record(Provider::Codex, Some("model-one"));
        assert!(
            models
                .change_to(Provider::Codex, Some("model-two"))
                .is_some()
        );
        assert!(
            models
                .change_to(Provider::Codex, Some("model-one"))
                .is_none()
        );
    }
}

fn concrete_model(model: Option<&str>) -> Option<&str> {
    model
        .map(str::trim)
        .filter(|model| !model.is_empty() && !model.eq_ignore_ascii_case("default"))
}

fn model_change_name<'a>(
    catalogs: &'a HashMap<Provider, ModelCatalog>,
    (provider, id): &'a (Provider, String),
) -> &'a str {
    catalogs
        .get(provider)
        .and_then(|catalog| catalog.models.iter().find(|model| model.id == *id))
        .map(|model| model.label.trim())
        .filter(|label| !label.is_empty())
        .unwrap_or(id)
}

fn render_routing_decision(
    ui: &mut Ui,
    catalogs: &HashMap<Provider, ModelCatalog>,
    routing: &crate::routing::TurnRoutingDecision,
) {
    if !routing.enabled {
        return;
    }
    let palette = Palette::of(ui);
    let model_name = routing
        .selected_model
        .as_deref()
        .map(|id| {
            catalogs
                .get(&routing.selected_provider)
                .and_then(|catalog| catalog.models.iter().find(|model| model.id == id))
                .map(|model| model.label.trim())
                .filter(|label| !label.is_empty())
                .unwrap_or(id)
        })
        .unwrap_or("");
    let target = if model_name.is_empty() {
        routing.selected_provider.label().to_owned()
    } else {
        format!("{} · {model_name}", routing.selected_provider.label())
    };
        let group_prefix = routing
            .group_name
            .as_deref()
            .filter(|name| !name.is_empty())
            .map(|name| format!("[{name}] "))
            .unwrap_or_default();
        let (text, is_fallback) = match routing.outcome {
            crate::routing::RoutingOutcome::Matched => (
                format!(
                    "{group_prefix}路由命中：{} → {target}",
                    routing.rule_label.as_deref().unwrap_or("")
                ),
                false,
            ),
            crate::routing::RoutingOutcome::DirectEvent => (
                format!(
                    "{group_prefix}事件命中：{} → {target}",
                    routing.rule_label.as_deref().unwrap_or("压缩上下文")
                ),
                false,
            ),
            crate::routing::RoutingOutcome::NoMatch => {
                (format!("{group_prefix}路由回退（未匹配规则）→ {target}"), true)
            }
            crate::routing::RoutingOutcome::ClassifierTimeout => {
                (format!("{group_prefix}路由回退（分类超时）→ {target}"), true)
            }
            crate::routing::RoutingOutcome::ClassifierError => {
                (format!("{group_prefix}路由回退（分类失败）→ {target}"), true)
            }
            crate::routing::RoutingOutcome::TargetUnavailable => {
                (format!("{group_prefix}路由回退（目标不可用）→ {target}"), true)
            }
            crate::routing::RoutingOutcome::NoCandidateRules => {
                (format!("{group_prefix}路由回退（未配置规则）→ {target}"), true)
            }
            crate::routing::RoutingOutcome::ClassifierNotConfigured => (
                format!("{group_prefix}路由回退（未配置判断模型）→ {target}"),
                true,
            ),
            crate::routing::RoutingOutcome::GroupNotFound => (
                format!("{group_prefix}路由回退（路由组不存在）→ {target}"),
                true,
            ),
        };
    ui.vertical_centered(|ui| {
        let color = if is_fallback { palette.muted } else { palette.accent };
        let response = ui.label(RichText::new(text).color(color).size(11.5));
        if let Some(reason) = routing.fallback_reason.as_deref() {
            response.on_hover_text(reason);
        }
    });
    ui.add_space(4.);
}

fn render_model_change(
    ui: &mut Ui,
    catalogs: &HashMap<Provider, ModelCatalog>,
    change: ModelChange,
) {
    let palette = Palette::of(ui);
    let from = model_change_name(catalogs, &change.from);
    let to = model_change_name(catalogs, &change.to);
    let label =
        Language::in_ui(ui).format("模型已从 {from} 切换为 {to}", &[("from", from), ("to", to)]);
    ui.add_space(5.);
    let width = ui.available_width();
    let side = (width * 0.08).min(64.);
    ui.with_layout(Layout::top_down(Align::Center), |ui| {
        let text = ui
            .allocate_ui_with_layout(
                vec2((width - side * 2. - 16.).max(1.), 0.),
                Layout::top_down(Align::Center),
                |ui| ui.add(Label::new(RichText::new(label).size(12.).color(palette.muted)).wrap()),
            )
            .inner;
        let y = text.rect.center().y;
        for (left, right) in [
            (text.rect.left() - side - 8., text.rect.left() - 8.),
            (text.rect.right() + 8., text.rect.right() + side + 8.),
        ] {
            ui.painter()
                .hline(left..=right, y, Stroke::new(1., palette.line));
        }
    });
    ui.add_space(5.);
}

pub(super) fn render_prompt(ui: &mut Ui, text: &str) {
    render_prompt_with_delivery(ui, text, None);
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PromptDeliveryAction {
    None,
    Edit,
    Retry,
}

pub(super) enum PromptDelivery<'a> {
    Sending,
    Notice {
        label: &'static str,
        detail: Option<&'a str>,
        failed: bool,
        editable: bool,
        retryable: bool,
    },
}

pub(super) fn render_prompt_with_delivery(
    ui: &mut Ui,
    text: &str,
    status: Option<PromptDelivery<'_>>,
) -> PromptDeliveryAction {
    let palette = Palette::of(ui);
    let language = Language::in_ui(ui);
    let display = text.trim_end();
    if display.is_empty() && status.is_none() {
        return PromptDeliveryAction::None;
    }
    let padding = Margin::symmetric(15, 10);
    let max_width = (ui.available_width() * 0.82 - padding.sum().x).clamp(1., 580.);
    let body_font = TextStyle::Body.resolve(ui.style());
    let sending = matches!(status, Some(PromptDelivery::Sending));
    let editable = matches!(status, Some(PromptDelivery::Notice { editable: true, .. }));
    let retryable = matches!(
        status,
        Some(PromptDelivery::Notice {
            retryable: true,
            ..
        })
    );
    let notice = match status {
        Some(PromptDelivery::Notice {
            label,
            detail,
            failed,
            ..
        }) => {
            let label = language.text(label);
            let text = detail.filter(|detail| !detail.is_empty()).map_or_else(
                || label.to_owned(),
                |detail| format!("{label} · {}", language.text(detail)),
            );
            Some((text, if failed { palette.warn } else { palette.muted }))
        }
        _ => None,
    };
    let status_font = FontId::proportional(12.);
    if !display.is_empty() || notice.is_some() {
        let width = ui.fonts_mut(|fonts| {
            let text_width = fonts
                .layout(display.to_owned(), body_font, palette.ink, max_width)
                .size()
                .x;
            let status_width = notice.as_ref().map_or(0., |(text, color)| {
                fonts
                    .layout(text.clone(), status_font.clone(), *color, max_width)
                    .size()
                    .x
            });
            (text_width.max(status_width).ceil() + 1.).min(max_width)
        });
        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            ui.allocate_ui_with_layout(
                vec2(width + padding.sum().x, 0.),
                Layout::top_down(Align::Min),
                |ui| {
                    egui::Frame::new()
                        .fill(palette.soft)
                        .inner_margin(padding)
                        .corner_radius(13)
                        .show(ui, |ui| {
                            ui.set_width(width);
                            if !display.is_empty() {
                                ui.add(Label::new(display).wrap().selectable(true));
                            }
                            if let Some((text, color)) = notice {
                                ui.add(
                                    Label::new(RichText::new(text).font(status_font).color(color))
                                        .wrap(),
                                );
                            }
                        });
                },
            );
        });
    }
    if display.is_empty() && !sending && !editable && !retryable {
        return PromptDeliveryAction::None;
    }
    ui.add_space(3.);
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), 0.),
        Layout::right_to_left(Align::Center),
        |ui| {
            let mut action = PromptDeliveryAction::None;
            if !display.is_empty() {
                copy_message(ui, text);
            }
            if sending {
                ui.label(
                    RichText::new(language.text("发送中"))
                        .size(12.)
                        .color(palette.muted),
                );
            }
            if editable
                && ui
                    .add(Button::new(language.text("编辑消息")).small())
                    .clicked()
            {
                action = PromptDeliveryAction::Edit;
            }
            if retryable
                && ui
                    .add(Button::new(language.text("重试")).small())
                    .clicked()
            {
                action = PromptDeliveryAction::Retry;
            }
            action
        },
    )
    .inner
}


pub(super) fn render_reply(
    ui: &mut Ui,
    cache: &mut egui_commonmark::CommonMarkCache,
    files: &mut files::FileViewer,
    text: &str,
    work: &Work,
    links: ReplyFileLinks<'_>,
    agent_catalog: Option<&[Agent]>,
) -> Option<Agent> {
    let language = Language::in_ui(ui);
    if !work.plan.is_empty() {
        ui.strong(language.text("当前计划"));
        for step in &work.plan {
            let status = match step.status.as_str() {
                "pending" => "待办",
                "inProgress" => "进行中",
                "completed" => "已完成",
                other => other,
            };
            ui.label(format!("{} · {}", language.text(status), step.step));
        }
    }
    let mut selected = None;
    let mut parts = work.reply_parts(text).into_iter().peekable();
    while let Some(part) = parts.next() {
        match part {
            ReplyPart::Text { offset, text } if !text.trim().is_empty() => {
                ui.add_space(8.);
                ui.push_id(("reply text", offset), |ui| {
                    render_document(ui, cache, files, text, links);
                });
            }
            ReplyPart::Steps(steps) => {
                ui.push_id(("reply steps", &steps[0].id), |ui| {
                    render_work_steps(ui, cache, files, steps, links)
                });
            }
            ReplyPart::AgentActivity(activity) => {
                if let Some(catalog) = agent_catalog {
                    let mut grouped = vec![activity];
                    while let Some(ReplyPart::AgentActivity(next)) = parts.next_if(|part| {
                        matches!(part, ReplyPart::AgentActivity(next)
                            if next.action == activity.action
                                && next.text_offset == activity.text_offset
                                && next.step_index == activity.step_index)
                    }) {
                        grouped.push(next);
                    }
                    if let Some(agent) =
                        agents::render_agent_activity(ui, &grouped, &work.agents, catalog)
                    {
                        selected = Some(agent);
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(catalog) = agent_catalog
        && work.agent_activity.is_empty()
        && let Some(agent) = agents::render_agent_activity(ui, &[], &work.agents, catalog)
    {
        selected = Some(agent);
    }
    if !work.changes.is_empty() {
        render_changes(ui, &work.changes);
    }
    if !text.trim().is_empty() {
        copy_message(ui, text);
    }
    selected
}

pub(super) fn copy_message(ui: &mut Ui, text: &str) {
    let palette = Palette::of(ui);
    let language = Language::in_ui(ui);
    let copy_id = ui.id().with("copy message feedback");
    let copied = copy_feedback_active(ui, copy_id);
    let copied_t = ui
        .ctx()
        .animate_bool_with_time(copy_id.with("anim"), copied, 0.14);
    let color = lerp_color(palette.muted, palette.accent, copied_t);
    let icon = if copied { Icon::Check } else { Icon::Copy };
    let label = if copied {
        language.text("已复制")
    } else {
        language.text("复制")
    };
    if icon.button(ui, label, color).clicked() {
        copy_with_feedback(ui, copy_id, text);
    }
}


pub(super) fn render_work_steps(
    ui: &mut Ui,
    cache: &mut egui_commonmark::CommonMarkCache,
    files: &mut files::FileViewer,
    steps: &[Step],
    links: ReplyFileLinks<'_>,
) {
    let palette = Palette::of(ui);
    let language = Language::in_ui(ui);
    let steps = steps.iter().filter(|step| match step.kind {
        StepKind::Note => false,
        StepKind::Reasoning | StepKind::Thinking => !step.text.trim().is_empty(),
        _ => !step.text.is_empty() || step.status == StepStatus::Running,
    });
    let count = steps.clone().count();
    if count == 0 {
        return;
    }
    let only_commands = steps.clone().all(|step| step.kind == StepKind::Command);
    let running = steps
        .clone()
        .rfind(|step| step.status == StepStatus::Running);
    let summary = match running.map(|step| step.kind) {
        Some(StepKind::Command) => language.text("正在运行命令"),
        Some(StepKind::Tool) => language.text("正在使用工具"),
        Some(StepKind::Reasoning | StepKind::Thinking) => language.text("正在思考"),
        _ if only_commands => language.text("运行了命令"),
        _ if steps.clone().all(|step| step.kind.is_thinking()) => language.text("思考"),
        _ => language.text("工作过程"),
    };
    ui.add_space(4.);
    disclosure(
        ui,
        "work summary",
        |ui, openness| {
            let triangle = egui::Id::new("work disclosure triangle");
            let mut atoms = Atoms::new((
                Atom::custom(triangle, vec2(8., 8.)),
                RichText::new(summary).size(13.).color(palette.muted),
            ));
            if count > 1 {
                atoms.push_right(
                    RichText::new(language.format("{count} 项", &[("count", &count.to_string())]))
                        .size(12.)
                        .color(palette.muted),
                );
            }
            ui.spacing_mut().item_spacing.y = 4.;
            ui.spacing_mut().icon_spacing = 6.;
            let button = Button::new(atoms)
                .truncate()
                .frame(false)
                .min_size(vec2(0., 30.))
                .atom_ui(ui);
            if let Some((_, rect)) = button.custom_rects().find(|(id, _)| *id == triangle) {
                let rotation = egui::emath::Rot2::from_angle(openness * std::f32::consts::FRAC_PI_2);
                let points = [vec2(-2.5, -3.5), vec2(2.5, 0.), vec2(-2.5, 3.5)]
                    .into_iter()
                    .map(|point| rect.center() + rotation * point)
                    .collect();
                ui.painter().add(egui::Shape::convex_polygon(
                    points,
                    palette.muted,
                    Stroke::NONE,
                ));
            }
            let response = button.response;
            if response.has_focus() && !response.hovered() {
                ui.painter().rect_stroke(
                    response.rect.expand(2.),
                    5,
                    Stroke::new(1., palette.accent),
                    StrokeKind::Inside,
                );
            }
            response.on_hover_cursor(egui::CursorIcon::PointingHand)
        },
        |ui| {
            let details = egui::Frame::new()
                .inner_margin(Margin {
                    left: 12,
                    ..Margin::ZERO
                })
                .show(ui, |ui| render_work_step_details(ui, cache, files, steps, links));
            let rect = details.response.rect;
            ui.painter().vline(
                rect.left() + 1.,
                rect.y_range(),
                Stroke::new(2., palette.line),
            );
        },
    );
}

fn render_work_step_details<'a>(
    ui: &mut Ui,
    cache: &mut egui_commonmark::CommonMarkCache,
    files: &mut files::FileViewer,
    steps: impl Iterator<Item = &'a Step>,
    links: ReplyFileLinks<'_>,
) {
    let palette = Palette::of(ui);
    let language = Language::in_ui(ui);
    ui.set_width(ui.available_width());
    egui::ScrollArea::vertical()
        .id_salt("work steps")
        .max_height(200.)
        .min_scrolled_height(200.)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            for (index, step) in steps.enumerate() {
                if index > 0 {
                    turn_divider(ui);
                }
                let label = match step.kind {
                    StepKind::Note => language.text("进度更新"),
                    StepKind::Reasoning | StepKind::Thinking => language.text("思考"),
                    StepKind::Command => language.text("命令"),
                    StepKind::Tool => language.text("工具"),
                };
                let (status, color) = match step.status {
                    StepStatus::Running => (language.text("进行中"), palette.accent),
                    StepStatus::Complete => (language.text("已完成"), palette.muted),
                    StepStatus::Failed => (language.text("未成功"), palette.danger),
                    StepStatus::Interrupted => (language.text("已中断"), palette.warn),
                };
                ui.horizontal(|ui| {
                    ui.label(RichText::new(label).size(13.).strong().color(palette.muted));
                    ui.label(RichText::new(status).size(12.).color(color));
                });
                if step.text.is_empty() {
                    continue;
                }
                if step.kind.is_thinking() {
                    ui.push_id(&step.id, |ui| {
                        ui.style_mut().override_font_id = Some(egui::FontId::proportional(13.));
                        render_document(ui, cache, files, &step.text, links);
                    });
                } else {
                    let mut text = RichText::new(&step.text).size(13.);
                    if step.kind == StepKind::Command {
                        text = text.monospace();
                    }
                    ui.add(Label::new(text).wrap().selectable(true));
                }
            }
        });
}


pub(super) fn disclosure(
    ui: &mut Ui,
    id: impl std::hash::Hash,
    header: impl FnOnce(&mut Ui, f32) -> egui::Response,
    body: impl FnOnce(&mut Ui),
) {
    ui.push_id(id, |ui| {
        let id = ui.id();
        let mut state =
            egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
        let openness = state.openness(ui.ctx());
        if header(ui, openness).clicked() {
            state.toggle(ui);
        }
        state.show_body_unindented(ui, body);
    });
}

pub(super) fn disclosure_button(
    ui: &mut Ui,
    mut atoms: Atoms<'_>,
    width: f32,
    openness: f32,
    framed: bool,
) -> AtomLayoutResponse {
    let palette = Palette::of(ui);
    atoms.push_right(Icon::Right.atom());
    let button = ui
        .scope(|ui| {
            ui.spacing_mut().icon_spacing = 7.;
            Button::new(atoms)
                .truncate()
                .frame_when_inactive(framed)
                .min_size(vec2(width, 34.))
                .atom_ui(ui)
        })
        .inner;
    Icon::paint_chevron_in(
        ui,
        &button,
        openness,
        lerp_color(palette.muted, palette.accent, openness),
    );
    if button.response.has_focus() && !button.response.hovered() {
        ui.painter().rect_stroke(
            button.response.rect,
            8,
            Stroke::new(1., palette.accent),
            StrokeKind::Inside,
        );
    }
    if button.response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    button
}

pub(super) fn turn_divider(ui: &mut Ui) {
    let palette = Palette::of(ui);
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), 1.));
    ui.painter().hline(
        rect.x_range(),
        rect.center().y,
        Stroke::new(1., palette.line),
    );
}

pub(super) fn change_counts(palette: Palette, added: usize, removed: usize) -> [RichText; 2] {
    [
        RichText::new(format!("+{added}"))
            .monospace()
            .size(12.)
            .color(palette.added),
        RichText::new(format!("−{removed}"))
            .monospace()
            .size(12.)
            .color(palette.danger),
    ]
}

pub(super) fn render_changes(ui: &mut Ui, files: &[FileChange]) {
    let palette = Palette::of(ui);
    let language = Language::in_ui(ui);
    ui.add_space(9.);
    surface(palette, palette.paper, Margin::ZERO).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.;
        let added: usize = files.iter().map(|file| file.added).sum();
        let removed: usize = files.iter().map(|file| file.removed).sum();
        let [added, removed] = change_counts(palette, added, removed);
        let title = RichText::new(language.format(
            "已更改 {count} 个文件",
            &[("count", &files.len().to_string())],
        ))
        .strong();
        let summary = AtomLayout::new((Icon::Document.atom(), title, Atom::grow(), added, removed))
            .gap(7.)
            .frame(
                egui::Frame::new()
                    .fill(palette.soft)
                    .inner_margin(Margin::symmetric(12, 8))
                    .corner_radius(egui::CornerRadius {
                        nw: 11,
                        ne: 11,
                        ..Default::default()
                    }),
            )
            .min_size(vec2(ui.available_width(), 39.))
            .show(ui);
        Icon::Document.paint_in(ui, &summary, palette.accent);

        egui::Frame::new()
            .inner_margin(Margin::symmetric(2, 3))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let (visible, more) = files.split_at(files.len().min(3));
                for (index, file) in visible.iter().enumerate() {
                    if index > 0 {
                        turn_divider(ui);
                    }
                    render_file_change(ui, file);
                }
                if !more.is_empty() {
                    turn_divider(ui);
                    disclosure(
                        ui,
                        "more files",
                        |ui, openness| {
                            let label = if openness > 0.5 {
                                language.text("收起其余文件").to_owned()
                            } else {
                                language.format(
                                    "另外 {count} 个文件",
                                    &[("count", &more.len().to_string())],
                                )
                            };
                            let atoms = Atoms::new((
                                RichText::new(label).size(12.5).color(palette.muted),
                                Atom::grow(),
                            ));
                            disclosure_button(ui, atoms, ui.available_width(), openness, false)
                                .response
                        },
                        |ui| {
                            for file in more {
                                turn_divider(ui);
                                render_file_change(ui, file);
                            }
                        },
                    );
                }
            });
    });
}

pub(super) fn render_file_change(ui: &mut Ui, file: &FileChange) {
    let palette = Palette::of(ui);
    let language = Language::in_ui(ui);
    let path = RichText::new(&file.path).monospace().size(13.);
    let [added, removed] = change_counts(palette, file.added, file.removed);
    let atoms = Atoms::new((Icon::Document.atom(), path, Atom::grow(), added, removed));
    if file.diff.is_empty() {
        let row = AtomLayout::new(atoms)
            .gap(7.)
            .frame(egui::Frame::new().inner_margin(Margin {
                right: 33,
                ..Margin::symmetric(10, 4)
            }))
            .wrap_mode(egui::TextWrapMode::Truncate)
            .min_size(vec2(ui.available_width(), 34.))
            .show(ui);
        Icon::Document.paint_in(ui, &row, palette.muted);
        row.response.on_hover_text(&file.path);
        return;
    }
    disclosure(
        ui,
        ("file change", &file.path),
        |ui, openness| {
            let button = disclosure_button(ui, atoms, ui.available_width(), openness, false);
            Icon::Document.paint_in(
                ui,
                &button,
                lerp_color(palette.muted, palette.accent, openness),
            );
            button.response.on_hover_text(&file.path)
        },
        |ui| {
            egui::Frame::new()
                .outer_margin(Margin {
                    left: 10,
                    right: 10,
                    top: 1,
                    bottom: 7,
                })
                .fill(palette.canvas)
                .stroke(Stroke::new(1., palette.line))
                .corner_radius(7)
                .inner_margin(Margin::symmetric(10, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    egui::ScrollArea::vertical()
                        .id_salt(("diff", &file.path))
                        .max_height(220.)
                        .min_scrolled_height(220.)
                        .show(ui, |ui| {
                            let diff = super::syntax::highlight_diff_job(
                                ui.ctx(),
                                &file.diff,
                                &file.path,
                                12.5,
                                18.5,
                                ui.visuals().dark_mode,
                            );
                            ui.add(Label::new(diff).wrap().selectable(true));
                            if file.truncated {
                                ui.label(
                                    RichText::new(language.text("仅显示部分差异"))
                                        .size(12.)
                                        .color(palette.muted),
                                );
                            }
                        });
                });
        },
    );
}

#[derive(Clone)]
struct RoutingReportRow {
    turn_index: usize,
    task: String,
    decision: crate::routing::TurnRoutingDecision,
    running: bool,
    failed: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RoutingFlowPhase {
    Idle,
    Classifying,
    Running,
    ToolContinuing,
    Completed,
}

impl Desktop {
    pub(super) fn render_routing_monitor(&mut self, ui: &mut Ui) {
        let active_group = self.effective_routing_group().cloned();
        let report_rows = self.collect_routing_report_rows();
        if active_group.is_none() && report_rows.is_empty() {
            return;
        }
        let palette = Palette::of(ui);
        let is_classifying = self.is_routing_active()
            && (self.view.submission.is_some()
                || self
                    .view
                    .snapshot
                    .as_ref()
                    .is_some_and(|s| s.status == Status::Running && s.activity == "正在判断任务路由"));
        let active_running_turn = report_rows.iter().rev().find(|row| row.running);
        let latest_turn = report_rows.last();
        let has_active_tools = self.view.snapshot.as_ref().is_some_and(|s| {
            s.status == Status::Running
                && (!s.work.steps.is_empty()
                    || s.follow_ups.iter().any(|f| !f.work.steps.is_empty()))
        });
        let phase = if is_classifying {
            RoutingFlowPhase::Classifying
        } else if active_running_turn.is_some() {
            if has_active_tools {
                RoutingFlowPhase::ToolContinuing
            } else {
                RoutingFlowPhase::Running
            }
        } else if latest_turn.is_some() {
            RoutingFlowPhase::Completed
        } else {
            RoutingFlowPhase::Idle
        };

        let group_name = active_group
            .as_ref()
            .map(|g| g.name.clone())
            .or_else(|| {
                latest_turn
                    .and_then(|t| t.decision.group_name.clone())
            })
            .unwrap_or_else(|| "路由组".into());
        let scope_tag = match self.view.routing_mode {
            crate::routing::SessionRoutingMode::Group => "本会话专属",
            crate::routing::SessionRoutingMode::Inherit => {
                if self.routing_config.active_group().is_some() {
                    "全局启用"
                } else {
                    "历史记录"
                }
            }
            crate::routing::SessionRoutingMode::Off => "当前已关闭",
        };
        let active_task_text = if is_classifying {
            self.view
                .outgoing
                .last()
                .map(|o| o.draft.text.clone())
                .or_else(|| {
                    self.view.snapshot.as_ref().map(|s| {
                        s.follow_ups
                            .last()
                            .map(|f| f.prompt.clone())
                            .unwrap_or_else(|| s.prompt.clone())
                    })
                })
                .unwrap_or_default()
        } else if let Some(row) = active_running_turn.or(latest_turn) {
            row.task.clone()
        } else {
            String::new()
        };

        let header_status = match phase {
            RoutingFlowPhase::Classifying => "分类中…".to_owned(),
            RoutingFlowPhase::Running | RoutingFlowPhase::ToolContinuing => {
                let row = active_running_turn.unwrap();
                let target = format_routing_target(&self.models, &row.decision);
                let rule_desc = routing_rule_short_label(&row.decision);
                if phase == RoutingFlowPhase::ToolContinuing {
                    format!("工具续跑 · 同轮 · {rule_desc} → {target}")
                } else {
                    format!("执行中 · {rule_desc} → {target}")
                }
            }
            RoutingFlowPhase::Completed => {
                let total = report_rows.len();
                let matched = report_rows
                    .iter()
                    .filter(|r| {
                        matches!(
                            r.decision.outcome,
                            crate::routing::RoutingOutcome::Matched
                                | crate::routing::RoutingOutcome::DirectEvent
                        )
                    })
                    .count();
                let fallbacks = total.saturating_sub(matched);
                if fallbacks > 0 {
                    format!("已完成 · 共 {total} 轮（命中 {matched} / 回退 {fallbacks}）")
                } else {
                    format!("已完成 · 共 {total} 轮（命中 {matched}）")
                }
            }
            RoutingFlowPhase::Idle => {
                let rule_count = active_group
                    .as_ref()
                    .map(|g| g.rules.iter().filter(|r| r.enabled).count())
                    .unwrap_or(0);
                format!("待机 · {rule_count} 条启用规则")
            }
        };

        if matches!(
            phase,
            RoutingFlowPhase::Classifying
                | RoutingFlowPhase::Running
                | RoutingFlowPhase::ToolContinuing
        ) {
            ui.ctx().request_repaint_after(Duration::from_millis(45));
        }

        egui::Frame::new()
            .fill(palette.paper)
            .stroke(Stroke::new(1., palette.line))
            .corner_radius(12)
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let dot_color = match phase {
                        RoutingFlowPhase::Classifying
                        | RoutingFlowPhase::Running
                        | RoutingFlowPhase::ToolContinuing => palette.accent,
                        RoutingFlowPhase::Completed => palette.online,
                        RoutingFlowPhase::Idle => palette.muted,
                    };
                    let (dot_rect, _) =
                        ui.allocate_exact_size(vec2(10., 10.), egui::Sense::hover());
                    ui.painter().circle_filled(dot_rect.center(), 4., dot_color);
                    ui.label(
                        RichText::new(format!("路由组：{group_name}"))
                            .size(12.5)
                            .strong()
                            .color(palette.ink),
                    );
                    egui::Frame::new()
                        .fill(palette.soft)
                        .corner_radius(10)
                        .inner_margin(Margin::symmetric(7, 1))
                        .show(ui, |ui| {
                            ui.label(RichText::new(scope_tag).size(10.5).color(palette.muted));
                        });
                    ui.label(
                        RichText::new(&header_status)
                            .size(12.)
                            .color(palette.muted),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let toggle_label = if self.view.routing_panel_open {
                            "收起 ▴"
                        } else {
                            "展开路由视图 ▾"
                        };
                        if ui
                            .add(
                                Button::new(RichText::new(toggle_label).size(11.5).color(palette.muted))
                                    .frame(false),
                            )
                            .clicked()
                        {
                            self.view.routing_panel_open = !self.view.routing_panel_open;
                        }
                    });
                });

                if !self.view.routing_panel_open {
                    return;
                }

                ui.add_space(10.);
                self.render_magpie_flow_diagram(
                    ui,
                    active_group.as_ref(),
                    &group_name,
                    phase,
                    &active_task_text,
                    active_running_turn.or(latest_turn),
                    &report_rows,
                );

                // Live caption (like Magpie .rt-cap)
                let caption = build_routing_caption(
                    &self.models,
                    active_group.as_ref(),
                    phase,
                    &active_task_text,
                    active_running_turn.or(latest_turn),
                );
                ui.add_space(8.);
                ui.separator();
                ui.add_space(6.);
                ui.add(
                    Label::new(RichText::new(caption).size(12.5).color(palette.ink)).wrap(),
                );

                // Per-turn routing report
                if !report_rows.is_empty() {
                    ui.add_space(8.);
                    ui.label(
                        RichText::new("本会话路由报告")
                            .size(11.5)
                            .strong()
                            .color(palette.muted),
                    );
                    ui.add_space(4.);
                    for row in report_rows.iter().rev().take(6).rev() {
                        let is_matched = matches!(
                            row.decision.outcome,
                            crate::routing::RoutingOutcome::Matched
                                | crate::routing::RoutingOutcome::DirectEvent
                        );
                        let (status_badge, badge_color) = if row.running {
                            ("执行中", palette.accent)
                        } else if row.failed {
                            ("失败", palette.warn)
                        } else if is_matched {
                            ("已完成", palette.online)
                        } else {
                            ("已回退", palette.muted)
                        };
                        let rule_desc = routing_rule_short_label(&row.decision);
                        let target = format_routing_target(&self.models, &row.decision);
                        let timing = row
                            .decision
                            .classifier_duration_ms
                            .map(|ms| format!(" · 分类 {:.1}s", ms as f64 / 1000.0))
                            .unwrap_or_default();
                        let task_preview = single_line_excerpt(&row.task, 34);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(format!("#{}", row.turn_index))
                                    .size(11.5)
                                    .color(palette.muted),
                            );
                            ui.label(
                                RichText::new(status_badge)
                                    .size(11.5)
                                    .strong()
                                    .color(badge_color),
                            );
                            if !task_preview.is_empty() {
                                ui.label(
                                    RichText::new(format!("「{task_preview}」"))
                                        .size(11.5)
                                        .color(palette.ink),
                                );
                            }
                            ui.label(
                                RichText::new(format!("→ {rule_desc} → {target}{timing}"))
                                    .size(11.5)
                                    .color(palette.muted),
                            );
                        });
                    }
                }
            });
        ui.add_space(10.);
    }

    #[allow(clippy::too_many_arguments)]
    fn render_magpie_flow_diagram(
        &self,
        ui: &mut Ui,
        group: Option<&crate::routing::RoutingGroup>,
        group_name: &str,
        phase: RoutingFlowPhase,
        active_task: &str,
        current_turn: Option<&RoutingReportRow>,
        report_rows: &[RoutingReportRow],
    ) {
        let palette = Palette::of(ui);
        let default_provider = self
            .view
            .session
            .as_ref()
            .and_then(|s| s.default_provider)
            .unwrap_or(self.view.target_provider);
        let default_model = self
            .view
            .session
            .as_ref()
            .and_then(|s| s.default_model.clone())
            .or_else(|| self.view.selection.model.clone())
            .unwrap_or_else(|| "默认模型".into());

        struct FlowRow {
            id: Option<String>,
            model: String,
            provider_label: String,
            trigger_label: String,
            is_default: bool,
            active: bool,
            completed_hits: usize,
        }

        let mut rows = Vec::new();
        let current_is_fallback = current_turn.is_some_and(|t| {
            !matches!(
                t.decision.outcome,
                crate::routing::RoutingOutcome::Matched
                    | crate::routing::RoutingOutcome::DirectEvent
            )
        });
        let default_completed_hits = report_rows
            .iter()
            .filter(|r| {
                !r.running
                    && !matches!(
                        r.decision.outcome,
                        crate::routing::RoutingOutcome::Matched
                            | crate::routing::RoutingOutcome::DirectEvent
                    )
            })
            .count();
        rows.push(FlowRow {
            id: None,
            model: model_display_for_provider(&self.models, default_provider, Some(&default_model)),
            provider_label: default_provider.label().to_owned(),
            trigger_label: "默认 · 规则都不匹配时用它".into(),
            is_default: true,
            active: phase != RoutingFlowPhase::Classifying
                && phase != RoutingFlowPhase::Idle
                && current_is_fallback,
            completed_hits: default_completed_hits,
        });

        if let Some(group) = group {
            for rule in group.rules.iter().filter(|r| r.enabled) {
                let prefix = if rule.kind == crate::routing::RoutingRuleKind::Event {
                    "事件"
                } else {
                    "意图"
                };
                let is_active = phase != RoutingFlowPhase::Classifying
                    && phase != RoutingFlowPhase::Idle
                    && current_turn.is_some_and(|t| {
                        matches!(
                            t.decision.outcome,
                            crate::routing::RoutingOutcome::Matched
                                | crate::routing::RoutingOutcome::DirectEvent
                        ) && t.decision.rule_id.as_deref() == Some(rule.id.as_str())
                    });
                let completed_hits = report_rows
                    .iter()
                    .filter(|r| {
                        !r.running
                            && matches!(
                                r.decision.outcome,
                                crate::routing::RoutingOutcome::Matched
                                    | crate::routing::RoutingOutcome::DirectEvent
                            )
                            && r.decision.rule_id.as_deref() == Some(rule.id.as_str())
                    })
                    .count();
                rows.push(FlowRow {
                    id: Some(rule.id.clone()),
                    model: model_display_for_provider(
                        &self.models,
                        rule.provider,
                        Some(&rule.model),
                    ),
                    provider_label: rule.provider.label().to_owned(),
                    trigger_label: format!("{prefix} · {}", rule.label),
                    is_default: false,
                    active: is_active,
                    completed_hits,
                });
            }
        } else if let Some(row) = current_turn
            && matches!(
                row.decision.outcome,
                crate::routing::RoutingOutcome::Matched
                    | crate::routing::RoutingOutcome::DirectEvent
            )
        {
            let prefix = if row.decision.outcome == crate::routing::RoutingOutcome::DirectEvent {
                "事件"
            } else {
                "意图"
            };
            rows.push(FlowRow {
                id: row.decision.rule_id.clone(),
                model: model_display_for_provider(
                    &self.models,
                    row.decision.selected_provider,
                    row.decision.selected_model.as_deref(),
                ),
                provider_label: row.decision.selected_provider.label().to_owned(),
                trigger_label: format!(
                    "{prefix} · {}",
                    row.decision.rule_label.as_deref().unwrap_or("规则")
                ),
                is_default: false,
                active: true,
                completed_hits: usize::from(!row.running),
            });
        }

        let avail_w = ui.available_width().max(320.);
        let row_h = 34.;
        let row_gap = 6.;
        let total_rows_h = (rows.len() as f32) * row_h + (rows.len().saturating_sub(1) as f32) * row_gap;
        let canvas_h = total_rows_h.max(108.) + 12.;

        let (canvas_rect, _) =
            ui.allocate_exact_size(vec2(avail_w, canvas_h), egui::Sense::hover());
        let painter = ui.painter_at(canvas_rect);

        let left_w = (avail_w * 0.19).clamp(96., 128.);
        let gap1 = (avail_w * 0.07).clamp(24., 48.);
        let hub_w = (avail_w * 0.20).clamp(108., 138.);
        let gap2 = (avail_w * 0.08).clamp(28., 52.);
        let right_x = canvas_rect.left() + left_w + gap1 + hub_w + gap2;
        let right_w = (canvas_rect.right() - right_x).max(120.);

        let mid_y = canvas_rect.center().y;
        let src_rect = Rect::from_center_size(
            egui::pos2(canvas_rect.left() + left_w / 2., mid_y),
            vec2(left_w, 82.),
        );
        let hub_rect = Rect::from_center_size(
            egui::pos2(canvas_rect.left() + left_w + gap1 + hub_w / 2., mid_y),
            vec2(hub_w, 94.),
        );

        let rows_top = canvas_rect.center().y - total_rows_h / 2.;
        let row_rects: Vec<Rect> = (0..rows.len())
            .map(|i| {
                let y = rows_top + (i as f32) * (row_h + row_gap);
                Rect::from_min_size(egui::pos2(right_x, y), vec2(right_w, row_h))
            })
            .collect();

        let time = ui.input(|i| i.time) as f32;
        let is_live = matches!(
            phase,
            RoutingFlowPhase::Classifying
                | RoutingFlowPhase::Running
                | RoutingFlowPhase::ToolContinuing
        );

        // 1. Draw wire: Source -> Hub
        let src_out = egui::pos2(src_rect.right(), src_rect.center().y);
        let hub_in = egui::pos2(hub_rect.left(), hub_rect.center().y);
        let src_wire_live = is_live || phase == RoutingFlowPhase::Completed;
        paint_magpie_wire(
            &painter,
            src_out,
            hub_in,
            if src_wire_live { palette.ink } else { palette.line },
            is_live,
            time,
            false,
        );

        // 2. Draw wires: Hub -> each Rule row
        let hub_out = egui::pos2(hub_rect.right(), hub_rect.center().y);
        for (idx, row) in rows.iter().enumerate() {
            let target_in = egui::pos2(row_rects[idx].left(), row_rects[idx].center().y);
            let wire_active = row.active && phase != RoutingFlowPhase::Classifying;
            paint_magpie_wire(
                &painter,
                hub_out,
                target_in,
                if wire_active {
                    palette.ink
                } else {
                    palette.line
                },
                wire_active && is_live,
                time,
                wire_active && phase == RoutingFlowPhase::Completed,
            );
        }

        // 3. Paint Source card (Left)
        painter.rect(
            src_rect,
            12.,
            palette.canvas,
            Stroke::new(1., palette.line),
            StrokeKind::Inside,
        );
        let src_title = "Naro 会话";
        let src_sub = match phase {
            RoutingFlowPhase::Classifying => "新一轮",
            RoutingFlowPhase::Running => "新一轮",
            RoutingFlowPhase::ToolContinuing => "工具 · 同轮",
            RoutingFlowPhase::Completed => "已返回",
            RoutingFlowPhase::Idle => "等待输入",
        };
        painter.text(
            egui::pos2(src_rect.center().x, src_rect.top() + 24.),
            egui::Align2::CENTER_CENTER,
            src_title,
            egui::FontId::proportional(12.5),
            palette.ink,
        );
        painter.text(
            egui::pos2(src_rect.center().x, src_rect.top() + 44.),
            egui::Align2::CENTER_CENTER,
            src_sub,
            egui::FontId::proportional(11.),
            palette.muted,
        );
        if !active_task.is_empty() {
            let excerpt = single_line_excerpt(active_task, 10);
            painter.text(
                egui::pos2(src_rect.center().x, src_rect.top() + 64.),
                egui::Align2::CENTER_CENTER,
                excerpt,
                egui::FontId::proportional(10.5),
                palette.muted,
            );
        }

        // 4. Paint Center Hub card (Naro Router)
        painter.rect_filled(hub_rect.expand(3.5), 15., palette.soft);
        painter.rect(
            hub_rect,
            12.,
            palette.canvas,
            Stroke::new(1.5, palette.ink),
            StrokeKind::Inside,
        );
        painter.text(
            egui::pos2(hub_rect.center().x, hub_rect.top() + 22.),
            egui::Align2::CENTER_CENTER,
            "Naro 路由",
            egui::FontId::proportional(13.),
            palette.ink,
        );
        painter.text(
            egui::pos2(hub_rect.center().x, hub_rect.top() + 42.),
            egui::Align2::CENTER_CENTER,
            single_line_excerpt(group_name, 12),
            egui::FontId::proportional(11.),
            palette.muted,
        );
        let hub_pill = match phase {
            RoutingFlowPhase::Classifying => "分类中…".to_owned(),
            RoutingFlowPhase::ToolContinuing => "同轮工具".to_owned(),
            RoutingFlowPhase::Running | RoutingFlowPhase::Completed => current_turn
                .map(|t| match t.decision.outcome {
                    crate::routing::RoutingOutcome::DirectEvent => "事件命中".to_owned(),
                    crate::routing::RoutingOutcome::Matched => {
                        let matched_idx = rows
                            .iter()
                            .position(|r| !r.is_default && r.active)
                            .unwrap_or(1);
                        if phase == RoutingFlowPhase::Completed {
                            format!("✓ 规则 {matched_idx}")
                        } else {
                            format!("规则 {matched_idx}")
                        }
                    }
                    _ => "默认回退".to_owned(),
                })
                .unwrap_or_else(|| "待机".to_owned()),
            RoutingFlowPhase::Idle => "规则就绪".to_owned(),
        };
        let pill_rect = Rect::from_center_size(
            egui::pos2(hub_rect.center().x, hub_rect.bottom() - 20.),
            vec2((hub_w - 22.).max(64.), 22.),
        );
        painter.rect_filled(pill_rect, 999., palette.ink);
        painter.text(
            pill_rect.center(),
            egui::Align2::CENTER_CENTER,
            hub_pill,
            egui::FontId::proportional(11.),
            palette.canvas,
        );

        // 5. Paint Right Rule rows
        for (idx, row) in rows.iter().enumerate() {
            let rect = row_rects[idx];
            let border = if row.active {
                Stroke::new(1.5, palette.ink)
            } else {
                Stroke::new(1., palette.line)
            };
            painter.rect(rect, 9., palette.canvas, border, StrokeKind::Inside);

            let dot_center = egui::pos2(rect.left() + 15., rect.center().y);
            if row.active {
                painter.circle_filled(
                    dot_center,
                    4.,
                    if phase == RoutingFlowPhase::Completed {
                        palette.online
                    } else {
                        palette.ink
                    },
                );
            } else if row.completed_hits > 0 {
                painter.circle_stroke(dot_center, 4., Stroke::new(1.4, palette.online));
            } else {
                painter.circle_stroke(dot_center, 3.8, Stroke::new(1., palette.muted));
            }

            let left_label = format!("{}  {}", row.model, row.provider_label);
            let trigger = if row.completed_hits > 0 {
                format!("{} · ✓{}", row.trigger_label, row.completed_hits)
            } else {
                row.trigger_label.clone()
            };
            let max_left = (rect.width() * 0.50).max(70.);
            let max_right = (rect.width() - max_left - 34.).max(60.);
            let left_text = truncate_to_chars(&left_label, (max_left / 7.2) as usize);
            let right_text = truncate_to_chars(&trigger, (max_right / 11.0) as usize);
            painter.text(
                egui::pos2(rect.left() + 28., rect.center().y),
                egui::Align2::LEFT_CENTER,
                left_text,
                egui::FontId::proportional(12.),
                if row.active { palette.ink } else { palette.muted },
            );
            painter.text(
                egui::pos2(rect.right() - 10., rect.center().y),
                egui::Align2::RIGHT_CENTER,
                right_text,
                egui::FontId::proportional(11.5),
                if row.active { palette.ink } else { palette.muted },
            );
            let _ = &row.id;
        }
    }

    fn collect_routing_report_rows(&self) -> Vec<RoutingReportRow> {
        let mut rows = Vec::new();
        let mut idx = 0usize;
        for entry in &self.view.transcript.messages {
            if self
                .view
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.renders_saved_message(entry))
            {
                continue;
            }
            if entry.role == Role::User
                && let Some(decision) = entry.routing.as_ref()
                && decision.enabled
            {
                idx += 1;
                rows.push(RoutingReportRow {
                    turn_index: idx,
                    task: entry.text.clone(),
                    decision: decision.clone(),
                    running: false,
                    failed: false,
                });
            }
        }
        if let Some(snapshot) = &self.view.snapshot {
            let live_running = snapshot.status == Status::Running;
            let live_failed = snapshot.status == Status::Failed;
            let sent_follow_ups = snapshot
                .follow_ups
                .iter()
                .filter(|f| f.delivery == crate::service::Delivery::Sent)
                .count();
            if let Some(decision) = snapshot
                .initial_routing
                .as_ref()
                .or(snapshot.run.routing.as_ref().filter(|_| sent_follow_ups == 0))
                && decision.enabled
            {
                idx += 1;
                rows.push(RoutingReportRow {
                    turn_index: idx,
                    task: snapshot.prompt.clone(),
                    decision: decision.clone(),
                    running: live_running && sent_follow_ups == 0,
                    failed: live_failed && sent_follow_ups == 0,
                });
            }
            for (fi, fu) in snapshot.follow_ups.iter().enumerate() {
                if let Some(decision) = fu.routing.as_ref()
                    && decision.enabled
                {
                    idx += 1;
                    let is_last_sent = fu.delivery == crate::service::Delivery::Sent
                        && fi + 1 == snapshot.follow_ups.len();
                    rows.push(RoutingReportRow {
                        turn_index: idx,
                        task: fu.prompt.clone(),
                        decision: decision.clone(),
                        running: live_running && is_last_sent,
                        failed: live_failed && is_last_sent,
                    });
                }
            }
        }
        rows
    }
}

fn paint_magpie_wire(
    painter: &egui::Painter,
    from: egui::Pos2,
    to: egui::Pos2,
    color: Color32,
    animated: bool,
    time: f32,
    show_return_dot: bool,
) {
    let mid_x = (from.x + to.x) * 0.5;
    let c1 = egui::pos2(mid_x, from.y);
    let c2 = egui::pos2(mid_x, to.y);
    let steps = 28usize;
    let sample = |t: f32| -> egui::Pos2 {
        let u = 1.0 - t;
        let x = u * u * u * from.x
            + 3.0 * u * u * t * c1.x
            + 3.0 * u * t * t * c2.x
            + t * t * t * to.x;
        let y = u * u * u * from.y
            + 3.0 * u * u * t * c1.y
            + 3.0 * u * t * t * c2.y
            + t * t * t * to.y;
        egui::pos2(x, y)
    };
    if animated {
        let stroke = Stroke::new(1.5, color);
        let phase = (time * 2.4).fract();
        for i in 0..steps {
            let t0 = (i as f32) / (steps as f32);
            let t1 = ((i as f32) + 0.55).min(steps as f32) / (steps as f32);
            let shift_t0 = (t0 + phase / (steps as f32)).min(1.0);
            let shift_t1 = (t1 + phase / (steps as f32)).min(1.0);
            if shift_t1 > shift_t0 {
                painter.line_segment([sample(shift_t0), sample(shift_t1)], stroke);
            }
        }
        let pkt_t = (time * 0.9).fract();
        painter.circle_filled(sample(pkt_t), 3.2, color);
    } else {
        let points: Vec<egui::Pos2> = (0..=steps)
            .map(|i| sample((i as f32) / (steps as f32)))
            .collect();
        painter.add(egui::Shape::line(points, Stroke::new(1.3, color)));
        if show_return_dot {
            painter.circle_filled(sample(0.5), 3.0, color);
        }
    }
}

fn model_display_for_provider(
    catalogs: &HashMap<Provider, ModelCatalog>,
    provider: Provider,
    model_id: Option<&str>,
) -> String {
    let Some(id) = model_id.filter(|s| !s.is_empty()) else {
        return "默认模型".into();
    };
    catalogs
        .get(&provider)
        .and_then(|c| c.models.iter().find(|m| m.id == id))
        .map(|m| m.label.trim())
        .filter(|l| !l.is_empty())
        .unwrap_or(id)
        .to_owned()
}

fn format_routing_target(
    catalogs: &HashMap<Provider, ModelCatalog>,
    decision: &crate::routing::TurnRoutingDecision,
) -> String {
    let model = model_display_for_provider(
        catalogs,
        decision.selected_provider,
        decision.selected_model.as_deref(),
    );
    format!("{} · {model}", decision.selected_provider.label())
}

fn routing_rule_short_label(decision: &crate::routing::TurnRoutingDecision) -> String {
    match decision.outcome {
        crate::routing::RoutingOutcome::Matched => {
            format!("意图 · {}", decision.rule_label.as_deref().unwrap_or("规则"))
        }
        crate::routing::RoutingOutcome::DirectEvent => {
            format!("事件 · {}", decision.rule_label.as_deref().unwrap_or("压缩上下文"))
        }
        crate::routing::RoutingOutcome::NoMatch => "默认回退（未匹配）".into(),
        crate::routing::RoutingOutcome::ClassifierTimeout => "默认回退（分类超时）".into(),
        crate::routing::RoutingOutcome::ClassifierError => "默认回退（分类失败）".into(),
        crate::routing::RoutingOutcome::TargetUnavailable => "默认回退（目标不可用）".into(),
        crate::routing::RoutingOutcome::NoCandidateRules => "默认回退（无规则）".into(),
        crate::routing::RoutingOutcome::ClassifierNotConfigured => "默认回退（未配分类器）".into(),
        crate::routing::RoutingOutcome::GroupNotFound => "默认回退（路由组不存在）".into(),
    }
}

fn build_routing_caption(
    catalogs: &HashMap<Provider, ModelCatalog>,
    group: Option<&crate::routing::RoutingGroup>,
    phase: RoutingFlowPhase,
    active_task: &str,
    current_turn: Option<&RoutingReportRow>,
) -> String {
    let task_part = if active_task.is_empty() {
        String::new()
    } else {
        format!("「{}」", single_line_excerpt(active_task, 28))
    };
    match phase {
        RoutingFlowPhase::Idle => {
            if let Some(g) = group {
                format!(
                    "路由组「{}」已就绪，发送消息后将按规则自动选择执行引擎与模型。",
                    g.name
                )
            } else {
                "当前未启用路由组。".into()
            }
        }
        RoutingFlowPhase::Classifying => {
            let cls = group
                .and_then(|g| g.classifier.provider.map(|p| (p, g.classifier.model.as_deref())))
                .map(|(p, m)| format!("{} · {}", p.label(), model_display_for_provider(catalogs, p, m)))
                .unwrap_or_else(|| "意图判断模型".into());
            format!("正在使用 {cls} 分类本轮任务{task_part}…")
        }
        RoutingFlowPhase::ToolContinuing => {
            if let Some(row) = current_turn {
                let target = format_routing_target(catalogs, &row.decision);
                format!(
                    "本轮工具调用继续由 {target} 处理，不重复判断意图。"
                )
            } else {
                "本轮工具调用继续由当前选中模型处理。".into()
            }
        }
        RoutingFlowPhase::Running => {
            if let Some(row) = current_turn {
                let rule = routing_rule_short_label(&row.decision);
                let target = format_routing_target(catalogs, &row.decision);
                format!("任务{task_part}已路由到「{rule}」→ {target}，正在执行…")
            } else {
                "正在执行中…".into()
            }
        }
        RoutingFlowPhase::Completed => {
            if let Some(row) = current_turn {
                let rule = routing_rule_short_label(&row.decision);
                let target = format_routing_target(catalogs, &row.decision);
                let timing = row
                    .decision
                    .classifier_duration_ms
                    .map(|ms| format!("，分类耗时 {:.1}s", ms as f64 / 1000.0))
                    .unwrap_or_default();
                if let Some(reason) = row.decision.fallback_reason.as_deref() {
                    format!("任务{task_part}已回退执行：{reason}（{target}{timing}）。")
                } else {
                    format!("「{rule}」执行完成（{target}{timing}），已返回结果。")
                }
            } else {
                "已完成。".into()
            }
        }
    }
}

fn single_line_excerpt(text: &str, max_chars: usize) -> String {
    let compact: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    truncate_to_chars(&compact, max_chars)
}

fn truncate_to_chars(text: &str, max_chars: usize) -> String {
    let limit = max_chars.max(4);
    let count = text.chars().count();
    if count <= limit {
        text.to_owned()
    } else {
        let mut out: String = text.chars().take(limit - 1).collect();
        out.push('…');
        out
    }
}
