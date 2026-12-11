//! Public progress uses explicitly selected fields, never the private transcript DTO.
use super::{Service, Status};
use crate::{
    engine::{
        self, Provider,
        work::{RunOperation, StepKind},
    },
    routing::{
        ResolvedSessionRouting, RoutedTaskStatus, RoutingOutcome, RoutingRuleKind,
        SessionRoutingMode,
    },
};
use ring::rand::{SecureRandom, SystemRandom};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

const DB_ERROR: &str = "无法读取或保存任务分享";
const MAX_TITLE_CHARS: usize = 80;
const MAX_TURNS: usize = 40;
const MAX_TEXT_BYTES: usize = 12 * 1024;
const MAX_STEPS: usize = 100;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub(crate) struct ShareContent {
    #[serde(default)]
    pub user: bool,
    #[serde(default)]
    pub assistant: bool,
    #[serde(default)]
    pub routing: bool,
}

pub(crate) struct TaskShare {
    pub token: String,
    pub title: String,
    pub content: ShareContent,
}

#[derive(Serialize)]
pub(crate) struct PublicProgress {
    title: String,
    status: ProgressStatus,
    operation: Option<RunOperation>,
    content: ShareContent,
    steps: Vec<StepProgress>,
    turns: Vec<PublicTurn>,
    routing_visible: bool,
    routing_panel: Option<PublicRoutingPanel>,
    history_truncated: bool,
}

#[derive(Serialize)]
struct PublicRoutingPanel {
    mode: SessionRoutingMode,
    group: Option<PublicRoutingGroup>,
    default_provider: Provider,
    default_model: Option<String>,
    classifying: bool,
}

#[derive(Serialize)]
struct PublicRoutingGroup {
    name: String,
    rules: Vec<PublicRoutingRule>,
}

#[derive(Serialize)]
struct PublicRoutingRule {
    id: String,
    kind: RoutingRuleKind,
    label: String,
    provider: Provider,
    model: String,
}

#[derive(Default, Serialize)]
struct PublicTurn {
    user: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    assistant: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    assistant_html: Option<String>,
    routing: Option<PublicRouting>,
    running: bool,
    failed: bool,
}

impl PublicProgress {
    pub(crate) fn render_replies(&mut self, render: impl Fn(&str) -> String) {
        for turn in &mut self.turns {
            turn.assistant_html = turn
                .assistant
                .take()
                .filter(|text| !text.trim().is_empty())
                .map(|text| render(&text));
        }
    }
}

#[derive(Deserialize, Serialize)]
struct PublicRouting {
    outcome: RoutingOutcome,
    selected_provider: Provider,
    selected_model: Option<String>,
    default_provider: Option<Provider>,
    default_model: Option<String>,
    group_name: Option<String>,
    rule_id: Option<String>,
    rule_label: Option<String>,
    classifier_duration_ms: Option<u64>,
    #[serde(default)]
    tasks: Vec<PublicRoutedTask>,
}

impl PublicRouting {
    fn bound(mut self) -> Self {
        self.tasks.truncate(crate::routing::MAX_ROUTED_TASKS);
        for task in &mut self.tasks {
            task.task = limited(&task.task);
        }
        self
    }
}

#[derive(Deserialize, Serialize)]
struct PublicRoutedTask {
    task: String,
    provider: Provider,
    model: Option<String>,
    reported_model: Option<String>,
    outcome: Option<RoutingOutcome>,
    rule_id: Option<String>,
    rule_label: Option<String>,
    status: Option<RoutedTaskStatus>,
    #[serde(default)]
    depends_on: Vec<usize>,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum ProgressStatus {
    Idle,
    Running,
    Complete,
    Stopped,
    Failed,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum StepProgress {
    Pending,
    Running,
    Complete,
    Failed,
    Interrupted,
    Blocked,
}

#[derive(Default, Deserialize)]
struct StoredPlan {
    #[serde(default)]
    plan: Vec<StoredPlanStep>,
}

#[derive(Deserialize)]
struct StoredPlanStep {
    status: String,
}

#[derive(Default, Deserialize)]
struct StoredRouting {
    #[serde(default)]
    tasks: Vec<StoredRoutedTask>,
}

#[derive(Default, Deserialize)]
struct StoredAssistantWork {
    #[serde(default)]
    steps: Vec<StoredWorkStep>,
}

#[derive(Deserialize)]
struct StoredWorkStep {
    kind: StepKind,
    #[serde(default)]
    text: String,
}

#[derive(Deserialize)]
struct StoredRoutedTask {
    status: Option<RoutedTaskStatus>,
}

fn plan_status(status: &str) -> StepProgress {
    match status {
        "completed" => StepProgress::Complete,
        "inProgress" | "in_progress" => StepProgress::Running,
        _ => StepProgress::Pending,
    }
}

fn routed_status(status: Option<RoutedTaskStatus>) -> StepProgress {
    match status {
        None => StepProgress::Pending,
        Some(RoutedTaskStatus::Running) => StepProgress::Running,
        Some(RoutedTaskStatus::Complete) => StepProgress::Complete,
        Some(RoutedTaskStatus::Failed) => StepProgress::Failed,
        Some(RoutedTaskStatus::Interrupted) => StepProgress::Interrupted,
        Some(RoutedTaskStatus::Blocked) => StepProgress::Blocked,
    }
}

fn limited(text: &str) -> String {
    let head = engine::cut(text, MAX_TEXT_BYTES);
    if head.len() == text.len() {
        head.into()
    } else {
        format!("{head}\n…")
    }
}

impl From<&crate::routing::TurnRoutingDecision> for PublicRouting {
    fn from(route: &crate::routing::TurnRoutingDecision) -> Self {
        Self {
            outcome: route.outcome,
            selected_provider: route.selected_provider,
            selected_model: route.selected_model.clone(),
            default_provider: Some(route.default_provider),
            default_model: route.default_model.clone(),
            group_name: route.group_name.clone(),
            rule_id: route.rule_id.clone(),
            rule_label: route.rule_label.clone(),
            classifier_duration_ms: route.classifier_duration_ms,
            tasks: route
                .tasks
                .iter()
                .map(|task| PublicRoutedTask {
                    task: limited(&task.task),
                    provider: task.target.provider,
                    model: task.target.model.clone(),
                    reported_model: task.reported_model.clone(),
                    outcome: Some(task.target.outcome),
                    rule_id: task.target.rule_id.clone(),
                    rule_label: task.target.rule_label.clone(),
                    status: task.status,
                    depends_on: task.depends_on.clone(),
                })
                .collect(),
        }
    }
}

pub(crate) fn sanitize_share_title(title: &str) -> String {
    let cleaned = title
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect::<String>();
    let truncated: String = cleaned.trim().chars().take(MAX_TITLE_CHARS).collect();
    truncated.trim().to_owned()
}

fn resolved_share_title(share_title: String, conversation_title: &str) -> String {
    if matches!(
        share_title.trim(),
        "任务进度" | "Task progress" | "タスクの進捗"
    ) {
        let fallback = sanitize_share_title(conversation_title);
        if !fallback.is_empty() {
            return fallback;
        }
    }
    share_title
}

fn assistant_reply_with_notes<'a>(
    text: &str,
    steps: impl Iterator<Item = (StepKind, &'a str)>,
) -> String {
    let mut parts = steps
        .filter(|(kind, step_text)| *kind == StepKind::Note && !step_text.trim().is_empty())
        .map(|(_, step_text)| step_text.trim_matches(['\r', '\n']))
        .collect::<Vec<_>>();
    if !text.trim().is_empty() {
        parts.push(text.trim_matches(['\r', '\n']));
    }
    parts.join("\n\n")
}

pub(crate) fn valid_token(token: &str) -> bool {
    token.len() == 64
        && token
            .bytes()
            .all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

pub(crate) fn valid_title(title: &str) -> bool {
    let title = title.trim();
    !title.is_empty()
        && title.chars().count() <= MAX_TITLE_CHARS
        && !title.chars().any(char::is_control)
}

impl Service {
    pub(super) fn notify_task_share_change(&self) {
        self.0
            .task_share_changes
            .send_modify(|revision| *revision = revision.wrapping_add(1));
    }

    pub(crate) fn subscribe_task_share_changes(&self) -> tokio::sync::watch::Receiver<u64> {
        self.0.task_share_changes.subscribe()
    }

    pub(crate) fn task_share_conversation(&self, token: &str) -> Result<Option<String>, String> {
        self.db()?
            .as_ref()
            .unwrap()
            .query_row(
                "SELECT conversation_id FROM task_shares WHERE token = ?1",
                [token],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| DB_ERROR.into())
    }

    /// The outer Option indicates whether the conversation exists.
    pub(crate) fn task_share(&self, id: &str) -> Result<Option<Option<TaskShare>>, String> {
        self.db()?.as_ref().unwrap().query_row(
            "SELECT s.token, s.title, s.show_user, s.show_assistant, s.show_routing
             FROM conversations c LEFT JOIN task_shares s ON s.conversation_id = c.id WHERE c.id = ?1",
            [id],
            |row| row.get::<_, Option<String>>(0)?.map(|token| Ok(TaskShare {
                token, title: row.get(1)?,
                content: ShareContent { user: row.get(2)?, assistant: row.get(3)?, routing: row.get(4)? },
            })).transpose(),
        ).optional().map_err(|_| DB_ERROR.into())
    }

    pub(crate) fn enable_task_share(
        &self,
        id: &str,
        title: &str,
        content: ShareContent,
    ) -> Result<bool, String> {
        if !valid_title(title) {
            return Err("公开标题须为 1–80 个字符，且不能包含控制字符。".into());
        }
        let mut bytes = [0u8; 32];
        SystemRandom::new().fill(&mut bytes).map_err(|_| DB_ERROR)?;
        let token = bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let db = self.db()?;
        let conn = db.as_ref().unwrap();
        conn.execute(
            "INSERT INTO task_shares (conversation_id, token, title, show_user, show_assistant, show_routing)
             SELECT id, ?2, ?3, ?4, ?5, ?6 FROM conversations WHERE id = ?1
             ON CONFLICT(conversation_id) DO NOTHING",
            params![id, token, title.trim(), content.user, content.assistant, content.routing],
        ).map_err(|_| DB_ERROR)?;
        conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM task_shares WHERE conversation_id = ?1)",
            [id],
            |row| row.get(0),
        )
        .map_err(|_| DB_ERROR.into())
    }

    pub(crate) fn disable_task_share(&self, id: &str) -> Result<(), String> {
        self.db()?
            .as_ref()
            .unwrap()
            .execute("DELETE FROM task_shares WHERE conversation_id = ?1", [id])
            .map_err(|_| DB_ERROR)?;
        self.notify_task_share_change();
        Ok(())
    }

    pub(crate) fn public_task_progress(
        &self,
        token: &str,
    ) -> Result<Option<PublicProgress>, String> {
        if !valid_token(token) {
            return Ok(None);
        }
        let db = self.db()?;
        let conn = db.as_ref().unwrap();
        let share = conn.query_row(
            "SELECT s.conversation_id, s.title, s.show_user, s.show_assistant, s.show_routing,
                    c.routing_mode, c.routing_group_id, COALESCE(c.default_provider, c.last_provider),
                    COALESCE(c.default_model, c.last_model), c.title
             FROM task_shares s JOIN conversations c ON c.id = s.conversation_id WHERE s.token = ?1",
            [token],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?,
                ShareContent { user: row.get(2)?, assistant: row.get(3)?, routing: row.get(4)? },
                row.get::<_, String>(5)?, row.get::<_, Option<String>>(6)?,
                row.get::<_, String>(7)?, row.get::<_, Option<String>>(8)?,
                row.get::<_, String>(9)?)),
        ).optional().map_err(|_| DB_ERROR)?;
        let Some((
            id,
            title,
            content,
            routing_mode,
            routing_group,
            default_provider,
            default_model,
            conversation_title,
        )) = share
        else {
            return Ok(None);
        };
        let mut progress = PublicProgress {
            title: resolved_share_title(title, &conversation_title),
            content,
            status: ProgressStatus::Idle,
            operation: None,
            steps: Vec::new(),
            turns: Vec::new(),
            routing_visible: false,
            routing_panel: None,
            history_truncated: false,
        };
        let mut classifying = false;
        let latest = conn
            .query_row(
                "SELECT turn_seq, status, assistant_work_json, routing_json FROM conversation_turns
             WHERE conversation_id = ?1 ORDER BY turn_seq DESC LIMIT 1",
                [&id],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, Option<String>>(3)?,
                    ))
                },
            )
            .optional()
            .map_err(|_| DB_ERROR)?;
        let mut latest_seq = 0;
        if let Some((seq, status, plan, routing)) = latest {
            latest_seq = seq;
            progress.status = match status.as_str() {
                "completed" => ProgressStatus::Complete,
                "stopped" => ProgressStatus::Stopped,
                "failed" => ProgressStatus::Failed,
                _ => ProgressStatus::Idle,
            };
            let tasks = routing
                .as_deref()
                .and_then(|json| serde_json::from_str::<StoredRouting>(json).ok())
                .unwrap_or_default()
                .tasks;
            progress.steps = if tasks.is_empty() {
                serde_json::from_str::<StoredPlan>(&plan)
                    .unwrap_or_default()
                    .plan
                    .iter()
                    .take(MAX_STEPS)
                    .map(|step| plan_status(&step.status))
                    .collect()
            } else {
                tasks
                    .iter()
                    .take(MAX_STEPS)
                    .map(|task| routed_status(task.status))
                    .collect()
            };
        }
        if content.user || content.assistant || content.routing {
            let mut stmt = conn
                .prepare(
                    "SELECT CASE WHEN ?2 THEN user_text END, CASE WHEN ?3 THEN assistant_text END,
                        CASE WHEN ?3 THEN assistant_work_json END, CASE WHEN ?4 THEN routing_json END,
                        status FROM conversation_turns
                 WHERE conversation_id = ?1 ORDER BY turn_seq DESC LIMIT ?5",
                )
                .map_err(|_| DB_ERROR)?;
            let rows = stmt
                .query_map(
                    params![
                        id,
                        content.user,
                        content.assistant,
                        content.routing,
                        MAX_TURNS + 1
                    ],
                    |row| {
                        let assistant_text: Option<String> = row.get(1)?;
                        let assistant_work: Option<String> = row.get(2)?;
                        let routing: Option<String> = row.get(3)?;
                        let status: String = row.get(4)?;
                        let assistant = assistant_text.map(|text| {
                            let work = assistant_work
                                .as_deref()
                                .and_then(|json| {
                                    serde_json::from_str::<StoredAssistantWork>(json).ok()
                                })
                                .unwrap_or_default();
                            limited(&assistant_reply_with_notes(
                                &text,
                                work.steps.iter().map(|step| (step.kind, step.text.as_str())),
                            ))
                        });
                        Ok(PublicTurn {
                            user: row.get::<_, Option<String>>(0)?.map(|text| limited(&text)),
                            assistant,
                            routing: routing
                                .and_then(|json| serde_json::from_str::<PublicRouting>(&json).ok())
                                .map(PublicRouting::bound),
                            failed: status == "failed",
                            ..PublicTurn::default()
                        })
                    },
                )
                .map_err(|_| DB_ERROR)?;
            progress.turns = rows.collect::<Result<Vec<_>, _>>().map_err(|_| DB_ERROR)?;
            progress.history_truncated = progress.turns.len() > MAX_TURNS;
            progress.turns.truncate(MAX_TURNS);
            progress.turns.reverse();
        }
        drop(db);

        let runs = self.0.runs.lock().unwrap();
        for run in runs.values().filter(|run| run.kind == super::RunKind::Interactive) {
            let state = run.view.lock().unwrap();
            if state.info.run.conversation_id != id || state.info.status != Status::Running {
                continue;
            }
            let plan = state
                .sent
                .checked_sub(1)
                .map_or(&state.info.work.plan, |index| {
                    &state.info.follow_ups[index].work.plan
                });
            let tasks = state
                .info
                .run
                .routing
                .as_ref()
                .map(|route| route.tasks.as_slice())
                .unwrap_or_default();
            progress.steps = if tasks.is_empty() {
                plan.iter()
                    .take(MAX_STEPS)
                    .map(|step| plan_status(&step.status))
                    .collect()
            } else {
                tasks
                    .iter()
                    .map(|task| routed_status(task.status))
                    .collect()
            };
            progress.status = ProgressStatus::Running;
            classifying = state.info.activity == "正在判断任务路由";
            progress.operation =
                state.activity_operation(run.cancel.load(std::sync::atomic::Ordering::Acquire));
            if content.user || content.assistant || content.routing {
                let snapshot = &state.info;
                let persisted = snapshot
                    .saved_turn_seqs
                    .iter()
                    .take_while(|seq| **seq <= latest_seq)
                    .count();
                let users = std::iter::once(snapshot.prompt.as_str()).chain(
                    snapshot.follow_ups[..state.sent]
                        .iter()
                        .map(|entry| entry.prompt.as_str()),
                );
                progress.turns.extend(
                    users
                        .zip(snapshot.replies())
                        .enumerate()
                        .skip(persisted)
                        .map(|(index, (user, reply))| PublicTurn {
                            user: content.user.then(|| limited(user)),
                            assistant: content.assistant.then(|| {
                                limited(&assistant_reply_with_notes(
                                    &reply.text,
                                    reply
                                        .work
                                        .steps
                                        .iter()
                                        .map(|step| (step.kind, step.text.as_str())),
                                ))
                            }),
                            routing: if content.routing {
                                reply.routing.as_ref().map(PublicRouting::from)
                            } else {
                                None
                            },
                            running: index == state.sent,
                            ..PublicTurn::default()
                        }),
                );
            }
            break;
        }
        drop(runs);
        if progress.turns.len() > MAX_TURNS {
            progress.turns.drain(..progress.turns.len() - MAX_TURNS);
            progress.history_truncated = true;
        }
        if content.routing {
            let mode = match routing_mode.as_str() {
                "group" => SessionRoutingMode::Group,
                "off" => SessionRoutingMode::Off,
                _ => SessionRoutingMode::Inherit,
            };
            let config = if mode == SessionRoutingMode::Off {
                Default::default()
            } else {
                self.task_routing_config().unwrap_or_default()
            };
            let group = match config.resolve_group(mode, routing_group.as_deref()) {
                ResolvedSessionRouting::Active(group) => Some(PublicRoutingGroup {
                    name: group.name.clone(),
                    // Share visual labels and targets, not classifier prompts, descriptions or configuration.
                    rules: group
                        .rules
                        .iter()
                        .filter(|rule| rule.enabled)
                        .map(|rule| PublicRoutingRule {
                            id: rule.id.clone(),
                            kind: rule.kind,
                            label: rule.label.clone(),
                            provider: rule.provider,
                            model: rule.model.clone(),
                        })
                        .collect(),
                }),
                _ => None,
            };
            let latest = progress
                .turns
                .iter()
                .rev()
                .find_map(|turn| turn.routing.as_ref());
            progress.routing_visible =
                group.is_some() || latest.is_some() || mode == SessionRoutingMode::Group;
            if progress.routing_visible {
                progress.routing_panel = Some(PublicRoutingPanel {
                    mode,
                    group,
                    classifying,
                    default_provider: latest
                        .and_then(|route| route.default_provider)
                        .or_else(|| super::store::parse_provider(&default_provider))
                        .unwrap_or(Provider::Codex),
                    default_model: latest
                        .and_then(|route| route.default_model.clone())
                        .or(default_model),
                });
            }
        }
        Ok(Some(progress))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::{Value, json};

    pub(crate) fn fixture() -> (tempfile::TempDir, Service) {
        let directory = tempfile::tempdir().unwrap();
        let service = Service::for_test(directory.path());
        let db = service.db().unwrap();
        let conn = db.as_ref().unwrap();
        conn.execute_batch(
            "INSERT INTO projects (id, name, root_path, created_at, updated_at)
             VALUES ('project', 'Private project', '/home/private', 1, 1);
             INSERT INTO conversations (id, project_id, title, cwd, routing_mode, created_at, updated_at)
             VALUES ('conversation', 'project', 'Private title', '/home/private', 'group', 1, 1),
                    ('other', 'project', 'Other title', '/home/private', 'off', 1, 1);",
        ).unwrap();
        let routing = json!({"outcome":"matched", "selected_provider":"codex", "selected_model":"model",
            "group_name":"Routing group", "fallback_reason":"Private fallback",
            "tasks":[{"task":"Public subtask", "provider":"claude", "status":"complete", "depends_on":[1]}]});
        conn.execute(
            "INSERT INTO conversation_turns (conversation_id, turn_seq, provider, native_session_id,
                user_text, assistant_text, assistant_work_json, routing_json, status, error, created_at, updated_at)
             VALUES ('conversation', 1, 'codex', 'private-session', 'User message', 'Agent answer',
                '{\"plan\":[{\"step\":\"private-plan\",\"status\":\"completed\"}]}', ?1,
                'completed', 'private-error', 1, 1),
               ('other', 1, 'codex', '', 'Other conversation', '', '{}', NULL, 'completed', NULL, 1, 1)",
            [routing.to_string()],
        ).unwrap();
        drop(db);
        (directory, service)
    }

    fn token(service: &Service) -> String {
        service
            .task_share("conversation")
            .unwrap()
            .unwrap()
            .unwrap()
            .token
    }

    #[test]
    fn task_share_filters_all_content_combinations() {
        let (_directory, service) = fixture();
        for mask in 0..8 {
            let content = ShareContent {
                user: mask & 1 != 0,
                assistant: mask & 2 != 0,
                routing: mask & 4 != 0,
            };
            assert!(
                service
                    .enable_task_share("conversation", "Public title", content)
                    .unwrap()
            );
            let data: Value = serde_json::to_value(
                service
                    .public_task_progress(&token(&service))
                    .unwrap()
                    .unwrap(),
            )
            .unwrap();
            assert_eq!(data["title"], "Public title");
            assert_eq!(data["status"], "complete");
            assert_eq!(data["steps"], json!(["complete"]));
            assert_eq!(data["routing_visible"], content.routing);
            assert_eq!(
                data["turns"][0]["user"].as_str(),
                content.user.then_some("User message")
            );
            assert_eq!(
                data["turns"][0]["assistant"].as_str(),
                content.assistant.then_some("Agent answer")
            );
            assert_eq!(
                data["turns"][0]["routing"]["tasks"][0]["task"].as_str(),
                content.routing.then_some("Public subtask")
            );
            for private in [
                "Private title",
                "Private fallback",
                "Other conversation",
                "/home/private",
                "private-session",
                "private-plan",
                "private-error",
            ] {
                assert!(
                    !data.to_string().contains(private),
                    "public response included {private}"
                );
            }
            service.disable_task_share("conversation").unwrap();
        }
    }

    #[test]
    fn task_share_includes_live_reply_without_unsent_or_duplicate_turns() {
        use super::super::{
            Delivery, SendMode,
            tests::{follow_up, test_run},
        };
        use std::{path::PathBuf, sync::Arc};

        let (_directory, service) = fixture();
        service
            .enable_task_share(
                "conversation",
                "Live",
                ShareContent {
                    user: true,
                    assistant: true,
                    routing: false,
                },
            )
            .unwrap();
        let run = Arc::new(test_run(PathBuf::new()));
        {
            let mut state = run.edit(false);
            state.info.run.conversation_id = "conversation".into();
            state.info.prompt = "User message".into();
            state.info.output = "Agent answer".into();
            state.info.draft = "Streaming answer".into();
            state.info.saved_turn_seqs = vec![1];
            let mut sent = follow_up("sent", SendMode::Queue);
            sent.delivery = Delivery::Sent;
            sent.prompt = "Live question".into();
            let mut queued = follow_up("queued", SendMode::Queue);
            queued.delivery = Delivery::Pending;
            queued.prompt = "Private queued draft".into();
            state.info.follow_ups = vec![sent, queued];
            state.sent = 1;
        }
        service.0.runs.lock().unwrap().insert("run".into(), run);
        let data = serde_json::to_value(
            service
                .public_task_progress(&token(&service))
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(data["status"], "running");
        assert_eq!(data["turns"].as_array().unwrap().len(), 2);
        assert_eq!(data["turns"][1]["user"], "Live question");
        assert_eq!(
            data["turns"][1]["assistant"],
            "Reply to sent\n\nStreaming answer"
        );
        assert!(!data.to_string().contains("Private queued draft"));
        assert_eq!(data["turns"][1]["running"], true);
    }

    #[test]
    fn task_share_replaces_raw_reply_with_display_html_on_the_wire() {
        let (_directory, service) = fixture();
        service
            .enable_task_share(
                "conversation",
                "Share",
                ShareContent {
                    assistant: true,
                    ..Default::default()
                },
            )
            .unwrap();
        let mut public = service
            .public_task_progress(&token(&service))
            .unwrap()
            .unwrap();
        public.render_replies(|text| format!("<p>{text}</p>"));
        let wire = serde_json::to_value(public).unwrap();
        assert!(wire["turns"][0].get("assistant").is_none());
        assert_eq!(wire["turns"][0]["assistant_html"], "<p>Agent answer</p>");
        assert!(wire["routing_panel"].is_null());
    }

    #[test]
    fn task_share_revokes_rotates_and_cascades() {
        let (_directory, service) = fixture();
        assert!(
            !service
                .enable_task_share("missing", "Public title", ShareContent::default())
                .unwrap()
        );
        assert!(
            service
                .enable_task_share("conversation", "Public title", ShareContent::default())
                .unwrap()
        );
        let old = token(&service);
        service
            .enable_task_share(
                "conversation",
                "Do not replace",
                ShareContent {
                    user: true,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(token(&service), old);
        assert_eq!(
            service
                .task_share("conversation")
                .unwrap()
                .unwrap()
                .unwrap()
                .content,
            ShareContent::default()
        );
        service.disable_task_share("conversation").unwrap();
        assert!(service.public_task_progress(&old).unwrap().is_none());
        service
            .enable_task_share("conversation", "Again", ShareContent::default())
            .unwrap();
        let new = token(&service);
        assert_ne!(new, old);
        assert!(service.public_task_progress(&old).unwrap().is_none());
        assert!(service.public_task_progress(&new).unwrap().is_some());
        service
            .db()
            .unwrap()
            .as_ref()
            .unwrap()
            .execute("DELETE FROM projects WHERE id = 'project'", [])
            .unwrap();
        assert!(service.public_task_progress(&new).unwrap().is_none());
        assert_eq!(
            service
                .db()
                .unwrap()
                .as_ref()
                .unwrap()
                .query_row("SELECT count(*) FROM task_shares", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn task_share_includes_interrupted_note_steps_and_resolves_legacy_title() {
        use super::super::tests::test_run;
        use crate::engine::work::{Step, StepStatus};
        use std::{path::PathBuf, sync::Arc};

        let (_directory, service) = fixture();
        let interrupted_work = json!({
            "plan": [{"step": "private-plan", "status": "inProgress"}],
            "steps": [
                {"id": "reason-1", "kind": "reasoning", "status": "interrupted", "text": "private-thinking"},
                {"id": "cmd-1", "kind": "command", "status": "interrupted", "text": "private-command"},
                {"id": "note-1", "kind": "note", "status": "complete", "text": "First progress note"},
                {"id": "note-2", "kind": "note", "status": "interrupted", "text": "Interrupted partial note"}
            ]
        });
        service
            .db()
            .unwrap()
            .as_ref()
            .unwrap()
            .execute(
                "INSERT INTO conversation_turns (conversation_id, turn_seq, provider, native_session_id,
                    user_text, assistant_text, assistant_work_json, routing_json, status, error, created_at, updated_at)
                 VALUES ('conversation', 2, 'codex', 'private-session', 'Follow-up prompt', '', ?1, NULL, 'stopped', NULL, 2, 2)",
                [interrupted_work.to_string()],
            )
            .unwrap();
        service
            .enable_task_share(
                "conversation",
                "任务进度",
                ShareContent {
                    user: true,
                    assistant: true,
                    routing: false,
                },
            )
            .unwrap();

        let run = Arc::new(test_run(PathBuf::new()));
        {
            let mut state = run.edit(false);
            state.info.run.conversation_id = "conversation".into();
            state.info.prompt = "Live prompt".into();
            state.info.output.clear();
            state.info.saved_turn_seqs.clear();
            state.info.work.steps.push(Step {
                id: "live-note".into(),
                kind: StepKind::Note,
                status: StepStatus::Running,
                after: None,
                text_offset: None,
                text: "Live commentary note".into(),
                exit_code: None,
                operation: None,
            });
            state.info.work.steps.push(Step {
                id: "live-cmd".into(),
                kind: StepKind::Command,
                status: StepStatus::Running,
                after: None,
                text_offset: None,
                text: "private-live-cmd".into(),
                exit_code: None,
                operation: None,
            });
        }
        service.0.runs.lock().unwrap().insert("run".into(), run);

        let data = serde_json::to_value(
            service
                .public_task_progress(&token(&service))
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(data["title"], "Private title");
        assert_eq!(
            data["turns"][1]["assistant"],
            "First progress note\n\nInterrupted partial note"
        );
        assert_eq!(data["turns"][2]["assistant"], "Live commentary note");
        for private in ["private-thinking", "private-command", "private-live-cmd", "private-plan"] {
            assert!(
                !data.to_string().contains(private),
                "public response included {private}"
            );
        }
    }
}
