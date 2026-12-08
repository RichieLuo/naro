#![allow(dead_code)]

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use reqwest::{StatusCode, blocking::Client, header, redirect::Policy};
use ring::{
    rand::{SecureRandom, SystemRandom},
    signature::{Ed25519KeyPair, KeyPair},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, OpenOptions},
    io::Write,
    path::PathBuf,
    time::Duration,
};

pub const DEFAULT_RELAY_URL: &str = "https://relay.naro.chat";

#[derive(Clone, Debug, Deserialize)]
pub struct ProviderMeta {
    pub id: String,
    pub name: String,
    pub configured: bool,
    #[serde(default)]
    pub callback_url: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct RelayPrivacyInfo {
    pub relay_url: String,
    pub summary: String,
    #[serde(default)]
    pub stored_records: Vec<String>,
    #[serde(default)]
    pub forwarded_content: String,
    #[serde(default)]
    pub proxy_logs: String,
    #[serde(default)]
    pub deletion_policy: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct RelayDeviceSummary {
    pub id: String,
    pub name: String,
    pub device_url: String,
    pub online: bool,
    #[serde(default)]
    pub created_at: u64,
    #[serde(default)]
    pub last_seen_at: u64,
}

#[derive(Clone, Debug, Deserialize)]
pub struct RelayAccountInfo {
    pub user_id: String,
    pub provider: String,
    #[serde(default)]
    pub providers: Vec<String>,
    pub relay_url: String,
    #[serde(default)]
    pub devices: Vec<RelayDeviceSummary>,
}

#[derive(Clone, Debug)]
pub struct NativeLoginPending {
    pub relay_url: String,
    pub provider: String,
    pub auth_url: String,
    pub poll_id: String,
    pub code_verifier: String,
}

#[derive(Clone, Debug)]
pub enum NativeLoginPoll {
    Pending,
    Completed {
        session_token: String,
        user_id: String,
        provider: String,
    },
    Failed(String),
}

#[derive(Clone, Debug, Deserialize)]
pub struct RegisteredDevice {
    pub device_id: String,
    pub device_url: String,
    pub relay_token: String,
    pub user_id: String,
    pub name: String,
}

fn http_client() -> Result<Client, String> {
    Client::builder()
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(20))
        .redirect(Policy::none())
        .build()
        .map_err(|_| "无法初始化网络客户端".to_owned())
}

pub fn fetch_providers(relay_url: &str) -> Result<Vec<ProviderMeta>, String> {
    let origin = crate::web::normalize_relay_url(relay_url)?;
    let resp = http_client()?
        .get(format!("{origin}/api/auth/providers"))
        .send()
        .map_err(|_| "无法连接中继服务器，请检查地址和网络。".to_owned())?;
    if !resp.status().is_success() {
        return Err(format!("中继服务器返回错误（{}）", resp.status().as_u16()));
    }
    #[derive(Deserialize)]
    struct Reply {
        providers: Vec<ProviderMeta>,
    }
    let reply: Reply = resp
        .json()
        .map_err(|_| "中继服务器返回的数据格式无效".to_owned())?;
    Ok(reply.providers)
}

pub fn fetch_privacy(relay_url: &str) -> Result<RelayPrivacyInfo, String> {
    let origin = crate::web::normalize_relay_url(relay_url)?;
    let resp = http_client()?
        .get(format!("{origin}/api/privacy"))
        .send()
        .map_err(|_| "无法获取数据与隐私说明，请检查网络。".to_owned())?;
    if !resp.status().is_success() {
        return Err(format!("中继服务器返回错误（{}）", resp.status().as_u16()));
    }
    resp.json().map_err(|_| "数据与隐私说明格式无效".to_owned())
}

pub fn start_native_login(relay_url: &str, provider: &str) -> Result<NativeLoginPending, String> {
    let origin = crate::web::normalize_relay_url(relay_url)?;
    let rng = SystemRandom::new();
    let mut verifier_bytes = [0u8; 36];
    rng.fill(&mut verifier_bytes)
        .map_err(|_| "无法生成登录校验随机数".to_owned())?;
    let code_verifier = URL_SAFE_NO_PAD.encode(verifier_bytes);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(code_verifier.as_bytes()));

    let resp = http_client()?
        .post(format!("{origin}/api/auth/native/start"))
        .header(header::ORIGIN, &origin)
        .json(&json!({
            "provider": provider,
            "client_type": "desktop",
            "code_challenge": challenge,
        }))
        .send()
        .map_err(|_| "无法连接中继服务器发起登录，请检查网络和中继地址。".to_owned())?;

    if !resp.status().is_success() {
        return Err(read_error(resp, "无法启动第三方登录"));
    }
    #[derive(Deserialize)]
    struct StartReply {
        auth_url: String,
        poll_id: String,
    }
    let data: StartReply = resp
        .json()
        .map_err(|_| "中继返回的登录参数无效".to_owned())?;
    Ok(NativeLoginPending {
        relay_url: origin,
        provider: provider.to_owned(),
        auth_url: data.auth_url,
        poll_id: data.poll_id,
        code_verifier,
    })
}

pub fn poll_native_login(pending: &NativeLoginPending) -> NativeLoginPoll {
    let Ok(client) = http_client() else {
        return NativeLoginPoll::Pending;
    };
    let resp = match client
        .post(format!("{}/api/auth/native/exchange", pending.relay_url))
        .header(header::ORIGIN, &pending.relay_url)
        .json(&json!({
            "poll_id": pending.poll_id,
            "code_verifier": pending.code_verifier,
        }))
        .send()
    {
        Ok(resp) => resp,
        Err(_) => return NativeLoginPoll::Pending,
    };
    if resp.status() == StatusCode::ACCEPTED {
        return NativeLoginPoll::Pending;
    }
    if !resp.status().is_success() {
        return NativeLoginPoll::Failed(read_error(resp, "登录未完成或已过期"));
    }
    #[derive(Deserialize)]
    struct ExchangeReply {
        session_token: String,
        user_id: String,
        provider: String,
    }
    match resp.json::<ExchangeReply>() {
        Ok(data) if !data.session_token.is_empty() => NativeLoginPoll::Completed {
            session_token: data.session_token,
            user_id: data.user_id,
            provider: data.provider,
        },
        _ => NativeLoginPoll::Failed("登录响应无效".into()),
    }
}

pub fn register_this_computer(
    relay_url: &str,
    session_token: &str,
    device_id: &str,
    device_name: &str,
) -> Result<RegisteredDevice, String> {
    let origin = crate::web::normalize_relay_url(relay_url)?;
    let resp = http_client()?
        .post(format!("{origin}/api/account/devices/register"))
        .bearer_auth(session_token)
        .header(header::ORIGIN, &origin)
        .json(&json!({
            "device_id": device_id,
            "name": device_name,
        }))
        .send()
        .map_err(|_| "无法向中继服务器注册这台电脑".to_owned())?;
    if !resp.status().is_success() {
        return Err(read_error(resp, "无法绑定这台电脑"));
    }
    resp.json()
        .map_err(|_| "中继返回的设备注册数据无效".to_owned())
}

pub fn fetch_account_info(
    relay_url: &str,
    session_token: &str,
) -> Result<RelayAccountInfo, String> {
    let origin = crate::web::normalize_relay_url(relay_url)?;
    let resp = http_client()?
        .get(format!("{origin}/api/account"))
        .bearer_auth(session_token)
        .send()
        .map_err(|_| "无法读取账号与设备目录".to_owned())?;
    if !resp.status().is_success() {
        return Err(read_error(resp, "登录状态已失效，请重新登录"));
    }
    resp.json().map_err(|_| "账号信息格式无效".to_owned())
}

pub fn logout_relay(relay_url: &str, session_token: &str) {
    if let Ok(origin) = crate::web::normalize_relay_url(relay_url)
        && let Ok(client) = http_client()
    {
        let _ = client
            .post(format!("{origin}/api/auth/logout"))
            .bearer_auth(session_token)
            .header(header::ORIGIN, &origin)
            .json(&json!({}))
            .send();
    }
}

pub fn delete_cloud_account(relay_url: &str, session_token: &str) -> Result<(), String> {
    let origin = crate::web::normalize_relay_url(relay_url)?;
    let resp = http_client()?
        .post(format!("{origin}/api/account/delete"))
        .bearer_auth(session_token)
        .header(header::ORIGIN, &origin)
        .json(&json!({"confirm": true}))
        .send()
        .map_err(|_| "无法连接中继服务器删除账号".to_owned())?;
    if !resp.status().is_success() {
        return Err(read_error(resp, "删除账号失败，请稍后重试"));
    }
    Ok(())
}

fn read_error(resp: reqwest::blocking::Response, fallback: &str) -> String {
    #[derive(Deserialize)]
    struct ErrBody {
        error: Option<String>,
    }
    resp.json::<ErrBody>()
        .ok()
        .and_then(|b| b.error)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| fallback.to_owned())
}

// -----------------------------------------------------------------------------
// Persistent Ed25519 client identity for connecting to other Naro computers
// -----------------------------------------------------------------------------

pub struct DesktopClientIdentity {
    keypair: Ed25519KeyPair,
}

impl DesktopClientIdentity {
    pub fn load_or_create() -> Result<Self, String> {
        let dir = crate::settings::state_dir()?;
        Self::load_or_create_in(dir)
    }

    pub fn load_or_create_in(dir: PathBuf) -> Result<Self, String> {
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let path = dir.join("client-identity.pkcs8");
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                let rng = SystemRandom::new();
                let doc = Ed25519KeyPair::generate_pkcs8(&rng)
                    .map_err(|_| "无法生成客户端密钥对".to_owned())?;
                let mut opts = OpenOptions::new();
                opts.write(true).create_new(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    opts.mode(0o600);
                }
                let mut f = opts.open(&path).map_err(|e| e.to_string())?;
                f.write_all(doc.as_ref())
                    .and_then(|()| f.sync_all())
                    .map_err(|e| e.to_string())?;
                doc.as_ref().to_vec()
            }
            Err(err) => return Err(err.to_string()),
        };
        let keypair = Ed25519KeyPair::from_pkcs8(&bytes)
            .map_err(|_| "本机客户端密钥文件格式无效".to_owned())?;
        Ok(Self { keypair })
    }

    pub fn public_key_bytes(&self) -> &[u8] {
        self.keypair.public_key().as_ref()
    }

    pub fn public_key_b64(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.public_key_bytes())
    }

    pub fn sign_b64(&self, message: &[u8]) -> String {
        URL_SAFE_NO_PAD.encode(self.keypair.sign(message).as_ref())
    }
}

#[derive(Default, Serialize, Deserialize)]
struct SavedRemoteClients {
    by_device_url: HashMap<String, String>,
    #[serde(default)]
    shared_by_account: HashMap<String, HashMap<String, SharedComputer>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedComputer {
    pub name: String,
    pub client_id: String,
}

impl SavedRemoteClients {
    fn load() -> Self {
        crate::settings::state_dir()
            .ok()
            .and_then(|dir| fs::read(dir.join("remote-clients.json")).ok())
            .and_then(|raw| serde_json::from_slice(&raw).ok())
            .unwrap_or_default()
    }

    fn save(&self) {
        let Ok(dir) = crate::settings::state_dir() else {
            return;
        };
        let Ok(bytes) = serde_json::to_vec_pretty(self) else {
            return;
        };
        if fs::create_dir_all(&dir).is_ok()
            && let Ok(mut tmp) = tempfile::NamedTempFile::new_in(&dir)
            && tmp.write_all(&bytes).is_ok()
            && tmp.as_file().sync_all().is_ok()
        {
            let _ = tmp.persist(dir.join("remote-clients.json"));
        }
    }
}

pub fn saved_client_id(device_url: &str) -> Option<String> {
    SavedRemoteClients::load().by_device_url.remove(device_url)
}

pub(super) fn saved_client_ids() -> HashMap<String, String> {
    SavedRemoteClients::load().by_device_url
}

pub fn save_client_id(device_url: &str, client_id: &str) {
    let mut saved = SavedRemoteClients::load();
    if saved
        .by_device_url
        .get(device_url)
        .is_none_or(|id| id != client_id)
    {
        saved
            .by_device_url
            .insert(device_url.to_owned(), client_id.to_owned());
        saved.save();
    }
}

fn shared_account_key(account: &crate::web::RemoteAccount) -> String {
    format!("{}|{}", account.relay_url, account.user_id)
}

pub fn saved_shared_computers(
    account: &crate::web::RemoteAccount,
) -> HashMap<String, SharedComputer> {
    SavedRemoteClients::load()
        .shared_by_account
        .remove(&shared_account_key(account))
        .unwrap_or_default()
}

pub fn save_shared_computers(
    account: &crate::web::RemoteAccount,
    devices: &HashMap<String, SharedComputer>,
) {
    let mut saved = SavedRemoteClients::load();
    if devices.is_empty() {
        saved.shared_by_account.remove(&shared_account_key(account));
    } else {
        saved
            .shared_by_account
            .insert(shared_account_key(account), devices.clone());
    }
    saved.save();
}

pub fn provider_display_name(provider: &str) -> &'static str {
    match provider {
        "google" => "Google",
        "github" => "GitHub",
        "apple" => "Apple",
        "x" => "X",
        _ => "第三方账号",
    }
}
