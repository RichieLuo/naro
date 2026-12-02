use crate::engine::attachments::{
    ImageAttachment, LocalAttachment, MAX_IMAGE_ATTACHMENTS, validate_image_attachments,
};
mod account;
mod chat_menu;
mod collaboration;
mod file_tree;
mod files;
mod git;
mod git_diff;
mod i18n;
mod input;
#[cfg(target_os = "macos")]
mod macos;
mod markdown;
mod remote;
mod style;
mod syntax;
mod thumbnails;
mod ui;
mod updates;
#[cfg(target_os = "windows")]
mod windows;
mod workspace;

use crate::{
    engine::{
        self, CodexQuotaResetOutcome, CollaborationMode, Inventory, ModelCatalog, ModelOptions,
        Project, Provider, QuestionAnswers, Quota, Session, Transcript, TurnRequest,
        usage::{UsagePeriod, UsageReport},
        work::AgentDetail,
    },
    service::{
        Activity, AttentionError, AttentionRead, PermissionTarget, RunSummary, SendMode, Service,
        SessionAttention, Snapshot, Status,
    },
    settings::{self, CliPathError, CliPaths, STATE_APP_ID},
    update,
    web::Gateway,
};
use eframe::egui;
use i18n::Language;
use remote::RemoteClient;
use serde::{Deserialize, Serialize};
use std::{
    cell::Cell,
    collections::{HashMap, HashSet, VecDeque},
    path::PathBuf,
    rc::Rc,
    sync::mpsc::{self, Receiver, Sender},
    time::{Duration, Instant},
};
use updates::DesktopUpdates;
use workspace::Workspace;

pub fn run(service: Service, gateway: Gateway, startup: update::Startup) -> eframe::Result {
    #[cfg(target_os = "windows")]
    let brand_bytes = include_bytes!("../assets/narolink-macos.png");
    #[cfg(not(target_os = "windows"))]
    let brand_bytes = include_bytes!("../../web/public/icons/192.png");
    let logo = image::load_from_memory(brand_bytes)
        .expect("bundled Naro logo")
        .into_rgba8();
    let brand = egui::ColorImage::from_rgba_unmultiplied(
        [logo.width() as usize, logo.height() as usize],
        logo.as_raw(),
    );
    // eframe sets the Dock icon at runtime, including when Naro runs outside an app bundle.
    #[cfg(target_os = "macos")]
    let icon = image::load_from_memory(include_bytes!("../assets/narolink-macos.png"))
        .expect("bundled macOS app icon")
        .into_rgba8();
    #[cfg(not(target_os = "macos"))]
    let icon = logo;
    let (width, height) = icon.dimensions();
    let viewport = egui::ViewportBuilder::default()
        .with_title("Naro")
        .with_app_id(STATE_APP_ID)
        .with_inner_size([1160., 792.])
        .with_min_inner_size([760., 548.])
        .with_icon(egui::IconData {
            rgba: icon.into_raw(),
            width,
            height,
        });
    #[cfg(target_os = "macos")]
    let viewport = viewport
        .with_fullsize_content_view(true)
        .with_titlebar_shown(false)
        .with_title_shown(false);
    #[cfg(target_os = "windows")]
    let viewport = viewport.with_decorations(false);
    let event_loop =
        winit::event_loop::EventLoop::<eframe::UserEvent>::with_user_event().build()?;
    let clipboard = Rc::new(input::ComposerClipboard::default());
    let app_clipboard = clipboard.clone();
    let restart = Rc::new(Cell::new(None));
    let app_restart = restart.clone();
    let app = eframe::create_native(
        "Naro",
        eframe::NativeOptions {
            viewport,
            persistence_path: std::env::var_os("NAROLINK_STATE_DIR")
                .map(|dir| PathBuf::from(dir).join("app.ron")),
            ..Default::default()
        },
        Box::new(move |cc| {
            #[cfg(target_os = "macos")]
            macos::install_ime_workaround(cc);
            style::setup(&cc.egui_ctx);
            let brand = cc
                .egui_ctx
                .load_texture("narolink", brand, Default::default());
            let mut app = Desktop::new(
                service,
                gateway,
                cc,
                brand,
                app_clipboard,
                DesktopUpdates::new(startup.failed),
                app_restart,
            );
            if startup.failed {
                app.open_settings();
            }
            app.refresh_inventory(&cc.egui_ctx, false);
            app.warm_models(&cc.egui_ctx);
            startup.ready();
            Ok(Box::new(app))
        }),
        &event_loop,
    );
    event_loop.run_app(&mut input::NativeApp::new(app, clipboard.clone()))?;
    if !clipboard.initialized() {
        return Err(eframe::Error::AppCreation("无法打开 Naro 窗口".into()));
    }
    if let Some(restart) = restart.take() {
        restart
            .commit()
            .map_err(|error| eframe::Error::AppCreation(error.into()))?;
    }
    Ok(())
}

enum Update {
    Inventory(u64, Provider, Result<Inventory, String>),
    Models(
        ModelCatalogScope,
        Provider,
        uuid::Uuid,
        Result<ModelCatalog, String>,
    ),
    Quota(Provider, Result<Quota, String>),
    TokenUsage(Result<UsageReport, String>),
    CodexQuotaReset(Result<CodexQuotaResetOutcome, String>),
    Transcript(
        u64,
        Result<HistoryRead, HistoryError>,
        bool,
        Option<String>,
    ),
    AgentDetail(uuid::Uuid, Result<AgentDetail, String>),
    Submitted(uuid::Uuid, Result<Option<RunSummary>, SendFailure>),
    NativeAction(NativeRequest, Result<serde_json::Value, String>),
    NativeSearch(u64, Result<serde_json::Value, String>),
    Connected(Result<RemoteClient, String>),
    PairingStarted(Result<remote::PendingRemotePairing, String>),
    PairingPolled(String, Result<remote::PairingPollResult, String>),
    LoginStarted(Result<account::NativeLoginPending, String>),
    LoginPolled(account::NativeLoginPoll),
    DeviceRegistered(Result<account::RegisteredDevice, String>),
    AccountLoaded(Result<account::RelayAccountInfo, String>),
    ProvidersLoaded(String, Result<Vec<account::ProviderMeta>, String>),
    PrivacyLoaded(Result<account::RelayPrivacyInfo, String>),
    AccountDeleted(Result<(), String>),
    Activity(u64, Result<remote::RemoteActivity, String>),
    AttentionRead(SessionAttention, AttentionRead, bool),
    Snapshot(u64, String, Result<Option<Snapshot>, String>),
    OutgoingSnapshot(u64, String, Result<Option<Snapshot>, String>),
    Permission(u64, Result<Option<String>, String>),
    RunCommand(String, RunCommand, Result<Option<ComposerDraft>, String>),
    GitStatus(u64, Result<crate::git::GitStatus, String>),
    GitDiff(u64, Result<crate::git::GitDiff, String>),
    GitAction(
        u64,
        crate::git::GitAction,
        Result<crate::git::GitActionResult, String>,
    ),
    GitCommitMessage(u64, Result<String, String>),
}

struct Desktop {
    service: Service,
    remote: Option<RemoteClient>,
    local_view: Option<SavedView>,
    recent_device: Option<(RemoteClient, SavedView)>,
    workspace_epoch: u64,
    gateway: Gateway,
    collaborations: collaboration::Collaborations,
    inbox: Receiver<(u64, Update)>,
    outbox: Sender<(u64, Update)>,
    inventories: HashMap<Provider, Result<Inventory, String>>,
    models: HashMap<Provider, ModelCatalog>,
    model_catalogs: ModelCatalogCache,
    inventory_pending: HashSet<Provider>,
    catalog_epoch: u64,
    running: Vec<RunSummary>,
    attention: Vec<SessionAttention>,
    attention_read_pending: bool,
    attention_read_retry: Instant,
    last_runs: Instant,
    activity_pending: bool,
    last_snapshot: Instant,
    snapshot_pending: bool,
    snapshot_serial: u64,
    remote_error: Option<String>,
    snapshot_error: Option<String>,
    run_command_pending: bool,
    permission_pending: bool,
    permission_serial: u64,
    recent_run: Option<String>,
    title_revision: u64,
    view: View,
    history_serial: u64,
    parked_outgoing: HashMap<OutgoingConversation, ParkedOutgoing>,
    model_preferences: HashMap<Provider, ModelSelection>,
    conversation_speeds: ConversationSpeeds,
    recent_run_snapshots: RecentRunSnapshots,
    clipboard: Rc<input::ComposerClipboard>,
    language: Language,
    appearance: style::Appearance,
    send_mode: SendMode,
    epoch: u64,
    folder: PathBuf,
    filters: Option<Provider>,
    search: String,
    native_search: NativeSearch,
    action_dialog: Option<ActionDialog>,
    action_serial: u64,
    action_pending: HashMap<(Provider, String), u64>,
    composer_focus: Option<egui::Id>,
    restore_composer_focus: bool,
    pair_dialog: bool,
    device_tab: ui::DeviceTab,
    pairing_qr: Option<ui::PairingQr>,
    quota_dialog: bool,
    showing_account_quota: bool,
    quota_provider: Provider,
    quotas: HashMap<Provider, UsageData<Quota>>,
    token_usage: UsageData<UsageReport>,
    token_period: UsagePeriod,
    codex_quota_reset: CodexQuotaReset,
    target_device_url: String,
    target_device_pending: bool,
    target_device_error: Option<String>,
    pending_remote_pairing: Option<remote::PendingRemotePairing>,
    last_pairing_poll: Instant,
    pairing_poll_in_flight: bool,
    relay_url: String,
    relay_acknowledged_url: Option<String>,
    relay_note: Option<String>,
    login_pending: Option<account::NativeLoginPending>,
    login_poll_in_flight: bool,
    last_login_poll: Instant,
    account_info: Option<account::RelayAccountInfo>,
    account_loading: bool,
    account_error: Option<String>,
    providers_relay_url: Option<String>,
    configured_providers: Option<Vec<String>>,
    providers_loading: bool,
    providers_error: Option<String>,
    privacy_dialog: bool,
    privacy_info: Option<account::RelayPrivacyInfo>,
    privacy_error: Option<String>,
    delete_account_confirm: bool,
    delete_account_pending: bool,
    delete_account_error: Option<String>,
    revocation_report: Option<crate::web::RevocationReport>,
    revocation_error: Option<String>,
    settings_page: Option<SettingsPage>,
    updates: DesktopUpdates,
    restart: Rc<Cell<Option<update::Restart>>>,
    note: Option<String>,
    markdown: egui_commonmark::CommonMarkCache,
    files: files::FileViewer,
    tree: file_tree::FileTree,
    git: git::GitPanel,
    #[cfg(not(target_os = "macos"))]
    attachment_picker: Option<(egui::Id, egui_file_dialog::FileDialog)>,
    thumbnails: thumbnails::Thumbnails,
    brand: egui::TextureHandle,
    #[cfg(target_os = "windows")]
    windows_title_bar: Option<Rc<windows::TitleBar>>,
}

struct SavedView {
    view: View,
    folder: PathBuf,
    model_preferences: HashMap<Provider, ModelSelection>,
}

fn conversation_request(
    mut value: serde_json::Value,
    local_files: Vec<LocalAttachment>,
) -> Result<TurnRequest, serde_json::Error> {
    // TurnRequest flattens ModelOptions; local_files is trusted desktop-only and skipped by serde.
    if let Some(serde_json::Value::Object(options)) = value
        .as_object_mut()
        .and_then(|body| body.remove("options"))
    {
        value
            .as_object_mut()
            .expect("request object")
            .extend(options);
    }
    let mut request: TurnRequest = serde_json::from_value(value)?;
    request.local_files = local_files;
    Ok(request)
}

const MODEL_CATALOG_STORAGE_KEY: &str = "model_catalogs_v1";

#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
enum ModelCatalogScope {
    Local,
    Remote { device: String, pairing: String },
}

impl ModelCatalogScope {
    fn remote(address: &str, credential: &[u8]) -> Self {
        use sha2::{Digest, Sha256};
        let device = format!("{:x}", Sha256::digest(address.as_bytes()));
        let mut pairing = Sha256::new();
        pairing.update(address.as_bytes());
        pairing.update([0]);
        pairing.update(credential);
        Self::Remote {
            device,
            pairing: format!("{:x}", pairing.finalize()),
        }
    }
}

#[derive(Default, Deserialize, Serialize)]
struct ModelCatalogCache {
    scopes: HashMap<ModelCatalogScope, HashMap<Provider, CachedModelCatalog>>,
    #[serde(skip)]
    dirty: bool,
}

#[derive(Default, Deserialize, Serialize)]
struct CachedModelCatalog {
    // Reuse the remote wire decoder: ModelCatalog has a static permission string and
    // intentionally does not implement Deserialize. The JSON also provides equality.
    serialized: Option<String>,
    #[serde(skip)]
    catalog: Option<ModelCatalog>,
    #[serde(skip)]
    validation_started: bool,
    #[serde(skip)]
    request: Option<ModelCatalogRequest>,
    #[serde(skip)]
    error: Option<String>,
}

struct ModelCatalogRequest {
    id: uuid::Uuid,
    manual: bool,
}

impl ModelCatalogCache {
    fn restore(storage: Option<&dyn eframe::Storage>) -> Self {
        let mut cache: Self = storage
            .and_then(|storage| eframe::get_value(storage, MODEL_CATALOG_STORAGE_KEY))
            .unwrap_or_default();
        for entry in cache.scopes.values_mut().flat_map(HashMap::values_mut) {
            entry.catalog = entry
                .serialized
                .as_deref()
                .and_then(|json| remote::decode_model_catalog(json).ok());
            // Canonicalize once, rather than decoding persisted JSON on every opening.
            entry.serialized = entry
                .catalog
                .as_ref()
                .and_then(|catalog| serde_json::to_string(catalog).ok());
        }
        cache
    }

    fn activate(&mut self, scope: &ModelCatalogScope) {
        if let ModelCatalogScope::Remote { device, .. } = scope {
            let count = self.scopes.len();
            // A fresh pairing for the same device must neither reuse its old catalog
            // nor accept a response still in flight under the previous credentials.
            self.scopes.retain(|key, _| {
                key == scope
                    || !matches!(key, ModelCatalogScope::Remote { device: old, .. } if old == device)
            });
            self.dirty |= self.scopes.len() != count;
        }
        self.scopes.entry(scope.clone()).or_default();
    }

    fn catalogs(&self, scope: &ModelCatalogScope) -> HashMap<Provider, ModelCatalog> {
        self.scopes
            .get(scope)
            .into_iter()
            .flat_map(|entries| entries.iter())
            .filter_map(|(&provider, entry)| Some((provider, entry.catalog.clone()?)))
            .collect()
    }

    fn entry(&self, scope: &ModelCatalogScope, provider: Provider) -> Option<&CachedModelCatalog> {
        self.scopes.get(scope)?.get(&provider)
    }

    fn start(
        &mut self,
        scope: &ModelCatalogScope,
        provider: Provider,
        manual: bool,
    ) -> Option<uuid::Uuid> {
        let entry = self
            .scopes
            .entry(scope.clone())
            .or_default()
            .entry(provider)
            .or_default();
        if let Some(request) = &mut entry.request {
            // A manual click can join an in-flight launch check without a second read.
            request.manual |= manual;
            return None;
        }
        if !manual && entry.validation_started {
            return None;
        }
        entry.validation_started = true;
        entry.error = None;
        let id = uuid::Uuid::new_v4();
        entry.request = Some(ModelCatalogRequest { id, manual });
        Some(id)
    }

    // None means obsolete; Some(false) is a successful no-op or a retained stale list.
    fn complete(
        &mut self,
        scope: &ModelCatalogScope,
        provider: Provider,
        id: uuid::Uuid,
        result: Result<ModelCatalog, String>,
    ) -> Option<bool> {
        let entry = self.scopes.get_mut(scope)?.get_mut(&provider)?;
        if entry
            .request
            .as_ref()
            .is_none_or(|request| request.id != id)
        {
            return None;
        }
        let request = entry.request.take()?;
        match result {
            Ok(catalog) => {
                entry.error = None;
                let serialized = serde_json::to_string(&catalog).ok()?;
                if entry.serialized.as_ref() == Some(&serialized) {
                    return Some(false);
                }
                entry.serialized = Some(serialized);
                entry.catalog = Some(catalog);
                self.dirty = true;
                Some(true)
            }
            Err(error) => {
                // Warm automatic failures are silent. On a cold failure the existing
                // small popup error explains why there are no choices; refresh can retry.
                if request.manual || entry.catalog.is_none() {
                    entry.error = Some(error);
                }
                Some(false)
            }
        }
    }

    fn invalidate(&mut self, scope: &ModelCatalogScope) {
        self.scopes.remove(scope);
        self.dirty = true;
    }

    fn persist(&mut self, storage: &mut dyn eframe::Storage) {
        if self.dirty {
            eframe::set_value(storage, MODEL_CATALOG_STORAGE_KEY, self);
            self.dirty = false;
        }
    }
}

#[derive(Clone, Deserialize, Hash, PartialEq, Eq, Serialize)]
struct OutgoingConversation {
    scope: ModelCatalogScope,
    provider: Provider,
    target: OutgoingTarget,
}

#[derive(Clone, Deserialize, Hash, PartialEq, Eq, Serialize)]
enum OutgoingTarget {
    Session(String),
    Run(String),
    New(PathBuf, Option<String>),
}

impl OutgoingConversation {
    fn for_run(scope: ModelCatalogScope, run: &RunSummary) -> Self {
        Self {
            scope,
            provider: run.provider,
            target: run.session_id.as_ref().map_or_else(
                || OutgoingTarget::Run(run.id.clone()),
                |id| OutgoingTarget::Session(id.clone()),
            ),
        }
    }
}

const CONVERSATION_SPEEDS_STORAGE_KEY: &str = "conversation_speeds";

#[derive(Deserialize, Serialize)]
struct ConversationSpeed {
    model: String,
    fast: bool,
}

#[derive(Default, Deserialize, Serialize)]
struct ConversationSpeeds(HashMap<OutgoingConversation, HashMap<Provider, ConversationSpeed>>);

impl ConversationSpeeds {
    fn get(&self, key: &OutgoingConversation, provider: Provider, model: &str) -> Option<bool> {
        let speed = self.0.get(key)?.get(&provider)?;
        (speed.model == model).then_some(speed.fast)
    }

    fn save(&mut self, key: OutgoingConversation, provider: Provider, model: String, fast: bool) {
        self.0
            .entry(key)
            .or_default()
            .insert(provider, ConversationSpeed { model, fast });
    }

    fn remember_submission(&mut self, key: &OutgoingConversation, message: &OutgoingMessage) {
        if let (Some(model), Some(fast)) = (&message.options.model, message.options.fast_mode) {
            self.0
                .entry(key.clone())
                .or_default()
                .entry(message.provider)
                .or_insert_with(|| ConversationSpeed {
                    model: model.clone(),
                    fast,
                });
        }
    }

    fn associate_session(&mut self, scope: &ModelCatalogScope, run: &RunSummary) {
        let Some(session) = &run.session_id else {
            return;
        };
        let mut key = OutgoingConversation {
            scope: scope.clone(),
            provider: run.provider,
            target: OutgoingTarget::Run(run.id.clone()),
        };
        if let Some(speeds) = self.0.remove(&key) {
            key.target = OutgoingTarget::Session(session.clone());
            let saved = self.0.entry(key).or_default();
            for (provider, speed) in speeds {
                saved.entry(provider).or_insert(speed);
            }
        }
    }
}

struct RecentRunSnapshot {
    scope: ModelCatalogScope,
    snapshot: Snapshot,
    history_count: usize,
}

#[derive(Default)]
struct RecentRunSnapshots(VecDeque<RecentRunSnapshot>);

impl RecentRunSnapshots {
    fn remember(&mut self, scope: ModelCatalogScope, snapshot: Snapshot, history_count: usize) {
        self.0.retain(|entry| {
            let previous = &entry.snapshot.run;
            entry.scope != scope
                || !(previous.id == snapshot.run.id
                    || (previous.provider == snapshot.run.provider
                        && previous.session_id.is_some()
                        && previous.session_id == snapshot.run.session_id))
        });
        self.0.push_back(RecentRunSnapshot {
            scope,
            snapshot,
            history_count,
        });
        if self.0.len() > 12 {
            self.0.pop_front();
        }
    }

    fn take(&mut self, scope: &ModelCatalogScope, view: &View) -> Option<RecentRunSnapshot> {
        let index = self.0.iter().rposition(|entry| {
            let run = &entry.snapshot.run;
            &entry.scope == scope
                && run.provider == view.provider
                && view.run.as_ref().map_or_else(
                    || view.id.is_some() && view.id == run.session_id,
                    |id| id == &run.id,
                )
        })?;
        self.0.remove(index)
    }
}

#[derive(Default)]
struct ParkedOutgoing {
    messages: Vec<OutgoingMessage>,
    submission: Option<uuid::Uuid>,
}

enum RunCommand {
    Stop,
    Approve {
        approval_id: String,
        allow: bool,
    },
    ApproveOption {
        approval_id: String,
        option_id: String,
    },
    Answer {
        question_id: String,
        answers: QuestionAnswers,
    },
    Steer(String),
    Withdraw(String),
}

#[derive(Default)]
struct CodexQuotaReset {
    request: Option<uuid::Uuid>,
    pending: bool,
    error: Option<String>,
    message: Option<&'static str>,
}

#[derive(Default)]
struct SettingsPage {
    tab: ui::SettingsTab,
    remote_file_access: bool,
    remote_file_access_error: Option<String>,
    remote_git_access: bool,
    remote_git_access_error: Option<String>,
    proxy_address: String,
    proxy_result: Option<Result<(), String>>,
    cli_paths: CliPaths,
    cli_path_result: Option<Result<(), CliPathError>>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
struct ModelSelection {
    model: Option<String>,
    reasoning_effort: Option<String>,
    fast_mode: Option<bool>,
}

impl ModelSelection {
    fn retain_supported(&mut self, catalog: &ModelCatalog) {
        let Some(id) = &self.model else { return };
        let Some(model) = catalog.models.iter().find(|model| &model.id == id) else {
            *self = Self::default();
            return;
        };
        if self
            .reasoning_effort
            .as_deref()
            .is_some_and(|effort| model.reasoning_choice(Some(effort)).is_none())
        {
            self.reasoning_effort = None;
        }
        if !model.fast_mode {
            self.fast_mode = None;
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct StartupDraft {
    additional_directories: String,
    context_files: String,
    agent: String,
    worktree: String,
}

#[derive(Default)]
struct NativeSearch {
    serial: u64,
    query: String,
    archived: bool,
    pending: bool,
    hits: Vec<serde_json::Value>,
    error: Option<String>,
}

struct HistoryRead {
    session: Session,
    transcript: Option<Transcript>,
    active: Option<RunSummary>,
    snapshot_serial: u64,
    first_message: usize,
}

const CLAUDE_HISTORY_MISSING: &str = "Claude Code 的原始会话文件已经移动或清理";

#[derive(Debug)]
struct HistoryError {
    message: String,
    discard_cached: bool,
}

impl From<String> for HistoryError {
    fn from(message: String) -> Self {
        let discard_cached = matches!(
            message.as_str(),
            "找不到这个原始会话，请刷新历史" | CLAUDE_HISTORY_MISSING
        );
        Self {
            message,
            discard_cached,
        }
    }
}

struct UsageData<T> {
    value: Option<T>,
    error: Option<String>,
    updated: Option<Instant>,
    pending: bool,
}

impl<T> Default for UsageData<T> {
    fn default() -> Self {
        Self {
            value: None,
            error: None,
            updated: None,
            pending: false,
        }
    }
}

impl<T> UsageData<T> {
    fn start(&mut self, force: bool) -> bool {
        if self.pending
            || (!force
                && self
                    .updated
                    .is_some_and(|at| at.elapsed() < Duration::from_secs(30)))
        {
            return false;
        }
        self.pending = true;
        if self.value.is_none() {
            self.error = None;
        }
        true
    }

    fn finish(&mut self, result: Result<T, String>) {
        self.pending = false;
        match result {
            Ok(value) => {
                self.value = Some(value);
                self.error = None;
                self.updated = Some(Instant::now());
            }
            Err(error) => {
                self.error = Some(error);
            }
        }
    }
}

#[derive(Clone)]
struct NativeRequest {
    serial: u64,
    dialog: u64,
    epoch: u64,
    session: Session,
    action: engine::SessionAction,
}

impl NativeRequest {
    fn is_current(&self, view: &View, epoch: u64) -> bool {
        epoch == self.epoch
            && view.provider == self.session.provider
            && view.id.as_deref() == Some(self.session.id.as_str())
    }
}

struct ActionDialog {
    id: u64,
    epoch: u64,
    session: Session,
    body: ActionBody,
    pending: bool,
    error: Option<String>,
    status: Option<&'static str>,
}

enum ActionBody {
    Rename {
        name: String,
    },
    Goal {
        objective: String,
        budget: String,
        loaded: bool,
    },
    Review {
        branch_mode: bool,
        branch: String,
    },
    Rewind {
        selected: Option<String>,
        preview: Option<(String, serde_json::Value)>,
    },
    Context,
    TurnSettings(StartupDraft),
    Extensions {
        result: Option<serde_json::Value>,
        full: bool,
    },
    Confirm {
        label: &'static str,
        action: engine::SessionAction,
    },
}

impl ActionBody {
    fn title(&self) -> &'static str {
        match self {
            Self::Rename { .. } => "重命名",
            Self::Goal { .. } => "目标",
            Self::Review { .. } => "Review",
            Self::Rewind { .. } => "文件回退",
            Self::Context => "上下文用量",
            Self::TurnSettings(_) => "本轮设置",
            Self::Extensions { .. } => "MCP／扩展",
            Self::Confirm { label, .. } => label,
        }
    }
}

struct View {
    provider: Provider,
    target_provider: Provider,
    needs_model_reselect: Option<String>,
    project_id: Option<String>,
    session: Option<Session>,
    id: Option<String>,
    run: Option<String>,
    snapshot: Option<Snapshot>,
    finished_turn_elapsed_ms: Option<u64>,
    transcript: Transcript,
    history_loading: bool,
    history_loaded: bool,
    history_request_warning: Option<String>,
    history_attention_reply: Option<String>,
    attention_run: Option<String>,
    unavailable_attention_reply: Option<String>,
    attention_error: Option<AttentionError>,
    agent_inspection: Option<ui::AgentInspection>,
    context_report: Option<engine::work::ContextUsage>,
    outgoing: Vec<OutgoingMessage>,
    submission: Option<uuid::Uuid>,
    reveal_outgoing: bool,
    stopping: bool,
    last_finished: Option<String>,
    selection: ModelSelection,
    run_model: Option<String>,
    permission_mode: Option<String>,
    collaboration_mode: Option<CollaborationMode>,
    helper_authorization: collaboration::Draft,
    helper_forms: ui::HelperForms,
    question_form: Option<ui::QuestionForm>,
    draft: String,
    startup: StartupDraft,
    editing_withdrawn: bool,
    other_drafts: VecDeque<ComposerDraft>,
    ime_composing: bool,
    attachments: Vec<ImageAttachment>,
    local_files: Vec<LocalAttachment>,
    title: Option<String>,
}

#[derive(Clone)]
struct ComposerDraft {
    text: String,
    images: Vec<ImageAttachment>,
    local_files: Vec<LocalAttachment>,
    startup: StartupDraft,
    withdrawn: bool,
    provider: Option<Provider>,
    selection: Option<ModelSelection>,
}

struct OutgoingMessage {
    id: uuid::Uuid,
    provider: Provider,
    options: ModelOptions,
    draft: ComposerDraft,
    run: Option<String>,
    follow_up: bool,
    previous_follow_ups: HashSet<String>,
    follow_up_id: Option<String>,
    accepted: bool,
    failure: Option<SendFailure>,
}

impl OutgoingMessage {
    fn legacy_prompt(&self) -> &str {
        let text = self.draft.text.trim();
        if !text.is_empty() {
            text
        } else if !self.draft.local_files.is_empty() {
            "请查看所附文件。"
        } else {
            "请查看所附图片。"
        }
    }

    fn record_result(
        messages: &mut [Self],
        message_id: uuid::Uuid,
        result: &Result<Option<RunSummary>, SendFailure>,
    ) {
        let Some(outgoing) = messages.iter_mut().find(|message| message.id == message_id) else {
            return;
        };
        match result {
            Ok(run) => {
                outgoing.accepted = true;
                if let Some(run) = run {
                    outgoing.run = Some(run.id.clone());
                }
            }
            Err(problem) if outgoing.follow_up_id.is_none() && !outgoing.accepted => {
                outgoing.failure = Some(problem.clone());
            }
            Err(_) => {}
        }
    }

    fn visible_in(&self, snapshot: &Snapshot) -> bool {
        if self.run.as_ref() != Some(&snapshot.run.id) {
            return false;
        }
        if self.follow_up {
            self.follow_up_id
                .as_ref()
                .is_some_and(|id| snapshot.follow_ups.iter().any(|entry| &entry.id == id))
        } else {
            self.accepted
        }
    }
}

#[derive(Clone)]
struct SendFailure {
    detail: String,
    unconfirmed: bool,
}

impl SendFailure {
    fn rejected(detail: String) -> Self {
        Self {
            detail,
            unconfirmed: false,
        }
    }

    fn unconfirmed(detail: String) -> Self {
        Self {
            detail,
            unconfirmed: true,
        }
    }

    fn label(&self) -> &'static str {
        if self.unconfirmed {
            "发送未确认"
        } else {
            "发送失败"
        }
    }
}

impl View {
    fn new(provider: Provider) -> Self {
        Self {
            provider,
            target_provider: provider,
            needs_model_reselect: None,
            project_id: None,
            session: None,
            id: None,
            run: None,
            snapshot: None,
            finished_turn_elapsed_ms: None,
            transcript: Transcript::default(),
            history_loading: false,
            history_loaded: false,
            history_request_warning: None,
            history_attention_reply: None,
            attention_run: None,
            unavailable_attention_reply: None,
            attention_error: None,
            agent_inspection: None,
            context_report: None,
            outgoing: Vec::new(),
            submission: None,
            reveal_outgoing: false,
            stopping: false,
            last_finished: None,
            selection: ModelSelection::default(),
            run_model: None,
            permission_mode: None,
            collaboration_mode: None,
            helper_authorization: collaboration::Draft::default(),
            helper_forms: ui::HelperForms::default(),
            question_form: None,
            draft: String::new(),
            startup: StartupDraft::default(),
            editing_withdrawn: false,
            other_drafts: VecDeque::new(),
            ime_composing: false,
            attachments: Vec::new(),
            local_files: Vec::new(),
            title: None,
        }
    }

    fn latest_context(&self) -> Option<&engine::work::ContextUsage> {
        self.context_report
            .as_ref()
            .or_else(|| {
                self.snapshot.as_ref().and_then(|snapshot| {
                    snapshot
                        .follow_ups
                        .iter()
                        .rev()
                        .filter(|entry| entry.delivery == crate::service::Delivery::Sent)
                        .find_map(|entry| entry.work.context.as_ref())
                        .or(snapshot.work.context.as_ref())
                })
            })
            .or_else(|| {
                self.transcript
                    .messages
                    .iter()
                    .rev()
                    .find_map(|message| message.work.context.as_ref())
            })
    }

    fn is_new(&self) -> bool {
        self.id.is_none()
            && self.run.is_none()
            && self.snapshot.is_none()
            && self.attention_run.is_none()
    }

    fn visible_attention_read(&self, entry: &SessionAttention) -> AttentionRead {
        AttentionRead {
            unread_reply: entry
                .unread_reply
                .as_ref()
                .filter(|run_id| {
                    self.history_attention_reply.as_ref() == Some(run_id)
                        || self.unavailable_attention_reply.as_ref() == Some(run_id)
                        || self.snapshot.as_ref().is_some_and(|snapshot| {
                            snapshot.status != Status::Running && &snapshot.run.id == *run_id
                        })
                })
                .cloned(),
            unread_error: entry
                .unread_error
                .as_ref()
                .filter(|error| {
                    self.attention_error
                        .as_ref()
                        .is_some_and(|shown| shown.run_id == error.run_id)
                })
                .map(|error| error.run_id.clone()),
        }
    }

    fn selected_model<'a>(&'a self, catalog: Option<&'a ModelCatalog>) -> Option<&'a str> {
        if self.needs_model_reselect.is_some() {
            return None;
        }
        if let Some(model) = self.selection.model.as_deref() {
            return Some(model);
        }
        let active_provider = self
            .snapshot
            .as_ref()
            .and_then(|s| s.run.active_provider)
            .or_else(|| self.session.as_ref().and_then(|s| s.active_provider))
            .unwrap_or(self.provider);
        let matches_active = self.target_provider == active_provider;
        if matches_active {
            if let Some(model) = self
                .run_model
                .as_deref()
                .or(self.transcript.model.as_deref())
                .or_else(|| self.session.as_ref()?.model.as_deref())
            {
                return Some(model);
            }
        }
        if self.id.is_none() && self.run.is_none() || !matches_active {
            catalog?.default_model.as_deref()
        } else {
            None
        }
    }

    fn permission_target(&self) -> PermissionTarget {
        if let Some(bound) = self
            .session
            .as_ref()
            .and_then(|session| session.bindings.get(&self.target_provider))
        {
            return PermissionTarget {
                session_id: Some(bound.clone()),
                run_id: None,
            };
        }
        if self.target_provider != self.provider {
            return PermissionTarget {
                session_id: None,
                run_id: None,
            };
        }
        PermissionTarget {
            session_id: self.id.clone(),
            run_id: self.run.clone(),
        }
    }

    fn active_run_provider(&self) -> Provider {
        self.snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.run.active_provider)
            .unwrap_or(self.provider)
    }

    fn selected_permission<'a>(&'a self, catalog: Option<&ModelCatalog>) -> Option<&'a str> {
        self.permission_mode.as_deref().filter(|id| {
            catalog.is_none_or(|catalog| catalog.permission_modes.iter().any(|mode| mode.id == *id))
        })
    }

    fn busy(&self) -> bool {
        self.pending() || self.run.is_some()
    }

    fn pending(&self) -> bool {
        self.submission.is_some()
    }

    fn matches_run(&self, run: &RunSummary) -> bool {
        (run.provider == self.provider && self.id.is_some() && run.session_id == self.id)
            || self.session.as_ref().is_some_and(|session| {
                run.provider == session.provider && run.session_id.as_ref() == Some(&session.id)
            })
    }

    fn activity_run<'a>(
        &self,
        running: &'a [RunSummary],
        finished: &[RunSummary],
    ) -> Option<&'a RunSummary> {
        if self.pending()
            || self
                .run
                .as_ref()
                .is_some_and(|id| !finished.iter().any(|run| &run.id == id))
        {
            return None;
        }
        running.iter().find(|run| {
            self.matches_run(run)
                && self.run.as_ref() != Some(&run.id)
                && self.last_finished.as_ref() != Some(&run.id)
        })
    }

    fn track_run(&mut self, run: &RunSummary) -> bool {
        if self.run.as_ref() == Some(&run.id) {
            return false;
        }
        self.run = Some(run.id.clone());
        self.run_model.clone_from(&run.model);
        if self
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.run.id != run.id)
        {
            self.snapshot = None;
        }
        self.finished_turn_elapsed_ms = None;
        self.context_report = None;
        self.stopping = false;
        self.question_form = None;
        self.attention_run = None;
        self.unavailable_attention_reply = None;
        true
    }

    fn has_draft(&self) -> bool {
        !self.draft.trim().is_empty()
            || !self.attachments.is_empty()
            || !self.local_files.is_empty()
    }

    fn clear_startup_settings(&mut self) {
        self.startup = StartupDraft::default();
        for draft in &mut self.other_drafts {
            draft.startup = StartupDraft::default();
        }
    }

    fn show_draft(&mut self, draft: ComposerDraft) {
        let has_draft = self.has_draft();
        let previous = ComposerDraft {
            text: std::mem::replace(&mut self.draft, draft.text),
            images: std::mem::replace(&mut self.attachments, draft.images),
            local_files: std::mem::replace(&mut self.local_files, draft.local_files),
            startup: std::mem::replace(&mut self.startup, draft.startup),
            withdrawn: std::mem::replace(&mut self.editing_withdrawn, draft.withdrawn),
            provider: Some(self.target_provider),
            selection: Some(self.selection.clone()),
        };
        if let Some(provider) = draft.provider {
            self.target_provider = provider;
            if self.is_new() {
                self.provider = provider;
            }
        }
        if let Some(selection) = draft.selection {
            self.selection = selection;
            self.needs_model_reselect = None;
        }
        if has_draft {
            self.other_drafts.push_back(previous);
        }
    }

    fn reconcile_outgoing(&mut self) {
        if let Some(snapshot) = &self.snapshot {
            Self::reconcile_messages(&mut self.outgoing, snapshot);
        }
    }

    fn reconcile_messages(messages: &mut Vec<OutgoingMessage>, snapshot: &Snapshot) {
        let mut claimed = messages
            .iter()
            .filter_map(|message| message.follow_up_id.clone())
            .collect::<HashSet<_>>();
        messages.retain_mut(|message| {
            if !message.follow_up {
                if snapshot.run.client_message_id != Some(message.id)
                    && !(message.accepted && message.run.as_ref() == Some(&snapshot.run.id))
                {
                    return true;
                }
                message.run = Some(snapshot.run.id.clone());
                message.accepted = true;
                if initial_delivery_unconfirmed(snapshot) {
                    message.failure = Some(SendFailure::unconfirmed(
                        snapshot.error.clone().unwrap_or_default(),
                    ));
                    return true;
                }
                message.failure = None;
                return snapshot.status == Status::Running;
            }
            if message.run.as_ref() != Some(&snapshot.run.id) {
                return true;
            }
            let entry = snapshot.follow_ups.iter().find(|entry| {
                if let Some(id) = entry.client_message_id {
                    return id == message.id;
                }
                if let Some(id) = &message.follow_up_id {
                    return id == &entry.id;
                }
                // Older hosts omit the client ID. Only consider new entries after
                // the host has acknowledged this request.
                message.accepted
                    && !claimed.contains(&entry.id)
                    && !message.previous_follow_ups.contains(&entry.id)
                    && entry.prompt == message.legacy_prompt()
                    && entry.local_files == message.draft.local_files
                    && entry.images.iter().map(String::as_str).eq(message
                        .draft
                        .images
                        .iter()
                        .map(ImageAttachment::name))
            });
            let Some(entry) = entry else { return true };
            claimed.insert(entry.id.clone());
            message.follow_up_id = Some(entry.id.clone());
            match entry.delivery {
                crate::service::Delivery::Sent => false,
                crate::service::Delivery::Pending => {
                    message.failure = None;
                    true
                }
                crate::service::Delivery::Unsent => {
                    let detail = entry.error.clone().unwrap_or_default();
                    message.failure = Some(match entry.mode {
                        SendMode::Queue => SendFailure::rejected(detail),
                        SendMode::Steer => SendFailure::unconfirmed(detail),
                    });
                    true
                }
            }
        });
    }

    fn mark_missing_run(&mut self, run_id: &str, detail: &str) {
        for message in &mut self.outgoing {
            if message.run.as_deref() == Some(run_id) && message.failure.is_none() {
                message.failure = Some(SendFailure::unconfirmed(detail.to_owned()));
            }
        }
    }
}

fn initial_delivery_unconfirmed(snapshot: &Snapshot) -> bool {
    snapshot.status == Status::Failed
        && snapshot.output.is_empty()
        && snapshot.draft.is_empty()
        && snapshot.work.is_empty()
        && !snapshot
            .follow_ups
            .iter()
            .any(|entry| entry.delivery == crate::service::Delivery::Sent)
}

impl Desktop {
    fn new(
        service: Service,
        gateway: Gateway,
        cc: &eframe::CreationContext<'_>,
        brand: egui::TextureHandle,
        clipboard: Rc<input::ComposerClipboard>,
        updates: DesktopUpdates,
        restart: Rc<Cell<Option<update::Restart>>>,
    ) -> Self {
        let (outbox, inbox) = mpsc::channel();
        let saved_account = gateway.remote_account();
        let relay_url = saved_account
            .as_ref()
            .map(|a| a.relay_url.clone())
            .or_else(|| {
                cc.storage
                    .and_then(|storage| storage.get_string("relay_url"))
                    .map(|s| s.trim().to_owned())
                    .filter(|s| {
                        !s.is_empty()
                            && !s.eq_ignore_ascii_case("https://naro.bato.chat")
                            && !s.eq_ignore_ascii_case("https://naro.bato.chat/")
                    })
            })
            .unwrap_or_else(|| account::DEFAULT_RELAY_URL.to_owned());
        let relay_acknowledged_url = saved_account
            .as_ref()
            .and_then(|a| a.acknowledged_relay_url.clone());
        clipboard.set_context(cc.egui_ctx.clone());
        let model_catalogs = ModelCatalogCache::restore(cc.storage);
        let models = model_catalogs.catalogs(&ModelCatalogScope::Local);
        let mut app = Self {
            service,
            remote: None,
            local_view: None,
            recent_device: None,
            workspace_epoch: 0,
            gateway,
            collaborations: collaboration::Collaborations::default(),
            inbox,
            outbox,
            inventories: HashMap::new(),
            models,
            model_catalogs,
            inventory_pending: HashSet::new(),
            catalog_epoch: 0,
            running: Vec::new(),
            attention: Vec::new(),
            attention_read_pending: false,
            attention_read_retry: Instant::now(),
            last_runs: Instant::now(),
            activity_pending: false,
            last_snapshot: Instant::now(),
            snapshot_pending: false,
            snapshot_serial: 0,
            remote_error: None,
            snapshot_error: None,
            run_command_pending: false,
            permission_pending: false,
            permission_serial: 0,
            recent_run: None,
            title_revision: 0,
            view: View::new(Provider::Codex),
            history_serial: 0,
            parked_outgoing: HashMap::new(),
            model_preferences: cc
                .storage
                .and_then(|storage| eframe::get_value(storage, "model_preferences"))
                .unwrap_or_default(),
            conversation_speeds: cc
                .storage
                .and_then(|storage| eframe::get_value(storage, CONVERSATION_SPEEDS_STORAGE_KEY))
                .unwrap_or_default(),
            recent_run_snapshots: RecentRunSnapshots::default(),
            clipboard,
            language: cc
                .storage
                .and_then(|storage| storage.get_string("language"))
                .and_then(|code| Language::from_code(&code))
                .unwrap_or_default(),
            appearance: cc
                .storage
                .and_then(|storage| storage.get_string("appearance"))
                .and_then(|code| style::Appearance::from_code(&code))
                .unwrap_or_default(),
            send_mode: cc
                .storage
                .and_then(|storage| eframe::get_value(storage, "send_mode"))
                .unwrap_or_default(),
            epoch: 0,
            folder: cc
                .storage
                .and_then(|storage| storage.get_string("folder"))
                .map(PathBuf::from)
                .unwrap_or_default(),
            filters: None,
            search: String::new(),
            native_search: NativeSearch::default(),
            action_dialog: None,
            action_serial: 0,
            action_pending: HashMap::new(),
            composer_focus: None,
            restore_composer_focus: false,
            pair_dialog: false,
            device_tab: ui::DeviceTab::default(),
            pairing_qr: None,
            quota_dialog: false,
            showing_account_quota: false,
            quota_provider: Provider::Codex,
            quotas: HashMap::new(),
            token_usage: UsageData::default(),
            token_period: UsagePeriod::default(),
            codex_quota_reset: CodexQuotaReset::default(),
            target_device_url: String::new(),
            target_device_pending: false,
            target_device_error: None,
            pending_remote_pairing: None,
            last_pairing_poll: Instant::now(),
            pairing_poll_in_flight: false,
            relay_url,
            relay_acknowledged_url,
            relay_note: None,
            login_pending: None,
            login_poll_in_flight: false,
            last_login_poll: Instant::now(),
            account_info: None,
            account_loading: false,
            account_error: None,
            providers_relay_url: None,
            configured_providers: None,
            providers_loading: false,
            providers_error: None,
            privacy_dialog: false,
            privacy_info: None,
            privacy_error: None,
            delete_account_confirm: false,
            delete_account_pending: false,
            delete_account_error: None,
            revocation_report: None,
            revocation_error: None,
            settings_page: None,
            updates,
            restart,
            note: None,
            markdown: Default::default(),
            files: Default::default(),
            tree: Default::default(),
            git: Default::default(),
            #[cfg(not(target_os = "macos"))]
            attachment_picker: None,
            thumbnails: Default::default(),
            brand,
            #[cfg(target_os = "windows")]
            windows_title_bar: windows::TitleBar::install(cc),
        };
        app.appearance.apply(&cc.egui_ctx);
        app.restore_model_preference();
        app.restore_permission_mode(&cc.egui_ctx);
        app
    }

    fn workspace(&self) -> Workspace {
        match &self.remote {
            Some(remote) => Workspace::Remote(remote.clone()),
            None => Workspace::Local(self.service.clone()),
        }
    }

    fn background(
        &self,
        ctx: &egui::Context,
        f: impl FnOnce(Workspace) -> Update + Send + 'static,
    ) {
        let outbox = self.outbox.clone();
        let ctx = ctx.clone();
        let workspace = self.workspace();
        let epoch = self.workspace_epoch;
        std::thread::spawn(move || {
            let _ = outbox.send((epoch, f(workspace)));
            ctx.request_repaint();
        });
    }

    fn start_relay_login(&mut self, ctx: &egui::Context, provider: &str) {
        let relay_url = self.relay_url.trim().to_owned();
        if relay_url.is_empty() {
            self.relay_note = Some("请先填写中继服务器 HTTPS 地址".into());
            return;
        }
        self.relay_note = None;
        self.login_pending = None;
        let provider = provider.to_owned();
        self.background(ctx, move |_| {
            Update::LoginStarted(account::start_native_login(&relay_url, &provider))
        });
    }

    fn refresh_account_info(&mut self, ctx: &egui::Context) {
        let Some(acct) = self.gateway.remote_account() else {
            self.account_info = None;
            return;
        };
        if self.account_loading {
            return;
        }
        self.account_loading = true;
        self.account_error = None;
        self.background(ctx, move |_| {
            Update::AccountLoaded(account::fetch_account_info(
                &acct.relay_url,
                &acct.session_token,
            ))
        });
    }

    fn ensure_providers_loaded(&mut self, ctx: &egui::Context, relay_url: &str) {
        if self.providers_relay_url.as_deref() == Some(relay_url)
            && (self.providers_loading
                || self.configured_providers.is_some()
                || self.providers_error.is_some())
        {
            return;
        }
        let target = relay_url.to_owned();
        self.providers_relay_url = Some(target.clone());
        self.configured_providers = None;
        self.providers_loading = true;
        self.providers_error = None;
        self.background(ctx, move |_| {
            let res = account::fetch_providers(&target);
            Update::ProvidersLoaded(target, res)
        });
    }

    fn open_privacy_dialog(&mut self, ctx: &egui::Context) {
        self.privacy_dialog = true;
        self.privacy_error = None;
        let relay_url = self
            .gateway
            .remote_account()
            .map(|a| a.relay_url)
            .unwrap_or_else(|| self.relay_url.trim().to_owned());
        if !relay_url.is_empty() {
            self.background(ctx, move |_| {
                Update::PrivacyLoaded(account::fetch_privacy(&relay_url))
            });
        }
    }

    fn logout_cloud_account(&mut self, ctx: &egui::Context) {
        if let Some(acct) = self.gateway.remote_account() {
            let relay_url = acct.relay_url.clone();
            let token = acct.session_token.clone();
            std::thread::spawn(move || account::logout_relay(&relay_url, &token));
        }
        self.gateway.unbind_remote_account();
        self.account_info = None;
        self.account_error = None;
        self.providers_relay_url = None;
        self.configured_providers = None;
        self.providers_loading = false;
        self.providers_error = None;
        self.login_pending = None;
        self.pending_remote_pairing = None;
        self.pairing_qr = None;
        if self.remote.is_some() {
            self.return_to_local(ctx);
        }
    }

    fn delete_cloud_account(&mut self, ctx: &egui::Context) {
        let Some(acct) = self.gateway.remote_account() else {
            return;
        };
        if self.delete_account_pending {
            return;
        }
        self.delete_account_pending = true;
        self.delete_account_error = None;
        self.background(ctx, move |_| {
            Update::AccountDeleted(account::delete_cloud_account(
                &acct.relay_url,
                &acct.session_token,
            ))
        });
    }

    fn connect_device_by_invite(&mut self, ctx: &egui::Context) {
        if !self.can_switch_workspace() {
            return;
        }
        let Some(acct) = self.gateway.remote_account() else {
            self.target_device_error = Some("请先登录 Naro 账号后再连接其他电脑".into());
            return;
        };
        self.target_device_pending = true;
        self.target_device_error = None;
        self.pending_remote_pairing = None;
        let invite = self.target_device_url.clone();
        let client_name = self.gateway.device_name().to_owned();
        let token = acct.session_token;
        self.background(ctx, move |_| {
            Update::PairingStarted(RemoteClient::start_pairing(&invite, &token, &client_name))
        });
    }

    fn connect_known_device(&mut self, ctx: &egui::Context, device_url: String) {
        if !self.can_switch_workspace() {
            return;
        }
        let Some(acct) = self.gateway.remote_account() else {
            self.target_device_error = Some("请先登录 Naro 账号".into());
            return;
        };
        let token = acct.session_token;
        self.target_device_pending = true;
        self.target_device_error = None;
        if let Some(client_id) = account::saved_client_id(&device_url) {
            self.background(ctx, move |_| {
                Update::Connected(RemoteClient::reconnect_authorized(
                    &device_url,
                    &token,
                    &client_id,
                ))
            });
        } else {
            let client_name = self.gateway.device_name().to_owned();
            self.background(ctx, move |_| {
                Update::PairingStarted(RemoteClient::start_direct_pairing(
                    &device_url,
                    &token,
                    &client_name,
                ))
            });
        }
    }

    fn return_to_local(&mut self, ctx: &egui::Context) {
        if !self.can_switch_workspace() {
            return;
        }
        if let Some(saved) = self.local_view.take()
            && let Some(remote) = self.remote.take()
        {
            self.recent_device = Some((remote, self.replace_view(saved)));
            self.reload_workspace(ctx);
        }
    }

    fn can_switch_workspace(&self) -> bool {
        !self.target_device_pending
            && !self.view.pending()
            && !self.run_command_pending
            && self.action_pending.is_empty()
            && !self.codex_quota_reset.pending
            && self.collaborations.writing.is_empty()
    }

    fn can_navigate_in_workspace(&self) -> bool {
        self.remote.is_none() || (!self.view.pending() && !self.run_command_pending)
    }

    fn reopen_device(&mut self, ctx: &egui::Context) {
        if self.can_switch_workspace()
            && let Some((remote, saved)) = self.recent_device.take()
        {
            self.open_device(ctx, remote, saved);
        }
    }

    fn finish_device_connection(&mut self, ctx: &egui::Context, remote: RemoteClient) {
        self.target_device_url.clear();
        self.target_device_error = None;
        let saved = SavedView {
            view: View::new(Provider::Codex),
            folder: PathBuf::new(),
            model_preferences: HashMap::new(),
        };
        if self.can_switch_workspace() {
            self.recent_device = None;
            self.open_device(ctx, remote, saved);
        } else {
            self.recent_device = Some((remote, saved));
        }
    }

    fn open_device(&mut self, ctx: &egui::Context, remote: RemoteClient, saved: SavedView) {
        self.local_view = Some(self.replace_view(saved));
        self.remote = Some(remote);
        self.reload_workspace(ctx);
    }

    fn replace_view(&mut self, mut saved: SavedView) -> SavedView {
        // A workspace switch must never park authorization or private helper answers for replay.
        self.view.helper_authorization = collaboration::Draft::default();
        self.view.helper_forms = ui::HelperForms::default();
        saved.view.helper_authorization = collaboration::Draft::default();
        saved.view.helper_forms = ui::HelperForms::default();
        SavedView {
            view: std::mem::replace(&mut self.view, saved.view),
            folder: std::mem::replace(&mut self.folder, saved.folder),
            model_preferences: std::mem::replace(
                &mut self.model_preferences,
                saved.model_preferences,
            ),
        }
    }

    fn reload_workspace(&mut self, ctx: &egui::Context) {
        self.workspace_epoch += 1;
        self.collaborations = collaboration::Collaborations::default();
        self.view.helper_authorization = collaboration::Draft::default();
        self.view.helper_forms = ui::HelperForms::default();
        self.catalog_epoch += 1;
        self.begin_navigation();
        self.inventories.clear();
        let scope = self.model_catalog_scope();
        self.model_catalogs.activate(&scope);
        self.models = self.model_catalogs.catalogs(&scope);
        self.inventory_pending.clear();
        self.running.clear();
        self.attention.clear();
        self.attention_read_pending = false;
        self.attention_read_retry = Instant::now();
        self.recent_run = None;
        self.title_revision = 0;
        self.activity_pending = false;
        self.last_runs = Instant::now() - Duration::from_secs(2);
        self.remote_error = None;
        self.run_command_pending = false;
        self.filters = None;
        self.search.clear();
        self.native_search = NativeSearch::default();
        self.action_dialog = None;
        self.action_pending.clear();
        self.quota_dialog = false;
        self.quotas.clear();
        self.token_usage = UsageData::default();
        self.codex_quota_reset = CodexQuotaReset::default();
        self.pair_dialog = false;
        self.pairing_qr = None;
        self.files = files::FileViewer::default();
        self.tree = file_tree::FileTree::default();
        self.git.reset_for_workspace();
        self.thumbnails = thumbnails::Thumbnails::default();
        self.markdown = egui_commonmark::CommonMarkCache::default();
        #[cfg(not(target_os = "macos"))]
        {
            self.attachment_picker = None;
        }
        self.note = None;
        self.restore_permission_mode(ctx);
        self.refresh_inventory(ctx, false);
        self.warm_models(ctx);
        if self.view.run.is_none() {
            self.read_history(ctx, self.view.snapshot.is_some());
        }
    }

    fn refresh_inventory(&mut self, ctx: &egui::Context, force: bool) {
        let epoch = self.catalog_epoch;
        for provider in Provider::ALL {
            if self.inventory_pending.insert(provider) {
                self.background(ctx, move |service| {
                    Update::Inventory(epoch, provider, service.inventory(provider, force))
                });
            }
        }
    }

    fn model_catalog_scope(&self) -> ModelCatalogScope {
        self.remote
            .as_ref()
            .map_or(ModelCatalogScope::Local, RemoteClient::model_catalog_scope)
    }

    fn model_catalog_entry(&self, provider: Provider) -> Option<&CachedModelCatalog> {
        self.model_catalogs
            .entry(&self.model_catalog_scope(), provider)
    }

    fn warm_models(&mut self, ctx: &egui::Context) {
        for provider in Provider::ALL {
            self.load_models(ctx, provider, false);
        }
    }

    fn load_models(&mut self, ctx: &egui::Context, provider: Provider, manual: bool) {
        let scope = self.model_catalog_scope();
        let Some(id) = self.model_catalogs.start(&scope, provider, manual) else {
            return;
        };
        // Even automatic validation must bypass the service's indefinite cache, but
        // only once per launch/scope. Panels, focus and session changes are no-ops.
        self.background(ctx, move |workspace| {
            Update::Models(scope, provider, id, workspace.models(provider, true))
        });
    }

    fn finish_models(
        &mut self,
        scope: ModelCatalogScope,
        provider: Provider,
        id: uuid::Uuid,
        result: Result<ModelCatalog, String>,
    ) {
        if self.model_catalogs.complete(&scope, provider, id, result) == Some(true)
            && scope == self.model_catalog_scope()
            && let Some(catalog) = self
                .model_catalogs
                .entry(&scope, provider)
                .and_then(|entry| entry.catalog.as_ref())
        {
            // Only a cold first load validates preferences. A background update of an
            // existing list must not override a model/effort the user has just chosen.
            if !self.models.contains_key(&provider) && self.view.target_provider == provider {
                if let Some(saved) = self.view.selection.model.clone()
                    && !catalog.models.iter().any(|model| model.id == saved)
                {
                    self.view.needs_model_reselect = Some(saved);
                    self.view.selection = ModelSelection::default();
                } else if self.view.is_new() || self.view.target_provider != self.view.provider {
                    self.view.selection.retain_supported(catalog);
                }
            }
            // Unchanged responses never replace the displayed catalog at all.
            self.models.insert(provider, catalog.clone());
        }
    }

    fn load_quota(&mut self, ctx: &egui::Context, provider: Provider, force: bool) {
        if provider == Provider::Codex && self.codex_quota_reset.pending {
            return;
        }
        if self.quotas.entry(provider).or_default().start(force) {
            self.background(ctx, move |workspace| {
                Update::Quota(provider, workspace.quota(provider))
            });
        }
    }

    fn load_token_usage(&mut self, ctx: &egui::Context, force: bool) {
        if self.token_usage.start(force) {
            self.background(ctx, |workspace| Update::TokenUsage(workspace.token_usage()));
        }
    }

    fn submit_quota_reset(&mut self, ctx: &egui::Context) {
        if self
            .quotas
            .get(&Provider::Codex)
            .is_some_and(|entry| entry.pending)
        {
            return;
        }
        let reset = &mut self.codex_quota_reset;
        if let Some(id) = reset.request
            && !reset.pending
        {
            reset.pending = true;
            reset.error = None;
            self.background(ctx, move |workspace| {
                Update::CodexQuotaReset(workspace.reset_codex_quota(id))
            });
        }
    }

    fn open_settings(&mut self) {
        let mut page = SettingsPage {
            remote_file_access: settings::remote_file_access(),
            remote_git_access: settings::remote_git_access(),
            ..SettingsPage::default()
        };
        match settings::cli_proxy() {
            Ok(Some(proxy)) => page.proxy_address = proxy.to_string(),
            Ok(None) => {}
            Err(error) => page.proxy_result = Some(Err(error)),
        }
        match settings::cli_paths() {
            Ok(mut paths) => {
                settings::fill_detected_cli_paths(&mut paths);
                page.cli_paths = paths;
            }
            Err(message) => {
                page.cli_path_result = Some(Err(CliPathError {
                    provider: None,
                    message,
                }));
            }
        }
        self.settings_page = Some(page);
    }

    fn save_proxy_settings(&mut self, ctx: &egui::Context) {
        let Some(page) = &mut self.settings_page else {
            return;
        };
        let result = settings::save_cli_proxy(&page.proxy_address);
        let saved = result.is_ok();
        page.proxy_result = Some(result);
        if saved {
            self.refresh_cli_settings(ctx);
        }
    }

    fn save_cli_path_settings(&mut self, ctx: &egui::Context) {
        let Some(page) = &mut self.settings_page else {
            return;
        };
        let result = settings::save_cli_paths(&mut page.cli_paths);
        let saved = result.is_ok();
        page.cli_path_result = Some(result);
        if saved {
            self.refresh_cli_settings(ctx);
        }
    }

    fn refresh_cli_settings(&mut self, ctx: &egui::Context) {
        self.service.invalidate_cli_catalogs();
        // CLI settings are always local, even when edited while viewing a remote.
        // Dropping request IDs also rejects completions from the old CLI/configuration.
        self.model_catalogs.invalidate(&ModelCatalogScope::Local);
        if self.remote.is_none() {
            self.catalog_epoch += 1;
            self.inventory_pending.clear();
            self.models.clear();
            self.refresh_inventory(ctx, true);
            self.warm_models(ctx);
        }
    }

    fn codex_projects(&self) -> &[Project] {
        self.inventories
            .get(&Provider::Codex)
            .and_then(|result| result.as_ref().ok())
            .map_or(&[], |inventory| inventory.projects.as_slice())
    }

    fn codex_project(&self, id: &str) -> Option<&Project> {
        self.codex_projects()
            .iter()
            .find(|project| project.id == id)
    }

    fn restore_model_preference(&mut self) {
        let provider = self.view.target_provider;
        let mut selection = self
            .model_preferences
            .get(&provider)
            .cloned()
            .unwrap_or_default();
        self.view.needs_model_reselect = None;
        if let Some(catalog) = self.models.get(&provider) {
            if let Some(saved) = selection.model.clone()
                && !catalog.models.iter().any(|model| model.id == saved)
            {
                self.view.needs_model_reselect = Some(saved);
                selection = ModelSelection::default();
            } else {
                selection.retain_supported(catalog);
            }
        }
        self.view.selection = selection;
    }

    fn select_target_provider(&mut self, ctx: &egui::Context, next: Provider) {
        if self.view.target_provider == next {
            return;
        }
        self.view.target_provider = next;
        if self.view.is_new() {
            self.view.provider = next;
            if next != Provider::Codex {
                self.view.project_id = None;
            }
            if next != Provider::Claude {
                self.view.startup.worktree.clear();
            }
        }
        if next != Provider::Codex {
            self.view.collaboration_mode = None;
        }
        self.restore_model_preference();
        self.restore_permission_mode(ctx);
        self.load_models(ctx, next, false);
    }

    fn restore_permission_mode(&mut self, ctx: &egui::Context) {
        self.permission_serial += 1;
        let serial = self.permission_serial;
        let provider = self.view.target_provider;
        let target = self.view.permission_target();
        self.view.permission_mode = None;
        if self.remote.is_some() {
            self.permission_pending = true;
            self.background(ctx, move |workspace| {
                Update::Permission(serial, workspace.permission_mode(provider, &target))
            });
        } else {
            self.finish_permission(self.service.permission_mode(provider, &target));
        }
    }

    fn save_permission_mode(&mut self, ctx: &egui::Context, mode: Option<String>) {
        self.permission_serial += 1;
        let serial = self.permission_serial;
        let provider = self.view.target_provider;
        let target = self.view.permission_target();
        if self.remote.is_some() {
            self.permission_pending = true;
            self.background(ctx, move |workspace| {
                let result = workspace.save_permission_mode(provider, &target, mode.as_deref());
                Update::Permission(serial, result.map(|()| mode))
            });
        } else {
            let result = self
                .service
                .save_permission_mode(provider, &target, mode.as_deref());
            self.finish_permission(result.map(|()| mode));
        }
    }

    fn finish_permission(&mut self, result: Result<Option<String>, String>) {
        self.permission_pending = false;
        match result {
            Ok(mode) => self.view.permission_mode = mode,
            Err(problem) => {
                self.note = Some(problem);
            }
        }
    }

    fn reset_snapshot_poll(&mut self) {
        self.snapshot_serial += 1;
        self.snapshot_pending = false;
        self.last_snapshot = Instant::now() - Duration::from_secs(1);
    }

    fn begin_navigation(&mut self) {
        self.epoch += 1;
        self.history_serial += 1;
        self.view.history_loading = false;
        self.view.history_attention_reply = None;
        self.view.unavailable_attention_reply = None;
        self.view.attention_error = None;
        self.view.agent_inspection = None;
        self.snapshot_error = None;
        self.reset_snapshot_poll();
    }

    fn outgoing_conversation(&self) -> OutgoingConversation {
        let target = if let Some(session) = &self.view.id {
            OutgoingTarget::Session(session.clone())
        } else if let Some(run) = &self.view.run {
            OutgoingTarget::Run(run.clone())
        } else {
            OutgoingTarget::New(self.folder.clone(), self.view.project_id.clone())
        };
        OutgoingConversation {
            scope: self.model_catalog_scope(),
            provider: self.view.provider,
            target,
        }
    }

    fn selected_fast_mode(&self, catalog: Option<&ModelCatalog>) -> Option<bool> {
        let model = self.view.selected_model(catalog)?;
        if catalog
            .and_then(|catalog| catalog.models.iter().find(|choice| choice.id == model))
            .is_some_and(|choice| !choice.fast_mode)
        {
            return None;
        }
        self.view.selection.fast_mode.or_else(|| {
            if self.view.is_new() {
                return None;
            }
            self.conversation_speeds.get(
                &self.outgoing_conversation(),
                self.view.target_provider,
                model,
            )
        })
    }

    fn remember_conversation_speed(&mut self, model: String, fast: bool) {
        let key = self.outgoing_conversation();
        if !matches!(key.target, OutgoingTarget::New(..)) {
            self.conversation_speeds
                .save(key, self.view.target_provider, model, fast);
        }
    }

    fn park_conversation(&mut self) {
        if let Some(snapshot) = self.view.snapshot.take() {
            self.recent_run_snapshots.remember(
                self.model_catalog_scope(),
                snapshot,
                self.view.transcript.messages.len(),
            );
        }
        self.park_outgoing();
    }

    fn park_outgoing(&mut self) {
        if self.view.outgoing.is_empty() && self.view.submission.is_none() {
            return;
        }
        self.parked_outgoing.insert(
            self.outgoing_conversation(),
            ParkedOutgoing {
                messages: std::mem::take(&mut self.view.outgoing),
                submission: self.view.submission.take(),
            },
        );
    }

    fn restore_outgoing(&mut self, ctx: &egui::Context) {
        let mut key = self.outgoing_conversation();
        let parked = self.parked_outgoing.remove(&key).or_else(|| {
            key.target = OutgoingTarget::Run(self.view.run.as_ref()?.clone());
            self.parked_outgoing.remove(&key)
        });
        if let Some(parked) = parked {
            self.view.outgoing = parked.messages;
            self.view.submission = parked.submission;
            if self.remote.is_some() {
                self.refresh_outgoing_snapshots(ctx);
            } else {
                let runs: HashSet<_> = self
                    .view
                    .outgoing
                    .iter()
                    .filter_map(|message| message.run.clone())
                    .collect();
                for id in runs {
                    if let Ok(run) = self.service.run(&id) {
                        let snapshot = run.snapshot();
                        View::reconcile_messages(&mut self.view.outgoing, &snapshot);
                        if snapshot.status == Status::Running && self.view.run.is_none() {
                            self.view.track_run(&snapshot.run);
                        }
                    } else {
                        self.view.mark_missing_run(&id, "");
                    }
                }
            }
        }
    }

    fn refresh_outgoing_snapshots(&self, ctx: &egui::Context) {
        let Some(remote) = &self.remote else {
            return;
        };
        let runs = self
            .view
            .outgoing
            .iter()
            .filter(|message| {
                message.accepted
                    || message.follow_up_id.is_some()
                    || message
                        .failure
                        .as_ref()
                        .is_some_and(|failure| failure.unconfirmed)
            })
            .filter_map(|message| message.run.clone())
            .filter(|id| self.view.run.as_ref() != Some(id))
            .collect::<HashSet<_>>();
        for id in runs {
            let remote = remote.clone();
            let epoch = self.epoch;
            self.background(ctx, move |_| {
                let result = remote.snapshot(&id);
                Update::OutgoingSnapshot(epoch, id, result)
            });
        }
    }

    fn current_git_cwd(&self) -> Option<PathBuf> {
        let path = self
            .view
            .session
            .as_ref()
            .map(|session| &session.cwd)
            .filter(|path| !path.as_os_str().is_empty())
            .or_else(|| (!self.folder.as_os_str().is_empty()).then_some(&self.folder))?;
        Some(path.clone())
    }

    fn sync_git_cwd(&mut self, ctx: &egui::Context) {
        let cwd = self.current_git_cwd();
        self.tree.set_root(cwd.clone());
        if self.git.set_cwd(cwd) && (self.git.is_open() || self.tree.is_open()) {
            self.refresh_git(ctx);
        }
    }

    fn toggle_tree_panel(&mut self, ctx: &egui::Context) {
        if self.tree.is_open() {
            self.tree.close();
            return;
        }
        self.git.close();
        self.files.close();
        let cwd = self.current_git_cwd();
        self.tree.set_root(cwd.clone());
        self.tree.open();
        self.git.set_cwd(cwd);
        self.refresh_git(ctx);
    }

    fn handle_tree_command(&mut self, ctx: &egui::Context, command: file_tree::TreeCommand) {
        match command {
            file_tree::TreeCommand::Close => self.tree.close(),
            file_tree::TreeCommand::Refresh => {
                self.tree.refresh();
                self.refresh_git(ctx);
            }
            file_tree::TreeCommand::OpenFile(path) => {
                let Some(cwd) = self.current_git_cwd() else {
                    return;
                };
                self.tree.close();
                self.files.open_from_tree(ctx, path, &cwd);
            }
        }
    }

    fn toggle_git_panel(&mut self, ctx: &egui::Context) {
        if self.git.is_open() {
            self.git.close();
            return;
        }
        self.files.close();
        self.tree.close();
        self.git.open = true;
        let cwd = self.current_git_cwd();
        self.git.set_cwd(cwd);
        self.refresh_git(ctx);
    }

    fn refresh_git(&mut self, ctx: &egui::Context) {
        let Some(cwd) = self.current_git_cwd() else {
            self.git.loading = false;
            return;
        };
        self.git.cwd = Some(cwd.clone());
        self.git.serial += 1;
        let serial = self.git.serial;
        self.git.loading = true;
        self.git.error = None;
        self.background(ctx, move |workspace| {
            Update::GitStatus(serial, workspace.git_status(&cwd))
        });
    }

    fn load_git_diff(&mut self, ctx: &egui::Context, request: crate::git::GitDiffRequest) {
        let Some(cwd) = self.git.cwd.clone().or_else(|| self.current_git_cwd()) else {
            return;
        };
        self.git.diff_serial += 1;
        let serial = self.git.diff_serial;
        self.git.diff_loading = true;
        self.git.diff_error = None;
        self.background(ctx, move |workspace| {
            Update::GitDiff(serial, workspace.git_diff(&cwd, &request))
        });
    }

    fn run_git_action(&mut self, ctx: &egui::Context, action: crate::git::GitAction) {
        if self.git.action_pending {
            return;
        }
        let Some(cwd) = self.git.cwd.clone().or_else(|| self.current_git_cwd()) else {
            return;
        };
        self.git.serial += 1;
        let serial = self.git.serial;
        self.git.action_pending = true;
        self.git.error = None;
        self.git.notice = None;
        let action_for_update = action.clone();
        self.background(ctx, move |workspace| {
            let result = workspace.git_action(&cwd, &action);
            Update::GitAction(serial, action_for_update, result)
        });
    }

    fn generate_git_commit_message(&mut self, ctx: &egui::Context, amend: bool) {
        if self.git.generating_message || self.git.action_pending {
            return;
        }
        let Some(cwd) = self.git.cwd.clone().or_else(|| self.current_git_cwd()) else {
            return;
        };
        self.git.generate_serial += 1;
        let serial = self.git.generate_serial;
        self.git.generating_message = true;
        self.git.error = None;
        self.git.notice = None;
        let provider = Some(self.view.provider);
        let model = self
            .view
            .selected_model(self.models.get(&self.view.provider))
            .map(str::to_owned);
        let language = Some(self.language.code().to_owned());
        self.background(ctx, move |workspace| {
            let result = workspace.git_generate_commit_message(
                &cwd,
                amend,
                provider,
                model.as_deref(),
                language.as_deref(),
            );
            Update::GitCommitMessage(serial, result)
        });
    }

    fn handle_git_command(&mut self, ctx: &egui::Context, command: git::GitCommand) {
        match command {
            git::GitCommand::Refresh => self.refresh_git(ctx),
            git::GitCommand::LoadDiff(request) => self.load_git_diff(ctx, request),
            git::GitCommand::RunAction(action) => self.run_git_action(ctx, action),
            git::GitCommand::GenerateCommitMessage { amend } => {
                self.generate_git_commit_message(ctx, amend);
            }
            git::GitCommand::Close => self.git.close(),
        }
    }

    fn new_view(
        &mut self,
        ctx: &egui::Context,
        folder: Option<PathBuf>,
        project_id: Option<String>,
    ) {
        if !self.can_navigate_in_workspace() {
            return;
        }
        let provider = if project_id.is_some() {
            Provider::Codex
        } else if folder.is_some() {
            self.filters.unwrap_or(self.view.provider)
        } else {
            self.view.provider
        };
        self.park_conversation();
        if let Some(folder) = folder {
            self.folder = folder;
        }
        self.begin_navigation();
        self.view = View::new(provider);
        self.restore_model_preference();
        self.view.project_id = project_id;
        self.restore_outgoing(ctx);
        self.note = None;
        self.restore_permission_mode(ctx);
        self.load_models(ctx, self.view.provider, false);
    }

    fn open(&mut self, ctx: &egui::Context, session: Session) {
        if !self.can_navigate_in_workspace() {
            return;
        }
        self.park_conversation();
        self.begin_navigation();
        self.note = None;
        self.view = View::new(session.provider);
        self.view.target_provider = session.active_provider.unwrap_or(session.provider);
        self.view.id = Some(session.id.clone());
        self.view.title = Some(session.title.clone());
        let active_run = if self.remote.is_some() {
            self.running
                .iter()
                .find(|run| self.view.matches_run(run))
                .cloned()
        } else {
            self.service.active_run(session.provider, &session.id)
        };
        if let Some(run) = active_run {
            self.view.track_run(&run);
            if let Some(active) = run.active_provider {
                self.view.target_provider = active;
            }
        }
        self.view.session = Some(session);
        self.restore_conversation(ctx);
    }

    fn open_run(&mut self, ctx: &egui::Context, run: RunSummary) {
        if !self.can_navigate_in_workspace() {
            return;
        }
        self.park_conversation();
        self.begin_navigation();
        self.note = None;
        self.view = View::new(run.provider);
        self.view.target_provider = run.active_provider.unwrap_or(run.provider);
        self.view.track_run(&run);
        self.view.title = Some(run.title);
        self.view.id = run.session_id;
        self.restore_conversation(ctx);
    }

    fn open_attention(&mut self, ctx: &egui::Context, attention: SessionAttention) {
        if !self.can_navigate_in_workspace() {
            return;
        }
        let run = self
            .running
            .iter()
            .find(|run| run.id == attention.run_id)
            .cloned()
            .unwrap_or(RunSummary {
                id: attention.run_id.clone(),
                client_message_id: None,
                provider: attention.provider,
                active_provider: None,
                session_id: attention.session_id.clone(),
                title: attention.title,
                model: None,
            });
        self.open_run(ctx, run);
        if attention.session_id.is_none() {
            self.view.attention_run = Some(attention.run_id);
        }
    }

    fn active_attention(&self) -> Option<&SessionAttention> {
        self.attention.iter().find(|entry| {
            entry.provider == self.view.provider
                && match entry.session_id.as_deref() {
                    Some(id) => self.view.id.as_deref() == Some(id),
                    None => [
                        self.view.run.as_deref(),
                        self.view.last_finished.as_deref(),
                        self.view.attention_run.as_deref(),
                    ]
                    .into_iter()
                    .any(|id| id == Some(entry.run_id.as_str())),
                }
        })
    }

    fn acknowledge_visible_attention(&mut self, ctx: &egui::Context) {
        if self.activity_pending
            || self.attention_read_pending
            || Instant::now() < self.attention_read_retry
            || !ctx.input(|input| input.focused && input.viewport().minimized != Some(true))
            || ctx.memory(|memory| memory.top_modal_layer().is_some())
        {
            return;
        }
        let Some(entry) = self.active_attention() else {
            return;
        };
        let read = self.view.visible_attention_read(entry);
        if read.unread_reply.is_none() && read.unread_error.is_none() {
            return;
        }
        let entry = entry.clone();
        self.attention_read_pending = true;
        self.background(ctx, move |workspace| {
            let succeeded = workspace.acknowledge_attention(&entry, &read).is_ok();
            Update::AttentionRead(entry, read, succeeded)
        });
    }

    fn restore_cached_history(&mut self) {
        if let Some(id) = &self.view.id
            && let Some(transcript) = self.workspace().cached_transcript(self.view.provider, id)
        {
            self.view.transcript = transcript;
            self.view.history_loaded = true;
        }
    }

    fn restore_conversation(&mut self, ctx: &egui::Context) {
        let cached = self
            .recent_run_snapshots
            .take(&self.model_catalog_scope(), &self.view);
        if let Some(entry) = &cached {
            if self.view.id.is_none() {
                self.view.id.clone_from(&entry.snapshot.run.session_id);
            }
        }
        self.restore_cached_history();
        if let Some(RecentRunSnapshot {
            snapshot,
            history_count,
            ..
        }) = cached
        {
            if snapshot.status == Status::Running {
                self.view.run = Some(snapshot.run.id.clone());
            } else {
                self.view.run = None;
                self.view.last_finished = Some(snapshot.run.id.clone());
            }
            if snapshot.status == Status::Running
                || !snapshot.appears_in(&self.view.transcript, history_count)
            {
                self.view.run_model.clone_from(&snapshot.run.model);
                self.view.snapshot = Some(snapshot);
            } else {
                self.view.finished_turn_elapsed_ms = snapshot.turn_elapsed_ms;
            }
        }
        self.restore_outgoing(ctx);
        self.restore_permission_mode(ctx);
        self.load_models(ctx, self.view.target_provider, false);
        if self.remote.is_some() || !self.view.history_loaded || !self.view.busy() {
            let refresh = self.view.run.is_none() && self.view.snapshot.is_some();
            self.read_history(ctx, refresh);
        }
    }

    fn read_history(&mut self, ctx: &egui::Context, refresh: bool) {
        self.request_history(ctx, refresh, None);
    }

    fn request_history(&mut self, ctx: &egui::Context, refresh: bool, search: Option<String>) {
        let Some(id) = self.view.id.clone() else {
            return;
        };
        if self.view.history_loading && !refresh {
            return;
        }
        self.history_serial += 1;
        let serial = self.history_serial;
        let snapshot_serial = self.snapshot_serial;
        self.view.history_loading = true;
        let provider = self.view.provider;
        let unread_reply = self
            .active_attention()
            .and_then(|entry| entry.unread_reply.clone());
        let reload = refresh || unread_reply.is_some() || search.is_some();
        let since = self.view.transcript.revision.clone();
        self.background(ctx, move |workspace| {
            let result = workspace
                .history(provider, &id, reload, since.as_deref())
                .map(|(session, transcript, active)| {
                    let first_message = search
                        .as_deref()
                        .and_then(|query| {
                            let messages = &transcript.as_ref()?.messages;
                            let occurrence = workspace.occurrences(&session, query).ok()?;
                            let turn = occurrence["data"][0]["turnId"].as_str()?;
                            messages
                                .iter()
                                .position(|message| message.turn_id.as_deref() == Some(turn))
                        })
                        .unwrap_or_default();
                    HistoryRead {
                        session,
                        transcript,
                        active,
                        snapshot_serial,
                        first_message,
                    }
                });
            Update::Transcript(serial, result, refresh, unread_reply)
        });
    }

    fn discard_cached_history(&mut self, warning: String) {
        if let Some(id) = &self.view.id {
            if let Some(remote) = &self.remote {
                remote.forget_history(self.view.provider, id);
            } else {
                self.service.forget_transcript(self.view.provider, id);
            }
        }
        self.view.transcript = Transcript::default();
        self.view.history_loaded = false;
        self.view.history_attention_reply = None;
        self.view.history_request_warning = Some(warning);
        self.view.finished_turn_elapsed_ms = None;
        self.view.context_report = None;
    }

    fn apply_history(&mut self, history: Transcript, refresh: bool, unread_reply: Option<String>) {
        if refresh
            && self.view.snapshot.as_ref().is_some_and(|snapshot| {
                snapshot.status != Status::Running
                    && !snapshot.appears_in(&history, self.view.transcript.messages.len())
            })
        {
            self.view.history_request_warning = history.warning;
            return;
        }
        if self.view.transcript.revision != history.revision
            || self.view.transcript.messages.len() != history.messages.len()
        {
            self.view.finished_turn_elapsed_ms = None;
        }
        if unread_reply.is_some() {
            self.view.history_attention_reply = unread_reply.filter(|_| {
                history.messages.iter().any(|entry| entry.role == engine::Role::Assistant)
            });
        }
        self.view.transcript = history;
        self.view.history_loaded = true;
        self.view.context_report = None;
        if refresh && !self.view.busy() {
            if let Some(snapshot) = self.view.snapshot.take() {
                self.view.finished_turn_elapsed_ms = snapshot.turn_elapsed_ms;
            }
            self.view.run_model = None;
        }
    }

    fn add_files(&mut self, paths: Vec<PathBuf>) {
        if self.view.pending() {
            return;
        }
        let (images, references) = paths.into_iter().partition::<Vec<_>, _>(|path| {
            path.extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| {
                    matches!(
                        ext.to_ascii_lowercase().as_str(),
                        "png" | "jpg" | "jpeg" | "gif" | "webp"
                    )
                })
                && path.is_file()
        });
        if self.remote.is_some() && !references.is_empty() {
            self.note = Some("远程会话支持从本机发送图片。".into());
        }
        for path in references.into_iter().filter(|_| self.remote.is_none()) {
            let directory = path.is_dir();
            let Ok(path) = path.into_os_string().into_string() else {
                self.note = Some("附件路径包含无法显示的字符。".into());
                continue;
            };
            if !self.view.local_files.iter().any(|file| file.path == path) {
                self.view
                    .local_files
                    .push(LocalAttachment { path, directory });
            }
        }
        if !images.is_empty() {
            self.add_images(images);
        }
    }

    fn add_images(&mut self, paths: Vec<PathBuf>) {
        let mut images = self.view.attachments.clone();
        for path in paths {
            if images.len() >= MAX_IMAGE_ATTACHMENTS {
                self.note = Some("最多可以附加四张图片".into());
                break;
            }
            match ImageAttachment::from_file(path) {
                Ok(image) => images.push(image),
                Err(error) => {
                    self.note = Some(error.to_string());
                    break;
                }
            }
        }
        match validate_image_attachments(&images) {
            Ok(()) => self.view.attachments = images,
            Err(error) => self.note = Some(error.to_string()),
        }
    }

    fn add_clipboard_image(&mut self, image: Result<ImageAttachment, String>) {
        let result = image.and_then(|image| {
            if self.view.pending() {
                return Err("消息正在发送，请稍后再粘贴图片。".into());
            }
            if self.view.attachments.len() >= MAX_IMAGE_ATTACHMENTS {
                return Err("最多可以附加四张图片".into());
            }
            self.view.attachments.push(image);
            if let Err(error) = validate_image_attachments(&self.view.attachments) {
                self.view.attachments.pop();
                return Err(error.to_string());
            }
            Ok(())
        });
        self.note = result.err();
    }

    fn submit(&mut self, ctx: &egui::Context) {
        if self.view.pending()
            || self.view.stopping
            || self.permission_pending
            || self.run_command_pending
            || self.native_pending()
            || !self.view.has_draft()
        {
            return;
        }
        let target_provider = self.view.target_provider;
        let catalog = self.models.get(&target_provider);
        if self.view.needs_model_reselect.is_some()
            && self.view.selection.model.is_none()
        {
            self.note = Some("请先在模型设置面板中重新选择可用模型。".into());
            return;
        }
        let message_id = uuid::Uuid::new_v4();
        if self.collaborations.disabled_for(
            target_provider,
            self.view.id.as_deref(),
            self.view.run.as_deref(),
        ) {
            self.view.helper_authorization.disable_next_turn = true;
        }
        let authorization = self
            .view
            .helper_authorization
            .request_value(self.view.run.is_some());
        if authorization
            .as_ref()
            .is_some_and(|value| value["enabled"] != false)
        {
            if let Err(error) = self.collaborations.validate(
                &self.view.helper_authorization.authorization,
                target_provider,
            ) {
                self.view.helper_authorization.error = Some(error);
                self.view.helper_authorization.open = true;
                return;
            }
        }
        let options = ModelOptions {
            model: self.view.selected_model(catalog).map(str::to_owned),
            reasoning_effort: self.view.selection.reasoning_effort.clone(),
            fast_mode: self.selected_fast_mode(catalog),
            permission_mode: self
                .view
                .selected_permission(catalog)
                .or_else(|| {
                    if target_provider == Provider::Codex {
                        catalog?.default_permission_mode
                    } else {
                        None
                    }
                })
                .map(str::to_owned),
            approval_policy: None,
            collaboration_mode: (target_provider == Provider::Codex)
                .then_some(self.view.collaboration_mode)
                .flatten(),
        };
        let target_session_id = if target_provider == self.view.provider {
            self.view.id.clone()
        } else {
            self.view
                .session
                .as_ref()
                .and_then(|session| session.bindings.get(&target_provider).cloned())
        };
        // Deserialize the optional wire authorization at the boundary; helper_tools is host-only.
        let request: TurnRequest = match conversation_request(
            serde_json::json!({
                "provider": target_provider,
                "conversation_provider": self.view.id.is_some().then_some(self.view.provider),
                "conversation_session_id": self.view.id,
                "materials_only": false,
                "client_message_id": message_id,
                "session_id": target_session_id,
                "project_id": (target_provider == Provider::Codex).then_some(self.view.project_id.clone()).flatten(),
                "additional_directories": self.view.startup.additional_directories.lines()
                    .map(str::trim).filter(|s| !s.is_empty()).map(PathBuf::from).collect::<Vec<_>>(),
                "context_files": self.view.startup.context_files.lines()
                    .map(str::trim).filter(|s| !s.is_empty()).map(PathBuf::from).collect::<Vec<_>>(),
                "agent": (target_provider != Provider::Codex && !self.view.startup.agent.trim().is_empty())
                    .then(|| self.view.startup.agent.trim()),
                "worktree": (self.view.id.is_none() && target_provider == Provider::Claude
                    && !self.view.startup.worktree.trim().is_empty()).then(|| self.view.startup.worktree.trim()),
                "options": options,
                "cwd": self.view.session.as_ref().map(|session| &session.cwd).unwrap_or(&self.folder),
                "prompt": self.view.draft,
                "images": [],
                "local_files": self.view.local_files,
                "collaboration": authorization,
            }),
            self.view.local_files.clone(),
        ) {
            Ok(request) => request,
            Err(error) => {
                self.note = Some(format!("无法构建会话请求：{error}"));
                return;
            }
        };
        let run = self.view.run.clone();
        self.view.helper_authorization.sent(run.is_some());
        let active_run_provider = self.view.active_run_provider();
        let mode = if run.is_some()
            && target_provider == active_run_provider
            && target_provider.supports_steering()
            && !self.view.editing_withdrawn
        {
            self.send_mode
        } else {
            SendMode::Queue
        };
        let previous_follow_ups = self
            .view
            .snapshot
            .as_ref()
            .filter(|snapshot| run.as_ref() == Some(&snapshot.run.id))
            .into_iter()
            .flat_map(|snapshot| snapshot.follow_ups.iter().map(|entry| entry.id.clone()))
            .collect();
        let images = std::mem::take(&mut self.view.attachments);
        let mut selection_snapshot = self.view.selection.clone();
        if options.fast_mode.is_some() {
            selection_snapshot.model.clone_from(&options.model);
            selection_snapshot.fast_mode = options.fast_mode;
        }
        self.view.outgoing.push(OutgoingMessage {
            id: message_id,
            provider: target_provider,
            options,
            draft: ComposerDraft {
                text: std::mem::take(&mut self.view.draft),
                images: images.clone(),
                local_files: std::mem::take(&mut self.view.local_files),
                startup: self.view.startup.clone(),
                withdrawn: std::mem::take(&mut self.view.editing_withdrawn),
                provider: Some(target_provider),
                selection: Some(selection_snapshot),
            },
            run: run.clone(),
            follow_up: run.is_some(),
            previous_follow_ups,
            follow_up_id: None,
            accepted: false,
            failure: None,
        });
        self.view.submission = Some(message_id);
        self.view.reveal_outgoing = true;
        self.note = None;
        self.background(ctx, move |workspace| {
            Update::Submitted(
                message_id,
                workspace.submit(run.as_deref(), mode, request, images),
            )
        });
    }

    fn retry_outgoing(&mut self, ctx: &egui::Context, message_id: uuid::Uuid) {
        if self.view.pending() || self.view.stopping || self.permission_pending {
            return;
        }
        let Some(index) = self
            .view
            .outgoing
            .iter()
            .position(|message| message.id == message_id)
        else {
            return;
        };
        let run = self.view.run.clone();
        let active_run_provider = self.view.active_run_provider();
        let target_provider = self.view.outgoing[index].provider;
        let options = self.view.outgoing[index].options.clone();
        let draft = self.view.outgoing[index].draft.clone();
        let target_session_id = if target_provider == self.view.provider {
            self.view.id.clone()
        } else {
            self.view
                .session
                .as_ref()
                .and_then(|session| session.bindings.get(&target_provider).cloned())
        };
        let request: TurnRequest = match conversation_request(
            serde_json::json!({
                "provider": target_provider,
                "conversation_provider": self.view.id.is_some().then_some(self.view.provider),
                "conversation_session_id": self.view.id,
                "materials_only": false,
                "client_message_id": message_id,
                "session_id": target_session_id,
                "project_id": (target_provider == Provider::Codex).then_some(self.view.project_id.clone()).flatten(),
                "additional_directories": draft.startup.additional_directories.lines()
                    .map(str::trim).filter(|s| !s.is_empty()).map(PathBuf::from).collect::<Vec<_>>(),
                "context_files": draft.startup.context_files.lines()
                    .map(str::trim).filter(|s| !s.is_empty()).map(PathBuf::from).collect::<Vec<_>>(),
                "agent": (target_provider != Provider::Codex && !draft.startup.agent.trim().is_empty())
                    .then(|| draft.startup.agent.trim()),
                "worktree": (self.view.id.is_none() && target_provider == Provider::Claude
                    && !draft.startup.worktree.trim().is_empty()).then(|| draft.startup.worktree.trim()),
                "options": options,
                "cwd": self.view.session.as_ref().map(|session| &session.cwd).unwrap_or(&self.folder),
                "prompt": draft.text,
                "images": [],
                "local_files": draft.local_files,
                "collaboration": null,
            }),
            draft.local_files.clone(),
        ) {
            Ok(request) => request,
            Err(error) => {
                self.note = Some(format!("无法重试发送：{error}"));
                return;
            }
        };
        let mode = if run.is_some()
            && target_provider == active_run_provider
            && target_provider.supports_steering()
            && !draft.withdrawn
        {
            self.send_mode
        } else {
            SendMode::Queue
        };
        let previous_follow_ups = self
            .view
            .snapshot
            .as_ref()
            .filter(|snapshot| run.as_ref() == Some(&snapshot.run.id))
            .into_iter()
            .flat_map(|snapshot| snapshot.follow_ups.iter().map(|entry| entry.id.clone()))
            .collect();
        let entry = &mut self.view.outgoing[index];
        entry.run = run.clone();
        entry.follow_up = run.is_some();
        entry.previous_follow_ups = previous_follow_ups;
        entry.follow_up_id = None;
        entry.accepted = false;
        entry.failure = None;
        self.view.submission = Some(message_id);
        self.view.reveal_outgoing = true;
        self.note = None;
        let images = draft.images;
        self.background(ctx, move |workspace| {
            Update::Submitted(
                message_id,
                workspace.submit(run.as_deref(), mode, request, images),
            )
        });
    }

    fn run_command(&mut self, ctx: &egui::Context, id: String, command: RunCommand) {
        if self.run_command_pending {
            return;
        }
        if matches!(command, RunCommand::Stop) {
            self.view.stopping = true;
        }
        if self.remote.is_some() {
            self.run_command_pending = true;
            self.reset_snapshot_poll();
            self.background(ctx, move |workspace| {
                let result = workspace.run_command(&id, &command);
                Update::RunCommand(id, command, result)
            });
        } else {
            let result = self.workspace().run_command(&id, &command);
            self.finish_run_command(ctx, &id, command, result);
        }
    }

    fn finish_run_command(
        &mut self,
        ctx: &egui::Context,
        id: &str,
        command: RunCommand,
        result: Result<Option<ComposerDraft>, String>,
    ) {
        self.run_command_pending = false;
        let same_run =
            self.view.run.as_deref() == Some(id) || self.view.last_finished.as_deref() == Some(id);
        if !same_run {
            return;
        }
        self.last_snapshot = Instant::now() - Duration::from_secs(1);
        match result {
            Ok(draft) => {
                if matches!(
                    command,
                    RunCommand::Approve { .. } | RunCommand::ApproveOption { .. }
                ) {
                    self.last_runs = Instant::now() - Duration::from_secs(2);
                }
                if let Some(draft) = draft {
                    if let RunCommand::Withdraw(message_id) = &command {
                        self.view
                            .outgoing
                            .retain(|message| message.follow_up_id.as_ref() != Some(message_id));
                        if let Some(snapshot) = &mut self.view.snapshot {
                            snapshot.follow_ups.retain(|entry| entry.id != *message_id);
                        }
                    }
                    self.view.show_draft(draft);
                    if let Some(editor) = self.composer_focus {
                        ctx.memory_mut(|memory| memory.request_focus(editor));
                    }
                }
                if let Some(snapshot) = &mut self.view.snapshot {
                    match command {
                        RunCommand::Approve { approval_id, .. }
                        | RunCommand::ApproveOption { approval_id, .. }
                            if snapshot
                                .approval
                                .as_ref()
                                .is_some_and(|request| request.id == approval_id) =>
                        {
                            snapshot.approval = None;
                        }
                        RunCommand::Answer { question_id, .. }
                            if snapshot
                                .question
                                .as_ref()
                                .is_some_and(|request| request.id == question_id) =>
                        {
                            self.view.question_form = None;
                            snapshot.question = None;
                        }
                        _ => {}
                    }
                }
            }
            Err(problem) => match command {
                RunCommand::Stop => {
                    self.view.stopping = false;
                    self.note = Some(problem);
                }
                RunCommand::Answer { question_id, .. } => {
                    if let Some(form) = &mut self.view.question_form
                        && form.id == question_id
                    {
                        form.error = Some(problem);
                    }
                }
                _ => self.note = Some(problem),
            },
        }
    }

    fn native_pending(&self) -> bool {
        self.view.id.as_ref().is_some_and(|id| {
            self.action_pending
                .contains_key(&(self.view.provider, id.clone()))
        })
    }

    fn open_action(&mut self, body: ActionBody) {
        let Some(session) = self.view.session.clone() else {
            return;
        };
        self.action_serial += 1;
        self.action_dialog = Some(ActionDialog {
            id: self.action_serial,
            epoch: self.epoch,
            session,
            body,
            pending: false,
            error: None,
            status: None,
        });
    }

    fn request_native_action(&mut self, ctx: &egui::Context, action: engine::SessionAction) {
        if self.view.busy() || self.native_pending() {
            return;
        }
        let Some(dialog) = &mut self.action_dialog else {
            return;
        };
        if dialog.pending || dialog.epoch != self.epoch {
            return;
        }
        self.action_serial += 1;
        let request = NativeRequest {
            serial: self.action_serial,
            dialog: dialog.id,
            epoch: dialog.epoch,
            session: dialog.session.clone(),
            action,
        };
        dialog.pending = true;
        dialog.error = None;
        dialog.status = None;
        self.action_pending.insert(
            (request.session.provider, request.session.id.clone()),
            request.serial,
        );
        self.background(ctx, move |service| {
            let result = service.session_action(&request.session, &request.action);
            Update::NativeAction(request, result)
        });
    }

    fn finish_native_action(
        &mut self,
        ctx: &egui::Context,
        request: NativeRequest,
        result: Result<serde_json::Value, String>,
    ) {
        use engine::SessionAction as A;
        let key = (request.session.provider, request.session.id.clone());
        if self.action_pending.get(&key) != Some(&request.serial) {
            return;
        }
        self.action_pending.remove(&key);
        let current = request.is_current(&self.view, self.epoch);
        let visible = current
            && self
                .action_dialog
                .as_ref()
                .is_some_and(|dialog| dialog.id == request.dialog && dialog.epoch == request.epoch);
        let mutation = matches!(
            request.action,
            A::Rename { .. }
                | A::Fork
                | A::Archive
                | A::Unarchive
                | A::GoalSet { .. }
                | A::GoalClear
                | A::CheckpointRewind { .. }
        );
        if mutation && result.is_ok() {
            self.refresh_inventory(ctx, true);
        }
        if let Ok(value) = &result {
            match &request.action {
                A::Rename { name } => {
                    if let Some(Ok(inventory)) = self.inventories.get_mut(&request.session.provider)
                        && let Some(session) = inventory
                            .sessions
                            .iter_mut()
                            .find(|row| row.id == request.session.id)
                    {
                        session.title = name.clone();
                    }
                    if current {
                        self.view.title = Some(name.clone());
                        if let Some(session) = &mut self.view.session {
                            session.title = name.clone();
                        }
                    }
                }
                A::Fork if current => {
                    if let Some(id) = value["session_id"].as_str() {
                        let mut session = request.session.clone();
                        session.id = id.into();
                        session.title =
                            format!("{} ({})", session.title, self.language.text("创建分支"));
                        self.action_dialog = None;
                        self.open(ctx, session);
                        self.restore_composer_focus = true;
                        return;
                    }
                }
                A::Archive if current => {
                    self.action_dialog = None;
                    self.new_view(ctx, None, None);
                    self.restore_composer_focus = true;
                    return;
                }
                A::CheckpointRewind { .. } if current => self.read_history(ctx, true),
                _ => {}
            }
        }
        if !visible {
            return;
        }
        let dialog = self.action_dialog.as_mut().unwrap();
        dialog.pending = false;
        match result {
            Err(error) => dialog.error = Some(error),
            Ok(value) => {
                dialog.status = Some("操作完成");
                match (&mut dialog.body, request.action) {
                    (
                        ActionBody::Goal {
                            objective,
                            budget,
                            loaded,
                        },
                        A::GoalGet,
                    ) => {
                        *objective = value["goal"]["objective"]
                            .as_str()
                            .unwrap_or_default()
                            .into();
                        *budget = value["goal"]["tokenBudget"]
                            .as_u64()
                            .map(|n| n.to_string())
                            .unwrap_or_default();
                        *loaded = true;
                        dialog.status = None;
                    }
                    (
                        ActionBody::Goal {
                            objective, budget, ..
                        },
                        A::GoalClear,
                    ) => {
                        objective.clear();
                        budget.clear();
                    }
                    (ActionBody::Context, A::Context) => {
                        self.view.context_report = Some(engine::work::ContextUsage::new(
                            value["totalTokens"].as_u64(),
                            value["maxTokens"].as_u64(),
                        ));
                        dialog.status = None;
                    }
                    (
                        ActionBody::Rewind { selected, preview },
                        A::CheckpointPreview { message_id },
                    ) if selected.as_deref() == Some(&message_id) => {
                        *preview = (value["canRewind"] == true).then_some((message_id, value));
                        dialog.status = preview
                            .is_none()
                            .then_some("引擎未确认可回退，未执行文件更改。");
                    }
                    (ActionBody::Rewind { preview, .. }, A::CheckpointRewind { .. }) => {
                        *preview = None
                    }
                    (ActionBody::Extensions { result, .. }, A::Extensions | A::McpStatus) => {
                        *result = Some(value);
                        dialog.status = None;
                    }
                    (ActionBody::Rename { .. }, A::Rename { .. }) => {
                        self.action_dialog = None;
                        self.restore_composer_focus = true;
                    }
                    (ActionBody::Confirm { .. }, A::Fork) => {
                        dialog.error = Some("引擎未返回新会话，未切换页面。".into());
                    }
                    _ => {}
                }
            }
        }
    }

    fn finish_submission(
        &mut self,
        message_id: uuid::Uuid,
        result: Result<Option<RunSummary>, SendFailure>,
    ) {
        if self.view.submission != Some(message_id) {
            if let Some((key, parked)) = self
                .parked_outgoing
                .iter_mut()
                .find(|(_, parked)| parked.submission == Some(message_id))
            {
                parked.submission = None;
                OutgoingMessage::record_result(&mut parked.messages, message_id, &result);
                if matches!(key.target, OutgoingTarget::New(..))
                    && let Ok(Some(run)) = &result
                    && let Some(index) = parked
                        .messages
                        .iter()
                        .position(|item| item.id == message_id)
                {
                    let destination = OutgoingConversation::for_run(key.scope.clone(), run);
                    let item = parked.messages.remove(index);
                    self.conversation_speeds
                        .remember_submission(&destination, &item);
                    self.parked_outgoing
                        .entry(destination)
                        .or_default()
                        .messages
                        .push(item);
                }
            }
            return;
        }
        self.view.submission = None;
        OutgoingMessage::record_result(&mut self.view.outgoing, message_id, &result);
        if let Ok(run) = result {
            if let Some(run) = run {
                if self.view.is_new()
                    && let Some(message) =
                        self.view.outgoing.iter().find(|item| item.id == message_id)
                {
                    let key = OutgoingConversation::for_run(self.model_catalog_scope(), &run);
                    self.conversation_speeds.remember_submission(&key, message);
                }
                self.view.track_run(&run);
                self.view.title = Some(run.title);
            } else {
                self.view.reconcile_outgoing();
            }
            if !self.view.has_draft()
                && let Some(draft) = self.view.other_drafts.pop_front()
            {
                self.view.show_draft(draft);
            }
        } else {
            self.last_runs = Instant::now() - Duration::from_secs(2);
        }
        self.reset_snapshot_poll();
    }

    fn poll(&mut self, ctx: &egui::Context) {
        while let Ok((workspace, event)) = self.inbox.try_recv() {
            match event {
                Update::Submitted(message_id, result) => self.finish_submission(message_id, result),
                // Catalog warmup belongs to its authenticated scope, not the panel that
                // started it. It may finish while another device is displayed.
                Update::Models(scope, provider, id, result) => {
                    self.finish_models(scope, provider, id, result);
                }
                Update::PairingPolled(request_id, result) => {
                    self.pairing_poll_in_flight = false;
                    let Some(pending) = self
                        .pending_remote_pairing
                        .as_mut()
                        .filter(|pending| pending.request_id == request_id)
                    else {
                        continue;
                    };
                    match result {
                        Ok(remote::PairingPollResult::Pending(code)) => {
                            pending.verification_code = code;
                        }
                        Ok(remote::PairingPollResult::Approved(remote)) => {
                            self.pending_remote_pairing = None;
                            self.finish_device_connection(ctx, remote);
                        }
                        Err(error) => {
                            self.pending_remote_pairing = None;
                            self.target_device_error = Some(error);
                        }
                    }
                }
                _ if workspace != self.workspace_epoch => {}
                Update::Connected(result) => {
                    self.target_device_pending = false;
                    self.pending_remote_pairing = None;
                    match result {
                        Ok(remote) => self.finish_device_connection(ctx, remote),
                        Err(error) => self.target_device_error = Some(error),
                    }
                }
                Update::PairingStarted(result) => {
                    self.target_device_pending = false;
                    match result {
                        Ok(pending) => {
                            self.pending_remote_pairing = Some(pending);
                            self.last_pairing_poll = Instant::now();
                            self.target_device_error = None;
                        }
                        Err(error) => self.target_device_error = Some(error),
                    }
                }
                Update::LoginStarted(result) => match result {
                    Ok(pending) => {
                        ctx.open_url(egui::OpenUrl::new_tab(pending.auth_url.clone()));
                        self.login_pending = Some(pending);
                        self.last_login_poll = Instant::now();
                        self.relay_note =
                            Some("已在系统浏览器打开第三方登录页，完成授权后将自动返回…".into());
                    }
                    Err(error) => self.relay_note = Some(error),
                },
                Update::LoginPolled(poll) => {
                    self.login_poll_in_flight = false;
                    match poll {
                        account::NativeLoginPoll::Pending => {}
                        account::NativeLoginPoll::Failed(err) => {
                            self.login_pending = None;
                            self.relay_note = Some(err);
                        }
                        account::NativeLoginPoll::Completed {
                            session_token,
                            user_id,
                            provider,
                        } => {
                            let relay_url = self
                                .login_pending
                                .take()
                                .map(|p| p.relay_url)
                                .unwrap_or_else(|| self.relay_url.clone());
                            let device_id = self.gateway.device_id();
                            let device_name = self.gateway.device_name().to_owned();
                            let ack = self.relay_acknowledged_url.clone();
                            // Save temporary account with session_token, then register this computer
                            let partial = crate::web::RemoteAccount {
                                relay_url: relay_url.clone(),
                                user_id,
                                provider,
                                session_token: session_token.clone(),
                                device_id: device_id.clone(),
                                device_url: format!("{relay_url}/devices/{device_id}/"),
                                relay_token: String::new(),
                                acknowledged_relay_url: ack,
                            };
                            let _ = self.gateway.bind_remote_account(partial);
                            self.relay_note = Some("登录成功，正在绑定本机到中继服务器…".into());
                            self.background(ctx, move |_| {
                                Update::DeviceRegistered(account::register_this_computer(
                                    &relay_url,
                                    &session_token,
                                    &device_id,
                                    &device_name,
                                ))
                            });
                        }
                    }
                }
                Update::DeviceRegistered(result) => match result {
                    Ok(reg) => {
                        if let Some(mut acct) = self.gateway.remote_account() {
                            acct.device_id = reg.device_id;
                            acct.device_url = reg.device_url;
                            acct.relay_token = reg.relay_token;
                            acct.user_id = reg.user_id;
                            acct.acknowledged_relay_url = Some(acct.relay_url.clone());
                            self.relay_acknowledged_url = acct.acknowledged_relay_url.clone();
                            self.relay_note = self.gateway.bind_remote_account(acct).err();
                        }
                        self.refresh_account_info(ctx);
                    }
                    Err(err) => self.relay_note = Some(err),
                },
                Update::AccountLoaded(result) => {
                    self.account_loading = false;
                    match result {
                        Ok(info) => {
                            self.account_info = Some(info);
                            self.account_error = None;
                        }
                        Err(err) => self.account_error = Some(err),
                    }
                }
                Update::ProvidersLoaded(url, result) => {
                    if self.providers_relay_url.as_deref() != Some(url.as_str()) {
                        continue;
                    }
                    self.providers_loading = false;
                    match result {
                        Ok(list) => {
                            self.configured_providers = Some(
                                list.into_iter()
                                    .filter(|p| p.configured)
                                    .map(|p| p.id)
                                    .collect(),
                            );
                            self.providers_error = None;
                        }
                        Err(err) => {
                            self.configured_providers = None;
                            self.providers_error = Some(err);
                        }
                    }
                }
                Update::PrivacyLoaded(result) => match result {
                    Ok(info) => {
                        self.privacy_info = Some(info);
                        self.privacy_error = None;
                    }
                    Err(err) => self.privacy_error = Some(err),
                },
                Update::AccountDeleted(result) => {
                    self.delete_account_pending = false;
                    match result {
                        Ok(()) => {
                            self.delete_account_confirm = false;
                            self.delete_account_error = None;
                            self.gateway.unbind_remote_account();
                            self.account_info = None;
                            self.pairing_qr = None;
                            if self.remote.is_some() {
                                self.return_to_local(ctx);
                            }
                            self.note = Some("已删除 Naro 账号及云端数据，并切断远程接入。本机项目与 CLI 历史保持不变。".into());
                        }
                        Err(err) => self.delete_account_error = Some(err),
                    }
                }
                Update::Activity(snapshot_serial, result) => {
                    self.activity_pending = false;
                    if snapshot_serial != self.snapshot_serial {
                        self.last_runs = Instant::now() - Duration::from_secs(2);
                        continue;
                    }
                    match result {
                        Ok(activity) => {
                            if activity.remote_file_access == Some(false)
                                && !self.collaborations.access_revoked
                            {
                                self.collaborations
                                    .revoke(remote::REMOTE_FILE_ACCESS_DENIED.into());
                                self.view.helper_authorization = collaboration::Draft::default();
                                self.view.helper_forms = ui::HelperForms::default();
                                self.files = files::FileViewer::default();
                                self.markdown = egui_commonmark::CommonMarkCache::default();
                            }
                            self.thumbnails
                                .set_remote_file_access(activity.remote_file_access);
                            if self.remote_error.take().is_some() {
                                self.refresh_inventory(ctx, false);
                                self.load_models(ctx, self.view.provider, false);
                                self.refresh_outgoing_snapshots(ctx);
                                if self.view.run.is_none() {
                                    self.read_history(ctx, false);
                                }
                            }
                            self.apply_activity(ctx, activity.activity);
                        }
                        Err(error) => {
                            if collaboration::is_access_denied(&error)
                                && !self.collaborations.access_revoked
                            {
                                self.collaborations.revoke(error.clone());
                                self.view.helper_authorization = collaboration::Draft::default();
                                self.view.helper_forms = ui::HelperForms::default();
                                self.files = files::FileViewer::default();
                                self.markdown = egui_commonmark::CommonMarkCache::default();
                            }
                            self.remote_error = Some(error);
                        }
                    }
                }
                Update::AttentionRead(target, read, succeeded) => {
                    self.attention_read_pending = false;
                    if succeeded {
                        if let Some(entry) = self.attention.iter_mut().find(|entry| {
                            entry.provider == target.provider
                                && entry.session_id == target.session_id
                                && (entry.session_id.is_some() || entry.run_id == target.run_id)
                        }) {
                            if entry.unread_reply == read.unread_reply {
                                entry.unread_reply = None;
                            }
                            if entry.unread_error.as_ref().map(|error| &error.run_id)
                                == read.unread_error.as_ref()
                            {
                                entry.unread_error = None;
                            }
                        }
                        self.attention.retain(|entry| {
                            entry.unread_reply.is_some()
                                || entry.unread_error.is_some()
                                || entry.pending_approval.is_some()
                        });
                    } else {
                        self.attention_read_retry = Instant::now() + Duration::from_millis(1500);
                    }
                }
                Update::Snapshot(serial, id, result) if serial == self.snapshot_serial => {
                    self.snapshot_pending = false;
                    if self.view.run.as_deref() == Some(&id) {
                        match result {
                            Ok(Some(snapshot)) => {
                                self.snapshot_error = None;
                                self.apply_snapshot(ctx, &id, snapshot);
                            }
                            Ok(None) => {
                                self.snapshot_error = None;
                                self.view.mark_missing_run(&id, "");
                                self.view.last_finished = Some(id);
                                self.view.run = None;
                                self.view.run_model = None;
                                self.view.snapshot = None;
                                self.view.stopping = false;
                                self.read_history(ctx, true);
                            }
                            Err(error) => self.snapshot_error = Some(error),
                        }
                    }
                }
                Update::OutgoingSnapshot(epoch, id, result) if epoch == self.epoch => {
                    match result {
                        Ok(Some(snapshot))
                            if snapshot.status == Status::Running
                                && snapshot.run.id == id
                                && self.view.last_finished.as_ref() != Some(&id)
                                && !self.view.busy() =>
                        {
                            self.view.track_run(&snapshot.run);
                            self.apply_snapshot(ctx, &id, snapshot);
                            self.reset_snapshot_poll();
                        }
                        Ok(Some(snapshot)) => {
                            View::reconcile_messages(&mut self.view.outgoing, &snapshot);
                        }
                        Ok(None) => self.view.mark_missing_run(&id, ""),
                        Err(detail) => self.view.mark_missing_run(&id, &detail),
                    }
                }
                Update::Permission(serial, result) if serial == self.permission_serial => {
                    self.finish_permission(result);
                }
                Update::RunCommand(id, command, result) => {
                    self.finish_run_command(ctx, &id, command, result);
                }
                Update::GitStatus(serial, result) => {
                    self.git.apply_status(serial, result);
                }
                Update::GitDiff(serial, result) => {
                    self.git.apply_diff(serial, result);
                }
                Update::GitAction(serial, action, result) => {
                    if let Some(request) = self.git.apply_action(serial, &action, result) {
                        self.load_git_diff(ctx, request);
                    }
                }
                Update::GitCommitMessage(serial, result) => {
                    self.git.apply_generated_message(serial, result);
                }
                Update::Inventory(epoch, provider, result) if epoch == self.catalog_epoch => {
                    self.inventory_pending.remove(&provider);
                    if self.view.provider == provider
                        && !self.view.busy()
                        && let (Some(id), Ok(inventory)) = (&self.view.id, &result)
                        && let Some(session) = inventory.sessions.iter().find(|row| &row.id == id)
                    {
                        self.view.title = Some(session.title.clone());
                    }
                    self.inventories.insert(provider, result);
                }
                Update::Quota(provider, result) => {
                    self.quotas.entry(provider).or_default().finish(result);
                }
                Update::NativeSearch(serial, result) if serial == self.native_search.serial => {
                    self.native_search.pending = false;
                    match result {
                        Ok(value) => {
                            self.native_search.hits =
                                value["data"].as_array().cloned().unwrap_or_default()
                        }
                        Err(error) => self.native_search.error = Some(error),
                    }
                }
                Update::NativeAction(request, result) => {
                    self.finish_native_action(ctx, request, result)
                }
                Update::TokenUsage(report) => {
                    self.token_usage.finish(report);
                }
                Update::CodexQuotaReset(result) => {
                    let reset = &mut self.codex_quota_reset;
                    reset.pending = false;
                    match result {
                        Ok(outcome) => {
                            reset.request = None;
                            reset.message = Some(outcome.message());
                            if let Some(quota) = self
                                .quotas
                                .get_mut(&Provider::Codex)
                                .and_then(|entry| entry.value.as_mut())
                            {
                                quota.reset_credits = None;
                            }
                            self.load_quota(ctx, Provider::Codex, true);
                        }
                        Err(error) => reset.error = Some(error),
                    }
                }
                Update::Transcript(serial, result, refresh, unread_reply)
                    if serial == self.history_serial =>
                {
                    let reply_arrived_while_loading = self
                        .active_attention()
                        .and_then(|entry| entry.unread_reply.as_ref())
                        .is_some_and(|current| Some(current) != unread_reply.as_ref());
                    self.view.history_loading = false;
                    match result {
                        Ok(HistoryRead {
                            session,
                            transcript,
                            active,
                            snapshot_serial,
                            first_message,
                        }) => {
                            self.view.history_request_warning = None;
                            if snapshot_serial == self.snapshot_serial
                                && !self.view.pending()
                                && let Some(run) = active
                                && run.provider == session.provider
                                && run.session_id.as_ref() == Some(&session.id)
                                && self.view.last_finished.as_ref() != Some(&run.id)
                                && self.view.track_run(&run)
                            {
                                self.reset_snapshot_poll();
                            }
                            if !self.view.busy() && (session.named || self.view.title.is_none()) {
                                self.view.title = Some(session.title.clone());
                            }
                            if let Some(mut history) = transcript {
                                if history.messages.is_empty()
                                    && history.warning.as_deref() == Some(CLAUDE_HISTORY_MISSING)
                                {
                                    self.discard_cached_history(CLAUDE_HISTORY_MISSING.into());
                                } else if history.messages.is_empty()
                                    && history.revision.is_none()
                                    && (history.warning.is_some() || self.view.busy())
                                {
                                    self.view.history_request_warning = history.warning;
                                } else {
                                    if let Some(remote) = &self.remote {
                                        remote.remember_history(
                                            session.provider,
                                            &session.id,
                                            &history,
                                        );
                                    }
                                    history.messages.drain(..first_message);
                                    self.apply_history(history, refresh, unread_reply);
                                }
                            }
                            self.view.session = Some(session);
                        }
                        Err(problem) => {
                            if problem.discard_cached {
                                self.discard_cached_history(problem.message);
                            } else {
                                self.view.history_request_warning = Some(problem.message);
                            }
                        }
                    }
                    if reply_arrived_while_loading && !self.view.busy() {
                        self.read_history(ctx, true);
                    }
                }
                Update::AgentDetail(request, result) => {
                    if let Some(inspection) = &mut self.view.agent_inspection {
                        inspection.receive(request, result);
                    }
                }
                _ => {}
            }
        }
        let remote = self.remote.is_some();
        let activity_interval = if remote { 1_500 } else { 400 };
        if !self.activity_pending
            && !self.attention_read_pending
            && self.last_runs.elapsed() >= Duration::from_millis(activity_interval)
        {
            self.last_runs = Instant::now();
            if let Some(remote) = self.remote.clone() {
                self.activity_pending = true;
                let snapshot_serial = self.snapshot_serial;
                self.background(ctx, move |_| {
                    Update::Activity(snapshot_serial, remote.activity())
                });
            } else {
                self.apply_activity(ctx, self.service.activity());
            }
        }
        if let Some(id) = self.view.run.clone() {
            if let Some(remote) = self.remote.clone() {
                if !self.snapshot_pending
                    && !self.run_command_pending
                    && self.last_snapshot.elapsed() >= Duration::from_millis(600)
                {
                    self.last_snapshot = Instant::now();
                    self.snapshot_pending = true;
                    let serial = self.snapshot_serial;
                    self.background(ctx, move |_| {
                        let result = remote.snapshot(&id);
                        Update::Snapshot(serial, id, result)
                    });
                }
            } else {
                match self.service.run(&id) {
                    Ok(run) => {
                        self.apply_snapshot(ctx, &id, run.snapshot());
                    }
                    Err(problem) => {
                        self.view.mark_missing_run(&id, &problem);
                        self.view.last_finished = Some(id);
                        self.view.run = None;
                        self.view.run_model = None;
                        self.view.snapshot = None;
                        self.view.stopping = false;
                        self.note = Some(problem);
                        self.read_history(ctx, true);
                    }
                }
            }
        }
        if let Some(pending) = self.login_pending.clone()
            && !self.login_poll_in_flight
            && self.last_login_poll.elapsed() >= Duration::from_millis(1200)
        {
            self.login_poll_in_flight = true;
            self.last_login_poll = Instant::now();
            self.background(ctx, move |_| {
                Update::LoginPolled(account::poll_native_login(&pending))
            });
        }
        if let Some(pending) = self.pending_remote_pairing.clone()
            && !self.pairing_poll_in_flight
            && self.last_pairing_poll.elapsed() >= Duration::from_millis(1200)
        {
            self.pairing_poll_in_flight = true;
            self.last_pairing_poll = Instant::now();
            self.background(ctx, move |_| {
                let result = RemoteClient::poll_pairing(&pending);
                Update::PairingPolled(pending.request_id, result)
            });
        }
        let interval = if self.view.busy()
            || self.pair_dialog
            || self.login_pending.is_some()
            || self.pending_remote_pairing.is_some()
        {
            120
        } else {
            400
        };
        ctx.request_repaint_after(Duration::from_millis(interval));
    }

    fn apply_activity(&mut self, ctx: &egui::Context, activity: Activity) {
        let scope = self.model_catalog_scope();
        for run in activity.running.iter().chain(&activity.finished) {
            self.conversation_speeds.associate_session(&scope, run);
        }
        let previous_reply = self
            .active_attention()
            .and_then(|entry| entry.unread_reply.clone());
        self.attention = activity.attention;
        let new_reply = self
            .active_attention()
            .and_then(|entry| entry.unread_reply.as_ref());
        let refresh_reply = new_reply.is_some()
            && new_reply != previous_reply.as_ref()
            && new_reply != self.view.history_attention_reply.as_ref()
            && self
                .view
                .snapshot
                .as_ref()
                .is_none_or(|snapshot| Some(&snapshot.run.id) != new_reply);
        let active = self
            .view
            .activity_run(&activity.running, &activity.finished)
            .cloned();
        let recovered = (!self.view.busy() && active.is_none())
            .then(|| {
                activity
                    .running
                    .iter()
                    .chain(&activity.finished)
                    .find(|run| {
                        run.client_message_id.is_some_and(|id| {
                            self.view.outgoing.iter().any(|message| {
                                message.id == id
                                    && !message.follow_up
                                    && !message.accepted
                                    && message
                                        .failure
                                        .as_ref()
                                        .is_some_and(|failure| failure.unconfirmed)
                            })
                        })
                    })
            })
            .flatten()
            .cloned();
        self.running = activity.running;
        let latest = activity.finished.first().map(|run| run.id.clone());
        if self.inventory_pending.is_empty()
            && ((latest.is_some() && self.recent_run != latest)
                || self.title_revision != activity.title_revision)
        {
            self.recent_run = latest;
            self.title_revision = activity.title_revision;
            self.refresh_inventory(ctx, false);
        }
        if let Some(run) = active.or(recovered) {
            let previous_snapshot = self.view.snapshot.is_some();
            if self.view.track_run(&run) {
                self.reset_snapshot_poll();
                if previous_snapshot {
                    self.read_history(ctx, true);
                }
            }
        } else if !self.view.busy() && self.view.id.is_some() {
            if let Some(run) = activity
                .finished
                .iter()
                .find(|run| self.view.matches_run(run))
                && self.view.last_finished.as_ref() != Some(&run.id)
            {
                self.view.last_finished = Some(run.id.clone());
                self.read_history(ctx, true);
            } else if refresh_reply && !self.view.history_loading {
                self.read_history(ctx, true);
            }
        }
    }

    fn apply_snapshot(&mut self, ctx: &egui::Context, id: &str, snapshot: Snapshot) {
        if self.view.run.as_deref() != Some(id) || snapshot.run.id != id {
            return;
        }
        let scope = self.model_catalog_scope();
        self.conversation_speeds
            .associate_session(&scope, &snapshot.run);
        self.view.context_report = None;
        if self.view.id.is_none() {
            self.view.id.clone_from(&snapshot.run.session_id);
        }
        if snapshot.run.model.is_some() {
            self.view.run_model.clone_from(&snapshot.run.model);
        }
        self.view.title = Some(snapshot.run.title.clone());
        let finished = snapshot.status != Status::Running;
        self.view.finished_turn_elapsed_ms = None;
        self.view.snapshot = Some(snapshot);
        self.view.reconcile_outgoing();
        if finished {
            self.view.last_finished = Some(id.to_owned());
            self.view.run = None;
            self.view.stopping = false;
            if self.remote.is_some() {
                self.running.retain(|run| run.id != id);
                self.last_runs = Instant::now() - Duration::from_secs(2);
            } else {
                self.running = self.service.running();
            }
            if let Some(run) = self.running.iter().find(|run| self.view.matches_run(run))
                && self.view.track_run(run)
            {
                self.reset_snapshot_poll();
            }
            self.read_history(ctx, true);
            self.refresh_inventory(ctx, false);
            if self.git.is_open() || self.tree.is_open() {
                self.refresh_git(ctx);
                self.tree.refresh();
            }
        }
    }
}

impl eframe::App for Desktop {
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        visuals.panel_fill.to_normalized_gamma_f32()
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if self.remote.is_none() {
            self.collaborations.connect_local(
                ctx,
                self.gateway.local_url(),
                &self.gateway.pairing_code(),
            );
        }
        let api = self
            .remote
            .as_ref()
            .map(|api| collaboration::Api::Remote(api.clone()));
        let privacy_generation = self.collaborations.privacy_generation;
        self.collaborations.poll(ctx, api);
        if self.collaborations.privacy_generation != privacy_generation {
            self.view.helper_authorization = collaboration::Draft::default();
            self.view.helper_forms = ui::HelperForms::default();
            self.files = files::FileViewer::default();
            self.markdown = egui_commonmark::CommonMarkCache::default();
        }
        self.poll(ctx);
        self.updates.poll(ctx);
        if ctx.input(|input| input.events.contains(&egui::Event::WindowFocused(true))) {
            self.load_models(ctx, self.view.provider, false);
        }
        self.clipboard.editor.set(None);
        self.language.apply(ctx);
        self.paint(ctx);
        if self.model_catalogs.dirty
            && let Some(storage) = frame.storage_mut()
        {
            // Save at completion/invalidation, not only at eframe's periodic autosave.
            self.model_catalogs.persist(storage);
            storage.flush();
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.model_catalogs.persist(storage);
        storage.set_string("relay_url", self.relay_url.clone());
        storage.set_string("language", self.language.code().to_owned());
        storage.set_string("appearance", self.appearance.code().to_owned());
        eframe::set_value(storage, "send_mode", &self.send_mode);
        let (preferences, folder) = match &self.local_view {
            Some(local) => (&local.model_preferences, &local.folder),
            None => (&self.model_preferences, &self.folder),
        };
        eframe::set_value(storage, "model_preferences", preferences);
        eframe::set_value(
            storage,
            CONVERSATION_SPEEDS_STORAGE_KEY,
            &self.conversation_speeds,
        );
        if let Some(path) = folder.to_str() {
            storage.set_string("folder", path.to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembered_usage_skips_fresh_reopens_and_survives_a_failed_refresh() {
        let mut usage = UsageData::default();
        assert!(usage.start(false));
        assert!(!usage.start(false));
        usage.finish(Ok(42));
        assert!(!usage.start(false));
        assert!(usage.start(true));
        assert_eq!(usage.value, Some(42));
        assert!(!usage.start(true));
        usage.finish(Err("Connection interrupted".into()));
        assert_eq!(usage.value, Some(42));
        assert_eq!(usage.error.as_deref(), Some("Connection interrupted"));
        usage.updated = Some(Instant::now() - Duration::from_secs(31));
        assert!(usage.start(false));
        usage.finish(Ok(43));
        assert_eq!(usage.value, Some(43));
        assert!(usage.error.is_none());
    }

    #[test]
    fn visible_attention_read_only_acknowledges_the_displayed_outcome() {
        let mut view = View::new(Provider::Codex);
        view.history_attention_reply = Some("previous-reply".into());
        view.attention_error = Some(AttentionError {
            run_id: "previous-error".into(),
            message: "Previous error".into(),
        });
        let entry = serde_json::from_value::<SessionAttention>(serde_json::json!({
            "provider": "codex",
            "session_id": "session",
            "run_id": "current-reply",
            "title": "Conversation",
            "unread_reply": "current-reply",
            "unread_error": {"run_id": "current-error", "message": "Current error"},
            "pending_approval": {"run_id": "approval-run", "approval_id": "approval"}
        }))
        .unwrap();

        let read = view.visible_attention_read(&entry);
        assert!(read.unread_reply.is_none());
        assert!(read.unread_error.is_none());

        view.attention_error = entry.unread_error.clone();
        let read = view.visible_attention_read(&entry);
        assert!(read.unread_reply.is_none());
        assert_eq!(read.unread_error.as_deref(), Some("current-error"));

        view.unavailable_attention_reply = entry.unread_reply.clone();
        let read = view.visible_attention_read(&entry);
        assert_eq!(read.unread_reply.as_deref(), Some("current-reply"));
        assert_eq!(read.unread_error.as_deref(), Some("current-error"));
    }

    #[derive(Default)]
    struct CatalogStorage(HashMap<String, String>);

    impl eframe::Storage for CatalogStorage {
        fn get_string(&self, key: &str) -> Option<String> {
            self.0.get(key).cloned()
        }

        fn set_string(&mut self, key: &str, value: String) {
            self.0.insert(key.to_owned(), value);
        }

        fn flush(&mut self) {}
    }

    fn test_catalog(label: &str) -> ModelCatalog {
        ModelCatalog {
            models: vec![engine::Model {
                id: "chosen".into(),
                label: label.into(),
                reasoning_efforts: vec!["high".into()],
                default_reasoning_effort: Some("high".into()),
                fast_mode: true,
                default_fast_mode: Some(false),
            }],
            default_model: Some("chosen".into()),
            permission_modes: vec![engine::PermissionChoice {
                id: "manual".into(),
                label: "Manual".into(),
                description: "Ask first".into(),
            }],
            default_permission_mode: Some("manual"),
            collaboration_modes: vec![CollaborationMode::Default, CollaborationMode::Plan],
        }
    }

    #[test]
    fn model_catalog_cache_restores_immediately_and_validates_all_providers_once_per_launch() {
        let scope = ModelCatalogScope::Local;
        let mut cache = ModelCatalogCache::default();
        for provider in Provider::ALL {
            let id = cache.start(&scope, provider, false).unwrap();
            assert!(cache.start(&scope, provider, false).is_none());
            assert_eq!(
                cache.complete(&scope, provider, id, Ok(test_catalog(provider.label()))),
                Some(true)
            );
            assert!(
                cache.start(&scope, provider, false).is_none(),
                "navigation must not re-read"
            );
        }
        let mut storage = CatalogStorage::default();
        cache.persist(&mut storage);
        assert!(!cache.dirty);
        let mut restored = ModelCatalogCache::restore(Some(&storage));
        assert_eq!(restored.catalogs(&scope).len(), Provider::ALL.len());
        for provider in Provider::ALL {
            let catalog = restored
                .entry(&scope, provider)
                .unwrap()
                .catalog
                .as_ref()
                .unwrap();
            assert_eq!(
                serde_json::to_value(catalog).unwrap(),
                serde_json::to_value(test_catalog(provider.label())).unwrap()
            );
            let id = restored.start(&scope, provider, false).unwrap();
            let models = restored
                .entry(&scope, provider)
                .unwrap()
                .catalog
                .as_ref()
                .unwrap()
                .models
                .as_ptr();
            assert_eq!(
                restored.complete(&scope, provider, id, Ok(test_catalog(provider.label()))),
                Some(false)
            );
            assert_eq!(
                restored
                    .entry(&scope, provider)
                    .unwrap()
                    .catalog
                    .as_ref()
                    .unwrap()
                    .models
                    .as_ptr(),
                models,
                "identical refresh must not replace the list"
            );
            assert!(restored.start(&scope, provider, false).is_none());
        }
        assert!(
            !restored.dirty,
            "unchanged validation must not rewrite persistence"
        );
        let snapshot = storage.0.clone();
        restored.persist(&mut storage);
        assert_eq!(storage.0, snapshot);
    }

    #[test]
    fn model_catalog_cache_refresh_retains_stale_data_and_automatic_errors_are_silent() {
        let scope = ModelCatalogScope::Local;
        let provider = Provider::Codex;
        let mut cache = ModelCatalogCache::default();
        let id = cache.start(&scope, provider, false).unwrap();
        cache.complete(&scope, provider, id, Err("offline".into()));
        assert_eq!(
            cache.entry(&scope, provider).unwrap().error.as_deref(),
            Some("offline")
        );
        assert!(
            cache.start(&scope, provider, false).is_none(),
            "failed launch checks must not loop"
        );
        let id = cache.start(&scope, provider, true).unwrap();
        cache.complete(&scope, provider, id, Ok(test_catalog("Saved")));
        let mut storage = CatalogStorage::default();
        cache.persist(&mut storage);
        let mut cache = ModelCatalogCache::restore(Some(&storage));
        let id = cache.start(&scope, provider, false).unwrap();
        cache.complete(&scope, provider, id, Err("automatic offline".into()));
        assert!(cache.entry(&scope, provider).unwrap().error.is_none());
        assert_eq!(
            cache
                .entry(&scope, provider)
                .unwrap()
                .catalog
                .as_ref()
                .unwrap()
                .models[0]
                .label,
            "Saved"
        );
        let id = cache.start(&scope, provider, true).unwrap();
        assert_eq!(
            cache
                .entry(&scope, provider)
                .unwrap()
                .catalog
                .as_ref()
                .unwrap()
                .models[0]
                .label,
            "Saved",
            "manual refresh keeps the visible list"
        );
        assert_eq!(
            cache.complete(&scope, provider, id, Err("offline".into())),
            Some(false)
        );
        let entry = cache.entry(&scope, provider).unwrap();
        assert_eq!(entry.error.as_deref(), Some("offline"));
        assert_eq!(entry.catalog.as_ref().unwrap().models[0].label, "Saved");
        let id = cache.start(&scope, provider, true).unwrap();
        assert_eq!(
            cache.complete(&scope, provider, id, Ok(test_catalog("Changed"))),
            Some(true)
        );
        assert!(cache.entry(&scope, provider).unwrap().error.is_none());
    }

    #[test]
    fn model_catalog_cache_manual_refresh_joins_launch_validation() {
        let scope = ModelCatalogScope::Local;
        let mut cache = ModelCatalogCache::default();
        let id = cache.start(&scope, Provider::Codex, false).unwrap();
        assert!(cache.start(&scope, Provider::Codex, true).is_none());
        let request = cache
            .entry(&scope, Provider::Codex)
            .unwrap()
            .request
            .as_ref()
            .unwrap();
        assert_eq!(request.id, id);
        assert!(request.manual);
        cache.complete(&scope, Provider::Codex, id, Err("manual feedback".into()));
        assert_eq!(
            cache
                .entry(&scope, Provider::Codex)
                .unwrap()
                .error
                .as_deref(),
            Some("manual feedback")
        );
    }

    #[test]
    fn model_catalog_cache_scopes_pairings_and_rejects_obsolete_completions() {
        let address = "https://relay.example/devices/first/";
        let first = ModelCatalogScope::remote(address, b"old-cookie");
        let paired_again = ModelCatalogScope::remote(address, b"new-cookie");
        let other_device =
            ModelCatalogScope::remote("https://relay.example/devices/second/", b"old-cookie");
        assert_ne!(first, paired_again);
        assert_ne!(first, other_device);
        assert_eq!(first, ModelCatalogScope::remote(address, b"old-cookie"));
        let mut cache = ModelCatalogCache::default();
        cache.activate(&first);
        let old = cache.start(&first, Provider::Codex, false).unwrap();
        let other = cache.start(&other_device, Provider::Codex, false).unwrap();
        cache.activate(&paired_again);
        let new = cache.start(&paired_again, Provider::Codex, false).unwrap();
        assert_eq!(
            cache.complete(
                &first,
                Provider::Codex,
                old,
                Ok(test_catalog("Old identity"))
            ),
            None
        );
        assert_eq!(
            cache.complete(
                &paired_again,
                Provider::Codex,
                old,
                Ok(test_catalog("Wrong request"))
            ),
            None
        );
        assert_eq!(
            cache.complete(
                &other_device,
                Provider::Codex,
                other,
                Ok(test_catalog("Other device"))
            ),
            Some(true)
        );
        assert_eq!(
            cache.complete(
                &paired_again,
                Provider::Codex,
                new,
                Ok(test_catalog("Current"))
            ),
            Some(true)
        );
        cache.activate(&other_device);
        assert!(
            cache.start(&other_device, Provider::Codex, false).is_none(),
            "returning to a device reuses this launch's validation"
        );
        assert_eq!(cache.catalogs(&ModelCatalogScope::Local).len(), 0);
        let mut storage = CatalogStorage::default();
        cache.persist(&mut storage);
        let serialized = storage.0.get(MODEL_CATALOG_STORAGE_KEY).unwrap();
        assert!(!serialized.contains("old-cookie") && !serialized.contains("new-cookie"));

        let scope = ModelCatalogScope::Local;
        let old = cache.start(&scope, Provider::Codex, false).unwrap();
        cache.invalidate(&scope);
        let new = cache.start(&scope, Provider::Codex, false).unwrap();
        assert_eq!(
            cache.complete(&scope, Provider::Codex, old, Ok(test_catalog("Old CLI"))),
            None
        );
        assert_eq!(
            cache
                .entry(&scope, Provider::Codex)
                .unwrap()
                .request
                .as_ref()
                .unwrap()
                .id,
            new
        );
        assert_eq!(
            cache.complete(&scope, Provider::Codex, new, Ok(test_catalog("New CLI"))),
            Some(true)
        );
    }

    #[test]
    fn model_catalog_cache_compares_settings_not_only_model_ids() {
        let scope = ModelCatalogScope::Local;
        let provider = Provider::Codex;
        let mut cache = ModelCatalogCache::default();
        let id = cache.start(&scope, provider, false).unwrap();
        cache.complete(&scope, provider, id, Ok(test_catalog("Saved")));
        let mut changed = test_catalog("Saved");
        changed.models[0].default_fast_mode = Some(true);
        let id = cache.start(&scope, provider, true).unwrap();
        assert_eq!(
            cache.complete(&scope, provider, id, Ok(changed)),
            Some(true)
        );
        let mut changed = cache
            .entry(&scope, provider)
            .unwrap()
            .catalog
            .clone()
            .unwrap();
        changed.default_permission_mode = Some("request-approval");
        let id = cache.start(&scope, provider, true).unwrap();
        assert_eq!(
            cache.complete(&scope, provider, id, Ok(changed)),
            Some(true)
        );
    }

    #[test]
    fn outgoing_message_survives_failure_until_its_own_follow_up_is_delivered() {
        let id = uuid::Uuid::new_v4();
        let mut view = View::new(Provider::Codex);
        view.outgoing.push(OutgoingMessage {
            id,
            provider: Provider::Codex,
            options: ModelOptions {
                model: None,
                reasoning_effort: None,
                fast_mode: None,
                permission_mode: None,
                approval_policy: None,
                collaboration_mode: None,
            },
            draft: ComposerDraft {
                text: "same prompt".into(),
                images: Vec::new(),
                local_files: Vec::new(),
                startup: StartupDraft::default(),
                withdrawn: false,
                provider: Some(Provider::Codex),
                selection: None,
            },
            run: Some("run".into()),
            follow_up: true,
            previous_follow_ups: HashSet::new(),
            follow_up_id: None,
            accepted: false,
            failure: None,
        });
        OutgoingMessage::record_result(
            &mut view.outgoing,
            id,
            &Err(SendFailure::unconfirmed("Lost response".into())),
        );
        assert!(view.outgoing[0].failure.as_ref().unwrap().unconfirmed);
        assert_eq!(view.outgoing[0].draft.text, "same prompt");

        let mut snapshot = serde_json::from_value::<Snapshot>(serde_json::json!({
            "id": "run", "provider": "codex", "title": "Session",
            "status": "running", "prompt": "start", "output": "", "images": [],
            "activity": "thinking",
            "follow_ups": [{
                "id": "other", "client_message_id": uuid::Uuid::new_v4(),
                "mode": "queue", "delivery": "sent", "prompt": "same prompt",
                "images": [], "image_start": 0, "output": ""
            }, {
                "id": "ours", "client_message_id": id,
                "mode": "queue", "delivery": "pending", "prompt": "same prompt",
                "images": [], "image_start": 0, "output": ""
            }]
        }))
        .unwrap();
        View::reconcile_messages(&mut view.outgoing, &snapshot);
        assert_eq!(view.outgoing.len(), 1);
        assert_eq!(view.outgoing[0].follow_up_id.as_deref(), Some("ours"));
        assert!(view.outgoing[0].failure.is_none());

        snapshot.follow_ups[1].delivery = crate::service::Delivery::Unsent;
        snapshot.follow_ups[1].error = Some("Run stopped".into());
        View::reconcile_messages(&mut view.outgoing, &snapshot);
        let failure = view.outgoing[0].failure.as_ref().unwrap();
        assert!(!failure.unconfirmed);
        assert_eq!(failure.detail, "Run stopped");

        snapshot.follow_ups[1].delivery = crate::service::Delivery::Sent;
        View::reconcile_messages(&mut view.outgoing, &snapshot);
        assert!(view.outgoing.is_empty());
    }

    #[test]
    fn native_results_require_the_same_provider_session_and_navigation_epoch() {
        let mut view = View::new(Provider::Codex);
        view.id = Some("origin".into());
        let request = NativeRequest {
            serial: 4,
            dialog: 3,
            epoch: 8,
            session: Session {
                provider: Provider::Codex,
                id: "origin".into(),
                title: "Original".into(),
                named: true,
                cwd: PathBuf::from("/workspace"),
                project_id: None,
                model: None,
                updated: 0,
                preview: None,
                rollout: None,
                conversation_id: None,
                active_provider: None,
                linked_providers: Vec::new(),
                bindings: Default::default(),
                worktree: None,
            },
            action: engine::SessionAction::Fork,
        };
        assert!(request.is_current(&view, 8));
        assert!(
            !request.is_current(&view, 9),
            "returning to origin is a different view"
        );
        view.id = Some("other".into());
        assert!(!request.is_current(&view, 8));
        view.id = Some("origin".into());
        view.provider = Provider::Claude;
        assert!(!request.is_current(&view, 8));
    }

    #[test]
    fn startup_settings_follow_the_draft_and_new_views_start_clean() {
        let mut view = View::new(Provider::Claude);
        view.draft = "original".into();
        view.startup.agent = "original-agent".into();
        view.startup.additional_directories = "/first".into();
        let replacement = StartupDraft {
            agent: "replacement-agent".into(),
            ..Default::default()
        };
        view.show_draft(ComposerDraft {
            text: "replacement".into(),
            images: Vec::new(),
            local_files: Vec::new(),
            startup: replacement.clone(),
            withdrawn: false,
            provider: None,
            selection: None,
        });
        assert_eq!(view.startup, replacement);
        let previous = view.other_drafts.pop_front().unwrap();
        assert_eq!(previous.startup.agent, "original-agent");
        assert_eq!(previous.startup.additional_directories, "/first");
        view.show_draft(previous);
        assert_eq!(view.startup.agent, "original-agent");
        view.clear_startup_settings();
        assert_eq!(view.startup, StartupDraft::default());
        assert!(
            view.other_drafts
                .iter()
                .all(|draft| draft.startup == StartupDraft::default())
        );
        assert_eq!(View::new(Provider::Claude).startup, StartupDraft::default());
        assert_eq!(View::new(Provider::Codex).startup, StartupDraft::default());
    }

    #[test]
    fn session_context_uses_the_newest_report_without_inventing_numbers() {
        let mut view = View::new(Provider::Codex);
        assert!(view.latest_context().is_none());
        let mut old = engine::Message::new(engine::Role::Assistant, "old".into());
        old.work.context = Some(engine::work::ContextUsage::new(Some(10), Some(100)));
        let mut recent = engine::Message::new(engine::Role::Assistant, "recent".into());
        recent.work.context = Some(engine::work::ContextUsage::new(Some(30), Some(100)));
        view.transcript.messages = vec![
            old,
            recent,
            engine::Message::new(engine::Role::User, "next".into()),
        ];
        assert_eq!(view.latest_context().unwrap().used, Some(30));
        view.context_report = Some(engine::work::ContextUsage::default());
        assert_eq!(
            view.latest_context().unwrap().used,
            None,
            "new unknown report must not reuse older numbers"
        );
    }

    #[test]
    fn remembered_model_selection_keeps_supported_options() {
        let mut selection = ModelSelection {
            model: Some("chosen".into()),
            reasoning_effort: Some("high".into()),
            fast_mode: Some(false),
        };
        let mut catalog = ModelCatalog {
            models: vec![engine::Model {
                id: "chosen".into(),
                label: "Chosen".into(),
                reasoning_efforts: vec!["high".into()],
                default_reasoning_effort: None,
                fast_mode: true,
                default_fast_mode: Some(true),
            }],
            ..Default::default()
        };

        selection.retain_supported(&catalog);
        assert_eq!(selection.reasoning_effort.as_deref(), Some("high"));
        assert_eq!(selection.fast_mode, Some(false));

        catalog.models[0].reasoning_efforts.clear();
        selection.retain_supported(&catalog);
        assert_eq!(selection.model.as_deref(), Some("chosen"));
        assert_eq!(selection.reasoning_effort, None);
        assert_eq!(selection.fast_mode, Some(false));

        catalog.models.clear();
        selection.retain_supported(&catalog);
        assert_eq!(selection.model, None);
        assert_eq!(selection.fast_mode, None);
    }

    #[test]
    fn conversation_speed_moves_to_the_assigned_session_and_keeps_standard() {
        let scope = ModelCatalogScope::Local;
        let remote = ModelCatalogScope::remote("https://device.example", b"pairing");
        let mut run = RunSummary {
            id: "run".into(),
            client_message_id: None,
            provider: Provider::Codex,
            active_provider: None,
            session_id: None,
            title: "Conversation".into(),
            model: Some("chosen".into()),
        };
        let run_key = OutgoingConversation::for_run(scope.clone(), &run);
        let mut speeds = ConversationSpeeds::default();
        speeds.save(run_key.clone(), Provider::Codex, "chosen".into(), true);
        run.session_id = Some("session".into());
        speeds.associate_session(&remote, &run);
        assert_eq!(speeds.get(&run_key, Provider::Codex, "chosen"), Some(true));
        speeds.associate_session(&scope, &run);
        let session_key = OutgoingConversation::for_run(scope, &run);
        assert_eq!(speeds.get(&run_key, Provider::Codex, "chosen"), None);
        assert_eq!(
            speeds.get(&session_key, Provider::Codex, "chosen"),
            Some(true)
        );
        assert_eq!(speeds.get(&session_key, Provider::Codex, "other"), None);
        assert_eq!(speeds.get(&session_key, Provider::Claude, "chosen"), None);

        speeds.save(session_key.clone(), Provider::Codex, "chosen".into(), false);
        let mut storage = CatalogStorage::default();
        eframe::set_value(&mut storage, CONVERSATION_SPEEDS_STORAGE_KEY, &speeds);
        let restored: ConversationSpeeds =
            eframe::get_value(&storage, CONVERSATION_SPEEDS_STORAGE_KEY).unwrap();
        assert_eq!(
            restored.get(&session_key, Provider::Codex, "chosen"),
            Some(false)
        );
    }

    #[test]
    fn live_run_cache_restores_the_visible_reply_by_session_before_refresh() {
        let snapshot: Snapshot = serde_json::from_value(serde_json::json!({
            "id": "run", "provider": "codex", "session_id": "session", "title": "Conversation",
            "status": "running", "prompt": "Hello", "output": "Partial reply", "images": [],
            "activity": "Working"
        }))
        .unwrap();
        let scope = ModelCatalogScope::Local;
        let mut cache = RecentRunSnapshots::default();
        cache.remember(scope.clone(), snapshot, 3);
        let mut view = View::new(Provider::Codex);
        view.id = Some("other".into());
        assert!(cache.take(&scope, &view).is_none());
        view.id = Some("session".into());
        assert!(
            cache
                .take(&ModelCatalogScope::remote("device", b"pairing"), &view)
                .is_none()
        );
        view.run = Some("newer-run".into());
        assert!(cache.take(&scope, &view).is_none());
        view.run = None;
        let cached = cache.take(&scope, &view).unwrap();
        assert_eq!(cached.history_count, 3);
        assert_eq!(cached.snapshot.output, "Partial reply");
        assert_eq!(cached.snapshot.status, Status::Running);
    }

    #[test]
    fn activity_replaces_only_the_finished_run_in_the_same_conversation() {
        for provider in Provider::ALL {
            let previous: Snapshot = serde_json::from_value(serde_json::json!({
                "id": "previous", "provider": provider, "session_id": "session", "title": "Conversation",
                "status": "running", "prompt": "Old prompt", "output": "Old reply",
                "images": [], "activity": "Working"
            }))
            .unwrap();
            let current = RunSummary {
                id: "current".into(),
                model: Some("new-model".into()),
                ..previous.run.clone()
            };
            let unrelated = RunSummary {
                id: "unrelated".into(),
                session_id: Some("elsewhere".into()),
                ..previous.run.clone()
            };
            let mut view = View::new(provider);
            view.id = Some("session".into());
            view.draft = "Unsent draft".into();
            view.track_run(&previous.run);
            view.snapshot = Some(previous.clone());

            let running = [unrelated, current];
            assert!(view.activity_run(&running, &[]).is_none());
            let active = view
                .activity_run(&running, std::slice::from_ref(&previous.run))
                .unwrap();
            assert_eq!(active.id, "current");
            assert!(view.track_run(active));
            assert!(view.snapshot.is_none());
            assert_eq!(view.run_model.as_deref(), Some("new-model"));
            assert_eq!(view.draft, "Unsent draft");

            assert!(
                view.activity_run(std::slice::from_ref(&previous.run), &[])
                    .is_none()
            );
        }
    }

    #[test]
    fn switching_target_provider_preserves_draft_and_flags_unavailable_saved_model() {
        let mut view = View::new(Provider::Codex);
        view.id = Some("codex-thread-1".into());
        view.draft = "Keep this draft text".into();
        view.local_files.push(LocalAttachment {
            path: "/work/spec.md".into(),
            directory: false,
        });
        let claude_catalog = ModelCatalog {
            models: vec![engine::Model {
                id: "claude-sonnet-4-6".into(),
                label: "Claude Sonnet 4.6".into(),
                reasoning_efforts: vec!["high".into()],
                default_reasoning_effort: Some("high".into()),
                fast_mode: true,
                default_fast_mode: Some(false),
            }],
            default_model: Some("claude-sonnet-4-6".into()),
            ..Default::default()
        };
        view.target_provider = Provider::Claude;
        view.needs_model_reselect = Some("claude-retired".into());
        assert_eq!(view.draft, "Keep this draft text");
        assert_eq!(view.local_files.len(), 1);
        assert_eq!(
            view.selected_model(Some(&claude_catalog)),
            None,
            "stale saved model must require re-selection"
        );
        view.needs_model_reselect = None;
        view.selection.model = Some("claude-sonnet-4-6".into());
        assert_eq!(
            view.selected_model(Some(&claude_catalog)),
            Some("claude-sonnet-4-6")
        );
    }
}
