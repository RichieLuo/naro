//! Full-page Naro smart-team management view. Matches the Scheduler page layout
//! (left team sidebar + centered card-based detail/editor panel).

use super::model_picker::{ModelPicker, ModelPickerChange, ModelPickerMode};
use super::settings::{
    settings_card, settings_danger_button, settings_divider, settings_input,
    settings_primary_button, settings_row, settings_section, settings_segmented,
    settings_sidebar_width,
};
use super::*;
use crate::{
    desktop::collaboration::{TeamMutationKind, TeamMutationOutcome},
    engine::ModelCatalog,
    orchestration::{DispatchMode, DispatchPlan, TeamMemberPreset, TeamPreset, WorkspacePolicy},
};
use eframe::egui::{
    self, Align, Atom, Button, Color32, FontId, Label, Layout, Margin, RichText, Stroke,
    StrokeKind, TextEdit, Ui, vec2,
};
use std::collections::{HashMap, HashSet};

pub(in crate::desktop) struct TeamsState {
    pub open: bool,
    selected_id: Option<String>,
    creating: bool,
    loaded_team_id: Option<String>,
    pending_new_name: Option<String>,
    pending_write: Option<PendingWrite>,
    seen_mutation_seq: u64,
    form: TeamForm,
    pub error: Option<String>,
    pub notice: Option<String>,
    confirm_delete: Option<String>,
}

enum PendingWrite {
    Save { is_new: bool, name: String },
    Delete { id: String },
}

impl Default for TeamsState {
    fn default() -> Self {
        Self {
            open: false,
            selected_id: None,
            creating: false,
            loaded_team_id: None,
            pending_new_name: None,
            pending_write: None,
            seen_mutation_seq: 0,
            form: TeamForm::default(),
            error: None,
            notice: None,
            confirm_delete: None,
        }
    }
}

impl TeamsState {
    fn begin_create(&mut self, default_provider: Provider) {
        self.creating = true;
        self.selected_id = None;
        self.loaded_team_id = None;
        self.pending_new_name = None;
        self.pending_write = None;
        self.confirm_delete = None;
        self.error = None;
        self.notice = None;
        self.form = TeamForm {
            members: vec![MemberForm {
                provider: default_provider,
                name: "主管".into(),
                is_manager: true,
                ..Default::default()
            }],
            ..TeamForm::default()
        };
    }

    fn begin_template(&mut self, template: TeamForm) {
        self.creating = true;
        self.selected_id = None;
        self.loaded_team_id = None;
        self.pending_new_name = None;
        self.pending_write = None;
        self.confirm_delete = None;
        self.error = None;
        self.notice = None;
        self.form = template;
    }

    fn on_created(&mut self, name: String) {
        self.creating = false;
        self.selected_id = None;
        self.loaded_team_id = None;
        self.pending_new_name = Some(name);
        self.confirm_delete = None;
        self.error = None;
        self.notice = Some("已保存团队".into());
    }

    fn on_updated(&mut self) {
        self.loaded_team_id = None;
        self.error = None;
        self.notice = Some("已保存修改".into());
    }

    fn on_deleted(&mut self, deleted_id: &str) {
        if self.selected_id.as_deref() == Some(deleted_id) {
            self.selected_id = None;
            self.loaded_team_id = None;
        }
        self.confirm_delete = None;
        self.error = None;
        self.notice = Some("已删除团队".into());
    }

    fn is_busy(&self) -> bool {
        self.pending_write.is_some()
    }

    /// Consume the most recent team mutation outcome and only advance the draft on
    /// a real success; errors keep the current form intact.
    fn apply_mutation_outcome(
        &mut self,
        seq: u64,
        outcome: Option<&TeamMutationOutcome>,
    ) {
        if seq == self.seen_mutation_seq {
            return;
        }
        self.seen_mutation_seq = seq;
        let Some(outcome) = outcome else { return };
        let matches = match &self.pending_write {
            Some(PendingWrite::Save { .. }) => outcome.kind() == TeamMutationKind::Save,
            Some(PendingWrite::Delete { .. }) => outcome.kind() == TeamMutationKind::Delete,
            None => false,
        };
        if !matches {
            return;
        }
        let pending = self.pending_write.take().expect("matched pending write");
        match pending {
            PendingWrite::Save { is_new, name } => {
                if outcome.ok {
                    if is_new {
                        self.on_created(name);
                    } else {
                        self.on_updated();
                    }
                } else {
                    self.error = outcome.error.clone();
                }
            }
            PendingWrite::Delete { id } => {
                if outcome.ok {
                    self.on_deleted(&id);
                } else {
                    self.error = outcome.error.clone();
                }
            }
        }
    }

    fn form_providers(&self) -> HashSet<Provider> {
        self.form.members.iter().map(|m| m.provider).collect()
    }

    fn sync_selection(&mut self, teams: &[TeamPreset]) {
        if self.creating {
            return;
        }
        if let Some(id) = &self.selected_id
            && !teams.iter().any(|t| &t.id == id)
        {
            self.selected_id = None;
            self.loaded_team_id = None;
        }
        if self.selected_id.is_none() {
            if let Some(name) = self.pending_new_name.clone() {
                if let Some(team) = teams.iter().rev().find(|t| t.name == name) {
                    self.pending_new_name = None;
                    self.selected_id = Some(team.id.clone());
                }
                // Otherwise still waiting for the async refresh to include the new team.
            } else if let Some(first) = teams.first() {
                self.selected_id = Some(first.id.clone());
            }
        }
        if let Some(id) = &self.selected_id
            && self.loaded_team_id.as_deref() != Some(id.as_str())
            && let Some(team) = teams.iter().find(|t| &t.id == id)
        {
            self.form = TeamForm::from_team(team);
            self.loaded_team_id = Some(team.id.clone());
            self.confirm_delete = None;
        }
    }
}

#[derive(Clone)]
struct MemberForm {
    name: String,
    id: String,
    role_description: String,
    provider: Provider,
    selection: ModelSelection,
    permission_mode: Option<String>,
    system_prompt: String,
    is_manager: bool,
}

impl Default for MemberForm {
    fn default() -> Self {
        Self {
            name: String::new(),
            id: String::new(),
            role_description: String::new(),
            provider: Provider::Codex,
            selection: ModelSelection::default(),
            permission_mode: None,
            system_prompt: String::new(),
            is_manager: false,
        }
    }
}

impl MemberForm {
    fn from_member(member: &TeamMemberPreset) -> Self {
        Self {
            name: member.name.clone(),
            id: member.id.clone(),
            role_description: member.role_description.clone(),
            provider: member.provider,
            selection: ModelSelection {
                model: member.model.clone(),
                reasoning_effort: member.reasoning_effort.clone(),
                fast_mode: None,
            },
            permission_mode: member.permission_mode.clone(),
            system_prompt: member.system_prompt.clone(),
            is_manager: member.is_manager,
        }
    }

    fn apply_model_change(&mut self, change: ModelPickerChange) {
        match change {
            ModelPickerChange::Provider(provider) => {
                self.provider = provider;
                self.selection = ModelSelection::default();
                self.permission_mode = None;
            }
            ModelPickerChange::Model {
                id,
                retained_effort,
            } => {
                if id != self.selection.model {
                    self.selection.reasoning_effort = retained_effort;
                    self.selection.fast_mode = None;
                }
                self.selection.model = id;
            }
            ModelPickerChange::Effort { model, effort } => {
                self.selection.model = Some(model);
                self.selection.reasoning_effort = effort;
            }
            ModelPickerChange::Speed { model, fast } => {
                self.selection.model = Some(model);
                self.selection.fast_mode = Some(fast);
            }
        }
    }
}

#[derive(Clone)]
struct TeamForm {
    name: String,
    description: String,
    dispatch_mode: DispatchMode,
    default_workspace_policy: WorkspacePolicy,
    watchdog_timeout_secs: String,
    members: Vec<MemberForm>,
}

impl Default for TeamForm {
    fn default() -> Self {
        Self {
            name: String::new(),
            description: String::new(),
            dispatch_mode: DispatchMode::ConfirmBeforeDispatch,
            default_workspace_policy: WorkspacePolicy::Shared,
            watchdog_timeout_secs: "300".into(),
            members: vec![MemberForm {
                name: "主管".into(),
                is_manager: true,
                ..Default::default()
            }],
        }
    }
}

impl TeamForm {
    fn from_team(team: &TeamPreset) -> Self {
        Self {
            name: team.name.clone(),
            description: team.description.clone(),
            dispatch_mode: team.dispatch_mode,
            default_workspace_policy: team.default_workspace_policy,
            watchdog_timeout_secs: team.watchdog_timeout_secs.to_string(),
            members: team.members.iter().map(MemberForm::from_member).collect(),
        }
    }

    fn to_team(&self, id: String) -> Result<TeamPreset, String> {
        let name = self.name.trim();
        let len = name.chars().count();
        if len < 1 || len > 80 {
            return Err("团队名称需为 1–80 个字符".into());
        }
        let managers = self.members.iter().filter(|m| m.is_manager).count();
        if managers != 1 {
            return Err(format!("团队需恰好 1 名主管（当前 {managers} 名）"));
        }
        if self.members.is_empty() {
            return Err("团队至少需要 1 名成员".into());
        }
        let watchdog = if self.watchdog_timeout_secs.trim().is_empty() {
            0
        } else {
            self.watchdog_timeout_secs
                .trim()
                .parse::<u64>()
                .map_err(|_| "主管静默巡检超时必须为秒数".to_owned())?
        };
        if watchdog > 86_400 {
            return Err("主管静默巡检超时需为 0 或不超过 86400 秒".into());
        }
        let mut seen: HashSet<String> = HashSet::new();
        for member in &self.members {
            if member.name.trim().is_empty() {
                return Err("成员角色名称不能为空".into());
            }
            let id = member.id.trim();
            if !id.is_empty() && !seen.insert(id.to_owned()) {
                return Err(format!("角色 ID「{id}」重复"));
            }
        }
        let members = self
            .members
            .iter()
            .enumerate()
            .map(|(index, m)| TeamMemberPreset {
                id: m.id.trim().to_owned(),
                name: m.name.trim().to_owned(),
                role_description: m.role_description.clone(),
                is_manager: m.is_manager,
                provider: m.provider,
                model: m.selection.model.clone(),
                reasoning_effort: m.selection.reasoning_effort.clone(),
                permission_mode: m.permission_mode.clone(),
                system_prompt: m.system_prompt.clone(),
                sort_order: index as i32,
            })
            .collect();
        Ok(TeamPreset {
            id,
            name: name.to_owned(),
            description: self.description.clone(),
            dispatch_mode: self.dispatch_mode,
            default_workspace_policy: self.default_workspace_policy,
            watchdog_timeout_secs: watchdog,
            members,
            created_at: 0,
            updated_at: 0,
        })
    }

    fn set_manager(&mut self, index: usize) {
        for (position, member) in self.members.iter_mut().enumerate() {
            member.is_manager = position == index;
        }
    }

    fn add_member(&mut self) {
        self.members.push(MemberForm {
            name: format!("成员{}", self.members.len() + 1),
            ..Default::default()
        });
    }

    fn remove_member(&mut self, index: usize) {
        if self.members.len() <= 1 {
            return;
        }
        let was_manager = self.members[index].is_manager;
        self.members.remove(index);
        if was_manager
            && let Some(first) = self.members.first_mut()
        {
            first.is_manager = true;
        }
    }

    fn move_member(&mut self, index: usize, up: bool) {
        let target = if up {
            if index == 0 {
                return;
            }
            index - 1
        } else {
            if index + 1 >= self.members.len() {
                return;
            }
            index + 1
        };
        self.members.swap(index, target);
    }
}

fn template_member(name: &str, id: &str, provider: Provider, role: &str) -> MemberForm {
    MemberForm {
        name: name.into(),
        id: id.into(),
        role_description: role.into(),
        provider,
        selection: ModelSelection::default(),
        permission_mode: None,
        system_prompt: String::new(),
        is_manager: false,
    }
}

fn template_software_team() -> TeamForm {
    TeamForm {
        name: "软件研发团队".into(),
        description: "从需求到交付的研发协作团队，主管拆解任务并分派给各角色。".into(),
        members: vec![
            MemberForm {
                name: "主管".into(),
                is_manager: true,
                ..Default::default()
            },
            template_member("前端", "frontend", Provider::Claude, "负责界面与交互实现。"),
            template_member("后端", "backend", Provider::Codex, "负责服务与数据层实现。"),
            template_member("测试", "qa", Provider::Claude, "负责用例设计与回归验证。"),
        ],
        ..TeamForm::default()
    }
}

fn template_research_team() -> TeamForm {
    TeamForm {
        name: "调研评审团队".into(),
        description: "先调研、再交叉评审的协作团队，适合方案对比与技术选型。".into(),
        members: vec![
            MemberForm {
                name: "主管".into(),
                is_manager: true,
                ..Default::default()
            },
            template_member("调研员", "researcher", Provider::Claude, "负责资料收集与方案调研。"),
            template_member("评审员", "reviewer", Provider::Codex, "负责交叉评审与风险把关。"),
        ],
        ..TeamForm::default()
    }
}

/// Lightweight per-plan approval draft state for the desktop《方案与分工审批卡》.
/// Each pending plan keeps its own isolated overrides so switching tasks never leaks.
#[derive(Default)]
pub(in crate::desktop) struct PlanApprovalState {
    drafts: HashMap<String, PlanApprovalDraft>,
}

#[derive(Default)]
struct PlanApprovalDraft {
    /// task_key -> overridden member id (empty means "keep the plan's assignee").
    member_overrides: HashMap<String, String>,
    /// task_key -> overridden workspace policy.
    policy_overrides: HashMap<String, WorkspacePolicy>,
    reject_open: bool,
    reject_feedback: String,
}

impl PlanApprovalState {
    fn draft_for(&mut self, plan_id: &str) -> &mut PlanApprovalDraft {
        self.drafts.entry(plan_id.to_owned()).or_default()
    }
}

/// Serialize per-task overrides into the `{ task_key: { member_id?, workspace_policy? } }`
/// object that the backend `approve_plan` / `apply_plan_overrides` contract expects.
pub(in crate::desktop) fn build_plan_overrides(
    member_overrides: &HashMap<String, String>,
    policy_overrides: &HashMap<String, WorkspacePolicy>,
) -> serde_json::Value {
    let mut keys: HashSet<&str> = member_overrides.keys().map(String::as_str).collect();
    keys.extend(policy_overrides.keys().map(String::as_str));
    let mut keys: Vec<&str> = keys.into_iter().collect();
    keys.sort_unstable();

    let mut out = serde_json::Map::new();
    for key in keys {
        let mut item = serde_json::Map::new();
        if let Some(mid) = member_overrides.get(key) {
            item.insert("member_id".into(), serde_json::Value::String(mid.clone()));
        }
        if let Some(policy) = policy_overrides.get(key) {
            item.insert(
                "workspace_policy".into(),
                serde_json::Value::String(
                    match policy {
                        WorkspacePolicy::Shared => "shared",
                        WorkspacePolicy::Worktree => "worktree",
                    }
                    .to_owned(),
                ),
            );
        }
        out.insert(key.to_owned(), serde_json::Value::Object(item));
    }
    serde_json::Value::Object(out)
}

fn tr(language: Language, zh: &'static str, en: &'static str, ja: &'static str) -> &'static str {
    match language {
        Language::Chinese => zh,
        Language::English => en,
        Language::Japanese => ja,
    }
}

pub(in crate::desktop) enum TeamsAction {
    Back,
    Save(TeamPreset),
    Delete { id: String },
    Launch { id: String },
    RefreshModels { provider: Provider },
}

enum MemberAction {
    SetManager(usize),
    MoveUp(usize),
    MoveDown(usize),
    Delete(usize),
}

fn status_pill(ui: &mut Ui, text: &str, fill: Color32, fg: Color32) {
    egui::Frame::new()
        .fill(fill)
        .corner_radius(12)
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(11.5).strong().color(fg));
        });
}

fn banner(ui: &mut Ui, text: &str, fill: Color32, fg: Color32) {
    surface(Palette::of(ui), fill, Margin::symmetric(12, 9))
        .corner_radius(8)
        .stroke(Stroke::NONE)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(Label::new(RichText::new(text).size(12.5).color(fg)).wrap());
        });
}

fn small_button(ui: &mut Ui, label: &str, enabled: bool) -> egui::Response {
    ui.add_enabled(
        enabled,
        Button::new(RichText::new(label).size(12.).color(Palette::of(ui).ink))
            .corner_radius(7)
            .min_size(vec2(0., 26.)),
    )
}

fn small_danger_button(ui: &mut Ui, label: &str, enabled: bool) -> egui::Response {
    let palette = Palette::of(ui);
    ui.add_enabled_ui(enabled, |ui| {
        solid(ui, palette.danger_surface, palette.danger_hover, |ui| {
            ui.add(
                Button::new(RichText::new(label).size(12.).color(palette.danger))
                    .corner_radius(7)
                    .min_size(vec2(0., 26.)),
            )
        })
    })
    .inner
}

pub(in crate::desktop) fn show_teams_page(
    ctx: &egui::Context,
    header: &WindowHeader,
    state: &mut TeamsState,
    teams: &[TeamPreset],
    model_catalogs: &ModelCatalogCache,
    scope: &ModelCatalogScope,
    available_providers: &[Provider],
    default_provider: Provider,
    server_error: Option<&str>,
) -> Vec<TeamsAction> {
    state.sync_selection(teams);
    let palette = Palette::from_context(ctx);
    let language = ctx
        .data(|data| data.get_temp::<Language>(egui::Id::new("interface language")))
        .unwrap_or_default();
    let t = |zh, en, ja| tr(language, zh, en, ja);
    let mut actions = Vec::new();

    window_header(
        ctx,
        "teams-header",
        WINDOW_BUTTONS_INSET,
        header,
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing = vec2(8., 0.);
            ui.label(
                RichText::new(t("智能团队", "Smart Teams", "スマートチーム"))
                    .size(13.5)
                    .strong()
                    .color(palette.ink),
            );
            if !teams.is_empty() {
                ui.label(
                    RichText::new(format!("· {} {}", teams.len(), t("个团队", "teams", "チーム")))
                        .size(12.)
                        .color(palette.muted),
                );
            }
            window_drag_area(ui, ui.available_rect_before_wrap());
        },
    );

    let sidebar_width = settings_sidebar_width(ctx).max(256.);
    egui::SidePanel::left("teams-sidebar")
        .exact_width(sidebar_width)
        .resizable(false)
        .show_separator_line(false)
        .frame(
            egui::Frame::new()
                .fill(palette.sidebar)
                .inner_margin(Margin::symmetric(12, 14)),
        )
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing = vec2(8., 5.);
            let width = ui.available_width();

            let back_btn = Button::new((
                Icon::Left.atom(),
                RichText::new(language.text("返回会话"))
                    .size(13.)
                    .color(palette.ink),
                Atom::grow(),
            ))
            .corner_radius(8)
            .min_size(vec2(width, 34.))
            .frame_when_inactive(false)
            .atom_ui(ui);
            Icon::Left.paint_in(
                ui,
                &back_btn,
                if back_btn.response.hovered() {
                    palette.accent
                } else {
                    palette.muted
                },
            );
            if back_btn.response.clicked() {
                actions.push(TeamsAction::Back);
            }

            ui.add_space(2.);
            let (sep_rect, _) = ui.allocate_exact_size(vec2(width, 1.), egui::Sense::hover());
            ui.painter().hline(
                sep_rect.x_range(),
                sep_rect.center().y,
                Stroke::new(1., palette.line),
            );
            ui.add_space(4.);

            if solid(ui, palette.accent_soft, palette.tint, |ui| {
                let button = Button::new((
                    Icon::Plus.atom(),
                    RichText::new(t("新建团队", "New team", "新しいチーム"))
                        .size(13.5)
                        .color(palette.ink),
                    Atom::grow(),
                ))
                .corner_radius(8)
                .min_size(vec2(width, 36.))
                .atom_ui(ui);
                Icon::Plus.paint_in(ui, &button, palette.ink);
                button.response
            })
            .clicked()
            {
                state.begin_create(default_provider);
            }

            ui.add_space(6.);

            egui::ScrollArea::vertical()
                .id_salt("teams-list")
                .scroll_source(SCROLL_SOURCE)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing = vec2(6., 4.);
                    if teams.is_empty() {
                        ui.add_space(16.);
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new(t(
                                    "暂无团队",
                                    "No teams yet",
                                    "チームはまだありません",
                                ))
                                .size(12.5)
                                .color(palette.muted),
                            );
                        });
                    }
                    for team in teams {
                        let selected = !state.creating
                            && state.selected_id.as_deref() == Some(team.id.as_str());
                        if team_sidebar_item(ui, team, selected, language).clicked() {
                            state.creating = false;
                            state.selected_id = Some(team.id.clone());
                            state.form = TeamForm::from_team(team);
                            state.loaded_team_id = Some(team.id.clone());
                            state.confirm_delete = None;
                            state.error = None;
                            state.notice = None;
                            state.pending_new_name = None;
                            state.pending_write = None;
                        }
                    }
                });

            let rect = ui.max_rect();
            ui.painter().vline(
                rect.right() + 12. - 0.5,
                ui.ctx().content_rect().y_range(),
                Stroke::new(1., palette.line),
            );
        });

    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(palette.canvas))
        .show(ctx, |ui| {
            let selected_team = if state.creating {
                None
            } else {
                state
                    .selected_id
                    .as_deref()
                    .and_then(|id| teams.iter().find(|t| t.id == id))
            };

            if selected_team.is_none() && !state.creating {
                ui.centered_and_justified(|ui| {
                    egui::Frame::new()
                        .inner_margin(Margin::symmetric(32, 24))
                        .show(ui, |ui| {
                            ui.vertical_centered(|ui| {
                                let (icon_rect, _) =
                                    ui.allocate_exact_size(vec2(48., 48.), egui::Sense::hover());
                                ui.painter().rect_filled(icon_rect, 12., palette.tint);
                                Icon::Team.paint(ui.painter(), icon_rect.center(), palette.accent);
                                ui.add_space(14.);
                                if state.notice.is_some() {
                                    ui.label(
                                        RichText::new(t(
                                            "团队已保存",
                                            "Team saved",
                                            "チームを保存しました",
                                        ))
                                        .size(18.)
                                        .strong()
                                        .color(palette.ink),
                                    );
                                    ui.add_space(6.);
                                    ui.add(
                                        Label::new(
                                            RichText::new(t(
                                                "从左侧列表选择团队继续编辑，或新建一个团队。",
                                                "Pick a team from the list to keep editing, or create a new one.",
                                                "左のリストからチームを選んで編集を続けるか、新規作成してください。",
                                            ))
                                            .size(13.)
                                            .color(palette.muted),
                                        )
                                        .wrap(),
                                    );
                                } else {
                                    ui.label(
                                        RichText::new(t(
                                            "还没有智能团队",
                                            "No smart teams yet",
                                            "スマートチームはまだありません",
                                        ))
                                        .size(18.)
                                        .strong()
                                        .color(palette.ink),
                                    );
                                    ui.add_space(6.);
                                    ui.add(
                                        Label::new(
                                            RichText::new(t(
                                                "把主管与多名成员组成一个团队，Naro 会在会话中自动协调分工、派发任务并汇总结果。",
                                                "Combine a manager with members so Naro coordinates, dispatches, and summarizes work in a session.",
                                                "マネージャーとメンバーでチームを作ると、Naro がセッション内で分担・タスク配信・結果集約を自動で行います。",
                                            ))
                                            .size(13.)
                                            .color(palette.muted),
                                        )
                                        .wrap(),
                                    );
                                }
                                ui.add_space(18.);
                                if settings_primary_button(
                                    ui,
                                    t("新建团队", "New team", "新しいチーム"),
                                )
                                .clicked()
                                {
                                    state.begin_create(default_provider);
                                }
                                ui.add_space(10.);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing = vec2(8., 0.);
                                    ui.label(
                                        RichText::new(t("从模板填充", "Start from a template", "テンプレートから作成"))
                                            .size(12.)
                                            .color(palette.muted),
                                    );
                                    if ui
                                        .add(
                                            Button::new(
                                                RichText::new(t(
                                                    "软件研发团队",
                                                    "Software team",
                                                    "ソフトウェアチーム",
                                                ))
                                                .size(12.)
                                                .color(palette.accent),
                                            )
                                            .frame(false),
                                        )
                                        .clicked()
                                    {
                                        state.begin_template(template_software_team());
                                    }
                                    if ui
                                        .add(
                                            Button::new(
                                                RichText::new(t(
                                                    "调研评审团队",
                                                    "Research team",
                                                    "リサーチチーム",
                                                ))
                                                .size(12.)
                                                .color(palette.accent),
                                            )
                                            .frame(false),
                                        )
                                        .clicked()
                                    {
                                        state.begin_template(template_research_team());
                                    }
                                });
                            });
                        });
                });
                return;
            }

            egui::ScrollArea::vertical()
                .id_salt(("teams detail", state.creating, &state.selected_id))
                .scroll_source(SCROLL_SOURCE)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    egui::Frame::new()
                        .inner_margin(Margin::symmetric(36, 26))
                        .show(ui, |ui| {
                            centered(ui, COLUMN, |ui| {
                                ui.spacing_mut().item_spacing = vec2(8., 0.);
                                render_detail_body(
                                    ui,
                                    state,
                                    selected_team,
                                    model_catalogs,
                                    scope,
                                    available_providers,
                                    language,
                                    server_error,
                                    &mut actions,
                                );
                            });
                        });
                });
        });

    actions
}

fn team_sidebar_item(
    ui: &mut Ui,
    team: &TeamPreset,
    selected: bool,
    language: Language,
) -> egui::Response {
    let palette = Palette::of(ui);
    let width = ui.available_width();
    let height = 56.;
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), egui::Sense::click());
    let hovered = response.hovered();
    let (fill, stroke) = if selected {
        (palette.tint, Stroke::new(1., palette.tint_line))
    } else if hovered {
        (palette.soft, Stroke::NONE)
    } else {
        (Color32::TRANSPARENT, Stroke::NONE)
    };
    if fill != Color32::TRANSPARENT || stroke != Stroke::NONE {
        ui.painter()
            .rect(rect, 8., fill, stroke, StrokeKind::Inside);
    }

    let inner = rect.shrink2(vec2(10., 8.));
    ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
        ui.set_width(inner.width());
        ui.spacing_mut().item_spacing = vec2(6., 4.);
        ui.horizontal(|ui| {
            ui.add(
                Label::new(
                    RichText::new(&team.name)
                        .size(13.)
                        .strong()
                        .color(if selected { palette.accent } else { palette.ink }),
                )
                .truncate(),
            );
        });
        let manager = team.members.iter().find(|m| m.is_manager);
        let manager_provider = manager.map(|m| m.provider).unwrap_or(Provider::Codex);
        let subtitle = format!(
            "{} {} · {}",
            team.members.len(),
            tr(language, "名成员", "members", "メンバー"),
            manager_provider.label()
        );
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = vec2(6., 0.);
            let (r, _) = ui.allocate_exact_size(vec2(14., 14.), egui::Sense::hover());
            super::paint_provider_logo(ui, manager_provider, r);
            ui.add(
                Label::new(RichText::new(subtitle).size(11.5).color(palette.muted)).truncate(),
            );
        });
    });

    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[allow(clippy::too_many_arguments)]
fn render_detail_body(
    ui: &mut Ui,
    state: &mut TeamsState,
    selected_team: Option<&TeamPreset>,
    model_catalogs: &ModelCatalogCache,
    scope: &ModelCatalogScope,
    available_providers: &[Provider],
    language: Language,
    server_error: Option<&str>,
    actions: &mut Vec<TeamsAction>,
) {
    let palette = Palette::of(ui);
    let t = |zh, en, ja| tr(language, zh, en, ja);

    // 1. Page header
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = vec2(10., 0.);
        let heading_text = if let Some(team) = selected_team {
            team.name.clone()
        } else {
            t("新建团队", "New team", "新しいチーム").to_owned()
        };
        ui.label(
            RichText::new(heading_text)
                .size(20.)
                .strong()
                .color(palette.ink),
        );
        if selected_team.is_none() {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing = vec2(8., 0.);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(t("从模板填充", "Templates", "テンプレート"))
                            .size(12.)
                            .color(palette.muted),
                    );
                    if ui
                        .add(
                            Button::new(
                                RichText::new(t("软件研发团队", "Software team", "ソフトウェアチーム"))
                                    .size(12.)
                                    .color(palette.accent),
                            )
                            .frame(false),
                        )
                        .clicked()
                    {
                        state.begin_template(template_software_team());
                    }
                    if ui
                        .add(
                            Button::new(
                                RichText::new(t("调研评审团队", "Research team", "リサーチチーム"))
                                    .size(12.)
                                    .color(palette.accent),
                            )
                            .frame(false),
                        )
                        .clicked()
                    {
                        state.begin_template(template_research_team());
                    }
                });
            });
        } else {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing = vec2(8., 0.);
                let team = selected_team.expect("selected team");
                let busy = state.is_busy();
                if state.confirm_delete.as_deref() == Some(team.id.as_str()) {
                    if ui
                        .add(
                            Button::new(
                                RichText::new(t("取消", "Cancel", "キャンセル"))
                                    .size(12.5)
                                    .color(palette.muted),
                            )
                            .corner_radius(7)
                            .min_size(vec2(0., 28.)),
                        )
                        .clicked()
                    {
                        state.confirm_delete = None;
                    }
                    if ui
                        .add_enabled_ui(!busy, |ui| {
                            settings_danger_button(ui, t("确认删除", "Confirm delete", "削除する"))
                        })
                        .inner
                        .clicked()
                    {
                        actions.push(TeamsAction::Delete { id: team.id.clone() });
                    }
                } else if ui
                    .add_enabled_ui(!busy, |ui| {
                        settings_danger_button(ui, t("删除团队", "Delete", "削除"))
                    })
                    .inner
                    .clicked()
                {
                    state.confirm_delete = Some(team.id.clone());
                }
                if settings_primary_button(ui, t("立即开启", "Start now", "今すぐ開始")).clicked() {
                    actions.push(TeamsAction::Launch { id: team.id.clone() });
                }
            });
        }
    });
    ui.add_space(14.);

    // 2. Error / notice banner
    if let Some(error) = &state.error {
        banner(ui, error, palette.danger_surface, palette.danger);
        ui.add_space(12.);
    } else if let Some(error) = server_error {
        banner(ui, error, palette.danger_surface, palette.danger);
        ui.add_space(12.);
    } else if let Some(notice) = &state.notice {
        banner(ui, notice, palette.tint, palette.accent);
        ui.add_space(12.);
    }

    // 3. Basic info
    settings_section(
        ui,
        t("基础信息", "General", "基本情報"),
        None,
        |ui| {
            settings_row(
                ui,
                t("团队名称", "Team name", "チーム名"),
                None,
                |ui| {
                    let w = (ui.available_width() * 0.54).clamp(180., 300.);
                    ui.allocate_ui_with_layout(
                        vec2(w, 30.),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            settings_input(
                                ui,
                                ui.make_persistent_id("team name"),
                                &mut state.form.name,
                                t("例如：IT 开发团队", "e.g. IT dev team", "例：IT 開発チーム"),
                            );
                        },
                    );
                },
            );
            settings_divider(ui);
            settings_row(
                ui,
                t("团队简介", "Description", "説明"),
                Some(t(
                    "一句话说明这个团队负责什么，帮助主管更好地拆解任务。",
                    "A one-line description of what this team owns.",
                    "このチームの役割を一言で説明します。",
                )),
                |ui| {
                    let w = (ui.available_width() * 0.62).clamp(200., 380.);
                    ui.allocate_ui_with_layout(
                        vec2(w, 30.),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            settings_input(
                                ui,
                                ui.make_persistent_id("team description"),
                                &mut state.form.description,
                                t("例如：负责产品功能从设计到交付", "e.g. Owns features end-to-end", "例：機能を設計から納品まで担当"),
                            );
                        },
                    );
                },
            );
        },
    );
    ui.add_space(18.);

    // 4. Collaboration strategy
    settings_section(
        ui,
        t("协作策略", "Collaboration", "コラボレーション"),
        None,
        |ui| {
            settings_row(
                ui,
                t("派发节奏", "Dispatch rhythm", "ディスパッチ"),
                Some(t(
                    "先审方案会在派发成员前让主管确认计划；自动派发则直接开工。",
                    "Review the plan before dispatching, or dispatch automatically.",
                    "プランを確認してから配信するか、自動で配信します。",
                )),
                |ui| {
                    let options = [
                        (
                            DispatchMode::ConfirmBeforeDispatch,
                            t("先审方案再派发", "Confirm first", "プランを確認"),
                        ),
                        (
                            DispatchMode::AutoDispatch,
                            t("自动直接派发", "Auto dispatch", "自動配信"),
                        ),
                    ];
                    settings_segmented(
                        ui,
                        "team dispatch mode",
                        &mut state.form.dispatch_mode,
                        &options,
                    );
                },
            );
            settings_divider(ui);
            settings_row(
                ui,
                t("默认工作区策略", "Workspace policy", "ワークスペース"),
                Some(t(
                    "共享当前目录让成员在同一工作区协作；独立 Worktree 为每名成员隔离分支。",
                    "Share the current directory, or isolate each member in a Git worktree.",
                    "現在のディレクトリを共有するか、メンバーごとに Worktree を分離します。",
                )),
                |ui| {
                    let options = [
                        (
                            WorkspacePolicy::Shared,
                            t("共享当前目录", "Shared", "共有"),
                        ),
                        (
                            WorkspacePolicy::Worktree,
                            t("独立 Git Worktree", "Worktree", "Worktree"),
                        ),
                    ];
                    settings_segmented(
                        ui,
                        "team workspace policy",
                        &mut state.form.default_workspace_policy,
                        &options,
                    );
                },
            );
            settings_divider(ui);
            settings_row(
                ui,
                t("主管静默巡检超时（秒）", "Manager watchdog (s)", "マネージャー監視 (秒)"),
                Some(t(
                    "默认 300（5 分钟）。0 表示关闭自动巡检。",
                    "Defaults to 300 (5 min). 0 disables the watchdog.",
                    "デフォルトは300（5分）。0 で自動監視をオフにします。",
                )),
                |ui| {
                    let w = (ui.available_width() * 0.3).clamp(120., 200.);
                    ui.allocate_ui_with_layout(
                        vec2(w, 30.),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            settings_input(
                                ui,
                                ui.make_persistent_id("team watchdog"),
                                &mut state.form.watchdog_timeout_secs,
                                "300",
                            );
                        },
                    );
                },
            );
        },
    );
    ui.add_space(18.);

    // 5. Members
    ui.label(
        RichText::new(t("团队成员", "Team members", "チームメンバー"))
            .size(13.)
            .strong()
            .color(palette.ink),
    );
    ui.add_space(7.);

    let mut member_actions: Vec<MemberAction> = Vec::new();
    for index in 0..state.form.members.len() {
        render_member_card(
            ui,
            state,
            index,
            model_catalogs,
            scope,
            available_providers,
            language,
            &mut member_actions,
            actions,
        );
        ui.add_space(10.);
    }

    for action in member_actions {
        match action {
            MemberAction::SetManager(index) => state.form.set_manager(index),
            MemberAction::MoveUp(index) => state.form.move_member(index, true),
            MemberAction::MoveDown(index) => state.form.move_member(index, false),
            MemberAction::Delete(index) => state.form.remove_member(index),
        }
    }

    if ui
        .add(
            Button::new(RichText::new(t("+ 添加成员", "+ Add member", "+ メンバー追加")).size(12.5).color(palette.accent))
                .corner_radius(7)
                .min_size(vec2(0., 30.)),
        )
        .clicked()
    {
        state.form.add_member();
    }
    ui.add_space(18.);

    // 6. Bottom action bar
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = vec2(8., 0.);
        let save_label = if selected_team.is_some() {
            t("保存团队", "Save team", "チームを保存")
        } else {
            t("创建团队", "Create team", "チームを作成")
        };
        if ui
            .add_enabled_ui(!state.is_busy(), |ui| {
                settings_primary_button(ui, save_label)
            })
            .inner
            .clicked()
        {
            match state.form.to_team(
                selected_team.map(|team| team.id.clone()).unwrap_or_default(),
            ) {
                Ok(team) => {
                    state.error = None;
                    actions.push(TeamsAction::Save(team));
                }
                Err(error) => state.error = Some(error),
            }
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn render_member_card(
    ui: &mut Ui,
    state: &mut TeamsState,
    index: usize,
    model_catalogs: &ModelCatalogCache,
    scope: &ModelCatalogScope,
    available_providers: &[Provider],
    language: Language,
    member_actions: &mut Vec<MemberAction>,
    actions: &mut Vec<TeamsAction>,
) {
    let palette = Palette::of(ui);
    let t = |zh, en, ja| tr(language, zh, en, ja);
    let member = &state.form.members[index];

    // Header
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = vec2(8., 0.);
        let title = if member.name.trim().is_empty() {
            format!("{} {}", index + 1, t("成员", "Member", "メンバー"))
        } else {
            format!("{} {}", index + 1, member.name.trim())
        };
        ui.label(RichText::new(title).size(14.).strong().color(palette.ink));
        if member.is_manager {
            status_pill(
                ui,
                t("主管", "Manager", "マネージャー"),
                palette.tint,
                palette.accent,
            );
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing = vec2(6., 0.);
            if small_danger_button(
                ui,
                t("删除", "Delete", "削除"),
                state.form.members.len() > 1,
            )
            .clicked()
            {
                member_actions.push(MemberAction::Delete(index));
            }
            if small_button(
                ui,
                t("下移", "Down", "下へ"),
                index + 1 < state.form.members.len(),
            )
            .clicked()
            {
                member_actions.push(MemberAction::MoveDown(index));
            }
            if small_button(ui, t("上移", "Up", "上へ"), index > 0).clicked() {
                member_actions.push(MemberAction::MoveUp(index));
            }
            if !member.is_manager
                && small_button(ui, t("设为主管", "Make manager", "マネージャーにする"), true).clicked()
            {
                member_actions.push(MemberAction::SetManager(index));
            }
        });
    });
    ui.add_space(6.);

    settings_card(ui, |ui| {
        // Role name + id
        settings_row(
            ui,
            t("角色名称", "Role name", "ロール名"),
            None,
            |ui| {
                let w = (ui.available_width() * 0.5).clamp(140., 240.);
                ui.allocate_ui_with_layout(
                    vec2(w, 30.),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        settings_input(
                            ui,
                            ui.make_persistent_id(("member name", index)),
                            &mut state.form.members[index].name,
                            t("例如：前端", "e.g. Frontend", "例：フロントエンド"),
                        );
                    },
                );
            },
        );
        settings_divider(ui);
        settings_row(
            ui,
            t("角色 ID", "Role ID", "ロールID"),
            Some(t(
                "留空由 Naro 自动生成；也可自定义短 ID（如 frontend）。",
                "Leave blank to auto-generate, or set a short ID like `frontend`.",
                "空欄なら自動生成、frontend のような短い ID も指定できます。",
            )),
            |ui| {
                let w = (ui.available_width() * 0.5).clamp(140., 240.);
                ui.allocate_ui_with_layout(
                    vec2(w, 30.),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        settings_input(
                            ui,
                            ui.make_persistent_id(("member id", index)),
                            &mut state.form.members[index].id,
                            "frontend",
                        );
                    },
                );
            },
        );
        settings_divider(ui);
        settings_row(
            ui,
            t("职责边界", "Role description", "役割の説明"),
            Some(t(
                "说明该成员负责什么、不负责什么。",
                "Describe what this member owns (and does not own).",
                "このメンバーの担当範囲を説明します。",
            )),
            |ui| {
                let w = (ui.available_width() * 0.6).clamp(200., 380.);
                ui.allocate_ui_with_layout(
                    vec2(w, 30.),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        settings_input(
                            ui,
                            ui.make_persistent_id(("member role", index)),
                            &mut state.form.members[index].role_description,
                            t("例如：负责界面与交互", "e.g. Owns UI and interactions", "例：UI と操作を担当"),
                        );
                    },
                );
            },
        );
        settings_divider(ui);

        // Model picker (engine + model + reasoning effort)
        let member = &state.form.members[index];
        let catalog = model_catalogs
            .entry(scope, member.provider)
            .and_then(|entry| entry.catalog.as_ref());
        let picked = ModelPicker {
            provider: member.provider,
            available_providers,
            catalog,
            catalog_entry: model_catalogs.entry(scope, member.provider),
            model: member.selection.model.as_deref(),
            reasoning_effort: member.selection.reasoning_effort.as_deref(),
            fast_mode: member.selection.fast_mode,
            needs_reselect: None,
            mode: ModelPickerMode::ScheduledTask,
        }
        .show(ui);
        if let Some(change) = picked.change {
            state.form.members[index].apply_model_change(change);
        }
        if picked.refresh {
            actions.push(TeamsAction::RefreshModels {
                provider: state.form.members[index].provider,
            });
        }
        settings_divider(ui);

        // Permission mode
        let member = &state.form.members[index];
        let catalog = model_catalogs
            .entry(scope, member.provider)
            .and_then(|entry| entry.catalog.as_ref());
        let default_label = language.text("默认");
        let perm_label = permission_label(language, catalog, member.permission_mode.as_deref())
            .unwrap_or(default_label)
            .to_owned();
        settings_row(
            ui,
            permission_category(language, member.provider),
            Some(t(
                "权限可能允许成员自动修改文件或执行命令，请按需选择。",
                "Permissions may allow automatic edits or commands; choose carefully.",
                "権限によっては自動編集やコマンド実行が許可されます。",
            )),
            |ui| {
                egui::ComboBox::from_id_salt(("member permission", index))
                    .width(180.)
                    .selected_text(perm_label)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut state.form.members[index].permission_mode,
                            None,
                            default_label,
                        );
                        if let Some(catalog) = catalog {
                            for permission in &catalog.permission_modes {
                                ui.selectable_value(
                                    &mut state.form.members[index].permission_mode,
                                    Some(permission.id.clone()),
                                    language.text(&permission.label),
                                )
                                .on_hover_text(language.text(&permission.description));
                            }
                        }
                    });
            },
        );
        settings_divider(ui);

        // Custom system prompt
        settings_row(
            ui,
            t("角色自定义提示词", "Custom prompt", "カスタムプロンプト"),
            Some(t(
                "附加到这个成员每轮的系统提示词，可留空。",
                "Extra system prompt appended to this member's turns.",
                "このメンバーの毎ターンのシステムプロンプトに追加されます。",
            )),
            |ui| {
                let w = (ui.available_width() * 0.8).clamp(240., 520.);
                egui::Frame::new()
                    .fill(palette.canvas)
                    .stroke(Stroke::new(1., palette.line))
                    .corner_radius(7)
                    .inner_margin(Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.set_width((w - 20.).max(1.));
                        input::text_edit(
                            ui,
                            TextEdit::multiline(&mut state.form.members[index].system_prompt)
                                .desired_rows(3)
                                .desired_width(f32::INFINITY)
                                .font(FontId::proportional(12.5))
                                .hint_text(input::hint_text(
                                    t("例如：只负责前端，不要改动后端代码", "e.g. Frontend only", "例：フロントエンドのみ担当"),
                                )),
                            false,
                        );
                    });
            },
        );
    });
}

fn permission_category(language: Language, provider: Provider) -> &'static str {
    language.text(if provider == Provider::Antigravity {
        "CLI 执行模式"
    } else {
        "权限"
    })
}

fn permission_label<'a>(
    language: Language,
    catalog: Option<&'a ModelCatalog>,
    id: Option<&'a str>,
) -> Option<&'a str> {
    let id = id?;
    let choice = catalog.and_then(|catalog| {
        catalog
            .permission_modes
            .iter()
            .find(|mode| mode.id == id)
    });
    Some(choice.map_or(id, |mode| language.text(&mode.label)))
}

fn manager_of(team: &TeamPreset) -> Option<&TeamMemberPreset> {
    team.members.iter().find(|m| m.is_manager)
}

impl Desktop {
    pub(super) fn paint_teams_page(&mut self, ctx: &egui::Context, header: &WindowHeader) {
        if !self.teams_page.open {
            return;
        }
        let available_providers = self.available_engines();
        let default_provider = self.view.target_provider;
        let scope = self.model_catalog_scope();
        let server_error = self.collaborations.error.clone();

        // Only advance the draft after a real save/delete success.
        self.teams_page.apply_mutation_outcome(
            self.collaborations.team_mutation_seq,
            self.collaborations.last_team_mutation.as_ref(),
        );

        let actions = show_teams_page(
            ctx,
            header,
            &mut self.teams_page,
            &self.collaborations.teams,
            &self.model_catalogs,
            &scope,
            &available_providers,
            default_provider,
            server_error.as_deref(),
        );

        let mut refresh_providers: HashSet<Provider> = HashSet::new();
        let mut launch_id: Option<String> = None;
        for action in actions {
            match action {
                TeamsAction::Back => self.teams_page.open = false,
                TeamsAction::Save(team) => {
                    let is_new = team.id.is_empty();
                    let name = team.name.clone();
                    self.collaborations.save_team(ctx, team);
                    self.teams_page.pending_write = Some(PendingWrite::Save { is_new, name });
                }
                TeamsAction::Delete { id } => {
                    self.collaborations.delete_team(ctx, id.clone());
                    self.teams_page.pending_write = Some(PendingWrite::Delete { id });
                }
                TeamsAction::Launch { id } => launch_id = Some(id),
                TeamsAction::RefreshModels { provider } => {
                    refresh_providers.insert(provider);
                }
            }
        }

        for provider in refresh_providers {
            self.load_models(ctx, provider, true);
        }
        // Warm the model catalogs for every engine referenced by the current form.
        for provider in self.teams_page.form_providers() {
            self.load_models(ctx, provider, false);
        }
        if let Some(id) = launch_id {
            self.launch_team(ctx, &id);
        }
    }

    fn launch_team(&mut self, ctx: &egui::Context, team_id: &str) {
        self.teams_page.open = false;
        self.settings_page = None;
        self.new_view(ctx, None, None);
        self.select_team_for_view(ctx, team_id.to_owned());
        self.restore_composer_focus = true;
    }

    /// Apply a team to the current (usually new) session and mirror the manager's
    /// engine/model/effort/permission preferences.
    pub(super) fn select_team_for_view(&mut self, ctx: &egui::Context, team_id: String) {
        let Some(team) = self.collaborations.team_by_id(&team_id).cloned() else {
            return;
        };
        let manager = manager_of(&team);
        let previous_provider = self.view.target_provider;
        self.view.select_team(team.id.clone(), manager);
        if self.view.target_provider != previous_provider {
            self.load_models(ctx, self.view.target_provider, false);
        }
        if let Some(catalog) = self.models.get(&self.view.target_provider) {
            self.view.select_initial_model(catalog);
        }
    }

    /// Lightweight takeover preference sync for an already-bound session. Keeps the
    /// session engine when the manager uses a different one.
    fn sync_team_preferences(&mut self, team_id: &str) {
        let Some(team) = self.collaborations.team_by_id(team_id) else {
            return;
        };
        let Some(manager) = manager_of(team) else {
            return;
        };
        if manager.provider == self.view.target_provider {
            self.view.selection = ModelSelection {
                model: manager.model.clone(),
                reasoning_effort: manager.reasoning_effort.clone(),
                fast_mode: None,
            };
            self.view.permission_mode = manager.permission_mode.clone();
            self.view.needs_model_reselect = None;
            if let Some(catalog) = self.models.get(&self.view.target_provider) {
                self.view.select_initial_model(catalog);
            }
            self.note = Some(self.language.format(
                "已由团队「{team}」接管，引擎与模型已同步为主管配置。",
                &[("team", &team.name)],
            ));
        } else {
            self.note = Some(self.language.format(
                "团队「{team}」的主管使用 {engine}，当前会话保持 {current} 引擎，后续由团队接管。",
                &[
                    ("team", &team.name),
                    ("engine", manager.provider.label()),
                    ("current", self.view.target_provider.label()),
                ],
            ));
        }
    }

    /// Horizontal quick chips shown above the composer on a blank new session.
    pub(super) fn team_chips(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        if !self.view.is_new() {
            return;
        }
        let palette = Palette::of(ui);
        let language = self.language;
        enum ChipKind {
            Single,
            Team(String),
            Manage,
        }
        let mut chips: Vec<(String, bool, ChipKind)> = Vec::new();
        chips.push((
            language.text("单对话").to_owned(),
            self.view.selected_team_id.is_none(),
            ChipKind::Single,
        ));
        for team in &self.collaborations.teams {
            chips.push((
                team.name.clone(),
                self.view.selected_team_id.as_deref() == Some(team.id.as_str()),
                ChipKind::Team(team.id.clone()),
            ));
        }
        chips.push((language.text("+ 管理").to_owned(), false, ChipKind::Manage));

        let font = FontId::proportional(12.);
        let chip_width = |label: &str| {
            ui.painter()
                .layout_no_wrap(label.to_owned(), font.clone(), palette.ink)
                .size()
                .x
                + 24.
        };
        let total_width: f32 = chips.iter().map(|(l, _, _)| chip_width(l)).sum::<f32>()
            + (chips.len().saturating_sub(1)) as f32 * 6.;
        let lead = ((COLUMN - total_width) * 0.5).max(0.);

        ui.add_space(4.);
        egui::ScrollArea::horizontal()
            .id_salt("team chips")
            .scroll_source(SCROLL_SOURCE)
            .show(ui, |ui| {
                ui.add_space(lead);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.;
                    for (label, selected, kind) in &chips {
                        if team_chip(ui, label, *selected).clicked() {
                            match kind {
                                ChipKind::Single => self.view.clear_team(),
                                ChipKind::Team(id) => self.select_team_for_view(ctx, id.clone()),
                                ChipKind::Manage => {
                                    self.teams_page.open = true;
                                    self.settings_page = None;
                                    self.scheduled_tasks.open = false;
                                    ctx.memory_mut(|memory| memory.stop_text_input());
                                }
                            }
                        }
                    }
                });
            });
        ui.add_space(4.);
    }

    pub(super) fn team_takeover_menu(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let language = self.language;
        let palette = Palette::of(ui);
        let session_id = self.view.id.clone().unwrap_or_default();
        let provider = self.view.target_provider;
        let bound_id = self.effective_team_id(provider, Some(&session_id));
        let teams: Vec<(String, String)> = self
            .collaborations
            .teams
            .iter()
            .map(|t| (t.id.clone(), t.name.clone()))
            .collect();

        if bound_id.is_some() {
            ui.label(
                RichText::new(language.text("切换其他团队"))
                    .size(11.5)
                    .strong()
                    .color(palette.muted),
            );
        }
        for (team_id, team_name) in &teams {
            let selected = bound_id.as_deref() == Some(team_id.as_str());
            if ui.selectable_label(selected, team_name).clicked() && !selected {
                self.view.selected_team_id = Some(team_id.clone());
                self.view.team_bind_sent = true;
                self.collaborations
                    .bind_session_team(ctx, provider, session_id.clone(), Some(team_id.clone()));
                self.sync_team_preferences(team_id);
            }
        }
        ui.separator();
        if bound_id.is_some()
            && ui.button(language.text("退出团队接管（解绑）")).clicked()
        {
            self.view.clear_team();
            self.collaborations.remove_session_binding(provider, &session_id);
            self.collaborations
                .bind_session_team(ctx, provider, session_id.clone(), None);
            self.note = Some(language.text("已退出团队接管").to_owned());
        }
        if ui.button(language.text("管理智能团队…")).clicked() {
            self.teams_page.open = true;
            self.settings_page = None;
            self.scheduled_tasks.open = false;
            ctx.memory_mut(|memory| memory.stop_text_input());
        }
    }

    /// 《方案与分工审批卡》rendered above the composer for the currently-open
    /// coordinator conversation when it has a pending dispatch plan. Ordinary
    /// conversations never reach this branch and stay completely untouched.
    pub(super) fn plan_approval_card(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        if self.view.is_new() {
            return;
        }
        let provider = self.view.provider;
        let Some(conv_id) = self.view.id.clone() else {
            return;
        };
        let Some(snapshot) = self.collaborations.run_for_conversation(provider, &conv_id) else {
            return;
        };
        let Some(plan) = snapshot.pending_plan.clone() else {
            return;
        };
        let Some(team) = snapshot.team.clone() else {
            return;
        };
        let run_id = snapshot.run.id.clone();
        drop(snapshot);

        let approve_key = format!("approve-plan:{run_id}:{}", plan.id);
        let reject_key = format!("reject-plan:{run_id}:{}", plan.id);
        let approve_busy = self.collaborations.writing.contains(&approve_key);
        let reject_busy = self.collaborations.writing.contains(&reject_key);

        let palette = Palette::of(ui);
        let draft = self.plan_approval.draft_for(&plan.id);
        let actions =
            render_plan_approval_card(ui, palette, &plan, &team, draft, approve_busy, reject_busy);

        for action in actions {
            match action {
                PlanApprovalAction::Approve {
                    run_id,
                    plan_id,
                    overrides,
                } => {
                    self.collaborations.approve_plan(ctx, &run_id, &plan_id, Some(overrides));
                }
                PlanApprovalAction::Reject {
                    run_id,
                    plan_id,
                    feedback,
                } => {
                    self.collaborations
                        .reject_plan(ctx, &run_id, &plan_id, feedback);
                }
            }
        }
    }
}

enum PlanApprovalAction {
    Approve {
        run_id: String,
        plan_id: String,
        overrides: serde_json::Value,
    },
    Reject {
        run_id: String,
        plan_id: String,
        feedback: String,
    },
}

fn member_choice_label(member: &TeamMemberPreset) -> String {
    match member.model.as_deref().filter(|m| !m.is_empty()) {
        Some(model) => format!("{} · {} {}", member.name, member.provider.label(), model),
        None => format!("{} · {}", member.name, member.provider.label()),
    }
}

fn render_plan_approval_card(
    ui: &mut Ui,
    palette: Palette,
    plan: &DispatchPlan,
    team: &TeamPreset,
    draft: &mut PlanApprovalDraft,
    approve_busy: bool,
    reject_busy: bool,
) -> Vec<PlanApprovalAction> {
    let mut actions = Vec::new();
    let workers: Vec<&TeamMemberPreset> = team.members.iter().filter(|m| !m.is_manager).collect();

    surface(palette, palette.tint, Margin::symmetric(12, 10))
        .corner_radius(12)
        .stroke(Stroke::new(1., palette.accent))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(8., 5.);

            // Title row: pending plan + team name + task count.
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = vec2(8., 0.);
                ui.label(
                    RichText::new("方案与分工待审批")
                        .size(13.5)
                        .strong()
                        .color(palette.accent),
                );
                status_pill(
                    ui,
                    &team.name,
                    palette.tint,
                    palette.accent,
                );
                ui.label(
                    RichText::new(format!("{} 项任务", plan.items.len()))
                        .size(12.)
                        .color(palette.muted),
                );
            });
            ui.add_space(2.);

            // Overall rationale, height-limited so it never squashes the chat.
            if !plan.summary.trim().is_empty() {
                ui.label(
                    RichText::new("方案总体说明")
                        .size(12.)
                        .strong()
                        .color(palette.ink),
                );
                egui::ScrollArea::vertical()
                    .id_salt(("plan summary", &plan.id))
                    .max_height(96.)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.add(
                            Label::new(
                                RichText::new(&plan.summary)
                                    .size(12.)
                                    .color(palette.muted),
                            )
                            .wrap(),
                        );
                    });
            }

            // Division-of-labour item list.
            egui::ScrollArea::vertical()
                .id_salt(("plan items", &plan.id))
                .max_height(260.)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for item in &plan.items {
                        let wave_label = if item.deps.is_empty() {
                            "第 1 波并行".to_owned()
                        } else {
                            format!("依赖前置: {}", item.deps.join(", "))
                        };
                        let member_id = draft
                            .member_overrides
                            .get(&item.task_key)
                            .cloned()
                            .unwrap_or_else(|| item.member_id.clone());
                        let mut member_id = member_id;
                        let mut policy = draft
                            .policy_overrides
                            .get(&item.task_key)
                            .copied()
                            .unwrap_or(item.workspace_policy);

                        surface(palette, palette.paper, Margin::symmetric(10, 8))
                            .corner_radius(9)
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing = vec2(6., 0.);
                                    status_pill(
                                        ui,
                                        &wave_label,
                                        palette.soft,
                                        palette.muted,
                                    );
                                    ui.label(
                                        RichText::new(&item.title)
                                            .size(12.5)
                                            .strong()
                                            .color(palette.ink),
                                    );
                                });
                                ui.add_space(3.);

                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing = vec2(8., 0.);
                                    ui.label(
                                        RichText::new("负责角色")
                                            .size(11.5)
                                            .color(palette.muted),
                                    );
                                    let selected_label = team
                                        .members
                                        .iter()
                                        .find(|m| m.id == member_id)
                                        .map(member_choice_label)
                                        .unwrap_or_else(|| member_id.clone());
                                    egui::ComboBox::from_id_salt(("plan member", &plan.id, &item.task_key))
                                        .width(180.)
                                        .selected_text(selected_label)
                                        .show_ui(ui, |ui| {
                                            for worker in &workers {
                                                ui.selectable_value(
                                                    &mut member_id,
                                                    worker.id.clone(),
                                                    member_choice_label(worker),
                                                );
                                            }
                                        });
                                    ui.label(
                                        RichText::new("工作区")
                                            .size(11.5)
                                            .color(palette.muted),
                                    );
                                    settings_segmented(
                                        ui,
                                        ("plan policy", &plan.id, &item.task_key),
                                        &mut policy,
                                        &[
                                            (WorkspacePolicy::Shared, "共享目录"),
                                            (WorkspacePolicy::Worktree, "独立 Worktree"),
                                        ],
                                    );
                                });
                                ui.add_space(2.);

                                egui::CollapsingHeader::new(
                                    RichText::new("任务说明").size(11.5).color(palette.muted),
                                )
                                .default_open(false)
                                .show(ui, |ui| {
                                    ui.add(
                                        Label::new(
                                            RichText::new(&item.spec)
                                                .size(12.)
                                                .color(palette.muted),
                                        )
                                        .wrap(),
                                    );
                                });
                            });

                        draft
                            .member_overrides
                            .insert(item.task_key.clone(), member_id);
                        draft
                            .policy_overrides
                            .insert(item.task_key.clone(), policy);
                        ui.add_space(2.);
                    }
                });

            ui.add_space(4.);

            // Rejection feedback input (expand/collapse).
            if draft.reject_open {
                egui::Frame::new()
                    .fill(palette.canvas)
                    .stroke(Stroke::new(1., palette.line))
                    .corner_radius(7)
                    .inner_margin(Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.set_width((ui.available_width() - 20.).max(1.));
                        input::text_edit(
                            ui,
                            TextEdit::multiline(&mut draft.reject_feedback)
                                .desired_rows(2)
                                .desired_width(f32::INFINITY)
                                .font(FontId::proportional(12.5))
                                .hint_text(input::hint_text("说明需要主管如何修改方案…")),
                            false,
                        );
                    });
            }

            // Action bar.
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = vec2(8., 0.);
                let approve_label = "确认开工";
                if ui
                    .add_enabled_ui(!approve_busy, |ui| {
                        settings_primary_button(ui, approve_label)
                    })
                    .inner
                    .clicked()
                {
                    let overrides =
                        build_plan_overrides(&draft.member_overrides, &draft.policy_overrides);
                    actions.push(PlanApprovalAction::Approve {
                        run_id: plan.run_id.clone(),
                        plan_id: plan.id.clone(),
                        overrides,
                    });
                }
                let reject_label = if draft.reject_open {
                    "收起意见"
                } else {
                    "提修改意见打回"
                };
                if small_button(ui, reject_label, !reject_busy).clicked() {
                    if draft.reject_open {
                        draft.reject_open = false;
                        draft.reject_feedback.clear();
                    } else {
                        draft.reject_open = true;
                    }
                }
                if draft.reject_open
                    && ui
                        .add_enabled_ui(!reject_busy, |ui| {
                            small_danger_button(ui, "提交打回", true)
                        })
                        .inner
                        .clicked()
                {
                    let feedback = if draft.reject_feedback.trim().is_empty() {
                        "用户未填写具体修改意见，请重新与用户确认需求。".to_owned()
                    } else {
                        draft.reject_feedback.trim().to_owned()
                    };
                    actions.push(PlanApprovalAction::Reject {
                        run_id: plan.run_id.clone(),
                        plan_id: plan.id.clone(),
                        feedback,
                    });
                }
            });
        });

    actions
}

fn team_chip(ui: &mut Ui, label: &str, selected: bool) -> egui::Response {
    let palette = Palette::of(ui);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), FontId::proportional(12.), palette.ink);
    let (rect, response) =
        ui.allocate_exact_size(vec2(galley.size().x + 24., 28.), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if selected {
            palette.tint
        } else if response.hovered() {
            palette.soft
        } else {
            palette.paper
        };
        ui.painter().rect(
            rect,
            14.,
            fill,
            Stroke::new(1., if selected { palette.tint_line } else { palette.line }),
            StrokeKind::Inside,
        );
        ui.painter().galley(
            rect.center() - galley.size() / 2.,
            galley,
            if selected { palette.accent } else { palette.ink },
        );
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_plan_overrides_serializes_to_backend_contract() {
        let mut member = HashMap::new();
        member.insert("t1".to_owned(), "backend".to_owned());
        let mut policy = HashMap::new();
        policy.insert("t1".to_owned(), WorkspacePolicy::Worktree);
        policy.insert("t2".to_owned(), WorkspacePolicy::Shared);

        let overrides = build_plan_overrides(&member, &policy);
        assert_eq!(overrides["t1"]["member_id"], "backend");
        assert_eq!(overrides["t1"]["workspace_policy"], "worktree");
        assert_eq!(overrides["t2"]["workspace_policy"], "shared");
        assert!(overrides["t2"].get("member_id").is_none());
        assert!(overrides["t1"].get("spec").is_none());
    }

    #[test]
    fn team_form_validates_name_manager_and_watchdog() {
        let mut form = TeamForm::default();
        form.name = " ".into();
        assert!(form.to_team(String::new()).is_err());

        form.name = "研发团队".into();
        form.watchdog_timeout_secs = "abc".into();
        assert!(form.to_team(String::new()).is_err());

        form.watchdog_timeout_secs = "999999".into();
        assert!(form.to_team(String::new()).is_err());

        form.watchdog_timeout_secs = "300".into();
        form.members[0].is_manager = false;
        assert!(form.to_team(String::new()).is_err());
    }

    #[test]
    fn manager_switch_is_unique_and_deleting_manager_promotes_next() {
        let mut form = TeamForm::default();
        form.add_member();
        form.add_member();
        form.set_manager(2);
        assert_eq!(
            form.members.iter().filter(|m| m.is_manager).count(),
            1
        );
        assert!(form.members[2].is_manager);

        // Deleting the manager promotes the first remaining member.
        form.remove_member(2);
        assert_eq!(
            form.members.iter().filter(|m| m.is_manager).count(),
            1
        );
        assert!(form.members.iter().any(|m| m.is_manager));

        // The last remaining member cannot be removed.
        let mut single = TeamForm::default();
        single.remove_member(0);
        assert_eq!(single.members.len(), 1);
    }

    #[test]
    fn move_member_reorders_and_never_runs_off_the_ends() {
        let mut form = TeamForm::default();
        form.add_member();
        form.add_member();
        let before = form.members[0].name.clone();
        form.move_member(0, true);
        assert_eq!(form.members[0].name, before);
        form.move_member(0, false);
        assert_ne!(form.members[0].name, before);
        form.move_member(form.members.len() - 1, false);
        assert_eq!(form.members.last().map(|m| m.name.as_str()), Some("成员3"));
    }

    #[test]
    fn templates_are_valid_editable_drafts_with_one_manager() {
        for template in [template_software_team(), template_research_team()] {
            let team = template.to_team(String::new()).unwrap();
            assert_eq!(
                team.members.iter().filter(|m| m.is_manager).count(),
                1
            );
            assert!(!team.name.trim().is_empty());
        }
    }

    #[test]
    fn empty_member_ids_are_preserved_for_backend_generation() {
        let mut form = TeamForm::default();
        form.name = "开发团队".into();
        let team = form.to_team(String::new()).unwrap();
        assert_eq!(team.members[0].id, "");
        assert_eq!(team.members[0].sort_order, 0);
    }

    #[test]
    fn save_draft_advances_only_after_async_success_and_keeps_draft_on_error() {
        let mut state = TeamsState::default();
        state.begin_create(Provider::Codex);
        state.form.name = "研发团队".into();

        // A failed save keeps the create draft intact and surfaces the error.
        state.pending_write = Some(PendingWrite::Save {
            is_new: true,
            name: "研发团队".into(),
        });
        state.apply_mutation_outcome(
            1,
            Some(&TeamMutationOutcome {
                key: "team-save:".into(),
                ok: false,
                error: Some("服务端错误".into()),
            }),
        );
        assert!(state.creating);
        assert_eq!(state.form.name, "研发团队");
        assert_eq!(state.error.as_deref(), Some("服务端错误"));
        assert!(state.pending_write.is_none());

        // A successful save leaves create mode and shows the saved feedback.
        state.pending_write = Some(PendingWrite::Save {
            is_new: true,
            name: "研发团队".into(),
        });
        state.apply_mutation_outcome(
            2,
            Some(&TeamMutationOutcome {
                key: "team-save:".into(),
                ok: true,
                error: None,
            }),
        );
        assert!(!state.creating);
        assert_eq!(state.notice.as_deref(), Some("已保存团队"));
    }

    #[test]
    fn unrelated_mutation_kind_does_not_consume_a_pending_save() {
        let mut state = TeamsState::default();
        state.begin_create(Provider::Codex);
        state.pending_write = Some(PendingWrite::Save {
            is_new: true,
            name: "研发团队".into(),
        });

        // A bind (or delete) finishing while a save is pending must not resolve the save.
        state.apply_mutation_outcome(
            1,
            Some(&TeamMutationOutcome {
                key: "team-bind:Codex:sess-1".into(),
                ok: true,
                error: None,
            }),
        );
        assert!(state.pending_write.is_some());
        assert!(state.creating);
    }
}
