//! Multi-member real-time streaming state for Naro smart teams (phase 3A).
//!
//! This module owns the *data* for the dynamic sub-tab bar and the member panes:
//! which members have actually been dispatched (plan B — no dispatch, no tab),
//! each member's live `Snapshot` / `Transcript`, and the per-member model and
//! permission overrides the user tweaks in the single fixed composer. It is
//! deliberately free of any `self.view` coupling so phase 3B can drop several
//! `TeamTabId`s into a custom split/grid without touching the manager view.

use super::*;
use crate::{
    engine::{Message, Role},
    orchestration::{LiveOrgTask, LiveTeamOrg, RunSnapshot, WorkerDispatch, build_live_team_org},
    service::{Approval, QuestionRequest},
};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

/// Identity of a sub-tab in the team workspace. `Manager` always comes first,
/// followed by the first-class `OrgChart` tab for team sessions; `Member` keys
/// are dispatch ids so a re-dispatched role keeps one unique tab.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum TeamTabId {
    Manager,
    OrgChart,
    Member(String),
}

/// How the visible team panes are laid out (phase 3B custom split / grid).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TeamLayoutMode {
    /// Single pane showing only the focused tab (1 slot).
    Single,
    /// Left / right two-pane split (2 slots).
    SplitHorizontal,
    /// Top / bottom two-pane split (2 slots).
    SplitVertical,
    /// One main slot on the left + two stacked slots on the right (3 slots).
    GridThree,
    /// 2×2 four-pane grid (4 slots).
    GridFour,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OrgChartOrientation {
    #[default]
    Horizontal,
    Vertical,
}

impl TeamLayoutMode {
    /// Number of visible slots for this mode.
    pub fn slot_count(self) -> usize {
        match self {
            Self::Single => 1,
            Self::SplitHorizontal | Self::SplitVertical => 2,
            Self::GridThree => 3,
            Self::GridFour => 4,
        }
    }

    /// The largest layout that fits `n` distinct tabs without duplicating a pane.
    fn from_slot_count(n: usize) -> Self {
        match n {
            0 | 1 => Self::Single,
            2 => Self::SplitHorizontal,
            3 => Self::GridThree,
            _ => Self::GridFour,
        }
    }
}

/// Clamp range for the split ratios.
const SPLIT_MIN: f32 = 0.22;
const SPLIT_MAX: f32 = 0.78;
const TRANSCRIPT_RETRY_DELAY: Duration = Duration::from_millis(500);
const TRANSCRIPT_RETRY_WINDOW: Duration = Duration::from_secs(8);

pub(super) struct TeamTranscriptRead {
    transcript: Option<Transcript>,
    snapshot: Option<Snapshot>,
}

/// Lifetime of the upward "work reported" pulse on an org-chart connection,
/// in egui seconds. Long enough for two Master-bound trips.
pub const ORG_RETURN_PULSE_SECS: f64 = 2.2;

/// 从「任务交付详情」定位到派发轮次后，目标消息的高亮时长（egui 秒）。
pub const TASK_HIGHLIGHT_SECS: f64 = 2.4;

/// org-chart 上一条任务在成员会话中的定位信息。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskLocator {
    pub task_id: String,
    pub title: String,
}

/// 「任务交付详情」弹窗状态：展示某角色下的某条任务，并可跳回派发轮次。
#[derive(Clone, Debug)]
pub struct TaskDetailModalState {
    pub dispatch_id: Option<String>,
    pub member_id: String,
    pub role_name: String,
    pub task: LiveOrgTask,
}

/// UI 逐帧消费的一次性任务滚动/高亮请求。`highlight` 为 `(消息下标, 高亮截止时刻)`。
#[derive(Clone, Debug, Default)]
pub struct TaskScrollContext {
    pub pending: Option<TaskLocator>,
    pub highlight: Option<(usize, f64)>,
}

/// Per-member pane state: history, live snapshot, and the model/permission
/// overrides bound to the single fixed composer when this member is focused.
#[derive(Clone)]
pub struct MemberPaneState {
    /// Keys `members` and provides a stable tab identity even when a pane is
    /// rendered detached from its map entry (phase 3B grids).
    #[allow(dead_code)]
    pub dispatch_id: String,
    pub member_id: Option<String>,
    pub member_name: String,
    pub title: String,
    pub provider: Provider,
    pub conversation_id: Option<String>,
    pub run_id: Option<String>,
    pub cwd: PathBuf,
    pub selection: ModelSelection,
    pub permission_mode: Option<String>,
    pub user_model_overridden: bool,
    pub user_permission_overridden: bool,
    pub transcript: Transcript,
    transcript_request: Option<uuid::Uuid>,
    transcript_run_id: Option<String>,
    transcript_dirty: bool,
    transcript_retry_started: Option<Instant>,
    last_transcript_refresh: Option<Instant>,
    last_dispatch_updated_at: i64,
    last_dispatch_ended_at: Option<i64>,
    pub snapshot: Option<Snapshot>,
    pub snapshot_pending: bool,
    pub direct_run_id: Option<String>,
    pub pending_send: bool,
    pub error: Option<String>,
    pub status: String,
    pub rework_count: u32,
    pub worktree_branch: Option<String>,
    pub output: String,
    /// Orchestration-worker approval / question (from the dispatch), if any.
    pub approval: Option<Approval>,
    pub question: Option<QuestionRequest>,
    /// Transient UI state for the in-pane "打回重做" feedback row.
    pub reject_open: bool,
    pub reject_feedback: String,
    /// Transient UI state for the two-step "清理 Worktree" confirmation.
    pub cleanup_confirm: bool,
    /// Set when the user sends an interjection from this member's composer; the
    /// chat pane consumes it once to scroll the freshly-sent bubble into view.
    pub reveal_bottom: bool,
    /// 「任务交付详情」请求定位到本成员会话的某条派发消息；chat pane 消费后清空。
    pub pending_scroll_task: Option<TaskLocator>,
    /// `(消息下标, egui 高亮截止时刻)`；到点后由 UI 清除高亮。
    pub highlighted_message: Option<(usize, f64)>,
}

impl MemberPaneState {
    pub fn from_dispatch(dispatch: &WorkerDispatch, run_cwd: &str) -> Self {
        let mut state = Self {
            dispatch_id: dispatch.id.clone(),
            member_id: dispatch.member_id.clone(),
            member_name: String::new(),
            title: dispatch.title.clone(),
            provider: dispatch.provider,
            conversation_id: dispatch.worker_session_id.clone(),
            run_id: dispatch.worker_run_id.clone(),
            cwd: PathBuf::new(),
            selection: ModelSelection {
                model: dispatch.model.clone(),
                reasoning_effort: dispatch.reasoning_effort.clone(),
                fast_mode: None,
            },
            permission_mode: dispatch.permission_mode.clone(),
            user_model_overridden: false,
            user_permission_overridden: false,
            transcript: Transcript::default(),
            transcript_request: None,
            transcript_run_id: dispatch.worker_run_id.clone(),
            transcript_dirty: dispatch.worker_session_id.is_some(),
            transcript_retry_started: None,
            last_transcript_refresh: None,
            last_dispatch_updated_at: dispatch.updated_at,
            last_dispatch_ended_at: dispatch.ended_at,
            snapshot: None,
            snapshot_pending: false,
            direct_run_id: None,
            pending_send: false,
            error: None,
            status: dispatch.status.clone(),
            rework_count: dispatch.rework_count,
            worktree_branch: dispatch.worktree_branch.clone(),
            output: dispatch.output.clone(),
            approval: dispatch.approval.clone(),
            question: dispatch.question.clone(),
            reject_open: false,
            reject_feedback: String::new(),
            cleanup_confirm: false,
            reveal_bottom: false,
            pending_scroll_task: None,
            highlighted_message: None,
        };
        state.member_name = member_name(&state.member_id, &dispatch.member_name);
        state.cwd = member_cwd(dispatch, run_cwd);
        state
    }

    /// Refresh non-user-editable fields from a fresh dispatch while preserving
    /// any model/permission the user just picked in the composer.
    pub fn sync_from_dispatch(&mut self, dispatch: &WorkerDispatch, run_cwd: &str) {
        let was_worker_live = self.is_worker_live();
        let conversation_changed = self.conversation_id != dispatch.worker_session_id;
        let run_changed = self.run_id != dispatch.worker_run_id;
        let dispatch_changed = self.last_dispatch_updated_at != dispatch.updated_at
            || self.last_dispatch_ended_at != dispatch.ended_at;
        self.member_id = dispatch.member_id.clone();
        self.member_name = member_name(&self.member_id, &dispatch.member_name);
        self.title = dispatch.title.clone();
        // A user-overridden engine/model must survive snapshot refreshes: only
        // reset provider + selection when the user has not hand-picked them.
        if !self.user_model_overridden {
            self.provider = dispatch.provider;
            self.selection = ModelSelection {
                model: dispatch.model.clone(),
                reasoning_effort: dispatch.reasoning_effort.clone(),
                fast_mode: None,
            };
        }
        self.conversation_id = dispatch.worker_session_id.clone();
        self.run_id = dispatch.worker_run_id.clone();
        self.cwd = member_cwd(dispatch, run_cwd);
        self.status = dispatch.status.clone();
        self.rework_count = dispatch.rework_count;
        self.worktree_branch = dispatch.worktree_branch.clone();
        self.output = dispatch.output.clone();
        self.approval = dispatch.approval.clone();
        self.question = dispatch.question.clone();
        if !self.user_permission_overridden {
            self.permission_mode = dispatch.permission_mode.clone();
        }

        if conversation_changed {
            self.transcript = Transcript::default();
            self.snapshot = None;
        }
        let worker_live = self.is_worker_live();
        if conversation_changed
            || run_changed
            || (!worker_live && (was_worker_live || dispatch_changed))
        {
            if conversation_changed || run_changed || was_worker_live {
                self.transcript_run_id.clone_from(&self.run_id);
            }
            self.mark_transcript_dirty();
        }
        self.last_dispatch_updated_at = dispatch.updated_at;
        self.last_dispatch_ended_at = dispatch.ended_at;
    }

    fn mark_transcript_dirty(&mut self) {
        self.transcript_dirty = self.conversation_id.is_some();
        self.transcript_request = None;
        self.transcript_retry_started = None;
        self.last_transcript_refresh = None;
    }

    fn start_transcript_refresh(&mut self, now: Instant) -> Option<uuid::Uuid> {
        if !self.transcript_dirty || self.transcript_request.is_some() {
            return None;
        }
        let started = *self.transcript_retry_started.get_or_insert(now);
        if now.duration_since(started) >= TRANSCRIPT_RETRY_WINDOW {
            self.transcript_dirty = false;
            return None;
        }
        if self
            .last_transcript_refresh
            .is_some_and(|last| now.duration_since(last) < TRANSCRIPT_RETRY_DELAY)
        {
            return None;
        }
        let request = uuid::Uuid::new_v4();
        self.transcript_request = Some(request);
        Some(request)
    }

    pub(super) fn finish_transcript_refresh(
        &mut self,
        request: uuid::Uuid,
        result: Result<TeamTranscriptRead, String>,
        now: Instant,
    ) {
        if self.transcript_request != Some(request) {
            return;
        }
        self.transcript_request = None;
        self.last_transcript_refresh = Some(now);
        let TeamTranscriptRead {
            transcript,
            snapshot,
        } = match result {
            Ok(read) => read,
            Err(problem) => {
                self.error = Some(problem);
                return;
            }
        };
        let live = self.live_run_id().is_some();
        let worker_running = snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.status == Status::Running);
        if !live && let Some(snapshot) = snapshot {
            self.snapshot = Some(snapshot);
        }
        let Some(transcript) = transcript else {
            return;
        };
        let history_count = self.transcript.messages.len();
        let handoff_pending = !live
            && (worker_running
                || self
                    .snapshot
                    .as_ref()
                    .is_some_and(|snapshot| !snapshot.appears_in(&transcript, history_count)));
        if transcript.messages.is_empty()
            || transcript.messages.len() < history_count
            || handoff_pending
        {
            return;
        }
        self.transcript = transcript;
        self.transcript_dirty = false;
        self.error = None;
        if !live {
            self.snapshot = None;
        }
    }

    /// True only while the dispatched worker itself is actively running (or
    /// blocked on approval/user input) *and* still carries a worker run id.
    /// The backend keeps the last `worker_run_id` after a task finishes, so a
    /// `completed`/`failed`/`stopped`/`circuit_broken` member is never "live".
    pub fn is_worker_live(&self) -> bool {
        matches!(
            self.status.as_str(),
            "starting" | "running" | "waiting_approval" | "waiting_user"
        ) && self.run_id.is_some()
    }

    /// The run id to stream / steer / stop right now: a user-steered direct run
    /// always wins; otherwise the worker run only counts while the worker is live.
    pub fn live_run_id(&self) -> Option<&str> {
        if let Some(direct) = self.direct_run_id.as_deref() {
            return Some(direct);
        }
        if self.is_worker_live() {
            self.run_id.as_deref()
        } else {
            None
        }
    }

    /// A cached snapshot can keep supplying reply text after its run is no longer live.
    /// Only the snapshot for the current live run can supply activity or pending input.
    pub fn live_snapshot(&self) -> Option<&Snapshot> {
        self.snapshot
            .as_ref()
            .filter(|snapshot| self.live_run_id() == Some(snapshot.run.id.as_str()))
    }

    /// Whether this member currently has anything live to stream.
    pub fn is_live(&self) -> bool {
        self.live_run_id().is_some()
    }
}

fn member_name(member_id: &Option<String>, snapshot: &Option<String>) -> String {
    snapshot
        .as_ref()
        .filter(|name| !name.trim().is_empty())
        .or(member_id.as_ref())
        .cloned()
        .unwrap_or_else(|| "成员".to_owned())
}

fn member_cwd(dispatch: &WorkerDispatch, run_cwd: &str) -> PathBuf {
    dispatch
        .worktree_path
        .as_ref()
        .filter(|path| !path.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(run_cwd))
}

/// Lightweight, per-conversation snapshot of the user's tab/split layout. It is
/// deliberately independent of `members`/`tabs`: only the *user-chosen* view
/// state is remembered, while live rows are re-derived from the fresh snapshot.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedTeamLayout {
    pub layout: TeamLayoutMode,
    pub slots: Vec<TeamTabId>,
    pub focused: TeamTabId,
    pub split_x: f32,
    pub split_y: f32,
    pub expanded_org_roles: HashSet<String>,
    pub org_chart_orientation: OrgChartOrientation,
}

/// The whole team workspace state, hung off `Desktop`.
pub struct TeamWorkspaceState {
    pub active_run_id: Option<String>,
    /// The conversation the workspace currently belongs to. Layout switching is
    /// keyed on this, never on the (per-turn) `active_run_id`.
    pub active_conversation_id: Option<String>,
    /// Remembered view state, keyed by conversation id. Kept across switches so
    /// returning to a team session restores its exact split/expanded state.
    pub saved_layouts: HashMap<String, SavedTeamLayout>,
    /// True only for a non-blank team session (team run or persisted/selected
    /// team binding). Ordinary single conversations never show team sub-tabs.
    pub team_active: bool,
    pub tabs: Vec<TeamTabId>,
    pub focused: TeamTabId,
    pub members: HashMap<String, MemberPaneState>,
    pub layout: TeamLayoutMode,
    pub split_x: f32,
    pub split_y: f32,
    pub slots: Vec<TeamTabId>,
    /// `member_id`s whose org-chart task list is expanded beyond the first 3.
    pub expanded_org_roles: HashSet<String>,
    pub org_chart_orientation: OrgChartOrientation,
    /// Last observed live-org status per `member_id`, used to detect the
    /// active → completed transition that fires a return pulse.
    pub last_org_role_statuses: HashMap<String, String>,
    /// Deadline (egui `ctx.input(|i| i.time)`) of each role's upward completion
    /// pulse. Entries outside their window are pruned on the next observation.
    pub org_return_pulses: HashMap<String, f64>,
    last_org_active_tasks: HashSet<String>,
    pub org_task_return_pulses: HashMap<String, f64>,
    /// 从 org-chart 任务卡片打开的「任务交付详情」弹窗。
    pub task_detail_modal: Option<TaskDetailModalState>,
}

impl Default for TeamWorkspaceState {
    fn default() -> Self {
        Self {
            active_run_id: None,
            active_conversation_id: None,
            saved_layouts: HashMap::new(),
            team_active: false,
            tabs: vec![TeamTabId::Manager],
            focused: TeamTabId::Manager,
            members: HashMap::new(),
            layout: TeamLayoutMode::Single,
            split_x: 0.5,
            split_y: 0.5,
            slots: vec![TeamTabId::Manager],
            expanded_org_roles: HashSet::new(),
            org_chart_orientation: OrgChartOrientation::default(),
            last_org_role_statuses: HashMap::new(),
            org_return_pulses: HashMap::new(),
            last_org_active_tasks: HashSet::new(),
            org_task_return_pulses: HashMap::new(),
            task_detail_modal: None,
        }
    }
}

impl TeamWorkspaceState {
    /// Plan B: only dispatched (non-cleared) members produce a tab, and that
    /// only applies to team sessions. Ordinary conversations stay on `Manager`.
    pub fn plan_tabs(dispatches: &[WorkerDispatch]) -> Vec<TeamTabId> {
        Self::plan_tabs_for(dispatches, false)
    }

    /// Full tab plan: team sessions always start with `[Manager, OrgChart]`;
    /// undispatched roles still never occupy a `Member` tab.
    pub fn plan_tabs_for(dispatches: &[WorkerDispatch], team_active: bool) -> Vec<TeamTabId> {
        let mut tabs = vec![TeamTabId::Manager];
        if team_active {
            tabs.push(TeamTabId::OrgChart);
            for dispatch in dispatches.iter().filter(|dispatch| !dispatch.cleared) {
                tabs.push(TeamTabId::Member(dispatch.id.clone()));
            }
        }
        tabs
    }

    /// Fully clear the transient view. Used only when leaving a conversation
    /// without a remembered layout; `saved_layouts` intentionally survives.
    pub fn reset(&mut self) {
        self.reset_transient();
        self.active_conversation_id = None;
    }

    /// Reset everything tied to the *currently open* conversation while keeping
    /// the per-conversation layout archive and the new conversation anchor.
    fn reset_transient(&mut self) {
        self.active_run_id = None;
        self.team_active = false;
        self.tabs = vec![TeamTabId::Manager];
        self.focused = TeamTabId::Manager;
        self.members.clear();
        self.layout = TeamLayoutMode::Single;
        self.split_x = 0.5;
        self.split_y = 0.5;
        self.slots = vec![TeamTabId::Manager];
        self.expanded_org_roles.clear();
        self.org_chart_orientation = OrgChartOrientation::default();
        self.last_org_role_statuses.clear();
        self.org_return_pulses.clear();
        self.last_org_active_tasks.clear();
        self.org_task_return_pulses.clear();
        self.task_detail_modal = None;
    }

    /// Legacy run-keyed reset. `sync_and_poll_team_workspace` must never call
    /// this for a same-conversation run change — use `switch_conversation`.
    pub fn switch_run(&mut self, run_id: Option<String>) {
        if self.active_run_id != run_id {
            self.reset();
            self.active_run_id = run_id;
        }
    }

    /// Flag a member pane to scroll to its newest bubble after a send. Called by
    /// `send_to_team_member`; kept on the state so it is unit-testable without a
    /// full `Desktop`/`egui::Context`.
    pub fn mark_member_reveal_bottom(&mut self, dispatch_id: &str) {
        if let Some(member) = self.members.get_mut(dispatch_id) {
            member.reveal_bottom = true;
        }
    }

    /// 标记某成员会话需要滚动到指定任务的派发轮次，并触发（尚未加载的）历史加载。
    pub fn mark_task_locator(&mut self, dispatch_id: &str, locator: TaskLocator) {
        if let Some(member) = self.members.get_mut(dispatch_id) {
            member.pending_scroll_task = Some(locator);
            // 定位到历史消息时不再抢占到底部，交由 locator 决定滚动目标。
            member.reveal_bottom = false;
            // 让未加载的历史触发一次加载。
            member.mark_transcript_dirty();
        }
    }

    /// Snapshot the current conversation's user-chosen view state, if any.
    pub fn save_current_layout(&mut self) {
        let Some(id) = self.active_conversation_id.clone() else {
            return;
        };
        self.saved_layouts.insert(
            id,
            SavedTeamLayout {
                layout: self.layout,
                slots: self.slots.clone(),
                focused: self.focused.clone(),
                split_x: self.split_x,
                split_y: self.split_y,
                expanded_org_roles: self.expanded_org_roles.clone(),
                org_chart_orientation: self.org_chart_orientation,
            },
        );
    }

    /// Switch to another conversation (or `None` for a blank/new session).
    /// Returns `true` when a previously saved layout was restored; the caller
    /// should then re-run `reconcile_slots()` after the fresh snapshot/tabs are
    /// synced so stale dispatch ids are replaced while valid tabs stay in place.
    pub fn switch_conversation(&mut self, conversation_id: Option<String>) -> bool {
        if self.active_conversation_id == conversation_id {
            return false;
        }
        self.save_current_layout();
        let saved = conversation_id
            .as_ref()
            .and_then(|id| self.saved_layouts.get(id).cloned());
        self.reset_transient();
        self.active_conversation_id = conversation_id;
        let Some(saved) = saved else {
            return false;
        };
        self.layout = saved.layout;
        self.slots = saved.slots;
        self.focused = saved.focused;
        self.split_x = saved.split_x;
        self.split_y = saved.split_y;
        self.expanded_org_roles = saved.expanded_org_roles;
        self.org_chart_orientation = saved.org_chart_orientation;
        true
    }

    /// Start return pulses on observed active → completed transitions, including
    /// tasks whose role still has other work. `now` is egui time.
    pub fn track_org_statuses(&mut self, org: &LiveTeamOrg, now: f64) {
        let mut active_tasks = HashSet::new();
        for role in &org.roles {
            if role.status == "completed"
                && self
                    .last_org_role_statuses
                    .get(&role.member_id)
                    .is_some_and(|previous| Self::is_active_org_status(previous))
            {
                self.org_return_pulses
                    .insert(role.member_id.clone(), now + ORG_RETURN_PULSE_SECS);
            }
            self.last_org_role_statuses
                .insert(role.member_id.clone(), role.status.clone());
            for task in &role.tasks {
                if task.status == "completed" {
                    if self.last_org_active_tasks.contains(&task.task_id) {
                        self.org_task_return_pulses
                            .insert(task.task_id.clone(), now + ORG_RETURN_PULSE_SECS);
                    }
                } else {
                    self.org_task_return_pulses.remove(&task.task_id);
                    if Self::is_active_org_status(&task.status) {
                        active_tasks.insert(task.task_id.clone());
                    }
                }
            }
        }
        self.last_org_active_tasks = active_tasks;
        self.org_return_pulses.retain(|_, deadline| *deadline > now);
        self.org_task_return_pulses
            .retain(|_, deadline| *deadline > now);
    }

    fn is_active_org_status(status: &str) -> bool {
        matches!(
            status,
            "working" | "reworking" | "waiting_approval" | "waiting_user"
        )
    }

    /// Fraction (0..=1) of an upward return pulse that has elapsed, or `None`
    /// when the role has no live pulse. Exposed for rendering/tests; the chart
    /// itself works off the deadline map directly.
    #[allow(dead_code)]
    pub fn org_return_pulse_progress(&self, member_id: &str, now: f64) -> Option<f32> {
        let deadline = *self.org_return_pulses.get(member_id)?;
        let remaining = (deadline - now).clamp(0., ORG_RETURN_PULSE_SECS);
        Some((1. - remaining / ORG_RETURN_PULSE_SECS) as f32)
    }

    pub fn sync_tabs(&mut self, snapshot: &RunSnapshot) {
        let tabs = Self::plan_tabs_for(&snapshot.dispatches, self.team_active);
        if !tabs.contains(&self.focused) {
            self.focused = TeamTabId::Manager;
        }
        self.tabs = tabs;
        self.reconcile_slots();
    }

    /// Keep the `[Manager, OrgChart]` header alive during the planning phase,
    /// before the backend has produced an `OrchestrationRun`.
    ///
    /// When `team_active` is still true and this session already has an
    /// `active_run_id`, a missing snapshot is transient — preserve existing
    /// member tabs, focus, and split slots until a fresh snapshot arrives.
    pub fn sync_team_active_tabs(&mut self) {
        if self.team_active && self.active_run_id.is_some() {
            if !self.tabs.contains(&TeamTabId::Manager) {
                self.tabs.insert(0, TeamTabId::Manager);
            }
            if !self.tabs.contains(&TeamTabId::OrgChart) {
                self.tabs.insert(1, TeamTabId::OrgChart);
            }
            return;
        }
        let tabs = Self::plan_tabs_for(&[], self.team_active);
        if !tabs.contains(&self.focused) {
            self.focused = TeamTabId::Manager;
        }
        self.tabs = tabs;
        self.reconcile_slots();
    }

    pub fn sync_members(&mut self, snapshot: &RunSnapshot) {
        let run_cwd = snapshot.run.cwd.clone();
        let active: HashSet<String> = snapshot
            .dispatches
            .iter()
            .filter(|dispatch| !dispatch.cleared)
            .map(|dispatch| dispatch.id.clone())
            .collect();
        self.members.retain(|id, _| active.contains(id));
        for dispatch in snapshot.dispatches.iter().filter(|dispatch| !dispatch.cleared) {
            match self.members.get_mut(&dispatch.id) {
                Some(member) => member.sync_from_dispatch(dispatch, &run_cwd),
                None => {
                    self.members
                        .insert(dispatch.id.clone(), MemberPaneState::from_dispatch(dispatch, &run_cwd));
                }
            }
        }
    }

    #[allow(dead_code)]
    pub fn member(&self, dispatch_id: &str) -> Option<&MemberPaneState> {
        self.members.get(dispatch_id)
    }

    #[allow(dead_code)]
    pub fn member_mut(&mut self, dispatch_id: &str) -> Option<&mut MemberPaneState> {
        self.members.get_mut(dispatch_id)
    }

    pub fn focused_member_id(&self) -> Option<&str> {
        match &self.focused {
            TeamTabId::Member(id) => Some(id.as_str()),
            // OrgChart keeps the single fixed composer aimed at the Manager.
            TeamTabId::Manager | TeamTabId::OrgChart => None,
        }
    }

    /// Toggle the "查看更多" state of a role card on the org chart.
    pub fn toggle_org_role_expanded(&mut self, member_id: &str) {
        if !self.expanded_org_roles.remove(member_id) {
            self.expanded_org_roles.insert(member_id.to_owned());
        }
    }

    /// Jump from an org-chart node to any tab (manager, member, or the chart
    /// itself). In single mode the pane is simply focused. In multi-slot mode an
    /// already-visible tab is focused in place; otherwise it takes a slot other
    /// than the one holding the chart (so "left chart, right target" works with
    /// one click — including clicking the Master node).
    pub fn reveal_tab(&mut self, tab: TeamTabId) -> bool {
        if !self.tabs.contains(&tab) {
            return false;
        }
        if self.layout == TeamLayoutMode::Single {
            self.focus(tab);
            return true;
        }
        if self.slot_of(&tab).is_some() {
            self.focused = tab;
            return true;
        }
        let chart_slot = self.slot_of(&TeamTabId::OrgChart);
        let index = (0..self.slots.len())
            .find(|index| Some(*index) != chart_slot && self.slots[*index] != self.focused)
            .or_else(|| (0..self.slots.len()).find(|index| Some(*index) != chart_slot))
            .unwrap_or(0);
        self.assign_slot(index, tab);
        true
    }

    /// Convenience wrapper for org-chart role nodes.
    pub fn reveal_member_tab(&mut self, dispatch_id: String) -> bool {
        self.reveal_tab(TeamTabId::Member(dispatch_id))
    }

    pub fn focus(&mut self, tab: TeamTabId) {
        if self.focused != tab
            && let TeamTabId::Member(id) = &tab
            && let Some(member) = self.members.get_mut(id)
            && !member.transcript_dirty
            && member.transcript.messages.is_empty()
        {
            member.mark_transcript_dirty();
        }
        self.focused = tab.clone();
        if self.layout == TeamLayoutMode::Single || self.slots.is_empty() {
            self.slots = vec![tab];
        }
    }

    /// The slot index currently holding `tab`, if any.
    pub fn slot_of(&self, tab: &TeamTabId) -> Option<usize> {
        self.slots.iter().position(|slot| slot == tab)
    }

    /// Switch the layout mode, preserving already-selected slots and filling any
    /// newly-created slots from `self.tabs` (never showing the same tab twice, and
    /// always keeping `focused` in a visible slot).
    pub fn set_layout(&mut self, mode: TeamLayoutMode) {
        self.layout = mode;
        self.split_x = self.split_x.clamp(SPLIT_MIN, SPLIT_MAX);
        self.split_y = self.split_y.clamp(SPLIT_MIN, SPLIT_MAX);
        if mode == TeamLayoutMode::Single {
            self.slots = vec![self.focused.clone()];
            return;
        }
        self.fill_slots();
    }

    /// Switch a slot to `tab`. If `tab` already lives in another slot the two
    /// slots swap so the same conversation never appears twice, and `focused`
    /// follows the new tab.
    pub fn assign_slot(&mut self, slot_index: usize, tab: TeamTabId) {
        if self.layout == TeamLayoutMode::Single || self.slots.is_empty() {
            self.focus(tab);
            return;
        }
        let index = slot_index.min(self.slots.len() - 1);
        if let Some(existing) = self.slot_of(&tab) {
            self.slots.swap(index, existing);
        } else {
            self.slots[index] = tab.clone();
        }
        self.focus(tab);
    }

    /// Reconcile `slots` after `sync_tabs`: drop slots whose dispatch id no longer
    /// exists, de-duplicate, re-fill to the layout's slot count, and force single
    /// mode whenever `tabs.len() <= 1`. Never leaves a dangling id or an out-of-
    /// range slot behind.
    pub fn reconcile_slots(&mut self) {
        self.split_x = self.split_x.clamp(SPLIT_MIN, SPLIT_MAX);
        self.split_y = self.split_y.clamp(SPLIT_MIN, SPLIT_MAX);
        if self.tabs.len() <= 1 {
            self.layout = TeamLayoutMode::Single;
            self.focused = TeamTabId::Manager;
            self.slots = vec![TeamTabId::Manager];
            return;
        }
        if !self.tabs.contains(&self.focused) {
            self.focused = TeamTabId::Manager;
        }
        let valid: HashSet<TeamTabId> = self.tabs.iter().cloned().collect();
        let mut seen = HashSet::new();
        self.slots.retain(|tab| valid.contains(tab) && seen.insert(tab.clone()));
        if self.layout == TeamLayoutMode::Single {
            self.slots = vec![self.focused.clone()];
            return;
        }
        self.fill_slots();
    }

    /// Shared slot-fill: de-duplicate, keep `focused` visible, then pad/trim to
    /// `self.layout.slot_count()` using tabs not yet shown (in `self.tabs` order).
    /// The layout is first clamped to the number of available tabs so a slot is
    /// never duplicated and `slots` never holds a dangling id.
    fn fill_slots(&mut self) {
        let available = self.tabs.len().max(1);
        if self.layout.slot_count() > available {
            self.layout = TeamLayoutMode::from_slot_count(available);
        }
        let target = self.layout.slot_count();
        let valid: HashSet<TeamTabId> = self.tabs.iter().cloned().collect();
        let mut seen = HashSet::new();
        self.slots.retain(|tab| valid.contains(tab) && seen.insert(tab.clone()));

        // When trimming, never drop the focused tab out of view.
        if self.slots.len() > target
            && let Some(pos) = self.slots.iter().position(|tab| *tab == self.focused)
            && pos >= target
        {
            self.slots.swap(0, pos);
        }
        self.slots.truncate(target);

        while self.slots.len() < target {
            let next = self
                .tabs
                .iter()
                .find(|tab| !self.slots.contains(tab))
                .cloned();
            let Some(tab) = next else { break };
            self.slots.push(tab);
        }
        if !self.slots.contains(&self.focused) && !self.slots.is_empty() {
            self.slots[0] = self.focused.clone();
        }
    }
}

/// 在成员会话消息里找到任务对应的派发提示下标。
///
/// 优先级：带反引号的精确任务 id → 裸任务 id → 非空任务标题。若有返工多轮，
/// 取首次派发轮次，因为那才是任务最初的交付轮次。空 task_id 时跳过前两阶段，
/// 避免把 `` (`) `` 这类的空格式当成有效匹配，直接走标题兜底。
pub fn find_task_message_index(messages: &[Message], task_id: &str, title: &str) -> Option<usize> {
    if !task_id.is_empty() {
        let exact = format!("(`{}`)", task_id);
        if let Some(index) = messages
            .iter()
            .position(|message| message.role == Role::User && message.text.contains(&exact))
        {
            return Some(index);
        }
        if let Some(index) = messages
            .iter()
            .position(|message| message.role == Role::User && message.text.contains(task_id))
        {
            return Some(index);
        }
    }
    if !title.is_empty()
        && let Some(index) = messages
            .iter()
            .position(|message| message.role == Role::User && message.text.contains(title))
    {
        return Some(index);
    }
    None
}

impl Desktop {
    /// The dispatch id of the member the single composer is currently aimed at.
    pub(super) fn focused_member_dispatch_id(&self) -> Option<String> {
        self.team_workspace.focused_member_id().map(str::to_owned)
    }

    /// Resolve the current view's team run snapshot, if any.
    pub(super) fn team_run_snapshot(&self) -> Option<Arc<RunSnapshot>> {
        if self.view.is_new() {
            return None;
        }
        self.view
            .id
            .as_deref()
            .and_then(|conv_id| self.collaborations.run_for_conversation(self.view.provider, conv_id))
    }

    /// The org chart to render: the backend aggregate when a run exists, or a
    /// Master-only planning chart for a team session whose first message has
    /// not yet produced an `OrchestrationRun`.
    pub(super) fn team_org_chart(&self) -> Option<LiveTeamOrg> {
        if let Some(snapshot) = self.team_run_snapshot() {
            return Some(snapshot.live_org.clone().unwrap_or_else(|| {
                build_live_team_org(
                    &snapshot.run,
                    snapshot.team.as_ref(),
                    snapshot.pending_plan.as_ref(),
                    &snapshot.tasks,
                    &snapshot.dispatches,
                )
            }));
        }
        if self.view.is_new() {
            return None;
        }
        let team_id = self.effective_team_id(self.view.provider, self.view.id.as_deref())?;
        let team = self.collaborations.team_by_id(&team_id)?;
        Some(LiveTeamOrg::planning_only(
            team,
            self.view.run.is_some() || self.view.snapshot.is_some() || self.view.pending(),
        ))
    }

    /// Called from `poll.rs`: keep tabs/members in sync with the current team run
    /// and stream live snapshots + transcripts for each dispatched member.
    pub(super) fn sync_and_poll_team_workspace(&mut self, ctx: &egui::Context) {
        // Conversation identity — not the per-turn run id — decides whether the
        // workspace belongs to a different session. A new run id inside the same
        // conversation is just an incremental snapshot update.
        let conversation_id = if self.view.is_new() {
            None
        } else {
            self.view.id.clone()
        };
        let restored = self.team_workspace.switch_conversation(conversation_id);
        let snapshot = self.team_run_snapshot();
        let team_active = !self.view.is_new()
            && (snapshot.as_ref().is_some_and(|snapshot| {
                snapshot.team.is_some() || snapshot.run.team_id.is_some()
            }) || self
                .effective_team_id(self.view.provider, self.view.id.as_deref())
                .is_some());
        let orchestration_ready =
            self.collaborations.runs_loaded && self.collaborations.teams_loaded;
        if snapshot.is_none()
            && !self.view.is_new()
            && !self.collaborations.access_revoked
            && !orchestration_ready
        {
            // Orchestration payloads are still loading (startup / remote
            // switch): preserve any active or restored team tabs, focus, and
            // split layout until the initial `runs` + `teams` responses arrive.
            if team_active && !self.team_workspace.team_active {
                self.team_workspace.team_active = true;
                if self.team_workspace.focused == TeamTabId::Manager
                    && self.team_workspace.tabs.len() <= 1
                {
                    self.team_workspace.sync_team_active_tabs();
                }
            }
            return;
        }
        self.team_workspace.team_active = team_active;

        let Some(snapshot) = snapshot else {
            // Planning stage (or a momentarily missing snapshot): keep tabs live
            // but NEVER reset layout / slots / focus / splits for this session.
            self.team_workspace.sync_team_active_tabs();
            if restored {
                self.team_workspace.reconcile_slots();
            }
            return;
        };
        // Same session, new run: advance the anchor without dropping the view.
        self.team_workspace.active_run_id = Some(snapshot.run.id.clone());
        self.team_workspace.sync_tabs(&snapshot);
        self.team_workspace.sync_members(&snapshot);
        if restored {
            // Restored slots must survive as-is; only stale dispatch tabs are
            // replaced by `reconcile_slots`.
            self.team_workspace.reconcile_slots();
        }

        let org = snapshot.live_org.clone().unwrap_or_else(|| {
            build_live_team_org(
                &snapshot.run,
                snapshot.team.as_ref(),
                snapshot.pending_plan.as_ref(),
                &snapshot.tasks,
                &snapshot.dispatches,
            )
        });
        let now = ctx.input(|input| input.time);
        self.team_workspace.track_org_statuses(&org, now);

        let dispatch_ids: Vec<String> = self.team_workspace.members.keys().cloned().collect();
        for dispatch_id in dispatch_ids {
            self.poll_team_member(ctx, &dispatch_id);
        }

        if self
            .team_workspace
            .members
            .values()
            .any(MemberPaneState::is_live)
        {
            ctx.request_repaint_after(Duration::from_millis(400));
        }
    }

    fn poll_team_member(&mut self, ctx: &egui::Context, dispatch_id: &str) {
        let (run_id, remote) = match self.team_workspace.members.get(dispatch_id) {
            Some(member) => (member.live_run_id().map(str::to_owned), self.remote.is_some()),
            None => return,
        };
        if let Some(run_id) = run_id {
            if remote {
                let in_flight = self
                    .team_workspace
                    .members
                    .get(dispatch_id)
                    .is_some_and(|member| member.snapshot_pending);
                if in_flight {
                    self.poll_team_transcript(ctx, dispatch_id);
                    return;
                }
                if let Some(member) = self.team_workspace.members.get_mut(dispatch_id) {
                    member.snapshot_pending = true;
                }
                let remote = self.remote.clone().expect("remote branch");
                let dispatch_id = dispatch_id.to_owned();
                self.background(ctx, move |_| {
                    Update::TeamSnapshot(dispatch_id, run_id.clone(), remote.snapshot(&run_id))
                });
            } else {
                let result: Result<Option<Snapshot>, String> = match self.service.run(&run_id) {
                    Ok(run) => Ok(Some(run.snapshot())),
                    Err(_) => Ok(None),
                };
                if let Some(member) = self.team_workspace.members.get_mut(dispatch_id) {
                    apply_member_snapshot(member, &run_id, result.unwrap_or(None));
                }
            }
        }
        self.poll_team_transcript(ctx, dispatch_id);
    }

    fn poll_team_transcript(&mut self, ctx: &egui::Context, dispatch_id: &str) {
        let Some(member) = self.team_workspace.members.get_mut(dispatch_id) else {
            return;
        };
        let Some(conv_id) = member.conversation_id.clone() else {
            return;
        };
        let Some(request) = member.start_transcript_refresh(Instant::now()) else {
            return;
        };
        // A dispatch report can arrive before the underlying run is finished.
        // Probe that run before reading history, on either a local or remote host.
        let run_to_probe = if member.is_live() {
            None
        } else {
            member.transcript_run_id.clone()
        };
        let dispatch_id = dispatch_id.to_owned();
        self.background(ctx, move |workspace| {
            let result = (|| {
                let snapshot = match (run_to_probe, &workspace) {
                    (Some(id), Workspace::Local(service)) => {
                        service.run(&id).ok().map(|run| run.snapshot())
                    }
                    (Some(id), Workspace::Remote(remote)) => remote.snapshot(&id)?,
                    (None, _) => None,
                };
                let transcript = if snapshot
                    .as_ref()
                    .is_some_and(|snapshot| snapshot.status == Status::Running)
                {
                    None
                } else {
                    workspace
                        .history(&conv_id, true, None)
                        .map_err(|error| error.message)?
                        .1
                };
                Ok(TeamTranscriptRead { transcript, snapshot })
            })();
            Update::TeamTranscript(dispatch_id, request, result)
        });
    }

    /// 从「任务交付详情」弹窗跳到对应成员的会话，定位并高亮任务的派发轮次。
    pub(super) fn locate_task_in_conversation(
        &mut self,
        ctx: &egui::Context,
        dispatch_id: Option<String>,
        locator: TaskLocator,
    ) {
        self.team_workspace.task_detail_modal = None;
        if let Some(dispatch_id) = dispatch_id {
            self.team_workspace.reveal_member_tab(dispatch_id.clone());
            self.team_workspace.mark_task_locator(&dispatch_id, locator);
            self.poll_team_transcript(ctx, &dispatch_id);
        }
        ctx.request_repaint();
    }

    /// Send the single composer draft to the focused team member.
    pub(super) fn send_to_team_member(&mut self, ctx: &egui::Context, dispatch_id: String) {
        if !self.view.has_draft() {
            return;
        }
        let Some(member) = self.team_workspace.members.get(&dispatch_id) else {
            self.note = Some("该成员已不存在".into());
            return;
        };
        let Some(conversation_id) = member.conversation_id.clone() else {
            self.note = Some("该成员尚未建立子会话".into());
            return;
        };
        if !self.view.references.is_empty()
            && member.direct_run_id.is_none()
            && member.is_worker_live()
        {
            self.note = Some("请等成员完成当前任务后，再发送带会话引用的消息。".into());
            return;
        }
        let provider = member.provider;
        let cwd = member.cwd.clone();
        let selection = member.selection.clone();
        let permission_mode = member.permission_mode.clone();
        let run_id = member.live_run_id().map(str::to_owned);

        let message_id = uuid::Uuid::new_v4();
        let catalog = self.models.get(&provider);
        let model = selection
            .model
            .clone()
            .or_else(|| catalog.and_then(|catalog| catalog.default_model.clone()));
        let options = ModelOptions {
            model,
            reasoning_effort: selection.reasoning_effort.clone(),
            fast_mode: selection.fast_mode,
            permission_mode,
            approval_policy: None,
            collaboration_mode: None,
        };
        let draft = ComposerDraft {
            text: std::mem::take(&mut self.view.draft),
            images: std::mem::take(&mut self.view.attachments),
            local_files: std::mem::take(&mut self.view.local_files),
            references: std::mem::take(&mut self.view.references),
            startup: self.view.startup.clone(),
            withdrawn: std::mem::take(&mut self.view.editing_withdrawn),
            provider: None,
            selection: None,
        };
        let request = TurnRequest {
            materials_only: false,
            orchestration: None,
            helper_tools: None,
            provider,
            conversation_id: Some(conversation_id),
            client_message_id: Some(message_id),
            session_id: None,
            cwd,
            additional_directories: Vec::new(),
            context_files: Vec::new(),
            agent: None,
            worktree: None,
            project_id: self.view.project_id.clone(),
            routing_enabled: None,
            routing_mode: None,
            routing_group_id: None,
            options,
            prompt: draft.text.clone(),
            images: Vec::new(),
            conversation_reference_ids: draft
                .references
                .iter()
                .map(|reference| reference.id.clone())
                .collect(),
            local_files: draft.local_files.clone(),
        };
        let mode = if run_id.is_some()
            && provider.supports_steering()
            && draft.references.is_empty()
            && !draft.withdrawn
        {
            self.send_mode
        } else {
            SendMode::Queue
        };
        if let Some(member) = self.team_workspace.members.get_mut(&dispatch_id) {
            member.pending_send = true;
            member.error = None;
        }
        // The pane will scroll this newly-sent interjection into view once.
        self.team_workspace.mark_member_reveal_bottom(&dispatch_id);
        self.note = None;
        self.background(ctx, move |workspace| {
            Update::MemberSubmitted(
                dispatch_id,
                workspace
                    .submit(run_id.as_deref(), mode, request, draft.images.clone())
                    .map_err(|failure| (failure, draft)),
            )
        });
    }

    /// Stop the focused team member's live run (orchestration worker or direct run).
    pub(super) fn stop_team_member(&mut self, ctx: &egui::Context, dispatch_id: &str) {
        let (worker_live, direct_run) = match self.team_workspace.members.get(dispatch_id) {
            Some(member) => (member.is_worker_live(), member.direct_run_id.clone()),
            None => return,
        };
        if worker_live {
            self.collaborations.action(
                ctx,
                format!("stop-worker:{dispatch_id}"),
                serde_json::json!({"action": "stop_worker", "dispatch_id": dispatch_id}),
            );
        }
        if let Some(run_id) = direct_run {
            let dispatch_id = dispatch_id.to_owned();
            if let Some(remote) = self.remote.clone() {
                self.background(ctx, move |_| {
                    let result = remote.stop(&run_id).map(|_| ());
                    Update::TeamStop(dispatch_id, run_id, result)
                });
            } else {
                let result = self
                    .service
                    .run(&run_id)
                    .map(|run| run.stop());
                if let Some(member) = self.team_workspace.members.get_mut(&dispatch_id) {
                    if let Err(problem) = result {
                        member.error = Some(problem);
                    }
                }
            }
        }
    }
}

pub(super) fn apply_member_snapshot(
    member: &mut MemberPaneState,
    run_id: &str,
    snapshot: Option<Snapshot>,
) {
    if member.live_run_id() != Some(run_id) {
        return;
    }
    let direct = member.direct_run_id.as_deref() == Some(run_id);
    match snapshot {
        Some(snapshot) => {
            let finished = snapshot.status != Status::Running;
            let already_finished = member.snapshot.as_ref().is_some_and(|previous| {
                previous.run.id == run_id && previous.status != Status::Running
            });
            member.snapshot = Some(snapshot);
            if finished && !already_finished {
                member.transcript_run_id = Some(run_id.to_owned());
                member.mark_transcript_dirty();
            }
            if finished && direct {
                member.direct_run_id = None;
            }
        }
        None if direct => {
            member.direct_run_id = None;
            member.transcript_run_id = Some(run_id.to_owned());
            member.mark_transcript_dirty();
        }
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orchestration::{
        LiveOrgManager, LiveOrgRole, LiveTeamOrg, OrchestrationRun, WorkerDispatch,
    };

    fn dispatch(id: &str, member_id: &str, status: &str, cleared: bool) -> WorkerDispatch {
        WorkerDispatch {
            id: id.into(),
            run_id: "run-1".into(),
            task_id: format!("task-{id}"),
            title: format!("任务 {id}"),
            spec: String::new(),
            provider: Provider::Codex,
            model: Some("gpt-5".into()),
            reasoning_effort: Some("high".into()),
            permission_mode: Some("acceptEdits".into()),
            worktree_mode: "current".into(),
            worktree_path: None,
            worktree_branch: None,
            base_commit: None,
            worker_session_id: Some(format!("conv-{id}")),
            worker_run_id: Some(format!("run-{id}")),
            status: status.into(),
            outcome: None,
            summary: String::new(),
            files_modified: Vec::new(),
            output: String::new(),
            error: None,
            reported_model: None,
            progress_note: None,
            progress_updated_at: None,
            approval: None,
            question: None,
            retry_of_dispatch_id: None,
            failure_count: 0,
            depth: 0,
            keep_open: false,
            cleared,
            origin_client_id: None,
            created_at: 0,
            updated_at: 0,
            ended_at: None,
            member_id: Some(member_id.into()),
            member_name: None,
            wave_id: None,
            rework_count: 0,
            last_activity_at: None,
        }
    }

    fn snapshot(dispatches: Vec<WorkerDispatch>) -> RunSnapshot {
        RunSnapshot {
            run: OrchestrationRun {
                id: "run-1".into(),
                objective: String::new(),
                coordinator_provider: Provider::Codex,
                coordinator_session_id: None,
                coordinator_run_id: None,
                coordinator_model: None,
                coordinator_reasoning_effort: None,
                coordinator_permission_mode: None,
                cwd: "/work".into(),
                status: "active".into(),
                revision: 1,
                consumer_generation: 1,
                origin_client_id: None,
                created_at: 0,
                updated_at: 0,
                team_id: None,
                coordinator_conversation_id: Some("main-conv".into()),
            },
            tasks: Vec::new(),
            dispatches,
            messages: Vec::new(),
            pending_questions: Vec::new(),
            team: None,
            pending_plan: None,
            live_org: None,
        }
    }

    #[test]
    fn plan_b_dynamic_tabs_only_for_dispatched_members() {
        // Ordinary conversations never show team tabs.
        assert_eq!(TeamWorkspaceState::plan_tabs(&[]), vec![TeamTabId::Manager]);
        assert_eq!(
            TeamWorkspaceState::plan_tabs(&[dispatch("d1", "frontend", "running", false)]),
            vec![TeamTabId::Manager]
        );

        // Team sessions: zero dispatches still show Manager + OrgChart.
        assert_eq!(
            TeamWorkspaceState::plan_tabs_for(&[], true),
            vec![TeamTabId::Manager, TeamTabId::OrgChart]
        );
        // Two dispatches -> Manager + OrgChart + one tab each.
        let tabs = TeamWorkspaceState::plan_tabs_for(
            &[
                dispatch("d1", "frontend", "running", false),
                dispatch("d2", "backend", "completed", false),
            ],
            true,
        );
        assert_eq!(
            tabs,
            vec![
                TeamTabId::Manager,
                TeamTabId::OrgChart,
                TeamTabId::Member("d1".into()),
                TeamTabId::Member("d2".into()),
            ]
        );
        // Cleared dispatches never generate a tab.
        let tabs = TeamWorkspaceState::plan_tabs_for(
            &[
                dispatch("d1", "frontend", "running", false),
                dispatch("d2", "backend", "completed", true),
            ],
            true,
        );
        assert_eq!(
            tabs,
            vec![
                TeamTabId::Manager,
                TeamTabId::OrgChart,
                TeamTabId::Member("d1".into()),
            ]
        );
    }

    #[test]
    fn switching_runs_resets_focus_back_to_manager() {
        let mut state = TeamWorkspaceState::default();
        state.focus(TeamTabId::Member("d1".into()));
        state.switch_run(Some("run-1".into()));
        assert_eq!(state.focused, TeamTabId::Manager);
        assert!(state.tabs == vec![TeamTabId::Manager]);
        state.focus(TeamTabId::Member("d1".into()));
        // Same run: focus is preserved.
        state.switch_run(Some("run-1".into()));
        assert_eq!(state.focused, TeamTabId::Member("d1".into()));
        // Clearing (no team run) resets.
        state.switch_run(None);
        assert_eq!(state.focused, TeamTabId::Manager);
        assert!(state.members.is_empty());
    }

    #[test]
    fn sync_members_preserves_manual_model_and_permission_overrides() {
        let mut state = TeamWorkspaceState::default();
        let snap = snapshot(vec![dispatch("d1", "frontend", "running", false)]);
        state.sync_members(&snap);
        assert_eq!(state.members["d1"].selection.model.as_deref(), Some("gpt-5"));
        assert_eq!(state.members["d1"].permission_mode.as_deref(), Some("acceptEdits"));

        // The user tweaks the model and permission in the composer.
        let member = state.members.get_mut("d1").unwrap();
        member.selection.model = Some("claude-opus".into());
        member.user_model_overridden = true;
        member.permission_mode = Some("fullAuto".into());
        member.user_permission_overridden = true;

        // A snapshot refresh must not clobber the user's picks.
        let snap = snapshot(vec![dispatch("d1", "frontend", "running", false)]);
        state.sync_members(&snap);
        assert_eq!(state.members["d1"].selection.model.as_deref(), Some("claude-opus"));
        assert_eq!(state.members["d1"].permission_mode.as_deref(), Some("fullAuto"));

        // Non-overridden fields still refresh.
        assert_eq!(state.members["d1"].title, "任务 d1");
    }

    #[test]
    fn cleared_member_is_dropped_and_focus_falls_back() {
        let mut state = TeamWorkspaceState::default();
        state.sync_tabs(&snapshot(vec![dispatch("d1", "frontend", "running", false)]));
        state.focus(TeamTabId::Member("d1".into()));
        state.sync_tabs(&snapshot(vec![dispatch("d1", "frontend", "completed", true)]));
        assert_eq!(state.tabs, vec![TeamTabId::Manager]);
        assert_eq!(state.focused, TeamTabId::Manager);
    }

    #[test]
    fn member_cwd_prefers_worktree_path_over_run_cwd() {
        let mut d = dispatch("d1", "frontend", "running", false);
        d.worktree_path = Some("/work/branch-1".into());
        let member = MemberPaneState::from_dispatch(&d, "/work");
        assert_eq!(member.cwd, PathBuf::from("/work/branch-1"));
        d.worktree_path = None;
        let member = MemberPaneState::from_dispatch(&d, "/work");
        assert_eq!(member.cwd, PathBuf::from("/work"));
    }

    #[test]
    fn member_model_override_never_touches_the_manager_view() {
        let mut view = super::View::new(Provider::Codex);
        view.selection = ModelSelection {
            model: Some("manager-model".into()),
            reasoning_effort: Some("low".into()),
            fast_mode: None,
        };
        let mut state = TeamWorkspaceState::default();
        state.sync_members(&snapshot(vec![dispatch("d1", "frontend", "running", false)]));
        // The user focuses the member and tweaks its model in the composer.
        let member = state.members.get_mut("d1").unwrap();
        member.selection.model = Some("member-model".into());
        member.selection.reasoning_effort = Some("high".into());
        member.user_model_overridden = true;
        // The manager view's selection is untouched.
        assert_eq!(view.selection.model.as_deref(), Some("manager-model"));
        assert_eq!(view.selection.reasoning_effort.as_deref(), Some("low"));
        assert_eq!(state.members["d1"].selection.model.as_deref(), Some("member-model"));
    }

    #[test]
    fn live_run_id_ignores_stale_worker_run_and_prefers_direct() {
        // A completed member still carries its old worker_run_id from the backend.
        let member =
            MemberPaneState::from_dispatch(&dispatch("d1", "frontend", "completed", false), "/work");
        assert_eq!(member.run_id.as_deref(), Some("run-d1"));
        assert!(!member.is_worker_live());
        assert_eq!(member.live_run_id(), None);

        // A running member is worker-live and streams its worker run.
        let mut member =
            MemberPaneState::from_dispatch(&dispatch("d1", "frontend", "running", false), "/work");
        assert!(member.is_worker_live());
        assert_eq!(member.live_run_id(), Some("run-d1"));

        // A user-steered direct run always wins, even while the worker is still live.
        member.direct_run_id = Some("direct-run".into());
        assert_eq!(member.live_run_id(), Some("direct-run"));

        // waiting_approval is still a live worker (blocked, but running).
        let member = MemberPaneState::from_dispatch(
            &dispatch("d1", "frontend", "waiting_approval", false),
            "/work",
        );
        assert!(member.is_worker_live());
        assert_eq!(member.live_run_id(), Some("run-d1"));

        // failed / stopped / circuit_broken are never live.
        for status in ["failed", "stopped", "circuit_broken"] {
            let member = MemberPaneState::from_dispatch(&dispatch("d1", "frontend", status, false), "/work");
            assert!(!member.is_worker_live(), "{status} should not be live");
            assert_eq!(member.live_run_id(), None);
        }
    }

    #[test]
    fn completed_member_keeps_cached_reply_but_only_current_run_provides_live_activity() {
        let mut dispatch = dispatch("d1", "backend", "running", false);
        let mut member = MemberPaneState::from_dispatch(&dispatch, "/work");
        let run_snapshot = |id: &str| -> Snapshot {
            serde_json::from_value(serde_json::json!({
                "id": id, "provider": "codex", "title": "Backend",
                "status": "running", "prompt": "Start", "output": "Cached reply",
                "images": [], "activity": "正在回复", "turn_elapsed_ms": 305_000,
            }))
            .unwrap()
        };
        member.snapshot = Some(run_snapshot("run-d1"));
        assert!(member.live_snapshot().is_some());

        dispatch.status = "completed".into();
        member.sync_from_dispatch(&dispatch, "/work");
        assert!(member.transcript_dirty);
        assert!(member.live_snapshot().is_none());
        assert_eq!(member.snapshot.as_ref().unwrap().output, "Cached reply");

        member.direct_run_id = Some("direct-run".into());
        assert!(member.live_snapshot().is_none());
        member.snapshot = Some(run_snapshot("direct-run"));
        assert!(member.live_snapshot().is_some());
    }

    #[test]
    fn provider_override_survives_snapshot_refresh() {
        let mut state = TeamWorkspaceState::default();
        state.sync_members(&snapshot(vec![dispatch("d1", "frontend", "running", false)]));
        {
            let member = state.members.get_mut("d1").unwrap();
            member.provider = Provider::Claude;
            member.selection.model = Some("opus".into());
            member.user_model_overridden = true;
        }
        // A snapshot refresh must not clobber the user's engine or model choice.
        state.sync_members(&snapshot(vec![dispatch("d1", "frontend", "running", false)]));
        assert_eq!(state.members["d1"].provider, Provider::Claude);
        assert_eq!(state.members["d1"].selection.model.as_deref(), Some("opus"));
    }

    #[test]
    fn worker_round_ending_marks_transcript_dirty() {
        let mut member =
            MemberPaneState::from_dispatch(&dispatch("d1", "frontend", "running", false), "/work");
        member.transcript_dirty = false;
        assert!(!member.transcript_dirty);

        // The worker finishes but the backend still reports the old worker_run_id.
        member.sync_from_dispatch(&dispatch("d1", "frontend", "completed", false), "/work");
        assert!(member.transcript_dirty);

        // A subsequent identical sync does not re-dirty (no repeated reload).
        member.transcript_dirty = false;
        member.sync_from_dispatch(&dispatch("d1", "frontend", "completed", false), "/work");
        assert!(!member.transcript_dirty);
    }

    #[test]
    fn worker_report_keeps_snapshot_until_each_saved_round_arrives() {
        let mut row = dispatch("d1", "frontend", "running", false);
        let mut member = MemberPaneState::from_dispatch(&row, "/work");
        let started = Instant::now();
        let mut history = Transcript::default();
        for (round, prompt) in ["初稿", "返工", "新任务"].into_iter().enumerate() {
            let round = round + 1;
            let now = started + Duration::from_secs(round as u64);
            let run_id = format!("worker-{round}");
            let run_snapshot = |status, saved: Vec<usize>| -> Snapshot {
                serde_json::from_value(serde_json::json!({
                    "id": run_id, "provider": "codex", "title": "前端",
                    "status": status, "prompt": prompt, "output": format!("回复 {prompt}"),
                    "images": [], "activity": "", "saved_turn_seqs": saved,
                }))
                .unwrap()
            };
            row.status = "running".into();
            row.worker_run_id = Some(run_id.clone());
            member.sync_from_dispatch(&row, "/work");
            apply_member_snapshot(
                &mut member,
                &run_id,
                Some(run_snapshot("running", vec![])),
            );

            row.status = "completed".into();
            row.updated_at += 1;
            row.ended_at = Some(row.updated_at);
            member.sync_from_dispatch(&row, "/work");
            let request = member.start_transcript_refresh(now).unwrap();
            member.finish_transcript_refresh(
                request,
                Ok(TeamTranscriptRead {
                    transcript: Some(history.clone()),
                    snapshot: Some(run_snapshot("running", vec![])),
                }),
                now,
            );
            assert!(member.transcript_dirty);
            assert_eq!(member.snapshot.as_ref().unwrap().run.id, run_id);
            assert_eq!(member.transcript.messages.len(), (round - 1) * 2);
            assert!(member.start_transcript_refresh(now).is_none());

            // A response captured before the final revision cannot settle the handoff.
            let request = member
                .start_transcript_refresh(now + TRANSCRIPT_RETRY_DELAY)
                .unwrap();
            row.updated_at += 1;
            member.sync_from_dispatch(&row, "/work");
            member.finish_transcript_refresh(
                request,
                Ok(TeamTranscriptRead {
                    transcript: Some(history.clone()),
                    snapshot: None,
                }),
                now + TRANSCRIPT_RETRY_DELAY,
            );
            assert!(member.transcript_dirty);
            assert_eq!(member.snapshot.as_ref().unwrap().status, Status::Running);

            let complete = Some(run_snapshot("complete", vec![round]));
            let now = now + TRANSCRIPT_RETRY_DELAY;
            let request = member.start_transcript_refresh(now).unwrap();
            member.finish_transcript_refresh(
                request,
                Ok(TeamTranscriptRead {
                    transcript: Some(history.clone()),
                    snapshot: complete.clone(),
                }),
                now,
            );
            assert!(member.transcript_dirty);
            assert_eq!(member.snapshot.as_ref().unwrap().status, Status::Complete);
            assert_eq!(member.transcript.messages.len(), (round - 1) * 2);

            let mut user = Message::new(Role::User, prompt.into());
            let mut assistant = Message::new(Role::Assistant, format!("回复 {prompt}"));
            user.turn_id = Some(format!("turn-{round}"));
            assistant.turn_id = user.turn_id.clone();
            history.messages.extend([user, assistant]);
            let now = now + TRANSCRIPT_RETRY_DELAY;
            let request = member.start_transcript_refresh(now).unwrap();
            member.finish_transcript_refresh(
                request,
                Ok(TeamTranscriptRead {
                    transcript: Some(history.clone()),
                    snapshot: complete,
                }),
                now,
            );
            assert!(!member.transcript_dirty);
            assert!(member.snapshot.is_none());
            assert_eq!(member.transcript.messages.len(), round * 2);
        }
        assert_eq!(
            member
                .transcript
                .messages
                .iter()
                .map(|message| message.text.as_str())
                .collect::<Vec<_>>(),
            ["初稿", "回复 初稿", "返工", "回复 返工", "新任务", "回复 新任务"],
        );
    }

    #[test]
    fn empty_legacy_member_history_stops_retrying_until_dispatch_changes() {
        let mut row = dispatch("d1", "frontend", "completed", false);
        row.worker_run_id = None;
        let mut member = MemberPaneState::from_dispatch(&row, "/work");
        let now = Instant::now();
        let request = member.start_transcript_refresh(now).unwrap();
        member.finish_transcript_refresh(
            request,
            Ok(TeamTranscriptRead {
                transcript: Some(Transcript::default()),
                snapshot: None,
            }),
            now,
        );
        assert!(member.transcript_dirty);
        let later = now + TRANSCRIPT_RETRY_WINDOW;
        assert!(member.start_transcript_refresh(later).is_none());
        member.sync_from_dispatch(&row, "/work");
        assert!(member.start_transcript_refresh(later).is_none());
        row.updated_at += 1;
        member.sync_from_dispatch(&row, "/work");
        assert!(member.start_transcript_refresh(later).is_some());
    }

    fn layout_state(tabs: &[TeamTabId], focused: TeamTabId) -> TeamWorkspaceState {
        let mut state = TeamWorkspaceState {
            tabs: tabs.to_vec(),
            focused,
            ..TeamWorkspaceState::default()
        };
        state.reconcile_slots();
        state
    }

    #[test]
    fn layout_mode_slot_counts_and_auto_fill() {
        let mut state = layout_state(
            &[
                TeamTabId::Manager,
                TeamTabId::Member("d1".into()),
                TeamTabId::Member("d2".into()),
                TeamTabId::Member("d3".into()),
            ],
            TeamTabId::Manager,
        );

        // Single -> one slot holding the focused tab.
        state.set_layout(TeamLayoutMode::Single);
        assert_eq!(state.slots, vec![TeamTabId::Manager]);

        // SplitHorizontal -> two slots, no duplicates, focused kept visible.
        state.set_layout(TeamLayoutMode::SplitHorizontal);
        assert_eq!(state.slots.len(), 2);
        assert!(state.slots.contains(&TeamTabId::Manager));
        assert_eq!(state.slot_of(&TeamTabId::Manager), Some(0));

        // SplitVertical -> still two slots.
        state.set_layout(TeamLayoutMode::SplitVertical);
        assert_eq!(state.slots.len(), 2);

        // GridThree -> three slots.
        state.set_layout(TeamLayoutMode::GridThree);
        assert_eq!(state.slots.len(), 3);

        // GridFour -> four slots, all four distinct tabs shown.
        state.set_layout(TeamLayoutMode::GridFour);
        assert_eq!(state.slots.len(), 4);
        let distinct: HashSet<_> = state.slots.iter().cloned().collect();
        assert_eq!(distinct.len(), 4);
        assert_eq!(distinct, state.tabs.iter().cloned().collect::<HashSet<_>>());
    }

    #[test]
    fn set_layout_preserves_selected_slots_when_expanding() {
        let mut state = layout_state(
            &[
                TeamTabId::Manager,
                TeamTabId::Member("d1".into()),
                TeamTabId::Member("d2".into()),
            ],
            TeamTabId::Member("d1".into()),
        );
        state.set_layout(TeamLayoutMode::SplitHorizontal);
        // The user explicitly assigns d2 into slot 1 (d1 is focused in slot 0).
        state.assign_slot(1, TeamTabId::Member("d2".into()));
        assert_eq!(
            state.slots,
            vec![TeamTabId::Member("d1".into()), TeamTabId::Member("d2".into())]
        );

        // Expanding to GridThree keeps d1 + d2 and fills the third slot with Manager.
        state.set_layout(TeamLayoutMode::GridThree);
        assert_eq!(
            state.slots,
            vec![
                TeamTabId::Member("d1".into()),
                TeamTabId::Member("d2".into()),
                TeamTabId::Manager,
            ]
        );
    }

    #[test]
    fn assign_slot_swaps_when_tab_already_shown() {
        let mut state = layout_state(
            &[
                TeamTabId::Manager,
                TeamTabId::Member("d1".into()),
                TeamTabId::Member("d2".into()),
            ],
            TeamTabId::Manager,
        );
        state.set_layout(TeamLayoutMode::SplitHorizontal);
        // slots == [Manager, d1] initially (focused first, then first unshown tab).
        assert_eq!(state.slots.len(), 2);

        // Assign d1 into slot 0; d1 already lives in slot 1, so the two swap.
        state.assign_slot(0, TeamTabId::Member("d1".into()));
        assert_eq!(
            state.slots,
            vec![TeamTabId::Member("d1".into()), TeamTabId::Manager]
        );
        assert_eq!(state.focused, TeamTabId::Member("d1".into()));
        // No duplicates.
        let distinct: HashSet<_> = state.slots.iter().cloned().collect();
        assert_eq!(distinct.len(), 2);
    }

    #[test]
    fn reconcile_slots_cleans_dangling_ids_and_keeps_focus_valid() {
        let mut state = layout_state(
            &[
                TeamTabId::Manager,
                TeamTabId::Member("d1".into()),
                TeamTabId::Member("d2".into()),
            ],
            TeamTabId::Member("d2".into()),
        );
        state.set_layout(TeamLayoutMode::GridThree);
        assert_eq!(state.slots.len(), 3);
        assert_eq!(state.slot_of(&TeamTabId::Member("d2".into())), Some(0));

        // Simulate d2 being cleared: tabs shrink to [Manager, OrgChart, d1].
        state.team_active = true;
        state.sync_tabs(&snapshot(vec![
            dispatch("d1", "frontend", "running", false),
            dispatch("d2", "backend", "completed", true),
        ]));
        // Focus fell back to Manager, dangling d2 slot removed, no duplicates.
        assert_eq!(state.focused, TeamTabId::Manager);
        assert_eq!(state.slots.len(), 3);
        assert!(!state.slots.contains(&TeamTabId::Member("d2".into())));
        let distinct: HashSet<_> = state.slots.iter().cloned().collect();
        assert_eq!(distinct.len(), 3);
    }

    #[test]
    fn reconcile_slots_falls_back_to_single_when_tabs_shrink() {
        let mut state = layout_state(
            &[TeamTabId::Manager, TeamTabId::Member("d1".into())],
            TeamTabId::Member("d1".into()),
        );
        state.set_layout(TeamLayoutMode::SplitHorizontal);
        assert_eq!(state.slots.len(), 2);

        // d1 cleared -> only the manager remains, force Single.
        state.sync_tabs(&snapshot(vec![dispatch("d1", "frontend", "completed", true)]));
        assert_eq!(state.layout, TeamLayoutMode::Single);
        assert_eq!(state.slots, vec![TeamTabId::Manager]);
        assert_eq!(state.focused, TeamTabId::Manager);
    }

    fn team_state(dispatch_ids: &[&str]) -> TeamWorkspaceState {
        let dispatches: Vec<WorkerDispatch> = dispatch_ids
            .iter()
            .map(|id| dispatch(id, id, "running", false))
            .collect();
        let mut state = TeamWorkspaceState::default();
        state.team_active = true;
        state.sync_tabs(&snapshot(dispatches));
        state
    }

    #[test]
    fn team_session_always_starts_with_manager_and_org_chart() {
        // Planning phase: team session with zero dispatches still exposes the tab.
        let mut state = TeamWorkspaceState::default();
        state.team_active = true;
        state.sync_team_active_tabs();
        assert_eq!(
            state.tabs,
            vec![TeamTabId::Manager, TeamTabId::OrgChart]
        );

        // Execution phase: chart stays second, undispatched roles never get a tab.
        let state = team_state(&["d1"]);
        assert_eq!(
            state.tabs,
            vec![
                TeamTabId::Manager,
                TeamTabId::OrgChart,
                TeamTabId::Member("d1".into()),
            ]
        );

        // Ordinary single conversation stays untouched.
        let state = TeamWorkspaceState::default();
        assert_eq!(state.tabs, vec![TeamTabId::Manager]);
        assert!(!state.team_active);
        assert!(state.focused_member_id().is_none());
    }

    #[test]
    fn org_chart_tab_supports_all_layouts_and_slot_assignment() {
        let mut state = team_state(&["d1", "d2", "d3"]);
        state.focus(TeamTabId::OrgChart);
        assert!(state.focused_member_id().is_none());

        for (layout, count) in [
            (TeamLayoutMode::Single, 1),
            (TeamLayoutMode::SplitHorizontal, 2),
            (TeamLayoutMode::SplitVertical, 2),
            (TeamLayoutMode::GridThree, 3),
            (TeamLayoutMode::GridFour, 4),
        ] {
            state.set_layout(layout);
            assert_eq!(state.slots.len(), count, "{layout:?}");
            assert!(state.slots.contains(&TeamTabId::OrgChart), "{layout:?}");
        }

        state.assign_slot(1, TeamTabId::OrgChart);
        assert_eq!(state.slot_of(&TeamTabId::OrgChart), Some(1));
        assert_eq!(state.focused, TeamTabId::OrgChart);
        let distinct: HashSet<_> = state.slots.iter().cloned().collect();
        assert_eq!(distinct.len(), state.slots.len());
    }

    #[test]
    fn expanded_org_roles_toggle_and_reset_on_session_switch() {
        let mut state = team_state(&[]);
        assert!(!state.expanded_org_roles.contains("test"));
        state.toggle_org_role_expanded("test");
        assert!(state.expanded_org_roles.contains("test"));
        state.toggle_org_role_expanded("test");
        assert!(!state.expanded_org_roles.contains("test"));

        state.toggle_org_role_expanded("frontend");
        state.switch_run(Some("run-1".into()));
        assert!(state.expanded_org_roles.is_empty(), "run switch resets expansion");
        assert!(!state.team_active);
    }

    #[test]
    fn revealing_a_member_from_org_chart_reuses_or_creates_a_slot() {
        // Single mode: focus the member pane directly.
        let mut state = team_state(&["d1"]);
        state.focus(TeamTabId::OrgChart);
        assert!(state.reveal_member_tab("d1".into()));
        assert_eq!(state.focused, TeamTabId::Member("d1".into()));

        // Multi-slot: an already visible member is focused in place.
        let mut state = team_state(&["d1", "d2"]);
        state.set_layout(TeamLayoutMode::SplitHorizontal);
        state.assign_slot(0, TeamTabId::OrgChart);
        state.assign_slot(1, TeamTabId::Member("d1".into()));
        state.focus(TeamTabId::OrgChart);
        assert!(state.reveal_member_tab("d1".into()));
        assert_eq!(state.focused, TeamTabId::Member("d1".into()));
        assert_eq!(state.slots[0], TeamTabId::OrgChart);

        // Multi-slot: a hidden member takes a slot other than the chart's slot.
        state.focus(TeamTabId::OrgChart);
        assert!(state.reveal_member_tab("d2".into()));
        assert_eq!(state.focused, TeamTabId::Member("d2".into()));
        assert_eq!(state.slots[0], TeamTabId::OrgChart);
        assert!(state.slots.contains(&TeamTabId::Member("d2".into())));

        // Unknown dispatch ids are ignored.
        assert!(!state.reveal_member_tab("missing".into()));
    }

    #[test]
    fn revealing_manager_from_org_chart_uses_a_visible_non_chart_slot() {
        let mut state = team_state(&["d1", "d2"]);
        state.set_layout(TeamLayoutMode::SplitHorizontal);
        state.assign_slot(0, TeamTabId::OrgChart);
        state.assign_slot(1, TeamTabId::Member("d1".into()));
        state.focus(TeamTabId::OrgChart);

        // Manager is hidden: it takes the non-chart slot and gets focus.
        assert!(state.reveal_tab(TeamTabId::Manager));
        assert_eq!(state.focused, TeamTabId::Manager);
        assert_eq!(state.slots[0], TeamTabId::OrgChart);
        assert!(state.slots.contains(&TeamTabId::Manager));

        // Clicking again focuses the already-visible Manager in place.
        state.focus(TeamTabId::OrgChart);
        assert!(state.reveal_tab(TeamTabId::Manager));
        assert_eq!(state.focused, TeamTabId::Manager);
        assert_eq!(state.slots[0], TeamTabId::OrgChart);
    }

    fn org_with_role_status(status: &str) -> LiveTeamOrg {
        LiveTeamOrg {
            team_id: Some("team".into()),
            team_name: "研发团队".into(),
            stage: "running".into(),
            manager: LiveOrgManager {
                name: "Master".into(),
                provider: Provider::Codex,
                model: None,
                status: "coordinating".into(),
                status_label: "协调推进中".into(),
            },
            roles: vec![LiveOrgRole {
                member_id: "frontend".into(),
                name: "前端开发".into(),
                provider: Provider::Codex,
                model: None,
                reasoning_effort: None,
                dispatch_id: Some("d1".into()),
                conversation_id: None,
                status: status.into(),
                rework_count: 0,
                worktree_branch: None,
                needs_attention: false,
                tasks: Vec::new(),
            }],
        }
    }

    #[test]
    fn switching_conversations_restores_every_layout_field() {
        let mut state = team_state(&["d1", "d2", "d3"]);
        state.active_conversation_id = Some("conv-a".into());
        state.active_run_id = Some("run-a".into());
        state.set_layout(TeamLayoutMode::GridThree);
        state.assign_slot(0, TeamTabId::Member("d2".into()));
        state.assign_slot(1, TeamTabId::OrgChart);
        state.assign_slot(2, TeamTabId::Member("d1".into()));
        state.split_x = 0.67;
        state.split_y = 0.31;
        state.toggle_org_role_expanded("frontend");
        state.org_chart_orientation = OrgChartOrientation::Vertical;
        let expected_slots = state.slots.clone();

        // Leaving the conversation archives the view and clears transient state.
        assert!(!state.switch_conversation(Some("conv-b".into())));
        assert_eq!(state.active_conversation_id.as_deref(), Some("conv-b"));
        assert_eq!(state.layout, TeamLayoutMode::Single);
        assert!(state.expanded_org_roles.is_empty());
        assert_eq!(state.org_chart_orientation, OrgChartOrientation::Horizontal);
        assert!(state.active_run_id.is_none());
        assert!(state.saved_layouts.contains_key("conv-a"));
        assert_eq!(
            state.saved_layouts["conv-a"].org_chart_orientation,
            OrgChartOrientation::Vertical
        );

        // Coming back restores layout / slots / focus / ratios / expansions.
        assert!(state.switch_conversation(Some("conv-a".into())));
        assert_eq!(state.layout, TeamLayoutMode::GridThree);
        assert_eq!(state.slots, expected_slots);
        assert_eq!(state.focused, TeamTabId::Member("d1".into()));
        assert_eq!(state.split_x, 0.67);
        assert_eq!(state.split_y, 0.31);
        assert_eq!(state.org_chart_orientation, OrgChartOrientation::Vertical);
        assert!(state.expanded_org_roles.contains("frontend"));

        // A post-restore sync keeps every still-valid tab exactly where it was
        // and only replaces the cleared one.
        let snap = snapshot(vec![
            dispatch("d1", "frontend", "running", false),
            dispatch("d2", "backend", "running", false),
            dispatch("d3", "test", "completed", true),
        ]);
        state.team_active = true;
        state.sync_tabs(&snap);
        state.reconcile_slots();
        assert_eq!(state.layout, TeamLayoutMode::GridThree);
        assert!(!state.slots.contains(&TeamTabId::Member("d3".into())));
        assert!(state.slots.contains(&TeamTabId::Member("d1".into())));
        assert!(state.slots.contains(&TeamTabId::Member("d2".into())));
        assert!(state.expanded_org_roles.contains("frontend"));
    }

    #[test]
    fn same_conversation_new_run_keeps_split_layout_and_slots() {
        let mut state = team_state(&["d1", "d2"]);
        state.active_conversation_id = Some("conv-a".into());
        state.set_layout(TeamLayoutMode::SplitVertical);
        state.assign_slot(0, TeamTabId::OrgChart);
        state.assign_slot(1, TeamTabId::Member("d1".into()));
        state.split_x = 0.64;
        state.split_y = 0.29;
        state.toggle_org_role_expanded("backend");
        let slots = state.slots.clone();

        // Same conversation: not a switch, so nothing is reset when a new run
        // id arrives (first proposal / dispatch).
        assert!(!state.switch_conversation(Some("conv-a".into())));
        state.active_run_id = Some("run-new".into());
        let snap = snapshot(vec![
            dispatch("d1", "frontend", "running", false),
            dispatch("d2", "backend", "running", false),
        ]);
        state.sync_tabs(&snap);
        state.sync_members(&snap);

        assert_eq!(state.active_run_id.as_deref(), Some("run-new"));
        assert_eq!(state.layout, TeamLayoutMode::SplitVertical);
        assert_eq!(state.slots, slots);
        assert_eq!(state.split_x, 0.64);
        assert_eq!(state.split_y, 0.29);
        assert!(state.expanded_org_roles.contains("backend"));

        // A momentarily missing snapshot must not reset the session, focus, or
        // slots either.
        assert!(!state.switch_conversation(Some("conv-a".into())));
        state.sync_team_active_tabs();
        assert_eq!(state.active_conversation_id.as_deref(), Some("conv-a"));
        assert_eq!(state.active_run_id.as_deref(), Some("run-new"));
        assert_eq!(state.layout, TeamLayoutMode::SplitVertical);
        assert_eq!(state.focused, TeamTabId::Member("d1".into()));
        assert_eq!(state.slots, slots);
        assert!(state.expanded_org_roles.contains("backend"));
    }

    #[test]
    fn member_send_and_role_completion_set_scroll_and_return_pulse() {
        let mut state = team_state(&["d1"]);
        state.sync_members(&snapshot(vec![dispatch("d1", "frontend", "running", false)]));
        assert!(!state.members["d1"].reveal_bottom);

        // `send_to_team_member` routes through this helper after a submit.
        state.mark_member_reveal_bottom("d1");
        assert!(state.members["d1"].reveal_bottom);
        assert!(std::mem::take(&mut state.members.get_mut("d1").unwrap().reveal_bottom));
        assert!(!state.members["d1"].reveal_bottom);

        // Active → completed starts the upward return pulse.
        state.track_org_statuses(&org_with_role_status("working"), 0.0);
        assert!(state.org_return_pulses.is_empty());
        state.track_org_statuses(&org_with_role_status("completed"), 1.0);
        let deadline = state.org_return_pulses["frontend"];
        assert!((deadline - (1.0 + ORG_RETURN_PULSE_SECS)).abs() < 1e-6);
        assert!(state.org_return_pulse_progress("frontend", 1.0).unwrap() < 0.01);
        assert!(
            (state.org_return_pulse_progress("frontend", 2.1).unwrap() - 0.5).abs() < 0.02
        );

        // A non-active status is not a transition, and expired pulses are pruned.
        let mut idle = team_state(&[]);
        idle.track_org_statuses(&org_with_role_status("idle"), 0.0);
        idle.track_org_statuses(&org_with_role_status("completed"), 1.0);
        assert!(idle.org_return_pulses.is_empty());
        state.track_org_statuses(&org_with_role_status("completed"), deadline + 0.01);
        assert!(state.org_return_pulses.is_empty());
    }

    #[test]
    fn task_completion_pulses_while_role_keeps_working() {
        let mut state = team_state(&[]);
        let mut org = org_with_role_status("working");
        org.roles[0].tasks = [
            ("first", "reworking"),
            ("next", "working"),
            ("old", "completed"),
        ]
        .into_iter()
        .map(|(id, status)| LiveOrgTask {
            task_id: id.into(),
            title: id.into(),
            status: status.into(),
            deps_titles: Vec::new(),
            result_summary: None,
            rework_count: 0,
            spec: None,
            files_modified: Vec::new(),
        })
        .collect();
        state.track_org_statuses(&org, 0.0);
        assert!(state.org_task_return_pulses.is_empty());
        org.roles[0].tasks[0].status = "completed".into();
        state.track_org_statuses(&org, 1.0);
        assert_eq!(state.org_task_return_pulses.len(), 1);
        assert_eq!(
            state.org_task_return_pulses["first"],
            1.0 + ORG_RETURN_PULSE_SECS
        );
        assert!(state.org_return_pulses.is_empty());

        state.track_org_statuses(&org, 1.0 + ORG_RETURN_PULSE_SECS);
        assert!(state.org_task_return_pulses.is_empty());
        org.roles[0].tasks[1].status = "failed".into();
        state.track_org_statuses(&org, 4.0);
        assert!(state.org_task_return_pulses.is_empty());
    }

    #[test]
    fn find_task_message_index_prefers_exact_task_id_then_title() {
        // 同一会话里的四条 user 派发提示，格式与 worker_preamble 的
        // `- Task: {title} (`{task_id}`)` 一致。
        let messages: Vec<Message> = [("FE-1", "task-1"), ("FE-2", "task-2"), ("FE-3", "task-3"), ("FE-4", "task-4")]
            .iter()
            .map(|(title, id)| Message::new(Role::User, format!("- Task: {title} (`{id}`)")))
            .collect();

        // 精确格式命中：task-2 → FE-2（下标 1），不同 task_id 不会串台。
        assert_eq!(find_task_message_index(&messages, "task-2", ""), Some(1));
        assert_eq!(find_task_message_index(&messages, "task-4", ""), Some(3));
        // 精确 id 优先于标题：即使标题指向别的消息，仍取带反引号的那条。
        assert_eq!(find_task_message_index(&messages, "task-2", "FE-1"), Some(1));
        // 空 task_id 不构造空格式，直接走标题兜底。
        assert_eq!(find_task_message_index(&messages, "", "FE-3"), Some(2));

        // 只有标题命中（文本不含 task id）时走标题兜底。
        let title_only = vec![Message::new(Role::User, "继续 FE-2 的登录表单".into())];
        assert_eq!(find_task_message_index(&title_only, "missing-id", "FE-2"), Some(0));
        // 完全不相关返回 None。
        assert_eq!(find_task_message_index(&title_only, "missing-id", "不存在的任务"), None);
    }

    #[test]
    fn locating_task_sets_pending_scroll_and_clears_reveal_bottom() {
        let mut state = TeamWorkspaceState::default();
        state.sync_members(&snapshot(vec![dispatch("d1", "frontend", "running", false)]));
        let member = state.members.get_mut("d1").unwrap();
        member.reveal_bottom = true;
        member.transcript_dirty = false;

        let locator = TaskLocator {
            task_id: "task-2".into(),
            title: "FE-2".into(),
        };
        state.mark_task_locator("d1", locator.clone());

        let member = &state.members["d1"];
        assert_eq!(member.pending_scroll_task, Some(locator));
        assert!(!member.reveal_bottom);
        assert!(member.transcript_dirty);
    }

    #[test]
    fn exact_task_match_requires_backticked_dispatch_format() {
        let id = "task-2";
        let exact = format!("(`{}`)", id);
        // 真实派发提示的精确格式带反引号；裸括号文本不构成精确命中。
        assert_eq!(exact, "(`task-2`)");
        let plain = Message::new(Role::User, "旧记录 (task-2)".into());
        let precise = Message::new(Role::User, format!("- Task: FE-2 {exact}"));
        assert!(!plain.text.contains(&exact));
        assert!(precise.text.contains(&exact));

        // 精确格式优先：即便只有裸括号的消息排在前面，也定位到真正的派发轮次。
        assert_eq!(find_task_message_index(&[plain, precise], id, ""), Some(1));

        // assistant 消息里的精确格式不算派发轮次。
        let assistant = Message::new(Role::Assistant, format!("备注 {exact}"));
        let user = Message::new(Role::User, "没有任务标记".into());
        assert_eq!(find_task_message_index(&[assistant, user], id, ""), None);
    }
}
