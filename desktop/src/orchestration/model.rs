//! Core domain types for Naro Orchestration (async coordinator-worker runtime).
use crate::{
    engine::Provider,
    service::{Approval, QuestionRequest},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// MCP bridge role attached to a turn.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolRole {
    Browser,
    BrowserAndConversationReferences,
    ConversationReferences,
    Coordinator,
    Worker,
}

impl ToolRole {
    pub fn has_conversation_references(self) -> bool {
        matches!(self, Self::ConversationReferences | Self::BrowserAndConversationReferences)
    }
}

/// Host-only MCP bridge connection injected into engine turns.
#[derive(Clone)]
pub struct ToolConnection {
    pub endpoint: String,
    pub token: String,
    pub role: ToolRole,
    pub instructions: String,
}

impl ToolConnection {
    pub fn instructions_text(&self) -> &str {
        if self.instructions.trim().is_empty() {
            crate::orchestration::prompts::COORDINATOR_FALLBACK_INSTRUCTIONS
        } else {
            &self.instructions
        }
    }
}

impl std::fmt::Debug for ToolConnection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolConnection")
            .field("endpoint", &self.endpoint)
            .field("role", &self.role)
            .field("token", &"[redacted]")
            .finish()
    }
}

/// Optional per-turn override sent by Desktop / Web / Mobile clients.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct TurnOrchestration {
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Optional team that should take over this turn (see `TeamPreset`).
    #[serde(default)]
    pub team_id: Option<String>,
}

fn default_true() -> bool {
    true
}

/// Persistent global orchestration configuration.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct OrchestrationSettings {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_max_concurrent")]
    pub max_concurrent_workers: u32,
    #[serde(default = "default_max_depth")]
    pub max_nesting_depth: u32,
}

fn default_max_concurrent() -> u32 {
    4
}
fn default_max_depth() -> u32 {
    2
}

impl Default for OrchestrationSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            max_concurrent_workers: default_max_concurrent(),
            max_nesting_depth: default_max_depth(),
        }
    }
}

/// One orchestration Run anchored to a Coordinator conversation.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct OrchestrationRun {
    pub id: String,
    pub objective: String,
    pub coordinator_provider: Provider,
    pub coordinator_session_id: Option<String>,
    pub coordinator_run_id: Option<String>,
    pub coordinator_model: Option<String>,
    pub coordinator_reasoning_effort: Option<String>,
    pub coordinator_permission_mode: Option<String>,
    pub cwd: String,
    pub status: String, // active | completed | stopped
    pub revision: u64,
    pub consumer_generation: u64,
    pub origin_client_id: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    /// Team this run belongs to (set when a team takes over the session).
    #[serde(default)]
    pub team_id: Option<String>,
    /// Naro conversation id anchoring the coordinator (priority anchor for
    /// `wake_loop`; fallback is the native engine `coordinator_session_id`).
    #[serde(default)]
    pub coordinator_conversation_id: Option<String>,
}

/// A DAG Task node belonging to an OrchestrationRun.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct TaskNode {
    pub id: String,
    pub run_id: String,
    pub parent_task_id: Option<String>,
    pub title: String,
    pub spec: String,
    #[serde(default)]
    pub deps: Vec<String>,
    pub status: String, // pending | ready | dispatched | completed | failed | blocked
    pub result_summary: Option<String>,
    pub created_at: i64,
    pub completed_at: Option<i64>,
    /// Team member this task is assigned to (team mode).
    #[serde(default)]
    pub member_id: Option<String>,
    /// Workspace policy chosen for this task (team mode).
    #[serde(default)]
    pub workspace_policy: Option<WorkspacePolicy>,
}

/// One Worker execution attempt (Dispatch) — first-class live session in Naro.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct WorkerDispatch {
    pub id: String,
    pub run_id: String,
    pub task_id: String,
    pub title: String,
    pub spec: String,
    pub provider: Provider,
    pub model: Option<String>,
    pub reasoning_effort: Option<String>,
    pub permission_mode: Option<String>,
    pub worktree_mode: String, // current | new
    pub worktree_path: Option<String>,
    pub worktree_branch: Option<String>,
    pub base_commit: Option<String>,
    pub worker_session_id: Option<String>,
    pub worker_run_id: Option<String>,
    /// starting | running | waiting_approval | waiting_answer | waiting_user | completed | failed | stopped | circuit_broken
    pub status: String,
    pub outcome: Option<String>, // succeeded | failed | stopped
    pub summary: String,
    #[serde(default)]
    pub files_modified: Vec<String>,
    pub output: String,
    pub error: Option<String>,
    pub reported_model: Option<String>,
    pub progress_note: Option<String>,
    pub progress_updated_at: Option<i64>,
    #[serde(default)]
    pub approval: Option<Approval>,
    #[serde(default)]
    pub question: Option<QuestionRequest>,
    pub retry_of_dispatch_id: Option<String>,
    pub failure_count: u32,
    pub depth: u32,
    pub keep_open: bool,
    pub cleared: bool,
    pub origin_client_id: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub ended_at: Option<i64>,
    /// Team member id this dispatch belongs to (team mode).
    #[serde(default)]
    pub member_id: Option<String>,
    /// Human-readable member name snapshot (team mode).
    #[serde(default)]
    pub member_name: Option<String>,
    /// Same-wave dispatch grouping id (populated from an approved plan; wave
    /// aggregation itself lands in phase 2B).
    #[serde(default)]
    pub wave_id: Option<String>,
    /// Rework/rejection count for this member's sub-session.
    #[serde(default)]
    pub rework_count: u32,
    /// Last activity timestamp, feeding the 2B Watchdog timeout sweep.
    #[serde(default)]
    pub last_activity_at: Option<i64>,
}

impl WorkerDispatch {
    pub fn is_live(&self) -> bool {
        matches!(
            self.status.as_str(),
            "starting" | "running" | "waiting_approval" | "waiting_answer" | "waiting_user"
        )
    }

    pub fn needs_attention(&self) -> bool {
        matches!(
            self.status.as_str(),
            "waiting_approval" | "waiting_user" | "failed" | "circuit_broken"
        ) || self.approval.is_some()
            || self.question.is_some()
    }
}

// ---------------------------------------------------------------------------
// Live team org-chart projection
//
// These read-only structures are the single source of truth for the real-time
// organisation chart. The desktop renders them today; mobile clients can reuse
// the exact same payload later without re-deriving any state from raw DAG rows.
// All newly appended fields are `#[serde(default)]` so older snapshots stay
// deserialisable.
// ---------------------------------------------------------------------------

/// One task as shown on a live org-chart role card.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct LiveOrgTask {
    pub task_id: String,
    pub title: String,
    /// working | reworking | waiting_approval | waiting_user | ready |
    /// waiting_deps | failed | completed | stopped
    pub status: String,
    /// Human-readable titles of upstream `TaskNode.deps` task ids.
    #[serde(default)]
    pub deps_titles: Vec<String>,
    #[serde(default)]
    pub result_summary: Option<String>,
    #[serde(default)]
    pub rework_count: u32,
    /// Task description from `TaskNode.spec`; falls back to
    /// `WorkerDispatch.spec` for dispatches without a DAG task.
    #[serde(default)]
    pub spec: Option<String>,
    /// Files modified by the worker dispatch bound to this task.
    #[serde(default)]
    pub files_modified: Vec<String>,
}

/// One non-manager role as shown on a live org-chart peer track.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct LiveOrgRole {
    pub member_id: String,
    pub name: String,
    pub provider: Provider,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    /// Present only after real work was dispatched; `None` while the role is
    /// still blocked on upstream dependencies.
    #[serde(default)]
    pub dispatch_id: Option<String>,
    /// From `dispatch.worker_session_id`.
    #[serde(default)]
    pub conversation_id: Option<String>,
    /// working | reworking | waiting_approval | waiting_user | waiting_deps |
    /// failed | completed | idle
    pub status: String,
    #[serde(default)]
    pub rework_count: u32,
    #[serde(default)]
    pub worktree_branch: Option<String>,
    #[serde(default)]
    pub needs_attention: bool,
    #[serde(default)]
    pub tasks: Vec<LiveOrgTask>,
}

/// The single top-level (manager / Master) node of a live org chart.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct LiveOrgManager {
    /// Team manager name, falling back to `"Master"`.
    pub name: String,
    pub provider: Provider,
    #[serde(default)]
    pub model: Option<String>,
    /// planning | pending_approval | coordinating | completed | stopped
    pub status: String,
    /// e.g. 需求沟通中 / 方案待审批 / 协调推进中 / 已完成
    pub status_label: String,
}

/// A whole team's read-only real-time organisation chart.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct LiveTeamOrg {
    #[serde(default)]
    pub team_id: Option<String>,
    pub team_name: String,
    /// planning | running | waiting_attention | completed | stopped
    pub stage: String,
    pub manager: LiveOrgManager,
    #[serde(default)]
    pub roles: Vec<LiveOrgRole>,
}

impl LiveTeamOrg {
    /// Master-only chart for the moment a team session has produced its first
    /// message but the backend has not created an `OrchestrationRun` yet.
    pub fn planning_only(team: &TeamPreset, manager_active: bool) -> Self {
        let manager = team.members.iter().find(|member| member.is_manager);
        let name = manager
            .and_then(|member| {
                let name = member.name.trim();
                (!name.is_empty()).then(|| name.to_owned())
            })
            .unwrap_or_else(|| "Master".to_owned());
        Self {
            team_id: (!team.id.trim().is_empty()).then(|| team.id.clone()),
            team_name: team.name.clone(),
            stage: "planning".to_owned(),
            manager: LiveOrgManager {
                name,
                provider: manager.map(|member| member.provider).unwrap_or(Provider::Codex),
                model: manager.and_then(|member| member.model.clone()),
                status: "planning".to_owned(),
                status_label: if manager_active {
                    "需求沟通中".to_owned()
                } else {
                    "等待开始".to_owned()
                },
            },
            roles: Vec::new(),
        }
    }
}

/// Map a task status onto the (coarser) vocabulary used by live org cards.
fn live_task_status(node: &TaskNode, rework_count: u32, dispatch_status: Option<&str>) -> String {
    if let Some(status) = dispatch_status {
        match status {
            "waiting_approval" | "waiting_user" | "reworking" | "working" | "failed"
            | "completed" | "stopped" => return status.to_owned(),
            _ => {}
        }
    }
    match node.status.as_str() {
        "dispatched" if rework_count > 0 => "reworking".to_owned(),
        "dispatched" => "working".to_owned(),
        "completed" => "completed".to_owned(),
        "failed" => "failed".to_owned(),
        "ready" => "ready".to_owned(),
        "stopped" => "stopped".to_owned(),
        // pending / blocked and anything unknown still means "waiting on deps".
        _ => "waiting_deps".to_owned(),
    }
}

/// Dispatch status projected onto a task card (used for unbound fallback dispatches).
fn live_dispatch_task_status(dispatch: &WorkerDispatch) -> String {
    if dispatch.approval.is_some() {
        return "waiting_approval".to_owned();
    }
    if dispatch.question.is_some() || dispatch.status == "waiting_answer" {
        return "waiting_user".to_owned();
    }
    match dispatch.status.as_str() {
        "starting" | "running" if dispatch.rework_count > 0 => "reworking".to_owned(),
        "starting" | "running" => "working".to_owned(),
        "waiting_approval" => "waiting_approval".to_owned(),
        "waiting_user" => "waiting_user".to_owned(),
        "completed" => "completed".to_owned(),
        "failed" => "failed".to_owned(),
        "stopped" | "circuit_broken" => "stopped".to_owned(),
        _ => "waiting_deps".to_owned(),
    }
}

/// Critical-first ordering for the task preview on each role card.
fn live_task_priority(status: &str) -> u8 {
    match status {
        "waiting_approval" | "waiting_user" => 0,
        "reworking" | "working" => 1,
        "failed" => 2,
        "ready" | "waiting_deps" => 3,
        "completed" | "stopped" => 4,
        _ => 5,
    }
}

const UNASSIGNED_MEMBER_ID: &str = "__unassigned__";

fn live_member_key(member_id: Option<&str>) -> &str {
    member_id
        .filter(|id| !id.is_empty())
        .unwrap_or(UNASSIGNED_MEMBER_ID)
}

/// Aggregate a role's status / attention flag from its tasks and dispatches.
fn live_role_status(tasks: &[LiveOrgTask], dispatches: &[&WorkerDispatch], rework_count: u32) -> (String, bool) {
    let task_has = |statuses: &[&str]| tasks.iter().any(|task| statuses.contains(&task.status.as_str()));
    let dispatch_has = |statuses: &[&str]| {
        dispatches
            .iter()
            .any(|dispatch| statuses.contains(&dispatch.status.as_str()))
    };
    let active = dispatches.iter().any(|dispatch| dispatch.is_live());
    let needs_attention = task_has(&["waiting_approval", "waiting_user", "failed"])
        || dispatches.iter().any(|dispatch| dispatch.needs_attention());

    let status = if task_has(&["waiting_approval"])
        || dispatch_has(&["waiting_approval"])
        || dispatches.iter().any(|dispatch| dispatch.approval.is_some())
    {
        "waiting_approval"
    } else if task_has(&["waiting_user"])
        || dispatch_has(&["waiting_user", "waiting_answer"])
        || dispatches.iter().any(|dispatch| dispatch.question.is_some())
    {
        "waiting_user"
    } else if task_has(&["reworking"]) || (active && rework_count > 0) {
        "reworking"
    } else if task_has(&["working"]) || active {
        "working"
    } else if task_has(&["failed"]) || dispatch_has(&["failed", "circuit_broken"]) {
        "failed"
    } else if !tasks.is_empty() && tasks.iter().all(|task| matches!(task.status.as_str(), "completed" | "stopped")) {
        "completed"
    } else if !tasks.is_empty() && tasks.iter().all(|task| matches!(task.status.as_str(), "ready" | "waiting_deps")) {
        "waiting_deps"
    } else {
        "idle"
    };
    (status.to_owned(), needs_attention)
}

/// Pure projection-side twin of `runtime::run_fully_settled`: a snapshot whose
/// stored run status may lag one tick still reports a fully finished team when
/// the coordinator turn, pending plan, live dispatch and unsettled rows are all
/// gone.
fn live_team_fully_settled(
    run: &OrchestrationRun,
    pending_plan: Option<&DispatchPlan>,
    tasks: &[TaskNode],
    dispatches: &[WorkerDispatch],
) -> bool {
    if run.status == "stopped" || run.coordinator_run_id.is_some() {
        return false;
    }
    if pending_plan.is_some_and(|plan| plan.status == "pending") {
        return false;
    }
    let active: Vec<&WorkerDispatch> = dispatches.iter().filter(|d| !d.cleared).collect();
    if active.iter().any(|dispatch| dispatch.is_live()) {
        return false;
    }
    if tasks.is_empty() && active.is_empty() {
        return false;
    }
    let settled = |status: &str| matches!(status, "completed" | "stopped");
    tasks.iter().all(|task| settled(&task.status))
        && active.iter().all(|dispatch| settled(&dispatch.status))
}

fn live_manager_status(
    run: &OrchestrationRun,
    pending_plan: Option<&DispatchPlan>,
    has_work: bool,
    fully_settled: bool,
) -> (String, String) {
    if run.status == "completed" || fully_settled {
        ("completed".to_owned(), "已完成".to_owned())
    } else if run.status == "stopped" {
        ("stopped".to_owned(), "已停止".to_owned())
    } else if pending_plan.is_some_and(|plan| plan.status == "pending") {
        ("pending_approval".to_owned(), "方案待审批".to_owned())
    } else if has_work {
        ("coordinating".to_owned(), "协调推进中".to_owned())
    } else {
        ("planning".to_owned(), "需求沟通中".to_owned())
    }
}

/// Build the single read-only live org-chart projection from raw orchestration
/// rows. Pure function: no store / UI access, safe to call on every snapshot.
pub fn build_live_team_org(
    run: &OrchestrationRun,
    team: Option<&TeamPreset>,
    pending_plan: Option<&DispatchPlan>,
    tasks: &[TaskNode],
    dispatches: &[WorkerDispatch],
) -> LiveTeamOrg {
    // Rule A: before plan approval / DAG creation there are no peer roles at all.
    let active_dispatches: Vec<&WorkerDispatch> = dispatches.iter().filter(|d| !d.cleared).collect();
    let mut roles: Vec<LiveOrgRole> = Vec::new();

    if !tasks.is_empty() || !active_dispatches.is_empty() {
        let manager_id = team
            .and_then(|team| team.members.iter().find(|member| member.is_manager))
            .map(|member| member.id.as_str())
            .filter(|id| !id.is_empty());

        let mut member_ids: Vec<String> = Vec::new();
        // Named roster members first, in the preset's sort order.
        if let Some(team) = team {
            let mut roster: Vec<&TeamMemberPreset> = team.members.iter().collect();
            roster.sort_by_key(|member| member.sort_order);
            for member in roster {
                if member.is_manager || member.id.is_empty() {
                    continue;
                }
                let involved = tasks.iter().any(|task| task.member_id.as_deref() == Some(member.id.as_str()))
                    || active_dispatches
                        .iter()
                        .any(|dispatch| dispatch.member_id.as_deref() == Some(member.id.as_str()));
                if involved {
                    member_ids.push(member.id.clone());
                }
            }
        }
        // Unlisted (or unnamed) roles follow in first-appearance order.
        {
            let mut consider = |id: Option<&str>| {
                let key = live_member_key(id);
                if manager_id == Some(key) {
                    return;
                }
                if !member_ids.iter().any(|existing| existing == key) {
                    member_ids.push(key.to_owned());
                }
            };
            for dispatch in &active_dispatches {
                consider(dispatch.member_id.as_deref());
            }
            for task in tasks {
                consider(task.member_id.as_deref());
            }
        }

        let all_task_ids: Vec<&str> = tasks.iter().map(|task| task.id.as_str()).collect();
        for member_id in member_ids {
            let preset = team
                .and_then(|team| team.members.iter().find(|member| member.id == member_id));
            let role_dispatches: Vec<&WorkerDispatch> = active_dispatches
                .iter()
                .copied()
                .filter(|dispatch| live_member_key(dispatch.member_id.as_deref()) == member_id)
                .collect();
            let role_tasks: Vec<&TaskNode> = tasks
                .iter()
                .filter(|task| live_member_key(task.member_id.as_deref()) == member_id)
                .collect();

            let mut task_rows: Vec<(i64, LiveOrgTask)> = Vec::new();
            for task in &role_tasks {
                let dispatch = role_dispatches.iter().find(|d| d.task_id == task.id);
                let rework_count = dispatch.map(|d| d.rework_count).unwrap_or(0);
                let status = if let Some(dispatch) = dispatch {
                    if dispatch.approval.is_some() {
                        "waiting_approval".to_owned()
                    } else if dispatch.question.is_some() {
                        "waiting_user".to_owned()
                    } else {
                        live_task_status(task, rework_count, Some(&dispatch.status))
                    }
                } else {
                    live_task_status(task, 0, None)
                };
                let deps_titles = task
                    .deps
                    .iter()
                    .map(|dep| {
                        tasks
                            .iter()
                            .find(|node| node.id == *dep)
                            .map(|node| node.title.clone())
                            .unwrap_or_else(|| dep.clone())
                    })
                    .collect();
                task_rows.push((
                    task.created_at,
                    LiveOrgTask {
                        task_id: task.id.clone(),
                        title: task.title.clone(),
                        status,
                        deps_titles,
                        result_summary: task.result_summary.clone(),
                        rework_count,
                        spec: (!task.spec.trim().is_empty()).then(|| task.spec.clone()),
                        files_modified: dispatch
                            .map(|d| d.files_modified.clone())
                            .unwrap_or_default(),
                    },
                ));
            }
            // Fallback dispatch that never got a DAG TaskNode still produces a card.
            for dispatch in &role_dispatches {
                if all_task_ids.contains(&dispatch.task_id.as_str()) {
                    continue;
                }
                let summary = dispatch.summary.trim();
                task_rows.push((
                    dispatch.created_at,
                    LiveOrgTask {
                        task_id: dispatch.task_id.clone(),
                        title: dispatch.title.clone(),
                        status: live_dispatch_task_status(dispatch),
                        deps_titles: Vec::new(),
                        result_summary: (!summary.is_empty()).then(|| dispatch.summary.clone()),
                        rework_count: dispatch.rework_count,
                        spec: (!dispatch.spec.trim().is_empty()).then(|| dispatch.spec.clone()),
                        files_modified: dispatch.files_modified.clone(),
                    },
                ));
            }
            task_rows.sort_by(|(created_a, task_a), (created_b, task_b)| {
                live_task_priority(&task_a.status)
                    .cmp(&live_task_priority(&task_b.status))
                    .then_with(|| created_a.cmp(created_b))
            });
            let tasks: Vec<LiveOrgTask> = task_rows.into_iter().map(|(_, task)| task).collect();

            let current_dispatch = role_dispatches
                .iter()
                .copied()
                .max_by_key(|dispatch| (dispatch.created_at, dispatch.updated_at));
            let rework_count = role_dispatches
                .iter()
                .map(|dispatch| dispatch.rework_count)
                .max()
                .unwrap_or(0);
            let (status, needs_attention) = live_role_status(&tasks, &role_dispatches, rework_count);
            let name = preset
                .map(|member| member.name.trim())
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .or_else(|| {
                    role_dispatches
                        .iter()
                        .find_map(|dispatch| dispatch.member_name.as_deref().filter(|name| !name.is_empty()))
                        .map(str::to_owned)
                })
                .unwrap_or_else(|| {
                    if member_id == UNASSIGNED_MEMBER_ID {
                        "协作成员".to_owned()
                    } else {
                        member_id.clone()
                    }
                });
            let provider = preset
                .map(|member| member.provider)
                .or_else(|| current_dispatch.map(|dispatch| dispatch.provider))
                .unwrap_or(run.coordinator_provider);
            let model = preset
                .and_then(|member| member.model.clone())
                .filter(|model| !model.is_empty())
                .or_else(|| current_dispatch.and_then(|dispatch| dispatch.model.clone()));
            let reasoning_effort = preset
                .and_then(|member| member.reasoning_effort.clone())
                .filter(|effort| !effort.is_empty())
                .or_else(|| current_dispatch.and_then(|dispatch| dispatch.reasoning_effort.clone()));

            roles.push(LiveOrgRole {
                member_id,
                name,
                provider,
                model,
                reasoning_effort,
                dispatch_id: current_dispatch.map(|dispatch| dispatch.id.clone()),
                conversation_id: current_dispatch.and_then(|dispatch| dispatch.worker_session_id.clone()),
                status,
                rework_count,
                worktree_branch: current_dispatch.and_then(|dispatch| dispatch.worktree_branch.clone()),
                needs_attention,
                tasks,
            });
        }
    }

    let manager_member = team.and_then(|team| team.members.iter().find(|member| member.is_manager));
    let manager_name = manager_member
        .map(|member| member.name.trim())
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| "Master".to_owned());
    let fully_settled = run.status == "completed"
        || live_team_fully_settled(run, pending_plan, tasks, dispatches);
    let (manager_status, manager_label) =
        live_manager_status(run, pending_plan, !roles.is_empty(), fully_settled);
    let stage = if fully_settled {
        "completed".to_owned()
    } else if run.status == "stopped" {
        "stopped".to_owned()
    } else if roles.iter().any(|role| role.needs_attention) {
        "waiting_attention".to_owned()
    } else if !roles.is_empty() {
        "running".to_owned()
    } else {
        "planning".to_owned()
    };

    LiveTeamOrg {
        team_id: run
            .team_id
            .clone()
            .or_else(|| team.map(|team| team.id.clone()).filter(|id| !id.is_empty())),
        team_name: team
            .map(|team| team.name.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "智能团队".to_owned()),
        stage,
        manager: LiveOrgManager {
            name: manager_name,
            provider: manager_member
                .map(|member| member.provider)
                .unwrap_or(run.coordinator_provider),
            model: manager_member
                .and_then(|member| member.model.clone())
                .filter(|model| !model.is_empty())
                .or_else(|| run.coordinator_model.clone()),
            status: manager_status,
            status_label: manager_label,
        },
        roles,
    }
}

/// Persistent mailbox message between Coordinator and Workers.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct MailMessage {
    pub id: String,
    pub run_id: String,
    pub from_actor: String, // coordinator | dispatch:<id> | user
    pub to_actor: String,   // coordinator | dispatch:<id> | @all
    /// dispatch | worker_done | question | answer | escalation | instruction | status
    pub msg_type: String,
    pub subject: String,
    pub body: String,
    pub thread_id: Option<String>,
    pub delivered_at: Option<i64>,
    pub read_at: Option<i64>,
    pub created_at: i64,
}

/// Blocking question asked by a Worker to its Coordinator.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct PendingQuestion {
    pub message_id: String,
    pub run_id: String,
    pub dispatch_id: String,
    pub question: String,
    pub status: String, // pending | answered | closed
    pub answer_body: Option<String>,
    pub created_at: i64,
    pub answered_at: Option<i64>,
}

/// Full run snapshot delivered to Desktop / Web / iOS / Android UIs.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct RunSnapshot {
    pub run: OrchestrationRun,
    pub tasks: Vec<TaskNode>,
    pub dispatches: Vec<WorkerDispatch>,
    pub messages: Vec<MailMessage>,
    pub pending_questions: Vec<PendingQuestion>,
    /// Team preset attached to this run (when `run.team_id` is set).
    #[serde(default)]
    pub team: Option<TeamPreset>,
    /// The current pending (awaiting approval) dispatch plan, if any.
    #[serde(default)]
    pub pending_plan: Option<DispatchPlan>,
    /// Read-only real-time organisation-chart projection, shared by all clients.
    #[serde(default)]
    pub live_org: Option<LiveTeamOrg>,
}

/// Lightweight UI action payload for `/api/orchestration/actions`.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct UiAction {
    pub action: String,
    #[serde(default)]
    pub run_id: Option<String>,
    #[serde(default)]
    pub plan_id: Option<String>,
    #[serde(default)]
    pub dispatch_id: Option<String>,
    #[serde(default)]
    pub approval_id: Option<String>,
    #[serde(default)]
    pub allow: Option<bool>,
    #[serde(default)]
    pub option_id: Option<String>,
    #[serde(default)]
    pub question_id: Option<String>,
    #[serde(default)]
    pub answers: Option<BTreeMap<String, Vec<String>>>,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub interrupt: Option<bool>,
    #[serde(default)]
    pub delete_branch: Option<bool>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub settings: Option<OrchestrationSettings>,
    #[serde(default)]
    pub extra: Option<Value>,
}

/// How a team coordinator hands work to its members.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DispatchMode {
    /// Review the proposed plan before dispatching workers (default).
    #[default]
    ConfirmBeforeDispatch,
    /// Dispatch workers automatically without a review step.
    AutoDispatch,
}

/// Workspace isolation policy for a team.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspacePolicy {
    /// Share the current working directory (default).
    #[default]
    Shared,
    /// Use an independent Git worktree branch per worker.
    Worktree,
}

/// A reusable team member role preset. `id` is unique within a team and is
/// used to address this member when dispatching work.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct TeamMemberPreset {
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub role_description: String,
    /// Whether this member is the team manager. Exactly one member per team must be the manager.
    pub is_manager: bool,
    pub provider: Provider,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    /// Per-member fast mode preference, propagated to worker model options.
    #[serde(default)]
    pub fast_mode: Option<bool>,
    #[serde(default)]
    pub permission_mode: Option<String>,
    #[serde(default)]
    pub system_prompt: String,
    #[serde(default)]
    pub sort_order: i32,
}

/// A reusable team configuration preset.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct TeamPreset {
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub dispatch_mode: DispatchMode,
    #[serde(default)]
    pub default_workspace_policy: WorkspacePolicy,
    #[serde(default = "default_watchdog_timeout_secs")]
    pub watchdog_timeout_secs: u64,
    #[serde(default)]
    pub members: Vec<TeamMemberPreset>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

fn default_watchdog_timeout_secs() -> u64 {
    300
}

pub const TEAM_DOCUMENT_KIND: &str = "team";
pub const TEAM_DOCUMENT_VERSION: u32 = 1;
pub const MAX_TEAM_IMPORT_BYTES: usize = 256 * 1024;
pub const MAX_TEAM_NAME_CHARS: usize = 80;
pub const DUPLICATE_TEAM_SUFFIX: &str = "–copy";

#[derive(Clone, Debug, Deserialize, Serialize)]
struct TeamExportPreset {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    dispatch_mode: DispatchMode,
    #[serde(default)]
    default_workspace_policy: WorkspacePolicy,
    #[serde(default = "default_watchdog_timeout_secs")]
    watchdog_timeout_secs: u64,
    #[serde(default)]
    members: Vec<TeamMemberPreset>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct TeamExportDocument {
    naro: String,
    version: u32,
    team: TeamExportPreset,
}

impl From<&TeamPreset> for TeamExportPreset {
    fn from(team: &TeamPreset) -> Self {
        Self {
            name: team.name.trim().to_owned(),
            description: team.description.clone(),
            dispatch_mode: team.dispatch_mode,
            default_workspace_policy: team.default_workspace_policy,
            watchdog_timeout_secs: team.watchdog_timeout_secs,
            members: team.members.clone(),
        }
    }
}

impl From<TeamExportPreset> for TeamPreset {
    fn from(export: TeamExportPreset) -> Self {
        Self {
            id: String::new(),
            name: export.name,
            description: export.description,
            dispatch_mode: export.dispatch_mode,
            default_workspace_policy: export.default_workspace_policy,
            watchdog_timeout_secs: export.watchdog_timeout_secs,
            members: export.members,
            created_at: 0,
            updated_at: 0,
        }
    }
}

pub fn duplicated_team_name(original: &str) -> String {
    let trimmed = original.trim();
    let suffix_len = DUPLICATE_TEAM_SUFFIX.chars().count();
    let max_base = MAX_TEAM_NAME_CHARS.saturating_sub(suffix_len);
    let base: String = trimmed.chars().take(max_base).collect();
    let base = base.trim_end();
    if base.is_empty() {
        format!("team{DUPLICATE_TEAM_SUFFIX}")
    } else {
        format!("{base}{DUPLICATE_TEAM_SUFFIX}")
    }
}

impl TeamPreset {
    /// Clone this team as a brand-new unsaved preset with `–copy` appended to its name.
    pub fn duplicate(&self) -> Self {
        let mut cloned = self.clone();
        cloned.id = String::new();
        cloned.name = duplicated_team_name(&self.name);
        cloned.created_at = 0;
        cloned.updated_at = 0;
        cloned
    }

    /// Serialize this team preset into a clean, shareable Naro team JSON document.
    pub fn export_json(&self) -> Result<String, String> {
        let doc = TeamExportDocument {
            naro: TEAM_DOCUMENT_KIND.into(),
            version: TEAM_DOCUMENT_VERSION,
            team: TeamExportPreset::from(self),
        };
        serde_json::to_string_pretty(&doc).map_err(|_| "无法导出团队 JSON".into())
    }

    /// Parse and validate a team preset from either a Naro team JSON document
    /// (`{ "naro": "team", "version": 1, "team": { ... } }`) or a bare team JSON object.
    /// Always clears `id`, `created_at`, and `updated_at` so importing creates a new team.
    pub fn import_json(raw: &str) -> Result<Self, String> {
        if raw.len() > MAX_TEAM_IMPORT_BYTES {
            return Err("团队 JSON 不能超过 256 KiB".into());
        }
        let value: Value =
            serde_json::from_str(raw.trim()).map_err(|_| "团队 JSON 格式无效".to_owned())?;
        let obj = value
            .as_object()
            .ok_or_else(|| "团队 JSON 顶层必须是对象".to_owned())?;

        let mut team: TeamPreset = if obj.contains_key("team") || obj.contains_key("naro") {
            let doc: TeamExportDocument = serde_json::from_value(value)
                .map_err(|_| "团队 JSON 结构无效，请检查字段格式".to_owned())?;
            if doc.naro != TEAM_DOCUMENT_KIND {
                return Err("不是有效的 Naro 智能团队 JSON".into());
            }
            if doc.version != TEAM_DOCUMENT_VERSION {
                return Err(format!("不支持的团队 JSON 版本：{}", doc.version));
            }
            doc.team.into()
        } else {
            serde_json::from_value(value)
                .map_err(|_| "团队 JSON 结构无效，请检查字段格式".to_owned())?
        };

        team.id = String::new();
        team.created_at = 0;
        team.updated_at = 0;
        team.name = team.name.trim().to_owned();
        let name_len = team.name.chars().count();
        if name_len < 1 || name_len > MAX_TEAM_NAME_CHARS {
            return Err("团队名称需为 1–80 个字符".into());
        }
        if team.watchdog_timeout_secs > 86_400 {
            return Err("Master 静默巡检超时需为 0 或不超过 86400 秒".into());
        }
        if team.members.is_empty() {
            return Err("团队至少需要 1 名成员".into());
        }
        let managers = team.members.iter().filter(|m| m.is_manager).count();
        if managers != 1 {
            return Err(format!("团队需恰好 1 名 Master（当前 {managers} 名）"));
        }
        let mut seen = std::collections::HashSet::new();
        for (index, member) in team.members.iter_mut().enumerate() {
            member.name = member.name.trim().to_owned();
            member.id = member.id.trim().to_owned();
            if member.name.is_empty() {
                return Err("成员角色名称不能为空".into());
            }
            if !member.id.is_empty() && !seen.insert(member.id.clone()) {
                return Err(format!("角色 ID「{}」重复", member.id));
            }
            member.sort_order = index as i32;
        }
        Ok(team)
    }
}

/// Binds an ordinary (or new) conversation session to a team, so a session can
/// pick a team up front or be taken over by a team mid-flight.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct TeamSessionBinding {
    pub provider: Provider,
    pub session_id: String,
    pub team_id: String,
    pub bound_at: i64,
}

/// One item inside a team coordinator's proposed dispatch plan.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct DispatchPlanItem {
    /// Unique short key within the plan (e.g. `frontend_ui` / `t1`), referenced by `deps`.
    pub task_key: String,
    /// Target team member id (must be a non-manager member of the team).
    pub member_id: String,
    pub title: String,
    /// Self-contained task description and acceptance criteria.
    pub spec: String,
    /// Upstream `task_key`s that must complete before this item becomes ready.
    #[serde(default)]
    pub deps: Vec<String>,
    /// Workspace isolation for this item; defaults to the team's
    /// `default_workspace_policy` when not explicitly chosen.
    #[serde(default)]
    pub workspace_policy: WorkspacePolicy,
}

/// A coordinator-authored plan awaiting user approval (`pending | approved |
/// rejected | superseded`). Once approved, its items are materialized into DAG
/// `TaskNode`s and the ready first wave is auto-dispatched.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct DispatchPlan {
    #[serde(default)]
    pub id: String,
    pub run_id: String,
    pub team_id: String,
    /// Overall plan and division-of-labour rationale.
    pub summary: String,
    pub items: Vec<DispatchPlanItem>,
    pub status: String, // pending | approved | rejected | superseded
    /// Rejection or revision feedback from the user.
    #[serde(default)]
    pub feedback: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}
