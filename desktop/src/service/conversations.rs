use super::{Service, permissions::provider_key};
use crate::{
    engine::{
        self, Message, Provider, Role, Session, Transcript,
        attachments::{HistoryImage, ImageAttachment, LocalAttachment, UserAttachment},
        work::{StepKind, StepStatus, Work},
    },
    settings,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::MutexGuard,
    time::SystemTime,
};

const DB_FILE: &str = "conversations.sqlite3";
const ATTACHMENTS_DIR: &str = "conversation-attachments";
const DB_ERROR: &str = "无法读取或保存本机跨引擎对话记录";
const MAX_HANDOFF_BYTES: usize = 10 * 1024;

pub(crate) fn parse_provider(value: &str) -> Option<Provider> {
    match value {
        "codex" => Some(Provider::Codex),
        "claude" => Some(Provider::Claude),
        "antigravity" => Some(Provider::Antigravity),
        _ => None,
    }
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub(crate) struct ConversationBinding {
    pub provider: Provider,
    pub session_id: String,
    pub last_seen_turn_seq: i64,
    pub last_model: Option<String>,
    pub updated_at: i64,
}

#[derive(Clone, Debug)]
pub(crate) struct ConversationRecord {
    pub id: String,
    pub primary_provider: Provider,
    pub primary_session_id: String,
    pub active_provider: Provider,
    pub title: String,
    pub cwd: PathBuf,
    pub project_id: Option<String>,
    pub worktree: Option<String>,
    pub updated: i64,
    pub bindings: BTreeMap<Provider, ConversationBinding>,
    pub latest_turn_seq: i64,
    pub last_model: Option<String>,
}

impl ConversationRecord {
    fn transcript_revision(&self, turn_seq: i64) -> String {
        format!("conv-{}-{turn_seq}", self.id)
    }

    pub(crate) fn linked_providers(&self) -> Vec<Provider> {
        let mut providers = Vec::with_capacity(self.bindings.len().max(1));
        providers.push(self.primary_provider);
        for provider in self.bindings.keys().copied() {
            if !providers.contains(&provider) {
                providers.push(provider);
            }
        }
        providers
    }

    pub(crate) fn binding_map(&self) -> BTreeMap<Provider, String> {
        self.bindings
            .iter()
            .map(|(&provider, binding)| (provider, binding.session_id.clone()))
            .collect()
    }

    pub(crate) fn is_secondary(&self, provider: Provider, session_id: &str) -> bool {
        (provider != self.primary_provider || session_id != self.primary_session_id)
            && self
                .bindings
                .get(&provider)
                .is_some_and(|binding| binding.session_id == session_id)
    }

    pub(crate) fn apply_to_session(&self, session: &mut Session) {
        session.conversation_id = Some(self.id.clone());
        session.active_provider = Some(self.active_provider);
        session.linked_providers = self.linked_providers();
        session.bindings = self.binding_map();
        if session.worktree.is_none() {
            session.worktree.clone_from(&self.worktree);
        }
        if session.project_id.is_none() {
            session.project_id.clone_from(&self.project_id);
        }
        if !self.title.trim().is_empty() && (!session.named || session.title.trim().is_empty()) {
            session.title.clone_from(&self.title);
            session.named = true;
        }
        if self.updated > session.updated {
            session.updated = self.updated;
        }
        if self.last_model.is_some() {
            session.model.clone_from(&self.last_model);
        }
    }

    pub(crate) fn into_session(&self) -> Session {
        let mut session = Session {
            provider: self.primary_provider,
            id: self.primary_session_id.clone(),
            title: if self.title.trim().is_empty() {
                format!("{} 会话", self.primary_provider.label())
            } else {
                self.title.clone()
            },
            named: !self.title.trim().is_empty(),
            cwd: self.cwd.clone(),
            project_id: self.project_id.clone(),
            model: self.last_model.clone(),
            updated: self.updated,
            preview: None,
            rollout: None,
            conversation_id: None,
            active_provider: None,
            linked_providers: Vec::new(),
            bindings: BTreeMap::new(),
            worktree: self.worktree.clone(),
        };
        self.apply_to_session(&mut session);
        session
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct StoredAttachment {
    name: String,
    file: String,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub(crate) struct StoredTurn {
    pub turn_seq: i64,
    pub provider: Provider,
    pub native_session_id: String,
    pub model: Option<String>,
    pub client_message_id: Option<String>,
    pub user_text: String,
    pub user_local_files: Vec<LocalAttachment>,
    user_attachments: Vec<StoredAttachment>,
    pub assistant_text: String,
    pub assistant_work: Work,
    pub status: String,
    pub error: Option<String>,
}

pub(crate) struct NewTurnRecord<'a> {
    pub provider: Provider,
    pub native_session_id: &'a str,
    pub model: Option<&'a str>,
    pub client_message_id: Option<uuid::Uuid>,
    pub user_text: &'a str,
    pub local_files: &'a [LocalAttachment],
    pub images: &'a [ImageAttachment],
    pub assistant_text: &'a str,
    pub assistant_work: &'a Work,
    pub status: &'a str,
    pub error: Option<&'a str>,
}

impl Service {
    fn conversation_db(&self) -> Result<MutexGuard<'_, Option<Connection>>, String> {
        let mut db = self.0.conversations.lock().unwrap();
        if db.is_none() {
            let dir = settings::state_dir()?;
            fs::create_dir_all(&dir).map_err(|_| DB_ERROR)?;
            let connection = Connection::open(dir.join(DB_FILE)).map_err(|_| DB_ERROR)?;
            connection
                .execute_batch(
                    "PRAGMA foreign_keys = ON;
                     PRAGMA journal_mode = WAL;
                     PRAGMA busy_timeout = 5000;
                     CREATE TABLE IF NOT EXISTS conversations (
                         id TEXT PRIMARY KEY,
                         primary_provider TEXT NOT NULL,
                         primary_session_id TEXT NOT NULL,
                         active_provider TEXT NOT NULL,
                         title TEXT NOT NULL DEFAULT '',
                         cwd TEXT NOT NULL,
                         project_id TEXT,
                         worktree TEXT,
                         updated INTEGER NOT NULL,
                         UNIQUE (primary_provider, primary_session_id)
                     );
                     CREATE TABLE IF NOT EXISTS conversation_bindings (
                         conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
                         provider TEXT NOT NULL,
                         session_id TEXT NOT NULL,
                         last_seen_turn_seq INTEGER NOT NULL DEFAULT 0,
                         last_model TEXT,
                         created_at INTEGER NOT NULL,
                         updated_at INTEGER NOT NULL,
                         PRIMARY KEY (conversation_id, provider),
                         UNIQUE (provider, session_id)
                     );
                     CREATE TABLE IF NOT EXISTS conversation_turns (
                         id INTEGER PRIMARY KEY AUTOINCREMENT,
                         conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
                         turn_seq INTEGER NOT NULL,
                         provider TEXT NOT NULL,
                         native_session_id TEXT NOT NULL,
                         model TEXT,
                         client_message_id TEXT,
                         user_text TEXT NOT NULL,
                         user_local_files_json TEXT NOT NULL DEFAULT '[]',
                         user_attachments_json TEXT NOT NULL DEFAULT '[]',
                         assistant_text TEXT NOT NULL DEFAULT '',
                         assistant_work_json TEXT NOT NULL DEFAULT '{}',
                         status TEXT NOT NULL DEFAULT 'completed',
                         error TEXT,
                         created_at INTEGER NOT NULL,
                         updated_at INTEGER NOT NULL,
                         UNIQUE (conversation_id, turn_seq)
                     );
                     CREATE INDEX IF NOT EXISTS idx_conversation_turns_client_msg
                         ON conversation_turns (conversation_id, client_message_id);",
                )
                .map_err(|_| DB_ERROR)?;
            *db = Some(connection);
        }
        Ok(db)
    }

    fn conversation_db_if_exists(&self) -> Result<Option<MutexGuard<'_, Option<Connection>>>, String> {
        let db = self.0.conversations.lock().unwrap();
        if db.is_some() {
            return Ok(Some(db));
        }
        let Ok(dir) = settings::state_dir() else {
            return Ok(None);
        };
        if !dir.join(DB_FILE).is_file() {
            return Ok(None);
        }
        drop(db);
        Ok(Some(self.conversation_db()?))
    }

    pub(crate) fn conversation_by_native(
        &self,
        provider: Provider,
        session_id: &str,
    ) -> Result<Option<ConversationRecord>, String> {
        let Some(db) = self.conversation_db_if_exists()? else {
            return Ok(None);
        };
        let conn = db.as_ref().unwrap();
        let conv_id: Option<String> = conn
            .query_row(
                "SELECT conversation_id FROM conversation_bindings WHERE provider = ?1 AND session_id = ?2
                 UNION
                 SELECT id FROM conversations WHERE primary_provider = ?1 AND primary_session_id = ?2
                 LIMIT 1",
                params![provider_key(provider), session_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| DB_ERROR)?;
        match conv_id {
            Some(id) => load_conversation(conn, &id),
            None => Ok(None),
        }
    }

    pub(crate) fn conversation_by_any_session_id(
        &self,
        session_id: &str,
    ) -> Result<Option<ConversationRecord>, String> {
        let Some(db) = self.conversation_db_if_exists()? else {
            return Ok(None);
        };
        let conn = db.as_ref().unwrap();
        let conv_id: Option<String> = conn
            .query_row(
                "SELECT conversation_id FROM conversation_bindings WHERE session_id = ?1
                 UNION
                 SELECT id FROM conversations WHERE primary_session_id = ?1
                 LIMIT 1",
                [session_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| DB_ERROR)?;
        match conv_id {
            Some(id) => load_conversation(conn, &id),
            None => Ok(None),
        }
    }

    pub(crate) fn all_conversations(&self) -> Result<Vec<ConversationRecord>, String> {
        let Some(db) = self.conversation_db_if_exists()? else {
            return Ok(Vec::new());
        };
        let conn = db.as_ref().unwrap();
        let mut stmt = conn
            .prepare("SELECT id FROM conversations ORDER BY updated DESC")
            .map_err(|_| DB_ERROR)?;
        let ids: Vec<String> = stmt
            .query_map([], |row| row.get(0))
            .map_err(|_| DB_ERROR)?
            .filter_map(Result::ok)
            .collect();
        let mut records = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(record) = load_conversation(conn, &id)? {
                records.push(record);
            }
        }
        Ok(records)
    }

    pub(crate) fn ensure_conversation(
        &self,
        primary: &Session,
        baseline: Option<&Transcript>,
        worktree: Option<&str>,
    ) -> Result<ConversationRecord, String> {
        if let Some(existing) = self.conversation_by_native(primary.provider, &primary.id)? {
            return Ok(existing);
        }
        let now = engine::unix_time(SystemTime::now());
        let conv_id = uuid::Uuid::new_v4().to_string();
        let worktree = worktree.or(primary.worktree.as_deref());
        let imported_turns = baseline
            .map(|transcript| extract_baseline_turns(&conv_id, primary, transcript))
            .unwrap_or_default();
        let latest_seq = imported_turns.len() as i64;
        let last_model = imported_turns
            .iter()
            .rev()
            .find_map(|turn| turn.model.clone())
            .or_else(|| baseline.and_then(|t| t.model.clone()))
            .or_else(|| primary.model.clone());
        let mut db = self.conversation_db()?;
        let conn = db.as_mut().unwrap();
        let tx = conn.transaction().map_err(|_| DB_ERROR)?;
        tx.execute(
            "INSERT INTO conversations
                (id, primary_provider, primary_session_id, active_provider, title, cwd, project_id, worktree, updated)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                &conv_id,
                provider_key(primary.provider),
                &primary.id,
                provider_key(primary.provider),
                &primary.title,
                primary.cwd.to_string_lossy().as_ref(),
                primary.project_id.as_deref(),
                worktree,
                primary.updated.max(now),
            ],
        )
        .map_err(|_| DB_ERROR)?;
        tx.execute(
            "INSERT INTO conversation_bindings
                (conversation_id, provider, session_id, last_seen_turn_seq, last_model, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                &conv_id,
                provider_key(primary.provider),
                &primary.id,
                latest_seq,
                last_model.as_deref(),
                now,
                now,
            ],
        )
        .map_err(|_| DB_ERROR)?;
        for (idx, turn) in imported_turns.iter().enumerate() {
            let seq = (idx + 1) as i64;
            let local_files_json =
                serde_json::to_string(&turn.user_local_files).unwrap_or_else(|_| "[]".into());
            let attachments_json =
                serde_json::to_string(&turn.user_attachments).unwrap_or_else(|_| "[]".into());
            let work_json =
                serde_json::to_string(&turn.assistant_work).unwrap_or_else(|_| "{}".into());
            tx.execute(
                "INSERT INTO conversation_turns
                    (conversation_id, turn_seq, provider, native_session_id, model, client_message_id,
                     user_text, user_local_files_json, user_attachments_json,
                     assistant_text, assistant_work_json, status, error, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6, ?7, ?8, ?9, ?10, 'completed', NULL, ?11, ?12)",
                params![
                    &conv_id,
                    seq,
                    provider_key(turn.provider),
                    &turn.native_session_id,
                    turn.model.as_deref(),
                    &turn.user_text,
                    local_files_json,
                    attachments_json,
                    &turn.assistant_text,
                    work_json,
                    now,
                    now,
                ],
            )
            .map_err(|_| DB_ERROR)?;
        }
        tx.commit().map_err(|_| DB_ERROR)?;
        load_conversation(conn, &conv_id)?
            .ok_or_else(|| DB_ERROR.to_owned())
    }

    pub(crate) fn upsert_conversation_binding(
        &self,
        conversation_id: &str,
        provider: Provider,
        session_id: &str,
        last_seen_turn_seq: Option<i64>,
        last_model: Option<&str>,
    ) -> Result<(), String> {
        let now = engine::unix_time(SystemTime::now());
        let db = self.conversation_db()?;
        let conn = db.as_ref().unwrap();
        let existing_seq: i64 = conn
            .query_row(
                "SELECT last_seen_turn_seq FROM conversation_bindings WHERE conversation_id = ?1 AND provider = ?2",
                params![conversation_id, provider_key(provider)],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| DB_ERROR)?
            .unwrap_or(0);
        let seen = last_seen_turn_seq.unwrap_or(existing_seq);
        conn.execute(
            "INSERT INTO conversation_bindings
                (conversation_id, provider, session_id, last_seen_turn_seq, last_model, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT (conversation_id, provider) DO UPDATE SET
                session_id = excluded.session_id,
                last_seen_turn_seq = MAX(conversation_bindings.last_seen_turn_seq, excluded.last_seen_turn_seq),
                last_model = COALESCE(excluded.last_model, conversation_bindings.last_model),
                updated_at = excluded.updated_at",
            params![
                conversation_id,
                provider_key(provider),
                session_id,
                seen,
                last_model,
                now,
                now,
            ],
        )
        .map_err(|_| DB_ERROR)?;
        Ok(())
    }

    pub(crate) fn record_conversation_turn(
        &self,
        conversation_id: &str,
        record: NewTurnRecord<'_>,
    ) -> Result<i64, String> {
        let now = engine::unix_time(SystemTime::now());
        let mut db = self.conversation_db()?;
        let conn = db.as_mut().unwrap();
        let tx = conn.transaction().map_err(|_| DB_ERROR)?;
        let next_seq: i64 = tx
            .query_row(
                "SELECT COALESCE(MAX(turn_seq), 0) + 1 FROM conversation_turns WHERE conversation_id = ?1",
                [conversation_id],
                |row| row.get(0),
            )
            .map_err(|_| DB_ERROR)?;
        let stored_attachments = save_image_attachments(conversation_id, next_seq, record.images);
        let local_files_json =
            serde_json::to_string(record.local_files).unwrap_or_else(|_| "[]".into());
        let attachments_json =
            serde_json::to_string(&stored_attachments).unwrap_or_else(|_| "[]".into());
        let work_json =
            serde_json::to_string(record.assistant_work).unwrap_or_else(|_| "{}".into());
        let client_id_str = record.client_message_id.map(|id| id.to_string());
        tx.execute(
            "INSERT INTO conversation_turns
                (conversation_id, turn_seq, provider, native_session_id, model, client_message_id,
                 user_text, user_local_files_json, user_attachments_json,
                 assistant_text, assistant_work_json, status, error, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            params![
                conversation_id,
                next_seq,
                provider_key(record.provider),
                record.native_session_id,
                record.model,
                client_id_str.as_deref(),
                record.user_text,
                local_files_json,
                attachments_json,
                record.assistant_text,
                work_json,
                record.status,
                record.error,
                now,
                now,
            ],
        )
        .map_err(|_| DB_ERROR)?;
        tx.execute(
            "UPDATE conversations SET active_provider = ?2, updated = ?3 WHERE id = ?1",
            params![conversation_id, provider_key(record.provider), now],
        )
        .map_err(|_| DB_ERROR)?;
        tx.execute(
            "INSERT INTO conversation_bindings
                (conversation_id, provider, session_id, last_seen_turn_seq, last_model, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT (conversation_id, provider) DO UPDATE SET
                session_id = excluded.session_id,
                last_seen_turn_seq = MAX(conversation_bindings.last_seen_turn_seq, excluded.last_seen_turn_seq),
                last_model = COALESCE(excluded.last_model, conversation_bindings.last_model),
                updated_at = excluded.updated_at",
            params![
                conversation_id,
                provider_key(record.provider),
                record.native_session_id,
                next_seq,
                record.model,
                now,
                now,
            ],
        )
        .map_err(|_| DB_ERROR)?;
        tx.commit().map_err(|_| DB_ERROR)?;
        Ok(next_seq)
    }

    pub(crate) fn update_conversation_title(
        &self,
        provider: Provider,
        session_id: &str,
        title: &str,
    ) -> Result<(), String> {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        let Some(db) = self.conversation_db_if_exists()? else {
            return Ok(());
        };
        let conn = db.as_ref().unwrap();
        let conv_id: Option<String> = conn
            .query_row(
                "SELECT conversation_id FROM conversation_bindings WHERE provider = ?1 AND session_id = ?2
                 UNION
                 SELECT id FROM conversations WHERE primary_provider = ?1 AND primary_session_id = ?2
                 LIMIT 1",
                params![provider_key(provider), session_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| DB_ERROR)?;
        if let Some(conv_id) = conv_id {
            conn.execute(
                "UPDATE conversations SET title = ?2 WHERE id = ?1",
                params![conv_id, trimmed],
            )
            .map_err(|_| DB_ERROR)?;
        }
        Ok(())
    }

    pub(crate) fn update_conversation_cwd(
        &self,
        conversation_id: &str,
        cwd: &Path,
        worktree: Option<&str>,
    ) -> Result<(), String> {
        let db = self.conversation_db()?;
        let conn = db.as_ref().unwrap();
        conn.execute(
            "UPDATE conversations SET cwd = ?2, worktree = COALESCE(?3, worktree) WHERE id = ?1",
            params![conversation_id, cwd.to_string_lossy().as_ref(), worktree],
        )
        .map_err(|_| DB_ERROR)?;
        Ok(())
    }

    pub(crate) fn has_completed_client_message(
        &self,
        conversation_id: &str,
        client_message_id: uuid::Uuid,
    ) -> Result<bool, String> {
        let db = self.conversation_db()?;
        let conn = db.as_ref().unwrap();
        let exists: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM conversation_turns
                 WHERE conversation_id = ?1 AND client_message_id = ?2 AND status = 'completed'
                 LIMIT 1",
                params![conversation_id, client_message_id.to_string()],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| DB_ERROR)?;
        Ok(exists.is_some())
    }

    pub(crate) fn unified_transcript(
        &self,
        record: &ConversationRecord,
        refresh: bool,
    ) -> Result<Transcript, String> {
        let key = (record.primary_provider, record.primary_session_id.clone());
        if !refresh {
            let revision = record.transcript_revision(record.latest_turn_seq);
            let cache = self.0.transcripts.lock().unwrap();
            if let Some((_, cached)) = cache.get(&key)
                && cached.revision.as_deref() == Some(revision.as_str())
            {
                return Ok(cached.clone());
            }
        }
        let db = self.conversation_db()?;
        let conn = db.as_ref().unwrap();
        let turns = load_turns(conn, &record.id)?;
        let turn_seq = turns.last().map_or(0, |turn| turn.turn_seq);
        let attachment_base = settings::state_dir()
            .ok()
            .map(|dir| dir.join(ATTACHMENTS_DIR).join(&record.id));
        let mut messages = Vec::with_capacity(turns.len() * 2);
        let mut last_model = record.last_model.clone();
        for turn in &turns {
            if turn.model.is_some() {
                last_model.clone_from(&turn.model);
            }
            if !turn.user_text.is_empty()
                || !turn.user_local_files.is_empty()
                || !turn.user_attachments.is_empty()
            {
                let attachments = turn
                    .user_attachments
                    .iter()
                    .map(|item| {
                        let image = attachment_base
                            .as_ref()
                            .map(|base| base.join(&item.file))
                            .filter(|path| path.is_file())
                            .map(HistoryImage::Local);
                        UserAttachment {
                            name: item.name.clone(),
                            image,
                        }
                    })
                    .collect();
                messages.push(Message {
                    role: Role::User,
                    text: turn.user_text.clone(),
                    attachments,
                    local_files: turn.user_local_files.clone(),
                    turn_id: Some(format!("turn-{}", turn.turn_seq)),
                    provider: Some(turn.provider),
                    model: turn.model.clone(),
                    work: Work::default(),
                });
            }
            if !turn.assistant_text.is_empty() || !turn.assistant_work.is_empty() {
                let mut work = turn.assistant_work.clone();
                work.finish(false);
                messages.push(Message {
                    role: Role::Assistant,
                    text: turn.assistant_text.clone(),
                    attachments: Vec::new(),
                    local_files: Vec::new(),
                    turn_id: Some(format!("turn-{}", turn.turn_seq)),
                    provider: Some(turn.provider),
                    model: turn.model.clone(),
                    work,
                });
            }
        }
        let transcript = Transcript {
            messages,
            agents: None,
            model: last_model,
            warning: None,
            revision: Some(record.transcript_revision(turn_seq)),
        };
        self.cache_transcript(key, &transcript);
        Ok(transcript)
    }

    pub(crate) fn build_handoff_prompt(
        &self,
        record: &ConversationRecord,
        target_provider: Provider,
        is_first_switch: bool,
        since_turn_seq: i64,
    ) -> Result<Option<String>, String> {
        let db = self.conversation_db()?;
        let conn = db.as_ref().unwrap();
        let all_turns = load_turns(conn, &record.id)?;
        if all_turns.is_empty() {
            return Ok(None);
        }
        if is_first_switch {
            Ok(Some(format_first_handoff(record, &all_turns)))
        } else {
            let delta: Vec<StoredTurn> = all_turns
                .into_iter()
                .filter(|turn| turn.turn_seq > since_turn_seq && turn.provider != target_provider)
                .collect();
            if delta.is_empty() {
                return Ok(None);
            }
            Ok(Some(format_delta_handoff(record, &delta)))
        }
    }
}

fn load_conversation(
    conn: &Connection,
    conversation_id: &str,
) -> Result<Option<ConversationRecord>, String> {
    let row = conn
        .query_row(
            "SELECT id, primary_provider, primary_session_id, active_provider, title, cwd, project_id, worktree, updated
             FROM conversations WHERE id = ?1",
            [conversation_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, Option<String>>(6)?,
                    row.get::<_, Option<String>>(7)?,
                    row.get::<_, i64>(8)?,
                ))
            },
        )
        .optional()
        .map_err(|_| DB_ERROR)?;
    let Some((
        id,
        primary_provider,
        primary_session_id,
        active_provider,
        title,
        cwd,
        project_id,
        worktree,
        updated,
    )) = row
    else {
        return Ok(None);
    };
    let Some(primary_provider) = parse_provider(&primary_provider) else {
        return Ok(None);
    };
    let active_provider = parse_provider(&active_provider).unwrap_or(primary_provider);
    let mut stmt = conn
        .prepare(
            "SELECT provider, session_id, last_seen_turn_seq, last_model, updated_at
             FROM conversation_bindings WHERE conversation_id = ?1",
        )
        .map_err(|_| DB_ERROR)?;
    let mut bindings = BTreeMap::new();
    let rows = stmt
        .query_map([&id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, i64>(4)?,
            ))
        })
        .map_err(|_| DB_ERROR)?;
    for item in rows.filter_map(Result::ok) {
        if let Some(provider) = parse_provider(&item.0) {
            bindings.insert(
                provider,
                ConversationBinding {
                    provider,
                    session_id: item.1,
                    last_seen_turn_seq: item.2,
                    last_model: item.3,
                    updated_at: item.4,
                },
            );
        }
    }
    let latest_turn_seq: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(turn_seq), 0) FROM conversation_turns WHERE conversation_id = ?1",
            [&id],
            |row| row.get(0),
        )
        .unwrap_or(0);
    let last_model: Option<String> = conn
        .query_row(
            "SELECT model FROM conversation_turns
             WHERE conversation_id = ?1 AND model IS NOT NULL AND model != ''
             ORDER BY turn_seq DESC LIMIT 1",
            [&id],
            |row| row.get(0),
        )
        .optional()
        .unwrap_or(None)
        .or_else(|| {
            bindings
                .get(&active_provider)
                .and_then(|binding| binding.last_model.clone())
        });
    Ok(Some(ConversationRecord {
        id,
        primary_provider,
        primary_session_id,
        active_provider,
        title,
        cwd: PathBuf::from(cwd),
        project_id,
        worktree,
        updated,
        bindings,
        latest_turn_seq,
        last_model,
    }))
}

fn load_turns(conn: &Connection, conversation_id: &str) -> Result<Vec<StoredTurn>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT turn_seq, provider, native_session_id, model, client_message_id,
                    user_text, user_local_files_json, user_attachments_json,
                    assistant_text, assistant_work_json, status, error
             FROM conversation_turns
             WHERE conversation_id = ?1
             ORDER BY turn_seq ASC",
        )
        .map_err(|_| DB_ERROR)?;
    let rows = stmt
        .query_map([conversation_id], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, String>(7)?,
                row.get::<_, String>(8)?,
                row.get::<_, String>(9)?,
                row.get::<_, String>(10)?,
                row.get::<_, Option<String>>(11)?,
            ))
        })
        .map_err(|_| DB_ERROR)?;
    let mut turns = Vec::new();
    for row in rows.filter_map(Result::ok) {
        let Some(provider) = parse_provider(&row.1) else {
            continue;
        };
        turns.push(StoredTurn {
            turn_seq: row.0,
            provider,
            native_session_id: row.2,
            model: row.3,
            client_message_id: row.4,
            user_text: row.5,
            user_local_files: serde_json::from_str(&row.6).unwrap_or_default(),
            user_attachments: serde_json::from_str(&row.7).unwrap_or_default(),
            assistant_text: row.8,
            assistant_work: serde_json::from_str(&row.9).unwrap_or_default(),
            status: row.10,
            error: row.11,
        });
    }
    Ok(turns)
}

fn extract_baseline_turns(
    conversation_id: &str,
    primary: &Session,
    transcript: &Transcript,
) -> Vec<StoredTurn> {
    let mut turns = Vec::new();
    let fallback_model = transcript.model.clone().or_else(|| primary.model.clone());
    let mut index = 0;
    while index < transcript.messages.len() {
        let seq = (turns.len() + 1) as i64;
        let current = &transcript.messages[index];
        if current.role == Role::User {
            let saved_attachments =
                save_user_attachments(conversation_id, seq, &current.attachments);
            let mut assistant_text = String::new();
            let mut assistant_work = Work::default();
            let mut model = current.model.clone();
            if let Some(next) = transcript.messages.get(index + 1)
                && next.role == Role::Assistant
            {
                assistant_text.clone_from(&next.text);
                assistant_work = next.work.clone();
                if next.model.is_some() {
                    model.clone_from(&next.model);
                }
                index += 2;
            } else {
                index += 1;
            }
            turns.push(StoredTurn {
                turn_seq: seq,
                provider: current.provider.unwrap_or(primary.provider),
                native_session_id: primary.id.clone(),
                model: model.or_else(|| fallback_model.clone()),
                client_message_id: None,
                user_text: engine::strip_handoff_preamble(&current.text).to_owned(),
                user_local_files: current.local_files.clone(),
                user_attachments: saved_attachments,
                assistant_text,
                assistant_work,
                status: "completed".into(),
                error: None,
            });
        } else {
            turns.push(StoredTurn {
                turn_seq: seq,
                provider: current.provider.unwrap_or(primary.provider),
                native_session_id: primary.id.clone(),
                model: current.model.clone().or_else(|| fallback_model.clone()),
                client_message_id: None,
                user_text: String::new(),
                user_local_files: Vec::new(),
                user_attachments: Vec::new(),
                assistant_text: current.text.clone(),
                assistant_work: current.work.clone(),
                status: "completed".into(),
                error: None,
            });
            index += 1;
        }
    }
    turns
}

fn save_image_attachments(
    conversation_id: &str,
    turn_seq: i64,
    images: &[ImageAttachment],
) -> Vec<StoredAttachment> {
    if images.is_empty() {
        return Vec::new();
    }
    let Ok(dir) = settings::state_dir().map(|dir| dir.join(ATTACHMENTS_DIR).join(conversation_id))
    else {
        return Vec::new();
    };
    if fs::create_dir_all(&dir).is_err() {
        return Vec::new();
    }
    let mut saved = Vec::with_capacity(images.len());
    for (idx, image) in images.iter().enumerate() {
        let file = format!("{turn_seq}-{idx}.png");
        let path = dir.join(&file);
        if fs::write(&path, image.png_bytes()).is_ok() {
            saved.push(StoredAttachment {
                name: image.name().to_owned(),
                file,
            });
        }
    }
    saved
}

fn save_user_attachments(
    conversation_id: &str,
    turn_seq: i64,
    attachments: &[UserAttachment],
) -> Vec<StoredAttachment> {
    if attachments.is_empty() {
        return Vec::new();
    }
    let Ok(dir) = settings::state_dir().map(|dir| dir.join(ATTACHMENTS_DIR).join(conversation_id))
    else {
        return Vec::new();
    };
    if fs::create_dir_all(&dir).is_err() {
        return Vec::new();
    }
    let mut saved = Vec::new();
    for (idx, attachment) in attachments.iter().enumerate() {
        let bytes = match &attachment.image {
            Some(HistoryImage::Local(path)) => fs::read(path).ok(),
            Some(HistoryImage::Inline(inline)) => inline
                .decode()
                .ok()
                .map(|image| image.png_bytes().to_vec()),
            _ => None,
        };
        if let Some(bytes) = bytes {
            let file = format!("{turn_seq}-{idx}.png");
            if fs::write(dir.join(&file), bytes).is_ok() {
                saved.push(StoredAttachment {
                    name: attachment.name.clone(),
                    file,
                });
            }
        }
    }
    saved
}

fn format_first_handoff(record: &ConversationRecord, turns: &[StoredTurn]) -> String {
    let mut out = String::new();
    out.push_str("[Naro 跨引擎会话交接]\n");
    out.push_str("以下为当前 Naro 对话切入本引擎前的真实进展摘要，请在同一工作目录基于这些事实继续执行用户接下来的消息。\n\n");

    let goal = build_task_goal(record, turns);
    let constraints = build_user_constraints(turns);
    let changes = build_key_changes(turns);
    let verification = build_verification_results(turns);
    let unfinished = build_unfinished_items(turns);

    out.push_str(&format!("- 任务目标：{goal}\n"));
    out.push_str(&format!("- 用户约束：{constraints}\n"));
    out.push_str(&format!("- 关键改动：{changes}\n"));
    out.push_str(&format!("- 实际验证结果：{verification}\n"));
    out.push_str(&format!("- 未完成事项：{unfinished}\n"));

    let excerpt = build_turn_excerpt(turns, 4);
    if !excerpt.is_empty() {
        out.push_str("\n最近对话摘录：\n");
        out.push_str(&excerpt);
    }

    truncate_handoff(out)
}

fn format_delta_handoff(record: &ConversationRecord, delta: &[StoredTurn]) -> String {
    let mut out = String::new();
    out.push_str("[Naro 跨引擎进展同步]\n");
    out.push_str("你上次参与本对话后，其他引擎在同一工作目录继续推进了以下进展，请结合原有会话上下文继续处理用户接下来的消息。\n\n");

    let mut engines = Vec::new();
    for turn in delta {
        let label = turn.provider.label();
        if !engines.contains(&label) {
            engines.push(label);
        }
    }
    let constraints = build_user_constraints(delta);
    let changes = build_key_changes(delta);
    let verification = build_verification_results(delta);
    let unfinished = build_unfinished_items(delta);

    out.push_str(&format!("- 对话标题：{}\n", engine::short(&record.title, 120)));
    out.push_str(&format!("- 期间参与引擎：{}\n", engines.join("、")));
    out.push_str(&format!("- 新增用户要求：{constraints}\n"));
    out.push_str(&format!("- 关键改动：{changes}\n"));
    out.push_str(&format!("- 实际验证结果：{verification}\n"));
    out.push_str(&format!("- 当前未完成事项：{unfinished}\n"));

    let excerpt = build_turn_excerpt(delta, 4);
    if !excerpt.is_empty() {
        out.push_str("\n期间对话摘录：\n");
        out.push_str(&excerpt);
    }

    truncate_handoff(out)
}

fn build_task_goal(record: &ConversationRecord, turns: &[StoredTurn]) -> String {
    let first_user = turns
        .iter()
        .find(|turn| !turn.user_text.trim().is_empty())
        .map(|turn| engine::short(turn.user_text.trim(), 240));
    match (record.title.trim(), first_user) {
        (title, Some(first)) if !title.is_empty() && !first.starts_with(title) => {
            format!("{}（初始需求：{}）", engine::short(title, 100), first)
        }
        (_, Some(first)) => first,
        (title, None) if !title.is_empty() => engine::short(title, 160),
        _ => "继续当前对话中的任务".into(),
    }
}

fn build_user_constraints(turns: &[StoredTurn]) -> String {
    let mut items = Vec::new();
    for turn in turns {
        let prompt = turn.user_text.trim();
        if prompt.is_empty() {
            continue;
        }
        let mut entry = engine::short(prompt, 180);
        if !turn.user_local_files.is_empty() {
            let names: Vec<&str> = turn
                .user_local_files
                .iter()
                .take(4)
                .map(LocalAttachment::name)
                .collect();
            entry.push_str(&format!("（附件：{}）", names.join("、")));
        }
        if !items.contains(&entry) {
            items.push(entry);
        }
    }
    if items.is_empty() {
        "无额外记录的用户约束".into()
    } else if items.len() > 4 {
        let mut selected = vec![items[0].clone()];
        selected.extend(items[items.len() - 3..].iter().cloned());
        selected.join("；")
    } else {
        items.join("；")
    }
}

fn build_key_changes(turns: &[StoredTurn]) -> String {
    let mut by_path: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for turn in turns {
        for change in &turn.assistant_work.changes {
            let entry = by_path.entry(change.path.as_str()).or_insert((0, 0));
            entry.0 += change.added;
            entry.1 += change.removed;
        }
    }
    if by_path.is_empty() {
        return "尚未记录明确的文件 diff 改动".into();
    }
    let total = by_path.len();
    let list: Vec<String> = by_path
        .into_iter()
        .take(12)
        .map(|(path, (added, removed))| format!("{path} (+{added}/-{removed})"))
        .collect();
    if total > 12 {
        format!("{} 等共 {} 个文件", list.join("，"), total)
    } else {
        list.join("，")
    }
}

fn build_verification_results(turns: &[StoredTurn]) -> String {
    let mut results = Vec::new();
    let mut seen = BTreeSet::new();
    for turn in turns {
        for step in &turn.assistant_work.steps {
            if !matches!(step.kind, StepKind::Command | StepKind::Tool) {
                continue;
            }
            let text = engine::short(step.text.trim(), 120);
            if text.is_empty() || !seen.insert(text.clone()) {
                continue;
            }
            let status = match step.status {
                StepStatus::Complete => "成功",
                StepStatus::Failed => "失败",
                StepStatus::Interrupted => "中断",
                StepStatus::Running => "未结束",
            };
            let exit = step
                .exit_code
                .map(|code| format!("，exit={code}"))
                .unwrap_or_default();
            results.push(format!("{text} [{status}{exit}]"));
        }
    }
    if results.is_empty() {
        return "暂无已记录的命令或工具验证结果".into();
    }
    if results.len() > 6 {
        results[results.len() - 6..].join("；")
    } else {
        results.join("；")
    }
}

fn build_unfinished_items(turns: &[StoredTurn]) -> String {
    let mut items = Vec::new();
    if let Some(plan) = turns
        .iter()
        .rev()
        .find(|turn| !turn.assistant_work.plan.is_empty())
        .map(|turn| &turn.assistant_work.plan)
    {
        for step in plan {
            let status = step.status.to_ascii_lowercase();
            if !matches!(status.as_str(), "completed" | "done" | "finished") {
                items.push(format!("{}（{}）", engine::short(&step.step, 120), step.status));
            }
        }
    }
    for turn in turns.iter().rev().take(2) {
        if let Some(error) = &turn.error
            && !error.trim().is_empty()
        {
            items.push(format!("此前异常：{}", engine::short(error, 120)));
        }
    }
    if items.is_empty() {
        if let Some(last) = turns
            .iter()
            .rev()
            .find(|turn| !turn.assistant_text.trim().is_empty())
        {
            return format!(
                "暂无显式待办；上一轮（{}）最新回复摘录：{}",
                last.provider.label(),
                engine::short(last.assistant_text.trim(), 180)
            );
        }
        return "以用户最新消息为准".into();
    }
    items.into_iter().take(6).collect::<Vec<_>>().join("；")
}

fn build_turn_excerpt(turns: &[StoredTurn], limit: usize) -> String {
    let start = turns.len().saturating_sub(limit);
    let mut lines = Vec::new();
    for turn in &turns[start..] {
        let model = turn
            .model
            .as_deref()
            .map(|m| format!(" / {m}"))
            .unwrap_or_default();
        if !turn.user_text.trim().is_empty() {
            lines.push(format!(
                "[Turn {} · {}{}] 用户：{}",
                turn.turn_seq,
                turn.provider.label(),
                model,
                engine::short(turn.user_text.trim(), 240)
            ));
        }
        if !turn.assistant_text.trim().is_empty() {
            lines.push(format!(
                "[Turn {} · {}{}] 助手：{}",
                turn.turn_seq,
                turn.provider.label(),
                model,
                engine::short(turn.assistant_text.trim(), 320)
            ));
        }
    }
    lines.join("\n")
}

fn truncate_handoff(text: String) -> String {
    if text.len() <= MAX_HANDOFF_BYTES {
        text
    } else {
        engine::cut(&text, MAX_HANDOFF_BYTES).to_owned()
    }
}

pub(crate) fn apply_handoff_to_prompt(handoff: Option<&str>, prompt: &str) -> String {
    match handoff {
        Some(block) if !block.trim().is_empty() => {
            format!("{}{}{prompt}", block.trim_end(), engine::HANDOFF_USER_MARKER)
        }
        _ => prompt.to_owned(),
    }
}
