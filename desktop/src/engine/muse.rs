//! Muse Code over the official `muse serve` (MSP) stdio JSON-RPC 2.0 interface.
use super::work::{
    Agent, AgentStatus, ContextUsage, FileChange, MAX_STEP_TEXT, PlanStep, RunOperation, Step,
    StepKind, StepStatus, Work,
};
use super::*;
use std::collections::{BTreeMap, HashMap, HashSet};

const LABEL: &str = "Muse Code";
const SIGN_IN: &str = "Muse Code 需要登录。请在电脑终端运行 muse login。";
const CONTROL_TIMEOUT: Duration = Duration::from_secs(18);
const TURN_SETUP_TIMEOUT: Duration = Duration::from_secs(30);
const STEERING_TIMEOUT: Duration = Duration::from_secs(10);
const DEFAULT_PERMISSION_MODE: &str = ":ask-me";

pub(super) fn permission_mode(id: &str) -> Option<PermissionChoice> {
    match id {
        ":ask-me" => Some(PermissionChoice::new(
            id,
            "请求批准",
            "可以编辑工作区和临时文件；受保护写入、新网络目标及其他受限操作需在 Naro 中批准。",
        )),
        ":auto-review" => Some(PermissionChoice::new(
            id,
            "替我批准",
            "在工作区内运行，由 AI 审查并自动批准符合条件的操作，受保护或高风险操作仍需确认。",
        )),
        ":read-only" => Some(PermissionChoice::new(
            id,
            "只读",
            "只读分析工作区，不写入文件或执行修改操作。",
        )),
        ":unrestricted" => Some(PermissionChoice::new(
            id,
            "完全访问",
            "关闭沙箱与审批提示，直接使用本机账户权限运行。",
        )),
        _ => None,
    }
}

pub(super) fn supports_permission_mode(mode: &str) -> bool {
    permission_mode(mode).is_some()
}

pub(super) fn strip_windows_verbatim(path: &Path) -> std::borrow::Cow<'_, Path> {
    #[cfg(windows)]
    {
        let raw = path.to_string_lossy();
        if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
            return std::borrow::Cow::Owned(PathBuf::from(format!(r"\\{unc}")));
        }
        if let Some(rest) = raw.strip_prefix(r"\\?\") {
            return std::borrow::Cow::Owned(PathBuf::from(rest));
        }
    }
    std::borrow::Cow::Borrowed(path)
}

/// Generate an RFC 9562 UUIDv7 string (required by MSP `commandId`).
pub(super) fn uuidv7() -> String {
    let millis = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let mut bytes = *uuid::Uuid::new_v4().as_bytes();
    let ms_bytes = millis.to_be_bytes();
    bytes[0..6].copy_from_slice(&ms_bytes[2..8]);
    bytes[6] = (bytes[6] & 0x0f) | 0x70;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    uuid::Builder::from_bytes(bytes).into_uuid().to_string()
}

fn connect(cwd: &Path, args: &[&str], cancel: &AtomicBool) -> Result<(Rpc, Value), String> {
    let cwd = strip_windows_verbatim(cwd);
    let mut full_args = vec!["serve"];
    full_args.extend_from_slice(args);
    let mut rpc = Rpc::start(Provider::Muse, &cwd, &full_args, true)?;
    let init = rpc
        .request(
            "initialize",
            json!({
                "clientInfo": {
                    "name": "narolink",
                    "title": "Naro",
                    "version": env!("CARGO_PKG_VERSION"),
                },
                "capabilities": {
                    "experimentalApi": true,
                    "requestedCapabilities": ["sessionMcp", "sessionMcpCallPolicy"],
                },
            }),
            cancel,
            Some(CONTROL_TIMEOUT),
            Rpc::reject,
        )
        .map_err(|error| {
            if cancel.load(Ordering::Acquire) {
                error
            } else {
                format!("{LABEL} · {error}")
            }
        })?;
    let init = result(init, "initialize")?;
    rpc.send(json!({"method":"initialized"}))?;
    Ok((rpc, init))
}

fn result(frame: Value, method: &str) -> Result<Value, String> {
    if let Some(kind) = frame["error"]["data"]["kind"].as_str()
        && kind == "authRequired"
    {
        return Err(SIGN_IN.into());
    }
    if let Some(message) = frame["error"]["message"].as_str() {
        let lower = message.to_ascii_lowercase();
        if ["not logged in", "logged out", "unauthorized", "auth required", "api key"]
            .iter()
            .any(|term| lower.contains(term))
        {
            return Err(SIGN_IN.into());
        }
    }
    rpc_result(frame, method).map_err(|error| format!("{LABEL} · {error}"))
}

fn ensure_logged_in(rpc: &mut Rpc, cancel: &AtomicBool) -> Result<(), String> {
    let frame = rpc.request("account/read", json!({}), cancel, Some(CONTROL_TIMEOUT), Rpc::reject)?;
    if let Ok(account) = result(frame, "account/read")
        && (account["state"] == "loggedOut" || account["credentialRequired"] == true)
    {
        return Err(SIGN_IN.into());
    }
    Ok(())
}

pub(super) fn models() -> Result<ModelCatalog, String> {
    let cancel = AtomicBool::new(false);
    let (mut rpc, _init) = connect(&current_workspace(), &[], &cancel)?;
    let frame = rpc.request("model/list", json!({}), &cancel, Some(CONTROL_TIMEOUT), Rpc::reject)?;
    let list = result(frame, "model/list")?;
    let rows = list["models"].as_array().cloned().unwrap_or_default();
    if rows.is_empty() {
        ensure_logged_in(&mut rpc, &cancel)?;
        return Err("Muse Code 未返回可用模型，请确认已登录并刷新重试。".into());
    }
    let mut catalog = parse_model_catalog(&rows);
    if let Ok(frame) = rpc.request(
        "permissionProfile/list",
        json!({}),
        &cancel,
        Some(CONTROL_TIMEOUT),
        Rpc::reject,
    ) && let Ok(profiles) = result(frame, "permissionProfile/list")
        && let Some(rows) = profiles["profiles"].as_array()
    {
        let mut available = Vec::new();
        for row in rows {
            if row["available"] == true
                && let Some(id) = row["profileId"].as_str()
                && let Some(choice) = permission_mode(id)
            {
                available.push(choice);
            }
        }
        if !available.is_empty() {
            catalog.permission_modes = available;
        }
    }
    if catalog.permission_modes.is_empty() {
        catalog.permission_modes = [":ask-me", ":auto-review", ":read-only", ":unrestricted"]
            .into_iter()
            .filter_map(permission_mode)
            .collect();
    }
    catalog.default_permission_mode = catalog
        .permission_modes
        .iter()
        .find(|choice| choice.id == DEFAULT_PERMISSION_MODE)
        .or_else(|| catalog.permission_modes.first())
        .map(|choice| match choice.id.as_str() {
            ":ask-me" => ":ask-me",
            ":auto-review" => ":auto-review",
            ":read-only" => ":read-only",
            ":unrestricted" => ":unrestricted",
            _ => DEFAULT_PERMISSION_MODE,
        });
    Ok(catalog)
}

fn parse_model_catalog(rows: &[Value]) -> ModelCatalog {
    let mut default_model = None;
    let mut active_model = None;
    let mut seen = HashSet::new();
    let mut models = Vec::new();
    for row in rows {
        let Some(id) = reported_model(&row["modelId"]) else {
            continue;
        };
        if !seen.insert(id.to_owned()) {
            continue;
        }
        if row["isDefault"] == true && default_model.is_none() {
            default_model = Some(id.to_owned());
        }
        if row["isActive"] == true && active_model.is_none() {
            active_model = Some(id.to_owned());
        }
        let mut effort_descriptions: HashMap<String, String> = HashMap::new();
        if let Some(described) = row["reasoningEffortVariants"].as_array() {
            for entry in described {
                if let (Some(tier), Some(desc)) =
                    (entry["tier"].as_str(), entry["description"].as_str())
                {
                    effort_descriptions.insert(tier.to_owned(), desc.to_owned());
                }
            }
        }
        let mut efforts = Vec::new();
        let mut seen_efforts = HashSet::new();
        if let Some(variants) = row["variants"].as_array() {
            for variant in variants {
                if let Some(tier) = variant.as_str().filter(|tier| likely_id(tier))
                    && seen_efforts.insert(tier.to_owned())
                {
                    let label = effort_descriptions
                        .get(tier)
                        .filter(|desc| !desc.trim().is_empty())
                        .map(|_| tier.to_owned())
                        .unwrap_or_else(|| tier.to_owned());
                    efforts.push(ReasoningChoice {
                        id: tier.to_owned(),
                        label,
                    });
                }
            }
        }
        let default_reasoning_effort = row["defaultReasoningEffort"]
            .as_str()
            .filter(|tier| efforts.iter().any(|choice| choice.id == *tier))
            .map(str::to_owned);
        models.push(Model {
            id: id.to_owned(),
            label: row["displayLabel"]
                .as_str()
                .filter(|label| !label.trim().is_empty())
                .unwrap_or(id)
                .to_owned(),
            reasoning_efforts: efforts,
            default_reasoning_effort,
            fast_mode: false,
            default_fast_mode: None,
        });
    }
    ModelCatalog {
        default_model: default_model.or(active_model),
        models,
        ..ModelCatalog::default()
    }
}

pub(super) fn quota() -> Result<Quota, String> {
    let cancel = AtomicBool::new(false);
    let (mut rpc, _init) = connect(&current_workspace(), &[], &cancel)?;
    ensure_logged_in(&mut rpc, &cancel)?;
    let refreshed = rpc
        .request(
            "usage/refresh",
            json!({}),
            &cancel,
            Some(CONTROL_TIMEOUT),
            Rpc::reject,
        )
        .and_then(|frame| result(frame, "usage/refresh"));
    let payload = match refreshed {
        Ok(value) => value,
        Err(_) => {
            let frame = rpc.request(
                "usage/read",
                json!({}),
                &cancel,
                Some(CONTROL_TIMEOUT),
                Rpc::reject,
            )?;
            result(frame, "usage/read")?
        }
    };
    parse_quota(&payload)
}

fn parse_quota(payload: &Value) -> Result<Quota, String> {
    let usage = &payload["usage"];
    if !usage.is_object() {
        return Err(
            "Muse Code 当前未返回订阅额度（可能使用的是按量 API 计费或当前账号无订阅）。".into(),
        );
    }
    let name = payload["tierName"]
        .as_str()
        .or_else(|| usage["tier"].as_str())
        .map(|s| short(s, 80))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| LABEL.into());

    let mut windows = Vec::new();
    if let Some(used) = usage["window"]["usedPercent"].as_i64() {
        let mins = usage["window"]["windowDurationMins"].as_u64().unwrap_or(0);
        let label = if mins > 0 && mins % 1440 == 0 {
            format!("{} 天", mins / 1440)
        } else if mins > 0 && mins % 60 == 0 {
            format!("{} 小时", mins / 60)
        } else if mins > 0 {
            format!("{mins} 分钟")
        } else {
            "当前窗口".into()
        };
        let remaining = (100 - used.clamp(0, 100)) as u8;
        let resets_at = usage["window"]["resetsAtMs"]
            .as_i64()
            .filter(|ms| *ms > 0)
            .map(|ms| ms / 1000);
        windows.push(QuotaWindow {
            label,
            remaining_percent: Some(remaining),
            remaining_amount: None,
            resets_at,
        });
    }
    if let Some(used) = usage["weekly"]["usedPercent"].as_i64() {
        let remaining = (100 - used.clamp(0, 100)) as u8;
        let resets_at = usage["weekly"]["resetsAtMs"]
            .as_i64()
            .filter(|ms| *ms > 0)
            .map(|ms| ms / 1000);
        windows.push(QuotaWindow {
            label: "7 天".into(),
            remaining_percent: Some(remaining),
            remaining_amount: None,
            resets_at,
        });
    }
    if windows.is_empty() {
        return Err("Muse Code 当前未返回可显示的额度窗口。".into());
    }
    Ok(Quota {
        limits: vec![QuotaLimit { name, windows }],
        ..Quota::default()
    })
}

pub(super) fn inventory() -> Result<Inventory, String> {
    let cancel = AtomicBool::new(false);
    let (mut rpc, _init) = connect(&current_workspace(), &[], &cancel)?;
    let mut inventory = Inventory::default();
    let mut cursor: Option<String> = None;
    let mut seen_cursors = HashSet::new();
    let mut seen_ids = HashSet::new();
    for page_index in 0..20 {
        let params = match cursor.as_deref() {
            Some(c) => json!({"limit": 200, "cursor": c}),
            None => json!({"limit": 200}),
        };
        let frame = rpc.request(
            "session/list",
            params,
            &cancel,
            Some(CONTROL_TIMEOUT),
            Rpc::reject,
        )?;
        let page = result(frame, "session/list")?;
        let rows = page["sessions"]
            .as_array()
            .ok_or("Muse Code 会话列表格式无效")?;
        for row in rows {
            if row["kind"] == "subagent" || row["parentSessionId"].is_string() {
                continue;
            }
            let Some(id) = row["sessionId"].as_str().filter(|id| likely_id(id)) else {
                continue;
            };
            let Some(root) = row["workspaceRoot"].as_str() else {
                continue;
            };
            let cwd = PathBuf::from(root);
            if !cwd.is_absolute() || !cwd.is_dir() || !seen_ids.insert(id.to_owned()) {
                continue;
            }
            let raw_name = row["name"]
                .as_str()
                .map(|s| short(s, 150))
                .filter(|s| !s.is_empty());
            let named = raw_name.is_some();
            let title = raw_name
                .or_else(|| {
                    row["generatedName"]
                        .as_str()
                        .map(|s| short(s, 150))
                        .filter(|s| !s.is_empty())
                })
                .or_else(|| {
                    row["title"]
                        .as_str()
                        .map(|s| short(s, 150))
                        .filter(|s| !s.is_empty())
                })
                .or_else(|| {
                    row["firstUserPrompt"]
                        .as_str()
                        .map(|s| short(s, 150))
                        .filter(|s| !s.is_empty())
                })
                .unwrap_or_else(|| "Muse Code 会话".into());
            let updated = row["lastActivityAt"]
                .as_str()
                .or_else(|| row["updatedAt"].as_str())
                .and_then(|ts| chrono::DateTime::parse_from_rfc3339(ts).ok())
                .map(|dt| dt.timestamp())
                .unwrap_or(0);
            let rollout = row["path"]
                .as_str()
                .filter(|p| !p.is_empty())
                .map(PathBuf::from);
            inventory.sessions.push(Session {
                provider: Provider::Muse,
                id: id.to_owned(),
                title,
                named,
                cwd,
                project_id: None,
                model: reported_model(&row["modelId"]).map(str::to_owned),
                updated,
                preview: row["firstUserPrompt"]
                    .as_str()
                    .map(|s| short(s, 160))
                    .filter(|s| !s.is_empty()),
                rollout,
                conversation_id: None,
                active_provider: None,
                linked_providers: Vec::new(),
                bindings: BTreeMap::new(),
                worktree: None,
            });
        }
        cursor = page["nextCursor"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let Some(next) = cursor.as_ref() else {
            return Ok(inventory);
        };
        if !seen_cursors.insert(next.clone()) {
            break;
        }
        if page_index == 19 {
            inventory.warning = Some("仅载入近期 Muse Code 会话。".into());
        }
    }
    Ok(inventory)
}

pub(super) fn transcript(session: &Session) -> Result<Transcript, String> {
    let cancel = AtomicBool::new(false);
    let (mut rpc, _init) = connect(&current_workspace(), &[], &cancel)?;
    let frame = rpc.request(
        "session/read",
        json!({"sessionId": session.id, "excludeItems": false}),
        &cancel,
        Some(CONTROL_TIMEOUT),
        Rpc::reject,
    )?;
    let read = result(frame, "session/read")?;
    let model = reported_model(&read["session"]["modelId"]).map(str::to_owned);
    let mut items = Vec::new();
    if read["history"]["mode"] == "inline"
        && let Some(rows) = read["history"]["items"].as_array()
    {
        items.extend(rows.iter().cloned());
    } else {
        let mut cursor: Option<String> = None;
        let mut seen = HashSet::new();
        for _ in 0..32 {
            let mut params = json!({"sessionId": session.id, "limit": 1000});
            if let Some(c) = cursor.as_deref() {
                params["cursor"] = json!(c);
            }
            let page_frame = rpc.request(
                "view/page",
                params,
                &cancel,
                Some(CONTROL_TIMEOUT),
                Rpc::reject,
            )?;
            let page = result(page_frame, "view/page")?;
            if let Some(events) = page["events"].as_array() {
                let mut by_id: HashMap<String, usize> = HashMap::new();
                for event in events {
                    let item = &event["params"]["item"];
                    if let Some(item_id) = item["itemId"].as_str() {
                        if let Some(&idx) = by_id.get(item_id) {
                            items[idx] = item.clone();
                        } else {
                            by_id.insert(item_id.to_owned(), items.len());
                            items.push(item.clone());
                        }
                    }
                }
            }
            let Some(next) = page["nextCursor"]
                .as_str()
                .filter(|s| !s.is_empty() && seen.insert((*s).to_owned()))
            else {
                break;
            };
            cursor = Some(next.to_owned());
        }
    }
    Ok(fold_transcript_items(&items, model))
}

fn fold_transcript_items(items: &[Value], model: Option<String>) -> Transcript {
    let mut messages: Vec<Message> = Vec::new();
    let mut pending_work = Work::default();
    let mut agents = Vec::new();
    let mut seen_agents = HashSet::new();

    for item in items {
        let kind = item["kind"].as_str().unwrap_or_default();
        match kind {
            "userMessage" => {
                if item["retracted"] == true {
                    continue;
                }
                if !pending_work.steps.is_empty() || !pending_work.agents.is_empty() {
                    let mut assistant = Message::new(Role::Assistant, String::new());
                    assistant.provider = Some(Provider::Muse);
                    assistant.model = model.clone();
                    assistant.work = std::mem::take(&mut pending_work);
                    messages.push(assistant);
                }
                let text = item["displayText"]
                    .as_str()
                    .or_else(|| item["text"].as_str())
                    .unwrap_or_default();
                let mut msg = Message::new(Role::User, text.to_owned());
                msg.turn_id = item["turnId"].as_str().map(str::to_owned);
                msg.provider = Some(Provider::Muse);
                messages.push(msg);
            }
            "agentMessage" => {
                let text = item["text"].as_str().unwrap_or_default();
                if item["messagePhase"] == "commentary" {
                    let trimmed = text.trim();
                    if !trimmed.is_empty()
                        && let Some(id) = item["itemId"].as_str()
                    {
                        pending_work.steps.push(Step {
                            id: id.to_owned(),
                            kind: StepKind::Note,
                            status: StepStatus::Complete,
                            after: None,
                            text_offset: None,
                            text: cut(trimmed, MAX_STEP_TEXT).to_owned(),
                            exit_code: None,
                            operation: None,
                        });
                    }
                    continue;
                }
                let mut msg = Message::new(Role::Assistant, text.to_owned());
                msg.turn_id = item["turnId"].as_str().map(str::to_owned);
                msg.provider = Some(Provider::Muse);
                msg.model = model.clone();
                msg.work = std::mem::take(&mut pending_work);
                messages.push(msg);
            }
            "reasoning" => {
                if let Some(step) = item_to_step(item) {
                    pending_work.steps.push(step);
                }
            }
            "toolCall" | "userShell" | "webSearch" | "skillRead" => {
                if let Some(step) = item_to_step(item) {
                    pending_work.steps.push(step);
                }
            }
            "subagent" => {
                if let Some(agent) = item_to_agent(item) {
                    if seen_agents.insert(agent.id.clone()) {
                        agents.push(agent.clone());
                    }
                    pending_work.agents.push(agent);
                }
            }
            _ => {}
        }
    }
    if !pending_work.steps.is_empty() || !pending_work.agents.is_empty() {
        let mut msg = Message::new(Role::Assistant, String::new());
        msg.provider = Some(Provider::Muse);
        msg.model = model.clone();
        msg.work = pending_work;
        messages.push(msg);
    }

    Transcript {
        messages,
        agents: (!agents.is_empty()).then_some(agents),
        model,
        ..Transcript::default()
    }
}

fn item_status(item: &Value) -> StepStatus {
    match item["status"].as_str() {
        Some("inProgress") => StepStatus::Running,
        Some("completed") => StepStatus::Complete,
        Some("cancelled") => StepStatus::Interrupted,
        _ => StepStatus::Failed,
    }
}

fn item_to_agent(item: &Value) -> Option<Agent> {
    let id = item["subagentId"]
        .as_str()
        .or_else(|| item["itemId"].as_str())?;
    let status = Some(match item["status"].as_str() {
        Some("inProgress") => AgentStatus::Running,
        Some("completed") => AgentStatus::Complete,
        Some("cancelled") => AgentStatus::Interrupted,
        _ => AgentStatus::Failed,
    });
    Some(Agent::new(
        id,
        item["role"].as_str().or_else(|| item["agentPath"].as_str()),
        item["objective"].as_str().or_else(|| item["fallbackText"].as_str()),
        status,
    ))
}

fn item_to_step(item: &Value) -> Option<Step> {
    let id = item["itemId"].as_str()?;
    let status = item_status(item);
    match item["kind"].as_str()? {
        "reasoning" => {
            let summary = item["summary"]
                .as_array()
                .map(|parts| {
                    parts
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join("\n\n")
                })
                .filter(|s| !s.is_empty())
                .or_else(|| item["text"].as_str().map(str::to_owned))
                .unwrap_or_default();
            Some(Step {
                id: id.to_owned(),
                kind: StepKind::Reasoning,
                status,
                after: None,
                text_offset: None,
                text: cut(&summary, MAX_STEP_TEXT).to_owned(),
                exit_code: None,
                operation: (status == StepStatus::Running).then_some(RunOperation::Thinking),
            })
        }
        "userShell" => {
            let cmd = item["commandText"].as_str().unwrap_or_default();
            let mut text = cut(cmd, 1024).to_owned();
            if let Some(output) = item["visibleOutput"].as_str().filter(|s| !s.is_empty()) {
                text.push('\n');
                text.push_str(cut(output, MAX_STEP_TEXT.saturating_sub(text.len())));
            }
            Some(Step {
                id: id.to_owned(),
                kind: StepKind::Command,
                status,
                after: None,
                text_offset: None,
                text,
                exit_code: item["exitCode"].as_i64(),
                operation: (status == StepStatus::Running)
                    .then(|| RunOperation::for_command(cmd)),
            })
        }
        "toolCall" => {
            let tool = item["tool"].as_str().unwrap_or("tool");
            let is_shell = matches!(tool, "bash" | "shell" | "Bash" | "Shell" | "powershell" | "pwsh");
            let label = match status {
                StepStatus::Running => item["displayLabel"]["active"].as_str(),
                StepStatus::Complete => item["displayLabel"]["done"].as_str(),
                _ => item["displayLabel"]["neutral"].as_str(),
            };
            let title = item["bashTitle"]
                .as_str()
                .or(label)
                .or_else(|| item["statusLine"].as_str())
                .unwrap_or(tool);
            let mut text = cut(title, 1024).to_owned();
            if text == tool
                && let Some(args) = item["args"].as_str().filter(|s| !s.trim().is_empty())
            {
                text.push(' ');
                text.push_str(cut(args, 512.min(MAX_STEP_TEXT.saturating_sub(text.len()))));
            }
            if let Some(output) = item["visibleOutput"].as_str().filter(|s| !s.is_empty()) {
                text.push('\n');
                text.push_str(cut(output, MAX_STEP_TEXT.saturating_sub(text.len())));
            } else if let Some(reason) = item["failureReason"].as_str().filter(|s| !s.is_empty()) {
                text.push('\n');
                text.push_str(cut(reason, MAX_STEP_TEXT.saturating_sub(text.len())));
            }
            let operation = if status == StepStatus::Running {
                Some(classify_tool_operation(tool, item["args"].as_str()))
            } else {
                None
            };
            Some(Step {
                id: id.to_owned(),
                kind: if is_shell {
                    StepKind::Command
                } else {
                    StepKind::Tool
                },
                status,
                after: None,
                text_offset: None,
                text,
                exit_code: item["exitCode"].as_i64(),
                operation,
            })
        }
        "webSearch" => {
            let query = item["query"]
                .as_str()
                .or_else(|| item["url"].as_str())
                .or_else(|| item["fallbackText"].as_str())
                .unwrap_or("Web Search");
            Some(Step {
                id: id.to_owned(),
                kind: StepKind::Tool,
                status,
                after: None,
                text_offset: None,
                text: cut(query, MAX_STEP_TEXT).to_owned(),
                exit_code: None,
                operation: (status == StepStatus::Running).then_some(RunOperation::Searching),
            })
        }
        "skillRead" => {
            let selector = item["selector"]
                .as_str()
                .or_else(|| item["fallbackText"].as_str())
                .unwrap_or("Skill");
            Some(Step {
                id: id.to_owned(),
                kind: StepKind::Tool,
                status,
                after: None,
                text_offset: None,
                text: format!("Skill: {}", cut(selector, 512)),
                exit_code: None,
                operation: (status == StepStatus::Running).then_some(RunOperation::ReadingFiles),
            })
        }
        _ => None,
    }
}

fn classify_tool_operation(tool: &str, args: Option<&str>) -> RunOperation {
    let lower = tool.to_ascii_lowercase();
    if lower.contains("read") || lower.contains("view") || lower.contains("cat") {
        RunOperation::ReadingFiles
    } else if lower.contains("edit") || lower.contains("write") || lower.contains("patch") {
        RunOperation::EditingFiles
    } else if lower.contains("search")
        || lower.contains("grep")
        || lower.contains("glob")
        || lower.contains("find")
        || lower.contains("fetch")
    {
        RunOperation::Searching
    } else if lower.contains("bash") || lower.contains("shell") || lower.contains("exec") {
        if let Some(args) = args
            && let Ok(parsed) = serde_json::from_str::<Value>(args)
            && let Some(cmd) = parsed["command"]
                .as_str()
                .or_else(|| parsed["cmd"].as_str())
        {
            return RunOperation::for_command(cmd);
        }
        RunOperation::RunningCommand
    } else {
        RunOperation::UsingTool
    }
}

fn helper_connection(request: &TurnRequest) -> Option<&crate::orchestration::ToolConnection> {
    if request.materials_only {
        None
    } else {
        request.helper_tools.as_ref()
    }
}

fn mcp_session_config(bridge: &crate::orchestration_bridge::McpBridge) -> Value {
    let mut base = bridge.server_config();
    base["transport"] = json!("stdio");
    base["framing"] = json!("lineDelimitedJson");
    base["toolTimeoutSec"] = json!(65);
    let names: Vec<_> = crate::orchestration_bridge::tool_definitions_for(bridge.role())
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
        .collect();
    if !names.is_empty() {
        base["tools"] = json!(
            names
                .into_iter()
                .map(|name| (name, json!({"automaticYield": false, "toolTimeoutSec": 65})))
                .collect::<serde_json::Map<_, _>>()
        );
    }
    json!({
        "mcpServers": {
            crate::orchestration_bridge::MCP_SERVER_NAME: base
        }
    })
}

fn turn_input_parts(prompt: &str, images: &[attachments::ImageAttachment]) -> Vec<Value> {
    let mut parts = vec![json!({"type": "text", "text": prompt})];
    for image in images {
        parts.push(json!({
            "type": "image",
            "mediaType": image.media_type(),
            "base64Data": image.base64(),
        }));
    }
    parts
}

fn compose_prompt(request: &TurnRequest) -> String {
    let normalized_files;
    let local_files = if cfg!(windows)
        && request
            .local_files
            .iter()
            .any(|file| file.path.starts_with(r"\\?\"))
    {
        normalized_files = request
            .local_files
            .iter()
            .map(|file| attachments::LocalAttachment {
                path: strip_windows_verbatim(Path::new(&file.path))
                    .to_string_lossy()
                    .into_owned(),
                directory: file.directory,
            })
            .collect::<Vec<_>>();
        normalized_files.as_slice()
    } else {
        &request.local_files
    };
    let mut prompt = attachments::with_local_files(&request.prompt, local_files).into_owned();
    if !request.additional_directories.is_empty() {
        let roots = request
            .additional_directories
            .iter()
            .map(|path| strip_windows_verbatim(path).display().to_string())
            .collect::<Vec<_>>();
        prompt = format!(
            "{PROJECT_ROOTS_HEADER}\n{}{HANDOFF_USER_MARKER}{prompt}",
            roots.join("\n")
        );
    }
    if let Some(connection) = helper_connection(request) {
        prompt = format!(
            "[Naro Orchestration]\n{}\n\n---\n\n{prompt}",
            connection.instructions_text()
        );
    }
    prompt
}

fn approval_mode_for(profile: &str) -> &'static str {
    match profile {
        ":unrestricted" => "allowAll",
        ":read-only" => "denyUnmatched",
        _ => "onRequest",
    }
}

pub(super) fn run(
    request: &TurnRequest,
    turn: &Turn<'_>,
    persist_history: bool,
) -> Result<(), String> {
    let helper_bridge = helper_connection(request)
        .map(crate::orchestration_bridge::McpBridge::new)
        .transpose()?;
    let mode = if request.materials_only {
        ":read-only"
    } else {
        request
            .options
            .permission_mode
            .as_deref()
            .unwrap_or(DEFAULT_PERMISSION_MODE)
    };
    let mut host_args: Vec<&str> = Vec::new();
    if request.materials_only {
        host_args.extend(["--disable-sandbox", "--disable-write", "--disable-shell"]);
    } else {
        host_args.push("--trust-workspace");
        if mode == ":unrestricted" {
            host_args.push("--disable-sandbox");
        }
    }
    if !persist_history {
        host_args.push("--no-session-log");
    }

    turn.send(Event::Activity("正在连接 Muse Code".into()));
    let (mut rpc, _init) = connect(&request.cwd, &host_args, turn.cancel)?;

    let cwd = strip_windows_verbatim(&request.cwd);
    let mut session_params = json!({
        "commandId": uuidv7(),
        "workspaceRoot": cwd.as_ref(),
    });
    if persist_history {
        session_params["permissionProfile"] = json!(mode);
    } else {
        session_params["approvalMode"] = json!(approval_mode_for(mode));
    }
    if let Some(model) = request
        .options
        .model
        .as_deref()
        .filter(|id| !id.eq_ignore_ascii_case("default"))
    {
        session_params["modelId"] = json!(model);
    }
    if !request.additional_directories.is_empty() && !request.materials_only {
        let mut roots = vec![cwd.to_string_lossy().into_owned()];
        for dir in &request.additional_directories {
            roots.push(strip_windows_verbatim(dir).to_string_lossy().into_owned());
        }
        session_params["workspaceRoots"] = json!(roots);
    }
    let mut config = if let Some(bridge) = helper_bridge.as_ref() {
        mcp_session_config(bridge)
    } else {
        json!({})
    };
    if request.materials_only {
        config["developerPrompt"] = json!(
            "Use only materials supplied in the host prompt. No tools or external context are available."
        );
    }
    if config.as_object().is_some_and(|m| !m.is_empty()) {
        session_params["config"] = config;
    }

    let method = if let Some(id) = request.session_id.as_deref() {
        if !likely_id(id) {
            return Err("无效的 Muse Code 会话 ID".into());
        }
        turn.send(Event::Activity("正在打开 Muse Code 会话".into()));
        session_params["sessionId"] = json!(id);
        session_params["excludeItems"] = json!(true);
        "session/resume"
    } else {
        turn.send(Event::Activity("正在创建 Muse Code 会话".into()));
        "session/start"
    };

    let mut output = Output {
        ask_approval: !request.materials_only && mode != ":unrestricted",
        allow_naro_orchestration_mcp: helper_bridge.is_some() && !request.materials_only,
        ..Output::default()
    };

    let opened_frame = rpc.request(
        method,
        session_params,
        turn.cancel,
        Some(TURN_SETUP_TIMEOUT),
        Rpc::reject,
    )?;
    let opened = result(opened_frame, method)?;
    let session_obj = &opened["session"];
    let session_id = session_obj["sessionId"]
        .as_str()
        .or(request.session_id.as_deref())
        .filter(|id| likely_id(id))
        .ok_or("Muse Code 未返回有效的会话 ID")?
        .to_owned();
    if let Some(choice) = permission_mode(mode) {
        turn.send(Event::PermissionMode(choice));
    }
    if let Some(model) = reported_model(&session_obj["modelId"]) {
        turn.send(Event::Model(model.to_owned()));
        turn.send(Event::ReportedModel {
            model: model.to_owned(),
            source: "muse.session.modelId".into(),
        });
    }
    let rollout = session_obj["path"]
        .as_str()
        .filter(|p| !p.is_empty())
        .map(PathBuf::from);
    turn.send(Event::Session {
        id: session_id.clone(),
        project_id: None,
        rollout,
    });

    let prompt = compose_prompt(request);
    let mut turn_params = json!({
        "commandId": uuidv7(),
        "sessionId": session_id,
        "input": turn_input_parts(&prompt, turn.images),
    });
    if let Some(effort) = request.options.reasoning_effort.as_deref() {
        turn_params["reasoningEffort"] = json!(effort);
    }

    let turn_reply = rpc.request(
        "turn/start",
        turn_params,
        turn.cancel,
        Some(TURN_SETUP_TIMEOUT),
        |rpc, frame| output.observe(rpc, frame, &session_id, &request.cwd, turn),
    )?;
    let turn_ack = result(turn_reply, "turn/start")?;
    let turn_id = turn_ack["turnId"]
        .as_str()
        .ok_or("Muse Code 未返回轮次 ID")?
        .to_owned();

    let mut steering: Option<SteeringRequest> = None;
    loop {
        if let Err(error) = check_cancel(turn.cancel) {
            let _ = rpc.submit(
                "turn/interrupt",
                json!({"commandId": uuidv7(), "sessionId": session_id, "turnId": turn_id}),
            );
            return Err(error);
        }
        if steering
            .as_ref()
            .is_some_and(|req| Instant::now() >= req.deadline)
        {
            let req = steering.take().unwrap();
            turn.send(Event::Steered {
                id: req.message_id,
                result: Err("等待 Muse Code 确认引导超时。".into()),
            });
        }
        if steering.is_none() {
            if let Some(outcome) = output.complete.take() {
                return outcome;
            }
            if let Some(message) = (turn.next_steering)() {
                let text = attachments::with_local_files(&message.prompt, &message.local_files);
                match rpc.submit(
                    "turn/steer",
                    json!({
                        "commandId": uuidv7(),
                        "sessionId": session_id,
                        "expectedTurnId": turn_id,
                        "input": turn_input_parts(&text, &message.images),
                    }),
                ) {
                    Ok(rpc_id) => {
                        steering = Some(SteeringRequest {
                            rpc_id,
                            message_id: message.id,
                            deadline: Instant::now() + STEERING_TIMEOUT,
                        });
                    }
                    Err(error) => turn.send(Event::Steered {
                        id: message.id,
                        result: Err(error),
                    }),
                }
            }
        }
        match rpc.process.lines.recv_timeout(Duration::from_millis(75)) {
            Ok(Ok(frame))
                if frame.get("method").is_none()
                    && steering
                        .as_ref()
                        .is_some_and(|req| frame["id"] == req.rpc_id) =>
            {
                let req = steering.take().unwrap();
                let steer_res = result(frame, "turn/steer").map(|_| ());
                turn.send(Event::Steered {
                    id: req.message_id,
                    result: steer_res,
                });
            }
            Ok(Ok(frame)) => output.observe(&rpc, frame, &session_id, &request.cwd, turn)?,
            Ok(Err(error)) => return Err(error),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                if let Some(outcome) = output.complete.take() {
                    return outcome;
                }
                return Err("CLI 已断开".into());
            }
        }
    }
}

struct SteeringRequest {
    rpc_id: u32,
    message_id: String,
    deadline: Instant,
}

struct AgentText {
    id: String,
    commentary: bool,
    text: String,
}

#[derive(Default)]
struct Output {
    message: Option<AgentText>,
    reasoning: HashMap<String, BTreeMap<usize, String>>,
    steps: HashMap<String, Step>,
    complete: Option<Result<(), String>>,
    ask_approval: bool,
    allow_naro_orchestration_mcp: bool,
}

impl Output {
    fn observe(
        &mut self,
        rpc: &Rpc,
        frame: Value,
        session_id: &str,
        _cwd: &Path,
        turn: &Turn<'_>,
    ) -> Result<(), String> {
        let params = &frame["params"];
        if frame.get("id").is_some() && frame.get("method").is_none() {
            // Async command acks (approval/decide, userInput/answer) arrive here.
            return Ok(());
        }
        if let Some(target_session) = params["sessionId"].as_str()
            && target_session != session_id
        {
            return rpc.reject(frame);
        }
        match frame["method"].as_str().unwrap_or_default() {
            "item/started" => {
                self.handle_item(&params["item"], false, turn);
            }
            "item/updated" => {
                self.handle_item(&params["item"], false, turn);
            }
            "item/completed" => {
                self.handle_item(&params["item"], true, turn);
            }
            "item/delta" => {
                self.handle_delta(params, turn);
            }
            "session/contextUsage" => {
                turn.send(Event::Context(ContextUsage::new(
                    params["usedTokens"].as_u64(),
                    params["windowTokens"].as_u64(),
                )));
            }
            "session/todoListChanged" => {
                let plan = params["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(96)
                    .filter_map(|item| {
                        let text = item["activeForm"]
                            .as_str()
                            .filter(|_| item["status"] == "inProgress")
                            .or_else(|| item["text"].as_str())?;
                        Some(PlanStep {
                            step: cut(text, MAX_STEP_TEXT).into(),
                            status: item["status"].as_str().unwrap_or("pending").into(),
                        })
                    })
                    .collect();
                turn.send(Event::Plan(plan));
            }
            "session/modelChanged" => {
                if let Some(model) = reported_model(&params["model"]["modelId"]) {
                    turn.send(Event::Model(model.to_owned()));
                    turn.send(Event::ReportedModel {
                        model: model.to_owned(),
                        source: "muse.session.modelChanged".into(),
                    });
                }
            }
            "session/nameChanged" => {
                if let Some(name) = params["name"]
                    .as_str()
                    .map(|s| short(s, 80))
                    .filter(|s| !s.is_empty())
                {
                    turn.send(Event::Title(name));
                }
            }
            "approval/request" if frame.get("id").is_some() => {
                let req_id = frame.get("id").unwrap();
                // MSP requires an immediate RequestReceipt response; the actual decision
                // travels later via client->server `approval/decide`.
                rpc.send(json!({"id": req_id, "result": {}}))?;
                self.handle_approval(rpc, params, session_id, turn)?;
            }
            "approval/resolved" => {
                if let Some(approval_id) = params["approvalId"].as_str() {
                    turn.send(Event::ResolveRequest(json!(approval_id)));
                }
            }
            "userInput/request" if frame.get("id").is_some() => {
                let req_id = frame.get("id").unwrap();
                rpc.send(json!({"id": req_id, "result": {}}))?;
                self.handle_user_input(rpc, params, session_id, turn)?;
            }
            "userInput/settled" => {
                if let Some(uid) = params["userInputId"].as_str() {
                    turn.send(Event::ResolveRequest(json!(uid)));
                }
            }
            "turn/completed" => {
                self.publish_message(turn);
                self.complete = Some(match params["terminal"].as_str() {
                    Some("completed") => Ok(()),
                    Some("cancelled") => Err("已停止".into()),
                    Some("failed") => {
                        if params["error"]["kind"] == "authRequired" {
                            Err(SIGN_IN.into())
                        } else {
                            let msg = params["error"]["message"]
                                .as_str()
                                .or_else(|| params["reason"].as_str())
                                .unwrap_or("Muse Code 执行失败");
                            Err(format!("{LABEL} · {}", short(msg, 220)))
                        }
                    }
                    Some(other) => Err(format!("{LABEL} · {}", short(other, 100))),
                    None => Err("Muse Code 未返回结束状态".into()),
                });
            }
            _ => {
                if frame.get("id").is_some() && frame.get("method").is_some() {
                    rpc.reject(frame)?;
                }
            }
        }
        Ok(())
    }

    fn handle_item(&mut self, item: &Value, completed: bool, turn: &Turn<'_>) {
        let Some(item_id) = item["itemId"].as_str() else {
            return;
        };
        match item["kind"].as_str().unwrap_or_default() {
            "agentMessage" => {
                let commentary = item["messagePhase"] == "commentary";
                let msg = self.agent_text(item_id, commentary, turn);
                if let Some(text) = item["text"].as_str().filter(|t| !t.is_empty()) {
                    msg.text = text.to_owned();
                }
                if completed {
                    self.publish_message(turn);
                }
            }
            "reasoning" => {
                if let Some(parts) = item["summary"].as_array() {
                    let map = self.reasoning.entry(item_id.to_owned()).or_default();
                    for (idx, part) in parts.iter().enumerate() {
                        if let Some(text) = part.as_str() {
                            map.insert(idx, text.to_owned());
                        }
                    }
                }
                if let Some(step) = item_to_step(item) {
                    if completed {
                        self.reasoning.remove(item_id);
                    }
                    turn.send(Event::Step(step));
                }
            }
            "toolCall" | "userShell" | "webSearch" | "skillRead" => {
                if let Some(step) = item_to_step(item) {
                    if completed {
                        self.steps.remove(item_id);
                    } else {
                        self.steps.insert(item_id.to_owned(), step.clone());
                    }
                    turn.send(Event::Step(step));
                }
                if completed
                    && item["patchSummary"].is_object()
                    && let Some(path) = item["args"]
                        .as_str()
                        .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
                        .and_then(|v| {
                            v["file_path"]
                                .as_str()
                                .or_else(|| v["path"].as_str())
                                .map(str::to_owned)
                        })
                {
                    let added = item["patchSummary"]["added"].as_u64().unwrap_or(0) as usize;
                    let removed = item["patchSummary"]["removed"].as_u64().unwrap_or(0) as usize;
                    turn.send(Event::Changes(vec![FileChange {
                        path,
                        added,
                        removed,
                        diff: String::new(),
                        truncated: false,
                    }]));
                }
            }
            "subagent" => {
                if let Some(agent) = item_to_agent(item) {
                    turn.send(Event::Agent(agent));
                }
            }
            _ => {}
        }
    }

    fn handle_delta(&mut self, params: &Value, turn: &Turn<'_>) {
        let (Some(item_id), Some(delta)) = (params["itemId"].as_str(), params["delta"].as_str())
        else {
            return;
        };
        if delta.is_empty() {
            return;
        }
        let field = params["field"].as_str().unwrap_or("text");
        if field == "text" {
            let commentary = self
                .message
                .as_ref()
                .is_some_and(|m| m.id == item_id && m.commentary);
            let msg = self.agent_text(item_id, commentary, turn);
            let limit = if msg.commentary {
                MAX_STEP_TEXT
            } else {
                4 * 1024 * 1024
            };
            let delta = cut(delta, limit.saturating_sub(msg.text.len()));
            msg.text.push_str(delta);
            if msg.commentary {
                msg.emit_note(StepStatus::Running, turn);
            } else {
                turn.send(Event::Draft(delta.to_owned()));
            }
        } else if let Some(index_str) = field.strip_prefix("summary.")
            && let Ok(index) = index_str.parse::<usize>()
        {
            let parts = self.reasoning.entry(item_id.to_owned()).or_default();
            let used: usize = parts.values().map(String::len).sum();
            parts
                .entry(index)
                .or_default()
                .push_str(cut(delta, MAX_STEP_TEXT.saturating_sub(used)));
            let text = parts
                .values()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join("\n\n");
            turn.send(Event::Step(Step {
                id: item_id.to_owned(),
                kind: StepKind::Reasoning,
                status: StepStatus::Running,
                after: None,
                text_offset: None,
                text,
                exit_code: None,
                operation: Some(RunOperation::Thinking),
            }));
        } else if field == "output"
            && let Some(step) = self.steps.get_mut(item_id)
        {
            if !step.text.ends_with('\n') && !step.text.is_empty() && !step.text.contains('\n') {
                step.text.push('\n');
            }
            let chunk = cut(delta, MAX_STEP_TEXT.saturating_sub(step.text.len()));
            if !chunk.is_empty() {
                step.text.push_str(chunk);
                turn.send(Event::Step(step.clone()));
            }
        }
    }

    fn agent_text(&mut self, id: &str, commentary: bool, turn: &Turn<'_>) -> &mut AgentText {
        if self.message.as_ref().is_some_and(|item| item.id != id) {
            self.publish_message(turn);
        }
        let message = self.message.get_or_insert_with(|| AgentText {
            id: id.to_owned(),
            commentary,
            text: String::new(),
        });
        message.commentary |= commentary;
        message
    }

    fn publish_message(&mut self, turn: &Turn<'_>) {
        let Some(message) = self.message.take() else {
            return;
        };
        if message.commentary {
            message.emit_note(StepStatus::Complete, turn);
            turn.send(Event::Answer(String::new()));
        } else {
            turn.send(Event::Answer(message.text));
        }
    }

    fn handle_approval(
        &self,
        rpc: &Rpc,
        params: &Value,
        session_id: &str,
        turn: &Turn<'_>,
    ) -> Result<(), String> {
        let Some(approval_id) = params["approvalId"].as_str() else {
            return Ok(());
        };
        let req_ref = params["currentRequirementId"].clone();
        let choices = params["availableChoices"].as_array();
        let pick_choice = |decisions: &[&str]| -> Option<String> {
            choices?.iter().find_map(|choice| {
                let d = choice["decision"].as_str()?;
                decisions
                    .contains(&d)
                    .then(|| choice["choiceId"].as_str().map(str::to_owned))
                    .flatten()
            })
        };

        // Auto-approve non-browser Naro orchestration bridge calls when active.
        if self.allow_naro_orchestration_mcp
            && let Some(tool_name) = params["toolName"].as_str()
            && let Some(short_name) = tool_name
                .strip_prefix("mcp__naro_orchestration__")
                .or_else(|| tool_name.strip_prefix("naro_orchestration/"))
            && crate::browser_bridge::operation(short_name).is_none()
            && let Some(choice_id) = pick_choice(&["approved", "approvedForSession"])
        {
            return rpc.send(json!({
                "id": format!("approve-{approval_id}"),
                "method": "approval/decide",
                "params": {
                    "approvalId": approval_id,
                    "choiceId": choice_id,
                    "commandId": uuidv7(),
                    "requirementId": req_ref,
                    "sessionId": session_id,
                }
            }));
        }

        if !self.ask_approval {
            if let Some(choice_id) = pick_choice(&["denied", "abort"]) {
                let _ = rpc.send(json!({
                    "id": format!("deny-{approval_id}"),
                    "method": "approval/decide",
                    "params": {
                        "approvalId": approval_id,
                        "choiceId": choice_id,
                        "commandId": uuidv7(),
                        "requirementId": req_ref,
                        "sessionId": session_id,
                    }
                }));
            }
            return Ok(());
        }

        let (title, details) = format_approval(params);
        let options: Vec<(ApprovalOption, Value)> = choices
            .into_iter()
            .flatten()
            .filter_map(|choice| {
                let id = choice["choiceId"].as_str()?;
                let label = choice["label"].as_str().unwrap_or(id);
                let kind = match choice["decision"].as_str().unwrap_or_default() {
                    "approved" => "allow_once",
                    "approvedForSession" | "approvedPolicyAmendment" => "allow_session",
                    "denied" | "deniedPolicyAmendment" => "reject_once",
                    "abort" => "cancel",
                    _ => "other",
                };
                Some((
                    ApprovalOption {
                        id: id.to_owned(),
                        label: label.to_owned(),
                        kind: kind.to_owned(),
                    },
                    json!(id),
                ))
            })
            .collect();

        let writer = rpc.process.writer.clone();
        let aid = approval_id.to_owned();
        let sid = session_id.to_owned();
        let req_clone = req_ref.clone();
        if !turn.native_decision(
            json!(approval_id),
            &title,
            details,
            options,
            move |choice_id| {
                Process::send_to(
                    &writer,
                    json!({
                        "jsonrpc": "2.0",
                        "id": format!("decide-{}", uuidv7()),
                        "method": "approval/decide",
                        "params": {
                            "approvalId": aid,
                            "choiceId": choice_id,
                            "commandId": uuidv7(),
                            "requirementId": req_clone,
                            "sessionId": sid,
                        }
                    }),
                )
            },
        ) && let Some(choice_id) = pick_choice(&["denied", "abort"])
        {
            rpc.send(json!({
                "id": format!("deny-{approval_id}"),
                "method": "approval/decide",
                "params": {
                    "approvalId": approval_id,
                    "choiceId": choice_id,
                    "commandId": uuidv7(),
                    "requirementId": req_ref,
                    "sessionId": session_id,
                }
            }))?;
        }
        Ok(())
    }

    fn handle_user_input(
        &self,
        rpc: &Rpc,
        params: &Value,
        session_id: &str,
        turn: &Turn<'_>,
    ) -> Result<(), String> {
        let Some(user_input_id) = params["userInputId"].as_str() else {
            return Ok(());
        };
        let raw_questions = params["questions"].as_array().cloned().unwrap_or_default();
        let mut questions = Vec::new();
        let mut multi_map: HashMap<String, bool> = HashMap::new();
        let mut option_labels: HashMap<String, HashSet<String>> = HashMap::new();
        for row in &raw_questions {
            let Some(qid) = row["id"].as_str() else {
                continue;
            };
            let Some(text) = row["question"].as_str() else {
                continue;
            };
            let multiple = row["selection"]["mode"] == "multiple";
            multi_map.insert(qid.to_owned(), multiple);
            let mut labels = HashSet::new();
            let options: Vec<QuestionOption> = row["options"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|opt| {
                    let label = opt["label"].as_str()?.to_owned();
                    labels.insert(label.clone());
                    Some(QuestionOption {
                        label,
                        description: opt["description"]
                            .as_str()
                            .unwrap_or_default()
                            .to_owned(),
                    })
                })
                .collect();
            option_labels.insert(qid.to_owned(), labels);
            questions.push(Question {
                id: qid.to_owned(),
                header: row["header"].as_str().unwrap_or_default().to_owned(),
                text: text.to_owned(),
                allow_custom: true,
                options,
                multiple,
                secret: false,
            });
        }
        let writer = rpc.process.writer.clone();
        let uid = user_input_id.to_owned();
        let sid = session_id.to_owned();
        if !turn.ask(json!(user_input_id), questions, move |answers| {
            let formatted: Vec<Value> = answers
                .into_iter()
                .map(|(qid, picked)| {
                    let is_multi = multi_map.get(&qid).copied().unwrap_or(false);
                    let known = option_labels.get(&qid);
                    if is_multi {
                        let matching: Vec<String> = picked
                            .iter()
                            .filter(|v| known.is_some_and(|set| set.contains(*v)))
                            .cloned()
                            .collect();
                        if matching.len() == picked.len() && !matching.is_empty() {
                            json!({"questionId": qid, "selectedLabels": matching})
                        } else {
                            json!({"questionId": qid, "freeText": cut(&picked.join(", "), 500)})
                        }
                    } else if let Some(first) = picked.first() {
                        if known.is_some_and(|set| set.contains(first)) {
                            json!({"questionId": qid, "selectedLabel": first})
                        } else {
                            json!({"questionId": qid, "freeText": cut(first, 500)})
                        }
                    } else {
                        json!({"questionId": qid, "freeText": ""})
                    }
                })
                .collect();
            Process::send_to(
                &writer,
                json!({
                    "jsonrpc": "2.0",
                    "id": format!("answer-{}", uuidv7()),
                    "method": "userInput/answer",
                    "params": {
                        "userInputId": uid,
                        "commandId": uuidv7(),
                        "sessionId": sid,
                        "answers": formatted,
                    }
                }),
            )
        }) {
            rpc.send(json!({
                "id": format!("cancel-input-{user_input_id}"),
                "method": "userInput/cancel",
                "params": {
                    "userInputId": user_input_id,
                    "commandId": uuidv7(),
                    "sessionId": session_id,
                    "reason": "Client cannot display prompt",
                }
            }))?;
        }
        Ok(())
    }
}

impl AgentText {
    fn emit_note(&self, status: StepStatus, turn: &Turn<'_>) {
        let trimmed = self.text.trim();
        if !trimmed.is_empty() {
            turn.send(Event::Step(Step {
                id: self.id.clone(),
                kind: StepKind::Note,
                status,
                after: None,
                text_offset: None,
                text: cut(trimmed, MAX_STEP_TEXT).to_owned(),
                exit_code: None,
                operation: None,
            }));
        }
    }
}

fn format_approval(params: &Value) -> (String, String) {
    let subject = &params["subject"];
    let kind = subject["kind"].as_str().unwrap_or("tool");
    let title = match kind {
        "shell" => "Muse Code 请求执行命令",
        "fileAccess" => "Muse Code 请求访问文件",
        "network" => "Muse Code 请求联网",
        "process" => "Muse Code 请求控制进程",
        "computerUseTakeover" => "Muse Code 请求桌面操作权限",
        _ => "Muse Code 请求工具权限",
    };
    let mut parts = Vec::new();
    if let Some(cmd) = subject["command"].as_str().filter(|s| !s.is_empty()) {
        parts.push(format!("命令\n{cmd}"));
    }
    if let Some(path) = subject["path"].as_str().filter(|s| !s.is_empty()) {
        let access = subject["access"].as_str().unwrap_or_default();
        if access.is_empty() {
            parts.push(format!("路径\n{path}"));
        } else {
            parts.push(format!("文件访问 ({access})\n{path}"));
        }
    }
    if let Some(host) = subject["host"].as_str().filter(|s| !s.is_empty()) {
        parts.push(format!("网络目标\n{host}"));
    }
    if let Some(tool) = params["toolName"].as_str().filter(|s| !s.is_empty()) {
        parts.push(format!("工具\n{tool}"));
    }
    if let Some(args) = params["rawArgs"].as_str().filter(|s| !s.trim().is_empty()) {
        parts.push(format!("参数\n{}", cut(args, 2048)));
    }
    if let Some(reason) = params["reviewerReason"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
    {
        parts.push(format!("原因\n{reason}"));
    }
    (title.to_owned(), parts.join("\n\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uuidv7_sets_version_and_variant_bits() {
        let raw = uuidv7();
        let parsed = uuid::Uuid::parse_str(&raw).unwrap();
        let bytes = parsed.as_bytes();
        assert_eq!(bytes[6] >> 4, 7);
        assert_eq!(bytes[8] >> 6, 2);
    }

    #[test]
    fn model_catalog_parses_efforts_and_default() {
        let catalog = parse_model_catalog(&[
            json!({
                "modelId": "muse-spark-1.3",
                "displayLabel": "Muse Spark 1.3",
                "isDefault": true,
                "isActive": false,
                "variants": ["low", "medium", "high", "ultra"],
                "defaultReasoningEffort": "high",
                "reasoningEffortVariants": [
                    {"tier": "high", "description": "Deep reasoning"}
                ]
            }),
            json!({
                "modelId": "muse-ember-1.0",
                "displayLabel": "Muse Ember 1.0",
                "isDefault": false,
                "isActive": false,
                "variants": []
            }),
        ]);
        assert_eq!(catalog.default_model.as_deref(), Some("muse-spark-1.3"));
        assert_eq!(catalog.models.len(), 2);
        assert_eq!(catalog.models[0].default_reasoning_effort.as_deref(), Some("high"));
        assert_eq!(
            catalog.models[0]
                .reasoning_efforts
                .iter()
                .map(|c| c.id.as_str())
                .collect::<Vec<_>>(),
            ["low", "medium", "high", "ultra"]
        );
    }

    #[test]
    fn quota_parses_window_and_weekly_limits() {
        let quota = parse_quota(&json!({
            "tierName": "Muse Pro",
            "usage": {
                "tier": "pro",
                "observedAtMs": 1796882634000i64,
                "window": {
                    "usedPercent": 25,
                    "windowDurationMins": 300,
                    "resetsAtMs": 1796890000000i64
                },
                "weekly": {
                    "usedPercent": 40,
                    "resetsAtMs": 1797400000000i64
                }
            }
        }))
        .unwrap();
        assert_eq!(quota.limits[0].name, "Muse Pro");
        assert_eq!(quota.limits[0].windows[0].label, "5 小时");
        assert_eq!(quota.limits[0].windows[0].remaining_percent, Some(75));
        assert_eq!(quota.limits[0].windows[0].resets_at, Some(1796890000));
        assert_eq!(quota.limits[0].windows[1].label, "7 天");
        assert_eq!(quota.limits[0].windows[1].remaining_percent, Some(60));
    }

    #[test]
    fn fold_transcript_maps_user_reasoning_tool_and_assistant() {
        let transcript = fold_transcript_items(
            &[
                json!({
                    "itemId": "1",
                    "kind": "userMessage",
                    "turnId": "t1",
                    "text": "check status"
                }),
                json!({
                    "itemId": "2",
                    "kind": "reasoning",
                    "turnId": "t1",
                    "status": "completed",
                    "summary": ["Thinking about git status"]
                }),
                json!({
                    "itemId": "3",
                    "kind": "toolCall",
                    "turnId": "t1",
                    "status": "completed",
                    "tool": "bash",
                    "bashTitle": "Run git status",
                    "visibleOutput": "clean",
                    "exitCode": 0
                }),
                json!({
                    "itemId": "4",
                    "kind": "agentMessage",
                    "messagePhase": "finalAnswer",
                    "turnId": "t1",
                    "status": "completed",
                    "text": "Working tree is clean."
                }),
            ],
            Some("muse-spark-1.3".into()),
        );
        assert_eq!(transcript.messages.len(), 2);
        assert_eq!(transcript.messages[0].role, Role::User);
        assert_eq!(transcript.messages[0].text, "check status");
        assert_eq!(transcript.messages[1].role, Role::Assistant);
        assert_eq!(transcript.messages[1].text, "Working tree is clean.");
        assert_eq!(transcript.messages[1].work.steps.len(), 2);
        assert_eq!(transcript.messages[1].work.steps[0].kind, StepKind::Reasoning);
        assert_eq!(transcript.messages[1].work.steps[1].kind, StepKind::Command);
        assert_eq!(transcript.messages[1].work.steps[1].exit_code, Some(0));
    }

    #[test]
    fn output_observe_streams_deltas_plan_context_and_completion() {
        let cancel = AtomicBool::new(false);
        let events = std::sync::Mutex::new(Vec::new());
        let emit = |event: Event| events.lock().unwrap().push(event);
        let next_steering = || None;
        let turn = Turn {
            cancel: &cancel,
            images: &[],
            emit: &emit,
            next_steering: &next_steering,
        };
        let mut output = Output::default();
        let dir = tempfile::tempdir().unwrap();
        let bin = if cfg!(windows) { "cmd" } else { "sh" };
        let mut cmd = std::process::Command::new(bin);
        if cfg!(windows) {
            cmd.args(["/c", "exit 0"]);
        } else {
            cmd.args(["-c", "exit 0"]);
        }
        let rpc = Rpc {
            process: Process::spawn(&mut cmd, dir.path()).unwrap(),
            next: 0,
            version: true,
            _materials_catalog: None,
        };

        let frames = [
            json!({"method":"item/started","params":{"sessionId":"s1","item":{"itemId":"r1","kind":"reasoning","status":"inProgress","summary":[]}}}),
            json!({"method":"item/delta","params":{"sessionId":"s1","itemId":"r1","field":"summary.0","delta":"Checking..."}}),
            json!({"method":"item/completed","params":{"sessionId":"s1","item":{"itemId":"r1","kind":"reasoning","status":"completed","summary":["Checking..."]}}}),
            json!({"method":"item/started","params":{"sessionId":"s1","item":{"itemId":"m1","kind":"agentMessage","messagePhase":"finalAnswer","status":"inProgress","text":""}}}),
            json!({"method":"item/delta","params":{"sessionId":"s1","itemId":"m1","field":"text","delta":"Hello"}}),
            json!({"method":"item/completed","params":{"sessionId":"s1","item":{"itemId":"m1","kind":"agentMessage","messagePhase":"finalAnswer","status":"completed","text":"Hello world"}}}),
            json!({"method":"session/todoListChanged","params":{"sessionId":"s1","items":[{"text":"Step 1","status":"completed"},{"text":"Step 2","activeForm":"Doing step 2","status":"inProgress"}]}}),
            json!({"method":"session/contextUsage","params":{"sessionId":"s1","usedTokens":1200,"windowTokens":200000}}),
            json!({"method":"turn/completed","params":{"sessionId":"s1","terminal":"completed"}}),
        ];
        for frame in frames {
            output.observe(&rpc, frame, "s1", dir.path(), &turn).unwrap();
        }
        assert!(matches!(output.complete, Some(Ok(()))));
        let recorded = events.lock().unwrap();
        assert!(recorded.iter().any(|e| matches!(e, Event::Draft(t) if t == "Hello")));
        assert!(recorded.iter().any(|e| matches!(e, Event::Answer(t) if t == "Hello world")));
        assert!(recorded.iter().any(|e| matches!(e, Event::Plan(p) if p.len() == 2 && p[1].step == "Doing step 2")));
        assert!(recorded.iter().any(|e| matches!(e, Event::Context(c) if c.used == Some(1200) && c.limit == Some(200000))));
    }

    #[test]
    #[ignore = "requires local muse CLI installation"]
    fn live_muse_serve_cli_detection_and_handshake() {
        let path = detected_cli_path(Provider::Muse).expect("muse CLI should be detected");
        assert!(path.is_file(), "detected muse CLI should exist: {path:?}");
        ensure_cli_available(Provider::Muse).expect("muse CLI should be available");
        let cancel = AtomicBool::new(false);
        let (mut rpc, init) = connect(&current_workspace(), &["--no-session-log"], &cancel)
            .expect("muse serve initialize handshake should succeed");
        assert_eq!(init["serverInfo"]["name"], "muse");
        let list = rpc
            .request("session/list", json!({"limit": 1}), &cancel, Some(CONTROL_TIMEOUT), Rpc::reject)
            .and_then(|frame| result(frame, "session/list"))
            .expect("session/list should succeed");
        assert!(list["sessions"].is_array());
    }
}
