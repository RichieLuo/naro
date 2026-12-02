//! Per-run CLI MCP bridge for Naro Smart Teams.
//! Exposes concise, natural team delegation tools to the lead agent.
use crate::collaboration::ToolConnection;
use serde_json::{Value, json};
use std::io::{BufRead, Read, Write};
use std::time::Duration;

pub const MCP_SERVER_NAME: &str = "naro_helpers";
const CONNECTION_FILE_ENV: &str = "NARO_COLLABORATION_CONNECTION_FILE";
const MAX_FRAME: usize = 4 * 1024 * 1024;

pub const CALLER_INSTRUCTIONS: &str = "Naro Smart Team is active for this conversation. You are the lead agent and can collaborate with configured team members whenever parallel work, another model's strengths, or an independent review is helpful. Keep handling simple tasks directly with your own tools. When delegating:\n1. Use naro_start_helper with profile_id and a clear goal (plus optional context/scope). Members run directly in the project workspace with their configured tools and permissions, and multiple members can run in parallel.\n2. Use naro_wait_helper to wait for a member to finish and receive its reply and changed files in this same turn.\n3. Use naro_message_helper to ask follow-up questions, request fixes, or continue the same member's session.\n4. Use naro_helper_status anytime to inspect active/completed tasks. Synthesize and verify results before replying to the user.";

pub fn caller_instructions(profiles: &[crate::collaboration::Profile]) -> String {
    if profiles.is_empty() {
        return CALLER_INSTRUCTIONS.to_owned();
    }
    let mut lines = vec![CALLER_INSTRUCTIONS.to_owned(), String::new(), "Available team members (ready to delegate directly via naro_start_helper):".to_owned()];
    for p in profiles {
        let model = p.model.as_deref().unwrap_or("CLI default");
        let mode = if p.read_only {
            "read-only / analysis".to_owned()
        } else if let Some(perm) = p.permission_mode.as_deref() {
            format!("read/write ({perm})")
        } else {
            "read/write (CLI default)".to_owned()
        };
        let purpose = if p.purpose.trim().is_empty() {
            String::new()
        } else {
            format!(" | specialty: {}", p.purpose.trim())
        };
        lines.push(format!(
            "- {} (profile_id: \"{}\", engine: {}, model: {}, mode: {}{})",
            p.name,
            p.id,
            p.provider.label(),
            model,
            mode,
            purpose
        ));
    }
    lines.join("\n")
}

pub fn tool_definitions() -> Value {
    let operation = json!({"type":"string","description":"Optional idempotency UUID."});
    let helper = json!({"type":"string","minLength":1,"description":"The member task ID returned by naro_start_helper."});
    json!([
        {
            "name":"naro_start_helper",
            "description":"Delegate a task to a configured Smart Team member. The member starts immediately in the project workspace with its configured engine, model, and permissions. Multiple members can run in parallel. Call naro_helper_status first to inspect available profile_ids.",
            "inputSchema":{
                "type":"object",
                "properties":{
                    "profile_id":{"type":"string","minLength":1,"description":"Member profile_id from naro_helper_status."},
                    "goal":{"type":"string","minLength":1,"description":"Clear task description for the team member."},
                    "context":{"type":"string","description":"Optional relevant background, file paths, or constraints."},
                    "scope":{"type":"string","description":"Optional target files or area to focus on."},
                    "expected_return":{"type":"string","description":"Optional expected deliverable or output format."},
                    "assignment_reason":{"type":"string","description":"Optional brief reason for delegating to this member."},
                    "constraints":{"type":"string","description":"Optional constraints or boundaries."},
                    "allowed_actions":{"type":"string","description":"Optional note on allowed actions."},
                    "work_key":{"type":"string","maxLength":128,"description":"Optional deduplication key for the same logical task."},
                    "operation_id":operation
                },
                "required":["profile_id","goal"]
            }
        },
        {
            "name":"naro_message_helper",
            "description":"Send follow-up instructions, feedback, or an answer to an existing team member in its same session.",
            "inputSchema":{
                "type":"object",
                "properties":{
                    "helper_id":helper,
                    "text":{"type":"string","minLength":1,"description":"Follow-up message or instructions."},
                    "question_id":{"type":"string","minLength":1,"description":"Optional pending question ID to answer."},
                    "answers":{"type":"object","additionalProperties":{"type":"array","items":{"type":"string"}},"description":"Structured answers keyed by question item ID."},
                    "operation_id":operation
                },
                "required":["helper_id","text"]
            }
        },
        {
            "name":"naro_wait_helper",
            "description":"Wait for a team member to complete (or pause for user approval/input) and return its output, status, and changed files in this same turn.",
            "inputSchema":{
                "type":"object",
                "properties":{
                    "helper_id":helper,
                    "timeout_seconds":{"type":"integer","minimum":1,"maximum":300,"default":120}
                },
                "required":["helper_id"]
            }
        },
        {
            "name":"naro_helper_status",
            "description":"List configured Smart Team members (profiles) and active/completed delegated tasks. Optionally pass helper_id to inspect one member task.",
            "inputSchema":{
                "type":"object",
                "properties":{"helper_id":helper},
                "required":[]
            }
        },
        {
            "name":"naro_stop_helper",
            "description":"Stop a running team member task.",
            "inputSchema":{
                "type":"object",
                "properties":{"helper_id":helper,"operation_id":operation},
                "required":["helper_id"]
            }
        }
    ])
}

pub fn is_helper_tool(name: &str) -> bool {
    matches!(
        name,
        "naro_start_helper"
            | "naro_message_helper"
            | "naro_wait_helper"
            | "naro_helper_status"
            | "naro_stop_helper"
    )
}

fn validate_connection(connection: &ToolConnection) -> Result<reqwest::Url, String> {
    let endpoint =
        reqwest::Url::parse(&connection.endpoint).map_err(|_| "Invalid Naro helper endpoint")?;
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
        return Err("Invalid Naro helper connection".into());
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
    if !is_helper_tool(name) || !arguments.is_object() {
        return Err("Invalid Naro helper tool call".into());
    }
    let endpoint = validate_connection(connection)?;
    let body = serde_json::to_vec(&json!({"name":name,"arguments":arguments}))
        .map_err(|_| "Cannot encode Naro helper request")?;
    if body.len() > MAX_FRAME {
        return Err("Naro helper request exceeded the size limit".into());
    }
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(315))
        .build()
        .map_err(|_| "Cannot initialize Naro helper connection")?;
    let response = client
        .post(endpoint)
        .bearer_auth(&connection.token)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body)
        .send()
        .map_err(|_| "Naro helper host is unavailable or the request timed out")?;
    let success = response.status().is_success();
    let mut bytes = Vec::new();
    response
        .take(MAX_FRAME as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Cannot read Naro helper response")?;
    if bytes.len() > MAX_FRAME {
        return Err("Naro helper response exceeded the size limit".into());
    }
    let mut value: Value =
        serde_json::from_slice(&bytes).map_err(|_| "Invalid JSON from Naro helper host")?;
    redact(&mut value, &connection.token);
    Ok(ToolResult { value, success })
}

fn redact(value: &mut Value, token: &str) {
    match value {
        Value::String(text) => *text = text.replace(token, "[redacted]"),
        Value::Array(values) => values.iter_mut().for_each(|value| redact(value, token)),
        Value::Object(fields) => {
            let original = std::mem::take(fields);
            for (key, mut value) in original {
                redact(&mut value, token);
                fields.insert(key.replace(token, "[redacted]"), value);
            }
        }
        _ => {}
    }
}

pub struct McpBridge {
    connection: tempfile::NamedTempFile,
    executable: std::path::PathBuf,
}

impl McpBridge {
    pub fn new(connection: &ToolConnection) -> Result<Self, String> {
        validate_connection(connection)?;
        let mut file = tempfile::NamedTempFile::new()
            .map_err(|_| "Cannot create private Naro helper connection")?;
        serde_json::to_writer(
            &mut file,
            &json!({"endpoint":connection.endpoint,"token":connection.token}),
        )
        .map_err(|_| "Cannot encode private Naro helper connection")?;
        file.flush()
            .map_err(|_| "Cannot write private Naro helper connection")?;
        Ok(Self {
            connection: file,
            executable: std::env::current_exe()
                .map_err(|_| "Cannot locate Naro helper bridge executable")?,
        })
    }

    pub fn server_config(&self) -> Value {
        json!({
            "command":self.executable,
            "args":["--collaboration-mcp"],
            "env":{CONNECTION_FILE_ENV:self.connection.path()}
        })
    }

    pub fn claude_config(&self) -> String {
        let mut config = self.server_config();
        config["type"] = json!("stdio");
        config["timeout"] = json!(320000);
        json!({"mcpServers":{MCP_SERVER_NAME:config}}).to_string()
    }

    pub fn acp_config(&self) -> Value {
        json!({
            "name": MCP_SERVER_NAME,
            "command": self.executable,
            "args": ["--collaboration-mcp"],
            "env": [{"name": CONNECTION_FILE_ENV, "value": self.connection.path()}]
        })
    }
}

pub fn run_stdio() -> Result<(), String> {
    let path = std::env::var_os(CONNECTION_FILE_ENV)
        .ok_or("Naro helper bridge requires a per-run connection")?;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(|_| "Cannot open private Naro helper connection")?
        .take(16 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Cannot read private Naro helper connection")?;
    if bytes.len() > 16 * 1024 {
        return Err("Invalid private Naro helper connection".into());
    }
    let value: Value =
        serde_json::from_slice(&bytes).map_err(|_| "Invalid private Naro helper connection")?;
    let connection = ToolConnection {
        endpoint: value["endpoint"]
            .as_str()
            .ok_or("Missing Naro helper endpoint")?
            .into(),
        token: value["token"]
            .as_str()
            .ok_or("Missing Naro helper token")?
            .into(),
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
        Err(error) => (json!({"error":error}), false),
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
            return Err("Naro MCP input exceeded the size limit".into());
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
                            json!({"protocolVersion":version,"capabilities":{"tools":{}},
                                "serverInfo":{"name":"naro-collaboration","version":env!("CARGO_PKG_VERSION")}})
                        }
                        "ping" => json!({}),
                        _ if !ready => {
                            write_frame(
                                &mut writer,
                                &rpc_error(id, -32002, "MCP is not initialized"),
                            )?;
                            continue;
                        }
                        "tools/list" => json!({"tools":tool_definitions()}),
                        "tools/call" => {
                            let params = &frame["params"];
                            let Some(name) =
                                params["name"].as_str().filter(|name| is_helper_tool(name))
                            else {
                                write_frame(
                                    &mut writer,
                                    &rpc_error(id, -32602, "Unknown Naro helper tool"),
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
    serde_json::to_writer(&mut *writer, frame).map_err(|_| "Cannot encode Naro MCP output")?;
    writer
        .write_all(b"\n")
        .and_then(|_| writer.flush())
        .map_err(|_| "Cannot write Naro MCP output".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connection() -> ToolConnection {
        ToolConnection {
            endpoint: "http://127.0.0.1:9/tools".into(),
            token: "opaque-per-run-secret".into(),
            instructions: String::new(),
        }
    }

    #[test]
    fn schemas_expose_concise_team_tools() {
        let definitions = tool_definitions();
        let definitions = definitions.as_array().unwrap();
        assert_eq!(definitions.len(), 5);
        for tool in definitions {
            assert!(is_helper_tool(tool["name"].as_str().unwrap()));
        }
        assert_eq!(
            definitions[0]["inputSchema"]["required"],
            json!(["profile_id", "goal"])
        );
        assert_eq!(
            definitions[2]["inputSchema"]["properties"]["timeout_seconds"]["maximum"],
            300
        );
        assert_eq!(
            definitions[1]["inputSchema"]["required"],
            json!(["helper_id", "text"])
        );
        assert!(!is_helper_tool("approve"));
        assert!(!is_helper_tool("naro_approve_helper"));
    }

    #[test]
    fn mcp_config_contains_only_a_private_file_reference() {
        let connection = connection();
        let bridge = McpBridge::new(&connection).unwrap();
        let config = bridge.claude_config();
        assert!(!config.contains(&connection.token));
        assert!(!config.contains(&connection.endpoint));
        let value: Value = serde_json::from_str(&config).unwrap();
        assert_eq!(
            value["mcpServers"][MCP_SERVER_NAME]["args"],
            json!(["--collaboration-mcp"])
        );
        let acp = bridge.acp_config();
        assert_eq!(acp["name"], MCP_SERVER_NAME);
        assert_eq!(acp["args"], json!(["--collaboration-mcp"]));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                bridge
                    .connection
                    .as_file()
                    .metadata()
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
        let path = bridge.connection.path().to_owned();
        drop(bridge);
        assert!(!path.exists());
    }

    #[test]
    fn host_transport_is_local_and_never_follows_redirects() {
        let mut connection = connection();
        for endpoint in [
            "https://127.0.0.1/tools",
            "http://localhost/tools",
            "http://192.168.1.2/tools",
            "http://127.0.0.1@evil.example/tools",
            "http://127.0.0.1/tools?token=secret",
        ] {
            connection.endpoint = endpoint.into();
            assert!(validate_connection(&connection).is_err());
        }
        connection.endpoint = "http://[::1]:9000/tools".into();
        assert!(validate_connection(&connection).is_ok());
        assert!(call(&connection, "approve", &json!({})).is_err());
        assert!(call(&connection, "naro_helper_status", &json!("bad")).is_err());
    }

    #[test]
    fn mcp_initializes_lists_tools_and_rejects_bad_frames() {
        let frames = [
            json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
            json!({"jsonrpc":"2.0","id":"init","method":"initialize","params":{"protocolVersion":"2025-06-18"}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"approve","arguments":{}}}),
            json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"naro_helper_status","arguments":"bad"}}),
            json!({"jsonrpc":"2.0","id":5,"method":"ping"}),
            json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":5}}),
        ];
        let input = frames
            .iter()
            .map(|frame| format!("{frame}\n"))
            .collect::<String>()
            + "not json\n";
        let mut output = Vec::new();
        serve(std::io::Cursor::new(input), &mut output, &connection()).unwrap();
        let frames = output
            .split(|byte| *byte == b'\n')
            .filter(|line| !line.is_empty())
            .map(|line| serde_json::from_slice::<Value>(line).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(frames.len(), 7);
        assert_eq!(frames[0]["error"]["code"], -32002);
        assert_eq!(frames[1]["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(frames[2]["result"]["tools"], tool_definitions());
        assert_eq!(frames[3]["error"]["code"], -32602);
        assert_eq!(frames[4]["error"]["code"], -32602);
        assert_eq!(frames[5]["result"], json!({}));
        assert_eq!(frames[6]["error"]["code"], -32700);
    }
}
