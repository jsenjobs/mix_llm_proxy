//! A scriptable fake upstream that records what it receives.

#![allow(dead_code)]

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::{OriginalUri, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::any;

#[derive(Clone, Debug)]
pub struct Recorded {
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: serde_json::Value,
}

impl Recorded {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

#[derive(Clone)]
pub enum Reply {
    Json {
        status: u16,
        body: serde_json::Value,
    },
    Raw {
        status: u16,
        body: &'static str,
    },
    Sse {
        chunks: Vec<String>,
    },
    SseDelayed {
        delay: Duration,
        chunks: Vec<String>,
    },
    /// Delay before every chunk, exercising keepalives between events.
    SsePaced {
        delay: Duration,
        chunks: Vec<String>,
    },
    /// Emits the chunks, then fails the response body stream (simulates an
    /// upstream connection dropping mid-body).
    BrokenStream {
        content_type: &'static str,
        chunks: Vec<String>,
    },
    Sleep {
        delay: Duration,
    },
}

#[derive(Clone)]
pub struct FakeUpstream {
    pub url: String,
    pub recordings: Arc<Mutex<Vec<Recorded>>>,
    pub hits: Arc<Mutex<u32>>,
}

struct Shared {
    recordings: Arc<Mutex<Vec<Recorded>>>,
    hits: Arc<Mutex<u32>>,
    queue: Arc<Mutex<VecDeque<Reply>>>,
}

pub async fn start(replies: Vec<Reply>) -> FakeUpstream {
    let shared = Arc::new(Shared {
        recordings: Arc::new(Mutex::new(Vec::new())),
        hits: Arc::new(Mutex::new(0)),
        queue: Arc::new(Mutex::new(VecDeque::from(replies))),
    });
    let app = axum::Router::new()
        .fallback(any(handler))
        .with_state(shared.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    FakeUpstream {
        url: format!("http://{addr}"),
        recordings: shared.recordings.clone(),
        hits: shared.hits.clone(),
    }
}

async fn handler(
    State(shared): State<Arc<Shared>>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    *shared.hits.lock().unwrap() += 1;
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null);
    let headers: Vec<(String, String)> = headers
        .iter()
        .map(|(n, v)| (n.as_str().to_string(), v.to_str().unwrap_or("").to_string()))
        .collect();
    shared.recordings.lock().unwrap().push(Recorded {
        path: uri.path().to_string(),
        headers,
        body,
    });
    let reply = shared
        .queue
        .lock()
        .unwrap()
        .pop_front()
        .unwrap_or(Reply::Json {
            status: 200,
            body: serde_json::json!({"ok": true}),
        });
    match reply {
        Reply::Json { status, body } => {
            (StatusCode::from_u16(status).unwrap(), axum::Json(body)).into_response()
        }
        Reply::Raw { status, body } => (
            StatusCode::from_u16(status).unwrap(),
            [("content-type", "text/html")],
            body,
        )
            .into_response(),
        Reply::Sse { chunks } => sse(chunks, None),
        Reply::SseDelayed { delay, chunks } => sse(chunks, Some(delay)),
        Reply::SsePaced { delay, chunks } => sse_paced(chunks, delay),
        Reply::BrokenStream {
            content_type,
            chunks,
        } => broken_stream(chunks, content_type),
        Reply::Sleep { delay } => {
            tokio::time::sleep(delay).await;
            axum::Json(serde_json::json!({"ok": true})).into_response()
        }
    }
}

fn sse(chunks: Vec<String>, delay: Option<Duration>) -> Response {
    let stream = futures_util::stream::unfold(
        (chunks.into_iter(), delay),
        |(mut chunks, delay)| async move {
            if let Some(delay) = delay {
                tokio::time::sleep(delay).await;
            }
            chunks
                .next()
                .map(|chunk| (Ok::<_, std::io::Error>(chunk), (chunks, None)))
        },
    );
    Response::builder()
        .status(200)
        .header("content-type", "text/event-stream")
        .body(axum::body::Body::from_stream(stream))
        .unwrap()
}

fn sse_paced(chunks: Vec<String>, delay: Duration) -> Response {
    let stream = futures_util::stream::unfold(chunks.into_iter(), move |mut chunks| async move {
        tokio::time::sleep(delay).await;
        chunks
            .next()
            .map(|chunk| (Ok::<_, std::io::Error>(chunk), chunks))
    });
    Response::builder()
        .status(200)
        .header("content-type", "text/event-stream")
        .body(axum::body::Body::from_stream(stream))
        .unwrap()
}

fn broken_stream(chunks: Vec<String>, content_type: &'static str) -> Response {
    let stream = futures_util::stream::unfold(
        (chunks.into_iter(), false),
        |(mut chunks, failed)| async move {
            // A small pause lets hyper flush the response headers / earlier
            // chunks before the body stream fails.
            tokio::time::sleep(Duration::from_millis(30)).await;
            if let Some(chunk) = chunks.next() {
                return Some((
                    Ok::<_, std::io::Error>(Bytes::from(chunk)),
                    (chunks, failed),
                ));
            }
            if !failed {
                return Some((
                    Err(std::io::Error::other("upstream body aborted")),
                    (chunks, true),
                ));
            }
            None
        },
    );
    Response::builder()
        .status(200)
        .header("content-type", content_type)
        .body(axum::body::Body::from_stream(stream))
        .unwrap()
}
