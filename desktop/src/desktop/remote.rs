use super::{HistoryError, SendFailure};
pub(super) use crate::web::REMOTE_FILE_ACCESS_DENIED;
use crate::{
    engine::{
        CodexQuotaResetOutcome, CollaborationMode, ConversationReference, FollowUpInput, Message, Model, ModelCatalog, ModelOptions,
        PermissionChoice, Provider, QuestionAnswers, Quota, Transcript, TurnRequest,
        attachments::{
            HistoryImage, ImageAttachment, ImageUpload, MAX_IMAGE_SOURCE_BYTES, UserAttachment,
            decode_uploads,
        },
        usage::UsageReport,
        work::{Agent, AgentDetail, Work},
    },
    file_preview::MAX_FILE_BYTES,
    service::{
        Activity, AttentionRead, ConversationOccurrencesResponse, ConversationPatch,
        ConversationSearchResponse, ConversationSearchScope, FollowUpRequest, NaroConversation,
        NaroProject,
        PermissionTarget, ProjectPatch, RunSummary, SessionAttention, Snapshot,
        WorkspaceSnapshot, references::{ReferenceCandidate, ReferenceCandidates},
    },
    web::{self, reference_links::{ReferenceContext, ReferenceLinkRequest}},
};
use reqwest::{
    Method, StatusCode, Url,
    blocking::{Client, RequestBuilder, Response},
    header::{self, HeaderValue},
    redirect::Policy,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, VecDeque},
    io::Read,
    sync::{Arc, Mutex},
    time::Duration,
};

const CONNECTION_ERROR: &str = "无法连接电脑。请确认 Naro 和远程网络仍在运行。";
const RESPONSE_ERROR: &str = "电脑端返回的数据无效，请更新目标电脑上的 Naro。";
const MAX_JSON_BYTES: usize = 24 * 1024 * 1024;

#[derive(Clone)]
pub(super) struct RemoteClient(Arc<Connection>);

#[derive(Deserialize)]
pub(super) struct RemoteActivity {
    #[serde(flatten)]
    pub activity: Activity,
    pub remote_file_access: Option<bool>,
}

struct Connection {
    http: Client,
    address: Url,
    origin: String,
    name: String,
    owned: bool,
    client_id: Option<String>,
    session_token: Option<HeaderValue>,
    cookie: HeaderValue,
    history: Mutex<VecDeque<(String, Transcript)>>,
}

#[derive(Clone, Debug)]
pub(super) struct PendingRemotePairing {
    pub address: Url,
    pub origin: String,
    pub request_id: String,
    pub verification_code: String,
    pub session_token: String,
}

pub(super) enum PairingPollResult {
    Pending(String),
    Approved(RemoteClient),
}

impl RemoteClient {
    #[cfg(any(target_os = "macos", windows))]
    pub(super) fn same_connection(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    #[cfg(any(target_os = "macos", windows))]
    pub(super) fn visualization(&self, key: &str) -> Result<String, String> {
        #[derive(Deserialize)]
        struct Document {
            html: String,
        }
        if !valid_file_key(key) {
            return Err(RESPONSE_ERROR.into());
        }
        let response = send(self.get(&["file-previews", key, "visualization"]))?;
        let bytes = read_bytes(response, 3 * MAX_FILE_BYTES as usize)?;
        let document: Document = serde_json::from_slice(&bytes).map_err(|_| RESPONSE_ERROR)?;
        Ok(document.html)
    }
    pub fn start_pairing(
        invite_text: &str,
        relay_url: &str,
        session_token: &str,
        client_name: &str,
    ) -> Result<PendingRemotePairing, String> {
        let (address, invite_id, invite_secret) = parse_invite_input(invite_text)?;
        if address.origin().ascii_serialization() != web::normalize_relay_url(relay_url)? {
            return Err("请先登录目标电脑所属中继的 Naro 账号。".into());
        }
        Self::start_pairing_with_params(
            address,
            invite_id,
            invite_secret,
            session_token,
            client_name,
        )
    }

    pub fn start_direct_pairing(
        device_url_str: &str,
        session_token: &str,
        client_name: &str,
    ) -> Result<PendingRemotePairing, String> {
        let address = web::device_url(device_url_str)?;
        Self::start_pairing_with_params(
            address,
            String::new(),
            String::new(),
            session_token,
            client_name,
        )
    }

    fn start_pairing_with_params(
        address: Url,
        invite_id: String,
        invite_secret: String,
        session_token: &str,
        client_name: &str,
    ) -> Result<PendingRemotePairing, String> {
        let origin = address.origin().ascii_serialization();
        let http = build_http_client()?;
        let identity = super::account::DesktopClientIdentity::load_or_create()?;

        let ch_resp: ChallengeReply = read_json(send(
            http.post(endpoint(&address, &["pair", "challenge"]))
                .bearer_auth(session_token)
                .header(header::ORIGIN, origin.as_str())
                .json(&json!({
                    "invite_id": invite_id,
                    "invite_secret": invite_secret,
                    "client_name": client_name,
                    "client_type": "desktop",
                    "public_key_alg": "ed25519",
                    "public_key": identity.public_key_b64(),
                })),
        )?)?;

        let sign_msg = web::auth::pairing_sign_message(
            &ch_resp.device_id,
            &invite_id,
            &ch_resp.challenge_nonce,
            identity.public_key_bytes(),
        );
        let signature = identity.sign_b64(&sign_msg);

        let submit_resp: SubmitReply = read_json(send(
            http.post(endpoint(&address, &["pair", "request"]))
                .bearer_auth(session_token)
                .header(header::ORIGIN, origin.as_str())
                .json(&json!({
                    "request_id": ch_resp.request_id,
                    "invite_id": invite_id,
                    "invite_secret": invite_secret,
                    "signature": signature,
                })),
        )?)?;

        Ok(PendingRemotePairing {
            address,
            origin,
            request_id: submit_resp.request_id,
            verification_code: submit_resp.verification_code,
            session_token: session_token.to_owned(),
        })
    }

    pub fn poll_pairing(pending: &PendingRemotePairing) -> Result<PairingPollResult, String> {
        let http = build_http_client()?;
        let identity = super::account::DesktopClientIdentity::load_or_create()?;
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let msg = web::auth::pairing_complete_message(&pending.request_id, ts);
        let signature = identity.sign_b64(&msg);

        let response = send(
            http.post(endpoint(&pending.address, &["pair", "complete"]))
                .bearer_auth(&pending.session_token)
                .header(header::ORIGIN, pending.origin.as_str())
                .json(&json!({
                    "request_id": pending.request_id,
                    "timestamp": ts,
                    "signature": signature,
                })),
        )?;
        let cookie_opt = pairing_cookie(&response, &pending.address).ok();
        let status: PairStatus = read_json(response)?;
        if status.status.as_deref() == Some("pending") {
            return Ok(PairingPollResult::Pending(
                status
                    .verification_code
                    .unwrap_or_else(|| pending.verification_code.clone()),
            ));
        }
        let cookie = cookie_opt.ok_or_else(|| "电脑没有返回授权凭证".to_owned())?;
        Self::finish_connection(
            http,
            pending.address.clone(),
            pending.origin.clone(),
            Some(pending.session_token.as_str()),
            cookie,
            status,
        )
        .map(PairingPollResult::Approved)
    }

    pub fn reconnect_authorized(
        device_url_str: &str,
        session_token: &str,
        client_id: &str,
    ) -> Result<Self, String> {
        let identity = super::account::DesktopClientIdentity::load_or_create()?;
        Self::reconnect_authorized_with_identity(
            device_url_str,
            session_token,
            client_id,
            &identity,
        )
    }

    pub(super) fn reconnect_authorized_with_identity(
        device_url_str: &str,
        session_token: &str,
        client_id: &str,
        identity: &super::account::DesktopClientIdentity,
    ) -> Result<Self, String> {
        let address = web::device_url(device_url_str)?;
        let origin = address.origin().ascii_serialization();
        let http = build_http_client()?;

        let ch_resp: RenewChallengeReply = read_json(send(
            http.post(endpoint(&address, &["auth", "renew", "challenge"]))
                .bearer_auth(session_token)
                .header(header::ORIGIN, origin.as_str())
                .json(&json!({"client_id": client_id})),
        )?)?;

        let device_id = address
            .path()
            .strip_prefix("/devices/")
            .and_then(|rest| rest.strip_suffix('/'))
            .unwrap_or_default();
        let msg = web::auth::renew_sign_message(device_id, client_id, &ch_resp.challenge_nonce);
        let signature = identity.sign_b64(&msg);

        let response = send(
            http.post(endpoint(&address, &["auth", "renew"]))
                .bearer_auth(session_token)
                .header(header::ORIGIN, origin.as_str())
                .json(&json!({
                    "client_id": client_id,
                    "challenge_id": ch_resp.challenge_id,
                    "signature": signature,
                })),
        )?;
        let cookie = pairing_cookie(&response, &address)?;
        let mut status: PairStatus = read_json(response)?;
        if !status.paired {
            return Err("无法续期设备授权，请重新配对".into());
        }
        status.client_id = Some(client_id.to_owned());
        Self::finish_connection(http, address, origin, Some(session_token), cookie, status)
    }

    fn finish_connection(
        http: Client,
        address: Url,
        origin: String,
        session_token: Option<&str>,
        cookie: HeaderValue,
        status: PairStatus,
    ) -> Result<Self, String> {
        let auth_header = session_token
            .filter(|t| !t.is_empty())
            .map(|t| {
                let mut val = HeaderValue::from_str(&format!("Bearer {t}"))
                    .map_err(|_| "登录凭证格式无效".to_owned())?;
                val.set_sensitive(true);
                Ok::<_, String>(val)
            })
            .transpose()?;

        let access = if status.status.as_deref() == Some("approved") && status.owned.is_some() {
            // The relay just delivered the approval and scoped cookie. Save the
            // pairing even if the host disconnects before the next request.
            status.clone()
        } else {
            let mut request = http
                .get(endpoint(&address, &["access"]))
                .header(header::COOKIE, cookie.clone());
            if let Some(auth) = &auth_header {
                request = request.header(header::AUTHORIZATION, auth.clone());
            }
            read_json(send(request)?)?
        };
        if !access.paired {
            return Err("电脑没有完成授权".into());
        }
        if access.online == Some(false) {
            return Err("电脑未连接。请打开 Naro。".into());
        }
        let name = access
            .name
            .into_iter()
            .chain(status.name)
            .map(|name| {
                name.trim()
                    .chars()
                    .filter(|ch| !ch.is_control())
                    .take(80)
                    .collect::<String>()
            })
            .find(|name| !name.is_empty())
            .unwrap_or_else(|| address.host_str().unwrap_or_default().to_owned());
        Ok(Self(Arc::new(Connection {
            http,
            address,
            origin,
            name,
            owned: access.owned.or(status.owned).unwrap_or(true),
            client_id: status.client_id,
            session_token: auth_header,
            cookie,
            history: Mutex::default(),
        })))
    }

    pub fn name(&self) -> &str {
        &self.0.name
    }

    pub fn address(&self) -> &str {
        self.0.address.as_str()
    }

    pub fn owned(&self) -> bool {
        self.0.owned
    }

    pub fn client_id(&self) -> Option<&str> {
        self.0.client_id.as_deref()
    }

    // Keep cached catalogs bound to both the device route and this authenticated pairing.
    // Only one-way fingerprints leave the client; never persist the pairing cookie itself.
    pub(super) fn model_catalog_scope(&self) -> super::ModelCatalogScope {
        super::ModelCatalogScope::remote(self.address(), self.0.cookie.as_bytes())
    }

    pub(super) fn usage_scope(&self) -> super::ModelCatalogScope {
        // Renewal changes the expiry, nonce and signature. The authenticated client
        // ID and revocation epoch still identify the same pairing across launches.
        let cookie = self.0.cookie.as_bytes();
        let pairing = if cookie.starts_with(b"naro_device_v2=v2.") {
            cookie.rsplitn(4, |&byte| byte == b'.').nth(3).unwrap_or(cookie)
        } else {
            cookie
        };
        super::ModelCatalogScope::remote(self.address(), pairing)
    }

    pub fn workspace_snapshot(&self, include_archived: bool) -> Result<WorkspaceSnapshot, String> {
        read_json(send_with_access_status(
            self.get(&["workspace"])
                .query(&[("archived", include_archived)]),
        )?)
    }

    pub fn reference_candidates(&self) -> Result<Vec<ReferenceCandidate>, String> {
        let response = self.get(&["conversation-references"]).send()
            .map_err(|_| CONNECTION_ERROR.to_owned())?;
        if response.status() == StatusCode::NOT_FOUND {
            return Err("电脑端版本暂不支持引用会话。".into());
        }
        let candidates: ReferenceCandidates = read_json(check_response(response)?)?;
        Ok(candidates.items)
    }

    pub fn reference_target(&self, id: &str) -> Result<Option<NaroConversation>, String> {
        let response = self.get(&["conversation-references", id]).send()
            .map_err(|_| CONNECTION_ERROR.to_owned())?;
        if matches!(response.status(), StatusCode::NOT_FOUND | StatusCode::GONE) {
            return Ok(None);
        }
        read_json(check_response(response)?).map(Some)
    }

    pub fn reference_context(&self) -> Result<ReferenceContext, String> {
        read_json(send_with_access_status(self.get(&["conversation-references", "context"]))?)
    }

    pub fn issue_reference_grant(&self, id: &str, destination: &str) -> Result<String, String> {
        #[derive(Deserialize)]
        struct Grant {
            grant: String,
        }
        let response = self.post(
            &["conversation-references", id, "grant"],
            &json!({"destination_device_id": destination}),
        )?;
        Ok(read_json::<Grant>(response)?.grant)
    }

    pub fn link_remote_reference(&self, request: ReferenceLinkRequest) -> Result<ConversationReference, String> {
        read_json(self.post(&["conversation-references", "link"], &request)?)
    }

    pub fn create_project(
        &self,
        name: &str,
        roots: &[std::path::PathBuf],
    ) -> Result<NaroProject, String> {
        read_json(self.post(
            &["projects"],
            &json!({"name": name, "roots": roots}),
        )?)
    }

    pub fn update_project(
        &self,
        id: &str,
        patch: &ProjectPatch,
    ) -> Result<NaroProject, String> {
        let req = self
            .request(Method::PATCH, &["projects", id])
            .header(header::ORIGIN, self.0.origin.as_str())
            .json(patch);
        read_json(send(req)?)
    }

    pub fn delete_project(&self, id: &str) -> Result<(), String> {
        let req = self
            .request(Method::DELETE, &["projects", id])
            .header(header::ORIGIN, self.0.origin.as_str());
        send(req)?;
        Ok(())
    }

    pub fn update_conversation(
        &self,
        id: &str,
        patch: &ConversationPatch,
    ) -> Result<NaroConversation, String> {
        let req = self
            .request(Method::PATCH, &["conversations", id])
            .header(header::ORIGIN, self.0.origin.as_str())
            .json(patch);
        read_json(send(req)?)
    }

    pub(super) fn task_share_request(
        &self,
        id: &str,
        action: Option<crate::web::task_share::ShareAction>,
    ) -> Result<crate::web::task_share::ShareSettings, String> {
        let path = ["conversations", id, "share"];
        let request = match action {
            Some(action) => self.request(Method::POST, &path)
                .header(header::ORIGIN, self.0.origin.as_str()).json(&action),
            None => self.get(&path),
        };
        read_json(send(request)?)
    }

    pub fn delete_conversation(&self, id: &str) -> Result<(), String> {
        let req = self
            .request(Method::DELETE, &["conversations", id])
            .header(header::ORIGIN, self.0.origin.as_str());
        send(req)?;
        Ok(())
    }

    pub fn models(&self, provider: Provider, force: bool) -> Result<ModelCatalog, String> {
        let wire: CatalogResponse = read_json(send(
            self.get(&["models", provider_name(provider)])
                .query(&[("settings", true), ("refresh", force)]),
        )?)?;
        Ok(match wire {
            CatalogResponse::Catalog(catalog) => catalog.into(),
            CatalogResponse::Models(models) => ModelCatalog {
                models,
                ..ModelCatalog::default()
            },
        })
    }

    // Orchestration uses the same authenticated route, origin, response bounds and privacy
    // errors as the ordinary remote workspace. No local credentials cross this connection.
    pub(super) fn collaboration_get<T: DeserializeOwned>(
        &self,
        path: &[&str],
    ) -> Result<T, String> {
        read_json(send_with_access_status(self.get(path))?)
    }

    pub(super) fn collaboration_post<T: DeserializeOwned>(
        &self,
        path: &[&str],
        body: &Value,
    ) -> Result<T, String> {
        read_json(send_with_access_status(self.post_request(path, body))?)
    }

    pub fn quota(&self, provider: Provider) -> Result<Quota, String> {
        read_json(send_with_access_status(self.get(&["quotas", provider_name(provider)]))?)
    }

    pub fn token_usage(&self) -> Result<UsageReport, String> {
        read_json(send_with_access_status(self.get(&["usage"]))?)
    }

    pub fn git_status(&self, cwd: &std::path::Path) -> Result<crate::git::GitStatus, String> {
        read_json(send(
            self.get(&["git", "status"])
                .query(&[("cwd", cwd.to_string_lossy().as_ref())]),
        )?)
    }

    pub fn git_diff(
        &self,
        cwd: &std::path::Path,
        request: &crate::git::GitDiffRequest,
    ) -> Result<crate::git::GitDiff, String> {
        let scope = match request.scope {
            crate::git::GitDiffScope::Staged => "staged",
            crate::git::GitDiffScope::Unstaged => "unstaged",
            crate::git::GitDiffScope::Untracked => "untracked",
            crate::git::GitDiffScope::Commit => "commit",
            crate::git::GitDiffScope::Conflict => "conflict",
        };
        let mut builder = self
            .get(&["git", "diff"])
            .query(&[("cwd", cwd.to_string_lossy().as_ref()), ("scope", scope)]);
        if let Some(path) = request.path.as_deref() {
            builder = builder.query(&[("path", path)]);
        }
        if let Some(commit) = request.commit.as_deref() {
            builder = builder.query(&[("commit", commit)]);
        }
        if request.full_context {
            builder = builder.query(&[("full_context", "true")]);
        }
        read_json(send(builder)?)
    }

    pub fn git_action(
        &self,
        cwd: &std::path::Path,
        action: &crate::git::GitAction,
    ) -> Result<crate::git::GitActionResult, String> {
        #[derive(Serialize)]
        struct Body<'a> {
            cwd: String,
            #[serde(flatten)]
            action: &'a crate::git::GitAction,
        }
        let body = Body {
            cwd: cwd.to_string_lossy().into_owned(),
            action,
        };
        let mut req = self
            .request(Method::POST, &["git", "action"])
            .header(header::ORIGIN, self.0.origin.as_str())
            .json(&body);
        if matches!(
            action,
            crate::git::GitAction::Fetch
                | crate::git::GitAction::Pull
                | crate::git::GitAction::Push
        ) {
            req = req.timeout(Duration::from_secs(65));
        }
        read_json(send(req)?)
    }

    pub fn git_generate_commit_message(
        &self,
        cwd: &std::path::Path,
        amend: bool,
        provider: Option<Provider>,
        model: Option<&str>,
        language: Option<&str>,
    ) -> Result<String, String> {
        #[derive(Deserialize)]
        struct Reply {
            message: String,
        }
        let body = json!({
            "cwd": cwd.to_string_lossy(),
            "amend": amend,
            "provider": provider,
            "model": model,
            "language": language,
        });
        let req = self
            .request(Method::POST, &["git", "commit-message"])
            .header(header::ORIGIN, self.0.origin.as_str())
            .timeout(Duration::from_secs(45))
            .json(&body);
        let reply: Reply = read_json(send(req)?)?;
        Ok(reply.message)
    }

    pub fn reset_codex_quota(&self, id: uuid::Uuid) -> Result<CodexQuotaResetOutcome, String> {
        let result: QuotaReset = read_json(self.post(
            &["quotas", "codex", "reset"],
            &json!({"idempotency_key": id.to_string()}),
        )?)?;
        Ok(result.outcome)
    }

    pub fn permission_mode(
        &self,
        provider: Provider,
        target: &PermissionTarget,
    ) -> Result<Option<String>, String> {
        read_json(send(
            self.get(&["permissions", provider_name(provider)])
                .query(target),
        )?)
    }

    pub fn save_permission_mode(
        &self,
        provider: Provider,
        target: &PermissionTarget,
        mode: Option<&str>,
    ) -> Result<(), String> {
        self.post(
            &["permissions", provider_name(provider)],
            &json!({"conversation_id": target.conversation_id, "run_id": target.run_id, "permission_mode": mode}),
        )?;
        Ok(())
    }

    pub fn cached_transcript(&self, id: &str) -> Option<Transcript> {
        let mut entries = self.0.history.lock().unwrap();
        let index = entries.iter().position(|(key, _)| key == id)?;
        let entry = entries.remove(index)?;
        let transcript = entry.1.clone();
        entries.push_back(entry);
        Some(transcript)
    }

    pub fn remember_history(&self, id: &str, transcript: &Transcript) {
        let mut entries = self.0.history.lock().unwrap();
        entries.retain(|(key, _)| key != id);
        entries.push_back((id.to_owned(), transcript.clone()));
        if entries.len() > 16 {
            entries.pop_front();
        }
    }

    pub fn forget_history(&self, id: &str) {
        self.0
            .history
            .lock()
            .unwrap()
            .retain(|(key, _)| key != id);
    }

    pub fn history(
        &self,
        id: &str,
        refresh: bool,
        since: Option<&str>,
    ) -> Result<(NaroConversation, Option<Transcript>, Option<RunSummary>), HistoryError> {
        let mut request = self
            .get(&["conversations", id])
            .query(&[("refresh", refresh)]);
        if !refresh && let Some(since) = since {
            request = request.query(&[("since", since)]);
        }
        let response = request.send().map_err(|_| CONNECTION_ERROR.to_owned())?;
        let status = response.status();
        let response = check_response(response).map_err(|message| {
            let mut error = HistoryError::from(message);
            if status == StatusCode::UNAUTHORIZED {
                self.0.history.lock().unwrap().clear();
            }
            error.discard_cached |= matches!(
                status,
                StatusCode::UNAUTHORIZED | StatusCode::NOT_FOUND | StatusCode::GONE
            );
            error
        })?;
        let history: History = read_json(response)?;
        let transcript = history
            .transcript
            .filter(|report| {
                history.active.is_none()
                    || !report.messages.is_empty()
                    || report.revision.is_some()
                    || report.warning.is_some()
            })
            .map(Transcript::from);
        Ok((history.conversation, transcript, history.active))
    }

    pub fn agent_detail(
        &self,
        conversation_id: &str,
        agent_id: &str,
    ) -> Result<AgentDetail, String> {
        read_json(send(self.get(&[
            "conversations",
            conversation_id,
            "agents",
            agent_id,
        ]))?)
    }

    pub fn search_conversations(
        &self,
        query: &str,
        scope: ConversationSearchScope,
    ) -> Result<ConversationSearchResponse, String> {
        read_json(send(
            self.get(&["conversations", "search"])
                .query(&[("q", query)])
                .query(&[
                    ("archived", scope != ConversationSearchScope::Active),
                    ("archived_only", scope == ConversationSearchScope::Archived),
                ]),
        )?)
    }

    pub fn occurrences(
        &self,
        conversation_id: &str,
        query: &str,
    ) -> Result<ConversationOccurrencesResponse, String> {
        read_json(send(
            self.get(&["conversations", conversation_id, "occurrences"])
                .query(&[("q", query)]),
        )?)
    }

    pub fn activity(&self) -> Result<RemoteActivity, String> {
        read_json(send(self.get(&["activity"]))?)
    }

    pub fn acknowledge_attention(
        &self,
        target: &SessionAttention,
        read: &AttentionRead,
    ) -> Result<(), String> {
        if !target.conversation_id.is_empty() {
            self.post(&["conversations", &target.conversation_id, "attention"], read)?;
        } else {
            self.post(&["runs", &target.run_id, "attention"], read)?;
        }
        Ok(())
    }

    pub fn snapshot(&self, id: &str) -> Result<Option<Snapshot>, String> {
        let response = self
            .get(&["runs", id])
            .send()
            .map_err(|_| CONNECTION_ERROR)?;
        if response.status() == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let bytes = read_bytes(check_response(response)?, MAX_JSON_BYTES)?;
        let result: LiveSnapshot = serde_json::from_slice(&bytes)
            // Older hosts emitted active_provider twice. Parsing to a Value
            // normalizes those objects before decoding the typed snapshot.
            .or_else(|_| serde_json::from_value(serde_json::from_slice(&bytes)?))
            .map_err(|_| RESPONSE_ERROR.to_owned())?;
        Ok(Some(result.into()))
    }

    pub fn routing_settings(&self) -> Result<crate::routing::RoutingSettingsPayload, String> {
        read_json(send(self.get(&["routing"]))?)
    }

    pub fn import_routing_group(
        &self,
        json: &str,
    ) -> Result<crate::routing::RoutingGroupImport, String> {
        read_json(self.post(&["routing", "import"], &json)?)
    }

    pub fn save_routing_config(
        &self,
        config: &crate::routing::RoutingConfig,
    ) -> Result<crate::routing::RoutingSettingsPayload, String> {
        read_json(self.post(&["routing"], config)?)
    }

    pub fn set_active_routing_group(
        &self,
        active_group_id: Option<&str>,
    ) -> Result<crate::routing::RoutingSettingsPayload, String> {
        let req = self
            .request(Method::PATCH, &["routing", "global"])
            .header(header::ORIGIN, self.0.origin.as_str())
            .json(&json!({ "active_group_id": active_group_id }));
        read_json(send(req)?)
    }

    pub fn upsert_routing_group(
        &self,
        group: &crate::routing::RoutingGroup,
        custom_intents: Option<&[crate::routing::CustomIntent]>,
    ) -> Result<crate::routing::RoutingSettingsPayload, String> {
        let req = self
            .request(Method::PUT, &["routing", "groups", &group.id])
            .header(header::ORIGIN, self.0.origin.as_str())
            .json(&json!({ "group": group, "custom_intents": custom_intents }));
        read_json(send(req)?)
    }

    pub fn delete_routing_group(
        &self,
        group_id: &str,
    ) -> Result<crate::routing::RoutingSettingsPayload, String> {
        let req = self
            .request(Method::DELETE, &["routing", "groups", group_id])
            .header(header::ORIGIN, self.0.origin.as_str());
        read_json(send(req)?)
    }

    pub fn start_with_images(
        &self,
        mut request: TurnRequest,
        images: Vec<ImageAttachment>,
    ) -> Result<RunSummary, SendFailure> {
        request.images = image_uploads(images);
        read_json(self.post_message(&["runs"], &request, !request.images.is_empty())?)
            .map_err(SendFailure::unconfirmed)
    }

    pub fn follow_up(
        &self,
        id: &str,
        mut request: FollowUpRequest,
        images: Vec<ImageAttachment>,
    ) -> Result<(), SendFailure> {
        request.images = image_uploads(images);
        self.post_message(
            &["runs", id, "messages"],
            &request,
            !request.images.is_empty(),
        )?;
        Ok(())
    }

    pub fn stop(&self, id: &str) -> Result<(), String> {
        self.post(&["runs", id, "stop"], &json!({}))?;
        Ok(())
    }

    pub fn approve(&self, id: &str, approval_id: &str, allow: bool) -> Result<(), String> {
        self.post(
            &["runs", id, "approval"],
            &json!({"approval_id": approval_id, "allow": allow}),
        )?;
        Ok(())
    }

    pub fn approve_option(
        &self,
        id: &str,
        approval_id: &str,
        option_id: &str,
    ) -> Result<(), String> {
        self.post(
            &["runs", id, "approval"],
            &json!({"approval_id": approval_id, "option_id": option_id}),
        )?;
        Ok(())
    }

    pub fn answer(
        &self,
        id: &str,
        question_id: &str,
        answers: QuestionAnswers,
    ) -> Result<(), String> {
        self.post(
            &["runs", id, "answer"],
            &json!({"question_id": question_id, "answers": answers}),
        )?;
        Ok(())
    }

    pub fn steer_queued(&self, id: &str, message_id: &str) -> Result<(), String> {
        self.post(&["runs", id, "messages", message_id, "steer"], &json!({}))?;
        Ok(())
    }

    pub fn withdraw_queued(
        &self,
        id: &str,
        message_id: &str,
    ) -> Result<FollowUpInput, String> {
        let draft: WithdrawnMessage = read_json(self.post(
            &["runs", id, "messages", message_id, "withdraw"],
            &json!({}),
        )?)?;
        let uploads = draft
            .images
            .into_iter()
            .map(|image| ImageUpload {
                name: "image.png".into(),
                data: image.data,
                display_name: Some(image.name),
            })
            .collect();
        let images = decode_uploads(uploads).map_err(|error| error.to_string())?;
        Ok(FollowUpInput {
            id: message_id.to_owned(),
            prompt: draft.prompt,
            images,
            local_files: Vec::new(),
            conversation_references: draft.conversation_references,
            provider: draft.provider,
            options: draft.options,
        })
    }

    pub fn image(&self, run_id: &str, index: usize) -> Result<Vec<u8>, String> {
        self.image_bytes(&["runs", run_id, "images", &index.to_string()])
    }

    pub fn preview(&self, key: &str) -> Result<Vec<u8>, String> {
        if !valid_preview_key(key) {
            return Err(RESPONSE_ERROR.into());
        }
        self.image_bytes(&["previews", key])
    }

    pub(super) fn file_preview(&self, key: &str) -> Result<RemoteFilePreview, String> {
        if !valid_file_key(key) {
            return Err(RESPONSE_ERROR.into());
        }
        let mut file: RemoteFilePreview = read_json(send(self.get(&["file-previews", key]))?)?;
        if file.text.len() as u64 > MAX_FILE_BYTES {
            return Err("文件超过 2 MiB，暂不支持在应用内预览。".into());
        }
        retain_file_links(&mut file.file_links);
        Ok(file)
    }

    fn image_bytes(&self, path: &[&str]) -> Result<Vec<u8>, String> {
        let response = send(self.get(path))?;
        if response
            .headers()
            .get(header::CONTENT_TYPE)
            .is_none_or(|value| value != "image/png")
        {
            return Err(RESPONSE_ERROR.into());
        }
        read_bytes(response, MAX_IMAGE_SOURCE_BYTES)
    }

    fn get(&self, path: &[&str]) -> RequestBuilder {
        self.request(Method::GET, path)
    }

    fn post(&self, path: &[&str], body: &impl Serialize) -> Result<Response, String> {
        send(self.post_request(path, body))
    }

    fn post_message(
        &self,
        path: &[&str],
        body: &impl Serialize,
        has_images: bool,
    ) -> Result<Response, SendFailure> {
        let mut request = self.post_request(path, body);
        if has_images {
            request = request.timeout(Duration::from_secs(260));
        }
        let response = request
            .send()
            .map_err(|_| SendFailure::unconfirmed(CONNECTION_ERROR.into()))?;
        let rejected = response.status().is_client_error();
        check_response(response).map_err(|detail| {
            if rejected {
                SendFailure::rejected(detail)
            } else {
                SendFailure::unconfirmed(detail)
            }
        })
    }

    fn post_request(&self, path: &[&str], body: &impl Serialize) -> RequestBuilder {
        self.request(Method::POST, path)
            .header(header::ORIGIN, self.0.origin.as_str())
            .json(body)
    }

    fn request(&self, method: Method, path: &[&str]) -> RequestBuilder {
        let mut req = self
            .0
            .http
            .request(method, endpoint(&self.0.address, path))
            .header(header::COOKIE, self.0.cookie.clone());
        if let Some(auth) = &self.0.session_token {
            req = req.header(header::AUTHORIZATION, auth.clone());
        }
        req
    }
}

fn build_http_client() -> Result<Client, String> {
    Client::builder()
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(36))
        .redirect(Policy::none())
        .build()
        .map_err(|_| CONNECTION_ERROR.to_owned())
}

pub(super) fn parse_invite_input(input: &str) -> Result<(Url, String, String), String> {
    let input = input.trim();
    let invalid = "请粘贴目标电脑「添加设备」生成的完整邀请链接";
    let mut url = Url::parse(input).map_err(|_| invalid)?;
    if input.chars().any(char::is_control) {
        return Err(invalid.into());
    }
    #[cfg(not(test))]
    if url.scheme() != "https" {
        return Err(invalid.into());
    }
    let fragment = url.fragment().ok_or(invalid)?;
    let token = fragment.strip_prefix("invite=").ok_or(invalid)?;
    let parts: Vec<&str> = token.split('.').collect();
    if parts.len() != 3 || parts[0] != "v2" || parts[1].len() != 32 || parts[2].len() < 32 {
        return Err(invalid.into());
    }
    let invite_id = parts[1].to_owned();
    let invite_secret = parts[2].to_owned();
    url.set_fragment(None);
    if url.path().starts_with("/devices/") && !url.path().ends_with('/') {
        url.path_segments_mut().map_err(|_| invalid)?.push("");
    }
    let url = web::device_url(url.as_str())?;
    Ok((url, invite_id, invite_secret))
}

fn endpoint(address: &Url, path: &[&str]) -> Url {
    let mut url = address.clone();
    url.path_segments_mut()
        .expect("device URLs have path segments")
        .pop_if_empty()
        .push("api")
        .extend(path.iter().copied());
    url
}

fn pairing_cookie(response: &Response, address: &Url) -> Result<HeaderValue, String> {
    let allowed_names: &[&str] = if address.path() == "/" {
        &["narolink_v2", "narolink"]
    } else {
        &["naro_device_v2"]
    };
    for raw in response.headers().get_all(header::SET_COOKIE) {
        let Ok(raw) = raw.to_str() else { continue };
        let Some((pair, attributes)) = raw.split_once(';') else {
            continue;
        };
        let Some((name, value)) = pair.trim().split_once('=') else {
            continue;
        };
        let mut scope = None;
        let mut secure = false;
        for attribute in attributes.split(';').map(str::trim) {
            if let Some((key, value)) = attribute.split_once('=')
                && key.eq_ignore_ascii_case("path")
            {
                scope = Some(value);
            }
            secure |= attribute.eq_ignore_ascii_case("secure");
        }
        if allowed_names.contains(&name)
            && scope == Some(address.path())
            && (address.scheme() != "https" || secure)
            && !value.is_empty()
            && value.len() <= 512
            && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
            && let Ok(mut cookie) = HeaderValue::from_str(pair.trim())
        {
            cookie.set_sensitive(true);
            return Ok(cookie);
        }
    }
    Err("电脑没有完成授权".into())
}

fn provider_name(provider: Provider) -> &'static str {
    match provider {
        Provider::Codex => "codex",
        Provider::Claude => "claude",
        Provider::Antigravity => "antigravity",
        Provider::Grok => "grok",
        Provider::DeepSeek => "deepseek",
        Provider::Muse => "muse",
    }
}

fn send(request: RequestBuilder) -> Result<Response, String> {
    check_response(request.send().map_err(|_| CONNECTION_ERROR)?)
}

fn send_with_access_status(request: RequestBuilder) -> Result<Response, String> {
    let response = request.send().map_err(|_| CONNECTION_ERROR)?;
    let status = response.status();
    check_response(response).map_err(|error| {
        if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
            format!("{} · {error}", status.as_u16())
        } else {
            error
        }
    })
}

fn check_response(response: Response) -> Result<Response, String> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let reason: Option<ErrorResponse> = read_bytes(response, 8192)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    let code = reason.as_ref().and_then(|reason| reason.code.as_deref());
    match (status, code) {
        (StatusCode::FORBIDDEN, Some(web::REMOTE_FILE_ACCESS_DISABLED_CODE)) => {
            return Err(REMOTE_FILE_ACCESS_DENIED.into());
        }
        (StatusCode::FORBIDDEN, Some(web::REMOTE_GIT_ACCESS_DISABLED_CODE)) => {
            return Err(web::REMOTE_GIT_ACCESS_DENIED.into());
        }
        _ => {}
    }
    Err(reason
        .map(|reason| reason.error)
        .filter(|reason| !reason.trim().is_empty())
        .unwrap_or_else(|| match status {
            StatusCode::UNAUTHORIZED => "先和电脑配对".into(),
            StatusCode::SERVICE_UNAVAILABLE => "电脑未连接。请打开 Naro。".into(),
            _ => format!("电脑端返回错误（{}）", status.as_u16()),
        }))
}

fn read_json<T: DeserializeOwned>(response: Response) -> Result<T, String> {
    let bytes = read_bytes(response, MAX_JSON_BYTES)?;
    serde_json::from_slice(&bytes).map_err(|_| RESPONSE_ERROR.into())
}

fn read_bytes(response: Response, limit: usize) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    response
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| CONNECTION_ERROR)?;
    if bytes.len() > limit {
        return Err("传输内容过大".into());
    }
    Ok(bytes)
}

fn image_uploads(images: Vec<ImageAttachment>) -> Vec<ImageUpload> {
    images
        .into_iter()
        .map(|image| ImageUpload {
            name: "image.png".into(),
            data: image.base64(),
            display_name: Some(image.name().to_owned()),
        })
        .collect()
}

fn valid_preview_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 128
        && key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

fn valid_file_key(key: &str) -> bool {
    key.len() == 64
        && key
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

pub(super) fn image_link_key(link: &str) -> Option<&str> {
    link.strip_prefix("/api/previews/")
        .filter(|key| valid_file_key(key))
}

fn retain_file_links(links: &mut BTreeMap<String, String>) {
    links.retain(|target, key| {
        !target.is_empty()
            && target.len() <= 4096
            && !target.chars().any(char::is_control)
            && (valid_file_key(key) || image_link_key(key).is_some())
    });
}

#[derive(Deserialize)]
pub(super) struct RemoteFilePreview {
    pub(super) name: String,
    pub(super) text: String,
    #[serde(default)]
    pub(super) file_links: BTreeMap<String, String>,
}

#[derive(Clone, Deserialize)]
struct PairStatus {
    #[serde(default)]
    paired: bool,
    online: Option<bool>,
    name: Option<String>,
    owned: Option<bool>,
    status: Option<String>,
    verification_code: Option<String>,
    client_id: Option<String>,
}

#[derive(Deserialize)]
struct ChallengeReply {
    request_id: String,
    challenge_nonce: String,
    device_id: String,
}

#[derive(Deserialize)]
struct SubmitReply {
    request_id: String,
    verification_code: String,
}

#[derive(Deserialize)]
struct RenewChallengeReply {
    challenge_id: String,
    challenge_nonce: String,
}

#[derive(Deserialize)]
struct ErrorResponse {
    #[serde(default)]
    error: String,
    code: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum CatalogResponse {
    Catalog(Catalog),
    Models(Vec<Model>),
}

#[derive(Deserialize)]
struct Catalog {
    models: Vec<Model>,
    default_model: Option<String>,
    #[serde(default)]
    permission_modes: Vec<PermissionChoice>,
    default_permission_mode: Option<String>,
    #[serde(default)]
    collaboration_modes: Vec<CollaborationMode>,
}

pub(super) fn decode_model_catalog(json: &str) -> Result<ModelCatalog, serde_json::Error> {
    serde_json::from_str::<Catalog>(json).map(ModelCatalog::from)
}

impl From<Catalog> for ModelCatalog {
    fn from(catalog: Catalog) -> Self {
        Self {
            models: catalog.models,
            default_model: catalog.default_model,
            permission_modes: catalog.permission_modes,
            default_permission_mode: match catalog.default_permission_mode.as_deref() {
                Some("request-approval") => Some("request-approval"),
                Some("manual") => Some("manual"),
                _ => None,
            },
            collaboration_modes: catalog.collaboration_modes,
        }
    }
}

#[derive(Deserialize)]
struct QuotaReset {
    outcome: CodexQuotaResetOutcome,
}

#[derive(Deserialize)]
struct History {
    conversation: NaroConversation,
    transcript: Option<RemoteTranscript>,
    active: Option<RunSummary>,
}

#[derive(Deserialize)]
struct RemoteTranscript {
    messages: Vec<RemoteMessage>,
    #[serde(default)]
    agents: Option<Vec<Agent>>,
    model: Option<String>,
    reasoning_effort: Option<String>,
    warning: Option<String>,
    revision: Option<String>,
}

#[derive(Deserialize)]
struct RemoteMessage {
    #[serde(flatten)]
    message: Message,
    #[serde(default)]
    attachments: Vec<AttachmentPreview>,
    rendered: Option<RenderedReply>,
}

#[derive(Deserialize)]
struct AttachmentPreview {
    name: String,
    url: Option<String>,
}

impl From<AttachmentPreview> for UserAttachment {
    fn from(attachment: AttachmentPreview) -> Self {
        Self {
            name: attachment.name,
            image: attachment
                .url
                .as_deref()
                .and_then(|url| url.strip_prefix("/api/previews/"))
                .filter(|key| valid_preview_key(key))
                .map(|key| HistoryImage::Remote(key.to_owned())),
        }
    }
}

#[derive(Deserialize)]
struct RenderedReply {
    #[serde(default)]
    previews: Vec<AttachmentPreview>,
    #[serde(default)]
    file_links: BTreeMap<String, String>,
}

impl RenderedReply {
    fn apply_to_work(mut self, work: &mut Work) {
        work.remote_previews = self
            .previews
            .into_iter()
            .map(UserAttachment::from)
            .filter(|attachment| attachment.image.is_some())
            .collect();
        retain_file_links(&mut self.file_links);
        work.remote_file_links = self.file_links;
    }
}

impl From<RemoteTranscript> for Transcript {
    fn from(history: RemoteTranscript) -> Self {
        let messages = history
            .messages
            .into_iter()
            .map(|entry| {
                let mut message = entry.message;
                message.attachments = entry
                    .attachments
                    .into_iter()
                    .map(UserAttachment::from)
                    .collect();
                if let Some(rendered) = entry.rendered {
                    rendered.apply_to_work(&mut message.work);
                }
                message
            })
            .collect();
        Self {
            messages,
            agents: history.agents,
            model: history.model,
            reasoning_effort: history.reasoning_effort,
            warning: history.warning,
            revision: history.revision,
        }
    }
}

#[derive(Deserialize)]
struct LiveSnapshot {
    #[serde(flatten)]
    snapshot: Snapshot,
    #[serde(default)]
    replies: Vec<LiveReply>,
}

#[derive(Deserialize)]
struct LiveReply {
    after: Option<String>,
    work: Work,
    rendered: Option<RenderedReply>,
    #[serde(default)]
    provider: Option<Provider>,
    #[serde(default)]
    model: Option<String>,
}

impl From<LiveSnapshot> for Snapshot {
    fn from(live: LiveSnapshot) -> Self {
        let mut snapshot = live.snapshot;
        for reply in live.replies {
            let mut work = reply.work;
            if let Some(rendered) = reply.rendered {
                rendered.apply_to_work(&mut work);
            }
            if let Some(after) = reply.after {
                if let Some(entry) = snapshot
                    .follow_ups
                    .iter_mut()
                    .find(|entry| entry.id == after)
                {
                    entry.work = work;
                    if reply.provider.is_some() {
                        entry.provider = reply.provider;
                    }
                    if reply.model.is_some() {
                        entry.model = reply.model;
                    }
                }
            } else {
                snapshot.work = work;
                if reply.provider.is_some() && snapshot.initial_provider.is_none() {
                    snapshot.initial_provider = reply.provider;
                }
                if reply.model.is_some() && snapshot.initial_model.is_none() {
                    snapshot.initial_model = reply.model;
                }
            }
        }
        snapshot
    }
}

#[derive(Deserialize)]
struct WithdrawnMessage {
    prompt: String,
    images: Vec<WithdrawnImage>,
    #[serde(default)]
    conversation_references: Vec<ConversationReference>,
    #[serde(default)]
    provider: Option<Provider>,
    #[serde(default)]
    options: Option<ModelOptions>,
}

#[derive(Deserialize)]
struct WithdrawnImage {
    name: String,
    data: String,
}

#[cfg(test)]
mod tests;
