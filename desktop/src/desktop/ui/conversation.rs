use super::effort_wave::motion_allowed;
use super::*;
use crate::desktop::team_workspace::{
    MemberPaneState, TASK_HIGHLIGHT_SECS, TaskScrollContext, find_task_message_index,
};

#[derive(Default)]
struct DraftProjectRoot;

impl egui::cache::ComputerMut<&Path, PathBuf> for DraftProjectRoot {
    fn compute(&mut self, folder: &Path) -> PathBuf {
        crate::service::resolve_project_root(folder)
    }
}

type DraftProjectRootCache = egui::cache::FrameCache<PathBuf, DraftProjectRoot>;

impl Desktop {
    pub(super) fn new_session_welcome(&mut self, ui: &mut Ui) {
        let time = ui.input(|input| input.time);
        ui.vertical_centered(|ui| {
            self.home_logo(ui, time);
            ui.add_space(12.);
            let greeting = self.view.welcome_greeting(&mut self.next_welcome_greeting);
            self.home_playground.show_greeting(
                ui,
                time,
                greeting,
                self.draft_project_name(ui.ctx()),
            );
        });
    }

    fn draft_project_name(&self, ctx: &egui::Context) -> Option<&str> {
        let project = self
            .view
            .project_id
            .as_deref()
            .and_then(|id| self.project_by_id(id))
            .or_else(|| {
                self.projects
                    .iter()
                    .find(|project| project.root_path == self.folder)
            });
        if let Some(project) = project {
            return Some(&project.name);
        }
        if self.remote.is_some() || !self.folder.is_absolute() || self.projects.is_empty() {
            return None;
        }

        let root = ctx.memory_mut(|memory| {
            memory.caches.cache::<DraftProjectRootCache>().get(self.folder.as_path())
        });
        self.projects
            .iter()
            .find(|project| project.root_path == root)
            .map(|project| project.name.as_str())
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
                    render_prompt_references(ui, &entry.conversation_references, &mut self.view.reference_to_open, &self.view.unavailable_references);
                    render_prompt(ui, reference_message_text(&entry.text, &entry.conversation_references));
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
                    show_reply_images(
                        ui,
                        &mut self.thumbnails,
                        &entry.text,
                        &entry.work,
                        file_links,
                    );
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
            render_run_activity(ui, language, palette, true, Some("正在回复"), None);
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
        let pending = self.view.pending();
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
                render_prompt_references(ui, &message.draft.references, &mut self.view.reference_to_open, &self.view.unavailable_references);
                let status = match &message.failure {
                    Some(failure) => PromptDelivery::Notice {
                        label: failure.label(),
                        detail: Some(&failure.detail),
                        failed: true,
                        editable: !pending,
                        retryable: !pending && !self.view.stopping,
                    },
                    None => PromptDelivery::Sending,
                };
                let text = reference_message_text(&message.draft.text, &message.draft.references);
                match render_prompt_with_delivery(ui, text, Some(status)) {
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
                    entry.conversation_references.as_slice(),
                    entry.image_start,
                )
            });
        let first = (
            None,
            snapshot.prompt.as_str(),
            snapshot.images.as_slice(),
            snapshot.local_files.as_slice(),
            snapshot.conversation_references.as_slice(),
            0,
        );
        let agents = self.view.agents();
        let mut selected_agent = None;
        for (after, prompt, images, files, references, image_start) in std::iter::once(first).chain(follow_ups)
        {
            let reply = replies.iter().find(|reply| reply.after == after);
            if let Some(reply) = reply
                && !(after.is_none() && initial_delivery_unconfirmed(snapshot))
                && let Some(change) = models.record_turn(
                    reply.provider.unwrap_or(snapshot.run.provider),
                    reply.model.as_deref(),
                    reply.routing.as_ref(),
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
                    render_prompt_references(ui, references, &mut self.view.reference_to_open, &self.view.unavailable_references);
                    render_prompt_with_delivery(
                        ui,
                        reference_message_text(prompt, references),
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
                    let file_links = ReplyFileLinks::new(cwd, self.remote.as_ref(), reply.work);
                    if let Some(agent) = render_reply(
                        ui,
                        &mut self.markdown,
                        &mut self.files,
                        &reply.text,
                        reply.work,
                        file_links,
                        Some(&agents),
                    ) {
                        selected_agent = Some(agent);
                    }
                    show_reply_images(
                        ui,
                        &mut self.thumbnails,
                        &reply.text,
                        reply.work,
                        file_links,
                    );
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
                render_prompt_references(ui, &entry.conversation_references, &mut self.view.reference_to_open, &self.view.unavailable_references);
                let label = match (entry.delivery, entry.mode) {
                    (Delivery::Unsent, SendMode::Steer) => "引导未确认",
                    (Delivery::Unsent, SendMode::Queue) => "发送失败",
                    (_, SendMode::Queue) => "队列中",
                    (_, SendMode::Steer) => "正在引导",
                };
                render_prompt_with_delivery(
                    ui,
                    reference_message_text(&entry.prompt, &entry.conversation_references),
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
        render_run_activity(
            ui,
            language,
            palette,
            running,
            activity,
            snapshot.turn_elapsed_ms,
        );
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

    /// Reusable rich renderer for a transcript + optional live snapshot. The
    /// member sub-tab panes (and later 3B grid panes) render through here so they
    /// get the same Markdown, code highlight, work steps, file previews and
    /// thinking rendering as the manager conversation — never a text-only stub.
    pub(super) fn render_conversation_stream(
        &mut self,
        ui: &mut Ui,
        member: &MemberPaneState,
        agents: &[Agent],
        task_scroll: &mut TaskScrollContext,
    ) -> Option<Agent> {
        let transcript = &member.transcript;
        let snapshot = member.snapshot.as_ref();
        let cwd = &member.cwd;
        let provider = member.provider;
        let palette = Palette::of(ui);
        let language = Language::in_ui(ui);
        let now = ui.input(|input| input.time);
        let motion = motion_allowed(ui.ctx());
        // 过期高亮立即丢弃，避免无意义地持续请求重绘。
        if task_scroll.highlight.is_some_and(|(_, until)| until <= now) {
            task_scroll.highlight = None;
        }
        // 定位目标只计算一次：普通会话没有 pending 时完全零开销。
        let target_idx = task_scroll.pending.as_ref().and_then(|locator| {
            find_task_message_index(&transcript.messages, &locator.task_id, &locator.title)
        });
        let shown = transcript.messages.len().saturating_sub(300);
        if shown > 0 {
            ui.label(
                RichText::new(language.text("显示本会话最近 300 条消息。"))
                    .color(palette.muted)
                    .size(12.),
            );
        }
        let mut selected_agent = None;
        let mut models = ConversationModels::default();
        let mut reference_to_open = None;
        let unavailable_references = HashSet::new();
        let history = &transcript.messages;
        for (index, entry) in history.iter().enumerate() {
            if snapshot.is_some_and(|snapshot| snapshot.renders_saved_message(entry)) {
                continue;
            }
            let change = models.record_history(history, index, provider);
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
            // 「在会话中定位此任务」：命中派发提示词时记录外包矩形并滚动到它。
            let is_target = target_idx == Some(index);
            let highlight_remaining = if is_target {
                Some(TASK_HIGHLIGHT_SECS)
            } else {
                task_scroll
                    .highlight
                    .filter(|(idx, _)| *idx == index)
                    .map(|(_, until)| (until - now).max(0.))
                    .filter(|remaining| *remaining > 0.)
            };
            let message_top = ui.cursor().min;
            ui.push_id(("team message", index), |ui| match entry.role {
                Role::User => {
                    self.thumbnails.show(
                        ui,
                        &history_images(&entry.attachments, self.remote.as_ref()),
                        Role::User,
                    );
                    render_prompt_files(ui, &entry.local_files);
                    render_prompt_references(
                        ui,
                        &entry.conversation_references,
                        &mut reference_to_open,
                        &unavailable_references,
                    );
                    render_prompt(
                        ui,
                        reference_message_text(&entry.text, &entry.conversation_references),
                    );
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
                        Some(agents),
                    ) {
                        selected_agent = Some(agent);
                    }
                    show_reply_images(
                        ui,
                        &mut self.thumbnails,
                        &entry.text,
                        &entry.work,
                        file_links,
                    );
                }
            });
            // top_down 布局下 cursor().min 的 x 与 message_top.x 相同（宽度为 0），
            // 必须取 max_rect 的左右边界，才能让高亮框包住整条消息。
            let message_rect = Rect::from_min_max(
                egui::pos2(ui.max_rect().left(), message_top.y),
                egui::pos2(ui.max_rect().right(), ui.cursor().min.y),
            );
            if is_target && message_rect.height() > 0. {
                // 顶部留一点视口呼吸感，避免目标消息贴死最顶边。
                let breathing = Rect::from_min_max(
                    egui::pos2(message_rect.min.x, message_rect.min.y - 12.),
                    message_rect.max,
                );
                ui.scroll_to_rect(breathing, Some(Align::TOP));
                task_scroll.pending = None;
                task_scroll.highlight = Some((index, now + TASK_HIGHLIGHT_SECS));
            }
            if let Some(remaining) = highlight_remaining.filter(|_| message_rect.height() > 0.) {
                // 柔和的主题色脉冲/淡出高亮框，只在高亮窗口内请求重绘。
                let fade = (remaining / TASK_HIGHLIGHT_SECS) as f32;
                let pulse = if motion {
                    0.82 + 0.18 * (now * 5.0).sin().max(0.) as f32
                } else {
                    1.0
                };
                let alpha = fade * pulse;
                let glow = message_rect.expand(4.);
                ui.painter().rect_filled(glow, 8., palette.accent.gamma_multiply(0.12 * alpha));
                ui.painter().rect_stroke(
                    glow,
                    8.,
                    Stroke::new(1.5, palette.accent.gamma_multiply(0.70 * alpha)),
                    StrokeKind::Outside,
                );
                if motion {
                    ui.ctx().request_repaint();
                }
            }
            ui.add_space(10.);
        }
        // 历史已加载但确实没命中（极端老数据或目标早于最近 300 条）：清掉
        // pending，保留当前位置，绝不每帧重复重试。
        if !transcript.messages.is_empty() && task_scroll.pending.is_some() {
            task_scroll.pending = None;
        }
        if let Some(snapshot) = snapshot {
            if let Some(agent) = self.render_stream_snapshot(
                ui,
                snapshot,
                cwd,
                agents,
                &mut models,
                &mut reference_to_open,
                &unavailable_references,
            ) {
                selected_agent = Some(agent);
            }
            render_member_run_footer(ui, member, snapshot);
        }
        if reference_to_open.is_some() {
            self.view.reference_to_open = reference_to_open;
        }
        selected_agent
    }

    #[allow(clippy::too_many_arguments)]
    fn render_stream_snapshot(
        &mut self,
        ui: &mut Ui,
        snapshot: &Snapshot,
        cwd: &Path,
        agents: &[Agent],
        models: &mut ConversationModels,
        reference_to_open: &mut Option<ConversationReference>,
        unavailable_references: &HashSet<String>,
    ) -> Option<Agent> {
        let remote = self
            .remote
            .as_ref()
            .map(|client| (client, snapshot.run.id.as_str()));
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
                    entry.conversation_references.as_slice(),
                    entry.image_start,
                )
            });
        let first = (
            None,
            snapshot.prompt.as_str(),
            snapshot.images.as_slice(),
            snapshot.local_files.as_slice(),
            snapshot.conversation_references.as_slice(),
            0,
        );
        let mut selected_agent = None;
        for (after, prompt, images, files, references, image_start) in
            std::iter::once(first).chain(follow_ups)
        {
            let reply = replies.iter().find(|reply| reply.after == after);
            if let Some(reply) = reply
                && !(after.is_none() && initial_delivery_unconfirmed(snapshot))
                && let Some(change) = models.record_turn(
                    reply.provider.unwrap_or(snapshot.run.provider),
                    reply.model.as_deref(),
                    reply.routing.as_ref(),
                )
            {
                render_model_change(ui, &self.models, change);
            }
            if let Some(routing) = reply.and_then(|r| r.routing.as_ref()) {
                render_routing_decision(ui, &self.models, routing);
            }
            ui.push_id((&snapshot.run.id, after), |ui| {
                self.thumbnails.show(
                    ui,
                    &run_images(run.as_deref(), remote, images, image_start),
                    Role::User,
                );
                render_prompt_files(ui, files);
                render_prompt_references(ui, references, reference_to_open, unavailable_references);
                render_prompt_with_delivery(
                    ui,
                    reference_message_text(prompt, references),
                    None,
                );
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
                    let file_links = ReplyFileLinks::new(cwd, self.remote.as_ref(), reply.work);
                    if let Some(agent) = render_reply(
                        ui,
                        &mut self.markdown,
                        &mut self.files,
                        &reply.text,
                        reply.work,
                        file_links,
                        Some(agents),
                    ) {
                        selected_agent = Some(agent);
                    }
                    show_reply_images(
                        ui,
                        &mut self.thumbnails,
                        &reply.text,
                        reply.work,
                        file_links,
                    );
                }
            });
        }
        selected_agent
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
                    .scroll_source(SCROLL_SOURCE)
                    .id_salt(("follow-up queue", run_id))
                    .max_height(135.)
                    .show(ui, |ui| {
                        for entry in entries {
                            ui.push_id(&entry.id, |ui| {
                                ui.separator();
                                let entry_provider = entry.provider.unwrap_or(active_provider);
                                let entry_can_steer = can_steer && entry_provider == active_provider
                                    && entry.conversation_references.is_empty();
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
                                            detail_parts.extend(entry.conversation_references.iter().map(|reference| reference.title.clone()));
                                            let details = detail_parts.join(" · ");
                                            ui.add(
                                                AtomLayout::new((
                                                    provider_logo(ui, entry_provider),
                                                    RichText::new(&details)
                                                        .size(11.)
                                                        .color(palette.muted),
                                                ))
                                                .wrap_mode(egui::TextWrapMode::Truncate),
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
    let font = egui::FontSelection::Default.resolve(ui.style());
    let line_height = ui.fonts_mut(|fonts| fonts.row_height(&font)) + 4.;
    let prose = egui::UiStackInfo::default()
        .with_tag_value(markdown::CHAT_LINE_HEIGHT_TAG, Some(line_height))
        .with_tag(crate::desktop::visualization::CHAT_TAG);
    ui.scope_builder(egui::UiBuilder::new().ui_stack_info(prose), |ui| {
        // CommonMark interpolates H2–H6 between the Heading and Body sizes.
        // Keep chat headings close to the body without changing file previews.
        let body = TextStyle::Body.resolve(ui.style());
        let mut heading = TextStyle::Heading.resolve(ui.style());
        heading.size = body.size * 1.2;
        ui.style_mut().text_styles.insert(TextStyle::Heading, heading);
        match links {
            ReplyFileLinks::Local(cwd) => {
                if let Some(path) = markdown::render(ui, cache, text, cwd) {
                    files.open(ui.ctx(), path, cwd);
                }
            }
            ReplyFileLinks::Remote(client, links) => {
                if let Some(key) = markdown::render_remote(ui, cache, text, links, Some(client)) {
                    files.open_remote(ui.ctx(), client, key);
                }
            }
        }
    });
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

fn show_reply_images(
    ui: &mut Ui,
    thumbnails: &mut Thumbnails,
    text: &str,
    work: &Work,
    links: ReplyFileLinks<'_>,
) {
    match links {
        ReplyFileLinks::Local(cwd) => {
            let paths = markdown::reply_image_paths(ui.ctx(), text, cwd, &work.images);
            let names: Vec<_> = paths
                .iter()
                .map(|path| {
                    path.file_name()
                        .unwrap_or(path.as_os_str())
                        .to_string_lossy()
                })
                .collect();
            let images: Vec<_> = paths
                .iter()
                .zip(&names)
                .map(|(path, name)| PromptImage {
                    name,
                    source: Some(ThumbnailSource::Local(path)),
                })
                .collect();
            thumbnails.show(ui, &images, Role::Assistant);
        }
        ReplyFileLinks::Remote(client, _) => {
            thumbnails.show(
                ui,
                &history_images(&work.remote_previews, Some(client)),
                Role::Assistant,
            );
        }
    }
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

pub(super) fn reference_message_text<'a>(
    text: &'a str,
    references: &[ConversationReference],
) -> &'a str {
    if !references.is_empty() && text == crate::service::references::ONLY_REFERENCE_PROMPT {
        ""
    } else {
        text
    }
}

fn render_prompt_references(
    ui: &mut Ui,
    references: &[ConversationReference],
    to_open: &mut Option<ConversationReference>,
    unavailable: &HashSet<String>,
) {
    if references.is_empty() {
        return;
    }
    for reference in references {
        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            let available = !unavailable.contains(&reference.id);
            if reference_message_card(ui, reference, available).clicked() {
                *to_open = Some(reference.clone());
            }
        });
    }
}

pub(super) fn reference_message_card(
    ui: &mut Ui,
    reference: &ConversationReference,
    available: bool,
) -> egui::Response {
    let language = Language::in_ui(ui);
    let palette = Palette::of(ui);
    let title = reference_title(ui, reference);
    let detail = if available {
        let base = language.text("引用会话");
        reference.device_name.as_ref().map_or_else(|| base.to_owned(), |name| format!("{base} · {name}"))
    } else {
        language.text(crate::service::references::MISSING_REFERENCE).to_owned()
    };
    let label = if available {
        language.format("打开引用的会话 {name}", &[("name", title)])
    } else {
        format!("{title} · {detail}")
    };
    let width = (ui.available_width() * 0.82).clamp(1., 340.);
    let (rect, _) = ui.allocate_exact_size(vec2(width, 58.), egui::Sense::hover());
    let response = ui
        .add_enabled_ui(available, |ui| {
            ui.interact(
                rect,
                ui.make_persistent_id(("message reference", &reference.id)),
                egui::Sense::click(),
            )
        })
        .inner;
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, available, &label));
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let active = available && (response.hovered() || response.has_focus());
        painter.rect_filled(rect, 13, if active { palette.tint } else { palette.soft });
        painter.rect_stroke(
            rect,
            13,
            Stroke::new(
                1.,
                if active {
                    palette.tint_line
                } else {
                    palette.line
                },
            ),
            StrokeKind::Inside,
        );
        let tile = Rect::from_center_size(
            egui::pos2(rect.left() + 28., rect.center().y),
            vec2(34., 34.),
        );
        painter.rect_filled(
            tile,
            9,
            if available {
                palette.accent_soft
            } else {
                palette.paper
            },
        );
        Icon::Chat.paint(
            painter,
            tile.center(),
            if available {
                palette.accent
            } else {
                palette.muted
            },
        );
        let x = tile.right() + 10.;
        let text_width = (rect.right() - x - if available { 32. } else { 12. }).max(1.);
        paint_line(
            ui,
            egui::pos2(x, rect.top() + 11.),
            title,
            14.,
            if available {
                palette.ink
            } else {
                palette.muted
            },
            text_width,
        );
        paint_line(
            ui,
            egui::pos2(x, rect.top() + 32.),
            &detail,
            11.5,
            palette.muted,
            text_width,
        );
        if available {
            Icon::Right.paint(
                painter,
                egui::pos2(rect.right() - 16., rect.center().y),
                palette.accent,
            );
        }
    }
    if available {
        response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(title)
    } else {
        response.on_disabled_hover_text(label)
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
        let routing = reply
            .and_then(|reply| reply.routing.as_ref())
            .or(entry.routing.as_ref());
        self.record_turn(provider, model, routing)
    }

    fn record_turn(
        &mut self,
        provider: Provider,
        model: Option<&str>,
        routing: Option<&crate::routing::TurnRoutingDecision>,
    ) -> Option<ModelChange> {
        if let Some(routing) = routing.filter(|routing| routing.enabled) {
            return self.record(routing.default_provider, routing.default_model.as_deref());
        }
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

    #[test]
    fn routed_turns_compare_the_session_model_in_live_and_saved_messages() {
        let mut models = ConversationModels::default();
        models.record(Provider::Claude, Some("opus"));
        let decision = serde_json::json!({
            "enabled": true, "outcome": "matched",
            "selected_provider": "claude", "selected_model": "haiku",
            "default_provider": "claude", "default_model": "opus",
        });
        let routing = serde_json::from_value(decision.clone()).unwrap();
        assert!(
            models
                .record_turn(Provider::Claude, Some("haiku"), Some(&routing))
                .is_none()
        );

        let mut history: Vec<engine::Message> = serde_json::from_value(serde_json::json!([
            {"role": "user", "text": "Routed prompt", "routing": decision},
            {"role": "assistant", "text": "Reply", "provider": "claude", "model": "haiku"},
        ]))
        .unwrap();
        assert!(models.record_history(&history, 0, Provider::Claude).is_none());
        assert!(models.record_turn(Provider::Claude, Some("opus"), None).is_none());

        history[0].routing.as_mut().unwrap().default_model = Some("sonnet".into());
        assert_eq!(
            models.record_history(&history, 0, Provider::Claude),
            Some(ModelChange {
                from: (Provider::Claude, "opus".into()),
                to: (Provider::Claude, "sonnet".into()),
            })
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
        let response = ui.add(AtomLayout::new((
            provider_logo(ui, routing.selected_provider),
            RichText::new(text).color(color).size(11.5),
        )));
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MasterInstructionKind {
    Dispatch,
    Rework,
    Message,
    Answer,
}

impl MasterInstructionKind {
    fn label_and_color(self, palette: Palette) -> (&'static str, Color32) {
        match self {
            Self::Dispatch => ("Master 派发任务", palette.accent),
            Self::Rework => ("Master 打回返工", palette.approval),
            Self::Message => ("Master 追加指令", palette.accent),
            Self::Answer => ("Master 回复提问", palette.accent),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct MasterInstruction<'a> {
    kind: MasterInstructionKind,
    title: Option<&'a str>,
    body: &'a str,
}

fn parse_master_instruction(role: Role, text: &str) -> Option<MasterInstruction<'_>> {
    if role != Role::User {
        return None;
    }
    let text = text.trim();
    let (marker, rest) = text.split_once('\n').unwrap_or((text, ""));
    let (kind, footer) = match marker.trim_end() {
        "[Naro Dispatched Worker]" => {
            let mut rest = rest;
            let mut title = None;
            while !rest.is_empty() {
                let (line, remaining) = rest.split_once('\n').unwrap_or((rest, ""));
                rest = remaining;
                let line = line.trim_end();
                if line == "=== TASK ===" {
                    break;
                }
                if title.is_none()
                    && let Some(task) = line.strip_prefix("- Task: ")
                {
                    let task = task
                        .strip_suffix("`)")
                        .and_then(|task| task.rsplit_once(" (`"))
                        .map_or(task, |(title, _)| title)
                        .trim();
                    title = Some(task).filter(|title| !title.is_empty());
                }
            }
            return Some(MasterInstruction {
                kind: MasterInstructionKind::Dispatch,
                title,
                body: rest.trim(),
            });
        }
        "[Master 返工要求]" => (
            MasterInstructionKind::Rework,
            "请按上述要求修改，完成后重新调用 naro_worker_done 汇报。",
        ),
        "[Coordinator Message]" => (
            MasterInstructionKind::Message,
            "When finished, report via `naro_worker_done`.",
        ),
        "[Coordinator Answer to your question]" => (
            MasterInstructionKind::Answer,
            "Continue your task and report via `naro_worker_done` when finished.",
        ),
        _ => return None,
    };
    let rest = rest.trim();
    let (body, last_line) = rest.rsplit_once('\n').unwrap_or(("", rest));
    Some(MasterInstruction {
        kind,
        title: None,
        body: if last_line == footer {
            body.trim_end()
        } else {
            rest
        },
    })
}

fn render_master_instruction(ui: &mut Ui, instruction: &MasterInstruction<'_>) {
    let palette = Palette::of(ui);
    let language = Language::in_ui(ui);
    let (label, color) = instruction.kind.label_and_color(palette);
    egui::Frame::new()
        .fill(palette.soft)
        .stroke(Stroke::new(1., palette.line))
        .corner_radius(10)
        .inner_margin(Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.take_available_width();
            ui.spacing_mut().item_spacing.y = 4.;
            ui.label(
                RichText::new(language.text("Master → 成员"))
                    .size(12.)
                    .strong()
                    .color(palette.muted),
            );
            if let Some(title) = instruction.title {
                ui.add(
                    Label::new(RichText::new(title).size(13.).strong().color(palette.ink)).wrap(),
                );
            }
            let summary = |ui: &mut Ui| {
                super::teams::status_pill(
                    ui,
                    language.text(label),
                    color.gamma_multiply(0.13),
                    color,
                )
            };
            let Some(preview) = instruction.body.lines().next() else {
                summary(ui);
                return;
            };
            let id = ui.make_persistent_id("master instruction");
            let mut clicked = false;
            let mut header = egui::collapsing_header::CollapsingState::load_with_default_open(
                ui.ctx(),
                id,
                false,
            )
            .show_header(ui, |ui| {
                let row = ui.horizontal(summary).response;
                clicked = ui
                    .interact(row.rect, id.with("summary"), egui::Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked();
            });
            if clicked {
                header.toggle();
            }
            let expanded = header.is_open();
            let _ = header.body_unindented(|ui| {
                ui.add(
                    Label::new(RichText::new(instruction.body).size(12.).color(palette.ink))
                        .wrap()
                        .selectable(true),
                );
            });
            if !expanded {
                ui.add(
                    Label::new(RichText::new(preview).size(12.).color(palette.muted)).truncate(),
                );
            }
        });
}

#[cfg(test)]
mod master_instruction_tests {
    use super::*;
    use crate::engine::Message;
    use crate::orchestration::prompts::worker_preamble;

    fn dispatch(task_id: &str, body: &str) -> String {
        let preamble = worker_preamble(task_id, "disp_test", "修复桌面（第二轮）", None, None);
        format!("{preamble}\n\n=== 角色设定 ===\n角色内部约束\n\n=== TASK ===\n{body}")
    }

    #[test]
    fn parses_dispatch_and_keeps_the_original_task_locatable() {
        let text = dispatch("task_123", "修复消息布局\n运行测试\n").replace('\n', "\r\n");
        assert_eq!(
            parse_master_instruction(Role::User, &text),
            Some(MasterInstruction {
                kind: MasterInstructionKind::Dispatch,
                title: Some("修复桌面（第二轮）"),
                body: "修复消息布局\r\n运行测试",
            }),
        );
        let transcript = [
            Message::new(Role::User, dispatch("task_456", "另一轮任务")),
            Message::new(Role::User, text),
        ];
        assert_eq!(
            find_task_message_index(&transcript, "task_123", "修复桌面（第二轮）"),
            Some(1),
        );
    }

    #[test]
    fn parses_master_rework() {
        let text = "[Master 返工要求]\n补测窄窗口。\n\n请按上述要求修改，完成后重新调用 naro_worker_done 汇报。\n";
        assert_eq!(
            parse_master_instruction(Role::User, text),
            Some(MasterInstruction {
                kind: MasterInstructionKind::Rework,
                title: None,
                body: "补测窄窗口。",
            }),
        );
    }

    #[test]
    fn parses_coordinator_message_and_only_removes_the_final_footer() {
        let text = "[Coordinator Message]\nWhen finished, report via `naro_worker_done`.\n保留上一行引用。\n\nWhen finished, report via `naro_worker_done`.";
        assert_eq!(
            parse_master_instruction(Role::User, text),
            Some(MasterInstruction {
                kind: MasterInstructionKind::Message,
                title: None,
                body: "When finished, report via `naro_worker_done`.\n保留上一行引用。",
            }),
        );
        assert!(parse_master_instruction(Role::Assistant, text).is_none());
        assert!(parse_master_instruction(Role::User, &format!("引用：{text}")).is_none());
    }

    #[test]
    fn parses_coordinator_answer() {
        let text = "[Coordinator Answer to your question]\n可以复用现有组件。\n\nContinue your task and report via `naro_worker_done` when finished.";
        assert_eq!(
            parse_master_instruction(Role::User, text),
            Some(MasterInstruction {
                kind: MasterInstructionKind::Answer,
                title: None,
                body: "可以复用现有组件。",
            }),
        );
    }

    #[test]
    fn master_instruction_card_expands_without_revealing_the_protocol() {
        let ctx = egui::Context::default();
        setup(&ctx);
        ctx.style_mut(|style| style.animation_time = 0.);
        let text = dispatch("task_123", "首行摘要\n完整任务说明");
        let draw = |events| {
            ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        render_prompt_with_delivery(ui, &text, None);
                        render_prompt(ui, "用户直接输入");
                    });
                },
            )
            .shapes
            .into_iter()
            .filter_map(|shape| match shape.shape {
                egui::Shape::Text(text) => Some((text.galley.text().to_owned(), text.pos)),
                _ => None,
            })
            .collect::<HashMap<_, _>>()
        };
        let compact = draw(Vec::new());
        assert!(compact.contains_key("修复桌面（第二轮）"));
        assert!(compact.contains_key("首行摘要"));
        assert!(!compact.contains_key("完整任务说明"));
        assert!(compact["Master → 成员"].x < compact["用户直接输入"].x);
        let pos = compact["Master 派发任务"] + vec2(2., 3.);
        let click = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        draw(vec![egui::Event::PointerMoved(pos), click(true)]);
        draw(vec![click(false)]);
        let expanded = draw(Vec::new());
        assert!(expanded.contains_key("首行摘要\n完整任务说明"));
        for marker in [
            "[Naro Dispatched Worker]",
            "task_123",
            "Dispatch ID",
            "Workspace",
            "Worker Protocol",
            "After Calling",
            "角色内部约束",
            "=== TASK ===",
        ] {
            assert!(
                !expanded.keys().any(|text| text.contains(marker)),
                "{marker}"
            );
        }
    }
}

const WORKER_WAKE_MARKER: &str = "[Naro Orchestration Wake — Incoming Worker Updates]";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WorkerWakeKind {
    Completed,
    Failed,
    Question,
    Escalation,
    PlanRejected,
    Intervention,
    Timeout,
    Update,
}

impl WorkerWakeKind {
    fn label_and_color(self, palette: Palette) -> (&'static str, Color32) {
        match self {
            Self::Completed => ("已完成", palette.online),
            Self::Failed => ("执行失败", palette.danger),
            Self::Question => ("成员提问", palette.approval),
            Self::Escalation => ("异常上报", palette.warn),
            Self::PlanRejected => ("方案驳回", palette.warn),
            Self::Intervention => ("用户插话", palette.accent),
            Self::Timeout => ("超时提醒", palette.warn),
            Self::Update => ("成员动态", palette.muted),
        }
    }
}

struct WorkerWakeItem {
    kind: WorkerWakeKind,
    title: String,
    member: Option<String>,
    body: String,
    files: Vec<String>,
    branch: Option<String>,
}

#[derive(Default)]
struct WorkerWakeReport {
    items: Vec<WorkerWakeItem>,
    ready: Vec<String>,
}

fn wake_plain_text(text: &str) -> String {
    use pulldown_cmark::{Event, Parser};
    let text = text.trim();
    let mut plain = String::new();
    for event in Parser::new(text) {
        match event {
            Event::Text(text) | Event::Code(text) => plain.push_str(&text),
            Event::SoftBreak | Event::HardBreak => plain.push(' '),
            _ => {}
        }
    }
    plain
}

fn wake_item_header(line: &str) -> Option<WorkerWakeItem> {
    let (kind, subject) = line.strip_prefix("### [")?.split_once("] ")?;
    let (subject, _) = subject.strip_suffix("`)")?.rsplit_once(" (`")?;
    let kind = match kind.split(" (").next()? {
        "WORKER DONE" if subject.starts_with("Failed:") => WorkerWakeKind::Failed,
        "WORKER DONE" => WorkerWakeKind::Completed,
        "WORKER QUESTION" => WorkerWakeKind::Question,
        "WORKER ESCALATION" if subject.starts_with("Worker exited with error:") => {
            WorkerWakeKind::Failed
        }
        "WORKER ESCALATION" => WorkerWakeKind::Escalation,
        "PLAN REJECTED" => WorkerWakeKind::PlanRejected,
        "USER INTERVENTION" => WorkerWakeKind::Intervention,
        "WATCHDOG ALERT" => WorkerWakeKind::Timeout,
        _ => WorkerWakeKind::Update,
    };
    let title = [
        "Completed:",
        "Failed:",
        "Question from ",
        "Worker exited with error:",
        "用户插话更新：",
        "静默巡检提醒：",
    ]
    .iter()
    .find_map(|prefix| subject.strip_prefix(prefix))
    .or_else(|| {
        subject
            .strip_prefix("Blocked (")?
            .rsplit_once("):")
            .map(|(title, _)| title)
    })
    .unwrap_or(subject);
    Some(WorkerWakeItem {
        kind,
        title: wake_plain_text(title),
        member: None,
        body: String::new(),
        files: Vec::new(),
        branch: None,
    })
}

fn wake_member_name(text: &str) -> Option<String> {
    let name = text
        .rsplit_once(" (`")
        .map_or(text, |(name, _)| name)
        .trim();
    if name.is_empty()
        || name == "unknown member"
        || name.starts_with("dispatch:")
        || name.starts_with("member_")
        || name.starts_with("disp_")
    {
        return None;
    }
    Some(wake_plain_text(name))
}

fn parse_worker_wake(role: Role, text: &str) -> Option<WorkerWakeReport> {
    if role != Role::User {
        return None;
    }
    let content = text.strip_prefix(WORKER_WAKE_MARKER)?;
    let mut report = WorkerWakeReport::default();
    let mut in_ready_tasks = false;
    let mut reading_files = false;
    let mut fence = None;
    for raw in content.lines() {
        let line = raw.trim();
        if let Some(delimiter) = fence {
            if line.starts_with(delimiter) {
                fence = None;
            } else if let Some(item) = report.items.last_mut() {
                item.body.push_str(raw);
                item.body.push('\n');
            }
            continue;
        }
        if line.starts_with("Still running (")
            || line.starts_with("Handle any questions/unblocked tasks above,")
            || line.starts_with("All dispatched workers have now settled.")
        {
            break;
        }
        if let Some(item) = wake_item_header(line) {
            report.items.push(item);
            in_ready_tasks = false;
            reading_files = false;
            continue;
        }
        if line == "### Unblocked Ready DAG Tasks" {
            in_ready_tasks = true;
            continue;
        }
        if in_ready_tasks {
            if let Some((_, title)) = line
                .strip_prefix("- `task_")
                .and_then(|line| line.split_once("`:"))
            {
                report.ready.push(wake_plain_text(title));
            }
            continue;
        }

        let Some(item) = report.items.last_mut() else {
            continue;
        };
        if let Some(delimiter) = ["```", "~~~"]
            .into_iter()
            .find(|prefix| line.starts_with(prefix))
        {
            fence = Some(delimiter);
            continue;
        }
        let bullet = line.strip_prefix("- ").or_else(|| line.strip_prefix("* "));
        if reading_files && !line.is_empty() {
            if let Some(path) = bullet
                .map(|path| path.trim().trim_matches('`'))
                .filter(|path| path.contains('/') || path.contains('.'))
            {
                if !item.files.iter().any(|file| file == path) {
                    item.files.push(path.to_owned());
                }
                continue;
            }
            reading_files = false;
        }
        let field = bullet.unwrap_or(line);
        if let Some((key, value)) = field.split_once([':', '：']) {
            let value = value.trim().trim_start_matches("**").trim();
            match key.trim().trim_matches('*').to_ascii_lowercase().as_str() {
                "成员" => {
                    if item.member.is_none() {
                        item.member = wake_member_name(value);
                    }
                    continue;
                }
                "改动文件" | "files modified" | "worktree changed files" => {
                    reading_files = value.is_empty();
                    for path in value.split(',').map(|path| path.trim().trim_matches('`')) {
                        if !path.is_empty() && !item.files.iter().any(|file| file == path) {
                            item.files.push(path.to_owned());
                        }
                    }
                    continue;
                }
                "worktree 分支" | "worktree branch" => {
                    item.branch = Some(value.trim_matches('`').to_owned());
                    continue;
                }
                "message_id" | "dispatch id" | "dispatch_id" => continue,
                "status" if item.kind == WorkerWakeKind::Failed => continue,
                _ => {}
            }
        }
        if item.kind == WorkerWakeKind::Timeout && line.starts_with("请调用 `naro_member_inspect`")
        {
            continue;
        }
        if let Some((prefix, rest)) = line.split_once("（member_id:")
            && let Some((_, suffix)) = rest.split_once('）')
        {
            if item.member.is_none() {
                item.member = prefix
                    .strip_prefix("成员「")
                    .and_then(|name| name.strip_suffix('」'))
                    .and_then(wake_member_name);
            }
            let prefix = if item.member.is_some() {
                prefix
            } else {
                "成员"
            };
            item.body
                .push_str(&wake_plain_text(&format!("{prefix}{suffix}")));
        } else if let Some(bullet) = bullet {
            item.body.push_str("• ");
            item.body.push_str(&wake_plain_text(bullet));
        } else {
            item.body.push_str(&wake_plain_text(line));
        }
        item.body.push('\n');
    }
    for item in &mut report.items {
        item.body = item.body.trim_matches('\n').to_owned();
    }
    Some(report)
}

fn render_worker_wake(ui: &mut Ui, report: &WorkerWakeReport) {
    let palette = Palette::of(ui);
    let language = Language::in_ui(ui);
    egui::Frame::new()
        .fill(palette.soft)
        .stroke(Stroke::new(1., palette.line))
        .corner_radius(10)
        .inner_margin(Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.take_available_width();
            ui.spacing_mut().item_spacing.y = 4.;
            ui.label(
                RichText::new(language.text("成员汇报 → Master"))
                    .size(12.)
                    .strong()
                    .color(palette.muted),
            );
            for (index, item) in report.items.iter().enumerate() {
                if index > 0 {
                    ui.separator();
                }
                let id = ui.make_persistent_id(("worker wake report", index));
                let mut clicked = false;
                let mut header = egui::collapsing_header::CollapsingState::load_with_default_open(
                    ui.ctx(),
                    id,
                    false,
                )
                .show_header(ui, |ui| {
                    let member = item
                        .member
                        .as_deref()
                        .unwrap_or_else(|| language.text("成员"));
                    let (status, color) = item.kind.label_and_color(palette);
                    let text = if matches!(
                        item.kind,
                        WorkerWakeKind::Completed | WorkerWakeKind::Failed
                    ) || !item.files.is_empty()
                    {
                        language.format(
                            "已更改 {count} 个文件",
                            &[("count", &item.files.len().to_string())],
                        )
                    } else {
                        String::new()
                    };
                    let row = ui
                        .horizontal_wrapped(|ui| {
                            ui.label(RichText::new(member).strong().size(12.).color(palette.ink));
                            super::teams::status_pill(
                                ui,
                                language.text(status),
                                color.gamma_multiply(0.13),
                                color,
                            );
                            if !text.is_empty() {
                                ui.label(RichText::new(text).size(11.).color(palette.muted));
                            }
                        })
                        .response;
                    clicked = ui
                        .interact(row.rect, id.with("summary"), egui::Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked();
                });
                if clicked {
                    header.toggle();
                }
                let expanded = header.is_open();
                let _ = header.body_unindented(|ui| {
                    if !item.title.is_empty() {
                        ui.add(
                            Label::new(
                                RichText::new(&item.title)
                                    .size(13.)
                                    .strong()
                                    .color(palette.ink),
                            )
                            .wrap(),
                        );
                    }
                    if !item.body.is_empty() {
                        ui.add(
                            Label::new(RichText::new(&item.body).size(12.).color(palette.ink))
                                .wrap()
                                .selectable(true),
                        );
                    }
                    if let Some(branch) = &item.branch {
                        let label =
                            language.format("Worktree 分支：{branch}", &[("branch", branch)]);
                        ui.add(
                            Label::new(RichText::new(label).size(11.).color(palette.muted)).wrap(),
                        );
                    }
                    if !item.files.is_empty() {
                        ui.label(
                            RichText::new(language.text("改动文件"))
                                .size(12.)
                                .strong()
                                .color(palette.ink),
                        );
                        for path in &item.files {
                            ui.add(
                                Label::new(
                                    RichText::new(path).monospace().size(11.).color(palette.ink),
                                )
                                .wrap()
                                .selectable(true),
                            );
                        }
                    }
                });
                if !expanded {
                    if !item.title.is_empty() {
                        ui.add(
                            Label::new(
                                RichText::new(&item.title)
                                    .size(13.)
                                    .strong()
                                    .color(palette.ink),
                            )
                            .truncate(),
                        );
                    }
                    if let Some(summary) = item.body.lines().find(|line| !line.trim().is_empty()) {
                        ui.add(
                            Label::new(RichText::new(summary).size(12.).color(palette.muted))
                                .truncate(),
                        );
                    }
                }
            }
            if !report.ready.is_empty() {
                let label =
                    language.format("已解锁：{tasks}", &[("tasks", &report.ready.join("、"))]);
                ui.add(Label::new(RichText::new(label).size(11.).color(palette.muted)).wrap());
            }
        });
}

#[cfg(test)]
mod worker_wake_tests {
    use super::*;

    #[test]
    fn worker_wake_renders_compact_then_reveals_delivery() {
        let ctx = egui::Context::default();
        setup(&ctx);
        ctx.style_mut(|style| style.animation_time = 0.);
        let text = format!(
            "{WORKER_WAKE_MARKER}\n\n### [WORKER DONE] Completed: 布局修复 (`dispatch:disp_fe`)\n- 成员: 前端开发 (`member_fe`)\n首行摘要\n完整验证结果\n\nFiles modified: src/front.rs"
        );
        let draw = |events| {
            ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| render_prompt(ui, &text));
                },
            )
        };
        let visible_text = |output: &egui::FullOutput| -> Vec<(String, egui::Pos2)> {
            output
                .shapes
                .iter()
                .filter_map(|shape| {
                    if let egui::Shape::Text(text) = &shape.shape {
                        Some((text.galley.text().to_owned(), text.pos + vec2(2., 3.)))
                    } else {
                        None
                    }
                })
                .collect()
        };
        let compact = visible_text(&draw(Vec::new()));
        let header = compact
            .iter()
            .find(|(text, _)| text == "前端开发")
            .unwrap()
            .1;
        assert!(compact.iter().any(|(text, _)| text == "成员汇报 → Master"));
        assert!(compact.iter().any(|(text, _)| text == "首行摘要"));
        assert!(
            !compact
                .iter()
                .any(|(text, _)| text.contains("src/front.rs"))
        );
        let click = |pressed| egui::Event::PointerButton {
            pos: header,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        draw(vec![egui::Event::PointerMoved(header), click(true)]);
        draw(vec![click(false)]);
        let expanded = visible_text(&draw(Vec::new()));
        assert!(
            expanded
                .iter()
                .any(|(text, _)| text.contains("完整验证结果"))
        );
        assert!(expanded.iter().any(|(text, _)| text == "src/front.rs"));
        assert!(
            !expanded
                .iter()
                .any(|(text, _)| text.contains("dispatch:") || text.contains("Files modified:"))
        );
    }

    #[test]
    fn parses_worker_updates_without_prompt_metadata() {
        let text = format!(
            "{WORKER_WAKE_MARKER}\n\n{}",
            r#"### [WORKER DONE] Completed: **布局修复** (`dispatch:disp_fe`)
- 成员: 前端开发 (`member_fe`)
- 改动文件: `src/front.rs`, Cargo.toml
修复 [组织图](https://example.test/) 的布局。

### 验证结果
- **回归通过**

Files modified: src/front.rs
Worktree changed files: Cargo.toml, src/extra.rs
Worktree branch: `work/frontend`

### [WORKER QUESTION (reply with naro_reply)] Question from 任务 B (`dispatch:disp_be`)
- message_id: `msg_test`
- 成员: 后端开发 (`member_be`)
是否保留旧数据？

### Unblocked Ready DAG Tasks
- `task_review`: 联调验收

Still running (1): 修复 [running]
Handle any questions/unblocked tasks above, then end your turn; Naro will wake you when remaining workers finish."#
        );
        let report = parse_worker_wake(Role::User, &text).unwrap();
        assert_eq!(report.items.len(), 2);
        let done = &report.items[0];
        assert_eq!(done.kind, WorkerWakeKind::Completed);
        assert_eq!(done.member.as_deref(), Some("前端开发"));
        assert_eq!(done.title, "布局修复");
        assert_eq!(done.body, "修复 组织图 的布局。\n\n验证结果\n• 回归通过");
        assert_eq!(done.files, ["src/front.rs", "Cargo.toml", "src/extra.rs"]);
        assert_eq!(done.branch.as_deref(), Some("work/frontend"));
        let question = &report.items[1];
        assert_eq!(question.kind, WorkerWakeKind::Question);
        assert_eq!(question.member.as_deref(), Some("后端开发"));
        assert_eq!(question.title, "任务 B");
        assert_eq!(question.body, "是否保留旧数据？");
        assert_eq!(report.ready, ["联调验收"]);
        assert!(parse_worker_wake(Role::Assistant, &text).is_none());
        assert!(parse_worker_wake(Role::User, &format!("引用：{text}")).is_none());
    }

    #[test]
    fn parses_failures_and_legacy_watchdog_messages() {
        let text = format!(
            "{WORKER_WAKE_MARKER}\n\n{}",
            r#"### [WORKER DONE] Failed: 后端联调 (`dispatch:disp_old`)
- 成员: member_old (`member_old`)
超出时间限制。

### [WATCHDOG ALERT (member silent — inspect with naro_member_inspect, then nudge/stop or inform the user)] 静默巡检提醒：同步任务 (`user`)
成员「测试角色」（member_id: `member_qa`，dispatch_id: `disp_qa`）已静默约 120 秒。
最近进展：验证构建

请调用 `naro_member_inspect` 查看该成员的会话与改动详情。

All dispatched workers have now settled. Synthesize outcomes, evidence, modified files, and any blockers concisely for the user."#
        );
        let report = parse_worker_wake(Role::User, &text).unwrap();
        assert_eq!(report.items[0].kind, WorkerWakeKind::Failed);
        assert_eq!(report.items[0].title, "后端联调");
        assert!(report.items[0].member.is_none());
        assert_eq!(report.items[1].kind, WorkerWakeKind::Timeout);
        assert_eq!(report.items[1].member.as_deref(), Some("测试角色"));
        assert_eq!(
            report.items[1].body,
            "成员「测试角色」已静默约 120 秒。\n最近进展：验证构建"
        );
    }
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
    if let Some(instruction) = parse_master_instruction(Role::User, text) {
        render_master_instruction(ui, &instruction);
        return PromptDeliveryAction::None;
    }
    if let Some(report) = parse_worker_wake(Role::User, text) {
        render_worker_wake(ui, &report);
        return PromptDeliveryAction::None;
    }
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
        // Reserve space on the left to right-align the bubble. The frame inherits
        // the horizontal layout, so explicitly stack its body and notice inside it.
        let avail_w = ui.available_width().max(1.);
        let bubble_outer_w = (width + padding.sum().x).min(avail_w);
        let inner_w = (bubble_outer_w - padding.sum().x).max(1.);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.;
            ui.add_space((avail_w - bubble_outer_w).max(0.));
            egui::Frame::new()
                .fill(palette.soft)
                .inner_margin(padding)
                .corner_radius(13)
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.set_width(inner_w);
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
                });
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

#[cfg(test)]
#[test]
fn prompt_delivery_notice_wraps_below_the_message() {
    let ctx = egui::Context::default();
    let body = "A long user message that wraps in a narrow conversation pane. ".repeat(5);
    let body = body.trim_end();
    let output = ctx.run(
        egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(320., 600.))),
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                render_prompt_with_delivery(
                    ui,
                    body,
                    Some(PromptDelivery::Notice {
                        label: "Delivery unconfirmed",
                        detail: Some("DeepSeek Harness · session/prompt · request failed"),
                        failed: true,
                        editable: false,
                        retryable: false,
                    }),
                );
            });
        },
    );
    let text_shape = |text: &str| {
        output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(shape) if shape.galley.text() == text => Some(shape),
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing text: {text}"))
    };
    let message = text_shape(body);
    let notice = text_shape("Delivery unconfirmed · DeepSeek Harness · session/prompt · request failed");
    assert!(notice.pos.y >= message.pos.y + message.galley.size().y);
    assert!((notice.pos.x - message.pos.x).abs() < 1.);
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


fn is_edit_step(step: &Step) -> bool {
    step.kind == StepKind::Tool && step.text.starts_with("已编辑")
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
    let follow_thinking = running.is_some_and(|step| step.kind.is_thinking());
    let edited = steps.clone().any(|step| is_edit_step(step));
    let has_command = steps.clone().any(|step| step.kind == StepKind::Command);
    let only_tools = steps
        .clone()
        .all(|step| is_edit_step(step) || step.kind == StepKind::Tool);
    let summary = match running.map(|step| step.kind) {
        Some(StepKind::Command) => language.text("正在运行命令"),
        Some(StepKind::Tool) => language.text("正在使用工具"),
        Some(StepKind::Reasoning | StepKind::Thinking) => language.text("正在思考"),
        _ if edited && has_command => language.text("编辑了文件运行了命令"),
        _ if edited && only_tools => language.text("编辑了文件"),
        _ if only_commands => language.text("运行了命令"),
        _ if steps.clone().all(|step| step.kind.is_thinking()) => language.text("思考"),
        _ => language.text("工作过程"),
    };
    ui.add_space(4.);
    ui.push_id("work summary", |ui| {
        let id = ui.id();
        let reset_id = id.with("open work at bottom");
        let mut state =
            egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
        let openness = state.openness(ui.ctx());
        let response = {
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
        };
        if response.clicked() {
            state.toggle(ui);
            if state.is_open() && follow_thinking {
                ui.ctx().data_mut(|data| data.insert_temp(reset_id, true));
            }
        }
        state.show_body_unindented(ui, |ui| {
            let reset = ui.ctx().data_mut(|data| data.remove_temp::<bool>(reset_id)).unwrap_or(false);
            let details = egui::Frame::new()
                .inner_margin(Margin {
                    left: 12,
                    ..Margin::ZERO
                })
                .show(ui, |ui| {
                    render_work_step_details(ui, cache, files, steps, links, follow_thinking, reset);
                });
            let rect = details.response.rect;
            ui.painter().vline(
                rect.left() + 1.,
                rect.y_range(),
                Stroke::new(2., palette.line),
            );
        });
    });
}

fn render_work_step_details<'a>(
    ui: &mut Ui,
    cache: &mut egui_commonmark::CommonMarkCache,
    files: &mut files::FileViewer,
    steps: impl Iterator<Item = &'a Step>,
    links: ReplyFileLinks<'_>,
    follow_thinking: bool,
    reset: bool,
) {
    let palette = Palette::of(ui);
    let language = Language::in_ui(ui);
    ui.set_width(ui.available_width());
    let salt = "work steps";
    let scroll_id = ui.make_persistent_id(egui::Id::new(salt));
    if follow_thinking && reset {
        ui.ctx().data_mut(|data| data.remove::<egui::scroll_area::State>(scroll_id));
    }
    let previous = if follow_thinking {
        egui::scroll_area::State::load(ui.ctx(), scroll_id)
    } else {
        None
    };
    let scroll = egui::ScrollArea::vertical()
        .scroll_source(SCROLL_SOURCE)
        .id_salt(salt)
        .max_height(200.)
        .min_scrolled_height(200.)
        .auto_shrink([false, true])
        .stick_to_bottom(follow_thinking)
        .show(ui, |ui| {
            for step in steps {
                if step.text.is_empty() {
                    continue;
                }
                if step.kind.is_thinking() {
                    ui.push_id(&step.id, |ui| {
                        ui.style_mut().override_font_id = Some(egui::FontId::proportional(13.));
                        render_document(ui, cache, files, &step.text, links);
                    });
                    ui.add_space(4.);
                    continue;
                }
                // Codex-style compact row: icon plus a single truncated line.
                let color = match step.status {
                    StepStatus::Failed => palette.danger,
                    StepStatus::Interrupted => palette.warn,
                    _ => palette.muted,
                };
                let line = step.text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
                let open_id = ui.make_persistent_id(("work step open", &step.id));
                let open = ui.data(|data| data.get_temp::<bool>(open_id)).unwrap_or(false);
                let full_width = ui.available_width();
                let row = ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.;
                    let (icon, _) = ui.allocate_exact_size(vec2(14., 18.), egui::Sense::hover());
                    if is_edit_step(step) {
                        Icon::Pencil.paint(ui.painter(), icon.center(), color);
                    } else {
                        Icon::Terminal.paint(ui.painter(), icon.center(), color);
                    }
                    ui.scope(|ui| {
                        ui.set_width((full_width - 14. - 8. - 24.).max(0.));
                        ui.add(
                            Label::new(RichText::new(line).monospace().size(12.5).color(color))
                                .truncate()
                                .selectable(false),
                        );
                    });
                });
                let row_rect = egui::Rect::from_min_size(
                    row.response.rect.min,
                    vec2(full_width, row.response.rect.height()),
                );
                let response = ui
                    .interact(row_rect, open_id.with("click"), egui::Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                let chevron = egui::pos2(row_rect.right() - 8., row_rect.center().y);
                let flip = if open { -1. } else { 1. };
                ui.painter().add(egui::Shape::line(
                    [vec2(-3.5, -2.), vec2(0., 2.), vec2(3.5, -2.)]
                        .into_iter()
                        .map(|point| chevron + vec2(point.x, point.y * flip))
                        .collect(),
                    Stroke::new(1.3, palette.muted),
                ));                if response.clicked() {
                    ui.data_mut(|data| data.insert_temp(open_id, !open));
                }
                if open {
                    ui.add_space(4.);
                    egui::Frame::new()
                        .fill(palette.soft)
                        .stroke(Stroke::new(1., palette.line))
                        .corner_radius(10)
                        .inner_margin(Margin::symmetric(12, 10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            let title = if is_edit_step(step) { language.text("文件") } else { "Shell".into() };
                            ui.label(RichText::new(title).size(12.).color(palette.muted));
                            ui.add_space(4.);
                            let text = if is_edit_step(step) { step.text.clone() } else { format!("$ {}", step.text) };
                            ui.add(
                                Label::new(RichText::new(text).monospace().size(12.5).color(palette.ink))
                                    .wrap()
                                    .selectable(true),
                            );
                            let (status, status_color) = match step.status {
                                StepStatus::Running => (language.text("进行中"), palette.accent),
                                StepStatus::Complete => (language.text("已完成"), palette.muted),
                                StepStatus::Failed => (language.text("未成功"), palette.danger),
                                StepStatus::Interrupted => (language.text("已中断"), palette.warn),
                            };
                            let status = match step.exit_code {
                                Some(code) if code != 0 => format!("{status} · {code}"),
                                _ => status.to_string(),
                            };
                            ui.add_space(6.);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.label(RichText::new(status).size(12.).color(status_color));
                            });
                        });
                    ui.add_space(4.);
                }
                ui.add_space(2.);
            }
        });
    if !follow_thinking {
        return;
    }
    if previous.map_or(0., |state| state.offset.y) != scroll.state.offset.y {
        ui.ctx().request_repaint();
    }
    let bottom = scroll.content_size.y - scroll.inner_rect.height();
    if bottom - scroll.state.offset.y <= 1. {
        return;
    }
    let size = vec2(28., 28.);
    let rect = Rect::from_min_size(scroll.inner_rect.right_bottom() - vec2(12., 6.) - size, size);
    if !scroll.inner_rect.intersect(ui.clip_rect()).contains_rect(rect) {
        return;
    }
    let label = language.text("回到底部");
    let response = ui
        .interact(rect, scroll.id.with("work scroll to bottom"), egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(label);
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
    let fill = if response.hovered() || response.has_focus() {
        palette.tint
    } else {
        palette.paper
    };
    ui.painter().circle(rect.center(), size.x / 2., fill, Stroke::new(1., palette.line));
    Icon::Down.paint(ui.painter(), rect.center(), palette.ink);
    if response.clicked() {
        let mut state = egui::scroll_area::State::default();
        state.offset.y = bottom;
        state.store(ui.ctx(), scroll.id);
        ui.ctx().request_repaint();
    }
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
                        .scroll_source(SCROLL_SOURCE)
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

struct RoutingReportRow<'a> {
    task: &'a str,
    decision: &'a crate::routing::TurnRoutingDecision,
    client_message_id: Option<uuid::Uuid>,
    running: bool,
    failed: bool,
}

#[derive(Clone, Copy)]
struct RoutingFlowRoute<'a> {
    outcome: crate::routing::RoutingOutcome,
    rule_id: Option<&'a str>,
    rule_label: Option<&'a str>,
    provider: Provider,
    model: Option<&'a str>,
}

impl<'a> RoutingFlowRoute<'a> {
    fn rule_key(self) -> Option<&'a str> {
        use crate::routing::RoutingOutcome;
        match self.outcome {
            RoutingOutcome::Matched | RoutingOutcome::DirectEvent => self.rule_id,
            _ => None,
        }
    }
}

impl RoutingReportRow<'_> {
    fn flow_routes(&self, running: bool) -> impl Iterator<Item = RoutingFlowRoute<'_>> {
        use crate::routing::RoutedTaskStatus;
        let decision = self.decision;
        let single = (decision.tasks.is_empty() && self.running == running && !self.failed)
            .then_some(RoutingFlowRoute {
                outcome: decision.outcome,
                rule_id: decision.rule_id.as_deref(),
                rule_label: decision.rule_label.as_deref(),
                provider: decision.selected_provider,
                model: decision.selected_model.as_deref(),
            });
        let status = if running {
            RoutedTaskStatus::Running
        } else {
            RoutedTaskStatus::Complete
        };
        single
            .into_iter()
            .chain(decision.tasks.iter().filter_map(move |task| {
                (task.status == Some(status)).then_some(RoutingFlowRoute {
                    outcome: task.target.outcome,
                    rule_id: task.target.rule_id.as_deref(),
                    rule_label: task.target.rule_label.as_deref(),
                    provider: task.target.provider,
                    model: task
                        .reported_model
                        .as_deref()
                        .or(task.target.model.as_deref()),
                })
            }))
    }

    fn render(
        &self,
        ui: &mut Ui,
        catalogs: &HashMap<Provider, ModelCatalog>,
        session: Option<&str>,
        index: usize,
    ) {
        use crate::routing::{RoutedTaskStatus, RoutingOutcome};

        let palette = Palette::of(ui);
        let language = Language::in_ui(ui);
        let task_count = self.decision.tasks.len();
        let (status, color) = if self.running {
            ("执行中", palette.accent)
        } else if self.failed {
            ("失败", palette.warn)
        } else if task_count > 0
            || matches!(
                self.decision.outcome,
                RoutingOutcome::Matched | RoutingOutcome::DirectEvent
            )
        {
            ("已完成", palette.online)
        } else {
            ("已回退", palette.muted)
        };
        let summary = if task_count > 0 {
            language.format("{count} 个子任务", &[("count", &task_count.to_string())])
        } else {
            let rule = routing_rule_short_label(self.decision);
            let target = format_routing_target(catalogs, self.decision);
            format!("{rule} → {target}")
        };
        let timing = self
            .decision
            .classifier_duration_ms
            .map(|ms| format!(" · {:.1}s", ms as f64 / 1000.0))
            .unwrap_or_default();
        let header = |ui: &mut Ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(format!("#{}", index + 1))
                        .size(11.5)
                        .color(palette.muted),
                );
                ui.label(
                    RichText::new(language.text(status))
                        .size(11.5)
                        .strong()
                        .color(color),
                );
                let mut summary_atoms = Atoms::default();
                if task_count == 0 {
                    summary_atoms.push_right(provider_logo(ui, self.decision.selected_provider));
                }
                summary_atoms.push_right(
                    RichText::new(format!("{summary}{timing}"))
                        .size(11.5)
                        .color(palette.muted),
                );
                ui.add(AtomLayout::new(summary_atoms));
            })
            .response
        };
        if task_count == 0 {
            header(ui);
            return;
        }
        let fallback_index = self.client_message_id.is_none().then_some(index);
        let id = egui::Id::new((
            "routing-question",
            session,
            self.client_message_id,
            fallback_index,
        ));
        let mut clicked = false;
        let mut disclosure =
            egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true)
                .show_header(ui, |ui| {
                    let rect = header(ui).rect;
                    clicked = ui
                        .interact(rect, id.with("header"), egui::Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(self.task)
                        .clicked();
                });
        if clicked {
            disclosure.toggle();
        }
        disclosure.body(|ui| {
            for (index, task) in self.decision.tasks.iter().enumerate() {
                let (status, color) = match task.status {
                    Some(RoutedTaskStatus::Running) => ("执行中", palette.accent),
                    Some(RoutedTaskStatus::Complete) => ("已完成", palette.online),
                    Some(RoutedTaskStatus::Failed) => ("失败", palette.warn),
                    Some(RoutedTaskStatus::Interrupted) => ("已停止", palette.muted),
                    Some(RoutedTaskStatus::Blocked) => ("前置任务未完成", palette.warn),
                    None => ("待执行", palette.muted),
                };
                let route = task
                    .target
                    .rule_label
                    .as_deref()
                    .unwrap_or(language.text("默认模型"));
                let provider = task.target.provider;
                let model = model_display_for_provider(
                    catalogs,
                    provider,
                    task.reported_model
                        .as_deref()
                        .or(task.target.model.as_deref()),
                );
                let excerpt = engine::short(&task.task, 100);
                let number = index + 1;
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(language.text(status)).size(11.5).color(color));
                    ui.add(AtomLayout::new((
                        provider_logo(ui, provider),
                        RichText::new(format!(
                            "#{number} {excerpt} · {route} → {} · {model}",
                            provider.label(),
                        ))
                        .size(11.5)
                        .color(palette.muted),
                    )))
                    .on_hover_text(task.target.fallback_reason.as_deref().unwrap_or(&task.task));
                    if !task.depends_on.is_empty() {
                        let dependencies = task
                            .depends_on
                            .iter()
                            .map(|number| format!("#{number}"))
                            .collect::<Vec<_>>()
                            .join(", ");
                        ui.label(
                            RichText::new(format!("{} {dependencies}", language.text("依赖")))
                                .size(11.5)
                                .color(palette.muted),
                        );
                    }
                });
            }
        });
    }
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
    pub(super) fn has_routing_monitor(&self) -> bool {
        self.effective_routing_group().is_some() || self.routing_turns().next().is_some()
    }

    pub(super) fn render_routing_monitor(&self, ui: &mut Ui) {
        let active_group = self.effective_routing_group();
        let report_rows: Vec<_> = self.routing_turns().collect();
        if active_group.is_none() && report_rows.is_empty() {
            return;
        }
        let palette = Palette::of(ui);
        let language = Language::in_ui(ui);
        let is_classifying = self.is_routing_active()
            && (self.view.submission.is_some()
                || self.view.snapshot.as_ref().is_some_and(|s| {
                    s.status == Status::Running && s.activity == "正在判断任务路由"
                }));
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
            .map(|group| group.name.as_str())
            .or_else(|| latest_turn.and_then(|turn| turn.decision.group_name.as_deref()))
            .unwrap_or(language.text("路由组"));
        let scope_tag = language.text(match (self.view.routing_mode, active_group.is_some()) {
            (crate::routing::SessionRoutingMode::Group, true) => "本会话",
            (crate::routing::SessionRoutingMode::Inherit, true) => "全局",
            (crate::routing::SessionRoutingMode::Off, _) => "已关闭",
            _ => "历史",
        });
        let active_task_text = if is_classifying {
            self.view
                .outgoing
                .last()
                .map(|outgoing| outgoing.draft.text.as_str())
                .or_else(|| {
                    self.view.snapshot.as_ref().map(|s| {
                        s.follow_ups
                            .last()
                            .map_or(s.prompt.as_str(), |follow_up| follow_up.prompt.as_str())
                    })
                })
                .unwrap_or_default()
        } else if let Some(row) = active_running_turn.or(latest_turn) {
            row.task
        } else {
            ""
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
                    let scope_label = ui.painter().layout_no_wrap(
                        scope_tag.to_owned(),
                        FontId::proportional(10.5),
                        palette.muted,
                    );
                    let scope_width = scope_label.size().x + 14. + ui.spacing().item_spacing.x;
                    ui.scope(|ui| {
                        ui.set_max_width((ui.available_width() - scope_width).max(1.));
                        ui.add(
                            Label::new(
                                RichText::new(group_name)
                                    .size(12.5)
                                    .strong()
                                    .color(palette.ink),
                            )
                            .truncate(),
                        )
                        .on_hover_text(group_name);
                    });
                    egui::Frame::new()
                        .fill(palette.soft)
                        .corner_radius(10)
                        .inner_margin(Margin::symmetric(7, 1))
                        .show(ui, |ui| ui.label(scope_label));
                });

                ui.add_space(8.);
                self.render_magpie_flow_diagram(
                    ui,
                    active_group,
                    group_name,
                    phase,
                    active_task_text,
                    active_running_turn.or(latest_turn),
                    &report_rows,
                );

                if !report_rows.is_empty() {
                    ui.add_space(8.);
                    ui.separator();
                    ui.add_space(6.);
                    let session = self.view.id.as_deref().or_else(|| {
                        self.view.snapshot.as_ref().map(|snap| snap.run.conversation_id.as_str())
                    });
                    for (index, row) in report_rows
                        .iter()
                        .enumerate()
                        .skip(report_rows.len().saturating_sub(6))
                    {
                        row.render(ui, &self.models, session, index);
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
        current_turn: Option<&RoutingReportRow<'_>>,
        report_rows: &[RoutingReportRow<'_>],
    ) {
        use crate::routing::{RoutedTaskStatus, RoutingOutcome};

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

        struct FlowRow<'a> {
            id: Option<&'a str>,
            model: String,
            provider: Provider,
            trigger_label: String,
            active_count: usize,
            completed_hits: usize,
        }

        let active_routes: Vec<_> = current_turn
            .filter(|_| {
                !matches!(
                    phase,
                    RoutingFlowPhase::Idle | RoutingFlowPhase::Classifying
                )
            })
            .into_iter()
            .flat_map(|row| row.flow_routes(row.running))
            .collect();
        let completed_routes: Vec<_> = report_rows
            .iter()
            .flat_map(|row| row.flow_routes(false))
            .collect();
        let active_task = if active_routes.len() == 1 {
            current_turn
                .and_then(|row| {
                    row.decision
                        .tasks
                        .iter()
                        .find(|task| task.status == Some(RoutedTaskStatus::Running))
                })
                .map_or(active_task, |task| task.task.as_str())
        } else {
            active_task
        };

        let make_row = |id, provider, model, trigger_label| {
            let mut routes = active_routes.iter().filter(|route| route.rule_key() == id);
            let first = routes.next();
            let (provider, model) =
                first.map_or((provider, model), |route| (route.provider, route.model));
            FlowRow {
                id,
                model: model_display_for_provider(&self.models, provider, model),
                provider,
                trigger_label,
                active_count: usize::from(first.is_some()) + routes.count(),
                completed_hits: completed_routes
                    .iter()
                    .filter(|route| route.rule_key() == id)
                    .count(),
            }
        };
        let mut rows = vec![make_row(
            None,
            default_provider,
            Some(&default_model),
            "默认 · 规则都不匹配时用它".into(),
        )];

        if let Some(group) = group {
            for rule in group.rules.iter().filter(|r| r.enabled) {
                let prefix = if rule.kind == crate::routing::RoutingRuleKind::Event {
                    "事件"
                } else {
                    "意图"
                };
                rows.push(make_row(
                    Some(rule.id.as_str()),
                    rule.provider,
                    Some(&rule.model),
                    format!("{prefix} · {}", rule.label),
                ));
            }
        }
        for route in &active_routes {
            let id = route.rule_key();
            if rows.iter().any(|row| row.id == id) {
                continue;
            }
            let prefix = if route.outcome == RoutingOutcome::DirectEvent {
                "事件"
            } else {
                "意图"
            };
            rows.push(make_row(
                id,
                route.provider,
                route.model,
                format!("{prefix} · {}", route.rule_label.unwrap_or("规则")),
            ));
        }

        let avail_w = ui.available_width().max(1.);
        let row_h = 34.;
        let row_gap = 6.;
        let total_rows_h =
            (rows.len() as f32) * row_h + (rows.len().saturating_sub(1) as f32) * row_gap;
        let stacked = avail_w < 560.;
        let narrow = avail_w < 220.;
        let rows_top = if narrow { 214. } else { 114. };
        let canvas_h = if stacked {
            rows_top + total_rows_h + 12.
        } else {
            total_rows_h.max(108.) + 12.
        };

        let (canvas_rect, _) =
            ui.allocate_exact_size(vec2(avail_w, canvas_h), egui::Sense::hover());
        let painter = ui.painter_at(canvas_rect);

        let (src_rect, hub_rect, row_rects) = if stacked {
            let gap1 = 28.;
            let center_x = canvas_rect.center().x;
            let top = canvas_rect.top();
            let (node_w, source, hub) = if narrow {
                let width = (avail_w - 8.).clamp(1., 160.);
                (
                    width,
                    egui::pos2(center_x, top + 46.),
                    egui::pos2(center_x, top + 148.),
                )
            } else {
                let width = ((avail_w - gap1) * 0.5).min(160.);
                let offset = (width + gap1) * 0.5;
                (
                    width,
                    egui::pos2(center_x - offset, top + 50.),
                    egui::pos2(center_x + offset, top + 50.),
                )
            };
            let src = Rect::from_center_size(source, vec2(node_w, 82.));
            let hub = Rect::from_center_size(hub, vec2(node_w, 92.));
            let row_inset = (avail_w * 0.14).min(18.);
            let right_x = canvas_rect.left() + row_inset;
            let right_w = avail_w - row_inset;
            let rects: Vec<Rect> = (0..rows.len())
                .map(|i| {
                    let y = top + rows_top + (i as f32) * (row_h + row_gap);
                    Rect::from_min_size(egui::pos2(right_x, y), vec2(right_w, row_h))
                })
                .collect();
            (src, hub, rects)
        } else {
            let left_w = (avail_w * 0.15).clamp(96., 116.);
            let gap1 = (avail_w * 0.04).clamp(22., 32.);
            let hub_w = (avail_w * 0.18).clamp(112., 132.);
            let gap2 = (avail_w * 0.05).clamp(24., 36.);
            let right_x = canvas_rect.left() + left_w + gap1 + hub_w + gap2;
            let right_w = (canvas_rect.right() - right_x).max(160.);
            let mid_y = canvas_rect.center().y;
            let src = Rect::from_center_size(
                egui::pos2(canvas_rect.left() + left_w / 2., mid_y),
                vec2(left_w, 82.),
            );
            let hub = Rect::from_center_size(
                egui::pos2(canvas_rect.left() + left_w + gap1 + hub_w / 2., mid_y),
                vec2(hub_w, 94.),
            );
            let rows_top = canvas_rect.center().y - total_rows_h / 2.;
            let rects: Vec<Rect> = (0..rows.len())
                .map(|i| {
                    let y = rows_top + (i as f32) * (row_h + row_gap);
                    Rect::from_min_size(egui::pos2(right_x, y), vec2(right_w, row_h))
                })
                .collect();
            (src, hub, rects)
        };

        let time = ui.input(|i| i.time) as f32;
        let is_live = matches!(
            phase,
            RoutingFlowPhase::Classifying
                | RoutingFlowPhase::Running
                | RoutingFlowPhase::ToolContinuing
        );

        // 1. Draw wire: Source -> Hub
        let (src_out, hub_in) = if narrow {
            (src_rect.center_bottom(), hub_rect.center_top())
        } else {
            (src_rect.right_center(), hub_rect.left_center())
        };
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
        let hub_out = if stacked {
            egui::pos2(hub_rect.center().x, hub_rect.bottom())
        } else {
            egui::pos2(hub_rect.right(), hub_rect.center().y)
        };
        let wires = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.active_count == 0)
            .chain(
                rows.iter()
                    .enumerate()
                    .filter(|(_, row)| row.active_count > 0),
            );
        for (idx, row) in wires {
            let target_in = egui::pos2(row_rects[idx].left(), row_rects[idx].center().y);
            let wire_active = row.active_count > 0;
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
            let compact: String = active_task.split_whitespace().collect::<Vec<_>>().join(" ");
            let galley = layout_single_line(
                ui,
                &compact,
                10.5,
                palette.muted,
                (src_rect.width() - 14.).max(24.),
            );
            let pos = egui::pos2(
                src_rect.center().x - galley.size().x * 0.5,
                src_rect.top() + 64. - galley.size().y * 0.5,
            );
            painter.galley(pos, galley, palette.muted);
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
        {
            let galley = layout_single_line(
                ui,
                group_name,
                11.,
                palette.muted,
                (hub_rect.width() - 16.).max(24.),
            );
            let pos = egui::pos2(
                hub_rect.center().x - galley.size().x * 0.5,
                hub_rect.top() + 42. - galley.size().y * 0.5,
            );
            painter.galley(pos, galley, palette.muted);
        }
        let language = Language::in_ui(ui);
        let active_count = active_routes.len().to_string();
        let split_turn = current_turn.is_some_and(|row| !row.decision.tasks.is_empty());
        let hub_pill = match phase {
            RoutingFlowPhase::Classifying => "分类中…".to_owned(),
            RoutingFlowPhase::Running | RoutingFlowPhase::ToolContinuing
                if active_routes.len() > 1 =>
            {
                language.format("并行 {count} 项", &[("count", &active_count)])
            }
            RoutingFlowPhase::Completed if split_turn => {
                language.format("完成 {count} 项", &[("count", &active_count)])
            }
            RoutingFlowPhase::ToolContinuing => "同轮工具".to_owned(),
            RoutingFlowPhase::Running | RoutingFlowPhase::Completed => active_routes
                .first()
                .map(|route| match route.outcome {
                    crate::routing::RoutingOutcome::DirectEvent => "事件命中".to_owned(),
                    crate::routing::RoutingOutcome::Matched => {
                        let matched_idx = rows
                            .iter()
                            .position(|row| row.id.is_some() && row.active_count > 0)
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
            vec2((hub_rect.width() - 22.).max(64.), 22.),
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
            let active = row.active_count > 0;
            let border = if active {
                Stroke::new(1.5, palette.ink)
            } else {
                Stroke::new(1., palette.line)
            };
            painter.rect(rect, 9., palette.canvas, border, StrokeKind::Inside);

            let dot_center = egui::pos2(rect.left() + 15., rect.center().y);
            if active {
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

            let left_label = format!("{}  {}", row.model, row.provider.label());
            let trigger = if is_live && row.active_count > 1 {
                format!("×{} · {}", row.active_count, row.trigger_label)
            } else if row.completed_hits > 0 {
                format!("{} · ✓{}", row.trigger_label, row.completed_hits)
            } else {
                row.trigger_label.clone()
            };
            let text_color = if active { palette.ink } else { palette.muted };
            let inner_w = (rect.width() - 56.).max(1.);
            let left_galley = layout_single_line(
                ui,
                &left_label,
                12.,
                text_color,
                (inner_w * 0.50).max(1.),
            );
            let right_max_w = (inner_w - left_galley.size().x - 6.).max(1.);
            let right_galley = layout_single_line(ui, &trigger, 11.5, text_color, right_max_w);
            let left_pos = egui::pos2(
                rect.left() + 46.,
                rect.center().y - left_galley.size().y * 0.5,
            );
            let right_pos = egui::pos2(
                rect.right() - 10. - right_galley.size().x,
                rect.center().y - right_galley.size().y * 0.5,
            );
            paint_provider_logo(
                ui,
                row.provider,
                Rect::from_min_size(egui::pos2(rect.left() + 28., rect.center().y - 7.), vec2(14., 14.)),
            );
            painter.galley(left_pos, left_galley, text_color);
            painter.galley(right_pos, right_galley, text_color);
        }
    }

    fn routing_turns(&self) -> impl Iterator<Item = RoutingReportRow<'_>> {
        let snapshot = self.view.snapshot.as_ref();
        let history = self
            .view
            .transcript
            .messages
            .iter()
            .filter_map(move |entry| {
                let decision = entry.routing.as_ref().filter(|decision| decision.enabled)?;
                if entry.role != Role::User
                    || snapshot.is_some_and(|snapshot| snapshot.renders_saved_message(entry))
                {
                    return None;
                }
                Some(RoutingReportRow {
                    task: &entry.text,
                    decision,
                    client_message_id: entry.client_message_id,
                    running: false,
                    failed: false,
                })
            });
        let live = snapshot.into_iter().flat_map(|snapshot| {
            let live_running = snapshot.status == Status::Running;
            let live_failed = snapshot.status == Status::Failed;
            let last_sent_follow_up = snapshot
                .follow_ups
                .iter()
                .rposition(|entry| entry.delivery == Delivery::Sent);
            let has_sent_follow_ups = last_sent_follow_up.is_some();
            let initial = snapshot
                .initial_routing
                .as_ref()
                .or(snapshot
                    .run
                    .routing
                    .as_ref()
                    .filter(|_| !has_sent_follow_ups))
                .filter(|decision| decision.enabled)
                .map(|decision| RoutingReportRow {
                    task: &snapshot.prompt,
                    decision,
                    client_message_id: snapshot.run.client_message_id,
                    running: live_running && !has_sent_follow_ups,
                    failed: live_failed && !has_sent_follow_ups,
                });
            let follow_ups =
                snapshot
                    .follow_ups
                    .iter()
                    .enumerate()
                    .filter_map(move |(index, entry)| {
                        let decision =
                            entry.routing.as_ref().filter(|decision| decision.enabled)?;
                        let is_last_sent = Some(index) == last_sent_follow_up;
                        Some(RoutingReportRow {
                            task: &entry.prompt,
                            decision,
                            client_message_id: entry.client_message_id,
                            running: live_running && is_last_sent,
                            failed: live_failed && is_last_sent,
                        })
                    });
            initial.into_iter().chain(follow_ups)
        });
        history.chain(live)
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

pub(super) fn layout_single_line(
    ui: &Ui,
    text: &str,
    size: f32,
    color: Color32,
    max_width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::single_section(
        text.to_owned(),
        egui::TextFormat::simple(egui::FontId::proportional(size), color),
    );
    job.wrap = egui::text::TextWrapping {
        max_width: max_width.max(1.),
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    ui.painter().layout_job(job)
}

fn single_line_activity(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn render_member_run_footer(ui: &mut Ui, member: &MemberPaneState, snapshot: &Snapshot) {
    let live = member.live_snapshot().is_some();
    // The dispatch can settle before the provider turn does. Keep rendering the
    // cached reply, but don't show its running footer or stale input requests.
    if !live && snapshot.status == Status::Running {
        return;
    }
    let language = Language::in_ui(ui);
    let palette = Palette::of(ui);
    let activity = match snapshot.status {
        Status::Running if snapshot.activity.is_empty() => Some("正在回复"),
        Status::Running => Some(snapshot.activity.as_str()),
        Status::Stopped => Some("已停止"),
        _ => None,
    };
    render_run_activity(
        ui,
        language,
        palette,
        snapshot.status == Status::Running,
        activity,
        snapshot.turn_elapsed_ms,
    );
    if !initial_delivery_unconfirmed(snapshot)
        && let Some(error) = &snapshot.error
    {
        ui.label(RichText::new(language.text(error)).color(palette.warn));
    }
    if live && (snapshot.approval.is_some() || snapshot.question.is_some()) {
        ui.label(
            RichText::new(language.text("该成员等待审批或回答"))
                .color(palette.approval)
                .size(12.),
        );
    }
}

fn render_run_activity(
    ui: &mut Ui,
    language: Language,
    palette: Palette,
    running: bool,
    activity: Option<&str>,
    elapsed_ms: Option<u64>,
) {
    if !running && activity.is_none() && elapsed_ms.is_none() {
        return;
    }
    ui.horizontal_top(|ui| {
        if running {
            ui.vertical(|ui| {
                ui.add_space(2.);
                run_indicator::show(ui, 14.);
            });
        }
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.;
            if let Some(activity) = activity {
                let text = single_line_activity(&language.text(activity));
                let response = ui.add(
                    Label::new(RichText::new(&text).color(palette.muted).size(13.)).truncate(),
                );
                if response.hovered() && !text.is_empty() {
                    response.on_hover_text(text);
                }
            }
            if let Some(elapsed_ms) = elapsed_ms {
                ui.add(
                    Label::new(
                        RichText::new(language.elapsed(elapsed_ms / 1000, running))
                            .color(palette.muted)
                            .size(13.),
                    )
                    .truncate(),
                );
            }
        });
    });
}

#[cfg(test)]
mod routing_flow_tests {
    use super::*;
    use crate::routing::TurnRoutingDecision;
    use serde_json::{Value, json};

    fn decision(tasks: Vec<Value>) -> TurnRoutingDecision {
        serde_json::from_value(json!({
            "enabled": true, "outcome": "matched", "rule_id": "review",
            "selected_provider": "codex", "selected_model": "sol",
            "default_provider": "codex", "default_model": "terra", "tasks": tasks,
        }))
        .unwrap()
    }

    fn task(rule: &str, text: &str, status: Option<&str>, outcome: &str) -> Value {
        json!({"task": text, "status": status, "outcome": outcome, "rule_id": rule,
               "rule_label": rule, "provider": "codex", "model": "luna"})
    }

    #[test]
    fn routing_flow_keeps_every_running_rule_and_excludes_waiting_tasks() {
        let decision = decision(vec![
            task("web", "Search docs", Some("running"), "matched"),
            task("read", "Read Cargo.toml", Some("running"), "matched"),
            task(
                "unavailable",
                "Fallback",
                Some("running"),
                "target_unavailable",
            ),
            task("review", "Dependent review", None, "matched"),
            task("notes", "Loaded notes", Some("complete"), "matched"),
        ]);
        let row = RoutingReportRow {
            task: "Compound request",
            decision: &decision,
            client_message_id: None,
            running: true,
            failed: false,
        };
        assert_eq!(
            row.flow_routes(true)
                .map(RoutingFlowRoute::rule_key)
                .collect::<Vec<_>>(),
            [Some("web"), Some("read"), None]
        );
        assert_eq!(
            row.flow_routes(false)
                .map(RoutingFlowRoute::rule_key)
                .collect::<Vec<_>>(),
            [Some("notes")]
        );
    }

    #[test]
    fn routing_question_groups_fold_independently_across_status_updates() {
        let ctx = egui::Context::default();
        ctx.style_mut(|style| style.animation_time = 0.);
        let catalogs = HashMap::new();
        let first = decision(vec![task(
            "web",
            "FIRST_RESULT",
            Some("running"),
            "matched",
        )]);
        let second = decision(vec![task(
            "read",
            "SECOND_RESULT",
            Some("complete"),
            "matched",
        )]);
        let render = |events, running| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(700., 300.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        for (index, decision) in [&first, &second].into_iter().enumerate() {
                            RoutingReportRow {
                                task: "Compound request",
                                decision,
                                client_message_id: None,
                                running: running && index == 0,
                                failed: false,
                            }
                            .render(
                                ui,
                                &catalogs,
                                Some("fixture-session"),
                                index,
                            );
                        }
                    });
                },
            )
        };
        let contains = |output: &egui::FullOutput, needle: &str| {
            output.shapes.iter().any(|clipped| {
            matches!(&clipped.shape, egui::Shape::Text(text) if text.galley.text().contains(needle))
        })
        };
        let initial = render(vec![], true);
        assert!(contains(&initial, "FIRST_RESULT") && contains(&initial, "SECOND_RESULT"));
        let header = initial
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) if text.galley.text() == "#1" => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .expect("first question header");
        let click = |pressed| egui::Event::PointerButton {
            pos: header,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        };
        let _ = render(vec![egui::Event::PointerMoved(header), click(true)], true);
        let _ = render(vec![click(false)], true);
        let finished = render(vec![], false);
        assert!(!contains(&finished, "FIRST_RESULT"));
        assert!(contains(&finished, "SECOND_RESULT"));
        assert!(contains(&finished, "1 个子任务"));
        let _ = render(vec![click(true)], false);
        let _ = render(vec![click(false)], false);
        assert!(contains(&render(vec![], false), "FIRST_RESULT"));
    }

    #[test]
    fn run_activity_truncates_to_one_line_and_places_elapsed_on_second_line() {
        let ctx = egui::Context::default();
        let long_activity = "Antigravity · curl.exe -sSL --max-time 10 \"https://raw.githubusercontent.com/lobehub/lobe-icons/master/packages/static-png/light/antigravity.png\"\nsecond line detail";
        let mut container = Rect::NOTHING;
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(420., 240.))),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    // CentralPanel already reserves the full frame. Bound the child instead.
                    ui.scope(|ui| {
                        ui.set_max_width(360.);
                        container = ui.max_rect();
                        let palette = Palette::of(ui);
                        render_run_activity(
                            ui,
                            Language::Chinese,
                            palette,
                            true,
                            Some(long_activity),
                            Some(287_000),
                        );
                    });
                });
            },
        );
        let texts: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) => Some((text.pos, text.galley.clone())),
                _ => None,
            })
            .collect();
        let (activity_pos, activity_galley) = texts
            .iter()
            .find(|(_, galley)| galley.text().contains("curl.exe"))
            .expect("activity label");
        let (elapsed_pos, elapsed_galley) = texts
            .iter()
            .find(|(_, galley)| galley.text().contains("4 分钟 47 秒"))
            .expect("elapsed label");
        assert_eq!(
            activity_galley.rows.len(),
            1,
            "activity text must stay on a single line without wrapping"
        );
        assert!(activity_galley.elided);
        assert!(
            activity_pos.x + activity_galley.size().x <= container.right(),
            "truncated activity at {activity_pos:?} with width {} should stay within {container:?}",
            activity_galley.size().x,
        );
        assert_eq!(elapsed_galley.rows.len(), 1);
        assert!(
            elapsed_pos.y > activity_pos.y + 10.,
            "elapsed time (y={}) should render on the second line below activity (y={})",
            elapsed_pos.y,
            activity_pos.y
        );
    }
}
