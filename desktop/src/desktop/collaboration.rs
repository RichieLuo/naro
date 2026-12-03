//! Desktop client state for Naro Orchestration (Worker Dock, Approvals, Lineage).
mod api;

use super::RemoteClient;
use crate::{
    engine::Provider,
    git::WorktreeDiff,
    orchestration::{OrchestrationSettings, RunSnapshot, WorkerDispatch},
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
    Action(String, Result<Value, String>),
    Diff(String, String, Result<WorktreeDiff, String>),
}

pub(super) struct Collaborations {
    api: Option<Api>,
    local_target: Option<(String, String)>,
    connecting: bool,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    pub runs: Vec<Arc<RunSnapshot>>,
    pub settings: OrchestrationSettings,
    pub engines: Vec<EngineInfo>,
    pub error: Option<String>,
    pub notice: Option<String>,
    pub access_revoked: bool,
    pub writing: HashSet<String>,
    pub pending_diff: Option<(String, String, WorktreeDiff)>,
    settings_loaded: bool,
    loading_runs: bool,
    last_refresh: Option<Instant>,
    generation: u64,
}

impl Default for Collaborations {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            api: None,
            local_target: None,
            connecting: false,
            tx,
            rx,
            runs: vec![],
            settings: OrchestrationSettings::default(),
            engines: vec![],
            error: None,
            notice: None,
            access_revoked: false,
            writing: HashSet::new(),
            pending_diff: None,
            settings_loaded: false,
            loading_runs: false,
            last_refresh: None,
            generation: 0,
        }
    }
}

impl Collaborations {
    pub fn connect_local(&mut self, ctx: &egui::Context, address: String, code: String) {
        if self.local_target.as_ref() == Some(&(address.clone(), code.clone()))
            && (self.api.is_some() || self.connecting)
        {
            return;
        }
        self.reset();
        self.local_target = Some((address.clone(), code.clone()));
        self.connecting = true;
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
        self.runs.clear();
        self.error = None;
        self.notice = None;
        self.access_revoked = false;
        self.writing.clear();
        self.pending_diff = None;
        self.settings_loaded = false;
        self.loading_runs = false;
        self.last_refresh = None;
    }

    pub fn revoke(&mut self, message: String) {
        self.access_revoked = true;
        self.error = Some(message);
        self.runs.clear();
    }

    pub fn is_enabled_for(&self, session_override: Option<bool>) -> bool {
        if self.access_revoked {
            return false;
        }
        session_override.unwrap_or(self.settings.enabled)
    }

    pub fn poll(&mut self, ctx: &egui::Context) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                Event::Connected(Ok(local)) => {
                    self.connecting = false;
                    self.api = Some(Api::Local(local));
                    self.error = None;
                    self.refresh_settings(ctx);
                    self.refresh(ctx);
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
                        self.revoke(err);
                    }
                }
                Event::Runs(Ok(list)) => {
                    self.loading_runs = false;
                    self.runs = list.into_iter().map(Arc::new).collect();
                    self.error = None;
                }
                Event::Runs(Err(err)) => {
                    self.loading_runs = false;
                    if is_access_denied(&err) {
                        self.revoke(err);
                    } else {
                        self.error = Some(err);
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
                                self.revoke(err);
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
                    && (session_id.is_some_and(|sid| s.run.coordinator_session_id.as_deref() == Some(sid))
                        || run_id.is_some_and(|rid| s.run.coordinator_run_id.as_deref() == Some(rid)))
            })
            .cloned()
            .collect()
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

    pub fn contains_session(&self, provider: Provider, session_id: &str) -> bool {
        self.runs.iter().any(|s| {
            s.dispatches.iter().any(|d| {
                d.provider == provider && d.worker_session_id.as_deref() == Some(session_id)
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
