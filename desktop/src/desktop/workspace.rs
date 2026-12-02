use super::{ComposerDraft, HistoryError, RemoteClient, RunCommand, SendFailure};
use crate::{
    engine::{
        self, CodexQuotaResetOutcome, Inventory, ModelCatalog, Provider, Quota, Session,
        SessionAction, Transcript, TurnRequest, attachments::ImageAttachment, usage::UsageReport,
        work::AgentDetail,
    },
    service::{AttentionRead, PermissionTarget, RunSummary, SendMode, Service, SessionAttention},
};
use serde_json::Value;

pub(super) enum Workspace {
    Local(Service),
    Remote(RemoteClient),
}

impl Workspace {
    pub fn acknowledge_attention(
        &self,
        target: &SessionAttention,
        read: &AttentionRead,
    ) -> Result<(), String> {
        match (self, target.session_id.as_deref()) {
            (Self::Local(service), Some(id)) => {
                service.acknowledge_attention(target.provider, id, read)
            }
            (Self::Local(service), None) => service.acknowledge_run_attention(&target.run_id, read),
            (Self::Remote(remote), _) => remote.acknowledge_attention(target, read),
        }
    }

    pub fn inventory(&self, provider: Provider, refresh: bool) -> Result<Inventory, String> {
        match self {
            Self::Local(service) => service.inventory(provider, refresh),
            Self::Remote(remote) => remote.inventory(provider, refresh),
        }
    }

    pub fn models(&self, provider: Provider, refresh: bool) -> Result<ModelCatalog, String> {
        match self {
            Self::Local(service) => service.models(provider, refresh),
            Self::Remote(remote) => remote.models(provider, refresh),
        }
    }

    pub fn quota(&self, provider: Provider) -> Result<Quota, String> {
        match self {
            Self::Local(_) => engine::quota(provider),
            Self::Remote(remote) => remote.quota(provider),
        }
    }

    pub fn reset_codex_quota(&self, id: uuid::Uuid) -> Result<CodexQuotaResetOutcome, String> {
        match self {
            Self::Local(_) => engine::reset_codex_quota(id),
            Self::Remote(remote) => remote.reset_codex_quota(id),
        }
    }

    pub fn token_usage(&self) -> Result<UsageReport, String> {
        match self {
            Self::Local(service) => Ok(service.token_usage()),
            Self::Remote(remote) => remote.token_usage(),
        }
    }

    pub fn git_status(&self, cwd: &std::path::Path) -> Result<crate::git::GitStatus, String> {
        match self {
            Self::Local(service) => service.git_status(cwd),
            Self::Remote(remote) => remote.git_status(cwd),
        }
    }

    pub fn git_diff(
        &self,
        cwd: &std::path::Path,
        request: &crate::git::GitDiffRequest,
    ) -> Result<crate::git::GitDiff, String> {
        match self {
            Self::Local(service) => service.git_diff(cwd, request),
            Self::Remote(remote) => remote.git_diff(cwd, request),
        }
    }

    pub fn git_action(
        &self,
        cwd: &std::path::Path,
        action: &crate::git::GitAction,
    ) -> Result<crate::git::GitActionResult, String> {
        match self {
            Self::Local(service) => service.git_action(cwd, action),
            Self::Remote(remote) => remote.git_action(cwd, action),
        }
    }

    pub fn git_generate_commit_message(
        &self,
        cwd: &std::path::Path,
        amend: bool,
        provider: Option<Provider>,
        model: Option<&str>,
        language: Option<&str>,
    ) -> Result<String, String> {
        match self {
            Self::Local(service) => {
                service.git_generate_commit_message(cwd, amend, provider, model, language)
            }
            Self::Remote(remote) => {
                remote.git_generate_commit_message(cwd, amend, provider, model, language)
            }
        }
    }

    pub fn permission_mode(
        &self,
        provider: Provider,
        target: &PermissionTarget,
    ) -> Result<Option<String>, String> {
        match self {
            Self::Local(service) => service.permission_mode(provider, target),
            Self::Remote(remote) => remote.permission_mode(provider, target),
        }
    }

    pub fn save_permission_mode(
        &self,
        provider: Provider,
        target: &PermissionTarget,
        mode: Option<&str>,
    ) -> Result<(), String> {
        match self {
            Self::Local(service) => service.save_permission_mode(provider, target, mode),
            Self::Remote(remote) => remote.save_permission_mode(provider, target, mode),
        }
    }

    pub fn cached_transcript(&self, provider: Provider, id: &str) -> Option<Transcript> {
        match self {
            Self::Local(service) => service.cached_transcript(provider, id),
            Self::Remote(remote) => remote.cached_transcript(provider, id),
        }
    }

    pub fn history(
        &self,
        provider: Provider,
        id: &str,
        refresh: bool,
        since: Option<&str>,
    ) -> Result<(Session, Option<Transcript>, Option<RunSummary>), HistoryError> {
        match self {
            Self::Local(service) => {
                let session = service.session(provider, id)?;
                let transcript = service.transcript(&session, refresh)?;
                let active = service.active_run(session.provider, &session.id);
                Ok((session, Some(transcript), active))
            }
            Self::Remote(remote) => remote.history(provider, id, refresh, since),
        }
    }

    pub fn agent_detail(
        &self,
        provider: Provider,
        session_id: &str,
        agent_id: &str,
    ) -> Result<AgentDetail, String> {
        match self {
            Self::Local(service) => {
                let session = service.session(provider, session_id)?;
                service.agent_detail(&session, agent_id)
            }
            Self::Remote(remote) => remote.agent_detail(provider, session_id, agent_id),
        }
    }

    pub fn search(&self, provider: Provider, query: &str, archived: bool) -> Result<Value, String> {
        match self {
            Self::Local(_) => engine::search(provider, query, archived, None),
            Self::Remote(remote) => remote.search(provider, query, archived),
        }
    }

    pub fn occurrences(&self, session: &Session, query: &str) -> Result<Value, String> {
        match self {
            Self::Local(_) => engine::occurrences(session, query, None),
            Self::Remote(remote) => remote.occurrences(session, query),
        }
    }

    pub fn session_action(
        &self,
        session: &Session,
        action: &SessionAction,
    ) -> Result<Value, String> {
        match self {
            Self::Local(service) => service.session_action(session, action),
            Self::Remote(remote) => remote.session_action(session, action),
        }
    }

    pub fn submit(
        &self,
        run_id: Option<&str>,
        mode: SendMode,
        request: TurnRequest,
        images: Vec<ImageAttachment>,
    ) -> Result<Option<RunSummary>, SendFailure> {
        match (self, run_id) {
            (Self::Local(service), None) => service
                .start_with_images(request, images)
                .map(Some)
                .map_err(SendFailure::rejected),
            (Self::Remote(remote), None) => remote.start_with_images(request, images).map(Some),
            (Self::Local(service), Some(id)) => service
                .run(id)
                .map_err(SendFailure::rejected)?
                .follow_up_with_attachments(
                    mode,
                    Some(request.provider),
                    request.prompt,
                    images,
                    request.local_files,
                    Some(request.options),
                    request.client_message_id,
                )
                .map(|()| None)
                .map_err(SendFailure::rejected),
            (Self::Remote(remote), Some(id)) => remote
                .follow_up(
                    id,
                    mode,
                    Some(request.provider),
                    request.prompt,
                    images,
                    Some(request.options),
                    request.client_message_id,
                )
                .map(|()| None),
        }
    }

    pub fn run_command(
        &self,
        id: &str,
        command: &RunCommand,
    ) -> Result<Option<ComposerDraft>, String> {
        match self {
            Self::Local(service) => {
                let run = service.run(id)?;
                match command {
                    RunCommand::Stop => run.stop(),
                    RunCommand::Approve { approval_id, allow } => {
                        run.approve(approval_id, *allow)?
                    }
                    RunCommand::ApproveOption {
                        approval_id,
                        option_id,
                    } => run.approve_option(approval_id, option_id)?,
                    RunCommand::Answer {
                        question_id,
                        answers,
                    } => run.answer(question_id, answers.clone())?,
                    RunCommand::Steer(message_id) => run.steer_queued(message_id)?,
                    RunCommand::Withdraw(message_id) => {
                        let draft = run.withdraw_queued(message_id, true)?;
                        let selection = draft.options.map(|opts| super::ModelSelection {
                            model: opts.model,
                            reasoning_effort: opts.reasoning_effort,
                            fast_mode: opts.fast_mode,
                        });
                        return Ok(Some(ComposerDraft {
                            text: draft.prompt,
                            images: draft.images,
                            local_files: draft.local_files,
                            startup: Default::default(),
                            withdrawn: true,
                            provider: draft.provider,
                            selection,
                        }));
                    }
                }
            }
            Self::Remote(remote) => match command {
                RunCommand::Stop => remote.stop(id)?,
                RunCommand::Approve { approval_id, allow } => {
                    remote.approve(id, approval_id, *allow)?
                }
                RunCommand::ApproveOption {
                    approval_id,
                    option_id,
                } => remote.approve_option(id, approval_id, option_id)?,
                RunCommand::Answer {
                    question_id,
                    answers,
                } => remote.answer(id, question_id, answers.clone())?,
                RunCommand::Steer(message_id) => remote.steer_queued(id, message_id)?,
                RunCommand::Withdraw(message_id) => {
                    let (text, images, provider, options) = remote.withdraw_queued(id, message_id)?;
                    let selection = options.map(|opts| super::ModelSelection {
                        model: opts.model,
                        reasoning_effort: opts.reasoning_effort,
                        fast_mode: opts.fast_mode,
                    });
                    return Ok(Some(ComposerDraft {
                        text,
                        images,
                        local_files: Vec::new(),
                        startup: Default::default(),
                        withdrawn: true,
                        provider,
                        selection,
                    }));
                }
            },
        }
        Ok(None)
    }
}
