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
mod notifications;
mod remote;
mod style;
mod syntax;
mod thumbnails;
mod ui;
mod updates;
mod usage_cache;
mod visualization;
#[cfg(target_os = "windows")]
mod window_state;
#[cfg(target_os = "windows")]
mod windows;
mod workspace;
mod conversation_actions;
mod model_cache;
mod poll;
mod reference_actions;
mod team_workspace;
#[cfg(test)]
mod tests;
mod view_state;
mod workspace_actions;

use model_cache::*;
use usage_cache::{UsageCache, UsageData};
use view_state::*;

use crate::{
    engine::{
        self, CodexQuotaResetOutcome, CollaborationMode, ConversationReference, ModelCatalog, ModelOptions, Provider,
        QuestionAnswers, Quota, Transcript, TurnRequest,
        usage::{UsagePeriod, UsageReport},
        work::AgentDetail,
    },
    service::{
        Activity, AttentionError, AttentionRead, CliImportCandidate, CliImportReport,
        CliImportScanResult, ConversationPatch, ConversationSearchHit, ConversationSearchResponse,
        ConversationSearchScope,
        NaroConversation, NaroProject, PermissionTarget, ProjectPatch, RunSummary, SendMode,
        Service, SessionAttention, Snapshot, Status, WorkspaceSnapshot,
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

const DEFAULT_WINDOW_SIZE: [f32; 2] = [1040., 680.];

pub fn run(service: Service, gateway: Gateway, startup: update::Startup) -> eframe::Result {
    #[cfg(target_os = "windows")]
    let brand_bytes = include_bytes!("../assets/narolink-macos.png");
    #[cfg(not(target_os = "windows"))]
    let brand_bytes = include_bytes!("../../web/public/icons/192.png");
    #[cfg(target_os = "windows")]
    let dark_brand_bytes = include_bytes!("../assets/naro-brand-dark-windows.png");
    #[cfg(not(target_os = "windows"))]
    let dark_brand_bytes = include_bytes!("../../web/public/icons/brand-dark.png");
    let logo = image::load_from_memory(brand_bytes)
        .expect("bundled Naro logo")
        .into_rgba8();
    let brand = egui::ColorImage::from_rgba_unmultiplied(
        [logo.width() as usize, logo.height() as usize],
        logo.as_raw(),
    );
    let dark_logo = image::load_from_memory(dark_brand_bytes)
        .expect("bundled dark Naro logo")
        .into_rgba8();
    let dark_brand = egui::ColorImage::from_rgba_unmultiplied(
        [dark_logo.width() as usize, dark_logo.height() as usize],
        dark_logo.as_raw(),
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
        .with_inner_size(DEFAULT_WINDOW_SIZE)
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
            #[cfg(target_os = "windows")]
            window_builder: Some(Box::new(window_state::repair_startup_bounds)),
            persistence_path: std::env::var_os("NAROLINK_STATE_DIR")
                .map(|dir| PathBuf::from(dir).join("app.ron")),
            ..Default::default()
        },
        Box::new(move |cc| {
            #[cfg(target_os = "macos")]
            macos::install_ime_workaround(cc);
            style::setup(&cc.egui_ctx);
            let brand = BrandTextures {
                light: cc.egui_ctx.load_texture("narolink", brand, Default::default()),
                dark: cc
                    .egui_ctx
                    .load_texture("naro-brand-dark", dark_brand, Default::default()),
            };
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
    Workspace(u64, bool, Result<WorkspaceSnapshot, String>),
    ReferenceCandidates(uuid::Uuid, Result<Vec<crate::service::references::ReferenceCandidate>, String>),
    ReferenceLinked(uuid::Uuid, Result<ConversationReference, String>),
    ReferenceTarget(u64, String, Result<Option<reference_actions::ReferenceTarget>, String>),
    ReferenceTakeover(
        u64,
        Option<String>,
        Result<(ConversationReference, Vec<NaroProject>), String>,
    ),
    ProjectAdded(u64, Result<NaroProject, String>),
    ProjectUpdated(u64, Result<NaroProject, String>),
    SidebarPinSaved(SidebarPinTarget, bool, Result<bool, String>),
    ProjectDeleted(u64, String, Result<(), String>),
    ConversationUpdated(u64, bool, Result<NaroConversation, String>),
    TaskShareUpdated(u64, Result<crate::web::task_share::ShareSettings, String>),
    ConversationDeleted(u64, String, Result<(), String>),
    CliImportScanned(u64, Provider, Result<CliImportScanResult, String>),
    CliImportCompleted(u64, Result<CliImportReport, String>),
    Models(
        ModelCatalogScope,
        Provider,
        uuid::Uuid,
        Result<ModelCatalog, String>,
    ),
    Quota(Provider, uuid::Uuid, Result<Quota, String>),
    TokenUsage(uuid::Uuid, Result<UsageReport, String>),
    CodexQuotaReset(Result<CodexQuotaResetOutcome, String>),
    Transcript(
        u64,
        Result<HistoryRead, HistoryError>,
        bool,
        Option<String>,
    ),
    AgentDetail(uuid::Uuid, Result<AgentDetail, String>),
    Submitted(uuid::Uuid, Result<Option<RunSummary>, SendFailure>),
    SearchResults(u64, Result<ConversationSearchResponse, String>),
    Connected(String, Result<RemoteClient, String>),
    PairingStarted(String, Result<remote::PendingRemotePairing, String>),
    PairingPolled(String, Result<remote::PairingPollResult, String>),
    LoginStarted(Result<account::NativeLoginPending, String>),
    LoginPolled(account::NativeLoginPoll),
    DeviceRegistered(Result<account::RegisteredDevice, String>),
    AccountLoaded(String, Result<account::RelayAccountInfo, String>),
    ProvidersLoaded(String, Result<Vec<account::ProviderMeta>, String>),
    PrivacyLoaded(Result<account::RelayPrivacyInfo, String>),
    AccountDeleted(Result<(), String>),
    Activity(u64, u64, Result<remote::RemoteActivity, String>),
    AttentionRead(uuid::Uuid, bool),
    Snapshot(u64, String, Result<Option<Snapshot>, String>),
    OutgoingSnapshot(u64, String, Result<Option<Snapshot>, String>),
    TeamSnapshot(String, String, Result<Option<Snapshot>, String>),
    TeamTranscript(
        String,
        uuid::Uuid,
        Result<team_workspace::TeamTranscriptRead, String>,
    ),
    MemberSubmitted(
        String,
        Result<Option<RunSummary>, (SendFailure, ComposerDraft)>,
    ),
    TeamStop(String, String, Result<(), String>),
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
    RoutingSettings(Result<crate::routing::RoutingSettingsPayload, String>),
    RoutingGlobalSaved(Result<crate::routing::RoutingSettingsPayload, String>),
    RoutingGroupSaved(u64, Result<crate::routing::RoutingSettingsPayload, String>),
    RoutingGroupImported(Result<crate::routing::RoutingGroupImport, String>),
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
enum SidebarPin {
    Project,
    Conversation,
}

#[derive(Clone, Eq, Hash, PartialEq)]
struct SidebarPinTarget {
    scope: ModelCatalogScope,
    kind: SidebarPin,
    id: String,
}

struct PendingSidebarPin {
    pinned: bool,
    workspace: Workspace,
}

struct PendingAttentionRead {
    id: uuid::Uuid,
    scope: ModelCatalogScope,
    target: SessionAttention,
    read: AttentionRead,
    retry_at: Option<Instant>,
}

struct Desktop {
    service: Service,
    scheduler: Option<crate::scheduler::Scheduler>,
    scheduled_tasks: ui::ScheduledTasks,
    teams_page: ui::TeamsState,
    plan_approval: ui::PlanApprovalState,
    remote: Option<RemoteClient>,
    local_view: Option<SavedView>,
    inactive_devices: HashMap<String, (RemoteClient, SavedView)>,
    shared_computers: HashMap<String, account::SharedComputer>,
    workspace_epoch: u64,
    gateway: Gateway,
    collaborations: collaboration::Collaborations,
    inbox: Receiver<(u64, Update)>,
    outbox: Sender<(u64, Update)>,
    projects: Vec<NaroProject>,
    conversations: Vec<NaroConversation>,
    pending_pins: HashMap<SidebarPinTarget, PendingSidebarPin>,
    workspace_loading: bool,
    workspace_manual_refresh: bool,
    workspace_projects_loaded: bool,
    workspace_archive_loaded: bool,
    workspace_error: Option<String>,
    models: HashMap<Provider, ModelCatalog>,
    model_catalogs: ModelCatalogCache,
    catalog_epoch: u64,
    running: Vec<RunSummary>,
    attention: Vec<SessionAttention>,
    attention_reads: Vec<PendingAttentionRead>,
    attention_read_revision: u64,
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
    team_workspace: team_workspace::TeamWorkspaceState,
    next_welcome_greeting: usize,
    history_serial: u64,
    parked_outgoing: HashMap<OutgoingConversation, ParkedOutgoing>,
    local_conversations: HashMap<uuid::Uuid, LocalConversation>,
    model_preferences: HashMap<Provider, ModelSelection>,
    new_session_defaults: HashMap<String, NewSessionDefaults>,
    conversation_preferences: ConversationPreferences,
    recent_run_snapshots: RecentRunSnapshots,
    clipboard: Rc<input::ComposerClipboard>,
    language: Language,
    appearance: style::Appearance,
    show_effort_text: bool,
    effort_wave: ui::EffortWaveState,
    home_playground: ui::HomePlayground,
    thinking_fidget: ui::ThinkingFidgetState,
    send_mode: SendMode,
    notification_settings: notifications::NotificationSettings,
    notification_settings_dirty: bool,
    notifications: notifications::NotificationCenter,
    epoch: u64,
    folder: PathBuf,
    search: String,
    sidebar_archived: bool,
    conversation_search: ConversationSearch,
    cli_import: Option<CliImportState>,
    reference_picker: Option<ReferencePicker>,
    reference_opening: Option<String>,
    reference_takeover_pending: bool,
    action_dialog: Option<ActionDialog>,
    action_serial: u64,
    action_pending: bool,
    composer_focus: Option<egui::Id>,
    restore_composer_focus: bool,
    pair_dialog: bool,
    device_tab: ui::DeviceTab,
    pairing_qr: Option<ui::PairingQr>,
    quota_dialog: bool,
    showing_account_quota: bool,
    quota_provider: Provider,
    available_engines: Option<Vec<Provider>>,
    usage_cache: UsageCache,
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
    account_loading: Option<String>,
    last_account_refresh: Option<Instant>,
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
    routing_config: crate::routing::RoutingConfig,
    updates: DesktopUpdates,
    restart: Rc<Cell<Option<update::Restart>>>,
    note: Option<String>,
    markdown: egui_commonmark::CommonMarkCache,
    #[cfg(any(target_os = "macos", windows))]
    inline_previews: visualization::inline::Previews,
    chat_menu: chat_menu::ChatMenu,
    files: files::FileViewer,
    tree: file_tree::FileTree,
    git: git::GitPanel,
    #[cfg(not(target_os = "macos"))]
    attachment_picker: Option<(egui::Id, egui_file_dialog::FileDialog)>,
    thumbnails: thumbnails::Thumbnails,
    brand: BrandTextures,
    #[cfg(target_os = "windows")]
    windows_title_bar: Option<Rc<windows::TitleBar>>,
    #[cfg(target_os = "windows")]
    window_state: window_state::WindowState,
}

struct BrandTextures {
    light: egui::TextureHandle,
    dark: egui::TextureHandle,
}

impl BrandTextures {
    fn texture_id(&self, ui: &egui::Ui) -> egui::TextureId {
        if ui.visuals().dark_mode {
            self.dark.id()
        } else {
            self.light.id()
        }
    }
}

impl Desktop {
    fn new(
        service: Service,
        gateway: Gateway,
        cc: &eframe::CreationContext<'_>,
        brand: BrandTextures,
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
        let scheduler = crate::scheduler::Scheduler::start(service.clone());
        let scheduler_error = scheduler.as_ref().err().cloned();
        let initial_available_engines = engine::available_providers();
        let initial_provider = initial_available_engines
            .first()
            .copied()
            .unwrap_or(Provider::Codex);
        let mut app = Self {
            service,
            scheduler: scheduler.ok(),
            scheduled_tasks: Default::default(),
            teams_page: Default::default(),
            plan_approval: Default::default(),
            remote: None,
            local_view: None,
            inactive_devices: Default::default(),
            shared_computers: saved_account
                .as_ref()
                .map(account::saved_shared_computers)
                .unwrap_or_default(),
            workspace_epoch: 0,
            gateway,
            collaborations: collaboration::Collaborations::default(),
            inbox,
            outbox,
            projects: Vec::new(),
            conversations: Vec::new(),
            pending_pins: HashMap::new(),
            workspace_loading: false,
            workspace_manual_refresh: false,
            workspace_projects_loaded: false,
            workspace_archive_loaded: false,
            workspace_error: None,
            models,
            model_catalogs,
            catalog_epoch: 0,
            running: Vec::new(),
            attention: Vec::new(),
            attention_reads: Vec::new(),
            attention_read_revision: 0,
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
            view: View::new(initial_provider),
            team_workspace: team_workspace::TeamWorkspaceState::default(),
            next_welcome_greeting: cc
                .storage
                .and_then(|storage| eframe::get_value(storage, "next_welcome_greeting"))
                .unwrap_or_default(),
            history_serial: 0,
            parked_outgoing: HashMap::new(),
            local_conversations: HashMap::new(),
            model_preferences: cc
                .storage
                .and_then(|storage| eframe::get_value(storage, "model_preferences"))
                .unwrap_or_default(),
            new_session_defaults: cc.storage.map_or_else(HashMap::new, |storage| {
                eframe::get_value(storage, "new_session_defaults").unwrap_or_else(|| {
                    let old: HashMap<String, LegacySessionModel> =
                        eframe::get_value(storage, "new_session_models").unwrap_or_default();
                    old.into_iter().map(|(device, saved)| {
                        (device, NewSessionDefaults {
                            engine: Some(saved.provider),
                            models: HashMap::from([(saved.provider, ModelSelection {
                                model: Some(saved.model),
                                ..Default::default()
                            })]),
                        })
                    }).collect()
                })
            }),
            conversation_preferences: ConversationPreferences::restore(cc.storage),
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
            show_effort_text: cc
                .storage
                .and_then(|storage| storage.get_string("effort_display"))
                .is_some_and(|value| value == "text"),
            effort_wave: ui::EffortWaveState::default(),
            home_playground: ui::HomePlayground::new(
                cc.storage
                    .and_then(|storage| eframe::get_value(storage, "wave_catch_best"))
                    .unwrap_or_default(),
            ),
            thinking_fidget: ui::ThinkingFidgetState::default(),
            send_mode: cc
                .storage
                .and_then(|storage| eframe::get_value(storage, "send_mode"))
                .unwrap_or_default(),
            notification_settings: cc
                .storage
                .and_then(|storage| {
                    eframe::get_value(storage, notifications::NOTIFICATION_SETTINGS_KEY)
                })
                .unwrap_or_default(),
            notification_settings_dirty: false,
            notifications: notifications::NotificationCenter::new(cc),
            epoch: 0,
            folder: cc
                .storage
                .and_then(|storage| storage.get_string("folder"))
                .map(PathBuf::from)
                .unwrap_or_default(),
            search: String::new(),
            sidebar_archived: false,
            conversation_search: ConversationSearch::default(),
            cli_import: None,
            reference_picker: None,
            reference_opening: None,
            reference_takeover_pending: false,
            action_dialog: None,
            action_serial: 0,
            action_pending: false,
            composer_focus: None,
            restore_composer_focus: false,
            pair_dialog: false,
            device_tab: ui::DeviceTab::default(),
            pairing_qr: None,
            quota_dialog: false,
            showing_account_quota: true,
            quota_provider: initial_provider,
            available_engines: Some(initial_available_engines),
            usage_cache: UsageCache::restore(cc.storage),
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
            account_loading: None,
            last_account_refresh: None,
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
            routing_config: settings::task_routing_config().unwrap_or_default(),
            updates,
            restart,
            note: scheduler_error,
            markdown: Default::default(),
            #[cfg(any(target_os = "macos", windows))]
            inline_previews: visualization::inline::Previews::new(),
            chat_menu: Default::default(),
            files: Default::default(),
            tree: Default::default(),
            git: Default::default(),
            #[cfg(not(target_os = "macos"))]
            attachment_picker: None,
            thumbnails: Default::default(),
            brand,
            #[cfg(target_os = "windows")]
            windows_title_bar: windows::TitleBar::install(cc),
            #[cfg(target_os = "windows")]
            window_state: window_state::WindowState::restore(cc.storage),
        };
        app.appearance.apply(&cc.egui_ctx);
        app.initialize_draft(Provider::Codex);
        app.restore_permission_mode(&cc.egui_ctx);
        app
    }

}

impl eframe::App for Desktop {
    fn clear_color(&self, visuals: &egui::Visuals) -> [f32; 4] {
        visuals.panel_fill.to_normalized_gamma_f32()
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Some(scheduler) = &mut self.scheduler {
            scheduler.shutdown();
        }
        self.service.shutdown();
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        #[cfg(target_os = "windows")]
        self.window_state.observe(input.viewport(), ctx.zoom_factor());
        input::retain_viewport_size_while_minimized(input);
        self.files.filter_input(ctx, input);
        self.chat_menu.filter_input(ctx, input);
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if let Some(remote) = self.remote.clone() {
            if !self.collaborations.is_remote_connected() {
                self.collaborations.connect_remote(ctx, remote);
            }
        } else {
            self.collaborations.connect_local(
                ctx,
                self.gateway.local_url().to_owned(),
                self.gateway.pairing_code(),
            );
        }
        let was_revoked = self.collaborations.access_revoked;
        self.collaborations.poll(ctx, self.teams_page.open);
        if !was_revoked && self.collaborations.access_revoked {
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
        #[cfg(any(target_os = "macos", windows))]
        self.inline_previews.begin_frame(ctx);
        self.paint(ctx);
        #[cfg(any(target_os = "macos", windows))]
        self.inline_previews.sync(ctx, frame, self.settings_page.is_some());
        if (self.model_catalogs.dirty
            || self.usage_cache.dirty
            || self.notification_settings_dirty)
            && let Some(storage) = frame.storage_mut()
        {
            self.model_catalogs.persist(storage);
            self.usage_cache.persist(storage);
            if self.notification_settings_dirty {
                eframe::set_value(
                    storage,
                    notifications::NOTIFICATION_SETTINGS_KEY,
                    &self.notification_settings,
                );
                self.notification_settings_dirty = false;
            }
            storage.flush();
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        #[cfg(target_os = "windows")]
        self.window_state.save(storage);
        self.remember_conversation_layout();
        self.model_catalogs.persist(storage);
        self.usage_cache.persist(storage);
        storage.set_string("relay_url", self.relay_url.clone());
        storage.set_string("language", self.language.code().to_owned());
        storage.set_string("appearance", self.appearance.code().to_owned());
        let effort_display = if self.show_effort_text { "text" } else { "color" };
        storage.set_string("effort_display", effort_display.to_owned());
        eframe::set_value(storage, "send_mode", &self.send_mode);
        eframe::set_value(
            storage,
            notifications::NOTIFICATION_SETTINGS_KEY,
            &self.notification_settings,
        );
        self.notification_settings_dirty = false;
        eframe::set_value(storage, "new_session_defaults", &self.new_session_defaults);
        eframe::set_value(storage, "next_welcome_greeting", &self.next_welcome_greeting);
        eframe::set_value(storage, "wave_catch_best", &self.home_playground.best());
        let (preferences, folder) = match &self.local_view {
            Some(local) => (&local.model_preferences, &local.folder),
            None => (&self.model_preferences, &self.folder),
        };
        eframe::set_value(storage, "model_preferences", preferences);
        self.conversation_preferences.persist(storage);
        if let Some(path) = folder.to_str() {
            storage.set_string("folder", path.to_owned());
        }
    }
}

