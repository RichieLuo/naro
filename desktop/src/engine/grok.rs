//! Grok Build's Agent Client Protocol over `grok agent stdio`.
use super::acp::{cancel_permission, native_tool_step, prompt_blocks, update_tool_details};
use super::attachments::{HistoryImage, InlineImage, MAX_ENCODED_IMAGE_BYTES, UserAttachment};
use super::work::{ContextUsage, PlanStep, Step, StepStatus};
use super::*;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

const CONTROL_TIMEOUT: Duration = Duration::from_secs(18);
const AUTH_REQUIRED: &str = "Grok Build 需要登录。请在电脑终端运行 grok login。";

fn connect(cwd: &Path, cancel: &AtomicBool) -> Result<(Rpc, Value), String> {
    let mut rpc = Rpc::start(
        Provider::Grok,
        cwd,
        &["--no-auto-update", "agent", "stdio"],
        true,
    )?;
    let initialize = rpc.control(
        "initialize",
        json!({
            "protocolVersion": 1,
            "clientInfo": {"name": "Naro", "version": env!("CARGO_PKG_VERSION")},
            "clientCapabilities": {}
        }),
        cancel,
    )?;
    if initialize["protocolVersion"] != 1 {
        return Err("Grok Build 的 ACP 版本不兼容".into());
    }
    Ok((rpc, initialize))
}

fn result(frame: Value, method: &str) -> Result<Value, String> {
    if frame["error"]["code"] == -32000
        && frame["error"]["message"]
            .as_str()
            .is_some_and(|message| message.to_ascii_lowercase().contains("auth"))
    {
        return Err(AUTH_REQUIRED.into());
    }
    rpc_result(frame, method)
}

pub fn home() -> PathBuf {
    std::env::var_os("GROK_HOME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| current_workspace().join(".grok"))
}

pub(super) fn inventory() -> Result<Inventory, String> {
    let cancel = AtomicBool::new(false);
    let (mut rpc, _) = connect(&current_workspace(), &cancel)?;
    let mut inventory = Inventory::default();
    let mut cursor = None::<String>;
    let mut cursors = HashSet::new();
    let mut ids = HashSet::new();
    for _ in 0..20 {
        let params = cursor
            .as_ref()
            .map_or_else(|| json!({}), |cursor| json!({"cursor":cursor}));
        let page = rpc.control("session/list", params, &cancel)?;
        let rows = page["sessions"]
            .as_array()
            .ok_or("Grok Build 会话列表格式无效")?;
        inventory.sessions.extend(rows.iter().filter_map(|row| {
            let id = row["sessionId"].as_str().filter(|id| likely_id(id))?;
            let cwd = PathBuf::from(row["cwd"].as_str()?);
            if !cwd.is_absolute() || !cwd.is_dir() || !ids.insert(id.to_owned()) {
                return None;
            }
            let title = row["title"].as_str().map(|title| short(title, 150));
            Some(Session {
                provider: Provider::Grok,
                id: id.into(),
                title: title
                    .filter(|title| !title.is_empty())
                    .unwrap_or_else(|| "Grok Build 会话".into()),
                named: false,
                cwd,
                project_id: None,
                model: reported_model(&row["_meta"]["x.ai/session"]["modelId"]).map(str::to_owned),
                updated: quota_reset(&row["updatedAt"]).unwrap_or_default(),
                preview: None,
                rollout: None,
                conversation_id: None,
                active_provider: None,
                linked_providers: Vec::new(),
                bindings: BTreeMap::new(),
                worktree: None,
            })
        }));
        cursor = page["nextCursor"]
            .as_str()
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
        let Some(next) = cursor.as_ref() else {
            return Ok(inventory);
        };
        if !cursors.insert(next.clone()) {
            break;
        }
    }
    inventory.warning = Some("仅载入近期 Grok Build 会话。".into());
    Ok(inventory)
}

pub(super) fn permission_mode(id: &str) -> Option<PermissionChoice> {
    match id {
        "default" => Some(PermissionChoice::new(
            id,
            "请求批准",
            "按 Grok Build 权限规则执行，需要授权时在 Naro 中审批。",
        )),
        "plan" => Some(PermissionChoice::new(
            id,
            "计划模式",
            "由 Grok Build 在计划模式下分析工作区和提出方案。",
        )),
        "bypassPermissions" => Some(PermissionChoice::new(
            id,
            "完全访问",
            "Grok Build 自动批准需要审批的工具操作。",
        )),
        _ => None,
    }
}

pub(super) fn models() -> Result<ModelCatalog, String> {
    let cancel = AtomicBool::new(false);
    let (mut rpc, initialize) = connect(&current_workspace(), &cancel)?;
    let mut catalog = model_catalog(&initialize["_meta"]["modelState"]);
    if catalog.models.is_empty() {
        if initialize["_meta"]
            .get("defaultAuthMethodId")
            .is_some_and(Value::is_null)
        {
            return Err(AUTH_REQUIRED.into());
        }
        // The unified CLI can advertise only Auto until it scopes the catalog to a session.
        let scratch = tempfile::tempdir().map_err(|_| "无法读取 Grok Build 模型列表")?;
        let frame = rpc.request(
            "session/new",
            session_params(scratch.path(), None),
            &cancel,
            Some(CONTROL_TIMEOUT),
            Rpc::reject,
        )?;
        let session = result(frame, "session/new")?;
        catalog = model_catalog(&session["models"]);
        if let Some(id) = session["sessionId"].as_str()
            && initialize["agentCapabilities"]["sessionCapabilities"]["close"].is_object()
        {
            let _ = rpc.request(
                "session/close",
                json!({"sessionId":id}),
                &cancel,
                Some(Duration::from_secs(1)),
                Rpc::reject,
            );
        }
    }
    if catalog.models.is_empty() {
        return Err("Grok Build 未提供模型列表，请刷新后重试。".into());
    }
    Ok(catalog)
}

fn model_catalog(state: &Value) -> ModelCatalog {
    let models = state["availableModels"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let id = reported_model(&row["modelId"])?;
            let meta = &row["_meta"];
            let mut default_reasoning_effort = None;
            let mut seen = HashSet::new();
            let reasoning_efforts: Vec<_> = meta["reasoningEfforts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|choice| {
                    let id = choice["id"].as_str()?;
                    if !likely_id(id) || !seen.insert(id) {
                        return None;
                    }
                    if choice["default"] == true {
                        default_reasoning_effort = Some(id.to_owned());
                    }
                    Some(ReasoningChoice::from(id))
                })
                .collect();
            if default_reasoning_effort.is_none() {
                default_reasoning_effort = meta["reasoningEffort"]
                    .as_str()
                    .filter(|id| reasoning_efforts.iter().any(|effort| effort.id == *id))
                    .map(str::to_owned);
            }
            Some(Model {
                id: id.into(),
                label: row["name"].as_str().unwrap_or(id).into(),
                reasoning_efforts,
                default_reasoning_effort,
                fast_mode: false,
                default_fast_mode: None,
            })
        })
        .collect();
    let mut catalog = ModelCatalog {
        default_model: reported_model(&state["currentModelId"]).map(str::to_owned),
        models,
        permission_modes: ["default", "plan", "bypassPermissions"]
            .into_iter()
            .filter_map(permission_mode)
            .collect(),
        default_permission_mode: Some("default"),
        ..ModelCatalog::default()
    };
    catalog.sort_grok_efforts();
    catalog
}

fn supports_effort(config: &Value, initial_models: &Value, model: &str, effort: &str) -> bool {
    let advertised = |row: &Value| row["modelId"] == model;
    let session_model = config["models"]["availableModels"]
        .as_array()
        .and_then(|models| models.iter().find(|row| advertised(row)));
    let row = session_model.or_else(|| {
        initial_models["availableModels"]
            .as_array()
            .and_then(|models| models.iter().find(|row| advertised(row)))
    });
    row.and_then(|row| row["_meta"]["reasoningEfforts"].as_array())
        .is_some_and(|choices| choices.iter().any(|choice| choice["id"] == effort))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_usage_reports_remaining_quota_with_the_native_reset() {
        let report = account_quota(&json!({
            "status":"ok", "plan":"Free", "period":null, "usedPercent":4.5,
            "resetsAt":"2027-01-07T03:50:10Z", "payAsYouGo":{"mode":"disabled"}
        }))
        .unwrap();
        let limit = &report.limits[0];
        assert_eq!(limit.name, "Free");
        assert_eq!(limit.windows[0].remaining_percent, Some(96));
        assert_eq!(limit.windows[0].resets_at, Some(1799293810));
        assert!(report.credit_balance.is_none());
    }

    #[test]
    fn missing_or_unavailable_usage_does_not_replace_cached_quota() {
        assert!(account_quota(&json!({"status":"ok", "usedPercent":null})).is_err());
        assert!(account_quota(&json!({"status":"unavailable", "usedPercent":0})).is_err());
    }

    #[test]
    fn stale_effort_cannot_override_session_model_capabilities() {
        let supported_model = json!({"modelId":"grok-4.7", "_meta":{
            "reasoningEfforts":[{"id":"low"},{"id":"high"}]
        }});
        let initial = json!({"availableModels":[supported_model.clone()]});
        let unified = json!({"models":{"availableModels":[{"modelId":"grok-4.7"}]}});
        let legacy = json!({"models":{"availableModels":[supported_model]}});
        assert!(!supports_effort(&unified, &initial, "grok-4.7", "low"));
        assert!(supports_effort(&legacy, &initial, "grok-4.7", "low"));
        assert!(!supports_effort(&legacy, &initial, "grok-4.7", "medium"));
    }

    #[test]
    fn catalog_orders_slider_from_low_to_high_and_preserves_default() {
        let catalog = model_catalog(&json!({"availableModels":[{
            "modelId":"grok-4.7","_meta":{"reasoningEfforts":[
                {"id":"xhigh"},{"id":"high","default":true},{"id":"medium"},{"id":"low"}
            ]}
        }]}));
        let model = &catalog.models[0];
        let ids: Vec<_> = model
            .reasoning_efforts
            .iter()
            .map(|choice| choice.id.as_str())
            .collect();
        assert_eq!(ids, ["low", "medium", "high", "xhigh"]);
        assert_eq!(model.default_reasoning_effort.as_deref(), Some("high"));
    }
}

pub(super) fn quota() -> Result<Quota, String> {
    let mut command = process::cli_command(Provider::Grok)?;
    command.args(["--no-auto-update", "usage", "--json"]);
    let usage = Process::json_output(&mut command, &current_workspace(), CONTROL_TIMEOUT)
        .map_err(|_| "无法读取 Grok Build 账号额度。请确认统一版 CLI 已登录且能联网。")?;
    account_quota(&usage)
}

fn account_quota(usage: &Value) -> Result<Quota, String> {
    let used = usage["usedPercent"]
        .as_f64()
        .filter(|used| used.is_finite() && *used >= 0.0)
        .filter(|_| usage["status"] == "ok")
        .ok_or("Grok Build 当前未返回可显示的套餐额度。")?;
    let name = usage["plan"]
        .as_str()
        .map(|plan| short(plan, 80))
        .filter(|plan| !plan.is_empty())
        .unwrap_or_else(|| "Grok Build".into());
    let label = match usage["period"].as_str() {
        Some("weekly") => "7 天",
        Some("monthly") => "每月额度",
        _ => "套餐额度",
    };
    Ok(Quota {
        limits: vec![QuotaLimit {
            name,
            windows: vec![QuotaWindow {
                label: label.into(),
                remaining_percent: Some((100.0 - used.min(100.0)).round() as u8),
                remaining_amount: None,
                resets_at: quota_reset(&usage["resetsAt"]),
            }],
        }],
        ..Quota::default()
    })
}

pub(super) fn generate_structured_with_usage(
    model: Option<&str>,
    instructions: &str,
    schema: Value,
    prompt: &str,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<classify::StructuredOutput, String> {
    use std::io::Write;

    let scratch = tempfile::tempdir().map_err(|_| "无法创建 Grok Build 分类工作目录")?;
    let mut input = tempfile::NamedTempFile::new_in(scratch.path())
        .map_err(|_| "无法写入 Grok Build 分类输入")?;
    write!(input, "{instructions}\n\n{prompt}").map_err(|_| "无法写入 Grok Build 分类输入")?;
    let mut command = process::cli_command(Provider::Grok)?;
    command
        .args([
            "--no-auto-update",
            "--no-memory",
            "--no-subagents",
            "--disable-web-search",
            "--permission-mode",
            "dontAsk",
            "--tools",
            "read_file",
            "--deny",
            "Read",
            "--deny",
            "MCPTool(*)",
            "--sandbox",
            "enabled",
            "--max-turns",
            "1",
            "--output-format",
            "stream-json",
            "--json-schema",
            &schema.to_string(),
            "--prompt-file",
        ])
        .arg(input.path());
    if let Some(model) = model {
        command.args(["--model", model]);
    }
    let process = Process::spawn(&mut command, scratch.path())?;
    let deadline = Instant::now() + timeout;
    loop {
        let mut frame = receive(&process, cancel, Some(deadline))?;
        if frame["type"] != "result" {
            continue;
        }
        if frame["is_error"] == true {
            return Err("Grok Build 分类失败。请确认 CLI 已登录且模型可用。".into());
        }
        let value = frame["structured_output"].take();
        if !value.is_object() {
            return Err("Grok Build 未返回有效的分类结果".into());
        }
        let usage = &frame["usage"];
        let input_tokens = usage["input_tokens"].as_u64().map(|input| {
            input
                .saturating_add(
                    usage["cache_read_input_tokens"]
                        .as_u64()
                        .unwrap_or_default(),
                )
                .saturating_add(
                    usage["cache_creation_input_tokens"]
                        .as_u64()
                        .unwrap_or_default(),
                )
        });
        let output_tokens = usage["output_tokens"].as_u64();
        let usage = crate::routing::ClassifierUsage {
            input_tokens,
            output_tokens,
            total_tokens: input_tokens
                .zip(output_tokens)
                .map(|(input, output)| input.saturating_add(output)),
        };
        return Ok(classify::StructuredOutput {
            value,
            usage: (!usage.is_empty()).then_some(usage),
        });
    }
}

fn session_params(cwd: &Path, id: Option<&str>) -> Value {
    let mut params = json!({"cwd":cwd,"mcpServers":[]});
    if let Some(id) = id {
        params["sessionId"] = json!(id);
    }
    params
}

fn current_model(config: &Value) -> Option<&str> {
    config_value(config, "model").or_else(|| reported_model(&config["models"]["currentModelId"]))
}

fn config_value<'a>(config: &'a Value, category: &str) -> Option<&'a str> {
    let option = config["configOptions"]
        .as_array()?
        .iter()
        .find(|option| option["category"] == category)?;
    reported_model(&option["currentValue"])
        .or_else(|| reported_model(&option["currentValue"]["value"]))
}

pub(super) fn transcript(session: &Session) -> Result<Transcript, String> {
    let cancel = AtomicBool::new(false);
    let (mut rpc, _) = connect(&session.cwd, &cancel)?;
    let mut messages = Vec::<Message>::new();
    let mut updates = Updates::default();
    let mut image_budget = MAX_ENCODED_IMAGE_BYTES;
    let mut text_budget = 8 * 1024 * 1024;
    let mut truncated = false;
    let mut prompt_index = None;
    let frame = rpc.request(
        "session/load",
        session_params(&session.cwd, Some(&session.id)),
        &cancel,
        Some(CONTROL_TIMEOUT),
        |rpc, frame| {
            if let Some(update) = session_update(&frame, &session.id) {
                let content = &update["content"];
                match update["sessionUpdate"].as_str() {
                    Some("user_message_chunk") => {
                        let index = update["_meta"]["promptIndex"].as_u64();
                        if index.zip(prompt_index).is_some_and(|(new, old)| new != old)
                            && messages
                                .last()
                                .is_some_and(|message| message.role == Role::User)
                        {
                            let mut message = Message::new(Role::User, String::new());
                            message.provider = Some(Provider::Grok);
                            messages.push(message);
                        }
                        prompt_index = index.or(prompt_index);
                        let message = last_message(&mut messages, Role::User);
                        if content["type"] == "image" && message.attachments.len() < 16 {
                            let image = content["mimeType"]
                                .as_str()
                                .zip(content["data"].as_str())
                                .and_then(|(mime, data)| {
                                    InlineImage::from_base64(mime, data, &mut image_budget)
                                })
                                .map(HistoryImage::Inline);
                            message.attachments.push(UserAttachment {
                                name: format!("图片 {}", message.attachments.len() + 1),
                                image,
                            });
                        } else if content["type"] == "text"
                            && let Some(text) = content["text"].as_str()
                        {
                            append_bounded(
                                &mut message.text,
                                text,
                                &mut text_budget,
                                &mut truncated,
                            );
                        }
                        if let Some(model) = reported_model(&update["_meta"]["modelId"]) {
                            message.model = Some(model.into());
                        }
                    }
                    _ if text_budget > 0 => {
                        updates.observe(update, &mut |event| {
                            let message = last_message(&mut messages, Role::Assistant);
                            match event {
                                Event::Text(text) => append_bounded(
                                    &mut message.text,
                                    &text,
                                    &mut text_budget,
                                    &mut truncated,
                                ),
                                Event::Step(mut step) => {
                                    step.text_offset = Some(message.text.chars().count());
                                    let allowance = message
                                        .work
                                        .steps
                                        .iter()
                                        .find(|old| old.id == step.id)
                                        .map_or(0, |old| old.text.len());
                                    step.text.truncate(
                                        cut(&step.text, text_budget.saturating_add(allowance))
                                            .len(),
                                    );
                                    text_budget = text_budget
                                        .saturating_sub(step.text.len().saturating_sub(allowance));
                                    message.work.record(step);
                                }
                                Event::Plan(plan) => message.work.plan = plan,
                                Event::Context(context) => message.work.context = Some(context),
                                _ => {}
                            }
                        });
                    }
                    _ => truncated = true,
                }
            }
            rpc.reject(frame)
        },
    )?;
    let config = result(frame, "session/load")?;
    for message in &mut messages {
        message.restore_local_files();
    }
    Ok(Transcript {
        messages,
        model: current_model(&config).map(str::to_owned),
        reasoning_effort: config_value(&config, "thought_level").map(str::to_owned),
        warning: truncated.then(|| "Grok Build 会话历史较长，已截断显示。".into()),
        ..Transcript::default()
    })
}

fn append_bounded(output: &mut String, text: &str, budget: &mut usize, truncated: &mut bool) {
    let visible = cut(text, *budget);
    *budget -= visible.len();
    *truncated |= visible.len() != text.len();
    output.push_str(visible);
}

fn last_message(messages: &mut Vec<Message>, role: Role) -> &mut Message {
    if messages.last().is_none_or(|message| message.role != role) {
        let mut message = Message::new(role, String::new());
        message.provider = Some(Provider::Grok);
        if role == Role::Assistant {
            message.model = messages.last().and_then(|user| user.model.clone());
        }
        messages.push(message);
    }
    messages.last_mut().unwrap()
}

pub(super) fn run(request: &TurnRequest, turn: &Turn<'_>) -> Result<(), String> {
    let (mut rpc, initialize) = connect(&request.cwd, turn.cancel)?;
    let bridge = request
        .helper_tools
        .as_ref()
        .map(crate::orchestration_bridge::McpBridge::new)
        .transpose()?;
    let mut params = session_params(&request.cwd, request.session_id.as_deref());
    if let Some(bridge) = &bridge {
        params["mcpServers"] = json!([bridge.acp_config()]);
    }
    let mode = request
        .options
        .permission_mode
        .as_deref()
        .unwrap_or("default");
    params["_meta"] = json!({"yoloMode":mode == "bypassPermissions", "autoMode":false});
    if request.session_id.is_none()
        && let Some(agent) = request.agent.as_deref()
    {
        params["_meta"]["agentProfile"] = json!(agent);
    }
    let mut method = if request.session_id.is_none() {
        "session/new"
    } else if initialize["agentCapabilities"]["sessionCapabilities"]["resume"].is_object() {
        "session/resume"
    } else {
        "session/load"
    };
    let mut frame = rpc.request(
        method,
        params.clone(),
        turn.cancel,
        Some(CONTROL_TIMEOUT),
        Rpc::reject,
    )?;
    if method == "session/resume" && frame["error"]["code"] == -32601 {
        method = "session/load";
        frame = rpc.request(
            method,
            params,
            turn.cancel,
            Some(CONTROL_TIMEOUT),
            Rpc::reject,
        )?;
    }
    let config = result(frame, method)?;
    let session = config["sessionId"]
        .as_str()
        .or_else(|| config["_meta"]["sessionId"].as_str())
        .or(request.session_id.as_deref())
        .filter(|id| likely_id(id))
        .ok_or("Grok Build 未返回有效的会话 ID")?;
    if request
        .session_id
        .as_deref()
        .is_some_and(|id| id != session)
    {
        return Err("Grok Build 返回了不同的会话，发送已取消".into());
    }
    turn.send(Event::Session {
        id: session.into(),
        project_id: None,
        rollout: None,
    });
    if mode == "plan" {
        rpc.control(
            "session/set_mode",
            json!({"sessionId":session,"modeId":"plan"}),
            turn.cancel,
        )?;
    }
    if let Some(mode) = permission_mode(mode) {
        turn.send(Event::PermissionMode(mode));
    }

    let current = current_model(&config);
    let model = request
        .options
        .model
        .as_deref()
        .filter(|model| !model.eq_ignore_ascii_case("default"));
    if let Some(model) = model.or(current) {
        let effort = request
            .options
            .reasoning_effort
            .as_deref()
            .filter(|effort| {
                supports_effort(&config, &initialize["_meta"]["modelState"], model, effort)
            });
        if Some(model) != current || effort.is_some() {
            let mut params = json!({"sessionId":session,"modelId":model});
            if let Some(effort) = effort {
                params["_meta"] = json!({"reasoningEffort":effort});
            }
            let applied = rpc.control("session/set_model", params, turn.cancel)?;
            if let Some(error) = applied["_meta"]["model"].get("Err") {
                let detail = error.as_str().unwrap_or("此会话无法切换到所选模型");
                return Err(format!("Grok Build · {}", short(detail, 180)));
            }
            if let Some(model) = reported_model(&applied["_meta"]["model"]["Ok"]) {
                emit_model(turn, model, "grok.acp.set_model._meta.model");
            } else {
                turn.send(Event::Model(model.into()));
            }
        } else {
            emit_model(turn, model, "grok.acp.session.models.currentModelId");
        }
    }

    let mut prompt =
        attachments::with_local_files(&request.prompt, &request.local_files).into_owned();
    if !request.additional_directories.is_empty() {
        let roots = request
            .additional_directories
            .iter()
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>();
        prompt = format!(
            "{PROJECT_ROOTS_HEADER}\n{}{HANDOFF_USER_MARKER}{prompt}",
            roots.join("\n")
        );
    }
    if let Some(connection) = request.helper_tools.as_ref() {
        prompt = format!(
            "[Naro Orchestration]\n{}\n\n---\n\n{prompt}",
            connection.instructions_text()
        );
    }
    let request_id = rpc.submit(
        "session/prompt",
        json!({"sessionId":session,"prompt":prompt_blocks(&prompt, turn.images)}),
    )?;
    let mut updates = Updates::default();
    let pending = Arc::new(Mutex::new(HashSet::new()));
    let completion = loop {
        let frame = match receive(&rpc.process, turn.cancel, None) {
            Ok(frame) => frame,
            Err(error) => break Err(error),
        };
        if frame["id"] == request_id && frame.get("method").is_none() {
            break result(frame, "session/prompt");
        }
        if let Err(error) = observe(&rpc, frame, session, turn, &mut updates, &pending) {
            break Err(error);
        }
    };
    if turn.cancel.load(Ordering::Acquire) {
        let _ = rpc.send(json!({"method":"session/cancel","params":{"sessionId":session}}));
        for id in std::mem::take(&mut *pending.lock().unwrap()) {
            let _ = cancel_permission(&rpc, &id);
        }
        // Let Grok cancel the running tools and persist the interrupted turn before killing it.
        let cancel = AtomicBool::new(false);
        let until = Instant::now() + Duration::from_secs(1);
        while let Ok(frame) = receive(&rpc.process, &cancel, Some(until)) {
            if frame["id"] == request_id && frame.get("method").is_none() {
                break;
            }
        }
        return Err("已停止".into());
    }
    pending.lock().unwrap().clear();
    updates.finish_thought(&mut |event| turn.send(event));
    let completion = completion?;
    if let Some(model) = reported_model(&completion["_meta"]["modelId"]) {
        emit_model(turn, model, "grok.acp.prompt._meta.modelId");
    }
    match completion["stopReason"].as_str() {
        Some("end_turn") => Ok(()),
        Some("cancelled") => Err("Grok Build 已停止".into()),
        Some(reason) => Err(format!("Grok Build · {}", short(reason, 120))),
        None => Err("Grok Build 未返回结束原因".into()),
    }
}

fn emit_model(turn: &Turn<'_>, model: &str, source: &str) {
    turn.send(Event::Model(model.into()));
    turn.send(Event::ReportedModel {
        model: model.into(),
        source: source.into(),
    });
}

fn session_update<'a>(frame: &'a Value, session: &str) -> Option<&'a Value> {
    let params = &frame["params"];
    (params["sessionId"] == session
        && matches!(
            frame["method"].as_str(),
            Some("session/update" | "_x.ai/session/update" | "_x.ai/session_notification")
        ))
    .then_some(&params["update"])
}

fn observe(
    rpc: &Rpc,
    frame: Value,
    session: &str,
    turn: &Turn<'_>,
    updates: &mut Updates,
    pending: &Arc<Mutex<HashSet<Value>>>,
) -> Result<(), String> {
    if let Some(update) = session_update(&frame, session) {
        if frame["params"]["_meta"]["isReplay"] != true {
            updates.observe(update, &mut |event| turn.send(event));
        }
        return Ok(());
    }
    let params = &frame["params"];
    if frame["method"] == "session/request_permission"
        && params["sessionId"] == session
        && let Some(id) = frame.get("id")
    {
        if !pending.lock().unwrap().insert(id.clone()) {
            return Ok(());
        }
        let call = &params["toolCall"];
        let details = call["toolCallId"]
            .as_str()
            .and_then(|id| updates.tools.get(id))
            .cloned()
            .unwrap_or_default();
        let mut details = details;
        update_tool_details(&mut details, call);
        let choices = params["options"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|choice| {
                let id = choice["optionId"].as_str()?;
                Some((
                    ApprovalOption {
                        id: id.into(),
                        label: choice["name"].as_str().unwrap_or(id).into(),
                        kind: choice["kind"].as_str().unwrap_or_default().into(),
                    },
                    json!(id),
                ))
            })
            .collect();
        let writer = rpc.process.writer.clone();
        let response_id = id.clone();
        let active = Arc::clone(pending);
        if !turn.native_decision(
            id.clone(),
            details["title"].as_str().unwrap_or("Grok Build 操作"),
            serde_json::to_string_pretty(&details).unwrap_or_default(),
            choices,
            move |option| {
                let mut active = active.lock().unwrap();
                if !active.contains(&response_id) {
                    return Err("CLI 已结束这次请求".into());
                }
                Process::send_to(
                    &writer,
                    json!({"jsonrpc":"2.0","id":response_id,"result":{
                        "outcome":{"outcome":"selected","optionId":option}
                    }}),
                )?;
                active.remove(&response_id);
                Ok(())
            },
        ) {
            pending.lock().unwrap().remove(id);
            cancel_permission(rpc, id)?;
        }
        return Ok(());
    }
    rpc.reject(frame)
}

#[derive(Default)]
struct Updates {
    tools: HashMap<String, Value>,
    thought: Option<Step>,
}

impl Updates {
    fn finish_thought(&mut self, emit: &mut dyn FnMut(Event)) {
        if let Some(mut step) = self.thought.take() {
            step.status = StepStatus::Complete;
            emit(Event::Step(step));
        }
    }

    fn observe(&mut self, update: &Value, emit: &mut dyn FnMut(Event)) {
        let text = update["content"]["text"].as_str().unwrap_or_default();
        match update["sessionUpdate"].as_str() {
            Some("agent_thought_chunk") if !text.is_empty() => {
                let step = self.thought.get_or_insert_with(|| {
                    Step::thinking(
                        format!("grok-thought-{}", uuid::Uuid::new_v4()),
                        StepStatus::Running,
                        "",
                    )
                });
                step.text.push_str(cut(
                    text,
                    work::MAX_STEP_TEXT.saturating_sub(step.text.len()),
                ));
                emit(Event::Step(step.clone()));
            }
            Some("agent_message_chunk") if !text.is_empty() => {
                self.finish_thought(emit);
                emit(Event::Text(text.into()));
            }
            Some("tool_call" | "tool_call_update") => {
                self.finish_thought(emit);
                let Some(id) = update["toolCallId"]
                    .as_str()
                    .filter(|id| !id.is_empty() && id.len() <= 256)
                else {
                    return;
                };
                if self.tools.len() >= 128 && !self.tools.contains_key(id) {
                    return;
                }
                let details = self.tools.entry(id.into()).or_default();
                update_tool_details(details, update);
                let status = match update["status"].as_str() {
                    Some("completed") => StepStatus::Complete,
                    Some("failed") => StepStatus::Failed,
                    _ => StepStatus::Running,
                };
                let step = native_tool_step(id, details, status);
                if !step.text.is_empty() || step.exit_code.is_some() {
                    emit(Event::Step(step));
                }
                if status != StepStatus::Running {
                    self.tools.remove(id);
                }
            }
            Some("plan") => emit(Event::Plan(
                update["entries"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(64)
                    .filter_map(|entry| {
                        Some(PlanStep {
                            step: cut(entry["content"].as_str()?, 4096).into(),
                            status: entry["status"].as_str()?.into(),
                        })
                    })
                    .collect(),
            )),
            Some("usage_update") => emit(Event::Context(ContextUsage::new(
                update["used"].as_u64(),
                update["size"].as_u64(),
            ))),
            Some("turn_completed") => self.finish_thought(emit),
            _ => {}
        }
    }
}
