use super::{ApiError, RequestSource, Web, remote};
use crate::service::task_share::{self, PublicProgress, ShareContent};
use axum::{
    Extension, Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;

pub(super) const PROGRESS_PATH: &str = "/api/share/progress";
pub(super) const TOKEN_HEADER: &str = "X-Naro-Share-Token";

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
    fn task_share_url_base(&self) -> Option<String> {
        let address = self.remote.status().device_url?;
        let url = remote::device_url(&address).ok()?;
        (url.path() != "/").then_some(address)
    }

    fn task_share_settings(&self, id: &str) -> Result<ShareSettings, String> {
        let share = self.service.task_share(id)?.ok_or("找不到该会话")?;
        let base = self.task_share_url_base();
        let active = share.map(|share| {
            let url = base
                .as_ref()
                .zip(self.auth.remote_account())
                .map(|(base, account)| {
                    let tag = route_tag(
                        &self.auth.relay_device_key(),
                        &account.user_id,
                        &share.token,
                    );
                    format!("{base}share/#t={}.{}", share.token, tag)
                });
            ShareLink {
                title: share.title,
                url,
                content: share.content,
            }
        });
        Ok(ShareSettings {
            active,
            relay_configured: base.is_some(),
        })
    }

    fn change_task_share(&self, id: &str, action: ShareAction) -> Result<ShareSettings, String> {
        match action {
            ShareAction::Enable { title, content } => {
                if self.task_share_url_base().is_none() {
                    return Err("请先在目标电脑启用 Naro 远程连接。".into());
                }
                if !self.service.enable_task_share(id, &title, content)? {
                    return Err("找不到该会话".into());
                }
            }
            ShareAction::Disable => self.service.disable_task_share(id)?,
        }
        self.task_share_settings(id)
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

fn route_tag(key: &[u8; 32], owner: &str, token: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts a 32-byte key");
    mac.update(format!("naro-task-share-v1\0{owner}\0{token}").as_bytes());
    URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes())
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
    super::blocking(move || web.service.public_task_progress(&token))
        .await?
        .0
        .map(Json)
        .ok_or_else(missing)
}
