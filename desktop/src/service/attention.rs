use super::{Approval, RunSummary, Service, Snapshot, Status, permissions::provider_key};
use crate::{engine, engine::Provider, settings};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, sync::MutexGuard};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct SessionAttention {
    pub provider: Provider,
    pub session_id: Option<String>,
    pub run_id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unread_reply: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unread_error: Option<AttentionError>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_approval: Option<AttentionApproval>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct AttentionError {
    pub run_id: String,
    pub message: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct AttentionApproval {
    pub run_id: String,
    pub approval_id: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct AttentionRead {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unread_reply: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unread_error: Option<String>,
}

const DB_ERROR: &str = "无法读取或保存会话标识";

fn session_key(provider: Provider, id: &str) -> String {
    format!("{}/{id}", provider_key(provider))
}

fn run_key(id: &str) -> String {
    format!("run/{id}")
}

fn attention_key(provider: Provider, session: Option<&str>, run: &str) -> String {
    session.map_or_else(|| run_key(run), |id| session_key(provider, id))
}

impl SessionAttention {
    pub(super) fn for_approval(run: &RunSummary, approval: &Approval) -> Self {
        Self {
            provider: run.provider,
            session_id: run.session_id.clone(),
            run_id: run.id.clone(),
            title: run.title.clone(),
            unread_reply: None,
            unread_error: None,
            pending_approval: Some(AttentionApproval {
                run_id: run.id.clone(),
                approval_id: approval.id.clone(),
            }),
        }
    }
}

impl Service {
    fn attention_db(&self) -> Result<MutexGuard<'_, Option<Connection>>, String> {
        let mut db = self.0.attention.lock().unwrap();
        if db.is_none() {
            let directory = settings::state_dir()?;
            std::fs::create_dir_all(&directory).map_err(|_| DB_ERROR)?;
            let connection = Connection::open(directory.join("session-attention.sqlite3"))
                .map_err(|_| DB_ERROR)?;
            init(&connection).map_err(|_| DB_ERROR)?;
            *db = Some(connection);
        }
        Ok(db)
    }

    pub(super) fn record_attention(&self, snapshot: &Snapshot) -> Result<(), String> {
        let (reply, error) = match snapshot.status {
            Status::Complete => (Some(snapshot.run.id.as_str()), None),
            Status::Failed => (None, snapshot.error.as_deref()),
            Status::Running | Status::Stopped => return Ok(()),
        };
        let run = &snapshot.run;
        let key = attention_key(run.provider, run.session_id.as_deref(), &run.id);
        self.attention_db()?
            .as_ref()
            .unwrap()
            .execute(
                "INSERT INTO attention
                    (key, provider, session_id, run_id, title, unread_reply, error_run_id, error_message)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT (key) DO UPDATE SET
                    run_id = excluded.run_id,
                    title = excluded.title,
                    unread_reply = coalesce(excluded.unread_reply, attention.unread_reply),
                    error_run_id = coalesce(excluded.error_run_id, attention.error_run_id),
                    error_message = coalesce(excluded.error_message, attention.error_message)",
                params![
                    key,
                    provider_key(run.provider),
                    run.session_id,
                    run.id,
                    run.title,
                    reply,
                    error.map(|_| &run.id),
                    error.map(|message| engine::cut(message, 4096)),
                ],
            )
            .map_err(|_| DB_ERROR)?;
        Ok(())
    }

    pub(super) fn session_attention(
        &self,
        pending: Vec<SessionAttention>,
    ) -> Vec<SessionAttention> {
        let mut records = self.read_attention().unwrap_or_default();
        for mut item in pending {
            let key = attention_key(item.provider, item.session_id.as_deref(), &item.run_id);
            if let Some(previous) = records.remove(&key) {
                item.unread_reply = previous.unread_reply;
                item.unread_error = previous.unread_error;
            }
            records.insert(key, item);
        }
        let mut records: Vec<_> = records.into_values().collect();
        records.sort_unstable_by(|left, right| left.run_id.cmp(&right.run_id));
        records
    }

    fn read_attention(&self) -> Result<HashMap<String, SessionAttention>, String> {
        let db = self.attention_db()?;
        let mut query = db
            .as_ref()
            .unwrap()
            .prepare(
                "SELECT key, provider, session_id, run_id, title, unread_reply, error_run_id, error_message
                 FROM attention",
            )
            .map_err(|_| DB_ERROR)?;
        let mut rows = query.query([]).map_err(|_| DB_ERROR)?;
        let mut result = HashMap::new();
        while let Some(row) = rows.next().map_err(|_| DB_ERROR)? {
            let (key, item) = read_row(row).map_err(|_| DB_ERROR)?;
            result.insert(key, item);
        }
        Ok(result)
    }

    pub fn acknowledge_attention(
        &self,
        provider: Provider,
        id: &str,
        read: &AttentionRead,
    ) -> Result<(), String> {
        if !engine::likely_id(id) {
            return Err("会话 ID 无效".into());
        }
        self.acknowledge(&session_key(provider, id), read)
    }

    pub fn acknowledge_run_attention(&self, id: &str, read: &AttentionRead) -> Result<(), String> {
        if uuid::Uuid::parse_str(id).is_err() {
            return Err("任务 ID 无效".into());
        }
        self.acknowledge(&run_key(id), read)
    }

    pub(super) fn dismiss_session_attention(
        &self,
        provider: Provider,
        id: &str,
    ) -> Result<(), String> {
        self.attention_db()?
            .as_ref()
            .unwrap()
            .execute(
                "DELETE FROM attention WHERE key = ?1",
                [session_key(provider, id)],
            )
            .map_err(|_| DB_ERROR)?;
        Ok(())
    }

    fn acknowledge(&self, key: &str, read: &AttentionRead) -> Result<(), String> {
        if read.unread_reply.is_none() && read.unread_error.is_none() {
            return Ok(());
        }
        let mut db = self.attention_db()?;
        let transaction = db.as_mut().unwrap().transaction().map_err(|_| DB_ERROR)?;
        transaction
            .execute(
                "UPDATE attention SET
                    unread_reply = CASE WHEN unread_reply = ?2 THEN NULL ELSE unread_reply END,
                    error_run_id = CASE WHEN error_run_id = ?3 THEN NULL ELSE error_run_id END,
                    error_message = CASE WHEN error_run_id = ?3 THEN NULL ELSE error_message END
                 WHERE key = ?1 AND (unread_reply = ?2 OR error_run_id = ?3)",
                params![key, read.unread_reply, read.unread_error],
            )
            .map_err(|_| DB_ERROR)?;
        transaction
            .execute(
                "DELETE FROM attention WHERE key = ?1 AND unread_reply IS NULL AND error_run_id IS NULL",
                [key],
            )
            .map_err(|_| DB_ERROR)?;
        transaction.commit().map_err(|_| DB_ERROR.into())
    }
}

pub(super) fn init(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS attention (
            key TEXT PRIMARY KEY,
            provider TEXT NOT NULL,
            session_id TEXT,
            run_id TEXT NOT NULL,
            title TEXT NOT NULL,
            unread_reply TEXT,
            error_run_id TEXT,
            error_message TEXT
        );",
    )
}

fn read_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<(String, SessionAttention)> {
    let provider = row.get_ref(1)?.as_str()?;
    let provider = Provider::ALL
        .into_iter()
        .find(|candidate| provider_key(*candidate) == provider)
        .ok_or(rusqlite::Error::InvalidQuery)?;
    let unread_error = match row.get(6)? {
        Some(run_id) => Some(AttentionError {
            run_id,
            message: row.get(7)?,
        }),
        None => None,
    };
    Ok((
        row.get(0)?,
        SessionAttention {
            provider,
            session_id: row.get(2)?,
            run_id: row.get(3)?,
            title: row.get(4)?,
            unread_reply: row.get(5)?,
            unread_error,
            pending_approval: None,
        },
    ))
}
