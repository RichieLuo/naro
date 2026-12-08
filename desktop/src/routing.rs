use crate::engine::{Provider, cut};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const DEFAULT_CLASSIFIER_TIMEOUT_MS: u64 = 12_000;
pub const MIN_CLASSIFIER_TIMEOUT_MS: u64 = 100;
pub const MAX_CLASSIFIER_TIMEOUT_MS: u64 = 60_000;
pub const MAX_GROUPS: usize = 32;
pub const MAX_RULES: usize = 64;
pub const MAX_CUSTOM_INTENTS: usize = 64;
pub const MAX_GROUP_IMPORT_BYTES: usize = 256 * 1024;
const GROUP_DOCUMENT_KIND: &str = "routing-group";
const GROUP_DOCUMENT_VERSION: u32 = 1;
pub(crate) const MAX_ROUTED_TASKS: usize = 4;
pub(crate) const MAX_COMPOUND_PROMPT_BYTES: usize = 24 * 1024;

fn default_true() -> bool {
    true
}

fn default_classifier_timeout_ms() -> u64 {
    DEFAULT_CLASSIFIER_TIMEOUT_MS
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionRoutingMode {
    #[default]
    Inherit,
    Off,
    Group,
}

impl SessionRoutingMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Inherit => "inherit",
            Self::Off => "off",
            Self::Group => "group",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value.trim() {
            "off" => Self::Off,
            "group" => Self::Group,
            _ => Self::Inherit,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RoutingRuleKind {
    Event,
    Intent,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RoutingEvent {
    CompactContext,
}

impl RoutingEvent {
    pub fn label(self) -> &'static str {
        match self {
            Self::CompactContext => "压缩上下文",
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct PresetIntent {
    pub id: String,
    pub kind: RoutingRuleKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<RoutingEvent>,
    pub label: String,
    pub description: String,
}

pub fn preset_intents() -> Vec<PresetIntent> {
    vec![
        PresetIntent {
            id: "compact_context".into(),
            kind: RoutingRuleKind::Event,
            event: Some(RoutingEvent::CompactContext),
            label: "压缩上下文".into(),
            description: "压缩当前会话上下文（/compact），按已知事件直接匹配".into(),
        },
        PresetIntent {
            id: "hard_task".into(),
            kind: RoutingRuleKind::Intent,
            event: None,
            label: "难题".into(),
            description: "方案设计、排查根因、需要协调多个文件的改动、架构重构或制定计划；症状虽短但需要定位根因也归入难题".into(),
        },
        PresetIntent {
            id: "simple_task".into(),
            kind: RoutingRuleKind::Intent,
            event: None,
            label: "简单任务".into(),
            description: "快问快答、范围明确且位置清楚的小改动、查资料或运行指定命令".into(),
        },
    ]
}

pub fn find_preset(id: &str) -> Option<PresetIntent> {
    preset_intents().into_iter().find(|preset| preset.id == id)
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct CustomIntent {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct RoutingRule {
    pub id: String,
    pub kind: RoutingRuleKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<RoutingEvent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset_id: Option<String>,
    pub label: String,
    #[serde(default)]
    pub description: String,
    pub provider: Provider,
    pub model: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct ClassifierConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<Provider>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default = "default_classifier_timeout_ms")]
    pub timeout_ms: u64,
}

impl Default for ClassifierConfig {
    fn default() -> Self {
        Self {
            provider: None,
            model: None,
            timeout_ms: DEFAULT_CLASSIFIER_TIMEOUT_MS,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct RoutingGroup {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub split_tasks: bool,
    #[serde(default)]
    pub classifier: ClassifierConfig,
    #[serde(default)]
    pub rules: Vec<RoutingRule>,
}

impl Default for RoutingGroup {
    fn default() -> Self {
        Self {
            id: "default".into(),
            name: "默认路由组".into(),
            split_tasks: false,
            classifier: ClassifierConfig::default(),
            rules: Vec::new(),
        }
    }
}

impl RoutingGroup {
    pub fn enabled_event_rule(&self, event: RoutingEvent) -> Option<&RoutingRule> {
        self.rules
            .iter()
            .find(|rule| rule.enabled && rule.kind == RoutingRuleKind::Event && rule.event == Some(event))
    }

    pub fn enabled_intent_rules(&self) -> Vec<&RoutingRule> {
        self.rules
            .iter()
            .filter(|rule| rule.enabled && rule.kind == RoutingRuleKind::Intent)
            .collect()
    }

    fn validate_and_normalize(&mut self) -> Result<(), String> {
        self.id = self.id.trim().to_owned();
        if self.id.is_empty() {
            self.id = format!("group-{}", uuid::Uuid::new_v4().simple());
        }
        if self.id.len() > 128 || self.id.chars().any(char::is_control) {
            return Err("路由组 ID 格式无效。".into());
        }
        self.name = clean_text(&self.name, 80);
        if self.name.is_empty() {
            return Err("路由组名称不能为空。".into());
        }

        if self.classifier.provider.is_some_and(|provider| !provider.supports_classification()) {
            return Err("所选引擎不支持意图判断。".into());
        }
        self.classifier.model = self
            .classifier
            .model
            .take()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());
        if let Some(model) = &self.classifier.model {
            validate_model_id(model, "意图判断模型")?;
            if self.classifier.provider.is_none() {
                return Err("请为意图判断模型选择所属引擎。".into());
            }
        }
        if self.classifier.timeout_ms < MIN_CLASSIFIER_TIMEOUT_MS
            || self.classifier.timeout_ms > MAX_CLASSIFIER_TIMEOUT_MS
        {
            return Err(format!(
                "分类超时需在 {MIN_CLASSIFIER_TIMEOUT_MS} 到 {MAX_CLASSIFIER_TIMEOUT_MS} 毫秒之间。"
            ));
        }

        if self.rules.len() > MAX_RULES {
            return Err(format!("每个路由组最多支持 {MAX_RULES} 条规则。"));
        }
        let mut rule_ids = HashSet::new();
        for rule in &mut self.rules {
            rule.id = rule.id.trim().to_owned();
            if rule.id.is_empty() {
                rule.id = format!("rule-{}", uuid::Uuid::new_v4().simple());
            }
            if rule.id.len() > 128
                || rule.id.eq_ignore_ascii_case("none")
                || rule.id.chars().any(char::is_control)
            {
                return Err("路由规则 ID 格式无效。".into());
            }
            if !rule_ids.insert(rule.id.clone()) {
                return Err("同一路由组内的规则 ID 不能重复。".into());
            }

            if let Some(preset_id) = rule
                .preset_id
                .as_deref()
                .map(str::trim)
                .filter(|id| !id.is_empty())
                && let Some(preset) = find_preset(preset_id)
            {
                rule.preset_id = Some(preset.id);
                rule.kind = preset.kind;
                rule.event = preset.event;
                if rule.label.trim().is_empty() {
                    rule.label = preset.label;
                }
                if rule.description.trim().is_empty() {
                    rule.description = preset.description;
                }
            } else {
                rule.preset_id = rule
                    .preset_id
                    .take()
                    .map(|id| id.trim().to_owned())
                    .filter(|id| !id.is_empty());
            }

            if rule.kind == RoutingRuleKind::Event {
                let Some(event) = rule.event else {
                    return Err("事件类路由规则必须指定事件类型。".into());
                };
                if rule.label.trim().is_empty() {
                    rule.label = event.label().to_owned();
                }
            } else {
                rule.event = None;
            }

            rule.label = clean_text(&rule.label, 120);
            if rule.label.is_empty() {
                return Err("每条路由规则都需要填写任务或意图。".into());
            }
            rule.description = clean_text(&rule.description, 400);

            rule.model = rule.model.trim().to_owned();
            validate_model_id(&rule.model, "路由规则模型")?;
        }
        Ok(())
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RoutingGroupDocument {
    naro: String,
    version: u32,
    group: RoutingGroup,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct RoutingGroupImport {
    pub group_id: String,
    pub config: RoutingConfig,
}

impl RoutingGroupDocument {
    fn new(group: RoutingGroup) -> Self {
        Self {
            naro: GROUP_DOCUMENT_KIND.into(),
            version: GROUP_DOCUMENT_VERSION,
            group,
        }
    }
}

impl RoutingGroup {
    pub fn export_json(&self) -> Result<String, String> {
        serde_json::to_string_pretty(&self.export_document()?)
            .map_err(|_| "无法导出路由组 JSON。".into())
    }

    pub(crate) fn export_document(&self) -> Result<RoutingGroupDocument, String> {
        let mut group = self.clone();
        group.validate_and_normalize()?;
        group.inline_custom_intents();
        Ok(RoutingGroupDocument::new(group))
    }

    fn inline_custom_intents(&mut self) {
        // The rule already contains the label and description. Custom intent IDs
        // belong to the original workspace and must not link to another one.
        for rule in &mut self.rules {
            if rule.preset_id.as_deref().is_some_and(|id| find_preset(id).is_none()) {
                rule.preset_id = None;
            }
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub struct RoutingConfig {
    /// Globally active routing group ID. `None` means global routing is off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_group_id: Option<String>,
    #[serde(default)]
    pub groups: Vec<RoutingGroup>,
    #[serde(default)]
    pub custom_intents: Vec<CustomIntent>,
    /// Legacy single-group fields accepted during deserialization and migrated into `groups`.
    #[serde(default, skip_serializing)]
    pub classifier: Option<ClassifierConfig>,
    #[serde(default, skip_serializing)]
    pub rules: Vec<RoutingRule>,
}

pub enum ResolvedSessionRouting<'a> {
    Disabled,
    Active(&'a RoutingGroup),
    MissingGroup { group_id: String },
}

impl RoutingConfig {
    pub fn import_group_json(&mut self, json: &str) -> Result<String, String> {
        if json.len() > MAX_GROUP_IMPORT_BYTES {
            return Err("路由组 JSON 不能超过 256 KiB。".into());
        }
        // Read the header first so other formats and future versions get a
        // useful error even when their group shape doesn't match this version.
        #[derive(Deserialize)]
        struct Header {
            naro: Option<String>,
            version: Option<u32>,
        }
        let json = json.strip_prefix('\u{feff}').unwrap_or(json);
        let header: Header = serde_json::from_str(json)
            .map_err(|_| "路由组 JSON 格式无效。".to_owned())?;
        if header.naro.as_deref() != Some(GROUP_DOCUMENT_KIND) {
            return Err("请选择 Naro 的路由组 JSON。".into());
        }
        if header.version != Some(GROUP_DOCUMENT_VERSION) {
            return Err("不支持此路由组 JSON 版本。".into());
        }
        let RoutingGroupDocument { mut group, .. } = serde_json::from_str(json)
            .map_err(|error| format!("路由组 JSON 字段无效：{error}"))?;
        if self.groups.len() >= MAX_GROUPS {
            return Err(format!("最多支持配置 {MAX_GROUPS} 个路由组。"));
        }
        group.validate_and_normalize()?;
        group.inline_custom_intents();
        while matches!(group.id.as_str(), "." | "..") || self.group(&group.id).is_some() {
            group.id = format!("group-{}", uuid::Uuid::new_v4().simple());
        }
        let id = group.id.clone();
        self.groups.push(group);
        Ok(id)
    }

    pub fn validate_and_normalize(&mut self) -> Result<(), String> {
        // Automatic migration from legacy single-group config files / payloads.
        if self.groups.is_empty() && (self.classifier.is_some() || !self.rules.is_empty()) {
            self.groups.push(RoutingGroup {
                id: "default".into(),
                name: "默认路由组".into(),
                split_tasks: false,
                classifier: self.classifier.take().unwrap_or_default(),
                rules: std::mem::take(&mut self.rules),
            });
        } else {
            self.classifier = None;
            self.rules.clear();
        }

        if self.custom_intents.len() > MAX_CUSTOM_INTENTS {
            return Err(format!("自定义意图最多支持 {MAX_CUSTOM_INTENTS} 条。"));
        }
        let mut custom_ids = HashSet::new();
        for intent in &mut self.custom_intents {
            intent.id = intent.id.trim().to_owned();
            if intent.id.is_empty() {
                intent.id = format!("custom-{}", uuid::Uuid::new_v4().simple());
            }
            if intent.id.len() > 128 || intent.id.chars().any(char::is_control) {
                return Err("自定义意图 ID 格式无效。".into());
            }
            if !custom_ids.insert(intent.id.clone()) {
                return Err("自定义意图 ID 不能重复。".into());
            }
            intent.label = clean_text(&intent.label, 120);
            if intent.label.is_empty() {
                return Err("自定义意图名称不能为空。".into());
            }
            intent.description = clean_text(&intent.description, 400);
        }

        if self.groups.len() > MAX_GROUPS {
            return Err(format!("最多支持配置 {MAX_GROUPS} 个路由组。"));
        }
        let mut group_ids = HashSet::new();
        for group in &mut self.groups {
            group.validate_and_normalize()?;
            if !group_ids.insert(group.id.clone()) {
                return Err("路由组 ID 不能重复。".into());
            }
        }

        self.active_group_id = self
            .active_group_id
            .take()
            .map(|id| id.trim().to_owned())
            .filter(|id| !id.is_empty() && group_ids.contains(id));

        Ok(())
    }

    pub fn group(&self, id: &str) -> Option<&RoutingGroup> {
        self.groups.iter().find(|group| group.id == id)
    }

    pub fn active_group(&self) -> Option<&RoutingGroup> {
        self.active_group_id
            .as_deref()
            .and_then(|id| self.group(id))
    }

    pub fn resolve_group(
        &self,
        mode: SessionRoutingMode,
        session_group_id: Option<&str>,
    ) -> ResolvedSessionRouting<'_> {
        match mode {
            SessionRoutingMode::Off => ResolvedSessionRouting::Disabled,
            SessionRoutingMode::Inherit => match self.active_group() {
                Some(group) => ResolvedSessionRouting::Active(group),
                None => ResolvedSessionRouting::Disabled,
            },
            SessionRoutingMode::Group => {
                if let Some(gid) = session_group_id
                    .map(str::trim)
                    .filter(|id| !id.is_empty())
                {
                    match self.group(gid) {
                        Some(group) => ResolvedSessionRouting::Active(group),
                        None => ResolvedSessionRouting::MissingGroup {
                            group_id: gid.to_owned(),
                        },
                    }
                } else if let Some(group) = self.active_group().or_else(|| self.groups.first()) {
                    ResolvedSessionRouting::Active(group)
                } else {
                    ResolvedSessionRouting::Disabled
                }
            }
        }
    }
}

fn clean_text(text: &str, max_chars: usize) -> String {
    text.trim()
        .chars()
        .filter(|c| !c.is_control() || *c == ' ')
        .take(max_chars)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn validate_model_id(model: &str, label: &str) -> Result<(), String> {
    if model.is_empty() {
        return Err(format!("请为{label}选择有效的模型。"));
    }
    if model.len() > 256 || model.starts_with('-') || model.chars().any(char::is_control) {
        return Err(format!("{label} ID 格式无效。"));
    }
    Ok(())
}

pub fn detect_known_event(prompt: &str) -> Option<RoutingEvent> {
    let trimmed = prompt.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower == "/compact"
        || lower
            .strip_prefix("/compact")
            .is_some_and(|rest| rest.starts_with(char::is_whitespace))
    {
        return Some(RoutingEvent::CompactContext);
    }
    None
}

pub fn validate_classifier_choice<'a>(
    raw_rule_id: Option<&str>,
    candidates: &[&'a RoutingRule],
) -> Option<&'a RoutingRule> {
    let raw = raw_rule_id?.trim();
    if raw.is_empty()
        || raw.eq_ignore_ascii_case("none")
        || raw.eq_ignore_ascii_case("null")
        || raw.eq_ignore_ascii_case("no_match")
        || raw == "无法确定"
        || raw == "无匹配"
    {
        return None;
    }
    candidates.iter().copied().find(|rule| rule.id == raw)
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RoutingOutcome {
    Matched,
    DirectEvent,
    NoMatch,
    ClassifierTimeout,
    ClassifierError,
    TargetUnavailable,
    NoCandidateRules,
    ClassifierNotConfigured,
    GroupNotFound,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct ClassifierUsage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_tokens: Option<u64>,
}

impl ClassifierUsage {
    pub fn is_empty(&self) -> bool {
        self.input_tokens.is_none()
            && self.output_tokens.is_none()
            && self.total_tokens.is_none()
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct TurnRoutingDecision {
    pub enabled: bool,
    pub outcome: RoutingOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<RoutingEvent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule_label: Option<String>,
    pub selected_provider: Provider,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_model: Option<String>,
    pub default_provider: Provider,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub classifier_provider: Option<Provider>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub classifier_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub classifier_duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub classifier_usage: Option<ClassifierUsage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tasks: Vec<RoutedTask>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct IntentRoutingTarget {
    pub outcome: RoutingOutcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule_label: Option<String>,
    pub provider: Provider,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback_reason: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct RoutedTask {
    pub task: String,
    #[serde(flatten)]
    pub target: IntentRoutingTarget,
    /// One-based positions of prerequisite tasks in this decision.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depends_on: Vec<usize>,
    #[serde(default)]
    pub read_only: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<RoutedTaskStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reported_model: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RoutedTaskStatus {
    Running,
    Complete,
    Failed,
    Interrupted,
    Blocked,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct ClassifiedTask {
    pub task: String,
    pub rule_id: String,
    #[serde(default)]
    pub depends_on: Option<Vec<usize>>,
    #[serde(default)]
    pub read_only: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct ClassifierContextTurn {
    pub user: String,
    pub assistant: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct ClassifierRuleCandidate {
    pub id: String,
    pub label: String,
    pub description: String,
}

pub fn build_classifier_context(
    turns: &[(String, String)],
    max_turns: usize,
    max_total_bytes: usize,
) -> Vec<ClassifierContextTurn> {
    let start = turns.len().saturating_sub(max_turns);
    let mut selected = Vec::new();
    let mut used = 0usize;
    for (user, assistant) in &turns[start..] {
        if used >= max_total_bytes {
            break;
        }
        let remaining = max_total_bytes - used;
        let user_limit = (remaining / 2).clamp(120, 600);
        let user_text = cut(user.trim(), user_limit).to_owned();
        used += user_text.len();
        let remaining = max_total_bytes.saturating_sub(used);
        let assistant_limit = remaining.min(600);
        let assistant_text = cut(assistant.trim(), assistant_limit).to_owned();
        used += assistant_text.len();
        if !user_text.is_empty() || !assistant_text.is_empty() {
            selected.push(ClassifierContextTurn {
                user: user_text,
                assistant: assistant_text,
            });
        }
    }
    selected
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct RoutingSettingsPayload {
    pub config: RoutingConfig,
    pub presets: Vec<PresetIntent>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_json_round_trip_preserves_rules_and_does_not_overwrite_or_activate() {
        let mut config: RoutingConfig = serde_json::from_value(serde_json::json!({
            "active_group_id": "smart-split",
            "groups": [{
                "id": "smart-split", "name": "难易分流-GPT", "split_tasks": true,
                "classifier": {"provider": "codex", "model": "gpt-5.4-mini", "timeout_ms": 8000},
                "rules": [
                    {"id": "compact", "kind": "event", "preset_id": "compact_context",
                     "label": "", "provider": "codex", "model": "gpt-5.4-mini"},
                    {"id": "review", "kind": "intent", "preset_id": "custom-review",
                     "label": "代码审查", "description": "只检查代码，不做改动。",
                     "provider": "claude", "model": "custom-model-not-in-catalog", "enabled": false}
                ]
            }],
            "custom_intents": [{"id": "custom-review", "label": "工作区意图"}]
        })).unwrap();
        config.validate_and_normalize().unwrap();
        let original = config.groups[0].clone();
        let json = original.export_json().unwrap();
        let document: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(document["naro"], "routing-group");
        assert_eq!(document["version"], 1);
        assert!(document.get("active_group_id").is_none());
        assert!(document.get("custom_intents").is_none());

        let mut expected = original.clone();
        expected.rules[1].preset_id = None;
        let mut fresh = RoutingConfig::default();
        assert_eq!(fresh.import_group_json(&format!("\u{feff}{json}")).unwrap(), original.id);
        assert_eq!(fresh.groups, [expected.clone()]);
        assert!(fresh.active_group().is_none());
        assert!(fresh.custom_intents.is_empty());

        let id = config.import_group_json(&json).unwrap();
        assert_ne!(id, original.id);
        assert_eq!(config.active_group(), Some(&original));
        assert_eq!(config.custom_intents.len(), 1);
        expected.id = id;
        assert_eq!(config.groups[1], expected);
    }

    #[test]
    fn group_json_errors_leave_configuration_unchanged() {
        let group = RoutingGroup::default();
        let mut config = RoutingConfig {
            active_group_id: Some(group.id.clone()),
            groups: vec![group.clone()],
            ..Default::default()
        };
        let before = config.clone();
        for invalid in [
            "{",
            r#"{"magpie":"routing-group","version":1,"group":{}}"#,
            r#"{"naro":"routing-group","version":2,"group":{}}"#,
            r#"{"naro":"routing-group","version":1,"group":{"id":"bad","name":" "}}"#,
            r#"{"naro":"routing-group","version":1,"group":{"id":"bad","name":"Test","classifier":{"provider":"typesafe"}}}"#,
        ] {
            assert!(config.import_group_json(invalid).is_err(), "{invalid}");
            assert_eq!(config, before);
        }
        assert!(config.import_group_json(&" ".repeat(MAX_GROUP_IMPORT_BYTES + 1)).is_err());
        assert_eq!(config, before);

        config.groups = (0..MAX_GROUPS).map(|index| RoutingGroup {
            id: format!("group-{index}"),
            ..group.clone()
        }).collect();
        let before = config.clone();
        assert!(config.import_group_json(&group.export_json().unwrap()).is_err());
        assert_eq!(config, before);
    }

    #[test]
    fn detects_compact_known_event() {
        assert_eq!(detect_known_event("/compact"), Some(RoutingEvent::CompactContext));
        assert_eq!(detect_known_event("  /COMPACT focus on auth  "), Some(RoutingEvent::CompactContext));
        assert_eq!(detect_known_event("/compactor"), None);
        assert_eq!(detect_known_event("please compact this"), None);
    }

    #[test]
    fn validates_classifier_choice_strictly() {
        let rules = vec![
            RoutingRule {
                id: "hard".into(),
                kind: RoutingRuleKind::Intent,
                event: None,
                preset_id: Some("hard_task".into()),
                label: "难题".into(),
                description: "复杂问题".into(),
                provider: Provider::Claude,
                model: "claude-opus-4-6".into(),
                enabled: true,
            },
            RoutingRule {
                id: "simple".into(),
                kind: RoutingRuleKind::Intent,
                event: None,
                preset_id: Some("simple_task".into()),
                label: "简单任务".into(),
                description: "简单问答".into(),
                provider: Provider::Codex,
                model: "gpt-5.4-mini".into(),
                enabled: true,
            },
        ];
        let candidates: Vec<&RoutingRule> = rules.iter().collect();
        assert_eq!(validate_classifier_choice(Some("hard"), &candidates).map(|r| r.id.as_str()), Some("hard"));
        assert_eq!(validate_classifier_choice(Some(" none "), &candidates), None);
        assert_eq!(validate_classifier_choice(Some("无法确定"), &candidates), None);
        assert_eq!(validate_classifier_choice(Some("hallucinated-id"), &candidates), None);
        assert_eq!(validate_classifier_choice(None, &candidates), None);
    }

    #[test]
    fn migrates_legacy_single_group_and_resolves_global_vs_session_groups() {
        let mut legacy: RoutingConfig = serde_json::from_value(serde_json::json!({
            "classifier": {"provider": "codex", "model": " gpt-5.4-mini ", "timeout_ms": 8000},
            "rules": [{
                "id": "",
                "kind": "intent",
                "preset_id": "compact_context",
                "label": "",
                "description": "",
                "provider": "codex",
                "model": "gpt-5.4-mini",
                "enabled": true
            }],
            "custom_intents": [{"id": "", "label": "前端样式审查", "description": "检查 CSS"}]
        }))
        .unwrap();
        legacy.validate_and_normalize().unwrap();
        assert_eq!(legacy.groups.len(), 1);
        assert_eq!(legacy.groups[0].id, "default");
        assert_eq!(legacy.groups[0].classifier.model.as_deref(), Some("gpt-5.4-mini"));
        assert_eq!(legacy.groups[0].rules[0].kind, RoutingRuleKind::Event);
        assert_eq!(legacy.groups[0].rules[0].event, Some(RoutingEvent::CompactContext));
        assert!(legacy.active_group_id.is_none());

        // Add a second group and test resolution across Inherit / Off / Group.
        let mut multi = legacy.clone();
        multi.groups.push(RoutingGroup {
            id: "fast".into(),
            name: "省钱组".into(),
            split_tasks: false,
            classifier: ClassifierConfig {
                provider: Some(Provider::Codex),
                model: Some("gpt-6.1-terra".into()),
                timeout_ms: 10_000,
            },
            rules: vec![],
        });
        multi.active_group_id = Some("default".into());
        multi.validate_and_normalize().unwrap();

        assert!(matches!(
            multi.resolve_group(SessionRoutingMode::Inherit, None),
            ResolvedSessionRouting::Active(g) if g.id == "default"
        ));
        assert!(matches!(
            multi.resolve_group(SessionRoutingMode::Off, Some("fast")),
            ResolvedSessionRouting::Disabled
        ));
        assert!(matches!(
            multi.resolve_group(SessionRoutingMode::Group, Some("fast")),
            ResolvedSessionRouting::Active(g) if g.id == "fast"
        ));
        assert!(matches!(
            multi.resolve_group(SessionRoutingMode::Group, Some("deleted-group")),
            ResolvedSessionRouting::MissingGroup { group_id } if group_id == "deleted-group"
        ));
    }
}
