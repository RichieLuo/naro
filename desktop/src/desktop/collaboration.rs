//! Desktop client state for Naro Orchestration (Worker Dock, Approvals, Lineage).
mod api;

use super::RemoteClient;
use crate::{
    engine::Provider,
    git::WorktreeDiff,
    orchestration::{
        OrchestrationSettings, RunSnapshot, TeamMemberPreset, TeamPreset, TeamSessionBinding,
        WorkerDispatch,
    },
};
use api::LocalApi;
use eframe::egui;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    collections::HashSet,
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Deserialize)]
pub(super) struct EngineInfo {
    pub id: Provider,
    pub label: String,
}

#[derive(Clone, Debug, Deserialize)]
struct SettingsPayload {
    settings: OrchestrationSettings,
    #[serde(default)]
    engines: Vec<EngineInfo>,
}

#[derive(Clone, Debug, Deserialize)]
struct TeamsPayload {
    #[serde(default)]
    teams: Vec<TeamPreset>,
    #[serde(default)]
    bindings: Vec<TeamSessionBinding>,
}

#[derive(Default)]
pub(super) struct Draft {
    pub settings_open: bool,
    pub dock_expanded: bool,
    pub expanded_reports: HashSet<String>,
    pub diff_modal: Option<(String, String, WorktreeDiff)>, // (dispatch_id, title, diff)
    pub session_override: Option<bool>,
}

#[derive(Clone)]
enum Api {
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

    fn post<T: DeserializeOwned>(&self, path: &[&str], body: &Value) -> Result<T, String> {
        match self {
            Self::Local(api) => api.request(path, Some(body)),
            Self::Remote(api) => api.collaboration_post(path, body),
        }
    }
}

enum Event {
    Connected(Result<LocalApi, String>),
    Runs(Result<Vec<RunSnapshot>, String>),
    Settings(Result<SettingsPayload, String>),
    Teams(Result<TeamsPayload, String>),
    TeamMutation(String, Result<Value, String>),
    Action(String, Result<Value, String>),
    Diff(String, String, Result<WorktreeDiff, String>),
}

const TEAM_REORDER_KEY: &str = "team-reorder:list";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TeamMutationKind {
    Save,
    Reorder,
    Delete,
    Bind,
}

/// Outcome of the most recently completed team write (save / reorder / delete / bind).
#[derive(Clone, Debug)]
pub struct TeamMutationOutcome {
    pub key: String,
    pub ok: bool,
    pub error: Option<String>,
    pub saved_team_id: Option<String>,
}

impl TeamMutationOutcome {
    pub fn kind(&self) -> TeamMutationKind {
        if self.key.starts_with("team-save:") {
            TeamMutationKind::Save
        } else if self.key.starts_with("team-reorder:") {
            TeamMutationKind::Reorder
        } else if self.key.starts_with("team-delete:") {
            TeamMutationKind::Delete
        } else {
            TeamMutationKind::Bind
        }
    }
}

pub(super) struct Collaborations {
    api: Option<Api>,
    local_target: Option<String>,
    connecting: bool,
    last_connect_attempt: Option<Instant>,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    pub runs: Vec<Arc<RunSnapshot>>,
    pub runs_loaded: bool,
    pub settings: OrchestrationSettings,
    pub engines: Vec<EngineInfo>,
    pub teams: Vec<TeamPreset>,
    pub team_bindings: Vec<TeamSessionBinding>,
    pub teams_loaded: bool,
    pub teams_seq: u64,
    pub error: Option<String>,
    pub notice: Option<String>,
    pub access_revoked: bool,
    pub writing: HashSet<String>,
    pub pending_diff: Option<(String, String, WorktreeDiff)>,
    pub team_mutation_seq: u64,
    pub last_team_mutation: Option<TeamMutationOutcome>,
    settings_loaded: bool,
    loading_runs: bool,
    last_refresh: Option<Instant>,
    loading_teams: bool,
    pending_teams_refresh: bool,
    last_teams_refresh: Option<Instant>,
    pending_team_reorder: Option<Vec<String>>,
    desired_team_order: Option<Vec<String>>,
    generation: u64,
}

impl Default for Collaborations {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            api: None,
            local_target: None,
            connecting: false,
            last_connect_attempt: None,
            tx,
            rx,
            runs: vec![],
            runs_loaded: false,
            settings: OrchestrationSettings::default(),
            engines: vec![],
            teams: vec![],
            team_bindings: vec![],
            teams_loaded: false,
            teams_seq: 0,
            error: None,
            notice: None,
            access_revoked: false,
            writing: HashSet::new(),
            pending_diff: None,
            team_mutation_seq: 0,
            last_team_mutation: None,
            settings_loaded: false,
            loading_runs: false,
            last_refresh: None,
            loading_teams: false,
            pending_teams_refresh: false,
            last_teams_refresh: None,
            pending_team_reorder: None,
            desired_team_order: None,
            generation: 0,
        }
    }
}

impl Collaborations {
    pub fn connect_local(&mut self, ctx: &egui::Context, address: String, code: String) {
        // The local pairing code rotates every 5 minutes, while the local
        // session cookie stays valid for 30 days. Key on the loopback address
        // only so code rotation never resets `runs`/`teams` or kicks the team
        // workspace back to Master.
        let same_target = self.local_target.as_deref() == Some(address.as_str());
        if same_target && (matches!(self.api, Some(Api::Local(_))) || self.connecting) {
            return;
        }
        if same_target
            && self
                .last_connect_attempt
                .is_some_and(|t| t.elapsed() < Duration::from_secs(2))
        {
            return;
        }
        if !same_target || self.api.is_some() {
            self.reset();
        }
        self.local_target = Some(address.clone());
        self.connecting = true;
        self.last_connect_attempt = Some(Instant::now());
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let res = LocalApi::connect(&address, &code);
            let _ = tx.send(Event::Connected(res));
            ctx.request_repaint();
        });
    }

    pub fn connect_remote(&mut self, ctx: &egui::Context, client: RemoteClient) {
        self.reset();
        self.api = Some(Api::Remote(client));
        self.refresh_settings(ctx);
        self.refresh(ctx);
        self.refresh_teams(ctx);
    }

    pub fn is_remote_connected(&self) -> bool {
        matches!(self.api, Some(Api::Remote(_)))
    }

    pub fn reset(&mut self) {
        self.generation += 1;
        let (tx, rx) = mpsc::channel();
        self.tx = tx;
        self.rx = rx;
        self.api = None;
        self.local_target = None;
        self.connecting = false;
        self.last_connect_attempt = None;
        self.runs.clear();
        self.runs_loaded = false;
        self.teams.clear();
        self.team_bindings.clear();
        self.teams_loaded = false;
        self.error = None;
        self.notice = None;
        self.access_revoked = false;
        self.writing.clear();
        self.pending_diff = None;
        self.last_team_mutation = None;
        self.settings_loaded = false;
        self.loading_runs = false;
        self.last_refresh = None;
        self.loading_teams = false;
        self.pending_teams_refresh = false;
        self.last_teams_refresh = None;
        self.pending_team_reorder = None;
        self.desired_team_order = None;
    }

    pub fn revoke(&mut self, message: String) {
        self.access_revoked = true;
        self.error = Some(message);
        self.runs.clear();
        self.runs_loaded = false;
        self.teams.clear();
        self.team_bindings.clear();
        self.teams_loaded = false;
        self.loading_teams = false;
        self.pending_teams_refresh = false;
        self.last_teams_refresh = None;
        self.pending_team_reorder = None;
        self.desired_team_order = None;
        self.last_team_mutation = None;
    }

    fn handle_access_denied(&mut self, err: String) {
        if matches!(self.api, Some(Api::Local(_))) {
            // If the 30-day local cookie ever expires, drop only the expired
            // transport so `connect_local` silently re-pairs on the next frame
            // without wiping cached runs/teams or resetting team tabs.
            self.api = None;
            self.last_connect_attempt = None;
        } else {
            self.revoke(err);
        }
    }

    pub fn is_enabled_for(&self, session_override: Option<bool>) -> bool {
        if self.access_revoked {
            return false;
        }
        session_override.unwrap_or(self.settings.enabled)
    }

    pub fn poll(&mut self, ctx: &egui::Context, teams_page_open: bool) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                Event::Connected(Ok(local)) => {
                    self.connecting = false;
                    self.last_connect_attempt = None;
                    self.api = Some(Api::Local(local));
                    self.error = None;
                    self.refresh_settings(ctx);
                    self.refresh(ctx);
                    self.refresh_teams(ctx);
                }
                Event::Connected(Err(err)) => {
                    self.connecting = false;
                    self.error = Some(err);
                }
                Event::Settings(Ok(payload)) => {
                    self.settings = payload.settings;
                    self.engines = payload.engines;
                    self.settings_loaded = true;
                }
                Event::Settings(Err(err)) => {
                    if is_access_denied(&err) {
                        self.handle_access_denied(err);
                    }
                }
                Event::Runs(Ok(list)) => {
                    self.loading_runs = false;
                    self.runs = list.into_iter().map(Arc::new).collect();
                    self.runs_loaded = true;
                    self.error = None;
                }
                Event::Runs(Err(err)) => {
                    self.loading_runs = false;
                    if is_access_denied(&err) {
                        self.handle_access_denied(err);
                    } else {
                        self.error = Some(err);
                    }
                }
                Event::Teams(Ok(payload)) => {
                    self.loading_teams = false;
                    self.teams = payload.teams;
                    if let Some(desired) = self.desired_team_order.clone() {
                        Self::apply_order_to_vec(&mut self.teams, &desired);
                    }
                    self.team_bindings = payload.bindings;
                    self.teams_loaded = true;
                    self.teams_seq = self.teams_seq.wrapping_add(1);
                    self.error = None;
                    if std::mem::take(&mut self.pending_teams_refresh) {
                        self.refresh_teams(ctx);
                    }
                }
                Event::Teams(Err(err)) => {
                    self.loading_teams = false;
                    self.pending_teams_refresh = false;
                    if is_access_denied(&err) {
                        self.handle_access_denied(err);
                    } else {
                        self.error = Some(err);
                    }
                }
                Event::TeamMutation(key, res) => {
                    self.writing.remove(&key);
                    self.team_mutation_seq = self.team_mutation_seq.wrapping_add(1);
                    self.last_team_mutation = Some(TeamMutationOutcome {
                        ok: res.is_ok(),
                        error: res.as_ref().err().cloned(),
                        saved_team_id: res
                            .as_ref()
                            .ok()
                            .and_then(|v| v.get("id"))
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        key: key.clone(),
                    });
                    if key == TEAM_REORDER_KEY {
                        match res {
                            Ok(val) => {
                                self.error = None;
                                if let Some(next_ids) = self.pending_team_reorder.take() {
                                    self.desired_team_order = Some(next_ids.clone());
                                    let body = serde_json::json!({ "team_ids": next_ids });
                                    self.team_write(ctx, TEAM_REORDER_KEY.into(), "reorder", body);
                                } else {
                                    self.desired_team_order = None;
                                    if let Some(teams) = val
                                        .get("teams")
                                        .cloned()
                                        .and_then(|v| serde_json::from_value::<Vec<TeamPreset>>(v).ok())
                                    {
                                        self.teams = teams;
                                        self.teams_seq = self.teams_seq.wrapping_add(1);
                                    }
                                    self.refresh_teams(ctx);
                                }
                            }
                            Err(err) => {
                                self.pending_team_reorder = None;
                                self.desired_team_order = None;
                                if is_access_denied(&err) {
                                    self.handle_access_denied(err);
                                } else {
                                    self.error = Some(err);
                                    self.refresh_teams(ctx);
                                }
                            }
                        }
                    } else {
                        match res {
                            Ok(_) => {
                                self.error = None;
                                self.refresh_teams(ctx);
                            }
                            Err(err) => {
                                if is_access_denied(&err) {
                                    self.handle_access_denied(err);
                                } else {
                                    self.error = Some(err);
                                }
                            }
                        }
                    }
                }
                Event::Action(key, res) => {
                    self.writing.remove(&key);
                    match res {
                        Ok(val) => {
                            self.error = None;
                            if let Some(msg) = val["message"].as_str() {
                                self.notice = Some(msg.to_owned());
                            }
                            if let Ok(settings) =
                                serde_json::from_value::<OrchestrationSettings>(val.clone())
                            {
                                self.settings = settings;
                            }
                            self.refresh(ctx);
                        }
                        Err(err) => {
                            if is_access_denied(&err) {
                                self.handle_access_denied(err);
                            } else {
                                self.error = Some(err);
                            }
                        }
                    }
                }
                Event::Diff(dispatch_id, title, res) => {
                    self.writing.remove(&format!("diff:{dispatch_id}"));
                    match res {
                        Ok(diff) => {
                            self.pending_diff = Some((dispatch_id, title, diff));
                        }
                        Err(err) => {
                            self.error = Some(err);
                        }
                    }
                }
            }
        }

        if self.api.is_some() && !self.access_revoked {
            if !self.settings_loaded {
                self.refresh_settings(ctx);
            }
            let teams_interval = if !self.teams_loaded {
                Duration::from_secs(3)
            } else if teams_page_open {
                Duration::from_secs(2)
            } else {
                Duration::from_secs(4)
            };
            if !self.loading_teams
                && self
                    .last_teams_refresh
                    .is_none_or(|t| t.elapsed() >= teams_interval)
            {
                self.refresh_teams(ctx);
            }
            let has_live = self
                .runs
                .iter()
                .any(|s| s.dispatches.iter().any(|d| d.is_live()));
            let interval = if has_live {
                Duration::from_millis(1200)
            } else {
                Duration::from_secs(4)
            };
            if self
                .last_refresh
                .is_none_or(|t| t.elapsed() >= interval)
            {
                self.refresh(ctx);
            }
            if has_live {
                ctx.request_repaint_after(Duration::from_millis(500));
            } else if teams_page_open {
                ctx.request_repaint_after(Duration::from_secs(2));
            }
        }
    }

    pub fn refresh(&mut self, ctx: &egui::Context) {
        if self.loading_runs || self.access_revoked {
            return;
        }
        let Some(api) = self.api.clone() else {
            return;
        };
        self.loading_runs = true;
        self.last_refresh = Some(Instant::now());
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let res = api.get(&["orchestration", "runs"]);
            let _ = tx.send(Event::Runs(res));
            ctx.request_repaint();
        });
    }

    pub fn refresh_settings(&mut self, ctx: &egui::Context) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let res = api.get(&["orchestration", "settings"]);
            let _ = tx.send(Event::Settings(res));
            ctx.request_repaint();
        });
    }

    pub fn refresh_teams(&mut self, ctx: &egui::Context) {
        if self.access_revoked {
            return;
        }
        if self.loading_teams {
            self.pending_teams_refresh = true;
            return;
        }
        let Some(api) = self.api.clone() else {
            return;
        };
        self.loading_teams = true;
        self.pending_teams_refresh = false;
        self.last_teams_refresh = Some(Instant::now());
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let res = api.get(&["orchestration", "teams"]);
            let _ = tx.send(Event::Teams(res));
            ctx.request_repaint();
        });
    }

    fn team_write(
        &mut self,
        ctx: &egui::Context,
        key: String,
        endpoint: &'static str,
        body: Value,
    ) {
        let Some(api) = self.api.clone() else {
            return;
        };
        if !self.writing.insert(key.clone()) {
            return;
        }
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let res = api.post(&["orchestration", "teams", endpoint], &body);
            let _ = tx.send(Event::TeamMutation(key, res));
            ctx.request_repaint();
        });
    }

    pub fn save_team(&mut self, ctx: &egui::Context, team: TeamPreset) {
        let key = format!("team-save:{}", team.id);
        let body = serde_json::to_value(&team).unwrap_or(Value::Null);
        self.team_write(ctx, key, "save", body);
    }

    fn apply_order_to_vec(teams: &mut Vec<TeamPreset>, team_ids: &[String]) {
        let mut by_id: std::collections::HashMap<String, TeamPreset> =
            teams.drain(..).map(|t| (t.id.clone(), t)).collect();
        let mut ordered = Vec::with_capacity(by_id.len());
        for id in team_ids {
            if let Some(team) = by_id.remove(id) {
                ordered.push(team);
            }
        }
        let mut remaining: Vec<TeamPreset> = by_id.into_values().collect();
        remaining.sort_by(|a, b| {
            (a.sort_order, a.created_at, a.id.as_str()).cmp(&(
                b.sort_order,
                b.created_at,
                b.id.as_str(),
            ))
        });
        ordered.extend(remaining);
        for (index, team) in ordered.iter_mut().enumerate() {
            team.sort_order = index as i32;
        }
        *teams = ordered;
    }

    pub fn reorder_teams(&mut self, ctx: &egui::Context, team_ids: Vec<String>) {
        if team_ids.is_empty() {
            return;
        }
        Self::apply_order_to_vec(&mut self.teams, &team_ids);
        self.teams_seq = self.teams_seq.wrapping_add(1);
        self.desired_team_order = Some(team_ids.clone());
        if self.writing.contains(TEAM_REORDER_KEY) {
            self.pending_team_reorder = Some(team_ids);
            return;
        }
        let body = serde_json::json!({ "team_ids": team_ids });
        self.team_write(ctx, TEAM_REORDER_KEY.into(), "reorder", body);
    }

    pub fn delete_team(&mut self, ctx: &egui::Context, team_id: String) {
        let key = format!("team-delete:{team_id}");
        let body = serde_json::json!({ "team_id": team_id });
        self.team_write(ctx, key, "delete", body);
    }

    pub fn bind_session_team(
        &mut self,
        ctx: &egui::Context,
        provider: Provider,
        session_id: String,
        team_id: Option<String>,
    ) {
        let key = format!("team-bind:{provider:?}:{session_id}");
        let body = serde_json::json!({
            "provider": provider,
            "session_id": session_id,
            "team_id": team_id,
        });
        self.team_write(ctx, key, "bind", body);
    }

    pub fn team_by_id(&self, id: &str) -> Option<&TeamPreset> {
        self.teams.iter().find(|t| t.id == id)
    }

    pub fn team_for_session(&self, provider: Provider, session_id: &str) -> Option<&TeamPreset> {
        let binding = self
            .team_bindings
            .iter()
            .find(|b| b.provider == provider && b.session_id == session_id)?;
        self.team_by_id(&binding.team_id)
    }

    /// Optimistically drop the local binding cache entry so unbinding reflects
    /// immediately without waiting for the async teams refresh.
    pub fn remove_session_binding(&mut self, provider: Provider, session_id: &str) {
        self.team_bindings
            .retain(|b| !(b.provider == provider && b.session_id == session_id));
    }

    pub fn manager_of(team: &TeamPreset) -> Option<&TeamMemberPreset> {
        team.members.iter().find(|m| m.is_manager)
    }

    pub fn action(&mut self, ctx: &egui::Context, key: impl Into<String>, body: Value) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let key = key.into();
        if !self.writing.insert(key.clone()) {
            return;
        }
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let res = api.post(&["orchestration", "actions"], &body);
            let _ = tx.send(Event::Action(key, res));
            ctx.request_repaint();
        });
    }

    pub fn load_diff(&mut self, ctx: &egui::Context, dispatch_id: String, title: String) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let key = format!("diff:{dispatch_id}");
        if !self.writing.insert(key) {
            return;
        }
        let body = serde_json::json!({"action": "worktree_diff", "dispatch_id": dispatch_id});
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let res = api.post(&["orchestration", "actions"], &body);
            let _ = tx.send(Event::Diff(dispatch_id, title, res));
            ctx.request_repaint();
        });
    }

    /// Runs belonging to the currently open Coordinator conversation.
    pub fn runs_for(
        &self,
        provider: Provider,
        session_id: Option<&str>,
        run_id: Option<&str>,
    ) -> Vec<Arc<RunSnapshot>> {
        self.runs
            .iter()
            .filter(|s| {
                s.run.coordinator_provider == provider
                    && (session_id.is_some_and(|sid| {
                        // Match the Naro conversation id OR the native engine session id,
                        // so a run anchored by `coordinator_conversation_id` is still found.
                        s.run.coordinator_session_id.as_deref() == Some(sid)
                            || s.run.coordinator_conversation_id.as_deref() == Some(sid)
                    }) || run_id.is_some_and(|rid| s.run.coordinator_run_id.as_deref() == Some(rid)))
            })
            .cloned()
            .collect()
    }

    /// The single run anchored to the given Naro conversation (or native session) id.
    pub fn run_for_conversation(
        &self,
        provider: Provider,
        conv_id: &str,
    ) -> Option<Arc<RunSnapshot>> {
        self.runs
            .iter()
            .find(|s| {
                s.run.coordinator_provider == provider
                    && (s.run.coordinator_conversation_id.as_deref() == Some(conv_id)
                        || s.run.coordinator_session_id.as_deref() == Some(conv_id))
            })
            .or_else(|| {
                self.runs
                    .iter()
                    .find(|s| s.run.coordinator_conversation_id.as_deref() == Some(conv_id))
            })
            .cloned()
    }

    /// Approve a pending dispatch plan, optionally applying per-task overrides built
    /// by the desktop approval card. Reuses the shared `/api/orchestration/actions`.
    pub fn approve_plan(
        &mut self,
        ctx: &egui::Context,
        run_id: &str,
        plan_id: &str,
        overrides: Option<Value>,
    ) {
        let body = match overrides {
            Some(overrides) => serde_json::json!({
                "action": "approve_plan",
                "run_id": run_id,
                "plan_id": plan_id,
                "extra": { "overrides": overrides },
            }),
            None => serde_json::json!({
                "action": "approve_plan",
                "run_id": run_id,
                "plan_id": plan_id,
            }),
        };
        self.action(ctx, format!("approve-plan:{run_id}:{plan_id}"), body);
    }

    /// Reject a pending dispatch plan with feedback, which wakes the coordinator to
    /// revise and re-propose. Reuses the shared `/api/orchestration/actions`.
    pub fn reject_plan(
        &mut self,
        ctx: &egui::Context,
        run_id: &str,
        plan_id: &str,
        feedback: String,
    ) {
        let body = serde_json::json!({
            "action": "reject_plan",
            "run_id": run_id,
            "plan_id": plan_id,
            "message": feedback,
        });
        self.action(ctx, format!("reject-plan:{run_id}:{plan_id}"), body);
    }

    /// Child workers nested under a given coordinator session for Sidebar Lineage.
    pub fn children_of(&self, provider: Provider, session_id: &str) -> Vec<WorkerDispatch> {
        self.runs
            .iter()
            .filter(|s| {
                s.run.coordinator_provider == provider
                    && s.run.coordinator_session_id.as_deref() == Some(session_id)
            })
            .flat_map(|s| s.dispatches.iter())
            .filter(|d| !d.cleared)
            .cloned()
            .collect()
    }

    /// Whether `session_id` names a worker sub-session: match both the Naro
    /// `conversation_id` (`worker_session_id`) and the worker run id, so a run
    /// id that has no persisted conversation yet is still recognized.
    pub fn contains_session(&self, provider: Provider, session_id: &str) -> bool {
        self.runs.iter().any(|s| {
            s.dispatches.iter().any(|d| {
                d.provider == provider
                    && (d.worker_session_id.as_deref() == Some(session_id)
                        || d.worker_run_id.as_deref() == Some(session_id))
            })
        })
    }

    pub fn contains_run(&self, run: &crate::service::RunSummary) -> bool {
        self.runs.iter().any(|s| {
            s.dispatches.iter().any(|d| {
                d.worker_run_id.as_deref() == Some(run.id.as_str())
                    || (d.provider == run.provider
                        && !run.conversation_id.is_empty()
                        && d.worker_session_id.as_deref() == Some(run.conversation_id.as_str()))
            })
        })
    }

    /// True when `conv_id` is a worker sub-conversation dispatched out of a team
    /// run. Used to collapse the sidebar to a single team session per task.
    pub fn is_worker_conversation(&self, conv_id: &str) -> bool {
        self.runs.iter().any(|s| {
            s.dispatches
                .iter()
                .any(|d| d.worker_session_id.as_deref() == Some(conv_id))
        })
    }

    /// True when `run_id` is a worker run dispatched out of a team run.
    pub fn is_worker_run(&self, run_id: &str) -> bool {
        self.runs.iter().any(|s| {
            s.dispatches
                .iter()
                .any(|d| d.worker_run_id.as_deref() == Some(run_id))
        })
    }

    /// Aggregated live/attention status for the team main session row.
    pub fn team_run_summary(&self, provider: Provider, conv_id: &str) -> Option<TeamRunSummary> {
        let snapshot = self.run_for_conversation(provider, conv_id)?;
        // A team is "running" only while its coordinator turn or a worker is
        // actually live — `run.status == "active"` alone is not enough, since a
        // finished-but-not-yet-reaped run would keep the sidebar spinning.
        let any_live = snapshot.run.coordinator_run_id.is_some()
            || snapshot.dispatches.iter().any(|d| d.is_live());
        let needs_attention = snapshot
            .pending_plan
            .as_ref()
            .is_some_and(|plan| plan.status == "pending")
            || snapshot.dispatches.iter().any(|d| d.needs_attention());
        let team_name = snapshot
            .team
            .as_ref()
            .map(|team| team.name.clone())
            .or_else(|| snapshot.run.team_id.clone());
        Some(TeamRunSummary {
            any_live,
            needs_attention,
            team_name,
        })
    }
}

/// Aggregated sidebar status for a team's main session row.
#[derive(Clone, Debug)]
pub struct TeamRunSummary {
    pub any_live: bool,
    pub needs_attention: bool,
    pub team_name: Option<String>,
}

pub(super) fn is_access_denied(error: &str) -> bool {
    error.starts_with("401")
        || error.starts_with("403")
        || error.contains("403")
        || error.contains("先和电脑配对")
        || error.contains("远程文件访问已关闭")
        || error.contains("远程 Git 访问已关闭")
        || error.contains("Remote file access")
        || error.contains("Remote Git access")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orchestration::{DispatchPlan, OrchestrationRun};

    fn dispatch(
        id: &str,
        session: Option<&str>,
        run: Option<&str>,
        status: &str,
        cleared: bool,
    ) -> WorkerDispatch {
        WorkerDispatch {
            id: id.into(),
            run_id: "orch-run".into(),
            task_id: format!("task-{id}"),
            title: String::new(),
            spec: String::new(),
            provider: Provider::Codex,
            model: None,
            reasoning_effort: None,
            permission_mode: None,
            worktree_mode: "current".into(),
            worktree_path: None,
            worktree_branch: None,
            base_commit: None,
            worker_session_id: session.map(str::to_owned),
            worker_run_id: run.map(str::to_owned),
            status: status.into(),
            outcome: None,
            summary: String::new(),
            files_modified: Vec::new(),
            output: String::new(),
            error: None,
            reported_model: None,
            progress_note: None,
            progress_updated_at: None,
            approval: None,
            question: None,
            retry_of_dispatch_id: None,
            failure_count: 0,
            depth: 0,
            keep_open: false,
            cleared,
            origin_client_id: None,
            created_at: 0,
            updated_at: 0,
            ended_at: None,
            member_id: Some(format!("member-{id}")),
            member_name: None,
            wave_id: None,
            rework_count: 0,
            last_activity_at: None,
        }
    }

    fn snapshot(dispatches: Vec<WorkerDispatch>, team_id: Option<&str>, run_status: &str) -> RunSnapshot {
        RunSnapshot {
            run: OrchestrationRun {
                id: "orch-run".into(),
                objective: String::new(),
                coordinator_provider: Provider::Codex,
                coordinator_session_id: None,
                coordinator_run_id: None,
                coordinator_model: None,
                coordinator_reasoning_effort: None,
                coordinator_permission_mode: None,
                cwd: "/work".into(),
                status: run_status.into(),
                revision: 1,
                consumer_generation: 1,
                origin_client_id: None,
                created_at: 0,
                updated_at: 0,
                team_id: team_id.map(str::to_owned),
                coordinator_conversation_id: Some("main".into()),
            },
            tasks: Vec::new(),
            dispatches,
            messages: Vec::new(),
            pending_questions: Vec::new(),
            team: None,
            pending_plan: None,
            live_org: None,
        }
    }

    fn collaborations_with(dispatches: Vec<WorkerDispatch>) -> Collaborations {
        let mut collaborations = Collaborations::default();
        collaborations.runs = vec![Arc::new(snapshot(dispatches, None, "active"))];
        collaborations
    }

    fn run_summary(id: &str, conversation_id: &str) -> crate::service::RunSummary {
        crate::service::RunSummary {
            id: id.into(),
            client_message_id: None,
            conversation_id: conversation_id.into(),
            project_id: String::new(),
            title: String::new(),
            provider: Provider::Codex,
            model: None,
            routing: None,
        }
    }

    #[test]
    fn worker_conversation_and_run_detection_never_hits_main_or_plain() {
        let collaborations = collaborations_with(vec![dispatch(
            "d1",
            Some("conv-worker"),
            Some("run-worker"),
            "running",
            false,
        )]);
        assert!(collaborations.is_worker_conversation("conv-worker"));
        assert!(collaborations.is_worker_run("run-worker"));
        // Main session and ordinary conversations must never be treated as workers.
        assert!(!collaborations.is_worker_conversation("main"));
        assert!(!collaborations.is_worker_conversation("ordinary"));
        assert!(!collaborations.is_worker_run("orch-run"));
        assert!(!collaborations.is_worker_run("ordinary-run"));
    }

    #[test]
    fn contains_session_and_run_match_worker_ids() {
        let collaborations = collaborations_with(vec![dispatch(
            "d1",
            Some("conv-worker"),
            Some("run-worker"),
            "running",
            false,
        )]);
        // `contains_session` matches both the worker conversation and the worker run.
        assert!(collaborations.contains_session(Provider::Codex, "conv-worker"));
        assert!(collaborations.contains_session(Provider::Codex, "run-worker"));
        assert!(!collaborations.contains_session(Provider::Codex, "main"));

        assert!(collaborations.contains_run(&run_summary("run-worker", "conv-worker")));
        assert!(collaborations.contains_run(&run_summary("run-worker", "")));
        assert!(!collaborations.contains_run(&run_summary("plain-run", "plain-conv")));
    }

    #[test]
    fn team_run_summary_aggregates_live_attention_and_team_name() {
        // Live run: any_live true, no attention needed.
        let collaborations = collaborations_with(vec![dispatch(
            "d1",
            Some("conv-1"),
            Some("run-1"),
            "running",
            false,
        )]);
        let summary = collaborations.team_run_summary(Provider::Codex, "main").unwrap();
        assert!(summary.any_live);
        assert!(!summary.needs_attention);

        // Finished run with a failed member: needs attention, but nothing is live.
        let mut collaborations = Collaborations::default();
        collaborations.runs = vec![Arc::new(snapshot(
            vec![dispatch(
                "d1",
                Some("conv-1"),
                Some("run-1"),
                "failed",
                false,
            )],
            Some("frontend-team"),
            "completed",
        ))];
        let summary = collaborations.team_run_summary(Provider::Codex, "main").unwrap();
        assert!(!summary.any_live);
        assert!(summary.needs_attention);
        assert_eq!(summary.team_name.as_deref(), Some("frontend-team"));

        // Plain conversation has no team run summary at all.
        assert!(collaborations.team_run_summary(Provider::Codex, "ordinary").is_none());
    }

    #[test]
    fn team_run_summary_is_idle_without_a_live_turn_or_dispatch() {
        let mut collaborations = Collaborations::default();
        let mut snap = snapshot(
            vec![dispatch(
                "d1",
                Some("conv-1"),
                Some("run-1"),
                "completed",
                false,
            )],
            Some("finished-team"),
            // Even a stale `active` status must not keep the sidebar spinning.
            "active",
        );
        snap.run.coordinator_run_id = None;
        collaborations.runs = vec![Arc::new(snap)];
        let summary = collaborations.team_run_summary(Provider::Codex, "main").unwrap();
        assert!(!summary.any_live);
        assert!(!summary.needs_attention);

        // A live coordinator turn is enough to mark the team as running again.
        let mut live = (*collaborations.runs[0]).clone();
        live.run.coordinator_run_id = Some("coord-run".into());
        collaborations.runs = vec![Arc::new(live)];
        assert!(collaborations.team_run_summary(Provider::Codex, "main").unwrap().any_live);
    }

    #[test]
    fn team_run_summary_shows_attention_for_a_pending_plan_without_live_work() {
        let mut snap = snapshot(
            vec![dispatch(
                "d1",
                Some("conv-1"),
                Some("run-1"),
                "completed",
                false,
            )],
            Some("team"),
            "active",
        );
        snap.pending_plan = Some(DispatchPlan {
            id: "plan-1".into(),
            run_id: snap.run.id.clone(),
            team_id: "team".into(),
            summary: String::new(),
            items: Vec::new(),
            status: "pending".into(),
            feedback: None,
            created_at: 0,
            updated_at: 0,
        });
        let mut collaborations = Collaborations::default();
        collaborations.runs = vec![Arc::new(snap)];
        let summary = collaborations.team_run_summary(Provider::Codex, "main").unwrap();
        assert!(!summary.any_live, "waiting for approval is not live work");
        assert!(summary.needs_attention, "pending plan needs an amber reminder");
    }

    #[test]
    fn refresh_teams_queues_followup_when_already_loading() {
        let ctx = egui::Context::default();
        let mut collaborations = Collaborations::default();
        collaborations.loading_teams = true;
        collaborations.refresh_teams(&ctx);
        assert!(
            collaborations.pending_teams_refresh,
            "a refresh requested while another is in flight must not be dropped"
        );
    }

    #[test]
    fn reorder_teams_updates_locally_coalesces_in_flight_and_keeps_order_across_stale_refresh() {
        let ctx = egui::Context::default();
        let make_team = |id: &str, sort_order: i32| TeamPreset {
            id: id.into(),
            name: id.into(),
            description: String::new(),
            dispatch_mode: crate::orchestration::DispatchMode::ConfirmBeforeDispatch,
            default_workspace_policy: crate::orchestration::WorkspacePolicy::Shared,
            watchdog_timeout_secs: 300,
            members: Vec::new(),
            sort_order,
            created_at: sort_order as i64,
            updated_at: sort_order as i64,
        };
        let mut collaborations = Collaborations::default();
        collaborations.teams = vec![
            make_team("team_a", 0),
            make_team("team_b", 1),
            make_team("team_c", 2),
        ];
        // Simulate an in-flight reorder request so follow-up moves coalesce.
        collaborations.writing.insert(TEAM_REORDER_KEY.into());

        collaborations.reorder_teams(
            &ctx,
            vec!["team_b".into(), "team_a".into(), "team_c".into()],
        );
        collaborations.reorder_teams(
            &ctx,
            vec!["team_c".into(), "team_b".into(), "team_a".into()],
        );
        let ids: Vec<&str> = collaborations.teams.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["team_c", "team_b", "team_a"]);
        assert_eq!(
            collaborations.pending_team_reorder.as_deref(),
            Some(&["team_c".to_owned(), "team_b".to_owned(), "team_a".to_owned()][..])
        );

        // A stale Teams refresh arriving while reorder is still in flight must not
        // snap the local list back to the pre-reorder order.
        let _ = collaborations.tx.send(Event::Teams(Ok(TeamsPayload {
            teams: vec![
                make_team("team_a", 0),
                make_team("team_b", 1),
                make_team("team_c", 2),
            ],
            bindings: Vec::new(),
        })));
        collaborations.poll(&ctx, true);
        let ids_after_stale: Vec<&str> =
            collaborations.teams.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids_after_stale, vec!["team_c", "team_b", "team_a"]);

        // A reorder failure clears queued state and surfaces the error.
        let _ = collaborations.tx.send(Event::TeamMutation(
            TEAM_REORDER_KEY.into(),
            Err("保存排序失败".into()),
        ));
        collaborations.poll(&ctx, true);
        assert!(collaborations.pending_team_reorder.is_none());
        assert!(collaborations.desired_team_order.is_none());
        assert_eq!(collaborations.error.as_deref(), Some("保存排序失败"));
        assert_eq!(
            collaborations
                .last_team_mutation
                .as_ref()
                .map(TeamMutationOutcome::kind),
            Some(TeamMutationKind::Reorder)
        );
    }

    #[test]
    fn connect_local_ignores_rotating_pairing_code_while_connected_or_connecting() {
        let ctx = egui::Context::default();
        let addr = "http://127.0.0.1:41234";
        let mut collaborations = Collaborations::default();
        collaborations.local_target = Some(addr.to_owned());
        collaborations.api = Some(Api::Local(LocalApi::dummy(addr)));
        collaborations.runs = vec![Arc::new(snapshot(
            vec![dispatch("d1", Some("conv-1"), Some("run-1"), "running", false)],
            Some("team-1"),
            "active",
        ))];
        collaborations.runs_loaded = true;
        collaborations.teams_loaded = true;
        collaborations.team_bindings.push(TeamSessionBinding {
            provider: Provider::Codex,
            session_id: "main".into(),
            team_id: "team-1".into(),
            bound_at: 1,
        });
        let initial_generation = collaborations.generation;

        // Pairing codes rotate every 5 minutes; passing a brand-new code for
        // the same loopback address must not reset runs/bindings or reconnect.
        collaborations.connect_local(&ctx, addr.to_owned(), "87654321".to_owned());
        assert_eq!(collaborations.generation, initial_generation);
        assert!(matches!(collaborations.api, Some(Api::Local(_))));
        assert!(!collaborations.connecting);
        assert_eq!(collaborations.runs.len(), 1);
        assert_eq!(collaborations.team_bindings.len(), 1);
        assert!(collaborations.runs_loaded);
        assert!(collaborations.teams_loaded);

        // Even while a local connect is already in flight, a code rotation must
        // not tear down the channel or reset cached state.
        collaborations.api = None;
        collaborations.connecting = true;
        collaborations.connect_local(&ctx, addr.to_owned(), "99999999".to_owned());
        assert_eq!(collaborations.generation, initial_generation);
        assert!(collaborations.connecting);
        assert_eq!(collaborations.runs.len(), 1);
    }

    #[test]
    fn local_access_denied_clears_transport_without_wiping_cached_team_state() {
        let addr = "http://127.0.0.1:41234";
        let mut collaborations = Collaborations::default();
        collaborations.local_target = Some(addr.to_owned());
        collaborations.api = Some(Api::Local(LocalApi::dummy(addr)));
        collaborations.runs = vec![Arc::new(snapshot(vec![], Some("team-1"), "active"))];
        collaborations.runs_loaded = true;
        collaborations.teams_loaded = true;

        collaborations.handle_access_denied("401 先和电脑配对".into());
        assert!(collaborations.api.is_none());
        assert!(!collaborations.access_revoked);
        assert_eq!(collaborations.runs.len(), 1);
        assert!(collaborations.runs_loaded);
        assert!(collaborations.teams_loaded);
    }

    #[test]
    fn run_for_conversation_falls_back_to_conversation_id_across_providers() {
        let mut collaborations = Collaborations::default();
        collaborations.runs = vec![Arc::new(snapshot(vec![], Some("team-1"), "active"))];

        assert!(collaborations.run_for_conversation(Provider::Codex, "main").is_some());
        assert!(
            collaborations
                .run_for_conversation(Provider::Claude, "main")
                .is_some(),
            "Naro conversation UUID should still match its team run even if the view provider changed"
        );
    }
}
