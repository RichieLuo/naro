use super::{ApiError, RemoteAccount, RequestSource, Web, remote};
use crate::service::task_share::{self, PublicProgress, ShareContent};
use crate::service::{RunRevision, Service};
use axum::{
    Extension, Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{
        IntoResponse, Response,
        sse::{Event, KeepAlive, Sse},
    },
};
use futures_util::stream::unfold;
use reqwest::{Method, blocking::Client, redirect::Policy};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::time::Duration;
use tokio::sync::watch;

pub(super) const EVENTS_PATH: &str = "/api/share/events";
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

fn missing_share() -> ApiError {
    ApiError::missing("分享链接无效或已关闭。".into())
}

fn share_token(headers: &HeaderMap) -> Result<String, ApiError> {
    headers
        .get(TOKEN_HEADER)
        .and_then(|value| value.to_str().ok())
        .filter(|value| task_share::valid_token(value))
        .map(str::to_owned)
        .ok_or_else(missing_share)
}

fn render_progress(service: &Service, token: &str) -> Result<Option<PublicProgress>, String> {
    let mut progress = service.public_task_progress(token)?;
    if let Some(progress) = &mut progress {
        progress.render_replies(super::reply::render_read_only_markdown);
    }
    Ok(progress)
}

// Checkpoints and patches are produced by the host. The relay keeps a bounded
// replay window and broadcasts these frames unchanged, without decoding JSON.
const MAX_SHARE_PATCHES: usize = 16;

#[derive(Default)]
struct ShareFrames {
    previous: Option<serde_json::Value>,
    checkpoint_size: usize,
    patch_bytes: usize,
    patch_count: usize,
}

impl ShareFrames {
    fn next(&mut self, next: serde_json::Value) -> Result<Option<Event>, serde_json::Error> {
        if self.previous.as_ref() == Some(&next) {
            return Ok(None);
        }
        let patch = self
            .previous
            .as_ref()
            .filter(|_| self.patch_count < MAX_SHARE_PATCHES)
            .and_then(|previous| share_patch(previous, &next))
            .map(|patch| serde_json::to_string(&patch))
            .transpose()?;
        self.previous = Some(next);
        if let Some(patch) = patch
            // Budget includes the SSE envelope, which is retained by the relay.
            && self.patch_bytes + patch.len() + 32 < self.checkpoint_size
        {
            self.patch_count += 1;
            self.patch_bytes += patch.len() + 32;
            return Ok(Some(Event::default().event("patch").data(patch)));
        }
        let snapshot = serde_json::to_string(self.previous.as_ref().unwrap())?;
        self.checkpoint_size = snapshot.len();
        self.patch_bytes = 0;
        self.patch_count = 0;
        Ok(Some(Event::default().event("snapshot").data(snapshot)))
    }
}

fn share_patch(before: &serde_json::Value, after: &serde_json::Value) -> Option<serde_json::Value> {
    let before = before.as_object()?;
    let after = after.as_object()?;
    // If a field disappeared, send a checkpoint so old clients cannot retain it.
    if before.keys().any(|key| !after.contains_key(key)) {
        return None;
    }
    let mut patch = serde_json::Map::new();
    for (key, value) in after {
        if before.get(key) == Some(value) {
            continue;
        }
        if key == "turns" {
            let old = before.get(key)?.as_array()?;
            let new = value.as_array()?;
            let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
            patch.insert(
                "turn_tail".into(),
                serde_json::json!({"from": prefix, "items": &new[prefix..]}),
            );
        } else {
            patch.insert(key.clone(), value.clone());
        }
    }
    Some(serde_json::Value::Object(patch))
}

struct ShareStream {
    service: Service,
    token: String,
    conversation: String,
    changes: watch::Receiver<u64>,
    run_changes: Option<watch::Receiver<RunRevision>>,
    frames: ShareFrames,
    finished: bool,
}

pub(super) async fn events(
    State(web): State<Web>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let token = share_token(&headers)?;
    let service = web.service;
    let lookup = service.clone();
    let code = token.clone();
    let changes = service.subscribe_task_share_changes();
    let conversation = super::blocking(move || lookup.task_share_conversation(&code))
        .await?
        .0
        .ok_or_else(missing_share)?;
    let stream = unfold(
        ShareStream {
            service,
            token,
            conversation,
            changes,
            run_changes: None,
            frames: ShareFrames::default(),
            finished: false,
        },
        |mut state| async move {
            let event = state.next().await?;
            Some((Ok::<_, std::convert::Infallible>(event), state))
        },
    );
    Ok(Sse::new(stream)
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(10)))
        .into_response())
}

impl ShareStream {
    async fn next(&mut self) -> Option<Event> {
        if self.finished {
            return None;
        }
        loop {
            if self.frames.previous.is_some() {
                let run_changes = &mut self.run_changes;
                let coalesce = tokio::select! {
                    result = self.changes.changed() => { result.ok()?; false }
                    result = async {
                        match run_changes {
                            Some(changes) => changes.changed().await.ok(),
                            None => std::future::pending().await,
                        }
                    } => result.is_some(),
                };
                if coalesce {
                    tokio::time::sleep(Duration::from_millis(750)).await;
                }
            }
            // Subscribe before reading to catch a change that arrives during serialization.
            self.changes.borrow_and_update();
            let service = self.service.clone();
            let token = self.token.clone();
            let conversation = self.conversation.clone();
            let mut frames = std::mem::take(&mut self.frames);
            let result = tokio::task::spawn_blocking(move || {
                let run_changes = service
                    .active_run(&conversation)
                    .and_then(|run| service.run(&run.id).ok())
                    .map(|run| run.subscribe());
                let Some(progress) = render_progress(&service, &token)? else {
                    return Ok(None);
                };
                let value = serde_json::to_value(progress).map_err(|error| error.to_string())?;
                let event = frames.next(value).map_err(|error| error.to_string())?;
                Ok::<_, String>(Some((run_changes, frames, event)))
            })
            .await;
            match result {
                Ok(Ok(Some((run_changes, frames, event)))) => {
                    self.run_changes = run_changes;
                    self.frames = frames;
                    if event.is_some() {
                        return event;
                    }
                }
                Ok(Ok(None)) => {
                    self.finished = true;
                    return Some(Event::default().event("revoked").data("{}"));
                }
                _ => return None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_share_host_emits_patches_and_bounded_checkpoints() {
        use serde_json::json;
        let mut frames = ShareFrames::default();
        let initial =
            json!({"title":"x".repeat(4096), "status":"running", "turns":[{"user":"first"}]});
        let initial_event = frames.next(initial.clone()).unwrap().unwrap();
        assert!(format!("{initial_event:?}").contains("event: snapshot"));
        assert!(frames.next(initial.clone()).unwrap().is_none());
        let mut updated = initial.clone();
        updated["turns"] = json!([{"user":"first"}, {"assistant_html":"<p>second</p>"}]);
        let patch = share_patch(&initial, &updated).unwrap();
        assert_eq!(
            patch,
            json!({"turn_tail":{"from":1,"items":[{"assistant_html":"<p>second</p>"}]}})
        );
        let update = frames.next(updated.clone()).unwrap().unwrap();
        assert!(format!("{update:?}").contains("event: patch"));
        for count in 1..MAX_SHARE_PATCHES {
            updated["status"] = json!(count);
            let event = frames.next(updated.clone()).unwrap().unwrap();
            assert!(format!("{event:?}").contains("event: patch"));
        }
        updated["status"] = json!("complete");
        let event = frames.next(updated).unwrap().unwrap();
        assert!(format!("{event:?}").contains("event: snapshot"));
        assert_eq!(frames.patch_count, 0);
    }

    #[test]
    fn task_share_stream_is_idle_until_change_and_wakes_on_revoke() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        rt.block_on(async {
            let (_directory, service) = task_share::tests::fixture();
            service
                .enable_task_share("conversation", "Shared", ShareContent::default())
                .unwrap();
            let token = service
                .task_share("conversation")
                .unwrap()
                .unwrap()
                .unwrap()
                .token;
            let mut stream = ShareStream {
                changes: service.subscribe_task_share_changes(),
                service: service.clone(),
                token,
                conversation: "conversation".into(),
                run_changes: None,
                frames: ShareFrames::default(),
                finished: false,
            };
            let snapshot = stream.next().await.unwrap();
            assert!(format!("{snapshot:?}").contains("snapshot"));
            assert!(
                tokio::time::timeout(Duration::from_millis(25), stream.next())
                    .await
                    .is_err()
            );
            service.disable_task_share("conversation").unwrap();
            let revoked = tokio::time::timeout(Duration::from_secs(1), stream.next())
                .await
                .unwrap()
                .unwrap();
            assert!(format!("{revoked:?}").contains("revoked"));
            assert!(stream.next().await.is_none());
        });
    }
}
