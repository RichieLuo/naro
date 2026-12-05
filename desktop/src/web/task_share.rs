use super::{ApiError, RemoteAccount, RequestSource, Web, remote};
use crate::service::task_share::{self, PublicProgress, ShareContent};
use axum::{
    Extension, Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
};
use reqwest::{Method, blocking::Client, redirect::Policy};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::time::Duration;

pub(super) const PROGRESS_PATH: &str = "/api/share/progress";
pub(super) const TOKEN_HEADER: &str = "X-Naro-Share-Token";
static SHARE_CHANGE: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct ShareSettings {
    pub active: Option<ShareLink>,
    pub relay_configured: bool,
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct ShareLink {
    pub title: String,
    pub url: Option<String>,
    pub content: ShareContent,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub(crate) enum ShareAction {
    Enable {
        title: String,
        #[serde(default)]
        content: ShareContent,
    },
    Disable,
}

impl super::Gateway {
    pub(crate) fn task_share_request(
        &self,
    ) -> impl FnOnce(&str, Option<ShareAction>) -> Result<ShareSettings, String> + Send + 'static
    {
        let web = self.web.clone();
        move |id, action| match action {
            Some(action) => web.change_task_share(id, action),
            None => web.task_share_settings(id),
        }
    }
}

impl Web {
    fn task_share_account(&self) -> Option<RemoteAccount> {
        let account = self.auth.remote_account()?;
        let relay = remote::normalize(&account.relay_url).ok()?;
        (self.remote.status().url.as_deref() == Some(relay.as_str())
            && account.device_id == self.remote.device_id())
        .then_some(account)
    }

    fn task_share_settings(&self, id: &str) -> Result<ShareSettings, String> {
        let _change = SHARE_CHANGE.lock().unwrap();
        self.read_task_share_settings(id, true)
    }

    fn read_task_share_settings(&self, id: &str, register: bool) -> Result<ShareSettings, String> {
        let share = self.service.task_share(id)?.ok_or("找不到该会话")?;
        let account = self.task_share_account();
        let active = share.map(|share| {
            let url = account.as_ref().and_then(|account| {
                // Re-register idempotently to upgrade existing shares and to recover a relay mapping.
                if register && update_relay_mapping(account, Method::POST, &share.token).is_err() {
                    return None;
                }
                let relay = remote::normalize(&account.relay_url).ok()?;
                Some(format!("{relay}/share/#t={}", share.token))
            });
            ShareLink {
                title: share.title,
                url,
                content: share.content,
            }
        });
        Ok(ShareSettings {
            active,
            relay_configured: account.is_some(),
        })
    }

    fn change_task_share(&self, id: &str, action: ShareAction) -> Result<ShareSettings, String> {
        let _change = SHARE_CHANGE.lock().unwrap();
        let previous = self.service.task_share(id)?.ok_or("找不到该会话")?;
        match action {
            ShareAction::Enable { title, content } => {
                let account = self
                    .task_share_account()
                    .ok_or("请先在目标电脑启用 Naro 远程连接。")?;
                if !self.service.enable_task_share(id, &title, content)? {
                    return Err("找不到该会话".into());
                }
                let share = self
                    .service
                    .task_share(id)?
                    .flatten()
                    .ok_or("找不到该会话")?;
                if let Err(error) = update_relay_mapping(&account, Method::POST, &share.token) {
                    if previous.is_none() {
                        self.service.disable_task_share(id)?;
                    }
                    return Err(error);
                }
            }
            ShareAction::Disable => {
                // Revoke on the host first even if the relay cannot be reached for cleanup.
                self.service.disable_task_share(id)?;
                if let Some((share, account)) = previous.zip(self.task_share_account()) {
                    let _ = update_relay_mapping(&account, Method::DELETE, &share.token);
                }
            }
        }
        self.read_task_share_settings(id, false)
    }

    fn require_share_owner(&self, source: &RequestSource) -> Result<(), ApiError> {
        if !source.is_remote()
            || self
                .auth
                .remote_account()
                .as_ref()
                .is_some_and(|account| source.remote_user_id() == Some(account.user_id.as_str()))
        {
            return Ok(());
        }
        Err(ApiError::Message(
            StatusCode::FORBIDDEN,
            "只有目标电脑的所有者可以管理任务分享。".into(),
        ))
    }
}

fn update_relay_mapping(
    account: &RemoteAccount,
    method: Method,
    token: &str,
) -> Result<(), String> {
    let relay = remote::normalize(&account.relay_url)?;
    let unavailable = || "无法在中继更新分享，请确认中继已更新且连接正常。".to_owned();
    Client::builder()
        .timeout(Duration::from_secs(5))
        .redirect(Policy::none())
        .build()
        .map_err(|_| unavailable())?
        .request(
            method,
            format!("{relay}/relay/devices/{}/task-share", account.device_id),
        )
        .bearer_auth(&account.relay_token)
        .header(
            "X-Naro-Share-Code-Hash",
            format!("{:x}", Sha256::digest(token.as_bytes())),
        )
        .send()
        .map_err(|_| unavailable())?
        .error_for_status()
        .map_err(|_| unavailable())
        .and_then(|response| {
            if response.status() == StatusCode::NO_CONTENT {
                Ok(())
            } else {
                Err(unavailable())
            }
        })
}

pub(super) async fn settings(
    State(web): State<Web>,
    Extension(source): Extension<RequestSource>,
    Path(id): Path<String>,
) -> Result<Json<ShareSettings>, ApiError> {
    web.require_share_owner(&source)?;
    super::blocking(move || web.task_share_settings(&id)).await
}

pub(super) async fn change(
    State(web): State<Web>,
    Extension(source): Extension<RequestSource>,
    Path(id): Path<String>,
    Json(action): Json<ShareAction>,
) -> Result<Json<ShareSettings>, ApiError> {
    web.require_share_owner(&source)?;
    super::blocking(move || web.change_task_share(&id, action)).await
}

pub(super) async fn progress(
    State(web): State<Web>,
    headers: HeaderMap,
) -> Result<Json<PublicProgress>, ApiError> {
    let missing = || ApiError::missing("分享链接无效或已关闭。".into());
    let token = headers
        .get(TOKEN_HEADER)
        .and_then(|value| value.to_str().ok())
        .filter(|value| task_share::valid_token(value))
        .ok_or_else(missing)?
        .to_owned();
    super::blocking(move || {
        let mut progress = web.service.public_task_progress(&token)?;
        if let Some(progress) = &mut progress {
            progress.render_replies(super::reply::render_read_only_markdown);
        }
        Ok(progress)
    })
    .await?
    .0
    .map(Json)
    .ok_or_else(missing)
}
