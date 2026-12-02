use super::*;

pub(super) struct SavedView {
    pub(super) view: View,
    pub(super) folder: PathBuf,
    pub(super) model_preferences: HashMap<Provider, ModelSelection>,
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
pub(super) struct SettingsPage {
    pub(super) tab: ui::SettingsTab,
    pub(super) remote_file_access: bool,
    pub(super) remote_file_access_error: Option<String>,
    pub(super) remote_git_access: bool,
    pub(super) remote_git_access_error: Option<String>,
    pub(super) proxy_address: String,
    pub(super) proxy_result: Option<Result<(), String>>,
    pub(super) cli_paths: CliPaths,
    pub(super) cli_path_result: Option<Result<(), CliPathError>>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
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
pub(super) struct NativeSearch {
    pub(super) serial: u64,
    pub(super) query: String,
    pub(super) archived: bool,
    pub(super) pending: bool,
    pub(super) hits: Vec<serde_json::Value>,
    pub(super) error: Option<String>,
}

pub(super) struct HistoryRead {
    pub(super) session: Session,
    pub(super) transcript: Option<Transcript>,
    pub(super) active: Option<RunSummary>,
    pub(super) snapshot_serial: u64,
    pub(super) first_message: usize,
}

pub(super) const CLAUDE_HISTORY_MISSING: &str = "Claude Code 的原始会话文件已经移动或清理";

#[derive(Debug)]
pub(super) struct HistoryError {
    pub(super) message: String,
    pub(super) discard_cached: bool,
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

pub(super) struct UsageData<T> {
    pub(super) value: Option<T>,
    pub(super) error: Option<String>,
    pub(super) updated: Option<Instant>,
    pub(super) pending: bool,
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
    pub(super) fn start(&mut self, force: bool) -> bool {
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

    pub(super) fn finish(&mut self, result: Result<T, String>) {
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
pub(super) struct NativeRequest {
    pub(super) serial: u64,
    pub(super) dialog: u64,
    pub(super) epoch: u64,
    pub(super) session: Session,
    pub(super) action: engine::SessionAction,
}

impl NativeRequest {
    pub(super) fn is_current(&self, view: &View, epoch: u64) -> bool {
        epoch == self.epoch
            && view.provider == self.session.provider
            && view.id.as_deref() == Some(self.session.id.as_str())
    }
}

pub(super) struct ActionDialog {
    pub(super) id: u64,
    pub(super) epoch: u64,
    pub(super) session: Session,
    pub(super) body: ActionBody,
    pub(super) pending: bool,
    pub(super) error: Option<String>,
    pub(super) status: Option<&'static str>,
}

pub(super) enum ActionBody {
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
    pub(super) fn title(&self) -> &'static str {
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

pub(super) struct View {
    pub(super) provider: Provider,
    pub(super) target_provider: Provider,
    pub(super) needs_model_reselect: Option<String>,
    pub(super) project_id: Option<String>,
    pub(super) session: Option<Session>,
    pub(super) id: Option<String>,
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
    pub(super) attention_error: Option<AttentionError>,
    pub(super) agent_inspection: Option<ui::AgentInspection>,
    pub(super) context_report: Option<engine::work::ContextUsage>,
    pub(super) outgoing: Vec<OutgoingMessage>,
    pub(super) submission: Option<uuid::Uuid>,
    pub(super) reveal_outgoing: bool,
    pub(super) stopping: bool,
    pub(super) last_finished: Option<String>,
    pub(super) selection: ModelSelection,
    pub(super) run_model: Option<String>,
    pub(super) permission_mode: Option<String>,
    pub(super) collaboration_mode: Option<CollaborationMode>,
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
    pub(super) title: Option<String>,
}

#[derive(Clone)]
pub(super) struct ComposerDraft {
    pub(super) text: String,
    pub(super) images: Vec<ImageAttachment>,
    pub(super) local_files: Vec<LocalAttachment>,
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
            && self.run.is_none()
            && self.snapshot.is_none()
            && self.attention_run.is_none()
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

    pub(super) fn selected_model<'a>(&'a self, catalog: Option<&'a ModelCatalog>) -> Option<&'a str> {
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

    pub(super) fn permission_target(&self) -> PermissionTarget {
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

    pub(super) fn active_run_provider(&self) -> Provider {
        self.snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.run.active_provider)
            .unwrap_or(self.provider)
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
        (run.provider == self.provider && self.id.is_some() && run.session_id == self.id)
            || self.session.as_ref().is_some_and(|session| {
                run.provider == session.provider && run.session_id.as_ref() == Some(&session.id)
            })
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

    pub(super) fn has_draft(&self) -> bool {
        !self.draft.trim().is_empty()
            || !self.attachments.is_empty()
            || !self.local_files.is_empty()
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

    pub(super) fn mark_missing_run(&mut self, run_id: &str, detail: &str) {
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

