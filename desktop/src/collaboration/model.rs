use crate::{
    engine::{ModelOptions, Provider, work::Work},
    service::{Approval, QuestionRequest},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

fn yes() -> bool {
    true
}
fn default_scope() -> String {
    "session".into()
}
fn default_helpers() -> u32 {
    6
}
fn default_attempts() -> u32 {
    24
}
fn default_timeout() -> u32 {
    1200
}
fn default_read_only() -> bool {
    false
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct FileDiff {
    pub path: String,
    pub before: Option<String>,
    pub after: Option<String>,
    pub before_hash: Option<String>,
    pub after_hash: Option<String>,
    pub kind: String,
    pub limitations: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Verification {
    pub source: String,
    pub description: String,
    pub result: String,
    pub exit_code: Option<i64>,
    pub output: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Authorization {
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default = "default_scope")]
    pub scope: String,
    #[serde(default)]
    pub profiles: Vec<Profile>,
    #[serde(default = "default_helpers")]
    pub max_helpers: u32,
    #[serde(default = "default_attempts")]
    pub max_attempts: u32,
    #[serde(default = "default_timeout")]
    pub timeout_seconds: u32,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Profile {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    pub provider: Provider,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub reasoning_effort: Option<String>,
    #[serde(default)]
    pub fast_mode: Option<bool>,
    #[serde(default)]
    pub permission_mode: Option<String>,
    #[serde(default = "default_read_only")]
    pub read_only: bool,
    #[serde(default)]
    pub purpose: String,
}

impl Profile {
    pub fn options(&self) -> ModelOptions {
        ModelOptions {
            model: self.model.clone(),
            reasoning_effort: self.reasoning_effort.clone(),
            fast_mode: self.fast_mode,
            permission_mode: self.permission_mode.clone(),
            approval_policy: None,
            collaboration_mode: None,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Event {
    pub id: String,
    pub at: i64,
    pub kind: String,
    pub message: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Attempt {
    pub id: String,
    pub run_id: Option<String>,
    pub session_id: Option<String>,
    pub requested_options: ModelOptions,
    pub effective_options: ModelOptions,
    pub status: String,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub output: String,
    pub error: Option<String>,
    pub reported_model: Option<String>,
    pub model_source: Option<String>,
    #[serde(default)]
    pub work: Work,
    pub baseline_id: Option<String>,
    pub snapshot_id: Option<String>,
    #[serde(default)]
    pub changes: Vec<FileDiff>,
    #[serde(default)]
    pub verification: Vec<Verification>,
    #[serde(default)]
    pub unverified: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Helper {
    pub id: String,
    pub work_key: String,
    pub profile: Profile,
    pub goal: String,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub constraints: String,
    #[serde(default)]
    pub context: String,
    #[serde(default)]
    pub allowed_actions: String,
    #[serde(default)]
    pub expected_return: String,
    #[serde(default)]
    pub assignment_reason: String,
    pub status: String,
    pub session_id: Option<String>,
    pub run_id: Option<String>,
    pub attempts: Vec<Attempt>,
    pub output: String,
    pub error: Option<String>,
    pub reported_model: Option<String>,
    pub model_source: Option<String>,
    #[serde(default)]
    pub work: Work,
    pub approval: Option<Approval>,
    pub question: Option<QuestionRequest>,
    pub delivery: String,
    pub created_at: i64,
    pub updated_at: i64,
    pub stop_requested_at: Option<i64>,
    #[serde(default)]
    pub messages: Vec<String>,
}

impl Helper {
    pub fn active(&self) -> bool {
        matches!(
            self.status.as_str(),
            "queued_until_parent_idle"
                | "starting"
                | "running"
                | "waiting_approval"
                | "waiting_question"
                | "collecting_evidence"
                | "stopping"
        )
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Collaboration {
    pub id: String,
    pub parent_run_id: String,
    pub parent_provider: Provider,
    pub parent_session_id: Option<String>,
    pub cwd: PathBuf,
    pub scope: String,
    pub status: String,
    pub revision: u64,
    pub authorization: Authorization,
    pub helpers: Vec<Helper>,
    pub events: Vec<Event>,
    pub launch_count: u32,
    pub attempt_count: u32,
    pub token_usage: Option<Value>,
    pub cost: Option<Value>,
    pub error: Option<String>,
    #[serde(default)]
    pub redacted: bool,
    pub created_at: i64,
    pub updated_at: i64,
    #[serde(default)]
    pub(crate) origin_client_id: Option<String>,
}

impl Collaboration {
    pub fn event(&mut self, kind: &str, message: impl Into<String>) {
        self.revision += 1;
        self.updated_at = now();
        self.events.push(Event {
            id: id(),
            at: now(),
            kind: kind.into(),
            message: message.into(),
        });
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct SaveProfile {
    #[serde(default)]
    pub operation_id: String,
    pub profile: Profile,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Action {
    #[serde(default)]
    pub operation_id: String,
    pub action: String,
    #[serde(default)]
    pub helper_id: Option<String>,
    #[serde(default)]
    pub approval_id: Option<String>,
    #[serde(default)]
    pub question_id: Option<String>,
    #[serde(default)]
    pub allow: Option<bool>,
    #[serde(default)]
    pub option_id: Option<String>,
    #[serde(default)]
    pub answers: Option<crate::engine::QuestionAnswers>,
    #[serde(default)]
    pub text: Option<String>,
}

pub(super) fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}

pub(super) fn now() -> i64 {
    crate::engine::unix_time(std::time::SystemTime::now())
}
