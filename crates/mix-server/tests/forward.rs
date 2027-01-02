//! End-to-end behaviour of the HTTP surface against fake upstreams.

mod common;

use std::sync::Arc;

use axum::http::StatusCode;
use common::{Reply, start};
use mix_core::circuit::Circuits;
use mix_core::config::{
    AgentConfig, Config, FailoverConfig, HarnessConfigs, HarnessStatus, MappedModel, Provider,
    Target,
};
use mix_core::logstore::{LogFilter, LogStore};
use mix_server::{AppState, ServerHandle};
use serde_json::{Value, json};

/// One provider glued to one fake upstream, with `m` mapped for every
/// protocol and enabled for codex.
fn config_for(upstreams: &[(&str, &str)], extra: impl FnOnce(&mut Config)) -> Config {
    let mut config = Config {
        failover: FailoverConfig {
            status: vec![408, 429, 500, 502, 503, 504],
            circuit_failure_threshold: 4,
            circuit_cooldown_secs: 60,
            ..FailoverConfig::default()
        },
        ..Config::default()
    };
    let mut model = MappedModel::default();
    for (name, url) in upstreams {
        config.providers.insert(
            (*name).to_string(),
            Provider {
                base_url: (*url).to_string(),
                api_key: format!("sk-{name}"),
                ..Provider::default()
            },
        );
        let target = Target {
            provider: (*name).to_string(),
            model: format!("{name}-remote"),
            ..Target::default()
        };
        model.targets.push(target);
    }
    config.mapped_models.insert("m".into(), model);
    config.agents.set(
        "codex",
        HarnessConfigs {
            configs: vec![AgentConfig {
                name: "default".into(),
                status: HarnessStatus::Takeover,
                mapped_models: vec!["m".into()],
                ..AgentConfig::default()
            }],
        },
    );
    for harness in [
        "claude", "opencode", "gemini", "openclaw", "pi", "hermes", "dsh",
    ] {
        config.agents.set(
            harness,
            HarnessConfigs {
                configs: vec![AgentConfig {
                    name: "default".into(),
                    status: HarnessStatus::Http,
                    mapped_models: vec!["m".into()],
                    ..AgentConfig::default()
                }],
            },
        );
    }
    extra(&mut config);
    config
}

struct Harness {
    handle: ServerHandle,
    base: String,
    logs: Arc<LogStore>,
    circuits: Arc<std::sync::Mutex<Circuits>>,
    _dir: tempfile::TempDir,
}

async fn harness(config: Config) -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let logs = Arc::new(LogStore::open(&dir.path().join("logs.db")).unwrap());
    let scripts = match mix_core::script::Scripts::compile(&config) {
        Ok(scripts) => scripts,
        Err(errors) => panic!("script compile failed: {errors:?}"),
    };
    let shared: mix_core::config::SharedConfig = Arc::new(arc_swap::ArcSwap::from_pointee(config));
    let state = AppState::new(shared, LogStore::open(&dir.path().join("logs.db")).unwrap());
    state.scripts.store(Arc::new(scripts));
    let circuits = state.circuits.clone();
    let handle = mix_server::start(state, "127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", handle.addr);
    Harness {
        handle,
        base,
        logs,
        circuits,
        _dir: dir,
    }
}

impl Harness {
    async fn get(&self, path: &str) -> (StatusCode, String) {
        let response = reqwest::get(format!("{}{}", self.base, path))
            .await
            .unwrap();
        let status = response.status();
        (status, response.text().await.unwrap())
    }

    async fn post(&self, path: &str, body: Value) -> (StatusCode, String, axum::http::HeaderMap) {
        let client = reqwest::Client::new();
        let response = client
            .post(format!("{}{}", self.base, path))
            .header("anthropic-beta", "context-1m")
            .header("x-opencode-session", "sess-1")
            .header("host", "should-not-forward")
            .json(&body)
            .send()
            .await
            .unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        (status, response.text().await.unwrap(), headers)
    }

    /// Wait briefly for the async log worker to record at least one row.
    fn rows(&self) -> Vec<mix_core::logstore::RequestRow> {
        for _ in 0..500 {
            self.logs.writer().flush();
            let rows = self.logs.recent(10, &LogFilter::default()).unwrap();
            if !rows.is_empty() {
                return rows;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        Vec::new()
    }
}

#[tokio::test]
async fn named_harness_profile_paths_expose_and_route_models() {
    let upstream = start(vec![Reply::Json {
        status: 200,
        body: json!({"output": [{"type": "message", "content": [{"type": "output_text", "text": "ok"}]}]}),
    }])
    .await;
    let config = config_for(&[("p1", &upstream.url)], |cfg| {
        let codex = cfg.agents.get_or_insert_mut("codex");
        codex.configs.push(AgentConfig {
            name: "work".into(),
            status: HarnessStatus::Http,
            mapped_models: vec!["m".into()],
            ..AgentConfig::default()
        });
        codex.configs.push(AgentConfig {
            name: "disabled".into(),
            status: HarnessStatus::Off,
            mapped_models: vec!["m".into()],
            ..AgentConfig::default()
        });
    });
    let harness = harness(config).await;

    let (status, body) = harness.get("/codex/default/v1/models").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("\"id\":\"m\""), "{body}");
    let (status, _) = harness.get("/codex/work/v1/models").await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = harness.get("/codex/disabled/v1/models").await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _, _) = harness
        .post(
            "/codex/default/v1/responses",
            json!({"model": "m", "input": "hi"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);

    let (status, _) = harness.get("/codex/missing/v1/models").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = harness.get("/v1/models").await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    for path in [
        "/openclaw/default/v1/models",
        "/pi/default/v1/models",
        "/hermes/default/v1/models",
    ] {
        let (status, body) = harness.get(path).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        assert!(body.contains("\"id\":\"m\""), "{path}: {body}");
    }

    for path in [
        "/openclaw/default/v1/chat/completions",
        "/pi/default/v1/chat/completions",
        "/hermes/default/v1/chat/completions",
    ] {
        let (status, _, _) = harness
            .post(path, json!({"model": "m", "messages": []}))
            .await;
        assert_eq!(status, StatusCode::OK, "{path}");
    }
}

#[tokio::test]
async fn gemini_native_models_and_generate_content_are_proxied() {
    let upstream = start(vec![Reply::Json {
        status: 200,
        body: json!({
            "candidates": [{
                "content": {"role": "model", "parts": [{"text": "pong"}]},
                "finishReason": "STOP"
            }],
            "usageMetadata": {
                "promptTokenCount": 9,
                "candidatesTokenCount": 2,
                "cachedContentTokenCount": 4,
                "thoughtsTokenCount": 1
            }
        }),
    }])
    .await;
    let harness = harness(config_for(&[("p1", &upstream.url)], |_| {})).await;

    let (status, body) = harness.get("/gemini/default/v1beta/models").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("models/m"), "{body}");

    let (status, body, _) = harness
        .post(
            "/gemini/default/v1beta/models/m:generateContent",
            json!({"contents": [{"parts": [{"text": "ping"}]}]}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("pong"), "{body}");
    let recorded = upstream.recordings.lock().unwrap()[0].clone();
    assert_eq!(recorded.path, "/models/p1-remote:generateContent");
    assert!(recorded.body.get("model").is_none());

    let rows = harness.rows();
    assert_eq!(rows[0].protocol, "gemini");
    assert_eq!(rows[0].input_tokens, Some(9));
    assert_eq!(rows[0].output_tokens, Some(2));
    assert_eq!(rows[0].cache_read_tokens, Some(4));
    assert_eq!(rows[0].reasoning_tokens, Some(1));
    assert_eq!(rows[0].harness.as_deref(), Some("gemini"));
}

#[tokio::test]
async fn gemini_native_streaming_commits_and_records_usage() {
    let upstream = start(vec![Reply::Sse {
        chunks: vec![
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"pong\"}]}}]}\n\n".into(),
            "data: {\"candidates\":[{\"content\":{\"parts\":[]},\"finishReason\":\"STOP\"}],\"usageMetadata\":{\"promptTokenCount\":6,\"candidatesTokenCount\":2}}\n\n".into(),
        ],
    }])
    .await;
    let harness = harness(config_for(&[("p1", &upstream.url)], |_| {})).await;
    let (status, body, headers) = harness
        .post(
            "/gemini/default/v1beta/models/m:streamGenerateContent?alt=sse",
            json!({"contents": [{"parts": [{"text": "ping"}]}]}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        headers["content-type"]
            .to_str()
            .unwrap()
            .contains("text/event-stream")
    );
    assert!(body.contains("pong"));
    for _ in 0..500 {
        let rows = harness.rows();
        if let Some(row) = rows.first()
            && row.attempts > 0
        {
            assert_eq!(row.protocol, "gemini");
            assert_eq!(row.input_tokens, Some(6));
            assert_eq!(row.output_tokens, Some(2));
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("gemini stream log never appeared");
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = &self.handle;
    }
}

#[tokio::test]
async fn messages_non_stream_rewrites_model_and_forwards_headers() {
    let upstream = start(vec![Reply::Json {
        status: 200,
        body: json!({"content": [{"type": "text", "text": "hi"}]}),
    }])
    .await;
    let harness = harness(config_for(&[("p1", &upstream.url)], |_| {})).await;
    let (status, body, _) = harness
        .post(
            "/claude/default/v1/messages",
            json!({"model": "m", "max_tokens": 8, "messages": []}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("\"hi\""));
    let recorded = upstream.recordings.lock().unwrap()[0].clone();
    assert_eq!(recorded.path, "/messages");
    assert_eq!(recorded.body["model"], "p1-remote");
    assert_eq!(recorded.header("anthropic-beta"), Some("context-1m"));
    assert_eq!(recorded.header("x-opencode-session"), Some("sess-1"));
    assert_eq!(
        recorded.header("host"),
        Some(upstream.url.trim_start_matches("http://"))
    );
    assert_eq!(recorded.header("x-api-key"), Some("sk-p1"));
    let rows = harness.rows();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].status_code, 200);
    assert_eq!(rows[0].final_provider.as_deref(), Some("p1"));
}

#[tokio::test]
async fn responses_and_chat_endpoints_forward() {
    let upstream = start(vec![
        Reply::Json {
            status: 200,
            body: json!({"id": "r1"}),
        },
        Reply::Json {
            status: 200,
            body: json!({"id": "c1"}),
        },
    ])
    .await;
    let harness = harness(config_for(&[("p1", &upstream.url)], |_| {})).await;
    let (status, _, _) = harness
        .post(
            "/codex/default/v1/responses",
            json!({"model": "m", "input": "hi"}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, _) = harness
        .post(
            "/opencode/default/v1/chat/completions",
            json!({"model": "m", "messages": []}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let paths: Vec<String> = upstream
        .recordings
        .lock()
        .unwrap()
        .iter()
        .map(|r| r.path.clone())
        .collect();
    assert_eq!(paths, vec!["/responses", "/chat/completions"]);
}

#[tokio::test]
async fn unknown_model_returns_protocol_shaped_400() {
    let harness = harness(config_for(&[("p1", "http://127.0.0.1:1")], |_| {})).await;
    let upstream = start(vec![]).await;
    // No chain change needed: "nope" is simply not in the exposed set.
    let (status, body, _) = harness
        .post(
            "/claude/default/v1/messages",
            json!({"model": "nope", "messages": []}),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let parsed: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(parsed["type"], "error");
    assert_eq!(parsed["error"]["code"], "invalid_model");
    let (_, chat_body, _) = harness
        .post(
            "/opencode/default/v1/chat/completions",
            json!({"model": "nope", "messages": []}),
        )
        .await;
    let parsed: Value = serde_json::from_str(&chat_body).unwrap();
    assert_eq!(parsed["error"]["code"], "invalid_model");
    drop(upstream);
}

#[tokio::test]
async fn fails_over_on_500_to_second_target() {
    let p1 = start(vec![Reply::Json {
        status: 500,
        body: json!({"error": {"message": "boom"}}),
    }])
    .await;
    let p2 = start(vec![Reply::Json {
        status: 200,
        body: json!({"ok": true}),
    }])
    .await;
    let harness = harness(config_for(&[("p1", &p1.url), ("p2", &p2.url)], |_| {})).await;
    let (status, body, _) = harness
        .post(
            "/claude/default/v1/messages",
            json!({"model": "m", "messages": []}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("\"ok\":true"));
    let rows = harness.rows();
    assert_eq!(rows[0].final_provider.as_deref(), Some("p2"));
    assert_eq!(rows[0].attempts, 2);
    assert!(rows[0].failover);
    let attempts = harness.logs.attempts(&rows[0].request_id).unwrap();
    assert_eq!(attempts.len(), 2);
    assert_eq!(attempts[0].outcome, "http_status");
    assert_eq!(attempts[1].outcome, "success");
}

#[tokio::test]
async fn does_not_fail_over_on_400() {
    let p1 = start(vec![Reply::Json {
        status: 400,
        body: json!({"error": {"message": "bad request"}}),
    }])
    .await;
    let p2 = start(vec![]).await;
    let harness = harness(config_for(&[("p1", &p1.url), ("p2", &p2.url)], |_| {})).await;
    let (status, _, _) = harness
        .post(
            "/claude/default/v1/messages",
            json!({"model": "m", "messages": []}),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(*p1.hits.lock().unwrap(), 1);
    assert_eq!(*p2.hits.lock().unwrap(), 0);
    let row = harness.rows().into_iter().next().unwrap();
    assert_eq!(row.error_message.as_deref(), Some("400: bad request"));
    let attempts = harness.logs.attempts(&row.request_id).unwrap();
    assert_eq!(attempts[0].outcome, "http_status");
    assert_eq!(
        attempts[0].error_message.as_deref(),
        Some("400: bad request")
    );
}

#[tokio::test]
async fn fails_over_on_401_when_configured() {
    let p1 = start(vec![Reply::Json {
        status: 401,
        body: json!({"error": {"message": "nope"}}),
    }])
    .await;
    let p2 = start(vec![Reply::Json {
        status: 200,
        body: json!({"ok": true}),
    }])
    .await;
    let harness = harness(config_for(&[("p1", &p1.url), ("p2", &p2.url)], |_| {})).await;
    let (status, _, _) = harness
        .post(
            "/claude/default/v1/messages",
            json!({"model": "m", "messages": []}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(*p2.hits.lock().unwrap(), 1);
}

#[tokio::test]
async fn stream_passes_events_and_extracts_usage() {
    let p1 = start(vec![Reply::Sse {
        chunks: vec![
            "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":7}}}\n\n".into(),
            "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"hello\"}}\n\n".into(),
            "event: message_delta\ndata: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":5}}\n\n".into(),
            "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n".into(),
        ],
    }])
    .await;
    let harness = harness(config_for(&[("p1", &p1.url)], |_| {})).await;
    let (status, body, resp_headers) = harness
        .post(
            "/claude/default/v1/messages",
            json!({"model": "m", "stream": true, "messages": []}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        resp_headers
            .get("content-type")
            .unwrap()
            .to_str()
            .unwrap()
            .contains("text/event-stream")
    );
    assert!(body.contains("hello"));
    assert!(body.contains("message_stop"));
    // The pump writes the request row after the stream ends; give it a moment.
    for _ in 0..500 {
        let rows = harness.rows();
        if let Some(row) = rows.first()
            && row.attempts > 0
        {
            assert_eq!(row.harness.as_deref(), Some("claude"));
            assert_eq!(row.config_name.as_deref(), Some("default"));
            assert_eq!(row.input_tokens, Some(7));
            assert_eq!(row.output_tokens, Some(5));
            let attempts = harness.logs.attempts(&row.request_id).unwrap();
            assert_eq!(attempts.len(), 1);
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("stream log row with usage never appeared");
}

#[tokio::test]
async fn non_json_200_body_is_passed_through() {
    let p1 = start(vec![Reply::Raw {
        status: 200,
        body: "<html>oops</html>",
    }])
    .await;
    let harness = harness(config_for(&[("p1", &p1.url)], |_| {})).await;
    let (status, body, _) = harness
        .post(
            "/claude/default/v1/messages",
            json!({"model": "m", "messages": []}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "<html>oops</html>");
    let rows = harness.rows();
    assert_eq!(rows[0].status_code, 200);
    assert!(rows[0].first_token_ms.is_none());
}

#[tokio::test]
async fn chat_stream_injects_include_usage() {
    let p1 = start(vec![Reply::Sse {
        chunks: vec![
            "data: {\"choices\":[{\"delta\":{\"content\":\"x\"}}]}\n\ndata: [DONE]\n\n".into(),
        ],
    }])
    .await;
    let harness = harness(config_for(&[("p1", &p1.url)], |_| {})).await;
    let (status, _, _) = harness
        .post(
            "/opencode/default/v1/chat/completions",
            json!({"model": "m", "stream": true, "messages": []}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let recorded = p1.recordings.lock().unwrap()[0].clone();
    assert_eq!(recorded.body["stream_options"]["include_usage"], true);
}

#[tokio::test]
async fn client_disconnect_cancels_upstream() {
    let p1 = start(vec![Reply::SseDelayed {
        delay: std::time::Duration::from_millis(100),
        chunks: (0..50)
            .map(|i| format!("event: content_block_delta\ndata: {{\"delta\":{{\"type\":\"text_delta\",\"text\":\"{i}\"}}}}\n\n"))
            .collect(),
    }])
    .await;
    let harness = harness(config_for(&[("p1", &p1.url)], |_| {})).await;
    let client = reqwest::Client::new();
    let response = client
        .post(format!("{}/claude/default/v1/messages", harness.base))
        .json(&json!({"model": "m", "stream": true, "messages": []}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    drop(response); // disconnect mid-stream
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    // The server must still be serving.
    let (status, _, _) = harness
        .post(
            "/claude/default/v1/messages",
            json!({"model": "nope", "messages": []}),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn stream_failure_before_first_content_fails_over() {
    let p1 = start(vec![Reply::Sse {
        chunks: vec![
            "event: error\ndata: {\"type\":\"error\",\"error\":{\"message\":\"overloaded\"}}\n\n"
                .into(),
        ],
    }])
    .await;
    let p2 = start(vec![Reply::Sse {
        chunks: vec![
            "event: message_start\ndata: {}\n\n".into(),
            "event: content_block_delta\ndata: {\"delta\":{\"type\":\"text_delta\",\"text\":\"second\"}}\n\n".into(),
            "event: message_stop\ndata: {}\n\n".into(),
        ],
    }])
    .await;
    let harness = harness(config_for(&[("p1", &p1.url), ("p2", &p2.url)], |_| {})).await;
    let (status, body, _) = harness
        .post(
            "/claude/default/v1/messages",
            json!({"model": "m", "stream": true, "messages": []}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("second"));
    assert!(!body.contains("overloaded"));
    assert_eq!(*p2.hits.lock().unwrap(), 1);
}

#[tokio::test]
async fn all_targets_open_returns_503_without_upstream_call() {
    let failing = || Reply::Json {
        status: 500,
        body: json!({"error": {"message": "boom"}}),
    };
    let p1 = start(vec![failing(), failing(), failing(), failing(), failing()]).await;
    let p2 = start(vec![failing(), failing(), failing(), failing(), failing()]).await;
    let harness = harness(config_for(&[("p1", &p1.url), ("p2", &p2.url)], |_| {})).await;
    // Four requests fill both consecutive-failure thresholds (4 each).
    for _ in 0..4 {
        let (status, _, _) = harness
            .post(
                "/claude/default/v1/messages",
                json!({"model": "m", "messages": []}),
            )
            .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    }
    let p1_hits = *p1.hits.lock().unwrap();
    let p2_hits = *p2.hits.lock().unwrap();
    let (status, body, _) = harness
        .post(
            "/claude/default/v1/messages",
            json!({"model": "m", "messages": []}),
        )
        .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        *p1.hits.lock().unwrap(),
        p1_hits,
        "no upstream call while open"
    );
    assert_eq!(*p2.hits.lock().unwrap(), p2_hits);
    assert!(body.contains("cooling down"));
}

#[tokio::test]
async fn first_byte_timeout_fails_over() {
    let slow = start(vec![Reply::Sleep {
        delay: std::time::Duration::from_millis(2500),
    }])
    .await;
    let fast = start(vec![Reply::Sse {
        chunks: vec![
            "event: content_block_delta\ndata: {\"delta\":{\"type\":\"text_delta\",\"text\":\"ok\"}}\n\n".into(),
            "event: message_stop\ndata: {}\n\n".into(),
        ],
    }])
    .await;
    let harness = harness(config_for(&[("p1", &slow.url), ("p2", &fast.url)], |cfg| {
        cfg.server.stream_first_byte_timeout_ms = 200;
    }))
    .await;
    let started = std::time::Instant::now();
    let (status, body, _) = harness
        .post(
            "/claude/default/v1/messages",
            json!({"model": "m", "stream": true, "messages": []}),
        )
        .await;
    assert!(
        started.elapsed() < std::time::Duration::from_millis(1500),
        "first-byte timeout should fail over well before the slow upstream replies"
    );
    assert!(status == StatusCode::OK, "got {status} {body}");
    assert!(body.contains("ok"), "got {body}");
    assert_eq!(*fast.hits.lock().unwrap(), 1);
}

#[tokio::test]
async fn non_json_error_body_is_wrapped_and_truncated() {
    let p1 = start(vec![Reply::Raw {
        status: 500,
        body: "<html>bad gateway</html>",
    }])
    .await;
    let p2 = start(vec![Reply::Raw {
        status: 500,
        body: "<html>still bad</html>",
    }])
    .await;
    let harness = harness(config_for(&[("p1", &p1.url), ("p2", &p2.url)], |_| {})).await;
    let (status, body, _) = harness
        .post(
            "/claude/default/v1/messages",
            json!({"model": "m", "messages": []}),
        )
        .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let parsed: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(parsed["type"], "error");
    let message = parsed["error"]["message"].as_str().unwrap();
    // The raw upstream body survives inside the message, not as a bare HTML reply.
    assert!(message.contains("bad gateway"), "{message}");
    assert!(message.len() < 4096);
}

#[tokio::test]
async fn script_triggered_failover_on_body_text() {
    let p1 = start(vec![Reply::Json {
        status: 200,
        body: json!({"error": {"message": "rate limited"}}),
    }])
    .await;
    let p2 = start(vec![Reply::Json {
        status: 200,
        body: json!({"ok": true}),
    }])
    .await;
    let harness = harness(config_for(&[("p1", &p1.url), ("p2", &p2.url)], |cfg| {
        cfg.mapped_models.get_mut("m").unwrap().response_script =
            Some("error_message.contains(\"rate limited\")".into());
    }))
    .await;
    let (status, body, _) = harness
        .post(
            "/claude/default/v1/messages",
            json!({"model": "m", "messages": []}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("\"ok\":true"));
    assert_eq!(*p2.hits.lock().unwrap(), 1);
}

#[tokio::test]
async fn request_script_skips_a_target_before_sending() {
    let p1 = start(vec![Reply::Json {
        status: 200,
        body: json!({"unexpected": true}),
    }])
    .await;
    let p2 = start(vec![Reply::Json {
        status: 200,
        body: json!({"ok": true}),
    }])
    .await;
    let harness = harness(config_for(&[("p1", &p1.url), ("p2", &p2.url)], |cfg| {
        cfg.mapped_models.get_mut("m").unwrap().request_script =
            Some(r#"status == 0 && provider == "p1""#.into());
    }))
    .await;
    let (status, _, _) = harness
        .post(
            "/claude/default/v1/messages",
            json!({"model": "m", "messages": []}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(*p1.hits.lock().unwrap(), 0);
    assert_eq!(*p2.hits.lock().unwrap(), 1);
    let row = harness.rows().into_iter().next().unwrap();
    let attempts = harness.logs.attempts(&row.request_id).unwrap();
    assert_eq!(attempts[0].outcome, "request_script");
}

#[tokio::test]
async fn request_script_matches_json_field_and_fails_over() {
    let p1 = start(vec![Reply::Json {
        status: 200,
        body: json!({"unexpected": true}),
    }])
    .await;
    let p2 = start(vec![Reply::Json {
        status: 200,
        body: json!({"ok": true}),
    }])
    .await;
    let harness = harness(config_for(&[("p1", &p1.url), ("p2", &p2.url)], |cfg| {
        cfg.mapped_models.get_mut("m").unwrap().request_script = Some(
            r#"provider == "p1" && request["max_tokens"] == 42 && request["metadata"]["user"] == "vip""#.into(),
        );
    }))
    .await;
    let (status, body, _) = harness
        .post(
            "/claude/default/v1/messages",
            json!({
                "model": "m",
                "max_tokens": 42,
                "metadata": {"user": "vip"},
                "messages": []
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("\"ok\":true"));
    assert_eq!(*p1.hits.lock().unwrap(), 0);
    assert_eq!(*p2.hits.lock().unwrap(), 1);
    let row = harness.rows().into_iter().next().unwrap();
    let attempts = harness.logs.attempts(&row.request_id).unwrap();
    assert_eq!(attempts[0].outcome, "request_script");
}

#[tokio::test]
async fn response_script_triggers_failover_on_400_message() {
    let p1 = start(vec![Reply::Json {
        status: 400,
        body: json!({"error": {"message": "special upstream complaint"}}),
    }])
    .await;
    let p2 = start(vec![Reply::Json {
        status: 200,
        body: json!({"ok": true}),
    }])
    .await;
    let harness = harness(config_for(&[("p1", &p1.url), ("p2", &p2.url)], |cfg| {
        cfg.mapped_models.get_mut("m").unwrap().response_script =
            Some(r#"status == 400 && error_message.contains("special")"#.into());
    }))
    .await;
    let (status, body, _) = harness
        .post(
            "/claude/default/v1/messages",
            json!({"model": "m", "messages": []}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("\"ok\":true"));
    assert_eq!(*p2.hits.lock().unwrap(), 1);
}

#[tokio::test]
async fn failed_target_can_store_detailed_request_and_response() {
    let p1 = start(vec![Reply::Json {
        status: 500,
        body: json!({"error": {"message": "captured upstream failure"}}),
    }])
    .await;
    let p2 = start(vec![Reply::Json {
        status: 200,
        body: json!({"ok": true}),
    }])
    .await;
    let harness = harness(config_for(&[("p1", &p1.url), ("p2", &p2.url)], |cfg| {
        cfg.mapped_models.get_mut("m").unwrap().targets[0].log_io_on_failure = true;
    }))
    .await;
    let (status, _, _) = harness
        .post(
            "/claude/default/v1/messages",
            json!({"model": "m", "messages": [{"role": "user", "content": "hello"}]}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let row = harness.rows().into_iter().next().unwrap();
    let attempts = harness.logs.attempts(&row.request_id).unwrap();
    assert!(
        attempts[0]
            .request_body
            .as_deref()
            .unwrap()
            .contains("p1-remote")
    );
    assert!(
        attempts[0]
            .response_body
            .as_deref()
            .unwrap()
            .contains("captured upstream failure")
    );
    assert!(attempts[1].request_body.is_none());
}

#[tokio::test]
async fn circuit_opens_per_mapped_model_and_provider_model() {
    // p1 fails five times: the 4th opens the circuit after the request, the
    // 5th is already skipped (threshold 4).
    let p1 = start(
        (0..5)
            .map(|_| Reply::Json {
                status: 500,
                body: json!({"error": {"message": "p1 is down"}}),
            })
            .collect(),
    )
    .await;
    let p2 = start(vec![]).await;
    let harness = harness(config_for(&[("p1", &p1.url), ("p2", &p2.url)], |cfg| {
        // A second mapped model routes to the same provider model on p2.
        let mut other = MappedModel::default();
        other.targets.push(Target {
            provider: "p2".into(),
            model: "p2-remote".into(),
            ..Target::default()
        });
        cfg.mapped_models.insert("m2".into(), other);
        for harness in ["claude", "codex", "opencode"] {
            let configs = cfg.agents.get_mut(harness).unwrap();
            configs.configs[0].mapped_models.push("m2".into());
        }
    }))
    .await;

    // Four failures open the circuit for (m, p1, p1-remote).
    for _ in 0..5 {
        let (status, _, _) = harness
            .post(
                "/claude/default/v1/messages",
                json!({"model": "m", "messages": []}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "p2 should rescue every request");
    }
    let p1_hits_after_open = *p1.hits.lock().unwrap();
    assert_eq!(p1_hits_after_open, 4);

    // The next request skips p1 without contacting it and logs circuit_open.
    let (status, _, _) = harness
        .post(
            "/claude/default/v1/messages",
            json!({"model": "m", "messages": []}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(*p1.hits.lock().unwrap(), 4, "open target must be skipped");
    let rows = harness.logs.recent(10, &LogFilter::default()).unwrap();
    let latest = rows.first().unwrap();
    assert_eq!(
        latest.attempts, 1,
        "skipped targets are not upstream attempts"
    );
    assert!(!latest.failover, "no real failover happened");
    let attempts = harness.logs.attempts(&latest.request_id).unwrap();
    assert_eq!(attempts[0].outcome, "circuit_open");
    assert_eq!(attempts[0].provider, "p1");
    assert_eq!(attempts[1].outcome, "success");
    assert!(attempts[0].error_message.is_none());

    // m2's target on p2 is its own circuit, untouched by m's failures.
    let (status, _, _) = harness
        .post(
            "/claude/default/v1/messages",
            json!({"model": "m2", "messages": []}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let circuits = harness.circuits.lock().unwrap();
    let now = std::time::Instant::now();
    let m_p1 = mix_core::circuit::TargetKey::new("m", "p1", "p1-remote");
    let m2_p2 = mix_core::circuit::TargetKey::new("m2", "p2", "p2-remote");
    assert!(circuits.state(&m_p1, now).is_open());
    assert_eq!(
        circuits.state(&m2_p2, now),
        mix_core::circuit::CircuitView::Closed
    );
}

#[tokio::test]
async fn body_decode_error_fails_over_and_captures_partial_response() {
    let p1 = start(vec![Reply::BrokenStream {
        content_type: "application/json",
        chunks: vec!["{\"partial\":".into()],
    }])
    .await;
    let p2 = start(vec![Reply::Json {
        status: 200,
        body: json!({"ok": true}),
    }])
    .await;
    let harness = harness(config_for(&[("p1", &p1.url), ("p2", &p2.url)], |cfg| {
        cfg.mapped_models.get_mut("m").unwrap().targets[0].log_io_on_failure = true;
    }))
    .await;
    let (status, body, _) = harness
        .post(
            "/claude/default/v1/messages",
            json!({"model": "m", "messages": []}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("\"ok\":true"));
    let row = harness.rows().into_iter().next().unwrap();
    let attempts = harness.logs.attempts(&row.request_id).unwrap();
    assert_eq!(attempts[0].outcome, "transport");
    let message = attempts[0].error_message.as_deref().unwrap();
    assert!(
        message.contains("error decoding response body"),
        "{message}"
    );
    assert!(
        attempts[0]
            .request_body
            .as_deref()
            .unwrap()
            .contains("p1-remote")
    );
    assert!(
        attempts[0]
            .response_body
            .as_deref()
            .unwrap()
            .contains("{\"partial\":")
    );
    assert_eq!(attempts[1].outcome, "success");
    assert!(attempts[1].response_body.is_none());
    assert_eq!(row.attempts, 2);
    assert!(row.failover);
}

#[tokio::test]
async fn post_commit_stream_error_updates_attempt_and_captures_io() {
    let p1 = start(vec![Reply::BrokenStream {
        content_type: "text/event-stream",
        chunks: vec![
            "event: message_start\ndata: {\"type\":\"message_start\"}\n\n".into(),
            "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"hello\"}}\n\n".into(),
        ],
    }])
    .await;
    let harness = harness(config_for(&[("p1", &p1.url)], |cfg| {
        cfg.mapped_models.get_mut("m").unwrap().targets[0].log_io_on_failure = true;
    }))
    .await;
    let (status, body, _) = harness
        .post(
            "/claude/default/v1/messages",
            json!({"model": "m", "stream": true, "messages": []}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("hello"));
    // A broken committed stream closes with a protocol error event instead
    // of resetting the client connection.
    assert!(body.contains("event: error"), "{body}");
    assert!(body.contains("error decoding response body"), "{body}");
    // The pump records the post-commit failure in the circuit breaker.
    let circuit_error = harness
        .circuits
        .lock()
        .unwrap()
        .last_error(&mix_core::circuit::TargetKey::new("m", "p1", "p1-remote"));
    assert!(
        circuit_error
            .as_deref()
            .is_some_and(|error| error.contains("error decoding response body")),
        "{circuit_error:?}"
    );
    // The pump writes the request row after the stream ends; wait for it.
    let row = {
        let mut found = None;
        for _ in 0..500 {
            if let Some(row) = harness.rows().into_iter().next() {
                found = Some(row);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        found.expect("request row after broken stream")
    };
    let message = row.error_message.as_deref().unwrap();
    assert!(
        message.contains("error decoding response body"),
        "{message}"
    );
    assert_eq!(row.attempts, 1);
    assert!(!row.failover);
    let attempts = harness.logs.attempts(&row.request_id).unwrap();
    assert_eq!(attempts[0].outcome, "transport");
    assert_eq!(attempts[0].status_code, Some(200));
    assert!(
        attempts[0]
            .request_body
            .as_deref()
            .unwrap()
            .contains("p1-remote")
    );
    assert!(
        attempts[0]
            .response_body
            .as_deref()
            .unwrap()
            .contains("hello")
    );
    let stats = harness.logs.stats_since(0).unwrap();
    assert_eq!(stats.total, 1);
    assert_eq!(stats.ok, 0);
}

#[tokio::test]
async fn provider_custom_headers_override_outbound_headers() {
    let p1 = start(vec![Reply::Json {
        status: 200,
        body: json!({"ok": true}),
    }])
    .await;
    let harness = harness(config_for(&[("p1", &p1.url)], |cfg| {
        let headers = &mut cfg.providers.get_mut("p1").unwrap().headers;
        headers.insert("x-api-key".into(), "custom-key".into());
        headers.insert("x-extra".into(), "extra-value".into());
        headers.insert("anthropic-beta".into(), "provider-beta".into());
        headers.insert("user-agent".into(), "custom-agent".into());
    }))
    .await;
    let (status, _, _) = harness
        .post(
            "/claude/default/v1/messages",
            json!({"model": "m", "messages": []}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let recorded = p1.recordings.lock().unwrap()[0].clone();
    assert_eq!(recorded.header("x-api-key"), Some("custom-key"));
    assert_eq!(recorded.header("x-extra"), Some("extra-value"));
    assert_eq!(recorded.header("anthropic-beta"), Some("provider-beta"));
    assert_eq!(recorded.header("user-agent"), Some("custom-agent"));
}

#[tokio::test]
async fn silent_stream_sends_keepalive_ping() {
    let p1 = start(vec![Reply::SsePaced {
        delay: std::time::Duration::from_millis(900),
        chunks: vec![
            "event: content_block_delta\ndata: {\"delta\":{\"type\":\"text_delta\",\"text\":\"hello\"}}\n\n"
                .into(),
            "event: message_stop\ndata: {}\n\n".into(),
        ],
    }])
    .await;
    let harness = harness(config_for(&[("p1", &p1.url)], |cfg| {
        cfg.server.stream_idle_timeout_ms = 1200;
    }))
    .await;
    let (status, body, _) = harness
        .post(
            "/claude/default/v1/messages",
            json!({"model": "m", "stream": true, "messages": []}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("hello"), "{body}");
    assert!(body.contains("event: ping"), "missing keepalive: {body}");
    assert!(body.contains("message_stop"), "{body}");
}

#[tokio::test]
async fn stream_idle_timeout_closes_with_error_event_and_counts_failure() {
    let p1 = start(vec![Reply::SsePaced {
        delay: std::time::Duration::from_millis(1200),
        chunks: vec![
            "event: content_block_delta\ndata: {\"delta\":{\"type\":\"text_delta\",\"text\":\"hello\"}}\n\n"
                .into(),
            "event: message_stop\ndata: {}\n\n".into(),
        ],
    }])
    .await;
    let harness = harness(config_for(&[("p1", &p1.url)], |cfg| {
        cfg.server.stream_idle_timeout_ms = 400;
        cfg.server.stream_first_byte_timeout_ms = 5_000;
    }))
    .await;
    let (status, body, _) = harness
        .post(
            "/claude/default/v1/messages",
            json!({"model": "m", "stream": true, "messages": []}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("hello"), "{body}");
    assert!(body.contains("event: ping"), "{body}");
    assert!(body.contains("event: error"), "{body}");
    assert!(body.contains("stream idle timeout"), "{body}");
    let row = {
        let mut found = None;
        for _ in 0..500 {
            if let Some(row) = harness.rows().into_iter().next() {
                found = Some(row);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        found.expect("request row after idle timeout")
    };
    assert_eq!(
        row.error_message.as_deref(),
        Some("stream idle timeout"),
        "{:?}",
        row.error_message
    );
    let attempts = harness.logs.attempts(&row.request_id).unwrap();
    assert_eq!(attempts[0].outcome, "timeout");
    let circuit_error = harness
        .circuits
        .lock()
        .unwrap()
        .last_error(&mix_core::circuit::TargetKey::new("m", "p1", "p1-remote"));
    assert_eq!(circuit_error.as_deref(), Some("stream idle timeout"));
}

#[tokio::test]
async fn truncated_stream_without_terminal_event_is_recorded_as_failure() {
    let p1 = start(vec![Reply::Sse {
        chunks: vec![
            "event: content_block_delta\ndata: {\"delta\":{\"type\":\"text_delta\",\"text\":\"partial\"}}\n\n"
                .into(),
        ],
    }])
    .await;
    let harness = harness(config_for(&[("p1", &p1.url)], |_| {})).await;
    let (status, body, _) = harness
        .post(
            "/claude/default/v1/messages",
            json!({"model": "m", "stream": true, "messages": []}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("partial"), "{body}");
    assert!(body.contains("event: error"), "{body}");
    let row = {
        let mut found = None;
        for _ in 0..500 {
            if let Some(row) = harness.rows().into_iter().next() {
                found = Some(row);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        found.expect("request row after truncated stream")
    };
    let attempts = harness.logs.attempts(&row.request_id).unwrap();
    assert_eq!(attempts[0].outcome, "truncated");
}

/// A keepalive ping must never land inside a half-forwarded SSE event: an
/// upstream that pauses mid-event (TCP segmentation, long thinking phase)
/// would otherwise make Claude Code see malformed JSON and abort the reply.
#[tokio::test]
async fn keepalive_ping_never_splits_an_event() {
    let p1 = start(vec![Reply::SsePaced {
        // delay > idle/2 (400ms) so pings fire while the upstream is silent;
        // delay < idle (800ms) so the stream itself does not time out.
        delay: std::time::Duration::from_millis(550),
        chunks: vec![
            "event: message_start\ndata: {\"type\":\"message_start\"}\n\n".into(),
            // The commit chunk: one complete content event followed by the
            // first half of the next one (the trailing bytes are forwarded
            // as-is, so the next ping can land inside this event).
            "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"a\"}}\n\n\
             event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"hel"
                .into(),
            "lo\"}}\n\n".into(),
            "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n".into(),
        ],
    }])
    .await;
    let harness = harness(config_for(&[("p1", &p1.url)], |cfg| {
        cfg.server.stream_idle_timeout_ms = 800;
        cfg.server.stream_first_byte_timeout_ms = 5_000;
    }))
    .await;
    let (status, body, _) = harness
        .post(
            "/claude/default/v1/messages",
            json!({"model": "m", "stream": true, "messages": []}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("event: ping"), "missing keepalive: {body}");
    // Every block in the delivered stream must be exactly one complete,
    // parseable SSE event; a ping inside `{"...hel` leaves a stray line or
    // bad JSON.
    let mut events = 0;
    let mut saw_ping = false;
    let mut text = String::new();
    for block in body.split("\n\n") {
        if block.is_empty() {
            continue;
        }
        events += 1;
        let mut name = None;
        let mut data: Option<String> = None;
        for line in block.lines() {
            if let Some(rest) = line.strip_prefix("event:") {
                if name.is_some() {
                    panic!("two events in one block (ping split an event): {block:?}");
                }
                name = Some(rest.trim().to_string());
            } else if let Some(rest) = line.strip_prefix("data:") {
                if data.is_some() {
                    panic!("two data lines in one event (ping split an event): {block:?}");
                }
                data = Some(rest.trim_start().to_string());
            } else {
                panic!("stray line outside an SSE event: {line:?} in {body:?}");
            }
        }
        let data = data.unwrap_or_else(|| panic!("event without data: {block:?}"));
        let json: Value = serde_json::from_str(&data)
            .unwrap_or_else(|error| panic!("event data is not JSON ({error}): {data:?}"));
        if name.as_deref() == Some("ping") {
            saw_ping = true;
        }
        if json.pointer("/delta/type").and_then(Value::as_str) == Some("text_delta") {
            text.push_str(json.pointer("/delta/text").and_then(Value::as_str).unwrap_or(""));
        }
    }
    assert!(saw_ping, "ping event was not delivered: {body}");
    assert_eq!(text, "ahello", "{body}");
    assert!(events >= 5, "expected at least 5 events: {body}");
    assert!(body.contains("message_stop"), "{body}");
}

/// After the commit point, bytes of an event that never completes must not
/// be delivered: the stream ends with a protocol error event instead of a
/// dangling partial event.
#[tokio::test]
async fn incomplete_trailing_event_is_not_forwarded() {
    let p1 = start(vec![Reply::Sse {
        chunks: vec![
            "event: message_start\ndata: {\"type\":\"message_start\"}\n\n".into(),
            "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"hi\"}}\n\n".into(),
            "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"partial".into(),
        ],
    }])
    .await;
    let harness = harness(config_for(&[("p1", &p1.url)], |_| {})).await;
    let (status, body, _) = harness
        .post(
            "/claude/default/v1/messages",
            json!({"model": "m", "stream": true, "messages": []}),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("\"text\":\"hi\""), "{body}");
    assert!(
        !body.contains("partial"),
        "partial event bytes leaked to the client: {body}"
    );
    assert!(body.contains("event: error"), "{body}");
}
