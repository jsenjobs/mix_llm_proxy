//! HTTP surface: the three protocol endpoints in front of the failover executor.

use std::sync::{Arc, Mutex};

use axum::extract::{OriginalUri, Path, State};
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
use mix_core::takeover::AgentKind;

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
        let snapshot = config.load();
        let failover = snapshot.failover.clone();
        let connect_timeout = std::time::Duration::from_millis(
            snapshot.server.connect_timeout_ms.max(1),
        );
        Self {
            config,
            http: reqwest::Client::builder()
                .connect_timeout(connect_timeout)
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
        .route("/{harness}/{profile}/v1/models", get(list_models_scoped))
        .route("/{harness}/{profile}/v1/messages", post(messages_scoped))
        .route("/{harness}/{profile}/v1/responses", post(responses_scoped))
        .route(
            "/{harness}/{profile}/v1/chat/completions",
            post(chat_scoped),
        )
        .route(
            "/{harness}/{profile}/v1beta/models",
            get(gemini_models_scoped),
        )
        .route(
            "/{harness}/{profile}/v1beta/{*action}",
            post(gemini_generate_scoped),
        )
        .fallback(not_found)
        .with_state(state)
}

async fn not_found() -> Response {
    (StatusCode::NOT_FOUND, "not found").into_response()
}

async fn messages_scoped(
    State(state): State<AppState>,
    Path((harness, profile)): Path<(String, String)>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    match AgentKind::from_key(&harness) {
        Some(kind) => proxy_scoped(state, kind, profile, Protocol::Messages, headers, body).await,
        None => harness_not_found(&harness, &profile),
    }
}

async fn responses_scoped(
    State(state): State<AppState>,
    Path((harness, profile)): Path<(String, String)>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    match AgentKind::from_key(&harness) {
        Some(kind) => proxy_scoped(state, kind, profile, Protocol::Responses, headers, body).await,
        None => harness_not_found(&harness, &profile),
    }
}

async fn chat_scoped(
    State(state): State<AppState>,
    Path((harness, profile)): Path<(String, String)>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    match AgentKind::from_key(&harness) {
        Some(kind) => proxy_scoped(state, kind, profile, Protocol::Chat, headers, body).await,
        None => harness_not_found(&harness, &profile),
    }
}

async fn gemini_models_scoped(
    State(state): State<AppState>,
    Path((harness, profile)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let Some(kind) = AgentKind::from_key(&harness) else {
        return harness_not_found(&harness, &profile);
    };
    if kind.protocol() != Protocol::Gemini {
        return harness_not_found(&harness, &profile);
    }
    let config = state.config.load_full();
    if !auth::authorized(&config.server.inbound_token, &headers) {
        return errors::protocol_error(
            Protocol::Gemini,
            StatusCode::UNAUTHORIZED,
            "auth",
            "invalid token",
        )
        .into_response();
    }
    if route::profile_config(&config, kind, &profile).is_none() {
        return harness_not_found(kind.key(), &profile);
    }
    let models = route::exposed_models_for_profile(&config, kind, &profile, Protocol::Gemini);
    let models: Vec<Value> = models
        .into_iter()
        .map(|(id, context_window)| {
            let mut model = json!({
                "name": format!("models/{id}"),
                "displayName": id,
                "supportedGenerationMethods": ["generateContent", "streamGenerateContent"],
            });
            if let Some(window) = context_window {
                model["inputTokenLimit"] = json!(window);
            }
            model
        })
        .collect();
    Json(json!({"models": models})).into_response()
}

async fn gemini_generate_scoped(
    State(state): State<AppState>,
    Path((harness, profile, action)): Path<(String, String, String)>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let Some(kind) = AgentKind::from_key(&harness) else {
        return harness_not_found(&harness, &profile);
    };
    if kind.protocol() != Protocol::Gemini {
        return harness_not_found(&harness, &profile);
    }
    let Some(external_model) = gemini_model_from_action(&action) else {
        return errors::protocol_error(
            Protocol::Gemini,
            StatusCode::BAD_REQUEST,
            "invalid_model",
            "the Gemini action does not contain a model",
        )
        .into_response();
    };
    let query = uri.query().map(str::to_string);
    let stream = action.contains("streamGenerateContent")
        || query
            .as_deref()
            .is_some_and(|query| query.split('&').any(|part| part == "alt=sse"));
    let mut ctx = forward::RequestContext::new(Protocol::Gemini, external_model, stream, &headers);
    ctx.harness = Some(kind);
    ctx.config_name = Some(profile);
    ctx.action = Some(action);
    ctx.query = query;
    match forward::execute(&state, &mut ctx, &headers, &body).await {
        Ok(result) => proxy_response(result, stream),
        Err(error) => errors::protocol_error(
            Protocol::Gemini,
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

fn gemini_model_from_action(action: &str) -> Option<String> {
    action
        .strip_prefix("models/")?
        .split_once(':')
        .map(|(model, _)| model.to_string())
        .filter(|model| !model.is_empty())
}

async fn list_models_scoped(
    State(state): State<AppState>,
    Path((harness, profile)): Path<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let Some(kind) = AgentKind::from_key(&harness) else {
        return harness_not_found(&harness, &profile);
    };
    list_models_common(state, headers, kind, profile).await
}

async fn list_models_common(
    state: AppState,
    headers: HeaderMap,
    kind: AgentKind,
    profile: String,
) -> Response {
    let config = state.config.load_full();
    if !auth::authorized(&config.server.inbound_token, &headers) {
        return errors::protocol_error(
            Protocol::Chat,
            StatusCode::UNAUTHORIZED,
            "auth",
            "invalid token",
        )
        .into_response();
    }
    if route::profile_config(&config, kind, &profile).is_none() {
        return harness_not_found(kind.key(), &profile);
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut data = Vec::new();
    for protocol in [kind.protocol()] {
        let models = route::exposed_models_for_profile(&config, kind, &profile, protocol);
        for (id, context_window) in models {
            if !seen.insert(id.clone()) {
                continue;
            }
            let mut entry = json!({"id": id, "object": "model", "owned_by": "mix-llm-proxy"});
            if let Some(window) = context_window {
                entry["context_window"] = json!(window);
            }
            data.push(entry);
        }
    }
    Json(json!({"object": "list", "data": data})).into_response()
}

fn harness_not_found(harness: &str, profile: &str) -> Response {
    errors::protocol_error(
        Protocol::Chat,
        StatusCode::NOT_FOUND,
        "harness_not_found",
        &format!("harness config `{harness}/{profile}` is not active"),
    )
    .into_response()
}

async fn proxy_scoped(
    state: AppState,
    kind: AgentKind,
    profile: String,
    protocol: Protocol,
    headers: HeaderMap,
    body: Value,
) -> Response {
    if kind.protocol() != protocol {
        return errors::protocol_error(
            protocol,
            StatusCode::NOT_FOUND,
            "wrong_protocol",
            &format!(
                "{} configs only expose {}",
                kind.key(),
                kind.protocol().key()
            ),
        )
        .into_response();
    }
    proxy_common(state, kind, profile, protocol, headers, body).await
}

async fn proxy_common(
    state: AppState,
    kind: AgentKind,
    profile: String,
    protocol: Protocol,
    headers: HeaderMap,
    body: Value,
) -> Response {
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
    ctx.harness = Some(kind);
    ctx.config_name = Some(profile);
    match forward::execute(&state, &mut ctx, &headers, &body).await {
        Ok(result) => proxy_response(result, stream),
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

fn proxy_response(result: forward::FinalResponse, stream: bool) -> Response {
    let mut response = Response::new(match result.body {
        forward::FinalBody::Buffered(bytes) => axum::body::Body::from(bytes),
        forward::FinalBody::Stream(receiver) => {
            axum::body::Body::from_stream(tokio_stream::wrappers::ReceiverStream::new(receiver))
        }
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
