//! Smart Team collaboration host owned by an ordinary native conversation.
mod model;
mod runtime;
mod snapshot;
#[cfg(test)]
mod tests;
use crate::{
    engine::{self, Provider, TurnRequest},
    service::Service,
};
pub use model::*;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fmt, fs,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, Weak},
    time::Duration,
};

#[derive(Clone)]
pub struct ToolConnection {
    pub endpoint: String,
    pub token: String,
    pub instructions: String,
}

impl ToolConnection {
    pub fn instructions_text(&self) -> &str {
        if self.instructions.trim().is_empty() {
            crate::collaboration_bridge::CALLER_INSTRUCTIONS
        } else {
            &self.instructions
        }
    }
}

impl fmt::Debug for ToolConnection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ToolConnection")
            .field("endpoint", &self.endpoint)
            .field("token", &"[redacted]")
            .finish()
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Operation {
    fingerprint: String,
    result: Value,
}

#[derive(Default, Serialize, Deserialize)]
struct Data {
    records: HashMap<String, Collaboration>,
    operations: HashMap<String, Operation>,
    #[serde(default)]
    profiles: HashMap<String, Profile>,
}

struct Store {
    conn: Connection,
    data: Data,
}

impl Store {
    fn save(&mut self) -> Result<(), String> {
        let bytes = serde_json::to_vec(&self.data).map_err(|e| e.to_string())?;
        self.conn
            .execute(
                "INSERT INTO collaboration_state(id,payload) VALUES(1,?1) ON CONFLICT(id) DO UPDATE SET payload=excluded.payload",
                [bytes],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    fn repeated(&self, op: &str, payload: &Value) -> Result<Option<Value>, String> {
        if op.is_empty() {
            return Ok(None);
        }
        let fingerprint = snapshot::hash(payload.to_string().as_bytes());
        match self.data.operations.get(op) {
            Some(previous) if previous.fingerprint != fingerprint => {
                Err("操作标识已用于不同请求，拒绝重复执行".into())
            }
            Some(previous) => Ok(Some(previous.result.clone())),
            None => Ok(None),
        }
    }

    fn remember(&mut self, op: &str, payload: &Value, result: Value) {
        if op.is_empty() {
            return;
        }
        self.data.operations.insert(
            op.into(),
            Operation {
                fingerprint: snapshot::hash(payload.to_string().as_bytes()),
                result,
            },
        );
    }
}

type SessionGrantKey = (Provider, String, Option<String>);

pub(crate) struct Inner {
    service: Service,
    store: Mutex<Store>,
    changed: Condvar,
    tokens: Mutex<HashMap<String, String>>,
    grants: Mutex<HashMap<SessionGrantKey, Authorization>>,
    endpoint: String,
    snapshots: PathBuf,
    workers: Mutex<std::collections::HashSet<String>>,
    actions: Mutex<()>,
}

#[derive(Clone)]
pub struct Collaborations(Arc<Inner>);

#[derive(Clone, Default)]
pub struct WeakCollaborations(Weak<Inner>);

impl WeakCollaborations {
    pub fn upgrade(&self) -> Option<Collaborations> {
        self.0.upgrade().map(Collaborations)
    }
}

impl Collaborations {
    pub fn open(service: Service, endpoint: String) -> Result<Self, String> {
        Self::open_at(
            service,
            endpoint,
            &crate::settings::state_dir()?.join("conversation-helpers"),
        )
    }

    fn open_at(service: Service, endpoint: String, dir: &Path) -> Result<Self, String> {
        fs::create_dir_all(dir.join("snapshots")).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
                .map_err(|e| e.to_string())?;
            fs::set_permissions(dir.join("snapshots"), fs::Permissions::from_mode(0o700))
                .map_err(|e| e.to_string())?;
        }
        let conn = Connection::open(dir.join("helpers.sqlite3")).map_err(|e| e.to_string())?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; CREATE TABLE IF NOT EXISTS collaboration_state(id INTEGER PRIMARY KEY CHECK(id=1),payload BLOB NOT NULL);",
        )
        .map_err(|e| e.to_string())?;
        let bytes = conn.query_row(
            "SELECT payload FROM collaboration_state WHERE id=1",
            [],
            |r| r.get::<_, Vec<u8>>(0),
        );
        let mut data: Data = match bytes {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
            Err(rusqlite::Error::QueryReturnedNoRows) => Data::default(),
            Err(e) => return Err(e.to_string()),
        };
        for c in data.records.values_mut() {
            let had_active = c.helpers.iter().any(|h| h.active());
            if had_active {
                c.status = "stopped".into();
                for h in c.helpers.iter_mut().filter(|h| h.active()) {
                    h.status = "stopped".into();
                    h.delivery = "stopped".into();
                    h.approval = None;
                    h.question = None;
                    h.error = Some("应用已重启，任务已停止".into());
                    for a in h.attempts.iter_mut().filter(|a| a.ended_at.is_none()) {
                        a.status = "stopped".into();
                        a.ended_at = Some(now());
                    }
                }
                c.event("restart", "应用已重启，进行中的团队任务已停止");
            }
        }
        let this = Self(Arc::new(Inner {
            service: service.clone(),
            store: Mutex::new(Store { conn, data }),
            changed: Condvar::new(),
            tokens: Mutex::new(HashMap::new()),
            grants: Mutex::new(HashMap::new()),
            endpoint,
            snapshots: dir.join("snapshots"),
            workers: Mutex::new(Default::default()),
            actions: Mutex::new(()),
        }));
        this.0.store.lock().unwrap().save()?;
        service.set_collaborations(this.downgrade());
        let weak = this.downgrade();
        std::thread::Builder::new()
            .name("naro-helper-events".into())
            .spawn(move || {
                loop {
                    let Some(host) = weak.upgrade() else { break };
                    host.tick();
                    drop(host);
                    std::thread::sleep(Duration::from_millis(80));
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(this)
    }

    pub fn downgrade(&self) -> WeakCollaborations {
        WeakCollaborations(Arc::downgrade(&self.0))
    }

    pub fn capabilities(&self) -> Value {
        json!({
            "engines": Provider::ALL.map(|p| {
                let cap = engine::helper_capability(p);
                json!({
                    "provider": p,
                    "can_call_helpers": true,
                    "can_be_helper": true,
                    "read_only": cap.materials_only,
                    "reason": cap.reason
                })
            }),
            "limits": {
                "max_helpers": 12,
                "max_attempts": 48,
                "concurrency": 4,
                "timeout_seconds": 1800,
                "min_timeout_seconds": 30,
                "max_profiles": 12,
                "default_helpers": 6,
                "default_attempts": 24,
                "default_timeout_seconds": 1200
            }
        })
    }

    pub fn options_capabilities(&self) -> Value {
        let mut permission_modes = Vec::new();
        let mut permission_errors = Vec::new();
        for provider in Provider::ALL {
            match self.0.service.models(provider, false) {
                Ok(catalog) => {
                    permission_modes.extend(engine::helper_permission_choices(provider, &catalog))
                }
                Err(error) => {
                    permission_errors.push(json!({"provider": provider, "error": error}))
                }
            }
        }
        json!({
            "permission_modes": permission_modes,
            "permission_errors": permission_errors,
            "materials_only": engine::materials_only_supported(),
            "engines": Provider::ALL.map(engine::helper_capability)
        })
    }

    pub fn list(&self) -> Vec<Collaboration> {
        let mut records: Vec<_> = self
            .0
            .store
            .lock()
            .unwrap()
            .data
            .records
            .values()
            .cloned()
            .collect();
        records.sort_by_key(|c| std::cmp::Reverse(c.updated_at));
        records
    }

    pub fn get(&self, id: &str) -> Result<Collaboration, String> {
        self.0
            .store
            .lock()
            .unwrap()
            .data
            .records
            .get(id)
            .cloned()
            .ok_or("协作记录不存在".into())
    }

    pub fn profiles(&self) -> Vec<Profile> {
        let mut profiles: Vec<_> = self
            .0
            .store
            .lock()
            .unwrap()
            .data
            .profiles
            .values()
            .cloned()
            .collect();
        profiles.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
        profiles
    }

    pub fn save_profile(&self, mut request: SaveProfile) -> Result<Profile, String> {
        let _actions = self.0.actions.lock().unwrap();
        if request.operation_id.trim().is_empty() {
            request.operation_id = id();
        }
        let payload = json!({"kind": "profile", "request": request});
        {
            let db = self.0.store.lock().unwrap();
            if let Some(v) = db.repeated(&request.operation_id, &payload)? {
                return serde_json::from_value(v).map_err(|e| e.to_string());
            }
        }
        let mut authorization: Authorization =
            serde_json::from_value(json!({"scope": "session", "profiles": [request.profile]}))
                .map_err(|e| e.to_string())?;
        self.validate_authorization(&mut authorization)?;
        let profile = authorization.profiles.remove(0);
        let mut db = self.0.store.lock().unwrap();
        db.data.profiles.insert(profile.id.clone(), profile.clone());
        db.remember(&request.operation_id, &payload, json!(profile));
        db.save()?;
        Ok(profile)
    }

    pub fn delete_profile(&self, profile_id: &str) -> Result<(), String> {
        let _actions = self.0.actions.lock().unwrap();
        let mut db = self.0.store.lock().unwrap();
        db.data.profiles.remove(profile_id);
        db.save()?;
        Ok(())
    }

    pub fn owns_run(&self, id: &str) -> bool {
        self.list().iter().any(|c| {
            c.helpers
                .iter()
                .any(|h| h.attempts.iter().any(|a| a.run_id.as_deref() == Some(id)))
        })
    }

    pub fn owns_session(&self, provider: Provider, id: &str) -> bool {
        self.list().iter().any(|c| {
            c.helpers.iter().any(|h| {
                h.profile.provider == provider
                    && (h.session_id.as_deref() == Some(id)
                        || h.attempts.iter().any(|a| {
                            a.session_id.as_deref() == Some(id)
                                || a.work.agents.iter().any(|child| child.id == id)
                        }))
            })
        })
    }

    pub(super) fn validate_authorization(&self, a: &mut Authorization) -> Result<(), String> {
        if !matches!(a.scope.as_str(), "turn" | "session") {
            a.scope = "session".into();
        }
        if !a.enabled {
            return Ok(());
        }
        if a.profiles.is_empty() || a.profiles.len() > 12 {
            return Err("请至少配置 1 位团队成员（最多 12 位）".into());
        }
        a.max_helpers = a.max_helpers.clamp(1, 12);
        a.max_attempts = a.max_attempts.clamp(1, 48);
        a.timeout_seconds = a.timeout_seconds.clamp(30, 1800);
        let mut seen = std::collections::HashSet::new();
        for p in &mut a.profiles {
            if p.id.is_empty() {
                p.id = id();
            }
            if p.id.len() > 128
                || !seen.insert(p.id.clone())
                || p.name.len() > 256
                || p.purpose.len() > 4096
            {
                return Err("成员标识重复或名称/职责过长".into());
            }
            if p.name.trim().is_empty() {
                p.name = p.provider.label().into();
            }
            let needs_catalog = p.model.is_some()
                || p.reasoning_effort.is_some()
                || p.fast_mode.is_some();
            if needs_catalog {
                if let Ok(catalog) = self.0.service.models(p.provider, false) {
                    let selected = p
                        .model
                        .as_ref()
                        .map(|m| {
                            catalog.models.iter().find(|x| &x.id == m).ok_or_else(|| {
                                format!("{} 所选模型不可用，请重新选择", p.name)
                            })
                        })
                        .transpose()?;
                    let model = selected.or_else(|| {
                        catalog
                            .default_model
                            .as_ref()
                            .and_then(|id| catalog.models.iter().find(|m| &m.id == id))
                    });
                    if let Some(e) = &p.reasoning_effort {
                        if model.is_some_and(|m| {
                            !m.reasoning_efforts.is_empty()
                                && !m.reasoning_efforts.iter().any(|x| &x.id == e)
                        }) {
                            return Err(format!("{} 不支持所选思考强度", p.name));
                        }
                    }
                    if p.fast_mode.is_some() && model.is_some_and(|m| !m.fast_mode) {
                        return Err(format!("{} 所选模型不支持快速模式", p.name));
                    }
                }
            }
            engine::helper_permission_options(
                p.provider,
                p.permission_mode.as_deref(),
                p.read_only,
            )?;
        }
        Ok(())
    }

    /// Called for an ordinary turn only, before any process is launched.
    pub fn prepare(
        &self,
        request: &mut TurnRequest,
        parent_run_id: &str,
        origin: Option<String>,
    ) -> Result<Option<String>, String> {
        let key = request
            .session_id
            .as_ref()
            .map(|s| (request.provider, s.clone(), origin.clone()));
        let mut auth = request.collaboration.take().or_else(|| {
            key.as_ref()
                .and_then(|k| self.0.grants.lock().unwrap().get(k).cloned())
        });
        if let Some(a) = auth.as_ref()
            && !a.enabled
        {
            if let Some(k) = &key {
                self.0.grants.lock().unwrap().remove(k);
            }
            for c in self.list().iter().filter(|c| {
                c.parent_provider == request.provider
                    && c.parent_session_id == request.session_id
                    && c.parent_session_id.is_some()
            }) {
                let _ = self.stop(&c.id, None);
            }
            return Ok(None);
        }
        let Some(a) = auth.as_mut() else {
            return Ok(None);
        };
        self.validate_authorization(a)?;

        // Reuse existing session-scoped team collaboration across turns smoothly.
        if a.scope == "session" && request.session_id.is_some() {
            let previous = self.list().into_iter().find(|c| {
                c.parent_provider == request.provider
                    && c.parent_session_id == request.session_id
                    && c.origin_client_id == origin
                    && c.scope == "session"
                    && matches!(c.status.as_str(), "parent_finished" | "active")
            });
            if let Some(previous) = previous {
                let mut db = self.0.store.lock().unwrap();
                if let Some(c) = db.data.records.get_mut(&previous.id) {
                    c.parent_run_id = parent_run_id.into();
                    c.authorization = a.clone();
                    c.status = "active".into();
                    c.updated_at = now();
                    c.revision += 1;
                    db.save()?;
                }
                if let Some(k) = &key {
                    self.0.grants.lock().unwrap().insert(k.clone(), a.clone());
                }
                let token = format!(
                    "{}{}",
                    uuid::Uuid::new_v4().simple(),
                    uuid::Uuid::new_v4().simple()
                );
                self.0
                    .tokens
                    .lock()
                    .unwrap()
                    .insert(token.clone(), previous.id.clone());
                request.helper_tools = Some(ToolConnection {
                    endpoint: self.0.endpoint.clone(),
                    token,
                    instructions: crate::collaboration_bridge::caller_instructions(&a.profiles),
                });
                return Ok(Some(previous.id));
            }
        }

        let cid = id();
        let member_names: Vec<_> = a.profiles.iter().map(|p| p.name.as_str()).collect();
        let c = Collaboration {
            id: cid.clone(),
            parent_run_id: parent_run_id.into(),
            parent_provider: request.provider,
            parent_session_id: request.session_id.clone(),
            cwd: request.cwd.clone(),
            scope: a.scope.clone(),
            status: "active".into(),
            revision: 1,
            authorization: a.clone(),
            helpers: vec![],
            events: vec![Event {
                id: id(),
                at: now(),
                kind: "authorized".into(),
                message: format!("智能团队已就绪：{}", member_names.join("、")),
            }],
            launch_count: 0,
            attempt_count: 0,
            token_usage: None,
            cost: None,
            error: None,
            redacted: false,
            created_at: now(),
            updated_at: now(),
            origin_client_id: origin.clone(),
        };
        {
            let mut db = self.0.store.lock().unwrap();
            db.data.records.insert(cid.clone(), c);
            db.save()?;
        }
        if a.scope == "session"
            && let Some(k) = key
        {
            self.0.grants.lock().unwrap().insert(k, a.clone());
        }
        let token = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        self.0
            .tokens
            .lock()
            .unwrap()
            .insert(token.clone(), cid.clone());
        request.helper_tools = Some(ToolConnection {
            endpoint: self.0.endpoint.clone(),
            token,
            instructions: crate::collaboration_bridge::caller_instructions(&a.profiles),
        });
        Ok(Some(cid))
    }

    pub fn session_started(&self, cid: &str, session: &str) {
        let mut db = self.0.store.lock().unwrap();
        if let Some(c) = db.data.records.get_mut(cid) {
            c.parent_session_id = Some(session.into());
            if c.scope == "session" && c.authorization.enabled {
                self.0.grants.lock().unwrap().insert(
                    (
                        c.parent_provider,
                        session.into(),
                        c.origin_client_id.clone(),
                    ),
                    c.authorization.clone(),
                );
            }
            let _ = db.save();
        }
    }

    pub fn parent_finished(&self, cid: &str, cancelled: bool) {
        if cancelled {
            let _ = self.stop(cid, None);
            return;
        }
        self.0.tokens.lock().unwrap().retain(|_, id| id != cid);
        let mut db = self.0.store.lock().unwrap();
        if let Some(c) = db.data.records.get_mut(cid) {
            if c.status != "active" {
                return;
            }
            c.status = "parent_finished".into();
            for h in &mut c.helpers {
                if !matches!(h.delivery.as_str(), "tool_result" | "stopped") {
                    h.delivery = "next_turn".into();
                }
            }
            c.updated_at = now();
            c.revision += 1;
            let _ = db.save();
        }
        self.0.changed.notify_all();
    }

    pub fn handoff(&self, provider: Provider, session: Option<&str>) -> String {
        let Some(session) = session else {
            return String::new();
        };
        let mut db = self.0.store.lock().unwrap();
        let mut returned = vec![];
        for c in db.data.records.values_mut().filter(|c| {
            c.parent_provider == provider && c.parent_session_id.as_deref() == Some(session)
        }) {
            for h in &mut c.helpers {
                if h.delivery == "next_turn" && !h.active() {
                    returned.push(json!({
                        "helper_id": h.id,
                        "member": h.profile.name,
                        "provider": h.profile.provider,
                        "goal": h.goal,
                        "status": h.status,
                        "output": h.output,
                        "error": h.error
                    }));
                    h.delivery = "tool_result".into();
                }
            }
        }
        let _ = db.save();
        if returned.is_empty() {
            String::new()
        } else {
            format!(
                "\n\n[Naro 智能团队交接：以下是上一轮未领取的团队成员结果]\n{}",
                json!(returned)
            )
        }
    }

    pub fn revoke_client(&self, client: &str) {
        for c in self
            .list()
            .iter()
            .filter(|c| c.origin_client_id.as_deref() == Some(client))
        {
            let _ = self.stop(&c.id, None);
        }
    }
}
