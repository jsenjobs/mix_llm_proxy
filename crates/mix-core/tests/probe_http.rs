//! Probing a provider over HTTP against fake upstreams.

use std::collections::BTreeSet;

use axum::routing::{get, post};
use mix_core::config::Provider;
use mix_core::probe::{ProbeReport, probe_provider};
use mix_core::protocol::Protocol;

async fn serve(router: axum::Router) -> std::net::SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    addr
}

async fn full_upstream() -> std::net::SocketAddr {
    let invalid = || axum::Json(serde_json::json!({"error": {"message": "invalid model"}}));
    serve(axum::Router::new()
        .route("/messages", post(move || async move { (axum::http::StatusCode::BAD_REQUEST, invalid()) }))
        .route("/responses", post(move || async move { (axum::http::StatusCode::BAD_REQUEST, invalid()) }))
        .route("/chat/completions", post(move || async move { (axum::http::StatusCode::BAD_REQUEST, invalid()) }))
        .route("/models", get(|| async {
            axum::Json(serde_json::json!({"data": [
                {"id": "alpha", "context_window": 1000, "supported_endpoints": ["/messages"]},
                {"id": "beta"}
            ]}))
        })))
    .await
}

async fn partial_upstream() -> std::net::SocketAddr {
    serve(
        axum::Router::new()
            .route(
                "/chat/completions",
                post(|| async { axum::http::StatusCode::BAD_REQUEST }),
            )
            .route(
                "/models",
                get(|| async { axum::http::StatusCode::UNAUTHORIZED }),
            ),
    )
    .await
}

fn provider(base: &str) -> Provider {
    Provider {
        base_url: base.into(),
        api_key: "k".into(),
        ..Provider::default()
    }
}

fn protocols(items: &[Protocol]) -> BTreeSet<Protocol> {
    items.iter().copied().collect()
}

#[tokio::test]
async fn detects_all_protocols_and_models() {
    let addr = full_upstream().await;
    let client = reqwest::Client::new();
    let report: ProbeReport = probe_provider(&provider(&format!("http://{addr}")), &client).await;
    assert_eq!(
        report.protocols,
        protocols(&[Protocol::Messages, Protocol::Responses, Protocol::Chat])
    );
    assert_eq!(report.models.len(), 2);
    assert_eq!(report.models[0].id, "alpha");
    assert_eq!(report.models[0].context_window, Some(1000));
    assert_eq!(
        report.models[0].protocols,
        Some(protocols(&[Protocol::Messages]))
    );
    assert!(report.models_error.is_none());
}

#[tokio::test]
async fn missing_endpoints_are_unsupported_and_model_errors_are_reported() {
    let addr = partial_upstream().await;
    let client = reqwest::Client::new();
    let report = probe_provider(&provider(&format!("http://{addr}/")), &client).await;
    assert_eq!(report.protocols, protocols(&[Protocol::Chat]));
    assert!(report.models.is_empty());
    assert!(report.models_error.is_some());
}

#[tokio::test]
async fn detects_usage_endpoint_and_parses_windows() {
    let app = axum::Router::new()
        .route("/messages", axum::routing::post(|| async { axum::http::StatusCode::BAD_REQUEST }))
        .route("/chat/completions", axum::routing::post(|| async { axum::http::StatusCode::BAD_REQUEST }))
        .route("/models", axum::routing::get(|| async { axum::Json(serde_json::json!({"data": []})) }))
        .route("/usage", axum::routing::get(|| async {
            axum::Json(serde_json::json!({"usage": {
                "rolling": {"status": "ok", "percent": 12.5, "resetsAt": "2026-12-13T02:43:25.305Z"},
                "weekly": {"status": "limited", "percent": 91.0, "resetsAt": "2026-12-14T00:00:00.000Z"}
            }}))
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = reqwest::Client::new();
    let report = probe_provider(&provider(&format!("http://{addr}")), &client).await;
    let usage = report.usage.expect("usage detected");
    assert!(
        usage.lines.iter().any(|l| l.contains("rolling 12%")),
        "{:?}",
        usage.lines
    );
    assert!(
        usage.lines.iter().any(|l| l.contains("weekly 91%")),
        "{:?}",
        usage.lines
    );
    assert_eq!(usage.resets_at_ms, Some(1797129805305));
}

#[tokio::test]
async fn providers_without_usage_endpoint_have_no_usage() {
    let addr = partial_upstream().await;
    let client = reqwest::Client::new();
    let report = probe_provider(&provider(&format!("http://{addr}")), &client).await;
    assert!(report.usage.is_none());
}

async fn flaky_upstream(messages_status: axum::http::StatusCode) -> std::net::SocketAddr {
    serve(
        axum::Router::new()
            .route(
                "/messages",
                post(move || async move { (messages_status, "{}") }),
            )
            .route(
                "/responses",
                post(|| async { axum::http::StatusCode::BAD_REQUEST }),
            )
            .route(
                "/models",
                get(|| async { axum::Json(serde_json::json!({"data": []})) }),
            ),
    )
    .await
}

#[tokio::test]
async fn rate_limited_probe_is_not_mistaken_for_unsupported() {
    let addr = flaky_upstream(axum::http::StatusCode::TOO_MANY_REQUESTS).await;
    let client = reqwest::Client::new();
    let report = probe_provider(&provider(&format!("http://{addr}")), &client).await;
    assert!(
        report.protocols.contains(&Protocol::Messages),
        "429 must not hide a supported protocol: {:?}",
        report.protocols
    );
}
