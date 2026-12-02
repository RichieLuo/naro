//! CLI model and permission option DTOs for Naro Smart Teams.
use serde::Deserialize;
use serde_json::Value;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(in crate::desktop) struct OptionsCapabilities {
    pub permission_modes: Vec<NativePermissionChoice>,
    pub permission_errors: Value,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(in crate::desktop) struct NativePermissionChoice {
    pub provider: String,
    pub id: String,
    pub label: String,
    pub description: String,
    pub compatible: bool,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(in crate::desktop) struct Catalog {
    pub models: Vec<ModelChoice>,
    pub default_model: Option<String>,
    pub permission_modes: Vec<PermissionChoice>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(in crate::desktop) struct ModelChoice {
    pub id: String,
    pub label: String,
    pub reasoning_efforts: Vec<ReasoningChoice>,
    pub fast_mode: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(in crate::desktop) struct ReasoningChoice {
    pub id: String,
    pub label: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(in crate::desktop) struct PermissionChoice {
    pub id: String,
    pub label: String,
    pub description: String,
}

#[allow(dead_code)]
pub(in crate::desktop) fn permission_compatibility<'a>(
    provider: &str,
    mode: &str,
    capabilities: Option<&'a OptionsCapabilities>,
) -> Result<&'a NativePermissionChoice, &'a str> {
    let capabilities = capabilities.ok_or("正在读取权限列表")?;
    let choice = capabilities
        .permission_modes
        .iter()
        .find(|choice| choice.provider == provider && choice.id == mode)
        .ok_or("未在当前 CLI 目录中找到此权限模式")?;
    if choice.compatible {
        Ok(choice)
    } else {
        Err(choice
            .reason
            .as_deref()
            .filter(|reason| !reason.is_empty())
            .unwrap_or("此权限模式暂不可用"))
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(in crate::desktop) struct FileDiff {
    pub path: String,
    pub before: Option<String>,
    pub after: Option<String>,
    pub kind: String,
    pub limitations: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(in crate::desktop) struct Verification {
    pub source: String,
    pub description: String,
    pub result: String,
    pub exit_code: Option<i64>,
    pub output: Option<String>,
}

pub(in crate::desktop) fn provider_name(provider: crate::engine::Provider) -> &'static str {
    match provider {
        crate::engine::Provider::Claude => "claude",
        crate::engine::Provider::Antigravity => "antigravity",
        crate::engine::Provider::Codex => "codex",
    }
}

pub(in crate::desktop) fn provider_label(provider: &str) -> &str {
    match provider {
        "claude" => "Claude Code",
        "codex" => "Codex",
        "antigravity" => "Antigravity",
        other => other,
    }
}

#[allow(dead_code)]
pub(in crate::desktop) fn value_text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        _ => value.to_string(),
    }
}
