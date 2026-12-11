//! Full-page Naro smart-team management view. Matches the Scheduler page layout
//! (left team sidebar + centered card-based detail/editor panel).

use super::live_org_chart::{
    HorizontalCardGeometry, horizontal_card_geometry, horizontal_manager_curve,
};
use super::model_picker::{ModelPicker, ModelPickerChange, ModelPickerMode};
use super::settings::{
    settings_danger_button, settings_divider, settings_input, settings_primary_button,
    settings_row, settings_secondary_button, settings_section, settings_segmented,
    settings_sidebar_width,
};
use super::*;
use crate::{
    desktop::collaboration::{TeamMutationKind, TeamMutationOutcome},
    engine::ModelCatalog,
    orchestration::{
        DispatchMode, DispatchPlan, MAX_TEAM_IMPORT_BYTES, TeamMemberPreset, TeamPreset,
        WorkspacePolicy,
    },
};
use eframe::egui::{
    self, Align, Atom, Button, Color32, FontId, Label, Layout, Margin, RichText, Stroke,
    StrokeKind, TextEdit, Ui, vec2,
};
use std::collections::{HashMap, HashSet};

const MASTER_ROLE_NAME: &str = "Master";

pub(in crate::desktop) struct TeamsState {
    pub open: bool,
    selected_id: Option<String>,
    creating: bool,
    loaded_team_id: Option<String>,
    /// Snapshot of the selected team as last loaded from the backend, used to
    /// distinguish an unmodified view (safe to auto-sync on external DB/API
    /// updates) from an in-progress local draft.
    loaded_baseline: Option<TeamForm>,
    /// Set when the selected team changed externally while the user has unsaved
    /// local edits in `form`.
    external_update_available: bool,
    pending_new_id: Option<String>,
    pending_new_name: Option<String>,
    pending_write: Option<PendingWrite>,
    seen_mutation_seq: u64,
    current_teams_seq: u64,
    /// After saving edits to an existing team, wait until the async team list
    /// refresh advances `teams_seq` before reloading `form` from `teams`.
    pending_reload_after_seq: Option<(String, u64)>,
    form: TeamForm,
    pub error: Option<String>,
    pub notice: Option<String>,
    confirm_delete: Option<String>,
    /// Index into `form.members` of the role currently open in the editor modal.
    /// Always reset/clamped whenever the draft or the selected team changes.
    editing_member: Option<usize>,
    import_dialog: Option<TeamImportDialog>,
}

#[derive(Default)]
struct TeamImportDialog {
    json: String,
    error: Option<String>,
}

enum PendingWrite {
    Save { is_new: bool, name: String },
    Duplicate { name: String },
    Import { name: String },
    Delete { id: String },
}

impl Default for TeamsState {
    fn default() -> Self {
        Self {
            open: false,
            selected_id: None,
            creating: false,
            loaded_team_id: None,
            loaded_baseline: None,
            external_update_available: false,
            pending_new_id: None,
            pending_new_name: None,
            pending_write: None,
            seen_mutation_seq: 0,
            current_teams_seq: 0,
            pending_reload_after_seq: None,
            form: TeamForm::default(),
            error: None,
            notice: None,
            confirm_delete: None,
            editing_member: None,
            import_dialog: None,
        }
    }
}

impl TeamsState {
    fn begin_create(&mut self, default_provider: Provider) {
        self.creating = true;
        self.selected_id = None;
        self.loaded_team_id = None;
        self.loaded_baseline = None;
        self.external_update_available = false;
        self.pending_new_id = None;
        self.pending_new_name = None;
        self.pending_write = None;
        self.pending_reload_after_seq = None;
        self.confirm_delete = None;
        self.error = None;
        self.notice = None;
        self.form = TeamForm {
            members: vec![MemberForm::new_manager(default_provider)],
            ..TeamForm::default()
        };
        self.editing_member = None;
    }

    fn begin_template(&mut self, template: TeamForm) {
        self.creating = true;
        self.selected_id = None;
        self.loaded_team_id = None;
        self.loaded_baseline = None;
        self.external_update_available = false;
        self.pending_new_id = None;
        self.pending_new_name = None;
        self.pending_write = None;
        self.pending_reload_after_seq = None;
        self.confirm_delete = None;
        self.error = None;
        self.notice = None;
        self.form = template;
        self.editing_member = None;
    }

    fn finish_new_team(&mut self, name: String, saved_id: Option<String>, notice: &'static str) {
        self.creating = false;
        self.pending_reload_after_seq = None;
        if let Some(id) = saved_id {
            self.pending_new_id = Some(id);
            self.pending_new_name = None;
        } else {
            self.selected_id = None;
            self.loaded_team_id = None;
            self.loaded_baseline = None;
            self.external_update_available = false;
            self.pending_new_id = None;
            self.pending_new_name = Some(name);
        }
        self.confirm_delete = None;
        self.error = None;
        self.notice = Some(notice.into());
        self.editing_member = None;
    }

    fn on_created(&mut self, name: String, saved_id: Option<String>) {
        self.finish_new_team(name, saved_id, "已保存团队");
    }

    fn on_duplicated(&mut self, name: String, saved_id: Option<String>) {
        self.finish_new_team(name, saved_id, "已复制团队");
    }

    fn on_imported(&mut self, name: String, saved_id: Option<String>) {
        self.import_dialog = None;
        self.finish_new_team(name, saved_id, "已导入团队");
    }

    fn open_import_dialog(&mut self) {
        self.import_dialog = Some(TeamImportDialog::default());
        self.confirm_delete = None;
        self.error = None;
        self.notice = None;
    }

    fn on_updated(&mut self) {
        // Keep the edited draft visible until the async teams refresh returns
        // the updated preset; resetting `loaded_team_id` immediately would
        // reload the stale pre-save team on the next `sync_selection`.
        self.pending_reload_after_seq = self
            .selected_id
            .clone()
            .map(|id| (id, self.current_teams_seq));
        self.external_update_available = false;
        self.error = None;
        self.notice = Some("已保存修改".into());
        self.editing_member = None;
    }

    fn note_teams_seq(&mut self, teams_seq: u64) {
        self.current_teams_seq = teams_seq;
        if let Some((ref expected_id, after_seq)) = self.pending_reload_after_seq
            && teams_seq != after_seq
        {
            if self.selected_id.as_deref() == Some(expected_id.as_str())
                && !self.creating
                && self.editing_member.is_none()
            {
                self.loaded_team_id = None;
            }
            self.pending_reload_after_seq = None;
        }
    }

    fn on_deleted(&mut self, deleted_id: &str) {
        if self.selected_id.as_deref() == Some(deleted_id) {
            self.selected_id = None;
            self.loaded_team_id = None;
            self.loaded_baseline = None;
            self.external_update_available = false;
            self.pending_reload_after_seq = None;
        }
        self.confirm_delete = None;
        self.error = None;
        self.notice = Some("已删除团队".into());
        self.editing_member = None;
    }

    fn is_busy(&self) -> bool {
        self.pending_write.is_some()
    }

    fn open_member_editor(&mut self, index: usize) {
        if index < self.form.members.len() {
            self.editing_member = Some(index);
        }
    }

    fn close_member_editor(&mut self) {
        self.editing_member = None;
    }

    /// Remove a member from the draft and invalidate the editor so its index can
    /// never point past the end of the shortened list.
    fn delete_member(&mut self, index: usize) {
        if index >= self.form.members.len() {
            self.clamp_editor_index();
            return;
        }
        self.form.remove_member(index);
        self.editing_member = None;
    }

    /// Reorder the edited member while keeping the editor attached to that same
    /// role (the index follows the swap) instead of silently editing another role.
    fn move_edited_member(&mut self, up: bool) {
        let Some(index) = self.editing_member else {
            return;
        };
        let target = if up {
            if index == 0 {
                return;
            }
            index - 1
        } else {
            if index + 1 >= self.form.members.len() {
                return;
            }
            index + 1
        };
        self.form.move_member(index, up);
        self.editing_member = Some(target);
    }

    /// Defensive clamp used whenever the member list may have changed underneath
    /// the editor. A dangling index closes the modal rather than panicking.
    fn clamp_editor_index(&mut self) {
        if let Some(index) = self.editing_member
            && index >= self.form.members.len()
        {
            self.editing_member = None;
        }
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
        if outcome.kind() == TeamMutationKind::Reorder {
            if !outcome.ok {
                self.error = outcome.error.clone();
            }
            return;
        }
        let matches = match &self.pending_write {
            Some(PendingWrite::Save { .. } | PendingWrite::Duplicate { .. } | PendingWrite::Import { .. }) => {
                outcome.kind() == TeamMutationKind::Save
            }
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
                        self.on_created(name, outcome.saved_team_id.clone());
                    } else {
                        self.on_updated();
                    }
                } else {
                    self.error = outcome.error.clone();
                }
            }
            PendingWrite::Duplicate { name } => {
                if outcome.ok {
                    self.on_duplicated(name, outcome.saved_team_id.clone());
                } else {
                    self.error = outcome.error.clone();
                }
            }
            PendingWrite::Import { name } => {
                if outcome.ok {
                    self.on_imported(name, outcome.saved_team_id.clone());
                } else if let Some(dialog) = &mut self.import_dialog {
                    dialog.error = outcome.error.clone();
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

    fn has_unsaved_changes(&self) -> bool {
        self.loaded_baseline
            .as_ref()
            .is_some_and(|baseline| baseline != &self.form)
    }

    fn load_team_into_form(&mut self, team: &TeamPreset, preserve_editor: bool) {
        let previous_member_id = if preserve_editor {
            self.editing_member
                .and_then(|idx| self.form.members.get(idx))
                .map(|m| m.id.clone())
                .filter(|id| !id.is_empty())
        } else {
            None
        };
        let previous_index = if preserve_editor {
            self.editing_member
        } else {
            None
        };
        let loaded = TeamForm::from_team(team);
        self.editing_member = if preserve_editor {
            previous_member_id
                .and_then(|id| loaded.members.iter().position(|m| m.id == id))
                .or_else(|| previous_index.filter(|&idx| idx < loaded.members.len()))
        } else {
            None
        };
        self.form = loaded.clone();
        self.loaded_team_id = Some(team.id.clone());
        self.loaded_baseline = Some(loaded);
        self.external_update_available = false;
    }

    fn sync_selection(&mut self, teams: &[TeamPreset]) {
        if self.creating {
            return;
        }
        if let Some(id) = self.pending_new_id.clone()
            && teams.iter().any(|t| t.id == id)
        {
            self.pending_new_id = None;
            self.pending_new_name = None;
            self.selected_id = Some(id);
            self.loaded_team_id = None;
            self.loaded_baseline = None;
            self.external_update_available = false;
        }
        if let Some(id) = &self.selected_id
            && !teams.iter().any(|t| &t.id == id)
        {
            self.selected_id = None;
            self.loaded_team_id = None;
            self.loaded_baseline = None;
            self.external_update_available = false;
            self.editing_member = None;
        }
        if self.selected_id.is_none() {
            if self.pending_new_id.is_some() {
                // Still waiting for the async refresh to include the newly created team.
            } else if let Some(name) = self.pending_new_name.clone() {
                if let Some(team) = teams.iter().rev().find(|t| t.name == name) {
                    self.pending_new_name = None;
                    self.selected_id = Some(team.id.clone());
                }
                // Otherwise still waiting for the async refresh to include the new team.
            } else if let Some(first) = teams.first() {
                self.selected_id = Some(first.id.clone());
            }
        }
        if let Some(id) = self.selected_id.clone()
            && let Some(team) = teams.iter().find(|t| t.id == id)
        {
            if self.loaded_team_id.as_deref() != Some(id.as_str()) {
                self.load_team_into_form(team, false);
                self.confirm_delete = None;
            } else if self.pending_write.is_none() && self.pending_reload_after_seq.is_none() {
                let latest = TeamForm::from_team(team);
                if self.loaded_baseline.as_ref() != Some(&latest) {
                    if !self.has_unsaved_changes() {
                        self.load_team_into_form(team, true);
                    } else {
                        self.external_update_available = true;
                    }
                } else {
                    self.external_update_available = false;
                }
            }
        }
        self.clamp_editor_index();
    }
}

#[derive(Clone, Eq, PartialEq)]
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
    fn new_manager(provider: Provider) -> Self {
        Self {
            name: MASTER_ROLE_NAME.into(),
            provider,
            is_manager: true,
            ..Self::default()
        }
    }

    fn from_member(member: &TeamMemberPreset) -> Self {
        Self {
            name: member.name.clone(),
            id: member.id.clone(),
            role_description: member.role_description.clone(),
            provider: member.provider,
            selection: ModelSelection {
                model: member.model.clone(),
                reasoning_effort: member.reasoning_effort.clone(),
                fast_mode: member.fast_mode,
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

#[derive(Clone, Eq, PartialEq)]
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
            members: vec![MemberForm::new_manager(Provider::Codex)],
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
            return Err(format!("团队需恰好 1 名 Master（当前 {managers} 名）"));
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
                .map_err(|_| "Master 静默巡检超时必须为秒数".to_owned())?
        };
        if watchdog > 86_400 {
            return Err("Master 静默巡检超时需为 0 或不超过 86400 秒".into());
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
                fast_mode: m.selection.fast_mode,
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
            sort_order: 0,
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
        description: "从需求到交付的研发协作团队，Master 拆解任务并分派给各角色。".into(),
        members: vec![
            MemberForm::new_manager(Provider::Codex),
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
            MemberForm::new_manager(Provider::Codex),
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
    Reorder(Vec<String>),
    Duplicate(TeamPreset),
    Import(TeamPreset),
    Export(TeamPreset),
    Delete { id: String },
    Launch { id: String },
    RefreshModels { provider: Provider },
}

#[derive(Clone)]
struct TeamDragPayload {
    index: usize,
    name: String,
}

enum SidebarItemAction {
    None,
    Select,
    Move { from: usize, to: usize },
    MoveToSlot { from: usize, insert_slot: usize },
}

fn reorder_team_ids(teams: &[TeamPreset], from: usize, to: usize) -> Option<Vec<String>> {
    if from >= teams.len() || to >= teams.len() || from == to {
        return None;
    }
    let mut ids: Vec<String> = teams.iter().map(|team| team.id.clone()).collect();
    let moved = ids.remove(from);
    ids.insert(to, moved);
    Some(ids)
}

fn reorder_team_ids_by_slot(
    teams: &[TeamPreset],
    from: usize,
    insert_slot: usize,
) -> Option<Vec<String>> {
    if from >= teams.len() || insert_slot > teams.len() {
        return None;
    }
    if insert_slot == from || insert_slot == from + 1 {
        return None;
    }
    let to = if insert_slot > from {
        insert_slot - 1
    } else {
        insert_slot
    };
    reorder_team_ids(teams, from, to)
}

pub(super) fn status_pill(ui: &mut Ui, text: &str, fill: Color32, fg: Color32) {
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

            if ui
                .add_enabled(
                    !state.is_busy(),
                    Button::new(
                        RichText::new(t("导入 JSON", "Import JSON", "JSON インポート"))
                            .size(12.5)
                            .color(palette.ink),
                    )
                    .corner_radius(8)
                    .min_size(vec2(width, 30.)),
                )
                .clicked()
            {
                state.open_import_dialog();
            }

            ui.add_space(6.);

            if teams.len() > 1 {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = vec2(4., 0.);
                    ui.label(
                        RichText::new(t("团队列表", "Teams", "チーム一覧"))
                            .size(11.5)
                            .strong()
                            .color(palette.muted),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(t("拖拽或箭头排序", "Drag or arrows", "ドラッグ / 矢印"))
                                .size(11.)
                                .color(palette.muted),
                        );
                    });
                });
                ui.add_space(2.);
            }

            let can_reorder = teams.len() > 1 && !state.is_busy();
            egui::ScrollArea::vertical()
                .id_salt("teams-list")
                .scroll_source(SCROLL_SOURCE)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    // Reserve a few pixels for the vertical scrollbar so cards
                    // keep the same outer width whether the bar is visible or not.
                    ui.set_width((width - 8.).max(1.));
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
                    for (index, team) in teams.iter().enumerate() {
                        let selected = !state.creating
                            && state.selected_id.as_deref() == Some(team.id.as_str());
                        let item_action = ui
                            .push_id(("team-sidebar-item", &team.id), |ui| {
                                team_sidebar_item(
                                    ui,
                                    team,
                                    index,
                                    teams.len(),
                                    selected,
                                    can_reorder,
                                    language,
                                )
                            })
                            .inner;
                        match item_action {
                            SidebarItemAction::Select => {
                                state.creating = false;
                                state.selected_id = Some(team.id.clone());
                                state.load_team_into_form(team, false);
                                state.confirm_delete = None;
                                state.error = None;
                                state.notice = None;
                                state.pending_new_id = None;
                                state.pending_new_name = None;
                                state.pending_write = None;
                                state.pending_reload_after_seq = None;
                            }
                            SidebarItemAction::Move { from, to } => {
                                if let Some(ids) = reorder_team_ids(teams, from, to) {
                                    actions.push(TeamsAction::Reorder(ids));
                                }
                            }
                            SidebarItemAction::MoveToSlot { from, insert_slot } => {
                                if let Some(ids) =
                                    reorder_team_ids_by_slot(teams, from, insert_slot)
                                {
                                    actions.push(TeamsAction::Reorder(ids));
                                }
                            }
                            SidebarItemAction::None => {}
                        }
                    }
                });

            if let Some(dragged) = egui::DragAndDrop::payload::<TeamDragPayload>(ctx)
                && let Some(pos) = ctx.pointer_interact_pos()
            {
                egui::Area::new(egui::Id::new("team-drag-preview"))
                    .order(egui::Order::Tooltip)
                    .fixed_pos(pos + vec2(12., 10.))
                    .interactable(false)
                    .show(ctx, |ui| {
                        egui::Frame::new()
                            .fill(palette.paper)
                            .stroke(Stroke::new(1., palette.accent))
                            .corner_radius(8)
                            .inner_margin(Margin::symmetric(10, 6))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(&dragged.name)
                                        .size(12.5)
                                        .strong()
                                        .color(palette.ink),
                                );
                            });
                    });
            }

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
                                                "把 Master 与多名成员组成一个团队，Naro 会在会话中自动协调分工、派发任务并汇总结果。",
                                                "Combine a Master with members so Naro coordinates, dispatches, and summarizes work in a session.",
                                                "Master とメンバーでチームを作ると、Naro がセッション内で分担・タスク配信・結果集約を自動で行います。",
                                            ))
                                            .size(13.)
                                            .color(palette.muted),
                                        )
                                        .wrap(),
                                    );
                                }
                                ui.add_space(18.);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing = vec2(8., 0.);
                                    if settings_primary_button(
                                        ui,
                                        t("新建团队", "New team", "新しいチーム"),
                                    )
                                    .clicked()
                                    {
                                        state.begin_create(default_provider);
                                    }
                                    if ui
                                        .add_enabled_ui(!state.is_busy(), |ui| {
                                            settings_secondary_button(
                                                ui,
                                                t("导入 JSON", "Import JSON", "JSON インポート"),
                                            )
                                        })
                                        .inner
                                        .clicked()
                                    {
                                        state.open_import_dialog();
                                    }
                                });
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
                state.close_member_editor();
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

    render_member_editor_modal(
        ctx,
        state,
        model_catalogs,
        scope,
        available_providers,
        language,
        &mut actions,
    );

    render_team_import_modal(ctx, state, language, &mut actions);

    actions
}

/// Every distinct engine used by a team, in a stable order: the manager comes
/// first, remaining members follow their `sort_order`, duplicates are dropped.
fn team_provider_order(team: &TeamPreset) -> Vec<Provider> {
    let mut providers = Vec::new();
    if let Some(manager) = team.members.iter().find(|m| m.is_manager) {
        providers.push(manager.provider);
    }
    let mut rest: Vec<&TeamMemberPreset> = team.members.iter().filter(|m| !m.is_manager).collect();
    rest.sort_by_key(|member| member.sort_order);
    for member in rest {
        if !providers.contains(&member.provider) {
            providers.push(member.provider);
        }
    }
    providers
}

fn team_reorder_icon_button(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    icon: Icon,
    enabled: bool,
    tooltip: &str,
) -> egui::Response {
    ui.push_id(id_salt, |ui| {
        let palette = Palette::of(ui);
        let size = vec2(20., 20.);
        let (rect, response) = ui.allocate_exact_size(
            size,
            if enabled {
                egui::Sense::click()
            } else {
                egui::Sense::hover()
            },
        );
        if enabled && response.hovered() {
            ui.painter().rect_filled(rect, 5., palette.tint);
        }
        let color = if !enabled {
            palette.muted.gamma_multiply(0.38)
        } else if response.hovered() {
            palette.accent
        } else {
            palette.muted
        };
        icon.paint_scaled(ui.painter(), rect.center(), 0.78, color);
        let response = if enabled {
            response.on_hover_cursor(egui::CursorIcon::PointingHand)
        } else {
            response
        };
        response.on_hover_text(tooltip)
    })
    .inner
}

fn team_sidebar_item(
    ui: &mut Ui,
    team: &TeamPreset,
    index: usize,
    team_count: usize,
    selected: bool,
    can_reorder: bool,
    language: Language,
) -> SidebarItemAction {
    let palette = Palette::of(ui);
    let t = |zh, en, ja| tr(language, zh, en, ja);
    let width = ui.available_width();
    let height = 60.;
    let sense = if can_reorder {
        egui::Sense::click_and_drag()
    } else {
        egui::Sense::click()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), sense);
    let dragging_any = egui::DragAndDrop::has_payload_of_type::<TeamDragPayload>(ui.ctx());
    let is_dragging_self = can_reorder && response.dragged();
    if is_dragging_self {
        response.dnd_set_drag_payload(TeamDragPayload {
            index,
            name: team.name.clone(),
        });
    }

    let card_hovered = !dragging_any && ui.rect_contains_pointer(rect);
    let (fill, stroke) = if is_dragging_self {
        (
            palette.soft.gamma_multiply(0.7),
            Stroke::new(1., palette.accent.gamma_multiply(0.6)),
        )
    } else if selected {
        (palette.tint, Stroke::new(1., palette.tint_line))
    } else if card_hovered {
        (palette.soft, Stroke::NONE)
    } else {
        (Color32::TRANSPARENT, Stroke::NONE)
    };
    if fill != Color32::TRANSPARENT || stroke != Stroke::NONE {
        ui.painter()
            .rect(rect, 8., fill, stroke, StrokeKind::Inside);
    }

    let show_controls = team_count > 1 && (selected || card_hovered) && !dragging_any;
    let mut action = SidebarItemAction::None;
    let mut control_clicked = false;

    let inner = rect.shrink2(vec2(10., 8.));
    ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
        // Hard clipping is the last line of defence: neither a long team name nor
        // a full row of engine logos may ever cross the card's right border.
        ui.set_clip_rect(rect.shrink(1.));
        ui.set_max_width(inner.width());
        ui.spacing_mut().item_spacing = vec2(6., 4.);

        ui.horizontal(|ui| {
            ui.set_max_width(inner.width());
            ui.spacing_mut().item_spacing = vec2(4., 0.);
            let controls_width = if show_controls { 46. } else { 0. };
            let title_max_width = (inner.width() - controls_width).max(24.);
            ui.allocate_ui_with_layout(
                vec2(title_max_width, 20.),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.set_max_width(title_max_width);
                    let name = ui.add(
                        Label::new(
                            RichText::new(&team.name)
                                .size(13.)
                                .strong()
                                .color(if selected { palette.accent } else { palette.ink }),
                        )
                        .truncate(),
                    );
                    name.on_hover_text(team.name.clone());
                },
            );

            if show_controls {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing = vec2(2., 0.);
                    let can_move_down = can_reorder && index + 1 < team_count;
                    let can_move_up = can_reorder && index > 0;
                    if team_reorder_icon_button(
                        ui,
                        ("team-move-down", &team.id),
                        Icon::Down,
                        can_move_down,
                        t("下移", "Move down", "下へ"),
                    )
                    .clicked()
                    {
                        control_clicked = true;
                        action = SidebarItemAction::Move {
                            from: index,
                            to: index + 1,
                        };
                    }
                    if team_reorder_icon_button(
                        ui,
                        ("team-move-up", &team.id),
                        Icon::Up,
                        can_move_up,
                        t("上移", "Move up", "上へ"),
                    )
                    .clicked()
                    {
                        control_clicked = true;
                        action = SidebarItemAction::Move {
                            from: index,
                            to: index - 1,
                        };
                    }
                });
            }
        });

        let providers = team_provider_order(team);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = vec2(4., 0.);
            ui.set_max_width(inner.width());
            let count_text = format!(
                "{} {}",
                team.members.len(),
                tr(language, "名成员", "members", "メンバー")
            );
            let count_width = ui
                .painter()
                .layout_no_wrap(count_text.clone(), FontId::proportional(11.5), palette.muted)
                .size()
                .x;
            ui.add(Label::new(
                RichText::new(count_text).size(11.5).color(palette.muted),
            ));

            const LOGO: f32 = 14.;
            const LOGO_GAP: f32 = 4.;
            let remaining = (inner.width() - count_width - 6.).max(0.);
            let mut used = 0.;
            let mut shown = 0usize;
            for provider in &providers {
                let needed = if shown == 0 { LOGO } else { LOGO_GAP + LOGO };
                if used + needed > remaining {
                    break;
                }
                used += needed;
                shown += 1;
                let (logo_rect, logo_response) =
                    ui.allocate_exact_size(vec2(LOGO, LOGO), egui::Sense::hover());
                super::paint_provider_logo(ui, *provider, logo_rect);
                logo_response.on_hover_text(provider.label());
            }
            if shown < providers.len() {
                let overflow = format!("+{}", providers.len() - shown);
                let overflow_width = ui
                    .painter()
                    .layout_no_wrap(overflow.clone(), FontId::proportional(10.5), palette.muted)
                    .size()
                    .x;
                if used + LOGO_GAP + overflow_width <= remaining {
                    ui.add_space(LOGO_GAP);
                    ui.add(
                        Label::new(RichText::new(overflow).size(10.5).color(palette.muted))
                            .truncate(),
                    );
                }
            }
        });
    });

    if can_reorder
        && let Some(dragged) = response.dnd_hover_payload::<TeamDragPayload>()
    {
        let pointer_y = ui
            .ctx()
            .pointer_interact_pos()
            .map(|pos| pos.y)
            .unwrap_or_else(|| rect.center().y);
        let insert_above = pointer_y < rect.center().y;
        let insert_slot = if insert_above { index } else { index + 1 };
        if insert_slot != dragged.index && insert_slot != dragged.index + 1 {
            let line_y = if insert_above {
                rect.top() - 1.5
            } else {
                rect.bottom() + 1.5
            };
            let line_left = rect.left() + 6.;
            let line_right = rect.right() - 6.;
            ui.painter().line_segment(
                [egui::pos2(line_left, line_y), egui::pos2(line_right, line_y)],
                Stroke::new(2., palette.accent),
            );
            ui.painter()
                .circle_filled(egui::pos2(line_left, line_y), 3., palette.accent);
            if response
                .dnd_release_payload::<TeamDragPayload>()
                .is_some()
            {
                action = SidebarItemAction::MoveToSlot {
                    from: dragged.index,
                    insert_slot,
                };
            }
        }
    }

    if team_count > 1 {
        response.context_menu(|ui| {
            let can_up = can_reorder && index > 0;
            let can_down = can_reorder && index + 1 < team_count;
            if ui
                .add_enabled(can_up, Button::new(t("上移", "Move up", "上へ")))
                .clicked()
            {
                action = SidebarItemAction::Move {
                    from: index,
                    to: index - 1,
                };
                ui.close();
            }
            if ui
                .add_enabled(can_down, Button::new(t("下移", "Move down", "下へ")))
                .clicked()
            {
                action = SidebarItemAction::Move {
                    from: index,
                    to: index + 1,
                };
                ui.close();
            }
            ui.separator();
            if ui
                .add_enabled(can_up, Button::new(t("移到顶部", "Move to top", "一番上へ")))
                .clicked()
            {
                action = SidebarItemAction::Move { from: index, to: 0 };
                ui.close();
            }
            if ui
                .add_enabled(
                    can_down,
                    Button::new(t("移到底部", "Move to bottom", "一番下へ")),
                )
                .clicked()
            {
                action = SidebarItemAction::Move {
                    from: index,
                    to: team_count - 1,
                };
                ui.close();
            }
        });
    }

    let response = if is_dragging_self {
        response.on_hover_cursor(egui::CursorIcon::Grabbing)
    } else {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    };
    if !control_clicked && matches!(action, SidebarItemAction::None) && response.clicked() {
        action = SidebarItemAction::Select;
    }
    action
}

const ORG_NODE_W: f32 = 176.;
const ORG_MANAGER_W: f32 = 232.;
const ORG_MANAGER_H: f32 = 100.;
const ORG_NODE_MIN_W: f32 = 144.;
const ORG_NODE_H: f32 = 92.;

fn org_chart_geometry(width: f32, member_count: usize) -> HorizontalCardGeometry {
    horizontal_card_geometry(
        width,
        vec2(ORG_MANAGER_W, ORG_MANAGER_H),
        egui::Rangef::new(ORG_NODE_MIN_W, ORG_NODE_W),
        member_count,
        |_| (ORG_NODE_H, ORG_NODE_H),
    )
}

/// A short, single-line summary of a role's model/effort/permission for the
/// compact org-chart cards. Values are always derived from the current draft.
fn org_role_briefs(
    member: &MemberForm,
    catalog: Option<&ModelCatalog>,
    language: Language,
) -> (String, String, String) {
    let chosen = member
        .selection
        .model
        .as_deref()
        .and_then(|id| catalog.and_then(|c| c.models.iter().find(|m| m.id == id)));
    let model = chosen
        .map(|model| language.text(&model.label).to_owned())
        .or_else(|| member.selection.model.clone())
        .unwrap_or_else(|| language.text("默认模型").to_owned());
    let effort = chosen
        .and_then(|model| model.reasoning_choice(member.selection.reasoning_effort.as_deref()))
        .map(|choice| language.text(&choice.label).to_owned())
        .unwrap_or_else(|| "—".to_owned());
    let permission = permission_label(language, catalog, member.permission_mode.as_deref())
        .map(str::to_owned)
        .unwrap_or_else(|| language.text("默认").to_owned());
    (
        format!("{} · {}", member.provider.label(), model),
        effort,
        permission,
    )
}

pub(super) fn org_node_frame(ui: &mut Ui, rect: Rect, manager: bool, hovered: bool, content: impl FnOnce(&mut Ui)) {
    let palette = Palette::of(ui);
    let fill = if hovered { palette.tint } else { palette.paper };
    let border = if hovered {
        palette.accent
    } else if manager {
        palette.tint_line
    } else {
        palette.line
    };
    ui.painter()
        .rect(rect, 10., fill, Stroke::new(1., border), StrokeKind::Inside);
    let inner = rect.shrink2(vec2(10., 8.));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
    child.set_clip_rect(ui.clip_rect().intersect(rect.shrink(1.)));
    child.spacing_mut().item_spacing = vec2(6., 2.);
    child.style_mut().interaction.selectable_labels = false;
    content(&mut child);
}

fn render_org_chart(
    ui: &mut Ui,
    state: &TeamsState,
    model_catalogs: &ModelCatalogCache,
    scope: &ModelCatalogScope,
    language: Language,
) -> Option<usize> {
    let palette = Palette::of(ui);
    let t = |zh, en, ja| tr(language, zh, en, ja);
    let members = &state.form.members;
    let manager_index = members
        .iter()
        .position(|member| member.is_manager)
        .unwrap_or(0);
    let manager = members.get(manager_index)?;
    let width = ui.available_width().max(1.);
    let chart = org_chart_geometry(width, members.len() - 1);
    let (canvas, _) = ui.allocate_exact_size(chart.size, egui::Sense::hover());
    let origin = canvas.min.to_vec2();
    let manager_rect = chart.manager.translate(origin);
    let stroke = Stroke::new(1.5, palette.line);
    for &card in &chart.cards {
        horizontal_manager_curve(width, chart.manager, card, chart.cards.iter().copied())
            .paint(ui.painter(), origin, stroke);
    }

    let manager_clicked = {
        let catalog = model_catalogs
            .entry(scope, manager.provider)
            .and_then(|entry| entry.catalog.as_ref());
        let (model_brief, effort_brief, permission_brief) =
            org_role_briefs(manager, catalog, language);
        let name = if manager.name.trim().is_empty() {
            MASTER_ROLE_NAME.to_owned()
        } else {
            manager.name.trim().to_owned()
        };
        let description = manager.role_description.trim();
        let response = ui.interact(
            manager_rect,
            ui.make_persistent_id("org-chart-manager"),
            egui::Sense::click(),
        );
        org_node_frame(ui, manager_rect, true, response.hovered(), |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = vec2(6., 0.);
                let (logo_rect, _) =
                    ui.allocate_exact_size(vec2(16., 16.), egui::Sense::hover());
                super::paint_provider_logo(ui, manager.provider, logo_rect);
                let label = ui.add(
                    Label::new(
                        RichText::new(&name)
                            .size(13.5)
                            .strong()
                            .color(palette.ink),
                    )
                    .truncate(),
                );
                label.on_hover_text(name.clone());
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = vec2(6., 0.);
                status_pill(ui, MASTER_ROLE_NAME, palette.tint, palette.accent);
                ui.add(
                    Label::new(
                        RichText::new(format!("{model_brief} · {effort_brief}"))
                            .size(11.)
                            .color(palette.muted),
                    )
                    .truncate(),
                );
            });
            ui.add(
                Label::new(
                    RichText::new(if description.is_empty() {
                        permission_brief.clone()
                    } else {
                        format!("{permission_brief} · {description}")
                    })
                    .size(10.5)
                    .color(palette.muted),
                )
                .truncate(),
            );
        });
        response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(format!(
                "{} · {}",
                name,
                t("点击编辑角色", "Click to edit role", "クリックして役割を編集")
            ))
            .clicked()
            .then_some(manager_index)
    };

    let mut clicked = manager_clicked;
    let peers = members
        .iter()
        .enumerate()
        .filter(|(index, _)| *index != manager_index);
    for ((index, member), card) in peers.zip(chart.cards) {
        let rect = card.translate(origin);
        if ui.is_rect_visible(rect) {
            let catalog = model_catalogs
                .entry(scope, member.provider)
                .and_then(|entry| entry.catalog.as_ref());
            if render_org_member(ui, rect, index, member, catalog, language) {
                clicked = Some(index);
            }
        }
    }
    clicked
}

fn render_org_member(
    ui: &mut Ui,
    rect: Rect,
    index: usize,
    member: &MemberForm,
    catalog: Option<&ModelCatalog>,
    language: Language,
) -> bool {
    let palette = Palette::of(ui);
    let t = |zh, en, ja| tr(language, zh, en, ja);
    let (model_brief, effort_brief, permission_brief) = org_role_briefs(member, catalog, language);
    let name = if member.name.trim().is_empty() {
        format!("{} {}", index + 1, t("成员", "Member", "メンバー"))
    } else {
        member.name.trim().to_owned()
    };
    let response = ui.interact(
        rect,
        ui.make_persistent_id(("org-chart-member", index)),
        egui::Sense::click(),
    );
    org_node_frame(ui, rect, false, response.hovered(), |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = vec2(5., 0.);
            let (logo_rect, _) = ui.allocate_exact_size(vec2(14., 14.), egui::Sense::hover());
            super::paint_provider_logo(ui, member.provider, logo_rect);
            ui.add(
                Label::new(RichText::new(&name).size(12.5).strong().color(palette.ink)).truncate(),
            )
            .on_hover_text(name.clone());
        });
        ui.add(
            Label::new(
                RichText::new(format!("{model_brief} · {effort_brief}"))
                    .size(10.5)
                    .color(palette.muted),
            )
            .truncate(),
        );
        ui.add(
            Label::new(RichText::new(permission_brief).size(10.).color(palette.muted)).truncate(),
        );
        ui.add(
            Label::new(
                RichText::new(member.role_description.trim()).size(10.).color(palette.muted),
            )
            .truncate(),
        );
    });
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(format!(
            "{name} · {}",
            t("点击编辑角色", "Click to edit role", "クリックして役割を編集")
        ))
        .clicked()
}

/// Centred "edit role" modal. All edits mutate the current `TeamForm` draft in
/// real time; the caller still owns the single "save/create team" commit.
#[allow(clippy::too_many_arguments)]
fn render_member_editor_modal(
    ctx: &egui::Context,
    state: &mut TeamsState,
    model_catalogs: &ModelCatalogCache,
    scope: &ModelCatalogScope,
    available_providers: &[Provider],
    language: Language,
    actions: &mut Vec<TeamsAction>,
) {
    let Some(index) = state.editing_member else {
        return;
    };
    if index >= state.form.members.len() {
        state.editing_member = None;
        return;
    }

    let palette = Palette::from_context(ctx);
    let t = |zh, en, ja| tr(language, zh, en, ja);
    let screen = ctx.content_rect();
    let width = 580.0_f32.min((screen.width() - 32.).max(320.));
    let max_height = (screen.height() - 64.).max(280.);
    let member_count = state.form.members.len();
    let is_manager = state.form.members[index].is_manager;
    let provider = state.form.members[index].provider;
    let catalog_entry = model_catalogs.entry(scope, provider);
    let catalog = catalog_entry.and_then(|entry| entry.catalog.as_ref());

    let mut close = false;
    let mut set_manager = false;
    let mut move_left = false;
    let mut move_right = false;
    let mut delete = false;
    let mut pending_change = None;
    let mut refresh = false;

    let modal = egui::Modal::new(egui::Id::new("naro team role editor"))
        .frame(popup(palette, Margin::same(0)).corner_radius(16))
        .backdrop_color(palette.backdrop)
        .show(ctx, |ui| {
            ui.set_width(width);
            ui.set_max_height(max_height);
            ui.spacing_mut().item_spacing = vec2(8., 0.);

            egui::Frame::new()
                .fill(palette.paper)
                .inner_margin(Margin {
                    left: 20,
                    right: 16,
                    top: 16,
                    bottom: 12,
                })
                .show(ui, |ui| {
                    ui.set_width((width - 36.).max(1.));
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(t("编辑角色", "Edit role", "役割を編集"))
                                    .size(17.)
                                    .strong()
                                    .color(palette.ink),
                            );
                            ui.add_space(2.);
                            ui.add(
                                Label::new(
                                    RichText::new(t(
                                        "修改实时作用于当前团队草稿，完成后仍需保存团队。",
                                        "Changes update the draft immediately; save the team when you are done.",
                                        "変更は下書きに即時反映されます。完了後にチームを保存してください。",
                                    ))
                                    .size(11.5)
                                    .color(palette.muted),
                                )
                                .wrap(),
                            );
                        });
                        ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                            if ui
                                .add(
                                    Button::new(RichText::new("×").size(18.).color(palette.muted))
                                        .frame(false)
                                        .min_size(vec2(28., 28.)),
                                )
                                .clicked()
                            {
                                close = true;
                            }
                        });
                    });

                    ui.add_space(8.);
                    egui::ScrollArea::vertical()
                        .id_salt("team role editor body")
                        .max_height((max_height - 156.).max(160.))
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.spacing_mut().item_spacing = vec2(8., 0.);

                            settings_row(
                                ui,
                                t("角色名称", "Role name", "ロール名"),
                                None,
                                |ui| {
                                    let w = (ui.available_width() * 0.52).clamp(140., 240.);
                                    ui.allocate_ui_with_layout(
                                        vec2(w, 30.),
                                        Layout::left_to_right(Align::Center),
                                        |ui| {
                                            settings_input(
                                                ui,
                                                ui.make_persistent_id(("editor member name", index)),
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
                                    "留空由 Naro 自动生成。",
                                    "Leave blank to let Naro generate one.",
                                    "空欄なら Naro が自動生成します。",
                                )),
                                |ui| {
                                    let w = (ui.available_width() * 0.52).clamp(140., 240.);
                                    ui.allocate_ui_with_layout(
                                        vec2(w, 30.),
                                        Layout::left_to_right(Align::Center),
                                        |ui| {
                                            settings_input(
                                                ui,
                                                ui.make_persistent_id(("editor member id", index)),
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
                                    "Describe what this role owns and does not own.",
                                    "この役割の担当範囲を説明します。",
                                )),
                                |ui| {
                                    let w = (ui.available_width() * 0.62).clamp(180., 320.);
                                    ui.allocate_ui_with_layout(
                                        vec2(w, 30.),
                                        Layout::left_to_right(Align::Center),
                                        |ui| {
                                            settings_input(
                                                ui,
                                                ui.make_persistent_id(("editor member role", index)),
                                                &mut state.form.members[index].role_description,
                                                t("例如：负责界面与交互", "e.g. Owns UI", "例：UI を担当"),
                                            );
                                        },
                                    );
                                },
                            );
                            settings_divider(ui);

                            ui.add_space(4.);
                            ui.label(
                                RichText::new(t("模型配置", "Model configuration", "モデル設定"))
                                    .size(12.5)
                                    .strong()
                                    .color(palette.ink),
                            );
                            ui.add_space(2.);
                            let picked = ModelPicker {
                                provider,
                                available_providers,
                                catalog,
                                catalog_entry,
                                model: state.form.members[index].selection.model.as_deref(),
                                reasoning_effort: state
                                    .form
                                    .members[index]
                                    .selection
                                    .reasoning_effort
                                    .as_deref(),
                                fast_mode: state.form.members[index].selection.fast_mode,
                                needs_reselect: None,
                                mode: ModelPickerMode::TeamMemberInline,
                            }
                            .show(ui);
                            pending_change = picked.change;
                            refresh = picked.refresh;
                            settings_divider(ui);

                            let default_label = language.text("默认");
                            let perm_label = permission_label(
                                language,
                                catalog,
                                state.form.members[index].permission_mode.as_deref(),
                            )
                            .unwrap_or(default_label)
                            .to_owned();
                            settings_row(
                                ui,
                                permission_category(language, provider),
                                Some(t(
                                    "权限可能允许成员自动修改文件或执行命令，请按需选择。",
                                    "Permissions may allow automatic edits or commands.",
                                    "権限によっては自動編集やコマンド実行が許可されます。",
                                )),
                                |ui| {
                                    egui::ComboBox::from_id_salt(("editor member permission", index))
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

                            settings_row(
                                ui,
                                t("角色自定义提示词", "Custom prompt", "カスタムプロンプト"),
                                Some(t(
                                    "附加到这个角色每轮的系统提示词，可留空。",
                                    "Extra system prompt appended to every turn of this role.",
                                    "この役割の毎ターンに追加されるシステムプロンプトです。",
                                )),
                                |ui| {
                                    let w = (ui.available_width() * 0.82).clamp(220., 460.);
                                    egui::Frame::new()
                                        .fill(palette.canvas)
                                        .stroke(Stroke::new(1., palette.line))
                                        .corner_radius(7)
                                        .inner_margin(Margin::symmetric(10, 6))
                                        .show(ui, |ui| {
                                            ui.set_width((w - 20.).max(1.));
                                            input::text_edit(
                                                ui,
                                                TextEdit::multiline(
                                                    &mut state.form.members[index].system_prompt,
                                                )
                                                .desired_rows(3)
                                                .desired_width(f32::INFINITY)
                                                .font(FontId::proportional(12.5))
                                                .hint_text(input::hint_text(t(
                                                    "例如：只负责前端，不要改动后端代码",
                                                    "e.g. Frontend only",
                                                    "例：フロントエンドのみ担当",
                                                ))),
                                            false,
                                        );
                                    });
                                },
                            );
                        });

                    ui.add_space(10.);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing = vec2(8., 0.);
                        if !is_manager
                            && small_button(
                                ui,
                                t("设为 Master", "Make Master", "Master に設定"),
                                true,
                            )
                            .clicked()
                        {
                            set_manager = true;
                        }
                        if small_button(ui, t("左移", "Move left", "左へ"), index > 0).clicked() {
                            move_left = true;
                        }
                        if small_button(
                            ui,
                            t("右移", "Move right", "右へ"),
                            index + 1 < member_count,
                        )
                        .clicked()
                        {
                            move_right = true;
                        }
                        if small_danger_button(
                            ui,
                            t("删除成员", "Delete member", "メンバー削除"),
                            member_count > 1,
                        )
                        .clicked()
                        {
                            delete = true;
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if settings_primary_button(ui, t("完成", "Done", "完了")).clicked() {
                                close = true;
                            }
                        });
                    });
                });
        });

    if modal.should_close() {
        close = true;
    }
    if close {
        state.close_member_editor();
    }
    if set_manager && index < state.form.members.len() {
        state.form.set_manager(index);
    }
    if move_left {
        state.move_edited_member(true);
    }
    if move_right {
        state.move_edited_member(false);
    }
    if delete {
        state.delete_member(index);
    }
    if let Some(change) = pending_change
        && index < state.form.members.len()
    {
        state.form.members[index].apply_model_change(change);
    }
    if refresh {
        actions.push(TeamsAction::RefreshModels { provider });
    }
}

fn read_team_json(path: &std::path::Path) -> Result<String, &'static str> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| {
            file.take((MAX_TEAM_IMPORT_BYTES + 1) as u64)
                .read_to_end(&mut bytes)
        })
        .map_err(|_| "无法读取团队 JSON 文件")?;
    if bytes.len() > MAX_TEAM_IMPORT_BYTES {
        return Err("团队 JSON 不能超过 256 KiB");
    }
    String::from_utf8(bytes).map_err(|_| "无法读取团队 JSON 文件")
}

fn export_team_filename(name: &str) -> String {
    let cleaned: String = name
        .trim()
        .chars()
        .map(|ch| {
            if matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
                || ch.is_control()
            {
                '-'
            } else {
                ch
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        "naro-team.json".into()
    } else {
        format!("{trimmed}.json")
    }
}

fn render_team_import_modal(
    ctx: &egui::Context,
    state: &mut TeamsState,
    language: Language,
    actions: &mut Vec<TeamsAction>,
) {
    if state.import_dialog.is_none() {
        return;
    }
    let palette = Palette::from_context(ctx);
    let t = |zh, en, ja| tr(language, zh, en, ja);
    let pending = matches!(state.pending_write, Some(PendingWrite::Import { .. }));
    let busy = state.is_busy();
    let mut submit = false;
    let mut close = false;

    let Some(dialog) = &mut state.import_dialog else {
        return;
    };

    let modal = egui::Modal::new(egui::Id::new("naro team json import"))
        .frame(popup(palette, Margin::same(18)).corner_radius(18))
        .backdrop_color(palette.backdrop)
        .show(ctx, |ui| {
            ui.set_width((ctx.content_rect().width() - 64.).clamp(280., 600.));
            ui.spacing_mut().item_spacing = vec2(8., 10.);
            ui.label(
                RichText::new(t("导入团队 JSON", "Import team JSON", "チーム JSON をインポート"))
                    .size(17.)
                    .strong()
                    .color(palette.ink),
            );
            ui.add(
                Label::new(
                    RichText::new(t(
                        "粘贴 Naro 智能团队 JSON，或选择 JSON 文件。导入会新建团队，不会覆盖现有团队。",
                        "Paste Naro Smart Team JSON or choose a JSON file. Importing creates a new team without overwriting existing ones.",
                        "Naro スマートチームの JSON を貼り付けるかファイルを選択してください。既存のチームは上書きされず新規作成されます。",
                    ))
                    .size(12.5)
                    .color(palette.muted),
                )
                .wrap(),
            );
            if ui
                .add_enabled(
                    !pending,
                    Button::new(
                        RichText::new(t(
                            "选择 JSON 文件",
                            "Choose JSON file",
                            "JSON ファイルを選択",
                        ))
                        .size(12.5)
                        .color(palette.ink),
                    )
                    .corner_radius(7)
                    .min_size(vec2(0., 28.)),
                )
                .clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("JSON", &["json"])
                    .pick_file()
            {
                match read_team_json(&path) {
                    Ok(json) => {
                        dialog.json = json;
                        dialog.error = None;
                    }
                    Err(error) => dialog.error = Some(error.into()),
                }
            }
            if egui::ScrollArea::vertical()
                .max_height((ctx.content_rect().height() * 0.42).max(64.))
                .show(ui, |ui| {
                    ui.add_enabled(
                        !pending,
                        TextEdit::multiline(&mut dialog.json)
                            .font(egui::TextStyle::Monospace)
                            .hint_text(input::hint_text(t(
                                "团队 JSON",
                                "Team JSON",
                                "チーム JSON",
                            )))
                            .desired_width(f32::INFINITY)
                            .desired_rows(9),
                    )
                })
                .inner
                .changed()
            {
                dialog.error = None;
            }
            if let Some(error) = &dialog.error {
                ui.add(Label::new(RichText::new(error).size(12.5).color(palette.danger)).wrap());
            }
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let label = if pending {
                        t("正在导入…", "Importing…", "インポート中…")
                    } else {
                        t("导入", "Import", "インポート")
                    };
                    submit = ui
                        .add_enabled_ui(!busy && !dialog.json.trim().is_empty(), |ui| {
                            settings_primary_button(ui, label)
                        })
                        .inner
                        .clicked();
                    close = ui
                        .add_enabled_ui(!pending, |ui| {
                            settings_secondary_button(ui, t("取消", "Cancel", "キャンセル"))
                        })
                        .inner
                        .clicked();
                });
            });
        });

    if submit {
        match TeamPreset::import_json(&dialog.json) {
            Ok(team) => {
                dialog.error = None;
                actions.push(TeamsAction::Import(team));
            }
            Err(error) => {
                dialog.error = Some(error);
            }
        }
    } else if close || (!pending && modal.should_close()) {
        state.import_dialog = None;
    }
}

#[allow(clippy::too_many_arguments)]
fn render_detail_body(
    ui: &mut Ui,
    state: &mut TeamsState,
    selected_team: Option<&TeamPreset>,
    model_catalogs: &ModelCatalogCache,
    scope: &ModelCatalogScope,
    _available_providers: &[Provider],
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
        if let Some(team) = selected_team {
            let busy = state.is_busy();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing = vec2(8., 0.);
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
                } else {
                    if ui
                        .add_enabled_ui(!busy, |ui| {
                            settings_danger_button(ui, t("删除团队", "Delete", "削除"))
                        })
                        .inner
                        .clicked()
                    {
                        state.confirm_delete = Some(team.id.clone());
                    }
                    if ui
                        .add_enabled_ui(!busy, |ui| {
                            settings_secondary_button(
                                ui,
                                t("导出 JSON", "Export JSON", "JSON エクスポート"),
                            )
                        })
                        .inner
                        .clicked()
                    {
                        match state.form.to_team(String::new()) {
                            Ok(export_team) => {
                                state.error = None;
                                actions.push(TeamsAction::Export(export_team));
                            }
                            Err(error) => state.error = Some(error),
                        }
                    }
                    if ui
                        .add_enabled_ui(!busy, |ui| {
                            settings_secondary_button(ui, t("复制团队", "Duplicate", "複製"))
                        })
                        .inner
                        .clicked()
                    {
                        state.error = None;
                        state.confirm_delete = None;
                        actions.push(TeamsAction::Duplicate(team.duplicate()));
                    }
                }
                if settings_primary_button(ui, t("立即开启", "Start now", "今すぐ開始")).clicked() {
                    actions.push(TeamsAction::Launch { id: team.id.clone() });
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(
                        Label::new(
                            RichText::new(&heading_text)
                                .size(20.)
                                .strong()
                                .color(palette.ink),
                        )
                        .truncate(),
                    )
                    .on_hover_text(heading_text.clone());
                });
            });
        } else {
            ui.label(
                RichText::new(heading_text)
                    .size(20.)
                    .strong()
                    .color(palette.ink),
            );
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

    if state.external_update_available
        && let Some(team) = selected_team
    {
        surface(palette, palette.tint, Margin::symmetric(12, 9))
            .corner_radius(8)
            .stroke(Stroke::new(1., palette.tint_line))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = vec2(10., 0.);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if small_button(
                            ui,
                            t("载入最新配置", "Load latest", "最新を読み込む"),
                            !state.is_busy(),
                        )
                        .clicked()
                        {
                            state.load_team_into_form(team, true);
                            state.error = None;
                            state.notice = Some(
                                t(
                                    "已载入最新团队配置",
                                    "Loaded latest team configuration",
                                    "最新のチーム設定を読み込みました",
                                )
                                .into(),
                            );
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.add(
                                Label::new(
                                    RichText::new(t(
                                        "该团队已在外部更新，当前保留你的未保存草稿。",
                                        "This team was updated externally; keeping your unsaved draft.",
                                        "このチームは外部で更新されました。未保存の下書きを保持しています。",
                                    ))
                                    .size(12.5)
                                    .color(palette.ink),
                                )
                                .wrap(),
                            );
                        });
                    });
                });
            });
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
                    "一句话说明这个团队负责什么，帮助 Master 更好地拆解任务。",
                    "A one-line description of what this team owns, so Master can break down tasks.",
                    "このチームの役割を一言で説明し、Master がタスクを分解できるようにします。",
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
                    "先审方案会在派发成员前让 Master 确认计划；自动派发则直接开工。",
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
                t("Master 静默巡检超时（秒）", "Master watchdog (s)", "Master 監視 (秒)"),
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

    // 5. Org chart
    let add_member = ui
        .horizontal(|ui| {
            ui.label(
                RichText::new(t("团队组织架构", "Team structure", "チーム編成"))
                    .size(13.)
                    .strong()
                    .color(palette.ink),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                small_button(ui, t("+ 添加成员", "+ Add member", "+ メンバー追加"), true).clicked()
            })
            .inner
        })
        .inner;
    ui.add_space(3.);
    ui.add(
        Label::new(
            RichText::new(t(
                "点击任意角色卡片即可编辑其职责、模型与权限。",
                "Click any role card to edit its duties, model and permissions.",
                "役割カードをクリックすると担当・モデル・権限を編集できます。",
            ))
            .size(11.5)
            .color(palette.muted),
        )
        .wrap(),
    );
    ui.add_space(7.);

    let edit_member = render_org_chart(ui, state, model_catalogs, scope, language);
    if add_member {
        state.form.add_member();
        state.open_member_editor(state.form.members.len() - 1);
    } else if let Some(index) = edit_member {
        state.open_member_editor(index);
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
    pub(super) fn open_teams_page(&mut self, ctx: &egui::Context) {
        self.teams_page.open = true;
        self.settings_page = None;
        self.scheduled_tasks.open = false;
        self.collaborations.refresh_teams(ctx);
        ctx.memory_mut(|memory| memory.stop_text_input());
    }

    pub(super) fn paint_teams_page(&mut self, ctx: &egui::Context, header: &WindowHeader) {
        if !self.teams_page.open {
            return;
        }
        let available_providers = self.available_engines();
        let default_provider = self.view.target_provider;
        let scope = self.model_catalog_scope();
        let server_error = self.collaborations.error.clone();

        // Only advance the draft after a real save/delete success.
        self.teams_page.note_teams_seq(self.collaborations.teams_seq);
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
                TeamsAction::Reorder(team_ids) => {
                    self.teams_page.error = None;
                    self.collaborations.reorder_teams(ctx, team_ids);
                }
                TeamsAction::Duplicate(team) => {
                    let name = team.name.clone();
                    self.collaborations.save_team(ctx, team);
                    self.teams_page.pending_write = Some(PendingWrite::Duplicate { name });
                }
                TeamsAction::Import(team) => {
                    let name = team.name.clone();
                    self.collaborations.save_team(ctx, team);
                    self.teams_page.pending_write = Some(PendingWrite::Import { name });
                }
                TeamsAction::Export(team) => {
                    match team.export_json() {
                        Ok(json) => {
                            if let Some(path) = rfd::FileDialog::new()
                                .set_file_name(export_team_filename(&team.name))
                                .add_filter("JSON", &["json"])
                                .save_file()
                            {
                                match std::fs::write(&path, json) {
                                    Ok(()) => {
                                        self.teams_page.error = None;
                                        self.teams_page.notice = Some("已导出团队 JSON".into());
                                    }
                                    Err(err) => {
                                        self.teams_page.notice = None;
                                        self.teams_page.error =
                                            Some(format!("无法写入团队 JSON 文件：{err}"));
                                    }
                                }
                            }
                        }
                        Err(err) => {
                            self.teams_page.notice = None;
                            self.teams_page.error = Some(err);
                        }
                    }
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
                fast_mode: manager.fast_mode,
            };
            self.view.permission_mode = manager.permission_mode.clone();
            self.view.needs_model_reselect = None;
            if let Some(catalog) = self.models.get(&self.view.target_provider) {
                self.view.select_initial_model(catalog);
            }
            self.note = Some(self.language.format(
                "已由团队「{team}」接管，引擎与模型已同步为 Master 配置。",
                &[("team", &team.name)],
            ));
        } else {
            self.note = Some(self.language.format(
                "团队「{team}」的 Master 使用 {engine}，当前会话保持 {current} 引擎，后续由团队接管。",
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
                                ChipKind::Manage => self.open_teams_page(ctx),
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
            self.open_teams_page(ctx);
        }
    }

    /// 《方案与分工审批卡》rendered above the composer for the currently-open
    /// coordinator conversation when it has a pending dispatch plan. Ordinary
    /// conversations never reach this branch and stay completely untouched.
    pub(super) fn plan_approval_card(
        &mut self,
        ui: &mut Ui,
        ctx: &egui::Context,
        max_body_height: f32,
    ) {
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
        let actions = render_plan_approval_card(
            ui,
            palette,
            &plan,
            &team,
            draft,
            approve_busy,
            reject_busy,
            max_body_height,
        );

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

#[allow(clippy::too_many_arguments)]
fn render_plan_approval_card(
    ui: &mut Ui,
    palette: Palette,
    plan: &DispatchPlan,
    team: &TeamPreset,
    draft: &mut PlanApprovalDraft,
    approve_busy: bool,
    reject_busy: bool,
    max_body_height: f32,
) -> Vec<PlanApprovalAction> {
    let mut actions = Vec::new();
    let workers: Vec<&TeamMemberPreset> = team.members.iter().filter(|m| !m.is_manager).collect();
    let body_max_height = if draft.reject_open {
        (max_body_height - 68.).max(110.)
    } else {
        max_body_height.max(110.)
    };

    surface(palette, palette.tint, Margin::symmetric(12, 10))
        .corner_radius(12)
        .stroke(Stroke::new(1., palette.accent))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(8., 5.);

            // Title row: pending plan + team name + task count.
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8., 4.);
                ui.label(
                    RichText::new("方案与分工待审批")
                        .size(13.5)
                        .strong()
                        .color(palette.accent),
                );
                status_pill(
                    ui,
                    &team.name,
                    palette.paper,
                    palette.accent,
                );
                ui.label(
                    RichText::new(format!("{} 项任务", plan.items.len()))
                        .size(12.)
                        .color(palette.muted),
                );
            });
            ui.add_space(2.);

            // Unified scrollable body (rationale + division-of-labour cards).
            // Must set `min_scrolled_height` because the card lives inside a
            // bottom-panel `centered()` container whose `available_height()` is 0,
            // which otherwise collapses egui's ScrollArea to its 64px default.
            egui::ScrollArea::vertical()
                .id_salt(("plan body", &plan.id))
                .scroll_source(SCROLL_SOURCE)
                .min_scrolled_height(body_max_height)
                .max_height(body_max_height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());

                    if !plan.summary.trim().is_empty() {
                        ui.label(
                            RichText::new("方案总体说明")
                                .size(12.)
                                .strong()
                                .color(palette.ink),
                        );
                        ui.add(
                            Label::new(
                                RichText::new(&plan.summary)
                                    .size(12.)
                                    .color(palette.muted),
                            )
                            .wrap(),
                        );
                        ui.add_space(6.);
                    }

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
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = vec2(6., 4.);
                                    status_pill(
                                        ui,
                                        &wave_label,
                                        palette.soft,
                                        palette.muted,
                                    );
                                    ui.add(
                                        Label::new(
                                            RichText::new(&item.title)
                                                .size(12.5)
                                                .strong()
                                                .color(palette.ink),
                                        )
                                        .wrap(),
                                    );
                                });
                                ui.add_space(3.);

                                let combo_width = (ui.available_width() - 300.).clamp(160., 280.);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = vec2(8., 4.);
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
                                    egui::ComboBox::from_id_salt((
                                        "plan member",
                                        &plan.id,
                                        &item.task_key,
                                    ))
                                    .width(combo_width)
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

                                if !item.spec.trim().is_empty() {
                                    ui.add_space(2.);
                                    egui::CollapsingHeader::new(
                                        RichText::new("任务说明").size(11.5).color(palette.muted),
                                    )
                                    .id_salt(("plan item spec", &plan.id, &item.task_key))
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
                                }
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
                        ui.set_width(ui.available_width());
                        input::text_edit(
                            ui,
                            TextEdit::multiline(&mut draft.reject_feedback)
                                .desired_rows(2)
                                .desired_width(f32::INFINITY)
                                .font(FontId::proportional(12.5))
                                .hint_text(input::hint_text("说明需要 Master 如何修改方案…")),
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

    fn visible_text_rect(frame: &egui::FullOutput, label: &str) -> Option<Rect> {
        frame.shapes.iter().find_map(|clipped| {
            let egui::Shape::Text(text) = &clipped.shape else {
                return None;
            };
            let rect = text.visual_bounding_rect();
            (text.galley.text() == label && clipped.clip_rect.contains(rect.center()))
                .then_some(rect)
        })
    }

    #[test]
    fn role_editor_keeps_first_field_near_the_header() {
        for height in [978., 548.] {
            let ctx = egui::Context::default();
            setup(&ctx);
            Language::English.apply(&ctx);
            let mut state = TeamsState::default();
            state.begin_create(Provider::Antigravity);
            state.open_member_editor(0);
            let catalogs = ModelCatalogCache::default();
            let mut draw = |events| {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(980., height))),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        render_member_editor_modal(
                            ctx,
                            &mut state,
                            &catalogs,
                            &ModelCatalogScope::Local,
                            &Provider::ALL,
                            Language::English,
                            &mut Vec::new(),
                        );
                    },
                )
            };
            let _ = draw(Vec::new());
            let frame = draw(Vec::new());
            let heading = visible_text_rect(&frame, "Edit role").unwrap();
            let first_field = visible_text_rect(&frame, "Role name").unwrap();
            let gap = first_field.top() - heading.bottom();
            assert!((0. ..60.).contains(&gap), "heading-to-form gap: {gap}");
            assert!(visible_text_rect(&frame, "Done").is_some());
            if height > 900. {
                assert!(visible_text_rect(&frame, "Custom prompt").is_some());
            } else {
                let _ = draw(vec![
                    egui::Event::PointerMoved(first_field.center()),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: vec2(0., -4096.),
                        modifiers: egui::Modifiers::NONE,
                    },
                ]);
                let scrolled = draw(Vec::new());
                assert!(visible_text_rect(&scrolled, "Custom prompt").is_some());
                assert!(visible_text_rect(&scrolled, "Done").is_some());
            }
        }
    }

    #[test]
    fn org_chart_geometry_balances_rows_and_anchors_each_curve() {
        for (width, member_count, expected_rows) in [
            (COLUMN, 3, &[3][..]),
            (COLUMN, 5, &[3, 2][..]),
            (180., 3, &[1, 1, 1][..]),
        ] {
            let chart = org_chart_geometry(width, member_count);
            let bounds = Rect::from_min_size(egui::Pos2::ZERO, chart.size);
            assert_eq!(chart.manager.center_top(), egui::pos2(width * 0.5, 0.));
            assert_eq!(chart.manager.height(), ORG_MANAGER_H);
            if width >= ORG_MANAGER_W + 20. {
                assert_eq!(chart.manager.width(), ORG_MANAGER_W);
            }
            assert!(bounds.contains_rect(chart.manager));
            let mut remaining = chart.cards.as_slice();
            let mut bottom = chart.manager.bottom();
            for &count in expected_rows {
                let (row, rest) = remaining.split_at(count);
                let first = row.first().unwrap();
                let last = row.last().unwrap();
                assert!(first.top() > bottom);
                assert!(((first.left() + last.right()) * 0.5 - width * 0.5).abs() < 0.001);
                assert!(row.iter().all(|card| {
                    card.top() == first.top()
                        && card.height() == ORG_NODE_H
                        && bounds.contains_rect(*card)
                }));
                assert!(row.windows(2).all(|pair| pair[0].right() < pair[1].left()));
                remaining = rest;
                bottom = first.bottom();
            }
            assert!(remaining.is_empty());
            for &card in &chart.cards {
                let curve = horizontal_manager_curve(
                    width,
                    chart.manager,
                    card,
                    chart.cards.iter().copied(),
                );
                assert_eq!(curve.eval(0.), chart.manager.center_bottom());
                assert_eq!(curve.eval(1.), card.center_top());
            }
        }
    }

    #[test]
    fn org_chart_wraps_software_team_peers_and_keeps_them_editable() {
        let ctx = egui::Context::default();
        setup(&ctx);
        Language::Chinese.apply(&ctx);
        let mut template = template_software_team();
        template.members[0].name = "原组长".into();
        template.members.push(template_member(
            "美工",
            "designer",
            Provider::Antigravity,
            "负责视觉设计。",
        ));
        let teams = [template.to_team("software".into()).unwrap()];
        let mut state = TeamsState::default();
        let catalogs = ModelCatalogCache::default();
        let draw = |state: &mut TeamsState, width, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 978.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    show_teams_page(
                        ctx,
                        &WindowHeader::default(),
                        state,
                        &teams,
                        &catalogs,
                        &ModelCatalogScope::Local,
                        &Provider::ALL,
                        Provider::Codex,
                        None,
                    );
                },
            )
        };
        let click = |pos| {
            let mut events = vec![egui::Event::PointerMoved(pos)];
            events.extend([true, false].map(|pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }));
            events
        };

        let frame = draw(&mut state, 1875., Vec::new());
        let manager = visible_text_rect(&frame, "原组长").unwrap();
        assert!(visible_text_rect(&frame, "Master").is_some());
        let backend = visible_text_rect(&frame, "后端").unwrap();
        assert!(backend.top() > manager.bottom());
        for peer in ["前端", "测试", "美工"] {
            let rect = visible_text_rect(&frame, peer).unwrap();
            assert!((rect.top() - backend.top()).abs() < 1., "{peer} is on another row");
        }

        let narrow_width = 760.;
        let narrow = draw(&mut state, narrow_width, Vec::new());
        let manager = visible_text_rect(&narrow, "原组长").unwrap();
        let frontend = visible_text_rect(&narrow, "前端").unwrap();
        assert!(visible_text_rect(&narrow, "+ 添加成员").is_some());

        let _ = draw(&mut state, narrow_width, click(manager.center()));
        assert_eq!(state.editing_member, Some(0));
        state.close_member_editor();
        let _ = draw(&mut state, narrow_width, Vec::new());
        // Wrapped rows below the viewport are reachable via the settings page's
        // vertical scrollbar, even when the preview is only two cards wide.
        let _ = draw(
            &mut state,
            narrow_width,
            vec![
                egui::Event::PointerMoved(frontend.center()),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: vec2(0., -600.),
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        for _ in 0..8 {
            let _ = draw(&mut state, narrow_width, Vec::new());
        }
        let scrolled = draw(&mut state, narrow_width, Vec::new());
        let designer = visible_text_rect(&scrolled, "美工").unwrap();
        assert!(designer.top() > visible_text_rect(&scrolled, "前端").unwrap().bottom());
        let _ = draw(&mut state, narrow_width, click(designer.center()));
        let index = state.editing_member.unwrap();
        assert_eq!(state.form.members[index].id, "designer");
        let editor = draw(&mut state, narrow_width, Vec::new());
        let done = visible_text_rect(&editor, "完成").unwrap();
        let _ = draw(&mut state, narrow_width, click(done.center()));
        assert_eq!(state.editing_member, None);

        let closed = draw(&mut state, narrow_width, Vec::new());
        let add_member = visible_text_rect(&closed, "+ 添加成员").unwrap();
        let _ = draw(&mut state, narrow_width, click(add_member.center()));
        assert_eq!(state.form.members.len(), 6);
        assert_eq!(state.editing_member, Some(5));
    }

    #[test]
    fn team_provider_order_manager_first_deduplicated_and_sorted() {
        let member = |id: &str, provider: Provider, manager: bool, order: i32| TeamMemberPreset {
            id: id.into(),
            name: id.into(),
            role_description: String::new(),
            is_manager: manager,
            provider,
            model: None,
            reasoning_effort: None,
            fast_mode: None,
            permission_mode: None,
            system_prompt: String::new(),
            sort_order: order,
        };
        let team = TeamPreset {
            id: "team-1".into(),
            name: "研发团队".into(),
            description: String::new(),
            dispatch_mode: DispatchMode::ConfirmBeforeDispatch,
            default_workspace_policy: WorkspacePolicy::Shared,
            watchdog_timeout_secs: 300,
            members: vec![
                member("frontend", Provider::Claude, false, 2),
                member("lead", Provider::Codex, true, 0),
                member("backend", Provider::Claude, false, 1),
                member("qa", Provider::Antigravity, false, 3),
                member("ops", Provider::Codex, false, 4),
            ],
            sort_order: 0,
            created_at: 0,
            updated_at: 0,
        };
        // Manager engine leads; the remaining engines follow sort_order, with
        // duplicates removed while preserving first-seen order.
        assert_eq!(
            team_provider_order(&team),
            vec![Provider::Codex, Provider::Claude, Provider::Antigravity]
        );
    }

    #[test]
    fn role_editor_open_close_and_delete_reset_index_safely() {
        let mut state = TeamsState::default();
        state.begin_create(Provider::Codex);
        state.form.add_member();
        state.form.add_member();
        assert_eq!(state.editing_member, None);

        state.open_member_editor(2);
        assert_eq!(state.editing_member, Some(2));

        // Reordering keeps the modal attached to the very same role.
        state.move_edited_member(true);
        assert_eq!(state.editing_member, Some(1));

        state.open_member_editor(1);
        state.delete_member(1);
        assert_eq!(state.form.members.len(), 2);
        assert_eq!(state.editing_member, None);

        // A stale index is dropped instead of pointing past the end.
        state.editing_member = Some(9);
        state.clamp_editor_index();
        assert_eq!(state.editing_member, None);

        state.open_member_editor(0);
        state.begin_template(template_software_team());
        assert_eq!(state.editing_member, None);

        state.open_member_editor(1);
        state.close_member_editor();
        assert_eq!(state.editing_member, None);
    }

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
            assert_eq!(manager_of(&team).unwrap().name, "Master");
        }
    }

    #[test]
    fn blank_team_uses_master_with_the_selected_provider() {
        let mut state = TeamsState::default();
        state.begin_create(Provider::Antigravity);
        state.form.name = "My team".into();
        let team = state.form.to_team(String::new()).unwrap();
        let manager = manager_of(&team).unwrap();
        assert_eq!(manager.name, "Master");
        assert_eq!(manager.provider, Provider::Antigravity);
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
                saved_team_id: None,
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
                saved_team_id: None,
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
                saved_team_id: None,
            }),
        );
        assert!(state.pending_write.is_some());
        assert!(state.creating);
    }

    #[test]
    fn duplicate_team_appends_copy_suffix_and_respects_length_limit() {
        let mut original = template_software_team().to_team("team_orig".into()).unwrap();
        original.created_at = 100;
        original.updated_at = 200;
        original.members[0].fast_mode = Some(true);

        let copy = original.duplicate();
        assert_eq!(copy.id, "");
        assert_eq!(copy.created_at, 0);
        assert_eq!(copy.updated_at, 0);
        assert_eq!(copy.name, "软件研发团队–copy");
        assert_eq!(copy.description, original.description);
        assert_eq!(copy.members.len(), original.members.len());
        assert_eq!(copy.members[0].fast_mode, Some(true));

        let copy2 = copy.duplicate();
        assert_eq!(copy2.name, "软件研发团队–copy–copy");

        let mut long_team = original.clone();
        long_team.name = "a".repeat(80);
        let long_copy = long_team.duplicate();
        assert!(long_copy.name.chars().count() <= 80);
        assert!(long_copy.name.ends_with("–copy"));
    }

    #[test]
    fn team_json_export_and_import_round_trip_and_validation() {
        let mut original = template_software_team().to_team("team_orig".into()).unwrap();
        original.created_at = 12345;
        original.updated_at = 67890;
        original.dispatch_mode = DispatchMode::AutoDispatch;
        original.default_workspace_policy = WorkspacePolicy::Worktree;
        original.watchdog_timeout_secs = 600;
        original.members[0].model = Some("gpt-5.4".into());
        original.members[0].reasoning_effort = Some("high".into());
        original.members[0].fast_mode = Some(true);
        original.members[1].system_prompt = "专注前端".into();

        let json = original.export_json().unwrap();
        let raw_val: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(raw_val["naro"], "team");
        assert_eq!(raw_val["version"], 1);
        assert!(raw_val["team"].get("id").is_none());
        assert!(raw_val["team"].get("created_at").is_none());

        let imported = TeamPreset::import_json(&json).unwrap();
        assert_eq!(imported.id, "");
        assert_eq!(imported.created_at, 0);
        assert_eq!(imported.updated_at, 0);
        assert_eq!(imported.name, original.name);
        assert_eq!(imported.description, original.description);
        assert_eq!(imported.dispatch_mode, DispatchMode::AutoDispatch);
        assert_eq!(imported.default_workspace_policy, WorkspacePolicy::Worktree);
        assert_eq!(imported.watchdog_timeout_secs, 600);
        assert_eq!(imported.members.len(), original.members.len());
        assert_eq!(imported.members[0].model.as_deref(), Some("gpt-5.4"));
        assert_eq!(imported.members[0].reasoning_effort.as_deref(), Some("high"));
        assert_eq!(imported.members[0].fast_mode, Some(true));
        assert_eq!(imported.members[1].system_prompt, "专注前端");

        // Bare TeamPreset JSON without envelope and without member id is also accepted.
        let bare = r#"{
            "id": "should-be-cleared",
            "name": "极简团队",
            "members": [
                { "name": "Master", "is_manager": true, "provider": "codex" }
            ]
        }"#;
        let bare_imported = TeamPreset::import_json(bare).unwrap();
        assert_eq!(bare_imported.id, "");
        assert_eq!(bare_imported.name, "极简团队");
        assert_eq!(bare_imported.members.len(), 1);
        assert_eq!(bare_imported.members[0].id, "");

        // Invalid inputs are rejected cleanly.
        assert!(TeamPreset::import_json("not json").is_err());
        assert!(TeamPreset::import_json(r#"{"naro":"routing_group","version":1,"team":{"name":"x","members":[]}}"#).is_err());
        assert!(TeamPreset::import_json(r#"{"naro":"team","version":99,"team":{"name":"x","members":[{"name":"m","is_manager":true,"provider":"codex"}]}}"#).is_err());
        assert!(TeamPreset::import_json(r#"{"name":"无 Master","members":[{"name":"a","is_manager":false,"provider":"codex"}]}"#).is_err());
        assert!(TeamPreset::import_json(r#"{"name":"重复ID","members":[{"id":"dup","name":"a","is_manager":true,"provider":"codex"},{"id":"dup","name":"b","is_manager":false,"provider":"claude"}]}"#).is_err());
    }

    #[test]
    fn duplicate_and_import_outcomes_select_new_team_and_preserve_dialog_on_error() {
        let team_a = template_software_team().to_team("team_a".into()).unwrap();
        let mut team_copy = team_a.duplicate();
        team_copy.id = "team_copy_id".into();

        let mut state = TeamsState::default();
        state.selected_id = Some("team_a".into());
        state.pending_write = Some(PendingWrite::Duplicate {
            name: team_copy.name.clone(),
        });
        state.apply_mutation_outcome(
            1,
            Some(&TeamMutationOutcome {
                key: "team-save:".into(),
                ok: true,
                error: None,
                saved_team_id: Some("team_copy_id".into()),
            }),
        );
        assert_eq!(state.notice.as_deref(), Some("已复制团队"));
        state.sync_selection(&[team_a.clone(), team_copy.clone()]);
        assert_eq!(state.selected_id.as_deref(), Some("team_copy_id"));
        assert_eq!(state.form.name, "软件研发团队–copy");

        // Failed import keeps the dialog open with error message.
        state.open_import_dialog();
        state.import_dialog.as_mut().unwrap().json = "{\"name\":\"x\"}".into();
        state.pending_write = Some(PendingWrite::Import { name: "x".into() });
        state.apply_mutation_outcome(
            2,
            Some(&TeamMutationOutcome {
                key: "team-save:".into(),
                ok: false,
                error: Some("导入失败".into()),
                saved_team_id: None,
            }),
        );
        assert!(state.import_dialog.is_some());
        assert_eq!(
            state.import_dialog.as_ref().unwrap().error.as_deref(),
            Some("导入失败")
        );

        // Successful import closes the dialog and selects the imported team.
        let mut team_imported = template_research_team()
            .to_team("team_imported_id".into())
            .unwrap();
        team_imported.name = "导入团队".into();
        state.pending_write = Some(PendingWrite::Import {
            name: team_imported.name.clone(),
        });
        state.apply_mutation_outcome(
            3,
            Some(&TeamMutationOutcome {
                key: "team-save:".into(),
                ok: true,
                error: None,
                saved_team_id: Some("team_imported_id".into()),
            }),
        );
        assert!(state.import_dialog.is_none());
        assert_eq!(state.notice.as_deref(), Some("已导入团队"));
        state.sync_selection(&[team_a, team_copy, team_imported]);
        assert_eq!(state.selected_id.as_deref(), Some("team_imported_id"));
    }

    #[test]
    fn export_team_filename_sanitizes_invalid_characters() {
        assert_eq!(export_team_filename("软件研发团队"), "软件研发团队.json");
        assert_eq!(export_team_filename("a/b:c*d"), "a-b-c-d.json");
        assert_eq!(export_team_filename("   ...  "), "naro-team.json");
    }

    #[test]
    fn editing_existing_team_keeps_saved_draft_until_async_refresh_arrives() {
        let original = template_software_team().to_team("team_a".into()).unwrap();
        let mut state = TeamsState::default();
        state.note_teams_seq(1);
        state.sync_selection(std::slice::from_ref(&original));
        assert_eq!(state.selected_id.as_deref(), Some("team_a"));

        // Edit the existing team and add a new member before saving.
        state.form.name = "更新后的研发团队".into();
        state.form.add_member();
        let added_idx = state.form.members.len() - 1;
        state.form.members[added_idx].name = "测试工程师".into();

        state.pending_write = Some(PendingWrite::Save {
            is_new: false,
            name: state.form.name.clone(),
        });
        state.apply_mutation_outcome(
            1,
            Some(&TeamMutationOutcome {
                key: "team-save:team_a".into(),
                ok: true,
                error: None,
                saved_team_id: Some("team_a".into()),
            }),
        );
        assert_eq!(state.notice.as_deref(), Some("已保存修改"));

        // Before `Event::Teams` arrives, `teams` still holds the stale preset and
        // `teams_seq` has not changed; the UI must NOT snap back to `original`.
        state.note_teams_seq(1);
        state.sync_selection(std::slice::from_ref(&original));
        assert_eq!(state.form.name, "更新后的研发团队");
        assert_eq!(state.form.members.len(), original.members.len() + 1);

        // Once the async refresh returns with `teams_seq` incremented, reload from
        // the server preset so backend-assigned fields (like member IDs) sync.
        let mut refreshed = state.form.to_team("team_a".into()).unwrap();
        refreshed.members[added_idx].id = "mem_backend_1".into();
        state.note_teams_seq(2);
        state.sync_selection(std::slice::from_ref(&refreshed));
        assert_eq!(state.form.name, "更新后的研发团队");
        assert_eq!(state.form.members[added_idx].id, "mem_backend_1");
    }

    #[test]
    fn external_team_update_auto_reloads_clean_form_and_preserves_open_editor() {
        let v1 = template_software_team().to_team("team_a".into()).unwrap();
        let mut state = TeamsState::default();
        state.sync_selection(std::slice::from_ref(&v1));
        assert_eq!(state.selected_id.as_deref(), Some("team_a"));
        assert!(!state.has_unsaved_changes());

        // User opens the QA member modal to inspect it without making local edits.
        state.open_member_editor(3);
        assert_eq!(state.editing_member, Some(3));

        // External agent updates master prompt and updates QA role in SQLite.
        let mut v2 = v1.clone();
        v2.members[0].system_prompt = "Master 负责亲自代码审查".into();
        v2.members[3].id = "qa_only".into();
        v2.members[3].name = "测试与回归验证".into();
        v2.members[3].system_prompt = "专注单测，不做代码审查".into();

        state.sync_selection(std::slice::from_ref(&v2));
        assert!(!state.external_update_available);
        assert_eq!(state.form.members[0].system_prompt, "Master 负责亲自代码审查");
        assert_eq!(state.form.members[3].id, "qa_only");
        assert_eq!(state.form.members[3].system_prompt, "专注单测，不做代码审查");
        assert_eq!(state.editing_member, Some(3));

        // Reordering members externally keeps the modal attached to the same member id.
        let mut v3 = v2.clone();
        v3.members.swap(2, 3);
        state.sync_selection(std::slice::from_ref(&v3));
        assert_eq!(state.editing_member, Some(2));
        assert_eq!(state.form.members[2].id, "qa_only");

        // Deleting members so the edited index is no longer valid closes the modal safely.
        let mut v4 = v3.clone();
        v4.members.truncate(2);
        state.sync_selection(std::slice::from_ref(&v4));
        assert_eq!(state.editing_member, None);
    }

    #[test]
    fn external_team_update_preserves_unsaved_draft_and_flags_reload() {
        let v1 = template_software_team().to_team("team_a".into()).unwrap();
        let mut state = TeamsState::default();
        state.sync_selection(std::slice::from_ref(&v1));

        // User makes an unsaved local edit.
        state.form.name = "用户未保存草稿".into();
        assert!(state.has_unsaved_changes());

        // External update arrives; local draft must NOT be clobbered.
        let mut v2 = v1.clone();
        v2.members[0].system_prompt = "外部新提示词".into();
        state.sync_selection(std::slice::from_ref(&v2));
        assert_eq!(state.form.name, "用户未保存草稿");
        assert_ne!(state.form.members[0].system_prompt, "外部新提示词");
        assert!(state.external_update_available);

        // User explicitly reloads the latest preset.
        state.load_team_into_form(&v2, true);
        assert_eq!(state.form.name, v2.name);
        assert_eq!(state.form.members[0].system_prompt, "外部新提示词");
        assert!(!state.external_update_available);
        assert!(!state.has_unsaved_changes());
    }

    #[test]
    fn reorder_team_ids_and_slots_cover_moves_and_noops() {
        let make = |id: &str, name: &str| {
            let mut team = template_software_team().to_team(id.into()).unwrap();
            team.name = name.into();
            team
        };
        let teams = vec![
            make("team_a", "A"),
            make("team_b", "B"),
            make("team_c", "C"),
        ];

        assert_eq!(
            reorder_team_ids(&teams, 1, 0),
            Some(vec!["team_b".into(), "team_a".into(), "team_c".into()])
        );
        assert_eq!(
            reorder_team_ids(&teams, 0, 2),
            Some(vec!["team_b".into(), "team_c".into(), "team_a".into()])
        );
        assert_eq!(
            reorder_team_ids(&teams, 2, 0),
            Some(vec!["team_c".into(), "team_a".into(), "team_b".into()])
        );
        assert_eq!(reorder_team_ids(&teams, 1, 1), None);
        assert_eq!(reorder_team_ids(&teams, 0, 5), None);

        // Slot-based drag-and-drop placement.
        assert_eq!(reorder_team_ids_by_slot(&teams, 0, 0), None);
        assert_eq!(reorder_team_ids_by_slot(&teams, 0, 1), None);
        assert_eq!(
            reorder_team_ids_by_slot(&teams, 0, 2),
            Some(vec!["team_b".into(), "team_a".into(), "team_c".into()])
        );
        assert_eq!(
            reorder_team_ids_by_slot(&teams, 0, 3),
            Some(vec!["team_b".into(), "team_c".into(), "team_a".into()])
        );
        assert_eq!(
            reorder_team_ids_by_slot(&teams, 2, 0),
            Some(vec!["team_c".into(), "team_a".into(), "team_b".into()])
        );
        assert_eq!(
            reorder_team_ids_by_slot(&teams, 2, 1),
            Some(vec!["team_a".into(), "team_c".into(), "team_b".into()])
        );
        assert_eq!(reorder_team_ids_by_slot(&teams, 2, 2), None);
        assert_eq!(reorder_team_ids_by_slot(&teams, 2, 3), None);
    }

    #[test]
    fn reordering_teams_preserves_selected_team_and_unsaved_draft() {
        let mut team_a = template_software_team().to_team("team_a".into()).unwrap();
        team_a.name = "A".into();
        team_a.sort_order = 0;
        let mut team_b = template_research_team().to_team("team_b".into()).unwrap();
        team_b.name = "B".into();
        team_b.sort_order = 1;

        let mut state = TeamsState::default();
        state.sync_selection(&[team_a.clone(), team_b.clone()]);
        assert_eq!(state.selected_id.as_deref(), Some("team_a"));

        // Make an unsaved local edit to team A.
        state.form.name = "A 草稿".into();
        assert!(state.has_unsaved_changes());

        // Reorder teams so B comes first and A moves to sort_order = 1.
        team_b.sort_order = 0;
        team_a.sort_order = 1;
        state.sync_selection(&[team_b, team_a]);

        assert_eq!(state.selected_id.as_deref(), Some("team_a"));
        assert_eq!(state.form.name, "A 草稿");
        assert!(!state.external_update_available);

        // Reorder mutation failure reports error without touching selection/draft.
        state.apply_mutation_outcome(
            1,
            Some(&TeamMutationOutcome {
                key: "team-reorder:list".into(),
                ok: false,
                error: Some("排序保存失败".into()),
                saved_team_id: None,
            }),
        );
        assert_eq!(state.error.as_deref(), Some("排序保存失败"));
        assert_eq!(state.form.name, "A 草稿");
    }

    fn fully_visible_text_rects(frame: &egui::FullOutput, needle: &str) -> Vec<Rect> {
        frame
            .shapes
            .iter()
            .filter_map(|clipped| {
                let egui::Shape::Text(text) = &clipped.shape else {
                    return None;
                };
                if !text.galley.text().contains(needle) {
                    return None;
                }
                let rect = text.visual_bounding_rect();
                (clipped.clip_rect.top() <= rect.top() + 1.
                    && clipped.clip_rect.bottom() >= rect.bottom() - 1.
                    && clipped.clip_rect.left() <= rect.left() + 1.
                    && clipped.clip_rect.right() >= rect.right() - 1.)
                    .then_some(rect)
            })
            .collect()
    }

    #[test]
    fn plan_approval_card_renders_all_items_without_collapsing_in_bottom_panel() {
        let ctx = egui::Context::default();
        setup(&ctx);
        Language::Chinese.apply(&ctx);

        let team = template_software_team().to_team("team-1".into()).unwrap();
        let worker_id = team
            .members
            .iter()
            .find(|m| !m.is_manager)
            .unwrap()
            .id
            .clone();
        let plan = DispatchPlan {
            id: "plan-1".into(),
            run_id: "run-1".into(),
            team_id: team.id.clone(),
            summary: "经跨系统排查，问题根因在订单侧：1）手动拆单拦截被注释且未扣减数量；2）订单维度提交售后时未暂停出库与拣货工作流。计划分两波并行修复并回归验证。".into(),
            items: vec![
                crate::orchestration::DispatchPlanItem {
                    task_key: "t1".into(),
                    member_id: worker_id.clone(),
                    title: "修复订单侧售后审批期间手动拆单与拣货暂停恢复逻辑".into(),
                    spec: "SPEC_ONE_UNIQUE_BODY".into(),
                    deps: vec![],
                    workspace_policy: WorkspacePolicy::Shared,
                },
                crate::orchestration::DispatchPlanItem {
                    task_key: "t2".into(),
                    member_id: worker_id,
                    title: "补齐发货单维度售后清理残留备货单与集成测试".into(),
                    spec: "SPEC_TWO_UNIQUE_BODY".into(),
                    deps: vec!["t1".into()],
                    workspace_policy: WorkspacePolicy::Worktree,
                },
            ],
            status: "pending".into(),
            feedback: None,
            created_at: 0,
            updated_at: 0,
        };

        let mut draft = PlanApprovalDraft::default();
        let mut time = 0.0_f64;
        let mut draw = |events| {
            time += 0.5;
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(980., 900.))),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    let palette = Palette::from_context(ctx);
                    let chat_bounds = ctx.available_rect();
                    let approval_max_height = (chat_bounds.height() * 0.45).clamp(140., 380.);
                    egui::TopBottomPanel::bottom("composer")
                        .show_separator_line(false)
                        .frame(
                            egui::Frame::new()
                                .fill(palette.conversation)
                                .inner_margin(Margin::symmetric(20, 16)),
                        )
                        .show(ctx, |ui| {
                            centered(ui, COLUMN, |ui| {
                                render_plan_approval_card(
                                    ui,
                                    palette,
                                    &plan,
                                    &team,
                                    &mut draft,
                                    false,
                                    false,
                                    approval_max_height,
                                );
                            });
                        });
                },
            )
        };

        // Run a couple frames so TopBottomPanel settles its height.
        let _ = draw(Vec::new());
        let _ = draw(Vec::new());
        let frame = draw(Vec::new());

        let summary_rects = fully_visible_text_rects(&frame, "计划分两波并行修复并回归验证");
        assert!(
            !summary_rects.is_empty(),
            "summary end must be fully visible and unclipped"
        );
        let task1 = fully_visible_text_rects(&frame, "修复订单侧售后审批期间手动拆单与拣货暂停恢复逻辑");
        let task2 = fully_visible_text_rects(&frame, "补齐发货单维度售后清理残留备货单与集成测试");
        assert_eq!(task1.len(), 1, "task 1 title should be fully visible");
        assert_eq!(task2.len(), 1, "task 2 title should be fully visible");
        assert!(
            task2[0].top() > task1[0].bottom(),
            "task 2 should sit cleanly below task 1"
        );

        let spec_toggles = fully_visible_text_rects(&frame, "任务说明");
        assert_eq!(
            spec_toggles.len(),
            2,
            "both task spec toggles should be fully visible"
        );
        let approve = fully_visible_text_rects(&frame, "确认开工");
        assert_eq!(approve.len(), 1);
        assert!(
            approve[0].top() > spec_toggles[1].bottom(),
            "action bar should sit below task 2"
        );

        // Clicking task 1's spec toggle opens only task 1's spec, not task 2's.
        let click_pos = spec_toggles[0].center();
        let _ = draw(vec![
            egui::Event::PointerMoved(click_pos),
            egui::Event::PointerButton {
                pos: click_pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
            egui::Event::PointerButton {
                pos: click_pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        let _ = draw(Vec::new());
        let expanded = draw(Vec::new());
        assert!(
            !fully_visible_text_rects(&expanded, "SPEC_ONE_UNIQUE_BODY").is_empty(),
            "task 1 spec should expand when clicked"
        );
        assert!(
            fully_visible_text_rects(&expanded, "SPEC_TWO_UNIQUE_BODY").is_empty(),
            "task 2 spec must remain collapsed when task 1 is toggled"
        );
    }

    #[test]
    fn plan_approval_card_scrolls_many_items_while_pinning_header_and_actions() {
        let ctx = egui::Context::default();
        setup(&ctx);
        Language::Chinese.apply(&ctx);

        let team = template_software_team().to_team("team-1".into()).unwrap();
        let worker_id = team
            .members
            .iter()
            .find(|m| !m.is_manager)
            .unwrap()
            .id
            .clone();
        let items = (1..=6)
            .map(|i| crate::orchestration::DispatchPlanItem {
                task_key: format!("t{i}"),
                member_id: worker_id.clone(),
                title: format!("第 {i} 项并行修复任务"),
                spec: format!("任务 {i} 的详细说明"),
                deps: vec![],
                workspace_policy: WorkspacePolicy::Shared,
            })
            .collect();
        let plan = DispatchPlan {
            id: "plan-many".into(),
            run_id: "run-1".into(),
            team_id: team.id.clone(),
            summary: "多项任务回归方案说明。".into(),
            items,
            status: "pending".into(),
            feedback: None,
            created_at: 0,
            updated_at: 0,
        };

        let mut draft = PlanApprovalDraft::default();
        let mut draw = |events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(980., 600.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    let palette = Palette::from_context(ctx);
                    let chat_bounds = ctx.available_rect();
                    let approval_max_height = (chat_bounds.height() * 0.45).clamp(140., 380.);
                    egui::TopBottomPanel::bottom("composer")
                        .show_separator_line(false)
                        .frame(
                            egui::Frame::new()
                                .fill(palette.conversation)
                                .inner_margin(Margin::symmetric(20, 16)),
                        )
                        .show(ctx, |ui| {
                            centered(ui, COLUMN, |ui| {
                                render_plan_approval_card(
                                    ui,
                                    palette,
                                    &plan,
                                    &team,
                                    &mut draft,
                                    false,
                                    false,
                                    approval_max_height,
                                );
                            });
                        });
                },
            )
        };

        let _ = draw(Vec::new());
        let _ = draw(Vec::new());
        let frame = draw(Vec::new());

        let header = fully_visible_text_rects(&frame, "方案与分工待审批");
        let task1 = fully_visible_text_rects(&frame, "第 1 项并行修复任务");
        let approve = fully_visible_text_rects(&frame, "确认开工");
        assert_eq!(header.len(), 1);
        assert_eq!(task1.len(), 1);
        assert_eq!(approve.len(), 1);
        assert!(
            header[0].top() > 140.,
            "card should leave room above for conversation history, header top = {}",
            header[0].top()
        );

        // Scroll inside the card body to reveal task 6.
        let scroll_pos = task1[0].center();
        let _ = draw(vec![
            egui::Event::PointerMoved(scroll_pos),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0., -4096.),
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        let scrolled = draw(Vec::new());
        assert_eq!(
            fully_visible_text_rects(&scrolled, "第 6 项并行修复任务").len(),
            1,
            "scrolling should bring the last task into view"
        );
        assert_eq!(
            fully_visible_text_rects(&scrolled, "方案与分工待审批").len(),
            1,
            "header should stay pinned while scrolling"
        );
        assert_eq!(
            fully_visible_text_rects(&scrolled, "确认开工").len(),
            1,
            "action bar should stay pinned while scrolling"
        );
    }
}
