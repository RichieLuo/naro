pub mod auth;
pub(crate) mod reference_links;
mod browser;
mod remote;
mod reply;
mod stream;
pub(crate) mod task_share;

use crate::{
    engine::{
        self, Message, Model, ModelCatalog, Provider, QuestionAnswers, Quota, Role, Transcript,
        TurnRequest,
        usage::UsageReport,
        work::{Agent, AgentDetail, Work},
    },
    service::{
        Activity, AttentionRead, ConversationOccurrencesResponse, ConversationPatch,
        ConversationSearchResponse, ConversationSearchScope, FollowUpRequest, NaroConversation,
        NaroProject, PermissionTarget, ProjectPatch, RunSummary, Service, Snapshot, StoppedRunOutcome,
        WorkspaceSnapshot, references::{MISSING_REFERENCE, ReferenceCandidates},
    },
};
use auth::Auth;
pub use auth::{AuthorizedClient, DEFAULT_PAIRING_WINDOW_SECS, PairingWindowStatus, RemoteAccount};
use axum::{
    Extension, Json, Router,
    extract::{DefaultBodyLimit, Path, Query, RawQuery, Request, State},
    http::{HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    net::{Ipv4Addr, SocketAddrV4, TcpListener},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

pub(crate) const REMOTE_FILE_ACCESS_DISABLED_CODE: &str = "remote_file_access_disabled";
pub(crate) const REMOTE_FILE_ACCESS_DENIED: &str = "远程文件访问已关闭。请在被连接的电脑上打开 Naro，前往「设置 → 登录与隐私 → 允许远程访问文件」。";
pub(crate) const REMOTE_GIT_ACCESS_DISABLED_CODE: &str = "remote_git_access_disabled";
pub(crate) const REMOTE_GIT_ACCESS_DENIED: &str = "远程 Git 访问已关闭。请在被连接的电脑上打开 Naro，前往「设置 → 登录与隐私 → 允许远程访问 Git」。";

#[derive(Clone, Debug, Default, Serialize)]
pub struct RevocationReport {
    pub revoked_clients: usize,
    pub closed_streams: usize,
    pub cancelled_queued: usize,
    pub cancelled_approvals: usize,
    pub stopped_runs: Vec<StoppedRunOutcome>,
}

pub struct Options {
    port: u16,
    public_url: Option<String>,
}

impl Options {
    pub fn from_environment() -> Result<Self, String> {
        let port = std::env::var("NAROLINK_PORT")
            .map_or(Ok(4318), |value| value.parse::<u16>())
            .map_err(|_| "NAROLINK_PORT 必须是 1–65535 之间的端口")?;
        let public_url = std::env::var("NAROLINK_PUBLIC_URL")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .map(|value| {
                let url = url::Url::parse(&value).map_err(|_| "远程地址必须是 HTTPS 网页地址")?;
                if url.scheme() != "https"
                    || !url.has_host()
                    || url.path() != "/"
                    || url.query().is_some()
                    || url.fragment().is_some()
                    || !url.username().is_empty()
                    || url.password().is_some()
                {
                    return Err("NAROLINK_PUBLIC_URL 必须是独立的 HTTPS origin");
                }
                Ok(url.origin().ascii_serialization())
            })
            .transpose()?;
        Ok(Self { port, public_url })
    }
}

#[derive(Clone)]
struct Web {
    service: Service,
    orchestrator: crate::orchestration::Orchestrator,
    auth: Arc<Auth>,
    remote: remote::Remote,
    previews: Arc<reply::Previews>,
    local: String,
    bridge_secret: String,
}

pub struct Gateway {
    web: Web,
    runtime: Option<tokio::runtime::Runtime>,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
}

pub use remote::{Config as RemoteConfig, device_url, normalize as normalize_relay_url};

impl Gateway {
    pub fn start(service: Service, options: Options) -> Result<Self, String> {
        let auth = Arc::new(Auth::load()?);
        let auth_check = auth.clone();
        service.set_client_auth_checker(Arc::new(move |client_id| {
            auth_check.is_client_active(client_id)
        }));
        let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, options.port))
            .map_err(|error| format!("无法启动 Naro 网页服务。请检查是否已经打开。\n{error}"))?;
        listener
            .set_nonblocking(true)
            .map_err(|error| error.to_string())?;
        let address = listener.local_addr().map_err(|error| error.to_string())?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .max_blocking_threads(14)
            .enable_all()
            .build()
            .map_err(|error| error.to_string())?;
        let local = format!("http://{address}");
        let bridge_secret = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        let remote = remote::Remote::new(
            local.clone(),
            options.public_url,
            auth.relay_device_key(),
            bridge_secret.clone(),
        );
        let orchestrator = crate::orchestration::Orchestrator::open(
            service.clone(),
            format!("{local}/api/local/orchestration-tools"),
        )?;
        service.set_orchestrator(orchestrator.downgrade());
        service.set_reference_network(reference_links::ReferenceNetwork::new(auth.clone(), remote.clone()));
        let web = Web {
            service,
            orchestrator,
            auth,
            remote,
            previews: Arc::new(reply::Previews::new()),
            local,
            bridge_secret,
        };
        let listener = {
            let _runtime = runtime.enter();
            tokio::net::TcpListener::from_std(listener).map_err(|error| error.to_string())?
        };
        web.remote
            .configure_from_account_or_environment(web.auth.remote_account().as_ref())?;
        let router = routes(web.clone());
        let (stop, shutdown) = tokio::sync::oneshot::channel();
        runtime.spawn(async move {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async {
                    let _ = shutdown.await;
                })
                .await;
        });
        Ok(Self {
            web,
            runtime: Some(runtime),
            stop: Some(stop),
        })
    }

    pub fn local_url(&self) -> &str {
        &self.web.local
    }

    pub fn pairing_code(&self) -> String {
        self.web.auth.code()
    }

    pub fn device_id(&self) -> String {
        self.web.auth.device_id()
    }

    pub fn device_name(&self) -> &str {
        self.web.remote.device_name()
    }

    pub fn remote(&self) -> &remote::Remote {
        &self.web.remote
    }

    pub fn remote_account(&self) -> Option<RemoteAccount> {
        self.web.auth.remote_account()
    }

    pub fn bind_remote_account(&self, account: RemoteAccount) -> Result<(), String> {
        self.web.auth.save_remote_account(account.clone())?;
        self.web
            .remote
            .connect(&account.relay_url, account.relay_token)
    }

    pub fn unbind_remote_account(&self) {
        self.web.auth.cancel_pairing_window();
        self.web.remote.disconnect();
        self.web.auth.clear_remote_account();
    }

    pub fn open_pairing_window(&self) -> Result<PairingWindowStatus, String> {
        let device_url = self.web.remote.status().device_url;
        self.web
            .auth
            .open_pairing_window(DEFAULT_PAIRING_WINDOW_SECS, device_url.as_deref())
    }

    pub fn cancel_pairing_window(&self) {
        self.web.auth.cancel_pairing_window();
    }

    pub fn pairing_window_status(&self) -> PairingWindowStatus {
        let device_url = self.web.remote.status().device_url;
        self.web.auth.pairing_window_status(device_url.as_deref())
    }

    pub fn approve_pending_pairing(&self, request_id: &str) -> Result<AuthorizedClient, String> {
        self.web.auth.approve_pending_pairing(request_id)
    }

    pub fn deny_pending_pairing(&self, request_id: &str) -> Result<(), String> {
        self.web.auth.deny_pending_pairing(request_id)
    }

    pub fn authorized_clients(&self) -> Vec<AuthorizedClient> {
        self.web.auth.list_clients()
    }

    pub fn revoke_client(&self, client_id: &str) -> Result<RevocationReport, String> {
        revoke_client_impl(&self.web, client_id)
    }

    pub fn revoke_all_clients(&self) -> Result<RevocationReport, String> {
        revoke_all_clients_impl(&self.web)
    }

    pub fn wait(&self) {
        loop {
            std::thread::park();
        }
    }
}

fn revoke_client_impl(web: &Web, client_id: &str) -> Result<RevocationReport, String> {
    let revoked = web.auth.revoke_client(client_id)?;
    let closed_streams = web.remote.notify_client_revoked(client_id);
    let work = web.service.revoke_client_work(client_id);
    Ok(RevocationReport {
        revoked_clients: usize::from(revoked),
        closed_streams,
        cancelled_queued: work.cancelled_queued,
        cancelled_approvals: work.cancelled_approvals,
        stopped_runs: work.stopped_runs,
    })
}

fn revoke_all_clients_impl(web: &Web) -> Result<RevocationReport, String> {
    let ids = web.auth.revoke_all_clients()?;
    let mut report = RevocationReport {
        revoked_clients: ids.len(),
        ..RevocationReport::default()
    };
    for id in ids {
        report.closed_streams += web.remote.notify_client_revoked(&id);
        let work = web.service.revoke_client_work(&id);
        report.cancelled_queued += work.cancelled_queued;
        report.cancelled_approvals += work.cancelled_approvals;
        report.stopped_runs.extend(work.stopped_runs);
    }
    Ok(report)
}

impl Drop for Gateway {
    fn drop(&mut self) {
        self.web.service.shutdown();
        self.web.remote.shutdown();
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_timeout(Duration::from_millis(500));
        }
    }
}

fn routes(web: Web) -> Router {
    Router::new()
        .route(
            "/",
            get(|| async {
                asset(
                    "text/html; charset=utf-8",
                    include_bytes!("../../web/public/index.html"),
                )
            }),
        )
        .route(
            "/app.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_bytes!("../../web/public/app.js"),
                )
            }),
        )
        .route(
            crate::visualization::VIEWER_PATH,
            get(|| async {
                asset(
                    "text/html; charset=utf-8",
                    include_bytes!("../../web/public/visualization-frame.html"),
                )
            }),
        )
        .route(
            "/app/agents.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_bytes!("../../web/public/app/agents.js"),
                )
            }),
        )
        .route(
            "/app/crypto.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_bytes!("../../web/public/app/crypto.js"),
                )
            }),
        )
        .route(
            "/app/effort-wave.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_bytes!("../../web/public/app/effort-wave.js"),
                )
            }),
        )
        .route(
            "/app/git.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_bytes!("../../web/public/app/git.js"),
                )
            }),
        )
        .route(
            "/app/history-store.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_bytes!("../../web/public/app/history-store.js"),
                )
            }),
        )
        .route(
            "/app/home-playground.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_bytes!("../../web/public/app/home-playground.js"),
                )
            }),
        )
        .route(
            "/app/markdown-preview.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_bytes!("../../web/public/app/markdown-preview.js"),
                )
            }),
        )
        .route(
            "/app/models.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_bytes!("../../web/public/app/models.js"),
                )
            }),
        )
        .route(
            "/app/remote-picker.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_bytes!("../../web/public/app/remote-picker.js"),
                )
            }),
        )
        .route(
            "/app/run-indicator.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_bytes!("../../web/public/app/run-indicator.js"),
                )
            }),
        )
        .route(
            "/app/routing.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_bytes!("../../web/public/app/routing.js"),
                )
            }),
        )
        .route(
            "/app/routing-monitor.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_bytes!("../../web/public/app/routing-monitor.js"),
                )
            }),
        )
        .route(
            "/app/scanner.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_bytes!("../../web/public/app/scanner.js"),
                )
            }),
        )
        .route(
            "/app/session-surfaces.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_bytes!("../../web/public/app/session-surfaces.js"),
                )
            }),
        )
        .route(
            "/app/thinking-fidget.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_bytes!("../../web/public/app/thinking-fidget.js"),
                )
            }),
        )
        .route(
            "/app/usage.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_bytes!("../../web/public/app/usage.js"),
                )
            }),
        )
        .route(
            "/smart-teams.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_bytes!("../../web/public/smart-teams.js"),
                )
            }),
        )
        .route(
            "/smart-teams.css",
            get(|| async {
                asset(
                    "text/css; charset=utf-8",
                    include_bytes!("../../web/public/smart-teams.css"),
                )
            }),
        )
        .route(
            "/theme.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_bytes!("../../web/public/theme.js"),
                )
            }),
        )
        .route(
            "/qr-worker.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_bytes!("../../web/public/qr-worker.js"),
                )
            }),
        )
        .route(
            "/vendor/jsqr.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_bytes!("../../web/public/vendor/jsqr.js"),
                )
            }),
        )
        .route(
            "/vendor/liquid-glass.css",
            get(|| async {
                asset(
                    "text/css; charset=utf-8",
                    include_bytes!("../../web/public/vendor/liquid-glass.css"),
                )
            }),
        )
        .route(
            "/vendor/liquid-glass.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_bytes!("../../web/public/vendor/liquid-glass.js"),
                )
            }),
        )
        .route(
            "/i18n.json",
            get(|| async {
                asset(
                    "application/json; charset=utf-8",
                    include_bytes!("../../web/public/i18n.json"),
                )
            }),
        )
        .route(
            "/style.css",
            get(|| async {
                asset(
                    "text/css; charset=utf-8",
                    include_bytes!("../../web/public/style.css"),
                )
            }),
        )
        .route(
            "/manifest.webmanifest",
            get(|| async {
                asset(
                    "application/manifest+json",
                    include_bytes!("../../web/public/manifest.webmanifest"),
                )
            }),
        )
        .route(
            "/sw.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_bytes!("../../web/public/sw.js"),
                )
            }),
        )
        .route(
            "/icons/180.png",
            get(|| async {
                asset(
                    "image/png",
                    include_bytes!("../../web/public/icons/180.png"),
                )
            }),
        )
        .route(
            "/icons/192.png",
            get(|| async {
                asset(
                    "image/png",
                    include_bytes!("../../web/public/icons/192.png"),
                )
            }),
        )
        .route(
            "/icons/512.png",
            get(|| async {
                asset(
                    "image/png",
                    include_bytes!("../../web/public/icons/512.png"),
                )
            }),
        )
        .route(
            "/icons/brand-dark.png",
            get(|| async {
                asset(
                    "image/png",
                    include_bytes!("../../web/public/icons/brand-dark.png"),
                )
            }),
        )
        .route(
            "/providers/claude.png",
            get(|| async { asset("image/png", include_bytes!("../../web/public/providers/claude.png")) }),
        )
        .route(
            "/providers/openai.png",
            get(|| async { asset("image/png", include_bytes!("../../web/public/providers/openai.png")) }),
        )
        .route(
            "/providers/antigravity.png",
            get(|| async { asset("image/png", include_bytes!("../../web/public/providers/antigravity.png")) }),
        )
        .route(
            "/providers/grok.png",
            get(|| async { asset("image/png", include_bytes!("../../web/public/providers/grok.png")) }),
        )
        .route(
            "/providers/deepseek.png",
            get(|| async { asset("image/png", include_bytes!("../../web/public/providers/deepseek.png")) }),
        )
        .route(
            "/providers/muse.png",
            get(|| async { asset("image/png", include_bytes!("../../web/public/providers/muse.png")) }),
        )
        .route("/api/access", get(access))
        .route("/api/activity", get(activity))
        .route("/api/pair", post(pair))
        .route("/api/pair/challenge", post(pair_challenge))
        .route("/api/pair/request", post(pair_request))
        .route("/api/pair/complete", post(pair_complete))
        .route("/api/auth/renew/challenge", post(renew_challenge))
        .route("/api/auth/renew", post(renew_complete))
        .route("/api/logout", post(logout))
        .merge(
            Router::new()
                .route("/api/local/browser", get(browser::manage))
                .route("/api/local/browser/invite", post(browser::invite))
                .route("/api/local/browser/revoke", post(browser::revoke))
                .route("/api/local/pairing/open", post(local_pairing_open))
                .route("/api/local/pairing/cancel", post(local_pairing_cancel))
                .route("/api/local/pairing/status", get(local_pairing_status))
                .route("/api/local/pairing/approve", post(local_pairing_approve))
                .route("/api/local/pairing/deny", post(local_pairing_deny))
                .route("/api/local/clients", get(local_list_clients))
                .route("/api/local/clients/{id}/revoke", post(local_revoke_client))
                .route(
                    "/api/local/clients/revoke-all",
                    post(local_revoke_all_clients),
                )
                .route("/api/local/remote/bind", post(local_remote_bind))
                .route("/api/local/remote/unbind", post(local_remote_unbind))
                .route("/api/local/remote/status", get(local_remote_status))
                .route_layer(middleware::from_fn(require_local_only)),
        )
        .route("/api/workspace", get(workspace_snapshot))
        .route("/api/projects", get(list_projects).post(create_project))
        .route(
            "/api/projects/{id}",
            axum::routing::patch(update_project).delete(delete_project),
        )
        .route("/api/conversations", get(list_conversations))
        .route("/api/conversations/search", get(search_conversations))
        .route("/api/conversation-references", get(reference_candidates))
        .route("/api/conversation-references/context", get(reference_links::context))
        .route("/api/conversation-references/link", post(reference_links::link))
        .route("/api/conversation-references/{id}/grant", post(reference_links::grant))
        .route(reference_links::PEER_PATH, post(reference_links::peer))
        .route("/api/conversation-references/{id}", get(reference_target))
        .route(
            "/api/conversations/{id}/share",
            get(task_share::settings).post(task_share::change).layer(DefaultBodyLimit::max(4096)),
        )
        .route(task_share::EVENTS_PATH, get(task_share::events))
        .route(
            "/api/conversations/{id}",
            get(conversation_transcript)
                .patch(update_conversation)
                .delete(delete_conversation),
        )
        .route(
            "/api/conversations/{id}/attention",
            post(acknowledge_conversation_attention),
        )
        .route(
            "/api/conversations/{id}/occurrences",
            get(conversation_occurrences),
        )
        .route(
            "/api/conversations/{id}/agents/{agent_id}",
            get(agent_detail),
        )
        .route("/api/previews/{key}", get(preview))
        .route("/api/models/{provider}", get(models))
        .route("/api/routing", get(routing_settings).post(save_routing_settings))
        .route("/api/routing/global", axum::routing::patch(set_active_routing_group))
        .route(
            "/api/routing/import",
            post(import_routing_group).layer(DefaultBodyLimit::max(
                crate::routing::MAX_GROUP_IMPORT_BYTES * 6 + 1024,
            )),
        )
        .route(
            "/api/routing/groups/{id}",
            get(export_routing_group)
                .put(upsert_routing_group)
                .delete(delete_routing_group),
        )
        .route(
            "/api/permissions/{provider}",
            get(permission_mode).post(save_permission_mode),
        )
        .route("/api/quotas/{provider}", get(quota))
        .route("/api/quotas/codex/reset", post(reset_codex_quota))
        .route("/api/usage", get(token_usage))
        .route("/api/agents/{provider}", get(agents))
        .merge(
            Router::new()
                .route("/api/file-previews/{key}", get(file_preview))
                .route(
                    "/api/file-previews/{key}/visualization",
                    get(visualization_preview),
                )
                .route("/api/fs/list", get(fs_list))
                .route("/api/fs/search", get(fs_search))
                .route_layer(middleware::from_fn(require_file_access)),
        )
        .merge(
            Router::new()
                .route("/api/git/status", get(git_status))
                .route("/api/git/diff", get(git_diff))
                .route("/api/git/action", post(git_action))
                .route("/api/git/commit-message", post(git_commit_message))
                .route_layer(middleware::from_fn(require_git_access)),
        )
        .route("/api/orchestration/runs", get(orchestration_runs))
        .route("/api/orchestration/settings", get(orchestration_settings))
        .route("/api/orchestration/actions", post(orchestration_action))
        .route("/api/orchestration/teams", get(orchestration_teams))
        .route("/api/orchestration/teams/save", post(orchestration_team_save))
        .route(
            "/api/orchestration/teams/reorder",
            post(orchestration_team_reorder),
        )
        .route("/api/orchestration/teams/delete", post(orchestration_team_delete))
        .route("/api/orchestration/teams/bind", post(orchestration_team_bind))
        .route(
            crate::browser_bridge::PATH,
            post(browser::exchange).layer(DefaultBodyLimit::max(32 * 1024)),
        )
        .route("/api/local/orchestration-tools", post(orchestration_tool))
        .route("/api/runs", get(running).post(start_turn))
        .route("/api/runs/{id}", get(turn))
        .route("/api/runs/{id}/attention", post(acknowledge_run_attention))
        .route("/api/runs/{id}/events", get(stream::events))
        .route("/api/runs/{id}/messages", post(follow_up))
        .route(
            "/api/runs/{id}/messages/{message_id}/withdraw",
            post(withdraw_queued),
        )
        .route(
            "/api/runs/{id}/messages/{message_id}/steer",
            post(steer_queued),
        )
        .route("/api/runs/{id}/images/{index}", get(image))
        .route("/api/runs/{id}/stop", post(stop_turn))
        .route("/api/runs/{id}/approval", post(approve))
        .layer(DefaultBodyLimit::max(18 * 1024 * 1024))
        .route(
            "/api/runs/{id}/answer",
            post(answer).layer(DefaultBodyLimit::max(64 * 1024)),
        )
        .layer(middleware::from_fn_with_state(web.clone(), guard))
        .with_state(web)
}

fn asset(content_type: &'static str, bytes: &'static [u8]) -> Response {
    (
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        bytes,
    )
        .into_response()
}

#[derive(Clone)]
pub(super) enum RequestSource {
    Local,
    Remote {
        user_id: String,
        client_id: Option<String>,
    },
}

impl RequestSource {
    fn allows_file_access(&self) -> bool {
        matches!(self, Self::Local) || crate::settings::remote_file_access()
    }

    fn is_remote(&self) -> bool {
        matches!(self, Self::Remote { .. })
    }

    pub(super) fn client_id(&self) -> Option<&str> {
        match self {
            Self::Local => None,
            Self::Remote { client_id, .. } => client_id.as_deref(),
        }
    }

    fn remote_user_id(&self) -> Option<&str> {
        match self {
            Self::Local => None,
            Self::Remote { user_id, .. } => Some(user_id.as_str()),
        }
    }
}

async fn require_local_only(
    Extension(source): Extension<RequestSource>,
    request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    if source.is_remote() {
        return Err(ApiError::Message(
            StatusCode::FORBIDDEN,
            "此操作仅允许在目标电脑本机执行".into(),
        ));
    }
    Ok(next.run(request).await)
}

async fn require_file_access(
    Extension(source): Extension<RequestSource>,
    request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    if !source.allows_file_access() {
        return Err(ApiError::RemoteFileAccessDisabled);
    }
    Ok(next.run(request).await)
}

async fn require_git_access(
    Extension(source): Extension<RequestSource>,
    request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    if source.is_remote() && !crate::settings::remote_git_access() {
        return Err(ApiError::RemoteGitAccessDisabled);
    }
    Ok(next.run(request).await)
}

fn is_remote_unpaired_allowed(path: &str) -> bool {
    matches!(
        path,
        "/api/access"
            | "/api/pair"
            | "/api/pair/challenge"
            | "/api/pair/request"
            | "/api/pair/complete"
            | "/api/auth/renew/challenge"
            | "/api/auth/renew"
    )
}

async fn guard(State(web): State<Web>, mut request: Request, next: Next) -> Response {
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    let local = web.local.strip_prefix("http://").unwrap_or_default();
    if request.uri().path() == crate::browser_bridge::PATH {
        if !browser::extension_request(host, local, request.headers()) {
            return StatusCode::FORBIDDEN.into_response();
        }
        let mut response = next.run(request).await;
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        return response;
    }
    // Native tools use a per-turn capability, not browser cookies. This route is
    // loopback-only and never passes through the public remote bridge.
    if request.uri().path() == "/api/local/orchestration-tools" {
        if host != local || request.headers().contains_key(remote::BRIDGE_SECRET_HEADER) {
            return ApiError::Message(StatusCode::FORBIDDEN, "本机工具通道不允许远程访问".into())
                .into_response();
        }
        return next.run(request).await;
    }

    let remote = web.remote.status().url;
    let is_local_host = host == local;
    let expected = if is_local_host {
        Some(web.local.as_str())
    } else {
        remote.as_deref().filter(|url| {
            url.split_once("://")
                .is_some_and(|(_, authority)| authority == host)
        })
    };
    let Some(origin) = expected else {
        return ApiError::Message(StatusCode::MISDIRECTED_REQUEST, "此地址未配置".into())
            .into_response();
    };
    let method = request.method();
    if request.uri().path() == reference_links::PEER_PATH {
        let from_relay = !is_local_host
            && request.headers().get(remote::BRIDGE_SECRET_HEADER)
                .and_then(|value| value.to_str().ok()) == Some(web.bridge_secret.as_str());
        if !from_relay || !request.headers().contains_key(reference_links::PEER_HEADER) || *method != Method::POST {
            return StatusCode::NOT_FOUND.into_response();
        }
        let mut response = next.run(request).await;
        response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        return response;
    }
    if method != Method::GET
        && method != Method::HEAD
        && request
            .headers()
            .get(header::ORIGIN)
            .and_then(|value| value.to_str().ok())
            != Some(origin)
    {
        return ApiError::Message(StatusCode::FORBIDDEN, "请求来源不匹配".into()).into_response();
    }
    let path = request.uri().path().to_owned();
    let is_api = path.starts_with("/api/");

    // This exact route has its own capability; never grant it a RequestSource.
    if path == task_share::EVENTS_PATH {
        let bridge_ok = request.headers().get(remote::BRIDGE_SECRET_HEADER)
            .and_then(|value| value.to_str().ok()) == Some(web.bridge_secret.as_str());
        if is_local_host || !bridge_ok {
            return StatusCode::NOT_FOUND.into_response();
        }
        if !matches!(*method, Method::GET | Method::HEAD) {
            return StatusCode::METHOD_NOT_ALLOWED.into_response();
        }
        let mut response = next.run(request).await;
        response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        return response;
    }

    let source = if is_local_host {
        if is_api
            && !matches!(path.as_str(), "/api/access" | "/api/pair")
            && !web.auth.authorized_local(request.headers())
        {
            return ApiError::Message(StatusCode::UNAUTHORIZED, "先和电脑配对".into())
                .into_response();
        }
        RequestSource::Local
    } else {
        // Remote traffic must arrive through the internal WSS bridge with verified relay user identity.
        let bridge_ok = request
            .headers()
            .get(remote::BRIDGE_SECRET_HEADER)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v == web.bridge_secret);
        let user_id = request
            .headers()
            .get(remote::RELAY_USER_ID_HEADER)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned);
        if !bridge_ok {
            return ApiError::Message(StatusCode::FORBIDDEN, "未通过安全中继通道访问".into())
                .into_response();
        }
        let Some(user_id) = user_id else {
            return ApiError::Coded(
                StatusCode::UNAUTHORIZED,
                "login_required",
                "请先登录 Naro 账号".into(),
            )
            .into_response();
        };
        if path.starts_with("/api/local/") {
            return ApiError::Message(
                StatusCode::FORBIDDEN,
                "此操作仅允许在目标电脑本机执行".into(),
            )
            .into_response();
        }
        let client_id = if is_api && !is_remote_unpaired_allowed(&path) {
            match web.auth.authorized_remote(request.headers(), &user_id) {
                Ok(cid) => Some(cid),
                Err(err) => {
                    return ApiError::Coded(
                        StatusCode::UNAUTHORIZED,
                        err.code(),
                        err.message().into(),
                    )
                    .into_response();
                }
            }
        } else if is_api {
            web.auth.authorized_remote(request.headers(), &user_id).ok()
        } else {
            None
        };
        RequestSource::Remote { user_id, client_id }
    };

    // Worker transcript/run endpoints must respect remote file/git privacy switches.
    if source.is_remote() {
        let segments: Vec<_> = path.split('/').collect();
        let owned = if segments.get(2) == Some(&"runs") {
            segments
                .get(3)
                .is_some_and(|id| web.orchestrator.owns_run(id))
        } else if segments.get(2) == Some(&"sessions") {
            segments
                .get(3)
                .and_then(|provider| serde_json::from_value::<Provider>(json!(provider)).ok())
                .zip(segments.get(4))
                .is_some_and(|(provider, id)| web.orchestrator.owns_session(provider, id))
        } else if segments.get(2) == Some(&"conversations")
            && let Some(id) = segments.get(3).filter(|id| **id != "search")
        {
            let service = web.service.clone();
            let Ok(id) = percent_encoding::percent_decode_str(id).decode_utf8() else {
                return StatusCode::BAD_REQUEST.into_response();
            };
            let id = id.into_owned();
            match blocking(move || service.is_worker_conversation(&id)).await {
                Ok(Json(owned)) => owned,
                Err(error) => return error.into_response(),
            }
        } else {
            false
        };
        if owned {
            let safe_control = segments
                .get(4)
                .is_some_and(|part| matches!(*part, "stop" | "approval" | "answer"))
                && method == Method::POST;
            if !safe_control {
                if let Err(error) = orchestration_remote_access(&source) {
                    return error.into_response();
                }
            }
        }
    }
    let secure = origin.starts_with("https:");
    request.extensions_mut().insert(source);
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    if is_api {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    if secure {
        headers.insert(
            header::STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=86400"),
        );
    }
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    let csp = if path == crate::visualization::VIEWER_PATH {
        HeaderValue::from_str(&format!(
            "{}; sandbox allow-scripts; frame-ancestors 'self'",
            crate::visualization::CONTENT_POLICY.trim()
        ))
        .expect("valid visualization frame policy")
    } else {
        HeaderValue::from_static(
            "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' blob:; media-src 'self' blob:; connect-src 'self'; \
             manifest-src 'self'; worker-src 'self'; frame-src 'self'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'",
        )
    };
    headers.insert(header::CONTENT_SECURITY_POLICY, csp);
    headers.insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
    response
}

async fn access(
    State(web): State<Web>,
    Extension(source): Extension<RequestSource>,
    headers: axum::http::HeaderMap,
) -> Json<Value> {
    match source {
        RequestSource::Local => Json(json!({
            "paired": web.auth.authorized_local(&headers),
            "local": true,
            "remote": false,
        })),
        RequestSource::Remote { client_id, .. } => Json(json!({
            "paired": client_id.is_some(),
            "client_id": client_id,
            "local": false,
            "remote": true,
            "protocol_version": 2,
        })),
    }
}

#[derive(Deserialize)]
struct Pair {
    code: String,
}

async fn pair(
    State(web): State<Web>,
    Extension(source): Extension<RequestSource>,
    headers: axum::http::HeaderMap,
    Json(pair): Json<Pair>,
) -> Result<Response, ApiError> {
    if source.is_remote() {
        return Err(ApiError::Coded(
            StatusCode::UPGRADE_REQUIRED,
            "upgrade_required",
            "旧版 8 位配对码已停止用于远程连接，请升级 Naro 并通过目标电脑确认重新配对。".into(),
        ));
    }
    web.auth
        .pair_local(&pair.code)
        .map_err(|(status, error)| ApiError::Message(status, error.into()))?;
    Ok((
        [(
            header::SET_COOKIE,
            web.auth.local_cookie(is_https(&headers)),
        )],
        Json(json!({"paired":true})),
    )
        .into_response())
}

async fn pair_challenge(
    State(web): State<Web>,
    Extension(source): Extension<RequestSource>,
    Json(req): Json<auth::PairChallengeRequest>,
) -> Result<Json<auth::PairChallengeResponse>, ApiError> {
    let Some(user_id) = source.remote_user_id() else {
        return Err(ApiError::Message(
            StatusCode::BAD_REQUEST,
            "此接口仅用于远程配对".into(),
        ));
    };
    web.auth
        .pair_challenge(user_id, req)
        .map(Json)
        .map_err(|(status, msg)| ApiError::Message(status, msg.into()))
}

async fn pair_request(
    State(web): State<Web>,
    Extension(source): Extension<RequestSource>,
    Json(req): Json<auth::PairSubmitRequest>,
) -> Result<Json<auth::PairSubmitResponse>, ApiError> {
    let Some(user_id) = source.remote_user_id() else {
        return Err(ApiError::Message(
            StatusCode::BAD_REQUEST,
            "此接口仅用于远程配对".into(),
        ));
    };
    web.auth
        .pair_submit(user_id, req)
        .map(Json)
        .map_err(|(status, msg)| ApiError::Message(status, msg.into()))
}

async fn pair_complete(
    State(web): State<Web>,
    Extension(source): Extension<RequestSource>,
    headers: axum::http::HeaderMap,
    Json(req): Json<auth::PairCompleteRequest>,
) -> Result<Response, ApiError> {
    let Some(user_id) = source.remote_user_id() else {
        return Err(ApiError::Message(
            StatusCode::BAD_REQUEST,
            "此接口仅用于远程配对".into(),
        ));
    };
    match web
        .auth
        .pair_complete(user_id, req, is_https(&headers))
        .map_err(|(status, msg)| ApiError::Message(status, msg.into()))?
    {
        auth::PairCompleteOutcome::Pending { verification_code } => Ok(Json(json!({
            "status": "pending",
            "verification_code": verification_code,
        }))
        .into_response()),
        auth::PairCompleteOutcome::Approved {
            client_id,
            set_cookie,
            expires_at,
        } => Ok((
            [(header::SET_COOKIE, set_cookie)],
            Json(json!({
                "status": "approved",
                "paired": true,
                "owned": web.auth.owner_user_id().as_deref() == Some(user_id),
                "client_id": client_id,
                "name": web.remote.device_name(),
                "expires_at": expires_at,
            })),
        )
            .into_response()),
    }
}

async fn renew_challenge(
    State(web): State<Web>,
    Extension(source): Extension<RequestSource>,
    Json(req): Json<auth::RenewChallengeRequest>,
) -> Result<Json<auth::RenewChallengeResponse>, ApiError> {
    let Some(user_id) = source.remote_user_id() else {
        return Err(ApiError::Message(
            StatusCode::BAD_REQUEST,
            "此接口仅用于远程设备续期".into(),
        ));
    };
    web.auth
        .renew_challenge(user_id, req)
        .map(Json)
        .map_err(|(status, code, msg)| ApiError::Coded(status, code, msg.into()))
}

async fn renew_complete(
    State(web): State<Web>,
    Extension(source): Extension<RequestSource>,
    headers: axum::http::HeaderMap,
    Json(req): Json<auth::RenewCompleteRequest>,
) -> Result<Response, ApiError> {
    let Some(user_id) = source.remote_user_id() else {
        return Err(ApiError::Message(
            StatusCode::BAD_REQUEST,
            "此接口仅用于远程设备续期".into(),
        ));
    };
    let (client_id, set_cookie, expires_at) = web
        .auth
        .renew_complete(user_id, req, is_https(&headers))
        .map_err(|(status, code, msg)| ApiError::Coded(status, code, msg.into()))?;
    Ok((
        [(header::SET_COOKIE, set_cookie)],
        Json(json!({
            "paired": true,
            "owned": web.auth.owner_user_id().as_deref() == Some(user_id),
            "client_id": client_id,
            "name": web.remote.device_name(),
            "expires_at": expires_at,
        })),
    )
        .into_response())
}

async fn local_pairing_open(State(web): State<Web>) -> Result<Json<PairingWindowStatus>, ApiError> {
    let device_url = web.remote.status().device_url;
    web.auth
        .open_pairing_window(DEFAULT_PAIRING_WINDOW_SECS, device_url.as_deref())
        .map(Json)
        .map_err(|err| ApiError::Message(StatusCode::INTERNAL_SERVER_ERROR, err))
}

async fn local_pairing_cancel(State(web): State<Web>) -> StatusCode {
    web.auth.cancel_pairing_window();
    StatusCode::NO_CONTENT
}

async fn local_pairing_status(State(web): State<Web>) -> Json<PairingWindowStatus> {
    let device_url = web.remote.status().device_url;
    Json(web.auth.pairing_window_status(device_url.as_deref()))
}

#[derive(Deserialize)]
struct LocalPairingDecision {
    request_id: String,
}

async fn local_pairing_approve(
    State(web): State<Web>,
    Json(req): Json<LocalPairingDecision>,
) -> Result<Json<AuthorizedClient>, ApiError> {
    web.auth
        .approve_pending_pairing(&req.request_id)
        .map(Json)
        .map_err(|err| ApiError::Message(StatusCode::CONFLICT, err))
}

async fn local_pairing_deny(
    State(web): State<Web>,
    Json(req): Json<LocalPairingDecision>,
) -> Result<StatusCode, ApiError> {
    web.auth
        .deny_pending_pairing(&req.request_id)
        .map(|()| StatusCode::NO_CONTENT)
        .map_err(|err| ApiError::Message(StatusCode::CONFLICT, err))
}

async fn local_list_clients(State(web): State<Web>) -> Json<Vec<AuthorizedClient>> {
    Json(web.auth.list_clients())
}

async fn local_revoke_client(
    State(web): State<Web>,
    Path(id): Path<String>,
) -> Result<Json<RevocationReport>, ApiError> {
    revoke_client_impl(&web, &id)
        .map(Json)
        .map_err(|err| ApiError::Message(StatusCode::INTERNAL_SERVER_ERROR, err))
}

async fn local_revoke_all_clients(
    State(web): State<Web>,
) -> Result<Json<RevocationReport>, ApiError> {
    revoke_all_clients_impl(&web)
        .map(Json)
        .map_err(|err| ApiError::Message(StatusCode::INTERNAL_SERVER_ERROR, err))
}

async fn local_remote_bind(
    State(web): State<Web>,
    Json(account): Json<RemoteAccount>,
) -> Result<Json<Value>, ApiError> {
    web.auth
        .save_remote_account(account.clone())
        .map_err(|err| ApiError::Message(StatusCode::INTERNAL_SERVER_ERROR, err))?;
    web.remote
        .connect(&account.relay_url, account.relay_token)
        .map_err(|err| ApiError::Message(StatusCode::BAD_REQUEST, err))?;
    Ok(Json(json!({
        "bound": true,
        "device_id": web.auth.device_id(),
        "device_url": web.remote.status().device_url,
    })))
}

async fn local_remote_unbind(State(web): State<Web>) -> StatusCode {
    web.auth.cancel_pairing_window();
    web.remote.disconnect();
    web.auth.clear_remote_account();
    StatusCode::NO_CONTENT
}

async fn local_remote_status(State(web): State<Web>) -> Json<Value> {
    let status = web.remote.status();
    Json(json!({
        "device_id": web.auth.device_id(),
        "device_name": web.remote.device_name(),
        "connected": status.connected,
        "url": status.url,
        "device_url": status.device_url,
        "detail": status.detail,
        "migration_notice": status.migration_notice,
    }))
}

async fn logout(headers: axum::http::HeaderMap) -> Response {
    (
        [(
            header::SET_COOKIE,
            Auth::clear_local_cookie(is_https(&headers)),
        )],
        StatusCode::NO_CONTENT,
    )
        .into_response()
}

fn is_https(headers: &axum::http::HeaderMap) -> bool {
    headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|origin| origin.starts_with("https://"))
}

#[derive(Default, Deserialize)]
struct WorkspaceQuery {
    #[serde(default)]
    archived: bool,
    project_id: Option<String>,
}

async fn workspace_snapshot(
    State(web): State<Web>,
    Query(query): Query<WorkspaceQuery>,
) -> Result<Json<WorkspaceSnapshot>, ApiError> {
    blocking(move || web.service.workspace_snapshot(query.archived)).await
}

async fn list_projects(
    State(web): State<Web>,
    Query(query): Query<WorkspaceQuery>,
) -> Result<Json<Vec<NaroProject>>, ApiError> {
    blocking(move || web.service.projects(query.archived)).await
}

#[derive(Deserialize)]
struct CreateProjectRequest {
    path: Option<PathBuf>,
    name: Option<String>,
    #[serde(default)]
    roots: Vec<PathBuf>,
}

async fn create_project(
    State(web): State<Web>,
    Json(req): Json<CreateProjectRequest>,
) -> Result<Json<NaroProject>, ApiError> {
    blocking(move || match req.path {
        Some(path) if req.roots.is_empty() => {
            web.service.ensure_project(&path, req.name.as_deref())
        }
        Some(_) => Err("请选择一种方式提供项目文件夹".into()),
        None => web.service.create_project(req.name.as_deref().unwrap_or_default(), &req.roots),
    })
    .await
}

async fn update_project(
    State(web): State<Web>,
    Path(id): Path<String>,
    Json(patch): Json<ProjectPatch>,
) -> Result<Json<NaroProject>, ApiError> {
    blocking(move || web.service.update_project(&id, &patch)).await
}

async fn delete_project(
    State(web): State<Web>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let _ = blocking(move || web.service.delete_project(&id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_conversations(
    State(web): State<Web>,
    Query(query): Query<WorkspaceQuery>,
) -> Result<Json<Vec<NaroConversation>>, ApiError> {
    blocking(move || {
        web.service
            .conversations(query.project_id.as_deref(), query.archived)
    })
    .await
}

#[derive(Deserialize)]
struct SearchQuery {
    q: String,
    #[serde(default)]
    archived: bool,
    #[serde(default)]
    archived_only: bool,
    limit: Option<usize>,
}

async fn search_conversations(
    State(web): State<Web>,
    Query(query): Query<SearchQuery>,
) -> Result<Json<ConversationSearchResponse>, ApiError> {
    let scope = if query.archived_only {
        ConversationSearchScope::Archived
    } else if query.archived {
        ConversationSearchScope::All
    } else {
        ConversationSearchScope::Active
    };
    blocking(move || {
        web.service
            .search_conversations(&query.q, scope, query.limit.unwrap_or(50))
    })
    .await
}

async fn conversation_occurrences(
    State(web): State<Web>,
    Path(id): Path<String>,
    Query(query): Query<SearchQuery>,
) -> Result<Json<ConversationOccurrencesResponse>, ApiError> {
    blocking(move || web.service.conversation_occurrences(&id, &query.q)).await
}

async fn update_conversation(
    State(web): State<Web>,
    Path(id): Path<String>,
    Json(patch): Json<ConversationPatch>,
) -> Result<Json<NaroConversation>, ApiError> {
    blocking(move || web.service.update_conversation(&id, &patch)).await
}

async fn delete_conversation(
    State(web): State<Web>,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let _ = blocking(move || web.service.delete_conversation(&id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn acknowledge_conversation_attention(
    State(web): State<Web>,
    Path(id): Path<String>,
    Json(read): Json<AttentionRead>,
) -> Result<Json<Value>, ApiError> {
    blocking(move || {
        web.service.acknowledge_attention(&id, &read)?;
        Ok(json!({}))
    })
    .await
}

async fn acknowledge_run_attention(
    State(web): State<Web>,
    Path(id): Path<String>,
    Json(read): Json<AttentionRead>,
) -> Result<Json<Value>, ApiError> {
    blocking(move || {
        web.service.acknowledge_run_attention(&id, &read)?;
        Ok(json!({}))
    })
    .await
}

async fn quota(Path(provider): Path<Provider>) -> Result<Json<Quota>, ApiError> {
    blocking(move || engine::quota(provider)).await
}

async fn token_usage(State(web): State<Web>) -> Result<Json<UsageReport>, ApiError> {
    blocking(move || Ok(web.service.token_usage())).await
}

#[derive(Deserialize)]
struct FsListQuery {
    path: Option<String>,
    #[serde(default)]
    only_dirs: bool,
    #[serde(default)]
    include_hidden: bool,
}

async fn fs_list(
    Query(query): Query<FsListQuery>,
) -> Result<Json<crate::fs_browse::BrowseResponse>, ApiError> {
    blocking(move || {
        crate::fs_browse::list_directory(
            query.path.as_deref(),
            query.only_dirs,
            query.include_hidden,
        )
    })
    .await
}

#[derive(Deserialize)]
struct FsSearchQuery {
    #[serde(default)]
    roots: String,
    #[serde(default)]
    q: String,
    limit: Option<usize>,
}

async fn fs_search(
    Query(query): Query<FsSearchQuery>,
) -> Result<Json<crate::fs_browse::SearchResponse>, ApiError> {
    let roots: Vec<String> = query
        .roots
        .lines()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .collect();
    blocking(move || crate::fs_browse::search_files(&roots, &query.q, query.limit)).await
}

#[derive(Deserialize)]
struct AgentsQuery {
    cwd: Option<String>,
}

async fn agents(
    Path(provider): Path<Provider>,
    Query(query): Query<AgentsQuery>,
) -> Result<Json<crate::fs_browse::AgentsResponse>, ApiError> {
    blocking(move || {
        let cwd = query
            .cwd
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(std::path::PathBuf::from);
        Ok(crate::fs_browse::list_agents(provider, cwd.as_deref()))
    })
    .await
}

#[derive(Deserialize)]
struct GitStatusQuery {
    cwd: String,
}

async fn git_status(
    State(web): State<Web>,
    Query(query): Query<GitStatusQuery>,
) -> Result<Json<crate::git::GitStatus>, ApiError> {
    blocking(move || web.service.git_status(std::path::Path::new(&query.cwd))).await
}

#[derive(Deserialize)]
struct GitDiffQuery {
    cwd: String,
    scope: crate::git::GitDiffScope,
    path: Option<String>,
    commit: Option<String>,
    #[serde(default)]
    full_context: bool,
}

async fn git_diff(
    State(web): State<Web>,
    Query(query): Query<GitDiffQuery>,
) -> Result<Json<crate::git::GitDiff>, ApiError> {
    let request = crate::git::GitDiffRequest {
        scope: query.scope,
        path: query.path,
        commit: query.commit,
        full_context: query.full_context,
    };
    blocking(move || {
        web.service
            .git_diff(std::path::Path::new(&query.cwd), &request)
    })
    .await
}

#[derive(Deserialize)]
struct GitActionRequest {
    cwd: String,
    #[serde(flatten)]
    action: crate::git::GitAction,
}

async fn git_action(
    State(web): State<Web>,
    Json(request): Json<GitActionRequest>,
) -> Result<Json<crate::git::GitActionResult>, ApiError> {
    blocking(move || {
        web.service
            .git_action(std::path::Path::new(&request.cwd), &request.action)
    })
    .await
}

#[derive(Deserialize)]
struct GitCommitMessageRequest {
    cwd: String,
    #[serde(default)]
    amend: bool,
    provider: Option<Provider>,
    model: Option<String>,
    language: Option<String>,
}

async fn git_commit_message(
    State(web): State<Web>,
    Json(request): Json<GitCommitMessageRequest>,
) -> Result<Json<Value>, ApiError> {
    blocking(move || {
        let message = web.service.git_generate_commit_message(
            std::path::Path::new(&request.cwd),
            request.amend,
            request.provider,
            request.model.as_deref(),
            request.language.as_deref(),
        )?;
        Ok(json!({"message": message}))
    })
    .await
}

#[derive(Deserialize)]
struct QuotaResetRequest {
    idempotency_key: String,
}

#[derive(Serialize)]
struct QuotaResetResponse {
    outcome: engine::CodexQuotaResetOutcome,
    message: &'static str,
}

async fn reset_codex_quota(
    Json(request): Json<QuotaResetRequest>,
) -> Result<Json<QuotaResetResponse>, ApiError> {
    let idempotency_key = uuid::Uuid::parse_str(&request.idempotency_key)
        .ok()
        .filter(|key| !key.is_nil())
        .ok_or_else(|| ApiError::Message(StatusCode::BAD_REQUEST, "无效的重置请求标识。".into()))?;
    blocking(move || {
        let outcome = engine::reset_codex_quota(idempotency_key)?;
        Ok(QuotaResetResponse {
            outcome,
            message: outcome.message(),
        })
    })
    .await
}

#[derive(Deserialize)]
struct ModelQuery {
    #[serde(default)]
    refresh: bool,
    #[serde(default)]
    settings: bool,
}

#[derive(Serialize)]
#[serde(untagged)]
enum ModelListing {
    Models(Vec<Model>),
    Catalog(ModelCatalog),
}

async fn models(
    State(web): State<Web>,
    Path(provider): Path<Provider>,
    Query(query): Query<ModelQuery>,
) -> Result<Json<ModelListing>, ApiError> {
    blocking(move || {
        let catalog = web.service.models(provider, query.refresh)?;
        Ok(if query.settings {
            ModelListing::Catalog(catalog)
        } else {
            ModelListing::Models(catalog.models)
        })
    })
    .await
}

async fn routing_settings(
    State(web): State<Web>,
) -> Result<Json<crate::routing::RoutingSettingsPayload>, ApiError> {
    blocking(move || web.service.routing_settings()).await
}

async fn save_routing_settings(
    State(web): State<Web>,
    Json(config): Json<crate::routing::RoutingConfig>,
) -> Result<Json<crate::routing::RoutingSettingsPayload>, ApiError> {
    blocking(move || {
        let saved = web.service.save_routing_config(config)?;
        Ok(crate::routing::RoutingSettingsPayload {
            config: saved,
            presets: crate::routing::preset_intents(),
        })
    })
    .await
}

#[derive(Deserialize)]
struct RoutingGlobalPatch {
    active_group_id: Option<String>,
}

async fn set_active_routing_group(
    State(web): State<Web>,
    Json(patch): Json<RoutingGlobalPatch>,
) -> Result<Json<crate::routing::RoutingSettingsPayload>, ApiError> {
    blocking(move || {
        let saved = web.service.set_active_routing_group(patch.active_group_id)?;
        Ok(crate::routing::RoutingSettingsPayload {
            config: saved,
            presets: crate::routing::preset_intents(),
        })
    })
    .await
}

async fn import_routing_group(
    State(web): State<Web>,
    Json(json): Json<String>,
) -> Result<Json<crate::routing::RoutingGroupImport>, ApiError> {
    blocking(move || web.service.import_routing_group(&json)).await
}

async fn export_routing_group(
    State(web): State<Web>,
    Path(id): Path<String>,
) -> Result<Json<crate::routing::RoutingGroupDocument>, ApiError> {
    blocking(move || web.service.export_routing_group(&id)).await
}

#[derive(Deserialize)]
struct RoutingGroupUpsert {
    group: crate::routing::RoutingGroup,
    #[serde(default)]
    custom_intents: Option<Vec<crate::routing::CustomIntent>>,
}

async fn upsert_routing_group(
    State(web): State<Web>,
    Path(id): Path<String>,
    Json(mut payload): Json<RoutingGroupUpsert>,
) -> Result<Json<crate::routing::RoutingSettingsPayload>, ApiError> {
    blocking(move || {
        if payload.group.id.trim().is_empty() {
            payload.group.id = id;
        }
        let saved = web
            .service
            .upsert_routing_group(payload.group, payload.custom_intents)?;
        Ok(crate::routing::RoutingSettingsPayload {
            config: saved,
            presets: crate::routing::preset_intents(),
        })
    })
    .await
}

async fn delete_routing_group(
    State(web): State<Web>,
    Path(id): Path<String>,
) -> Result<Json<crate::routing::RoutingSettingsPayload>, ApiError> {
    blocking(move || {
        let saved = web.service.delete_routing_group(&id)?;
        Ok(crate::routing::RoutingSettingsPayload {
            config: saved,
            presets: crate::routing::preset_intents(),
        })
    })
    .await
}

async fn permission_mode(
    State(web): State<Web>,
    Path(provider): Path<Provider>,
    Query(target): Query<PermissionTarget>,
) -> Result<Json<Option<String>>, ApiError> {
    blocking(move || web.service.permission_mode(provider, &target)).await
}

#[derive(Deserialize)]
struct PermissionSelection {
    #[serde(flatten)]
    target: PermissionTarget,
    permission_mode: Option<String>,
}

async fn save_permission_mode(
    State(web): State<Web>,
    Path(provider): Path<Provider>,
    Json(selection): Json<PermissionSelection>,
) -> Result<Json<()>, ApiError> {
    blocking(move || {
        web.service.save_permission_mode(
            provider,
            &selection.target,
            selection.permission_mode.as_deref(),
        )
    })
    .await
}

#[derive(Serialize)]
struct History {
    conversation: NaroConversation,
    transcript: Option<WebTranscript>,
    active: Option<RunSummary>,
}

#[derive(Deserialize)]
struct HistoryQuery {
    #[serde(default)]
    refresh: bool,
    since: Option<String>,
}

#[derive(Serialize)]
struct WebTranscript {
    messages: Vec<WebMessage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    agents: Option<Vec<Agent>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning_effort: Option<String>,
    warning: Option<String>,
    revision: Option<String>,
}

#[derive(Serialize)]
struct WebMessage {
    #[serde(flatten)]
    message: Message,
    #[serde(skip_serializing_if = "Option::is_none")]
    rendered: Option<reply::Rendered>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    attachments: Vec<reply::AttachmentPreview>,
}

async fn reference_candidates(
    State(web): State<Web>,
) -> Result<Json<ReferenceCandidates>, ApiError> {
    blocking(move || Ok(ReferenceCandidates { items: web.service.reference_candidates()? })).await
}

async fn reference_target(
    State(web): State<Web>,
    Path(id): Path<String>,
) -> Result<Json<NaroConversation>, ApiError> {
    let Json(target) = blocking(move || web.service.conversation(&id)).await?;
    target.map(Json).ok_or_else(|| ApiError::missing(MISSING_REFERENCE.into()))
}

async fn conversation_transcript(
    State(web): State<Web>,
    Path(id): Path<String>,
    Query(query): Query<HistoryQuery>,
) -> Result<Json<History>, ApiError> {
    blocking(move || {
        let conversation = web
            .service
            .conversation(&id)?
            .ok_or_else(|| "找不到该会话".to_owned())?;
        let history = web
            .service
            .transcript(&id, query.refresh)
            .unwrap_or_else(|warning| Transcript {
                warning: Some(warning),
                ..Transcript::default()
            });
        let history = Some(history).filter(|history| {
            query.refresh
                || query.since.is_none()
                || query.since != web.previews.revision(history.revision.clone())
        });
        let transcript = history.map(|history| {
            let renderer = web.previews.for_workspace(&conversation.cwd);
            WebTranscript {
                messages: history
                    .messages
                    .into_iter()
                    .map(|message| {
                        let rendered = (message.role == Role::Assistant)
                            .then(|| renderer.render_reply(&message.text, &message.work));
                        let attachments = message
                            .attachments
                            .iter()
                            .map(|attachment| web.previews.user_attachment(attachment))
                            .collect();
                        WebMessage {
                            message,
                            rendered,
                            attachments,
                        }
                    })
                    .collect(),
                agents: history.agents,
                model: history.model,
                reasoning_effort: history.reasoning_effort,
                warning: history.warning,
                revision: web.previews.revision(history.revision),
            }
        });
        let active = web.service.active_run(&conversation.id);
        Ok(History {
            conversation,
            transcript,
            active,
        })
    })
    .await
}

async fn agent_detail(
    State(web): State<Web>,
    Path((id, agent_id)): Path<(String, String)>,
) -> Result<Json<AgentDetail>, ApiError> {
    blocking(move || web.service.agent_detail(&id, &agent_id)).await
}

async fn start_turn(
    State(web): State<Web>,
    Extension(source): Extension<RequestSource>,
    Json(request): Json<TurnRequest>,
) -> Result<Json<RunSummary>, ApiError> {
    if !request.context_files.is_empty() && !source.allows_file_access() {
        return Err(ApiError::RemoteFileAccessDisabled);
    }
    let mut request = request;
    if source.is_remote() && orchestration_remote_access(&source).is_err() {
        if let Some(id) = request.conversation_id.clone() {
            let service = web.service.clone();
            if blocking(move || service.is_worker_conversation(&id)).await?.0 {
                orchestration_remote_access(&source)?;
            }
        }
        request.orchestration = Some(crate::orchestration::TurnOrchestration { enabled: false, team_id: None });
    }
    let client_id = source.client_id().map(str::to_owned);
    blocking(move || web.service.start_for_client(request, client_id)).await
}

#[derive(Serialize)]
struct ActivityResponse {
    #[serde(flatten)]
    activity: Activity,
    remote_file_access: bool,
}

async fn activity(
    State(web): State<Web>,
    Extension(source): Extension<RequestSource>,
) -> Result<Json<ActivityResponse>, ApiError> {
    blocking(move || {
        Ok(ActivityResponse {
            activity: web.service.activity(),
            remote_file_access: source.allows_file_access(),
        })
    })
    .await
}

async fn running(State(web): State<Web>) -> Json<Vec<RunSummary>> {
    Json(web.service.running())
}

#[derive(Serialize)]
struct LiveSnapshot {
    #[serde(flatten)]
    snapshot: Snapshot,
    replies: Vec<LiveReply>,
}

#[derive(Serialize)]
struct LiveReply {
    after: Option<String>,
    text: String,
    work: Work,
    rendered: reply::Rendered,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider: Option<Provider>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    routing: Option<crate::routing::TurnRoutingDecision>,
}

async fn turn(
    State(web): State<Web>,
    Path(id): Path<String>,
    RawQuery(query): RawQuery,
) -> Result<Response, ApiError> {
    let run = web.service.run(&id).map_err(ApiError::missing)?;
    if query.as_deref().is_some_and(|query| {
        url::form_urlencoded::parse(query.as_bytes())
            .any(|(key, value)| key == "view" && value == "activity")
    }) {
        return Ok(Json(run.activity_status()).into_response());
    }
    let snapshot = blocking(move || Ok(live_snapshot(&web, run.cwd(), run.snapshot()))).await?;
    Ok(snapshot.into_response())
}

fn live_snapshot(web: &Web, cwd: &std::path::Path, snapshot: Snapshot) -> LiveSnapshot {
    let renderer = web.previews.for_workspace(cwd);
    let replies = snapshot
        .replies()
        .into_iter()
        .filter(|reply| !reply.text.is_empty() || !reply.work.is_empty())
        .map(|reply| {
            let rendered = renderer.render_reply(&reply.text, reply.work);
            LiveReply {
                after: reply.after.map(str::to_owned),
                text: reply.text.into_owned(),
                work: reply.work.clone(),
                rendered,
                provider: reply.provider,
                model: reply.model,
                routing: reply.routing,
            }
        })
        .collect();
    LiveSnapshot { snapshot, replies }
}

async fn follow_up(
    State(web): State<Web>,
    Extension(source): Extension<RequestSource>,
    Path(id): Path<String>,
    Json(request): Json<FollowUpRequest>,
) -> Result<StatusCode, ApiError> {
    let run = web.service.run(&id).map_err(ApiError::missing)?;
    let client_id = source.client_id().map(str::to_owned);
    let _ = blocking(move || web.service.follow_up_for_client(&run, request, client_id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn steer_queued(
    State(web): State<Web>,
    Path((id, message_id)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let run = web.service.run(&id).map_err(ApiError::missing)?;
    run.steer_queued(&message_id)
        .map_err(|error| ApiError::Message(StatusCode::CONFLICT, error))?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
struct WithdrawnMessage {
    prompt: String,
    images: Vec<WithdrawnImage>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    conversation_references: Vec<engine::ConversationReference>,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider: Option<Provider>,
    #[serde(skip_serializing_if = "Option::is_none")]
    options: Option<engine::ModelOptions>,
}

#[derive(Serialize)]
struct WithdrawnImage {
    name: String,
    data: String,
}

async fn withdraw_queued(
    State(web): State<Web>,
    Path((id, message_id)): Path<(String, String)>,
) -> Result<Json<WithdrawnMessage>, ApiError> {
    let run = web.service.run(&id).map_err(ApiError::missing)?;
    let draft = run
        .withdraw_queued(&message_id, false)
        .map_err(|error| ApiError::Message(StatusCode::CONFLICT, error))?;
    Ok(Json(WithdrawnMessage {
        prompt: draft.prompt,
        conversation_references: draft.conversation_references,
        images: draft
            .images
            .iter()
            .map(|image| WithdrawnImage {
                name: image.name().to_owned(),
                data: STANDARD.encode(image.png_bytes()),
            })
            .collect(),
        provider: draft.provider,
        options: draft.options,
    }))
}

async fn image(
    State(web): State<Web>,
    Path((id, index)): Path<(String, usize)>,
) -> Result<Response, ApiError> {
    let run = web.service.run(&id).map_err(ApiError::missing)?;
    let image = run
        .image(index)
        .ok_or_else(|| ApiError::missing("图片不存在或已过期".into()))?;
    Ok((
        [(header::CONTENT_TYPE, image.media_type())],
        image.png_bytes().to_vec(),
    )
        .into_response())
}
async fn preview(
    State(web): State<Web>,
    Extension(source): Extension<RequestSource>,
    Path(key): Path<String>,
) -> Result<Response, ApiError> {
    let image =
        tokio::task::spawn_blocking(move || web.previews.image(&key, source.allows_file_access()))
            .await
            .map_err(|_| {
                ApiError::Message(StatusCode::INTERNAL_SERVER_ERROR, "本机任务失败".into())
            })??
            .ok_or_else(|| ApiError::missing("原图不存在或暂时无法预览".into()))?;
    Ok((
        [(header::CONTENT_TYPE, image.media_type())],
        image.png_bytes().to_vec(),
    )
        .into_response())
}

async fn file_preview(
    State(web): State<Web>,
    Path(key): Path<String>,
) -> Result<Json<reply::FilePreview>, ApiError> {
    tokio::task::spawn_blocking(move || web.previews.file(&key))
        .await
        .map_err(|_| ApiError::Message(StatusCode::INTERNAL_SERVER_ERROR, "本机任务失败".into()))?
        .ok_or_else(|| ApiError::missing("文件预览已失效，请刷新会话。".into()))?
        .map(Json)
        .map_err(|error| ApiError::Message(StatusCode::BAD_REQUEST, error.into()))
}

async fn visualization_preview(
    State(web): State<Web>,
    Path(key): Path<String>,
) -> Result<Json<reply::VisualizationPreview>, ApiError> {
    tokio::task::spawn_blocking(move || web.previews.visualization(&key))
        .await
        .map_err(|_| ApiError::Message(StatusCode::INTERNAL_SERVER_ERROR, "本机任务失败".into()))?
        .ok_or_else(|| ApiError::missing("文件预览已失效，请刷新会话。".into()))?
        .map(Json)
        .map_err(|error| ApiError::Message(StatusCode::BAD_REQUEST, error.into()))
}

async fn stop_turn(State(web): State<Web>, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    web.service.run(&id).map_err(ApiError::missing)?.stop();
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct Decision {
    approval_id: String,
    allow: Option<bool>,
    option_id: Option<String>,
}

async fn approve(
    State(web): State<Web>,
    Extension(source): Extension<RequestSource>,
    Path(id): Path<String>,
    Json(decision): Json<Decision>,
) -> Result<StatusCode, ApiError> {
    if source.is_remote()
        && (web.orchestrator.owns_run(&id))
        && !(decision.allow == Some(false) && decision.option_id.is_none())
    {
        orchestration_remote_access(&source)?;
    }
    let run = web.service.run(&id).map_err(ApiError::missing)?;
    match (decision.allow, decision.option_id) {
        (Some(allow), None) => run.approve(&decision.approval_id, allow),
        (None, Some(option)) => run.approve_option(&decision.approval_id, &option),
        _ => {
            return Err(ApiError::Message(
                StatusCode::BAD_REQUEST,
                "请选择一个审批决定。".into(),
            ));
        }
    }
    .map_err(|error| ApiError::Message(StatusCode::CONFLICT, error))?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct AnswerRequest {
    question_id: String,
    answers: QuestionAnswers,
}

async fn answer(
    State(web): State<Web>,
    Extension(source): Extension<RequestSource>,
    Path(id): Path<String>,
    Json(request): Json<AnswerRequest>,
) -> Result<StatusCode, ApiError> {
    if source.is_remote() && (web.orchestrator.owns_run(&id)) {
        orchestration_remote_access(&source)?;
    }
    let run = web.service.run(&id).map_err(ApiError::missing)?;
    run.answer(&request.question_id, request.answers)
        .map_err(|error| ApiError::Message(StatusCode::CONFLICT, error))?;
    Ok(StatusCode::NO_CONTENT)
}

async fn blocking<T: Serialize + Send + 'static>(
    callback: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<Json<T>, ApiError> {
    tokio::task::spawn_blocking(callback)
        .await
        .map_err(|_| ApiError::Message(StatusCode::INTERNAL_SERVER_ERROR, "本机任务失败".into()))?
        .map(Json)
        .map_err(|error| ApiError::Message(StatusCode::BAD_REQUEST, error))
}

enum ApiError {
    Message(StatusCode, String),
    Coded(StatusCode, &'static str, String),
    RemoteFileAccessDisabled,
    RemoteGitAccessDisabled,
}

impl ApiError {
    fn missing(error: String) -> Self {
        Self::Message(StatusCode::NOT_FOUND, error)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, body) = match self {
            Self::Message(status, error) => (status, json!({"error":error})),
            Self::Coded(status, code, error) => (status, json!({"code":code,"error":error})),
            Self::RemoteFileAccessDisabled => (
                StatusCode::FORBIDDEN,
                json!({
                    "code": REMOTE_FILE_ACCESS_DISABLED_CODE,
                    "error": REMOTE_FILE_ACCESS_DENIED,
                }),
            ),
            Self::RemoteGitAccessDisabled => (
                StatusCode::FORBIDDEN,
                json!({
                    "code": REMOTE_GIT_ACCESS_DISABLED_CODE,
                    "error": REMOTE_GIT_ACCESS_DENIED,
                }),
            ),
        };
        (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
    }
}

#[derive(Deserialize)]
struct OrchestrationFilter {
    provider: Option<Provider>,
    session_id: Option<String>,
}

async fn orchestration_runs(
    State(web): State<Web>,
    Extension(source): Extension<RequestSource>,
    axum::extract::Query(filter): axum::extract::Query<OrchestrationFilter>,
) -> Result<Json<Vec<crate::orchestration::RunSnapshot>>, ApiError> {
    orchestration_remote_access(&source)?;
    blocking(move || {
        let all = web.orchestrator.list_snapshots()?;
        Ok(all
            .into_iter()
            .filter(|s| {
                filter
                    .provider
                    .is_none_or(|p| s.run.coordinator_provider == p)
                    && filter
                        .session_id
                        .as_ref()
                        .is_none_or(|sid| s.run.coordinator_session_id.as_ref() == Some(sid))
            })
            .collect())
    })
    .await
}

async fn orchestration_settings(
    State(web): State<Web>,
) -> Result<Json<Value>, ApiError> {
    blocking(move || {
        let settings = web.orchestrator.settings();
        let engines: Vec<Value> = web
            .orchestrator
            .available_providers()
            .into_iter()
            .map(|p| json!({"id": p, "label": p.label()}))
            .collect();
        Ok(json!({
            "settings": settings,
            "engines": engines,
        }))
    })
    .await
}

async fn orchestration_action(
    State(web): State<Web>,
    Extension(source): Extension<RequestSource>,
    Json(action): Json<crate::orchestration::UiAction>,
) -> Result<Json<Value>, ApiError> {
    let safe = matches!(action.action.as_str(), "stop_worker" | "stop_run")
        || (action.action == "approve"
            && action.allow == Some(false)
            && action.option_id.is_none());
    if !safe {
        orchestration_remote_access(&source)?;
    }
    blocking(move || web.orchestrator.ui_action(action)).await
}

async fn orchestration_teams(
    State(web): State<Web>,
    Extension(source): Extension<RequestSource>,
) -> Result<Json<Value>, ApiError> {
    orchestration_remote_access(&source)?;
    blocking(move || {
        let teams = web.orchestrator.list_teams()?;
        let bindings = web.orchestrator.list_session_team_bindings()?;
        Ok(json!({ "teams": teams, "bindings": bindings }))
    })
    .await
}

async fn orchestration_team_save(
    State(web): State<Web>,
    Extension(source): Extension<RequestSource>,
    Json(team): Json<crate::orchestration::TeamPreset>,
) -> Result<Json<crate::orchestration::TeamPreset>, ApiError> {
    orchestration_remote_access(&source)?;
    blocking(move || web.orchestrator.save_team(team)).await
}

#[derive(Deserialize)]
struct TeamReorderRequest {
    team_ids: Vec<String>,
}

async fn orchestration_team_reorder(
    State(web): State<Web>,
    Extension(source): Extension<RequestSource>,
    Json(req): Json<TeamReorderRequest>,
) -> Result<Json<Value>, ApiError> {
    orchestration_remote_access(&source)?;
    blocking(move || {
        let teams = web.orchestrator.reorder_teams(req.team_ids)?;
        Ok(json!({ "teams": teams }))
    })
    .await
}

#[derive(Deserialize)]
struct TeamDeleteRequest {
    team_id: String,
}

async fn orchestration_team_delete(
    State(web): State<Web>,
    Extension(source): Extension<RequestSource>,
    Json(req): Json<TeamDeleteRequest>,
) -> Result<Json<Value>, ApiError> {
    orchestration_remote_access(&source)?;
    blocking(move || {
        let deleted = web.orchestrator.delete_team(&req.team_id)?;
        Ok(json!({ "deleted": deleted }))
    })
    .await
}

#[derive(Deserialize)]
struct TeamBindRequest {
    provider: Provider,
    session_id: String,
    team_id: Option<String>,
}

async fn orchestration_team_bind(
    State(web): State<Web>,
    Extension(source): Extension<RequestSource>,
    Json(req): Json<TeamBindRequest>,
) -> Result<Json<Value>, ApiError> {
    orchestration_remote_access(&source)?;
    blocking(move || {
        let team_id = req.team_id.as_deref().map(str::trim).unwrap_or("");
        let binding = if team_id.is_empty() {
            web.orchestrator
                .unbind_session_team(req.provider, &req.session_id)?;
            None
        } else {
            Some(web.orchestrator.bind_session_team(
                req.provider,
                req.session_id,
                team_id.to_owned(),
            )?)
        };
        Ok(json!({ "binding": binding }))
    })
    .await
}

#[derive(Deserialize)]
struct ToolCall {
    name: String,
    arguments: Value,
}

async fn orchestration_tool(
    State(web): State<Web>,
    headers: axum::http::HeaderMap,
    Json(call): Json<ToolCall>,
) -> Result<Json<Value>, ApiError> {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .filter(|s| s.len() == 64)
        .ok_or_else(|| {
            ApiError::Message(StatusCode::UNAUTHORIZED, "本轮编排授权缺失或失效".into())
        })?
        .to_owned();
    blocking(move || web.orchestrator.call_tool(&token, &call.name, call.arguments)).await
}

fn orchestration_remote_access(source: &RequestSource) -> Result<(), ApiError> {
    if !source.allows_file_access() {
        return Err(ApiError::RemoteFileAccessDisabled);
    }
    if source.is_remote() && !crate::settings::remote_git_access() {
        return Err(ApiError::RemoteGitAccessDisabled);
    }
    Ok(())
}
