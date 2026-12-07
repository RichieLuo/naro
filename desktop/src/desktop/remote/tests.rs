use super::*;
use axum::{
    Json, Router,
    body::{Body, to_bytes},
    extract::Request,
    response::{IntoResponse, Response as AxumResponse},
};

const ID: &str = "0123456789abcdef0123456789abcdef";
const COOKIE: &str = "naro_device_v2=scoped-v2-token";
const SESSION_TOKEN: &str = "user-session-token-1234567890abcdef";
const FILE_KEY: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const DENIED_FILE_KEY: &str = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";
const LINK_TARGET: &str = "/Users/mac/WorkSpace/%E8%AF%B4%E6%98%8E.md:2";

#[test]
fn invite_input_accepts_only_valid_v2_invite_links() {
    let base = format!("https://example.test/devices/{ID}");
    let secret = "a".repeat(43);
    let (address, inv_id, inv_sec) =
        parse_invite_input(&format!("{base}#invite=v2.{ID}.{secret}")).unwrap();
    assert_eq!(address.as_str(), format!("{base}/"));
    assert_eq!(inv_id, ID);
    assert_eq!(inv_sec, secret);
    assert_eq!(
        endpoint(&address, &["sessions", "codex", "id/behind?query"]).as_str(),
        format!("{base}/api/sessions/codex/id%2Fbehind%3Fquery"),
    );
    // Legacy 8-digit #pair= links must be rejected!
    assert!(parse_invite_input(&format!("{base}#pair=00123456")).is_err());
    assert!(parse_invite_input(&base).is_err());
    assert!(parse_invite_input(&format!("{base}?name=mac#invite=v2.{ID}.{secret}")).is_err());
    assert!(
        parse_invite_input(&format!(
            "https://user@example.test/#invite=v2.{ID}.{secret}"
        ))
        .is_err()
    );
    assert!(parse_invite_input(&format!("http://192.168.1.2/#invite=v2.{ID}.{secret}")).is_err());
}

#[test]
fn remote_wire_preserves_work_and_never_converts_host_files_into_local_paths() {
    let image_link = format!("/api/previews/{FILE_KEY}");
    let transcript: RemoteTranscript = serde_json::from_value(json!({
        "model": "chosen", "reasoning_effort": "ultra",
        "agents": [{"id": "child", "name": "Runner", "status": "complete"}],
        "messages": [{
            "role": "user", "text": "Look at this", "turn_id": "turn-1",
            "local_files": [{"path": "/private/file.txt", "directory": false}],
            "attachments": [
                {"name": "preview.png", "url": "/api/previews/inline-0123"},
                {"name": "external.png", "url": "https://example.test/api/previews/secret"}
            ]
        }, {
            "role": "assistant", "text": "Here is the output",
            "work": {"images": ["/private/output.png"]},
            "rendered": {
                "previews": [{"name": "output.png", "url": "/api/previews/0123"}],
                "file_links": {
                    (LINK_TARGET): FILE_KEY,
                    "output.png": image_link,
                    "other.md": "../../logout",
                    "unsafe.png": "/api/previews/../../logout"
                }
            }
        }]
    }))
    .unwrap();
    let transcript = Transcript::from(transcript);
    assert_eq!(transcript.reasoning_effort.as_deref(), Some("ultra"));
    assert_eq!(transcript.agents.as_ref().unwrap()[0].name, "Runner");
    let older: RemoteTranscript = serde_json::from_value(json!({"messages": []})).unwrap();
    assert!(Transcript::from(older).agents.is_none());
    assert!(transcript.messages[0].local_files.is_empty());
    assert!(matches!(
        &transcript.messages[0].attachments[0].image,
        Some(HistoryImage::Remote(key)) if key == "inline-0123"
    ));
    assert!(transcript.messages[0].attachments[1].image.is_none());
    assert!(transcript.messages[1].work.images.is_empty());
    assert_eq!(transcript.messages[1].work.remote_previews.len(), 1);
    assert_eq!(
        transcript.messages[1].work.remote_file_links,
        BTreeMap::from([
            (LINK_TARGET.into(), FILE_KEY.into()),
            ("output.png".into(), image_link),
        ])
    );

    let live: LiveSnapshot = serde_json::from_value(json!({
        "id": "run", "provider": "codex", "title": "Run",
        "status": "running", "prompt": "Start", "output": "First", "images": [], "activity": "",
        "follow_ups": [{
            "id": "follow", "mode": "queue", "delivery": "sent", "prompt": "Next",
            "images": [], "image_start": 0, "output": "Second"
        }],
        "replies": [{
            "after": null,
            "work": {"steps": [{"id": "thinking", "kind": "thinking", "status": "running"}]},
            "rendered": {"file_links": {"README.md": FILE_KEY}}
        }, {
            "after": "follow", "work": {"plan": [{"step": "Finish", "status": "pending"}]},
            "rendered": {
                "previews": [{"name": "unsafe.png", "url": "/api/previews/../../logout"}],
                "file_links": {(LINK_TARGET): FILE_KEY}
            }
        }]
    }))
    .unwrap();
    let snapshot = Snapshot::from(live);
    assert_eq!(snapshot.work.steps[0].id, "thinking");
    assert_eq!(snapshot.work.remote_file_links["README.md"], FILE_KEY);
    assert_eq!(snapshot.follow_ups[0].work.plan[0].step, "Finish");
    assert!(snapshot.follow_ups[0].work.remote_previews.is_empty());
    assert_eq!(
        snapshot.follow_ups[0].work.remote_file_links[LINK_TARGET],
        FILE_KEY
    );
}

#[test]
fn remote_client_uses_v2_renewal_and_existing_control_endpoints() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    listener.set_nonblocking(true).unwrap();
    let (shutdown, done) = tokio::sync::oneshot::channel();
    let server = std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                axum::serve(listener, Router::new().fallback(device_api))
                    .with_graceful_shutdown(async {
                        let _ = done.await;
                    })
                    .await
                    .unwrap();
            });
    });

    let temp = tempfile::tempdir().unwrap();
    let identity =
        super::super::account::DesktopClientIdentity::load_or_create_in(temp.path().to_path_buf())
            .unwrap();
    let address = format!("{origin}/devices/{ID}/");
    let client = RemoteClient::reconnect_authorized_with_identity(
        &address,
        SESSION_TOKEN,
        "client-1",
        &identity,
    )
    .unwrap();
    assert_eq!(client.name(), "Test Mac");
    assert_eq!(client.address(), address);
    let workspace_snap = client.workspace_snapshot(false).unwrap();
    assert!(workspace_snap.projects.is_empty());
    assert!(workspace_snap.conversations.is_empty());
    assert!(client.snapshot("missing").unwrap().is_none());
    assert!(client.snapshot("redirect").is_err());
    let active = client.snapshot("active").unwrap().unwrap();
    assert_eq!(active.run.provider, Provider::Claude);
    assert_eq!(active.replies()[0].text, "Current reply");
    assert_eq!(client.image("active", 0).unwrap(), b"test png");
    let file = client.file_preview(FILE_KEY).unwrap();
    assert_eq!(file.name, "说明.md");
    assert_eq!(file.text, "# Test Mac\n[Details](docs/details.md)\n");
    assert_eq!(
        file.file_links,
        BTreeMap::from([("docs/details.md".into(), FILE_KEY.into())])
    );
    assert!(client.file_preview("../../logout").is_err());
    assert!(
        matches!(client.file_preview(DENIED_FILE_KEY), Err(error) if error == REMOTE_FILE_ACCESS_DENIED)
    );
    assert_eq!(
        client.preview("denied").unwrap_err(),
        REMOTE_FILE_ACCESS_DENIED
    );
    let workspace = std::path::Path::new("/workspace");
    assert_eq!(
        client.git_status(workspace).unwrap_err(),
        web::REMOTE_GIT_ACCESS_DENIED
    );
    assert_eq!(
        client
            .git_action(workspace, &crate::git::GitAction::Fetch)
            .unwrap_err(),
        web::REMOTE_GIT_ACCESS_DENIED,
    );
    assert_eq!(
        client.preview("other-forbidden").unwrap_err(),
        "其他权限错误"
    );
    client.stop("active").unwrap();
    let runs: Value = client.collaboration_get(&["collaborations"]).unwrap();
    assert_eq!(runs[0]["parent_session_id"], "parent-native");
    let operation_id = uuid::Uuid::new_v4().to_string();
    let run: Value = client
        .collaboration_post(
            &["collaborations", "c", "actions"],
            &json!({"operation_id": operation_id, "action": "stop"}),
        )
        .unwrap();
    assert_eq!(run["status"], "stopped");
    let error = client
        .collaboration_get::<Value>(&["collaborations-denied"])
        .unwrap_err();
    assert!(error.starts_with("403"));
    assert!(super::super::collaboration::is_access_denied(&error));

    let (_, history, _) = client.history("history", false, None).unwrap();
    let history = history.unwrap();
    client.remember_history("history", &history);
    let cached = client.cached_transcript("history").unwrap();
    assert_eq!(cached.messages[0].text, "Previously read");
    assert!(client.cached_transcript("other-history").is_none());
    let (_, revalidated, active) = client
        .history("history", false, cached.revision.as_deref())
        .unwrap();
    assert!(revalidated.is_none());
    assert_eq!(active.unwrap().id, "current-run");
    let revoked = client.history("revoked", false, None).unwrap_err();
    assert!(revoked.discard_cached);
    assert!(client.cached_transcript("history").is_none());

    shutdown.send(()).unwrap();
    server.join().unwrap();
}

async fn device_api(request: Request) -> AxumResponse {
    let scope = format!("/devices/{ID}/");
    let path = request.uri().path().strip_prefix(&scope).unwrap();
    let auth = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok());
    assert_eq!(auth, Some(&format!("Bearer {SESSION_TOKEN}")[..]));
    let cookie = request.headers().get(header::COOKIE);
    if path == "api/auth/renew/challenge" {
        assert_eq!(request.method(), Method::POST);
        assert_origins_match(&request);
        let body = to_bytes(request.into_body(), 4096).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap(),
            json!({"client_id": "client-1"})
        );
        return Json(json!({
            "challenge_id": "ch-1",
            "challenge_nonce": "nonce-1",
            "expires_in": 30
        }))
        .into_response();
    }
    if path == "api/auth/renew" {
        assert_eq!(request.method(), Method::POST);
        assert_origins_match(&request);
        let cookie = format!("{COOKIE}; Path={scope}; Max-Age=2592000; HttpOnly; SameSite=Strict");
        return (
            [(header::SET_COOKIE, cookie)],
            Json(json!({"paired": true, "client_id": "client-1", "name": "Test Mac"})),
        )
            .into_response();
    }
    assert_eq!(cookie.unwrap(), COOKIE);
    match path {
        "api/access" => {
            Json(json!({"paired": true, "online": true, "name": "Test Mac"})).into_response()
        }
        "api/workspace" => {
            Json(json!({"projects": [], "conversations": []})).into_response()
        }
        "api/conversations/history" => {
            let transcript = match request.uri().query() {
                Some("refresh=false&since=rev-1") => Value::Null,
                Some("refresh=false") => json!({
                    "messages": [{"role":"assistant","text":"Previously read"}],
                    "revision": "rev-1"
                }),
                query => panic!("Unexpected history query: {query:?}"),
            };
            Json(json!({
                "conversation": {
                    "id": "history",
                    "project_id": "proj-1",
                    "title": "History",
                    "named": true,
                    "cwd": "/workspace",
                    "last_provider": "codex",
                    "linked_providers": ["codex"],
                    "pinned": false,
                    "archived": false,
                    "turn_count": 1,
                    "created_at": 1,
                    "updated_at": 1
                },
                "transcript": transcript,
                "active": {
                    "id": "current-run",
                    "conversation_id": "history",
                    "project_id": "proj-1",
                    "provider": "codex",
                    "title": "History"
                },
            })).into_response()
        }
        "api/conversations/revoked" => {
            (StatusCode::UNAUTHORIZED, Json(json!({"error":"Pairing revoked"}))).into_response()
        }
        "api/collaborations" => {
            assert_eq!(request.method(), Method::GET);
            Json(json!([{"id":"c","parent_provider":"codex","parent_session_id":"parent-native",
                "helpers":[{"id":"h","profile":{"provider":"codex"},"session_id":"helper-native"}]}])).into_response()
        }
        "api/models/codex" => {
            assert_eq!(request.uri().query(), Some("settings=true&refresh=true"));
            Json(json!({"models":[{"id":"real-cli-model"}]})).into_response()
        }
        "api/collaborations/c/actions" => {
            assert_eq!(request.method(), Method::POST);
            assert_origins_match(&request);
            let body:Value = serde_json::from_slice(&to_bytes(request.into_body(), 4096).await.unwrap()).unwrap();
            assert_eq!(body["action"], "stop");
            assert!(uuid::Uuid::parse_str(body["operation_id"].as_str().unwrap()).is_ok());
            Json(json!({"id":"c","status":"stopped"})).into_response()
        }
        "api/helper-profiles" => {
            assert_eq!(request.method(), Method::POST);
            assert_origins_match(&request);
            let body:Value = serde_json::from_slice(&to_bytes(request.into_body(), 4096).await.unwrap()).unwrap();
            assert!(uuid::Uuid::parse_str(body["operation_id"].as_str().unwrap()).is_ok());
            Json(body["profile"].clone()).into_response()
        }
        "api/collaborations-denied" => (StatusCode::FORBIDDEN, Json(json!({"error":"privacy denied"}))).into_response(),
        "api/runs/missing" => StatusCode::NOT_FOUND.into_response(),
        "api/runs/redirect" => (
            StatusCode::TEMPORARY_REDIRECT,
            [(header::LOCATION, format!("{scope}api/runs/missing"))],
        )
            .into_response(),
        "api/runs/active" => AxumResponse::builder()
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(
                r#"{"id":"active","conversation_id":"history","project_id":"proj-1","provider":"claude",
                "title":"History","status":"running",
                "prompt":"Current prompt","output":"Current reply","images":[],"activity":"Working"}"#,
            ))
            .unwrap(),
        "api/runs/active/images/0" => AxumResponse::builder()
            .header(header::CONTENT_TYPE, "image/png")
            .body(Body::from("test png"))
            .unwrap(),
        path if path.strip_prefix("api/file-previews/") == Some(DENIED_FILE_KEY)
            || path == "api/previews/denied" => (
                StatusCode::FORBIDDEN,
                Json(json!({"code": "remote_file_access_disabled", "error": "Host-language message"})),
            )
            .into_response(),
        "api/git/status" | "api/git/action" => (
            StatusCode::FORBIDDEN,
            Json(json!({"code": "remote_git_access_disabled", "error": "Host-language message"})),
        )
            .into_response(),
        "api/previews/other-forbidden" => (
            StatusCode::FORBIDDEN,
            Json(json!({"error": "其他权限错误"})),
        )
            .into_response(),
        path if path.strip_prefix("api/file-previews/") == Some(FILE_KEY) => {
            assert_eq!(request.method(), Method::GET);
            Json(json!({
                "name": "说明.md",
                "text": "# Test Mac\n[Details](docs/details.md)\n",
                "file_links": {"docs/details.md": FILE_KEY, "other.md": "../../logout"}
            }))
            .into_response()
        }
        "api/runs/active/stop" => {
            assert_eq!(request.method(), Method::POST);
            assert_origins_match(&request);
            let body = to_bytes(request.into_body(), 4096).await.unwrap();
            assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(), json!({}));
            StatusCode::NO_CONTENT.into_response()
        }
        _ => panic!("unexpected API path: {path}"),
    }
}

fn assert_origins_match(request: &Request) {
    let host = request
        .headers()
        .get(header::HOST)
        .unwrap()
        .to_str()
        .unwrap();
    assert_eq!(
        request.headers().get(header::ORIGIN).unwrap(),
        &format!("http://{host}")
    );
}
