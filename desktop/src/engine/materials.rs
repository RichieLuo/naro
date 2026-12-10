//! Helper capability and permission resolution for Naro Smart Teams.
use super::*;

/// Native catalog entry annotated with the host's helper permission policy.
#[derive(Clone, Debug, Serialize)]
pub struct HelperPermissionChoice {
    pub provider: Provider,
    pub id: String,
    pub label: String,
    pub description: String,
    pub compatible: bool,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct HelperCapability {
    pub provider: Provider,
    pub materials_only: bool,
    pub supports_native_approval: bool,
    pub reason: Option<String>,
}

pub fn materials_only_supported() -> bool {
    true
}

pub fn helper_capability(provider: Provider) -> HelperCapability {
    let reason = (provider == Provider::DeepSeek)
        .then(|| "DeepSeek Harness 的 ACP 接口未提供只读权限模式。".to_owned());
    HelperCapability {
        provider,
        materials_only: reason.is_none(),
        supports_native_approval: true,
        reason,
    }
}

pub fn require_helper_materials(provider: Provider) -> Result<(), String> {
    helper_capability(provider).reason.map_or(Ok(()), Err)
}

/// Expose every real permission mode advertised by the engine's native catalog.
pub fn helper_permission_choices(
    provider: Provider,
    catalog: &ModelCatalog,
) -> Vec<HelperPermissionChoice> {
    catalog
        .permission_modes
        .iter()
        .map(|choice| HelperPermissionChoice {
            provider,
            id: choice.id.clone(),
            label: choice.label.clone(),
            description: choice.description.clone(),
            compatible: true,
            reason: None,
        })
        .collect()
}

/// Resolve native permission options for a team member.
/// Read-only members use the engine's native read-only / plan mode so they can
/// still inspect files, search code, and review diffs without modifying files.
/// Full members use the explicitly chosen permission mode or the engine default.
fn empty_model_options() -> ModelOptions {
    ModelOptions {
        model: None,
        reasoning_effort: None,
        fast_mode: None,
        permission_mode: None,
        approval_policy: None,
        collaboration_mode: None,
    }
}

pub fn helper_permission_options(
    provider: Provider,
    permission_mode: Option<&str>,
    read_only: bool,
) -> Result<ModelOptions, String> {
    let mut options = empty_model_options();
    if let Some(mode) = permission_mode.filter(|m| !m.trim().is_empty()) {
        options.permission_mode = Some(mode.to_owned());
        if provider == Provider::Codex && mode == "request-approval" {
            options.approval_policy = Some("on-request".into());
        }
        validate_permissions(provider, &options)?;
        return Ok(options);
    }
    if read_only {
        match provider {
            Provider::Claude => {
                options.permission_mode = Some("plan".into());
            }
            Provider::Codex => {
                options.permission_mode = Some("read-only".into());
                options.approval_policy = Some("on-request".into());
            }
            Provider::Antigravity | Provider::Grok => {
                options.permission_mode = Some("plan".into());
            }
            Provider::Muse => {
                options.permission_mode = Some(":read-only".into());
            }
            Provider::DeepSeek => require_helper_materials(provider)?,
        }
    }
    Ok(options)
}

pub fn helper_write_options(_provider: Provider) -> Result<ModelOptions, String> {
    Ok(empty_model_options())
}

pub(super) fn validate_request(request: &TurnRequest) -> Result<(), String> {
    if request
        .session_id
        .as_deref()
        .is_some_and(|id| !likely_id(id))
    {
        return Err("无效的会话 ID".into());
    }
    Ok(())
}

pub(super) fn isolate(
    _command: &mut std::process::Command,
    _cwd: &Path,
    _provider: Provider,
) -> Result<tempfile::TempDir, String> {
    tempfile::tempdir().map_err(|e| e.to_string())
}

pub(super) fn codex_home() -> Result<PathBuf, String> {
    std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| directories::BaseDirs::new().map(|dirs| dirs.home_dir().join(".codex")))
        .ok_or_else(|| "Cannot locate Codex native state".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn materials_only_requires_an_engine_with_a_read_only_mode() {
        for provider in Provider::ALL {
            let capability = helper_capability(provider);
            assert_eq!(capability.materials_only, provider != Provider::DeepSeek);
            assert!(capability.supports_native_approval);
            assert_eq!(capability.reason.is_some(), provider == Provider::DeepSeek);
        }
    }

    #[test]
    fn read_only_members_use_native_read_only_or_plan_modes() {
        assert_eq!(
            helper_permission_options(Provider::Claude, None, true)
                .unwrap()
                .permission_mode
                .as_deref(),
            Some("plan")
        );
        let codex = helper_permission_options(Provider::Codex, None, true).unwrap();
        assert_eq!(codex.permission_mode.as_deref(), Some("read-only"));
        assert_eq!(codex.approval_policy.as_deref(), Some("on-request"));
        assert_eq!(
            helper_permission_options(Provider::Antigravity, None, true)
                .unwrap()
                .permission_mode
                .as_deref(),
            Some("plan")
        );
    }

    #[test]
    fn full_members_allow_any_valid_native_permission_mode() {
        for (provider, mode) in [
            (Provider::Claude, "manual"),
            (Provider::Claude, "acceptEdits"),
            (Provider::Claude, "auto"),
            (Provider::Claude, "bypassPermissions"),
            (Provider::Codex, "request-approval"),
            (Provider::Codex, "full-access"),
            (Provider::Codex, "danger-full-access"),
            (Provider::Antigravity, "default"),
            (Provider::Antigravity, "accept-edits"),
            (Provider::Antigravity, "auto"),
            (Provider::Antigravity, "turbo"),
        ] {
            let options = helper_permission_options(provider, Some(mode), false).unwrap();
            assert_eq!(options.permission_mode.as_deref(), Some(mode));
        }
    }

    #[test]
    fn helper_choices_preserve_catalog_entries_as_compatible() {
        for provider in Provider::ALL {
            let catalog = ModelCatalog {
                permission_modes: vec![
                    PermissionChoice::new("auto", "自动", "自动执行"),
                    PermissionChoice::new("default", "默认", "默认模式"),
                ],
                ..Default::default()
            };
            let choices = helper_permission_choices(provider, &catalog);
            assert_eq!(choices.len(), 2);
            assert!(choices.iter().all(|c| c.compatible && c.reason.is_none()));
        }
    }
}
