use super::{ApiError, RequestSource, Web, auth::Auth, blocking, remote::Remote};
use crate::{
    engine::ConversationReference,
    service::references::{MISSING_REFERENCE, ReferenceRead},
};
use axum::{
    Extension, Json,
    extract::{Path, State},
    http::StatusCode,
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sha2::Sha256;
use std::{io::Read, sync::Arc, time::Duration};

pub(super) const PEER_PATH: &str = "/api/conversation-references/peer";
pub(super) const PEER_HEADER: &str = "X-Naro-Reference-Peer";
const RELAY_PATH: &str = "/api/reference-link/read";
const MAX_RESPONSE_BYTES: u64 = 160 * 1024;
const REQUIRE_RELAY: &str = "两台电脑需要连接到同一个 Naro 中继，才能跨设备引用会话。";
const SOURCE_OFFLINE: &str = "来源设备离线。设备上线后可以重试。";
const ACCESS_EXPIRED: &str = "会话引用授权已失效。";

#[derive(Clone)]
pub(crate) struct ReferenceNetwork {
    auth: Arc<Auth>,
    remote: Remote,
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct ReferenceContext {
    pub device_id: String,
    pub device_name: String,
    pub relay_origin: Option<String>,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct ReferenceLinkRequest {
    pub device_id: String,
    pub grant: String,
}

#[derive(Deserialize)]
pub(super) struct GrantRequest {
    destination_device_id: String,
}

#[derive(Deserialize, Serialize)]
struct GrantClaim {
    destination_device_id: String,
    conversation_id: String,
    client_id: Option<String>,
    account_id: String,
}

#[derive(Deserialize)]
pub(super) struct PeerRequest {
    destination_device_id: String,
    grant: String,
    query: Option<ReferenceRead>,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct ReferenceSource {
    pub conversation_id: String,
    pub title: String,
    pub device_id: String,
    pub device_name: String,
}

pub(crate) fn valid_device_id(value: &str) -> bool {
    value.len() == 32
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl ReferenceNetwork {
    pub(super) fn new(auth: Arc<Auth>, remote: Remote) -> Self {
        Self { auth, remote }
    }

    pub(crate) fn context(&self) -> ReferenceContext {
        ReferenceContext {
            device_id: self.auth.device_id(),
            device_name: self.remote.device_name().into(),
            relay_origin: self.auth.remote_account().map(|account| account.relay_url),
        }
    }

    pub(crate) fn grant(
        &self,
        conversation_id: &str,
        destination: &str,
        client_id: Option<&str>,
    ) -> Result<String, String> {
        if !valid_device_id(destination) || destination == self.auth.device_id() {
            return Err("目标设备无效。".into());
        }
        let account = self.auth.remote_account().ok_or(REQUIRE_RELAY)?;
        let claim = GrantClaim {
            destination_device_id: destination.into(),
            conversation_id: conversation_id.into(),
            client_id: client_id.map(str::to_owned),
            account_id: account.user_id,
        };
        let encoded =
            URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claim).map_err(|_| ACCESS_EXPIRED)?);
        let inner = self
            .auth
            .sign_reference_claim(&encoded)
            .finalize()
            .into_bytes();
        let signed = format!("{encoded}.{}", URL_SAFE_NO_PAD.encode(inner));
        // The relay can prefilter grants. Only the source host can issue the inner signature.
        let mut relay_tag = Hmac::<Sha256>::new_from_slice(&self.auth.relay_device_key()).unwrap();
        relay_tag.update(b"naro-reference-relay:v1\0");
        relay_tag.update(signed.as_bytes());
        Ok(format!(
            "{signed}.{}",
            URL_SAFE_NO_PAD.encode(relay_tag.finalize().into_bytes())
        ))
    }

    fn verify(&self, grant: &str, destination: &str) -> Result<GrantClaim, String> {
        let (inner, _) = grant.rsplit_once('.').ok_or(ACCESS_EXPIRED)?;
        let (encoded, signature) = inner.split_once('.').ok_or(ACCESS_EXPIRED)?;
        let signature = URL_SAFE_NO_PAD
            .decode(signature)
            .map_err(|_| ACCESS_EXPIRED)?;
        self.auth
            .sign_reference_claim(encoded)
            .verify_slice(&signature)
            .map_err(|_| ACCESS_EXPIRED)?;
        let bytes = URL_SAFE_NO_PAD
            .decode(encoded)
            .map_err(|_| ACCESS_EXPIRED)?;
        let claim: GrantClaim = serde_json::from_slice(&bytes).map_err(|_| ACCESS_EXPIRED)?;
        if claim.destination_device_id != destination
            || self
                .auth
                .remote_account()
                .is_none_or(|account| account.user_id != claim.account_id)
            || claim
                .client_id
                .as_deref()
                .is_some_and(|id| !self.auth.is_client_active(id))
        {
            return Err(ACCESS_EXPIRED.into());
        }
        Ok(claim)
    }

    pub(crate) fn source(
        &self,
        request: &ReferenceLinkRequest,
    ) -> Result<(ReferenceSource, String), String> {
        let origin = self.context().relay_origin.ok_or(REQUIRE_RELAY)?;
        let source: ReferenceSource =
            self.pull(&request.device_id, &origin, &request.grant, None)?;
        if source.device_id != request.device_id
            || !crate::engine::likely_id(&source.conversation_id)
        {
            return Err(MISSING_REFERENCE.into());
        }
        Ok((source, origin))
    }

    pub(crate) fn pull<T: DeserializeOwned>(
        &self,
        device_id: &str,
        relay_origin: &str,
        grant: &str,
        query: Option<&ReferenceRead>,
    ) -> Result<T, String> {
        if !valid_device_id(device_id) || grant.len() > 2048 {
            return Err(ACCESS_EXPIRED.into());
        }
        // Only send the device bearer to the relay already trusted by this host.
        let account = self
            .auth
            .remote_account()
            .filter(|account| account.relay_url == relay_origin)
            .ok_or(REQUIRE_RELAY)?;
        let client = reqwest::blocking::Client::builder()
            .connect_timeout(Duration::from_secs(4))
            .timeout(Duration::from_secs(12))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| SOURCE_OFFLINE)?;
        let response = client
            .post(format!("{relay_origin}{RELAY_PATH}"))
            .bearer_auth(&account.relay_token)
            .header("X-Naro-Device-Id", self.auth.device_id())
            .json(&json!({"device_id": device_id, "grant":grant, "query":query}))
            .send()
            .map_err(|_| SOURCE_OFFLINE)?;
        let status = response.status();
        let mut bytes = Vec::new();
        response
            .take(MAX_RESPONSE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| SOURCE_OFFLINE)?;
        if bytes.len() as u64 > MAX_RESPONSE_BYTES {
            return Err("来源设备返回的引用内容过大。".into());
        }
        if !status.is_success() {
            let body: Value = serde_json::from_slice(&bytes).unwrap_or_default();
            if body["online"] == false {
                return Err(SOURCE_OFFLINE.into());
            }
            return Err(body["error"].as_str().unwrap_or(ACCESS_EXPIRED).to_owned());
        }
        serde_json::from_slice(&bytes).map_err(|_| "无法读取来源会话。".into())
    }
}

pub(super) async fn context(State(web): State<Web>) -> Json<ReferenceContext> {
    Json(ReferenceNetwork::new(web.auth, web.remote).context())
}

pub(super) async fn grant(
    State(web): State<Web>,
    Extension(source): Extension<RequestSource>,
    Path(id): Path<String>,
    Json(request): Json<GrantRequest>,
) -> Result<Json<Value>, ApiError> {
    blocking(move || {
        let grant = web.service.issue_reference_grant(
            &id,
            &request.destination_device_id,
            source.client_id(),
        )?;
        Ok(json!({"grant":grant}))
    })
    .await
}

pub(super) async fn link(
    State(web): State<Web>,
    Extension(source): Extension<RequestSource>,
    Json(request): Json<ReferenceLinkRequest>,
) -> Result<Json<ConversationReference>, ApiError> {
    blocking(move || {
        web.service
            .link_remote_reference(request, source.client_id())
    })
    .await
}

pub(super) async fn peer(
    State(web): State<Web>,
    Json(request): Json<PeerRequest>,
) -> Result<Json<Value>, ApiError> {
    let network = ReferenceNetwork::new(web.auth, web.remote);
    let claim = network
        .verify(&request.grant, &request.destination_device_id)
        .map_err(|error| ApiError::Message(StatusCode::FORBIDDEN, error))?;
    let id = claim.conversation_id;
    let value = tokio::task::spawn_blocking(move || {
        let Some(conversation) = web
            .service
            .conversation(&id)
            .map_err(|error| ApiError::Message(StatusCode::BAD_REQUEST, error))?
        else {
            return Err(ApiError::missing(MISSING_REFERENCE.into()));
        };
        if let Some(mut query) = request.query {
            query.conversation_id = id;
            return web
                .service
                .read_local_reference(query)
                .map_err(|error| ApiError::Message(StatusCode::BAD_REQUEST, error));
        }
        let identity = network.context();
        Ok(json!(ReferenceSource {
            conversation_id: id,
            title: conversation.title,
            device_id: identity.device_id,
            device_name: identity.device_name,
        }))
    })
    .await
    .map_err(|_| ApiError::Message(StatusCode::INTERNAL_SERVER_ERROR, "本机任务失败".into()))??;
    Ok(Json(value))
}
