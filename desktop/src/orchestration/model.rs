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
