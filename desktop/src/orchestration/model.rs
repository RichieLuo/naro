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
            return Err("主管静默巡检超时需为 0 或不超过 86400 秒".into());
        }
        if team.members.is_empty() {
            return Err("团队至少需要 1 名成员".into());
        }
        let managers = team.members.iter().filter(|m| m.is_manager).count();
        if managers != 1 {
            return Err(format!("团队需恰好 1 名主管（当前 {managers} 名）"));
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
