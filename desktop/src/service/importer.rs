use super::{NaroConversation, Service};
use crate::engine::{self, Provider, Session, Transcript};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct CliImportCandidate {
    pub provider: Provider,
    pub native_session_id: String,
    pub title: String,
    pub named: bool,
    pub cwd: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
    pub updated_at: i64,
    #[serde(default)]
    pub already_imported: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported_conversation_id: Option<String>,
    #[serde(skip)]
    pub rollout: Option<PathBuf>,
    #[serde(skip)]
    pub native_project_id: Option<String>,
}

impl CliImportCandidate {
    fn to_native_session(&self) -> Session {
        Session {
            provider: self.provider,
            id: self.native_session_id.clone(),
            title: self.title.clone(),
            named: self.named,
            cwd: self.cwd.clone(),
            project_id: self.native_project_id.clone(),
            model: self.model.clone(),
            updated: self.updated_at,
            preview: self.preview.clone(),
            rollout: self.rollout.clone(),
            conversation_id: None,
            active_provider: None,
            linked_providers: Vec::new(),
            bindings: BTreeMap::new(),
            worktree: self.worktree.clone(),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct CliImportScanResult {
    pub provider: Option<Provider>,
    pub candidates: Vec<CliImportCandidate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct CliImportReport {
    pub imported: Vec<NaroConversation>,
    pub skipped: usize,
    pub errors: Vec<String>,
}

impl Service {
    /// On-demand scan of native CLI sessions for Desktop import UI.
    /// Never called on normal startup, sidebar refresh, or remote mobile APIs.
    pub fn scan_cli_sessions(&self, provider: Provider) -> Result<CliImportScanResult, String> {
        let inventory = engine::inventory(provider)?;
        let imported = self.all_imported_bindings(provider)?;
        let mut candidates: Vec<CliImportCandidate> = inventory
            .sessions
            .into_iter()
            .map(|session| {
                let imported_conversation_id = imported.get(&session.id).cloned();
                CliImportCandidate {
                    provider: session.provider,
                    native_session_id: session.id,
                    title: session.title,
                    named: session.named,
                    cwd: session.cwd,
                    model: session.model,
                    preview: session.preview,
                    worktree: session.worktree,
                    updated_at: session.updated,
                    already_imported: imported_conversation_id.is_some(),
                    imported_conversation_id,
                    rollout: session.rollout,
                    native_project_id: session.project_id,
                }
            })
            .collect();
        candidates.sort_by_key(|item| std::cmp::Reverse(item.updated_at));
        Ok(CliImportScanResult {
            provider: Some(provider),
            candidates,
            warning: inventory.warning,
        })
    }

    pub fn import_cli_session(
        &self,
        candidate: &CliImportCandidate,
    ) -> Result<NaroConversation, String> {
        if let Some(existing_id) =
            self.conversation_id_by_binding(candidate.provider, &candidate.native_session_id)?
            && let Some(conv) = self.conversation(&existing_id)?
        {
            return Ok(conv);
        }
        let native = candidate.to_native_session();
        let transcript = match engine::transcript(&native) {
            Ok(transcript) => transcript,
            Err(error) if matches!(candidate.provider, Provider::Grok | Provider::DeepSeek | Provider::Muse) => {
                return Err(error);
            }
            Err(_) => Transcript::default(),
        };
        let model = if matches!(candidate.provider, Provider::Grok | Provider::DeepSeek | Provider::Muse) {
            candidate.model.as_deref().or(transcript.model.as_deref())
        } else {
            candidate.model.as_deref()
        };
        let project = self.ensure_project_for_import(&candidate.cwd, None)?;
        self.import_conversation_with_turns(
            &project.id,
            &candidate.cwd,
            candidate.worktree.as_deref(),
            &candidate.title,
            candidate.named,
            candidate.provider,
            &candidate.native_session_id,
            model,
            candidate.updated_at,
            &transcript,
        )
    }

    pub fn import_cli_sessions(&self, candidates: &[CliImportCandidate]) -> CliImportReport {
        let mut report = CliImportReport::default();
        for candidate in candidates {
            if candidate.already_imported {
                report.skipped += 1;
                continue;
            }
            match self.import_cli_session(candidate) {
                Ok(conv) => report.imported.push(conv),
                Err(error) => report
                    .errors
                    .push(format!("{}：{}", candidate.title, error)),
            }
        }
        report
    }
}
