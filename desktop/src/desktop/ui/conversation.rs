use super::*;

impl Desktop {
    pub(super) fn new_session_form(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let palette = Palette::of(ui);
        let language = Language::in_ui(ui);
        ui.label(RichText::new(language.text("新建会话")).size(31.));
        ui.label(
            RichText::new("直接发送即可开始普通对话；输入区可选允许当前智能体按需使用帮手。")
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
                        .hint_text(language.text("目标电脑的工作目录")),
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
                    .and_then(|id| self.codex_project(id));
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
                    if !project.is_some_and(|project| {
                        project.roots.iter().any(|root| path.starts_with(root))
                    }) {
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
                        self.view.project_id = None;
                        self.select_target_provider(ctx, provider);
                    }
                }
            });
            ui.add_space(10.);
            egui::CollapsingHeader::new(language.text("更多设置"))
                .id_salt(("startup settings", self.epoch, self.view.provider))
                .default_open(false)
                .show(ui, |ui| {
                    let local_cwd = self.remote.is_none().then_some(self.folder.as_path());
                    startup_settings(
                        ui,
                        &mut self.view.startup,
                        self.view.provider,
                        true,
                        local_cwd,
                    )
                });
        });
    }

    pub(super) fn conversation(&mut self, ui: &mut Ui) {
        let palette = Palette::of(ui);
        let language = Language::in_ui(ui);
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
        for (index, entry) in self.view.transcript.messages.iter().enumerate().skip(shown) {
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
                    render_reply_meta(
                        ui,
                        entry.provider.or(Some(self.view.provider)),
                        entry.model.as_deref(),
                    );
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
        self.render_live(ui);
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
        self.render_outgoing(ui);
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
        self.conversation_collaboration(ui);
    }

    pub(super) fn render_outgoing(&mut self, ui: &mut Ui) {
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

    pub(super) fn render_live(&mut self, ui: &mut Ui) {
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
                if let Some(reply) = replies.iter().find(|reply| reply.after == after) {
                    if !reply.text.is_empty() || !reply.work.is_empty() {
                        render_reply_meta(ui, reply.provider, reply.model.as_deref());
                    }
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
        let active_provider = snapshot.run.active_provider.unwrap_or(snapshot.run.provider);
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
                                            let mut detail_parts = vec![
                                                entry_provider.label().to_owned(),
                                            ];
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
    pub(super) fn new(cwd: &'a Path, client: Option<&'a remote::RemoteClient>, work: &'a Work) -> Self {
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

pub(super) fn local_file_chip(ui: &mut Ui, file: &LocalAttachment, removable: bool) -> egui::Response {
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

pub(super) fn render_reply_meta(ui: &mut Ui, provider: Option<Provider>, model: Option<&str>) {
    let mut parts = Vec::new();
    if let Some(provider) = provider {
        parts.push(provider.label());
    }
    if let Some(model) = model.filter(|m| !m.trim().is_empty()) {
        parts.push(model);
    }
    if parts.is_empty() {
        return;
    }
    let palette = Palette::of(ui);
    ui.label(
        RichText::new(parts.join(" · "))
            .size(11.5)
            .color(palette.muted),
    );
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
    let icon = if only_commands || running.is_some_and(|step| step.kind == StepKind::Command) {
        Icon::Terminal
    } else {
        Icon::Lightning
    };

    ui.add_space(4.);
    disclosure(
        ui,
        "work summary",
        |ui, openness| {
            let mut atoms = Atoms::new((icon.atom(), RichText::new(summary).size(13.).strong()));
            if count > 1 {
                atoms.push_right(
                    RichText::new(language.format("{count} 项", &[("count", &count.to_string())]))
                        .size(11.5)
                        .color(palette.muted),
                );
            }
            let button = disclosure_button(ui, atoms, 0., openness, true);
            icon.paint_in(ui, &button, palette.accent);
            button.response
        },
        |ui| {
            surface(palette, palette.paper, Margin::symmetric(12, 10)).show(ui, |ui| {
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
                                ui.label(RichText::new(label).size(13.).strong());
                                ui.label(RichText::new(status).size(11.5).color(color));
                            });
                            if step.text.is_empty() {
                                continue;
                            }
                            if step.kind == StepKind::Command {
                                egui::Frame::new()
                                    .fill(palette.soft)
                                    .corner_radius(6)
                                    .inner_margin(Margin::symmetric(9, 6))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.add(
                                            Label::new(RichText::new(&step.text).monospace())
                                                .wrap()
                                                .selectable(true),
                                        );
                                    });
                            } else if step.kind.is_thinking() {
                                ui.push_id(&step.id, |ui| {
                                    ui.style_mut().override_font_id =
                                        Some(egui::FontId::proportional(13.));
                                    render_document(ui, cache, files, &step.text, links);
                                });
                            } else {
                                ui.add(
                                    Label::new(RichText::new(&step.text).size(13.))
                                        .wrap()
                                        .selectable(true),
                                );
                            }
                        }
                    });
            });
        },
    );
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
