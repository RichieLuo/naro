//! Asynchronous Coordinator-Worker runtime with Auto-Wake Mailbox and DAG scheduling.
use super::{model::*, prompts, store::{Store, now_unix}};
use crate::{
    engine::{self, ModelOptions, Provider, Role, TurnRequest},
    git,
    service::{FollowUpRequest, Run, SendMode, Service, Status, references},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, Condvar, Mutex, Weak},
    time::{Duration, Instant},
};

const MAX_CIRCUIT_FAILURES: u32 = 3;
const MAX_OUTPUT_CHARS: usize = 24_000;

/// A run is "fully settled" when the coordinator turn is gone, no plan is
/// waiting for approval, nothing is live, and at least one non-cleared task or
/// dispatch exists whose every row reached a terminal successful state.
///
/// This is shared by the coordinator-turn exit and the dispatch-terminal paths
/// so a finished team never lingers as `active` in the sidebar.
pub(super) fn run_fully_settled(store: &Store, run: &OrchestrationRun) -> bool {
    if run.status != "active" || run.coordinator_run_id.is_some() {
        return false;
    }
    if store
        .latest_pending_plan_for_run(&run.id)
        .unwrap_or(None)
        .is_some()
    {
        return false;
    }
    let Ok(tasks) = store.list_tasks(&run.id) else {
        return false;
    };
    let Ok(dispatches) = store.list_dispatches(&run.id) else {
        return false;
    };
    let dispatches: Vec<&WorkerDispatch> = dispatches.iter().filter(|d| !d.cleared).collect();
    if dispatches.iter().any(|dispatch| dispatch.is_live()) {
        return false;
    }
    if tasks.is_empty() && dispatches.is_empty() {
        return false;
    }
    let settled = |status: &str| matches!(status, "completed" | "stopped");
    tasks.iter().all(|task| settled(&task.status))
        && dispatches.iter().all(|dispatch| settled(&dispatch.status))
}

#[derive(Clone, Debug)]
pub(super) struct CoordinatorContext {
    pub run_id: Option<String>,
    pub provider: Provider,
    /// Native engine session id (fallback anchor; reported via `Event::Session`).
    pub session_id: Option<String>,
    /// Naro conversation id (primary anchor, consistent with `wake_loop`).
    pub conversation_id: Option<String>,
    pub parent_run_id: String,
    pub cwd: PathBuf,
    pub model: Option<String>,
    pub reasoning_effort: Option<String>,
    pub permission_mode: Option<String>,
    pub origin_client_id: Option<String>,
    pub objective_hint: String,
    /// Team this coordinator is bound to (team mode only).
    pub team_id: Option<String>,
    /// Shared wave id assigned to all `naro_worker_start` calls made in the same
    /// AutoDispatch turn without an explicit `wave_id`, so parallel dispatches in
    /// one turn are aggregated into a single wave barrier.
    pub turn_wave_id: Option<String>,
}

#[derive(Clone, Debug)]
pub(super) enum TokenGrant {
    Coordinator(CoordinatorContext),
    Worker {
        run_id: String,
        dispatch_id: String,
    },
}

struct ReferenceGrant {
    run: Weak<Run>,
    origin_client_id: Option<String>,
    sources: HashSet<String>,
    coordinator_token: Option<String>,
}

pub(crate) struct ReferenceToolLease {
    host: Orchestrator,
    token: String,
}

impl Drop for ReferenceToolLease {
    fn drop(&mut self) {
        self.host.0.reference_tokens.lock().unwrap().remove(&self.token);
    }
}

pub(super) struct Inner {
    pub browser: crate::browser_bridge::Bridge,
    pub service: Service,
    pub store: Mutex<Store>,
    pub changed: Condvar,
    pub tokens: Mutex<HashMap<String, TokenGrant>>,
    reference_tokens: Mutex<HashMap<String, Arc<ReferenceGrant>>>,
    pub session_disabled: Mutex<HashSet<(Provider, String)>>,
    pub active_monitors: Mutex<HashSet<String>>,
    pub wake_lock: Mutex<()>,
    pub endpoint: String,
    pub worktrees_dir: PathBuf,
    /// Last `check_watchdog_at` alert timestamp per dispatch id, so silent members
    /// don't spam the coordinator mailbox within a single cooldown window.
    pub watchdog_notified_at: Mutex<HashMap<String, i64>>,
}

#[derive(Clone)]
pub struct Orchestrator(pub(super) Arc<Inner>);

#[derive(Clone, Default)]
pub struct WeakOrchestrator(Weak<Inner>);

impl WeakOrchestrator {
    pub fn upgrade(&self) -> Option<Orchestrator> {
        self.0.upgrade().map(Orchestrator)
    }
}

fn new_id(prefix: &str) -> String {
    let raw = uuid::Uuid::new_v4().simple().to_string();
    format!("{prefix}_{}", &raw[..12])
}

/// Deterministic short member ID derived from the role name, so an empty
/// member `id` resolves to a stable value across saves.
fn short_member_id(name: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(name.as_bytes());
    let hex = format!("{:x}", hasher.finalize());
    format!("m_{}", &hex[..10])
}

/// Fill in any empty member `id` with a stable short ID and guarantee uniqueness
/// within the team (collision suffix appended only when two roles share a name).
fn ensure_member_ids(members: &mut [TeamMemberPreset]) {
    let mut used: HashSet<String> = members
        .iter()
        .map(|m| m.id.trim())
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .collect();
    for m in members.iter_mut() {
        if !m.id.trim().is_empty() {
            continue;
        }
        let base = short_member_id(m.name.trim());
        let mut candidate = base.clone();
        let mut n = 2u32;
        while used.contains(&candidate) {
            candidate = format!("{base}_{n}");
            n += 1;
        }
        used.insert(candidate.clone());
        m.id = candidate;
    }
}

fn validate_team(team: &TeamPreset) -> Result<(), String> {
    let name = team.name.trim();
    let len = name.chars().count();
    if len < 1 || len > 80 {
        return Err("团队名称需为 1–80 个字符".into());
    }
    if team.watchdog_timeout_secs > 86_400 {
        return Err("团队巡检超时需为 0 或不超过 86400 秒".into());
    }
    let managers = team.members.iter().filter(|m| m.is_manager).count();
    if managers != 1 {
        return Err(format!("团队需恰好 1 名 Master（当前 {managers} 名）"));
    }
    let mut seen: HashSet<String> = HashSet::new();
    for m in &team.members {
        if m.name.trim().is_empty() {
            return Err("团队成员名称不能为空".into());
        }
        let id = m.id.trim();
        if id.is_empty() {
            return Err("团队成员 ID 不能为空".into());
        }
        if !seen.insert(id.to_owned()) {
            return Err(format!("团队成员 ID `{id}` 重复"));
        }
    }
    Ok(())
}

fn mint_token() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

fn payload_hash(value: &Value) -> String {
    let mut hasher = Sha256::new();
    hasher.update(value.to_string().as_bytes());
    format!("{:x}", hasher.finalize())
}

fn contains_private_key(text: &str) -> bool {
    text.contains("-----BEGIN ") && text.contains("PRIVATE KEY-----")
}

fn parse_agent_provider(raw: Option<&str>, default: Provider) -> Result<Provider, String> {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(default);
    };
    match s.to_ascii_lowercase().as_str() {
        "claude" | "claude-code" | "claudecode" => Ok(Provider::Claude),
        "codex" => Ok(Provider::Codex),
        "antigravity" | "agy" => Ok(Provider::Antigravity),
        "grok" | "grok-build" => Ok(Provider::Grok),
        "deepseek" | "dsh" | "deepseek-harness" => Ok(Provider::DeepSeek),
        "muse" | "muse-code" => Ok(Provider::Muse),
        other => Err(format!("未知引擎 `{other}`，支持：claude、codex、antigravity、grok、deepseek、muse")),
    }
}

/// Parse an optional workspace-policy tool argument into a `WorkspacePolicy`.
fn parse_workspace_policy_arg(raw: Option<&str>) -> Option<WorkspacePolicy> {
    match raw.map(str::trim) {
        Some("worktree" | "new" | "new_worktree") => Some(WorkspacePolicy::Worktree),
        Some("shared" | "current") => Some(WorkspacePolicy::Shared),
        _ => None,
    }
}

fn workspace_policy_mode(policy: WorkspacePolicy) -> &'static str {
    match policy {
        WorkspacePolicy::Shared => "current",
        WorkspacePolicy::Worktree => "new",
    }
}

/// Validate that all `deps` reference real task keys and form a DAG (no cycles).
fn validate_plan_dag(items: &[DispatchPlanItem]) -> Result<(), String> {
    let keys: HashSet<&str> = items.iter().map(|i| i.task_key.as_str()).collect();
    for item in items {
        for dep in &item.deps {
            if dep == &item.task_key {
                return Err(format!("任务 `{}` 不能依赖自身", item.task_key));
            }
            if !keys.contains(dep.as_str()) {
                return Err(format!("任务 `{}` 的前置依赖 `{dep}` 不存在", item.task_key));
            }
        }
    }

    fn visit<'a>(
        key: &'a str,
        items: &'a [DispatchPlanItem],
        visiting: &mut HashSet<&'a str>,
        visited: &mut HashSet<&'a str>,
    ) -> Result<(), String> {
        if visiting.contains(key) {
            return Err("方案依赖成环（存在循环依赖）".into());
        }
        if visited.contains(key) {
            return Ok(());
        }
        visiting.insert(key);
        if let Some(item) = items.iter().find(|i| i.task_key == key) {
            for dep in &item.deps {
                visit(dep, items, visiting, visited)?;
            }
        }
        visiting.remove(key);
        visited.insert(key);
        Ok(())
    }

    let mut visiting = HashSet::new();
    let mut visited = HashSet::new();
    for item in items {
        visit(&item.task_key, items, &mut visiting, &mut visited)?;
    }
    Ok(())
}

/// Apply user-provided plan overrides (`task_key -> { member_id?, workspace_policy?, spec? }`).
fn apply_plan_overrides(
    plan: &mut DispatchPlan,
    overrides: Option<&Value>,
    team: &TeamPreset,
) -> Result<(), String> {
    let Some(overrides) = overrides else {
        return Ok(());
    };
    let Some(map) = overrides.as_object() else {
        return Err("overrides 必须是 task_key → 覆盖项 的对象".into());
    };
    for (task_key, ov) in map {
        let item = plan
            .items
            .iter_mut()
            .find(|i| i.task_key == *task_key)
            .ok_or_else(|| format!("overrides 引用了不存在的 task_key：`{task_key}`"))?;
        if let Some(mid) = ov
            .get("member_id")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let member = team
                .members
                .iter()
                .find(|m| m.id == mid)
                .ok_or_else(|| format!("覆盖的成员 `{mid}` 不在团队名册中"))?;
            if member.is_manager {
                return Err(format!("覆盖的成员 `{mid}` 是 Master，不能作为 Worker"));
            }
            item.member_id = mid.to_owned();
        }
        if let Some(policy) = ov.get("workspace_policy").and_then(|v| v.as_str()) {
            item.workspace_policy = parse_workspace_policy_arg(Some(policy))
                .ok_or_else(|| format!("覆盖的 workspace_policy `{policy}` 无效"))?;
        }
        if let Some(spec) = ov
            .get("spec")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.contains('\0'))
        {
            item.spec = spec.to_owned();
        }
    }
    validate_plan_dag(&plan.items)?;
    Ok(())
}

/// Build the worker turn prompt, injecting the team member's role system prompt
/// (if any) into the worker preamble.
fn build_worker_prompt(dispatch: &WorkerDispatch, member_system_prompt: &str) -> String {
    let role_block = if member_system_prompt.trim().is_empty() {
        String::new()
    } else {
        format!("\n\n=== 角色设定 ===\n{}", member_system_prompt.trim())
    };
    format!(
        "{}{}\n\n=== TASK ===\n{}",
        prompts::worker_preamble(
            &dispatch.task_id,
            &dispatch.id,
            &dispatch.title,
            dispatch.worktree_branch.as_deref(),
            dispatch.base_commit.as_deref(),
        ),
        role_block,
        dispatch.spec
    )
}

fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_owned()
    } else {
        let mut out: String = text.chars().take(max).collect();
        out.push_str("\n…[truncated]");
        out
    }
}

/// JSON-based structural equality for value types that lack `PartialEq` (e.g.
/// `Approval` / `QuestionRequest`), used to detect real progress in `monitor_worker`.
fn serde_same<T: serde::Serialize>(a: &T, b: &T) -> bool {
    match (serde_json::to_string(a), serde_json::to_string(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

fn required_str(args: &Value, key: &str, max_len: usize) -> Result<String, String> {
    let val = args[key]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= max_len && !s.contains('\0'))
        .ok_or_else(|| format!("缺少必要参数 `{key}`"))?;
    if contains_private_key(val) {
        return Err(format!("参数 `{key}` 包含私钥块，已拒绝传递"));
    }
    Ok(val.to_owned())
}

fn optional_str(args: &Value, key: &str, max_len: usize) -> Option<String> {
    args[key]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.len() <= max_len && !s.contains('\0'))
        .map(str::to_owned)
}

fn short_title(spec: &str) -> String {
    let first_line = spec
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("Worker task");
    let chars: Vec<char> = first_line.chars().collect();
    if chars.len() <= 48 {
        first_line.to_owned()
    } else {
        let mut s: String = chars[..47].iter().collect();
        s.push('…');
        s
    }
}

impl Orchestrator {
    pub fn open(service: Service, endpoint: String) -> Result<Self, String> {
        let state_dir = crate::settings::state_dir()?;
        let host = Self::open_at(service, endpoint, &state_dir.join("orchestration"))?;
        host.start_background_loops();
        Ok(host)
    }

    // Fixtures open the store without a background loop retaining it past teardown.
    pub(crate) fn open_at(
        service: Service,
        endpoint: String,
        dir: &std::path::Path,
    ) -> Result<Self, String> {
        let store = Store::open(dir)?;
        let worktrees_dir = dir.join("worktrees");
        Ok(Self(Arc::new(Inner {
            service,
            browser: Default::default(),
            store: Mutex::new(store),
            changed: Condvar::new(),
            tokens: Mutex::new(HashMap::new()),
            reference_tokens: Mutex::new(HashMap::new()),
            session_disabled: Mutex::new(HashSet::new()),
            active_monitors: Mutex::new(HashSet::new()),
            wake_lock: Mutex::new(()),
            endpoint,
            worktrees_dir,
            watchdog_notified_at: Mutex::new(HashMap::new()),
        })))
    }

    pub fn browser(&self) -> &crate::browser_bridge::Bridge {
        &self.0.browser
    }

    pub fn browser_endpoint(&self) -> &str {
        &self.0.endpoint
    }

    pub(crate) fn bind_reference_tool(
        &self,
        run: &Arc<Run>,
        sources: HashSet<String>,
        origin_client_id: Option<String>,
        connection: &mut Option<ToolConnection>,
    ) -> Option<ReferenceToolLease> {
        let connection = connection.get_or_insert_with(|| ToolConnection {
            endpoint: self.0.endpoint.clone(),
            token: mint_token(),
            role: ToolRole::ConversationReferences,
            instructions: String::new(),
        });
        let coordinator_token = match connection.role {
            ToolRole::ConversationReferences => None,
            ToolRole::Browser => {
                connection.role = ToolRole::BrowserAndConversationReferences;
                None
            }
            ToolRole::Coordinator => {
                // The coordinator spans queued messages. Give each turn a fresh
                // reference token so its sources expire when its CLI call ends.
                connection.role = ToolRole::CoordinatorAndConversationReferences;
                Some(std::mem::replace(&mut connection.token, mint_token()))
            }
            _ => return None,
        };
        if !connection.instructions.is_empty() {
            connection.instructions.push_str("\n\n");
        }
        connection.instructions.push_str(references::TOOL_INSTRUCTIONS);
        let token = connection.token.clone();
        self.0.reference_tokens.lock().unwrap().insert(
            token.clone(),
            Arc::new(ReferenceGrant {
                run: Arc::downgrade(run),
                origin_client_id,
                sources,
                coordinator_token,
            }),
        );
        Some(ReferenceToolLease {
            host: self.clone(),
            token,
        })
    }

    pub fn downgrade(&self) -> WeakOrchestrator {
        WeakOrchestrator(Arc::downgrade(&self.0))
    }

    fn start_background_loops(&self) {
        let host = self.clone();
        let _ = std::thread::Builder::new()
            .name("naro-orch-wake".into())
            .spawn(move || host.wake_loop());
    }

    pub fn settings(&self) -> OrchestrationSettings {
        self.0.store.lock().unwrap().load_settings()
    }

    pub fn update_settings(&self, mut next: OrchestrationSettings) -> Result<OrchestrationSettings, String> {
        next.max_concurrent_workers = next.max_concurrent_workers.clamp(1, 8);
        next.max_nesting_depth = next.max_nesting_depth.clamp(1, 4);
        self.0.store.lock().unwrap().save_settings(&next)?;
        self.0.changed.notify_all();
        Ok(next)
    }

    pub fn available_providers(&self) -> Vec<Provider> {
        engine::available_providers()
    }

    pub fn list_snapshots(&self) -> Result<Vec<RunSnapshot>, String> {
        self.0.store.lock().unwrap().list_snapshots(40)
    }

    pub fn snapshot(&self, run_id: &str) -> Result<Option<RunSnapshot>, String> {
        self.0.store.lock().unwrap().snapshot(run_id)
    }

    pub fn owns_run(&self, run_id: &str) -> bool {
        self.0.store.lock().unwrap().owns_run(run_id)
    }

    pub fn owns_session(&self, provider: Provider, session_id: &str) -> bool {
        self.0.store.lock().unwrap().owns_session(provider, session_id)
    }

    pub fn list_teams(&self) -> Result<Vec<TeamPreset>, String> {
        self.0.store.lock().unwrap().list_teams()
    }

    pub fn get_team(&self, team_id: &str) -> Result<Option<TeamPreset>, String> {
        self.0.store.lock().unwrap().get_team(team_id)
    }

    pub fn save_team(&self, team: TeamPreset) -> Result<TeamPreset, String> {
        let mut team = team;
        team.id = team.id.trim().to_owned();
        team.name = team.name.trim().to_owned();
        for m in &mut team.members {
            m.name = m.name.trim().to_owned();
            m.id = m.id.trim().to_owned();
        }
        ensure_member_ids(&mut team.members);
        validate_team(&team)?;

        let ts = now_unix();
        let is_new = team.id.is_empty();
        if is_new {
            team.id = new_id("team");
            team.created_at = ts;
            team.updated_at = ts;
        } else {
            team.updated_at = ts;
        }
        // Resolve `created_at` and `sort_order` and persist under a single store
        // lock to avoid a read-then-write race across two separate lock acquisitions.
        let saved = {
            let store = self.0.store.lock().unwrap();
            if is_new {
                team.sort_order = store.next_team_sort_order()?;
            } else if let Some(existing) = store.get_team(&team.id)? {
                team.created_at = existing.created_at;
                team.sort_order = existing.sort_order;
            } else {
                team.created_at = ts;
                team.sort_order = store.next_team_sort_order()?;
            }
            store.save_team(&team)?
        };
        self.0.changed.notify_all();
        Ok(saved)
    }

    pub fn reorder_teams(&self, team_ids: Vec<String>) -> Result<Vec<TeamPreset>, String> {
        let teams = self.0.store.lock().unwrap().reorder_teams(&team_ids)?;
        self.0.changed.notify_all();
        Ok(teams)
    }

    pub fn delete_team(&self, team_id: &str) -> Result<bool, String> {
        let deleted = self.0.store.lock().unwrap().delete_team(team_id)?;
        self.0.changed.notify_all();
        Ok(deleted)
    }

    pub fn bind_session_team(
        &self,
        provider: Provider,
        session_id: String,
        team_id: String,
    ) -> Result<TeamSessionBinding, String> {
        let session_id = session_id.trim().to_owned();
        if session_id.is_empty() {
            return Err("会话 ID 不能为空".into());
        }
        let team_id = team_id.trim().to_owned();
        if team_id.is_empty() {
            return Err("团队 ID 不能为空".into());
        }
        if self
            .0
            .store
            .lock()
            .unwrap()
            .get_team(&team_id)?
            .is_none()
        {
            return Err(format!("团队 `{team_id}` 不存在"));
        }
        let binding = TeamSessionBinding {
            provider,
            session_id,
            team_id,
            bound_at: now_unix(),
        };
        let saved = self.0.store.lock().unwrap().bind_session_team(&binding)?;
        self.0.changed.notify_all();
        Ok(saved)
    }

    pub fn unbind_session_team(&self, provider: Provider, session_id: &str) -> Result<bool, String> {
        let removed = self
            .0
            .store
            .lock()
            .unwrap()
            .unbind_session_team(provider, session_id)?;
        self.0.changed.notify_all();
        Ok(removed)
    }

    pub fn get_session_team_binding(
        &self,
        provider: Provider,
        session_id: &str,
    ) -> Result<Option<TeamSessionBinding>, String> {
        self.0
            .store
            .lock()
            .unwrap()
            .get_session_team_binding(provider, session_id)
    }

    pub fn list_session_team_bindings(&self) -> Result<Vec<TeamSessionBinding>, String> {
        self.0.store.lock().unwrap().list_session_team_bindings()
    }

    /// Called for ordinary user turns (and coordinator wake turns) before launch.
    pub fn prepare_coordinator(
        &self,
        request: &mut TurnRequest,
        parent_run_id: &str,
        origin_client_id: Option<String>,
    ) -> Result<Option<String>, String> {
        let global = self.settings();
        let turn_override = request.orchestration.take();
        if let Some(ref ov) = turn_override {
            if let Some(sid) = request.session_id.as_deref() {
                let mut disabled = self.0.session_disabled.lock().unwrap();
                if ov.enabled {
                    disabled.remove(&(request.provider, sid.to_owned()));
                } else {
                    disabled.insert((request.provider, sid.to_owned()));
                }
            }
            if !ov.enabled {
                return Ok(None);
            }
        } else {
            if !global.enabled {
                return Ok(None);
            }
            if let Some(sid) = request.session_id.as_deref()
                && self
                    .0
                    .session_disabled
                    .lock()
                    .unwrap()
                    .contains(&(request.provider, sid.to_owned()))
            {
                return Ok(None);
            }
        }

        // Resolve the team this turn belongs to. Only team turns get coordinator
        // tools; ordinary single conversations stay 100% untouched (Ok(None)).
        let Some(team_id) = self.resolve_turn_team_id(&turn_override, request)? else {
            return Ok(None);
        };
        let team = self
            .0
            .store
            .lock()
            .unwrap()
            .get_team(&team_id)?
            .ok_or_else(|| format!("团队 `{team_id}` 不存在"))?;

        // If this session is itself a dispatched Worker being messaged directly by the user,
        // do NOT attach coordinator tools.
        if let Some(sid) = request.session_id.as_deref()
            && self
                .0
                .store
                .lock()
                .unwrap()
                .find_dispatch_by_session(request.provider, sid)?
                .is_some()
        {
            return Ok(None);
        }

        // Reuse an existing run keyed by native session id OR Naro conversation id.
        let existing_run = {
            let store = self.0.store.lock().unwrap();
            if let Some(sid) = request.session_id.as_deref()
                && let Some(run) = store.find_run_by_coordinator(request.provider, sid)?
            {
                Some(run)
            } else if let Some(cid) = request.conversation_id.as_deref()
                && let Some(run) = store.find_run_by_conversation(request.provider, cid)?
            {
                Some(run)
            } else {
                None
            }
        };

        let existing_run_id = if let Some(mut run) = existing_run {
            run.coordinator_run_id = Some(parent_run_id.to_owned());
            run.coordinator_model = request.options.model.clone().or(run.coordinator_model);
            run.coordinator_reasoning_effort = request
                .options
                .reasoning_effort
                .clone()
                .or(run.coordinator_reasoning_effort);
            run.coordinator_permission_mode = request
                .options
                .permission_mode
                .clone()
                .or(run.coordinator_permission_mode);
            if run.team_id.is_none() {
                run.team_id = Some(team_id.clone());
            }
            if run.coordinator_conversation_id.is_none() {
                run.coordinator_conversation_id = request.conversation_id.clone();
            }
            run.status = "active".into();
            run.updated_at = now_unix();
            run.revision += 1;
            self.0.store.lock().unwrap().upsert_run(&run)?;
            Some(run.id)
        } else {
            None
        };

        let token = mint_token();
        let ctx = CoordinatorContext {
            run_id: existing_run_id.clone(),
            provider: request.provider,
            session_id: request.session_id.clone(),
            conversation_id: request.conversation_id.clone(),
            parent_run_id: parent_run_id.to_owned(),
            cwd: request.cwd.clone(),
            model: request.options.model.clone(),
            reasoning_effort: request.options.reasoning_effort.clone(),
            permission_mode: request.options.permission_mode.clone(),
            origin_client_id,
            objective_hint: short_title(&request.prompt),
            team_id: Some(team_id.clone()),
            turn_wave_id: None,
        };
        self.0
            .tokens
            .lock()
            .unwrap()
            .insert(token.clone(), TokenGrant::Coordinator(ctx));

        // Team-scoped instructions: roster + pending plan + active member statuses.
        let (pending_plan, active_members) = match existing_run_id.as_deref() {
            Some(run_id) => {
                let store = self.0.store.lock().unwrap();
                (
                    store.latest_pending_plan_for_run(run_id)?,
                    store.list_dispatches(run_id)?,
                )
            }
            None => (None, Vec::new()),
        };
        request.helper_tools = Some(ToolConnection {
            endpoint: self.0.endpoint.clone(),
            token: token.clone(),
            role: ToolRole::Coordinator,
            instructions: prompts::team_coordinator_instructions(
                &team,
                pending_plan.as_ref(),
                &active_members,
            ),
        });
        Ok(Some(token))
    }

    /// Resolve the team for this turn: explicit `orchestration.team_id` first, then a
    /// persisted session binding (Naro `conversation_id` priority, native `session_id` fallback).
    fn resolve_turn_team_id(
        &self,
        turn_override: &Option<TurnOrchestration>,
        request: &TurnRequest,
    ) -> Result<Option<String>, String> {
        if let Some(ov) = turn_override
            && ov.enabled
            && let Some(tid) = ov.team_id.as_deref().map(str::trim).filter(|s| !s.is_empty())
        {
            return Ok(Some(tid.to_owned()));
        }
        let key = request
            .conversation_id
            .clone()
            .or_else(|| request.session_id.clone());
        if let Some(k) = key {
            if let Some(binding) = self
                .0
                .store
                .lock()
                .unwrap()
                .get_session_team_binding(request.provider, &k)?
            {
                return Ok(Some(binding.team_id));
            }
        }
        Ok(None)
    }

    /// Persist a session→team binding once a run's Naro conversation id is known.
    fn maybe_bind_run_team(&self, run: &OrchestrationRun) {
        let (Some(team_id), Some(conv_id)) =
            (run.team_id.clone(), run.coordinator_conversation_id.clone())
        else {
            return;
        };
        let binding = TeamSessionBinding {
            provider: run.coordinator_provider,
            session_id: conv_id,
            team_id,
            bound_at: now_unix(),
        };
        let _ = self.0.store.lock().unwrap().bind_session_team(&binding);
        self.0.changed.notify_all();
    }

    /// Binds the native session ID once the coordinator's first turn reports `Event::Session`,
    /// and anchors the Naro conversation id (priority) alongside it.
    pub fn coordinator_session_started(
        &self,
        coord_token: &str,
        session_id: &str,
        conversation_id: Option<&str>,
    ) {
        let mut run_to_update = None;
        {
            let mut tokens = self.0.tokens.lock().unwrap();
            if let Some(TokenGrant::Coordinator(ctx)) = tokens.get_mut(coord_token) {
                ctx.session_id = Some(session_id.to_owned());
                if let Some(cid) = conversation_id {
                    ctx.conversation_id = Some(cid.to_owned());
                }
                run_to_update = ctx.run_id.clone();
            }
        }
        if let Some(run_id) = run_to_update {
            let store = self.0.store.lock().unwrap();
            if let Ok(Some(mut run)) = store.get_run(&run_id) {
                run.coordinator_session_id = Some(session_id.to_owned());
                if let Some(cid) = conversation_id {
                    run.coordinator_conversation_id = Some(cid.to_owned());
                }
                run.updated_at = now_unix();
                let _ = store.upsert_run(&run);
                drop(store);
                self.maybe_bind_run_team(&run);
            }
            self.0.changed.notify_all();
        }
    }

    /// Persist `status = "completed"` once a team run has truly settled. A later
    /// user turn re-activates the run in `prepare_coordinator`, so this is safe.
    pub(super) fn maybe_complete_run(&self, run_id: &str) {
        {
            let store = self.0.store.lock().unwrap();
            if let Ok(Some(mut run)) = store.get_run(run_id)
                && run_fully_settled(&store, &run)
            {
                run.status = "completed".into();
                run.updated_at = now_unix();
                let _ = store.upsert_run(&run);
            }
        }
        self.0.changed.notify_all();
    }

    /// Called when a coordinator turn ends (normally or cancelled).
    /// Crucially: active workers keep running and will Auto-Wake the coordinator when done!
    pub fn coordinator_turn_finished(&self, coord_token: &str, _cancelled: bool) {
        let removed = self.0.tokens.lock().unwrap().remove(coord_token);
        if let Some(TokenGrant::Coordinator(ctx)) = removed
            && let Some(run_id) = ctx.run_id
        {
            {
                let store = self.0.store.lock().unwrap();
                if let Ok(Some(mut run)) = store.get_run(&run_id) {
                    if run.coordinator_run_id.as_deref() == Some(ctx.parent_run_id.as_str()) {
                        run.coordinator_run_id = None;
                    }
                    if run.coordinator_session_id.is_none() {
                        run.coordinator_session_id = ctx.session_id;
                    }
                    if run.coordinator_conversation_id.is_none() {
                        run.coordinator_conversation_id = ctx.conversation_id;
                    }
                    run.updated_at = now_unix();
                    let _ = store.upsert_run(&run);
                    drop(store);
                    self.maybe_bind_run_team(&run);
                }
            }
            // Trigger wake check immediately in case mail arrived right as turn was finishing.
            self.maybe_complete_run(&run_id);
        }
    }

    pub fn revoke_client(&self, client_id: &str) {
        let to_stop: Vec<(String, String)> = {
            let store = self.0.store.lock().unwrap();
            store
                .list_snapshots(50)
                .unwrap_or_default()
                .into_iter()
                .flat_map(|s| s.dispatches)
                .filter(|d| d.is_live() && d.origin_client_id.as_deref() == Some(client_id))
                .map(|d| (d.run_id, d.id))
                .collect()
        };
        for (_, dispatch_id) in to_stop {
            let _ = self.stop_worker(&dispatch_id);
        }
    }

    /// Auto-relay the result of a user directly steering a dispatched member's
    /// sub-session: update the dispatch, write a `user_intervention` mailbox message
    /// for the coordinator, and wake the coordinator to sync context — all without
    /// any manual button or conversation reference.
    pub fn on_direct_worker_turn_finished(
        &self,
        provider: Provider,
        conversation_id: &str,
        user_prompt: &str,
        reply_text: &str,
        changed_files: &[String],
        cancelled: bool,
    ) {
        if cancelled || conversation_id.trim().is_empty() {
            return;
        }
        let store = self.0.store.lock().unwrap();
        let Some(mut dispatch) = store
            .find_dispatch_by_session(provider, conversation_id)
            .ok()
            .flatten()
        else {
            return;
        };

        let ts = now_unix();
        let reply_summary = if reply_text.trim().is_empty() {
            "（成员未产出文本回复）".to_owned()
        } else {
            truncate_chars(reply_text.trim(), 4000)
        };
        let prompt_summary = truncate_chars(user_prompt.trim(), 2000);

        // Merge + dedupe the modified files into the dispatch.
        if !changed_files.is_empty() {
            let mut files = dispatch.files_modified.clone();
            for path in changed_files {
                if !files.iter().any(|f| f == path) {
                    files.push(path.clone());
                }
            }
            dispatch.files_modified = files;
        }
        if !reply_text.trim().is_empty() {
            dispatch.output = truncate_chars(reply_text, MAX_OUTPUT_CHARS);
        }
        dispatch.last_activity_at = Some(ts);
        dispatch.updated_at = ts;

        let member_label = dispatch
            .member_name
            .clone()
            .or_else(|| dispatch.member_id.clone())
            .unwrap_or_else(|| "未知成员".to_owned());
        let member_id = dispatch.member_id.clone().unwrap_or_default();
        let mut body = format!(
            "成员「{member_label}」（member_id: `{member_id}`，dispatch_id: `{}`）的子会话已被用户直接插话并完成本轮。\n\n用户插话指令：\n{prompt_summary}\n\n成员最新回复：\n{reply_summary}",
            dispatch.id
        );
        if !dispatch.files_modified.is_empty() {
            body.push_str(&format!(
                "\n\n改动文件：{}",
                dispatch.files_modified.join(", ")
            ));
        }
        if let Some(branch) = dispatch.worktree_branch.as_deref() {
            body.push_str(&format!("\nWorktree 分支：`{branch}`"));
        }

        let msg = MailMessage {
            id: new_id("msg"),
            run_id: dispatch.run_id.clone(),
            from_actor: "user".into(),
            to_actor: "coordinator".into(),
            msg_type: "user_intervention".into(),
            subject: format!("用户插话更新：{}", dispatch.title),
            body,
            thread_id: None,
            delivered_at: None,
            read_at: None,
            created_at: ts,
        };
        let _ = store.upsert_dispatch(&dispatch);
        let _ = store.insert_message(&msg);
        let _ = store.bump_run_revision(&dispatch.run_id);
        drop(store);
        // Wake the coordinator immediately to absorb the user's steering result.
        self.0.changed.notify_all();
    }

    /// Handle MCP tool calls from either a Coordinator or a Worker.
    pub fn call_tool(&self, token: &str, name: &str, args: Value) -> Result<Value, String> {
        if name == references::READ_TOOL {
            let grant = self.0.reference_tokens.lock().unwrap().get(token).cloned()
                .ok_or("本轮会话引用授权已失效")?;
            if grant.run.upgrade().is_none_or(|run| run.is_cancelled())
                || !self.0.service.client_authorized(grant.origin_client_id.as_deref())
            {
                return Err("本轮会话引用授权已失效".into());
            }
            let query: references::ReferenceRead = serde_json::from_value(args)
                .map_err(|_| "会话引用读取参数无效")?;
            if !grant.sources.contains(&query.conversation_id) {
                return Err("只能读取用户引用的会话".into());
            }
            return self.0.service.read_reference(query);
        }
        if let Some(op) = crate::browser_bridge::operation(name) {
            return self.browser().tool(token, op, args);
        }
        let reference_grant = self.0.reference_tokens.lock().unwrap().get(token).cloned();
        let token = reference_grant
            .as_ref()
            .and_then(|grant| grant.coordinator_token.as_deref())
            .unwrap_or(token);
        let grant = self
            .0
            .tokens
            .lock()
            .unwrap()
            .get(token)
            .cloned()
            .ok_or("当前轮次编排通道已关闭")?;

        match grant {
            TokenGrant::Coordinator(ctx) => {
                if !self
                    .0
                    .service
                    .client_authorized(ctx.origin_client_id.as_deref())
                {
                    return Err("发起设备授权已撤销".into());
                }
                match name {
                    "naro_task_create" => self.tool_task_create(token, ctx, args),
                    "naro_task_list" => self.tool_task_list(ctx, args),
                    "naro_worker_start" => self.tool_worker_start(token, ctx, args),
                    "naro_worker_send" => self.tool_worker_send(ctx, args),
                    "naro_reply" => self.tool_reply(ctx, args),
                    "naro_worker_list" => self.tool_worker_list(ctx),
                    "naro_worker_read" => self.tool_worker_read(ctx, args),
                    "naro_worker_stop" => self.tool_worker_stop(args),
                    "naro_team_propose_plan" => self.tool_team_propose_plan(token, ctx, args),
                    "naro_member_reject" => self.tool_member_reject(ctx, args),
                    "naro_member_inspect" => self.tool_member_inspect(ctx, args),
                    _ => Err(format!("未知协调者编排工具：{name}")),
                }
            }
            TokenGrant::Worker {
                run_id,
                dispatch_id,
            } => match name {
                "naro_progress" => self.tool_worker_progress(&run_id, &dispatch_id, args),
                "naro_ask" => self.tool_worker_ask(&run_id, &dispatch_id, args),
                "naro_escalate" => self.tool_worker_escalate(&run_id, &dispatch_id, args),
                "naro_worker_done" => self.tool_worker_done(&run_id, &dispatch_id, args),
                _ => Err(format!("未知 Worker 编排工具：{name}")),
            },
        }
    }

    fn ensure_run(
        &self,
        coord_token: &str,
        ctx: &CoordinatorContext,
        objective: Option<&str>,
    ) -> Result<OrchestrationRun, String> {
        if let Some(ref run_id) = ctx.run_id
            && let Some(run) = self.0.store.lock().unwrap().get_run(run_id)?
        {
            return Ok(run);
        }
        // Re-check the latest context in case `Event::Session` anchored the native
        // session id or the Naro conversation id after the token was minted.
        let latest = {
            let tokens = self.0.tokens.lock().unwrap();
            match tokens.get(coord_token) {
                Some(TokenGrant::Coordinator(live)) => live.clone(),
                _ => ctx.clone(),
            }
        };

        // Reuse an existing run keyed by native session id OR Naro conversation id.
        let existing = {
            let store = self.0.store.lock().unwrap();
            if let Some(sid) = latest.session_id.as_deref()
                && let Some(run) = store.find_run_by_coordinator(latest.provider, sid)?
            {
                Some(run)
            } else if let Some(cid) = latest.conversation_id.as_deref()
                && let Some(run) = store.find_run_by_conversation(latest.provider, cid)?
            {
                Some(run)
            } else {
                None
            }
        };
        if let Some(mut existing) = existing {
            existing.coordinator_run_id = Some(ctx.parent_run_id.clone());
            existing.status = "active".into();
            if existing.team_id.is_none() {
                existing.team_id = latest.team_id.clone();
            }
            if existing.coordinator_conversation_id.is_none() {
                existing.coordinator_conversation_id = latest.conversation_id.clone();
            }
            existing.updated_at = now_unix();
            existing.revision += 1;
            self.0.store.lock().unwrap().upsert_run(&existing)?;
            {
                let mut tokens = self.0.tokens.lock().unwrap();
                if let Some(TokenGrant::Coordinator(live)) = tokens.get_mut(coord_token) {
                    live.run_id = Some(existing.id.clone());
                }
            }
            self.maybe_bind_run_team(&existing);
            return Ok(existing);
        }

        let ts = now_unix();
        let run = OrchestrationRun {
            id: new_id("run"),
            objective: objective
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&ctx.objective_hint)
                .to_owned(),
            coordinator_provider: ctx.provider,
            coordinator_session_id: latest.session_id,
            coordinator_run_id: Some(ctx.parent_run_id.clone()),
            coordinator_model: ctx.model.clone(),
            coordinator_reasoning_effort: ctx.reasoning_effort.clone(),
            coordinator_permission_mode: ctx.permission_mode.clone(),
            cwd: ctx.cwd.to_string_lossy().into_owned(),
            status: "active".into(),
            revision: 1,
            consumer_generation: 0,
            origin_client_id: ctx.origin_client_id.clone(),
            created_at: ts,
            updated_at: ts,
            team_id: latest.team_id.clone(),
            coordinator_conversation_id: latest.conversation_id.clone(),
        };
        self.0.store.lock().unwrap().upsert_run(&run)?;
        {
            let mut tokens = self.0.tokens.lock().unwrap();
            if let Some(TokenGrant::Coordinator(live)) = tokens.get_mut(coord_token) {
                live.run_id = Some(run.id.clone());
            }
        }
        self.maybe_bind_run_team(&run);
        self.0.changed.notify_all();
        Ok(run)
    }

    fn tool_task_create(
        &self,
        coord_token: &str,
        ctx: CoordinatorContext,
        args: Value,
    ) -> Result<Value, String> {
        let req_id = optional_str(&args, "request_id", 128).unwrap_or_default();
        let hash = payload_hash(&args);
        if let Some(cached) = self
            .0
            .store
            .lock()
            .unwrap()
            .check_receipt(&req_id, "task_create", &hash)?
        {
            return Ok(cached);
        }
        let spec = required_str(&args, "spec", 32_000)?;
        let title = optional_str(&args, "title", 120).unwrap_or_else(|| short_title(&spec));
        let deps: Vec<String> = args["deps"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()))
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let member_id = optional_str(&args, "member_id", 64);
        let workspace_policy = parse_workspace_policy_arg(args["workspace_policy"].as_str());
        let run = self.ensure_run(coord_token, &ctx, optional_str(&args, "objective", 240).as_deref())?;

        let status = {
            let store = self.0.store.lock().unwrap();
            let existing_tasks = store.list_tasks(&run.id)?;
            let completed: HashSet<&str> = existing_tasks
                .iter()
                .filter(|t| t.status == "completed")
                .map(|t| t.id.as_str())
                .collect();
            if deps.iter().all(|d| completed.contains(d.as_str())) {
                "ready"
            } else {
                "pending"
            }
        };

        let task = TaskNode {
            id: new_id("task"),
            run_id: run.id.clone(),
            parent_task_id: optional_str(&args, "parent_task_id", 64),
            title,
            spec,
            deps,
            status: status.into(),
            result_summary: None,
            created_at: now_unix(),
            completed_at: None,
            member_id,
            workspace_policy,
        };
        let receipt = json!({
            "run_id": run.id,
            "task_id": task.id,
            "title": task.title,
            "status": task.status,
            "deps": task.deps,
        });
        {
            let store = self.0.store.lock().unwrap();
            store.upsert_task(&task)?;
            store.bump_run_revision(&run.id)?;
            store.save_receipt(&req_id, "task_create", &hash, &receipt)?;
        }
        self.0.changed.notify_all();
        Ok(receipt)
    }

    fn tool_task_list(&self, ctx: CoordinatorContext, args: Value) -> Result<Value, String> {
        let ready_only = args["ready_only"].as_bool().unwrap_or(false);
        let Some(run_id) = ctx.run_id else {
            return Ok(json!({"tasks": []}));
        };
        let tasks = self.0.store.lock().unwrap().list_tasks(&run_id)?;
        let filtered: Vec<Value> = tasks
            .into_iter()
            .filter(|t| !ready_only || t.status == "ready")
            .map(|t| {
                json!({
                    "task_id": t.id,
                    "title": t.title,
                    "status": t.status,
                    "deps": t.deps,
                    "result_summary": t.result_summary,
                })
            })
            .collect();
        Ok(json!({"run_id": run_id, "tasks": filtered}))
    }

    /// Reuse the member's idle dispatch for a new task: point it at `task`, refresh
    /// role config (current team config wins, existing values only fill gaps), and
    /// persist. Returns the updated dispatch. Does NOT launch anything.
    pub(super) fn apply_member_reuse(
        &self,
        run_id: &str,
        member: &TeamMemberPreset,
        task: &TaskNode,
        model: Option<String>,
        reasoning_effort: Option<String>,
        permission_mode: Option<String>,
        wave_id: Option<String>,
    ) -> Result<Option<WorkerDispatch>, String> {
        let existing_dispatch = self
            .0
            .store
            .lock()
            .unwrap()
            .find_dispatch_by_member(run_id, &member.id)?;
        let Some(mut existing) = existing_dispatch else {
            return Ok(None);
        };
        if existing.is_live() {
            return Ok(None);
        }
        let ts = now_unix();
        // Point the member's persistent sub-session at the NEW task and leave the old
        // (completed) task history untouched — never rewrite the previous node.
        if existing.task_id != task.id {
            existing.rework_count = 0;
            existing.files_modified.clear();
            existing.summary.clear();
            existing.output.clear();
        }
        existing.task_id = task.id.clone();
        existing.spec = task.spec.clone();
        existing.title = task.title.clone();
        if existing.member_name.is_none() {
            existing.member_name = Some(member.name.clone());
        }
        existing.wave_id = wave_id.clone().or(existing.wave_id);
        existing.status = "running".into();
        existing.outcome = None;
        existing.error = None;
        existing.progress_note = None;
        existing.ended_at = None;
        existing.updated_at = ts;
        existing.last_activity_at = Some(ts);
        existing.provider = member.provider;
        existing.model = model.clone().or(existing.model.clone());
        existing.reasoning_effort = reasoning_effort.clone().or(existing.reasoning_effort.clone());
        existing.permission_mode = permission_mode.clone().or(existing.permission_mode.clone());
        {
            let store = self.0.store.lock().unwrap();
            // Tag the (already-persisted) new task to this member.
            let mut new_task = store.get_task(&task.id)?.ok_or("新任务缺失")?;
            new_task.member_id = Some(member.id.clone());
            new_task.workspace_policy = task.workspace_policy;
            store.upsert_task(&new_task)?;
            store.upsert_dispatch(&existing)?;
        }
        Ok(Some(existing))
    }

    fn tool_worker_start(
        &self,
        coord_token: &str,
        ctx: CoordinatorContext,
        args: Value,
    ) -> Result<Value, String> {
        let req_id = optional_str(&args, "request_id", 128).unwrap_or_default();
        let hash = payload_hash(&args);
        if let Some(cached) = self
            .0
            .store
            .lock()
            .unwrap()
            .check_receipt(&req_id, "worker_start", &hash)?
        {
            return Ok(cached);
        }

        let run = self.ensure_run(coord_token, &ctx, None)?;
        let settings = self.settings();

        // Enforce concurrency cap cleanly.
        let live_count = self
            .0
            .store
            .lock()
            .unwrap()
            .list_dispatches(&run.id)?
            .iter()
            .filter(|d| d.is_live())
            .count();
        if live_count >= settings.max_concurrent_workers as usize {
            return Err(format!(
                "当前已有 {live_count} 个运行中的 Worker（上限 {}），请先结束本轮等待部分完成再派发下一批。",
                settings.max_concurrent_workers
            ));
        }

        let team = if let Some(team_id) = run.team_id.as_deref() {
            Some(
                self.0
                    .store
                    .lock()
                    .unwrap()
                    .get_team(team_id)?
                    .ok_or_else(|| format!("团队 `{team_id}` 不存在"))?,
            )
        } else {
            None
        };

        // Resolve or create Task node.
        let task = if let Some(tid) = optional_str(&args, "task_id", 64) {
            let mut existing = self
                .0
                .store
                .lock()
                .unwrap()
                .get_task(&tid)?
                .ok_or_else(|| format!("未找到任务 `{tid}`"))?;
            if existing.status == "pending" {
                return Err(format!("任务 `{tid}` 的前置依赖尚未全部完成，暂不可启动"));
            }
            existing.status = "dispatched".into();
            self.0.store.lock().unwrap().upsert_task(&existing)?;
            existing
        } else {
            let spec = required_str(&args, "spec", 32_000)?;
            let title = optional_str(&args, "title", 120).unwrap_or_else(|| short_title(&spec));
            let node = TaskNode {
                id: new_id("task"),
                run_id: run.id.clone(),
                parent_task_id: None,
                title,
                spec,
                deps: vec![],
                status: "dispatched".into(),
                result_summary: None,
                created_at: now_unix(),
                completed_at: None,
                member_id: optional_str(&args, "member_id", 64),
                workspace_policy: parse_workspace_policy_arg(args["workspace_policy"].as_str()),
            };
            self.0.store.lock().unwrap().upsert_task(&node)?;
            node
        };

        // Team mode: resolve the target member and apply the team's role config.
        let member = if let Some(team) = team.as_ref() {
            let member_id = optional_str(&args, "member_id", 64)
                .or_else(|| task.member_id.clone())
                .ok_or_else(|| "团队模式下派发必须指定 `member_id`".to_owned())?;
            let member = team
                .members
                .iter()
                .find(|m| m.id == member_id)
                .ok_or_else(|| format!("成员 `{member_id}` 不在团队名册中"))?
                .clone();
            if member.is_manager {
                return Err(format!("`{member_id}` 是 Master，不能作为 Worker 派发"));
            }
            // Confirm-before-dispatch hard gate: no worker start before an approved plan.
            if team.dispatch_mode == DispatchMode::ConfirmBeforeDispatch
                && !self.0.store.lock().unwrap().has_approved_plan_for_run(&run.id)?
            {
                return Err(
                    "本团队采用「先审后派」模式：请先调用 naro_team_propose_plan 提交方案并等待用户审批，通过后才能启动成员。"
                        .to_owned(),
                );
            }
            // Reject concurrent double-dispatch of the same role.
            let existing_live = self
                .0
                .store
                .lock()
                .unwrap()
                .find_dispatch_by_member(&run.id, &member_id)?
                .is_some_and(|d| d.is_live());
            if existing_live {
                return Err(format!(
                    "成员 `{member_id}` 正在运行中，请用 naro_worker_send 追加指令或等待其本轮完成。"
                ));
            }
            Some(member)
        } else {
            None
        };

        // Provider/model/effort/permission: team member config is forced; args only fallback.
        let provider = if let Some(m) = member.as_ref() {
            m.provider
        } else {
            parse_agent_provider(
                args["agent"]
                    .as_str()
                    .or_else(|| args["provider"].as_str()),
                ctx.provider,
            )?
        };
        engine::ensure_cli_available(provider)?;

        let model = member
            .as_ref()
            .and_then(|m| m.model.clone())
            .or_else(|| optional_str(&args, "model", 128));
        let reasoning_effort = member
            .as_ref()
            .and_then(|m| m.reasoning_effort.clone())
            .or_else(|| optional_str(&args, "reasoning_effort", 64));
        let permission_mode = member
            .as_ref()
            .and_then(|m| m.permission_mode.clone())
            .or_else(|| optional_str(&args, "permission_mode", 64))
            .or_else(|| (provider == ctx.provider).then(|| ctx.permission_mode.clone()).flatten());
        let member_system_prompt = member
            .as_ref()
            .map(|m| m.system_prompt.trim().to_owned())
            .unwrap_or_default();
        let keep_open = args["keep_open"].as_bool().unwrap_or(false);

        // Workspace policy: explicit tool arg > team default > shared/current.
        let worktree_mode = if let Some(policy) = parse_workspace_policy_arg(args["workspace_policy"].as_str()) {
            workspace_policy_mode(policy)
        } else if let Some(wt) = args["worktree"].as_str().map(str::trim) {
            match wt {
                "new" | "new-child" | "new_worktree" => "new",
                _ => "current",
            }
        } else if let Some(team) = team.as_ref() {
            workspace_policy_mode(team.default_workspace_policy)
        } else {
            "current"
        };

        let new_session = args["new_session"].as_bool().unwrap_or(false);
        let explicit_wave_id = optional_str(&args, "wave_id", 64);
        // Auto wave grouping: in AutoDispatch mode, multiple `naro_worker_start`
        // calls in the same coordinator turn share one wave id (unless the caller
        // explicitly chose a wave), so the wave barrier aggregates their completion
        // instead of waking the coordinator after the first one finishes.
        let wave_id = if explicit_wave_id.is_some() {
            explicit_wave_id
        } else if team
            .as_ref()
            .is_some_and(|t| t.dispatch_mode == DispatchMode::AutoDispatch)
        {
            let mut tokens = self.0.tokens.lock().unwrap();
            match tokens.get_mut(coord_token) {
                Some(TokenGrant::Coordinator(live)) => {
                    let w = live
                        .turn_wave_id
                        .get_or_insert_with(|| new_id("wave"))
                        .clone();
                    Some(w)
                }
                _ => None,
            }
        } else {
            None
        };
        let ts = now_unix();

        // Same-role session reuse (team mode, idle member): resume its existing dispatch.
        if let (Some(member), false) = (member.as_ref(), new_session) {
            let member_id = member.id.clone();
            if let Some(existing) = self.apply_member_reuse(
                &run.id,
                member,
                &task,
                model.clone(),
                reasoning_effort.clone(),
                permission_mode.clone(),
                wave_id.clone(),
            )? {
                let store = self.0.store.lock().unwrap();
                store.insert_message(&MailMessage {
                    id: new_id("msg"),
                    run_id: run.id.clone(),
                    from_actor: "coordinator".into(),
                    to_actor: format!("dispatch:{}", existing.id),
                    msg_type: "dispatch".into(),
                    subject: existing.title.clone(),
                    body: existing.spec.clone(),
                    thread_id: None,
                    delivered_at: Some(ts),
                    read_at: Some(ts),
                    created_at: ts,
                })?;
                store.bump_run_revision(&run.id)?;
                store.save_receipt(&req_id, "worker_start", &hash, &json!({
                    "run_id": run.id,
                    "task_id": task.id,
                    "dispatch_id": existing.id,
                    "title": existing.title,
                    "agent": provider_label_key(existing.provider),
                    "status": "running",
                    "reused": true,
                }))?;
                drop(store);
                self.0.changed.notify_all();

                let prompt = build_worker_prompt(&existing, &member_system_prompt);
                self.launch_worker_turn(
                    existing.id.clone(),
                    prompt,
                    existing.worker_session_id.is_some(),
                )?;
                return Ok(json!({
                    "run_id": run.id,
                    "task_id": task.id,
                    "dispatch_id": existing.id,
                    "member_id": Some(member_id),
                    "title": existing.title,
                    "agent": provider_label_key(existing.provider),
                    "status": "running",
                    "reused": true,
                    "next": "复用该成员既有子会话续接上下文。"
                }));
            }
        }

        // Optional Git worktree isolation when explicitly requested.
        let (worktree_path, worktree_branch, base_commit) = if worktree_mode == "new" {
            let info = git::worktree_create(&ctx.cwd, &task.title, &self.0.worktrees_dir)?;
            (
                Some(info.path.to_string_lossy().into_owned()),
                Some(info.branch),
                Some(info.base_commit),
            )
        } else {
            (None, None, None)
        };

        let member_id = member.as_ref().map(|m| m.id.clone()).or_else(|| task.member_id.clone());
        let member_name = member.as_ref().map(|m| m.name.clone());
        let dispatch = WorkerDispatch {
            id: new_id("disp"),
            run_id: run.id.clone(),
            task_id: task.id.clone(),
            title: task.title.clone(),
            spec: task.spec.clone(),
            provider,
            model,
            reasoning_effort,
            permission_mode,
            worktree_mode: worktree_mode.into(),
            worktree_path,
            worktree_branch,
            base_commit,
            worker_session_id: None,
            worker_run_id: None,
            status: "starting".into(),
            outcome: None,
            summary: String::new(),
            files_modified: vec![],
            output: String::new(),
            error: None,
            reported_model: None,
            progress_note: None,
            progress_updated_at: None,
            approval: None,
            question: None,
            retry_of_dispatch_id: optional_str(&args, "retry_of_dispatch_id", 64),
            failure_count: 0,
            depth: 1,
            keep_open,
            cleared: false,
            origin_client_id: ctx.origin_client_id.clone(),
            created_at: ts,
            updated_at: ts,
            ended_at: None,
            member_id,
            member_name,
            wave_id,
            rework_count: 0,
            last_activity_at: Some(ts),
        };

        let receipt = json!({
            "run_id": run.id,
            "task_id": dispatch.task_id,
            "dispatch_id": dispatch.id,
            "title": dispatch.title,
            "member_id": dispatch.member_id,
            "agent": provider_label_key(provider),
            "worktree": dispatch.worktree_mode,
            "worktree_branch": dispatch.worktree_branch,
            "status": "starting",
            "next": "Worker launched asynchronously. Start any remaining independent workers, then END YOUR TURN. Naro will wake you automatically when results or questions arrive."
        });

        {
            let store = self.0.store.lock().unwrap();
            store.upsert_dispatch(&dispatch)?;
            store.insert_message(&MailMessage {
                id: new_id("msg"),
                run_id: run.id.clone(),
                from_actor: "coordinator".into(),
                to_actor: format!("dispatch:{}", dispatch.id),
                msg_type: "dispatch".into(),
                subject: dispatch.title.clone(),
                body: dispatch.spec.clone(),
                thread_id: None,
                delivered_at: Some(ts),
                read_at: Some(ts),
                created_at: ts,
            })?;
            store.bump_run_revision(&run.id)?;
            store.save_receipt(&req_id, "worker_start", &hash, &receipt)?;
        }
        self.0.changed.notify_all();

        let prompt = build_worker_prompt(&dispatch, &member_system_prompt);
        self.launch_worker_turn(dispatch.id.clone(), prompt, false)?;
        Ok(receipt)
    }

    fn launch_worker_turn(
        &self,
        dispatch_id: String,
        prompt: String,
        is_resume: bool,
    ) -> Result<(), String> {
        let (dispatch, run) = {
            let store = self.0.store.lock().unwrap();
            let d = store
                .get_dispatch(&dispatch_id)?
                .ok_or("未找到对应 Worker")?;
            let r = store.get_run(&d.run_id)?.ok_or("未找到编排运行记录")?;
            (d, r)
        };

        // Fast mode is a persisted per-member preference: load it from the team
        // preset so worker turns honor the roster configuration. Keep the store
        // lock scoped to this lookup and release it before the engine call.
        let member_fast_mode = {
            let store = self.0.store.lock().unwrap();
            if let (Some(team_id), Some(member_id)) =
                (run.team_id.as_deref(), dispatch.member_id.as_deref())
            {
                store
                    .get_team(team_id)?
                    .and_then(|team| {
                        team.members
                            .into_iter()
                            .find(|member| member.id.as_str() == member_id)
                    })
                    .and_then(|member| member.fast_mode)
            } else {
                None
            }
        };

        let cwd = dispatch
            .worktree_path
            .as_deref()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(&run.cwd));

        let worker_token = mint_token();
        self.0.tokens.lock().unwrap().insert(
            worker_token.clone(),
            TokenGrant::Worker {
                run_id: dispatch.run_id.clone(),
                dispatch_id: dispatch.id.clone(),
            },
        );

        let worker_instructions = prompts::worker_preamble(
            &dispatch.task_id,
            &dispatch.id,
            &dispatch.title,
            dispatch.worktree_branch.as_deref(),
            dispatch.base_commit.as_deref(),
        );

        let project_id = run
            .coordinator_conversation_id
            .as_deref()
            .and_then(|id| self.0.service.conversation(id).ok().flatten())
            .map(|conversation| conversation.project_id);
        let mut request = TurnRequest {
            materials_only: false,
            orchestration: None,
            helper_tools: Some(ToolConnection {
                endpoint: self.0.endpoint.clone(),
                token: worker_token.clone(),
                role: ToolRole::Worker,
                instructions: worker_instructions,
            }),
            provider: dispatch.provider,
            // The service resolves the native CLI session from the member's Naro binding.
            conversation_id: if is_resume {
                dispatch.worker_session_id.clone()
            } else {
                None
            },
            client_message_id: None,
            session_id: None,
            cwd,
            additional_directories: vec![],
            context_files: vec![],
            agent: None,
            worktree: None,
            project_id,
            routing_enabled: None,
            routing_mode: None,
            routing_group_id: None,
            options: ModelOptions {
                model: dispatch.model.clone(),
                reasoning_effort: dispatch.reasoning_effort.clone(),
                fast_mode: member_fast_mode,
                permission_mode: dispatch.permission_mode.clone(),
                approval_policy: None,
                collaboration_mode: None,
            },
            prompt,
            images: vec![],
            conversation_reference_ids: Vec::new(),
            local_files: vec![],
        };

        // Ensure valid default permission mode if none was requested.
        if request.options.permission_mode.is_none() {
            if let Ok(perm) = engine::helper_permission_options(dispatch.provider, None, false) {
                request.options.permission_mode = perm.permission_mode;
                request.options.approval_policy = perm.approval_policy;
            }
        }

        let summary = match self
            .0
            .service
            .start_orchestration_worker(request, dispatch.origin_client_id.clone())
        {
            Ok(s) => s,
            Err(err) => {
                self.0.tokens.lock().unwrap().remove(&worker_token);
                self.fail_dispatch(&dispatch.id, &err);
                return Err(err);
            }
        };

        let registered = (|| -> Result<(), String> {
            let store = self.0.store.lock().unwrap();
            let mut d = store
                .get_dispatch(&dispatch.id)?
                .ok_or("未找到对应 Worker")?;
            d.worker_run_id = Some(summary.id.clone());
            if !summary.conversation_id.is_empty() {
                d.worker_session_id = Some(summary.conversation_id.clone());
            }
            // A worker can report or ask a question before its CLI startup returns.
            if d.status == dispatch.status {
                d.status = "running".into();
                d.error = None;
                d.ended_at = None;
            }
            d.updated_at = now_unix();
            store.upsert_dispatch(&d)?;
            store.bump_run_revision(&d.run_id)
        })();
        if let Err(err) = registered {
            if let Ok(run) = self.0.service.run(&summary.id) {
                run.stop();
            }
            self.0.tokens.lock().unwrap().remove(&worker_token);
            self.fail_dispatch(&dispatch.id, &err);
            return Err(err);
        }
        self.0.changed.notify_all();

        let host = self.clone();
        let run_id = summary.id;
        let _ = std::thread::Builder::new()
            .name(format!("naro-worker-{}", &dispatch.id[..dispatch.id.len().min(10)]))
            .spawn(move || host.monitor_worker(dispatch.id, run_id, worker_token));
        Ok(())
    }

    fn monitor_worker(&self, dispatch_id: String, worker_run_id: String, worker_token: String) {
        let monitor_key = format!("{dispatch_id}:{worker_run_id}");
        if !self.0.active_monitors.lock().unwrap().insert(monitor_key.clone()) {
            return;
        }

        let run = match self.0.service.run(&worker_run_id) {
            Ok(r) => r,
            Err(err) => {
                self.0.tokens.lock().unwrap().remove(&worker_token);
                self.0.active_monitors.lock().unwrap().remove(&monitor_key);
                self.fail_dispatch(&dispatch_id, &err);
                return;
            }
        };

        let mut revision = run.subscribe();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .ok();

        // Track the previous iteration's activity signals so `last_activity_at` is
        // only bumped when the worker actually produced new progress — never on an
        // idle 1-second poll (otherwise the Watchdog could never detect silence).
        let mut prev_reply = String::new();
        let mut prev_draft = String::new();
        let mut prev_steps_len = 0usize;

        loop {
            let snap = run.snapshot();
            {
                let store = self.0.store.lock().unwrap();
                if let Ok(Some(mut d)) = store.get_dispatch(&dispatch_id) {
                    if d.worker_run_id.as_deref() != Some(worker_run_id.as_str()) {
                        break;
                    }
                    if let Some(rm) = snap.reported_model.clone() {
                        d.reported_model = Some(rm);
                    }
                    let combined_reply = snap
                        .replies()
                        .iter()
                        .map(|r| r.text.as_ref())
                        .collect::<Vec<_>>()
                        .join("\n\n");
                    if !combined_reply.is_empty() {
                        d.output = truncate_chars(&combined_reply, MAX_OUTPUT_CHARS);
                    }

                    // Compute the target live status without mutating `d` yet, so we can
                    // detect a status transition as real progress below.
                    let mut new_status: Option<String> = None;
                    if snap.status == Status::Running
                        && !matches!(
                            d.status.as_str(),
                            "completed" | "failed" | "stopped" | "circuit_broken" | "waiting_answer"
                        )
                    {
                        new_status = Some(
                            if snap.approval.is_some() {
                                "waiting_approval"
                            } else if snap.question.is_some() {
                                "waiting_user"
                            } else {
                                "running"
                            }
                            .into(),
                        );
                    }

                    let output_changed = !combined_reply.is_empty() && combined_reply != prev_reply;
                    let draft_changed = snap.draft != prev_draft;
                    let steps_changed = snap.work.steps.len() != prev_steps_len;
                    let approval_changed = !serde_same(&snap.approval, &d.approval);
                    let question_changed = !serde_same(&snap.question, &d.question);
                    let status_changed =
                        new_status.as_ref().is_some_and(|s| s.as_str() != d.status.as_str());
                    if output_changed
                        || draft_changed
                        || steps_changed
                        || approval_changed
                        || question_changed
                        || status_changed
                    {
                        d.last_activity_at = Some(now_unix());
                    }

                    d.approval = snap.approval.clone();
                    d.question = snap.question.clone();
                    if let Some(status) = new_status {
                        d.status = status;
                    }
                    if snap.status == Status::Running && d.is_live() {
                        d.updated_at = d.updated_at.max(now_unix());
                    }
                    let _ = store.upsert_dispatch(&d);
                    if snap.status == Status::Running {
                        let _ = store.bump_run_revision(&d.run_id);
                    }

                    prev_reply = combined_reply;
                    prev_draft = snap.draft.clone();
                    prev_steps_len = snap.work.steps.len();
                }
            }
            if snap.status != Status::Running {
                // Service publishes terminal status after attempting to commit the turn.
                // Publish the final dispatch revision here, even after an explicit report.
                self.handle_worker_turn_exit(&dispatch_id, &snap);
                break;
            }
            self.0.changed.notify_all();

            if let Some(ref rt) = rt {
                let _ = rt.block_on(async {
                    tokio::time::timeout(Duration::from_secs(1), revision.changed()).await
                });
            } else {
                std::thread::sleep(Duration::from_millis(500));
            }
        }

        self.0.tokens.lock().unwrap().remove(&worker_token);
        self.0.active_monitors.lock().unwrap().remove(&monitor_key);
        self.0.changed.notify_all();
    }

    fn handle_worker_turn_exit(&self, dispatch_id: &str, snap: &crate::service::Snapshot) {
        let run_id = 'settle: {
            let store = self.0.store.lock().unwrap();
            let Ok(Some(mut d)) = store.get_dispatch(dispatch_id) else {
                return;
            };
            if d.worker_run_id.as_deref() != Some(snap.run.id.as_str()) {
                return;
            }
            let run_id = d.run_id.clone();
            d.approval = None;
            d.question = None;
            // A worker can report and exit in the same second. Make the
            // history-ready update distinct from the earlier report.
            d.updated_at = now_unix().max(d.updated_at.saturating_add(1));

            // Already settled explicitly via naro_worker_done, or waiting for coordinator's naro_reply.
            if matches!(
                d.status.as_str(),
                "completed" | "failed" | "stopped" | "circuit_broken" | "waiting_answer"
            ) {
                let _ = store.upsert_dispatch(&d);
                let _ = store.bump_run_revision(&d.run_id);
                break 'settle run_id;
            }

            let ts = now_unix();
            match snap.status {
                Status::Complete => {
                    // Resilient auto-settlement: if the worker finished cleanly and replied but forgot
                    // to invoke `naro_worker_done`, settle with its captured output so the coordinator
                    // always wakes up with the result.
                    let reply = snap
                        .replies()
                        .iter()
                        .map(|r| r.text.as_ref())
                        .collect::<Vec<_>>()
                        .join("\n\n");
                    let summary = if reply.trim().is_empty() {
                        "Worker ended turn without output.".into()
                    } else {
                        truncate_chars(reply.trim(), 4000)
                    };

                    // Host-side fallback: when the member never called `naro_worker_done`,
                    // harvest the actually-modified files from its captured work so the
                    // coordinator still receives a complete, reviewable delivery.
                    if d.files_modified.is_empty() {
                        let mut files: Vec<String> = snap
                            .work
                            .changes
                            .iter()
                            .map(|c| c.path.clone())
                            .collect();
                        files.sort();
                        files.dedup();
                        d.files_modified = files;
                    }

                    let mut body = summary.clone();
                    if !d.files_modified.is_empty() {
                        body.push_str(&format!(
                            "\n\nFiles modified: {}",
                            d.files_modified.join(", ")
                        ));
                    }
                    // Independent-worktree members: attach a compact diff summary (branch +
                    // changed file list) so the review is self-contained even without a report.
                    if let (Some(wt), Some(base)) = (&d.worktree_path, &d.base_commit) {
                        if let Ok(diff) = git::worktree_diff(std::path::Path::new(wt), base) {
                            if let Some(branch) = d.worktree_branch.as_deref() {
                                body.push_str(&format!("\nWorktree branch: `{branch}`"));
                            }
                            if !diff.files.is_empty() {
                                body.push_str(&format!("\nWorktree changed files: {}", diff.files.join(", ")));
                            }
                        } else if let Some(branch) = d.worktree_branch.as_deref() {
                            body.push_str(&format!("\nWorktree branch: `{branch}`"));
                        }
                    }

                    d.status = "completed".into();
                    d.outcome = Some("succeeded".into());
                    d.summary = summary.clone();
                    d.ended_at = Some(ts);
                    let _ = store.upsert_dispatch(&d);
                    if let Ok(Some(mut t)) = store.get_task(&d.task_id) {
                        t.status = "completed".into();
                        t.result_summary = Some(summary.clone());
                        t.completed_at = Some(ts);
                        let _ = store.upsert_task(&t);
                    }
                    let _ = store.unlock_ready_tasks(&d.run_id);
                    let _ = store.insert_message(&MailMessage {
                        id: new_id("msg"),
                        run_id: d.run_id.clone(),
                        from_actor: format!("dispatch:{}", d.id),
                        to_actor: "coordinator".into(),
                        msg_type: "worker_done".into(),
                        subject: format!("Completed: {}", d.title),
                        body,
                        thread_id: None,
                        delivered_at: None,
                        read_at: None,
                        created_at: ts,
                    });
                    let _ = store.bump_run_revision(&d.run_id);
                }
                Status::Stopped => {
                    d.status = "stopped".into();
                    d.outcome = Some("stopped".into());
                    d.ended_at = Some(ts);
                    let _ = store.upsert_dispatch(&d);
                    let _ = store.bump_run_revision(&d.run_id);
                }
                Status::Failed | Status::Running => {
                    let err = snap
                        .error
                        .clone()
                        .unwrap_or_else(|| "Worker 异常退出，未提交报告".into());
                    d.failure_count += 1;
                    let tripped = d.failure_count >= MAX_CIRCUIT_FAILURES;
                    d.status = if tripped { "circuit_broken" } else { "failed" }.into();
                    d.outcome = Some("failed".into());
                    d.error = Some(err.clone());
                    d.ended_at = Some(ts);
                    let _ = store.upsert_dispatch(&d);
                    if let Ok(Some(mut t)) = store.get_task(&d.task_id) {
                        t.status = if tripped { "failed" } else { "ready" }.into();
                        t.result_summary = Some(err.clone());
                        let _ = store.upsert_task(&t);
                    }
                    let _ = store.insert_message(&MailMessage {
                        id: new_id("msg"),
                        run_id: d.run_id.clone(),
                        from_actor: format!("dispatch:{}", d.id),
                        to_actor: "coordinator".into(),
                        msg_type: "escalation".into(),
                        subject: format!("Worker exited with error: {}", d.title),
                        body: format!("Error: {err}\nDispatch ID: {}\nStatus: {}", d.id, d.status),
                        thread_id: None,
                        delivered_at: None,
                        read_at: None,
                        created_at: ts,
                    });
                    let _ = store.bump_run_revision(&d.run_id);
                }
            }
            run_id
        };
        // A terminal dispatch with no live coordinator/work can be the last
        // piece of work in the run: close the run out here as well.
        self.maybe_complete_run(&run_id);
    }

    fn fail_dispatch(&self, dispatch_id: &str, err: &str) {
        let store = self.0.store.lock().unwrap();
        if let Ok(Some(mut d)) = store.get_dispatch(dispatch_id) {
            let ts = now_unix();
            d.status = "failed".into();
            d.outcome = Some("failed".into());
            d.error = Some(err.to_owned());
            d.ended_at = Some(ts);
            d.updated_at = ts;
            let _ = store.upsert_dispatch(&d);
            let _ = store.bump_run_revision(&d.run_id);
        }
        drop(store);
        self.0.changed.notify_all();
    }

    fn tool_worker_progress(
        &self,
        run_id: &str,
        dispatch_id: &str,
        args: Value,
    ) -> Result<Value, String> {
        let note = required_str(&args, "note", 300)?;
        let ts = now_unix();
        {
            let store = self.0.store.lock().unwrap();
            let mut d = store
                .get_dispatch(dispatch_id)?
                .ok_or("未找到当前 Worker")?;
            d.progress_note = Some(note.clone());
            d.progress_updated_at = Some(ts);
            d.last_activity_at = Some(ts);
            d.updated_at = ts;
            store.upsert_dispatch(&d)?;
            store.bump_run_revision(run_id)?;
        }
        self.0.changed.notify_all();
        Ok(json!({"ok": true, "progress_note": note}))
    }

    fn tool_worker_ask(
        &self,
        run_id: &str,
        dispatch_id: &str,
        args: Value,
    ) -> Result<Value, String> {
        let question = required_str(&args, "question", 8_000)?;
        let ts = now_unix();
        let msg_id = new_id("msg");
        {
            let store = self.0.store.lock().unwrap();
            let mut d = store
                .get_dispatch(dispatch_id)?
                .ok_or("未找到当前 Worker")?;
            d.status = "waiting_answer".into();
            d.progress_note = Some(format!("等待协调者回复：{}", short_title(&question)));
            d.progress_updated_at = Some(ts);
            d.updated_at = ts;
            store.upsert_dispatch(&d)?;
            store.insert_message(&MailMessage {
                id: msg_id.clone(),
                run_id: run_id.to_owned(),
                from_actor: format!("dispatch:{dispatch_id}"),
                to_actor: "coordinator".into(),
                msg_type: "question".into(),
                subject: format!("Question from {}", d.title),
                body: question.clone(),
                thread_id: Some(msg_id.clone()),
                delivered_at: None,
                read_at: None,
                created_at: ts,
            })?;
            store.upsert_question(&PendingQuestion {
                message_id: msg_id.clone(),
                run_id: run_id.to_owned(),
                dispatch_id: dispatch_id.to_owned(),
                question,
                status: "pending".into(),
                answer_body: None,
                created_at: ts,
                answered_at: None,
            })?;
            store.bump_run_revision(run_id)?;
        }
        self.0.changed.notify_all();
        Ok(json!({
            "message_id": msg_id,
            "status": "waiting_answer",
            "next": "Question sent to coordinator. End your turn now; Naro will wake you automatically with the answer."
        }))
    }

    fn tool_worker_escalate(
        &self,
        run_id: &str,
        dispatch_id: &str,
        args: Value,
    ) -> Result<Value, String> {
        let reason = required_str(&args, "reason", 400)?;
        let details = optional_str(&args, "details", 12_000).unwrap_or_default();
        let ts = now_unix();
        let msg_id = new_id("msg");
        {
            let store = self.0.store.lock().unwrap();
            let mut d = store
                .get_dispatch(dispatch_id)?
                .ok_or("未找到当前 Worker")?;
            d.status = "waiting_answer".into();
            d.progress_note = Some(format!("阻塞：{reason}"));
            d.progress_updated_at = Some(ts);
            d.updated_at = ts;
            store.upsert_dispatch(&d)?;
            store.insert_message(&MailMessage {
                id: msg_id.clone(),
                run_id: run_id.to_owned(),
                from_actor: format!("dispatch:{dispatch_id}"),
                to_actor: "coordinator".into(),
                msg_type: "escalation".into(),
                subject: format!("Blocked ({}): {reason}", d.title),
                body: if details.is_empty() { reason } else { details },
                thread_id: Some(msg_id.clone()),
                delivered_at: None,
                read_at: None,
                created_at: ts,
            })?;
            store.bump_run_revision(run_id)?;
        }
        self.0.changed.notify_all();
        Ok(json!({
            "message_id": msg_id,
            "next": "Escalation sent to coordinator. End your turn and wait for instructions."
        }))
    }

    fn tool_worker_done(
        &self,
        run_id: &str,
        dispatch_id: &str,
        args: Value,
    ) -> Result<Value, String> {
        let outcome = match args["outcome"].as_str().map(str::trim) {
            Some("failed") => "failed",
            _ => "succeeded",
        };
        let summary = required_str(&args, "summary", 16_000)?;
        let files_modified: Vec<String> = args["files_modified"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()))
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();

        let ts = now_unix();
        let unlocked = {
            let store = self.0.store.lock().unwrap();
            let mut d = store
                .get_dispatch(dispatch_id)?
                .ok_or("未找到当前 Worker")?;
            d.status = if outcome == "failed" {
                "failed"
            } else {
                "completed"
            }
            .into();
            d.outcome = Some(outcome.into());
            d.summary = summary.clone();
            if !files_modified.is_empty() {
                d.files_modified = files_modified.clone();
            }
            d.progress_note = None;
            d.approval = None;
            d.question = None;
            d.ended_at = Some(ts);
            d.updated_at = ts;
            store.upsert_dispatch(&d)?;

            if let Some(mut task) = store.get_task(&d.task_id)? {
                task.status = if outcome == "failed" {
                    "failed"
                } else {
                    "completed"
                }
                .into();
                task.result_summary = Some(summary.clone());
                task.completed_at = Some(ts);
                store.upsert_task(&task)?;
            }

            let unlocked = if outcome == "succeeded" {
                store.unlock_ready_tasks(run_id)?
            } else {
                vec![]
            };

            let mut body = summary.clone();
            if !files_modified.is_empty() {
                body.push_str(&format!("\n\nFiles modified: {}", files_modified.join(", ")));
            }
            if let Some(ref branch) = d.worktree_branch {
                body.push_str(&format!("\nWorktree branch: `{branch}`"));
            }

            store.insert_message(&MailMessage {
                id: new_id("msg"),
                run_id: run_id.to_owned(),
                from_actor: format!("dispatch:{dispatch_id}"),
                to_actor: "coordinator".into(),
                msg_type: "worker_done".into(),
                subject: format!(
                    "{}: {}",
                    if outcome == "failed" {
                        "Failed"
                    } else {
                        "Completed"
                    },
                    d.title
                ),
                body,
                thread_id: None,
                delivered_at: None,
                read_at: None,
                created_at: ts,
            })?;
            store.bump_run_revision(run_id)?;
            unlocked
        };
        self.maybe_complete_run(run_id);
        Ok(json!({
            "settled": true,
            "outcome": outcome,
            "unblocked_tasks": unlocked.len(),
            "next": "Report accepted. End your turn now and return to idle."
        }))
    }

    fn tool_reply(&self, _ctx: CoordinatorContext, args: Value) -> Result<Value, String> {
        let message_id = required_str(&args, "message_id", 128)?;
        let body = required_str(&args, "body", 32_000)?;
        let ts = now_unix();
        let dispatch_id = {
            let store = self.0.store.lock().unwrap();
            let mut q = store
                .get_question(&message_id)?
                .ok_or("未找到该提问记录")?;
            q.status = "answered".into();
            q.answer_body = Some(body.clone());
            q.answered_at = Some(ts);
            store.upsert_question(&q)?;
            store.insert_message(&MailMessage {
                id: new_id("msg"),
                run_id: q.run_id.clone(),
                from_actor: "coordinator".into(),
                to_actor: format!("dispatch:{}", q.dispatch_id),
                msg_type: "answer".into(),
                subject: "Coordinator answer".into(),
                body: body.clone(),
                thread_id: Some(message_id.clone()),
                delivered_at: Some(ts),
                read_at: Some(ts),
                created_at: ts,
            })?;
            store.bump_run_revision(&q.run_id)?;
            q.dispatch_id
        };

        let wake_text = format!("[Coordinator Answer to your question]\n{body}\n\nContinue your task and report via `naro_worker_done` when finished.");
        self.deliver_to_worker(&dispatch_id, wake_text, false)?;
        Ok(json!({
            "ok": true,
            "dispatch_id": dispatch_id,
            "message_id": message_id,
            "next": "Answer delivered to worker. End your turn to wait for its completion."
        }))
    }

    fn tool_worker_send(&self, _ctx: CoordinatorContext, args: Value) -> Result<Value, String> {
        let dispatch_id = required_str(&args, "dispatch_id", 128)?;
        let message = required_str(&args, "message", 64_000)?;
        let interrupt = args["interrupt"].as_bool().unwrap_or(false);
        let ts = now_unix();
        {
            let store = self.0.store.lock().unwrap();
            let d = store
                .get_dispatch(&dispatch_id)?
                .ok_or("未找到对应 Worker")?;
            store.insert_message(&MailMessage {
                id: new_id("msg"),
                run_id: d.run_id.clone(),
                from_actor: "coordinator".into(),
                to_actor: format!("dispatch:{dispatch_id}"),
                msg_type: "instruction".into(),
                subject: "Coordinator follow-up".into(),
                body: message.clone(),
                thread_id: None,
                delivered_at: Some(ts),
                read_at: Some(ts),
                created_at: ts,
            })?;
            store.bump_run_revision(&d.run_id)?;
        }
        let delivery = self.deliver_to_worker(
            &dispatch_id,
            format!("[Coordinator Message]\n{message}\n\nWhen finished, report via `naro_worker_done`."),
            interrupt,
        )?;
        Ok(json!({
            "ok": true,
            "dispatch_id": dispatch_id,
            "delivery": delivery,
            "next": "Message delivered. End your turn to wait for the worker's response."
        }))
    }

    fn deliver_to_worker(
        &self,
        dispatch_id: &str,
        prompt: String,
        interrupt: bool,
    ) -> Result<&'static str, String> {
        let dispatch = self
            .0
            .store
            .lock()
            .unwrap()
            .get_dispatch(dispatch_id)?
            .ok_or("未找到对应 Worker")?;

        if let Some(ref run_id) = dispatch.worker_run_id
            && let Ok(active) = self.0.service.run(run_id)
            && active.snapshot().status == Status::Running
        {
            let mode = if interrupt && dispatch.provider.supports_steering() {
                SendMode::Steer
            } else {
                SendMode::Queue
            };
            let res = active.follow_up_internal(FollowUpRequest {
                mode,
                provider: Some(dispatch.provider),
                prompt: prompt.clone(),
                options: None,
                routing_enabled: None,
                routing_mode: None,
                routing_group_id: None,
                client_message_id: None,
                images: vec![],
                conversation_reference_ids: Vec::new(),
            });
            if res.is_ok() {
                return Ok(if mode == SendMode::Steer {
                    "steered"
                } else {
                    "queued"
                });
            }
        }

        // Worker is idle/waiting_answer/finished/closed: resume its same session cleanly!
        let has_session = dispatch.worker_session_id.is_some();
        self.launch_worker_turn(dispatch.id, prompt, has_session)?;
        Ok(if has_session { "reopened" } else { "restarted" })
    }

    fn tool_worker_list(&self, ctx: CoordinatorContext) -> Result<Value, String> {
        let Some(run_id) = ctx.run_id else {
            return Ok(json!({"workers": []}));
        };
        let dispatches = self.0.store.lock().unwrap().list_dispatches(&run_id)?;
        let rows: Vec<Value> = dispatches
            .into_iter()
            .map(|d| {
                json!({
                    "dispatch_id": d.id,
                    "task_id": d.task_id,
                    "title": d.title,
                    "agent": provider_label_key(d.provider),
                    "model": d.reported_model.or(d.model),
                    "status": d.status,
                    "outcome": d.outcome,
                    "progress_note": d.progress_note,
                    "worktree_branch": d.worktree_branch,
                    "files_modified": d.files_modified,
                    "summary": d.summary,
                    "error": d.error,
                })
            })
            .collect();
        Ok(json!({"run_id": run_id, "workers": rows}))
    }

    fn tool_worker_read(&self, _ctx: CoordinatorContext, args: Value) -> Result<Value, String> {
        let dispatch_id = required_str(&args, "dispatch_id", 128)?;
        let d = self
            .0
            .store
            .lock()
            .unwrap()
            .get_dispatch(&dispatch_id)?
            .ok_or("未找到对应 Worker")?;
        let diff = if let (Some(wt), Some(base)) = (&d.worktree_path, &d.base_commit) {
            git::worktree_diff(std::path::Path::new(wt), base).ok()
        } else {
            None
        };
        Ok(json!({
            "dispatch_id": d.id,
            "task_id": d.task_id,
            "title": d.title,
            "status": d.status,
            "outcome": d.outcome,
            "progress_note": d.progress_note,
            "summary": d.summary,
            "output": truncate_chars(&d.output, 12_000),
            "files_modified": d.files_modified,
            "worktree_branch": d.worktree_branch,
            "worktree_diff": diff,
            "error": d.error,
        }))
    }

    fn tool_worker_stop(&self, args: Value) -> Result<Value, String> {
        let dispatch_id = required_str(&args, "dispatch_id", 128)?;
        self.stop_worker(&dispatch_id)?;
        Ok(json!({"ok": true, "dispatch_id": dispatch_id, "status": "stopped"}))
    }

    pub fn stop_worker(&self, dispatch_id: &str) -> Result<(), String> {
        let worker_run_id = {
            let store = self.0.store.lock().unwrap();
            let mut d = store
                .get_dispatch(dispatch_id)?
                .ok_or("未找到对应 Worker")?;
            let run_id = d.worker_run_id.clone();
            let ts = now_unix();
            d.status = "stopped".into();
            d.outcome = Some("stopped".into());
            d.approval = None;
            d.question = None;
            d.ended_at = Some(ts);
            d.updated_at = ts;
            store.upsert_dispatch(&d)?;
            store.bump_run_revision(&d.run_id)?;
            run_id
        };
        if let Some(rid) = worker_run_id
            && let Ok(run) = self.0.service.run(&rid)
        {
            run.stop();
        }
        self.0.changed.notify_all();
        Ok(())
    }

    pub fn stop_run(&self, run_id: &str) -> Result<(), String> {
        let live_ids: Vec<String> = {
            let store = self.0.store.lock().unwrap();
            store
                .list_dispatches(run_id)?
                .into_iter()
                .filter(|d| d.is_live())
                .map(|d| d.id)
                .collect()
        };
        for id in live_ids {
            let _ = self.stop_worker(&id);
        }
        let store = self.0.store.lock().unwrap();
        if let Some(mut run) = store.get_run(run_id)? {
            run.status = "stopped".into();
            run.updated_at = now_unix();
            run.revision += 1;
            store.upsert_run(&run)?;
        }
        drop(store);
        self.0.changed.notify_all();
        Ok(())
    }

    /// Locate the target dispatch for a member-level operation.
    fn resolve_member_dispatch(
        &self,
        ctx: &CoordinatorContext,
        member_id: Option<String>,
        dispatch_id: Option<String>,
    ) -> Result<WorkerDispatch, String> {
        let run_id = ctx.run_id.clone().ok_or("当前协调者尚未建立运行")?;
        let store = self.0.store.lock().unwrap();
        let dispatch = if let Some(did) = dispatch_id {
            store.get_dispatch(&did)?.ok_or("未找到对应 Worker")?
        } else if let Some(mid) = member_id {
            store
                .find_dispatch_by_member(&run_id, &mid)?
                .ok_or_else(|| format!("成员 `{mid}` 尚无派发记录"))?
        } else {
            return Err("请提供 member_id 或 dispatch_id".into());
        };
        if dispatch.run_id != run_id {
            return Err("该 dispatch 不属于当前运行".into());
        }
        Ok(dispatch)
    }

    fn tool_team_propose_plan(
        &self,
        coord_token: &str,
        ctx: CoordinatorContext,
        args: Value,
    ) -> Result<Value, String> {
        let summary = required_str(&args, "summary", 8_000)?;
        let raw_items = args["items"]
            .as_array()
            .filter(|items| !items.is_empty())
            .ok_or("缺少 `items` 数组（至少一项）")?;
        let run = self.ensure_run(coord_token, &ctx, None)?;
        let team_id = run.team_id.clone().ok_or("当前运行未绑定团队")?;
        let team = self
            .0
            .store
            .lock()
            .unwrap()
            .get_team(&team_id)?
            .ok_or_else(|| format!("团队 `{team_id}` 不存在"))?;

        // Parse + per-item validation (member exists, non-manager, unique task_key).
        let mut seen_keys: HashSet<String> = HashSet::new();
        let mut items: Vec<DispatchPlanItem> = Vec::with_capacity(raw_items.len());
        for it in raw_items {
            let task_key = required_str(it, "task_key", 64)?;
            if !seen_keys.insert(task_key.clone()) {
                return Err(format!("方案内 `task_key` 重复：`{task_key}`"));
            }
            let member_id = required_str(it, "member_id", 64)?;
            let member = team
                .members
                .iter()
                .find(|m| m.id == member_id)
                .ok_or_else(|| format!("成员 `{member_id}` 不在团队名册中"))?;
            if member.is_manager {
                return Err(format!("`{member_id}` 是 Master，不能作为 Worker 指派"));
            }
            items.push(DispatchPlanItem {
                task_key,
                member_id,
                title: required_str(it, "title", 120)?,
                spec: required_str(it, "spec", 32_000)?,
                deps: it["deps"]
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()))
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default(),
                workspace_policy: parse_workspace_policy_arg(it["workspace_policy"].as_str())
                    .unwrap_or(team.default_workspace_policy),
            });
        }
        validate_plan_dag(&items)?;

        let ts = now_unix();
        let plan = DispatchPlan {
            id: new_id("plan"),
            run_id: run.id.clone(),
            team_id,
            summary,
            items,
            status: "pending".into(),
            feedback: None,
            created_at: ts,
            updated_at: ts,
        };
        {
            let store = self.0.store.lock().unwrap();
            store.supersede_pending_plans(&run.id)?;
            store.upsert_plan(&plan)?;
            store.bump_run_revision(&run.id)?;
        }
        self.0.changed.notify_all();
        Ok(json!({
            "plan_id": plan.id,
            "run_id": run.id,
            "status": "pending",
            "item_count": plan.items.len(),
            "next": "方案已提交。请立刻结束本轮回复，向用户简述《方案与分工单》并等待用户在界面审批。审批通过前请勿调用 naro_worker_start。"
        }))
    }

    fn tool_member_reject(&self, ctx: CoordinatorContext, args: Value) -> Result<Value, String> {
        let feedback = required_str(&args, "feedback", 8_000)?;
        let member_id = optional_str(&args, "member_id", 64);
        let dispatch_id = optional_str(&args, "dispatch_id", 128);
        let dispatch = self.resolve_member_dispatch(&ctx, member_id, dispatch_id)?;
        self.reject_member_dispatch(&dispatch.id, &feedback)
    }

    /// Shared rework core: increment `rework_count`, reset the task node back to
    /// `dispatched`, record the feedback mail, re-wake the member's same sub-session,
    /// and roll the dispatch back to its original status if the wake fails.
    fn reject_member_dispatch(&self, dispatch_id: &str, feedback: &str) -> Result<Value, String> {
        let ts = now_unix();
        let (original_status, original_outcome, original_ended_at, member_id) = {
            let store = self.0.store.lock().unwrap();
            let d = store
                .get_dispatch(dispatch_id)?
                .ok_or("未找到对应 Worker")?;
            (
                d.status.clone(),
                d.outcome.clone(),
                d.ended_at,
                d.member_id.clone(),
            )
        };
        let rework_count = {
            let store = self.0.store.lock().unwrap();
            let mut d = store
                .get_dispatch(dispatch_id)?
                .ok_or("未找到对应 Worker")?;
            d.rework_count += 1;
            d.status = "running".into();
            d.last_activity_at = Some(ts);
            d.updated_at = ts;
            // Reset the corresponding task node back to `dispatched` so it can be
            // re-reported cleanly after rework.
            if let Some(mut t) = store.get_task(&d.task_id)? {
                t.status = "dispatched".into();
                t.result_summary = None;
                t.completed_at = None;
                store.upsert_task(&t)?;
            }
            store.upsert_dispatch(&d)?;
            store.insert_message(&MailMessage {
                id: new_id("msg"),
                run_id: d.run_id.clone(),
                from_actor: "coordinator".into(),
                to_actor: format!("dispatch:{}", d.id),
                msg_type: "instruction".into(),
                subject: format!("返工要求（第 {} 次）：{}", d.rework_count, d.title),
                body: feedback.to_owned(),
                thread_id: None,
                delivered_at: Some(ts),
                read_at: Some(ts),
                created_at: ts,
            })?;
            store.bump_run_revision(&d.run_id)?;
            d.rework_count
        };
        self.0.changed.notify_all();

        // Re-wake the member's same sub-session (full context preserved). A failed wake
        // must NOT leave a fake "running" zombie: roll back to the original status.
        let wake_prompt =
            format!("[Master 返工要求]\n{feedback}\n\n请按上述要求修改，完成后重新调用 naro_worker_done 汇报。");
        if let Err(err) = self.deliver_to_worker(dispatch_id, wake_prompt, false) {
            let store = self.0.store.lock().unwrap();
            if let Some(mut d) = store.get_dispatch(dispatch_id)? {
                d.status = original_status.clone();
                d.outcome = original_outcome.clone();
                d.ended_at = original_ended_at;
                d.error = Some(format!("返工唤醒失败：{err}"));
                d.updated_at = now_unix();
                store.upsert_dispatch(&d)?;
                store.bump_run_revision(&d.run_id)?;
            }
            drop(store);
            self.0.changed.notify_all();
            return Err(format!("返工指令无法唤醒成员：{err}"));
        }
        Ok(json!({
            "ok": true,
            "dispatch_id": dispatch_id,
            "member_id": member_id,
            "rework_count": rework_count,
            "status": "running",
            "next": "返工指令已记录并唤醒该成员子会话。"
        }))
    }

    /// Read the member's real conversation history, falling back to the live run
    /// snapshot and finally the captured dispatch output.
    fn member_conversation_excerpt(&self, d: &WorkerDispatch, max_chars: usize) -> String {
        // 1. Real Naro conversation history (`worker_session_id` holds the member's
        //    Naro conversation id, set at launch).
        if let Some(conv_id) = d.worker_session_id.as_deref()
            && let Ok(transcript) = self.0.service.transcript(conv_id, false)
        {
            let text = transcript
                .messages
                .iter()
                .map(|m| {
                    let role = match m.role {
                        Role::User => "用户",
                        Role::Assistant => "助手",
                    };
                    format!("[{role}] {}", m.text)
                })
                .collect::<Vec<_>>()
                .join("\n\n");
            return truncate_chars(&text, max_chars);
        }
        // 2. Active worker run snapshot replies.
        if let Some(rid) = d.worker_run_id.as_deref()
            && let Ok(run) = self.0.service.run(rid)
        {
            let snap = run.snapshot();
            let text = snap
                .replies()
                .into_iter()
                .map(|rp| rp.text.into_owned())
                .collect::<Vec<_>>()
                .join("\n\n");
            return truncate_chars(&text, max_chars);
        }
        // 3. Captured dispatch output.
        truncate_chars(&d.output, max_chars)
    }

    fn tool_member_inspect(&self, ctx: CoordinatorContext, args: Value) -> Result<Value, String> {
        let max_chars = args["max_chars"]
            .as_u64()
            .unwrap_or(12_000)
            .clamp(500, 48_000) as usize;
        let member_id = optional_str(&args, "member_id", 64);
        let dispatch_id = optional_str(&args, "dispatch_id", 128);
        let d = self.resolve_member_dispatch(&ctx, member_id, dispatch_id)?;
        let diff = if let (Some(wt), Some(base)) = (&d.worktree_path, &d.base_commit) {
            git::worktree_diff(std::path::Path::new(wt), base).ok()
        } else {
            None
        };
        let conversation_excerpt = self.member_conversation_excerpt(&d, max_chars);
        Ok(json!({
            "dispatch_id": d.id,
            "member_id": d.member_id,
            "member_name": d.member_name,
            "status": d.status,
            "outcome": d.outcome,
            "progress_note": d.progress_note,
            "rework_count": d.rework_count,
            "last_activity_at": d.last_activity_at,
            "summary": d.summary,
            "output": truncate_chars(&d.output, max_chars),
            "files_modified": d.files_modified,
            "worktree_branch": d.worktree_branch,
            "worktree_diff": diff,
            "conversation_excerpt": conversation_excerpt,
            "error": d.error,
        }))
    }

    /// UI action: approve a pending plan, materialize its DAG, and auto-dispatch the ready first wave.
    fn approve_plan(&self, action: &UiAction) -> Result<Value, String> {
        let run_id = action.run_id.as_deref().ok_or("缺少 run_id")?;
        let overrides = action.extra.as_ref().and_then(|extra| extra.get("overrides"));
        let (mut plan, team) = {
            let store = self.0.store.lock().unwrap();
            let plan = if let Some(pid) = action.plan_id.as_deref() {
                store.get_plan(pid)?.ok_or("未找到方案")?
            } else {
                store
                    .latest_pending_plan_for_run(run_id)?
                    .ok_or("当前没有待审批方案")?
            };
            if plan.run_id != run_id {
                return Err("该方案不属于指定 run".into());
            }
            if plan.status != "pending" {
                return Err(format!(
                    "方案 `{}` 当前状态为 `{}`，仅 pending 方案可审批",
                    plan.id, plan.status
                ));
            }
            let team = store
                .get_team(&plan.team_id)?
                .ok_or("方案关联的团队不存在")?;
            (plan, team)
        };

        apply_plan_overrides(&mut plan, overrides, &team)?;

        let ts = now_unix();
        let wave_id = new_id("wave");
        // Two passes so deps resolve regardless of item ordering: assign real task ids first.
        let mut key_to_task: HashMap<String, String> = HashMap::new();
        for item in &plan.items {
            key_to_task.insert(item.task_key.clone(), new_id("task"));
        }
        let mut tasks: Vec<TaskNode> = Vec::new();
        for item in &plan.items {
            let deps = item
                .deps
                .iter()
                .map(|dep| key_to_task.get(dep).cloned().unwrap_or_default())
                .collect();
            let task = TaskNode {
                id: key_to_task.get(&item.task_key).cloned().unwrap_or_default(),
                run_id: run_id.to_owned(),
                parent_task_id: None,
                title: item.title.clone(),
                spec: item.spec.clone(),
                deps,
                status: if item.deps.is_empty() {
                    "ready"
                } else {
                    "pending"
                }
                .into(),
                result_summary: None,
                created_at: ts,
                completed_at: None,
                member_id: Some(item.member_id.clone()),
                workspace_policy: Some(item.workspace_policy),
            };
            tasks.push(task);
        }

        // Persist tasks + approved plan under one lock.
        {
            let store = self.0.store.lock().unwrap();
            plan.status = "approved".into();
            plan.feedback = None;
            plan.updated_at = ts;
            store.upsert_plan(&plan)?;
            for task in &tasks {
                store.upsert_task(task)?;
            }
            store.bump_run_revision(run_id)?;
        }
        self.0.changed.notify_all();

        // Auto-dispatch the ready first wave (no upstream deps). At most ONE ready task
        // per member per wave: the rest stay `ready` so a role is never double-opened.
        let run = self.0.store.lock().unwrap().get_run(run_id)?.ok_or("未找到 Run")?;
        let ready: Vec<TaskNode> = tasks
            .into_iter()
            .filter(|t| t.status == "ready")
            .collect();
        let mut launched = Vec::new();
        let mut seen_members: HashSet<String> = HashSet::new();
        for task in &ready {
            let mid = task.member_id.clone().unwrap_or_default();
            if mid.is_empty() || !seen_members.insert(mid) {
                continue;
            }
            match self.dispatch_plan_task(&run, &team, task, &wave_id) {
                Ok(receipt) => launched.push(receipt),
                Err(e) => launched.push(json!({"task_id": task.id, "error": e})),
            }
        }
        Ok(json!({
            "ok": true,
            "run_id": run_id,
            "plan_id": plan.id,
            "status": "approved",
            "tasks_created": key_to_task.len(),
            "first_wave_launched": launched,
        }))
    }

    /// Create + launch a WorkerDispatch for one plan task using the member's role config.
    /// Reuses the member's existing idle sub-session (`worker_session_id`) when present.
    fn dispatch_plan_task(
        &self,
        run: &OrchestrationRun,
        team: &TeamPreset,
        task: &TaskNode,
        wave_id: &str,
    ) -> Result<Value, String> {
        let member_id = task.member_id.as_deref().ok_or("任务缺少 member_id")?;
        let member = team
            .members
            .iter()
            .find(|m| m.id == member_id)
            .ok_or_else(|| format!("成员 `{member_id}` 不在团队名册中"))?
            .clone();
        if member.is_manager {
            return Err(format!("`{member_id}` 是 Master，不能作为 Worker"));
        }
        engine::ensure_cli_available(member.provider)?;
        let ts = now_unix();
        let worktree_mode = workspace_policy_mode(
            task.workspace_policy
                .unwrap_or(team.default_workspace_policy),
        );

        let existing = self
            .0
            .store
            .lock()
            .unwrap()
            .find_dispatch_by_member(&run.id, member_id)?;
        let reuse = existing.filter(|d| !d.is_live());

        // Worktree triple — reuse the member's existing worktree when resuming in "new" mode.
        let (worktree_path, worktree_branch, base_commit) = if worktree_mode == "new" {
            if let Some(prev) = reuse.as_ref()
                && let (Some(p), Some(b), Some(c)) = (
                    prev.worktree_path.clone(),
                    prev.worktree_branch.clone(),
                    prev.base_commit.clone(),
                )
            {
                (Some(p), Some(b), Some(c))
            } else {
                let info = git::worktree_create(
                    &PathBuf::from(&run.cwd),
                    &task.title,
                    &self.0.worktrees_dir,
                )?;
                (
                    Some(info.path.to_string_lossy().into_owned()),
                    Some(info.branch),
                    Some(info.base_commit),
                )
            }
        } else {
            (None, None, None)
        };

        if let Some(mut existing) = reuse {
            // Point the member's persistent sub-session at the NEW task; keep old history.
            existing.task_id = task.id.clone();
            existing.spec = task.spec.clone();
            existing.title = task.title.clone();
            existing.provider = member.provider;
            // Current team config wins; existing values only fill the gaps.
            existing.model = member.model.clone().or(existing.model.clone());
            existing.reasoning_effort =
                member.reasoning_effort.clone().or(existing.reasoning_effort.clone());
            existing.permission_mode =
                member.permission_mode.clone().or(existing.permission_mode.clone());
            existing.worktree_mode = worktree_mode.into();
            existing.worktree_path = worktree_path;
            existing.worktree_branch = worktree_branch;
            existing.base_commit = base_commit;
            existing.member_name = Some(member.name.clone());
            existing.wave_id = Some(wave_id.to_owned());
            existing.status = "running".into();
            existing.outcome = None;
            existing.error = None;
            existing.progress_note = None;
            existing.ended_at = None;
            existing.updated_at = ts;
            existing.last_activity_at = Some(ts);
            let receipt = json!({
                "run_id": run.id,
                "task_id": existing.task_id,
                "dispatch_id": existing.id,
                "member_id": existing.member_id,
                "title": existing.title,
                "agent": provider_label_key(existing.provider),
                "status": "running",
                "reused": true,
            });
            {
                let store = self.0.store.lock().unwrap();
                store.upsert_dispatch(&existing)?;
                if let Some(mut t) = store.get_task(&task.id)? {
                    t.status = "dispatched".into();
                    store.upsert_task(&t)?;
                }
                store.insert_message(&MailMessage {
                    id: new_id("msg"),
                    run_id: run.id.clone(),
                    from_actor: "coordinator".into(),
                    to_actor: format!("dispatch:{}", existing.id),
                    msg_type: "dispatch".into(),
                    subject: existing.title.clone(),
                    body: existing.spec.clone(),
                    thread_id: None,
                    delivered_at: Some(ts),
                    read_at: Some(ts),
                    created_at: ts,
                })?;
                store.bump_run_revision(&run.id)?;
            }
            self.0.changed.notify_all();

            let prompt = build_worker_prompt(&existing, member.system_prompt.trim());
            self.launch_worker_turn(
                existing.id.clone(),
                prompt,
                existing.worker_session_id.is_some(),
            )?;
            return Ok(receipt);
        }

        let dispatch = WorkerDispatch {
            id: new_id("disp"),
            run_id: run.id.clone(),
            task_id: task.id.clone(),
            title: task.title.clone(),
            spec: task.spec.clone(),
            provider: member.provider,
            model: member.model.clone(),
            reasoning_effort: member.reasoning_effort.clone(),
            permission_mode: member.permission_mode.clone(),
            worktree_mode: worktree_mode.into(),
            worktree_path,
            worktree_branch,
            base_commit,
            worker_session_id: None,
            worker_run_id: None,
            status: "starting".into(),
            outcome: None,
            summary: String::new(),
            files_modified: vec![],
            output: String::new(),
            error: None,
            reported_model: None,
            progress_note: None,
            progress_updated_at: None,
            approval: None,
            question: None,
            retry_of_dispatch_id: None,
            failure_count: 0,
            depth: 1,
            keep_open: false,
            cleared: false,
            origin_client_id: run.origin_client_id.clone(),
            created_at: ts,
            updated_at: ts,
            ended_at: None,
            member_id: Some(member.id.clone()),
            member_name: Some(member.name.clone()),
            wave_id: Some(wave_id.to_owned()),
            rework_count: 0,
            last_activity_at: Some(ts),
        };
        let receipt = json!({
            "run_id": run.id,
            "task_id": dispatch.task_id,
            "dispatch_id": dispatch.id,
            "member_id": dispatch.member_id,
            "title": dispatch.title,
            "agent": provider_label_key(dispatch.provider),
            "status": "starting",
        });
        {
            let store = self.0.store.lock().unwrap();
            store.upsert_dispatch(&dispatch)?;
            if let Some(mut t) = store.get_task(&task.id)? {
                t.status = "dispatched".into();
                store.upsert_task(&t)?;
            }
            store.insert_message(&MailMessage {
                id: new_id("msg"),
                run_id: run.id.clone(),
                from_actor: "coordinator".into(),
                to_actor: format!("dispatch:{}", dispatch.id),
                msg_type: "dispatch".into(),
                subject: dispatch.title.clone(),
                body: dispatch.spec.clone(),
                thread_id: None,
                delivered_at: Some(ts),
                read_at: Some(ts),
                created_at: ts,
            })?;
            store.bump_run_revision(&run.id)?;
        }
        self.0.changed.notify_all();

        let prompt = build_worker_prompt(&dispatch, member.system_prompt.trim());
        self.launch_worker_turn(dispatch.id.clone(), prompt, false)?;
        Ok(receipt)
    }

    /// UI action: reject a pending plan, record feedback, and wake the coordinator to revise.
    fn reject_plan(&self, action: &UiAction) -> Result<Value, String> {
        let run_id = action.run_id.as_deref().ok_or("缺少 run_id")?;
        let message = action.message.clone().unwrap_or_default();
        let feedback = if message.trim().is_empty() {
            "用户未填写具体修改意见，请重新与用户确认需求。".to_owned()
        } else {
            message.trim().to_owned()
        };
        let ts = now_unix();
        let plan_id = {
            let store = self.0.store.lock().unwrap();
            let mut plan = if let Some(pid) = action.plan_id.as_deref() {
                store.get_plan(pid)?.ok_or("未找到方案")?
            } else {
                store
                    .latest_pending_plan_for_run(run_id)?
                    .ok_or("当前没有待审批方案")?
            };
            if plan.run_id != run_id {
                return Err("该方案不属于指定 run".into());
            }
            if plan.status != "pending" {
                return Err(format!(
                    "方案 `{}` 当前状态为 `{}`，仅 pending 方案可驳回",
                    plan.id, plan.status
                ));
            }
            plan.status = "rejected".into();
            plan.feedback = Some(feedback.clone());
            plan.updated_at = ts;
            store.upsert_plan(&plan)?;
            store.insert_message(&MailMessage {
                id: new_id("msg"),
                run_id: run_id.to_owned(),
                from_actor: "user".into(),
                to_actor: "coordinator".into(),
                msg_type: "plan_rejected".into(),
                subject: "方案被用户驳回".into(),
                body: feedback.clone(),
                thread_id: None,
                delivered_at: None,
                read_at: None,
                created_at: ts,
            })?;
            store.bump_run_revision(run_id)?;
            plan.id
        };
        self.0.changed.notify_all();
        Ok(json!({
            "ok": true,
            "run_id": run_id,
            "plan_id": plan_id,
            "status": "rejected",
            "feedback": feedback,
            "next": "驳回意见已通知 Master，Master 将自动被唤醒修订方案。"
        }))
    }

    /// Execute UI actions from Desktop / Web / iOS / Android.
    pub fn ui_action(&self, action: UiAction) -> Result<Value, String> {
        match action.action.as_str() {
            "set_enabled" => {
                let mut s = self.settings();
                s.enabled = action.enabled.unwrap_or(!s.enabled);
                let saved = self.update_settings(s)?;
                Ok(serde_json::to_value(saved).unwrap())
            }
            "update_settings" => {
                let next = action.settings.ok_or("缺少配置参数")?;
                let saved = self.update_settings(next)?;
                Ok(serde_json::to_value(saved).unwrap())
            }
            "stop_worker" => {
                let id = action.dispatch_id.as_deref().ok_or("缺少 dispatch_id")?;
                self.stop_worker(id)?;
                Ok(json!({"ok": true}))
            }
            "stop_run" => {
                let id = action.run_id.as_deref().ok_or("缺少 run_id")?;
                self.stop_run(id)?;
                Ok(json!({"ok": true}))
            }
            "approve_plan" => self.approve_plan(&action),
            "reject_plan" => self.reject_plan(&action),
            "clear_worker" => {
                let id = action.dispatch_id.as_deref().ok_or("缺少 dispatch_id")?;
                let store = self.0.store.lock().unwrap();
                let mut d = store.get_dispatch(id)?.ok_or("未找到 Worker")?;
                d.cleared = true;
                d.updated_at = now_unix();
                store.upsert_dispatch(&d)?;
                store.bump_run_revision(&d.run_id)?;
                drop(store);
                self.0.changed.notify_all();
                Ok(json!({"ok": true}))
            }
            "approve" => {
                let id = action.dispatch_id.as_deref().ok_or("缺少 dispatch_id")?;
                let approval_id = action.approval_id.as_deref().ok_or("缺少 approval_id")?;
                let run_id = self
                    .0
                    .store
                    .lock()
                    .unwrap()
                    .get_dispatch(id)?
                    .and_then(|d| d.worker_run_id)
                    .ok_or("Worker 尚未运行")?;
                let run = self.0.service.run(&run_id)?;
                if let Some(opt) = action.option_id.as_deref() {
                    run.approve_option(approval_id, opt)?;
                } else {
                    run.approve(approval_id, action.allow.ok_or("缺少审批结果")?)?;
                }
                self.0.changed.notify_all();
                Ok(json!({"ok": true}))
            }
            "answer_question" => {
                let id = action.dispatch_id.as_deref().ok_or("缺少 dispatch_id")?;
                let question_id = action.question_id.as_deref().ok_or("缺少 question_id")?;
                let answers = action.answers.ok_or("缺少 answers")?;
                let run_id = self
                    .0
                    .store
                    .lock()
                    .unwrap()
                    .get_dispatch(id)?
                    .and_then(|d| d.worker_run_id)
                    .ok_or("Worker 尚未运行")?;
                let run = self.0.service.run(&run_id)?;
                run.answer(question_id, answers)?;
                self.0.changed.notify_all();
                Ok(json!({"ok": true}))
            }
            "send_message" => {
                let id = action.dispatch_id.as_deref().ok_or("缺少 dispatch_id")?;
                let msg = action.message.ok_or("缺少消息内容")?;
                let delivery =
                    self.deliver_to_worker(id, msg, action.interrupt.unwrap_or(false))?;
                Ok(json!({"ok": true, "delivery": delivery}))
            }
            "reject_member" => {
                let id = action.dispatch_id.as_deref().ok_or("缺少 dispatch_id")?;
                let msg = action.message.as_deref().ok_or("缺少消息内容")?;
                self.reject_member_dispatch(id, msg)
            }
            "worktree_diff" => {
                let id = action.dispatch_id.as_deref().ok_or("缺少 dispatch_id")?;
                let d = self
                    .0
                    .store
                    .lock()
                    .unwrap()
                    .get_dispatch(id)?
                    .ok_or("未找到 Worker")?;
                let wt = d.worktree_path.as_deref().ok_or("该 Worker 未使用独立 Worktree")?;
                let base = d.base_commit.as_deref().ok_or("缺少基准提交")?;
                let diff = git::worktree_diff(std::path::Path::new(wt), base)?;
                Ok(serde_json::to_value(diff).unwrap())
            }
            "merge_worktree" => {
                let id = action.dispatch_id.as_deref().ok_or("缺少 dispatch_id")?;
                let (d, run) = {
                    let store = self.0.store.lock().unwrap();
                    let d = store.get_dispatch(id)?.ok_or("未找到 Worker")?;
                    let r = store.get_run(&d.run_id)?.ok_or("未找到 Run")?;
                    (d, r)
                };
                let wt = d.worktree_path.as_deref().ok_or("该 Worker 未使用独立 Worktree")?;
                let branch = d.worktree_branch.as_deref().ok_or("缺少 Worktree 分支")?;
                let msg = git::worktree_merge(
                    std::path::Path::new(&run.cwd),
                    std::path::Path::new(wt),
                    branch,
                    &format!("Naro: {}", d.title),
                )?;
                Ok(json!({"ok": true, "message": msg}))
            }
            "cleanup_worktree" => {
                let id = action.dispatch_id.as_deref().ok_or("缺少 dispatch_id")?;
                let (d, run) = {
                    let store = self.0.store.lock().unwrap();
                    let d = store.get_dispatch(id)?.ok_or("未找到 Worker")?;
                    let r = store.get_run(&d.run_id)?.ok_or("未找到 Run")?;
                    (d, r)
                };
                let wt = d.worktree_path.as_deref().ok_or("该 Worker 未使用独立 Worktree")?;
                git::worktree_remove(
                    std::path::Path::new(&run.cwd),
                    std::path::Path::new(wt),
                    d.worktree_branch.as_deref(),
                    action.delete_branch.unwrap_or(true),
                )?;
                let store = self.0.store.lock().unwrap();
                if let Some(mut updated) = store.get_dispatch(id)? {
                    updated.worktree_path = None;
                    updated.worktree_branch = None;
                    updated.updated_at = now_unix();
                    store.upsert_dispatch(&updated)?;
                    store.bump_run_revision(&updated.run_id)?;
                }
                drop(store);
                self.0.changed.notify_all();
                Ok(json!({"ok": true}))
            }
            other => Err(format!("未知编排操作：{other}")),
        }
    }

    /// Background Auto-Wake dispatcher: coalesces incoming worker mail and wakes the Coordinator.
    fn wake_loop(&self) {
        let mut last_watchdog = Instant::now().checked_sub(Duration::from_secs(10)).unwrap_or_else(Instant::now);
        loop {
            // Throttled silent-timeout sweep (every ~10s), independent of incoming mail.
            if last_watchdog.elapsed() >= Duration::from_secs(10) {
                last_watchdog = Instant::now();
                let _ = self.check_watchdog_at(now_unix());
            }

            let pending = {
                let store = self.0.store.lock().unwrap();
                let msgs = store.undelivered_coordinator_messages().unwrap_or_default();
                if msgs.is_empty() {
                    let _ = self
                        .0
                        .changed
                        .wait_timeout(store, Duration::from_secs(2));
                    continue;
                }
                msgs
            };

            // Short coalesce window so near-simultaneous worker completions batch into one wake.
            std::thread::sleep(Duration::from_millis(500));

            let _wake_guard = self.0.wake_lock.lock().unwrap();
            let batch = match self.0.store.lock().unwrap().undelivered_coordinator_messages() {
                Ok(m) if !m.is_empty() => m,
                _ => continue,
            };

            // Group undelivered messages by run_id.
            let mut by_run: HashMap<String, Vec<MailMessage>> = HashMap::new();
            for m in batch {
                by_run.entry(m.run_id.clone()).or_default().push(m);
            }

            let mut any_retry_needed = false;
            for (run_id, msgs) in by_run {
                let _ = pending.len();
                match self.deliver_coordinator_batch(&run_id, &msgs) {
                    Ok(true) => {}
                    Ok(false) => {
                        any_retry_needed = true;
                    }
                    Err(err) => {
                        eprintln!("Naro orchestration wake error for {run_id}: {err}");
                        any_retry_needed = true;
                    }
                }
            }
            drop(_wake_guard);

            if any_retry_needed {
                std::thread::sleep(Duration::from_millis(1200));
            }
        }
    }

    fn deliver_coordinator_batch(
        &self,
        run_id: &str,
        msgs: &[MailMessage],
    ) -> Result<bool, String> {
        let (run, ready_tasks, dispatches) = {
            let store = self.0.store.lock().unwrap();
            let Some(run) = store.get_run(run_id)? else {
                return Ok(true);
            };
            let tasks = store.list_tasks(run_id)?;
            let ready: Vec<TaskNode> = tasks
                .into_iter()
                .filter(|t| t.status == "ready")
                .collect();
            let dispatches = store.list_dispatches(run_id)?;
            (run, ready, dispatches)
        };

        // Wave barrier: if this batch is only ordinary completions and a sibling of the
        // same wave is still running, hold the batch (keep `delivered_at = None`) until
        // the whole wave settles, so the coordinator reviews the wave in one pass.
        // Urgent/interrupt messages always pass through immediately.
        if should_hold_batch_for_wave(msgs, &dispatches) {
            return Ok(false);
        }

        // Anchor on the Naro conversation id (priority), falling back to the native
        // session id. This must match `CoordinatorContext.conversation_id` exactly.
        let Some(coord_conversation_id) = run
            .coordinator_conversation_id
            .clone()
            .or_else(|| run.coordinator_session_id.clone())
        else {
            return Ok(false);
        };

        if !self
            .0
            .service
            .client_authorized(run.origin_client_id.as_deref())
        {
            return Ok(true);
        }

        let prompt = format_coordinator_wake_prompt(msgs, &ready_tasks, &dispatches);
        let msg_ids: Vec<String> = msgs.iter().map(|m| m.id.clone()).collect();

        // 1. If coordinator is currently running, queue the mail cleanly into its active run.
        if let Some(active_summary) = self
            .0
            .service
            .active_run(&coord_conversation_id)
            && let Ok(active_run) = self.0.service.run(&active_summary.id)
        {
            if active_run
                .follow_up_internal(FollowUpRequest {
                    mode: SendMode::Queue,
                    provider: Some(run.coordinator_provider),
                    prompt: prompt.clone(),
                    options: None,
                    routing_enabled: None,
                    routing_mode: None,
                    routing_group_id: None,
                    client_message_id: None,
                    images: vec![],
                    conversation_reference_ids: Vec::new(),
                })
                .is_ok()
            {
                let store = self.0.store.lock().unwrap();
                store.mark_messages_delivered(&msg_ids)?;
                store.bump_run_revision(run_id)?;
                drop(store);
                self.0.changed.notify_all();
                return Ok(true);
            }
            // Active run may be in final milliseconds of exiting; retry shortly.
            return Ok(false);
        }

        // 2. Coordinator is idle — wake it automatically with a fresh Turn on its same session!
        let wake_request = TurnRequest {
            materials_only: false,
            orchestration: Some(TurnOrchestration {
                enabled: true,
                team_id: run.team_id.clone(),
            }),
            helper_tools: None,
            provider: run.coordinator_provider,
            conversation_id: Some(coord_conversation_id.clone()),
            client_message_id: None,
            session_id: None,
            cwd: PathBuf::from(&run.cwd),
            additional_directories: vec![],
            context_files: vec![],
            agent: None,
            worktree: None,
            project_id: None,
            routing_enabled: None,
            routing_mode: None,
            routing_group_id: None,
            options: ModelOptions {
                model: run.coordinator_model.clone(),
                reasoning_effort: run.coordinator_reasoning_effort.clone(),
                fast_mode: None,
                permission_mode: run.coordinator_permission_mode.clone(),
                approval_policy: None,
                collaboration_mode: None,
            },
            prompt,
            images: vec![],
            conversation_reference_ids: Vec::new(),
            local_files: vec![],
        };

        let start = Instant::now();
        let _ = start;
        match self
            .0
            .service
            .start_for_client(wake_request, run.origin_client_id.clone())
        {
            Ok(_) => {
                let store = self.0.store.lock().unwrap();
                store.mark_messages_delivered(&msg_ids)?;
                store.bump_run_revision(run_id)?;
                drop(store);
                self.0.changed.notify_all();
                Ok(true)
            }
            Err(_) => Ok(false),
        }
    }

    /// Deterministic silent-timeout sweep. Returns the number of `watchdog_alert`
    /// messages emitted. Only `running` members count — `waiting_approval`,
    /// `waiting_user`, and `waiting_answer` are waiting on a human/coordinator and
    /// must never be flagged as silently stuck.
    pub(crate) fn check_watchdog_at(&self, now: i64) -> usize {
        let runs = self.0.store.lock().unwrap().list_runs(100).unwrap_or_default();
        let mut emitted = 0usize;
        for run in runs {
            if run.status != "active" {
                continue;
            }
            let Some(team_id) = run.team_id.clone() else {
                continue;
            };
            let timeout = match self.0.store.lock().unwrap().get_team(&team_id) {
                Ok(Some(team)) => team.watchdog_timeout_secs,
                _ => continue,
            };
            if timeout == 0 {
                continue;
            }
            let dispatches = self
                .0
                .store
                .lock()
                .unwrap()
                .list_dispatches(&run.id)
                .unwrap_or_default();
            for d in dispatches {
                if d.status != "running" {
                    continue;
                }
                let silent = now - d.last_activity_at.unwrap_or(d.updated_at);
                if silent < timeout as i64 {
                    continue;
                }
                let last_alert = self
                    .0
                    .watchdog_notified_at
                    .lock()
                    .unwrap()
                    .get(&d.id)
                    .copied()
                    .unwrap_or(0);
                if now - last_alert < timeout as i64 {
                    continue;
                }
                let member_label = d
                    .member_name
                    .clone()
                    .or_else(|| d.member_id.clone())
                    .unwrap_or_else(|| "未知成员".to_owned());
                let member_id = d.member_id.clone().unwrap_or_default();
                let body = format!(
                    "成员「{member_label}」（member_id: `{member_id}`，dispatch_id: `{}`）已静默约 {silent} 秒。\n最近进展：{}\n\n请调用 `naro_member_inspect` 查看该成员的会话与改动详情，然后决定用 `naro_worker_send` 催促/纠偏、`naro_worker_stop` 停止，或向用户反馈进度。",
                    d.id,
                    d.progress_note.as_deref().unwrap_or("（暂无进展记录）"),
                );
                let msg = MailMessage {
                    id: new_id("msg"),
                    run_id: run.id.clone(),
                    from_actor: "user".into(),
                    to_actor: "coordinator".into(),
                    msg_type: "watchdog_alert".into(),
                    subject: format!("静默巡检提醒：{}", d.title),
                    body,
                    thread_id: None,
                    delivered_at: None,
                    read_at: None,
                    created_at: now,
                };
                {
                    let store = self.0.store.lock().unwrap();
                    let _ = store.insert_message(&msg);
                    let _ = store.bump_run_revision(&run.id);
                }
                self.0
                    .watchdog_notified_at
                    .lock()
                    .unwrap()
                    .insert(d.id.clone(), now);
                emitted += 1;
            }
        }
        if emitted > 0 {
            self.0.changed.notify_all();
        }
        emitted
    }
}

/// Decide whether the incoming coordinator batch should be held back behind a wave
/// barrier. Pure and unit-testable:
/// - any urgent/interrupt message (`question`, `escalation`, `plan_rejected`,
///   `watchdog_alert`, `user_intervention`) → never hold;
/// - otherwise if every message is a normal `worker_done`, hold while any sibling
///   dispatch sharing the same non-empty `wave_id` is still live;
/// - empty `wave_id` (single dispatch) → deliver immediately.
pub(super) fn should_hold_batch_for_wave(
    msgs: &[MailMessage],
    dispatches: &[WorkerDispatch],
) -> bool {
    if msgs.is_empty() {
        return false;
    }
    let urgent = |t: &str| {
        matches!(
            t,
            "question" | "escalation" | "plan_rejected" | "watchdog_alert" | "user_intervention"
        )
    };
    if msgs.iter().any(|m| urgent(m.msg_type.as_str())) {
        return false;
    }
    if !msgs.iter().all(|m| m.msg_type == "worker_done") {
        return false;
    }
    for m in msgs {
        let Some(dispatch_id) = m.from_actor.strip_prefix("dispatch:") else {
            continue;
        };
        let Some(done) = dispatches.iter().find(|d| d.id == dispatch_id) else {
            continue;
        };
        let Some(wave_id) = done.wave_id.as_deref().filter(|w| !w.is_empty()) else {
            continue;
        };
        let sibling_running = dispatches.iter().any(|d| {
            d.id != done.id
                && d.wave_id.as_deref() == Some(wave_id)
                && d.is_live()
        });
        if sibling_running {
            return true;
        }
    }
    false
}

fn provider_label_key(p: Provider) -> &'static str {
    match p {
        Provider::Codex => "codex",
        Provider::Claude => "claude",
        Provider::Antigravity => "antigravity",
        Provider::Grok => "grok",
        Provider::DeepSeek => "deepseek",
        Provider::Muse => "muse",
    }
}

fn format_coordinator_wake_prompt(
    msgs: &[MailMessage],
    ready_tasks: &[TaskNode],
    dispatches: &[WorkerDispatch],
) -> String {
    let mut lines = vec![
        "[Naro Orchestration Wake — Incoming Worker Updates]".to_owned(),
        String::new(),
    ];
    for m in msgs {
        let kind = match m.msg_type.as_str() {
            "worker_done" => "WORKER DONE",
            "question" => "WORKER QUESTION (reply with naro_reply)",
            "escalation" => "WORKER ESCALATION",
            "plan_rejected" => "PLAN REJECTED (revise and re-propose with naro_team_propose_plan)",
            "user_intervention" => {
                "USER INTERVENTION (user steered a member sub-session directly)"
            }
            "watchdog_alert" => {
                "WATCHDOG ALERT (member silent — inspect with naro_member_inspect, then nudge/stop or inform the user)"
            }
            other => other,
        };
        lines.push(format!("### [{kind}] {} (`{}`)", m.subject, m.from_actor));
        if m.msg_type == "question" {
            lines.push(format!("- message_id: `{}`", m.id));
        }
        // Identify the member in worker updates and attach delivery metadata to reports.
        if let Some(dispatch_id) = m.from_actor.strip_prefix("dispatch:")
            && let Some(d) = dispatches.iter().find(|d| d.id == dispatch_id)
        {
            let who = d
                .member_name
                .as_deref()
                .or(d.member_id.as_deref())
                .unwrap_or("unknown member");
            lines.push(format!("- 成员: {who} (`{}`)", d.member_id.as_deref().unwrap_or("")));
            if m.msg_type == "worker_done" {
                if !d.files_modified.is_empty() {
                    lines.push(format!("- 改动文件: {}", d.files_modified.join(", ")));
                }
                if let Some(branch) = d.worktree_branch.as_deref() {
                    lines.push(format!("- Worktree 分支: `{branch}`"));
                }
            }
        }
        lines.push(m.body.clone());
        lines.push(String::new());
    }

    if !ready_tasks.is_empty() {
        lines.push("### Unblocked Ready DAG Tasks".into());
        for t in ready_tasks {
            lines.push(format!("- `{}`: {}", t.id, t.title));
        }
        lines.push(String::new());
    }

    let still_live: Vec<&WorkerDispatch> = dispatches.iter().filter(|d| d.is_live()).collect();
    if !still_live.is_empty() {
        lines.push(format!(
            "Still running ({}): {}",
            still_live.len(),
            still_live
                .iter()
                .map(|d| format!("{} [{}]", d.title, d.status))
                .collect::<Vec<_>>()
                .join(", ")
        ));
        lines.push("Handle any questions/unblocked tasks above, then end your turn; Naro will wake you when remaining workers finish.".into());
    } else {
        lines.push("All dispatched workers have now settled. Synthesize outcomes, evidence, modified files, and any blockers concisely for the user.".into());
    }
    lines.join("\n")
}
