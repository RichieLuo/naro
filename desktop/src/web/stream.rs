use super::{ApiError, RequestSource, Web, live_snapshot};
use crate::service::{Run, RunRevision, Status};
use axum::{
    Extension,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{
        IntoResponse, Response,
        sse::{Event, KeepAlive, Sse},
    },
};
use futures_util::stream::unfold;
use serde::Serialize;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::watch;

struct RunStream {
    web: Web,
    run: Arc<Run>,
    client_id: Option<String>,
    revocation: watch::Receiver<u64>,
    changes: watch::Receiver<RunRevision>,
    previous: Option<RunRevision>,
    text: String,
    finished: bool,
    last_snapshot: Option<Instant>,
    last_snapshot_bytes: usize,
}

fn streaming_snapshot_interval(bytes: usize) -> Duration {
    if bytes >= 128 * 1024 {
        Duration::from_millis(500)
    } else if bytes >= 32 * 1024 {
        Duration::from_millis(350)
    } else {
        Duration::from_millis(250)
    }
}

#[derive(Serialize)]
struct Delta<'a> {
    after: Option<&'a str>,
    text: &'a str,
    activity: &'a str,
}

pub(super) async fn events(
    State(web): State<Web>,
    Extension(source): Extension<RequestSource>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    if !headers
        .get(header::ACCEPT)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            value
                .split(',')
                .any(|kind| kind.trim() == "text/event-stream")
        })
    {
        return Err(ApiError::Message(
            StatusCode::NOT_ACCEPTABLE,
            "需要事件流请求".into(),
        ));
    }
    let run = web.service.run(&id).map_err(ApiError::missing)?;
    let changes = run.subscribe();
    let revocation = web.auth.subscribe_revocation();
    let client_id = source.client_id().map(str::to_owned);
    let stream = unfold(
        RunStream {
            web,
            run,
            client_id,
            revocation,
            changes,
            previous: None,
            text: String::new(),
            finished: false,
            last_snapshot: None,
            last_snapshot_bytes: 0,
        },
        |mut stream| async move {
            let event = stream.next().await?;
            Some((event, stream))
        },
    );
    let response = Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(5)));
    Ok(([("x-accel-buffering", "no")], response).into_response())
}

impl RunStream {
    fn is_revoked(&self) -> bool {
        self.client_id
            .as_deref()
            .is_some_and(|id| !self.web.auth.is_client_active(id))
    }

    async fn next(&mut self) -> Option<Result<Event, axum::Error>> {
        if self.finished || self.is_revoked() {
            return None;
        }
        if let Some(previous) = self.previous {
            let unchanged = *self.changes.borrow_and_update() == previous;
            if unchanged {
                loop {
                    tokio::select! {
                        changed = self.changes.changed() => {
                            changed.ok()?;
                            break;
                        }
                        rev = self.revocation.changed() => {
                            if rev.is_err() || self.is_revoked() {
                                return None;
                            }
                        }
                    }
                }
            }
            if self.is_revoked() {
                return None;
            }
            // Group fragments that arrive within the same short burst. In-place
            // thinking-step appends trigger full snapshots, so coalesce them more
            // aggressively while still waking immediately on any urgent change.
            let current = *self.changes.borrow_and_update();
            if current.structure != previous.structure && current.urgent == previous.urgent {
                let interval = streaming_snapshot_interval(self.last_snapshot_bytes);
                let wait = self
                    .last_snapshot
                    .map_or(Duration::from_millis(25), |sent| {
                        interval.saturating_sub(sent.elapsed())
                    })
                    .max(Duration::from_millis(25));
                let deadline = tokio::time::Instant::now() + wait;
                loop {
                    tokio::select! {
                        _ = tokio::time::sleep_until(deadline) => break,
                        changed = self.changes.changed() => {
                            if changed.is_err() || self.changes.borrow_and_update().urgent != previous.urgent {
                                break;
                            }
                        }
                        rev = self.revocation.changed() => {
                            if rev.is_err() || self.is_revoked() {
                                return None;
                            }
                        }
                    }
                }
            } else {
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_millis(25)) => {}
                    rev = self.revocation.changed() => {
                        if rev.is_err() || self.is_revoked() {
                            return None;
                        }
                    }
                }
            }
        }
        if self.is_revoked() {
            return None;
        }
        let (revision, snapshot) = self.run.stream_snapshot();
        self.finished = snapshot.status != Status::Running;
        let replies = snapshot.replies();
        let tail = replies.last()?;
        let delta = if self
            .previous
            .is_some_and(|previous| previous.structure == revision.structure)
            && let Some(text) = tail.text.strip_prefix(&self.text)
        {
            Some(Event::default().event("delta").json_data(Delta {
                after: tail.after,
                text,
                activity: &snapshot.activity,
            }))
        } else {
            None
        };
        self.previous = Some(revision);
        self.text = tail.text.to_string();
        if let Some(delta) = delta {
            return Some(delta);
        }
        let web = self.web.clone();
        let run = self.run.clone();
        let encoded = tokio::task::spawn_blocking(move || {
            serde_json::to_string(&live_snapshot(&web, run.cwd(), snapshot))
        })
        .await
        .ok()?;
        match encoded {
            Ok(json) => {
                self.last_snapshot = Some(Instant::now());
                self.last_snapshot_bytes = json.len();
                Some(Ok(Event::default().event("snapshot").data(json)))
            }
            Err(error) => Some(Err(axum::Error::new(error))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streaming_snapshot_interval_scales_with_payload_size() {
        assert_eq!(streaming_snapshot_interval(0), Duration::from_millis(250));
        assert_eq!(
            streaming_snapshot_interval(32 * 1024 - 1),
            Duration::from_millis(250)
        );
        assert_eq!(
            streaming_snapshot_interval(32 * 1024),
            Duration::from_millis(350)
        );
        assert_eq!(
            streaming_snapshot_interval(128 * 1024),
            Duration::from_millis(500)
        );
    }
}
