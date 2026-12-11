//! Loopback-only authenticated API transport for Naro Orchestration.
use reqwest::{Method, blocking::Client, header};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Clone)]
pub(in crate::desktop) struct LocalApi {
    http: Client,
    base: url::Url,
    origin: String,
    cookie: String,
}

impl LocalApi {
    #[cfg(test)]
    pub(super) fn dummy(address: &str) -> Self {
        let base = url::Url::parse(address).expect("valid dummy url");
        let origin = base.origin().ascii_serialization();
        Self {
            http: Client::new(),
            base,
            origin,
            cookie: "narolink=test".to_owned(),
        }
    }

    pub fn connect(address: &str, code: &str) -> Result<Self, String> {
        let base = url::Url::parse(address).map_err(|error| error.to_string())?;
        if base.scheme() != "http"
            || !matches!(base.host_str(), Some("127.0.0.1" | "::1" | "localhost"))
            || !base.username().is_empty()
            || base.password().is_some()
        {
            return Err("智能编排只连接 Naro Gateway 的本机地址".into());
        }
        let origin = base.origin().ascii_serialization();
        let http = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(4))
            .timeout(Duration::from_secs(45))
            .build()
            .map_err(|error| error.to_string())?;
        let response = http
            .post(base.join("/api/pair").map_err(|error| error.to_string())?)
            .header(header::ORIGIN, &origin)
            .json(&json!({"code": code}))
            .send()
            .map_err(|error| format!("无法连接 Naro 本机编排 API：{error}"))?;
        let cookie = response
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .filter_map(|value| value.split(';').next())
            .find(|value| value.starts_with("narolink="))
            .map(str::to_owned);
        decode::<Value>(response)?;
        Ok(Self {
            http,
            base,
            origin,
            cookie: cookie.ok_or("本机配对未返回会话凭据")?,
        })
    }

    pub fn request<T: DeserializeOwned>(
        &self,
        path: &[&str],
        body: Option<&Value>,
    ) -> Result<T, String> {
        let mut url = self.base.clone();
        url.path_segments_mut()
            .map_err(|_| "无效的本机 Gateway 地址")?
            .clear()
            .push("api")
            .extend(path);
        let mut request = self
            .http
            .request(
                if body.is_some() {
                    Method::POST
                } else {
                    Method::GET
                },
                url,
            )
            .header(header::COOKIE, &self.cookie)
            .header(header::ORIGIN, &self.origin);
        if let Some(body) = body {
            request = request.json(body);
        }
        decode(
            request
                .send()
                .map_err(|error| format!("Naro 编排请求未确认：{error}"))?,
        )
    }
}

fn decode<T: DeserializeOwned>(response: reqwest::blocking::Response) -> Result<T, String> {
    let status = response.status();
    let text = response.text().map_err(|error| error.to_string())?;
    if !status.is_success() {
        let value = serde_json::from_str::<Value>(&text).unwrap_or_default();
        let reason = value["error"]
            .as_str()
            .or(value["message"].as_str())
            .map(str::to_owned)
            .unwrap_or_else(|| text.chars().take(1500).collect());
        return Err(if reason.is_empty() {
            format!("请求失败（{}）", status.as_u16())
        } else {
            reason
        });
    }
    serde_json::from_str(&text).map_err(|error| format!("无法解析编排数据：{error}"))
}
