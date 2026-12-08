//! Asynchronous Coordinator-Worker runtime with Auto-Wake Mailbox and DAG scheduling.
use super::{model::*, prompts, store::{Store, now_unix}};
use crate::{
    engine::{self, ModelOptions, Provider, TurnRequest},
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

#[derive(Clone, Debug)]
pub(super) struct CoordinatorContext {
    pub run_id: Option<String>,
    pub provider: Provider,
    pub session_id: Option<String>,
    pub parent_run_id: String,
    pub cwd: PathBuf,
    pub model: Option<String>,
    pub reasoning_effort: Option<String>,
    pub permission_mode: Option<String>,
    pub origin_client_id: Option<String>,
    pub objective_hint: String,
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
        other => Err(format!("未知引擎 `{other}`，支持：claude、codex、antigravity、grok、deepseek")),
    }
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
        Self::open_at(service, endpoint, &state_dir.join("orchestration"))
    }

    pub fn open_at(
        service: Service,
        endpoint: String,
        dir: &std::path::Path,
    ) -> Result<Self, String> {
        let store = Store::open(dir)?;
        let worktrees_dir = dir.join("worktrees");
        let host = Self(Arc::new(Inner {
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
        }));
        host.start_background_loops();
        Ok(host)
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
    ) -> ReferenceToolLease {
        let connection = connection.get_or_insert_with(|| ToolConnection {
            endpoint: self.0.endpoint.clone(),
            token: mint_token(),
            role: ToolRole::ConversationReferences,
            instructions: String::new(),
        });
        if connection.role == ToolRole::Browser {
            connection.role = ToolRole::BrowserAndConversationReferences;
            connection.instructions.push_str("\n\n");
        }
        connection.instructions.push_str(references::TOOL_INSTRUCTIONS);
        let token = connection.token.clone();
        self.0.reference_tokens.lock().unwrap().insert(token.clone(), Arc::new(ReferenceGrant {
            run: Arc::downgrade(run), origin_client_id, sources,
        }));
        ReferenceToolLease { host: self.clone(), token }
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

        // If this session is itself a dispatched Worker being messaged directly by the user,
        // do NOT attach coordinator tools unless it explicitly opens its own orchestration.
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

        let existing_run = if let Some(sid) = request.session_id.as_deref() {
            self.0
                .store
                .lock()
                .unwrap()
                .find_run_by_coordinator(request.provider, sid)?
        } else {
            None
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
            parent_run_id: parent_run_id.to_owned(),
            cwd: request.cwd.clone(),
            model: request.options.model.clone(),
            reasoning_effort: request.options.reasoning_effort.clone(),
            permission_mode: request.options.permission_mode.clone(),
            origin_client_id,
            objective_hint: short_title(&request.prompt),
        };
        self.0
            .tokens
            .lock()
            .unwrap()
            .insert(token.clone(), TokenGrant::Coordinator(ctx));

        let available = self.available_providers();
        request.helper_tools = Some(ToolConnection {
            endpoint: self.0.endpoint.clone(),
            token: token.clone(),
            role: ToolRole::Coordinator,
            instructions: prompts::coordinator_instructions(request.provider, &available),
        });
        Ok(Some(token))
    }

    /// Binds the native session ID once the coordinator's first turn reports `Event::Session`.
    pub fn coordinator_session_started(&self, coord_token: &str, session_id: &str) {
        let mut run_to_update = None;
        {
            let mut tokens = self.0.tokens.lock().unwrap();
            if let Some(TokenGrant::Coordinator(ctx)) = tokens.get_mut(coord_token) {
                ctx.session_id = Some(session_id.to_owned());
                run_to_update = ctx.run_id.clone();
            }
        }
        if let Some(run_id) = run_to_update {
            let store = self.0.store.lock().unwrap();
            if let Ok(Some(mut run)) = store.get_run(&run_id) {
                run.coordinator_session_id = Some(session_id.to_owned());
                run.updated_at = now_unix();
                let _ = store.upsert_run(&run);
            }
            drop(store);
            self.0.changed.notify_all();
        }
    }

    /// Called when a coordinator turn ends (normally or cancelled).
    /// Crucially: active workers keep running and will Auto-Wake the coordinator when done!
    pub fn coordinator_turn_finished(&self, coord_token: &str, _cancelled: bool) {
        let removed = self.0.tokens.lock().unwrap().remove(coord_token);
        if let Some(TokenGrant::Coordinator(ctx)) = removed
            && let Some(run_id) = ctx.run_id
        {
            let store = self.0.store.lock().unwrap();
            if let Ok(Some(mut run)) = store.get_run(&run_id) {
                if run.coordinator_run_id.as_deref() == Some(ctx.parent_run_id.as_str()) {
                    run.coordinator_run_id = None;
                }
                if run.coordinator_session_id.is_none() {
                    run.coordinator_session_id = ctx.session_id;
                }
                run.updated_at = now_unix();
                let _ = store.upsert_run(&run);
            }
            drop(store);
            // Trigger wake check immediately in case mail arrived right as turn was finishing.
            self.0.changed.notify_all();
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
        // Re-check latest session binding in case `Event::Session` arrived after token mint.
        let latest_session_id = {
            let tokens = self.0.tokens.lock().unwrap();
            match tokens.get(coord_token) {
                Some(TokenGrant::Coordinator(live)) => live.session_id.clone(),
                _ => ctx.session_id.clone(),
            }
        };
        if let Some(ref sid) = latest_session_id
            && let Some(mut existing) = self
                .0
                .store
                .lock()
                .unwrap()
                .find_run_by_coordinator(ctx.provider, sid)?
        {
            existing.coordinator_run_id = Some(ctx.parent_run_id.clone());
            existing.status = "active".into();
            existing.updated_at = now_unix();
            existing.revision += 1;
            self.0.store.lock().unwrap().upsert_run(&existing)?;
            let mut tokens = self.0.tokens.lock().unwrap();
            if let Some(TokenGrant::Coordinator(live)) = tokens.get_mut(coord_token) {
                live.run_id = Some(existing.id.clone());
            }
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
            coordinator_session_id: latest_session_id,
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
        };
        self.0.store.lock().unwrap().upsert_run(&run)?;
        {
            let mut tokens = self.0.tokens.lock().unwrap();
            if let Some(TokenGrant::Coordinator(live)) = tokens.get_mut(coord_token) {
                live.run_id = Some(run.id.clone());
            }
        }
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
            };
            self.0.store.lock().unwrap().upsert_task(&node)?;
            node
        };

        let provider = parse_agent_provider(
            args["agent"]
                .as_str()
                .or_else(|| args["provider"].as_str()),
            ctx.provider,
        )?;
        engine::ensure_cli_available(provider)?;

        let model = optional_str(&args, "model", 128);
        let reasoning_effort = optional_str(&args, "reasoning_effort", 64);
        let permission_mode = optional_str(&args, "permission_mode", 64)
            .or_else(|| (provider == ctx.provider).then(|| ctx.permission_mode.clone()).flatten());
        let keep_open = args["keep_open"].as_bool().unwrap_or(false);
        let worktree_mode = match args["worktree"].as_str().map(str::trim) {
            Some("new" | "new-child" | "new_worktree") => "new",
            _ => "current",
        };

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

        let ts = now_unix();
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
        };

        let receipt = json!({
            "run_id": run.id,
            "task_id": dispatch.task_id,
            "dispatch_id": dispatch.id,
            "title": dispatch.title,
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

        let prompt = format!(
            "{}\n\n=== TASK ===\n{}",
            prompts::worker_preamble(
                &dispatch.task_id,
                &dispatch.id,
                &dispatch.title,
                dispatch.worktree_branch.as_deref(),
                dispatch.base_commit.as_deref(),
            ),
            dispatch.spec
        );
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
            conversation_id: None,
            client_message_id: None,
            session_id: if is_resume {
                dispatch.worker_session_id.clone()
            } else {
                None
            },
            cwd,
            additional_directories: vec![],
            context_files: vec![],
            agent: None,
            worktree: None,
            project_id: None,
            routing_enabled: None,
            routing_mode: None,
            routing_group_id: None,
            options: ModelOptions {
                model: dispatch.model.clone(),
                reasoning_effort: dispatch.reasoning_effort.clone(),
                fast_mode: None,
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

        {
            let store = self.0.store.lock().unwrap();
            if let Some(mut d) = store.get_dispatch(&dispatch.id)? {
                d.worker_run_id = Some(summary.id.clone());
                d.status = "running".into();
                d.error = None;
                d.ended_at = None;
                d.updated_at = now_unix();
                store.upsert_dispatch(&d)?;
                store.bump_run_revision(&d.run_id)?;
            }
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

        loop {
            let snap = run.snapshot();
            {
                let store = self.0.store.lock().unwrap();
                if let Ok(Some(mut d)) = store.get_dispatch(&dispatch_id) {
                    if !snap.run.conversation_id.is_empty() {
                        let sid = snap.run.conversation_id.clone();
                        d.worker_session_id = Some(sid);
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
                    d.approval = snap.approval.clone();
                    d.question = snap.question.clone();

                    // Only adjust live status if not already settled or waiting_answer.
                    if snap.status == Status::Running
                        && !matches!(
                            d.status.as_str(),
                            "completed" | "failed" | "stopped" | "circuit_broken" | "waiting_answer"
                        )
                    {
                        d.status = if snap.approval.is_some() {
                            "waiting_approval"
                        } else if snap.question.is_some() {
                            "waiting_user"
                        } else {
                            "running"
                        }
                        .into();
                    }
                    d.updated_at = now_unix();
                    let _ = store.upsert_dispatch(&d);
                    let _ = store.bump_run_revision(&d.run_id);
                }
            }
            self.0.changed.notify_all();

            if snap.status != Status::Running {
                self.handle_worker_turn_exit(&dispatch_id, &snap);
                break;
            }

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
        let store = self.0.store.lock().unwrap();
        let Ok(Some(mut d)) = store.get_dispatch(dispatch_id) else {
            return;
        };
        d.approval = None;
        d.question = None;
        d.updated_at = now_unix();

        // Already settled explicitly via naro_worker_done, or waiting for coordinator's naro_reply.
        if matches!(
            d.status.as_str(),
            "completed" | "failed" | "stopped" | "circuit_broken" | "waiting_answer"
        ) {
            let _ = store.upsert_dispatch(&d);
            let _ = store.bump_run_revision(&d.run_id);
            return;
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
                    body: summary,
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
        self.0.changed.notify_all();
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
        loop {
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

        // Wait until the coordinator's session_id is known (first turn Event::Session).
        let Some(coord_session_id) = run.coordinator_session_id.clone() else {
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
            .active_run(&coord_session_id)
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
            orchestration: Some(TurnOrchestration { enabled: true }),
            helper_tools: None,
            provider: run.coordinator_provider,
            conversation_id: Some(coord_session_id.clone()),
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
}

fn provider_label_key(p: Provider) -> &'static str {
    match p {
        Provider::Codex => "codex",
        Provider::Claude => "claude",
        Provider::Antigravity => "antigravity",
        Provider::Grok => "grok",
        Provider::DeepSeek => "deepseek",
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
            other => other,
        };
        lines.push(format!("### [{kind}] {} (`{}`)", m.subject, m.from_actor));
        if m.msg_type == "question" {
            lines.push(format!("- message_id: `{}`", m.id));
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
