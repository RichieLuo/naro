use std::collections::HashSet;

use super::{ComposerDraft, HistoryError, RemoteClient, RunCommand, SendFailure};
use crate::{
    engine::{
        self, CodexQuotaResetOutcome, ConversationReference, ModelCatalog, Provider, Quota, Transcript, TurnRequest,
        attachments::ImageAttachment, usage::UsageReport, work::AgentDetail,
    },
    service::{
        AttentionRead, CliImportCandidate, CliImportReport, CliImportScanResult,
        ConversationOccurrencesResponse, ConversationPatch, ConversationSearchResponse, ConversationSearchScope, FollowUpRequest,
        NaroConversation, NaroProject, PermissionTarget, ProjectPatch, RunSummary, SendMode,
        Service, SessionAttention, WorkspaceSnapshot, references::ReferenceCandidate,
    },
    web::reference_links::{ReferenceContext, ReferenceLinkRequest},
};

impl WorkspaceSnapshot {
    pub(super) fn retain_cached_archive(
        &mut self,
        projects: &mut Vec<NaroProject>,
        conversations: &mut Vec<NaroConversation>,
    ) {
        let returned_projects: HashSet<_> = self.projects.iter().map(|row| &row.id).collect();
        projects.retain(|row| row.archived && !returned_projects.contains(&row.id));
        self.projects.append(projects);

        let returned_conversations: HashSet<_> = self.conversations.iter().map(|row| &row.id).collect();
        conversations.retain(|row| row.archived && !returned_conversations.contains(&row.id));
        self.conversations.append(conversations);
    }
}

#[derive(Clone)]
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
        match self {
            Self::Local(service) => {
                if !target.conversation_id.is_empty() {
                    service.acknowledge_attention(&target.conversation_id, read)
                } else {
                    service.acknowledge_run_attention(&target.run_id, read)
                }
            }
            Self::Remote(remote) => remote.acknowledge_attention(target, read),
        }
    }

    pub fn workspace_snapshot(&self, include_archived: bool) -> Result<WorkspaceSnapshot, String> {
        match self {
            Self::Local(service) => service.workspace_snapshot(include_archived),
            Self::Remote(remote) => remote.workspace_snapshot(include_archived),
        }
    }

    pub fn reference_candidates(&self) -> Result<Vec<ReferenceCandidate>, String> {
        match self {
            Self::Local(service) => service.reference_candidates(),
            Self::Remote(remote) => remote.reference_candidates(),
        }
    }

    pub fn reference_target(&self, id: &str) -> Result<Option<NaroConversation>, String> {
        match self {
            Self::Local(service) => service.conversation(id),
            Self::Remote(remote) => remote.reference_target(id),
        }
    }

    pub fn reference_context(&self) -> Result<ReferenceContext, String> {
        match self {
            Self::Local(service) => service.reference_context(),
            Self::Remote(remote) => remote.reference_context(),
        }
    }

    pub fn issue_reference_grant(&self, id: &str, destination: &str) -> Result<String, String> {
        match self {
            Self::Local(service) => service.issue_reference_grant(id, destination, None),
            Self::Remote(remote) => remote.issue_reference_grant(id, destination),
        }
    }

    pub fn link_remote_reference(&self, request: ReferenceLinkRequest) -> Result<ConversationReference, String> {
        match self {
            Self::Local(service) => service.link_remote_reference(request, None),
            Self::Remote(remote) => remote.link_remote_reference(request),
        }
    }

    pub fn create_project(
        &self,
        name: &str,
        roots: &[std::path::PathBuf],
    ) -> Result<NaroProject, String> {
        match self {
            Self::Local(service) => service.create_project(name, roots),
            Self::Remote(remote) => remote.create_project(name, roots),
        }
    }

    pub fn update_project(
        &self,
        id: &str,
        patch: &ProjectPatch,
    ) -> Result<NaroProject, String> {
        match self {
            Self::Local(service) => service.update_project(id, patch),
            Self::Remote(remote) => remote.update_project(id, patch),
        }
    }

    pub fn delete_project(&self, id: &str) -> Result<(), String> {
        match self {
            Self::Local(service) => service.delete_project(id),
            Self::Remote(remote) => remote.delete_project(id),
        }
    }

    pub fn update_conversation(
        &self,
        id: &str,
        patch: &ConversationPatch,
    ) -> Result<NaroConversation, String> {
        match self {
            Self::Local(service) => service.update_conversation(id, patch),
            Self::Remote(remote) => remote.update_conversation(id, patch),
        }
    }

    pub fn delete_conversation(&self, id: &str) -> Result<(), String> {
        match self {
            Self::Local(service) => service.delete_conversation(id),
            Self::Remote(remote) => remote.delete_conversation(id),
        }
    }

    pub fn scan_cli_sessions(&self, provider: Provider) -> Result<CliImportScanResult, String> {
        match self {
            Self::Local(service) => service.scan_cli_sessions(provider),
            Self::Remote(_) => Err("仅支持在本机桌面端导入 CLI 会话".into()),
        }
    }

    pub fn import_cli_sessions(
        &self,
        candidates: &[CliImportCandidate],
    ) -> Result<CliImportReport, String> {
        match self {
            Self::Local(service) => Ok(service.import_cli_sessions(candidates)),
            Self::Remote(_) => Err("仅支持在本机桌面端导入 CLI 会话".into()),
        }
    }

    pub fn models(&self, provider: Provider, refresh: bool) -> Result<ModelCatalog, String> {
        match self {
            Self::Local(service) => service.models(provider, refresh),
            Self::Remote(remote) => remote.models(provider, refresh),
        }
    }

    pub fn routing_settings(&self) -> Result<crate::routing::RoutingSettingsPayload, String> {
        match self {
            Self::Local(service) => service.routing_settings(),
            Self::Remote(remote) => remote.routing_settings(),
        }
    }

    pub fn import_routing_group(
        &self,
        json: &str,
    ) -> Result<crate::routing::RoutingGroupImport, String> {
        match self {
            Self::Local(service) => service.import_routing_group(json),
            Self::Remote(remote) => remote.import_routing_group(json),
        }
    }

    pub fn set_active_routing_group(
        &self,
        active_group_id: Option<String>,
    ) -> Result<crate::routing::RoutingSettingsPayload, String> {
        match self {
            Self::Local(service) => Ok(crate::routing::RoutingSettingsPayload {
                config: service.set_active_routing_group(active_group_id)?,
                presets: crate::routing::preset_intents(),
            }),
            Self::Remote(remote) => remote.set_active_routing_group(active_group_id.as_deref()),
        }
    }

    pub fn upsert_routing_group(
        &self,
        group: crate::routing::RoutingGroup,
        custom_intents: Option<Vec<crate::routing::CustomIntent>>,
    ) -> Result<crate::routing::RoutingSettingsPayload, String> {
        match self {
            Self::Local(service) => Ok(crate::routing::RoutingSettingsPayload {
                config: service.upsert_routing_group(group, custom_intents)?,
                presets: crate::routing::preset_intents(),
            }),
            Self::Remote(remote) => {
                remote.upsert_routing_group(&group, custom_intents.as_deref())
            }
        }
    }

    pub fn delete_routing_group(
        &self,
        group_id: &str,
    ) -> Result<crate::routing::RoutingSettingsPayload, String> {
        match self {
            Self::Local(service) => Ok(crate::routing::RoutingSettingsPayload {
                config: service.delete_routing_group(group_id)?,
                presets: crate::routing::preset_intents(),
            }),
            Self::Remote(remote) => remote.delete_routing_group(group_id),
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

    pub fn cached_transcript(&self, id: &str) -> Option<Transcript> {
        match self {
            Self::Local(service) => service.cached_transcript(id),
            Self::Remote(remote) => remote.cached_transcript(id),
        }
    }

    pub fn history(
        &self,
        id: &str,
        refresh: bool,
        since: Option<&str>,
    ) -> Result<(NaroConversation, Option<Transcript>, Option<RunSummary>), HistoryError> {
        match self {
            Self::Local(service) => {
                let conv = service
                    .conversation(id)?
                    .ok_or_else(|| HistoryError::from("找不到该会话".to_owned()))?;
                let transcript = service.transcript(&conv.id, refresh)?;
                let active = service.active_run(&conv.id);
                Ok((conv, Some(transcript), active))
            }
            Self::Remote(remote) => remote.history(id, refresh, since),
        }
    }

    pub fn agent_detail(
        &self,
        conversation_id: &str,
        agent_id: &str,
    ) -> Result<AgentDetail, String> {
        match self {
            Self::Local(service) => service.agent_detail(conversation_id, agent_id),
            Self::Remote(remote) => remote.agent_detail(conversation_id, agent_id),
        }
    }

    pub fn search_conversations(
        &self,
        query: &str,
        scope: ConversationSearchScope,
    ) -> Result<ConversationSearchResponse, String> {
        match self {
            Self::Local(service) => service.search_conversations(query, scope, 50),
            Self::Remote(remote) => remote.search_conversations(query, scope),
        }
    }

    pub fn occurrences(
        &self,
        conversation_id: &str,
        query: &str,
    ) -> Result<ConversationOccurrencesResponse, String> {
        match self {
            Self::Local(service) => service.conversation_occurrences(conversation_id, query),
            Self::Remote(remote) => remote.occurrences(conversation_id, query),
        }
    }

    pub fn submit(
        &self,
        run_id: Option<&str>,
        mode: SendMode,
        request: TurnRequest,
        images: Vec<ImageAttachment>,
    ) -> Result<Option<RunSummary>, SendFailure> {
        let Some(id) = run_id else {
            return match self {
                Self::Local(service) => service.start_with_images(request, images)
                    .map(Some).map_err(SendFailure::rejected),
                Self::Remote(remote) => remote.start_with_images(request, images).map(Some),
            };
        };
        let follow_up = FollowUpRequest {
            mode,
            provider: Some(request.provider),
            prompt: request.prompt,
            options: Some(request.options),
            routing_enabled: request.routing_enabled,
            routing_mode: request.routing_mode,
            routing_group_id: request.routing_group_id,
            client_message_id: request.client_message_id,
            images: Vec::new(),
            conversation_reference_ids: request.conversation_reference_ids,
        };
        match self {
            Self::Local(service) => {
                let run = service.run(id).map_err(SendFailure::rejected)?;
                service.follow_up_with_attachments(&run, follow_up, images, request.local_files, None)
                    .map_err(SendFailure::rejected)?;
            }
            Self::Remote(remote) => remote.follow_up(id, follow_up, images)?,
        }
        Ok(None)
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
                            references: draft.conversation_references,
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
                    let draft = remote.withdraw_queued(id, message_id)?;
                    let selection = draft.options.map(|opts| super::ModelSelection {
                        model: opts.model,
                        reasoning_effort: opts.reasoning_effort,
                        fast_mode: opts.fast_mode,
                    });
                    return Ok(Some(ComposerDraft {
                        text: draft.prompt,
                        images: draft.images,
                        local_files: draft.local_files,
                        references: draft.conversation_references,
                        startup: Default::default(),
                        withdrawn: true,
                        provider: draft.provider,
                        selection,
                    }));
                }
            },
        }
        Ok(None)
    }
}
