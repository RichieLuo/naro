use super::*;
use crate::engine::work::{AgentAction, AgentActivity, AgentDetail};
use std::{
    borrow::{Borrow, Cow},
    time::SystemTime,
};

pub(in crate::desktop) struct AgentInspection {
    agent: Agent,
    detail: Option<AgentDetail>,
    pending: Option<uuid::Uuid>,
    last_request: Option<(Instant, Option<AgentStatus>)>,
    failed: bool,
}

impl AgentInspection {
    pub(super) fn new(agent: Agent) -> Self {
        Self {
            agent,
            detail: None,
            pending: None,
            last_request: None,
            failed: false,
        }
    }

    pub(in crate::desktop) fn receive(
        &mut self,
        request: uuid::Uuid,
        result: Result<AgentDetail, String>,
    ) {
        if self.pending != Some(request) {
            return;
        }
        self.pending = None;
        self.failed = result.is_err();
        if let Ok(detail) = result {
            self.detail = Some(detail);
        }
    }

    fn status(&self) -> Option<AgentStatus> {
        self.agent
            .status
            .or_else(|| self.detail.as_ref().and_then(|detail| detail.agent.status))
    }

    fn request(&mut self, ctx: &egui::Context) -> Option<uuid::Uuid> {
        if self.pending.is_some() {
            return None;
        }
        let status = self.status();
        if let Some((at, previous)) = self.last_request
            && previous == status
        {
            if status != Some(AgentStatus::Running) {
                return None;
            }
            let interval = Duration::from_secs(if self.failed { 5 } else { 2 });
            if let Some(remaining) = interval.checked_sub(at.elapsed()) {
                ctx.request_repaint_after(remaining);
                return None;
            }
        }
        let request = uuid::Uuid::new_v4();
        self.last_request = Some((Instant::now(), status));
        self.pending = Some(request);
        Some(request)
    }

    fn elapsed(&self, ctx: &egui::Context) -> Option<u64> {
        let detail = self.detail.as_ref()?;
        if self.status() == Some(AgentStatus::Running)
            && let Some(started) = detail.started_at
        {
            ctx.request_repaint_after(Duration::from_secs(1));
            let now = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .ok()?;
            return Some(now.as_secs().saturating_sub(started.max(0) as u64));
        }
        detail.elapsed_seconds
    }
}

impl View {
    fn live_agents(&self) -> impl Iterator<Item = &Agent> {
        self.snapshot
            .iter()
            .flat_map(|snapshot| {
                snapshot
                    .follow_ups
                    .iter()
                    .rev()
                    .map(|reply| &reply.work)
                    .chain(std::iter::once(&snapshot.work))
            })
            .flat_map(|work| &work.agents)
    }

    pub(super) fn agents(&self) -> Vec<Agent> {
        let history = self
            .transcript
            .messages
            .iter()
            .rev()
            .flat_map(|message| &message.work.agents);
        merge_agents(
            self.live_agents()
                .chain(self.transcript.agents.iter().flatten())
                .chain(history),
        )
    }

    fn composer_agent_roster(&self) -> Vec<Agent> {
        if self.provider == Provider::Codex {
            return self.transcript.agents.as_ref().map_or_else(
                || self.agents(),
                |roster| merge_agents(self.live_agents().chain(roster)),
            );
        }
        let live = merge_agents(self.live_agents());
        if !live.is_empty() || self.run.is_some() {
            return live;
        }
        let Some((latest, message)) = self
            .transcript
            .messages
            .iter()
            .enumerate()
            .rev()
            .find(|(_, message)| !message.work.agents.is_empty())
        else {
            return Vec::new();
        };
        let Some(turn_id) = message.turn_id.as_ref() else {
            return message.work.agents.clone();
        };
        merge_agents(
            self.transcript.messages[..=latest]
                .iter()
                .rev()
                .take_while(|message| {
                    message.role == Role::User || message.turn_id.as_ref() == Some(turn_id)
                })
                .flat_map(|message| &message.work.agents),
        )
    }
}

pub(super) fn merge_agents<'a>(agents: impl Iterator<Item = &'a Agent>) -> Vec<Agent> {
    let mut positions = HashMap::new();
    let mut merged: Vec<Agent> = Vec::new();
    for agent in agents {
        let index = *positions.entry(agent.id.as_str()).or_insert_with(|| {
            merged.push(agent.clone());
            merged.len() - 1
        });
        let entry = &mut merged[index];
        if entry.name.is_empty() {
            entry.name.clone_from(&agent.name);
        }
        if entry.description.is_empty() {
            entry.description.clone_from(&agent.description);
        }
        entry.status = entry.status.or(agent.status);
    }
    merged
}

impl Desktop {
    pub(super) fn composer_agents(&mut self, ui: &mut Ui) {
        let agents = self.view.composer_agent_roster();
        if agents.is_empty() {
            return;
        }
        let language = Language::in_ui(ui);
        let name = count_label(language, "{count} 个智能体", agents.len());
        let id = ui.make_persistent_id(("composer agents", self.epoch));
        let active = egui::Popup::is_id_open(ui.ctx(), id);
        let picked = ui
            .with_layout(Layout::top_down(Align::Center), |ui| {
                let button = agent_count_button(ui, &name, active);
                agent_popover(&button, id, egui::RectAlign::TOP, &agents)
            })
            .inner;
        if let Some(agent) = picked {
            self.view.agent_inspection = Some(AgentInspection::new(agent));
        }
        ui.add_space(3.);
    }

    pub(super) fn paint_agent_inspection(&mut self, ctx: &egui::Context) {
        let Some(mut inspection) = self.view.agent_inspection.take() else {
            return;
        };
        if let Some(latest) = self
            .view
            .agents()
            .into_iter()
            .find(|agent| agent.id == inspection.agent.id)
        {
            inspection.agent = latest;
        }
        let has_transcript = self
            .view
            .session
            .as_ref()
            .is_some_and(|s| s.linked_providers.contains(&Provider::Codex))
            || self.view.provider == Provider::Codex;
        if has_transcript
            && let Some(conv_id) = &self.view.id
            && let Some(request) = inspection.request(ctx)
        {
            let conv_id = conv_id.clone();
            let agent_id = inspection.agent.id.clone();
            self.background(ctx, move |workspace| {
                Update::AgentDetail(request, workspace.agent_detail(&conv_id, &agent_id))
            });
        }
        let cwd = self
            .view
            .session
            .as_ref()
            .map_or(self.folder.as_path(), |session| session.cwd.as_path());
        let device = self
            .remote
            .as_ref()
            .map_or(self.gateway.device_name(), |client| client.name());
        let project = cwd.file_name().and_then(|name| name.to_str()).unwrap_or("");
        let subtitle = [project, device]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let palette = Palette::from_context(ctx);
        let screen = ctx.content_rect();
        let modal = egui::Modal::new(egui::Id::new("agent inspection"))
            .frame(popup(palette, Margin::same(20)).corner_radius(18))
            .backdrop_color(palette.backdrop)
            .show(ctx, |ui| {
                let language = Language::in_ui(ui);
                ui.set_width((screen.width() - 72.).clamp(1., 572.));
                let detail = inspection.detail.as_ref();
                let reported = detail.map(|detail| &detail.agent);
                let name = reported
                    .filter(|agent| !agent.name.is_empty())
                    .map(|agent| agent.name.clone())
                    .unwrap_or_else(|| agent_name(language, &inspection.agent, 0));
                let close = ui
                    .horizontal(|ui| {
                        let (badge, _) =
                            ui.allocate_exact_size(vec2(36., 36.), egui::Sense::hover());
                        ui.painter().rect_filled(badge, 10, palette.tint);
                        Icon::Agent.paint(ui.painter(), badge.center(), palette.accent);
                        ui.add_space(4.);
                        ui.allocate_ui_with_layout(
                            vec2((ui.available_width() - 44.).max(1.), 42.),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.add(
                                    Label::new(RichText::new(name).strong().size(17.)).truncate(),
                                );
                                if !subtitle.is_empty() {
                                    ui.add(
                                        Label::new(
                                            RichText::new(&subtitle).size(12.).color(palette.muted),
                                        )
                                        .truncate(),
                                    );
                                }
                            },
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            Icon::Close
                                .button(ui, language.text("关闭"), palette.muted)
                                .clicked()
                        })
                        .inner
                    })
                    .inner;
                ui.add_space(10.);
                let status = inspection.status();
                let (status_label, color) = agent_status(palette, status);
                ui.horizontal(|ui| {
                    if status == Some(AgentStatus::Running) {
                        ui.add(egui::Spinner::new().size(13.).color(color));
                    }
                    ui.label(
                        RichText::new(language.text(status_label))
                            .size(13.)
                            .color(color),
                    );
                    if let Some(elapsed) = inspection.elapsed(ctx) {
                        ui.label(
                            RichText::new(language.elapsed(elapsed, true))
                                .size(13.)
                                .color(palette.muted),
                        );
                    }
                });
                turn_divider(ui);
                ui.add_space(5.);
                let messages = detail.map_or(&[][..], |detail| &detail.messages);
                let height = (screen.height() * 0.52).clamp(180., 460.);
                egui::ScrollArea::vertical()
                    .scroll_source(SCROLL_SOURCE)
                    .id_salt(("agent transcript", &inspection.agent.id))
                    .max_height(height)
                    .min_scrolled_height(height)
                    .stick_to_bottom(true)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let description = reported
                            .filter(|agent| !agent.description.is_empty())
                            .map_or(inspection.agent.description.as_str(), |agent| {
                                &agent.description
                            });
                        if !description.is_empty()
                            && !messages.iter().any(|message| message.role == Role::User)
                        {
                            ui.label(
                                RichText::new(language.text("委派任务"))
                                    .size(12.)
                                    .color(palette.muted),
                            );
                            ui.add(Label::new(description).wrap().selectable(true));
                            ui.add_space(6.);
                        }
                        for (index, message) in messages.iter().enumerate() {
                            ui.push_id(("agent message", index), |ui| {
                                if message.role == Role::User {
                                    render_prompt(ui, &message.text);
                                } else {
                                    let links = ReplyFileLinks::new(
                                        cwd,
                                        self.remote.as_ref(),
                                        &message.work,
                                    );
                                    for step in message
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
                                            links,
                                        );
                                    }
                                    render_reply(
                                        ui,
                                        &mut self.markdown,
                                        &mut self.files,
                                        &message.text,
                                        &message.work,
                                        links,
                                        None,
                                    );
                                }
                            });
                            ui.add_space(10.);
                        }
                        if messages.is_empty() {
                            let label = if !has_transcript {
                                "该引擎未提供智能体对话"
                            } else if inspection.failed {
                                "暂时无法读取智能体对话"
                            } else if inspection.detail.is_none()
                                && (inspection.pending.is_some() || self.view.run.is_some())
                            {
                                "正在读取智能体对话…"
                            } else {
                                "暂无对话记录"
                            };
                            ui.label(RichText::new(language.text(label)).color(palette.muted));
                        }
                    });
                close
            });
        if modal.inner || modal.should_close() {
            self.restore_composer_focus = true;
        } else {
            self.view.agent_inspection = Some(inspection);
        }
    }
}

fn agent_count_button(ui: &mut Ui, name: &str, active: bool) -> egui::Response {
    let palette = Palette::of(ui);
    let painter = ui.painter().clone();
    let surface = painter.add(egui::Shape::Noop);
    let text = if active { palette.accent } else { palette.ink };
    let button = ui
        .scope(|ui| {
            ui.spacing_mut().button_padding = vec2(8., 2.);
            ui.spacing_mut().icon_spacing = 4.;
            ui.spacing_mut().interact_size.y = 26.;
            Button::new((
                Icon::AgentSmall.atom(),
                RichText::new(name).size(12.).color(text),
            ))
            .frame(true)
            .fill(Color32::TRANSPARENT)
            .stroke(Stroke::NONE)
            .min_size(vec2(0., 26.))
            .atom_ui(ui)
        })
        .inner;
    Icon::AgentSmall.paint_in(ui, &button, if active { text } else { palette.muted });
    let response = button.response;
    response
        .widget_info(|| WidgetInfo::selected(WidgetType::Button, response.enabled(), active, name));

    let dark = ui.visuals().dark_mode;
    let pressed = active || response.is_pointer_button_down_on();
    let rect = response.rect;
    let radius = rect.height() * 0.5;
    let sheen = Color32::from_white_alpha(if dark { 40 } else { 200 });
    let (body, base) = if pressed {
        (
            palette.tint.gamma_multiply(0.90),
            palette.tint_line.gamma_multiply(0.68),
        )
    } else if response.hovered() {
        (
            palette.tint.gamma_multiply(0.67),
            palette.accent_soft.gamma_multiply(0.54),
        )
    } else {
        (
            palette.soft.gamma_multiply(0.52),
            palette.accent_soft.gamma_multiply(0.33),
        )
    };
    let mut mesh = egui::Mesh::default();
    for row in 0..=24 {
        let angle = (row as f32 / 24. - 0.5) * std::f32::consts::PI;
        let y = angle.sin() * radius;
        let inset = (1. - angle.cos()) * radius;
        let t = (y + radius) / rect.height();
        let fill = if t < 0.42 {
            sheen.lerp_to_gamma(body, t / 0.42)
        } else {
            body.lerp_to_gamma(base, (t - 0.42) / 0.58)
        };
        mesh.colored_vertex(egui::pos2(rect.left() + inset, rect.center().y + y), fill);
        mesh.colored_vertex(egui::pos2(rect.right() - inset, rect.center().y + y), fill);
        if row > 0 {
            let start = row * 2;
            mesh.add_triangle(start - 2, start - 1, start);
            mesh.add_triangle(start - 1, start + 1, start);
        }
    }
    let shadow = egui::epaint::Shadow {
        offset: [0, 2],
        blur: 7,
        spread: 0,
        color: palette.shadow,
    };
    painter.set(
        surface,
        egui::Shape::Vec(vec![
            shadow.as_shape(rect, radius).into(),
            egui::Shape::mesh(mesh),
        ]),
    );
    let rim = if response.has_focus() {
        palette.accent
    } else {
        palette.line.gamma_multiply(0.78)
    };
    painter.rect_stroke(rect, radius, Stroke::new(1., rim), StrokeKind::Inside);
    painter.hline(
        (rect.left() + radius)..=(rect.right() - radius),
        rect.top() + 1.5,
        Stroke::new(0.75, sheen),
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn agent_name(language: Language, agent: &Agent, index: usize) -> String {
    if !agent.name.trim().is_empty() {
        agent.name.clone()
    } else if !agent.description.trim().is_empty() {
        agent.description.clone()
    } else {
        count_label(language, "子代理 {count}", index + 1)
    }
}

fn agent_status(palette: Palette, status: Option<AgentStatus>) -> (&'static str, Color32) {
    match status {
        Some(AgentStatus::Running) => ("正在处理", palette.accent),
        Some(AgentStatus::Started) => ("已启动", palette.accent),
        Some(AgentStatus::Complete) => ("已完成", palette.added),
        Some(AgentStatus::Failed) => ("未成功", palette.danger),
        Some(AgentStatus::Interrupted) => ("已中断", palette.warn),
        None => ("状态待确认", palette.muted),
    }
}

fn count_label(language: Language, template: &str, count: usize) -> String {
    language.format(template, &[("count", &count.to_string())])
}

fn agent_popover(
    trigger: &egui::Response,
    id: egui::Id,
    align: egui::RectAlign,
    agents: &[impl Borrow<Agent>],
) -> Option<Agent> {
    let palette = Palette::from_context(&trigger.ctx);
    egui::Popup::menu(trigger)
        .id(id)
        .align(align)
        .gap(7.)
        .frame(popup(palette, Margin::same(9)).corner_radius(12))
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            let language = Language::in_ui(ui);
            ui.set_width(320.);
            egui::ScrollArea::vertical()
                .scroll_source(SCROLL_SOURCE)
                .max_height((ui.ctx().content_rect().height() * 0.4).min(304.))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    let mut selection = None;
                    let mut next_index = 0;
                    for (running, label) in [(true, "进行中"), (false, "智能体")] {
                        let mut group = agents
                            .iter()
                            .map(Borrow::borrow)
                            .filter(|agent| (agent.status == Some(AgentStatus::Running)) == running)
                            .peekable();
                        if group.peek().is_none() {
                            continue;
                        }
                        ui.label(
                            RichText::new(language.text(label))
                                .size(12.)
                                .color(palette.muted)
                                .strong(),
                        );
                        for agent in group {
                            let name = agent_name(language, agent, next_index);
                            next_index += 1;
                            let (status, color) = agent_status(palette, agent.status);
                            let status = language.text(status);
                            let dot = ui.make_persistent_id(("agent dot", &agent.id));
                            let indicator = ui.make_persistent_id(("agent spinner", &agent.id));
                            let mut atoms = Atoms::new((
                                Atom::custom(dot, vec2(11., 12.)),
                                RichText::new(&name).size(13.).strong(),
                                Atom::grow(),
                            ));
                            if running {
                                atoms.push_right(Atom::custom(indicator, vec2(13., 13.)));
                            }
                            atoms.push_right(RichText::new(status).size(12.).color(color));
                            let row = disclosure_button(ui, atoms, ui.available_width(), 0., false);
                            for (id, rect) in row.custom_rects() {
                                if id == dot {
                                    ui.painter().circle_filled(rect.center(), 3., color);
                                } else if id == indicator {
                                    ui.put(rect, egui::Spinner::new().size(12.).color(color));
                                }
                            }
                            row.response.widget_info(|| {
                                WidgetInfo::labeled(
                                    WidgetType::Button,
                                    row.response.enabled(),
                                    format!("{name} · {status}"),
                                )
                            });
                            if row.response.on_hover_text(name).clicked() {
                                selection = Some(agent.clone());
                                ui.close();
                            }
                        }
                    }
                    selection
                })
                .inner
        })
        .and_then(|response| response.inner)
}

pub(super) fn render_agent_activity(
    ui: &mut Ui,
    activities: &[&AgentActivity],
    reply_agents: &[Agent],
    catalog: &[Agent],
) -> Option<Agent> {
    let palette = Palette::of(ui);
    let language = Language::in_ui(ui);
    let first = activities.first();
    let ids: Vec<_> = if activities.is_empty() {
        reply_agents.iter().map(|agent| &agent.id).collect()
    } else {
        let mut seen = HashSet::new();
        activities
            .iter()
            .flat_map(|activity| &activity.agent_ids)
            .filter(|id| seen.insert(id.as_str()))
            .collect()
    };
    let agents: Vec<_> = ids
        .into_iter()
        .map(|id| {
            catalog
                .iter()
                .chain(reply_agents)
                .find(|agent| &agent.id == id)
                .map_or_else(
                    || Cow::Owned(Agent::new(id, None, None, None)),
                    Cow::Borrowed,
                )
        })
        .collect();
    if agents.is_empty() {
        return None;
    }
    let template = match first.map(|activity| activity.action) {
        Some(AgentAction::Spawn) => "已创建 {count} 个智能体",
        Some(AgentAction::Message) => "已发送消息给 {count} 个智能体",
        Some(AgentAction::Resume) => "已恢复 {count} 个智能体",
        Some(AgentAction::Wait) => "等待 {count} 个智能体",
        Some(AgentAction::Close) => "已关闭 {count} 个智能体",
        None => "{count} 个智能体活动",
    };
    let label = count_label(language, template, agents.len());
    let id = ui.make_persistent_id(("agent activity", first.map(|entry| entry.id.as_str())));
    let button = Button::new((
        Icon::Agent.atom(),
        RichText::new(label).size(13.).color(palette.muted),
        Icon::Right.atom(),
    ))
    .frame_when_inactive(false)
    .min_size(vec2(0., 27.))
    .truncate()
    .atom_ui(ui);
    Icon::Agent.paint_in(ui, &button, palette.muted);
    let open = egui::Popup::is_id_open(ui.ctx(), id);
    Icon::paint_chevron_in(ui, &button, if open { 1. } else { 0. }, palette.muted);
    if agents.len() == 1 {
        button
            .response
            .clicked()
            .then(|| agents[0].as_ref().clone())
    } else {
        agent_popover(&button.response, id, egui::RectAlign::TOP_START, &agents)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composer_list_keeps_agents_from_the_latest_delegating_turn() {
        let mut view = View::new(Provider::Claude);
        for (turn, id) in [("older", "old"), ("recent", "relay"), ("recent", "ios")] {
            view.transcript
                .messages
                .push(engine::Message::new(Role::User, id.to_owned()));
            let mut message = engine::Message::new(Role::Assistant, String::new());
            message.turn_id = Some(turn.to_owned());
            message
                .work
                .record_agent(Agent::new(id, None, None, Some(AgentStatus::Complete)));
            view.transcript.messages.push(message);
        }
        let ids: Vec<_> = view
            .composer_agent_roster()
            .into_iter()
            .map(|agent| agent.id)
            .collect();
        assert_eq!(ids, ["ios", "relay"]);
        assert_eq!(view.agents().len(), 3);
        view.run = Some("another run".into());
        assert!(view.composer_agent_roster().is_empty());
    }

    #[test]
    fn codex_composer_uses_the_persisted_roster_and_keeps_live_status() {
        let mut view = View::new(Provider::Codex);
        let team = [
            Agent::new("ios", Some("iOS"), None, Some(AgentStatus::Complete)),
            Agent::new("web", Some("Web"), None, Some(AgentStatus::Complete)),
            Agent::new("relay", Some("Relay"), None, Some(AgentStatus::Complete)),
        ];
        for agent in &team {
            let mut message = engine::Message::new(Role::Assistant, String::new());
            message.work.record_agent(agent.clone());
            view.transcript.messages.push(message);
        }
        assert_eq!(view.composer_agent_roster().len(), 3);
        view.transcript.agents = Some(Vec::new());
        assert!(view.composer_agent_roster().is_empty());
        view.transcript.agents = Some(team.into());
        let mut snapshot = serde_json::from_value::<Snapshot>(serde_json::json!({
            "id": "run", "provider": "codex", "title": "Session",
            "status": "running", "prompt": "start", "output": "", "images": [],
            "activity": "thinking"
        }))
        .unwrap();
        for id in ["ios", "web"] {
            snapshot
                .work
                .record_agent(Agent::new(id, None, None, Some(AgentStatus::Running)));
        }
        view.snapshot = Some(snapshot);
        let visible = view.composer_agent_roster();
        assert_eq!(visible.len(), 3);
        assert_eq!(visible[0].name, "iOS");
        assert_eq!(visible[0].status, Some(AgentStatus::Running));
        assert_eq!(visible[2].name, "Relay");
        assert_eq!(visible[2].status, Some(AgentStatus::Complete));
    }

    #[test]
    fn inline_activity_summarizes_adjacent_spawns_at_their_reply_position() {
        let ctx = egui::Context::default();
        setup(&ctx);
        Language::English.apply(&ctx);
        let mut work = Work::default();
        for (id, action, targets, offset) in [
            ("1", AgentAction::Spawn, &["ios"][..], 6),
            ("2", AgentAction::Spawn, &["web", "relay"][..], 6),
            ("3", AgentAction::Message, &["ios"][..], 6),
        ] {
            work.record_agent_activity(AgentActivity {
                id: id.into(),
                action,
                agent_ids: targets.iter().map(|target| (*target).into()).collect(),
                text_offset: Some(offset),
                step_index: None,
            });
        }
        let mut cache = egui_commonmark::CommonMarkCache::default();
        let mut files = files::FileViewer::default();
        let frame = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                render_reply(
                    ui,
                    &mut cache,
                    &mut files,
                    "BeforeAfter",
                    &work,
                    ReplyFileLinks::Local(Path::new("/tmp")),
                    Some(&[]),
                );
            });
        });
        let visible: Vec<_> = frame
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text()),
                _ => None,
            })
            .collect();
        let ordered = [
            "Before",
            "Spawned agents (3)",
            "Messaged agents (1)",
            "After",
        ]
        .map(|label| visible.iter().position(|line| *line == label).unwrap());
        assert!(ordered.is_sorted());
        assert!(!visible.contains(&"Spawned agents (1)"));
        assert!(!visible.contains(&"Spawned agents (2)"));
    }

    #[test]
    fn agent_list_opens_above_trigger_and_selects_the_clicked_agent() {
        let ctx = egui::Context::default();
        setup(&ctx);
        Language::English.apply(&ctx);
        let agents = [
            Agent::new("ios", Some("iOS"), None, Some(AgentStatus::Running)),
            Agent::new("relay", Some("Relay"), None, Some(AgentStatus::Complete)),
        ];
        let agents = agents.iter().collect::<Vec<_>>();
        let draw = |events| {
            let mut trigger = egui::Pos2::ZERO;
            let mut selected = None;
            let frame = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(690., 530.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::TopBottomPanel::bottom("composer").show(ctx, |ui| {
                        let response = agent_count_button(ui, "Agents (2)", false);
                        assert_eq!(response.rect.height(), 26.);
                        trigger = response.rect.center();
                        selected = agent_popover(
                            &response,
                            response.id.with("agents"),
                            egui::RectAlign::TOP,
                            &agents,
                        );
                    });
                },
            );
            (frame, trigger, selected)
        };
        let click = |pos, pressed| {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        draw(Vec::new());
        let (_, trigger, _) = draw(Vec::new());
        draw(click(trigger, true));
        draw(click(trigger, false));
        let (frame, _, _) = draw(Vec::new());
        let label_position = |label: &str| {
            frame.shapes.iter().find_map(|shape| {
                if let egui::Shape::Text(text) = &shape.shape
                    && text.galley.text() == label
                {
                    Some(text.pos + 0.5 * text.galley.size())
                } else {
                    None
                }
            })
        };
        let ios = label_position("iOS").expect("running agent");
        let relay = label_position("Relay").expect("completed agent");
        assert!(ios.y < relay.y && relay.y < trigger.y);
        assert!(label_position("Working").is_some());
        assert!(label_position("Completed").is_some());
        draw(click(relay, true));
        let (_, _, selected) = draw(click(relay, false));
        assert_eq!(selected.unwrap().id, "relay");
    }
}
