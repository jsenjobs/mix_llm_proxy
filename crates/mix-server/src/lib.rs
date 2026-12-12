//! HTTP surface: the three protocol endpoints in front of the failover executor.

use std::sync::{Arc, Mutex};

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};

use mix_core::circuit::Circuits;
use mix_core::config::SharedConfig;
use mix_core::logstore::LogStore;
use mix_core::protocol::Protocol;
use mix_core::route;
use mix_core::script::Scripts;

pub mod auth;
pub mod errors;
pub mod forward;
pub mod headers;

/// Everything a handler needs; cheap to clone.
#[derive(Clone)]
pub struct AppState {
    pub config: SharedConfig,
    pub http: reqwest::Client,
    pub logs: Arc<LogStore>,
    pub circuits: forward::SharedCircuits,
    pub scripts: forward::SharedScripts,
}

impl AppState {
    pub fn new(config: SharedConfig, logs: LogStore) -> Self {
        let failover = config.load().failover.clone();
        Self {
            config,
            http: reqwest::Client::builder()
                .build()
                .expect("reqwest client"),
            logs: Arc::new(logs),
            circuits: Arc::new(Mutex::new(Circuits::new(&failover))),
            scripts: Arc::new(arc_swap::ArcSwap::from_pointee(Scripts::default())),
        }
    }
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/v1/models", get(list_models))
        .route("/v1/messages", post(messages))
        .route("/v1/responses", post(responses))
        .route("/v1/chat/completions", post(chat))
        .fallback(not_found)
        .with_state(state)
}

async fn not_found() -> Response {
    (StatusCode::NOT_FOUND, "not found").into_response()
}

async fn messages(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    proxy(state, Protocol::Messages, headers, body).await
}

async fn responses(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    proxy(state, Protocol::Responses, headers, body).await
}

async fn chat(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    proxy(state, Protocol::Chat, headers, body).await
}

async fn list_models(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let config = state.config.load_full();
    if !auth::authorized(&config.server.inbound_token, &headers) {
        return errors::protocol_error(Protocol::Chat, StatusCode::UNAUTHORIZED, "auth", "invalid token")
            .into_response();
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut data = Vec::new();
    for protocol in [Protocol::Messages, Protocol::Responses, Protocol::Chat] {
        for (id, context_window) in route::exposed_models_for(&config, protocol) {
            if !seen.insert(id.clone()) {
                continue;
            }
            let mut entry = json!({"id": id, "object": "model", "owned_by": "mix-llm-proxy"});
            if let Some(window) = context_window {
                entry["context_window"] = json!(window);
            }
            if let Some(display) = config
                .mapped_models
                .get(&id)
                .and_then(|m| m.display_name.clone())
            {
                entry["display_name"] = json!(display);
            }
            data.push(entry);
        }
    }
    Json(json!({"object": "list", "data": data})).into_response()
}

async fn proxy(state: AppState, protocol: Protocol, headers: HeaderMap, body: Value) -> Response {
    let config = state.config.load_full();
    if !auth::authorized(&config.server.inbound_token, &headers) {
        return errors::protocol_error(protocol, StatusCode::UNAUTHORIZED, "auth", "invalid token")
            .into_response();
    }
    let external_model = body
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if external_model.is_empty() {
        return errors::protocol_error(
            protocol,
            StatusCode::BAD_REQUEST,
            "invalid_model",
            "a model must be specified",
        )
        .into_response();
    }
    let stream = body.get("stream").and_then(Value::as_bool).unwrap_or(false);
    let mut ctx = forward::RequestContext::new(protocol, external_model, stream, &headers);
    match forward::execute(&state, &mut ctx, &headers, &body).await {
        Ok(result) => {
            let mut response = Response::new(match result.body {
                forward::FinalBody::Buffered(bytes) => axum::body::Body::from(bytes),
                forward::FinalBody::Stream(receiver) => axum::body::Body::from_stream(
                    tokio_stream::wrappers::ReceiverStream::new(receiver),
                ),
            });
            *response.status_mut() = result.status;
            for (name, value) in &result.headers {
                response.headers_mut().append(name.clone(), value.clone());
            }
            if stream {
                response.headers_mut().insert(
                    "content-type",
                    axum::http::HeaderValue::from_static("text/event-stream"),
                );
                response.headers_mut().insert(
                    "cache-control",
                    axum::http::HeaderValue::from_static("no-cache"),
                );
            }
            response
        }
        Err(error) => errors::protocol_error(
            protocol,
            error.status,
            if error.status == StatusCode::SERVICE_UNAVAILABLE {
                "overloaded"
            } else {
                "invalid_model"
            },
            &error.message,
        )
        .into_response(),
    }
}

/// Handle for a running server.
pub struct ServerHandle {
    pub addr: std::net::SocketAddr,
    pub shutdown: tokio::sync::oneshot::Sender<()>,
    pub join: tokio::task::JoinHandle<()>,
}

/// Bind and serve until `shutdown` fires.
pub async fn start(state: AppState, listen: &str) -> std::io::Result<ServerHandle> {
    let listener = tokio::net::TcpListener::bind(listen).await?;
    serve_on(state, listener).await
}

/// Serve on an already-bound listener (the TUI binds before its window
/// starts, so a busy port fails before any UI appears).
pub async fn serve_listener(
    state: AppState,
    listener: std::net::TcpListener,
) -> std::io::Result<ServerHandle> {
    listener.set_nonblocking(true)?;
    let listener = tokio::net::TcpListener::from_std(listener)?;
    serve_on(state, listener).await
}

async fn serve_on(
    state: AppState,
    listener: tokio::net::TcpListener,
) -> std::io::Result<ServerHandle> {
    let addr = listener.local_addr()?;
    let (shutdown, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let app = router(state);
    let join = tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = shutdown_rx.await;
            })
            .await;
    });
    Ok(ServerHandle {
        addr,
        shutdown,
        join,
    })
}

/// Compile scripts for a validated config and swap both into the server.
pub fn apply_config(
    state: &AppState,
    config: mix_core::config::Config,
) -> Result<(), mix_core::config::ConfigError> {
    let scripts = match Scripts::compile(&config) {
        Ok(scripts) => scripts,
        Err(errors) => return Err(mix_core::config::ConfigError::Validation(errors)),
    };
    state.scripts.store(Arc::new(scripts));
    state.config.store(Arc::new(config));
    Ok(())
}
