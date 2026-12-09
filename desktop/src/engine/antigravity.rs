mod cache;

use super::acp::{cancel_permission, native_tool_step, prompt_blocks, update_tool_details};

use super::attachments::{HistoryImage, InlineImage, MAX_ENCODED_IMAGE_BYTES, UserAttachment};
use super::work::{Agent, AgentStatus, MAX_STEP_TEXT, Step, StepStatus};
use super::*;
use similar::{DiffTag, TextDiff};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

const CONTROL: Duration = Duration::from_secs(18);
const TURBO_PERMISSION_MODE: &str = "turbo";

fn turbo_permission_choice() -> PermissionChoice {
    PermissionChoice::new(
        TURBO_PERMISSION_MODE,
        "Turbo",
        "关闭终端沙箱并自动批准所有工具权限请求，显式拒绝规则仍生效。",
    )
}

fn acp_args<'a>(session: Option<&str>, agent: Option<&'a str>, turbo: bool) -> Vec<&'a str> {
    let mut options = vec!["acp", "--process-per-session", "--disable-telemetry"];
    if turbo {
        options.push("--dangerously-skip-permissions");
    } else {
        options.push("--sandbox");
    }
    if let Some(agent) = agent {
        options.extend(["--agent", agent]);
    }
    if session.is_some_and(cache::uses_app_storage) {
        options.extend(["--app-data-dir", "antigravity"]);
    }
    options
}

fn connect(cwd: &Path, cancel: &AtomicBool, session: Option<&str>) -> Result<Rpc, String> {
    connect_with_agent(cwd, cancel, session, None, false)
}

fn connect_with_agent(
    cwd: &Path,
    cancel: &AtomicBool,
    session: Option<&str>,
    agent: Option<&str>,
    turbo: bool,
) -> Result<Rpc, String> {
    let options = acp_args(session, agent, turbo);
    let mut rpc = Rpc::start(Provider::Antigravity, cwd, &options, true)?;
    let response = rpc.control("initialize", json!({
        "protocolVersion":1,"clientInfo":{"name":"narolink","version":env!("CARGO_PKG_VERSION")},
        "clientCapabilities":{"elicitation":{"form":{}}}
    }), cancel)?;
    if response["protocolVersion"] != 1 {
        return Err("Antigravity CLI 的 ACP 版本不兼容".into());
    }
    Ok(rpc)
}

pub(super) fn inventory() -> Result<Inventory, String> {
    inventory_acp().or_else(|error| {
        let sessions = cache::inventory()?;
        Ok(Inventory {
            sessions,
            warning: Some(format!("Antigravity · {error} 本机索引仍可浏览。")),
            ..Inventory::default()
        })
    })
}

fn inventory_acp() -> Result<Inventory, String> {
    let cancel = AtomicBool::new(false);
    let mut rpc = connect(&current_workspace(), &cancel, None)?;
    let mut cursor = Value::Null;
    let mut cursors = HashSet::new();
    let cached: HashMap<_, _> = cache::inventory()
        .unwrap_or_default()
        .into_iter()
        .map(|session| (session.id.clone(), session))
        .collect();
    let mut sessions = Vec::new();
    for _ in 0..20 {
        let page = rpc.control("session/list", json!({"cursor":cursor}), &cancel)?;
        sessions.extend(
            page["sessions"]
                .as_array()
                .ok_or("Antigravity 会话列表格式无效")?
                .iter()
                .filter_map(|row| {
                    let id = row["sessionId"].as_str().filter(|id| likely_id(id))?;
                    let stored = cached.get(id);
                    let cwd = row["cwd"]
                        .as_str()
                        .and_then(parse_path)
                        .or_else(|| stored.map(|entry| entry.cwd.clone()))?;
                    let title = row["title"]
                        .as_str()
                        .map(|title| short(title, 150))
                        .filter(|title| !title.is_empty())
                        .or_else(|| {
                            stored
                                .filter(|entry| entry.named)
                                .map(|entry| entry.title.clone())
                        });
                    Some(Session {
                        provider: Provider::Antigravity,
                        id: id.into(),
                        cwd,
                        project_id: None,
                        model: None,
                        rollout: None,
                        named: title.is_some(),
                        title: title.unwrap_or_else(|| "Antigravity 会话".into()),
                        updated: row["updatedAt"]
                            .as_str()
                            .and_then(timestamp)
                            .unwrap_or_default(),
                        preview: stored.and_then(|entry| entry.preview.clone()),
                        conversation_id: None,
                        active_provider: None,
                        linked_providers: Vec::new(),
                        bindings: Default::default(),
                        worktree: None,
                    })
                }),
        );
        let Some(next) = page["nextCursor"]
            .as_str()
            .filter(|cursor| cursors.insert(cursor.to_string()))
        else {
            for session in cached.values() {
                if !sessions.iter().any(|existing| existing.id == session.id) {
                    sessions.push(session.clone());
                }
            }
            return Ok(Inventory {
                sessions,
                ..Inventory::default()
            });
        };
        cursor = json!(next);
    }
    Ok(Inventory {
        sessions,
        warning: Some("已载入近期 Antigravity 会话。".into()),
        ..Inventory::default()
    })
}

fn parse_path(text: &str) -> Option<PathBuf> {
    let path = if text.starts_with("file:") {
        url::Url::parse(text).ok()?.to_file_path().ok()?
    } else {
        // Windows ACP can return URI-style /C:/folder paths without a file scheme.
        #[cfg(windows)]
        let text = text
            .strip_prefix('/')
            .filter(|rest| {
                rest.as_bytes().get(1) == Some(&b':')
                    && rest.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
            })
            .unwrap_or(text);
        let path = PathBuf::from(text);
        if text.contains('%') && !path.is_dir() {
            // ACP can return a percent-encoded path without its file scheme.
            percent_encoding::percent_decode_str(text)
                .decode_utf8()
                .ok()
                .map(|decoded| PathBuf::from(decoded.as_ref()))
                .filter(|decoded| decoded.is_absolute() && decoded.is_dir())
                .unwrap_or(path)
        } else {
            path
        }
    };
    path.is_absolute().then_some(path)
}

fn timestamp(value: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|time| time.timestamp())
}

pub(super) fn transcript(session: &Session) -> Result<Transcript, String> {
    let cancel = AtomicBool::new(false);
    let mut rpc = connect(&session.cwd, &cancel, Some(&session.id))?;
    let mut messages = Vec::<Message>::new();
    let mut agent_calls = HashSet::new();
    let mut thoughts = ThoughtStream::new(session.id.clone());
    let mut tool_calls: HashMap<String, Value> = HashMap::new();
    let mut budget = 8 * 1024 * 1024;
    let mut image_budget = MAX_ENCODED_IMAGE_BYTES;
    let mut truncated = false;
    let reply = rpc.request(
        "session/load",
        json!({
            "sessionId":session.id,"cwd":session.cwd,"mcpServers":[]
        }),
        &cancel,
        Some(CONTROL),
        |rpc, frame| {
            let update = &frame["params"]["update"];
            if frame["method"] != "session/update" || frame["params"]["sessionId"] != session.id {
                return rpc.reject(frame);
            }
            if let Some(text) = thought_chunk(update) {
                let visible = cut(text, budget);
                budget -= visible.len();
                truncated |= visible.len() != text.len();
                thoughts.append(visible);
            } else if thought_boundary(update)
                && let Some(step) = thoughts.finish()
            {
                record_thought(&mut messages, step);
            }
            let changes = thoughts.changes(update);
            if !changes.is_empty() {
                if messages
                    .last()
                    .is_none_or(|entry| entry.role != Role::Assistant)
                {
                    messages.push(Message::new(Role::Assistant, String::new()));
                }
                messages.last_mut().unwrap().work.add_changes(changes);
            }
            if update["sessionUpdate"] == "usage_update" {
                if messages
                    .last()
                    .is_none_or(|entry| entry.role != Role::Assistant)
                {
                    messages.push(Message::new(Role::Assistant, String::new()));
                }
                messages.last_mut().unwrap().work.context = Some(work::ContextUsage::new(
                    update["used"].as_u64(),
                    update["size"].as_u64(),
                ));
            }
            if matches!(
                update["sessionUpdate"].as_str(),
                Some("tool_call" | "tool_call_update")
            ) && let Some(id) = update["toolCallId"].as_str()
            {
                let details = tool_calls.entry(id.into()).or_default();
                update_tool_details(details, update);
                let status = match update["status"].as_str() {
                    Some("completed") => StepStatus::Complete,
                    Some("failed") => StepStatus::Failed,
                    _ => StepStatus::Running,
                };
                let mut step = native_tool_step(id, details, status);
                step.text = cut(&step.text, budget).to_owned();
                budget = budget.saturating_sub(step.text.len());
                if messages
                    .last()
                    .is_none_or(|entry| entry.role != Role::Assistant)
                {
                    messages.push(Message::new(Role::Assistant, String::new()));
                }
                if native_tool_has_evidence(&step) {
                    messages.last_mut().unwrap().work.record(step);
                }
                if status != StepStatus::Running {
                    tool_calls.remove(id);
                }
            }
            if let Some(agent) = subagent_tool(update, &mut agent_calls) {
                let existing = messages
                    .iter()
                    .rposition(|entry| entry.work.agents.iter().any(|item| item.id == agent.id));
                let index = existing.unwrap_or_else(|| {
                    if messages
                        .last()
                        .is_none_or(|entry| entry.role != Role::Assistant)
                    {
                        messages.push(Message::new(Role::Assistant, String::new()));
                    }
                    messages.len() - 1
                });
                messages[index].work.record_agent(agent);
            } else if let Some((role, text)) = chat_chunk(update) {
                let content = &update["content"];
                if role == Role::User && content["type"] == "image" {
                    if messages.last().is_none_or(|last| last.role != role) {
                        messages.push(Message::new(role, String::new()));
                    }
                    let attachments = &mut messages.last_mut().unwrap().attachments;
                    if attachments.len() < 16 {
                        let image = content["mimeType"]
                            .as_str()
                            .zip(content["data"].as_str())
                            .and_then(|(mime_type, data)| {
                                InlineImage::from_base64(mime_type, data, &mut image_budget)
                            })
                            .map(HistoryImage::Inline);
                        attachments.push(UserAttachment {
                            name: format!("图片 {}", attachments.len() + 1),
                            image,
                        });
                    }
                } else if text.len() > budget {
                    truncated = true;
                } else {
                    budget -= text.len();
                    if let Some(last) = messages.last_mut().filter(|last| last.role == role) {
                        last.text.push_str(text);
                    } else {
                        messages.push(Message::new(role, text.into()));
                    }
                }
            }
            rpc.reject(frame)
        },
    )?;
    let config = rpc_result(reply, "session/load")?;
    if let Some(step) = thoughts.finish() {
        record_thought(&mut messages, step);
    }
    for message in &mut messages {
        message.work.finish_agents(false);
        if message.local_files.is_empty() {
            message.restore_local_files();
        }
    }
    Ok(Transcript {
        messages,
        agents: None,
        model: current_model(&config).map(str::to_owned),
        reasoning_effort: None,
        warning: truncated.then(|| "历史较长，网页和桌面端显示部分消息。".into()),
        revision: None,
    })
}

fn subagent_tool(update: &Value, calls: &mut HashSet<String>) -> Option<Agent> {
    let id = update["toolCallId"]
        .as_str()
        .filter(|id| !id.is_empty() && id.len() <= 128)?;
    match update["sessionUpdate"].as_str()? {
        "tool_call" if update["name"] == "invoke_subagent" => {
            calls.insert(id.into());
        }
        "tool_call_update" if calls.contains(id) => {}
        _ => return None,
    }
    let input = update.get("rawInput").unwrap_or(&update["args"]);
    let status = match update["status"].as_str() {
        Some("pending" | "in_progress") => Some(AgentStatus::Running),
        // ACP confirms the launch call, while the child can continue independently.
        Some("completed") => Some(AgentStatus::Started),
        Some("failed") => Some(AgentStatus::Failed),
        _ => None,
    };
    Some(Agent::new(
        id,
        input["TypeName"]
            .as_str()
            .filter(|name| !name.is_empty())
            .or_else(|| input["Role"].as_str()),
        input["Prompt"].as_str(),
        status,
    ))
}

fn chat_chunk(update: &Value) -> Option<(Role, &str)> {
    let role = match update["sessionUpdate"].as_str()? {
        "user_message_chunk" => Role::User,
        "agent_message_chunk" => Role::Assistant,
        _ => return None,
    };
    let content = &update["content"];
    let text = match content["type"].as_str()? {
        "text" => content["text"].as_str()?,
        "image" => "[图片]",
        _ => return None,
    };
    Some((role, text))
}

fn thought_chunk(update: &Value) -> Option<&str> {
    let content = &update["content"];
    content["text"]
        .as_str()
        .filter(|_| update["sessionUpdate"] == "agent_thought_chunk" && content["type"] == "text")
}

fn thought_boundary(update: &Value) -> bool {
    matches!(
        update["sessionUpdate"].as_str(),
        Some("user_message_chunk" | "agent_message_chunk" | "tool_call" | "tool_call_update")
    )
}

struct ThoughtStream {
    scope: String,
    sequence: usize,
    active: Option<Step>,
    edits: HashSet<String>,
}

impl ThoughtStream {
    fn new(scope: String) -> Self {
        Self {
            scope,
            sequence: 0,
            active: None,
            edits: HashSet::new(),
        }
    }

    fn changes(&mut self, update: &Value) -> Vec<work::FileChange> {
        if !matches!(
            update["sessionUpdate"].as_str(),
            Some("tool_call" | "tool_call_update")
        ) {
            return vec![];
        }
        // Pending updates may be replayed with the same payload on completion.
        if update["status"] == "failed" {
            return vec![];
        }
        update["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|content| {
                if content["type"] != "diff" {
                    return None;
                }
                let path = content["path"].as_str()?;
                let old = content["oldText"].as_str();
                let new = content["newText"].as_str()?;
                let key =
                    json!([update["toolCallId"], path, old.unwrap_or_default(), new]).to_string();
                if !self.edits.insert(key) {
                    return None;
                }
                file_change(path, old, new)
            })
            .take(128)
            .collect()
    }

    fn append(&mut self, text: &str) -> &Step {
        let step = self.active.get_or_insert_with(|| {
            self.sequence += 1;
            Step::thinking(
                format!("thinking:{}:{}", self.scope, self.sequence),
                StepStatus::Running,
                "",
            )
        });
        step.text
            .push_str(cut(text, MAX_STEP_TEXT.saturating_sub(step.text.len())));
        step
    }

    fn finish(&mut self) -> Option<Step> {
        let mut step = self.active.take()?;
        step.status = StepStatus::Complete;
        Some(step)
    }
}

fn file_change(path: &str, before: Option<&str>, after: &str) -> Option<work::FileChange> {
    let diff = TextDiff::from_lines(
        normalize_line_endings(before.unwrap_or_default()),
        normalize_line_endings(after),
    );
    let (added, removed) = diff
        .ops()
        .iter()
        .map(|op| op.as_tag_tuple())
        .filter(|(tag, _, _)| *tag != DiffTag::Equal)
        .fold((0, 0), |(added, removed), (_, old, new)| {
            (added + new.len(), removed + old.len())
        });
    if added == 0 && removed == 0 && before.is_some() {
        return None;
    }
    let diff = diff.unified_diff().header(path, path).to_string();
    Some(work::FileChange {
        path: cut(path, 1024).into(),
        added,
        removed,
        truncated: diff.len() > work::MAX_DIFF_TEXT,
        diff: cut(&diff, work::MAX_DIFF_TEXT).into(),
    })
}

fn normalize_line_endings(text: &str) -> Cow<'_, str> {
    if text.contains("\r\n") {
        Cow::Owned(text.replace("\r\n", "\n"))
    } else {
        Cow::Borrowed(text)
    }
}

fn record_thought(messages: &mut Vec<Message>, mut step: Step) {
    if step.text.trim().is_empty() {
        return;
    }
    if messages
        .last()
        .is_none_or(|entry| entry.role != Role::Assistant)
    {
        messages.push(Message::new(Role::Assistant, String::new()));
    }
    let entry = messages.last_mut().unwrap();
    step.text_offset = Some(entry.text.chars().count());
    entry.work.record(step);
}

fn config_option<'a>(config: &'a Value, category: &str) -> Option<&'a Value> {
    config["configOptions"]
        .as_array()?
        .iter()
        .find(|row| row["category"] == category || row["id"] == category)
}

fn current_model(config: &Value) -> Option<&str> {
    config_option(config, "model")
        .and_then(|option| reported_model(&option["currentValue"]))
        .or_else(|| reported_model(&config["models"]["currentModelId"]))
}

fn option_values(option: Option<&Value>) -> impl Iterator<Item = &Value> {
    option
        .and_then(|row| row["options"].as_array())
        .into_iter()
        .flatten()
        .flat_map(|row| {
            row["options"]
                .as_array()
                .map_or(std::slice::from_ref(row), Vec::as_slice)
        })
}

fn speed_value(option: Option<&Value>, fast: bool) -> Option<&str> {
    option_values(option)
        .filter_map(|option| option["value"].as_str())
        .find(|value| {
            if fast {
                *value == "fast"
            } else {
                matches!(*value, "standard" | "normal" | "default")
            }
        })
}

fn native_permission_modes(config: &Value) -> Vec<PermissionChoice> {
    let modes = config_option(config, "mode");
    if modes.is_some() {
        return option_values(modes)
            .filter_map(|row| {
                let id = row["value"].as_str()?;
                Some(PermissionChoice::new(
                    id,
                    row["name"].as_str().unwrap_or(id),
                    row["description"].as_str().unwrap_or_default(),
                ))
            })
            .collect();
    }
    config["modes"]["availableModes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let id = row["id"].as_str()?;
            Some(PermissionChoice::new(
                id,
                row["name"].as_str().unwrap_or(id),
                row["description"].as_str().unwrap_or_default(),
            ))
        })
        .collect()
}

fn permission_modes(config: &Value) -> Vec<PermissionChoice> {
    let mut modes = native_permission_modes(config);
    if !modes.iter().any(|choice| choice.id == TURBO_PERMISSION_MODE) {
        modes.push(turbo_permission_choice());
    }
    modes
}

fn current_acp_mode(config: &Value) -> Option<&str> {
    config_option(config, "mode")
        .and_then(|option| option["currentValue"].as_str())
        .or_else(|| config["modes"]["currentModeId"].as_str())
}

fn set_acp_mode(
    rpc: &mut Rpc,
    config: &Value,
    session_id: &str,
    mode: &str,
    cancel: &AtomicBool,
) -> Result<(), String> {
    if let Some(option) = config_option(config, "mode") {
        if option["currentValue"] != mode {
            let config_id = option["id"]
                .as_str()
                .ok_or("Antigravity 执行模式配置格式无效")?;
            rpc.control(
                "session/set_config_option",
                json!({"sessionId":session_id,"configId":config_id,"value":mode}),
                cancel,
            )?;
        }
    } else if config["modes"]["currentModeId"] != mode {
        rpc.control(
            "session/set_mode",
            json!({"sessionId":session_id,"modeId":mode}),
            cancel,
        )?;
    }
    Ok(())
}

pub(super) fn quota() -> Result<Quota, String> {
    let cwd = std::env::temp_dir();
    let mut version = process::cli_command(Provider::Antigravity)?;
    version.arg("--version");
    let version = Process::first_line_detached(&mut version, &cwd, Duration::from_secs(4))?;
    let mut command = process::cli_command(Provider::Antigravity)?;
    command.args(quota_args(&version)?);
    let process = Process::spawn_detached(&mut command, &cwd)?;
    let cancel = AtomicBool::new(false);
    let deadline = Instant::now() + Duration::from_secs(19);
    loop {
        let frame = receive(&process, &cancel, Some(deadline))
            .map_err(|_| "Antigravity 未返回额度，请检查目标电脑的登录和 CLI 网络设置。")?;
        if let Some(groups) = frame["command"]["data"]["groups"].as_array() {
            let limits = groups.iter().filter_map(antigravity_quota_limit).collect();
            return Ok(Quota {
                limits,
                ..Quota::default()
            });
        }
        if frame["event"] == "result" {
            return Err("Antigravity 未返回额度，请检查目标电脑的登录和 CLI 网络设置。".into());
        }
    }
}

fn quota_args(version: &str) -> Result<&'static [&'static str], String> {
    let mut components = version.trim_start_matches('v').split(['.', '-', '+']);
    let number = |component: Option<&str>| component.and_then(|part| part.parse::<u32>().ok());
    match (
        number(components.next()),
        number(components.next()),
        number(components.next()),
    ) {
        (Some(major), Some(minor), Some(patch)) if (major, minor, patch) >= (1, 5, 22) => {
            Ok(&["usage", "--output-format", "stream-json"])
        }
        (Some(major), Some(minor), Some(patch)) if (major, minor, patch) >= (1, 1, 11) => {
            Ok(&["--print", "/usage", "--output-format", "stream-json"])
        }
        // Older versions can pass a slash command through as a model prompt.
        _ => Err("查看额度需要 Antigravity CLI 1.1.11 或更新版本。".into()),
    }
}

fn antigravity_quota_limit(group: &Value) -> Option<QuotaLimit> {
    let name = short(group["name"].as_str()?, 100);
    let windows: Vec<_> = group["buckets"]
        .as_array()?
        .iter()
        .filter(|bucket| bucket["disabled"] != true)
        .filter_map(|bucket| {
            let remaining_percent = bucket["remaining_fraction"]
                .as_f64()
                .map(|fraction| (fraction.clamp(0., 1.) * 100.).round() as u8);
            let remaining_amount = bucket["remaining_amount"]
                .as_f64()
                .filter(|amount| *amount >= 0.);
            if remaining_percent.is_none() && remaining_amount.is_none() {
                return None;
            }
            let label = match bucket["window"].as_str() {
                Some("5h") => "5 小时".to_owned(),
                Some("weekly") => "7 天".to_owned(),
                _ => short(bucket["name"].as_str().unwrap_or("用量窗口"), 100),
            };
            Some(QuotaWindow {
                label,
                remaining_percent,
                remaining_amount: remaining_amount.filter(|_| remaining_percent.is_none()),
                resets_at: quota_reset(&bucket["reset_time"]),
            })
        })
        .collect();
    (!windows.is_empty()).then_some(QuotaLimit { name, windows })
}

#[derive(Clone, Default)]
struct ModelCapabilities {
    reasoning_efforts: Vec<ReasoningChoice>,
    default_reasoning_effort: Option<String>,
    fast_mode: bool,
    default_fast_mode: Option<bool>,
}

fn config_value<'a>(config: &'a Value, category: &str) -> Option<&'a str> {
    config_option(config, category).and_then(|option| option["currentValue"].as_str())
}

fn model_capabilities(config: &Value) -> ModelCapabilities {
    let thought = config_option(config, "thought_level");
    let reasoning_efforts: Vec<_> = option_values(thought)
        .filter_map(|row| {
            let id = row["value"].as_str()?;
            Some(ReasoningChoice {
                id: id.into(),
                label: row["name"].as_str().unwrap_or(id).into(),
            })
        })
        .collect();
    let default_reasoning_effort = thought
        .and_then(|option| option["currentValue"].as_str())
        .filter(|value| reasoning_efforts.iter().any(|choice| choice.id == *value))
        .map(str::to_owned);
    let speed = config_option(config, "speed");
    let fast_mode = speed_value(speed, true).is_some() && speed_value(speed, false).is_some();
    let default_fast_mode = fast_mode
        .then(|| {
            speed
                .and_then(|option| option["currentValue"].as_str())
                .and_then(|value| {
                    [false, true]
                        .into_iter()
                        .find(|&fast| speed_value(speed, fast) == Some(value))
                })
        })
        .flatten();
    ModelCapabilities {
        reasoning_efforts,
        default_reasoning_effort,
        fast_mode,
        default_fast_mode,
    }
}

fn apply_config_option(
    live: &mut Value,
    set_option: &mut impl FnMut(&str, &str) -> Option<Value>,
    category: &str,
    value: &str,
) -> bool {
    let Some(option) = config_option(live, category) else {
        return false;
    };
    if option["currentValue"] == value {
        return true;
    }
    let Some(config_id) = option["id"].as_str().map(str::to_owned) else {
        return false;
    };
    let Some(mut updated) = set_option(&config_id, value) else {
        return false;
    };
    if updated["configOptions"].is_array() {
        live["configOptions"] = updated["configOptions"].take();
        true
    } else {
        false
    }
}

fn catalog_from_session(
    initial: &Value,
    mut set_option: impl FnMut(&str, &str) -> Option<Value>,
) -> Result<ModelCatalog, String> {
    let entries: Vec<_> = option_values(config_option(initial, "model"))
        .filter_map(|row| {
            let id = reported_model(&row["value"])?;
            let label = row["name"].as_str().unwrap_or(id);
            Some((id.to_owned(), label.to_owned()))
        })
        .collect();
    if entries.is_empty() {
        return Err("Antigravity CLI 未报告可切换的模型".into());
    }
    let default_model = current_model(initial).map(str::to_owned);
    let initial_caps = model_capabilities(initial);
    let initial_thought = config_value(initial, "thought_level").map(str::to_owned);
    let initial_speed = config_value(initial, "speed").map(str::to_owned);
    let can_probe = config_option(initial, "model")
        .and_then(|option| option["id"].as_str())
        .is_some();
    let mut live = initial.clone();
    let models = entries
        .into_iter()
        .map(|(id, label)| {
            let current = Some(id.as_str()) == default_model.as_deref();
            let capabilities = if current {
                initial_caps.clone()
            } else if can_probe {
                let mut baseline_ready = config_value(&live, "thought_level")
                    == initial_thought.as_deref()
                    && config_value(&live, "speed") == initial_speed.as_deref();
                if !baseline_ready {
                    if let Some(base) = default_model.as_deref() {
                        let _ = apply_config_option(&mut live, &mut set_option, "model", base);
                    }
                    if let Some(thought) = initial_thought.as_deref() {
                        let _ = apply_config_option(
                            &mut live,
                            &mut set_option,
                            "thought_level",
                            thought,
                        );
                    }
                    if let Some(speed) = initial_speed.as_deref() {
                        let _ = apply_config_option(&mut live, &mut set_option, "speed", speed);
                    }
                    baseline_ready = config_value(&live, "thought_level")
                        == initial_thought.as_deref()
                        && config_value(&live, "speed") == initial_speed.as_deref();
                }
                if apply_config_option(&mut live, &mut set_option, "model", &id)
                    && current_model(&live) == Some(id.as_str())
                {
                    let mut probed = model_capabilities(&live);
                    if !baseline_ready {
                        probed.default_reasoning_effort = None;
                        probed.default_fast_mode = None;
                    }
                    probed
                } else {
                    ModelCapabilities {
                        reasoning_efforts: initial_caps.reasoning_efforts.clone(),
                        default_reasoning_effort: None,
                        fast_mode: initial_caps.fast_mode,
                        default_fast_mode: None,
                    }
                }
            } else {
                ModelCapabilities {
                    reasoning_efforts: initial_caps.reasoning_efforts.clone(),
                    default_reasoning_effort: None,
                    fast_mode: initial_caps.fast_mode,
                    default_fast_mode: None,
                }
            };
            Model {
                id,
                label,
                reasoning_efforts: capabilities.reasoning_efforts,
                default_reasoning_effort: capabilities.default_reasoning_effort,
                fast_mode: capabilities.fast_mode,
                default_fast_mode: capabilities.default_fast_mode,
            }
        })
        .collect();
    Ok(ModelCatalog {
        models,
        default_model,
        permission_modes: permission_modes(initial),
        ..Default::default()
    })
}

pub(super) fn models() -> Result<ModelCatalog, String> {
    let cwd = std::env::temp_dir();
    let cancel = AtomicBool::new(false);
    let mut rpc = connect(&cwd, &cancel, None)?;
    let config = rpc.control("session/new", json!({"cwd":cwd,"mcpServers":[]}), &cancel)?;
    let session_id = config["sessionId"].as_str().map(str::to_owned);
    let deadline = Instant::now() + Duration::from_secs(6);
    let result = catalog_from_session(&config, |config_id, value| {
        let session_id = session_id.as_deref()?;
        let remaining = deadline.checked_duration_since(Instant::now())?;
        let frame = rpc
            .request(
                "session/set_config_option",
                json!({"sessionId":session_id,"configId":config_id,"value":value}),
                &cancel,
                Some(remaining),
                Rpc::reject,
            )
            .ok()?;
        rpc_result(frame, "session/set_config_option").ok()
    });
    if let Some(id) = session_id {
        let _ = rpc.send(json!({"id":900001,"method":"session/close","params":{"sessionId":id}}));
    }
    result
}

pub(super) fn generate_structured_with_usage(
    model: Option<&str>,
    instructions: &str,
    schema: Value,
    prompt: &str,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<classify::StructuredOutput, String> {
    let cwd = std::env::temp_dir();
    let deadline = Instant::now() + timeout;
    let combined_prompt = format!("{instructions}\n\n{prompt}");
    let schema_json = schema.to_string();
    let mut command = process::cli_command(Provider::Antigravity)?;
    command.args([
        "--print",
        &combined_prompt,
        "--output-format",
        "stream-json",
        "--json-schema",
        &schema_json,
        "--disable-slash-commands",
        "--sandbox",
    ]);
    if let Some(model) = model {
        command.args(["--model", model]);
    }
    let process = Process::spawn(&mut command, &cwd)?;
    let mut accumulated = String::new();
    let mut usage = crate::routing::ClassifierUsage::default();
    loop {
        let mut frame = receive(&process, cancel, Some(deadline))?;
        update_classifier_usage(&mut usage, &frame);
        if let Some(text) = extract_structured_stream_text(&frame)
            && accumulated.len() < 16 * 1024
        {
            accumulated.push_str(text);
        }
        let is_result = frame["event"] == "result" || frame["type"] == "result";
        if is_result {
            let value = parse_structured_result_frame(&mut frame, &accumulated)?;
            if usage.total_tokens.is_none()
                && let (Some(i), Some(o)) = (usage.input_tokens, usage.output_tokens)
            {
                usage.total_tokens = Some(i + o);
            }
            return Ok(classify::StructuredOutput {
                value,
                usage: (!usage.is_empty()).then_some(usage),
            });
        }
    }
}

fn update_classifier_usage(usage: &mut crate::routing::ClassifierUsage, frame: &Value) {
    let source = frame
        .get("usage")
        .or_else(|| frame.get("token_usage"))
        .or_else(|| frame["result"].get("usage"))
        .or_else(|| frame["result"].get("token_usage"))
        .or_else(|| frame["step_update"].get("usage"))
        .or_else(|| frame["step_update"].get("token_usage"));
    let Some(u) = source.filter(|v| v.is_object()) else {
        return;
    };
    if let Some(input) = u["input_tokens"]
        .as_u64()
        .or_else(|| u["inputTokens"].as_u64())
        .or_else(|| u["prompt_tokens"].as_u64())
    {
        usage.input_tokens = Some(input);
    }
    if let Some(output) = u["output_tokens"]
        .as_u64()
        .or_else(|| u["outputTokens"].as_u64())
        .or_else(|| u["completion_tokens"].as_u64())
    {
        usage.output_tokens = Some(output);
    }
    if let Some(total) = u["total_tokens"]
        .as_u64()
        .or_else(|| u["totalTokens"].as_u64())
    {
        usage.total_tokens = Some(total);
    }
}

fn extract_structured_stream_text(frame: &Value) -> Option<&str> {
    frame["delta"]
        .as_str()
        .or_else(|| frame["text"].as_str())
        .or_else(|| frame["content"]["text"].as_str())
        .or_else(|| frame["step_update"]["text_delta"].as_str())
}

fn parse_structured_result_frame(frame: &mut Value, accumulated: &str) -> Result<Value, String> {
    let is_error = frame["is_error"] == true
        || frame["error"].is_string()
        || frame["error"].is_object()
        || frame["result"]["is_error"] == true
        || frame["result"]["error"].is_string()
        || frame["result"]["error"].is_object()
        || frame["result"]["status"]
            .as_str()
            .is_some_and(|status| !status.eq_ignore_ascii_case("success"));
    if is_error {
        return Err("Antigravity 生成失败".into());
    }
    let structured = if frame["structured_output"].is_object() {
        frame["structured_output"].take()
    } else if frame["result"]["structured_output"].is_object() {
        frame["result"]["structured_output"].take()
    } else {
        Value::Null
    };
    if structured.is_object() {
        return Ok(structured);
    }
    if let Some(text) = frame["result"]
        .as_str()
        .or_else(|| frame["result"]["response"].as_str())
        .or_else(|| frame["result"]["output"].as_str())
        .or_else(|| frame["response"].as_str())
        .or_else(|| frame["output"].as_str())
    {
        return classify::parse_json_object_text(text)
            .or_else(|| classify::parse_json_object_text(accumulated))
            .ok_or_else(|| "Antigravity 返回格式无效".into());
    }
    classify::parse_json_object_text(accumulated).ok_or_else(|| "Antigravity 未返回生成结果".into())
}

pub(super) fn run(request: &TurnRequest, turn: &Turn<'_>) -> Result<(), String> {
    let helper_bridge = request
        .helper_tools
        .as_ref()
        .map(crate::orchestration_bridge::McpBridge::new)
        .transpose()?;
    let turbo = request.options.permission_mode.as_deref() == Some(TURBO_PERMISSION_MODE);
    let mut rpc = connect_with_agent(
        &request.cwd,
        turn.cancel,
        request.session_id.as_deref(),
        request.agent.as_deref(),
        turbo,
    )?;
    let mcp_servers = helper_bridge
        .as_ref()
        .map(|bridge| json!([bridge.acp_config()]))
        .unwrap_or_else(|| json!([]));
    let mut params = json!({"cwd":request.cwd,"mcpServers":mcp_servers,"additionalDirectories":request.additional_directories});
    let mut config = if let Some(id) = &request.session_id {
        params["sessionId"] = json!(id);
        let response = rpc.request(
            "session/resume",
            params.clone(),
            turn.cancel,
            Some(CONTROL),
            Rpc::reject,
        )?;
        if response["error"]["code"] == -32601 {
            rpc.control("session/load", params, turn.cancel)?
        } else {
            rpc_result(response, "session/resume")?
        }
    } else {
        rpc.control("session/new", params, turn.cancel)?
    };
    let session_id = config["sessionId"]
        .as_str()
        .or(request.session_id.as_deref())
        .filter(|id| likely_id(id))
        .ok_or("Antigravity CLI 未返回有效的会话 ID")?;
    if request
        .session_id
        .as_deref()
        .is_some_and(|id| id != session_id)
    {
        return Err("Antigravity CLI 返回了不同的会话，发送已取消".into());
    }
    turn.send(Event::Session {
        id: session_id.into(),
        project_id: None,
        rollout: None,
    });
    let session_id = session_id.to_owned();
    for (category, value) in [
        ("model", request.options.model.as_deref()),
        ("thought_level", request.options.reasoning_effort.as_deref()),
        (
            "speed",
            request
                .options
                .fast_mode
                .map(|fast| if fast { "fast" } else { "standard" }),
        ),
    ] {
        let Some(value) = value else { continue };
        let option =
            config_option(&config, category).ok_or("Antigravity 的此会话未提供所选设置")?;
        let value = if category == "speed" {
            speed_value(Some(option), value == "fast").ok_or("Antigravity 不支持所选速度")?
        } else {
            value
        };
        if option["currentValue"] != value {
            let config_id = option["id"].as_str().ok_or("Antigravity 配置格式无效")?;
            let updated = rpc.control(
                "session/set_config_option",
                json!({"sessionId":session_id,"configId":config_id,"value":value}),
                turn.cancel,
            )?;
            if updated["configOptions"].is_array() {
                config["configOptions"] = updated["configOptions"].clone();
            }
        }
    }
    if let Some(model) = current_model(&config) {
        turn.send(Event::Model(model.to_owned()));
        turn.send(Event::ReportedModel {
            model: model.to_owned(),
            source: if config_option(&config, "model")
                .and_then(|option| reported_model(&option["currentValue"]))
                .is_some()
            {
                "antigravity.acp.configOptions.model.currentValue"
            } else {
                "antigravity.acp.models.currentModelId"
            }
            .into(),
        });
    }
    if turbo {
        let native = native_permission_modes(&config);
        if native.iter().any(|option| option.id == TURBO_PERMISSION_MODE) {
            set_acp_mode(
                &mut rpc,
                &config,
                &session_id,
                TURBO_PERMISSION_MODE,
                turn.cancel,
            )?;
        } else if current_acp_mode(&config) == Some("plan")
            && let Some(fallback) = ["default", "auto"]
                .into_iter()
                .find(|candidate| native.iter().any(|option| option.id == *candidate))
        {
            set_acp_mode(&mut rpc, &config, &session_id, fallback, turn.cancel)?;
        }
        turn.send(Event::PermissionMode(turbo_permission_choice()));
    } else if let Some(mode) = request.options.permission_mode.as_deref() {
        let native = native_permission_modes(&config);
        let Some(choice) = native.into_iter().find(|option| option.id == mode) else {
            return Err("Antigravity 的此会话不支持所选执行模式".into());
        };
        set_acp_mode(&mut rpc, &config, &session_id, mode, turn.cancel)?;
        turn.send(Event::PermissionMode(choice));
    }
    let effective_prompt = if let Some(conn) = request.helper_tools.as_ref()
        && helper_bridge.is_some()
    {
        format!(
            "[Naro Orchestration]\n{}\n\n---\n\n{}",
            conn.instructions_text(),
            request.prompt
        )
    } else {
        request.prompt.clone()
    };
    let mut blocks = prompt_blocks(&effective_prompt, turn.images);
    for path in request.context_files.iter().chain(
        request
            .local_files
            .iter()
            .filter(|f| !f.directory)
            .map(|f| Path::new(&f.path).to_path_buf())
            .collect::<Vec<_>>()
            .iter(),
    ) {
        let text =
            std::fs::read_to_string(path).map_err(|_| "Cannot read embedded context as UTF-8")?;
        if text.len() > 1024 * 1024 {
            return Err("Embedded context exceeds 1 MiB".into());
        }
        let uri = url::Url::from_file_path(path).map_err(|_| "Invalid embedded context path")?;
        blocks.push(json!({"type":"resource","resource":{"uri":uri.as_str(),"mimeType":"text/plain","text":text}}));
    }
    let mut active_prompt = rpc.submit(
        "session/prompt",
        json!({"sessionId":session_id,"prompt":blocks}),
    )?;
    let mut updates = PromptUpdates {
        tool_calls: HashMap::new(),
        questions: HashMap::new(),
        agent_calls: HashSet::new(),
        thoughts: ThoughtStream::new(uuid::Uuid::new_v4().to_string()),
        permissions: Default::default(),
    };
    let mut steering: Option<SteeringRequest> = None;
    loop {
        if let Err(error) = check_cancel(turn.cancel) {
            updates.cancel(&rpc, &session_id, active_prompt);
            return Err(error);
        }
        if steering.is_none()
            && let Some(message) = (turn.next_steering)()
        {
            match rpc.submit(
                "session/prompt",
                json!({
                    "sessionId": session_id,
                    "prompt": prompt_blocks(&attachments::with_local_files(&message.prompt, &message.local_files), &message.images)
                }),
            ) {
                Ok(rpc_id) => {
                    steering = Some(SteeringRequest {
                        rpc_id,
                        message_id: message.id,
                    });
                }
                Err(error) => turn.send(Event::Steered {
                    id: message.id,
                    result: Err(error),
                }),
            }
        }
        match rpc.process.lines.recv_timeout(Duration::from_millis(75)) {
            Ok(Ok(frame)) if frame.get("method").is_none() && frame["id"] == active_prompt => {
                let result = prompt_result(frame);
                if result.is_ok()
                    && let Some(step) = updates.thoughts.finish()
                {
                    turn.send(Event::Step(step));
                }
                if let Some(request) = steering.take() {
                    match result {
                        Ok(()) => {
                            active_prompt = request.rpc_id;
                            turn.send(Event::Steered {
                                id: request.message_id,
                                result: Ok(()),
                            });
                        }
                        Err(error) => return Err(error),
                    }
                } else {
                    return result;
                }
            }
            Ok(Ok(frame))
                if frame.get("method").is_none()
                    && steering
                        .as_ref()
                        .is_some_and(|request| frame["id"] == request.rpc_id) =>
            {
                let request = steering.take().unwrap();
                let result = prompt_result(frame);
                turn.send(Event::Steered {
                    id: request.message_id,
                    result,
                });
            }
            Ok(Ok(frame)) => {
                if let Err(error) = observe(&rpc, frame, &session_id, turn, &mut updates) {
                    if turn.cancel.load(Ordering::Acquire) {
                        updates.cancel(&rpc, &session_id, active_prompt);
                    }
                    return Err(error);
                }
            }
            Ok(Err(error)) => {
                if turn.cancel.load(Ordering::Acquire) {
                    updates.cancel(&rpc, &session_id, active_prompt);
                }
                return Err(error);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                return Err("session/prompt · CLI 已断开".into());
            }
        }
    }
}

struct SteeringRequest {
    rpc_id: u32,
    message_id: String,
}

fn prompt_result(frame: Value) -> Result<(), String> {
    let reply = rpc_result(frame, "session/prompt")?;
    match reply["stopReason"].as_str() {
        Some("end_turn") => Ok(()),
        Some("cancelled") => Err("Antigravity 已停止".into()),
        Some(reason) => Err(format!("Antigravity · {}", short(reason, 120))),
        None => Err("Antigravity 未返回结束原因".into()),
    }
}

struct PromptUpdates {
    tool_calls: HashMap<String, Value>,
    questions: HashMap<String, Value>,
    agent_calls: HashSet<String>,
    thoughts: ThoughtStream,
    permissions: Arc<Mutex<HashSet<Value>>>,
}

impl PromptUpdates {
    fn cancel(&self, rpc: &Rpc, session: &str, prompt: u32) {
        let _ = rpc.send(json!({"method":"session/cancel","params":{"sessionId":session}}));
        let pending = std::mem::take(&mut *self.permissions.lock().unwrap());
        if pending.is_empty() {
            return;
        }
        for id in pending {
            let _ = cancel_permission(rpc, &id);
        }
        // Give the CLI time to consume the cancellation replies before Process kills it.
        let until = Instant::now() + Duration::from_millis(300);
        while let Some(timeout) = until.checked_duration_since(Instant::now())
            && let Ok(Ok(frame)) = rpc.process.lines.recv_timeout(timeout)
        {
            if frame.get("method").is_none() && frame["id"] == prompt {
                break;
            }
        }
    }
}

fn native_tool_has_evidence(step: &Step) -> bool {
    !step.text.trim().is_empty() || step.exit_code.is_some()
}

fn observe(
    rpc: &Rpc,
    frame: Value,
    session: &str,
    turn: &Turn<'_>,
    updates: &mut PromptUpdates,
) -> Result<(), String> {
    let params = &frame["params"];
    if params["sessionId"] != session {
        return rpc.reject(frame);
    }
    match frame["method"].as_str() {
        Some("session/update") => {
            let update = &params["update"];
            if update["sessionUpdate"] == "usage_update" {
                turn.send(Event::Context(work::ContextUsage::new(
                    update["used"].as_u64(),
                    update["size"].as_u64(),
                )));
            }
            if let Some(text) = thought_chunk(update) {
                turn.send(Event::Step(updates.thoughts.append(text).clone()));
            } else if thought_boundary(update)
                && let Some(step) = updates.thoughts.finish()
            {
                turn.send(Event::Step(step));
            }
            let changes = updates.thoughts.changes(update);
            if !changes.is_empty() {
                turn.send(Event::Changes(changes));
            }
            if matches!(
                update["sessionUpdate"].as_str(),
                Some("tool_call" | "tool_call_update")
            ) && let Some(id) = update["toolCallId"].as_str()
            {
                let status = match update["status"].as_str() {
                    Some("completed") => StepStatus::Complete,
                    Some("failed") => StepStatus::Failed,
                    _ => StepStatus::Running,
                };
                let details = updates.tool_calls.entry(id.into()).or_default();
                update_tool_details(details, update);
                let step = native_tool_step(id, details, status);
                if status != StepStatus::Running {
                    updates.tool_calls.remove(id);
                }
                if native_tool_has_evidence(&step) {
                    turn.send(Event::Step(step));
                }
            }
            if let Some(agent) = subagent_tool(update, &mut updates.agent_calls) {
                turn.send(Event::Agent(agent));
            }
            if update["sessionUpdate"] == "tool_call_update"
                && matches!(update["status"].as_str(), Some("completed" | "failed"))
                && let Some(id) = update["toolCallId"]
                    .as_str()
                    .and_then(|id| updates.questions.remove(id))
            {
                turn.send(Event::ResolveRequest(id));
            }
            if update["sessionUpdate"] == "session_info_update" {
                if let Some(title) = update["title"]
                    .as_str()
                    .map(|title| short(title, 150))
                    .filter(|title| !title.is_empty())
                {
                    turn.send(Event::Title(title));
                }
            } else if let Some((Role::Assistant, text)) = chat_chunk(update) {
                turn.send(Event::Text(text.into()));
            } else if update["sessionUpdate"] == "tool_call" {
                let label = update["title"].as_str().unwrap_or("正在执行工具");
                turn.send(Event::Activity(format!(
                    "Antigravity · {}",
                    short(label, 90)
                )));
            }
        }
        Some("elicitation/create") if params["mode"] == "form" => {
            if let Some(id) = frame.get("id") {
                if let Some(tool) = params["toolCallId"].as_str() {
                    updates.questions.insert(tool.to_owned(), id.clone());
                }
                ask(rpc, turn, id, &params["requestedSchema"])?;
            }
        }
        Some("session/request_permission") => {
            let Some(id) = frame.get("id") else {
                return Ok(());
            };
            let pending = updates.permissions.clone();
            if !pending.lock().unwrap().insert(id.clone()) {
                return Ok(());
            }
            let call = &params["toolCall"];
            let mut details = call["toolCallId"]
                .as_str()
                .and_then(|id| updates.tool_calls.get(id))
                .cloned()
                .unwrap_or_default();
            update_tool_details(&mut details, call);
            let title = details["title"].as_str().unwrap_or("Antigravity 操作");
            let choices = params["options"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|option| {
                    let id = option["optionId"].as_str()?;
                    let kind = option["kind"].as_str().unwrap_or_default();
                    let label = option["name"].as_str().unwrap_or(id);
                    Some((
                        ApprovalOption {
                            id: id.into(),
                            label: label.into(),
                            kind: kind.into(),
                        },
                        json!(id),
                    ))
                })
                .collect();
            let writer = rpc.process.writer.clone();
            let response_id = id.clone();
            if !turn.native_decision(
                id.clone(),
                title,
                serde_json::to_string_pretty(&details).unwrap_or_default(),
                choices,
                move |option| {
                    let mut pending = pending.lock().unwrap();
                    if !pending.contains(&response_id) {
                        return Err("CLI 已结束这次请求".into());
                    }
                    Process::send_to(
                        &writer,
                        json!({"jsonrpc":"2.0","id":response_id,
                    "result":{"outcome":{"outcome":"selected","optionId":option}}}),
                    )?;
                    pending.remove(&response_id);
                    Ok(())
                },
            ) {
                updates.permissions.lock().unwrap().remove(id);
                cancel_permission(rpc, id)?;
            }
        }
        _ => return rpc.reject(frame),
    }
    Ok(())
}

struct FormField {
    id: String,
    choices: HashMap<String, String>,
    multiple: bool,
    custom: Option<String>,
}

fn ask(rpc: &Rpc, turn: &Turn<'_>, id: &Value, schema: &Value) -> Result<(), String> {
    let Some(properties) = schema["properties"].as_object() else {
        return rpc.send(json!({"id":id,"result":{"action":"decline"}}));
    };
    let parsed: Option<Vec<_>> = properties
        .iter()
        .filter(|(key, _)| {
            !key.strip_suffix("_other")
                .is_some_and(|base| properties.contains_key(base))
        })
        .map(|(key, value)| {
            let multiple = match value["type"].as_str()? {
                "string" => false,
                "array" => true,
                _ => return None,
            };
            let variant = if multiple {
                &value["items"]["anyOf"]
            } else {
                &value["oneOf"]
            };
            let mut choices = HashMap::new();
            let options = variant
                .as_array()
                .into_iter()
                .flatten()
                .map(|entry| {
                    let value = entry["const"].as_str()?;
                    let label = entry["title"].as_str().unwrap_or(value);
                    choices.insert(label.to_owned(), value.to_owned());
                    Some(QuestionOption {
                        label: label.to_owned(),
                        description: entry["description"].as_str().unwrap_or_default().into(),
                    })
                })
                .collect::<Option<Vec<_>>>()?;
            if multiple && options.is_empty() {
                return None;
            }
            let other = format!("{key}_other");
            let custom = if properties
                .get(&other)
                .is_some_and(|entry| entry["type"] == "string")
            {
                Some(other)
            } else if options.is_empty() {
                Some(key.clone())
            } else {
                None
            };
            let question = Question {
                id: key.clone(),
                header: String::new(),
                text: value["title"].as_str().unwrap_or(key).into(),
                multiple,
                allow_custom: custom.is_some(),
                secret: value["format"] == "password",
                options,
            };
            Some((
                question,
                FormField {
                    id: key.clone(),
                    choices,
                    multiple,
                    custom,
                },
            ))
        })
        .collect();
    let Some(parsed) = parsed else {
        return rpc.send(json!({"id":id,"result":{"action":"decline"}}));
    };
    let (questions, fields): (Vec<_>, Vec<_>) = parsed.into_iter().unzip();
    rpc.ask(turn, id, questions, move |answers| {
        let mut content = serde_json::Map::new();
        for field in &fields {
            let mut selected = Vec::new();
            for answer in &answers[&field.id] {
                if let Some(value) = field.choices.get(answer) {
                    selected.push(json!(value));
                } else if let Some(key) = &field.custom {
                    content.insert(key.clone(), json!(answer));
                }
            }
            if !selected.is_empty() {
                let value = if field.multiple {
                    Value::Array(selected)
                } else {
                    selected.remove(0)
                };
                content.insert(field.id.clone(), value);
            }
        }
        json!({"action":"accept","content":content})
    })
}

#[cfg(test)]
mod quota_tests {
    use super::*;

    #[test]
    fn selects_the_supported_quota_command_without_sending_a_prompt_to_older_clis() {
        for version in ["1.1.11", "1.5.21"] {
            assert_eq!(
                quota_args(version).unwrap(),
                ["--print", "/usage", "--output-format", "stream-json"]
            );
        }
        for version in ["1.5.22", "v1.5.27+build"] {
            assert_eq!(
                quota_args(version).unwrap(),
                ["usage", "--output-format", "stream-json"]
            );
        }
        assert!(quota_args("1.1.10").is_err());
        assert!(quota_args("unknown").is_err());
    }
}

#[cfg(test)]
mod native_diff_tests {
    use super::*;

    #[test]
    fn acp_edit_counts_changed_lines_in_full_file_snapshots() {
        let before: Vec<_> = (1..=2851).map(|line| format!("line {line}")).collect();
        let mut after = before.clone();
        after.splice(
            2000..2004,
            (1..=24).map(|line| format!("second edit {line}")),
        );
        after.splice(150..152, (1..=24).map(|line| format!("first edit {line}")));
        let update = json!({
            "sessionUpdate": "tool_call_update", "toolCallId": "edit", "status": "completed",
            "content": [{
                "type": "diff", "path": "/project/file.txt",
                "oldText": format!("{}\r\n", before.join("\r\n")),
                "newText": format!("{}\n", after.join("\n")),
            }],
        });
        let changes = ThoughtStream::new("test".into()).changes(&update);
        assert_eq!(changes.len(), 1);
        let change = &changes[0];
        assert_eq!((change.added, change.removed), (48, 6));
        assert!(!change.truncated);
        assert!(
            change
                .diff
                .contains(" line 150\n-line 151\n-line 152\n+first edit 1\n")
        );
        assert!(change.diff.contains("-line 2004\n+second edit 1\n"));
        assert!(!change.diff.contains("line 500\n"));
    }

    #[test]
    fn acp_edit_ignores_line_ending_only_changes() {
        assert!(file_change("file.txt", Some("same\r\n"), "same\n").is_none());
        assert!(file_change("file.txt", Some("same\n"), "same").is_some());
        let empty_file = file_change("new.txt", None, "").unwrap();
        assert_eq!((empty_file.added, empty_file.removed), (0, 0));
    }

    #[test]
    fn acp_edits_deduplicate_replayed_status_updates_but_keep_distinct_edits() {
        let mut stream = ThoughtStream::new("test".into());
        let mut update = json!({"sessionUpdate":"tool_call","toolCallId":"edit-1","status":"in_progress",
            "content":[{"type":"diff","path":"/project/file.txt","oldText":"old\n","newText":"new\n"}]});
        let changes = stream.changes(&update);
        assert_eq!(changes.len(), 1);
        assert_eq!((changes[0].added, changes[0].removed), (1, 1));
        assert!(changes[0].diff.contains("-old\n+new\n"));
        update["sessionUpdate"] = json!("tool_call_update");
        update["status"] = json!("completed");
        assert!(stream.changes(&update).is_empty());
        update["toolCallId"] = json!("edit-2");
        assert_eq!(stream.changes(&update).len(), 1);
        update["toolCallId"] = json!("failed-edit");
        update["status"] = json!("failed");
        assert!(stream.changes(&update).is_empty());
    }

    #[test]
    fn catalog_probes_each_model_thought_level_without_leaking_state() {
        let model_options = json!([
            {"value": "neon", "name": "Gemini 4 Neon"},
            {"value": "carbon", "name": "Gemini 4 Carbon"},
            {"value": "orchestrator", "name": "Orchestrator"},
            {"value": "flash", "name": "Gemini 3.8 Flash"},
        ]);
        let make_config = |model: &str, thought: Option<&str>| {
            let mut options = vec![json!({
                "id": "model",
                "category": "model",
                "currentValue": model,
                "options": model_options,
            })];
            match model {
                "neon" => options.push(json!({
                    "id": "thought_level",
                    "category": "thought_level",
                    "currentValue": thought.unwrap_or("medium"),
                    "options": [
                        {"value": "low", "name": "Low"},
                        {"value": "medium", "name": "Medium"},
                        {"value": "high", "name": "High"},
                        {"value": "xhigh", "name": "Extra"},
                    ],
                })),
                "carbon" | "flash" => {
                    let clamped = match thought {
                        Some("xhigh") => "high",
                        Some(level) => level,
                        None => "medium",
                    };
                    options.push(json!({
                        "id": "thought_level",
                        "category": "thought_level",
                        "currentValue": clamped,
                        "options": [
                            {"value": "low", "name": "Low"},
                            {"value": "medium", "name": "Medium"},
                            {"value": "high", "name": "High"},
                        ],
                    }));
                }
                _ => {}
            }
            json!({"sessionId": "s1", "configOptions": options})
        };

        let mut current_model = "neon".to_owned();
        let mut current_thought = Some("xhigh".to_owned());
        let initial = make_config(&current_model, current_thought.as_deref());
        let catalog = catalog_from_session(&initial, |config_id, value| {
            match config_id {
                "model" => {
                    current_model = value.to_owned();
                    current_thought = match value {
                        "orchestrator" => None,
                        "carbon" | "flash" => Some(match current_thought.as_deref() {
                            Some("xhigh") => "high".into(),
                            Some(level) => level.into(),
                            None => "medium".into(),
                        }),
                        _ => Some(current_thought.clone().unwrap_or_else(|| "medium".into())),
                    };
                }
                "thought_level" => current_thought = Some(value.to_owned()),
                _ => return None,
            }
            Some(make_config(&current_model, current_thought.as_deref()))
        })
        .unwrap();

        let by_id = |id: &str| catalog.models.iter().find(|model| model.id == id).unwrap();
        assert_eq!(
            by_id("neon").default_reasoning_effort.as_deref(),
            Some("xhigh")
        );
        assert_eq!(by_id("neon").reasoning_efforts.len(), 4);
        assert_eq!(
            by_id("carbon").default_reasoning_effort.as_deref(),
            Some("high")
        );
        assert_eq!(by_id("carbon").reasoning_efforts.len(), 3);
        assert_eq!(by_id("orchestrator").default_reasoning_effort, None);
        assert!(by_id("orchestrator").reasoning_efforts.is_empty());
        // Restoring the initial baseline prevents orchestrator from dropping flash to "medium".
        assert_eq!(
            by_id("flash").default_reasoning_effort.as_deref(),
            Some("high")
        );
        assert_eq!(by_id("flash").reasoning_efforts.len(), 3);
    }

    #[test]
    fn catalog_discovers_efforts_when_default_model_has_no_thought_level() {
        let model_options = json!([
            {"value": "fixed", "name": "Fixed Model"},
            {"value": "thinking", "name": "Thinking Model"},
        ]);
        let initial = json!({
            "sessionId": "s2",
            "configOptions": [{
                "id": "model",
                "category": "model",
                "currentValue": "fixed",
                "options": model_options,
            }],
        });
        let catalog = catalog_from_session(&initial, |config_id, value| {
            assert_eq!(config_id, "model");
            if value == "thinking" {
                Some(json!({
                    "configOptions": [
                        {"id": "model", "category": "model", "currentValue": "thinking", "options": model_options},
                        {
                            "id": "thought_level",
                            "category": "thought_level",
                            "currentValue": "medium",
                            "options": [
                                {"value": "low", "name": "Low"},
                                {"value": "medium", "name": "Medium"},
                                {"value": "high", "name": "High"},
                            ],
                        },
                    ],
                }))
            } else {
                Some(initial.clone())
            }
        })
        .unwrap();

        let fixed = catalog
            .models
            .iter()
            .find(|model| model.id == "fixed")
            .unwrap();
        assert!(fixed.reasoning_efforts.is_empty());
        assert_eq!(fixed.default_reasoning_effort, None);
        let thinking = catalog
            .models
            .iter()
            .find(|model| model.id == "thinking")
            .unwrap();
        assert_eq!(thinking.reasoning_efforts.len(), 3);
        assert_eq!(thinking.default_reasoning_effort.as_deref(), Some("medium"));
    }
}

#[cfg(test)]
mod native_tool_evidence_tests {
    use super::*;

    #[test]
    fn structured_native_exit_code_and_output_are_evidence_not_completion_status() {
        let native = json!({"kind":"execute","name":"run_command","title":"node test.mjs",
            "rawInput":{"CommandLine":"node test.mjs"},"rawOutput":{"output":"AssertionError: boundary mismatch","exit_code":1}});
        let step = native_tool_step("call", &native, StepStatus::Complete);
        assert_eq!(step.kind, work::StepKind::Command);
        assert_eq!(step.status, StepStatus::Complete);
        assert_eq!(step.exit_code, Some(1));
        assert!(step.text.contains("node test.mjs\nAssertionError"));
        let prose = json!({"kind":"execute","title":"tests passed exit code 0", "rawOutput":"Everything passed; exit code 0"});
        assert_eq!(
            native_tool_step("prose", &prose, StepStatus::Complete).exit_code,
            None
        );
    }

    #[test]
    fn sparse_tool_update_keeps_structured_native_evidence_bounded() {
        let mut details = json!({"kind":"execute","rawInput":{"CommandLine":"node test.mjs"}});
        update_tool_details(
            &mut details,
            &json!({"rawOutput":{"exitCode":0,"output":"x".repeat(16000)}}),
        );
        let step = native_tool_step("call", &details, StepStatus::Complete);
        assert_eq!(step.exit_code, Some(0));
        assert!(step.text.starts_with("node test.mjs\n"));
        assert!(step.text.len() <= MAX_STEP_TEXT);
    }
}

#[cfg(test)]
mod empty_tool_evidence_tests {
    use super::*;
    #[test]
    fn status_only_agent_notifications_do_not_create_blank_tool_steps() {
        let step = native_tool_step(
            "agent",
            &json!({"name":"invoke_subagent"}),
            StepStatus::Complete,
        );
        assert!(!native_tool_has_evidence(&step));
        let exit_only = native_tool_step(
            "command",
            &json!({"rawOutput":{"exit_code":1}}),
            StepStatus::Complete,
        );
        assert!(native_tool_has_evidence(&exit_only));
    }
}

#[cfg(test)]
mod structured_output_tests {
    use super::*;

    #[test]
    fn parses_nested_agy_stream_json_result_and_usage() {
        let step_frame = json!({
            "event": "step_update",
            "step_update": {
                "step_type": "agent_response",
                "text_delta": "{\"rule_id\":\"simple\"}\n",
                "usage": {"input_tokens": 100, "output_tokens": 20, "total_tokens": 120}
            }
        });
        let mut usage = crate::routing::ClassifierUsage::default();
        update_classifier_usage(&mut usage, &step_frame);
        assert_eq!(extract_structured_stream_text(&step_frame), Some("{\"rule_id\":\"simple\"}\n"));
        assert_eq!(usage.total_tokens, Some(120));

        let mut result_frame = json!({
            "event": "result",
            "result": {
                "status": "SUCCESS",
                "response": "{\"rule_id\":\"simple\"}\n",
                "structured_output": {"rule_id": "simple", "tasks": []},
                "usage": {"input_tokens": 10696, "output_tokens": 53, "total_tokens": 10749}
            }
        });
        update_classifier_usage(&mut usage, &result_frame);
        let parsed = parse_structured_result_frame(&mut result_frame, "").unwrap();
        assert_eq!(parsed["rule_id"], "simple");
        assert_eq!(usage.input_tokens, Some(10696));
        assert_eq!(usage.output_tokens, Some(53));
        assert_eq!(usage.total_tokens, Some(10749));
    }

    #[test]
    fn parses_nested_response_text_and_rejects_error_status() {
        let mut response_only = json!({
            "event": "result",
            "result": {
                "status": "SUCCESS",
                "response": "```json\n{\"rule_id\":\"hard\"}\n```"
            }
        });
        let parsed = parse_structured_result_frame(&mut response_only, "").unwrap();
        assert_eq!(parsed["rule_id"], "hard");

        let mut error_frame = json!({
            "event": "result",
            "result": {
                "status": "ERROR",
                "response": "{\"rule_id\":\"simple\"}"
            }
        });
        assert!(parse_structured_result_frame(&mut error_frame, "").is_err());
    }

    #[test]
    fn keeps_flat_result_frame_compatibility() {
        let mut flat = json!({
            "type": "result",
            "structured_output": {"rule_id": "flat-rule"}
        });
        let parsed = parse_structured_result_frame(&mut flat, "").unwrap();
        assert_eq!(parsed["rule_id"], "flat-rule");
    }
}

#[cfg(test)]
mod turbo_permission_tests {
    use super::*;

    #[test]
    fn acp_args_switches_sandbox_to_dangerously_skip_permissions_in_turbo() {
        let standard = acp_args(None, Some("reviewer"), false);
        assert!(standard.contains(&"--sandbox"));
        assert!(!standard.contains(&"--dangerously-skip-permissions"));
        assert!(standard.windows(2).any(|pair| pair == ["--agent", "reviewer"]));

        let turbo = acp_args(None, Some("reviewer"), true);
        assert!(!turbo.contains(&"--sandbox"));
        assert!(turbo.contains(&"--dangerously-skip-permissions"));
        assert!(turbo.windows(2).any(|pair| pair == ["--agent", "reviewer"]));
    }

    #[test]
    fn permission_modes_appends_turbo_without_duplicating_native_modes() {
        let config = json!({
            "configOptions": [{
                "id": "mode",
                "category": "mode",
                "currentValue": "default",
                "options": [
                    {"value": "default", "name": "Default"},
                    {"value": "accept-edits", "name": "Accept edits"},
                    {"value": "auto", "name": "Auto"},
                    {"value": "plan", "name": "Plan"},
                ],
            }],
        });
        let native = native_permission_modes(&config);
        assert_eq!(native.len(), 4);
        assert!(!native.iter().any(|choice| choice.id == "turbo"));

        let catalog_modes = permission_modes(&config);
        assert_eq!(catalog_modes.len(), 5);
        assert_eq!(catalog_modes.last().unwrap().id, "turbo");
        assert_eq!(catalog_modes.last().unwrap().label, "Turbo");

        let with_native_turbo = json!({
            "configOptions": [{
                "id": "mode",
                "category": "mode",
                "currentValue": "turbo",
                "options": [
                    {"value": "default", "name": "Default"},
                    {"value": "turbo", "name": "Turbo"},
                ],
            }],
        });
        let deduped = permission_modes(&with_native_turbo);
        assert_eq!(deduped.iter().filter(|choice| choice.id == "turbo").count(), 1);
    }
}
