use super::{
    Approval, QuestionRequest, RunSummary, Service, Snapshot, Status, TurnSegmentToPersist,
    checkpoints,
};
use crate::{
    engine::{
        self, ConversationReference, Message, Provider, Role, Transcript,
        attachments::{HistoryImage, ImageAttachment, LocalAttachment, UserAttachment},
        work::{StepKind, StepStatus, Work},
    },
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::MutexGuard,
    time::SystemTime,
};

const DB_FILE: &str = "naro.sqlite3";
const ATTACHMENTS_DIR: &str = "conversation-attachments";
const PROJECT_WORKSPACES_DIR: &str = "project-workspaces";
pub(super) const DB_ERROR: &str = "无法读取或保存 Naro 本机数据";
const INTERRUPTED_TURN: &str = "上次运行意外中断，已恢复保存的消息。";
const HANDOFF_SUMMARY_BYTES: usize = 6 * 1024;
const DEFAULT_PERMISSION_SCOPE: &str = "";

pub fn provider_key(provider: Provider) -> &'static str {
    match provider {
        Provider::Codex => "codex",
        Provider::Claude => "claude",
        Provider::Antigravity => "antigravity",
        Provider::Grok => "grok",
        Provider::DeepSeek => "deepseek",
        Provider::Muse => "muse",
    }
}

pub fn parse_provider(value: &str) -> Option<Provider> {
    match value {
        "codex" => Some(Provider::Codex),
        "claude" => Some(Provider::Claude),
        "antigravity" => Some(Provider::Antigravity),
        "grok" => Some(Provider::Grok),
        "deepseek" => Some(Provider::DeepSeek),
        "muse" => Some(Provider::Muse),
        _ => None,
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct NaroProject {
    pub id: String,
    pub name: String,
    pub root_path: PathBuf,
    /// The working directory was provisioned by Naro without a source folder.
    #[serde(default)]
    pub managed_workspace: bool,
    /// Additional folders (e.g. shared server resources) every conversation in
    /// the project can see, alongside `root_path`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_roots: Vec<PathBuf>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub archived: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct NaroConversation {
    pub id: String,
    pub project_id: String,
    pub title: String,
    #[serde(default)]
    pub named: bool,
    pub cwd: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
    pub last_provider: Provider,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub linked_providers: Vec<Provider>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_fast_mode: Option<bool>,
    #[serde(default)]
    pub routing_enabled: bool,
    #[serde(default)]
    pub routing_mode: crate::routing::SessionRoutingMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routing_group_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_provider: Option<Provider>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_fast_mode: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub turn_count: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct WorkspaceSnapshot {
    pub projects: Vec<NaroProject>,
    pub conversations: Vec<NaroConversation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available_engines: Option<Vec<Provider>>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct ProjectPatch {
    pub name: Option<String>,
    /// Complete ordered source folder list. An empty list uses a managed workspace.
    #[serde(default)]
    pub roots: Option<Vec<PathBuf>>,
    pub pinned: Option<bool>,
    pub archived: Option<bool>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct ConversationPatch {
    pub title: Option<String>,
    pub pinned: Option<bool>,
    pub archived: Option<bool>,
    pub cwd: Option<PathBuf>,
    pub worktree: Option<String>,
    pub routing_enabled: Option<bool>,
    pub routing_mode: Option<crate::routing::SessionRoutingMode>,
    pub routing_group_id: Option<String>,
    pub default_provider: Option<Provider>,
    pub default_model: Option<String>,
    pub default_reasoning_effort: Option<String>,
    pub default_fast_mode: Option<bool>,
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
    pub conversation: NaroConversation,
    pub bindings: BTreeMap<Provider, ConversationBinding>,
    pub latest_turn_seq: i64,
}

impl ConversationRecord {
    pub(crate) fn transcript_revision(&self, turn_seq: i64) -> String {
        format!(
            "conv-{}-{turn_seq}-{}",
            self.conversation.id, self.conversation.updated_at
        )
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
    pub conversation_references: Vec<ConversationReference>,
    pub user_local_files: Vec<LocalAttachment>,
    user_attachments: Vec<StoredAttachment>,
    pub assistant_text: String,
    pub assistant_work: Work,
    pub routing: Option<crate::routing::TurnRoutingDecision>,
    pub status: String,
    pub error: Option<String>,
    pub created_at: i64,
}

pub(crate) struct NewTurnRecord<'a> {
    pub provider: Provider,
    pub native_session_id: &'a str,
    pub model: Option<&'a str>,
    pub reasoning_effort: Option<&'a str>,
    pub fast_mode: Option<bool>,
    pub default_provider: Provider,
    pub default_model: Option<&'a str>,
    pub default_reasoning_effort: Option<&'a str>,
    pub default_fast_mode: Option<bool>,
    pub routing: Option<&'a crate::routing::TurnRoutingDecision>,
    pub client_message_id: Option<uuid::Uuid>,
    pub user_text: &'a str,
    pub conversation_references: &'a [ConversationReference],
    pub local_files: &'a [LocalAttachment],
    pub images: &'a [ImageAttachment],
    pub assistant_text: &'a str,
    pub assistant_work: &'a Work,
    pub status: &'a str,
    pub error: Option<&'a str>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct SessionAttention {
    #[serde(default)]
    pub conversation_id: String,
    pub provider: Provider,
    pub run_id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unread_reply: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unread_error: Option<AttentionError>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_approval: Option<AttentionApproval>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_question: Option<AttentionQuestion>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct AttentionQuestion {
    pub run_id: String,
    pub question_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct AttentionRead {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unread_reply: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unread_error: Option<String>,
}

impl SessionAttention {
    pub(super) fn for_pending(
        run: &RunSummary,
        approval: Option<&Approval>,
        question: Option<&QuestionRequest>,
    ) -> Self {
        let pending_approval = approval.map(|approval| {
            let title = approval.title.trim();
            AttentionApproval {
                run_id: run.id.clone(),
                approval_id: approval.id.clone(),
                title: (!title.is_empty()).then(|| title.to_owned()),
            }
        });
        let pending_question = question.map(|question| {
            let prompt = question.questions.first().and_then(|item| {
                let text = item.text.trim();
                if !text.is_empty() {
                    Some(text.to_owned())
                } else {
                    let header = item.header.trim();
                    (!header.is_empty()).then(|| header.to_owned())
                }
            });
            AttentionQuestion {
                run_id: run.id.clone(),
                question_id: question.id.clone(),
                prompt,
            }
        });
        Self {
            conversation_id: run.conversation_id.clone(),
            provider: run.provider,
            run_id: run.id.clone(),
            title: run.title.clone(),
            unread_reply: None,
            unread_error: None,
            pending_approval,
            pending_question,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct PermissionTarget {
    #[serde(default)]
    pub conversation_id: Option<String>,
    #[serde(default)]
    pub run_id: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ConversationSearchHit {
    pub conversation: NaroConversation,
    pub project_name: String,
    pub snippet: String,
    pub matched_turns: usize,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ConversationSearchResponse {
    pub hits: Vec<ConversationSearchHit>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ConversationSearchScope {
    Active,
    All,
    Archived,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ConversationOccurrence {
    pub turn_seq: i64,
    pub role: Role,
    pub snippet: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ConversationOccurrencesResponse {
    pub occurrences: Vec<ConversationOccurrence>,
}

/// Normalize a directory path to its canonical project root.
/// For Git worktrees, resolves to the main repository root so all worktrees stay
/// grouped under the same Naro Project.
pub fn resolve_project_root(path: &Path) -> PathBuf {
    let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut current = canonical.as_path();
    loop {
        let dot_git = current.join(".git");
        if dot_git.is_dir() {
            return current.to_path_buf();
        }
        if dot_git.is_file()
            && let Some(main_root) = resolve_worktree_main_root(current, &dot_git)
        {
            return main_root;
        }
        let Some(parent) = current.parent() else {
            break;
        };
        current = parent;
    }
    canonical
}

fn resolve_worktree_main_root(worktree_dir: &Path, dot_git_file: &Path) -> Option<PathBuf> {
    let content = fs::read_to_string(dot_git_file).ok()?;
    let gitdir_raw = content
        .lines()
        .find_map(|line| line.trim().strip_prefix("gitdir:"))?
        .trim();
    let gitdir = {
        let candidate = PathBuf::from(gitdir_raw);
        if candidate.is_absolute() {
            candidate
        } else {
            worktree_dir.join(candidate)
        }
    };
    let gitdir = fs::canonicalize(&gitdir).unwrap_or(gitdir);
    let commondir_file = gitdir.join("commondir");
    if let Ok(common_raw) = fs::read_to_string(commondir_file) {
        let common_rel = common_raw.trim();
        if !common_rel.is_empty() {
            let common = {
                let candidate = PathBuf::from(common_rel);
                if candidate.is_absolute() {
                    candidate
                } else {
                    gitdir.join(candidate)
                }
            };
            let common = fs::canonicalize(&common).unwrap_or(common);
            if let Some(parent) = common.parent() {
                return Some(parent.to_path_buf());
            }
        }
    }
    // Fallback: `<main>/.git/worktrees/<name>` -> `<main>`
    let worktrees = gitdir.parent()?;
    if worktrees.file_name().and_then(|n| n.to_str()) == Some("worktrees") {
        let common_git = worktrees.parent()?;
        return common_git.parent().map(Path::to_path_buf);
    }
    None
}

/// Validates and de-duplicates a project's additional folders.
pub fn normalize_extra_roots(root: &Path, roots: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    if roots.len() > 15 {
        return Err("一个项目最多绑定 15 个额外文件夹".into());
    }
    let mut out: Vec<PathBuf> = Vec::new();
    for path in roots {
        if !path.is_absolute() || !path.is_dir() {
            return Err(format!("文件夹不存在或不是绝对路径：{}", path.display()));
        }
        let path = fs::canonicalize(path).unwrap_or_else(|_| path.clone());
        if path != root && !out.contains(&path) {
            out.push(path);
        }
    }
    Ok(out)
}

pub fn default_project_name(root_path: &Path) -> String {
    root_path
        .file_name()
        .and_then(|name| name.to_str())
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| root_path.to_string_lossy().into_owned())
}

fn managed_project_workspace(state_dir: &Path, id: &str) -> Result<PathBuf, String> {
    let path = state_dir.join(PROJECT_WORKSPACES_DIR).join(id);
    fs::create_dir_all(&path)
        .and_then(|()| fs::canonicalize(&path))
        .map_err(|_| "无法创建项目的工作目录".into())
}

fn checked_project_root(path: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute() || !path.is_dir() {
        return Err(format!("文件夹不存在或不是绝对路径：{}", path.display()));
    }
    Ok(resolve_project_root(path))
}

pub(super) fn init_schema(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         PRAGMA journal_mode = WAL;
         PRAGMA busy_timeout = 5000;

         CREATE TABLE IF NOT EXISTS projects (
             id TEXT PRIMARY KEY,
             name TEXT NOT NULL,
             root_path TEXT NOT NULL UNIQUE,
             pinned INTEGER NOT NULL DEFAULT 0,
             archived INTEGER NOT NULL DEFAULT 0,
             created_at INTEGER NOT NULL,
             updated_at INTEGER NOT NULL
         );

         CREATE TABLE IF NOT EXISTS conversations (
             id TEXT PRIMARY KEY,
             project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
             title TEXT NOT NULL DEFAULT '',
             named INTEGER NOT NULL DEFAULT 0,
             cwd TEXT NOT NULL,
             worktree TEXT,
             last_provider TEXT NOT NULL DEFAULT 'codex',
             last_model TEXT,
             last_reasoning_effort TEXT,
             last_fast_mode INTEGER,
             routing_enabled INTEGER NOT NULL DEFAULT 0,
             routing_mode TEXT NOT NULL DEFAULT 'inherit',
             routing_group_id TEXT,
             default_provider TEXT,
             default_model TEXT,
             default_reasoning_effort TEXT,
             default_fast_mode INTEGER,
             preview TEXT,
             pinned INTEGER NOT NULL DEFAULT 0,
             archived INTEGER NOT NULL DEFAULT 0,
             created_at INTEGER NOT NULL,
             updated_at INTEGER NOT NULL
         );
         CREATE INDEX IF NOT EXISTS idx_conversations_order
             ON conversations (archived, pinned DESC, updated_at DESC);
         CREATE INDEX IF NOT EXISTS idx_conversations_project
             ON conversations (project_id, archived, pinned DESC, updated_at DESC);

         CREATE TABLE IF NOT EXISTS task_shares (
             conversation_id TEXT PRIMARY KEY REFERENCES conversations(id) ON DELETE CASCADE,
             token TEXT NOT NULL UNIQUE,
             title TEXT NOT NULL,
             show_user INTEGER NOT NULL,
             show_assistant INTEGER NOT NULL,
             show_routing INTEGER NOT NULL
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

         CREATE TABLE IF NOT EXISTS conversation_reference_links (
             id TEXT PRIMARY KEY,
             label_json TEXT NOT NULL,
             grant TEXT NOT NULL,
             relay_origin TEXT NOT NULL,
             client_id TEXT
         );

         CREATE TABLE IF NOT EXISTS conversation_reference_cache_turns (
             link_id TEXT NOT NULL REFERENCES conversation_reference_links(id) ON DELETE CASCADE,
             turn_seq INTEGER NOT NULL,
             user_text TEXT NOT NULL DEFAULT '',
             assistant_text TEXT NOT NULL DEFAULT '',
             PRIMARY KEY (link_id, turn_seq)
         );

         CREATE TABLE IF NOT EXISTS conversation_turns (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
             turn_seq INTEGER NOT NULL,
             provider TEXT NOT NULL,
             native_session_id TEXT NOT NULL DEFAULT '',
             model TEXT,
             client_message_id TEXT,
             user_text TEXT NOT NULL DEFAULT '',
             user_references_json TEXT NOT NULL DEFAULT '[]',
             user_local_files_json TEXT NOT NULL DEFAULT '[]',
             user_attachments_json TEXT NOT NULL DEFAULT '[]',
             assistant_text TEXT NOT NULL DEFAULT '',
             assistant_work_json TEXT NOT NULL DEFAULT '{}',
             routing_json TEXT,
             status TEXT NOT NULL DEFAULT 'completed',
             error TEXT,
             created_at INTEGER NOT NULL,
             updated_at INTEGER NOT NULL,
             UNIQUE (conversation_id, turn_seq)
         );
         CREATE INDEX IF NOT EXISTS idx_conversation_turns_client_msg
             ON conversation_turns (conversation_id, client_message_id);

         CREATE TABLE IF NOT EXISTS conversation_turn_checkpoints (
             run_id TEXT NOT NULL,
             segment INTEGER NOT NULL,
             conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
             provider TEXT NOT NULL,
             native_session_id TEXT NOT NULL,
             model TEXT,
             client_message_id TEXT,
             user_text TEXT NOT NULL,
             user_references_json TEXT NOT NULL,
             user_local_files_json TEXT NOT NULL,
             user_attachments_json TEXT NOT NULL,
             assistant_text TEXT NOT NULL,
             assistant_work_json TEXT NOT NULL,
             routing_json TEXT,
             created_at INTEGER NOT NULL,
             PRIMARY KEY (run_id, segment)
         );
         CREATE INDEX IF NOT EXISTS idx_turn_checkpoints_conversation
             ON conversation_turn_checkpoints (conversation_id);

         CREATE TABLE IF NOT EXISTS conversation_attention (
             conversation_id TEXT PRIMARY KEY,
             run_id TEXT NOT NULL,
             title TEXT NOT NULL,
             provider TEXT NOT NULL,
             unread_reply TEXT,
             error_run_id TEXT,
             error_message TEXT
         );

         CREATE TABLE IF NOT EXISTS conversation_permissions (
             scope TEXT NOT NULL,
             provider TEXT NOT NULL,
             mode TEXT,
             PRIMARY KEY (scope, provider)
         );",
    )?;
    migrate_columns(conn)
}

fn ensure_column(conn: &Connection, table: &str, column: &str, definition: &str) -> rusqlite::Result<()> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let exists = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .filter_map(Result::ok)
        .any(|name| name == column);
    if !exists {
        conn.execute(&format!("ALTER TABLE {table} ADD COLUMN {column} {definition}"), [])?;
    }
    Ok(())
}

fn migrate_columns(conn: &Connection) -> rusqlite::Result<()> {
    ensure_column(conn, "conversations", "orchestration_worker", "INTEGER NOT NULL DEFAULT 0")?;
    ensure_column(conn, "conversations", "routing_enabled", "INTEGER NOT NULL DEFAULT 0")?;
    ensure_column(conn, "conversations", "routing_mode", "TEXT NOT NULL DEFAULT 'inherit'")?;
    ensure_column(conn, "conversations", "routing_group_id", "TEXT")?;
    ensure_column(conn, "conversations", "default_provider", "TEXT")?;
    ensure_column(conn, "conversations", "default_model", "TEXT")?;
    ensure_column(conn, "conversations", "default_reasoning_effort", "TEXT")?;
    ensure_column(conn, "conversations", "default_fast_mode", "INTEGER")?;
    ensure_column(conn, "conversation_turns", "routing_json", "TEXT")?;
    ensure_column(conn, "conversation_turns", "user_references_json", "TEXT NOT NULL DEFAULT '[]'")?;
    ensure_column(conn, "projects", "extra_roots_json", "TEXT NOT NULL DEFAULT '[]'")?;
    ensure_column(conn, "projects", "managed_workspace", "INTEGER NOT NULL DEFAULT 0")?;
    Ok(())
}

fn latest_turn_seq(conn: &Connection, conversation_id: &str) -> rusqlite::Result<i64> {
    conn.query_row(
        "SELECT COALESCE(MAX(turn_seq), 0) FROM conversation_turns WHERE conversation_id = ?1",
        [conversation_id],
        |row| row.get(0),
    )
}

fn checkpoint_attachments(
    conn: &Connection,
    run_id: &str,
    segment: usize,
) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT user_attachments_json FROM conversation_turn_checkpoints WHERE run_id = ?1 AND segment = ?2",
        params![run_id, segment],
        |row| row.get(0),
    )
    .optional()
}

pub(super) fn recover_turn_checkpoints(
    conn: &mut Connection,
    state_dir: &Path,
) -> rusqlite::Result<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let runs = {
        let mut stmt = tx.prepare(
            "SELECT run_id, conversation_id FROM conversation_turn_checkpoints
             GROUP BY run_id, conversation_id ORDER BY MIN(created_at), run_id",
        )?;
        stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (run_id, id) in runs {
        if !checkpoints::owner_gone(state_dir, &run_id) {
            continue;
        }
        let last_seq = latest_turn_seq(&tx, &id)?;
        tx.execute(
            "INSERT INTO conversation_turns
                 (conversation_id, turn_seq, provider, native_session_id, model, client_message_id,
                  user_text, user_local_files_json, user_attachments_json,
                  assistant_text, assistant_work_json, routing_json, status, error, created_at, updated_at,
                  user_references_json)
             SELECT c.conversation_id, ?2 + ROW_NUMBER() OVER (ORDER BY c.segment), c.provider,
                    COALESCE(NULLIF(c.native_session_id, ''), b.session_id, ''), c.model, c.client_message_id,
                    c.user_text, c.user_local_files_json, c.user_attachments_json,
                    c.assistant_text, c.assistant_work_json, c.routing_json,
                    'stopped', ?3, c.created_at, c.created_at, c.user_references_json
             FROM conversation_turn_checkpoints c
             LEFT JOIN conversation_bindings b ON b.conversation_id = c.conversation_id AND b.provider = c.provider
             WHERE c.run_id = ?1",
            params![run_id, last_seq, INTERRUPTED_TURN],
        )?;
        tx.execute("DELETE FROM conversation_turn_checkpoints WHERE run_id = ?1", [&run_id])?;
    }
    tx.commit()
}

impl Service {
    fn conversation_attachments_dir(&self, conversation_id: &str) -> Option<PathBuf> {
        self.state_dir()
            .ok()
            .map(|dir| dir.join(ATTACHMENTS_DIR).join(conversation_id))
    }

    fn remove_conversation_attachments(&self, conversation_id: &str) {
        if let Some(dir) = self.conversation_attachments_dir(conversation_id) {
            let _ = fs::remove_dir_all(dir);
        }
    }

    pub(super) fn db(&self) -> Result<MutexGuard<'_, Option<Connection>>, String> {
        let mut db = self.0.store.lock().unwrap();
        if db.is_none() {
            let dir = self.state_dir()?;
            fs::create_dir_all(&dir).map_err(|_| DB_ERROR)?;
            let mut connection = Connection::open(dir.join(DB_FILE)).map_err(|_| DB_ERROR)?;
            init_schema(&connection).map_err(|_| DB_ERROR)?;
            recover_turn_checkpoints(&mut connection, &dir).map_err(|_| DB_ERROR)?;
            *db = Some(connection);
        }
        Ok(db)
    }

    pub fn workspace_snapshot(&self, include_archived: bool) -> Result<WorkspaceSnapshot, String> {
        let db = self.db()?;
        let conn = db.as_ref().unwrap();
        let projects = load_projects(conn, include_archived)?;
        let conversations = load_conversations(conn, None, include_archived)?;
        Ok(WorkspaceSnapshot {
            projects,
            conversations,
            available_engines: Some(crate::engine::available_providers()),
        })
    }

    pub fn projects(&self, include_archived: bool) -> Result<Vec<NaroProject>, String> {
        let db = self.db()?;
        load_projects(db.as_ref().unwrap(), include_archived)
    }

    pub fn project(&self, project_id: &str) -> Result<Option<NaroProject>, String> {
        let db = self.db()?;
        load_project(db.as_ref().unwrap(), project_id)
    }

    pub fn create_project(&self, name: &str, roots: &[PathBuf]) -> Result<NaroProject, String> {
        let name = engine::short(name, 120);
        if name.is_empty() {
            return Err("项目名称不能为空".into());
        }
        let id = uuid::Uuid::new_v4().to_string();
        let now = engine::unix_time(SystemTime::now());
        let db = self.db()?;
        let conn = db.as_ref().unwrap();
        let (root_path, extra_roots) = if let Some((primary, extra)) = roots.split_first() {
            let primary = checked_project_root(primary)?;
            check_project_root_available(conn, &primary, &id)?;
            let extra = normalize_extra_roots(&primary, extra)?;
            (primary, extra)
        } else {
            (managed_project_workspace(&self.state_dir()?, &id)?, Vec::new())
        };
        let project = NaroProject {
            id,
            name,
            root_path,
            managed_workspace: roots.is_empty(),
            extra_roots,
            pinned: false,
            archived: false,
            created_at: now,
            updated_at: now,
        };
        if let Err(error) = insert_project(conn, &project) {
            if project.managed_workspace {
                let _ = fs::remove_dir(&project.root_path);
            }
            return Err(error);
        }
        Ok(project)
    }

    pub fn ensure_project(
        &self,
        path: &Path,
        custom_name: Option<&str>,
    ) -> Result<NaroProject, String> {
        if !path.is_absolute() || !path.is_dir() {
            return Err("请选择电脑上存在的目录".into());
        }
        self.ensure_project_unchecked(path, custom_name)
    }

    pub(crate) fn ensure_project_for_import(
        &self,
        path: &Path,
        custom_name: Option<&str>,
    ) -> Result<NaroProject, String> {
        if !path.is_absolute() {
            return Err("导入会话的目录路径无效".into());
        }
        self.ensure_project_unchecked(path, custom_name)
    }

    fn ensure_project_unchecked(
        &self,
        path: &Path,
        custom_name: Option<&str>,
    ) -> Result<NaroProject, String> {
        let root = resolve_project_root(path);
        let root_str = root.to_string_lossy().into_owned();
        let now = engine::unix_time(SystemTime::now());
        let db = self.db()?;
        let conn = db.as_ref().unwrap();
        if let Some(existing_id) = conn
            .query_row(
                "SELECT id FROM projects WHERE root_path = ?1",
                [&root_str],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(|_| DB_ERROR)?
        {
            if let Some(name) = custom_name.map(str::trim).filter(|n| !n.is_empty()) {
                conn.execute(
                    "UPDATE projects SET name = ?2, archived = 0, updated_at = ?3 WHERE id = ?1",
                    params![&existing_id, name, now],
                )
                .map_err(|_| DB_ERROR)?;
            } else {
                conn.execute(
                    "UPDATE projects SET archived = 0, updated_at = MAX(updated_at, ?2) WHERE id = ?1",
                    params![&existing_id, now],
                )
                .map_err(|_| DB_ERROR)?;
            }
            return load_project(conn, &existing_id)?.ok_or_else(|| DB_ERROR.to_owned());
        }
        let id = uuid::Uuid::new_v4().to_string();
        let name = custom_name
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| default_project_name(&root));
        let project = NaroProject {
            id,
            name,
            root_path: root,
            managed_workspace: false,
            extra_roots: Vec::new(),
            pinned: false,
            archived: false,
            created_at: now,
            updated_at: now,
        };
        insert_project(conn, &project)?;
        Ok(project)
    }

    pub fn update_project(
        &self,
        project_id: &str,
        patch: &ProjectPatch,
    ) -> Result<NaroProject, String> {
        let db = self.db()?;
        let conn = db.as_ref().unwrap();
        let Some(mut project) = load_project(conn, project_id)? else {
            return Err("找不到该项目".into());
        };
        let pin_changed = patch.pinned.is_some_and(|pinned| pinned != project.pinned);
        if let Some(name) = patch.name.as_deref().map(str::trim) {
            if name.is_empty() {
                return Err("项目名称不能为空".into());
            }
            project.name = engine::short(name, 120);
        }
        if let Some(roots) = &patch.roots {
            if let Some((primary, extra)) = roots.split_first() {
                let primary = if primary == &project.root_path {
                    primary.clone()
                } else {
                    checked_project_root(primary)?
                };
                if primary != project.root_path {
                    check_project_root_available(conn, &primary, &project.id)?;
                }
                project.extra_roots = normalize_extra_roots(&primary, extra)?;
                project.root_path = primary;
                project.managed_workspace = false;
            } else {
                if !project.managed_workspace {
                    project.root_path = managed_project_workspace(&self.state_dir()?, &project.id)?;
                    check_project_root_available(conn, &project.root_path, &project.id)?;
                }
                project.extra_roots.clear();
                project.managed_workspace = true;
            }
        }
        if let Some(pinned) = patch.pinned {
            project.pinned = pinned;
        }
        if let Some(archived) = patch.archived {
            project.archived = archived;
        }
        let pin_only = patch.pinned.is_some()
            && *patch == (ProjectPatch {
                pinned: patch.pinned,
                ..Default::default()
            });
        if !pin_only {
            project.updated_at = engine::unix_time(SystemTime::now());
        }
        let extra_json = serde_json::to_string(&project.extra_roots).map_err(|_| DB_ERROR)?;
        conn.execute(
            "UPDATE projects SET name = ?2, pinned = ?3, archived = ?4, updated_at = ?5,
             extra_roots_json = ?6, root_path = ?7, managed_workspace = ?8 WHERE id = ?1",
            params![
                &project.id,
                &project.name,
                i64::from(project.pinned),
                i64::from(project.archived),
                project.updated_at,
                extra_json,
                project.root_path.to_string_lossy(),
                project.managed_workspace,
            ],
        )
        .map_err(|_| DB_ERROR)?;
        if pin_changed {
            // Clients use the activity revision to invalidate their workspace list.
            self.0.title_revision.fetch_add(1, std::sync::atomic::Ordering::Release);
        }
        Ok(project)
    }

    pub fn delete_project(&self, project_id: &str) -> Result<(), String> {
        let conv_ids: Vec<String> = {
            let db = self.db()?;
            let conn = db.as_ref().unwrap();
            let mut stmt = conn
                .prepare("SELECT id FROM conversations WHERE project_id = ?1")
                .map_err(|_| DB_ERROR)?;
            let ids = stmt
                .query_map([project_id], |row| row.get::<_, String>(0))
                .map_err(|_| DB_ERROR)?
                .filter_map(Result::ok)
                .collect::<Vec<_>>();
            for conv_id in &ids {
                if self.active_run(conv_id).is_some() {
                    return Err("该项目下还有正在运行的会话，请先停止后再移除项目".into());
                }
            }
            let deleted = conn
                .execute("DELETE FROM projects WHERE id = ?1", [project_id])
                .map_err(|_| DB_ERROR)?;
            if deleted == 0 {
                return Err("找不到该项目".into());
            }
            for conv_id in &ids {
                let _ = conn.execute(
                    "DELETE FROM conversation_attention WHERE conversation_id = ?1",
                    [conv_id],
                );
                let _ = conn.execute(
                    "DELETE FROM conversation_permissions WHERE scope = ?1",
                    [conv_id],
                );
            }
            ids
        };
        self.notify_task_share_change();
        for conv_id in conv_ids {
            self.forget_transcript(&conv_id);
            self.remove_conversation_attachments(&conv_id);
        }
        Ok(())
    }

    pub fn conversations(
        &self,
        project_id: Option<&str>,
        include_archived: bool,
    ) -> Result<Vec<NaroConversation>, String> {
        let db = self.db()?;
        load_conversations(db.as_ref().unwrap(), project_id, include_archived)
    }

    pub fn conversation(&self, conversation_id: &str) -> Result<Option<NaroConversation>, String> {
        Ok(self
            .conversation_record(conversation_id)?
            .map(|record| record.conversation))
    }

    pub(crate) fn is_worker_conversation(&self, id: &str) -> Result<bool, String> {
        let db = self.db()?;
        db.as_ref()
            .unwrap()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM conversations WHERE id = ?1 AND orchestration_worker = 1)",
                [id],
                |row| row.get(0),
            )
            .map_err(|_| DB_ERROR.into())
    }

    pub(crate) fn conversation_record(
        &self,
        conversation_id: &str,
    ) -> Result<Option<ConversationRecord>, String> {
        let db = self.db()?;
        load_conversation_record(db.as_ref().unwrap(), conversation_id)
    }

    pub(crate) fn conversation_id_by_binding(
        &self,
        provider: Provider,
        native_session_id: &str,
    ) -> Result<Option<String>, String> {
        let db = self.db()?;
        db.as_ref()
            .unwrap()
            .query_row(
                "SELECT conversation_id FROM conversation_bindings
                 WHERE provider = ?1 AND session_id = ?2",
                params![provider_key(provider), native_session_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| DB_ERROR.into())
    }

    pub(crate) fn all_imported_bindings(
        &self,
        provider: Provider,
    ) -> Result<HashMap<String, String>, String> {
        let db = self.db()?;
        let conn = db.as_ref().unwrap();
        let mut stmt = conn
            .prepare(
                "SELECT session_id, conversation_id FROM conversation_bindings WHERE provider = ?1",
            )
            .map_err(|_| DB_ERROR)?;
        let rows = stmt
            .query_map([provider_key(provider)], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(|_| DB_ERROR)?;
        let mut map = HashMap::new();
        for row in rows.filter_map(Result::ok) {
            map.insert(row.0, row.1);
        }
        Ok(map)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn create_conversation(
        &self,
        project_id: &str,
        cwd: &Path,
        worktree: Option<&str>,
        title: &str,
        named: bool,
        provider: Provider,
        model: Option<&str>,
        reasoning_effort: Option<&str>,
        fast_mode: Option<bool>,
        routing_mode: crate::routing::SessionRoutingMode,
        routing_group_id: Option<&str>,
        default_provider: Provider,
        default_model: Option<&str>,
        default_reasoning_effort: Option<&str>,
        default_fast_mode: Option<bool>,
        preview: Option<&str>,
        orchestration_worker: bool,
    ) -> Result<ConversationRecord, String> {
        let now = engine::unix_time(SystemTime::now());
        let id = uuid::Uuid::new_v4().to_string();
        let title = engine::short(title, 150);
        let preview = preview.map(|text| engine::short(text, 300));
        let routing_enabled = routing_mode == crate::routing::SessionRoutingMode::Group;
        let group_id = (routing_mode == crate::routing::SessionRoutingMode::Group)
            .then_some(routing_group_id)
            .flatten()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let db = self.db()?;
        let conn = db.as_ref().unwrap();
        conn.execute(
            "INSERT INTO conversations
                (id, project_id, title, named, cwd, worktree, last_provider, last_model,
                 last_reasoning_effort, last_fast_mode, routing_enabled, routing_mode, routing_group_id,
                 default_provider, default_model, default_reasoning_effort, default_fast_mode,
                 preview, pinned, archived, created_at, updated_at, orchestration_worker)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, 0, 0, ?19, ?19, ?20)",
            params![
                &id,
                project_id,
                &title,
                i64::from(named),
                cwd.to_string_lossy().as_ref(),
                worktree,
                provider_key(provider),
                model,
                reasoning_effort,
                fast_mode.map(i64::from),
                i64::from(routing_enabled),
                routing_mode.as_str(),
                group_id,
                provider_key(default_provider),
                default_model,
                default_reasoning_effort,
                default_fast_mode.map(i64::from),
                preview.as_deref(),
                now,
                i64::from(orchestration_worker),
            ],
        )
        .map_err(|_| DB_ERROR)?;
        let _ = conn.execute(
            "UPDATE projects SET updated_at = MAX(updated_at, ?2) WHERE id = ?1",
            params![project_id, now],
        );
        load_conversation_record(conn, &id)?.ok_or_else(|| DB_ERROR.to_owned())
    }

    pub fn update_conversation(
        &self,
        conversation_id: &str,
        patch: &ConversationPatch,
    ) -> Result<NaroConversation, String> {
        let _guard = if patch.archived.is_some() {
            let guard = self.reserve_conversation(conversation_id)?;
            if self.active_run(conversation_id).is_some() {
                return Err("运行结束后可用".into());
            }
            Some(guard)
        } else {
            None
        };
        let db = self.db()?;
        let conn = db.as_ref().unwrap();
        let Some(mut record) = load_conversation_record(conn, conversation_id)? else {
            return Err("找不到该会话".into());
        };
        let conv = &mut record.conversation;
        if let Some(title) = patch.title.as_deref().map(str::trim) {
            if title.is_empty() {
                return Err("会话标题不能为空".into());
            }
            conv.title = engine::short(title, 150);
            conv.named = true;
        }
        if let Some(pinned) = patch.pinned {
            conv.pinned = pinned;
        }
        if let Some(archived) = patch.archived {
            conv.archived = archived;
        }
        if let Some(cwd) = &patch.cwd {
            if !cwd.is_absolute() || !cwd.is_dir() {
                return Err("目录不存在".into());
            }
            conv.cwd = cwd.clone();
        }
        if let Some(worktree) = &patch.worktree {
            conv.worktree = (!worktree.trim().is_empty()).then(|| worktree.trim().to_owned());
        }
        if let Some(routing_mode) = patch.routing_mode {
            conv.routing_mode = routing_mode;
            conv.routing_enabled = routing_mode == crate::routing::SessionRoutingMode::Group;
            if routing_mode != crate::routing::SessionRoutingMode::Group {
                conv.routing_group_id = None;
            }
        } else if let Some(routing_enabled) = patch.routing_enabled {
            conv.routing_enabled = routing_enabled;
            conv.routing_mode = if routing_enabled {
                crate::routing::SessionRoutingMode::Group
            } else {
                crate::routing::SessionRoutingMode::Off
            };
            if !routing_enabled {
                conv.routing_group_id = None;
            }
        }
        if let Some(group_id) = &patch.routing_group_id {
            let trimmed = group_id.trim();
            if trimmed.is_empty() {
                conv.routing_group_id = None;
            } else {
                conv.routing_group_id = Some(trimmed.to_owned());
                if patch.routing_mode.is_none() {
                    conv.routing_mode = crate::routing::SessionRoutingMode::Group;
                    conv.routing_enabled = true;
                }
            }
        }
        if let Some(default_provider) = patch.default_provider {
            conv.default_provider = Some(default_provider);
        }
        if let Some(default_model) = &patch.default_model {
            let trimmed = default_model.trim();
            conv.default_model = (!trimmed.is_empty()).then(|| trimmed.to_owned());
        }
        if let Some(default_reasoning_effort) = &patch.default_reasoning_effort {
            let trimmed = default_reasoning_effort.trim();
            conv.default_reasoning_effort = (!trimmed.is_empty()).then(|| trimmed.to_owned());
        }
        if let Some(default_fast_mode) = patch.default_fast_mode {
            conv.default_fast_mode = Some(default_fast_mode);
        }
        let pin_only = patch.pinned.is_some()
            && *patch == (ConversationPatch {
                pinned: patch.pinned,
                ..Default::default()
            });
        if !pin_only {
            conv.updated_at = engine::unix_time(SystemTime::now());
        }
        conn.execute(
            "UPDATE conversations
             SET title = ?2, named = ?3, pinned = ?4, archived = ?5, cwd = ?6, worktree = ?7,
                 routing_enabled = ?8, routing_mode = ?9, routing_group_id = ?10,
                 default_provider = ?11, default_model = ?12,
                 default_reasoning_effort = ?13, default_fast_mode = ?14, updated_at = ?15
             WHERE id = ?1",
            params![
                &conv.id,
                &conv.title,
                i64::from(conv.named),
                i64::from(conv.pinned),
                i64::from(conv.archived),
                conv.cwd.to_string_lossy().as_ref(),
                conv.worktree.as_deref(),
                i64::from(conv.routing_enabled),
                conv.routing_mode.as_str(),
                conv.routing_group_id.as_deref(),
                conv.default_provider.map(provider_key),
                conv.default_model.as_deref(),
                conv.default_reasoning_effort.as_deref(),
                conv.default_fast_mode.map(i64::from),
                conv.updated_at,
            ],
        )
        .map_err(|_| DB_ERROR)?;
        drop(db);
        if !pin_only {
            self.notify_task_share_change();
        }
        self.0.title_revision.fetch_add(1, std::sync::atomic::Ordering::Release);
        Ok(record.conversation)
    }

    pub fn delete_conversation(&self, conversation_id: &str) -> Result<(), String> {
        let _guard = self.reserve_conversation(conversation_id)?;
        if self.active_run(conversation_id).is_some() {
            return Err("会话正在运行，请先停止后再删除".into());
        }
        {
            let mut db = self.db()?;
            let tx = db.as_mut().unwrap().transaction().map_err(|_| DB_ERROR)?;
            let deleted = tx
                .execute("DELETE FROM conversations WHERE id = ?1", [conversation_id])
                .map_err(|_| DB_ERROR)?;
            if deleted == 0 {
                return Err("找不到该会话".into());
            }
            tx.execute(
                "DELETE FROM conversation_attention WHERE conversation_id = ?1",
                [conversation_id],
            )
            .map_err(|_| DB_ERROR)?;
            tx.execute(
                "DELETE FROM conversation_permissions WHERE scope = ?1",
                [conversation_id],
            )
            .map_err(|_| DB_ERROR)?;
            tx.commit().map_err(|_| DB_ERROR)?;
        }
        self.notify_task_share_change();
        self.0.title_revision.fetch_add(1, std::sync::atomic::Ordering::Release);
        self.forget_transcript(conversation_id);
        self.remove_conversation_attachments(conversation_id);
        Ok(())
    }

    pub(crate) fn update_conversation_title_if_unnamed(
        &self,
        conversation_id: &str,
        title: &str,
        force: bool,
    ) -> Result<bool, String> {
        let trimmed = engine::short(title.trim(), 150);
        if trimmed.is_empty() {
            return Ok(false);
        }
        let db = self.db()?;
        let conn = db.as_ref().unwrap();
        let updated = if force {
            conn.execute(
                "UPDATE conversations SET title = ?2, named = 1 WHERE id = ?1",
                params![conversation_id, &trimmed],
            )
            .map_err(|_| DB_ERROR)?
        } else {
            conn.execute(
                "UPDATE conversations SET title = ?2, named = 1 WHERE id = ?1 AND named = 0",
                params![conversation_id, &trimmed],
            )
            .map_err(|_| DB_ERROR)?
        };
        Ok(updated > 0)
    }

    pub(crate) fn update_conversation_cwd(
        &self,
        conversation_id: &str,
        cwd: &Path,
        worktree: Option<&str>,
    ) -> Result<(), String> {
        let db = self.db()?;
        let conn = db.as_ref().unwrap();
        conn.execute(
            "UPDATE conversations SET cwd = ?2, worktree = COALESCE(?3, worktree) WHERE id = ?1",
            params![conversation_id, cwd.to_string_lossy().as_ref(), worktree],
        )
        .map_err(|_| DB_ERROR)?;
        Ok(())
    }

    pub(crate) fn upsert_conversation_binding(
        &self,
        conversation_id: &str,
        provider: Provider,
        session_id: &str,
        last_seen_turn_seq: Option<i64>,
        last_model: Option<&str>,
    ) -> Result<(), String> {
        if session_id.trim().is_empty() {
            return Ok(());
        }
        let now = engine::unix_time(SystemTime::now());
        let db = self.db()?;
        let conn = db.as_ref().unwrap();
        let existing_seq: i64 = conn
            .query_row(
                "SELECT last_seen_turn_seq FROM conversation_bindings
                 WHERE conversation_id = ?1 AND provider = ?2",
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

    pub(crate) fn clear_conversation_binding(
        &self,
        conversation_id: &str,
        provider: Provider,
    ) -> Result<(), String> {
        let db = self.db()?;
        db.as_ref()
            .unwrap()
            .execute(
                "DELETE FROM conversation_bindings WHERE conversation_id = ?1 AND provider = ?2",
                params![conversation_id, provider_key(provider)],
            )
            .map_err(|_| DB_ERROR)?;
        Ok(())
    }

    pub(crate) fn record_conversation_turn(
        &self,
        conversation_id: &str,
        record: NewTurnRecord<'_>,
        checkpoint: Option<(&str, usize)>,
    ) -> Result<i64, String> {
        let now = engine::unix_time(SystemTime::now());
        let mut db = self.db()?;
        let conn = db.as_mut().unwrap();
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| DB_ERROR)?;
        let next_seq = latest_turn_seq(&tx, conversation_id).map_err(|_| DB_ERROR)? + 1;
        let saved_attachments = checkpoint
            .map(|(run_id, segment)| checkpoint_attachments(&tx, run_id, segment))
            .transpose()
            .map_err(|_| DB_ERROR)?
            .flatten();
        let attachments_json = saved_attachments.unwrap_or_else(|| {
            let dir = self.conversation_attachments_dir(conversation_id);
            let stored =
                save_image_attachments(dir.as_deref(), &next_seq.to_string(), record.images);
            serde_json::to_string(&stored).unwrap_or_else(|_| "[]".into())
        });
        let local_files_json =
            serde_json::to_string(record.local_files).unwrap_or_else(|_| "[]".into());
        let references_json = serde_json::to_string(record.conversation_references)
            .map_err(|_| DB_ERROR)?;
        let work_json =
            serde_json::to_string(record.assistant_work).unwrap_or_else(|_| "{}".into());
        let routing_json = record
            .routing
            .and_then(|decision| serde_json::to_string(decision).ok());
        let client_id_str = record.client_message_id.map(|id| id.to_string());
        tx.execute(
            "INSERT INTO conversation_turns
                (conversation_id, turn_seq, provider, native_session_id, model, client_message_id,
                 user_text, user_local_files_json, user_attachments_json,
                 assistant_text, assistant_work_json, routing_json, status, error, created_at, updated_at, user_references_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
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
                routing_json.as_deref(),
                record.status,
                record.error,
                now,
                now,
                references_json,
            ],
        )
        .map_err(|_| DB_ERROR)?;
        let preview = (!record.user_text.trim().is_empty())
            .then(|| engine::short(record.user_text.trim(), 300));
        tx.execute(
            "UPDATE conversations
             SET last_provider = ?2,
                 last_model = COALESCE(?3, last_model),
                 last_reasoning_effort = COALESCE(?4, last_reasoning_effort),
                 last_fast_mode = COALESCE(?5, last_fast_mode),
                 default_provider = ?6,
                 default_model = COALESCE(?7, default_model),
                 default_reasoning_effort = COALESCE(?8, default_reasoning_effort),
                 default_fast_mode = COALESCE(?9, default_fast_mode),
                 preview = COALESCE(preview, ?10),
                 updated_at = ?11
             WHERE id = ?1",
            params![
                conversation_id,
                provider_key(record.provider),
                record.model,
                record.reasoning_effort,
                record.fast_mode.map(i64::from),
                provider_key(record.default_provider),
                record.default_model,
                record.default_reasoning_effort,
                record.default_fast_mode.map(i64::from),
                preview.as_deref(),
                now,
            ],
        )
        .map_err(|_| DB_ERROR)?;
        let _ = tx.execute(
            "UPDATE projects SET updated_at = MAX(updated_at, ?2)
             WHERE id = (SELECT project_id FROM conversations WHERE id = ?1)",
            params![conversation_id, now],
        );
        if !record.native_session_id.is_empty() {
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
                    if record.status == "completed" { next_seq } else { 0 },
                    record.model,
                    now,
                    now,
                ],
            )
            .map_err(|_| DB_ERROR)?;
        }
        if let Some((run_id, segment)) = checkpoint {
            tx.execute(
                "DELETE FROM conversation_turn_checkpoints WHERE run_id = ?1 AND segment = ?2",
                params![run_id, segment],
            )
            .map_err(|_| DB_ERROR)?;
        }
        tx.commit().map_err(|_| DB_ERROR)?;
        self.forget_transcript(conversation_id);
        Ok(next_seq)
    }

    pub(super) fn save_turn_checkpoints(
        &self,
        conversation_id: &str,
        run_id: &str,
        first_segment: usize,
        native_session_id: &str,
        segments: &[TurnSegmentToPersist],
    ) -> Result<(), String> {
        let now = engine::unix_time(SystemTime::now());
        let mut db = self.db()?;
        let tx = db
            .as_mut()
            .unwrap()
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| DB_ERROR)?;
        let mut insert = tx
            .prepare_cached(
                "INSERT INTO conversation_turn_checkpoints
                 (run_id, segment, conversation_id, provider, native_session_id, model, client_message_id,
                  user_text, user_references_json, user_local_files_json, user_attachments_json,
                  assistant_text, assistant_work_json, routing_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
             ON CONFLICT(run_id, segment) DO UPDATE SET
                 provider = excluded.provider,
                 native_session_id = excluded.native_session_id,
                 model = excluded.model,
                 assistant_text = excluded.assistant_text,
                 assistant_work_json = excluded.assistant_work_json,
                 routing_json = excluded.routing_json",
            )
            .map_err(|_| DB_ERROR)?;
        let attachment_dir = self.conversation_attachments_dir(conversation_id);
        for (index, turn) in segments.iter().enumerate() {
            let segment = first_segment + index;
            let attachments = checkpoint_attachments(&tx, run_id, segment)
                .map_err(|_| DB_ERROR)?
                .unwrap_or_else(|| {
                    let prefix = format!("{run_id}-{segment}");
                    let stored =
                        save_image_attachments(attachment_dir.as_deref(), &prefix, &turn.images);
                    serde_json::to_string(&stored).unwrap_or_else(|_| "[]".into())
                });
            let routing = turn
                .routing
                .as_ref()
                .and_then(|routing| serde_json::to_string(routing).ok());
            insert
                .execute(params![
                    run_id,
                    segment,
                    conversation_id,
                    provider_key(turn.provider),
                    native_session_id,
                    turn.model,
                    turn.client_message_id.map(|id| id.to_string()),
                    turn.user_text,
                    serde_json::to_string(&turn.references).map_err(|_| DB_ERROR)?,
                    serde_json::to_string(&turn.local_files).map_err(|_| DB_ERROR)?,
                    attachments,
                    turn.assistant_text,
                    serde_json::to_string(&turn.assistant_work).map_err(|_| DB_ERROR)?,
                    routing,
                    now,
                ])
                .map_err(|_| DB_ERROR)?;
        }
        drop(insert);
        tx.commit().map_err(|_| DB_ERROR.into())
    }

    pub(super) fn discard_turn_checkpoints(&self, run_id: &str) -> Result<(), String> {
        let db = self.db()?;
        db.as_ref()
            .unwrap()
            .execute(
                "DELETE FROM conversation_turn_checkpoints WHERE run_id = ?1",
                [run_id],
            )
            .map_err(|_| DB_ERROR)?;
        Ok(())
    }

    pub(crate) fn import_conversation_with_turns(
        &self,
        project_id: &str,
        cwd: &Path,
        worktree: Option<&str>,
        title: &str,
        named: bool,
        provider: Provider,
        native_session_id: &str,
        model: Option<&str>,
        updated_at: i64,
        transcript: &Transcript,
    ) -> Result<NaroConversation, String> {
        let now = engine::unix_time(SystemTime::now());
        let ts = updated_at.max(1);
        let conv_id = uuid::Uuid::new_v4().to_string();
        let attachment_dir = self.conversation_attachments_dir(&conv_id);
        let turns = extract_baseline_turns(
            attachment_dir.as_deref(),
            provider,
            native_session_id,
            model,
            transcript,
        );
        let last_model = turns
            .iter()
            .rev()
            .find_map(|turn| turn.model.clone())
            .or_else(|| transcript.model.clone())
            .or_else(|| model.map(str::to_owned));
        let preview = turns
            .iter()
            .find(|turn| !turn.user_text.trim().is_empty())
            .map(|turn| engine::short(turn.user_text.trim(), 300));
        let title = if title.trim().is_empty() {
            preview
                .as_deref()
                .map(|p| engine::short(p, 150))
                .unwrap_or_else(|| format!("{} 会话", provider.label()))
        } else {
            engine::short(title.trim(), 150)
        };
        let latest_seq = turns.len() as i64;

        let mut db = self.db()?;
        let conn = db.as_mut().unwrap();
        let tx = conn.transaction().map_err(|_| DB_ERROR)?;
        if let Some(existing_id) = tx
            .query_row(
                "SELECT conversation_id FROM conversation_bindings WHERE provider = ?1 AND session_id = ?2",
                params![provider_key(provider), native_session_id],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(|_| DB_ERROR)?
        {
            return load_conversation_record(&tx, &existing_id)?
                .map(|r| r.conversation)
                .ok_or_else(|| DB_ERROR.to_owned());
        }
        tx.execute(
            "INSERT INTO conversations
                (id, project_id, title, named, cwd, worktree, last_provider, last_model,
                 last_reasoning_effort, last_fast_mode, preview, pinned, archived, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, NULL, ?9, 0, 0, ?10, ?11)",
            params![
                &conv_id,
                project_id,
                &title,
                i64::from(named),
                cwd.to_string_lossy().as_ref(),
                worktree,
                provider_key(provider),
                last_model.as_deref(),
                preview.as_deref(),
                ts.min(now),
                ts,
            ],
        )
        .map_err(|_| DB_ERROR)?;
        tx.execute(
            "INSERT INTO conversation_bindings
                (conversation_id, provider, session_id, last_seen_turn_seq, last_model, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
            params![
                &conv_id,
                provider_key(provider),
                native_session_id,
                latest_seq,
                last_model.as_deref(),
                now,
            ],
        )
        .map_err(|_| DB_ERROR)?;
        for (idx, turn) in turns.iter().enumerate() {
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
                 VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6, ?7, ?8, ?9, ?10, 'completed', NULL, ?11, ?11)",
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
                    ts,
                ],
            )
            .map_err(|_| DB_ERROR)?;
        }
        let _ = tx.execute(
            "UPDATE projects SET updated_at = MAX(updated_at, ?2) WHERE id = ?1",
            params![project_id, ts],
        );
        tx.commit().map_err(|_| DB_ERROR)?;
        load_conversation_record(conn, &conv_id)?
            .map(|r| r.conversation)
            .ok_or_else(|| DB_ERROR.to_owned())
    }

    pub(crate) fn completed_client_message(
        &self,
        conversation_id: &str,
        client_message_id: uuid::Uuid,
    ) -> Result<Option<(i64, Vec<ConversationReference>)>, String> {
        let db = self.db()?;
        db.as_ref()
            .unwrap()
            .query_row(
                "SELECT turn_seq, user_references_json FROM conversation_turns
                 WHERE conversation_id = ?1 AND client_message_id = ?2 AND status = 'completed'
                 ORDER BY turn_seq DESC
                 LIMIT 1",
                params![conversation_id, client_message_id.to_string()],
                |row| {
                    let references: String = row.get(1)?;
                    Ok((row.get(0)?, serde_json::from_str(&references).unwrap_or_default()))
                },
            )
            .optional()
            .map_err(|_| DB_ERROR.to_owned())
    }

    pub fn transcript(&self, conversation_id: &str, refresh: bool) -> Result<Transcript, String> {
        let Some(record) = self.conversation_record(conversation_id)? else {
            return Err("找不到该会话".into());
        };
        let revision = record.transcript_revision(record.latest_turn_seq);
        if !refresh {
            let cache = self.0.transcripts.lock().unwrap();
            if let Some((_, cached)) = cache.get(conversation_id)
                && cached.revision.as_deref() == Some(revision.as_str())
            {
                return Ok(cached.clone());
            }
        }
        let db = self.db()?;
        let turns = load_turns(db.as_ref().unwrap(), conversation_id)?;
        let turn_seq = turns.last().map_or(0, |turn| turn.turn_seq);
        let attachment_base = self.conversation_attachments_dir(conversation_id);
        let mut messages = Vec::with_capacity(turns.len() * 2);
        let mut last_model = record.conversation.last_model.clone();
        for turn in &turns {
            if turn.model.is_some() {
                last_model.clone_from(&turn.model);
            }
            if !turn.user_text.is_empty()
                || !turn.user_local_files.is_empty()
                || !turn.user_attachments.is_empty()
                || !turn.conversation_references.is_empty()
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
                    conversation_references: turn.conversation_references.clone(),
                    turn_id: Some(format!("turn-{}", turn.turn_seq)),
                    client_message_id: if turn.status == "completed" {
                        turn.client_message_id
                            .as_deref()
                            .and_then(|id| id.parse().ok())
                    } else {
                        None
                    },
                    provider: Some(turn.provider),
                    model: turn.model.clone(),
                    routing: turn.routing.clone(),
                    work: Work::default(),
                });
            }
            if !turn.assistant_text.is_empty() || !turn.assistant_work.is_empty() {
                let mut work = turn.assistant_work.clone();
                work.finish(turn.status == "stopped");
                messages.push(Message {
                    role: Role::Assistant,
                    text: turn.assistant_text.clone(),
                    attachments: Vec::new(),
                    local_files: Vec::new(),
                    conversation_references: Vec::new(),
                    turn_id: Some(format!("turn-{}", turn.turn_seq)),
                    client_message_id: None,
                    provider: Some(turn.provider),
                    model: turn.model.clone(),
                    routing: turn.routing.clone(),
                    work,
                });
            }
        }
        let transcript = Transcript {
            messages,
            agents: None,
            model: last_model,
            reasoning_effort: record.conversation.last_reasoning_effort.clone(),
            warning: turns.last().and_then(|turn| {
                (turn.error.as_deref() == Some(INTERRUPTED_TURN)).then(|| INTERRUPTED_TURN.into())
            }),
            revision: Some(record.transcript_revision(turn_seq)),
        };
        self.cache_transcript(conversation_id.to_owned(), &transcript);
        Ok(transcript)
    }

    pub fn search_conversations(
        &self,
        query: &str,
        scope: ConversationSearchScope,
        limit: usize,
    ) -> Result<ConversationSearchResponse, String> {
        let term = query.trim();
        if term.is_empty() {
            return Ok(ConversationSearchResponse { hits: Vec::new() });
        }
        let needle = term.to_lowercase();
        let limit = limit.clamp(1, 200);
        let db = self.db()?;
        let conn = db.as_ref().unwrap();
        let projects: HashMap<String, String> = load_projects(conn, true)?
            .into_iter()
            .map(|p| (p.id, p.name))
            .collect();
        let conversations = load_conversations(conn, None, scope != ConversationSearchScope::Active)?;
        let mut stmt = conn
            .prepare(
                "SELECT turn_seq, user_text, assistant_text
                 FROM conversation_turns
                 WHERE conversation_id = ?1
                 ORDER BY turn_seq DESC",
            )
            .map_err(|_| DB_ERROR)?;
        let mut hits = Vec::new();
        for conv in conversations
            .into_iter()
            .filter(|conv| scope != ConversationSearchScope::Archived || conv.archived)
        {
            let mut matched_turns = 0usize;
            let mut snippet = None;
            if conv.title.to_lowercase().contains(&needle) {
                snippet = Some(conv.title.clone());
            }
            let rows = stmt
                .query_map([&conv.id], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                })
                .map_err(|_| DB_ERROR)?;
            for row in rows.filter_map(Result::ok) {
                let (_, user_text, assistant_text) = row;
                let mut turn_hit = false;
                if let Some(found) = extract_snippet(&user_text, &needle) {
                    turn_hit = true;
                    if snippet.is_none() {
                        snippet = Some(found);
                    }
                }
                if let Some(found) = extract_snippet(&assistant_text, &needle) {
                    turn_hit = true;
                    if snippet.is_none() {
                        snippet = Some(found);
                    }
                }
                if turn_hit {
                    matched_turns += 1;
                }
            }
            if let Some(snippet) = snippet {
                let project_name = projects
                    .get(&conv.project_id)
                    .cloned()
                    .unwrap_or_default();
                hits.push(ConversationSearchHit {
                    conversation: conv,
                    project_name,
                    snippet,
                    matched_turns: matched_turns.max(1),
                });
                if hits.len() >= limit {
                    break;
                }
            }
        }
        Ok(ConversationSearchResponse { hits })
    }

    pub fn conversation_occurrences(
        &self,
        conversation_id: &str,
        query: &str,
    ) -> Result<ConversationOccurrencesResponse, String> {
        let term = query.trim();
        if term.is_empty() {
            return Ok(ConversationOccurrencesResponse {
                occurrences: Vec::new(),
            });
        }
        let needle = term.to_lowercase();
        let db = self.db()?;
        let turns = load_turns(db.as_ref().unwrap(), conversation_id)?;
        let mut occurrences = Vec::new();
        for turn in turns {
            if let Some(snippet) = extract_snippet(&turn.user_text, &needle) {
                occurrences.push(ConversationOccurrence {
                    turn_seq: turn.turn_seq,
                    role: Role::User,
                    snippet,
                });
            }
            if let Some(snippet) = extract_snippet(&turn.assistant_text, &needle) {
                occurrences.push(ConversationOccurrence {
                    turn_seq: turn.turn_seq,
                    role: Role::Assistant,
                    snippet,
                });
            }
        }
        Ok(ConversationOccurrencesResponse { occurrences })
    }

    pub(crate) fn update_conversation_routing(
        &self,
        conversation_id: &str,
        mode: crate::routing::SessionRoutingMode,
        group_id: Option<&str>,
    ) -> Result<(), String> {
        let enabled = mode == crate::routing::SessionRoutingMode::Group;
        let group_id = enabled
            .then_some(group_id)
            .flatten()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let db = self.db()?;
        let conn = db.as_ref().unwrap();
        conn.execute(
            "UPDATE conversations SET routing_enabled = ?2, routing_mode = ?3, routing_group_id = ?4 WHERE id = ?1",
            params![conversation_id, i64::from(enabled), mode.as_str(), group_id],
        )
        .map_err(|_| DB_ERROR)?;
        Ok(())
    }

    pub(crate) fn recent_turns_for_classifier(
        &self,
        conversation_id: &str,
    ) -> Result<Vec<(String, String)>, String> {
        let db = self.db()?;
        let turns = load_turns(db.as_ref().unwrap(), conversation_id)?;
        Ok(turns
            .into_iter()
            .map(|turn| (turn.user_text, turn.assistant_text))
            .collect())
    }

    pub(crate) fn build_handoff_prompt(
        &self,
        record: &ConversationRecord,
        target_provider: Provider,
        binding: Option<&ConversationBinding>,
    ) -> Result<Option<String>, String> {
        let since_turn_seq = binding.map_or(0, |binding| binding.last_seen_turn_seq);
        if since_turn_seq >= record.latest_turn_seq {
            return Ok(None);
        }
        let db = self.db()?;
        let all_turns = load_turns(db.as_ref().unwrap(), &record.conversation.id)?;
        if all_turns.is_empty() {
            return Ok(None);
        }
        if since_turn_seq == 0 {
            Ok(Some(format_first_handoff(record, &all_turns)))
        } else {
            let delta: Vec<StoredTurn> = all_turns
                .into_iter()
                .filter(|turn| {
                    turn.turn_seq > since_turn_seq
                        && (turn.provider != target_provider
                            || (turn.native_session_id.is_empty()
                                && turn.routing.as_ref().is_some_and(|decision| !decision.tasks.is_empty())))
                })
                .collect();
            if delta.is_empty() {
                return Ok(None);
            }
            Ok(Some(format_delta_handoff(record, &delta)))
        }
    }

    // --- Attention ---

    pub(super) fn record_attention(&self, snapshot: &Snapshot) -> Result<(), String> {
        let (reply, error) = match snapshot.status {
            Status::Complete => (Some(snapshot.run.id.as_str()), None),
            Status::Failed => (None, snapshot.error.as_deref()),
            Status::Running | Status::Stopped => return Ok(()),
        };
        let run = &snapshot.run;
        let key = if run.conversation_id.is_empty() {
            format!("run:{}", run.id)
        } else {
            run.conversation_id.clone()
        };
        let db = self.db()?;
        db.as_ref()
            .unwrap()
            .execute(
                "INSERT INTO conversation_attention
                    (conversation_id, run_id, title, provider, unread_reply, error_run_id, error_message)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT (conversation_id) DO UPDATE SET
                    run_id = excluded.run_id,
                    title = excluded.title,
                    provider = excluded.provider,
                    unread_reply = coalesce(excluded.unread_reply, conversation_attention.unread_reply),
                    error_run_id = coalesce(excluded.error_run_id, conversation_attention.error_run_id),
                    error_message = coalesce(excluded.error_message, conversation_attention.error_message)",
                params![
                    &key,
                    &run.id,
                    &run.title,
                    provider_key(run.provider),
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
            let key = if item.conversation_id.is_empty() {
                format!("run:{}", item.run_id)
            } else {
                item.conversation_id.clone()
            };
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
        let db = self.db()?;
        let mut query = db
            .as_ref()
            .unwrap()
            .prepare(
                "SELECT a.conversation_id, a.run_id, COALESCE(c.title, a.title), a.provider,
                        a.unread_reply, a.error_run_id, a.error_message
                 FROM conversation_attention a LEFT JOIN conversations c ON c.id = a.conversation_id
                 WHERE c.archived = 0 OR a.conversation_id LIKE 'run:%'",
            )
            .map_err(|_| DB_ERROR)?;
        let mut rows = query.query([]).map_err(|_| DB_ERROR)?;
        let mut result = HashMap::new();
        while let Some(row) = rows.next().map_err(|_| DB_ERROR)? {
            let raw_key: String = row.get(0).map_err(|_| DB_ERROR)?;
            let provider_str: String = row.get(3).map_err(|_| DB_ERROR)?;
            let Some(provider) = parse_provider(&provider_str) else {
                continue;
            };
            let unread_error = match row.get::<_, Option<String>>(5).map_err(|_| DB_ERROR)? {
                Some(run_id) => Some(AttentionError {
                    run_id,
                    message: row
                        .get::<_, Option<String>>(6)
                        .map_err(|_| DB_ERROR)?
                        .unwrap_or_default(),
                }),
                None => None,
            };
            let conv_id = if raw_key.starts_with("run:") {
                String::new()
            } else {
                raw_key.clone()
            };
            result.insert(
                raw_key,
                SessionAttention {
                    conversation_id: conv_id,
                    provider,
                    run_id: row.get(1).map_err(|_| DB_ERROR)?,
                    title: row.get(2).map_err(|_| DB_ERROR)?,
                    unread_reply: row.get(4).map_err(|_| DB_ERROR)?,
                    unread_error,
                    pending_approval: None,
                    pending_question: None,
                },
            );
        }
        Ok(result)
    }

    pub fn acknowledge_attention(
        &self,
        conversation_id: &str,
        read: &AttentionRead,
    ) -> Result<(), String> {
        if read.unread_reply.is_none() && read.unread_error.is_none() {
            return Ok(());
        }
        let mut db = self.db()?;
        let tx = db.as_mut().unwrap().transaction().map_err(|_| DB_ERROR)?;
        tx.execute(
            "UPDATE conversation_attention SET
                unread_reply = CASE WHEN unread_reply = ?2 THEN NULL ELSE unread_reply END,
                error_run_id = CASE WHEN error_run_id = ?3 THEN NULL ELSE error_run_id END,
                error_message = CASE WHEN error_run_id = ?3 THEN NULL ELSE error_message END
             WHERE conversation_id = ?1 AND (unread_reply = ?2 OR error_run_id = ?3)",
            params![conversation_id, read.unread_reply, read.unread_error],
        )
        .map_err(|_| DB_ERROR)?;
        tx.execute(
            "DELETE FROM conversation_attention
             WHERE conversation_id = ?1 AND unread_reply IS NULL AND error_run_id IS NULL",
            [conversation_id],
        )
        .map_err(|_| DB_ERROR)?;
        tx.commit().map_err(|_| DB_ERROR.to_owned())
    }

    pub fn acknowledge_run_attention(&self, run_id: &str, read: &AttentionRead) -> Result<(), String> {
        let conv_id: Option<String> = {
            let db = self.db()?;
            db.as_ref()
                .unwrap()
                .query_row(
                    "SELECT conversation_id FROM conversation_attention
                     WHERE run_id = ?1 OR unread_reply = ?1 OR error_run_id = ?1
                     LIMIT 1",
                    [run_id],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|_| DB_ERROR)?
        };
        if let Some(conv_id) = conv_id {
            self.acknowledge_attention(&conv_id, read)?;
        }
        Ok(())
    }

    // --- Permissions ---

    pub fn permission_mode(
        &self,
        provider: Provider,
        target: &PermissionTarget,
    ) -> Result<Option<String>, String> {
        let scope = self.resolve_permission_scope(target)?;
        let db = self.db()?;
        let conn = db.as_ref().unwrap();
        if let Some(conv_id) = scope.as_deref()
            && let Some(mode) = conn
                .query_row(
                    "SELECT mode FROM conversation_permissions WHERE scope = ?1 AND provider = ?2",
                    params![conv_id, provider_key(provider)],
                    |row| row.get::<_, Option<String>>(0),
                )
                .optional()
                .map_err(|_| DB_ERROR)?
                .flatten()
        {
            return Ok(Some(mode));
        }
        conn.query_row(
            "SELECT mode FROM conversation_permissions WHERE scope = ?1 AND provider = ?2",
            params![DEFAULT_PERMISSION_SCOPE, provider_key(provider)],
            |row| row.get::<_, Option<String>>(0),
        )
        .optional()
        .map_err(|_| DB_ERROR.into())
        .map(Option::flatten)
    }

    pub fn save_permission_mode(
        &self,
        provider: Provider,
        target: &PermissionTarget,
        mode: Option<&str>,
    ) -> Result<(), String> {
        engine::validate_permission_mode(provider, mode)?;
        let scope = self.resolve_permission_scope(target)?;
        let mut db = self.db()?;
        let tx = db.as_mut().unwrap().transaction().map_err(|_| DB_ERROR)?;
        for s in std::iter::once(DEFAULT_PERMISSION_SCOPE).chain(scope.as_deref()) {
            tx.execute(
                "INSERT INTO conversation_permissions (scope, provider, mode) VALUES (?1, ?2, ?3)
                 ON CONFLICT (scope, provider) DO UPDATE SET mode = excluded.mode",
                params![s, provider_key(provider), mode],
            )
            .map_err(|_| DB_ERROR)?;
        }
        tx.commit().map_err(|_| DB_ERROR)?;
        if let Some(run_id) = target.run_id.as_deref()
            && let Ok(run) = self.run(run_id)
        {
            run.view.lock().unwrap().composer_permission = mode.map(str::to_owned);
        }
        Ok(())
    }

    pub(super) fn save_initial_permission(
        &self,
        conversation_id: &str,
        provider: Provider,
        mode: &str,
    ) -> Result<(), String> {
        let db = self.db()?;
        db.as_ref()
            .unwrap()
            .execute(
                "INSERT OR IGNORE INTO conversation_permissions (scope, provider, mode)
                 VALUES (?1, ?2, ?3)",
                params![conversation_id, provider_key(provider), mode],
            )
            .map_err(|_| DB_ERROR)?;
        Ok(())
    }

    fn resolve_permission_scope(
        &self,
        target: &PermissionTarget,
    ) -> Result<Option<String>, String> {
        if let Some(conv_id) = target
            .conversation_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
        {
            return Ok(Some(conv_id.to_owned()));
        }
        if let Some(run_id) = target
            .run_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            && let Ok(run) = self.run(run_id)
        {
            let conv_id = run.view.lock().unwrap().info.run.conversation_id.clone();
            if !conv_id.is_empty() {
                return Ok(Some(conv_id));
            }
        }
        Ok(None)
    }
}

fn check_project_root_available(conn: &Connection, root: &Path, id: &str) -> Result<(), String> {
    let taken = conn
        .query_row(
            "SELECT 1 FROM projects WHERE root_path = ?1 AND id != ?2",
            params![root.to_string_lossy(), id],
            |_| Ok(()),
        )
        .optional()
        .map_err(|_| DB_ERROR)?
        .is_some();
    if taken {
        return Err("该文件夹已是另一个项目的主文件夹".into());
    }
    Ok(())
}

fn insert_project(conn: &Connection, project: &NaroProject) -> Result<(), String> {
    let extra_json = serde_json::to_string(&project.extra_roots).map_err(|_| DB_ERROR)?;
    conn.execute(
        "INSERT INTO projects (id, name, root_path, pinned, archived, created_at, updated_at,
         extra_roots_json, managed_workspace) VALUES (?1, ?2, ?3, 0, 0, ?4, ?4, ?5, ?6)",
        params![
            &project.id,
            &project.name,
            project.root_path.to_string_lossy(),
            project.created_at,
            extra_json,
            project.managed_workspace,
        ],
    )
    .map_err(|_| DB_ERROR)?;
    Ok(())
}

fn load_project(conn: &Connection, project_id: &str) -> Result<Option<NaroProject>, String> {
    conn.query_row(
        "SELECT id, name, root_path, pinned, archived, created_at, updated_at, extra_roots_json, managed_workspace
         FROM projects WHERE id = ?1",
        [project_id],
        row_to_project,
    )
    .optional()
    .map_err(|_| DB_ERROR.into())
}

fn load_projects(conn: &Connection, include_archived: bool) -> Result<Vec<NaroProject>, String> {
    let sql = if include_archived {
        "SELECT id, name, root_path, pinned, archived, created_at, updated_at, extra_roots_json, managed_workspace
         FROM projects ORDER BY pinned DESC, updated_at DESC, name COLLATE NOCASE ASC"
    } else {
        "SELECT id, name, root_path, pinned, archived, created_at, updated_at, extra_roots_json, managed_workspace
         FROM projects WHERE archived = 0 ORDER BY pinned DESC, updated_at DESC, name COLLATE NOCASE ASC"
    };
    let mut stmt = conn.prepare(sql).map_err(|_| DB_ERROR)?;
    let rows = stmt
        .query_map([], row_to_project)
        .map_err(|_| DB_ERROR)?;
    Ok(rows.filter_map(Result::ok).collect())
}

fn row_to_project(row: &rusqlite::Row<'_>) -> rusqlite::Result<NaroProject> {
    Ok(NaroProject {
        id: row.get(0)?,
        name: row.get(1)?,
        root_path: PathBuf::from(row.get::<_, String>(2)?),
        managed_workspace: row.get(8)?,
        pinned: row.get::<_, i64>(3)? != 0,
        archived: row.get::<_, i64>(4)? != 0,
        created_at: row.get(5)?,
        updated_at: row.get(6)?,
        extra_roots: row
            .get::<_, Option<String>>(7)?
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default(),
    })
}

pub(super) fn load_linked_providers(
    conn: &Connection,
) -> Result<HashMap<String, Vec<Provider>>, String> {
    let mut bindings_by_conv: HashMap<String, Vec<Provider>> = HashMap::new();
    let mut stmt = conn
        .prepare("SELECT conversation_id, provider FROM conversation_bindings ORDER BY created_at ASC")
        .map_err(|_| DB_ERROR)?;
    let rows = stmt
        .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
        .map_err(|_| DB_ERROR)?;
    for (conv_id, provider_str) in rows.filter_map(Result::ok) {
        if let Some(provider) = parse_provider(&provider_str) {
            let entry = bindings_by_conv.entry(conv_id).or_default();
            if !entry.contains(&provider) {
                entry.push(provider);
            }
        }
    }
    Ok(bindings_by_conv)
}

fn load_conversations(
    conn: &Connection,
    project_id: Option<&str>,
    include_archived: bool,
) -> Result<Vec<NaroConversation>, String> {
    let mut bindings_by_conv = load_linked_providers(conn)?;

    let mut turn_counts: HashMap<String, i64> = HashMap::new();
    {
        let mut stmt = conn
            .prepare("SELECT conversation_id, COUNT(*) FROM conversation_turns GROUP BY conversation_id")
            .map_err(|_| DB_ERROR)?;
        let rows = stmt
            .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)))
            .map_err(|_| DB_ERROR)?;
        for (conv_id, count) in rows.filter_map(Result::ok) {
            turn_counts.insert(conv_id, count);
        }
    }

    let mut conversations = Vec::new();
    match (project_id, include_archived) {
        (Some(pid), true) => {
            let mut stmt = conn
                .prepare(
                    "SELECT id, project_id, title, named, cwd, worktree, last_provider, last_model,
                            last_reasoning_effort, last_fast_mode, preview, pinned, archived, created_at, updated_at,
                            routing_enabled, default_provider, default_model, default_reasoning_effort, default_fast_mode,
                            routing_mode, routing_group_id
                     FROM conversations WHERE orchestration_worker = 0 AND project_id = ?1
                     ORDER BY pinned DESC, updated_at DESC",
                )
                .map_err(|_| DB_ERROR)?;
            let rows = stmt.query_map([pid], row_to_conversation).map_err(|_| DB_ERROR)?;
            conversations.extend(rows.filter_map(Result::ok));
        }
        (Some(pid), false) => {
            let mut stmt = conn
                .prepare(
                    "SELECT id, project_id, title, named, cwd, worktree, last_provider, last_model,
                            last_reasoning_effort, last_fast_mode, preview, pinned, archived, created_at, updated_at,
                            routing_enabled, default_provider, default_model, default_reasoning_effort, default_fast_mode,
                            routing_mode, routing_group_id
                     FROM conversations WHERE orchestration_worker = 0 AND project_id = ?1 AND archived = 0
                     ORDER BY pinned DESC, updated_at DESC",
                )
                .map_err(|_| DB_ERROR)?;
            let rows = stmt.query_map([pid], row_to_conversation).map_err(|_| DB_ERROR)?;
            conversations.extend(rows.filter_map(Result::ok));
        }
        (None, true) => {
            let mut stmt = conn
                .prepare(
                    "SELECT id, project_id, title, named, cwd, worktree, last_provider, last_model,
                            last_reasoning_effort, last_fast_mode, preview, pinned, archived, created_at, updated_at,
                            routing_enabled, default_provider, default_model, default_reasoning_effort, default_fast_mode,
                            routing_mode, routing_group_id
                     FROM conversations WHERE orchestration_worker = 0
                     ORDER BY pinned DESC, updated_at DESC",
                )
                .map_err(|_| DB_ERROR)?;
            let rows = stmt.query_map([], row_to_conversation).map_err(|_| DB_ERROR)?;
            conversations.extend(rows.filter_map(Result::ok));
        }
        (None, false) => {
            let mut stmt = conn
                .prepare(
                    "SELECT id, project_id, title, named, cwd, worktree, last_provider, last_model,
                            last_reasoning_effort, last_fast_mode, preview, pinned, archived, created_at, updated_at,
                            routing_enabled, default_provider, default_model, default_reasoning_effort, default_fast_mode,
                            routing_mode, routing_group_id
                     FROM conversations WHERE orchestration_worker = 0 AND archived = 0
                     ORDER BY pinned DESC, updated_at DESC",
                )
                .map_err(|_| DB_ERROR)?;
            let rows = stmt.query_map([], row_to_conversation).map_err(|_| DB_ERROR)?;
            conversations.extend(rows.filter_map(Result::ok));
        }
    }

    for conv in &mut conversations {
        let mut providers = bindings_by_conv.remove(&conv.id).unwrap_or_default();
        if !providers.contains(&conv.last_provider) {
            providers.push(conv.last_provider);
        }
        conv.linked_providers = providers;
        conv.turn_count = turn_counts.get(&conv.id).copied().unwrap_or(0);
    }
    Ok(conversations)
}

fn load_conversation_record(
    conn: &Connection,
    conversation_id: &str,
) -> Result<Option<ConversationRecord>, String> {
    let Some(mut conversation) = conn
        .query_row(
            "SELECT id, project_id, title, named, cwd, worktree, last_provider, last_model,
                    last_reasoning_effort, last_fast_mode, preview, pinned, archived, created_at, updated_at,
                    routing_enabled, default_provider, default_model, default_reasoning_effort, default_fast_mode,
                    routing_mode, routing_group_id
             FROM conversations WHERE id = ?1",
            [conversation_id],
            row_to_conversation,
        )
        .optional()
        .map_err(|_| DB_ERROR)?
    else {
        return Ok(None);
    };
    let mut stmt = conn
        .prepare(
            "SELECT provider, session_id, last_seen_turn_seq, last_model, updated_at
             FROM conversation_bindings WHERE conversation_id = ?1 ORDER BY created_at ASC",
        )
        .map_err(|_| DB_ERROR)?;
    let mut bindings = BTreeMap::new();
    let mut linked_providers = Vec::new();
    let rows = stmt
        .query_map([conversation_id], |row| {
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
            if !linked_providers.contains(&provider) {
                linked_providers.push(provider);
            }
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
    if !linked_providers.contains(&conversation.last_provider) {
        linked_providers.push(conversation.last_provider);
    }
    conversation.linked_providers = linked_providers;
    let (turn_count, latest_turn_seq): (i64, i64) = conn
        .query_row(
            "SELECT COUNT(*), COALESCE(MAX(turn_seq), 0) FROM conversation_turns WHERE conversation_id = ?1",
            [conversation_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap_or((0, 0));
    conversation.turn_count = turn_count;
    Ok(Some(ConversationRecord {
        conversation,
        bindings,
        latest_turn_seq,
    }))
}

fn row_to_conversation(row: &rusqlite::Row<'_>) -> rusqlite::Result<NaroConversation> {
    let provider_str: String = row.get(6)?;
    let last_provider = parse_provider(&provider_str).unwrap_or(Provider::Codex);
    let fast_mode: Option<i64> = row.get(9)?;
    let routing_enabled = row.get::<_, i64>(15).unwrap_or(0) != 0;
    let default_provider = row
        .get::<_, Option<String>>(16)
        .ok()
        .flatten()
        .and_then(|value| parse_provider(&value));
    let default_model: Option<String> = row.get(17).ok().flatten();
    let default_reasoning_effort: Option<String> = row.get(18).ok().flatten();
    let default_fast_mode: Option<bool> = row.get::<_, Option<i64>>(19).ok().flatten().map(|v| v != 0);
    let raw_mode = row
        .get::<_, Option<String>>(20)
        .ok()
        .flatten()
        .unwrap_or_else(|| "inherit".into());
    let mut routing_mode = crate::routing::SessionRoutingMode::parse(&raw_mode);
    let routing_group_id: Option<String> = row
        .get::<_, Option<String>>(21)
        .ok()
        .flatten()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    if routing_mode == crate::routing::SessionRoutingMode::Inherit && routing_enabled {
        routing_mode = crate::routing::SessionRoutingMode::Group;
    }
    Ok(NaroConversation {
        id: row.get(0)?,
        project_id: row.get(1)?,
        title: row.get(2)?,
        named: row.get::<_, i64>(3)? != 0,
        cwd: PathBuf::from(row.get::<_, String>(4)?),
        worktree: row.get(5)?,
        last_provider,
        linked_providers: Vec::new(),
        last_model: row.get(7)?,
        last_reasoning_effort: row.get(8)?,
        last_fast_mode: fast_mode.map(|v| v != 0),
        routing_enabled,
        routing_mode,
        routing_group_id,
        default_provider,
        default_model,
        default_reasoning_effort,
        default_fast_mode,
        preview: row.get(10)?,
        pinned: row.get::<_, i64>(11)? != 0,
        archived: row.get::<_, i64>(12)? != 0,
        turn_count: 0,
        created_at: row.get(13)?,
        updated_at: row.get(14)?,
    })
}

fn load_turns(conn: &Connection, conversation_id: &str) -> Result<Vec<StoredTurn>, String> {
    let mut stmt = conn
        .prepare(
            "SELECT turn_seq, provider, native_session_id, model, client_message_id,
                    user_text, user_local_files_json, user_attachments_json,
                    assistant_text, assistant_work_json, routing_json, status, error, created_at, user_references_json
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
                row.get::<_, Option<String>>(10)?,
                row.get::<_, String>(11)?,
                row.get::<_, Option<String>>(12)?,
                row.get::<_, i64>(13)?,
                row.get::<_, String>(14)?,
            ))
        })
        .map_err(|_| DB_ERROR)?;
    let mut turns = Vec::new();
    for row in rows.filter_map(Result::ok) {
        let Some(provider) = parse_provider(&row.1) else {
            continue;
        };
        let routing = row
            .10
            .as_deref()
            .and_then(|json| serde_json::from_str(json).ok());
        turns.push(StoredTurn {
            turn_seq: row.0,
            provider,
            native_session_id: row.2,
            model: row.3,
            client_message_id: row.4,
            user_text: row.5,
            conversation_references: serde_json::from_str(&row.14).unwrap_or_default(),
            user_local_files: serde_json::from_str(&row.6).unwrap_or_default(),
            user_attachments: serde_json::from_str(&row.7).unwrap_or_default(),
            assistant_text: row.8,
            assistant_work: serde_json::from_str(&row.9).unwrap_or_default(),
            routing,
            status: row.11,
            error: row.12,
            created_at: row.13,
        });
    }
    Ok(turns)
}

fn extract_baseline_turns(
    attachment_dir: Option<&Path>,
    provider: Provider,
    native_session_id: &str,
    default_model: Option<&str>,
    transcript: &Transcript,
) -> Vec<StoredTurn> {
    let mut turns = Vec::new();
    let mut index = 0;
    while index < transcript.messages.len() {
        let seq = (turns.len() + 1) as i64;
        let current = &transcript.messages[index];
        if current.role == Role::User {
            let saved_attachments = save_user_attachments(attachment_dir, seq, &current.attachments);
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
                provider: current.provider.unwrap_or(provider),
                native_session_id: native_session_id.to_owned(),
                model,
                client_message_id: None,
                user_text: engine::strip_handoff_preamble(&current.text).to_owned(),
                conversation_references: Vec::new(),
                user_local_files: current.local_files.clone(),
                user_attachments: saved_attachments,
                assistant_text,
                assistant_work,
                routing: None,
                status: "completed".into(),
                error: None,
                created_at: 0,
            });
        } else {
            turns.push(StoredTurn {
                turn_seq: seq,
                provider: current.provider.unwrap_or(provider),
                native_session_id: native_session_id.to_owned(),
                model: current.model.clone(),
                client_message_id: None,
                user_text: String::new(),
                conversation_references: Vec::new(),
                user_local_files: Vec::new(),
                user_attachments: Vec::new(),
                assistant_text: current.text.clone(),
                assistant_work: current.work.clone(),
                routing: None,
                status: "completed".into(),
                error: None,
                created_at: 0,
            });
            index += 1;
        }
    }
    if !turns.iter().any(|turn| turn.model.is_some())
        && let Some(turn) = turns.last_mut()
    {
        turn.model = transcript
            .model
            .clone()
            .or_else(|| default_model.map(str::to_owned));
    }
    turns
}

fn save_image_attachments(
    dir: Option<&Path>,
    file_prefix: &str,
    images: &[ImageAttachment],
) -> Vec<StoredAttachment> {
    if images.is_empty() {
        return Vec::new();
    }
    let Some(dir) = dir else {
        return Vec::new();
    };
    if fs::create_dir_all(dir).is_err() {
        return Vec::new();
    }
    let mut saved = Vec::with_capacity(images.len());
    for (idx, image) in images.iter().enumerate() {
        let file = format!("{file_prefix}-{idx}.png");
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
    dir: Option<&Path>,
    turn_seq: i64,
    attachments: &[UserAttachment],
) -> Vec<StoredAttachment> {
    if attachments.is_empty() {
        return Vec::new();
    }
    let Some(dir) = dir else {
        return Vec::new();
    };
    if fs::create_dir_all(dir).is_err() {
        return Vec::new();
    }
    let mut saved = Vec::new();
    for (idx, attachment) in attachments.iter().enumerate() {
        let bytes = match &attachment.image {
            Some(HistoryImage::Local(path)) => fs::read(path).ok(),
            Some(HistoryImage::Inline(inline)) => {
                inline.decode().ok().map(|image| image.png_bytes().to_vec())
            }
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

fn extract_snippet(text: &str, needle_lower: &str) -> Option<String> {
    if text.is_empty() || needle_lower.is_empty() {
        return None;
    }
    let lower = text.to_lowercase();
    let match_pos = lower.find(needle_lower)?;
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    // Map byte offset in lowercased text approximately back to char index.
    let match_char_idx = lower[..match_pos].chars().count();
    let needle_chars = needle_lower.chars().count();
    let start_char = match_char_idx.saturating_sub(36);
    let end_char = (match_char_idx + needle_chars + 64).min(chars.len());
    let start_byte = chars.get(start_char).map_or(0, |(b, _)| *b);
    let end_byte = chars.get(end_char).map_or(text.len(), |(b, _)| *b);
    let slice = text[start_byte..end_byte]
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut out = String::new();
    if start_char > 0 {
        out.push('…');
    }
    out.push_str(&slice);
    if end_char < chars.len() {
        out.push('…');
    }
    Some(out)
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

    out.truncate(engine::cut(&out, HANDOFF_SUMMARY_BYTES).len());
    let excerpt = build_turn_excerpt(turns, 4);
    if !excerpt.is_empty() {
        out.push_str("\n最近对话摘录：\n");
        out.push_str(&excerpt);
    }
    out
}

fn format_delta_handoff(record: &ConversationRecord, delta: &[StoredTurn]) -> String {
    let mut out = String::new();
    out.push_str("[Naro 跨引擎进展同步]\n");
    out.push_str("你上次参与本对话后，Naro 在同一工作目录继续推进了以下进展，请结合原有上下文处理用户接下来的消息。\n\n");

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

    out.push_str(&format!(
        "- 对话标题：{}\n",
        engine::short(&record.conversation.title, 120)
    ));
    out.push_str(&format!("- 期间参与引擎：{}\n", engines.join("、")));
    out.push_str(&format!("- 新增用户要求：{constraints}\n"));
    out.push_str(&format!("- 关键改动：{changes}\n"));
    out.push_str(&format!("- 实际验证结果：{verification}\n"));
    out.push_str(&format!("- 当前未完成事项：{unfinished}\n"));

    out.truncate(engine::cut(&out, HANDOFF_SUMMARY_BYTES).len());
    let excerpt = build_turn_excerpt(delta, 4);
    if !excerpt.is_empty() {
        out.push_str("\n期间对话摘录：\n");
        out.push_str(&excerpt);
    }
    out
}

fn build_task_goal(record: &ConversationRecord, turns: &[StoredTurn]) -> String {
    let first_user = turns
        .iter()
        .find(|turn| !turn.user_text.trim().is_empty())
        .map(|turn| engine::short(turn.user_text.trim(), 240));
    match (record.conversation.title.trim(), first_user) {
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
                items.push(format!(
                    "{}（{}）",
                    engine::short(&step.step, 120),
                    step.status
                ));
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
                engine::cut(turn.user_text.trim(), 1_500)
            ));
        }
        if !turn.conversation_references.is_empty() {
            lines.push(format!(
                "[Turn {}] 用户引用了会话：{}",
                turn.turn_seq,
                serde_json::json!(turn.conversation_references)
            ));
        }
        if !turn.assistant_text.trim().is_empty() {
            lines.push(format!(
                "[Turn {} · {}{}] 助手：{}",
                turn.turn_seq,
                turn.provider.label(),
                model,
                engine::cut(turn.assistant_text.trim(), 3_000)
            ));
        }
    }
    lines.join("\n")
}

pub(crate) fn apply_handoff_to_prompt(handoff: Option<&str>, prompt: &str) -> String {
    match handoff {
        Some(block) if !block.trim().is_empty() => {
            let block = block
                .trim_end()
                .replace(engine::HANDOFF_USER_MARKER, "\n\n［用户最新消息］\n");
            format!("{block}{}{prompt}", engine::HANDOFF_USER_MARKER)
        }
        _ => prompt.to_owned(),
    }
}
