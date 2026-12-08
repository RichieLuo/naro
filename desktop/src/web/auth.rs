use axum::http::{HeaderMap, StatusCode, header};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::{Hmac, Mac};
use ring::{
    rand::{SecureRandom, SystemRandom},
    signature::{ECDSA_P256_SHA256_FIXED, ED25519, UnparsedPublicKey},
};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, OpenOptions},
    io::Write,
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant, SystemTime},
};
use tokio::sync::watch;

pub const LOCAL_COOKIE: &str = "narolink";
pub const REMOTE_COOKIE_V2: &str = "narolink_v2";
const LIFETIME: u64 = 30 * 24 * 60 * 60;
pub const DEFAULT_PAIRING_WINDOW_SECS: u64 = 120;
const CHALLENGE_TTL_SECS: u64 = 30;
const APPROVED_PICKUP_TTL_SECS: u64 = 60;
const RENEW_CHALLENGE_TTL_SECS: u64 = 30;
const REMOTE_ACCOUNT_FILE: &str = "remote-account.json";
const CLIENTS_DB_FILE: &str = "authorized-clients.db";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct RemoteAccount {
    pub relay_url: String,
    pub user_id: String,
    pub provider: String,
    pub session_token: String,
    pub device_id: String,
    pub device_url: String,
    pub relay_token: String,
    #[serde(default)]
    pub acknowledged_relay_url: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AuthorizedClient {
    pub client_id: String,
    pub name: String,
    pub client_type: String,
    pub public_key_alg: String,
    pub public_key: String,
    // Account that paired the client. Kept under the original database and API field name.
    pub owner_user_id: String,
    pub authorized_at: u64,
    pub last_used_at: u64,
    pub status: String, // "active" | "revoked"
    pub revoked_at: Option<u64>,
    pub session_epoch: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PairingWindowStatus {
    pub active: bool,
    pub invite_id: Option<String>,
    pub invite_secret: Option<String>,
    pub invite_link: Option<String>,
    pub expires_at: Option<u64>,
    pub remaining_secs: u64,
    pub pending: Option<PendingPairingView>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PendingPairingView {
    pub request_id: String,
    pub client_name: String,
    pub client_type: String,
    pub verification_code: String,
    pub requested_at: u64,
}

#[derive(Debug, Deserialize)]
pub struct PairChallengeRequest {
    #[serde(default)]
    pub invite_id: String,
    #[serde(default)]
    pub invite_secret: String,
    pub client_name: String,
    pub client_type: String,
    pub public_key_alg: String,
    pub public_key: String,
}

#[derive(Debug, Serialize)]
pub struct PairChallengeResponse {
    pub request_id: String,
    pub challenge_nonce: String,
    pub device_id: String,
    pub expires_in: u64,
}

#[derive(Debug, Deserialize)]
pub struct PairSubmitRequest {
    pub request_id: String,
    #[serde(default)]
    pub invite_id: String,
    #[serde(default)]
    pub invite_secret: String,
    pub signature: String,
}

#[derive(Debug, Serialize)]
pub struct PairSubmitResponse {
    pub request_id: String,
    pub status: &'static str,
    pub verification_code: String,
}

#[derive(Debug, Deserialize)]
pub struct PairCompleteRequest {
    pub request_id: String,
    pub timestamp: u64,
    pub signature: String,
}

#[derive(Debug, Deserialize)]
pub struct RenewChallengeRequest {
    pub client_id: String,
}

#[derive(Debug, Serialize)]
pub struct RenewChallengeResponse {
    pub challenge_id: String,
    pub challenge_nonce: String,
    pub expires_in: u64,
}

#[derive(Debug, Deserialize)]
pub struct RenewCompleteRequest {
    pub client_id: String,
    pub challenge_id: String,
    pub signature: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteAuthError {
    PairingRequired,
    ReauthRequired,
    DeviceRevoked,
    OwnerMismatch,
}

impl RemoteAuthError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::PairingRequired => "pairing_required",
            Self::ReauthRequired => "reauth_required",
            Self::DeviceRevoked => "device_revoked",
            Self::OwnerMismatch => "owner_mismatch",
        }
    }

    pub fn message(&self) -> &'static str {
        match self {
            Self::PairingRequired => "此设备尚未获得目标电脑授权，请先配对。",
            Self::ReauthRequired => "旧版配对凭证已失效，请升级客户端并重新配对。",
            Self::DeviceRevoked => "此设备已被目标电脑撤销授权。",
            Self::OwnerMismatch => "当前登录账号与配对授权不一致。",
        }
    }
}

struct ActiveInvite {
    invite_id: String,
    invite_secret: String,
    host_user_id: Option<String>,
    expires_at_instant: Instant,
    expires_at_unix: u64,
    state: InviteState,
}

enum InviteState {
    Open,
    PendingApproval(PendingPairing),
    Consumed,
}

#[derive(Clone)]
struct PendingPairing {
    request_id: String,
    #[allow(dead_code)]
    invite_id: String,
    user_id: String,
    client_name: String,
    client_type: String,
    public_key_alg: String,
    public_key_bytes: Vec<u8>,
    public_key_b64: String,
    verification_code: String,
    requested_at: u64,
}

struct PendingChallenge {
    invite_id: String,
    user_id: String,
    client_name: String,
    client_type: String,
    public_key_alg: String,
    public_key_bytes: Vec<u8>,
    public_key_b64: String,
    challenge_nonce: String,
    expires_at: Instant,
}

struct CompletedPairing {
    user_id: String,
    public_key_alg: String,
    public_key_bytes: Vec<u8>,
    outcome: PairingOutcome,
    expires_at: Instant,
}

enum PairingOutcome {
    Approved {
        client_id: String,
        cookie_token: String,
        expires_at: u64,
    },
    Denied,
}

struct RenewChallenge {
    client_id: String,
    user_id: String,
    nonce: String,
    expires_at: Instant,
}

struct PairingState {
    invite: Option<ActiveInvite>,
    challenges: HashMap<String, PendingChallenge>,
    completed: HashMap<String, CompletedPairing>,
    renew_challenges: HashMap<String, RenewChallenge>,
}

impl Default for PairingState {
    fn default() -> Self {
        Self {
            invite: None,
            challenges: HashMap::new(),
            completed: HashMap::new(),
            renew_challenges: HashMap::new(),
        }
    }
}

struct ClientsStore {
    conn: Connection,
    active_cache: HashMap<String, AuthorizedClient>,
    last_touch: HashMap<String, u64>,
}

pub(crate) struct Auth {
    root: PathBuf,
    key: [u8; 32],
    rng: SystemRandom,
    attempts: Mutex<(Instant, u32)>,
    remote_attempts: Mutex<(Instant, u32)>,
    pairing: Mutex<PairingState>,
    clients: Mutex<ClientsStore>,
    account: Mutex<Option<RemoteAccount>>,
    revocation_tx: watch::Sender<u64>,
}

impl Auth {
    pub fn load() -> Result<Self, String> {
        let root = crate::settings::state_dir()?;
        Self::load_from_dir(root)
    }

    pub fn load_from_dir(root: PathBuf) -> Result<Self, String> {
        fs::create_dir_all(&root).map_err(|error| error.to_string())?;
        let file = root.join("pairing.key");
        let key = match fs::read(&file) {
            Ok(key) => key,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let key = [
                    uuid::Uuid::new_v4().into_bytes(),
                    uuid::Uuid::new_v4().into_bytes(),
                ]
                .concat();
                write_private_file(&file, &key, true)?;
                key
            }
            Err(error) => return Err(error.to_string()),
        };
        let key: [u8; 32] = key.try_into().map_err(|_| "Naro 配对密钥格式无效")?;
        let clients = open_clients_store(&root)?;
        let account = load_remote_account(&root);
        let (revocation_tx, _) = watch::channel(0u64);
        Ok(Self {
            root,
            key,
            rng: SystemRandom::new(),
            attempts: Mutex::new((Instant::now(), 0)),
            remote_attempts: Mutex::new((Instant::now(), 0)),
            pairing: Mutex::new(PairingState::default()),
            clients: Mutex::new(clients),
            account: Mutex::new(account),
            revocation_tx,
        })
    }

    fn mac(&self, input: &str) -> Hmac<Sha256> {
        let mut mac =
            Hmac::<Sha256>::new_from_slice(&self.key).expect("HMAC accepts a 32-byte key");
        mac.update(input.as_bytes());
        mac
    }

    pub(crate) fn relay_device_key(&self) -> [u8; 32] {
        self.mac("relay-device-key:v1")
            .finalize()
            .into_bytes()
            .into()
    }

    pub(super) fn sign_reference_claim(&self, encoded: &str) -> Hmac<Sha256> {
        self.mac(&format!("naro-reference-claim:v1\0{encoded}"))
    }

    pub fn device_id(&self) -> String {
        let key = self.relay_device_key();
        let digest = Sha256::digest(key);
        hex_lower(&digest[..16])
    }

    fn random_bytes(&self, len: usize) -> Result<Vec<u8>, String> {
        let mut buf = vec![0u8; len];
        self.rng
            .fill(&mut buf)
            .map_err(|_| "无法生成安全随机数".to_owned())?;
        Ok(buf)
    }

    // -------------------------------------------------------------------------
    // Local loopback authentication (preserved, completely independent of cloud)
    // -------------------------------------------------------------------------

    fn slot_code(&self, slot: u64) -> String {
        let tag = self.mac(&format!("pair:{slot}")).finalize().into_bytes();
        let value = u64::from_be_bytes(tag[..8].try_into().unwrap());
        format!("{:08}", value % 100_000_000)
    }

    pub fn code(&self) -> String {
        self.slot_code(now() / 300)
    }

    pub fn pair_local(&self, code: &str) -> Result<(), (StatusCode, &'static str)> {
        let mut attempts = self.attempts.lock().unwrap();
        if attempts.0.elapsed() > Duration::from_secs(60) {
            *attempts = (Instant::now(), 0);
        }
        if attempts.1 >= 10 {
            return Err((
                StatusCode::TOO_MANY_REQUESTS,
                "配对尝试次数过多，请一分钟后再试",
            ));
        }
        let slot = now() / 300;
        let valid = [slot, slot.saturating_sub(1)]
            .into_iter()
            .any(|slot| constant_time_eq(self.slot_code(slot).as_bytes(), code.as_bytes()));
        if !valid {
            attempts.1 += 1;
            return Err((StatusCode::UNAUTHORIZED, "配对码错误或已过期"));
        }
        Ok(())
    }

    pub fn local_cookie(&self, secure: bool) -> String {
        let expires = now() + LIFETIME;
        let nonce = uuid::Uuid::new_v4().simple();
        let token = format!("{expires}.{nonce}");
        let tag = self.mac(&format!("device:{token}")).finalize().into_bytes();
        let signature = hex_lower(&tag);
        format!(
            "{LOCAL_COOKIE}={token}.{signature}; Path=/; Max-Age={LIFETIME}; HttpOnly; SameSite=Strict{}",
            if secure { "; Secure" } else { "" }
        )
    }

    pub fn clear_local_cookie(secure: bool) -> String {
        format!(
            "{LOCAL_COOKIE}=; Path=/; Max-Age=0; HttpOnly; SameSite=Strict{}",
            if secure { "; Secure" } else { "" }
        )
    }

    pub fn authorized_local(&self, headers: &HeaderMap) -> bool {
        let Some(value) = extract_cookie(headers, LOCAL_COOKIE).filter(|c| c.len() < 140) else {
            return false;
        };
        let Some((token, tag)) = value.rsplit_once('.') else {
            return false;
        };
        let Some((expires, _)) = token.split_once('.') else {
            return false;
        };
        if expires
            .parse::<u64>()
            .ok()
            .is_none_or(|expires| expires < now())
            || tag.len() != 64
            || !tag.is_ascii()
        {
            return false;
        }
        let Ok(decoded) = decode_hex(tag) else {
            return false;
        };
        self.mac(&format!("device:{token}"))
            .verify_slice(&decoded)
            .is_ok()
    }

    // -------------------------------------------------------------------------
    // Cloud account & device binding (only created when user enables remote)
    // -------------------------------------------------------------------------

    pub fn remote_account(&self) -> Option<RemoteAccount> {
        self.account.lock().unwrap().clone()
    }

    pub fn owner_user_id(&self) -> Option<String> {
        self.account
            .lock()
            .unwrap()
            .as_ref()
            .map(|a| a.user_id.clone())
    }

    pub fn save_remote_account(&self, account: RemoteAccount) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(&account).map_err(|e| e.to_string())?;
        write_private_file(&self.root.join(REMOTE_ACCOUNT_FILE), &bytes, false)?;
        *self.account.lock().unwrap() = Some(account);
        Ok(())
    }

    pub fn clear_remote_account(&self) {
        *self.account.lock().unwrap() = None;
        let _ = fs::remove_file(self.root.join(REMOTE_ACCOUNT_FILE));
    }

    // -------------------------------------------------------------------------
    // Active pairing window (default closed, memory-only, 2-min single invite)
    // -------------------------------------------------------------------------

    pub fn open_pairing_window(
        &self,
        duration_secs: u64,
        device_url: Option<&str>,
    ) -> Result<PairingWindowStatus, String> {
        let secs = duration_secs.clamp(15, 600);
        let invite_id = hex_lower(&self.random_bytes(16)?);
        let host_user_id = self.owner_user_id();
        let expires_at_unix = now() + secs;
        let tag = self.relay_pair_tag(
            "invite",
            host_user_id.as_deref().unwrap_or_default(),
            "",
            &format!("{invite_id}/{expires_at_unix}"),
        );
        let invite_secret = format!("{expires_at_unix}_{tag}");
        let expires_at_instant = Instant::now() + Duration::from_secs(secs);

        let mut state = self.pairing.lock().unwrap();
        state.challenges.clear();
        state.invite = Some(ActiveInvite {
            invite_id: invite_id.clone(),
            invite_secret,
            host_user_id,
            expires_at_instant,
            expires_at_unix,
            state: InviteState::Open,
        });
        Ok(self.window_status_locked(&state, device_url))
    }

    pub fn cancel_pairing_window(&self) {
        let mut state = self.pairing.lock().unwrap();
        if let Some(active) = state.invite.take()
            && let InviteState::PendingApproval(pending) = active.state
        {
            state.completed.insert(
                pending.request_id.clone(),
                CompletedPairing {
                    user_id: pending.user_id,
                    public_key_alg: pending.public_key_alg,
                    public_key_bytes: pending.public_key_bytes,
                    outcome: PairingOutcome::Denied,
                    expires_at: Instant::now() + Duration::from_secs(APPROVED_PICKUP_TTL_SECS),
                },
            );
        }
        state.challenges.clear();
    }

    pub fn pairing_window_status(&self, device_url: Option<&str>) -> PairingWindowStatus {
        let mut state = self.pairing.lock().unwrap();
        self.cleanup_pairing_locked(&mut state);
        self.window_status_locked(&state, device_url)
    }

    fn cleanup_pairing_locked(&self, state: &mut PairingState) {
        let now_inst = Instant::now();
        if let Some(invite) = &state.invite
            && (now_inst >= invite.expires_at_instant
                || matches!(invite.state, InviteState::Consumed))
        {
            state.invite = None;
        }
        state.challenges.retain(|_, c| now_inst < c.expires_at);
        state.completed.retain(|_, c| now_inst < c.expires_at);
        state
            .renew_challenges
            .retain(|_, c| now_inst < c.expires_at);
    }

    fn window_status_locked(
        &self,
        state: &PairingState,
        device_url: Option<&str>,
    ) -> PairingWindowStatus {
        let Some(invite) = &state.invite else {
            return PairingWindowStatus {
                active: false,
                invite_id: None,
                invite_secret: None,
                invite_link: None,
                expires_at: None,
                remaining_secs: 0,
                pending: None,
            };
        };
        let remaining = invite
            .expires_at_instant
            .saturating_duration_since(Instant::now())
            .as_secs();
        if remaining == 0 || matches!(invite.state, InviteState::Consumed) {
            return PairingWindowStatus {
                active: false,
                invite_id: None,
                invite_secret: None,
                invite_link: None,
                expires_at: None,
                remaining_secs: 0,
                pending: None,
            };
        }
        let invite_token = format!("v2.{}.{}", invite.invite_id, invite.invite_secret);
        let invite_link = device_url.map(|url| format!("{url}#invite={invite_token}"));
        let pending = match &invite.state {
            InviteState::PendingApproval(p) => Some(PendingPairingView {
                request_id: p.request_id.clone(),
                client_name: p.client_name.clone(),
                client_type: p.client_type.clone(),
                verification_code: p.verification_code.clone(),
                requested_at: p.requested_at,
            }),
            _ => None,
        };
        PairingWindowStatus {
            active: true,
            invite_id: Some(invite.invite_id.clone()),
            invite_secret: Some(invite.invite_secret.clone()),
            invite_link,
            expires_at: Some(invite.expires_at_unix),
            remaining_secs: remaining,
            pending,
        }
    }

    fn check_remote_rate_limit(&self) -> Result<(), (StatusCode, &'static str)> {
        let mut attempts = self.remote_attempts.lock().unwrap();
        if attempts.0.elapsed() > Duration::from_secs(60) {
            *attempts = (Instant::now(), 0);
        }
        if attempts.1 >= 20 {
            return Err((
                StatusCode::TOO_MANY_REQUESTS,
                "配对或认证请求过于频繁，请一分钟后再试",
            ));
        }
        attempts.1 += 1;
        Ok(())
    }

    // The relay can route an invite or an existing pairing by its tag without
    // storing invitations or client authorizations. Only the host can approve
    // a pairing, verify client signatures and mint the session credential.
    fn relay_pair_tag(&self, kind: &str, host: &str, user: &str, nonce: &str) -> String {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.relay_device_key())
            .expect("HMAC accepts a 32-byte key");
        mac.update(format!("naro-pair-route-v1\0{kind}\0{host}\0{user}\0{nonce}").as_bytes());
        URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes())
    }

    fn pair_id(&self, kind: &str, host: &str, user: &str, nonce: String) -> String {
        if host == user {
            nonce
        } else {
            let tag = self.relay_pair_tag(kind, host, user, &nonce);
            format!("{nonce}~{tag}")
        }
    }

    fn valid_pair_id(&self, kind: &str, host: &str, user: &str, id: &str) -> bool {
        match id.split_once('~') {
            Some((nonce, tag)) => constant_time_eq(
                tag.as_bytes(),
                self.relay_pair_tag(kind, host, user, nonce).as_bytes(),
            ),
            None => host == user,
        }
    }

    pub fn pair_challenge(
        &self,
        user_id: &str,
        req: PairChallengeRequest,
    ) -> Result<PairChallengeResponse, (StatusCode, &'static str)> {
        self.check_remote_rate_limit()?;
        let host = self
            .owner_user_id()
            .ok_or((StatusCode::FORBIDDEN, "目标电脑尚未绑定 Naro 账号"))?;
        let direct = req.invite_id.is_empty() && req.invite_secret.is_empty();
        if direct && host != user_id {
            return Err((StatusCode::FORBIDDEN, "请使用目标电脑生成的一次性邀请链接"));
        }

        let (alg, pub_bytes) = validate_public_key(&req.public_key_alg, &req.public_key)?;
        let client_name = sanitize_name(&req.client_name, "未知设备");
        let client_type = sanitize_client_type(&req.client_type);

        let mut state = self.pairing.lock().unwrap();
        self.cleanup_pairing_locked(&mut state);
        let invite_id = if direct {
            if let Some(existing) = &state.invite
                && matches!(existing.state, InviteState::PendingApproval(_))
            {
                return Err((
                    StatusCode::CONFLICT,
                    "目标电脑已有待确认的授权请求，请先处理",
                ));
            }
            String::new()
        } else {
            let Some(invite) = state
                .invite
                .as_ref()
                .filter(|invite| invite.host_user_id.as_deref() == Some(host.as_str()))
            else {
                return Err((
                    StatusCode::FORBIDDEN,
                    "目标电脑当前未开启添加设备窗口，请先在目标电脑点击「添加设备」",
                ));
            };
            if !matches!(invite.state, InviteState::Open) {
                return Err((StatusCode::CONFLICT, "此配对邀请已被使用或正在等待确认"));
            }
            if !constant_time_eq(invite.invite_id.as_bytes(), req.invite_id.as_bytes())
                || !constant_time_eq(
                    invite.invite_secret.as_bytes(),
                    req.invite_secret.as_bytes(),
                )
            {
                return Err((StatusCode::UNAUTHORIZED, "配对邀请无效或已过期"));
            }
            invite.invite_id.clone()
        };

        let nonce = hex_lower(
            &self
                .random_bytes(16)
                .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "无法生成请求标识"))?,
        );
        let request_id = self.pair_id("request", &host, user_id, nonce);
        let challenge_nonce = URL_SAFE_NO_PAD.encode(
            self.random_bytes(32)
                .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "无法生成配对挑战"))?,
        );

        state.challenges.insert(
            request_id.clone(),
            PendingChallenge {
                invite_id,
                user_id: user_id.to_owned(),
                client_name,
                client_type,
                public_key_alg: alg.to_owned(),
                public_key_bytes: pub_bytes,
                public_key_b64: req.public_key,
                challenge_nonce: challenge_nonce.clone(),
                expires_at: Instant::now() + Duration::from_secs(CHALLENGE_TTL_SECS),
            },
        );

        Ok(PairChallengeResponse {
            request_id,
            challenge_nonce,
            device_id: self.device_id(),
            expires_in: CHALLENGE_TTL_SECS,
        })
    }

    pub fn pair_submit(
        &self,
        user_id: &str,
        req: PairSubmitRequest,
    ) -> Result<PairSubmitResponse, (StatusCode, &'static str)> {
        self.check_remote_rate_limit()?;
        let host = self
            .owner_user_id()
            .filter(|host| self.valid_pair_id("request", host, user_id, &req.request_id))
            .ok_or((StatusCode::FORBIDDEN, "账号与配对请求不匹配"))?;

        let sig_bytes = URL_SAFE_NO_PAD
            .decode(req.signature.trim())
            .map_err(|_| (StatusCode::BAD_REQUEST, "签名格式无效"))?;

        let device_id = self.device_id();
        let mut state = self.pairing.lock().unwrap();
        self.cleanup_pairing_locked(&mut state);

        let Some(challenge) = state.challenges.remove(&req.request_id) else {
            return Err((StatusCode::UNAUTHORIZED, "配对挑战已失效，请重试"));
        };
        if challenge.user_id != user_id || challenge.invite_id != req.invite_id {
            return Err((StatusCode::FORBIDDEN, "配对请求与挑战不匹配"));
        }

        let message = pairing_sign_message(
            &device_id,
            &challenge.invite_id,
            &challenge.challenge_nonce,
            &challenge.public_key_bytes,
        );
        verify_signature(
            &challenge.public_key_alg,
            &challenge.public_key_bytes,
            &message,
            &sig_bytes,
        )
        .map_err(|_| (StatusCode::UNAUTHORIZED, "客户端私钥签名校验失败"))?;

        let verification_code = compute_verification_code(
            &device_id,
            &challenge.challenge_nonce,
            &challenge.public_key_bytes,
        );
        let pending_pairing = PendingPairing {
            request_id: req.request_id.clone(),
            invite_id: challenge.invite_id.clone(),
            user_id: challenge.user_id,
            client_name: challenge.client_name,
            client_type: challenge.client_type,
            public_key_alg: challenge.public_key_alg,
            public_key_bytes: challenge.public_key_bytes,
            public_key_b64: challenge.public_key_b64,
            verification_code: verification_code.clone(),
            requested_at: now(),
        };

        if challenge.invite_id.is_empty() {
            // Direct same-account request: atomically occupy the single pending confirmation slot.
            if let Some(existing) = &state.invite
                && matches!(existing.state, InviteState::PendingApproval(_))
            {
                return Err((
                    StatusCode::CONFLICT,
                    "目标电脑已有待确认的授权请求，请先处理",
                ));
            }
            state.invite = Some(ActiveInvite {
                invite_id: String::new(),
                invite_secret: String::new(),
                host_user_id: Some(host),
                expires_at_instant: Instant::now()
                    + Duration::from_secs(DEFAULT_PAIRING_WINDOW_SECS),
                expires_at_unix: now() + DEFAULT_PAIRING_WINDOW_SECS,
                state: InviteState::PendingApproval(pending_pairing),
            });
        } else {
            // Invite-bound request: atomically transition Open -> PendingApproval so at most ONE concurrent client wins.
            let Some(invite) = state
                .invite
                .as_mut()
                .filter(|invite| invite.host_user_id.as_deref() == Some(host.as_str()))
            else {
                return Err((StatusCode::GONE, "配对邀请已关闭或过期"));
            };
            if !constant_time_eq(invite.invite_id.as_bytes(), req.invite_id.as_bytes())
                || !constant_time_eq(
                    invite.invite_secret.as_bytes(),
                    req.invite_secret.as_bytes(),
                )
            {
                return Err((StatusCode::UNAUTHORIZED, "配对邀请无效或已过期"));
            }
            if !matches!(invite.state, InviteState::Open) {
                return Err((StatusCode::CONFLICT, "此配对邀请已被其他设备使用"));
            }
            invite.state = InviteState::PendingApproval(pending_pairing);
        }
        // Clear any other pending challenges.
        state.challenges.clear();

        Ok(PairSubmitResponse {
            request_id: req.request_id,
            status: "pending",
            verification_code,
        })
    }

    /// MUST ONLY be called from local target desktop UI (never exposed to remote clients).
    pub fn approve_pending_pairing(&self, request_id: &str) -> Result<AuthorizedClient, String> {
        let host = self.owner_user_id().ok_or("目标电脑尚未绑定 Naro 账号")?;
        let pending = {
            let mut state = self.pairing.lock().unwrap();
            self.cleanup_pairing_locked(&mut state);
            let Some(invite) = state
                .invite
                .as_mut()
                .filter(|invite| invite.host_user_id.as_deref() == Some(host.as_str()))
            else {
                return Err("当前没有待确认的配对请求或邀请已过期".into());
            };
            let matches = matches!(
                &invite.state,
                InviteState::PendingApproval(p) if p.request_id == request_id
            );
            if !matches {
                return Err("配对请求不存在或已失效".into());
            }
            let prev = std::mem::replace(&mut invite.state, InviteState::Consumed);
            state.invite = None;
            match prev {
                InviteState::PendingApproval(p) => p,
                _ => unreachable!(),
            }
        };

        let ts = now();
        let client = AuthorizedClient {
            client_id: self.pair_id(
                "client",
                &host,
                &pending.user_id,
                uuid::Uuid::new_v4().to_string(),
            ),
            name: pending.client_name.clone(),
            client_type: pending.client_type.clone(),
            public_key_alg: pending.public_key_alg.clone(),
            public_key: pending.public_key_b64.clone(),
            owner_user_id: pending.user_id.clone(),
            authorized_at: ts,
            last_used_at: ts,
            status: "active".into(),
            revoked_at: None,
            session_epoch: 1,
        };
        {
            let mut store = self.clients.lock().unwrap();
            store.insert(&client)?;
        }

        let (cookie_token, expires_at) = self.mint_remote_token(&client);
        let mut state = self.pairing.lock().unwrap();
        state.completed.insert(
            pending.request_id,
            CompletedPairing {
                user_id: pending.user_id,
                public_key_alg: pending.public_key_alg,
                public_key_bytes: pending.public_key_bytes,
                outcome: PairingOutcome::Approved {
                    client_id: client.client_id.clone(),
                    cookie_token,
                    expires_at,
                },
                expires_at: Instant::now() + Duration::from_secs(APPROVED_PICKUP_TTL_SECS),
            },
        );
        Ok(client)
    }

    /// MUST ONLY be called from local target desktop UI.
    pub fn deny_pending_pairing(&self, request_id: &str) -> Result<(), String> {
        let mut state = self.pairing.lock().unwrap();
        self.cleanup_pairing_locked(&mut state);
        let Some(invite) = state.invite.take() else {
            return Err("当前没有待确认的配对请求".into());
        };
        match invite.state {
            InviteState::PendingApproval(p) if p.request_id == request_id => {
                state.completed.insert(
                    p.request_id,
                    CompletedPairing {
                        user_id: p.user_id,
                        public_key_alg: p.public_key_alg,
                        public_key_bytes: p.public_key_bytes,
                        outcome: PairingOutcome::Denied,
                        expires_at: Instant::now() + Duration::from_secs(APPROVED_PICKUP_TTL_SECS),
                    },
                );
                Ok(())
            }
            other => {
                state.invite = Some(ActiveInvite {
                    state: other,
                    ..invite
                });
                Err("配对请求不存在或已失效".into())
            }
        }
    }

    pub fn pair_complete(
        &self,
        user_id: &str,
        req: PairCompleteRequest,
        secure: bool,
    ) -> Result<PairCompleteOutcome, (StatusCode, &'static str)> {
        if self
            .owner_user_id()
            .is_none_or(|host| !self.valid_pair_id("request", &host, user_id, &req.request_id))
        {
            return Err((StatusCode::FORBIDDEN, "账号与配对请求不匹配"));
        }
        let current = now();
        if req.timestamp.abs_diff(current) > 120 {
            return Err((StatusCode::UNAUTHORIZED, "请求时间戳偏差过大"));
        }
        let sig_bytes = URL_SAFE_NO_PAD
            .decode(req.signature.trim())
            .map_err(|_| (StatusCode::BAD_REQUEST, "签名格式无效"))?;
        let msg = pairing_complete_message(&req.request_id, req.timestamp);

        let mut state = self.pairing.lock().unwrap();
        self.cleanup_pairing_locked(&mut state);

        // Still waiting for user click on target desktop?
        if let Some(invite) = &state.invite
            && let InviteState::PendingApproval(p) = &invite.state
            && p.request_id == req.request_id
        {
            if p.user_id != user_id {
                return Err((StatusCode::FORBIDDEN, "账号不匹配"));
            }
            verify_signature(&p.public_key_alg, &p.public_key_bytes, &msg, &sig_bytes)
                .map_err(|_| (StatusCode::UNAUTHORIZED, "签名校验失败"))?;
            return Ok(PairCompleteOutcome::Pending {
                verification_code: p.verification_code.clone(),
            });
        }

        let Some(completed) = state.completed.get(&req.request_id) else {
            return Err((StatusCode::GONE, "配对请求已过期或已取消"));
        };
        if completed.user_id != user_id {
            return Err((StatusCode::FORBIDDEN, "账号不匹配"));
        }
        verify_signature(
            &completed.public_key_alg,
            &completed.public_key_bytes,
            &msg,
            &sig_bytes,
        )
        .map_err(|_| (StatusCode::UNAUTHORIZED, "签名校验失败"))?;

        // Single-use pickup!
        let completed = state.completed.remove(&req.request_id).unwrap();
        match completed.outcome {
            PairingOutcome::Denied => Err((StatusCode::FORBIDDEN, "目标电脑拒绝了此次连接请求")),
            PairingOutcome::Approved {
                client_id,
                cookie_token,
                expires_at,
            } => {
                // Re-verify client wasn't already revoked before pickup!
                if !self.is_client_active(&client_id) {
                    return Err((StatusCode::UNAUTHORIZED, "此设备授权已被撤销"));
                }
                let set_cookie = format_remote_cookie(&cookie_token, secure);
                Ok(PairCompleteOutcome::Approved {
                    client_id,
                    set_cookie,
                    expires_at,
                })
            }
        }
    }

    // -------------------------------------------------------------------------
    // Seamless keypair renewal for already-authorized clients
    // -------------------------------------------------------------------------

    pub fn renew_challenge(
        &self,
        user_id: &str,
        req: RenewChallengeRequest,
    ) -> Result<RenewChallengeResponse, (StatusCode, &'static str, &'static str)> {
        self.check_remote_rate_limit()
            .map_err(|(s, m)| (s, "rate_limited", m))?;
        self.check_client_account(user_id, &req.client_id)?;

        let client = {
            let store = self.clients.lock().unwrap();
            store.get(&req.client_id)
        };
        let Some(client) = client else {
            return Err((
                StatusCode::UNAUTHORIZED,
                "pairing_required",
                "未找到已授权设备，请重新配对",
            ));
        };
        if client.status != "active" {
            return Err((
                StatusCode::UNAUTHORIZED,
                "device_revoked",
                "此设备已被目标电脑撤销授权",
            ));
        }
        if client.owner_user_id != user_id {
            return Err((
                StatusCode::FORBIDDEN,
                "owner_mismatch",
                "账号与设备归属不匹配",
            ));
        }

        let challenge_id = hex_lower(&self.random_bytes(16).map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal_error",
                "无法生成挑战",
            )
        })?);
        let nonce = URL_SAFE_NO_PAD.encode(self.random_bytes(32).map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal_error",
                "无法生成挑战",
            )
        })?);

        let mut state = self.pairing.lock().unwrap();
        self.cleanup_pairing_locked(&mut state);
        state.renew_challenges.insert(
            challenge_id.clone(),
            RenewChallenge {
                client_id: client.client_id,
                user_id: user_id.to_owned(),
                nonce: nonce.clone(),
                expires_at: Instant::now() + Duration::from_secs(RENEW_CHALLENGE_TTL_SECS),
            },
        );
        Ok(RenewChallengeResponse {
            challenge_id,
            challenge_nonce: nonce,
            expires_in: RENEW_CHALLENGE_TTL_SECS,
        })
    }

    pub fn renew_complete(
        &self,
        user_id: &str,
        req: RenewCompleteRequest,
        secure: bool,
    ) -> Result<(String, String, u64), (StatusCode, &'static str, &'static str)> {
        self.check_remote_rate_limit()
            .map_err(|(s, m)| (s, "rate_limited", m))?;
        self.check_client_account(user_id, &req.client_id)?;

        let challenge = {
            let mut state = self.pairing.lock().unwrap();
            self.cleanup_pairing_locked(&mut state);
            state.renew_challenges.remove(&req.challenge_id)
        };
        let Some(challenge) = challenge else {
            return Err((
                StatusCode::UNAUTHORIZED,
                "challenge_expired",
                "续期挑战已过期，请重试",
            ));
        };
        if challenge.client_id != req.client_id || challenge.user_id != user_id {
            return Err((
                StatusCode::FORBIDDEN,
                "invalid_challenge",
                "续期挑战与客户端不匹配",
            ));
        }

        let client = {
            let store = self.clients.lock().unwrap();
            store.get(&req.client_id)
        };
        let Some(client) = client else {
            return Err((
                StatusCode::UNAUTHORIZED,
                "pairing_required",
                "未找到已授权设备",
            ));
        };
        if client.status != "active" {
            return Err((
                StatusCode::UNAUTHORIZED,
                "device_revoked",
                "此设备已被目标电脑撤销授权",
            ));
        }
        if client.owner_user_id != user_id {
            return Err((
                StatusCode::FORBIDDEN,
                "owner_mismatch",
                "账号与设备归属不匹配",
            ));
        }

        let pub_bytes = URL_SAFE_NO_PAD.decode(&client.public_key).map_err(|_| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal_error",
                "公钥损坏",
            )
        })?;
        let sig_bytes = URL_SAFE_NO_PAD
            .decode(req.signature.trim())
            .map_err(|_| (StatusCode::BAD_REQUEST, "invalid_signature", "签名格式无效"))?;
        let msg = renew_sign_message(&self.device_id(), &client.client_id, &challenge.nonce);
        verify_signature(&client.public_key_alg, &pub_bytes, &msg, &sig_bytes).map_err(|_| {
            (
                StatusCode::UNAUTHORIZED,
                "invalid_signature",
                "客户端密钥签名验证失败",
            )
        })?;

        let (token, expires_at) = self.mint_remote_token(&client);
        let set_cookie = format_remote_cookie(&token, secure);
        Ok((client.client_id, set_cookie, expires_at))
    }

    // -------------------------------------------------------------------------
    // Remote per-request verification & authoritative client management
    // -------------------------------------------------------------------------

    fn check_client_account(
        &self,
        user_id: &str,
        client_id: &str,
    ) -> Result<(), (StatusCode, &'static str, &'static str)> {
        if self
            .owner_user_id()
            .is_some_and(|host| self.valid_pair_id("client", &host, user_id, client_id))
        {
            Ok(())
        } else {
            let error = RemoteAuthError::OwnerMismatch;
            Err((StatusCode::FORBIDDEN, error.code(), error.message()))
        }
    }

    fn mint_remote_token(&self, client: &AuthorizedClient) -> (String, u64) {
        let expires = now() + LIFETIME;
        let nonce = uuid::Uuid::new_v4().simple();
        let body = format!(
            "v2.{}.{}.{}.{}",
            client.client_id, client.session_epoch, expires, nonce
        );
        let tag = self
            .mac(&format!("client-v2:{}:{body}", client.owner_user_id))
            .finalize()
            .into_bytes();
        let sig = hex_lower(&tag);
        (format!("{body}.{sig}"), expires)
    }

    pub fn authorized_remote(
        &self,
        headers: &HeaderMap,
        presented_user_id: &str,
    ) -> Result<String, RemoteAuthError> {
        let Some(value) = extract_cookie(headers, REMOTE_COOKIE_V2) else {
            if extract_cookie(headers, LOCAL_COOKIE).is_some() {
                return Err(RemoteAuthError::ReauthRequired);
            }
            return Err(RemoteAuthError::PairingRequired);
        };
        if value.len() > 256 {
            return Err(RemoteAuthError::PairingRequired);
        }
        let parts: Vec<&str> = value.split('.').collect();
        if parts.len() != 6 || parts[0] != "v2" {
            return Err(RemoteAuthError::PairingRequired);
        }
        let client_id = parts[1];
        self.check_client_account(presented_user_id, client_id)
            .map_err(|_| RemoteAuthError::OwnerMismatch)?;
        let Ok(epoch) = parts[2].parse::<u64>() else {
            return Err(RemoteAuthError::PairingRequired);
        };
        let Ok(expires) = parts[3].parse::<u64>() else {
            return Err(RemoteAuthError::PairingRequired);
        };
        let nonce = parts[4];
        let sig_hex = parts[5];
        if expires < now() || sig_hex.len() != 64 || !sig_hex.is_ascii() {
            return Err(RemoteAuthError::PairingRequired);
        }
        let Ok(sig_bytes) = decode_hex(sig_hex) else {
            return Err(RemoteAuthError::PairingRequired);
        };
        let body = format!("v2.{client_id}.{epoch}.{expires}.{nonce}");
        if self
            .mac(&format!("client-v2:{presented_user_id}:{body}"))
            .verify_slice(&sig_bytes)
            .is_err()
        {
            return Err(RemoteAuthError::PairingRequired);
        }

        let mut store = self.clients.lock().unwrap();
        let Some(client) = store.active_cache.get(client_id).cloned() else {
            // Check if explicitly revoked in SQLite
            if store.exists_revoked(client_id) {
                return Err(RemoteAuthError::DeviceRevoked);
            }
            return Err(RemoteAuthError::PairingRequired);
        };
        if client.status != "active" || client.session_epoch != epoch {
            return Err(RemoteAuthError::DeviceRevoked);
        }
        if client.owner_user_id != presented_user_id {
            return Err(RemoteAuthError::OwnerMismatch);
        }
        store.touch_throttled(client_id);
        Ok(client.client_id)
    }

    pub fn list_clients(&self) -> Vec<AuthorizedClient> {
        let store = self.clients.lock().unwrap();
        store.list_all()
    }

    pub fn is_client_active(&self, client_id: &str) -> bool {
        let store = self.clients.lock().unwrap();
        store
            .active_cache
            .get(client_id)
            .is_some_and(|c| c.status == "active")
    }

    pub fn subscribe_revocation(&self) -> watch::Receiver<u64> {
        self.revocation_tx.subscribe()
    }

    pub fn revoke_client(&self, client_id: &str) -> Result<bool, String> {
        let revoked = {
            let mut store = self.clients.lock().unwrap();
            store.revoke_one(client_id)?
        };
        if revoked {
            let mut pairing = self.pairing.lock().unwrap();
            pairing
                .renew_challenges
                .retain(|_, c| c.client_id != client_id);
            drop(pairing);
            self.revocation_tx
                .send_modify(|rev| *rev = rev.wrapping_add(1));
        }
        Ok(revoked)
    }

    pub fn revoke_all_clients(&self) -> Result<Vec<String>, String> {
        let revoked_ids = {
            let mut store = self.clients.lock().unwrap();
            store.revoke_all()?
        };
        if !revoked_ids.is_empty() {
            let set: HashSet<&str> = revoked_ids.iter().map(String::as_str).collect();
            let mut pairing = self.pairing.lock().unwrap();
            pairing
                .renew_challenges
                .retain(|_, c| !set.contains(c.client_id.as_str()));
            drop(pairing);
            self.revocation_tx
                .send_modify(|rev| *rev = rev.wrapping_add(1));
        }
        Ok(revoked_ids)
    }
}

pub enum PairCompleteOutcome {
    Pending {
        verification_code: String,
    },
    Approved {
        client_id: String,
        set_cookie: String,
        expires_at: u64,
    },
}

fn format_remote_cookie(token: &str, secure: bool) -> String {
    format!(
        "{REMOTE_COOKIE_V2}={token}; Path=/; Max-Age={LIFETIME}; HttpOnly; SameSite=Strict{}",
        if secure { "; Secure" } else { "" }
    )
}

pub fn pairing_sign_message(
    device_id: &str,
    invite_id: &str,
    challenge_nonce: &str,
    public_key_bytes: &[u8],
) -> Vec<u8> {
    let mut out = Vec::with_capacity(
        13 + device_id.len() + invite_id.len() + challenge_nonce.len() + public_key_bytes.len() + 3,
    );
    out.extend_from_slice(b"naro-pair-v2\0");
    out.extend_from_slice(device_id.as_bytes());
    out.push(0);
    out.extend_from_slice(invite_id.as_bytes());
    out.push(0);
    out.extend_from_slice(challenge_nonce.as_bytes());
    out.push(0);
    out.extend_from_slice(public_key_bytes);
    out
}

pub fn pairing_complete_message(request_id: &str, timestamp: u64) -> Vec<u8> {
    format!("naro-pair-complete-v2\0{request_id}\0{timestamp}").into_bytes()
}

pub fn renew_sign_message(device_id: &str, client_id: &str, nonce: &str) -> Vec<u8> {
    format!("naro-renew-v2\0{device_id}\0{client_id}\0{nonce}").into_bytes()
}

fn compute_verification_code(
    device_id: &str,
    challenge_nonce: &str,
    public_key_bytes: &[u8],
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"naro-sas-v2\0");
    hasher.update(device_id.as_bytes());
    hasher.update([0]);
    hasher.update(challenge_nonce.as_bytes());
    hasher.update([0]);
    hasher.update(public_key_bytes);
    let digest = hasher.finalize();
    let num = u32::from_be_bytes(digest[..4].try_into().unwrap()) % 1_000_000;
    format!("{:03}-{:03}", num / 1000, num % 1000)
}

fn validate_public_key(
    alg: &str,
    b64: &str,
) -> Result<(&'static str, Vec<u8>), (StatusCode, &'static str)> {
    let bytes = URL_SAFE_NO_PAD
        .decode(b64.trim())
        .map_err(|_| (StatusCode::BAD_REQUEST, "客户端公钥编码无效"))?;
    match alg.trim() {
        "ed25519" if bytes.len() == 32 => Ok(("ed25519", bytes)),
        "p256" if bytes.len() == 65 && bytes[0] == 0x04 => Ok(("p256", bytes)),
        _ => Err((
            StatusCode::BAD_REQUEST,
            "不支持的客户端密钥算法或公钥长度无效",
        )),
    }
}

fn verify_signature(
    alg: &str,
    pub_bytes: &[u8],
    message: &[u8],
    signature: &[u8],
) -> Result<(), ()> {
    match alg {
        "ed25519" => UnparsedPublicKey::new(&ED25519, pub_bytes)
            .verify(message, signature)
            .map_err(|_| ()),
        "p256" => UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, pub_bytes)
            .verify(message, signature)
            .map_err(|_| ()),
        _ => Err(()),
    }
}

fn open_clients_store(root: &PathBuf) -> Result<ClientsStore, String> {
    let path = root.join(CLIENTS_DB_FILE);
    let conn = Connection::open(&path).map_err(|e| format!("无法打开已授权设备数据库: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
    }
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS authorized_clients (
            client_id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            client_type TEXT NOT NULL,
            public_key_alg TEXT NOT NULL,
            public_key TEXT NOT NULL,
            owner_user_id TEXT NOT NULL,
            authorized_at INTEGER NOT NULL,
            last_used_at INTEGER NOT NULL,
            status TEXT NOT NULL,
            revoked_at INTEGER,
            session_epoch INTEGER NOT NULL
        );",
    )
    .map_err(|e| format!("初始化已授权设备表失败: {e}"))?;

    let mut store = ClientsStore {
        conn,
        active_cache: HashMap::new(),
        last_touch: HashMap::new(),
    };
    for client in store.list_all() {
        if client.status == "active" {
            store.active_cache.insert(client.client_id.clone(), client);
        }
    }
    Ok(store)
}

impl ClientsStore {
    fn insert(&mut self, c: &AuthorizedClient) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO authorized_clients (
                    client_id, name, client_type, public_key_alg, public_key,
                    owner_user_id, authorized_at, last_used_at, status, revoked_at, session_epoch
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    c.client_id,
                    c.name,
                    c.client_type,
                    c.public_key_alg,
                    c.public_key,
                    c.owner_user_id,
                    c.authorized_at as i64,
                    c.last_used_at as i64,
                    c.status,
                    c.revoked_at.map(|v| v as i64),
                    c.session_epoch as i64,
                ],
            )
            .map_err(|e| format!("保存已授权设备失败: {e}"))?;
        if c.status == "active" {
            self.active_cache.insert(c.client_id.clone(), c.clone());
        }
        Ok(())
    }

    fn get(&self, client_id: &str) -> Option<AuthorizedClient> {
        if let Some(c) = self.active_cache.get(client_id) {
            return Some(c.clone());
        }
        self.conn
            .query_row(
                "SELECT client_id, name, client_type, public_key_alg, public_key,
                        owner_user_id, authorized_at, last_used_at, status, revoked_at, session_epoch
                 FROM authorized_clients WHERE client_id = ?1",
                params![client_id],
                row_to_client,
            )
            .ok()
    }

    fn exists_revoked(&self, client_id: &str) -> bool {
        self.conn
            .query_row(
                "SELECT status FROM authorized_clients WHERE client_id = ?1",
                params![client_id],
                |row| row.get::<_, String>(0),
            )
            .is_ok_and(|status| status == "revoked")
    }

    fn list_all(&self) -> Vec<AuthorizedClient> {
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT client_id, name, client_type, public_key_alg, public_key,
                    owner_user_id, authorized_at, last_used_at, status, revoked_at, session_epoch
             FROM authorized_clients
             ORDER BY CASE WHEN status = 'active' THEN 0 ELSE 1 END, last_used_at DESC",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map([], row_to_client) else {
            return Vec::new();
        };
        rows.filter_map(Result::ok).collect()
    }

    fn touch_throttled(&mut self, client_id: &str) {
        let ts = now();
        if self
            .last_touch
            .get(client_id)
            .is_some_and(|prev| ts.saturating_sub(*prev) < 30)
        {
            return;
        }
        self.last_touch.insert(client_id.to_owned(), ts);
        if let Some(c) = self.active_cache.get_mut(client_id) {
            c.last_used_at = ts;
        }
        let _ = self.conn.execute(
            "UPDATE authorized_clients SET last_used_at = ?1 WHERE client_id = ?2 AND status = 'active'",
            params![ts as i64, client_id],
        );
    }

    fn revoke_one(&mut self, client_id: &str) -> Result<bool, String> {
        let ts = now();
        let changed = self
            .conn
            .execute(
                "UPDATE authorized_clients
                 SET status = 'revoked', revoked_at = ?1, session_epoch = session_epoch + 1
                 WHERE client_id = ?2 AND status = 'active'",
                params![ts as i64, client_id],
            )
            .map_err(|e| format!("撤销设备授权失败: {e}"))?;
        self.active_cache.remove(client_id);
        self.last_touch.remove(client_id);
        Ok(changed > 0)
    }

    fn revoke_all(&mut self) -> Result<Vec<String>, String> {
        let active_ids: Vec<String> = self.active_cache.keys().cloned().collect();
        let ts = now();
        self.conn
            .execute(
                "UPDATE authorized_clients
                 SET status = 'revoked', revoked_at = ?1, session_epoch = session_epoch + 1
                 WHERE status = 'active'",
                params![ts as i64],
            )
            .map_err(|e| format!("全部撤销设备授权失败: {e}"))?;
        self.active_cache.clear();
        self.last_touch.clear();
        Ok(active_ids)
    }
}

fn row_to_client(row: &rusqlite::Row<'_>) -> rusqlite::Result<AuthorizedClient> {
    Ok(AuthorizedClient {
        client_id: row.get(0)?,
        name: row.get(1)?,
        client_type: row.get(2)?,
        public_key_alg: row.get(3)?,
        public_key: row.get(4)?,
        owner_user_id: row.get(5)?,
        authorized_at: row.get::<_, i64>(6)?.max(0) as u64,
        last_used_at: row.get::<_, i64>(7)?.max(0) as u64,
        status: row.get(8)?,
        revoked_at: row.get::<_, Option<i64>>(9)?.map(|v| v.max(0) as u64),
        session_epoch: row.get::<_, i64>(10)?.max(1) as u64,
    })
}

fn load_remote_account(root: &PathBuf) -> Option<RemoteAccount> {
    let raw = fs::read(root.join(REMOTE_ACCOUNT_FILE)).ok()?;
    serde_json::from_slice(&raw).ok()
}

fn write_private_file(path: &PathBuf, bytes: &[u8], create_new: bool) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    if create_new {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(path).map_err(|e| e.to_string())?;
        file.write_all(bytes)
            .and_then(|()| file.sync_all())
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    let tmp = path.with_extension(format!("tmp.{}", uuid::Uuid::new_v4()));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let res = (|| -> std::io::Result<()> {
        let mut file = options.open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res.map_err(|e| e.to_string())
}

fn extract_cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let prefix = format!("{name}=");
    headers
        .get(header::COOKIE)
        .and_then(|value| value.to_str().ok())
        .and_then(|cookies| {
            cookies
                .split(';')
                .find_map(|cookie| cookie.trim_start().strip_prefix(&prefix))
        })
}

fn sanitize_name(raw: &str, fallback: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|ch| !ch.is_control())
        .take(64)
        .collect();
    if cleaned.is_empty() {
        fallback.to_owned()
    } else {
        cleaned
    }
}

fn sanitize_client_type(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "web" => "web".into(),
        "ios" => "ios".into(),
        "android" => "android".into(),
        "desktop" => "desktop".into(),
        _ => "web".into(),
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn hex_lower(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn decode_hex(s: &str) -> Result<Vec<u8>, ()> {
    if !s.len().is_multiple_of(2) {
        return Err(());
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(|_| ()))
        .collect()
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    fn make_auth() -> (tempfile::TempDir, Auth) {
        let dir = tempfile::tempdir().unwrap();
        let auth = Auth::load_from_dir(dir.path().to_path_buf()).unwrap();
        auth.save_remote_account(RemoteAccount {
            relay_url: "https://relay.example.test".into(),
            user_id: "user-owner-1".into(),
            provider: "google".into(),
            session_token: "sess-tok".into(),
            device_id: auth.device_id(),
            device_url: format!("https://relay.example.test/devices/{}/", auth.device_id()),
            relay_token: "r".repeat(64),
            acknowledged_relay_url: Some("https://relay.example.test".into()),
        })
        .unwrap();
        (dir, auth)
    }

    fn gen_ed25519() -> (Ed25519KeyPair, String) {
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let pub_b64 = URL_SAFE_NO_PAD.encode(kp.public_key().as_ref());
        (kp, pub_b64)
    }

    #[test]
    fn pairing_window_closed_by_default_and_single_winner_on_concurrent_redeem() {
        let (_dir, auth) = make_auth();
        let (kp1, pub1) = gen_ed25519();
        let (kp2, pub2) = gen_ed25519();

        // Closed by default -> rejected
        let err = auth
            .pair_challenge(
                "user-owner-1",
                PairChallengeRequest {
                    invite_id: "none".into(),
                    invite_secret: "none".into(),
                    client_name: "Phone 1".into(),
                    client_type: "ios".into(),
                    public_key_alg: "ed25519".into(),
                    public_key: pub1.clone(),
                },
            )
            .unwrap_err();
        assert_eq!(err.0, StatusCode::FORBIDDEN);

        // Open 2-minute window
        let win = auth
            .open_pairing_window(
                DEFAULT_PAIRING_WINDOW_SECS,
                Some("https://relay.example.test/devices/abc/"),
            )
            .unwrap();
        assert!(win.active);
        let invite_id = win.invite_id.unwrap();
        let invite_secret = win.invite_secret.unwrap();

        // Both clients get a challenge before either submits
        let ch1 = auth
            .pair_challenge(
                "user-owner-1",
                PairChallengeRequest {
                    invite_id: invite_id.clone(),
                    invite_secret: invite_secret.clone(),
                    client_name: "Phone 1".into(),
                    client_type: "ios".into(),
                    public_key_alg: "ed25519".into(),
                    public_key: pub1.clone(),
                },
            )
            .unwrap();
        let ch2 = auth
            .pair_challenge(
                "user-owner-1",
                PairChallengeRequest {
                    invite_id: invite_id.clone(),
                    invite_secret: invite_secret.clone(),
                    client_name: "Phone 2".into(),
                    client_type: "web".into(),
                    public_key_alg: "ed25519".into(),
                    public_key: pub2.clone(),
                },
            )
            .unwrap();

        // Client 1 submits valid signature -> wins PendingApproval
        let msg1 = pairing_sign_message(
            &ch1.device_id,
            &invite_id,
            &ch1.challenge_nonce,
            kp1.public_key().as_ref(),
        );
        let sig1 = URL_SAFE_NO_PAD.encode(kp1.sign(&msg1).as_ref());
        let sub1 = auth
            .pair_submit(
                "user-owner-1",
                PairSubmitRequest {
                    request_id: ch1.request_id.clone(),
                    invite_id: invite_id.clone(),
                    invite_secret: invite_secret.clone(),
                    signature: sig1,
                },
            )
            .unwrap();
        assert_eq!(sub1.status, "pending");
        assert_eq!(sub1.verification_code.len(), 7);

        // Client 2 racing on the same invite MUST fail (challenge cleared / invite claimed)
        let msg2 = pairing_sign_message(
            &ch2.device_id,
            &invite_id,
            &ch2.challenge_nonce,
            kp2.public_key().as_ref(),
        );
        let sig2 = URL_SAFE_NO_PAD.encode(kp2.sign(&msg2).as_ref());
        assert!(
            auth.pair_submit(
                "user-owner-1",
                PairSubmitRequest {
                    request_id: ch2.request_id,
                    invite_id: invite_id.clone(),
                    invite_secret: invite_secret.clone(),
                    signature: sig2,
                },
            )
            .is_err()
        );

        // Before desktop clicks Allow, complete returns Pending (no control yet)
        let ts = now();
        let comp_msg = pairing_complete_message(&ch1.request_id, ts);
        let comp_sig = URL_SAFE_NO_PAD.encode(kp1.sign(&comp_msg).as_ref());
        let pending = auth
            .pair_complete(
                "user-owner-1",
                PairCompleteRequest {
                    request_id: ch1.request_id.clone(),
                    timestamp: ts,
                    signature: comp_sig.clone(),
                },
                true,
            )
            .unwrap();
        assert!(matches!(pending, PairCompleteOutcome::Pending { .. }));

        // Desktop approves locally
        let approved_client = auth.approve_pending_pairing(&ch1.request_id).unwrap();
        assert_eq!(approved_client.name, "Phone 1");
        assert!(!auth.pairing_window_status(None).active);

        // Client 1 picks up cookie once
        let outcome = auth
            .pair_complete(
                "user-owner-1",
                PairCompleteRequest {
                    request_id: ch1.request_id.clone(),
                    timestamp: ts,
                    signature: comp_sig.clone(),
                },
                true,
            )
            .unwrap();
        let set_cookie = match outcome {
            PairCompleteOutcome::Approved { set_cookie, .. } => set_cookie,
            _ => panic!("expected approved"),
        };
        let cookie_pair = set_cookie.split(';').next().unwrap();
        let mut headers = HeaderMap::new();
        headers.insert(header::COOKIE, cookie_pair.parse().unwrap());
        assert_eq!(
            auth.authorized_remote(&headers, "user-owner-1").unwrap(),
            approved_client.client_id
        );

        // Owner mismatch rejected
        assert_eq!(
            auth.authorized_remote(&headers, "other-user").unwrap_err(),
            RemoteAuthError::OwnerMismatch
        );

        // Legacy cookie rejected on remote
        let legacy_cookie = auth.local_cookie(true);
        let mut legacy_headers = HeaderMap::new();
        legacy_headers.insert(
            header::COOKIE,
            legacy_cookie.split(';').next().unwrap().parse().unwrap(),
        );
        assert_eq!(
            auth.authorized_remote(&legacy_headers, "user-owner-1")
                .unwrap_err(),
            RemoteAuthError::ReauthRequired
        );

        // Seamless renew works while active
        let rch = auth
            .renew_challenge(
                "user-owner-1",
                RenewChallengeRequest {
                    client_id: approved_client.client_id.clone(),
                },
            )
            .unwrap();
        let rmsg = renew_sign_message(
            &auth.device_id(),
            &approved_client.client_id,
            &rch.challenge_nonce,
        );
        let rsig = URL_SAFE_NO_PAD.encode(kp1.sign(&rmsg).as_ref());
        assert!(
            auth.renew_complete(
                "user-owner-1",
                RenewCompleteRequest {
                    client_id: approved_client.client_id.clone(),
                    challenge_id: rch.challenge_id,
                    signature: rsig,
                },
                true,
            )
            .is_ok()
        );

        // Revoking immediately rejects existing cookie AND renewal
        assert!(auth.revoke_client(&approved_client.client_id).unwrap());
        assert_eq!(
            auth.authorized_remote(&headers, "user-owner-1")
                .unwrap_err(),
            RemoteAuthError::DeviceRevoked
        );
        let renew_err = auth
            .renew_challenge(
                "user-owner-1",
                RenewChallengeRequest {
                    client_id: approved_client.client_id,
                },
            )
            .unwrap_err();
        assert_eq!(renew_err.0, StatusCode::UNAUTHORIZED);
        assert_eq!(renew_err.1, "device_revoked");
    }

    #[test]
    fn deny_cancel_and_restart_leave_no_authorization() {
        let (dir, auth) = make_auth();
        let (kp, pub_b64) = gen_ed25519();

        // 1. Deny flow
        let win = auth.open_pairing_window(120, None).unwrap();
        let ch = auth
            .pair_challenge(
                "user-owner-1",
                PairChallengeRequest {
                    invite_id: win.invite_id.clone().unwrap(),
                    invite_secret: win.invite_secret.clone().unwrap(),
                    client_name: "Denied Device".into(),
                    client_type: "web".into(),
                    public_key_alg: "ed25519".into(),
                    public_key: pub_b64.clone(),
                },
            )
            .unwrap();
        let msg = pairing_sign_message(
            &ch.device_id,
            win.invite_id.as_deref().unwrap(),
            &ch.challenge_nonce,
            kp.public_key().as_ref(),
        );
        let sig = URL_SAFE_NO_PAD.encode(kp.sign(&msg).as_ref());
        auth.pair_submit(
            "user-owner-1",
            PairSubmitRequest {
                request_id: ch.request_id.clone(),
                invite_id: win.invite_id.unwrap(),
                invite_secret: win.invite_secret.unwrap(),
                signature: sig,
            },
        )
        .unwrap();
        auth.deny_pending_pairing(&ch.request_id).unwrap();
        assert!(auth.list_clients().is_empty());

        // 2. Restart invalidates open invite
        let win2 = auth.open_pairing_window(120, None).unwrap();
        assert!(win2.active);
        drop(auth);
        let restarted = Auth::load_from_dir(dir.path().to_path_buf()).unwrap();
        assert!(!restarted.pairing_window_status(None).active);
        assert!(restarted.list_clients().is_empty());
    }
}
