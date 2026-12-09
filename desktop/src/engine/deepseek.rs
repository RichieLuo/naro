//! DeepSeek Harness over the official `dsh --profile acp` stdio interface.
mod history;
mod live_text;

use super::acp::{Updates, cancel_permission, prompt_blocks};
use super::*;
use std::sync::{Arc, Mutex};

pub(super) use history::{latest_log, open_log, sessions_root};

const LABEL: &str = "DeepSeek Harness";
const SIGN_IN: &str = "请在目标电脑通过 DeepSeek Harness 配置凭据，或设置 DEEPSEEK_API_KEY。";
const CONTROL: Duration = Duration::from_secs(18);
const SHUTDOWN: Duration = Duration::from_secs(3);
const DEFAULT_PERMISSION_MODE: &str = "workspace-write";

pub(super) fn permission_mode(id: &str) -> Option<PermissionChoice> {
    match id {
        "workspace-write" => Some(PermissionChoice::new(
            id,
            "请求批准",
            "可以编辑工作区。需要授权的操作在 Naro 中审批。",
        )),
        "danger-full-access" => Some(PermissionChoice::new(
            id,
            "完全访问",
            "使用本机账户的文件和网络权限运行，自动批准操作，无需审批。",
        )),
        "read-only" => Some(PermissionChoice::new(
            id,
            "只读",
            "只读沙箱，修改或执行命令需在 Naro 中审批。",
        )),
        _ => None,
    }
}

fn permission_modes() -> Vec<PermissionChoice> {
    ["workspace-write", "danger-full-access", "read-only"]
        .into_iter()
        .filter_map(permission_mode)
        .collect()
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

fn connect(
    cwd: &Path,
    patch: Option<&Path>,
    permission_mode: Option<&str>,
    cancel: &AtomicBool,
) -> Result<Rpc, String> {
    let cwd = strip_windows_verbatim(cwd);
    let mut args = vec!["--profile", "acp"];
    if let Some(patch) = patch {
        args.extend([
            "--patch",
            patch.to_str().ok_or("DeepSeek Harness 配置路径无效")?,
        ]);
    }
    let env: Vec<(&str, &str)> = permission_mode
        .map(|mode| ("DSH_PERMISSION_MODE", mode))
        .into_iter()
        .collect();
    let mut rpc = Rpc::start_with_env(Provider::DeepSeek, &cwd, &args, &env, true)?;
    let reply = rpc
        .control(
            "initialize",
            json!({
                "protocolVersion": 1,
                "clientInfo": {"name": "Naro", "version": env!("CARGO_PKG_VERSION")},
                "clientCapabilities": {}
            }),
            cancel,
        )
        .map_err(|error| {
            if cancel.load(Ordering::Acquire) {
                error
            } else {
                format!("{LABEL} · {error}。请确认安装的 dsh 支持 ACP，并满足其 Node.js 版本要求。")
            }
        })?;
    if reply["protocolVersion"] != 1 {
        return Err(format!("{LABEL} 的 ACP 版本不兼容"));
    }
    Ok(rpc)
}

fn result(frame: Value, method: &str) -> Result<Value, String> {
    if let Some(message) = frame["error"]["message"].as_str() {
        let message = message.to_ascii_lowercase();
        if [
            "api key",
            "api_key",
            "unauthorized",
            "status 401",
            "credential",
        ]
        .iter()
        .any(|term| message.contains(term))
        {
            return Err(SIGN_IN.into());
        }
    }
    rpc_result(frame, method).map_err(|error| format!("{LABEL} · {error}"))
}

fn open_session(
    rpc: &mut Rpc,
    cwd: &Path,
    id: Option<&str>,
    bridge: Option<&crate::orchestration_bridge::McpBridge>,
    cancel: &AtomicBool,
) -> Result<(String, Value), String> {
    let cwd = strip_windows_verbatim(cwd);
    let mut params = json!({"cwd":cwd.as_ref(), "mcpServers":[]});
    if let Some(bridge) = bridge {
        params["mcpServers"] = json!([bridge.acp_config()]);
    }
    let method = if let Some(id) = id {
        if !likely_id(id) {
            return Err("无效的 DeepSeek Harness 会话 ID".into());
        }
        params["sessionId"] = json!(id);
        "session/resume"
    } else {
        "session/new"
    };
    let frame = rpc.request(method, params, cancel, Some(CONTROL), Rpc::reject)?;
    let configuration = result(frame, method)?;
    let session_id = configuration["sessionId"]
        .as_str()
        .or(id)
        .filter(|value| likely_id(value))
        .ok_or("DeepSeek Harness 未返回有效的会话 ID")?;
    if id.is_some_and(|expected| expected != session_id) {
        return Err("DeepSeek Harness 返回了不同的会话 ID".into());
    }
    Ok((session_id.to_owned(), configuration))
}

fn close_session(rpc: &mut Rpc, id: &str) {
    let _ = rpc.request(
        "session/close",
        json!({"sessionId":id}),
        &AtomicBool::new(false),
        Some(SHUTDOWN),
        Rpc::reject,
    );
}

pub(super) fn inventory() -> Result<Inventory, String> {
    let cancel = AtomicBool::new(false);
    let mut rpc = connect(&current_workspace(), None, None, &cancel)?;
    let mut inventory = Inventory::default();
    let mut cursors = HashSet::new();
    let mut ids = HashSet::new();
    let mut params = json!({});
    for _ in 0..20 {
        let page = rpc.control("session/list", params, &cancel)?;
        let rows = page["sessions"]
            .as_array()
            .ok_or("DeepSeek Harness 会话列表格式无效")?;
        inventory.sessions.extend(rows.iter().filter_map(|row| {
            let id = row["sessionId"].as_str().filter(|id| likely_id(id))?;
            let cwd = PathBuf::from(row["cwd"].as_str()?);
            if !cwd.is_absolute() || !cwd.is_dir() || !ids.insert(id.to_owned()) {
                return None;
            }
            Some(history::session(id, cwd, row))
        }));
        let Some(cursor) = page["nextCursor"]
            .as_str()
            .filter(|cursor| !cursor.is_empty())
        else {
            return Ok(inventory);
        };
        if !cursors.insert(cursor.to_owned()) {
            break;
        }
        params = json!({"cursor":cursor});
    }
    inventory.warning = Some("仅载入近期 DeepSeek Harness 会话。".into());
    Ok(inventory)
}

pub(super) fn transcript(session: &Session) -> Result<Transcript, String> {
    history::transcript(session)
}

// ACP uses the serialized tuple as an opaque wire value. Keep readable, stable
// IDs in Naro and preserve the provider route for models from other catalogs.
fn model_id(provider: &str, model: &str) -> String {
    if provider == "deepseek-official" {
        model.to_owned()
    } else {
        format!("{provider}/{model}")
    }
}

fn public_model_id(value: &Value) -> Option<String> {
    let wire = reported_model(value)?;
    let [provider, model] = serde_json::from_str::<[String; 2]>(wire).ok()?;
    Some(model_id(&provider, &model))
}

fn config<'a>(configuration: &'a Value, id: &str) -> Option<&'a Value> {
    configuration["configOptions"]
        .as_array()?
        .iter()
        .find(|option| option["id"] == id && option["type"] == "select")
}

fn choices(option: &Value) -> impl Iterator<Item = &Value> {
    option["options"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|entry| {
            entry["options"].as_array().map_or_else(
                || std::slice::from_ref(entry).iter(),
                |entries| entries.iter(),
            )
        })
}

fn update_model_efforts(model: &mut Model, config: Option<&Value>) {
    let Some(config) = config else { return };
    model.reasoning_efforts = choices(config)
        .filter_map(|option| {
            let id = option["value"].as_str().filter(|id| likely_id(id))?;
            Some(ReasoningChoice {
                id: id.into(),
                label: option["name"].as_str().unwrap_or(id).into(),
            })
        })
        .collect();
    model.default_reasoning_effort = config["currentValue"]
        .as_str()
        .filter(|id| {
            model
                .reasoning_efforts
                .iter()
                .any(|choice| choice.id == *id)
        })
        .map(str::to_owned);
}

fn set_config(
    rpc: &mut Rpc,
    id: &str,
    key: &str,
    value: &Value,
    cancel: &AtomicBool,
    timeout: Duration,
) -> Result<Value, String> {
    let method = "session/set_config_option";
    let frame = rpc.request(
        method,
        json!({"sessionId":id, "configId":key, "value":value}),
        cancel,
        Some(timeout),
        Rpc::reject,
    )?;
    result(frame, method)
}

pub(super) fn models() -> Result<ModelCatalog, String> {
    let scratch = tempfile::tempdir().map_err(|_| "无法读取 DeepSeek Harness 模型目录")?;
    let patch = scratch.path().join("catalog.yml");
    // Discover through a real session without adding a blank conversation to
    // the user's persistent list. Retain the normal profiles and credentials.
    let config_patch = format!(
        "- id: session-persistence-jsonl\n  config:\n    root: {}\n- id: storage-json\n  config:\n    root: {}\n",
        json!(scratch.path().join("sessions")),
        json!(scratch.path().join("storages")),
    );
    std::fs::write(&patch, config_patch).map_err(|_| "无法写入 DeepSeek Harness 临时配置")?;
    let cancel = AtomicBool::new(false);
    let mut rpc = connect(scratch.path(), Some(&patch), None, &cancel)?;
    let (id, state) = open_session(&mut rpc, scratch.path(), None, None, &cancel)?;
    let model_option = config(&state, "model").ok_or("DeepSeek Harness 未返回模型目录")?;
    let current = &model_option["currentValue"];
    let mut catalog = ModelCatalog {
        default_model: public_model_id(current),
        permission_modes: permission_modes(),
        default_permission_mode: Some(DEFAULT_PERMISSION_MODE),
        ..ModelCatalog::default()
    };
    let deadline = Instant::now() + Duration::from_secs(6);
    let mut seen = HashSet::new();
    for choice in choices(model_option) {
        let wire = &choice["value"];
        let Some(model) = public_model_id(wire).filter(|model| seen.insert(model.clone())) else {
            continue;
        };
        let mut item = Model {
            label: choice["name"].as_str().unwrap_or(&model).to_owned(),
            id: model,
            reasoning_efforts: Vec::new(),
            default_reasoning_effort: None,
            fast_mode: false,
            default_fast_mode: None,
        };
        if wire == current {
            update_model_efforts(&mut item, config(&state, "reasoning_effort"));
        } else {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if !remaining.is_zero()
                && let Ok(selected) = set_config(&mut rpc, &id, "model", wire, &cancel, remaining)
            {
                update_model_efforts(&mut item, config(&selected, "reasoning_effort"));
            }
        }
        catalog.models.push(item);
    }
    close_session(&mut rpc, &id);
    if catalog.models.is_empty() {
        return Err("DeepSeek Harness 未返回可用模型。".into());
    }
    Ok(catalog)
}

fn configure(
    rpc: &mut Rpc,
    id: &str,
    mut state: Value,
    options: &ModelOptions,
    cancel: &AtomicBool,
) -> Result<Option<String>, String> {
    if let Some(requested) = options
        .model
        .as_deref()
        .filter(|id| !id.eq_ignore_ascii_case("default"))
    {
        let model = config(&state, "model").ok_or("DeepSeek Harness 未返回模型选项")?;
        let value = choices(model)
            .find(|choice| public_model_id(&choice["value"]).as_deref() == Some(requested))
            .map(|choice| &choice["value"])
            .ok_or("DeepSeek Harness 未提供所选模型。请刷新模型列表后重试。")?;
        if *value != model["currentValue"] {
            state = set_config(rpc, id, "model", value, cancel, CONTROL)?;
        }
    }
    if let Some(effort) = options.reasoning_effort.as_deref() {
        let option = config(&state, "reasoning_effort")
            .ok_or("DeepSeek Harness 的所选模型未提供思考强度选项")?;
        if option["currentValue"] != effort {
            if !choices(option).any(|choice| choice["value"] == effort) {
                return Err("DeepSeek Harness 的所选模型不支持此思考强度".into());
            }
            state = set_config(rpc, id, "reasoning_effort", &json!(effort), cancel, CONTROL)?;
        }
    }
    Ok(config(&state, "model").and_then(|model| public_model_id(&model["currentValue"])))
}

pub(super) fn run(request: &TurnRequest, turn: &Turn<'_>) -> Result<(), String> {
    let bridge = request
        .helper_tools
        .as_ref()
        .map(crate::orchestration_bridge::McpBridge::new)
        .transpose()?;
    let mode = request
        .options
        .permission_mode
        .as_deref()
        .unwrap_or(DEFAULT_PERMISSION_MODE);
    let cwd = strip_windows_verbatim(&request.cwd);
    let live_text_overlay = live_text::Overlay::new().ok();
    let mut rpc = if let Some(overlay) = &live_text_overlay {
        match connect(&cwd, Some(&overlay.path), Some(mode), turn.cancel) {
            Err(_) if !turn.cancel.load(Ordering::Acquire) => {
                // Older/custom DSH installations need not support the overlay.
                // Fall back before opening a session or submitting its prompt.
                connect(&cwd, None, Some(mode), turn.cancel)?
            }
            result => result?,
        }
    } else {
        connect(&cwd, None, Some(mode), turn.cancel)?
    };
    let (id, state) = open_session(
        &mut rpc,
        &cwd,
        request.session_id.as_deref(),
        bridge.as_ref(),
        turn.cancel,
    )?;

    let outcome = (|| {
        if let Some(choice) = permission_mode(mode) {
            turn.send(Event::PermissionMode(choice));
        }
        if let Some(model) = configure(&mut rpc, &id, state, &request.options, turn.cancel)? {
            turn.send(Event::Model(model.clone()));
            turn.send(Event::ReportedModel {
                model,
                source: "deepseek.acp.configOptions".into(),
            });
        }
        turn.send(Event::Session {
            id: id.clone(),
            project_id: None,
            rollout: None,
        });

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
        let mut prompt =
            attachments::with_local_files(&request.prompt, local_files).into_owned();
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
        if let Some(connection) = &request.helper_tools {
            prompt = format!(
                "[Naro Orchestration]\n{}\n\n---\n\n{prompt}",
                connection.instructions_text()
            );
        }

        let pending = Arc::new(Mutex::new(HashSet::new()));
        let mut updates = Updates::default();
        let mut preview = live_text::Preview::default();
        let mut emit = |event| turn.send(event);
        let reply = rpc.request(
            "session/prompt",
            json!({"sessionId":id, "prompt":prompt_blocks(&prompt, turn.images)}),
            turn.cancel,
            None,
            |rpc, frame| {
                let params = &frame["params"];
                if params["sessionId"] == id {
                    match frame["method"].as_str() {
                        Some(live_text::METHOD) if frame.get("id").is_none() => {
                            if params["type"] == "delta" {
                                updates.finish_thought(&mut emit);
                            }
                            preview.observe(params, &mut emit);
                            return Ok(());
                        }
                        Some("session/update") => {
                            let update = &params["update"];
                            if preview.confirm(update, &mut emit) {
                                updates.finish_thought(&mut emit);
                            } else {
                                updates.observe(&harness_tool_kind(update), &mut emit);
                            }
                            return Ok(());
                        }
                        Some("session/request_permission")
                            if let Some(request_id) = frame.get("id") =>
                        {
                            return updates.request_permission(
                                rpc, request_id, params, turn, &pending, LABEL,
                            );
                        }
                        _ => {}
                    }
                }
                rpc.reject(frame)
            },
        );
        preview.clear(&mut emit);
        let outstanding = std::mem::take(&mut *pending.lock().unwrap());
        if turn.cancel.load(Ordering::Acquire) {
            let _ = rpc.send(json!({"method":"session/cancel", "params":{"sessionId":id}}));
            for request_id in outstanding {
                let _ = cancel_permission(&rpc, &request_id);
            }
            return Err("已停止".into());
        }
        updates.finish_thought(&mut emit);
        match result(reply?, "session/prompt")?["stopReason"].as_str() {
            Some("end_turn") => Ok(()),
            Some("cancelled") => Err("已停止".into()),
            Some(reason) => Err(format!("{LABEL} · {}", short(reason, 100))),
            None => Err("DeepSeek Harness 未返回结束原因".into()),
        }
    })();
    close_session(&mut rpc, &id);
    outcome
}

fn harness_tool_kind(update: &Value) -> std::borrow::Cow<'_, Value> {
    if update["sessionUpdate"] != "tool_call" || update["kind"] != "other" {
        return std::borrow::Cow::Borrowed(update);
    }
    let kind = match update["title"].as_str() {
        Some("bash" | "pwsh") => "execute",
        Some("read") => "read",
        Some("write" | "edit" | "apply_patch") => "edit",
        Some("glob" | "grep" | "web_search") => "search",
        Some("web_fetch") => "fetch",
        _ => return std::borrow::Cow::Borrowed(update),
    };
    let mut value = update.clone();
    value["kind"] = json!(kind);
    std::borrow::Cow::Owned(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deepseek_permission_modes_expose_and_validate_dsh_presets() {
        let modes = permission_modes();
        let ids: Vec<_> = modes.iter().map(|mode| mode.id.as_str()).collect();
        assert_eq!(ids, ["workspace-write", "danger-full-access", "read-only"]);
        assert!(validate_permission_mode(Provider::DeepSeek, Some("workspace-write")).is_ok());
        assert!(validate_permission_mode(Provider::DeepSeek, Some("danger-full-access")).is_ok());
        assert!(validate_permission_mode(Provider::DeepSeek, Some("read-only")).is_ok());
        assert!(validate_permission_mode(Provider::DeepSeek, Some("unknown")).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn deepseek_strips_windows_verbatim_prefix_from_paths() {
        assert_eq!(
            strip_windows_verbatim(Path::new(r"\\?\D:\")),
            Path::new(r"D:\")
        );
        assert_eq!(
            strip_windows_verbatim(Path::new(r"\\?\D:\WorkSpace\Naro")),
            Path::new(r"D:\WorkSpace\Naro")
        );
        assert_eq!(
            strip_windows_verbatim(Path::new(r"\\?\UNC\server\share\repo")),
            Path::new(r"\\server\share\repo")
        );
        assert_eq!(
            strip_windows_verbatim(Path::new(r"D:\WorkSpace\Naro")),
            Path::new(r"D:\WorkSpace\Naro")
        );
    }
}
