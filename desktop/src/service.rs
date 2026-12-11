mod checkpoints;
mod importer;
pub(crate) mod references;
mod routed_tasks;
pub(crate) mod task_share;
mod store;
#[cfg(test)]
mod tests;
#[cfg(all(test, unix))]
pub(crate) use tests::with_mock_multi_engine;
mod workspace;

pub use importer::{CliImportCandidate, CliImportReport, CliImportScanResult};
pub use store::{
    AttentionApproval, AttentionError, AttentionQuestion, AttentionRead, ConversationOccurrence,
    ConversationOccurrencesResponse, ConversationPatch, ConversationSearchHit,
    ConversationSearchResponse, ConversationSearchScope, NaroConversation, NaroProject,
    PermissionTarget, ProjectPatch, SessionAttention, WorkspaceSnapshot, parse_provider, provider_key,
    resolve_project_root,
};

use crate::engine::attachments::{self, ImageAttachment};
use crate::engine::usage::{UsageCache, UsageReport};
use crate::engine::work::{AgentDetail, RunOperation, StepStatus, Work};
use crate::engine::{
    self, ApprovalOption, ApprovalReply, ConversationReference, Event, FollowUpInput, Message, ModelCatalog, ModelOptions,
    PermissionChoice, Provider, Question, QuestionAnswers, QuestionReply, Role, Transcript, Turn,
    TurnRequest,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet, VecDeque},
    ops::{Deref, DerefMut},
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::SyncSender,
    },
    time::{Duration, Instant},
};
use tokio::sync::watch;

type Timed<T> = (Instant, T);
const MAX_FOLLOW_UPS: usize = 16;
const MAX_FOLLOW_UP_TEXT: usize = 1024 * 1024;
const MAX_RUN_IMAGES: usize = 2 * attachments::MAX_TOTAL_IMAGE_BYTES;
// Settings are shared by desktop and Web clients in this process.
static ROUTING_CONFIG_WRITE: Mutex<()> = Mutex::new(());

const MODEL_ERROR_RETRY: Duration = Duration::from_secs(3);

#[derive(Default)]
struct ModelCatalogCache {
    state: Mutex<ModelCatalogState>,
}

#[derive(Default)]
struct ModelCatalogState {
    generation: u64,
    entries: HashMap<Provider, ModelCatalogEntry>,
}

#[derive(Default)]
struct ModelCatalogEntry {
    value: Option<ModelCatalog>,
    error: Option<Timed<String>>,
    loading: Option<Arc<ModelCatalogLoad>>,
}

#[derive(Default)]
struct ModelCatalogLoad {
    result: Mutex<Option<Result<ModelCatalog, String>>>,
    ready: Condvar,
}

impl ModelCatalogLoad {
    fn wait(&self) -> Result<ModelCatalog, String> {
        let result = self.result.lock().unwrap();
        self.ready
            .wait_while(result, |result| result.is_none())
            .unwrap()
            .as_ref()
            .unwrap()
            .clone()
    }
}

impl ModelCatalogCache {
    fn invalidate(&self) {
        let mut cache = self.state.lock().unwrap();
        cache.generation += 1;
        cache.entries.clear();
    }

    fn get(
        &self,
        provider: Provider,
        refresh: bool,
        read: impl FnOnce(Provider) -> Result<ModelCatalog, String>,
    ) -> Result<ModelCatalog, String> {
        let (generation, loading, previous) = {
            let mut cache = self.state.lock().unwrap();
            let generation = cache.generation;
            let entry = cache.entries.entry(provider).or_default();
            if let Some(loading) = &entry.loading {
                let loading = loading.clone();
                drop(cache);
                return loading.wait();
            }
            if let Some((at, error)) = &entry.error
                && at.elapsed() < MODEL_ERROR_RETRY
            {
                return entry.value.clone().ok_or_else(|| error.clone());
            }
            if !refresh && let Some(value) = &entry.value {
                return Ok(value.clone());
            }
            let loading = Arc::new(ModelCatalogLoad::default());
            entry.loading = Some(loading.clone());
            (generation, loading, entry.value.clone())
        };

        let outcome = read(provider);
        let result = match &outcome {
            Ok(value) => Ok(value.clone()),
            Err(error) => previous.ok_or_else(|| error.clone()),
        };
        let mut cache = self.state.lock().unwrap();
        if cache.generation == generation {
            let entry = cache.entries.get_mut(&provider).unwrap();
            match outcome {
                Ok(value) => {
                    entry.value = Some(value);
                    entry.error = None;
                }
                Err(error) => entry.error = Some((Instant::now(), error)),
            }
            entry.loading = None;
        }
        *loading.result.lock().unwrap() = Some(result.clone());
        loading.ready.notify_all();
        result
    }
}

#[derive(Clone, Default)]
pub struct Service(Arc<Shared>);

type ClientAuthChecker = Arc<dyn Fn(&str) -> bool + Send + Sync>;

#[derive(Default)]
struct Shared {
    store: Mutex<Option<rusqlite::Connection>>,
    #[cfg(test)]
    test_state_dir: Option<PathBuf>,
    #[cfg(test)]
    test_cli_enabled: bool,
    reference_network: Mutex<Option<crate::web::reference_links::ReferenceNetwork>>,
    models: ModelCatalogCache,
    transcripts: Mutex<HashMap<String, Timed<Transcript>>>,
    starting_conversations: Mutex<HashSet<String>>,
    runs: Mutex<HashMap<String, Arc<Run>>>,
    // Lock order is workspaces -> runs -> run.view.
    workspaces: Mutex<workspace::Leases>,
    restarting_for_update: AtomicBool,
    token_usage: Mutex<UsageCache>,
    title_revision: AtomicU64,
    task_share_changes: watch::Sender<u64>,
    client_auth_check: Mutex<Option<ClientAuthChecker>>,
    orchestrator: Mutex<crate::orchestration::WeakOrchestrator>,
}

struct ConversationStartGuard<'a> {
    starting: &'a Mutex<HashSet<String>>,
    key: String,
}

impl Drop for ConversationStartGuard<'_> {
    fn drop(&mut self) {
        self.starting.lock().unwrap().remove(&self.key);
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct StoppedRunOutcome {
    pub run_id: String,
    pub title: String,
    pub stop_requested: bool,
    pub already_finished: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct WorkRevocationResult {
    pub cancelled_queued: usize,
    pub cancelled_approvals: usize,
    pub stopped_runs: Vec<StoppedRunOutcome>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RunKind {
    Interactive,
    MaterialsHelper,
    OrchestrationWorker,
}

pub struct Run {
    cwd: PathBuf,
    workspace: workspace::Workspace,
    helper_lease_id: Option<String>,
    kind: RunKind,
    orchestration_token: Option<String>,
    orchestrator: crate::orchestration::WeakOrchestrator,
    origin_client_id: Option<String>,
    view: Mutex<State>,
    cancel: AtomicBool,
    revision: watch::Sender<RunRevision>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct RunRevision {
    sequence: u64,
    pub structure: u64,
    pub urgent: u64,
}

struct RunEdit<'a> {
    state: MutexGuard<'a, State>,
    revision: &'a watch::Sender<RunRevision>,
    text_only: bool,
    urgent: bool,
    changed: bool,
}

impl Deref for RunEdit<'_> {
    type Target = State;

    fn deref(&self) -> &State {
        &self.state
    }
}

impl DerefMut for RunEdit<'_> {
    fn deref_mut(&mut self) -> &mut State {
        self.changed = true;
        &mut self.state
    }
}

impl Drop for RunEdit<'_> {
    fn drop(&mut self) {
        if self.changed {
            self.revision.send_modify(|revision| {
                revision.sequence += 1;
                revision.structure += u64::from(!self.text_only);
                revision.urgent += u64::from(self.urgent);
            });
        }
    }
}

struct State {
    info: Snapshot,
    composer_permission: Option<String>,
    images: HashMap<usize, ImageAttachment>,
    next_image_index: usize,
    sent: usize,
    output_bytes: usize,
    approvals: VecDeque<PendingApproval>,
    questions: VecDeque<PendingQuestion>,
    turn_started: Instant,
    finished: Option<Instant>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Running,
    Complete,
    Stopped,
    Failed,
}

#[derive(Serialize)]
pub(crate) struct RunActivityStatus {
    id: String,
    conversation_id: String,
    status: Status,
    waiting_for_input: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    task_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    operation: Option<RunOperation>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SendMode {
    #[default]
    Queue,
    Steer,
}

impl SendMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Queue => "加入队列",
            Self::Steer => "引导会话",
        }
    }
}

#[derive(Deserialize, Serialize)]
pub struct FollowUpRequest {
    pub mode: SendMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<Provider>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_message_id: Option<uuid::Uuid>,
    pub prompt: String,
    pub options: Option<ModelOptions>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routing_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routing_mode: Option<crate::routing::SessionRoutingMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routing_group_id: Option<String>,
    #[serde(default)]
    pub images: Vec<attachments::ImageUpload>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conversation_reference_ids: Vec<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Delivery {
    Pending,
    Sent,
    Unsent,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct FollowUp {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_message_id: Option<uuid::Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<Provider>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routing: Option<crate::routing::TurnRoutingDecision>,
    pub mode: SendMode,
    pub delivery: Delivery,
    pub prompt: String,
    pub images: Vec<String>,
    #[serde(
        skip_deserializing,
        skip_serializing_if = "Vec::is_empty",
        serialize_with = "attachments::serialize_local_file_labels"
    )]
    pub local_files: Vec<attachments::LocalAttachment>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conversation_references: Vec<ConversationReference>,
    pub image_start: usize,
    pub output: String,
    #[serde(skip)]
    pub work: Work,
    #[serde(skip)]
    options: Option<ModelOptions>,
    #[serde(skip)]
    routing_enabled: Option<bool>,
    #[serde(skip)]
    routing_mode: Option<crate::routing::SessionRoutingMode>,
    #[serde(skip)]
    routing_group_id: Option<String>,
    #[serde(skip)]
    default_provider: Option<Provider>,
    #[serde(skip)]
    default_options: Option<ModelOptions>,
    #[serde(skip)]
    origin_client_id: Option<String>,
    #[serde(skip)]
    user_intervention: bool,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Snapshot {
    #[serde(flatten)]
    pub run: RunSummary,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_provider: Option<Provider>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_routing: Option<crate::routing::TurnRoutingDecision>,
    pub status: Status,
    pub prompt: String,
    pub output: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub draft: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    text_preview: String,
    #[serde(skip)]
    pub work: Work,
    pub images: Vec<String>,
    #[serde(
        skip_deserializing,
        skip_serializing_if = "Vec::is_empty",
        serialize_with = "attachments::serialize_local_file_labels"
    )]
    pub local_files: Vec<attachments::LocalAttachment>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conversation_references: Vec<ConversationReference>,
    pub activity: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_elapsed_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_permission_mode: Option<PermissionChoice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_source: Option<String>,
    pub error: Option<String>,
    pub approval: Option<Approval>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub question: Option<QuestionRequest>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub follow_ups: Vec<FollowUp>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    saved_turn_seqs: Vec<i64>,
}

pub struct RunReply<'a> {
    pub after: Option<&'a str>,
    pub text: Cow<'a, str>,
    pub work: &'a Work,
    pub provider: Option<Provider>,
    pub model: Option<String>,
    pub routing: Option<crate::routing::TurnRoutingDecision>,
}

impl RunReply<'_> {
    fn append_text(&mut self, extra: &str) {
        if extra.is_empty() {
            return;
        }
        let text = self.text.to_mut();
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(extra);
    }
}

impl Snapshot {
    fn record_reported_model(&mut self, model: String, source: String) {
        if model.trim().is_empty() || source.trim().is_empty() {
            return;
        }
        self.reported_model = Some(model);
        self.model_source = Some(source);
    }

    pub fn replies(&self) -> Vec<RunReply<'_>> {
        let has_sent_follow_ups = self
            .follow_ups
            .iter()
            .any(|entry| entry.delivery == Delivery::Sent);
        let initial_model = self.initial_model.clone().or_else(|| {
            (!has_sent_follow_ups)
                .then(|| {
                    self.reported_model
                        .clone()
                        .or_else(|| self.run.model.clone())
                })
                .flatten()
        });
        let mut current = RunReply {
            after: None,
            text: Cow::Borrowed(&self.output),
            work: &self.work,
            provider: self.initial_provider.or(Some(self.run.provider)),
            model: initial_model,
            routing: self.initial_routing.clone(),
        };
        let mut replies = Vec::new();
        for entry in self
            .follow_ups
            .iter()
            .filter(|entry| entry.delivery == Delivery::Sent)
        {
            replies.push(current);
            current = RunReply {
                after: Some(&entry.id),
                text: Cow::Borrowed(&entry.output),
                work: &entry.work,
                provider: entry.provider.or(Some(self.run.provider)),
                model: entry.model.clone(),
                routing: entry.routing.clone(),
            };
        }
        current.append_text(&self.draft);
        if !self.text_preview.is_empty() {
            current.text.to_mut().push_str(&self.text_preview);
        }
        replies.push(current);
        replies
    }

    pub fn appears_in(&self, history: &Transcript, previous_count: usize) -> bool {
        if self
            .follow_ups
            .iter()
            .any(|entry| entry.delivery != Delivery::Sent)
        {
            return false;
        }
        if !self.saved_turn_seqs.is_empty() {
            return self.saved_turn_seqs.len() == 1 + self.follow_ups.len()
                && self.saved_turn_seqs.iter().all(|seq| {
                    history.messages.iter().any(|entry| {
                        entry.role == Role::User && saved_turn_seq(entry) == Some(*seq)
                    })
                });
        }
        let messages = history.messages.get(previous_count..).unwrap_or_default();
        let mut users = messages.iter().filter(|entry| entry.role == Role::User);
        std::iter::once(self.prompt.as_str())
            .chain(self.follow_ups.iter().map(|entry| entry.prompt.as_str()))
            .all(|prompt| users.any(|entry| entry.text.trim() == prompt))
    }

    pub(crate) fn renders_saved_message(&self, message: &Message) -> bool {
        let Some(seq) = saved_turn_seq(message) else {
            return false;
        };
        let sent = self
            .follow_ups
            .iter()
            .filter(|entry| entry.delivery == Delivery::Sent)
            .count();
        self.saved_turn_seqs
            .iter()
            .take(1 + sent)
            .any(|saved| *saved == seq)
    }
}

fn saved_turn_seq(message: &Message) -> Option<i64> {
    message
        .turn_id
        .as_deref()?
        .strip_prefix("turn-")?
        .parse()
        .ok()
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct RunSummary {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_message_id: Option<uuid::Uuid>,
    #[serde(default)]
    pub conversation_id: String,
    #[serde(default)]
    pub project_id: String,
    pub provider: Provider,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routing: Option<crate::routing::TurnRoutingDecision>,
}

#[derive(Deserialize, Serialize)]
pub struct Activity {
    pub running: Vec<RunSummary>,
    pub finished: Vec<RunSummary>,
    pub title_revision: u64,
    #[serde(default)]
    pub attention: Vec<SessionAttention>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Approval {
    pub id: String,
    pub title: String,
    pub details: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<ApprovalOption>,
}

struct PendingApproval {
    display: Approval,
    reply: PendingApprovalReply,
    task_index: Option<usize>,
}

enum PendingApprovalReply {
    Binary(SyncSender<bool>),
    Options {
        request_id: Value,
        reply: ApprovalReply,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct QuestionRequest {
    pub id: String,
    pub questions: Vec<Question>,
}

struct PendingQuestion {
    request_id: Value,
    display: QuestionRequest,
    reply: QuestionReply,
    task_index: Option<usize>,
}

struct TurnRunContext {
    conversation_id: Option<String>,
    clean_prompt: String,
    references: Vec<ConversationReference>,
    reference_client_id: Option<String>,
    client_message_id: Option<uuid::Uuid>,
    worktree: Option<String>,
    default_provider: Provider,
    default_model: Option<String>,
    default_reasoning_effort: Option<String>,
    default_fast_mode: Option<bool>,
    routing_default_options: ModelOptions,
    initial_images: Vec<ImageAttachment>,
    initial_local_files: Vec<attachments::LocalAttachment>,
}

struct TurnSegmentToPersist {
    provider: Provider,
    model: Option<String>,
    reasoning_effort: Option<String>,
    fast_mode: Option<bool>,
    default_provider: Provider,
    default_model: Option<String>,
    default_reasoning_effort: Option<String>,
    default_fast_mode: Option<bool>,
    routing: Option<crate::routing::TurnRoutingDecision>,
    client_message_id: Option<uuid::Uuid>,
    user_text: String,
    user_intervention: bool,
    references: Vec<ConversationReference>,
    local_files: Vec<attachments::LocalAttachment>,
    images: Vec<ImageAttachment>,
    assistant_text: String,
    assistant_work: Work,
}

impl TurnSegmentToPersist {
    fn record<'a>(
        &'a self,
        native_session_id: &'a str,
        status: &'a str,
        error: Option<&'a str>,
    ) -> store::NewTurnRecord<'a> {
        store::NewTurnRecord {
            provider: self.provider,
            native_session_id,
            model: self.model.as_deref(),
            reasoning_effort: self.reasoning_effort.as_deref(),
            fast_mode: self.fast_mode,
            default_provider: self.default_provider,
            default_model: self.default_model.as_deref(),
            default_reasoning_effort: self.default_reasoning_effort.as_deref(),
            default_fast_mode: self.default_fast_mode,
            routing: self.routing.as_ref(),
            client_message_id: self.client_message_id,
            user_text: &self.user_text,
            conversation_references: &self.references,
            local_files: &self.local_files,
            images: &self.images,
            assistant_text: &self.assistant_text,
            assistant_work: &self.assistant_work,
            status,
            error,
        }
    }
}

impl Service {
    #[cfg(test)]
    pub(crate) fn for_test(state_dir: &Path) -> Self {
        Self(Arc::new(Shared {
            test_state_dir: Some(state_dir.to_owned()),
            ..Shared::default()
        }))
    }

    #[cfg(test)]
    pub(crate) fn for_cli_test(state_dir: &Path) -> Self {
        Self(Arc::new(Shared {
            test_state_dir: Some(state_dir.to_owned()),
            test_cli_enabled: true,
            ..Shared::default()
        }))
    }

    fn state_dir(&self) -> Result<PathBuf, String> {
        #[cfg(test)]
        {
            self.0
                .test_state_dir
                .clone()
                .ok_or_else(|| "Disk-backed tests must use Service::for_test".into())
        }
        #[cfg(not(test))]
        {
            crate::settings::state_dir()
        }
    }

    fn task_routing_config(&self) -> Result<crate::routing::RoutingConfig, String> {
        crate::settings::task_routing_config_at(&self.state_dir()?)
    }

    pub fn set_client_auth_checker(&self, checker: ClientAuthChecker) {
        *self.0.client_auth_check.lock().unwrap() = Some(checker);
    }

    pub fn set_orchestrator(&self, host: crate::orchestration::WeakOrchestrator) {
        *self.0.orchestrator.lock().unwrap() = host;
    }

    pub fn orchestrator(&self) -> Option<crate::orchestration::Orchestrator> {
        self.0.orchestrator.lock().unwrap().upgrade()
    }

    pub(crate) fn client_authorized(&self, client_id: Option<&str>) -> bool {
        self.is_client_authorized(client_id)
    }

    fn is_client_authorized(&self, client_id: Option<&str>) -> bool {
        let Some(client_id) = client_id else {
            return true;
        };
        let checker = self.0.client_auth_check.lock().unwrap().clone();
        checker.is_none_or(|check| check(client_id))
    }

    pub fn revoke_client_work(&self, client_id: &str) -> WorkRevocationResult {
        if let Some(host) = self.orchestrator() {
            host.revoke_client(client_id);
        }
        let mut result = WorkRevocationResult::default();
        let runs: Vec<Arc<Run>> = self.0.runs.lock().unwrap().values().cloned().collect();
        for run in runs {
            let mut state = run.edit(false);
            let sent = state.sent;
            for entry in &mut state.info.follow_ups[sent..] {
                if entry.delivery == Delivery::Pending
                    && entry.origin_client_id.as_deref() == Some(client_id)
                {
                    entry.delivery = Delivery::Unsent;
                    entry.error = Some("发起此消息的设备已被撤销授权。".into());
                    result.cancelled_queued += 1;
                }
            }
            let active_turn_client = state
                .sent
                .checked_sub(1)
                .and_then(|idx| state.info.follow_ups.get(idx))
                .and_then(|entry| entry.origin_client_id.as_deref())
                .or(run.origin_client_id.as_deref());
            if active_turn_client == Some(client_id) {
                let already_finished = state.info.status != Status::Running;
                while let Some(pending) = state.approvals.pop_front() {
                    result.cancelled_approvals += 1;
                    match pending.reply {
                        PendingApprovalReply::Binary(send) => {
                            let _ = send.try_send(false);
                        }
                        PendingApprovalReply::Options { reply, .. } => {
                            if let Some(reject) = pending
                                .display
                                .options
                                .iter()
                                .find(|o| o.kind == "reject_once" || o.kind.contains("reject"))
                            {
                                let _ = reply(&reject.id);
                            }
                        }
                    }
                }
                state.questions.clear();
                let stop_requested = !already_finished && !run.cancel.swap(true, Ordering::AcqRel);
                if stop_requested {
                    state.changed = true;
                }
                result.stopped_runs.push(StoppedRunOutcome {
                    run_id: state.info.run.id.clone(),
                    title: state.info.run.title.clone(),
                    stop_requested: !already_finished,
                    already_finished,
                });
            }
        }
        result
    }

    pub fn token_usage(&self) -> UsageReport {
        self.0.token_usage.lock().unwrap().report()
    }

    pub fn invalidate_cli_catalogs(&self) {
        self.0.models.invalidate();
    }

    pub fn models(&self, provider: Provider, refresh: bool) -> Result<ModelCatalog, String> {
        self.0.models.get(provider, refresh, engine::models)
    }

    pub fn routing_settings(&self) -> Result<crate::routing::RoutingSettingsPayload, String> {
        Ok(crate::routing::RoutingSettingsPayload {
            config: self.task_routing_config()?,
            presets: crate::routing::preset_intents(),
        })
    }

    pub fn save_routing_config(
        &self,
        mut config: crate::routing::RoutingConfig,
    ) -> Result<crate::routing::RoutingConfig, String> {
        let _write = ROUTING_CONFIG_WRITE.lock().unwrap();
        crate::settings::save_task_routing_config_at(&self.state_dir()?, &mut config)?;
        self.notify_task_share_change();
        Ok(config)
    }

    pub(crate) fn import_routing_group(
        &self,
        json: &str,
    ) -> Result<crate::routing::RoutingGroupImport, String> {
        let _write = ROUTING_CONFIG_WRITE.lock().unwrap();
        let mut config = self.task_routing_config()?;
        let group_id = config.import_group_json(json)?;
        crate::settings::save_task_routing_config_at(&self.state_dir()?, &mut config)?;
        self.notify_task_share_change();
        Ok(crate::routing::RoutingGroupImport { group_id, config })
    }

    pub(crate) fn export_routing_group(
        &self,
        id: &str,
    ) -> Result<crate::routing::RoutingGroupDocument, String> {
        self.task_routing_config()?
            .group(id)
            .ok_or_else(|| "找不到要导出的路由组。".to_owned())?
            .export_document()
    }

    pub fn set_active_routing_group(
        &self,
        active_group_id: Option<String>,
    ) -> Result<crate::routing::RoutingConfig, String> {
        let _write = ROUTING_CONFIG_WRITE.lock().unwrap();
        let mut config = self.task_routing_config()?;
        let next = active_group_id
            .map(|id| id.trim().to_owned())
            .filter(|id| !id.is_empty());
        if let Some(ref gid) = next
            && config.group(gid).is_none()
        {
            return Err(format!("找不到路由组「{gid}」。"));
        }
        config.active_group_id = next;
        crate::settings::save_task_routing_config_at(&self.state_dir()?, &mut config)?;
        self.notify_task_share_change();
        Ok(config)
    }

    pub fn upsert_routing_group(
        &self,
        group: crate::routing::RoutingGroup,
        custom_intents: Option<Vec<crate::routing::CustomIntent>>,
    ) -> Result<crate::routing::RoutingConfig, String> {
        let _write = ROUTING_CONFIG_WRITE.lock().unwrap();
        let mut config = self.task_routing_config()?;
        if let Some(intents) = custom_intents {
            for intent in intents {
                if !config.custom_intents.iter().any(|existing| existing.id == intent.id) {
                    config.custom_intents.push(intent);
                }
            }
        }
        if let Some(existing) = config.groups.iter_mut().find(|g| g.id == group.id) {
            *existing = group;
        } else {
            config.groups.push(group);
        }
        crate::settings::save_task_routing_config_at(&self.state_dir()?, &mut config)?;
        self.notify_task_share_change();
        Ok(config)
    }

    pub fn delete_routing_group(
        &self,
        group_id: &str,
    ) -> Result<crate::routing::RoutingConfig, String> {
        let _write = ROUTING_CONFIG_WRITE.lock().unwrap();
        let mut config = self.task_routing_config()?;
        let before = config.groups.len();
        config.groups.retain(|g| g.id != group_id);
        if config.groups.len() == before {
            return Err("找不到要删除的路由组。".into());
        }
        if config.active_group_id.as_deref() == Some(group_id) {
            config.active_group_id = None;
        }
        crate::settings::save_task_routing_config_at(&self.state_dir()?, &mut config)?;
        self.notify_task_share_change();
        Ok(config)
    }

    fn check_routing_target_available(
        &self,
        provider: Provider,
        model: &str,
    ) -> Result<(), String> {
        engine::ensure_cli_available(provider)?;
        let catalog = self.models(provider, false).map_err(|error| {
            format!("无法校验 {} 模型可用性：{error}", provider.label())
        })?;
        if catalog.models.iter().any(|entry| entry.id == model) {
            Ok(())
        } else {
            Err(format!(
                "模型「{model}」在 {} 中当前不可用",
                provider.label()
            ))
        }
    }

    fn resolve_routing_selection(
        req_mode: Option<crate::routing::SessionRoutingMode>,
        req_group_id: Option<&str>,
        req_enabled: Option<bool>,
        saved_mode: crate::routing::SessionRoutingMode,
        saved_group_id: Option<&str>,
    ) -> (crate::routing::SessionRoutingMode, Option<String>, bool) {
        use crate::routing::SessionRoutingMode;
        let clean_req_gid = req_group_id
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_owned);
        let clean_saved_gid = saved_group_id
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_owned);
        if let Some(mode) = req_mode {
            let gid = match mode {
                SessionRoutingMode::Group => clean_req_gid.or(clean_saved_gid.clone()),
                SessionRoutingMode::Inherit | SessionRoutingMode::Off => None,
            };
            let changed = mode != saved_mode || gid != clean_saved_gid;
            return (mode, gid, changed);
        }
        if let Some(gid) = clean_req_gid {
            let changed = saved_mode != SessionRoutingMode::Group
                || clean_saved_gid.as_deref() != Some(gid.as_str());
            return (SessionRoutingMode::Group, Some(gid), changed);
        }
        if let Some(enabled) = req_enabled {
            if enabled {
                let mode = SessionRoutingMode::Group;
                let gid = clean_saved_gid.clone();
                let changed = saved_mode != mode;
                return (mode, gid, changed);
            } else {
                let changed = saved_mode != SessionRoutingMode::Off || clean_saved_gid.is_some();
                return (SessionRoutingMode::Off, None, changed);
            }
        }
        (saved_mode, clean_saved_gid, false)
    }

    fn resolve_turn_routing(
        &self,
        routing_mode: crate::routing::SessionRoutingMode,
        routing_group_id: Option<&str>,
        prompt: &str,
        conversation_id: Option<&str>,
        default_provider: Provider,
        default_options: &ModelOptions,
        allow_task_split: bool,
        cancel: &AtomicBool,
    ) -> Option<crate::routing::TurnRoutingDecision> {
        use crate::routing::{
            ClassifierRuleCandidate, ResolvedSessionRouting, RoutingOutcome, SessionRoutingMode,
            TurnRoutingDecision, build_classifier_context, detect_known_event,
            validate_classifier_choice,
        };
        if routing_mode == SessionRoutingMode::Off {
            return None;
        }
        let default_model = default_options
            .model
            .clone()
            .filter(|id| !id.eq_ignore_ascii_case("default"));
        let config = match self.task_routing_config() {
            Ok(config) => config,
            Err(error) => {
                return Some(TurnRoutingDecision {
                    enabled: true,
                    outcome: RoutingOutcome::ClassifierError,
                    group_id: routing_group_id.map(str::to_owned),
                    group_name: None,
                    event: None,
                    rule_id: None,
                    rule_label: None,
                    selected_provider: default_provider,
                    selected_model: default_model.clone(),
                    default_provider,
                    default_model,
                    classifier_provider: None,
                    classifier_model: None,
                    classifier_duration_ms: None,
                    classifier_usage: None,
                    fallback_reason: Some(format!("读取路由配置失败（{error}），已回退到默认模型")),
                    tasks: Vec::new(),
                });
            }
        };

        let group = match config.resolve_group(routing_mode, routing_group_id) {
            ResolvedSessionRouting::Disabled => return None,
            ResolvedSessionRouting::MissingGroup { group_id } => {
                return Some(TurnRoutingDecision {
                    enabled: true,
                    outcome: RoutingOutcome::GroupNotFound,
                    group_id: Some(group_id.clone()),
                    group_name: None,
                    event: None,
                    rule_id: None,
                    rule_label: None,
                    selected_provider: default_provider,
                    selected_model: default_model.clone(),
                    default_provider,
                    default_model,
                    classifier_provider: None,
                    classifier_model: None,
                    classifier_duration_ms: None,
                    classifier_usage: None,
                    fallback_reason: Some(format!(
                        "指定的路由组「{group_id}」不存在或已删除，已回退到默认模型"
                    )),
                    tasks: Vec::new(),
                });
            }
            ResolvedSessionRouting::Active(group) => group,
        };
        let group_id = Some(group.id.clone());
        let group_name = Some(group.name.clone());

        if let Some(event) = detect_known_event(prompt) {
            let Some(rule) = group.enabled_event_rule(event) else {
                return Some(TurnRoutingDecision {
                    enabled: true,
                    outcome: RoutingOutcome::NoMatch,
                    group_id,
                    group_name,
                    event: Some(event),
                    rule_id: None,
                    rule_label: None,
                    selected_provider: default_provider,
                    selected_model: default_model.clone(),
                    default_provider,
                    default_model,
                    classifier_provider: None,
                    classifier_model: None,
                    classifier_duration_ms: None,
                    classifier_usage: None,
                    fallback_reason: Some("未配置对应的事件路由规则，已回退到默认模型".into()),
                    tasks: Vec::new(),
                });
            };
            return Some(match self.check_routing_target_available(rule.provider, &rule.model) {
                Ok(()) => TurnRoutingDecision {
                    enabled: true,
                    outcome: RoutingOutcome::DirectEvent,
                    group_id,
                    group_name,
                    event: Some(event),
                    rule_id: Some(rule.id.clone()),
                    rule_label: Some(rule.label.clone()),
                    selected_provider: rule.provider,
                    selected_model: Some(rule.model.clone()),
                    default_provider,
                    default_model,
                    classifier_provider: None,
                    classifier_model: None,
                    classifier_duration_ms: None,
                    classifier_usage: None,
                    fallback_reason: None,
                    tasks: Vec::new(),
                },
                Err(reason) => TurnRoutingDecision {
                    enabled: true,
                    outcome: RoutingOutcome::TargetUnavailable,
                    group_id,
                    group_name,
                    event: Some(event),
                    rule_id: Some(rule.id.clone()),
                    rule_label: Some(rule.label.clone()),
                    selected_provider: default_provider,
                    selected_model: default_model.clone(),
                    default_provider,
                    default_model,
                    classifier_provider: None,
                    classifier_model: None,
                    classifier_duration_ms: None,
                    classifier_usage: None,
                    fallback_reason: Some(format!("{reason}，已回退到默认模型")),
                    tasks: Vec::new(),
                },
            });
        }

        let candidates = group.enabled_intent_rules();
        if candidates.is_empty() {
            return Some(TurnRoutingDecision {
                enabled: true,
                outcome: RoutingOutcome::NoCandidateRules,
                group_id,
                group_name,
                event: None,
                rule_id: None,
                rule_label: None,
                selected_provider: default_provider,
                selected_model: default_model.clone(),
                default_provider,
                default_model,
                classifier_provider: group.classifier.provider,
                classifier_model: group.classifier.model.clone(),
                classifier_duration_ms: None,
                classifier_usage: None,
                fallback_reason: Some("当前路由组未配置启用的意图规则，已回退到默认模型".into()),
                tasks: Vec::new(),
            });
        }

        let Some(classifier_provider) = group.classifier.provider else {
            return Some(TurnRoutingDecision {
                enabled: true,
                outcome: RoutingOutcome::ClassifierNotConfigured,
                group_id,
                group_name,
                event: None,
                rule_id: None,
                rule_label: None,
                selected_provider: default_provider,
                selected_model: default_model.clone(),
                default_provider,
                default_model,
                classifier_provider: None,
                classifier_model: group.classifier.model.clone(),
                classifier_duration_ms: None,
                classifier_usage: None,
                fallback_reason: Some("当前路由组未配置意图判断模型，已回退到默认模型".into()),
                tasks: Vec::new(),
            });
        };
        let classifier_model = group.classifier.model.clone();

        if let Err(error) = engine::ensure_cli_available(classifier_provider) {
            return Some(TurnRoutingDecision {
                enabled: true,
                outcome: RoutingOutcome::ClassifierError,
                group_id,
                group_name,
                event: None,
                rule_id: None,
                rule_label: None,
                selected_provider: default_provider,
                selected_model: default_model.clone(),
                default_provider,
                default_model,
                classifier_provider: Some(classifier_provider),
                classifier_model,
                classifier_duration_ms: Some(0),
                classifier_usage: None,
                fallback_reason: Some(format!("意图判断引擎不可用（{error}），已回退到默认模型")),
                tasks: Vec::new(),
            });
        }

        let recent_context = conversation_id
            .and_then(|cid| self.recent_turns_for_classifier(cid).ok())
            .map(|turns| build_classifier_context(&turns, 4, 3000))
            .unwrap_or_default();
        let candidate_payloads: Vec<ClassifierRuleCandidate> = candidates
            .iter()
            .map(|rule| ClassifierRuleCandidate {
                id: rule.id.clone(),
                label: rule.label.clone(),
                description: if rule.description.trim().is_empty() {
                    rule.label.clone()
                } else {
                    rule.description.clone()
                },
            })
            .collect();
        let timeout = Duration::from_millis(group.classifier.timeout_ms);
        let split_tasks = allow_task_split
            && group.split_tasks
            && prompt.len() <= crate::routing::MAX_COMPOUND_PROMPT_BYTES;
        match engine::classify::classify_intent(
            classifier_provider,
            classifier_model.as_deref(),
            prompt,
            &recent_context,
            &candidate_payloads,
            split_tasks,
            timeout,
            cancel,
        ) {
            Ok(result) => {
                let default = (default_provider, default_model.as_deref());
                let tasks = self.plan_routed_tasks(prompt, result.tasks, &candidates, default);
                let target = tasks
                    .last()
                    .map(|task| task.target.clone())
                    .unwrap_or_else(|| {
                        let rule = validate_classifier_choice(result.raw_rule_id.as_deref(), &candidates);
                        self.intent_routing_target(rule, default)
                    });
                Some(TurnRoutingDecision {
                    enabled: true,
                    outcome: target.outcome,
                    group_id,
                    group_name,
                    event: None,
                    rule_id: target.rule_id,
                    rule_label: target.rule_label,
                    selected_provider: target.provider,
                    selected_model: target.model,
                    default_provider,
                    default_model,
                    classifier_provider: Some(classifier_provider),
                    classifier_model,
                    classifier_duration_ms: Some(result.duration_ms),
                    classifier_usage: result.usage,
                    fallback_reason: target.fallback_reason,
                    tasks,
                })
            }
            Err(error) => {
                let outcome = match error {
                    engine::classify::ClassifyError::Timeout { .. } => {
                        RoutingOutcome::ClassifierTimeout
                    }
                    engine::classify::ClassifyError::Failed { .. } => {
                        RoutingOutcome::ClassifierError
                    }
                };
                Some(TurnRoutingDecision {
                    enabled: true,
                    outcome,
                    group_id,
                    group_name,
                    event: None,
                    rule_id: None,
                    rule_label: None,
                    selected_provider: default_provider,
                    selected_model: default_model.clone(),
                    default_provider,
                    default_model,
                    classifier_provider: Some(classifier_provider),
                    classifier_model,
                    classifier_duration_ms: Some(error.duration_ms()),
                    classifier_usage: None,
                    fallback_reason: Some(format!("{}，已回退到默认模型", error.message())),
                    tasks: Vec::new(),
                })
            }
        }
    }

    fn apply_routing_decision(
        request: &mut TurnRequest,
        decision: Option<&crate::routing::TurnRoutingDecision>,
    ) {
        let Some(decision) = decision else {
            return;
        };
        if !matches!(
            decision.outcome,
            crate::routing::RoutingOutcome::Matched | crate::routing::RoutingOutcome::DirectEvent
        ) {
            return;
        }
        Self::apply_routing_target(
            request,
            decision.selected_provider,
            decision.selected_model.as_deref(),
        );
    }

    fn apply_routing_target(request: &mut TurnRequest, provider: Provider, model: Option<&str>) {
        let switched_provider = provider != request.provider;
        let current_model = request
            .options
            .model
            .as_deref()
            .filter(|id| !id.eq_ignore_ascii_case("default"));
        let switched_model = model != current_model;
        request.provider = provider;
        request.options.model = model.map(str::to_owned);
        if switched_provider {
            request.options.permission_mode = None;
            request.options.approval_policy = None;
            request.options.collaboration_mode = None;
            request.options.reasoning_effort = None;
            request.options.fast_mode = None;
            if request.provider == Provider::Codex {
                request.agent = None;
            }
            if request.provider != Provider::Claude {
                request.worktree = None;
            }
        } else if switched_model {
            request.options.reasoning_effort = None;
            request.options.fast_mode = None;
        }
    }

    pub fn cached_transcript(&self, conversation_id: &str) -> Option<Transcript> {
        self.0
            .transcripts
            .lock()
            .unwrap()
            .get(conversation_id)
            .map(|(_, transcript)| transcript.clone())
    }

    pub fn forget_transcript(&self, conversation_id: &str) {
        self.0.transcripts.lock().unwrap().remove(conversation_id);
    }

    pub(super) fn cache_transcript(&self, conversation_id: String, transcript: &Transcript) {
        let mut cache = self.0.transcripts.lock().unwrap();
        if cache.len() >= 16
            && !cache.contains_key(&conversation_id)
            && let Some(oldest) = cache
                .iter()
                .min_by_key(|(_, (at, _))| *at)
                .map(|(key, _)| key.clone())
        {
            cache.remove(&oldest);
        }
        cache.insert(conversation_id, (Instant::now(), transcript.clone()));
    }

    pub fn agent_detail(
        &self,
        conversation_id: &str,
        agent_id: &str,
    ) -> Result<AgentDetail, String> {
        let Some(record) = self.conversation_record(conversation_id)? else {
            return Err("找不到该会话".into());
        };
        let Some(binding) = record.bindings.get(&Provider::Codex) else {
            return Err("此会话暂无 Codex 子代理记录".into());
        };
        if !engine::likely_id(agent_id) || !engine::likely_id(&binding.session_id) {
            return Err("子代理 ID 无效".into());
        }
        let agent = {
            let runs = self.0.runs.lock().unwrap();
            runs.values()
                .filter_map(|run| {
                    let state = run.view.lock().unwrap();
                    let snapshot = &state.info;
                    if snapshot.run.conversation_id != conversation_id {
                        return None;
                    }
                    let agent = std::iter::once(&snapshot.work)
                        .chain(snapshot.follow_ups.iter().map(|entry| &entry.work))
                        .find_map(|work| work.agents.iter().find(|agent| agent.id == agent_id))?;
                    Some((state.finished.is_none(), state.finished, agent.clone()))
                })
                .max_by_key(|(active, ended, _)| (*active, *ended))
                .map(|(_, _, agent)| agent)
        }
        .or_else(|| {
            let transcripts = self.0.transcripts.lock().unwrap();
            let (_, transcript) = transcripts.get(conversation_id)?;
            transcript.messages.iter().rev().find_map(|message| {
                message
                    .work
                    .agents
                    .iter()
                    .find(|agent| agent.id == agent_id)
                    .cloned()
            })
        });
        engine::codex_agent_detail(&binding.session_id, agent_id, agent)
    }

    pub fn git_status(&self, cwd: &Path) -> Result<crate::git::GitStatus, String> {
        crate::git::status(cwd)
    }

    pub fn git_diff(
        &self,
        cwd: &Path,
        request: &crate::git::GitDiffRequest,
    ) -> Result<crate::git::GitDiff, String> {
        crate::git::diff(cwd, request)
    }

    pub fn git_action(
        &self,
        cwd: &Path,
        action: &crate::git::GitAction,
    ) -> Result<crate::git::GitActionResult, String> {
        let workspace = workspace::Workspace::resolve(cwd, &[])?;
        let leases = self.0.workspaces.lock().unwrap();
        leases.admit(&workspace, None)?;
        crate::git::run_action(cwd, action)
    }

    pub fn git_generate_commit_message(
        &self,
        cwd: &Path,
        amend: bool,
        provider: Option<Provider>,
        model: Option<&str>,
        language: Option<&str>,
    ) -> Result<String, String> {
        let context = crate::git::commit_context(cwd, amend)?;
        engine::title::generate_commit_message(provider, model, &context, language)
    }

    pub fn start(&self, request: TurnRequest) -> Result<RunSummary, String> {
        self.start_for_client(request, None)
    }

    pub fn start_for_client(
        &self,
        mut request: TurnRequest,
        origin_client_id: Option<String>,
    ) -> Result<RunSummary, String> {
        let images = attachments::decode_uploads(std::mem::take(&mut request.images))
            .map_err(|error| error.to_string())?;
        let kind = if request.materials_only {
            RunKind::MaterialsHelper
        } else {
            RunKind::Interactive
        };
        self.start_with_images_for_client(request, images, origin_client_id, None, kind)
    }

    pub fn start_with_images(
        &self,
        request: TurnRequest,
        images: Vec<ImageAttachment>,
    ) -> Result<RunSummary, String> {
        let kind = if request.materials_only {
            RunKind::MaterialsHelper
        } else {
            RunKind::Interactive
        };
        self.start_with_images_for_client(request, images, None, None, kind)
    }

    pub fn follow_up_for_client(
        &self,
        run: &Run,
        mut request: FollowUpRequest,
        origin_client_id: Option<String>,
    ) -> Result<(), String> {
        let images = attachments::decode_uploads(std::mem::take(&mut request.images))
            .map_err(|error| error.to_string())?;
        self.follow_up_with_attachments(run, request, images, Vec::new(), origin_client_id)
    }

    pub fn follow_up_with_attachments(
        &self,
        run: &Run,
        request: FollowUpRequest,
        images: Vec<ImageAttachment>,
        local_files: Vec<attachments::LocalAttachment>,
        origin_client_id: Option<String>,
    ) -> Result<(), String> {
        let references = if request.conversation_reference_ids.is_empty() {
            Vec::new()
        } else {
            if run.kind != RunKind::Interactive || self.orchestrator().is_none() {
                return Err("本轮无法引用其他会话。".into());
            }
            let state = run.view.lock().unwrap();
            if state.has_client_message(request.client_message_id) {
                return Ok(());
            }
            let destination = state.info.run.conversation_id.clone();
            drop(state);
            self.resolve_references(&request.conversation_reference_ids, Some(&destination), origin_client_id.as_deref())?
        };
        run.enqueue_follow_up(
            request,
            images,
            local_files,
            references,
            origin_client_id,
            run.kind == RunKind::OrchestrationWorker,
        )
    }

    pub(crate) fn start_orchestration_worker(
        &self,
        mut request: TurnRequest,
        origin_client_id: Option<String>,
    ) -> Result<RunSummary, String> {
        request.orchestration = None;
        request.routing_enabled = Some(false);
        request.routing_mode = Some(crate::routing::SessionRoutingMode::Off);
        request.routing_group_id = None;
        self.start_with_images_for_client(
            request,
            vec![],
            origin_client_id,
            None,
            RunKind::OrchestrationWorker,
        )
    }

    fn resolve_target_permission_mode(
        &self,
        provider: Provider,
        conversation_id: Option<&str>,
    ) -> Option<String> {
        self.permission_mode(
            provider,
            &PermissionTarget {
                conversation_id: conversation_id.map(str::to_owned),
                run_id: None,
            },
        )
        .ok()
        .flatten()
    }

    fn prepare_conversation_turn(
        &self,
        request: &mut TurnRequest,
        record: &store::ConversationRecord,
        prompt: &str,
        kind: RunKind,
    ) -> Result<(), String> {
        let provider = request.provider;
        let binding = record.bindings.get(&provider);
        let is_compact = crate::routing::detect_known_event(prompt)
            == Some(crate::routing::RoutingEvent::CompactContext);
        let handoff = if is_compact {
            None
        } else {
            self.build_handoff_prompt(record, provider, binding)?
        };
        request.session_id = binding.map(|b| b.session_id.clone());
        if kind != RunKind::OrchestrationWorker {
            request.cwd.clone_from(&record.conversation.cwd);
        }
        request.project_id = None;
        request.worktree = None;
        if kind == RunKind::Interactive && request.options.permission_mode.is_none() {
            request.options.permission_mode =
                self.resolve_target_permission_mode(provider, Some(&record.conversation.id));
        }
        if provider != Provider::Codex {
            request.options.collaboration_mode = None;
        }
        validate_model_options(provider, &request.options)?;
        request.prompt = store::apply_handoff_to_prompt(handoff.as_deref(), prompt);
        Ok(())
    }

    fn find_dedup_run(&self, client_message_id: uuid::Uuid) -> Option<RunSummary> {
        let runs = self.0.runs.lock().unwrap();
        for run in runs.values() {
            let state = run.view.lock().unwrap();
            if state.info.status != Status::Failed {
                if state.info.run.client_message_id == Some(client_message_id) {
                    return Some(state.info.run.clone());
                }
                if state.info.follow_ups.iter().any(|entry| {
                    entry.client_message_id == Some(client_message_id)
                        && entry.delivery != Delivery::Unsent
                }) {
                    return Some(state.info.run.clone());
                }
            }
        }
        None
    }

    fn completed_dedup_run(
        &self,
        conv: &NaroConversation,
        target_provider: Provider,
        saved_message: (uuid::Uuid, i64, Vec<ConversationReference>),
        prompt: &str,
        model: Option<String>,
        kind: RunKind,
    ) -> RunSummary {
        let summary = RunSummary {
            id: uuid::Uuid::new_v4().to_string(),
            client_message_id: Some(saved_message.0),
            conversation_id: conv.id.clone(),
            project_id: conv.project_id.clone(),
            provider: target_provider,
            title: conv.title.clone(),
            model: model.clone(),
            routing: None,
        };
        let workspace = workspace::Workspace::resolve(&conv.cwd, &[])
            .unwrap_or_else(|_| workspace::Workspace::fallback(conv.cwd.clone()));
        let run = Arc::new(Run {
            workspace,
            cwd: conv.cwd.clone(),
            helper_lease_id: None,
            kind,
            orchestration_token: None,
            orchestrator: Default::default(),
            origin_client_id: None,
            view: Mutex::new(State {
                composer_permission: None,
                info: Snapshot {
                    run: summary.clone(),
                    initial_provider: Some(target_provider),
                    initial_model: model,
                    initial_routing: None,
                    status: Status::Complete,
                    prompt: prompt.to_owned(),
                    output: String::new(),
                    draft: String::new(),
                    text_preview: String::new(),
                    work: Work::default(),
                    images: Vec::new(),
                    local_files: Vec::new(),
                    conversation_references: saved_message.2,
                    activity: String::new(),
                    turn_elapsed_ms: Some(0),
                    active_permission_mode: None,
                    reported_model: None,
                    model_source: None,
                    error: None,
                    approval: None,
                    question: None,
                    follow_ups: Vec::new(),
                    saved_turn_seqs: vec![saved_message.1],
                },
                images: HashMap::new(),
                next_image_index: 0,
                sent: 0,
                output_bytes: 0,
                approvals: VecDeque::new(),
                questions: VecDeque::new(),
                turn_started: Instant::now(),
                finished: Some(Instant::now()),
            }),
            cancel: AtomicBool::new(false),
            revision: watch::Sender::new(RunRevision::default()),
        });
        self.0.runs.lock().unwrap().insert(summary.id.clone(), run);
        summary
    }

    /// Makes the project's bound extra folders visible to the agent.
    fn apply_project_roots(&self, request: &mut TurnRequest, project_id: &str) {
        let Ok(Some(project)) = self.project(project_id) else {
            return;
        };
        for root in project.extra_roots {
            if request.additional_directories.len() >= 16 {
                break;
            }
            if root.is_dir()
                && root != request.cwd
                && !request.additional_directories.contains(&root)
            {
                request.additional_directories.push(root);
            }
        }
    }

    fn start_with_images_for_client(
        &self,
        mut request: TurnRequest,
        images: Vec<ImageAttachment>,
        origin_client_id: Option<String>,
        helper_lease_id: Option<String>,
        kind: RunKind,
    ) -> Result<RunSummary, String> {
        if self.0.restarting_for_update.load(Ordering::Relaxed) {
            return Err("Naro 正在重启更新，请稍后重试".into());
        }
        if request.materials_only {
            if !images.is_empty() {
                return Err("Materials-only accepts prompt text only".into());
            }
            engine::validate_materials_request(&request)?;
            engine::require_helper_materials(request.provider)?;
        }
        if helper_lease_id.is_some()
            && (!request.additional_directories.is_empty() || request.worktree.is_some())
        {
            return Err("Helper runs must stay inside their leased workspace".into());
        }
        let has_references = !request.conversation_reference_ids.is_empty();
        if has_references
            && (kind != RunKind::Interactive || helper_lease_id.is_some()
                || request.helper_tools.is_some() || self.orchestrator().is_none())
        {
            return Err("本轮无法引用其他会话。".into());
        }
        validate_message(&mut request.prompt, &images, &request.local_files, has_references)?;
        if request.additional_directories.len() > 16 || request.context_files.len() > 16 {
            return Err("Too many context paths".into());
        }
        for path in &request.additional_directories {
            if !path.is_absolute() || !path.is_dir() {
                return Err("Additional directory must exist and be absolute".into());
            }
        }
        for path in &request.context_files {
            if !path.is_absolute()
                || !path.is_file()
                || path.metadata().map_or(true, |m| m.len() > 1024 * 1024)
            {
                return Err(
                    "Context file must be an existing absolute file no larger than 1 MiB".into(),
                );
            }
        }
        if request.agent.as_deref().is_some_and(|s| {
            s.is_empty() || s.len() > 128 || s.starts_with('-') || s.chars().any(char::is_control)
        }) {
            return Err("Invalid agent name".into());
        }
        let default_provider = request.provider;
        let default_options = request.options.clone();
        let default_model = default_options
            .model
            .clone()
            .filter(|id| !id.eq_ignore_ascii_case("default"));
        let requested_worktree = request.worktree.clone();
        let clean_prompt = request.prompt.trim().to_owned();

        if let Some(cmid) = request.client_message_id
            && let Some(existing) = self.find_dedup_run(cmid)
        {
            return Ok(existing);
        }

        // Serialize starts with archive and delete operations on the same conversation.
        let _conv_guard = request
            .conversation_id
            .as_deref()
            .map(|id| self.reserve_conversation(id))
            .transpose()?;
        let saved = match (request.conversation_id.as_deref(), request.client_message_id) {
            (Some(id), Some(message_id)) => self.completed_client_message(id, message_id)?,
            _ => None,
        };
        let references = if saved.is_none() {
            self.resolve_references(&request.conversation_reference_ids, request.conversation_id.as_deref(), origin_client_id.as_deref())?
        } else {
            Vec::new()
        };

        if request.conversation_id.is_none() && request.cwd.is_absolute() && request.cwd.is_dir() {
            let candidate =
                workspace::Workspace::resolve(&request.cwd, &request.additional_directories)?;
            let leases = self.0.workspaces.lock().unwrap();
            leases.admit(&candidate, helper_lease_id.as_deref())?;
        }
        let mut created_fresh_conversation = false;
        let mut initial_routing = None;
        let (conversation_id, project_id, title, conv_worktree) = if kind == RunKind::MaterialsHelper {
            request.project_id = None;
            (
                String::new(),
                String::new(),
                engine::short(&clean_prompt, 120),
                requested_worktree.clone(),
            )
        } else if let Some(cid) = request.conversation_id.clone() {
            let Some(record) = self.conversation_record(&cid)? else {
                return Err("找不到该会话，请刷新列表".into());
            };
            if let Some(cmid) = request.client_message_id
                && let Some((seq, references)) = saved
            {
                return Ok(self.completed_dedup_run(
                    &record.conversation,
                    default_provider,
                    (cmid, seq, references),
                    &clean_prompt,
                    default_model,
                    kind,
                ));
            }
            let (effective_mode, effective_group_id, routing_changed) =
                Self::resolve_routing_selection(
                    request.routing_mode,
                    request.routing_group_id.as_deref(),
                    request.routing_enabled,
                    record.conversation.routing_mode,
                    record.conversation.routing_group_id.as_deref(),
                );
            if routing_changed {
                let _ = self.update_conversation_routing(
                    &cid,
                    effective_mode,
                    effective_group_id.as_deref(),
                );
            }
            if !request.materials_only {
                let no_cancel = AtomicBool::new(false);
                initial_routing = self.resolve_turn_routing(
                    effective_mode,
                    effective_group_id.as_deref(),
                    &clean_prompt,
                    Some(&cid),
                    default_provider,
                    &default_options,
                    request.agent.is_none(),
                    &no_cancel,
                );
                Self::apply_routing_decision(&mut request, initial_routing.as_ref());
            }
            self.prepare_conversation_turn(&mut request, &record, &clean_prompt, kind)?;
            if kind == RunKind::Interactive {
                self.apply_project_roots(&mut request, &record.conversation.project_id);
            }
            (
                record.conversation.id,
                record.conversation.project_id,
                record.conversation.title,
                record.conversation.worktree,
            )
        } else {
            let (effective_mode, effective_group_id, _) = Self::resolve_routing_selection(
                request.routing_mode,
                request.routing_group_id.as_deref(),
                request.routing_enabled,
                crate::routing::SessionRoutingMode::Inherit,
                None,
            );
            if !request.materials_only {
                let no_cancel = AtomicBool::new(false);
                initial_routing = self.resolve_turn_routing(
                    effective_mode,
                    effective_group_id.as_deref(),
                    &clean_prompt,
                    None,
                    default_provider,
                    &default_options,
                    request.agent.is_none() && requested_worktree.is_none(),
                    &no_cancel,
                );
                Self::apply_routing_decision(&mut request, initial_routing.as_ref());
            }
            let target_provider = request.provider;
            let configured_model = request
                .options
                .model
                .clone()
                .filter(|id| !id.eq_ignore_ascii_case("default"));
            let project = if let Some(pid) = request.project_id.as_deref() {
                if let Some(existing) = self.project(pid)? {
                    if !request.cwd.is_absolute() || !request.cwd.is_dir() {
                        request.cwd = existing.root_path.clone();
                    }
                    existing
                } else {
                    self.ensure_project(&request.cwd, None)?
                }
            } else {
                self.ensure_project(&request.cwd, None)?
            };
            if !request.cwd.is_absolute() || !request.cwd.is_dir() {
                return Err("在电脑上选择一个存在的工作目录".into());
            }
            if kind == RunKind::Interactive && request.options.permission_mode.is_none() {
                request.options.permission_mode =
                    self.resolve_target_permission_mode(target_provider, None);
            }
            let initial_title = engine::short(&clean_prompt, 120);
            let record = self.create_conversation(
                &project.id,
                &request.cwd,
                request.worktree.as_deref(),
                &initial_title,
                false,
                target_provider,
                configured_model.as_deref(),
                request.options.reasoning_effort.as_deref(),
                request.options.fast_mode,
                effective_mode,
                effective_group_id.as_deref(),
                default_provider,
                default_model.as_deref(),
                default_options.reasoning_effort.as_deref(),
                default_options.fast_mode,
                Some(&clean_prompt),
                kind == RunKind::OrchestrationWorker,
            )?;
            request.session_id = None;
            request.project_id = None;
            if kind == RunKind::Interactive {
                if let Some(mode) = request.options.permission_mode.as_deref() {
                    let _ = self.save_initial_permission(&record.conversation.id, target_provider, mode);
                }
                self.apply_project_roots(&mut request, &project.id);
            }
            created_fresh_conversation = true;
            (
                record.conversation.id,
                record.conversation.project_id,
                record.conversation.title,
                record.conversation.worktree,
            )
        };

        let target_provider = request.provider;
        if let Some(name) = request.worktree.as_deref()
            && (target_provider != Provider::Claude
                || (!created_fresh_conversation && request.conversation_id.is_some())
                || !engine::likely_id(name))
        {
            if created_fresh_conversation && !conversation_id.is_empty() {
                let _ = self.delete_conversation(&conversation_id);
            }
            return Err(
                "A worktree requires a new Claude Code session and a simple worktree name".into(),
            );
        }
        if target_provider != Provider::Antigravity {
            for path in std::mem::take(&mut request.context_files) {
                request.local_files.push(attachments::LocalAttachment {
                    path: path.to_string_lossy().into_owned(),
                    directory: false,
                });
            }
        }
        if target_provider == Provider::Codex && request.agent.is_some() {
            if created_fresh_conversation && !conversation_id.is_empty() {
                let _ = self.delete_conversation(&conversation_id);
            }
            return Err("Codex does not expose a session agent selector in this protocol".into());
        }
        if target_provider != Provider::Codex {
            request.options.collaboration_mode = None;
        }
        if let Err(error) = validate_model_options(target_provider, &request.options) {
            if created_fresh_conversation && !conversation_id.is_empty() {
                let _ = self.delete_conversation(&conversation_id);
            }
            return Err(error);
        }
        let configured_model = request
            .options
            .model
            .clone()
            .filter(|id| !id.eq_ignore_ascii_case("default"));

        if !request.cwd.is_absolute() || !request.cwd.is_dir() {
            if created_fresh_conversation && !conversation_id.is_empty() {
                let _ = self.delete_conversation(&conversation_id);
            }
            return Err("在电脑上选择一个存在的工作目录".into());
        }

        let summary = RunSummary {
            id: uuid::Uuid::new_v4().to_string(),
            client_message_id: request.client_message_id,
            conversation_id: conversation_id.clone(),
            project_id,
            provider: target_provider,
            model: configured_model.clone(),
            routing: initial_routing.clone(),
            title,
        };
        let workspace =
            workspace::Workspace::resolve(&request.cwd, &request.additional_directories)?;

        // Smart Teams: activate the coordinator lifecycle ONLY for team turns.
        // Ordinary single conversations resolve to Ok(None) and stay 100% untouched.
        let mut orchestrator_weak = crate::orchestration::WeakOrchestrator::default();
        let orchestration_token: Option<String> = if kind == RunKind::Interactive
            && (created_fresh_conversation || !self.is_worker_conversation(&conversation_id)?)
        {
            match self.orchestrator() {
                Some(host) => {
                    orchestrator_weak = host.downgrade();
                    host.prepare_coordinator(&mut request, &summary.id, origin_client_id.clone())?
                }
                None => None,
            }
        } else {
            None
        };

        let initial_images = images.clone();
        let initial_local_files = request.local_files.clone();
        let run = Arc::new(Run {
            workspace,
            cwd: request.cwd.clone(),
            helper_lease_id,
            kind,
            orchestration_token,
            orchestrator: orchestrator_weak,
            origin_client_id: origin_client_id.clone(),
            view: Mutex::new(State {
                composer_permission: request.options.permission_mode.clone(),
                info: Snapshot {
                    run: summary.clone(),
                    initial_provider: Some(target_provider),
                    initial_model: configured_model.clone(),
                    initial_routing,
                    status: Status::Running,
                    prompt: clean_prompt.clone(),
                    output: String::new(),
                    draft: String::new(),
                    text_preview: String::new(),
                    work: Work::default(),
                    images: image_names(&images),
                    local_files: request.local_files.clone(),
                    conversation_references: references.clone(),
                    activity: "正在连接 CLI".into(),
                    turn_elapsed_ms: None,
                    active_permission_mode: None,
                    reported_model: None,
                    model_source: None,
                    error: None,
                    approval: None,
                    question: None,
                    follow_ups: Vec::new(),
                    saved_turn_seqs: Vec::new(),
                },
                images: images.iter().cloned().enumerate().collect(),
                next_image_index: images.len(),
                sent: 0,
                output_bytes: 0,
                approvals: VecDeque::new(),
                questions: VecDeque::new(),
                turn_started: Instant::now(),
                finished: None,
            }),
            cancel: AtomicBool::new(false),
            revision: watch::Sender::new(RunRevision::default()),
        });

        let run_ctx = TurnRunContext {
            conversation_id: (!conversation_id.is_empty()).then(|| conversation_id.clone()),
            clean_prompt,
            references,
            reference_client_id: origin_client_id,
            client_message_id: request.client_message_id,
            worktree: conv_worktree,
            default_provider,
            default_model,
            routing_default_options: default_options.clone(),
            default_reasoning_effort: default_options.reasoning_effort,
            default_fast_mode: default_options.fast_mode,
            initial_images,
            initial_local_files,
        };
        let admit = (|| -> Result<Option<checkpoints::Lease>, String> {
            let leases = self.0.workspaces.lock().unwrap();
            leases.admit(&run.workspace, run.helper_lease_id.as_deref())?;
            if !request.materials_only {
                engine::ensure_cli_available(target_provider)?;
            }
            let mut runs = self.0.runs.lock().unwrap();
            if self.0.restarting_for_update.load(Ordering::Relaxed) {
                return Err("Naro 正在重启更新，请稍后重试".into());
            }
            runs.retain(|_, run| {
                run.view
                    .lock()
                    .unwrap()
                    .finished
                    .is_none_or(|at| at.elapsed() < Duration::from_secs(300))
            });
            let active = runs
                .values()
                .filter_map(|run| {
                    let state = run.view.lock().unwrap();
                    (state.info.status == Status::Running).then(|| state.info.run.clone())
                })
                .collect::<Vec<_>>();
            if !summary.conversation_id.is_empty()
                && active
                    .iter()
                    .any(|running| running.conversation_id == summary.conversation_id)
            {
                return Err("此会话正在另一窗口或设备运行".into());
            }
            if active.len() >= 16 || runs.len() >= 128 {
                return Err("运行任务过多，请稍后重试".into());
            }
            let checkpoint = if let Some(conv_id) = run_ctx.conversation_id.as_deref() {
                let lease = checkpoints::Lease::new(&self.state_dir()?, &summary.id)?;
                let segments = run.view.lock().unwrap().turn_segments(0, &request, &run_ctx);
                self.save_turn_checkpoints(
                    conv_id,
                    &summary.id,
                    0,
                    request.session_id.as_deref().unwrap_or(""),
                    &segments,
                )?;
                Some(lease)
            } else {
                None
            };
            runs.insert(summary.id.clone(), run.clone());
            if kind == RunKind::Interactive {
                self.notify_task_share_change();
            }
            Ok(checkpoint)
        })();
        let checkpoint = match admit {
            Ok(checkpoint) => checkpoint,
            Err(error) => {
                if created_fresh_conversation && !conversation_id.is_empty() {
                    let _ = self.delete_conversation(&conversation_id);
                }
                return Err(error);
            }
        };

        if created_fresh_conversation && kind == RunKind::Interactive {
            self.generate_title(
                run.clone(),
                conversation_id.clone(),
                target_provider,
                configured_model,
                &run_ctx.clean_prompt,
            );
        }

        let service = self.clone();
        let start = std::thread::Builder::new()
            .name(format!("narolink-{}", request.provider.label()))
            .spawn(move || {
                let _checkpoint = checkpoint;
                service.run_turns(&run, request, images, run_ctx)
            });
        if start.is_err() {
            self.0.runs.lock().unwrap().remove(&summary.id);
            if created_fresh_conversation {
                let _ = self.delete_conversation(&conversation_id);
            } else {
                let _ = self.discard_turn_checkpoints(&summary.id);
            }
            return Err("无法启动 CLI 后台任务".into());
        }
        Ok(summary)
    }

    fn run_turns(
        &self,
        run: &Arc<Run>,
        mut request: TurnRequest,
        mut images: Vec<ImageAttachment>,
        mut ctx: TurnRunContext,
    ) {
        let run_id = run.view.lock().unwrap().info.run.id.clone();
        let mut persisted_segments: usize = 0;
        let mut retried_without_binding = false;
        let turn_cancelled = loop {
            let (routed_segment, routed_tasks) = {
                let state = run.view.lock().unwrap();
                let tasks = state.info.run.routing.as_ref().map(|decision| decision.tasks.clone());
                (state.sent, tasks.unwrap_or_default())
            };
            // Only ordinary local turns may acquire the paired document. The lease
            // is exclusive, expires with this CLI call and follows cancellation.
            let host = self.orchestrator();
            let browser = host
                .as_ref()
                .filter(|_| {
                    routed_tasks.is_empty()
                        && run.kind == RunKind::Interactive
                        && run.origin_client_id.is_none()
                        && !request.materials_only
                        && request.helper_tools.is_none()
                        && !matches!(
                            request.options.permission_mode.as_deref(),
                            Some("plan" | "read-only" | "dontAsk")
                        )
                        && request.options.collaboration_mode
                            != Some(engine::CollaborationMode::Plan)
                })
                .and_then(|host| {
                    let weak = Arc::downgrade(run);
                    host.browser().bind(host.browser_endpoint(), move || {
                        weak.upgrade().is_some_and(|run| !run.is_cancelled())
                    })
                });
            let browser_token = browser.as_ref().map(|conn| conn.token.clone());
            let mut engine_request = request.clone();
            if browser.is_some() {
                engine_request.helper_tools = browser;
            }
            let reference_tool = host.as_ref().and_then(|host| {
                if run.kind != RunKind::Interactive || run.helper_lease_id.is_some() {
                    return None;
                }
                let conversation_id = ctx.conversation_id.as_deref()?;
                let mut sources = self.recent_reference_ids(conversation_id).unwrap_or_default();
                sources.extend(ctx.references.iter().map(|reference| reference.id.clone()));
                if sources.is_empty() {
                    return None;
                }
                host.bind_reference_tool(
                    run,
                    sources,
                    ctx.reference_client_id.clone(),
                    &mut engine_request.helper_tools,
                )
            });
            let turn_native_session = Mutex::new(if routed_tasks.is_empty() {
                request.session_id.clone()
            } else {
                None
            });
            let checkpoint_write = Mutex::new(());
            let save_checkpoint = || -> Result<(), String> {
                let Some(conv_id) = &ctx.conversation_id else {
                    return Ok(());
                };
                // A steering acknowledgement and the periodic save can arrive together.
                let _write = checkpoint_write.lock().unwrap();
                let native_session = turn_native_session.lock().unwrap().clone();
                let segments = run
                    .view
                    .lock()
                    .unwrap()
                    .turn_segments(persisted_segments, &request, &ctx);
                self.save_turn_checkpoints(
                    conv_id,
                    &run_id,
                    persisted_segments,
                    native_session.as_deref().unwrap_or(""),
                    &segments,
                )
            };
            let turn_native_cwd: Mutex<Option<PathBuf>> = Mutex::new(None);
            let event = |task_index, event| match event {
                Event::Session { id, .. } => {
                    *turn_native_session.lock().unwrap() = Some(id.clone());
                    let native_cwd =
                        if request.provider == Provider::Claude && request.worktree.is_some() {
                            engine::inventory(Provider::Claude)
                                .ok()
                                .and_then(|inventory| {
                                    inventory.sessions.into_iter().find(|s| s.id == id)
                                })
                                .map(|s| s.cwd)
                        } else {
                            None
                        };
                    if let Some(cwd) = &native_cwd {
                        *turn_native_cwd.lock().unwrap() = Some(cwd.clone());
                    }
                    let current_model = {
                        let state = run.view.lock().unwrap();
                        state
                            .info
                            .reported_model
                            .clone()
                            .or_else(|| state.info.run.model.clone())
                    };
                    if let Some(conv_id) = &ctx.conversation_id {
                        if let Some(mode) = &request.options.permission_mode {
                            let _ =
                                self.save_initial_permission(conv_id, request.provider, mode);
                        }
                        if let Err(error) = self.upsert_conversation_binding(
                            conv_id,
                            request.provider,
                            &id,
                            None,
                            current_model.as_deref(),
                        ) {
                            eprintln!("Naro: {error}");
                        }
                    }
                    // Anchor the coordinator context to the Naro conversation id
                    // (priority) with the native session id as fallback, so it matches
                    // what `wake_loop` passes as `TurnRequest.conversation_id`.
                    if let Some(token) = &run.orchestration_token
                        && let Some(host) = self.orchestrator()
                    {
                        host.coordinator_session_started(
                            token,
                            &id,
                            ctx.conversation_id.as_deref(),
                        );
                    }
                }
                Event::Model(model) => {
                    let mut state = run.edit(false);
                    let sent = state.sent;
                    let no_reported = state.info.reported_model.is_none();
                    if sent == 0 {
                        if state.info.initial_model.is_none() || no_reported {
                            state.info.initial_model = Some(model.clone());
                        }
                    } else if let Some(entry) = state.info.follow_ups.get_mut(sent - 1)
                        && (entry.model.is_none() || no_reported)
                    {
                        entry.model = Some(model.clone());
                    }
                    if state.info.run.model.as_ref() != Some(&model) {
                        state.info.run.model = Some(model);
                    }
                }
                Event::ReportedModel { model, source } => {
                    let mut state = run.edit(false);
                    let sent = state.sent;
                    if sent == 0 {
                        state.info.initial_model = Some(model.clone());
                    } else if let Some(entry) = state.info.follow_ups.get_mut(sent - 1) {
                        entry.model = Some(model.clone());
                    }
                    state.info.record_reported_model(model, source);
                }
                Event::PermissionMode(mode) => {
                    let mut state = run.edit(false);
                    if state
                        .info
                        .active_permission_mode
                        .as_ref()
                        .is_none_or(|choice| choice.id != mode.id)
                    {
                        state.info.active_permission_mode = Some(mode);
                    }
                }
                Event::Title(title) => {
                    if let Some(conv_id) = &ctx.conversation_id {
                        self.publish_title(conv_id, title, false);
                    }
                }
                Event::Text(text) => {
                    let mut state = run.edit(true);
                    state.append_text(&text);
                }
                Event::Answer(text) => {
                    let mut state = run.edit(false);
                    state.info.draft.clear();
                    if !text.is_empty() {
                        if !state.output().is_empty() {
                            state.append_text("\n\n");
                        }
                        state.append_text(&text);
                    }
                }
                Event::TextPreview(text) => {
                    let mut state = run.edit(true);
                    let limit = (4 * 1024 * 1024usize)
                        .saturating_sub(state.output_bytes + state.info.text_preview.len());
                    state.info.text_preview.push_str(engine::cut(&text, limit));
                    if !state.info.text_preview.is_empty() {
                        state.info.activity = "正在回复".into();
                    }
                }
                Event::CommitTextPreview(text) => {
                    let mut state = run.edit(false);
                    state.info.text_preview.clear();
                    if !text.is_empty() {
                        state.append_text(&text);
                    }
                }
                Event::Draft(text) => {
                    let mut state = run.edit(true);
                    let limit = (4 * 1024 * 1024usize)
                        .saturating_sub(state.output_bytes + state.info.draft.len());
                    state.info.draft.push_str(engine::cut(&text, limit));
                    if !state.info.draft.is_empty() {
                        state.info.activity = "正在回复".into();
                    }
                }
                Event::Step(mut step) => {
                    let mut state = run.edit(false);
                    step.after = state
                        .info
                        .follow_ups
                        .get(state.sent.wrapping_sub(1))
                        .map(|entry| entry.id.clone());
                    step.text_offset = Some(state.output().chars().count());
                    let work = state.work_for_step(&step.id);
                    let streaming_thought_append = step.kind.is_thinking()
                        && step.status == StepStatus::Running
                        && work.steps.iter().any(|existing| {
                            existing.id == step.id
                                && existing.kind.is_thinking()
                                && existing.status == StepStatus::Running
                        });
                    work.record(step);
                    state.info.activity = work
                        .steps
                        .iter()
                        .rev()
                        .find(|step| step.status == StepStatus::Running)
                        .map_or("正在回复", |step| step.kind.activity())
                        .into();
                    if streaming_thought_append {
                        state.urgent = false;
                    }
                }
                Event::Agent(agent) => {
                    let mut state = run.edit(false);
                    state
                        .work_for(|work| work.agents.iter().any(|entry| entry.id == agent.id))
                        .record_agent(agent);
                }
                Event::AgentActivity(mut activity) => {
                    let mut state = run.edit(false);
                    activity.text_offset = Some(state.output().chars().count());
                    state
                        .work_for(|work| {
                            work.agent_activity
                                .iter()
                                .any(|entry| entry.id == activity.id)
                        })
                        .record_agent_activity(activity);
                }
                Event::Changes(changes) => run.edit(false).work().add_changes(changes),
                Event::Context(context) => run.edit(false).work().context = Some(context),
                Event::Plan(plan) => run.edit(false).work().plan = plan,
                Event::OutputImage(path) => run.edit(false).work().add_image(path),
                Event::Activity(label) => run.edit(false).info.activity = label,
                Event::Steered { id, result } => {
                    let mut state = run.edit(false);
                    let mut delivered = false;
                    if let Some(index) = state
                        .info
                        .follow_ups
                        .iter()
                        .position(|entry| entry.id == id)
                    {
                        match result {
                            Ok(()) => {
                                state.mark_sent(index);
                                delivered = true;
                            }
                            Err(error) => state.mark_unsent(index, error),
                        }
                    }
                    drop(state);
                    if delivered && let Err(error) = save_checkpoint() {
                        eprintln!("Naro: {error}");
                    }
                }
                Event::Approve {
                    title,
                    details,
                    answer,
                } => {
                    let mut state = run.edit(false);
                    state.approvals.push_back(PendingApproval {
                        display: Approval {
                            id: uuid::Uuid::new_v4().to_string(),
                            title,
                            details,
                            options: Vec::new(),
                        },
                        reply: PendingApprovalReply::Binary(answer),
                        task_index,
                    });
                }
                Event::ApproveOptions {
                    request_id,
                    title,
                    details,
                    options,
                    reply,
                } => {
                    let mut state = run.edit(false);
                    if !state.approvals.iter().any(|item| {
                        item.task_index == task_index && matches!(&item.reply, PendingApprovalReply::Options { request_id: id, .. } if *id == request_id)
                    }) {
                        state.approvals.push_back(PendingApproval {
                            display: Approval {
                                id: uuid::Uuid::new_v4().to_string(),
                                title,
                                details,
                                options,
                            },
                            reply: PendingApprovalReply::Options { request_id, reply },
                            task_index,
                        });
                    }
                }
                Event::Ask {
                    request_id,
                    questions,
                    reply,
                } => {
                    let mut state = run.edit(false);
                    if !state
                        .questions
                        .iter()
                        .any(|item| item.task_index == task_index && item.request_id == request_id)
                    {
                        state.questions.push_back(PendingQuestion {
                            request_id,
                            display: QuestionRequest {
                                id: uuid::Uuid::new_v4().to_string(),
                                questions,
                            },
                            reply,
                            task_index,
                        });
                    }
                }
                Event::ResolveRequest(request_id) => {
                    let mut state = run.edit(false);
                    state.questions.retain(|item| item.task_index != task_index || item.request_id != request_id);
                    state.approvals.retain(|item| {
                        item.task_index != task_index || !matches!(&item.reply, PendingApprovalReply::Options { request_id: id, .. } if *id == request_id)
                    });
                }
            };
            let next_steering = || {
                let mut state = run.edit(false);
                while let Some(index) = state.pending(SendMode::Steer) {
                    let client_id = state.info.follow_ups[index].origin_client_id.clone();
                    if !self.is_client_authorized(client_id.as_deref()) {
                        state.mark_unsent(index, "发起此消息的设备已被撤销授权。".into());
                        continue;
                    }
                    return Some(state.input(index));
                }
                None
            };
            let main_event = |message| event(None, message);
            let turn = Turn {
                cancel: &run.cancel,
                images: &images,
                emit: &main_event,
                next_steering: &next_steering,
            };
            let mut execute = || {
                #[cfg(test)]
                if !self.0.test_cli_enabled {
                    return Err("Native CLI execution is disabled for this test fixture".into());
                }
                if !ctx.references.is_empty() && reference_tool.is_none() {
                    Err("本轮无法引用其他会话。".into())
                } else if routed_tasks.is_empty() {
                    if !ctx.references.is_empty() {
                        engine_request.prompt =
                            references::with_references(&request.prompt, &ctx.references)
                                .into_owned();
                    }
                    engine::check_cancel(turn.cancel)
                        .and_then(|()| engine::run(&engine_request, &turn))
                } else {
                    self.run_routed_tasks(
                        run,
                        &engine_request,
                        &ctx,
                        &turn,
                        routed_segment,
                        &routed_tasks,
                        &event,
                    )
                }
            };
            let mut result = if ctx.conversation_id.is_some() {
                // The first prompt is already durable. Save a queued prompt before calling its CLI.
                let ready = if persisted_segments > 0 {
                    save_checkpoint()
                } else {
                    Ok(())
                };
                ready.and_then(|()| {
                    checkpoints::during_turn(run.subscribe(), &save_checkpoint, execute)
                })
            } else {
                execute()
            };
            drop(reference_tool);
            if let Some(token) = &browser_token {
                host.as_ref().unwrap().browser().cancel_turn(token);
            }
            if let Some(cwd) = turn_native_cwd.into_inner().unwrap() {
                request.cwd = cwd;
            }
            let current_native_session = turn_native_session.into_inner().unwrap();
            let cancelled = run.cancel.load(Ordering::Acquire);

            // Auto-recover when a cached native CLI session has been deleted or expired.
            if result.is_err()
                && !cancelled
                && browser_token.is_none()
                && !retried_without_binding
                && routed_tasks.is_empty()
                && request.session_id.is_some()
                && let Some(conv_id) = ctx.conversation_id.as_deref()
            {
                let has_output = {
                    let state = run.view.lock().unwrap();
                    if state.sent == 0 {
                        !state.info.output.is_empty()
                            || !state.info.draft.is_empty()
                            || !state.info.work.is_empty()
                    } else {
                        let entry = &state.info.follow_ups[state.sent - 1];
                        !entry.output.is_empty()
                            || !state.info.draft.is_empty()
                            || !entry.work.is_empty()
                    }
                };
                if !has_output {
                    retried_without_binding = true;
                    let _ = self.clear_conversation_binding(conv_id, request.provider);
                    if let Ok(Some(record)) = self.conversation_record(conv_id)
                        && self
                            .prepare_conversation_turn(&mut request, &record, &ctx.clean_prompt, run.kind)
                            .is_ok()
                    {
                        let mut state = run.edit(false);
                        state.info.activity = "正在恢复上下文并重建引擎会话".into();
                        drop(state);
                        continue;
                    }
                }
            }
            retried_without_binding = false;

            // Collect every newly completed segment (initial turn + any steered follow-ups)
            // so each prompt/reply pair is stored as its own ordered `turn_seq`.
            let first_segment = persisted_segments;
            let segments_to_persist: Vec<TurnSegmentToPersist> = {
                let mut state = run.edit(false);
                state.info.work.finish(cancelled);
                for entry in &mut state.info.follow_ups {
                    entry.work.finish(cancelled);
                }
                state.approvals.clear();
                state.questions.clear();
                state.close_steering();

                let segments = state.turn_segments(first_segment, &request, &ctx);
                state.info.draft.clear();
                segments
            };
            persisted_segments += segments_to_persist.len();

            // Commit conversation turns before either finish path below publishes
            // terminal status to the worker monitor and desktop history readers.
            if let Some(conv_id) = &ctx.conversation_id {
                let status = if cancelled {
                    "stopped"
                } else if result.is_ok() {
                    "completed"
                } else {
                    "failed"
                };
                let saved = (|| -> Result<(), String> {
                    let native_sid = current_native_session.as_deref().unwrap_or("");
                    self.update_conversation_cwd(conv_id, &request.cwd, ctx.worktree.as_deref())?;
                    let seg_count = segments_to_persist.len();
                    for (idx, seg) in segments_to_persist.iter().enumerate() {
                        let is_last = idx + 1 == seg_count;
                        let turn_seq = self.record_conversation_turn(
                            conv_id,
                            seg.record(
                                native_sid,
                                if is_last { status } else { "completed" },
                                if is_last && !cancelled {
                                    result.as_ref().err().map(String::as_str)
                                } else {
                                    None
                                },
                            ),
                            Some((&run_id, first_segment + idx)),
                        )?;
                        run.edit(false).info.saved_turn_seqs.push(turn_seq);
                        if seg.user_intervention
                            && !cancelled
                            && (!is_last || result.is_ok())
                            && let Some(host) = &host
                        {
                            let changed_files = seg.assistant_work.changes.iter()
                                .map(|change| change.path.clone())
                                .collect::<Vec<_>>();
                            host.on_direct_worker_turn_finished(
                                seg.provider,
                                conv_id,
                                &seg.user_text,
                                &seg.assistant_text,
                                &changed_files,
                                false,
                            );
                        }
                    }
                    Ok(())
                })();
                if let Err(error) = saved {
                    eprintln!("Naro: {error}");
                    if result.is_ok() {
                        result = Err(error);
                    }
                }
            }

            // Advance to next queued follow-up if present.
            if result.is_ok()
                && !cancelled
                && let Some(conv_id) = ctx.conversation_id.clone()
            {
                let next_turn = {
                    let mut state = run.edit(false);
                    let mut next_index = None;
                    while let Some(index) = state.pending(SendMode::Queue) {
                        let client_id = state.info.follow_ups[index].origin_client_id.clone();
                        if !self.is_client_authorized(client_id.as_deref()) {
                            state.mark_unsent(index, "发起此消息的设备已被撤销授权。".into());
                            continue;
                        }
                        next_index = Some(index);
                        break;
                    }
                    next_index.map(|index| {
                        let next = state.input(index);
                        let next_provider = state.info.follow_ups[index]
                            .default_provider
                            .or(state.info.follow_ups[index].provider)
                            .unwrap_or(ctx.default_provider);
                        let next_client_message_id = state.info.follow_ups[index].client_message_id;
                        let next_origin_client_id = state.info.follow_ups[index].origin_client_id.clone();
                        let next_options = state.info.follow_ups[index].options.take();
                        let next_routing_enabled = state.info.follow_ups[index].routing_enabled;
                        let next_routing_mode = state.info.follow_ups[index].routing_mode;
                        let next_routing_group_id =
                            state.info.follow_ups[index].routing_group_id.clone();
                        let routing_likely = next_routing_mode
                            == Some(crate::routing::SessionRoutingMode::Group)
                            || next_routing_enabled == Some(true)
                            || (next_routing_mode != Some(crate::routing::SessionRoutingMode::Off)
                                && next_routing_enabled != Some(false)
                                && state.info.run.routing.is_some());
                        let display_model = next_options
                            .as_ref()
                            .and_then(|o| o.model.clone())
                            .or_else(|| state.info.follow_ups[index].model.clone())
                            .filter(|id| !id.eq_ignore_ascii_case("default"));
                        state.info.follow_ups[index].provider = Some(next_provider);
                        state.info.follow_ups[index].model = display_model.clone();
                        state.info.run.provider = next_provider;
                        state.info.run.model = display_model;
                        state.info.run.routing = None;
                        state.mark_sent(index);
                        state.info.activity = if routing_likely {
                            "正在判断任务路由".into()
                        } else if next_provider != request.provider {
                            format!("正在切换到 {}", next_provider.label())
                        } else {
                            "正在发送队列中的消息".into()
                        };
                        state.info.active_permission_mode = None;
                        state.info.reported_model = None;
                        state.info.model_source = None;
                        state.info.draft.clear();
                        (
                            index,
                            next,
                            next_provider,
                            next_options,
                            next_routing_enabled,
                            next_routing_mode,
                            next_routing_group_id,
                            next_client_message_id,
                            next_origin_client_id,
                        )
                    })
                };
                if let Some((
                    follow_up_idx,
                    next,
                    next_default_provider,
                    next_options,
                    next_routing_enabled,
                    next_routing_mode,
                    next_routing_group_id,
                    next_client_message_id,
                    next_origin_client_id,
                )) = next_turn
                {
                    let prepare_result = (|| -> Result<_, String> {
                        let record = self
                            .conversation_record(&conv_id)?
                            .ok_or("找不到原 Naro 会话，已保留队列消息")?;
                        if run.kind == RunKind::OrchestrationWorker {
                            self.prepare_conversation_turn(&mut request, &record, &next.prompt, run.kind)?;
                            return Ok((None, request.options.clone()));
                        }
                        let (effective_mode, effective_group_id, routing_changed) =
                            Self::resolve_routing_selection(
                                next_routing_mode,
                                next_routing_group_id.as_deref(),
                                next_routing_enabled,
                                record.conversation.routing_mode,
                                record.conversation.routing_group_id.as_deref(),
                            );
                        if routing_changed {
                            let _ = self.update_conversation_routing(
                                &conv_id,
                                effective_mode,
                                effective_group_id.as_deref(),
                            );
                        }
                        let default_opts = next_options.unwrap_or(ModelOptions {
                            model: None,
                            reasoning_effort: None,
                            fast_mode: None,
                            permission_mode: None,
                            approval_policy: None,
                            collaboration_mode: None,
                        });
                        request.provider = next_default_provider;
                        request.options = default_opts.clone();
                        let decision = self.resolve_turn_routing(
                            effective_mode,
                            effective_group_id.as_deref(),
                            &next.prompt,
                            Some(&conv_id),
                            next_default_provider,
                            &default_opts,
                            request.agent.is_none(),
                            &run.cancel,
                        );
                        Self::apply_routing_decision(&mut request, decision.as_ref());
                        engine::ensure_cli_available(request.provider)?;
                        self.prepare_conversation_turn(&mut request, &record, &next.prompt, run.kind)?;
                        Ok((decision, default_opts))
                    })();
                    match prepare_result {
                        Ok((decision, default_opts)) => {
                            let chosen_provider = request.provider;
                            let chosen_model = request
                                .options
                                .model
                                .clone()
                                .filter(|id| !id.eq_ignore_ascii_case("default"));
                            {
                                let mut state = run.edit(false);
                                if let Some(entry) = state.info.follow_ups.get_mut(follow_up_idx) {
                                    entry.provider = Some(chosen_provider);
                                    entry.model = chosen_model.clone();
                                    entry.routing = decision.clone();
                                }
                                state.info.run.provider = chosen_provider;
                                state.info.run.model = chosen_model;
                                state.info.run.routing = decision;
                                state.info.activity = format!("正在切换到 {}", chosen_provider.label());
                            }
                            let (entry_default_model, entry_default_effort, entry_default_fast) = {
                                let state = run.view.lock().unwrap();
                                state
                                    .info
                                    .follow_ups
                                    .get(follow_up_idx)
                                    .and_then(|e| e.default_options.as_ref())
                                    .map(|o| {
                                        (
                                            o.model
                                                .clone()
                                                .filter(|id| !id.eq_ignore_ascii_case("default")),
                                            o.reasoning_effort.clone(),
                                            o.fast_mode,
                                        )
                                    })
                                    .unwrap_or((None, None, None))
                            };
                            ctx.clean_prompt = next.prompt;
                            ctx.references = next.conversation_references;
                            ctx.reference_client_id = next_origin_client_id;
                            ctx.client_message_id = next_client_message_id;
                            ctx.default_provider = next_default_provider;
                            ctx.routing_default_options = default_opts;
                            if entry_default_model.is_some() {
                                ctx.default_model = entry_default_model;
                            }
                            if entry_default_effort.is_some() {
                                ctx.default_reasoning_effort = entry_default_effort;
                            }
                            if entry_default_fast.is_some() {
                                ctx.default_fast_mode = entry_default_fast;
                            }
                            request.local_files = next.local_files;
                            images = next.images;
                            continue;
                        }
                        Err(error) => {
                            let mut state = run.edit(false);
                            if state.sent > 0 {
                                let failed_idx = state.sent - 1;
                                state.info.follow_ups[failed_idx].delivery = Delivery::Unsent;
                                state.info.follow_ups[failed_idx].error = Some(error.clone());
                                state.sent -= 1;
                            }
                            state.finish(Err(error), false);
                            if run.kind == RunKind::Interactive
                                && let Err(problem) = self.record_attention(&state.info)
                            {
                                eprintln!("Naro: {problem}");
                            }
                            drop(state);
                            break cancelled;
                        }
                    }
                }
            }

            let mut state = run.edit(false);
            if let Err(err) = &result
                && !cancelled
                && state.sent > 0
            {
                let failed_idx = state.sent - 1;
                if state.info.follow_ups[failed_idx].output.is_empty() {
                    state.info.follow_ups[failed_idx].delivery = Delivery::Unsent;
                    state.sent -= 1;
                }
                state.info.follow_ups[failed_idx].error = Some(err.clone());
            }
            state.finish(result, cancelled);
            if run.kind == RunKind::Interactive
                && let Err(problem) = self.record_attention(&state.info)
            {
                eprintln!("Naro: {problem}");
            }
            drop(state);
            break cancelled;
        };

        // Coordinator turn finished (normal, failed, or cancelled): release the token
        // exactly once. `Run::drop` is a redundant idempotent fallback.
        if let Some(token) = &run.orchestration_token
            && let Some(host) = self.orchestrator()
        {
            host.coordinator_turn_finished(token, turn_cancelled);
        }

        // Direct member sub-session intervention: when the user messages a dispatched
        // worker's conversation directly (NOT a coordinator turn and NOT an
        // orchestration-internal worker run), auto-relay the finished turn back to the
        // coordinator mailbox — zero manual buttons or conversation references.
        if run.kind == RunKind::Interactive
            && run.orchestration_token.is_none()
            && let Some(conv_id) = ctx.conversation_id.clone()
            && let Some(host) = self.orchestrator()
        {
            let snap = run.snapshot();
            let reply_text = snap
                .replies()
                .into_iter()
                .map(|r| r.text.into_owned())
                .collect::<Vec<_>>()
                .join("\n\n");
            let changed_files: Vec<String> = snap
                .work
                .changes
                .iter()
                .map(|c| c.path.clone())
                .collect();
            host.on_direct_worker_turn_finished(
                snap.run.provider,
                &conv_id,
                &ctx.clean_prompt,
                &reply_text,
                &changed_files,
                turn_cancelled,
            );
        }
    }

    fn generate_title(
        &self,
        run: Arc<Run>,
        conversation_id: String,
        provider: Provider,
        model: Option<String>,
        prompt: &str,
    ) {
        let prompt = engine::title::prompt(prompt);
        let service = self.clone();
        let _ = std::thread::Builder::new()
            .name("narolink-session-title".into())
            .spawn(move || {
                if let Some(title) =
                    engine::title::generate(provider, model.as_deref(), &prompt, &run.cancel)
                    && !run.cancel.load(Ordering::Acquire)
                {
                    service.publish_title(&conversation_id, title, false);
                }
            });
    }

    fn publish_title(&self, conversation_id: &str, title: String, force: bool) {
        let updated = self
            .update_conversation_title_if_unnamed(conversation_id, &title, force)
            .unwrap_or(false);
        if !updated {
            return;
        }
        let runs = self.0.runs.lock().unwrap();
        for run in runs.values() {
            let mut state = run.edit(false);
            if state.info.run.conversation_id == conversation_id {
                state.info.run.title.clone_from(&title);
            }
        }
        self.0.title_revision.fetch_add(1, Ordering::Release);
    }

    pub fn activity(&self) -> Activity {
        let runs = self.0.runs.lock().unwrap();
        let mut matches = Activity {
            running: Vec::new(),
            finished: Vec::new(),
            title_revision: self.0.title_revision.load(Ordering::Acquire),
            attention: Vec::new(),
        };
        let mut finished = Vec::new();
        let mut pending = Vec::new();
        for run in runs.values().filter(|run| run.kind == RunKind::Interactive) {
            let state = run.view.lock().unwrap();
            if let Some(ended) = state.finished {
                if ended.elapsed() < Duration::from_secs(300) {
                    finished.push((ended, state.info.run.clone()));
                }
            } else {
                matches.running.push(state.info.run.clone());
                if !run.cancel.load(Ordering::Acquire) {
                    let approval = state.approvals.front().map(|item| &item.display);
                    let question = state.questions.front().map(|item| &item.display);
                    if approval.is_some() || question.is_some() {
                        pending.push(SessionAttention::for_pending(
                            &state.info.run,
                            approval,
                            question,
                        ));
                    }
                }
            }
        }
        drop(runs);
        matches.attention = self.session_attention(pending);
        finished.sort_by_key(|(time, _)| std::cmp::Reverse(*time));
        matches.finished = finished.into_iter().take(25).map(|(_, run)| run).collect();
        matches
    }

    pub fn running(&self) -> Vec<RunSummary> {
        self.0
            .runs
            .lock()
            .unwrap()
            .values()
            .filter(|run| run.kind == RunKind::Interactive)
            .filter_map(|run| {
                let state = run.view.lock().unwrap();
                (state.info.status == Status::Running).then(|| state.info.run.clone())
            })
            .collect()
    }

    pub fn active_run(&self, conversation_id: &str) -> Option<RunSummary> {
        self.0.runs.lock().unwrap().values().find_map(|run| {
            let state = run.view.lock().unwrap();
            let summary = &state.info.run;
            (state.info.status == Status::Running && summary.conversation_id == conversation_id)
                .then(|| summary.clone())
        })
    }

    fn reserve_conversation(&self, id: &str) -> Result<ConversationStartGuard<'_>, String> {
        let starting = &self.0.starting_conversations;
        if !starting.lock().unwrap().insert(id.to_owned()) {
            return Err("此会话正在另一窗口或设备处理，请稍后重试".into());
        }
        Ok(ConversationStartGuard {
            starting,
            key: id.to_owned(),
        })
    }

    pub fn run(&self, id: &str) -> Result<Arc<Run>, String> {
        self.0
            .runs
            .lock()
            .unwrap()
            .get(id)
            .cloned()
            .ok_or_else(|| "任务已经结束或不存在".into())
    }

    pub fn shutdown(&self) {
        if self.0.restarting_for_update.swap(true, Ordering::Relaxed) {
            return;
        }
        let runs: Vec<_> = self.0.runs.lock().unwrap().values().cloned().collect();
        for run in &runs {
            run.stop();
        }
        // The worker stores the stopped turn before marking it finished.
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline
            && runs
                .iter()
                .any(|run| run.view.lock().unwrap().finished.is_none())
        {
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn reserve_update_restart(&self) -> bool {
        let leases = self.0.workspaces.lock().unwrap();
        if !leases.is_empty() {
            return false;
        }
        let runs = self.0.runs.lock().unwrap();
        if runs
            .values()
            .any(|run| run.view.lock().unwrap().finished.is_none())
        {
            return false;
        }
        !self.0.restarting_for_update.swap(true, Ordering::Relaxed)
    }

    pub fn release_update_restart(&self) {
        self.0.restarting_for_update.store(false, Ordering::Relaxed);
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        // Redundant idempotent fallback: the normal path releases the token at turn
        // end, so this only fires when a Run is torn down without a clean finish.
        if let Some(token) = self.orchestration_token.take()
            && let Some(host) = self.orchestrator.upgrade()
        {
            host.coordinator_turn_finished(&token, true);
        }
    }
}

impl Run {
    fn edit(&self, text_only: bool) -> RunEdit<'_> {
        RunEdit {
            state: self.view.lock().unwrap(),
            revision: &self.revision,
            text_only,
            urgent: !text_only,
            changed: false,
        }
    }

    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    pub fn image(&self, index: usize) -> Option<ImageAttachment> {
        self.view.lock().unwrap().images.get(&index).cloned()
    }

    pub fn snapshot(&self) -> Snapshot {
        self.snapshot_from(&self.view.lock().unwrap())
    }

    pub(crate) fn activity_status(&self) -> RunActivityStatus {
        let state = self.view.lock().unwrap();
        let operation = state.activity_operation(self.cancel.load(Ordering::Acquire));
        RunActivityStatus {
            id: state.info.run.id.clone(),
            conversation_id: state.info.run.conversation_id.clone(),
            status: state.info.status,
            waiting_for_input: matches!(
                operation,
                Some(RunOperation::WaitingForApproval | RunOperation::WaitingForAnswer)
            ),
            task_title: state.activity_task_title(),
            operation,
        }
    }

    pub fn subscribe(&self) -> watch::Receiver<RunRevision> {
        self.revision.subscribe()
    }

    pub fn stream_snapshot(&self) -> (RunRevision, Snapshot) {
        let state = self.view.lock().unwrap();
        (*self.revision.borrow(), self.snapshot_from(&state))
    }

    fn snapshot_from(&self, state: &State) -> Snapshot {
        let mut snapshot = state.info.clone();
        let end = state.finished.unwrap_or_else(Instant::now);
        snapshot.turn_elapsed_ms = Some(end.duration_since(state.turn_started).as_millis() as u64);
        if !self.cancel.load(Ordering::Acquire) {
            snapshot.approval = state.approvals.front().map(|item| item.display.clone());
            snapshot.question = state.questions.front().map(|item| item.display.clone());
        }
        snapshot
    }

    #[cfg(test)]
    pub fn follow_up(&self, request: FollowUpRequest) -> Result<(), String> {
        self.follow_up_internal(request)
    }

    pub(crate) fn follow_up_internal(&self, mut request: FollowUpRequest) -> Result<(), String> {
        if !request.conversation_reference_ids.is_empty() {
            return Err("本轮无法引用其他会话。".into());
        }
        let images = attachments::decode_uploads(std::mem::take(&mut request.images))
            .map_err(|error| error.to_string())?;
        self.enqueue_follow_up(request, images, Vec::new(), Vec::new(), None, false)
    }

    fn enqueue_follow_up(
        &self,
        request: FollowUpRequest,
        images: Vec<ImageAttachment>,
        local_files: Vec<attachments::LocalAttachment>,
        conversation_references: Vec<ConversationReference>,
        origin_client_id: Option<String>,
        user_intervention: bool,
    ) -> Result<(), String> {
        if self.helper_lease_id.is_some() || self.kind == RunKind::MaterialsHelper {
            return Err("Scoped workspace lease runs cannot accept external follow-ups".into());
        }
        let mut request = request;
        if self.kind == RunKind::OrchestrationWorker {
            request.provider = None;
            request.options = None;
            request.routing_enabled = Some(false);
            request.routing_mode = Some(crate::routing::SessionRoutingMode::Off);
            request.routing_group_id = None;
        }
        let FollowUpRequest {
            mut mode, provider, mut prompt, mut options, routing_enabled, routing_mode,
            routing_group_id, client_message_id, ..
        } = request;
        validate_message(&mut prompt, &images, &local_files, !conversation_references.is_empty())?;
        let mut state = self.edit(false);
        if state.has_client_message(client_message_id) {
            return Ok(());
        }
        let active_provider = state.info.run.provider;
        let target_provider = provider.unwrap_or(active_provider);
        let routing_on = routing_mode == Some(crate::routing::SessionRoutingMode::Group)
            || routing_enabled == Some(true)
            || (routing_mode != Some(crate::routing::SessionRoutingMode::Off)
                && routing_enabled != Some(false)
                && state.info.run.routing.is_some());
        let force_queue = !conversation_references.is_empty()
            || target_provider != active_provider
            || routing_on
            || state.info.run.routing.as_ref().is_some_and(|decision| !decision.tasks.is_empty());
        if force_queue {
            mode = SendMode::Queue;
            if let Some(opts) = &mut options
                && target_provider != Provider::Codex
            {
                opts.collaboration_mode = None;
            }
        }
        let options = options.filter(|_| mode == SendMode::Queue);
        if let Some(options) = &options {
            validate_model_options(target_provider, options)?;
        }
        let prompt = prompt.trim();
        if state.info.status != Status::Running || self.cancel.load(Ordering::Acquire) {
            return Err("当前回复已结束或正在停止，请再次发送。".into());
        }
        if mode == SendMode::Steer && !active_provider.supports_steering() {
            return Err("此引擎支持加入队列，请切换发送方式。".into());
        }
        if target_provider != active_provider && !routing_on {
            engine::ensure_cli_available(target_provider)?;
        }
        let entries = &state.info.follow_ups;
        let text_bytes: usize = entries
            .iter()
            .map(|entry| attachments::with_local_files(&entry.prompt, &entry.local_files).len())
            .sum();
        let image_bytes: usize = state
            .images
            .values()
            .chain(&images)
            .map(ImageAttachment::byte_len)
            .sum();
        if entries.len() >= MAX_FOLLOW_UPS
            || text_bytes + attachments::with_local_files(prompt, &local_files).len()
                > MAX_FOLLOW_UP_TEXT
            || image_bytes > MAX_RUN_IMAGES
        {
            return Err("本次运行追加的消息或图片已达上限。".into());
        }
        let display_model = options
            .as_ref()
            .and_then(|o| o.model.clone())
            .filter(|id| !id.eq_ignore_ascii_case("default"));
        let image_start = state.next_image_index;
        let saved_default_options = options.clone();
        state.info.follow_ups.push(FollowUp {
            id: uuid::Uuid::new_v4().to_string(),
            client_message_id,
            provider: Some(target_provider),
            model: display_model,
            routing: None,
            mode,
            delivery: Delivery::Pending,
            prompt: prompt.to_owned(),
            images: image_names(&images),
            local_files,
            conversation_references,
            image_start,
            output: String::new(),
            work: Work::default(),
            options,
            routing_enabled,
            routing_mode,
            routing_group_id,
            default_provider: Some(target_provider),
            default_options: saved_default_options,
            origin_client_id,
            user_intervention,
            error: None,
        });
        state.next_image_index += images.len();
        state.images.extend((image_start..).zip(images));
        Ok(())
    }

    pub fn withdraw_queued(
        &self,
        message_id: &str,
        desktop: bool,
    ) -> Result<FollowUpInput, String> {
        let mut state = self.edit(false);
        if state.info.status != Status::Running || self.cancel.load(Ordering::Acquire) {
            return Err("当前回复已结束或正在停止。".into());
        }
        let index = state.info.follow_ups[state.sent..]
            .iter()
            .position(|entry| {
                entry.id == message_id
                    && entry.mode == SendMode::Queue
                    && entry.delivery == Delivery::Pending
            })
            .map(|offset| state.sent + offset)
            .ok_or("这条消息已离开队列。")?;
        if !desktop && !state.info.follow_ups[index].local_files.is_empty() {
            return Err("请在桌面端撤回含有本地附件的消息。".into());
        }
        let entry = state.info.follow_ups.remove(index);
        let images = (entry.image_start..entry.image_start + entry.images.len())
            .map(|index| state.images.remove(&index).expect("queued image"))
            .collect();
        Ok(FollowUpInput {
            id: entry.id,
            prompt: entry.prompt,
            images,
            local_files: entry.local_files,
            conversation_references: entry.conversation_references,
            provider: entry.provider,
            options: entry.options,
        })
    }

    pub fn steer_queued(&self, message_id: &str) -> Result<(), String> {
        let mut state = self.edit(false);
        if state.info.status == Status::Running
            && state.info.run.routing.as_ref().is_some_and(|decision| !decision.tasks.is_empty())
        {
            return Err("子任务执行期间请将后续消息加入队列。".into());
        }
        let active_provider = state.info.run.provider;
        if !active_provider.supports_steering() {
            return Err("此引擎支持排队发送。".into());
        }
        let entries = &state.info.follow_ups;
        let index = entries
            .iter()
            .position(|entry| entry.id == message_id)
            .ok_or("队列中找不到这条消息。")?;
        if !entries[index].conversation_references.is_empty() {
            return Err(references::REFERENCE_QUEUE_NOTICE.into());
        }
        if entries[index].provider.unwrap_or(active_provider) != active_provider
            || entries[index].routing_enabled == Some(true)
        {
            return Err("发给其他引擎或开启任务路由的消息需在当前轮结束后按队列执行。".into());
        }
        if entries[index].mode == SendMode::Steer {
            return Ok(());
        }
        if entries[index].delivery != Delivery::Pending {
            return Err("这条消息已开始发送或已结束。".into());
        }
        if state.info.status != Status::Running || self.cancel.load(Ordering::Acquire) {
            return Err("当前回复已结束或正在停止。".into());
        }
        let mut entry = state.info.follow_ups.remove(index);
        entry.mode = SendMode::Steer;
        entry.options = None;
        state.info.follow_ups.push(entry);
        Ok(())
    }

    pub fn approve(&self, approval: &str, allow: bool) -> Result<(), String> {
        self.respond_to_approval(approval, |pending| match &pending.reply {
            PendingApprovalReply::Binary(send) => send
                .try_send(allow)
                .map_err(|_| "CLI 已结束这次请求".into()),
            PendingApprovalReply::Options { reply, .. } => {
                let kind = if allow { "allow_once" } else { "reject_once" };
                let mut matching = pending
                    .display
                    .options
                    .iter()
                    .filter(|option| option.kind == kind);
                let option = matching
                    .next()
                    .filter(|_| matching.next().is_none())
                    .ok_or("请在新版 Naro 中选择具体的审批选项。")?;
                reply(&option.id)
            }
        })
    }

    pub fn approve_option(&self, approval: &str, option_id: &str) -> Result<(), String> {
        self.respond_to_approval(approval, |pending| {
            if let PendingApprovalReply::Options { reply, .. } = &pending.reply
                && pending
                    .display
                    .options
                    .iter()
                    .any(|option| option.id == option_id)
            {
                return reply(option_id);
            }
            Err("请选择有效的审批选项。".into())
        })
    }

    fn respond_to_approval(
        &self,
        approval: &str,
        respond: impl FnOnce(&PendingApproval) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut state = self.edit(false);
        let pending = state
            .approvals
            .front()
            .filter(|item| item.display.id == approval && !self.cancel.load(Ordering::Acquire))
            .ok_or("这个操作已经处理")?;
        respond(pending)?;
        state.approvals.pop_front();
        Ok(())
    }

    pub fn answer(&self, question_id: &str, answers: QuestionAnswers) -> Result<(), String> {
        let mut state = self.edit(false);
        let pending = state
            .questions
            .front()
            .filter(|item| item.display.id == question_id && !self.cancel.load(Ordering::Acquire))
            .ok_or("这次提问已结束或已在另一端回答。")?;
        if answers.len() != pending.display.questions.len()
            || pending.display.questions.iter().any(|question| {
                answers
                    .get(&question.id)
                    .is_none_or(|values| !question.accepts(values))
            })
        {
            return Err("请为每道题选择或填写有效答案。".into());
        }
        (pending.reply)(answers)?;
        state.questions.pop_front();
        Ok(())
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }

    pub fn stop(&self) {
        let mut state = self.edit(false);
        state.changed = !self.cancel.swap(true, Ordering::AcqRel);
        drop(state);
    }
}

impl State {
    fn has_client_message(&self, id: Option<uuid::Uuid>) -> bool {
        id.is_some() && (self.info.run.client_message_id == id || self.info.follow_ups.iter().any(|entry| {
            entry.client_message_id == id && entry.delivery != Delivery::Unsent
        }))
    }

    fn activity_task_title(&self) -> Option<String> {
        let prompt = self
            .sent
            .checked_sub(1)
            .map_or(self.info.prompt.as_str(), |index| {
                &self.info.follow_ups[index].prompt
            });
        prompt
            .lines()
            .chain(self.info.run.title.lines())
            .map(|line| engine::short(engine::cut(line.trim(), 1024), 80))
            .find(|line| !line.is_empty())
    }

    fn activity_operation(&self, stopping: bool) -> Option<RunOperation> {
        if self.info.status != Status::Running {
            return None;
        }
        if stopping {
            return Some(RunOperation::Stopping);
        }
        if !self.approvals.is_empty() {
            return Some(RunOperation::WaitingForApproval);
        }
        if !self.questions.is_empty() {
            return Some(RunOperation::WaitingForAnswer);
        }
        let operation = self.info.follow_ups[..self.sent]
            .iter()
            .rev()
            .map(|entry| &entry.work)
            .chain(std::iter::once(&self.info.work))
            .find_map(|work| {
                work.steps
                    .iter()
                    .rev()
                    .find_map(|step| step.running_operation())
            });
        operation.or(match self.info.activity.as_str() {
            "正在连接 CLI"
            | "正在连接 Codex"
            | "正在打开 Codex 会话"
            | "正在创建 Codex 会话"
            | "正在提交消息给 Codex"
            | "正在发送队列中的消息" => Some(RunOperation::Starting),
            "正在回复" => Some(RunOperation::Replying),
            _ => None,
        })
    }

    fn pending(&self, mode: SendMode) -> Option<usize> {
        self.info.follow_ups[self.sent..]
            .iter()
            .position(|entry| entry.delivery == Delivery::Pending && entry.mode == mode)
            .map(|offset| self.sent + offset)
    }

    fn input(&self, index: usize) -> FollowUpInput {
        let entry = &self.info.follow_ups[index];
        let start = entry.image_start;
        FollowUpInput {
            id: entry.id.clone(),
            prompt: entry.prompt.clone(),
            images: (start..start + entry.images.len())
                .map(|index| self.images[&index].clone())
                .collect(),
            local_files: entry.local_files.clone(),
            conversation_references: entry.conversation_references.clone(),
            provider: entry.provider,
            options: entry.options.clone(),
        }
    }

    fn mark_sent(&mut self, index: usize) {
        let mut entry = self.info.follow_ups.remove(index);
        if entry.mode == SendMode::Queue {
            self.turn_started = Instant::now();
        }
        entry.delivery = Delivery::Sent;
        self.info.follow_ups.insert(self.sent, entry);
        self.sent += 1;
    }

    fn mark_unsent(&mut self, index: usize, error: String) {
        let entry = &mut self.info.follow_ups[index];
        entry.delivery = Delivery::Unsent;
        entry.error = Some(error);
    }

    fn work(&mut self) -> &mut Work {
        match self.sent.checked_sub(1) {
            Some(index) => &mut self.info.follow_ups[index].work,
            None => &mut self.info.work,
        }
    }

    fn work_for_step(&mut self, id: &str) -> &mut Work {
        self.work_for(|work| work.steps.iter().any(|step| step.id == id))
    }

    fn work_for(&mut self, has_item: impl Fn(&Work) -> bool) -> &mut Work {
        if has_item(&self.info.work) {
            return &mut self.info.work;
        }
        if let Some(index) = self.info.follow_ups[..self.sent]
            .iter()
            .position(|entry| has_item(&entry.work))
        {
            return &mut self.info.follow_ups[index].work;
        }
        self.work()
    }

    fn output(&mut self) -> &mut String {
        match self.sent.checked_sub(1) {
            Some(index) => &mut self.info.follow_ups[index].output,
            None => &mut self.info.output,
        }
    }

    fn append_text(&mut self, text: &str) {
        let text = engine::cut(
            text,
            (4 * 1024 * 1024usize).saturating_sub(self.output_bytes),
        );
        self.output_bytes += text.len();
        self.output().push_str(text);
        self.info.activity = "正在回复".into();
    }

    fn turn_segments(
        &self,
        first: usize,
        request: &TurnRequest,
        ctx: &TurnRunContext,
    ) -> Vec<TurnSegmentToPersist> {
        (first..=self.sent)
            .map(|index| {
                let entry = index
                    .checked_sub(1)
                    .map(|index| &self.info.follow_ups[index]);
                let defaults = entry.and_then(|entry| entry.default_options.as_ref());
                let mut text = entry.map_or(&self.info.output, |entry| &entry.output).clone();
                if index == self.sent && !self.info.draft.is_empty() {
                    if !text.is_empty() {
                        text.push_str("\n\n");
                    }
                    text.push_str(&self.info.draft);
                }
                TurnSegmentToPersist {
                    provider: match entry {
                        Some(entry) => entry.provider.unwrap_or(request.provider),
                        None => self.info.initial_provider.unwrap_or(self.info.run.provider),
                    },
                    model: entry
                        .map_or_else(|| self.info.initial_model.clone(), |entry| entry.model.clone())
                        .or_else(|| self.info.reported_model.clone())
                        .or_else(|| self.info.run.model.clone()),
                    reasoning_effort: request.options.reasoning_effort.clone(),
                    fast_mode: request.options.fast_mode,
                    default_provider: entry
                        .and_then(|entry| entry.default_provider)
                        .unwrap_or(ctx.default_provider),
                    default_model: defaults
                        .and_then(|options| options.model.clone())
                        .filter(|id| !id.eq_ignore_ascii_case("default"))
                        .or_else(|| ctx.default_model.clone()),
                    default_reasoning_effort: defaults
                        .and_then(|options| options.reasoning_effort.clone())
                        .or_else(|| ctx.default_reasoning_effort.clone()),
                    default_fast_mode: defaults
                        .and_then(|options| options.fast_mode)
                        .or(ctx.default_fast_mode),
                    routing: entry.map_or_else(
                        || self.info.initial_routing.clone(),
                        |entry| entry.routing.clone(),
                    ),
                    client_message_id: entry
                        .map_or(ctx.client_message_id, |entry| entry.client_message_id),
                    user_text: entry.map_or(&ctx.clean_prompt, |entry| &entry.prompt).clone(),
                    user_intervention: entry.is_some_and(|entry| entry.user_intervention),
                    references: entry
                        .map_or(&self.info.conversation_references, |entry| {
                            &entry.conversation_references
                        })
                        .clone(),
                    local_files: entry
                        .map_or(&ctx.initial_local_files, |entry| &entry.local_files)
                        .clone(),
                    images: entry.map_or_else(
                        || ctx.initial_images.clone(),
                        |entry| {
                            (entry.image_start..entry.image_start + entry.images.len())
                                .filter_map(|index| self.images.get(&index).cloned())
                                .collect()
                        },
                    ),
                    assistant_text: text,
                    assistant_work: entry.map_or(&self.info.work, |entry| &entry.work).clone(),
                }
            })
            .collect()
    }

    fn close_steering(&mut self) {
        while let Some(index) = self.pending(SendMode::Steer) {
            self.mark_unsent(index, "当前轮次已结束，未确认引导。".into());
        }
    }

    fn finish(&mut self, result: Result<(), String>, cancelled: bool) {
        self.info.status = if cancelled {
            Status::Stopped
        } else if result.is_ok() {
            Status::Complete
        } else {
            Status::Failed
        };
        self.info.error = if cancelled { None } else { result.err() };
        self.info.activity.clear();
        while let Some(index) = self.pending(SendMode::Queue) {
            let error = match self.info.status {
                Status::Stopped => "运行已停止。",
                Status::Complete => "上一条消息未返回续聊状态。",
                _ => "上一条消息未完成。",
            };
            self.mark_unsent(index, error.into());
        }
        self.finished = Some(Instant::now());
    }
}

fn image_names(images: &[ImageAttachment]) -> Vec<String> {
    images.iter().map(|image| image.name().to_owned()).collect()
}

fn validate_model_options(provider: Provider, options: &ModelOptions) -> Result<(), String> {
    if options.collaboration_mode.is_some() && provider != Provider::Codex {
        return Err("此引擎不支持所选的协作模式".into());
    }
    if options.model.as_ref().is_some_and(|model| {
        model.is_empty()
            || model.len() > 256
            || model.starts_with('-')
            || model.chars().any(char::is_control)
    }) {
        return Err("模型名称无效".into());
    }
    if options.reasoning_effort.as_ref().is_some_and(|effort| {
        effort.is_empty()
            || effort.len() > 64
            || effort.starts_with('-')
            || effort.chars().any(char::is_control)
    }) {
        return Err("思考强度无效".into());
    }
    engine::validate_permissions(provider, options)
}

fn validate_message(
    prompt: &mut String,
    images: &[ImageAttachment],
    local_files: &[attachments::LocalAttachment],
    has_references: bool,
) -> Result<(), String> {
    attachments::validate_image_attachments(images).map_err(|error| error.to_string())?;
    if prompt.trim().is_empty() {
        if !local_files.is_empty() {
            *prompt = "请查看所附文件。".into();
        } else if !images.is_empty() {
            *prompt = "请查看所附图片。".into();
        } else if has_references {
            *prompt = references::ONLY_REFERENCE_PROMPT.into();
        }
    }
    let prompt = prompt.trim();
    if prompt.is_empty() || attachments::with_local_files(prompt, local_files).len() > 512 * 1024 {
        return Err("请输入消息，长度上限为 512 KiB".into());
    }
    Ok(())
}
