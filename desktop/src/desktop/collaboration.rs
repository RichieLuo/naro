//! Desktop client state for Naro Smart Teams.
mod api;
pub(super) mod options;
#[cfg(test)]
mod tests;

use super::RemoteClient;
use crate::engine::Provider;
use api::LocalApi;
use eframe::egui;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub(super) struct Profile {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub model: Option<String>,
    pub reasoning_effort: Option<String>,
    pub fast_mode: Option<bool>,
    pub permission_mode: Option<String>,
    pub read_only: bool,
    pub purpose: String,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            provider: String::new(),
            model: None,
            reasoning_effort: None,
            fast_mode: None,
            permission_mode: None,
            read_only: false,
            purpose: String::new(),
        }
    }
}

impl Profile {
    pub fn new_for(provider: &str) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            provider: provider.into(),
            read_only: false,
            ..Self::default()
        }
    }

    pub fn clear_options(&mut self) {
        self.model = None;
        self.reasoning_effort = None;
        self.fast_mode = None;
        self.permission_mode = None;
    }

    pub fn display_name(&self) -> &str {
        if !self.name.trim().is_empty() {
            self.name.trim()
        } else if !self.provider.is_empty() {
            options::provider_label(&self.provider)
        } else {
            "新成员"
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub(super) struct Authorization {
    pub enabled: bool,
    pub scope: String,
    pub profiles: Vec<Profile>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_helpers: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_attempts: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeout_seconds: Option<u64>,
}

impl Default for Authorization {
    fn default() -> Self {
        Self {
            enabled: true,
            scope: "session".into(),
            profiles: vec![],
            max_helpers: None,
            max_attempts: None,
            timeout_seconds: None,
        }
    }
}

#[derive(Default)]
pub(super) struct Draft {
    pub open: bool,
    pub authorization: Authorization,
    pub confirmed: Option<Authorization>,
    pub disable_next_turn: bool,
    pub error: Option<String>,
    pub hydrated: bool,
}

impl Draft {
    pub fn request_value(&self, parent_running: bool) -> Option<Value> {
        if parent_running {
            return None;
        }
        if self.disable_next_turn {
            return Some(json!({"enabled": false, "scope": "session", "profiles": []}));
        }
        self.confirmed
            .as_ref()
            .filter(|auth| auth.enabled && !auth.profiles.is_empty())
            .and_then(|auth| serde_json::to_value(auth).ok())
    }

    pub fn sent(&mut self, parent_running: bool) {
        if !parent_running {
            if self
                .confirmed
                .as_ref()
                .is_some_and(|auth| auth.scope == "turn")
            {
                self.confirmed = None;
            }
            if self.disable_next_turn {
                self.disable_next_turn = false;
            }
        }
    }

    pub fn disable(&mut self) {
        self.confirmed = None;
        self.disable_next_turn = true;
        self.open = false;
    }

    pub fn enable_with(&mut self, profiles: Vec<Profile>, scope: String) {
        let auth = Authorization {
            enabled: true,
            scope,
            profiles,
            max_helpers: None,
            max_attempts: None,
            timeout_seconds: None,
        };
        self.authorization = auth.clone();
        self.confirmed = Some(auth);
        self.disable_next_turn = false;
        self.error = None;
        self.hydrated = true;
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct Capabilities {
    pub engines: Vec<EngineCapability>,
    pub limits: Limits,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct EngineCapability {
    pub provider: String,
    pub can_call_helpers: bool,
    pub can_be_helper: bool,
    pub read_only: bool,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct Limits {
    pub max_profiles: u64,
    pub min_timeout_seconds: u64,
    pub max_helpers: u64,
    pub max_attempts: u64,
    pub concurrency: u64,
    pub timeout_seconds: u64,
    pub default_helpers: u64,
    pub default_attempts: u64,
    pub default_timeout_seconds: u64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct Collaboration {
    pub id: String,
    pub parent_run_id: String,
    pub parent_provider: String,
    pub parent_session_id: Option<String>,
    pub cwd: String,
    pub scope: String,
    pub status: String,
    pub revision: u64,
    pub redacted: bool,
    pub authorization: Authorization,
    pub helpers: Vec<Helper>,
    pub events: Vec<Value>,
    pub launch_count: u64,
    pub attempt_count: u64,
    pub token_usage: Value,
    pub cost: Value,
    pub error: Option<String>,
}

impl Collaboration {
    pub fn matches(&self, provider: Provider, session: Option<&str>, run: Option<&str>) -> bool {
        self.parent_provider == options::provider_name(provider)
            && (run.is_some_and(|id| self.parent_run_id == id)
                || session.is_some_and(|id| self.parent_session_id.as_deref() == Some(id)))
    }

    pub fn can_stop(&self) -> bool {
        !matches!(self.status.as_str(), "stopped" | "stopping")
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct Helper {
    pub id: String,
    pub profile: Profile,
    pub goal: String,
    pub scope: String,
    pub constraints: Value,
    pub context: Value,
    pub allowed_actions: Value,
    pub expected_return: String,
    pub assignment_reason: String,
    pub status: String,
    pub session_id: Option<String>,
    pub run_id: Option<String>,
    pub attempts: Vec<Attempt>,
    pub output: String,
    pub error: Option<String>,
    pub reported_model: Option<String>,
    pub model_source: Option<String>,
    pub work: Value,
    pub approval: Value,
    pub question: Value,
    pub delivery: String,
}

impl Helper {
    pub fn active(&self) -> bool {
        !matches!(self.status.as_str(), "completed" | "failed" | "stopped")
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(super) struct Attempt {
    pub id: String,
    pub run_id: Option<String>,
    pub session_id: Option<String>,
    pub requested_options: Value,
    pub effective_options: Value,
    pub status: String,
    pub output: String,
    pub error: Option<String>,
    pub reported_model: Option<String>,
    pub model_source: Option<String>,
    pub work: Value,
    pub baseline_id: Option<String>,
    pub snapshot_id: Option<String>,
    pub changes: Vec<options::FileDiff>,
    pub verification: Vec<options::Verification>,
    pub unverified: Vec<String>,
}

#[derive(Clone)]
pub(super) enum Api {
    Local(LocalApi),
    Remote(RemoteClient),
}

impl Api {
    fn get<T: DeserializeOwned>(&self, path: &[&str]) -> Result<T, String> {
        match self {
            Self::Local(api) => api.request(path, None),
            Self::Remote(api) => api.collaboration_get(path),
        }
    }

    fn action(&self, id: &str, body: &Value) -> Result<Collaboration, String> {
        self.post(&["collaborations", id, "actions"], body)
    }

    fn post<T: DeserializeOwned>(&self, path: &[&str], body: &Value) -> Result<T, String> {
        match self {
            Self::Local(api) => api.request(path, Some(body)),
            Self::Remote(api) => api.collaboration_post(path, body),
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct Action {
    pub collaboration_id: String,
    pub body: Value,
}

impl Action {
    pub fn new(id: &str, mut body: Value) -> Self {
        body["operation_id"] = json!(uuid::Uuid::new_v4());
        Self {
            collaboration_id: id.into(),
            body,
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct SafetyRecord {
    pub id: String,
    pub parent_run_id: String,
    pub parent_provider: String,
    pub parent_session_id: Option<String>,
    pub status: String,
    pub approvals: Vec<(String, String)>,
}

impl SafetyRecord {
    fn matches(&self, provider: Provider, session: Option<&str>, run: Option<&str>) -> bool {
        self.parent_provider == options::provider_name(provider)
            && (run.is_some_and(|id| self.parent_run_id == id)
                || session.is_some_and(|id| self.parent_session_id.as_deref() == Some(id)))
    }
}

enum Event {
    Connected(Result<LocalApi, String>),
    List(Result<Vec<Collaboration>, String>),
    Capabilities(Result<Capabilities, String>),
    Permissions(Result<options::OptionsCapabilities, String>),
    Models(String, Result<options::Catalog, String>),
    Profiles(Result<Vec<Profile>, String>),
    ProfileSaved(Result<Profile, String>),
    ProfileDeleted(String, Result<Value, String>),
    Written(Action, Result<Collaboration, String>),
}

pub(super) struct Collaborations {
    api: Option<Api>,
    local_api: Option<LocalApi>,
    connecting: bool,
    last_connect: Option<Instant>,
    inbox: Receiver<Event>,
    outbox: Sender<Event>,
    last_list: Option<Instant>,
    list_pending: bool,
    pub runs: Vec<Arc<Collaboration>>,
    pub capabilities: Option<Capabilities>,
    pub permissions: Option<options::OptionsCapabilities>,
    pub catalogs: HashMap<String, Result<options::Catalog, String>>,
    capabilities_pending: bool,
    permissions_pending: bool,
    pub models_pending: HashSet<String>,
    pub saved_profiles: Vec<Profile>,
    pub profiles_loaded: bool,
    pub profiles_pending: bool,
    pub saving_profile: bool,
    pub profile_error: Option<String>,
    pub error: Option<String>,
    pub capability_error: Option<String>,
    pub permission_error: Option<String>,
    pub access_revoked: bool,
    pub writing: HashSet<String>,
    pub failed_actions: Vec<Action>,
    hidden_sessions: HashSet<(String, String)>,
    hidden_runs: HashSet<String>,
    safety: HashMap<String, SafetyRecord>,
    disabled_records: HashSet<String>,
    pub privacy_generation: u64,
}

impl Default for Collaborations {
    fn default() -> Self {
        let (outbox, inbox) = mpsc::channel();
        Self {
            api: None,
            local_api: None,
            connecting: false,
            last_connect: None,
            inbox,
            outbox,
            last_list: None,
            list_pending: false,
            runs: Vec::new(),
            capabilities: None,
            permissions: None,
            catalogs: HashMap::new(),
            capabilities_pending: false,
            permissions_pending: false,
            models_pending: HashSet::new(),
            saved_profiles: Vec::new(),
            profiles_loaded: false,
            profiles_pending: false,
            saving_profile: false,
            profile_error: None,
            error: None,
            capability_error: None,
            permission_error: None,
            access_revoked: false,
            writing: HashSet::new(),
            failed_actions: Vec::new(),
            hidden_sessions: HashSet::new(),
            hidden_runs: HashSet::new(),
            safety: HashMap::new(),
            disabled_records: HashSet::new(),
            privacy_generation: 0,
        }
    }
}

impl Collaborations {
    fn background(&self, ctx: &egui::Context, work: impl FnOnce() -> Event + Send + 'static) {
        let outbox = self.outbox.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = outbox.send(work());
            ctx.request_repaint();
        });
    }

    pub fn connect_local(&mut self, ctx: &egui::Context, address: &str, code: &str) {
        if self.local_api.is_some()
            || self.connecting
            || self.access_revoked
            || self
                .last_connect
                .is_some_and(|at| at.elapsed() < Duration::from_secs(15))
        {
            return;
        }
        self.connecting = true;
        self.last_connect = Some(Instant::now());
        let address = address.to_owned();
        let code = code.to_owned();
        self.background(ctx, move || {
            Event::Connected(LocalApi::connect(&address, &code))
        });
    }

    pub fn poll(&mut self, ctx: &egui::Context, api: Option<Api>) {
        self.api = api.or_else(|| self.local_api.clone().map(Api::Local));
        while let Ok(event) = self.inbox.try_recv() {
            if let Some(error) = denied(&event) {
                self.revoke(error);
                break;
            }
            match event {
                Event::Connected(result) => {
                    self.connecting = false;
                    match result {
                        Ok(api) => {
                            self.local_api = Some(api.clone());
                            self.api = Some(Api::Local(api));
                            self.error = None;
                            self.last_list = None;
                        }
                        Err(error) => self.error = Some(error),
                    }
                }
                Event::List(result) => {
                    self.list_pending = false;
                    self.last_list = Some(Instant::now());
                    match result {
                        Ok(runs) => {
                            for run in runs {
                                self.upsert(run);
                                if self.access_revoked {
                                    break;
                                }
                            }
                            if !self.access_revoked {
                                self.error = None;
                            }
                        }
                        Err(error) => self.error = Some(error),
                    }
                }
                Event::Capabilities(result) => {
                    self.capabilities_pending = false;
                    match result {
                        Ok(value) => {
                            self.capabilities = Some(value);
                            self.capability_error = None;
                        }
                        Err(error) => self.capability_error = Some(error),
                    }
                }
                Event::Permissions(result) => {
                    self.permissions_pending = false;
                    match result {
                        Ok(value) => {
                            self.permissions = Some(value);
                            self.permission_error = None;
                        }
                        Err(error) => self.permission_error = Some(error),
                    }
                }
                Event::Models(provider, result) => {
                    self.models_pending.remove(&provider);
                    self.catalogs.insert(provider, result);
                }
                Event::Profiles(result) => {
                    self.profiles_pending = false;
                    self.profiles_loaded = true;
                    match result {
                        Ok(profiles) => {
                            self.saved_profiles = profiles;
                            self.profile_error = None;
                        }
                        Err(error) => self.profile_error = Some(error),
                    }
                }
                Event::ProfileSaved(result) => {
                    self.saving_profile = false;
                    match result {
                        Ok(profile) => {
                            self.saved_profiles.retain(|old| old.id != profile.id);
                            self.saved_profiles.push(profile);
                            self.profile_error = None;
                        }
                        Err(error) => self.profile_error = Some(error),
                    }
                }
                Event::ProfileDeleted(id, result) => {
                    if result.is_ok() {
                        self.saved_profiles.retain(|old| old.id != id);
                    }
                }
                Event::Written(action, result) => {
                    self.writing.remove(&action.collaboration_id);
                    match result {
                        Ok(run) => {
                            if self.access_revoked {
                                if let Some(safety) = self.safety.get_mut(&run.id) {
                                    safety.status = run.status;
                                }
                            } else {
                                self.upsert(run);
                                if !self.access_revoked {
                                    self.error = None;
                                    self.last_list = None;
                                }
                            }
                        }
                        Err(error) => {
                            self.error = Some(error);
                            self.failed_actions.push(action);
                        }
                    }
                }
            }
        }
        if self.access_revoked || self.api.is_none() {
            if self.access_revoked {
                self.runs.clear();
            }
            return;
        }
        if !self.profiles_loaded && !self.profiles_pending {
            self.load_options(ctx, false);
        }
        if self
            .last_list
            .is_none_or(|at| at.elapsed() >= Duration::from_secs(2))
        {
            self.refresh(ctx);
        }
        ctx.request_repaint_after(Duration::from_secs(1));
    }

    pub fn refresh(&mut self, ctx: &egui::Context) {
        if self.list_pending {
            return;
        }
        let Some(api) = self.api.clone() else {
            return;
        };
        if self.access_revoked {
            let (outbox, inbox) = mpsc::channel();
            self.outbox = outbox;
            self.inbox = inbox;
            self.writing.clear();
            self.failed_actions.clear();
            self.access_revoked = false;
        }
        self.list_pending = true;
        self.background(ctx, move || Event::List(api.get(&["collaborations"])));
    }

    pub fn load_options(&mut self, ctx: &egui::Context, refresh: bool) {
        let Some(api) = self.api.clone() else {
            return;
        };
        if self.access_revoked {
            return;
        }
        if !self.capabilities_pending
            && (refresh || self.capabilities.is_none() && self.capability_error.is_none())
        {
            self.capabilities_pending = true;
            let api = api.clone();
            self.background(ctx, move || {
                Event::Capabilities(api.get(&["collaboration-capabilities"]))
            });
        }
        if !self.permissions_pending
            && (refresh || self.permissions.is_none() && self.permission_error.is_none())
        {
            self.permissions_pending = true;
            let api = api.clone();
            self.background(ctx, move || {
                Event::Permissions(api.get(&["helper-options-capabilities"]))
            });
        }
        if !self.profiles_pending && (refresh || !self.profiles_loaded) {
            self.profiles_pending = true;
            self.background(ctx, move || Event::Profiles(api.get(&["helper-profiles"])));
        }
    }

    pub fn sync_profiles(&mut self, ctx: &egui::Context, profiles: &[Profile]) {
        let Some(api) = self.api.clone() else {
            return;
        };
        if self.access_revoked {
            return;
        }
        let kept: HashSet<String> = profiles.iter().map(|p| p.id.clone()).collect();
        let removed: Vec<String> = self
            .saved_profiles
            .iter()
            .filter(|old| !kept.contains(&old.id))
            .map(|old| old.id.clone())
            .collect();
        for profile in profiles {
            let api = api.clone();
            let body = json!({"operation_id": uuid::Uuid::new_v4(), "profile": profile});
            self.saving_profile = true;
            self.background(ctx, move || {
                Event::ProfileSaved(api.post(&["helper-profiles"], &body))
            });
        }
        for id in removed {
            let api = api.clone();
            self.background(ctx, move || {
                let res = api.post(&["helper-profiles", &id, "delete"], &json!({}));
                Event::ProfileDeleted(id, res)
            });
        }
        self.saved_profiles = profiles.to_vec();
    }

    pub fn load_models(&mut self, ctx: &egui::Context, provider: &str, refresh: bool) {
        if provider.is_empty()
            || self.access_revoked
            || self.models_pending.contains(provider)
            || !refresh && self.catalogs.contains_key(provider)
        {
            return;
        }
        let Some(api) = self.api.clone() else {
            return;
        };
        let provider = provider.to_owned();
        self.models_pending.insert(provider.clone());
        self.background(ctx, move || {
            let result = match &api {
                Api::Local(api) => api.models(&provider),
                Api::Remote(api) => api.collaboration_models(&provider),
            };
            Event::Models(provider, result)
        });
    }

    pub fn selected(
        &self,
        provider: Provider,
        session: Option<&str>,
        run: Option<&str>,
    ) -> Vec<Arc<Collaboration>> {
        self.runs
            .iter()
            .filter(|item| item.matches(provider, session, run))
            .cloned()
            .collect()
    }

    pub fn disabled_for(
        &self,
        provider: Provider,
        session: Option<&str>,
        run: Option<&str>,
    ) -> bool {
        self.safety.values().any(|record| {
            record.matches(provider, session, run) && self.disabled_records.contains(&record.id)
        })
    }

    pub fn confirm_for(&mut self, provider: Provider, session: Option<&str>, run: Option<&str>) {
        for record in self
            .safety
            .values()
            .filter(|record| record.matches(provider, session, run))
        {
            self.disabled_records.remove(&record.id);
        }
    }

    pub fn contains_session(&self, provider: Provider, id: &str) -> bool {
        self.hidden_sessions
            .contains(&(options::provider_name(provider).into(), id.into()))
    }

    pub fn contains_run(&self, run: &crate::service::RunSummary) -> bool {
        self.hidden_runs.contains(&run.id)
            || run
                .session_id
                .as_deref()
                .is_some_and(|id| self.contains_session(run.provider, id))
    }

    fn upsert(&mut self, run: Collaboration) {
        if run.redacted {
            self.revoke("远程文件访问已关闭".into());
            return;
        }
        if self.access_revoked || run.id.is_empty() {
            return;
        }
        if let Some(index) = self.runs.iter().position(|old| old.id == run.id) {
            if self.runs[index].revision > run.revision {
                return;
            }
            self.runs[index] = Arc::new(run);
        } else {
            self.runs.push(Arc::new(run));
        }
        for run in &self.runs {
            self.safety.insert(
                run.id.clone(),
                SafetyRecord {
                    id: run.id.clone(),
                    parent_run_id: run.parent_run_id.clone(),
                    parent_provider: run.parent_provider.clone(),
                    parent_session_id: run.parent_session_id.clone(),
                    status: run.status.clone(),
                    approvals: run
                        .helpers
                        .iter()
                        .filter(|helper| helper.status == "waiting_approval")
                        .filter_map(|helper| {
                            Some((
                                helper.id.clone(),
                                helper.approval["id"].as_str()?.to_owned(),
                            ))
                        })
                        .collect(),
                },
            );
            for helper in &run.helpers {
                let provider = &helper.profile.provider;
                for id in helper.session_id.iter().chain(
                    helper
                        .attempts
                        .iter()
                        .filter_map(|at| at.session_id.as_ref()),
                ) {
                    self.hidden_sessions.insert((provider.clone(), id.clone()));
                }
                for id in helper
                    .run_id
                    .iter()
                    .chain(helper.attempts.iter().filter_map(|at| at.run_id.as_ref()))
                {
                    self.hidden_runs.insert(id.clone());
                }
                for work in
                    std::iter::once(&helper.work).chain(helper.attempts.iter().map(|at| &at.work))
                {
                    if let Some(agents) = work["agents"].as_array() {
                        for id in agents
                            .iter()
                            .filter_map(|agent| agent["id"].as_str())
                            .filter(|id| !id.is_empty())
                        {
                            self.hidden_sessions.insert((provider.clone(), id.into()));
                        }
                    }
                }
            }
        }
    }

    pub fn can_control(&self, id: &str) -> bool {
        self.api.is_some() && !self.writing.contains(id)
    }

    pub fn can_act(&self, id: &str) -> bool {
        self.api.is_some() && !self.writing.contains(id)
    }

    pub fn action(&mut self, ctx: &egui::Context, id: &str, body: Value) {
        if body["action"] == "stop" {
            self.disabled_records.insert(id.into());
        }
        if self.access_revoked && !safe_action(&body) {
            return;
        }
        if self.can_act(id) {
            self.send_action(ctx, Action::new(id, body));
        }
    }

    fn send_action(&mut self, ctx: &egui::Context, action: Action) {
        let Some(api) = self.api.clone() else {
            return;
        };
        if !self.writing.insert(action.collaboration_id.clone()) {
            return;
        }
        self.background(ctx, move || {
            let result = api.action(&action.collaboration_id, &action.body);
            Event::Written(action, result)
        });
    }

    pub fn revoke(&mut self, error: String) {
        let api = self.api.clone();
        let local_api = self.local_api.clone();
        let hidden_sessions = std::mem::take(&mut self.hidden_sessions);
        let hidden_runs = std::mem::take(&mut self.hidden_runs);
        let safety = std::mem::take(&mut self.safety);
        let disabled_records = std::mem::take(&mut self.disabled_records);
        let generation = self.privacy_generation.wrapping_add(1);
        *self = Self::default();
        self.api = api;
        self.local_api = local_api;
        self.hidden_sessions = hidden_sessions;
        self.hidden_runs = hidden_runs;
        self.safety = safety;
        self.disabled_records = disabled_records;
        self.privacy_generation = generation;
        self.access_revoked = true;
        self.error = Some(error);
    }

    pub fn validate(&self, auth: &Authorization, _provider: Provider) -> Result<(), String> {
        if auth.profiles.is_empty() {
            return Err("请至少添加一位团队成员".into());
        }
        if auth.profiles.len() > 12 {
            return Err("最多配置 12 位团队成员".into());
        }
        let mut ids = HashSet::new();
        for profile in &auth.profiles {
            if profile.id.is_empty() || !ids.insert(&profile.id) {
                return Err("成员标识重复".into());
            }
            if !matches!(profile.provider.as_str(), "claude" | "codex" | "antigravity") {
                return Err("请为每位成员选择引擎".into());
            }
        }
        Ok(())
    }
}

fn safe_action(body: &Value) -> bool {
    matches!(body["action"].as_str(), Some("stop" | "stop_helper"))
        || body["action"] == "approve" && body["allow"] == false && body["option_id"].is_null()
}

fn denied(event: &Event) -> Option<String> {
    let error = match event {
        Event::Connected(result) => result.as_ref().err(),
        Event::List(result) => result.as_ref().err(),
        Event::Capabilities(result) => result.as_ref().err(),
        Event::Permissions(result) => result.as_ref().err(),
        Event::Models(_, result) => result.as_ref().err(),
        Event::Profiles(result) => result.as_ref().err(),
        Event::ProfileSaved(result) => result.as_ref().err(),
        Event::ProfileDeleted(_, result) => result.as_ref().err(),
        Event::Written(_, result) => result.as_ref().err(),
    }?;
    is_access_denied(error).then(|| error.clone())
}

pub(super) fn is_access_denied(error: &str) -> bool {
    error.starts_with("401")
        || error.starts_with("403")
        || error == super::remote::REMOTE_FILE_ACCESS_DENIED
        || error == crate::web::REMOTE_GIT_ACCESS_DENIED
        || error.contains("先和电脑配对")
}

pub(super) fn status_label(status: &str) -> &str {
    match status {
        "active" => "协作中",
        "parent_finished" => "已完成",
        "queued_until_parent_idle" => "准备中",
        "starting" => "启动中",
        "running" => "工作中",
        "collecting_evidence" => "整理结果",
        "waiting_approval" => "等待审批",
        "waiting_question" => "等待回答",
        "completed" => "已完成",
        "failed" => "执行失败",
        "stopping" => "停止中",
        "stopped" => "已停止",
        other => other,
    }
}
