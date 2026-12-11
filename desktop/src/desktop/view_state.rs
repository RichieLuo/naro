use super::*;

pub(super) struct SavedView {
    pub(super) view: View,
    pub(super) folder: PathBuf,
    pub(super) model_preferences: HashMap<Provider, ModelSelection>,
    pub(super) inventory: WorkspaceInventory,
}

#[derive(Default)]
pub(super) struct WorkspaceInventory {
    projects: Vec<NaroProject>,
    conversations: Vec<NaroConversation>,
    projects_loaded: bool,
    archive_loaded: bool,
}

impl WorkspaceInventory {
    pub(super) fn swap_with(
        &mut self,
        projects: &mut Vec<NaroProject>,
        conversations: &mut Vec<NaroConversation>,
        projects_loaded: &mut bool,
        archive_loaded: &mut bool,
    ) {
        std::mem::swap(&mut self.projects, projects);
        std::mem::swap(&mut self.conversations, conversations);
        std::mem::swap(&mut self.projects_loaded, projects_loaded);
        std::mem::swap(&mut self.archive_loaded, archive_loaded);
    }
}

pub(super) fn conversation_request(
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


pub(super) enum RunCommand {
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
pub(super) struct CodexQuotaReset {
    pub(super) request: Option<uuid::Uuid>,
    pub(super) pending: bool,
    pub(super) error: Option<String>,
    pub(super) message: Option<&'static str>,
}

#[derive(Default)]
pub(super) struct RoutingImportDialog {
    pub(super) json: String,
    pub(super) error: Option<String>,
    pub(super) pending: bool,
}

pub(super) struct ReferencePicker {
    pub(super) request: uuid::Uuid,
    pub(super) query: String,
    pub(super) focus_search: bool,
    pub(super) result: Option<Result<Vec<crate::service::references::ReferenceCandidate>, String>>,
    pub(super) project_expansion: HashMap<egui::Id, bool>,
    pub(super) search_project_expansion: HashMap<egui::Id, bool>,
    pub(super) devices: Vec<reference_actions::ReferenceDevice>,
    pub(super) source: usize,
    pub(super) next_source: Option<usize>,
    pub(super) linking: bool,
    pub(super) link_error: Option<String>,
}

impl ReferencePicker {
    pub(super) fn new(request: uuid::Uuid) -> Self {
        Self {
            request,
            query: String::new(),
            focus_search: true,
            result: None,
            project_expansion: HashMap::new(),
            search_project_expansion: HashMap::new(),
            devices: Vec::new(),
            source: 0,
            next_source: None,
            linking: false,
            link_error: None,
        }
    }
}

#[derive(Default)]
pub(super) struct SettingsPage {
    pub(super) tab: ui::SettingsTab,
    pub(super) search_query: String,
    pub(super) default_model_provider: Option<Provider>,
    pub(super) remote_file_access: bool,
    pub(super) remote_file_access_error: Option<String>,
    pub(super) remote_git_access: bool,
    pub(super) remote_git_access_error: Option<String>,
    pub(super) proxy_address: String,
    pub(super) proxy_result: Option<Result<(), String>>,
    pub(super) cli_paths: CliPaths,
    pub(super) cli_path_result: Option<Result<(), CliPathError>>,
    pub(super) routing_config: crate::routing::RoutingConfig,
    pub(super) routing_presets: Vec<crate::routing::PresetIntent>,
    pub(super) routing_selected_group_id: Option<String>,
    pub(super) routing_timeout_text: String,
    pub(super) routing_global_error: Option<String>,
    pub(super) routing_group_error: Option<String>,
    pub(super) routing_import: Option<RoutingImportDialog>,
    pub(super) routing_feedback: Option<&'static str>,
    pub(super) routing_saving: bool,
    pub(super) routing_save_serial: u64,
    pub(super) routing_save_dirty: bool,
    pub(super) routing_editing_custom_rule: Option<usize>,
    pub(super) routing_custom_label: String,
    pub(super) routing_custom_desc: String,
}

#[derive(Deserialize, Serialize)]
pub(super) struct LegacySessionModel {
    pub(super) provider: Provider,
    pub(super) model: String,
}

#[derive(Default, Deserialize, Serialize)]
pub(super) struct NewSessionDefaults {
    pub(super) engine: Option<Provider>,
    pub(super) models: HashMap<Provider, ModelSelection>,
}

#[derive(Clone, Default, Deserialize, Eq, PartialEq, Serialize)]
pub(super) struct ModelSelection {
    pub(super) model: Option<String>,
    pub(super) reasoning_effort: Option<String>,
    pub(super) fast_mode: Option<bool>,
}

impl ModelSelection {
    pub(super) fn retain_supported(&mut self, catalog: &ModelCatalog) {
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
pub(super) struct StartupDraft {
    pub(super) additional_directories: String,
    pub(super) context_files: String,
    pub(super) agent: String,
    pub(super) worktree: String,
}

#[derive(Default)]
pub(super) struct ConversationSearch {
    pub(super) serial: u64,
    pub(super) query: String,
    pub(super) archived: bool,
    pub(super) pending: bool,
    pub(super) hits: Vec<ConversationSearchHit>,
    pub(super) error: Option<String>,
}

pub(super) struct CliImportState {
    pub(super) provider: Provider,
    pub(super) scanning: bool,
    pub(super) importing: bool,
    pub(super) serial: u64,
    pub(super) filter: String,
    pub(super) candidates: Vec<CliImportCandidate>,
    pub(super) selected: HashSet<String>,
    pub(super) warning: Option<String>,
    pub(super) error: Option<String>,
    pub(super) report: Option<CliImportReport>,
}

impl Default for CliImportState {
    fn default() -> Self {
        Self {
            provider: Provider::Codex,
            scanning: false,
            importing: false,
            serial: 0,
            filter: String::new(),
            candidates: Vec::new(),
            selected: HashSet::new(),
            warning: None,
            error: None,
            report: None,
        }
    }
}

pub(super) struct HistoryRead {
    pub(super) conversation: NaroConversation,
    pub(super) transcript: Option<Transcript>,
    pub(super) active: Option<RunSummary>,
    pub(super) snapshot_serial: u64,
    pub(super) first_message: usize,
}

#[derive(Debug)]
pub(super) struct HistoryError {
    pub(super) message: String,
    pub(super) discard_cached: bool,
}

impl From<String> for HistoryError {
    fn from(message: String) -> Self {
        let discard_cached = message == "找不到该会话";
        Self {
            message,
            discard_cached,
        }
    }
}

pub(super) struct ActionDialog {
    pub(super) id: u64,
    pub(super) epoch: u64,
    pub(super) body: ActionBody,
    pub(super) pending: bool,
    pub(super) error: Option<String>,
    pub(super) status: Option<&'static str>,
}

#[derive(Default)]
pub(super) struct ProjectDraft {
    pub(super) name: String,
    pub(super) roots: Vec<PathBuf>,
    pub(super) path_input: String,
    pub(super) picking: Option<std::sync::mpsc::Receiver<Option<PathBuf>>>,
}

impl ProjectDraft {
    pub(super) fn has_valid_name(&self) -> bool {
        let name = self.name.trim();
        !name.is_empty() && !name.chars().any(char::is_control)
    }
}

pub(super) enum ActionBody {
    RenameConversation {
        conversation_id: String,
        name: String,
    },
    DeleteConversation {
        conversation_id: String,
        title: String,
    },
    CreateProject(ProjectDraft),
    EditProject {
        project_id: String,
        draft: ProjectDraft,
        conversation_count: usize,
    },
    DeleteProject {
        project_id: String,
        name: String,
        conversation_count: usize,
    },
    Context,
    TaskShare {
        conversation_id: String,
        settings: Option<crate::web::task_share::ShareSettings>,
        title: String,
        content: crate::service::task_share::ShareContent,
    },
    TurnSettings(StartupDraft),
    DraftDirectory(String),
}

impl ActionBody {
    pub(super) fn title(&self) -> &'static str {
        match self {
            Self::RenameConversation { .. } => "重命名会话",
            Self::DeleteConversation { .. } => "删除会话",
            Self::CreateProject(_) => "创建项目",
            Self::EditProject { .. } => "编辑项目",
            Self::DeleteProject { .. } => "移除项目",
            Self::Context => "上下文用量",
            Self::TaskShare { .. } => "任务分享",
            Self::TurnSettings(_) => "本轮设置",
            Self::DraftDirectory(_) => "工作目录",
        }
    }

    pub(super) fn is_picking_project_folder(&self) -> bool {
        match self {
            Self::CreateProject(draft) | Self::EditProject { draft, .. } => draft.picking.is_some(),
            _ => false,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub(super) enum ConversationTab {
    Chat,
    Routing,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub(super) enum ConversationSide {
    Left,
    Right,
    Top,
    Bottom,
}

impl ConversationSide {
    pub(super) fn opposite(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
            Self::Top => Self::Bottom,
            Self::Bottom => Self::Top,
        }
    }

    pub(super) fn horizontal(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }

    pub(super) fn at_start(self) -> bool {
        matches!(self, Self::Left | Self::Top)
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub(super) struct ConversationTabs {
    pub(super) open: Vec<ConversationTab>,
    pub(super) active: ConversationTab,
    pub(super) routing_side: Option<ConversationSide>,
    horizontal_ratio: Option<f32>,
    vertical_ratio: Option<f32>,
}

impl Default for ConversationTabs {
    fn default() -> Self {
        Self {
            open: vec![ConversationTab::Chat, ConversationTab::Routing],
            active: ConversationTab::Chat,
            routing_side: None,
            horizontal_ratio: None,
            vertical_ratio: None,
        }
    }
}

impl ConversationTabs {
    pub(super) fn is_default_layout(&self) -> bool {
        self.open == [ConversationTab::Chat, ConversationTab::Routing]
            && self.active == ConversationTab::Chat
            && self.routing_side.is_none()
            && self.horizontal_ratio.is_none()
            && self.vertical_ratio.is_none()
    }

    pub(super) fn visible_panes(
        &self,
        routing_available: bool,
    ) -> (ConversationTab, Option<ConversationSide>) {
        if routing_available {
            (self.active, self.routing_side)
        } else {
            // Routing history may still be loading. Only fall back for this frame.
            (ConversationTab::Chat, None)
        }
    }

    pub(super) fn split_ratio(&mut self, side: ConversationSide) -> &mut Option<f32> {
        if side.horizontal() {
            &mut self.horizontal_ratio
        } else {
            &mut self.vertical_ratio
        }
    }

    pub(super) fn dock(&mut self, tab: ConversationTab, side: ConversationSide) {
        self.active = tab;
        self.routing_side = Some(if tab == ConversationTab::Routing {
            side
        } else {
            side.opposite()
        });
    }

    pub(super) fn close(&mut self, tab: ConversationTab) {
        if self.open.len() < 2 {
            return;
        }
        self.open.retain(|open| *open != tab);
        if self.active == tab {
            self.active = self.open[0];
        }
        self.routing_side = None;
    }

    pub(super) fn reopen(&mut self, tab: ConversationTab) {
        self.open.push(tab);
        self.active = tab;
    }

    pub(super) fn move_to_tab(&mut self, source: ConversationTab, target: ConversationTab) {
        if source == target {
            return;
        }
        if self.routing_side.take().is_some() {
            self.open = vec![target, source];
        } else {
            self.open.swap(0, 1);
        }
        self.active = source;
    }
}

pub(super) struct View {
    welcome_greeting: Option<usize>,
    pub(super) provider: Provider,
    pub(super) target_provider: Provider,
    pub(super) target_provider_explicit: bool,
    pub(super) routing_mode: crate::routing::SessionRoutingMode,
    pub(super) routing_group_id: Option<String>,
    pub(super) conversation_tabs: ConversationTabs,
    pub(super) reset_chat_scroll: bool,
    pub(super) preview_model_change: bool,
    pub(super) needs_model_reselect: Option<String>,
    pub(super) project_id: Option<String>,
    pub(super) session: Option<NaroConversation>,
    pub(super) id: Option<String>,
    pub(super) local_id: Option<uuid::Uuid>,
    pub(super) run: Option<String>,
    pub(super) snapshot: Option<Snapshot>,
    pub(super) finished_turn_elapsed_ms: Option<u64>,
    pub(super) transcript: Transcript,
    pub(super) history_loading: bool,
    pub(super) history_loaded: bool,
    pub(super) history_request_warning: Option<String>,
    pub(super) history_attention_reply: Option<String>,
    pub(super) attention_run: Option<String>,
    pub(super) unavailable_attention_reply: Option<String>,
    pub(super) detached_attention_reply: Option<String>,
    pub(super) attention_error: Option<AttentionError>,
    pub(super) agent_inspection: Option<ui::AgentInspection>,
    pub(super) context_report: Option<engine::work::ContextUsage>,
    pub(super) outgoing: Vec<OutgoingMessage>,
    pub(super) submission: Option<uuid::Uuid>,
    pub(super) reveal_outgoing: bool,
    pub(super) stopping: bool,
    pub(super) last_finished: Option<String>,
    pub(super) selection: ModelSelection,
    pub(super) run_provider: Option<Provider>,
    pub(super) run_model: Option<String>,
    pub(super) permission_mode: Option<String>,
    /// Team chosen for a brand-new session (before a real `session_id` exists).
    pub(super) selected_team_id: Option<String>,
    /// Guards the one-shot `bind_session_team` call once the session gets an id.
    pub(super) team_bind_sent: bool,
    pub(super) helper_authorization: collaboration::Draft,
    pub(super) helper_forms: ui::HelperForms,
    pub(super) question_form: Option<ui::QuestionForm>,
    pub(super) draft: String,
    pub(super) startup: StartupDraft,
    pub(super) editing_withdrawn: bool,
    pub(super) other_drafts: VecDeque<ComposerDraft>,
    pub(super) ime_composing: bool,
    pub(super) attachments: Vec<ImageAttachment>,
    pub(super) local_files: Vec<LocalAttachment>,
    pub(super) references: Vec<ConversationReference>,
    pub(super) unavailable_references: HashSet<String>,
    pub(super) reference_to_open: Option<ConversationReference>,
    pub(super) title: Option<String>,
}

#[derive(Clone)]
pub(super) struct ComposerDraft {
    pub(super) text: String,
    pub(super) images: Vec<ImageAttachment>,
    pub(super) local_files: Vec<LocalAttachment>,
    pub(super) references: Vec<ConversationReference>,
    pub(super) startup: StartupDraft,
    pub(super) withdrawn: bool,
    pub(super) provider: Option<Provider>,
    pub(super) selection: Option<ModelSelection>,
}

pub(super) struct OutgoingMessage {
    pub(super) id: uuid::Uuid,
    pub(super) provider: Provider,
    pub(super) options: ModelOptions,
    pub(super) draft: ComposerDraft,
    pub(super) run: Option<String>,
    pub(super) follow_up: bool,
    pub(super) previous_follow_ups: HashSet<String>,
    pub(super) follow_up_id: Option<String>,
    pub(super) accepted: bool,
    pub(super) failure: Option<SendFailure>,
}

impl OutgoingMessage {
    pub(super) fn legacy_prompt(&self) -> &str {
        let text = self.draft.text.trim();
        if !text.is_empty() {
            text
        } else if !self.draft.local_files.is_empty() {
            "请查看所附文件。"
        } else if self.draft.images.is_empty() && !self.draft.references.is_empty() {
            crate::service::references::ONLY_REFERENCE_PROMPT
        } else {
            "请查看所附图片。"
        }
    }

    pub(super) fn record_result(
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

    pub(super) fn visible_in(&self, snapshot: &Snapshot) -> bool {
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
pub(super) struct SendFailure {
    pub(super) detail: String,
    pub(super) unconfirmed: bool,
}

impl SendFailure {
    pub(super) fn rejected(detail: String) -> Self {
        Self {
            detail,
            unconfirmed: false,
        }
    }

    pub(super) fn unconfirmed(detail: String) -> Self {
        Self {
            detail,
            unconfirmed: true,
        }
    }

    pub(super) fn label(&self) -> &'static str {
        if self.unconfirmed {
            "发送未确认"
        } else {
            "发送失败"
        }
    }
}

impl View {
    pub(super) fn new(provider: Provider) -> Self {
        Self {
            welcome_greeting: None,
            provider,
            target_provider: provider,
            target_provider_explicit: false,
            routing_mode: crate::routing::SessionRoutingMode::Inherit,
            routing_group_id: None,
            conversation_tabs: ConversationTabs::default(),
            reset_chat_scroll: true,
            preview_model_change: false,
            needs_model_reselect: None,
            project_id: None,
            session: None,
            id: None,
            local_id: None,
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
            detached_attention_reply: None,
            attention_error: None,
            agent_inspection: None,
            context_report: None,
            outgoing: Vec::new(),
            submission: None,
            reveal_outgoing: false,
            stopping: false,
            last_finished: None,
            selection: ModelSelection::default(),
            run_provider: None,
            run_model: None,
            permission_mode: None,
            selected_team_id: None,
            team_bind_sent: false,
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
            references: Vec::new(),
            unavailable_references: HashSet::new(),
            reference_to_open: None,
            title: None,
        }
    }

    pub(super) fn reopen_conversation_tab(&mut self, tab: ConversationTab) {
        self.conversation_tabs.reopen(tab);
        if tab == ConversationTab::Chat {
            self.reset_chat_scroll = true;
        }
    }

    pub(super) fn latest_context(&self) -> Option<&engine::work::ContextUsage> {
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

    pub(super) fn is_new(&self) -> bool {
        self.id.is_none()
            && self.local_id.is_none()
            && self.run.is_none()
            && self.snapshot.is_none()
            && self.attention_run.is_none()
            && !self.pending()
    }

    pub(super) fn welcome_greeting(&mut self, next: &mut usize) -> &'static str {
        const GREETINGS: [&str; 20] = [
            "想让什么跑起来？",
            "来，把点子做成第一版。",
            "卡住了？一起看看。",
            "给我一句话，我们开工。",
            "有个大胆的想法？说来听听。",
            "这次想从哪儿落笔？",
            "最棘手的是哪一块？",
            "遇到报错了？从第一行看起。",
            "哪段代码值得再读一遍？",
            "换个写法试试？",
            "有张草图？一起做成原型。",
            "哪一步慢了？一起找原因。",
            "哪件重复的事可以自动做？",
            "先试个最小的办法。",
            "把需求摊开，我们理一理。",
            "要不要先写个测试？",
            "从你最想改的那处开始。",
            "想给项目添点什么？",
            "有个猜想？来验证一下。",
            "把没做完的接着做吧。",
        ];
        let index = *self.welcome_greeting.get_or_insert_with(|| {
            let index = *next % GREETINGS.len();
            *next = (index + 1) % GREETINGS.len();
            index
        });
        GREETINGS[index]
    }

    pub(super) fn advance_welcome_greeting(&mut self, next: &mut usize) {
        self.welcome_greeting = None;
        self.welcome_greeting(next);
    }

    pub(super) fn visible_attention_read(&self, entry: &SessionAttention) -> AttentionRead {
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

    pub(super) fn select_initial_model(&mut self, catalog: &ModelCatalog) {
        if let Some(saved) = self.selection.model.clone()
            && !catalog.models.iter().any(|model| model.id == saved)
        {
            self.needs_model_reselect = Some(saved);
            self.selection = ModelSelection::default();
        } else {
            self.selection.retain_supported(catalog);
        }
    }

    pub(super) fn new_draft(provider: Provider, configured: Option<&NewSessionDefaults>) -> Self {
        let mut view = Self::new(configured.and_then(|defaults| defaults.engine).unwrap_or(provider));
        if let Some(model) = configured.and_then(|defaults| defaults.models.get(&view.target_provider)) {
            view.selection = model.clone();
        }
        view
    }

    /// Select a team for the current (typically brand-new) session and immediately
    /// mirror the manager's engine, model, reasoning effort and permission mode.
    pub(super) fn select_team(
        &mut self,
        team_id: String,
        manager: Option<&crate::orchestration::TeamMemberPreset>,
    ) {
        self.selected_team_id = Some(team_id);
        self.team_bind_sent = false;
        let Some(manager) = manager else { return };
        self.target_provider = manager.provider;
        self.target_provider_explicit = true;
        if self.is_new() {
            self.provider = manager.provider;
            if manager.provider != Provider::Claude {
                self.startup.worktree.clear();
            }
        }
        self.selection = ModelSelection {
            model: manager.model.clone(),
            reasoning_effort: manager.reasoning_effort.clone(),
            fast_mode: manager.fast_mode,
        };
        self.permission_mode = manager.permission_mode.clone();
        self.needs_model_reselect = None;
    }

    /// Leave team mode and return this session to a plain single conversation.
    pub(super) fn clear_team(&mut self) {
        self.selected_team_id = None;
        self.team_bind_sent = false;
    }

    pub(super) fn selected_model<'a>(&'a self, catalog: Option<&'a ModelCatalog>) -> Option<&'a str> {
        if self.needs_model_reselect.is_some() {
            return None;
        }
        if let Some(model) = self.selection.model.as_deref() {
            return Some(model);
        }
        let routing = match &self.snapshot {
            Some(snapshot) => snapshot.run.routing.as_ref(),
            None => self
                .transcript
                .messages
                .last()
                .and_then(|entry| entry.routing.as_ref()),
        };
        if let Some(routing) = routing
            && routing.enabled
            && self.target_provider == routing.default_provider
        {
            return routing
                .default_model
                .as_deref()
                .or_else(|| catalog?.default_model.as_deref());
        }
        let session_provider = self
            .session
            .as_ref()
            .map(|session| session.last_provider)
            .unwrap_or(self.provider);
        if self.routing_mode != crate::routing::SessionRoutingMode::Off
            && let Some(session) = self.session.as_ref()
        {
            let default_provider = session.default_provider.unwrap_or(session.last_provider);
            if self.target_provider == default_provider
                && let Some(model) = session.default_model.as_deref()
            {
                return Some(model);
            }
        }
        let run_provider = self
            .run_provider
            .filter(|_| self.run.is_some() || self.snapshot.is_some());
        let active_provider = run_provider.unwrap_or(session_provider);
        let matches_active = self.target_provider == active_provider;
        if matches_active {
            if let Some(model) = self.run_model.as_deref().filter(|_| run_provider.is_some()) {
                return Some(model);
            }
            if self.target_provider == session_provider {
                if let Some(model) = self
                    .transcript
                    .model
                    .as_deref()
                    .or_else(|| self.session.as_ref()?.last_model.as_deref())
                {
                    return Some(model);
                }
            }
        }
        if self.id.is_none() && self.run.is_none()
            || !matches_active
            || active_provider != session_provider
        {
            catalog?.default_model.as_deref()
        } else {
            None
        }
    }

    pub(super) fn permission_target(&self) -> PermissionTarget {
        PermissionTarget {
            conversation_id: self.id.clone(),
            run_id: self.run.clone(),
        }
    }

    pub(super) fn active_run_provider(&self) -> Provider {
        self.run_provider.unwrap_or(self.target_provider)
    }

    pub(super) fn selected_permission<'a>(&'a self, catalog: Option<&ModelCatalog>) -> Option<&'a str> {
        self.permission_mode.as_deref().filter(|id| {
            catalog.is_none_or(|catalog| catalog.permission_modes.iter().any(|mode| mode.id == *id))
        })
    }

    pub(super) fn busy(&self) -> bool {
        self.pending() || self.run.is_some()
    }

    pub(super) fn pending(&self) -> bool {
        self.submission.is_some()
    }

    pub(super) fn matches_run(&self, run: &RunSummary) -> bool {
        !run.conversation_id.is_empty()
            && self.id.as_deref() == Some(run.conversation_id.as_str())
    }

    pub(super) fn adopt_conversation(
        &mut self,
        conversation: &NaroConversation,
        active: Option<&RunSummary>,
    ) -> bool {
        let changed_identity = self.id.as_deref() != Some(conversation.id.as_str());
        if changed_identity {
            self.id = Some(conversation.id.clone());
        }
        self.project_id = Some(conversation.project_id.clone());
        self.provider = conversation.last_provider;
        if !self.target_provider_explicit {
            let live = self
                .snapshot
                .as_ref()
                .filter(|snapshot| self.run.as_deref() == Some(snapshot.run.id.as_str()))
                .map(|snapshot| &snapshot.run);
            self.target_provider = live.or(active).map_or_else(
                || {
                    conversation
                        .default_provider
                        .unwrap_or(conversation.last_provider)
                },
                |run| {
                    run.routing
                        .as_ref()
                        .filter(|routing| routing.enabled)
                        .map_or(run.provider, |routing| routing.default_provider)
                },
            );
        }
        changed_identity
    }

    pub(super) fn activity_run<'a>(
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

    pub(super) fn track_run(&mut self, run: &RunSummary) -> bool {
        if self.run.as_ref() == Some(&run.id) {
            return false;
        }
        if self.id.is_none() && !run.conversation_id.is_empty() {
            self.id = Some(run.conversation_id.clone());
        }
        if !run.project_id.is_empty() {
            self.project_id = Some(run.project_id.clone());
        }
        self.provider = run.provider;
        self.run = Some(run.id.clone());
        self.run_provider = Some(run.provider);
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

    pub(super) fn observe_local_submission(
        &mut self,
        run: &RunSummary,
    ) -> Option<(Provider, ModelOptions)> {
        if self.local_id.is_none() || self.id.is_some() || run.conversation_id.is_empty() {
            return None;
        }
        let message = self.outgoing.iter_mut().find(|message| {
            Some(message.id) == run.client_message_id && !message.follow_up
        })?;
        message.accepted = true;
        message.failure = None;
        message.run = Some(run.id.clone());
        let settings = (message.provider, message.options.clone());
        self.track_run(run);
        self.title = Some(run.title.clone());
        Some(settings)
    }

    pub(super) fn has_draft(&self) -> bool {
        !self.draft.trim().is_empty()
            || !self.attachments.is_empty()
            || !self.local_files.is_empty()
            || !self.references.is_empty()
    }

    pub(super) fn clear_startup_settings(&mut self) {
        self.startup = StartupDraft::default();
        for draft in &mut self.other_drafts {
            draft.startup = StartupDraft::default();
        }
    }

    pub(super) fn show_draft(&mut self, draft: ComposerDraft) {
        let has_draft = self.has_draft();
        let previous = ComposerDraft {
            text: std::mem::replace(&mut self.draft, draft.text),
            images: std::mem::replace(&mut self.attachments, draft.images),
            local_files: std::mem::replace(&mut self.local_files, draft.local_files),
            references: std::mem::replace(&mut self.references, draft.references),
            startup: std::mem::replace(&mut self.startup, draft.startup),
            withdrawn: std::mem::replace(&mut self.editing_withdrawn, draft.withdrawn),
            provider: Some(self.target_provider),
            selection: Some(self.selection.clone()),
        };
        if let Some(provider) = draft.provider {
            self.target_provider = provider;
            self.target_provider_explicit = true;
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

    pub(super) fn reconcile_outgoing(&mut self) {
        if let Some(snapshot) = &self.snapshot {
            Self::reconcile_messages(&mut self.outgoing, snapshot);
        }
    }

    pub(super) fn reconcile_messages(messages: &mut Vec<OutgoingMessage>, snapshot: &Snapshot) {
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
                    && entry.conversation_references.iter().map(|reference| &reference.id)
                        .eq(message.draft.references.iter().map(|reference| &reference.id))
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

    pub(super) fn reconcile_saved_messages(
        outgoing: &mut Vec<OutgoingMessage>,
        history: &Transcript,
    ) {
        if outgoing.is_empty() {
            return;
        }
        let completed: HashSet<_> = history
            .messages
            .iter()
            .filter(|entry| entry.role == engine::Role::User)
            .filter_map(|entry| entry.client_message_id)
            .collect();
        outgoing.retain(|message| !completed.contains(&message.id));
    }

    pub(super) fn mark_missing_run(&mut self, run_id: &str, detail: &str) {
        Self::reconcile_saved_messages(&mut self.outgoing, &self.transcript);
        for message in &mut self.outgoing {
            if message.run.as_deref() == Some(run_id) && message.failure.is_none() {
                message.failure = Some(SendFailure::unconfirmed(detail.to_owned()));
            }
        }
    }
}

pub(super) fn initial_delivery_unconfirmed(snapshot: &Snapshot) -> bool {
    snapshot.status == Status::Failed
        && snapshot.output.is_empty()
        && snapshot.draft.is_empty()
        && snapshot.work.is_empty()
        && !snapshot
            .follow_ups
            .iter()
            .any(|entry| entry.delivery == crate::service::Delivery::Sent)
}

/// Resolve the team that should take over a turn: the session's explicit team
/// selection wins over the persisted binding, and both fall back to `None`.
pub(super) fn resolve_team_id(
    selected_team_id: Option<&str>,
    team_bindings: &[crate::orchestration::TeamSessionBinding],
    provider: Provider,
    session_id: &str,
) -> Option<String> {
    selected_team_id.map(str::to_owned).or_else(|| {
        team_bindings
            .iter()
            .find(|binding| binding.provider == provider && binding.session_id == session_id)
            .map(|binding| binding.team_id.clone())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orchestration::{TeamMemberPreset, TeamSessionBinding};

    fn binding(team_id: &str) -> TeamSessionBinding {
        TeamSessionBinding {
            provider: Provider::Codex,
            session_id: "sess-1".into(),
            team_id: team_id.into(),
            bound_at: 0,
        }
    }

    #[test]
    fn resolve_team_id_prefers_selection_then_binding_then_none() {
        assert_eq!(
            resolve_team_id(Some("selected"), &[binding("bound")], Provider::Codex, "sess-1"),
            Some("selected".to_owned())
        );
        assert_eq!(
            resolve_team_id(None, &[binding("bound")], Provider::Codex, "sess-1"),
            Some("bound".to_owned())
        );
        assert_eq!(resolve_team_id(None, &[], Provider::Codex, "sess-1"), None);
    }

    #[test]
    fn selecting_a_team_mirrors_the_manager_configuration() {
        let manager = TeamMemberPreset {
            id: "lead".into(),
            name: "Master".into(),
            role_description: String::new(),
            is_manager: true,
            provider: Provider::Claude,
            model: Some("opus".into()),
            reasoning_effort: Some("high".into()),
            fast_mode: Some(true),
            permission_mode: Some("acceptEdits".into()),
            system_prompt: String::new(),
            sort_order: 0,
        };
        let mut view = View::new(Provider::Codex);
        view.select_team("team-1".into(), Some(&manager));
        assert_eq!(view.selected_team_id.as_deref(), Some("team-1"));
        assert_eq!(view.target_provider, Provider::Claude);
        assert_eq!(view.provider, Provider::Claude);
        assert_eq!(view.selection.model.as_deref(), Some("opus"));
        assert_eq!(view.selection.reasoning_effort.as_deref(), Some("high"));
        assert_eq!(view.selection.fast_mode, Some(true));
        assert_eq!(view.permission_mode.as_deref(), Some("acceptEdits"));

        // Clearing returns the view to a plain single conversation.
        view.clear_team();
        assert_eq!(view.selected_team_id, None);
    }

    #[test]
    fn session_team_switch_and_unbind_resolve_immediately() {
        let provider = Provider::Codex;
        let session_id = "sess-1";
        let mut view = View::new(provider);

        // New session selects team A before a real session id exists.
        view.select_team("team-A".into(), None);
        assert_eq!(
            resolve_team_id(view.selected_team_id.as_deref(), &[], provider, session_id),
            Some("team-A".to_owned())
        );

        // After the session gets an id, the persisted binding also resolves to A.
        let bound_a = [binding("team-A")];
        assert_eq!(
            resolve_team_id(view.selected_team_id.as_deref(), &bound_a, provider, session_id),
            Some("team-A".to_owned())
        );

        // Switching to team B takes effect immediately even before bindings refresh.
        view.select_team("team-B".into(), None);
        assert_eq!(
            resolve_team_id(view.selected_team_id.as_deref(), &bound_a, provider, session_id),
            Some("team-B".to_owned())
        );

        // Unbinding clears the selection and drops the local binding cache entry.
        view.clear_team();
        let mut bindings = vec![binding("team-A")];
        bindings.retain(|b| !(b.provider == provider && b.session_id == session_id));
        assert_eq!(
            resolve_team_id(view.selected_team_id.as_deref(), &bindings, provider, session_id),
            None
        );
    }
}

