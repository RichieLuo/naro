//! Relational SQLite persistence for Naro Orchestration.
use super::model::*;
use crate::engine::Provider;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;
use std::path::Path;

pub struct Store {
    conn: Connection,
}

fn provider_str(p: Provider) -> &'static str {
    match p {
        Provider::Codex => "codex",
        Provider::Claude => "claude",
        Provider::Antigravity => "antigravity",
        Provider::Grok => "grok",
        Provider::DeepSeek => "deepseek",
    }
}

fn parse_provider(s: &str) -> Provider {
    match s {
        "claude" => Provider::Claude,
        "antigravity" => Provider::Antigravity,
        "grok" => Provider::Grok,
        "deepseek" => Provider::DeepSeek,
        _ => Provider::Codex,
    }
}

pub fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl Store {
    pub fn open(dir: &Path) -> Result<Self, String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("无法创建编排数据目录：{e}"))?;
        let path = dir.join("orchestration.db");
        let conn = Connection::open(&path).map_err(|e| format!("无法打开编排数据库：{e}"))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA busy_timeout = 5000;
             CREATE TABLE IF NOT EXISTS settings (
               id INTEGER PRIMARY KEY CHECK (id = 1),
               payload TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS runs (
               id TEXT PRIMARY KEY,
               objective TEXT NOT NULL,
               coordinator_provider TEXT NOT NULL,
               coordinator_session_id TEXT,
               coordinator_run_id TEXT,
               coordinator_model TEXT,
               coordinator_reasoning_effort TEXT,
               coordinator_permission_mode TEXT,
               cwd TEXT NOT NULL,
               status TEXT NOT NULL,
               revision INTEGER NOT NULL DEFAULT 1,
               consumer_generation INTEGER NOT NULL DEFAULT 0,
               origin_client_id TEXT,
               created_at INTEGER NOT NULL,
               updated_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_runs_coord ON runs(coordinator_provider, coordinator_session_id);
             CREATE TABLE IF NOT EXISTS tasks (
               id TEXT PRIMARY KEY,
               run_id TEXT NOT NULL,
               parent_task_id TEXT,
               title TEXT NOT NULL,
               spec TEXT NOT NULL,
               deps_json TEXT NOT NULL DEFAULT '[]',
               status TEXT NOT NULL,
               result_summary TEXT,
               created_at INTEGER NOT NULL,
               completed_at INTEGER
             );
             CREATE INDEX IF NOT EXISTS idx_tasks_run ON tasks(run_id, status);
             CREATE TABLE IF NOT EXISTS dispatches (
               id TEXT PRIMARY KEY,
               run_id TEXT NOT NULL,
               task_id TEXT NOT NULL,
               title TEXT NOT NULL,
               spec TEXT NOT NULL,
               provider TEXT NOT NULL,
               model TEXT,
               reasoning_effort TEXT,
               permission_mode TEXT,
               worktree_mode TEXT NOT NULL DEFAULT 'current',
               worktree_path TEXT,
               worktree_branch TEXT,
               base_commit TEXT,
               worker_session_id TEXT,
               worker_run_id TEXT,
               status TEXT NOT NULL,
               outcome TEXT,
               summary TEXT NOT NULL DEFAULT '',
               files_modified_json TEXT NOT NULL DEFAULT '[]',
               output TEXT NOT NULL DEFAULT '',
               error TEXT,
               reported_model TEXT,
               progress_note TEXT,
               progress_updated_at INTEGER,
               approval_json TEXT,
               question_json TEXT,
               retry_of_dispatch_id TEXT,
               failure_count INTEGER NOT NULL DEFAULT 0,
               depth INTEGER NOT NULL DEFAULT 1,
               keep_open INTEGER NOT NULL DEFAULT 0,
               cleared INTEGER NOT NULL DEFAULT 0,
               origin_client_id TEXT,
               created_at INTEGER NOT NULL,
               updated_at INTEGER NOT NULL,
               ended_at INTEGER
             );
             CREATE INDEX IF NOT EXISTS idx_dispatches_run ON dispatches(run_id, created_at);
             CREATE INDEX IF NOT EXISTS idx_dispatches_session ON dispatches(provider, worker_session_id);
             CREATE TABLE IF NOT EXISTS messages (
               id TEXT PRIMARY KEY,
               run_id TEXT NOT NULL,
               from_actor TEXT NOT NULL,
               to_actor TEXT NOT NULL,
               msg_type TEXT NOT NULL,
               subject TEXT NOT NULL,
               body TEXT NOT NULL,
               thread_id TEXT,
               delivered_at INTEGER,
               read_at INTEGER,
               created_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_messages_run_to ON messages(run_id, to_actor, delivered_at);
             CREATE TABLE IF NOT EXISTS questions (
               message_id TEXT PRIMARY KEY,
               run_id TEXT NOT NULL,
               dispatch_id TEXT NOT NULL,
               question TEXT NOT NULL,
               status TEXT NOT NULL,
               answer_body TEXT,
               created_at INTEGER NOT NULL,
               answered_at INTEGER
             );
             CREATE TABLE IF NOT EXISTS mutation_receipts (
               request_id TEXT PRIMARY KEY,
               method TEXT NOT NULL,
               payload_hash TEXT NOT NULL,
               receipt_json TEXT NOT NULL,
               created_at INTEGER NOT NULL
             );",
        )
        .map_err(|e| format!("无法初始化编排数据库表：{e}"))?;
        let mut store = Self { conn };
        store.reconcile_on_startup()?;
        Ok(store)
    }

    fn reconcile_on_startup(&mut self) -> Result<(), String> {
        let ts = now_unix();
        // Any dispatch left starting/running across an app restart is marked stopped so UI never hangs.
        self.conn
            .execute(
                "UPDATE dispatches
                 SET status = 'stopped', outcome = COALESCE(outcome, 'stopped'),
                     error = COALESCE(error, 'Naro 重启，任务已中断'),
                     approval_json = NULL, question_json = NULL,
                     ended_at = COALESCE(ended_at, ?1), updated_at = ?1
                 WHERE status IN ('starting', 'running', 'waiting_approval', 'waiting_user')",
                params![ts],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn load_settings(&self) -> OrchestrationSettings {
        self.conn
            .query_row("SELECT payload FROM settings WHERE id = 1", [], |row| {
                row.get::<_, String>(0)
            })
            .optional()
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save_settings(&self, settings: &OrchestrationSettings) -> Result<(), String> {
        let payload = serde_json::to_string(settings).map_err(|e| e.to_string())?;
        self.conn
            .execute(
                "INSERT INTO settings(id, payload) VALUES(1, ?1)
                 ON CONFLICT(id) DO UPDATE SET payload = excluded.payload",
                params![payload],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn check_receipt(
        &self,
        request_id: &str,
        method: &str,
        payload_hash: &str,
    ) -> Result<Option<Value>, String> {
        if request_id.is_empty() {
            return Ok(None);
        }
        let row: Option<(String, String, String)> = self
            .conn
            .query_row(
                "SELECT method, payload_hash, receipt_json FROM mutation_receipts WHERE request_id = ?1",
                params![request_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if let Some((prev_method, prev_hash, receipt_json)) = row {
            if prev_method != method || prev_hash != payload_hash {
                return Err("request_id 已用于不同请求，拒绝重复执行".into());
            }
            let val: Value = serde_json::from_str(&receipt_json).map_err(|e| e.to_string())?;
            return Ok(Some(val));
        }
        Ok(None)
    }

    pub fn save_receipt(
        &self,
        request_id: &str,
        method: &str,
        payload_hash: &str,
        receipt: &Value,
    ) -> Result<(), String> {
        if request_id.is_empty() {
            return Ok(());
        }
        let receipt_json = serde_json::to_string(receipt).map_err(|e| e.to_string())?;
        self.conn
            .execute(
                "INSERT OR REPLACE INTO mutation_receipts(request_id, method, payload_hash, receipt_json, created_at)
                 VALUES(?1, ?2, ?3, ?4, ?5)",
                params![request_id, method, payload_hash, receipt_json, now_unix()],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn upsert_run(&self, run: &OrchestrationRun) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO runs(
                    id, objective, coordinator_provider, coordinator_session_id,
                    coordinator_run_id, coordinator_model, coordinator_reasoning_effort,
                    coordinator_permission_mode, cwd, status, revision,
                    consumer_generation, origin_client_id, created_at, updated_at
                 ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)
                 ON CONFLICT(id) DO UPDATE SET
                    objective = excluded.objective,
                    coordinator_session_id = excluded.coordinator_session_id,
                    coordinator_run_id = excluded.coordinator_run_id,
                    coordinator_model = excluded.coordinator_model,
                    coordinator_reasoning_effort = excluded.coordinator_reasoning_effort,
                    coordinator_permission_mode = excluded.coordinator_permission_mode,
                    cwd = excluded.cwd,
                    status = excluded.status,
                    revision = excluded.revision,
                    consumer_generation = excluded.consumer_generation,
                    updated_at = excluded.updated_at",
                params![
                    run.id,
                    run.objective,
                    provider_str(run.coordinator_provider),
                    run.coordinator_session_id,
                    run.coordinator_run_id,
                    run.coordinator_model,
                    run.coordinator_reasoning_effort,
                    run.coordinator_permission_mode,
                    run.cwd,
                    run.status,
                    run.revision as i64,
                    run.consumer_generation as i64,
                    run.origin_client_id,
                    run.created_at,
                    run.updated_at,
                ],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn get_run(&self, id: &str) -> Result<Option<OrchestrationRun>, String> {
        self.conn
            .query_row(
                "SELECT id, objective, coordinator_provider, coordinator_session_id,
                        coordinator_run_id, coordinator_model, coordinator_reasoning_effort,
                        coordinator_permission_mode, cwd, status, revision,
                        consumer_generation, origin_client_id, created_at, updated_at
                 FROM runs WHERE id = ?1",
                params![id],
                row_to_run,
            )
            .optional()
            .map_err(|e| e.to_string())
    }

    pub fn find_run_by_coordinator(
        &self,
        provider: Provider,
        session_id: &str,
    ) -> Result<Option<OrchestrationRun>, String> {
        self.conn
            .query_row(
                "SELECT id, objective, coordinator_provider, coordinator_session_id,
                        coordinator_run_id, coordinator_model, coordinator_reasoning_effort,
                        coordinator_permission_mode, cwd, status, revision,
                        consumer_generation, origin_client_id, created_at, updated_at
                 FROM runs
                 WHERE coordinator_provider = ?1 AND coordinator_session_id = ?2
                 ORDER BY updated_at DESC LIMIT 1",
                params![provider_str(provider), session_id],
                row_to_run,
            )
            .optional()
            .map_err(|e| e.to_string())
    }

    pub fn list_runs(&self, limit: usize) -> Result<Vec<OrchestrationRun>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, objective, coordinator_provider, coordinator_session_id,
                        coordinator_run_id, coordinator_model, coordinator_reasoning_effort,
                        coordinator_permission_mode, cwd, status, revision,
                        consumer_generation, origin_client_id, created_at, updated_at
                 FROM runs ORDER BY updated_at DESC LIMIT ?1",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![limit as i64], row_to_run)
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    pub fn bump_run_revision(&self, run_id: &str) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE runs SET revision = revision + 1, updated_at = ?2 WHERE id = ?1",
                params![run_id, now_unix()],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn upsert_task(&self, task: &TaskNode) -> Result<(), String> {
        let deps_json = serde_json::to_string(&task.deps).map_err(|e| e.to_string())?;
        self.conn
            .execute(
                "INSERT INTO tasks(id, run_id, parent_task_id, title, spec, deps_json, status, result_summary, created_at, completed_at)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)
                 ON CONFLICT(id) DO UPDATE SET
                    title = excluded.title,
                    spec = excluded.spec,
                    deps_json = excluded.deps_json,
                    status = excluded.status,
                    result_summary = excluded.result_summary,
                    completed_at = excluded.completed_at",
                params![
                    task.id,
                    task.run_id,
                    task.parent_task_id,
                    task.title,
                    task.spec,
                    deps_json,
                    task.status,
                    task.result_summary,
                    task.created_at,
                    task.completed_at,
                ],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn get_task(&self, id: &str) -> Result<Option<TaskNode>, String> {
        self.conn
            .query_row(
                "SELECT id, run_id, parent_task_id, title, spec, deps_json, status, result_summary, created_at, completed_at
                 FROM tasks WHERE id = ?1",
                params![id],
                row_to_task,
            )
            .optional()
            .map_err(|e| e.to_string())
    }

    pub fn list_tasks(&self, run_id: &str) -> Result<Vec<TaskNode>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, run_id, parent_task_id, title, spec, deps_json, status, result_summary, created_at, completed_at
                 FROM tasks WHERE run_id = ?1 ORDER BY created_at ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![run_id], row_to_task)
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    /// Unlock any `pending` tasks whose dependencies have all reached `completed`.
    pub fn unlock_ready_tasks(&self, run_id: &str) -> Result<Vec<TaskNode>, String> {
        let tasks = self.list_tasks(run_id)?;
        let completed: std::collections::HashSet<String> = tasks
            .iter()
            .filter(|t| t.status == "completed")
            .map(|t| t.id.clone())
            .collect();
        let mut unlocked = Vec::new();
        for mut task in tasks {
            if task.status == "pending"
                && task.deps.iter().all(|dep| completed.contains(dep))
            {
                task.status = "ready".into();
                self.upsert_task(&task)?;
                unlocked.push(task);
            }
        }
        Ok(unlocked)
    }

    pub fn upsert_dispatch(&self, d: &WorkerDispatch) -> Result<(), String> {
        let files_json = serde_json::to_string(&d.files_modified).map_err(|e| e.to_string())?;
        let approval_json = d
            .approval
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| e.to_string())?;
        let question_json = d
            .question
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| e.to_string())?;
        self.conn
            .execute(
                "INSERT INTO dispatches(
                    id, run_id, task_id, title, spec, provider, model, reasoning_effort,
                    permission_mode, worktree_mode, worktree_path, worktree_branch, base_commit,
                    worker_session_id, worker_run_id, status, outcome, summary, files_modified_json,
                    output, error, reported_model, progress_note, progress_updated_at,
                    approval_json, question_json, retry_of_dispatch_id, failure_count, depth,
                    keep_open, cleared, origin_client_id, created_at, updated_at, ended_at
                 ) VALUES(
                    ?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,
                    ?20,?21,?22,?23,?24,?25,?26,?27,?28,?29,?30,?31,?32,?33,?34,?35
                 )
                 ON CONFLICT(id) DO UPDATE SET
                    title = excluded.title,
                    worktree_path = excluded.worktree_path,
                    worktree_branch = excluded.worktree_branch,
                    base_commit = excluded.base_commit,
                    worker_session_id = excluded.worker_session_id,
                    worker_run_id = excluded.worker_run_id,
                    status = excluded.status,
                    outcome = excluded.outcome,
                    summary = excluded.summary,
                    files_modified_json = excluded.files_modified_json,
                    output = excluded.output,
                    error = excluded.error,
                    reported_model = excluded.reported_model,
                    progress_note = excluded.progress_note,
                    progress_updated_at = excluded.progress_updated_at,
                    approval_json = excluded.approval_json,
                    question_json = excluded.question_json,
                    failure_count = excluded.failure_count,
                    keep_open = excluded.keep_open,
                    cleared = excluded.cleared,
                    updated_at = excluded.updated_at,
                    ended_at = excluded.ended_at",
                params![
                    d.id,
                    d.run_id,
                    d.task_id,
                    d.title,
                    d.spec,
                    provider_str(d.provider),
                    d.model,
                    d.reasoning_effort,
                    d.permission_mode,
                    d.worktree_mode,
                    d.worktree_path,
                    d.worktree_branch,
                    d.base_commit,
                    d.worker_session_id,
                    d.worker_run_id,
                    d.status,
                    d.outcome,
                    d.summary,
                    files_json,
                    d.output,
                    d.error,
                    d.reported_model,
                    d.progress_note,
                    d.progress_updated_at,
                    approval_json,
                    question_json,
                    d.retry_of_dispatch_id,
                    d.failure_count as i64,
                    d.depth as i64,
                    i64::from(d.keep_open),
                    i64::from(d.cleared),
                    d.origin_client_id,
                    d.created_at,
                    d.updated_at,
                    d.ended_at,
                ],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn get_dispatch(&self, id: &str) -> Result<Option<WorkerDispatch>, String> {
        self.conn
            .query_row(
                "SELECT id, run_id, task_id, title, spec, provider, model, reasoning_effort,
                        permission_mode, worktree_mode, worktree_path, worktree_branch, base_commit,
                        worker_session_id, worker_run_id, status, outcome, summary, files_modified_json,
                        output, error, reported_model, progress_note, progress_updated_at,
                        approval_json, question_json, retry_of_dispatch_id, failure_count, depth,
                        keep_open, cleared, origin_client_id, created_at, updated_at, ended_at
                 FROM dispatches WHERE id = ?1",
                params![id],
                row_to_dispatch,
            )
            .optional()
            .map_err(|e| e.to_string())
    }

    pub fn list_dispatches(&self, run_id: &str) -> Result<Vec<WorkerDispatch>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, run_id, task_id, title, spec, provider, model, reasoning_effort,
                        permission_mode, worktree_mode, worktree_path, worktree_branch, base_commit,
                        worker_session_id, worker_run_id, status, outcome, summary, files_modified_json,
                        output, error, reported_model, progress_note, progress_updated_at,
                        approval_json, question_json, retry_of_dispatch_id, failure_count, depth,
                        keep_open, cleared, origin_client_id, created_at, updated_at, ended_at
                 FROM dispatches WHERE run_id = ?1 ORDER BY created_at ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![run_id], row_to_dispatch)
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    pub fn find_dispatch_by_session(
        &self,
        provider: Provider,
        session_id: &str,
    ) -> Result<Option<WorkerDispatch>, String> {
        self.conn
            .query_row(
                "SELECT id, run_id, task_id, title, spec, provider, model, reasoning_effort,
                        permission_mode, worktree_mode, worktree_path, worktree_branch, base_commit,
                        worker_session_id, worker_run_id, status, outcome, summary, files_modified_json,
                        output, error, reported_model, progress_note, progress_updated_at,
                        approval_json, question_json, retry_of_dispatch_id, failure_count, depth,
                        keep_open, cleared, origin_client_id, created_at, updated_at, ended_at
                 FROM dispatches
                 WHERE provider = ?1 AND worker_session_id = ?2
                 ORDER BY updated_at DESC LIMIT 1",
                params![provider_str(provider), session_id],
                row_to_dispatch,
            )
            .optional()
            .map_err(|e| e.to_string())
    }

    pub fn owns_run(&self, run_id: &str) -> bool {
        self.conn
            .query_row(
                "SELECT 1 FROM dispatches WHERE worker_run_id = ?1 LIMIT 1",
                params![run_id],
                |_| Ok(()),
            )
            .optional()
            .ok()
            .flatten()
            .is_some()
    }

    pub fn owns_session(&self, provider: Provider, session_id: &str) -> bool {
        self.conn
            .query_row(
                "SELECT 1 FROM dispatches WHERE provider = ?1 AND worker_session_id = ?2 LIMIT 1",
                params![provider_str(provider), session_id],
                |_| Ok(()),
            )
            .optional()
            .ok()
            .flatten()
            .is_some()
    }

    pub fn insert_message(&self, msg: &MailMessage) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO messages(id, run_id, from_actor, to_actor, msg_type, subject, body, thread_id, delivered_at, read_at, created_at)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
                params![
                    msg.id,
                    msg.run_id,
                    msg.from_actor,
                    msg.to_actor,
                    msg.msg_type,
                    msg.subject,
                    msg.body,
                    msg.thread_id,
                    msg.delivered_at,
                    msg.read_at,
                    msg.created_at,
                ],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn list_messages(&self, run_id: &str, limit: usize) -> Result<Vec<MailMessage>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, run_id, from_actor, to_actor, msg_type, subject, body, thread_id, delivered_at, read_at, created_at
                 FROM messages WHERE run_id = ?1 ORDER BY created_at DESC LIMIT ?2",
            )
            .map_err(|e| e.to_string())?;
        let mut rows: Vec<MailMessage> = stmt
            .query_map(params![run_id, limit as i64], row_to_message)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        rows.reverse();
        Ok(rows)
    }

    pub fn undelivered_coordinator_messages(&self) -> Result<Vec<MailMessage>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, run_id, from_actor, to_actor, msg_type, subject, body, thread_id, delivered_at, read_at, created_at
                 FROM messages
                 WHERE to_actor = 'coordinator'
                   AND delivered_at IS NULL
                   AND msg_type IN ('worker_done', 'question', 'escalation')
                 ORDER BY created_at ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], row_to_message)
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    pub fn mark_messages_delivered(&self, ids: &[String]) -> Result<(), String> {
        let ts = now_unix();
        for id in ids {
            self.conn
                .execute(
                    "UPDATE messages SET delivered_at = ?2, read_at = COALESCE(read_at, ?2) WHERE id = ?1",
                    params![id, ts],
                )
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub fn upsert_question(&self, q: &PendingQuestion) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO questions(message_id, run_id, dispatch_id, question, status, answer_body, created_at, answered_at)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
                 ON CONFLICT(message_id) DO UPDATE SET
                    status = excluded.status,
                    answer_body = excluded.answer_body,
                    answered_at = excluded.answered_at",
                params![
                    q.message_id,
                    q.run_id,
                    q.dispatch_id,
                    q.question,
                    q.status,
                    q.answer_body,
                    q.created_at,
                    q.answered_at,
                ],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn get_question(&self, message_id: &str) -> Result<Option<PendingQuestion>, String> {
        self.conn
            .query_row(
                "SELECT message_id, run_id, dispatch_id, question, status, answer_body, created_at, answered_at
                 FROM questions WHERE message_id = ?1",
                params![message_id],
                row_to_question,
            )
            .optional()
            .map_err(|e| e.to_string())
    }

    pub fn list_questions(&self, run_id: &str) -> Result<Vec<PendingQuestion>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT message_id, run_id, dispatch_id, question, status, answer_body, created_at, answered_at
                 FROM questions WHERE run_id = ?1 ORDER BY created_at ASC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![run_id], row_to_question)
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    pub fn snapshot(&self, run_id: &str) -> Result<Option<RunSnapshot>, String> {
        let Some(run) = self.get_run(run_id)? else {
            return Ok(None);
        };
        let tasks = self.list_tasks(run_id)?;
        let dispatches = self.list_dispatches(run_id)?;
        let messages = self.list_messages(run_id, 60)?;
        let pending_questions = self
            .list_questions(run_id)?
            .into_iter()
            .filter(|q| q.status == "pending")
            .collect();
        Ok(Some(RunSnapshot {
            run,
            tasks,
            dispatches,
            messages,
            pending_questions,
        }))
    }

    pub fn list_snapshots(&self, limit: usize) -> Result<Vec<RunSnapshot>, String> {
        let runs = self.list_runs(limit)?;
        let mut out = Vec::with_capacity(runs.len());
        for run in runs {
            let tasks = self.list_tasks(&run.id)?;
            let dispatches = self.list_dispatches(&run.id)?;
            let messages = self.list_messages(&run.id, 40)?;
            let pending_questions = self
                .list_questions(&run.id)?
                .into_iter()
                .filter(|q| q.status == "pending")
                .collect();
            out.push(RunSnapshot {
                run,
                tasks,
                dispatches,
                messages,
                pending_questions,
            });
        }
        Ok(out)
    }
}

fn row_to_run(r: &rusqlite::Row<'_>) -> rusqlite::Result<OrchestrationRun> {
    Ok(OrchestrationRun {
        id: r.get(0)?,
        objective: r.get(1)?,
        coordinator_provider: parse_provider(&r.get::<_, String>(2)?),
        coordinator_session_id: r.get(3)?,
        coordinator_run_id: r.get(4)?,
        coordinator_model: r.get(5)?,
        coordinator_reasoning_effort: r.get(6)?,
        coordinator_permission_mode: r.get(7)?,
        cwd: r.get(8)?,
        status: r.get(9)?,
        revision: r.get::<_, i64>(10)? as u64,
        consumer_generation: r.get::<_, i64>(11)? as u64,
        origin_client_id: r.get(12)?,
        created_at: r.get(13)?,
        updated_at: r.get(14)?,
    })
}

fn row_to_task(r: &rusqlite::Row<'_>) -> rusqlite::Result<TaskNode> {
    let deps_json: String = r.get(5)?;
    let deps: Vec<String> = serde_json::from_str(&deps_json).unwrap_or_default();
    Ok(TaskNode {
        id: r.get(0)?,
        run_id: r.get(1)?,
        parent_task_id: r.get(2)?,
        title: r.get(3)?,
        spec: r.get(4)?,
        deps,
        status: r.get(6)?,
        result_summary: r.get(7)?,
        created_at: r.get(8)?,
        completed_at: r.get(9)?,
    })
}

fn row_to_dispatch(r: &rusqlite::Row<'_>) -> rusqlite::Result<WorkerDispatch> {
    let files_json: String = r.get(18)?;
    let approval_json: Option<String> = r.get(24)?;
    let question_json: Option<String> = r.get(25)?;
    Ok(WorkerDispatch {
        id: r.get(0)?,
        run_id: r.get(1)?,
        task_id: r.get(2)?,
        title: r.get(3)?,
        spec: r.get(4)?,
        provider: parse_provider(&r.get::<_, String>(5)?),
        model: r.get(6)?,
        reasoning_effort: r.get(7)?,
        permission_mode: r.get(8)?,
        worktree_mode: r.get(9)?,
        worktree_path: r.get(10)?,
        worktree_branch: r.get(11)?,
        base_commit: r.get(12)?,
        worker_session_id: r.get(13)?,
        worker_run_id: r.get(14)?,
        status: r.get(15)?,
        outcome: r.get(16)?,
        summary: r.get(17)?,
        files_modified: serde_json::from_str(&files_json).unwrap_or_default(),
        output: r.get(19)?,
        error: r.get(20)?,
        reported_model: r.get(21)?,
        progress_note: r.get(22)?,
        progress_updated_at: r.get(23)?,
        approval: approval_json.and_then(|s| serde_json::from_str(&s).ok()),
        question: question_json.and_then(|s| serde_json::from_str(&s).ok()),
        retry_of_dispatch_id: r.get(26)?,
        failure_count: r.get::<_, i64>(27)? as u32,
        depth: r.get::<_, i64>(28)? as u32,
        keep_open: r.get::<_, i64>(29)? != 0,
        cleared: r.get::<_, i64>(30)? != 0,
        origin_client_id: r.get(31)?,
        created_at: r.get(32)?,
        updated_at: r.get(33)?,
        ended_at: r.get(34)?,
    })
}

fn row_to_message(r: &rusqlite::Row<'_>) -> rusqlite::Result<MailMessage> {
    Ok(MailMessage {
        id: r.get(0)?,
        run_id: r.get(1)?,
        from_actor: r.get(2)?,
        to_actor: r.get(3)?,
        msg_type: r.get(4)?,
        subject: r.get(5)?,
        body: r.get(6)?,
        thread_id: r.get(7)?,
        delivered_at: r.get(8)?,
        read_at: r.get(9)?,
        created_at: r.get(10)?,
    })
}

fn row_to_question(r: &rusqlite::Row<'_>) -> rusqlite::Result<PendingQuestion> {
    Ok(PendingQuestion {
        message_id: r.get(0)?,
        run_id: r.get(1)?,
        dispatch_id: r.get(2)?,
        question: r.get(3)?,
        status: r.get(4)?,
        answer_body: r.get(5)?,
        created_at: r.get(6)?,
        answered_at: r.get(7)?,
    })
}
