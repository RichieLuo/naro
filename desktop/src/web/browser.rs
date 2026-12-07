use super::*;
use crate::browser_bridge::{EXTENSION, Exchange};
use axum::{Form, http::HeaderMap, response::Html};

pub(super) fn extension_request(host: &str, local: &str, headers: &HeaderMap) -> bool {
    host == local
        && !headers.contains_key(remote::BRIDGE_SECRET_HEADER)
        && headers.get(header::ORIGIN).and_then(|s| s.to_str().ok()) == Some(EXTENSION)
}
pub(super) async fn exchange(
    State(web): State<Web>,
    headers: HeaderMap,
    Json(msg): Json<Exchange>,
) -> Result<Json<Value>, StatusCode> {
    let secret = headers
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "))
        .ok_or(StatusCode::UNAUTHORIZED)?;
    web.orchestrator
        .browser()
        .exchange(secret, msg)
        .map(Json)
        .map_err(|_| StatusCode::FORBIDDEN)
}
pub(super) async fn manage(State(web): State<Web>) -> Html<String> {
    let site = web
        .orchestrator
        .browser()
        .site()
        .unwrap_or_else(|| "未连接".into());
    Html(format!(
        r#"<!doctype html><html lang="zh"><meta charset="utf-8"><title>Naro 浏览器桥接</title><h1>Naro 浏览器桥接</h1><p>当前连接：{site}</p><form method="post" action="/api/local/browser/invite"><label>允许的测试站点（精确来源，含非默认端口） <input required type="url" name="site" placeholder="https://orders.example.com"></label><button>替换授权并生成配对票据</button></form><form method="post" action="/api/local/browser/revoke"><button>撤销连接和待用票据</button></form></html>"#
    ))
}
#[derive(serde::Deserialize)]
pub(super) struct Invite {
    site: String,
}
pub(super) async fn invite(
    State(web): State<Web>,
    Form(form): Form<Invite>,
) -> Result<Html<String>, StatusCode> {
    if form.site == web.local {
        return Err(StatusCode::BAD_REQUEST);
    }
    let ticket = web
        .orchestrator
        .browser()
        .invite(form.site)
        .map_err(|_| StatusCode::BAD_REQUEST)?;
    Ok(Html(format!(
        r#"<!doctype html><meta charset="utf-8"><title>Naro 配对</title><p>在允许的测试页打开 Naro 扩展，输入一次性票据（120 秒有效）。</p><code>{ticket}</code><p><a href="/api/local/browser">管理连接</a></p>"#
    )))
}
pub(super) async fn revoke(State(web): State<Web>) -> axum::response::Redirect {
    web.orchestrator.browser().revoke();
    axum::response::Redirect::to("/api/local/browser")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_foreign_origin_host_and_relay() {
        let local = "127.0.0.1:4318";
        let mut headers = HeaderMap::new();
        for origin in [
            "null",
            "https://orders.example",
            "chrome-extension://another",
            EXTENSION,
        ] {
            headers.insert(header::ORIGIN, HeaderValue::from_static(origin));
            assert_eq!(
                extension_request(local, local, &headers),
                origin == EXTENSION
            );
        }
        assert!(!extension_request("external.example", local, &headers));
        headers.insert(
            remote::BRIDGE_SECRET_HEADER,
            HeaderValue::from_static("test"),
        );
        assert!(!extension_request(local, local, &headers));
    }
}
