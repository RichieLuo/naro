//! Role-scoped per-run MCP stdio bridge for Naro Orchestration.
//! Exposes Coordinator tools to lead sessions and Worker tools to dispatched worker sessions.
use crate::orchestration::{ToolConnection, ToolRole};
use serde_json::{Value, json};
use std::io::{BufRead, Read, Write};
use std::time::Duration;

pub const MCP_SERVER_NAME: &str = "naro_orchestration";
const CONNECTION_FILE_ENV: &str = "NARO_ORCHESTRATION_CONNECTION_FILE";
const MAX_FRAME: usize = 4 * 1024 * 1024;

pub fn coordinator_tool_definitions() -> Value {
    let request_id = json!({"type":"string","description":"Optional idempotency key."});
    json!([
        {
            "name": "naro_worker_start",
            "description": "Start an asynchronous worker agent. Returns immediately; after starting independent workers (up to 4), END YOUR TURN so Naro can automatically wake you when results or questions arrive.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "spec": {"type":"string","minLength":1,"description":"Self-contained task instructions (goal, scope, constraints, verification evidence). Optional if task_id is provided."},
                    "title": {"type":"string","description":"Short 3-8 word label shown in the Worker Dock UI."},
                    "agent": {"type":"string","enum":["claude","codex","antigravity","grok","deepseek","muse"],"description":"Engine to run the worker on (defaults to your own engine)."},
                    "model": {"type":"string","description":"Optional specific model ID."},
                    "reasoning_effort": {"type":"string","description":"Optional reasoning effort level."},
                    "permission_mode": {"type":"string","description":"Optional permission mode."},
                    "worktree": {"type":"string","enum":["current","new"],"default":"current","description":"'current' shares the workspace (default); 'new' creates an isolated Git worktree & branch for parallel code edits."},
                    "workspace_policy": {"type":"string","enum":["shared","worktree"],"description":"Team workspace policy for this worker (defaults to the team default)."},
                    "member_id": {"type":"string","description":"Target team member id from the roster (required in team mode)."},
                    "new_session": {"type":"boolean","default":false,"description":"Force a fresh sub-session instead of reusing the member's existing idle sub-session."},
                    "task_id": {"type":"string","description":"Optional existing ready DAG task_id from naro_task_create."},
                    "keep_open": {"type":"boolean","default":false,"description":"Keep the worker highlighted after completion."},
                    "request_id": request_id
                },
                "required": []
            }
        },
        {
            "name": "naro_worker_send",
            "description": "Send follow-up instructions or guidance to a worker in ANY state (queued/steered if running, or automatically reopens its session if finished).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "dispatch_id": {"type":"string","minLength":1,"description":"Worker dispatch_id."},
                    "message": {"type":"string","minLength":1,"description":"Message or follow-up instructions."},
                    "interrupt": {"type":"boolean","default":false,"description":"If true, steer/interrupt a busy worker immediately instead of waiting for its current turn."}
                },
                "required": ["dispatch_id", "message"]
            }
        },
        {
            "name": "naro_reply",
            "description": "Answer a worker's pending question by message_id and automatically wake the worker.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "message_id": {"type":"string","minLength":1,"description":"The message_id from the worker's question."},
                    "body": {"type":"string","minLength":1,"description":"Your clear answer."}
                },
                "required": ["message_id", "body"]
            }
        },
        {
            "name": "naro_worker_list",
            "description": "List all workers in the current orchestration run with their live status, progress note, worktree branch, and summary.",
            "inputSchema": {"type":"object","properties":{},"required":[]}
        },
        {
            "name": "naro_worker_read",
            "description": "Read a worker's full output, summary, modified files, and Git worktree diff (if isolated).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "dispatch_id": {"type":"string","minLength":1,"description":"Worker dispatch_id."}
                },
                "required": ["dispatch_id"]
            }
        },
        {
            "name": "naro_worker_stop",
            "description": "Stop a running worker.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "dispatch_id": {"type":"string","minLength":1,"description":"Worker dispatch_id."}
                },
                "required": ["dispatch_id"]
            }
        },
        {
            "name": "naro_task_create",
            "description": "Create a DAG task node with optional dependency task IDs (`deps`). Ready tasks can be dispatched via naro_worker_start(task_id=...).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "title": {"type":"string","description":"Short task title."},
                    "spec": {"type":"string","minLength":1,"description":"Self-contained task specification."},
                    "deps": {"type":"array","items":{"type":"string"},"description":"Optional list of task_ids that must complete before this task becomes ready."},
                    "member_id": {"type":"string","description":"Team member id this task is assigned to (team mode)."},
                    "workspace_policy": {"type":"string","enum":["shared","worktree"],"description":"Workspace policy for this task (team mode)."},
                    "request_id": request_id
                },
                "required": ["spec"]
            }
        },
        {
            "name": "naro_task_list",
            "description": "List DAG tasks in the current orchestration run.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "ready_only": {"type":"boolean","default":false,"description":"Only return tasks whose dependencies are satisfied and ready to start."}
                },
                "required": []
            }
        },
        {
            "name": "naro_team_propose_plan",
            "description": "Submit a structured plan + division of labour for the team and wait for the user to approve it in the UI. Do NOT call naro_worker_start before approval (it will be rejected).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "summary": {"type":"string","minLength":1,"description":"Overall plan and division-of-labour rationale."},
                    "items": {
                        "type":"array",
                        "minItems":1,
                        "description":"Plan items, one per dispatched unit of work.",
                        "items": {
                            "type":"object",
                            "properties": {
                                "task_key": {"type":"string","minLength":1,"description":"Unique short key within this plan (referenced by deps)."},
                                "member_id": {"type":"string","minLength":1,"description":"Non-manager team member id from the roster."},
                                "title": {"type":"string","minLength":1,"description":"Short task title."},
                                "spec": {"type":"string","minLength":1,"description":"Self-contained task description + acceptance criteria."},
                                "deps": {"type":"array","items":{"type":"string"},"description":"Optional upstream task_keys that must complete first."},
                                "workspace_policy": {"type":"string","enum":["shared","worktree"],"description":"Workspace isolation (defaults to team default)."}
                            },
                            "required": ["task_key", "member_id", "title", "spec"]
                        }
                    }
                },
                "required": ["summary", "items"]
            }
        },
        {
            "name": "naro_member_reject",
            "description": "Reject a member's report and send it back for rework (reopens its same sub-session with full context).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "member_id": {"type":"string","description":"Member id from the roster."},
                    "dispatch_id": {"type":"string","description":"Specific dispatch id (alternative to member_id)."},
                    "feedback": {"type":"string","minLength":1,"description":"Clear rejection reason and required changes."}
                },
                "required": ["feedback"]
            }
        },
        {
            "name": "naro_member_inspect",
            "description": "Read-only inspect of a member's status, progress, rework count, recent output/files, worktree diff, and conversation excerpt.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "member_id": {"type":"string","description":"Member id from the roster."},
                    "dispatch_id": {"type":"string","description":"Specific dispatch id (alternative to member_id)."},
                    "max_chars": {"type":"integer","minimum":500,"description":"Max characters for the conversation excerpt (default 12000)."}
                },
                "required": []
            }
        }
    ])
}

pub fn worker_tool_definitions() -> Value {
    json!([
        {
            "name": "naro_progress",
            "description": "Post a short live progress note visible in the UI Worker Dock. Passive: never interrupts or wakes the coordinator.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "note": {"type":"string","minLength":1,"description":"Concise status note (e.g. 'Running cargo test')."}
                },
                "required": ["note"]
            }
        },
        {
            "name": "naro_ask",
            "description": "Ask the coordinator a clarifying question, then IMMEDIATELY END YOUR TURN. Naro will wake you with the answer.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "question": {"type":"string","minLength":1,"description":"Clear question for the coordinator."}
                },
                "required": ["question"]
            }
        },
        {
            "name": "naro_escalate",
            "description": "Report a blocker that prevents continuing without coordinator intervention, then end your turn.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "reason": {"type":"string","minLength":1,"description":"Short blocker headline."},
                    "details": {"type":"string","description":"Detailed context on what is blocked."}
                },
                "required": ["reason"]
            }
        },
        {
            "name": "naro_worker_done",
            "description": "Settle your assigned task and wake the coordinator with your final report. Call exactly once when finished, then end your turn.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "outcome": {"type":"string","enum":["succeeded","failed"],"default":"succeeded","description":"'succeeded' when you finished the work (even if checks found bugs); 'failed' only when unable to execute."},
                    "summary": {"type":"string","minLength":1,"description":"Concise report: what you did, what you found/verified, and anything remaining."},
                    "files_modified": {"type":"array","items":{"type":"string"},"description":"Optional list of modified file paths."}
                },
                "required": ["outcome", "summary"]
            }
        }
    ])
}

pub fn tool_definitions_for(role: ToolRole) -> Value {
    let mut definitions = match role {
        ToolRole::Browser | ToolRole::BrowserAndConversationReferences => {
            Value::Array(crate::browser_bridge::definitions())
        }
        ToolRole::ConversationReferences => Value::Array(Vec::new()),
        ToolRole::Coordinator | ToolRole::CoordinatorAndConversationReferences => {
            coordinator_tool_definitions()
        }
        ToolRole::Worker => worker_tool_definitions(),
    };
    if role.has_conversation_references()
        && let Some(tools) = definitions.as_array_mut()
    {
        tools.push(crate::service::references::tool_definition());
    }
    definitions
}

pub fn is_allowed_tool(role: ToolRole, name: &str) -> bool {
    if name == crate::service::references::READ_TOOL {
        return role.has_conversation_references();
    }
    match role {
        ToolRole::Browser | ToolRole::BrowserAndConversationReferences => {
            crate::browser_bridge::operation(name).is_some()
        }
        ToolRole::ConversationReferences => false,
        ToolRole::Coordinator | ToolRole::CoordinatorAndConversationReferences => matches!(
            name,
            "naro_worker_start"
                | "naro_worker_send"
                | "naro_reply"
                | "naro_worker_list"
                | "naro_worker_read"
                | "naro_worker_stop"
                | "naro_task_create"
                | "naro_task_list"
                | "naro_team_propose_plan"
                | "naro_member_reject"
                | "naro_member_inspect"
        ),
        ToolRole::Worker => matches!(
            name,
            "naro_progress" | "naro_ask" | "naro_escalate" | "naro_worker_done"
        ),
    }
}

fn validate_connection(connection: &ToolConnection) -> Result<reqwest::Url, String> {
    let endpoint = reqwest::Url::parse(&connection.endpoint)
        .map_err(|_| "Invalid Naro orchestration endpoint")?;
    let loopback = endpoint
        .host_str()
        .and_then(|host| {
            host.trim_matches(['[', ']'])
                .parse::<std::net::IpAddr>()
                .ok()
        })
        .is_some_and(|address| address.is_loopback());
    if endpoint.scheme() != "http"
        || !loopback
        || !endpoint.username().is_empty()
        || endpoint.password().is_some()
        || endpoint.query().is_some()
        || endpoint.fragment().is_some()
        || connection.token.is_empty()
        || connection.token.len() > 4096
        || !connection.token.bytes().all(|byte| byte.is_ascii_graphic())
    {
        return Err("Invalid Naro orchestration connection".into());
    }
    Ok(endpoint)
}

pub struct ToolResult {
    pub value: Value,
    pub success: bool,
}

pub fn call(
    connection: &ToolConnection,
    name: &str,
    arguments: &Value,
) -> Result<ToolResult, String> {
    if !is_allowed_tool(connection.role, name) || !arguments.is_object() {
        return Err("Invalid Naro orchestration tool call".into());
    }
    let endpoint = validate_connection(connection)?;
    let body = serde_json::to_vec(&json!({"name": name, "arguments": arguments}))
        .map_err(|_| "Cannot encode Naro orchestration request")?;
    if body.len() > MAX_FRAME {
        return Err("Naro orchestration request exceeded size limit".into());
    }
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|_| "Cannot initialize Naro orchestration connection")?;
    let response = client
        .post(endpoint)
        .bearer_auth(&connection.token)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body)
        .send()
        .map_err(|_| "Naro orchestration host is unavailable or timed out")?;
    let success = response.status().is_success();
    let mut bytes = Vec::new();
    response
        .take(MAX_FRAME as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Cannot read Naro orchestration response")?;
    if bytes.len() > MAX_FRAME {
        return Err("Naro orchestration response exceeded size limit".into());
    }
    let mut value: Value = serde_json::from_slice(&bytes)
        .map_err(|_| "Invalid JSON from Naro orchestration host")?;
    redact(&mut value, &connection.token);
    Ok(ToolResult { value, success })
}

fn redact(value: &mut Value, token: &str) {
    match value {
        Value::String(text) => *text = text.replace(token, "[redacted]"),
        Value::Array(values) => values.iter_mut().for_each(|v| redact(v, token)),
        Value::Object(fields) => {
            let original = std::mem::take(fields);
            for (key, mut val) in original {
                redact(&mut val, token);
                fields.insert(key.replace(token, "[redacted]"), val);
            }
        }
        _ => {}
    }
}

pub struct McpBridge {
    connection: tempfile::NamedTempFile,
    executable: std::path::PathBuf,
    role: ToolRole,
}

impl McpBridge {
    pub fn new(connection: &ToolConnection) -> Result<Self, String> {
        validate_connection(connection)?;
        let mut file = tempfile::NamedTempFile::new()
            .map_err(|_| "Cannot create private Naro orchestration connection")?;
        serde_json::to_writer(
            &mut file,
            &json!({
                "endpoint": connection.endpoint,
                "token": connection.token,
                "role": connection.role,
            }),
        )
        .map_err(|_| "Cannot encode private Naro orchestration connection")?;
        file.flush()
            .map_err(|_| "Cannot write private Naro orchestration connection")?;
        Ok(Self {
            connection: file,
            executable: std::env::current_exe()
                .map_err(|_| "Cannot locate Naro orchestration executable")?,
            role: connection.role,
        })
    }

    pub fn role(&self) -> ToolRole {
        self.role
    }

    pub fn server_config(&self) -> Value {
        json!({
            "command": self.executable,
            "args": ["--orchestration-mcp"],
            "env": {CONNECTION_FILE_ENV: self.connection.path()}
        })
    }

    pub fn claude_config(&self) -> String {
        let mut config = self.server_config();
        config["type"] = json!("stdio");
        config["timeout"] = json!(65000);
        json!({"mcpServers": {MCP_SERVER_NAME: config}}).to_string()
    }

    pub fn acp_config(&self) -> Value {
        json!({
            "name": MCP_SERVER_NAME,
            "command": self.executable,
            "args": ["--orchestration-mcp"],
            "env": [{"name": CONNECTION_FILE_ENV, "value": self.connection.path()}]
        })
    }
}

pub fn run_stdio() -> Result<(), String> {
    let path = std::env::var_os(CONNECTION_FILE_ENV)
        .ok_or("Naro orchestration bridge requires a per-run connection")?;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(|_| "Cannot open private Naro orchestration connection")?
        .take(16 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Cannot read private Naro orchestration connection")?;
    if bytes.len() > 16 * 1024 {
        return Err("Invalid private Naro orchestration connection".into());
    }
    let value: Value = serde_json::from_slice(&bytes)
        .map_err(|_| "Invalid private Naro orchestration connection")?;
    let role: ToolRole = serde_json::from_value(value["role"].clone())
        .unwrap_or(ToolRole::Coordinator);
    let connection = ToolConnection {
        endpoint: value["endpoint"]
            .as_str()
            .ok_or("Missing Naro orchestration endpoint")?
            .into(),
        token: value["token"]
            .as_str()
            .ok_or("Missing Naro orchestration token")?
            .into(),
        role,
        instructions: String::new(),
    };
    validate_connection(&connection)?;
    serve(
        std::io::stdin().lock(),
        std::io::stdout().lock(),
        &connection,
    )
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

fn tool_result(result: Result<ToolResult, String>) -> Value {
    let (value, success) = match result {
        Ok(result) => (result.value, result.success),
        Err(error) => (json!({"error": error}), false),
    };
    json!({"content":[{"type":"text","text":value.to_string()}],"isError":!success})
}

fn serve(
    mut reader: impl BufRead,
    mut writer: impl Write,
    connection: &ToolConnection,
) -> Result<(), String> {
    let mut initialized = false;
    let mut ready = false;
    let mut line = Vec::new();
    loop {
        line.clear();
        let count = (&mut reader)
            .take(MAX_FRAME as u64 + 1)
            .read_until(b'\n', &mut line)
            .map_err(|_| "Cannot read Naro MCP input")?;
        if count == 0 {
            return Ok(());
        }
        if line.len() > MAX_FRAME {
            return Err("Naro MCP input exceeded size limit".into());
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let response = match serde_json::from_slice::<Value>(&line) {
            Err(_) => rpc_error(Value::Null, -32700, "Invalid JSON"),
            Ok(frame) => {
                let id = frame.get("id").cloned();
                let method = frame["method"].as_str();
                if !frame.is_object()
                    || frame["jsonrpc"] != "2.0"
                    || method.is_none()
                    || id
                        .as_ref()
                        .is_some_and(|id| !id.is_null() && !id.is_string() && !id.is_number())
                {
                    rpc_error(Value::Null, -32600, "Invalid request")
                } else if id.is_none() {
                    if initialized && method == Some("notifications/initialized") {
                        ready = true;
                    }
                    continue;
                } else {
                    let id = id.unwrap();
                    let result = match method.unwrap() {
                        "initialize" if !initialized => {
                            initialized = true;
                            let requested = frame["params"]["protocolVersion"].as_str();
                            let version = match requested {
                                Some(
                                    version @ ("2024-11-05" | "2025-03-26" | "2025-06-18"
                                    | "2025-11-25"),
                                ) => version,
                                _ => "2025-11-25",
                            };
                            json!({
                                "protocolVersion": version,
                                "capabilities": {"tools": {}},
                                "serverInfo": {"name": "naro-orchestration", "version": env!("CARGO_PKG_VERSION")}
                            })
                        }
                        "ping" => json!({}),
                        _ if !ready => {
                            write_frame(
                                &mut writer,
                                &rpc_error(id, -32002, "MCP is not initialized"),
                            )?;
                            continue;
                        }
                        "tools/list" => json!({"tools": tool_definitions_for(connection.role)}),
                        "tools/call" => {
                            let params = &frame["params"];
                            let Some(name) = params["name"]
                                .as_str()
                                .filter(|name| is_allowed_tool(connection.role, name))
                            else {
                                write_frame(
                                    &mut writer,
                                    &rpc_error(id, -32602, "Unknown Naro orchestration tool"),
                                )?;
                                continue;
                            };
                            let empty = json!({});
                            let arguments = params.get("arguments").unwrap_or(&empty);
                            if !arguments.is_object() {
                                write_frame(
                                    &mut writer,
                                    &rpc_error(id, -32602, "Tool arguments must be an object"),
                                )?;
                                continue;
                            }
                            tool_result(call(connection, name, arguments))
                        }
                        _ => {
                            write_frame(&mut writer, &rpc_error(id, -32601, "Unknown MCP method"))?;
                            continue;
                        }
                    };
                    json!({"jsonrpc":"2.0","id":id,"result":result})
                }
            }
        };
        write_frame(&mut writer, &response)?;
    }
}

fn write_frame(writer: &mut impl Write, frame: &Value) -> Result<(), String> {
    let encoded = serde_json::to_string(frame).map_err(|_| "Cannot encode Naro MCP response")?;
    writer
        .write_all(encoded.as_bytes())
        .and_then(|()| writer.write_all(b"\n"))
        .and_then(|()| writer.flush())
        .map_err(|_| "Cannot write Naro MCP response".to_owned())
}
