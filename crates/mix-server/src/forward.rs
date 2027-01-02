//! The failover executor: one request, an ordered chain, a commit point for streams.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::http::{HeaderMap, StatusCode};
use bytes::Bytes;
use mix_core::circuit::{Circuits, TargetKey};
use mix_core::config::{Config, Provider};
use mix_core::logstore::{AttemptRecord, LogWriter, RequestRecord};
use mix_core::probe::provider_base;
use mix_core::protocol::Protocol;
use mix_core::route::{self, ResolvedTarget};
use mix_core::script::{ScriptInput, Scripts};
use mix_core::sse::{self, SseClass, SseEvent, SseSplitter, Usage};
use mix_core::takeover::AgentKind;
use serde_json::Value;

use crate::AppState;

/// One upstream attempt, for the log.
#[derive(Clone, Debug)]
pub struct AttemptLog {
    pub attempt: u32,
    pub provider: String,
    pub model: String,
    pub status_code: Option<i32>,
    pub outcome: &'static str,
    pub error_message: Option<String>,
    pub first_token_ms: Option<i64>,
    pub duration_ms: i64,
    pub request_body: Option<String>,
    pub response_body: Option<String>,
}

#[derive(Clone, Debug)]
struct FailureIo {
    request_body: String,
    response_body: Option<String>,
}

pub enum FinalBody {
    Buffered(Bytes),
    /// A committed stream of client bytes.
    Stream(tokio::sync::mpsc::Receiver<Result<Bytes, std::io::Error>>),
}

pub struct FinalResponse {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: FinalBody,
    pub attempts: Vec<AttemptLog>,
}

pub struct FinalError {
    pub status: StatusCode,
    pub message: String,
    pub attempts: Vec<AttemptLog>,
}

/// Per-request identity and logging context.
#[derive(Clone)]
pub struct RequestContext {
    pub request_id: String,
    pub protocol: Protocol,
    pub external_model: String,
    pub stream: bool,
    pub started_at_ms: i64,
    pub client: Option<String>,
    pub session_id: Option<String>,
    pub harness: Option<AgentKind>,
    pub config_name: Option<String>,
    /// Gemini native action, e.g. `models/gemini-2.5-flash:generateContent`.
    pub action: Option<String>,
    pub query: Option<String>,
}

impl RequestContext {
    pub fn new(
        protocol: Protocol,
        external_model: String,
        stream: bool,
        inbound: &HeaderMap,
    ) -> Self {
        Self {
            request_id: new_request_id(),
            protocol,
            external_model,
            stream,
            started_at_ms: now_ms(),
            client: client_from_ua(inbound),
            session_id: inbound
                .get("x-opencode-session")
                .and_then(|v| v.to_str().ok())
                .map(str::to_string),
            harness: None,
            config_name: None,
            action: None,
            query: None,
        }
    }
}

static REQUEST_COUNTER: AtomicU32 = AtomicU32::new(0);

fn new_request_id() -> String {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let counter = REQUEST_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{millis:x}-{counter:x}")
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn client_from_ua(headers: &HeaderMap) -> Option<String> {
    let ua = headers
        .get("user-agent")?
        .to_str()
        .ok()?
        .to_ascii_lowercase();
    if ua.contains("codex") {
        Some("codex".into())
    } else if ua.contains("dsh") {
        Some("dsh".into())
    } else if ua.contains("claude") {
        Some("claude".into())
    } else if ua.contains("opencode") {
        Some("opencode".into())
    } else if ua.contains("openclaw") {
        Some("openclaw".into())
    } else if ua.contains("hermes") {
        Some("hermes".into())
    } else if ua.contains("pi-coding") || ua.starts_with("pi/") {
        Some("pi".into())
    } else {
        None
    }
}

/// Why one attempt did not produce a usable response.
enum AttemptFailure {
    /// Try the next target.
    Transfer {
        status: Option<i32>,
        outcome: &'static str,
        error: Option<String>,
        /// Upstream `Retry-After` hint, if any, for the circuit cooldown.
        retry_after: Option<Duration>,
    },
    /// Return this response to the client as-is.
    Passthrough(UpstreamResponse),
    /// Return this error to the client without trying further.
    Stop {
        status: StatusCode,
        message: String,
        outcome: &'static str,
    },
}

struct UpstreamResponse {
    status: StatusCode,
    headers: HeaderMap,
    body: Bytes,
    /// Set for a non-transfer 4xx/5xx passed through to the client.
    error_message: Option<String>,
}

/// The first content event was reached; the rest of the stream is committed.
struct StreamCommit {
    status: StatusCode,
    headers: HeaderMap,
    /// Events read before the commit point, still to be delivered.
    buffered: Vec<SseEvent>,
    /// Raw bytes that arrived after the commit event in the same chunk.
    trailing: Bytes,
    upstream: reqwest::Response,
    first_token_ms: Option<i64>,
    /// Outbound request JSON captured for `log_io_on_failure`, so a stream
    /// that fails after the commit point can still record it.
    request_body: Option<String>,
}

enum AttemptOutcome {
    Buffered {
        response: UpstreamResponse,
        usage: Option<Usage>,
    },
    Committed(Box<StreamCommit>),
}

/// Run one client request through its chain.
pub async fn execute(
    state: &AppState,
    ctx: &mut RequestContext,
    headers: &HeaderMap,
    payload: &Value,
) -> Result<FinalResponse, FinalError> {
    let config = state.config.load_full();
    let protocol = ctx.protocol;
    let scoped = ctx
        .harness
        .zip(ctx.config_name.as_deref())
        .map(|(kind, profile)| (kind, profile.to_string()));
    let resolved = match &scoped {
        Some((kind, profile)) => {
            route::resolve_profile(&config, *kind, profile, protocol, &ctx.external_model)
        }
        None => route::resolve(&config, protocol, &ctx.external_model),
    };
    let Some(chain) = resolved else {
        let available: Vec<String> = match &scoped {
            Some((kind, profile)) => {
                route::exposed_models_for_profile(&config, *kind, profile, protocol)
                    .into_iter()
                    .map(|(id, _)| id)
                    .collect()
            }
            None => route::exposed_models_for(&config, protocol)
                .into_iter()
                .map(|(id, _)| id)
                .collect(),
        };
        return Err(FinalError {
            status: StatusCode::BAD_REQUEST,
            message: route::model_not_exposed_message(protocol, &ctx.external_model, &available),
            attempts: Vec::new(),
        });
    };
    ctx.external_model = route::normalize_model_id(&ctx.external_model).to_string();

    let writer = state.logs.writer();
    let mut attempts: Vec<AttemptLog> = Vec::new();
    let limit = if config.failover.max_attempts == 0 {
        chain.len()
    } else {
        config.failover.max_attempts.min(chain.len())
    };
    let scripts = state.scripts.load_full();

    let mut all_open = true;
    let mut last_errors: Vec<String> = Vec::new();
    for (index, target) in chain.iter().take(limit).enumerate() {
        let attempt_number = index as u32 + 1;
        let started = Instant::now();
        let mut attempt_io: Option<FailureIo> = None;
        let circuit_key = TargetKey::new(&ctx.external_model, &target.provider, &target.model);
        {
            let mut circuits = state.circuits.lock().unwrap();
            if circuits.is_open(&circuit_key, Instant::now()) {
                let error = circuits.last_error(&circuit_key);
                // A skipped attempt is not an upstream error: mark it so the
                // log and the detail modal can tell "熔断跳过" apart from a
                // real failure. The last error is kept in last_errors for the
                // final 503 summary only.
                attempts.push(AttemptLog {
                    attempt: attempt_number,
                    provider: target.provider.clone(),
                    model: target.model.clone(),
                    status_code: None,
                    outcome: "circuit_open",
                    // The skip itself is explained by the outcome; keep the
                    // last real error for the final 503 summary instead.
                    error_message: None,
                    first_token_ms: None,
                    duration_ms: 0,
                    request_body: None,
                    response_body: None,
                });
                last_errors.push(format!(
                    "{}: {}",
                    target.provider,
                    error.unwrap_or_else(|| "circuit open".into())
                ));
                continue;
            }
        }
        all_open = false;
        let Some(provider) = config.providers.get(&target.provider) else {
            continue;
        };
        let outcome = attempt_target(
            state,
            &config,
            &scripts,
            provider,
            protocol,
            target,
            headers,
            payload,
            ctx,
            attempt_number,
            target.log_io_on_failure,
            &mut attempt_io,
        )
        .await;
        let duration = started.elapsed().as_millis() as i64;
        match outcome {
            Ok(AttemptOutcome::Buffered { response, usage }) => {
                state
                    .circuits
                    .lock()
                    .unwrap()
                    .record_success(&circuit_key, Instant::now());
                attempts.push(AttemptLog {
                    attempt: attempt_number,
                    provider: target.provider.clone(),
                    model: target.model.clone(),
                    status_code: Some(response.status.as_u16() as i32),
                    outcome: "success",
                    error_message: None,
                    first_token_ms: None,
                    duration_ms: duration,
                    request_body: None,
                    response_body: None,
                });
                log_attempts(&writer, ctx, &attempts);
                write_request(
                    &writer,
                    ctx,
                    response.status.as_u16() as i32,
                    Some(&target.provider),
                    Some(&target.model),
                    &attempts,
                    None,
                    usage.as_ref(),
                    None,
                    now_ms() - ctx.started_at_ms,
                );
                return Ok(FinalResponse {
                    status: response.status,
                    headers: response.headers,
                    body: FinalBody::Buffered(response.body),
                    attempts,
                });
            }
            Ok(AttemptOutcome::Committed(commit)) => {
                let StreamCommit {
                    status: commit_status,
                    headers: commit_headers,
                    buffered,
                    trailing,
                    upstream,
                    first_token_ms,
                    request_body,
                } = *commit;
                let response_headers_hint = response_header_hint(&commit_headers);
                let commit = StreamCommit {
                    status: commit_status,
                    headers: HeaderMap::new(),
                    buffered,
                    trailing,
                    upstream,
                    first_token_ms,
                    request_body: None,
                };
                attempts.push(AttemptLog {
                    attempt: attempt_number,
                    provider: target.provider.clone(),
                    model: target.model.clone(),
                    status_code: Some(commit_status.as_u16() as i32),
                    outcome: "success",
                    error_message: None,
                    first_token_ms,
                    duration_ms: duration,
                    request_body: None,
                    response_body: None,
                });
                let commit_info = CommitInfo {
                    ctx: ctx.clone(),
                    attempts: attempts.clone(),
                    status: commit_status.as_u16() as i32,
                    provider: target.provider.clone(),
                    model: target.model.clone(),
                    first_token_ms,
                    started: ctx.started_at_ms,
                    writer: writer.clone(),
                    capture_io: target.log_io_on_failure,
                    request_body,
                    response_headers: response_headers_hint,
                };
                let receiver = spawn_stream_pump(
                    commit,
                    commit_info,
                    protocol,
                    config.server.stream_idle_timeout_ms,
                    state.circuits.clone(),
                    circuit_key.clone(),
                );
                return Ok(FinalResponse {
                    status: commit_status,
                    headers: commit_headers,
                    body: FinalBody::Stream(receiver),
                    attempts,
                });
            }
            Err(AttemptFailure::Passthrough(response)) => {
                attempts.push(AttemptLog {
                    attempt: attempt_number,
                    provider: target.provider.clone(),
                    model: target.model.clone(),
                    status_code: Some(response.status.as_u16() as i32),
                    outcome: "http_status",
                    error_message: response.error_message.clone(),
                    first_token_ms: None,
                    duration_ms: duration,
                    request_body: attempt_io.as_ref().map(|io| io.request_body.clone()),
                    response_body: attempt_io.as_ref().and_then(|io| io.response_body.clone()),
                });
                log_attempts(&writer, ctx, &attempts);
                write_request(
                    &writer,
                    ctx,
                    response.status.as_u16() as i32,
                    Some(&target.provider),
                    Some(&target.model),
                    &attempts,
                    response.error_message.as_deref(),
                    None,
                    None,
                    now_ms() - ctx.started_at_ms,
                );
                return Ok(FinalResponse {
                    status: response.status,
                    headers: response.headers,
                    body: FinalBody::Buffered(response.body),
                    attempts,
                });
            }
            Err(AttemptFailure::Stop {
                status,
                message,
                outcome,
            }) => {
                attempts.push(AttemptLog {
                    attempt: attempt_number,
                    provider: target.provider.clone(),
                    model: target.model.clone(),
                    status_code: Some(status.as_u16() as i32),
                    outcome,
                    error_message: Some(message.clone()),
                    first_token_ms: None,
                    duration_ms: duration,
                    request_body: attempt_io.as_ref().map(|io| io.request_body.clone()),
                    response_body: attempt_io.as_ref().and_then(|io| io.response_body.clone()),
                });
                log_attempts(&writer, ctx, &attempts);
                write_request(
                    &writer,
                    ctx,
                    status.as_u16() as i32,
                    Some(&target.provider),
                    Some(&target.model),
                    &attempts,
                    Some(&message),
                    None,
                    None,
                    now_ms() - ctx.started_at_ms,
                );
                return Err(FinalError {
                    status,
                    message,
                    attempts,
                });
            }
            Err(AttemptFailure::Transfer {
                status,
                outcome,
                error,
                retry_after,
            }) => {
                attempts.push(AttemptLog {
                    attempt: attempt_number,
                    provider: target.provider.clone(),
                    model: target.model.clone(),
                    status_code: status,
                    outcome,
                    error_message: error.clone(),
                    first_token_ms: None,
                    duration_ms: duration,
                    request_body: attempt_io.as_ref().map(|io| io.request_body.clone()),
                    response_body: attempt_io.as_ref().and_then(|io| io.response_body.clone()),
                });
                state.circuits.lock().unwrap().record_failure_with_retry(
                    &circuit_key,
                    Instant::now(),
                    error.clone(),
                    retry_after,
                );
                if let Some(error) = error {
                    last_errors.push(format!("{}: {error}", target.provider));
                }
            }
        }
    }

    log_attempts(&writer, ctx, &attempts);
    let summary = if all_open {
        format!(
            "all providers for `{}` ({}) are cooling down after failures: {}",
            ctx.external_model,
            protocol.key(),
            last_errors.join("; ")
        )
    } else {
        format!(
            "all providers failed for `{}` ({}): {}",
            ctx.external_model,
            protocol.key(),
            last_errors.join("; ")
        )
    };
    write_request(
        &writer,
        ctx,
        503,
        None,
        None,
        &attempts,
        Some(&summary),
        None,
        None,
        now_ms() - ctx.started_at_ms,
    );
    Err(FinalError {
        status: StatusCode::SERVICE_UNAVAILABLE,
        message: summary,
        attempts,
    })
}

#[allow(clippy::too_many_arguments)]
async fn attempt_target(
    state: &AppState,
    config: &Config,
    scripts: &Scripts,
    provider: &Provider,
    protocol: Protocol,
    target: &ResolvedTarget,
    inbound: &HeaderMap,
    payload: &Value,
    ctx: &RequestContext,
    attempt: u32,
    capture_io: bool,
    failure_io: &mut Option<FailureIo>,
) -> Result<AttemptOutcome, AttemptFailure> {
    let mut body = payload.clone();
    if protocol != Protocol::Gemini {
        body["model"] = Value::String(target.model.clone());
    }
    let stream = if protocol == Protocol::Gemini {
        ctx.stream
    } else {
        body.get("stream").and_then(Value::as_bool).unwrap_or(false)
    };
    if protocol == Protocol::Chat && stream && provider_injects_usage(config, provider) {
        let has_flag = body
            .get("stream_options")
            .and_then(|o| o.get("include_usage"))
            .is_some();
        if !has_flag {
            body["stream_options"] = serde_json::json!({"include_usage": true});
        }
    }
    let url = if protocol == Protocol::Gemini {
        match gemini_target_url(
            provider_base(provider, protocol),
            ctx.action.as_deref(),
            &target.model,
            ctx.query.as_deref(),
        ) {
            Ok(url) => url,
            Err(message) => {
                record_failure_io(failure_io, capture_io, &body, None);
                return Err(AttemptFailure::Stop {
                    status: StatusCode::BAD_REQUEST,
                    message,
                    outcome: "http_status",
                });
            }
        }
    } else {
        format!("{}{}", provider_base(provider, protocol), protocol.suffix())
    };
    let headers = crate::headers::outbound_headers(provider, protocol, inbound, "identity");
    // Captured lazily (only stored if this target fails) so a stream that
    // breaks after the commit point can still record the outgoing request.
    let capture_request = capture_io.then(|| request_capture_text(&body));
    if scripts.has_request_script(&ctx.external_model) {
        let request_headers: Vec<(String, String)> = headers
            .iter()
            .filter_map(|(name, value)| {
                value
                    .to_str()
                    .ok()
                    .map(|value| (name.to_string(), value.to_string()))
            })
            .collect();
        let body_text = serde_json::to_string(&body).unwrap_or_else(|_| "{}".into());
        let request_decision = scripts.should_transfer_request(
            &ctx.external_model,
            &ScriptInput {
                status: 0,
                error_message: "",
                body: &body_text,
                json: Some(&body),
                headers: &request_headers,
                provider: &target.provider,
                model: &target.model,
                attempt,
                first_token_ms: -1,
            },
        );
        if request_decision.transfer {
            record_failure_io(failure_io, capture_io, &body, None);
            return Err(AttemptFailure::Transfer {
                status: None,
                outcome: "request_script",
                error: request_decision
                    .error
                    .or_else(|| Some("request script matched".into())),
                retry_after: None,
            });
        }
    }
    let mut request = state.http.post(&url).headers(headers).json(&body);
    if !stream {
        // A non-streaming request is bounded as a whole.
        request = request.timeout(Duration::from_millis(config.server.non_stream_timeout_ms));
    }
    let started = Instant::now();
    let send = request.send();
    let mut response = if stream {
        // A stream is bounded at its first byte, not by a total timeout:
        // waiting for the headers counts as waiting for the first byte.
        match tokio::time::timeout(
            Duration::from_millis(config.server.stream_first_byte_timeout_ms),
            send,
        )
        .await
        {
            Err(_) => {
                record_failure_io(failure_io, capture_io, &body, None);
                return Err(AttemptFailure::Transfer {
                    status: None,
                    outcome: "timeout",
                    error: Some("first byte timeout".into()),
                    retry_after: None,
                });
            }
            Ok(Err(error)) => {
                let outcome = if error.is_timeout() {
                    "timeout"
                } else {
                    "transport"
                };
                record_failure_io(failure_io, capture_io, &body, None);
                return Err(AttemptFailure::Transfer {
                    status: None,
                    outcome,
                    error: Some(error_chain(&error)),
                    retry_after: None,
                });
            }
            Ok(Ok(response)) => response,
        }
    } else {
        match send.await {
            Ok(response) => response,
            Err(error) => {
                let outcome = if error.is_timeout() {
                    "timeout"
                } else {
                    "transport"
                };
                record_failure_io(failure_io, capture_io, &body, None);
                return Err(AttemptFailure::Transfer {
                    status: None,
                    outcome,
                    error: Some(error_chain(&error)),
                    retry_after: None,
                });
            }
        }
    };
    let status = response.status();
    let header_hint = response_header_hint(response.headers());
    if !status.is_success() {
        let code = status.as_u16();
        let retry_after = parse_retry_after(response.headers());
        let text = response.text().await.unwrap_or_default();
        let parsed: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        let message =
            sse::extract_error_message(protocol, &parsed).unwrap_or_else(|| truncate(&text, 1024));
        let error_message = format!("{code}: {message}");
        if is_transfer_status(config, code)
            || script_transfer(
                state,
                scripts,
                ctx,
                target,
                attempt,
                code as i32,
                &message,
                &text,
            )
            .transfer
        {
            record_failure_io(failure_io, capture_io, &body, Some(&text));
            return Err(AttemptFailure::Transfer {
                status: Some(code as i32),
                outcome: "http_status",
                error: Some(error_message),
                retry_after,
            });
        }
        record_failure_io(failure_io, capture_io, &body, Some(&text));
        return Err(AttemptFailure::Passthrough(UpstreamResponse {
            status,
            headers: HeaderMap::new(),
            body: Bytes::from(text),
            error_message: Some(error_message),
        }));
    }

    if !stream {
        let headers = response_headers(&response);
        let bytes = match read_body_to_end(
            &mut response,
            Duration::from_millis(config.server.stream_idle_timeout_ms),
        )
        .await
        {
            Ok(bytes) => bytes,
            Err((message, is_timeout, partial)) => {
                let partial_text = bytes_lossy(&partial);
                let capture = if partial_text.is_empty() {
                    format!("(no response body received; upstream headers: {header_hint})")
                } else {
                    partial_text
                };
                record_failure_io(failure_io, capture_io, &body, Some(&capture));
                return Err(AttemptFailure::Transfer {
                    status: Some(status.as_u16() as i32),
                    outcome: if is_timeout { "timeout" } else { "transport" },
                    error: Some(format!(
                        "{message} (upstream {status}, headers: {header_hint})"
                    )),
                    retry_after: None,
                });
            }
        };
        let json: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        if json.get("error").is_some_and(|e| !e.is_null())
            && let Some(message) = sse::extract_error_message(protocol, &json)
        {
            let decision = script_transfer(
                state,
                scripts,
                ctx,
                target,
                attempt,
                200,
                &message,
                &bytes_lossy(&bytes),
            );
            record_failure_io(failure_io, capture_io, &body, Some(&bytes_lossy(&bytes)));
            return Err(if decision.transfer {
                AttemptFailure::Transfer {
                    status: Some(200),
                    outcome: "script",
                    error: Some(message),
                    retry_after: None,
                }
            } else {
                AttemptFailure::Stop {
                    status: StatusCode::BAD_GATEWAY,
                    message,
                    outcome: "http_status",
                }
            });
        }
        // A script may also transfer a 2xx body it dislikes.
        let body_text = bytes_lossy(&bytes);
        let decision = scripts.should_transfer_response(
            &ctx.external_model,
            &ScriptInput {
                status: 200,
                error_message: "",
                body: &body_text,
                json: None,
                headers: &[],
                provider: &target.provider,
                model: &target.model,
                attempt,
                first_token_ms: -1,
            },
        );
        if decision.transfer {
            record_failure_io(failure_io, capture_io, &body, Some(&body_text));
            return Err(AttemptFailure::Transfer {
                status: Some(200),
                outcome: "script",
                error: decision.error.or_else(|| Some("script matched".into())),
                retry_after: None,
            });
        }
        let usage = sse::extract_usage(protocol, &json);
        return Ok(AttemptOutcome::Buffered {
            response: UpstreamResponse {
                status,
                headers,
                body: bytes,
                error_message: None,
            },
            usage,
        });
    }

    // Streaming: buffer until the first content event (the commit point).
    let headers = response_headers(&response);
    let mut upstream = response;
    let mut splitter = SseSplitter::new();
    let mut buffered: Vec<SseEvent> = Vec::new();
    let mut trailing = Bytes::new();
    let mut first_token_ms: Option<i64> = None;
    let first_byte_deadline = Duration::from_millis(config.server.stream_first_byte_timeout_ms);
    // Keep the raw SSE bytes seen so far for log_io_on_failure diagnostics.
    let mut seen: Vec<u8> = Vec::new();
    loop {
        let chunk = match tokio::time::timeout(first_byte_deadline, upstream.chunk()).await {
            Err(_) => {
                let capture = capture_text(&seen, &header_hint);
                record_failure_io(failure_io, capture_io, &body, Some(&capture));
                return Err(AttemptFailure::Transfer {
                    status: Some(200),
                    outcome: "timeout",
                    error: Some("first byte timeout".into()),
                    retry_after: None,
                });
            }
            Ok(Err(error)) => {
                let capture = capture_text(&seen, &header_hint);
                record_failure_io(failure_io, capture_io, &body, Some(&capture));
                return Err(AttemptFailure::Transfer {
                    status: Some(200),
                    outcome: "transport",
                    error: Some(format!(
                        "{} (upstream {status}, headers: {header_hint})",
                        error_chain(&error)
                    )),
                    retry_after: None,
                });
            }
            Ok(Ok(None)) => break,
            Ok(Ok(Some(chunk))) => chunk,
        };
        append_capture(&mut seen, &chunk);
        let mut committed = false;
        for (event, consumed) in splitter.push_with_offsets(&chunk) {
            match sse::classify(protocol, event.event.as_deref(), &event.data) {
                SseClass::Content => {
                    if first_token_ms.is_none() {
                        first_token_ms = Some(started.elapsed().as_millis() as i64);
                    }
                    buffered.push(event);
                    trailing = chunk.slice(consumed..);
                    committed = true;
                    break;
                }
                SseClass::Error(message) => {
                    let body_text =
                        format!("{}{}", event.event.clone().unwrap_or_default(), event.data);
                    let decision = scripts.should_transfer_response(
                        &ctx.external_model,
                        &ScriptInput {
                            status: 200,
                            error_message: &message,
                            body: &body_text,
                            json: None,
                            headers: &[],
                            provider: &target.provider,
                            model: &target.model,
                            attempt,
                            first_token_ms: -1,
                        },
                    );
                    // No script → transfer (default); script false → stop.
                    let capture = capture_text(&seen, &header_hint);
                    record_failure_io(failure_io, capture_io, &body, Some(&capture));
                    return Err(if !decision.from_script || decision.transfer {
                        AttemptFailure::Transfer {
                            status: Some(200),
                            outcome: "http_status",
                            error: Some(message),
                            retry_after: None,
                        }
                    } else {
                        AttemptFailure::Stop {
                            status: StatusCode::BAD_GATEWAY,
                            message,
                            outcome: "http_status",
                        }
                    });
                }
                SseClass::Meta | SseClass::Ignore => buffered.push(event),
            }
        }
        if committed {
            break;
        }
    }
    Ok(AttemptOutcome::Committed(Box::new(StreamCommit {
        status,
        headers,
        buffered,
        trailing,
        upstream,
        first_token_ms,
        request_body: capture_request,
    })))
}

fn gemini_target_url(
    base: &str,
    action: Option<&str>,
    model: &str,
    query: Option<&str>,
) -> Result<String, String> {
    let action = action.ok_or_else(|| "missing Gemini native action".to_string())?;
    let rest = action
        .strip_prefix("models/")
        .ok_or_else(|| format!("unsupported Gemini action `{action}`"))?;
    let suffix = rest
        .split_once(':')
        .map(|(_, suffix)| suffix)
        .unwrap_or(rest);
    let action = format!("models/{model}:{suffix}");
    let mut url = format!("{base}/{action}");
    if let Some(query) = query.filter(|query| !query.is_empty()) {
        url.push('?');
        url.push_str(query);
    }
    Ok(url)
}

#[allow(clippy::too_many_arguments)]
fn script_transfer(
    _state: &AppState,
    scripts: &Scripts,
    ctx: &RequestContext,
    target: &ResolvedTarget,
    attempt: u32,
    status: i32,
    message: &str,
    body: &str,
) -> mix_core::script::ScriptDecision {
    scripts.should_transfer_response(
        &ctx.external_model,
        &ScriptInput {
            status: status as u16,
            error_message: message,
            body,
            json: None,
            headers: &[],
            provider: &target.provider,
            model: &target.model,
            attempt,
            first_token_ms: -1,
        },
    )
}

fn record_failure_io(
    slot: &mut Option<FailureIo>,
    enabled: bool,
    request: &Value,
    response: Option<&str>,
) {
    if !enabled || slot.is_some() {
        return;
    }
    *slot = Some(FailureIo {
        request_body: request_capture_text(request),
        response_body: response.map(|text| truncate(text, 256 * 1024)),
    });
}

fn request_capture_text(request: &Value) -> String {
    truncate(
        &serde_json::to_string_pretty(request).unwrap_or_else(|_| request.to_string()),
        256 * 1024,
    )
}

fn bytes_lossy(bytes: &Bytes) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// The full error chain, not just reqwest's outer Display line, so a log row
/// says whether the failure was connect, TLS, reset or body decoding.
fn error_chain(error: &(dyn std::error::Error + 'static)) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut current: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(err) = current {
        let text = err.to_string();
        if parts.last().is_none_or(|last| last != &text) {
            parts.push(text);
        }
        current = err.source();
    }
    parts.join(": ")
}

/// Compact upstream header summary attached to body-read error messages.
fn response_header_hint(headers: &HeaderMap) -> String {
    let mut parts = Vec::new();
    for name in [
        "content-type",
        "content-length",
        "content-encoding",
        "transfer-encoding",
        "retry-after",
    ] {
        if let Some(value) = headers.get(name)
            && let Ok(value) = value.to_str()
        {
            parts.push(format!("{name}={value}"));
        }
    }
    if parts.is_empty() {
        "(none)".into()
    } else {
        parts.join(", ")
    }
}

/// Parse integer `Retry-After` seconds (and millisecond variant) for the
/// circuit cooldown. HTTP-date values are ignored rather than guessed.
fn parse_retry_after(headers: &HeaderMap) -> Option<Duration> {
    if let Some(value) = headers
        .get("retry-after-ms")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok())
    {
        return Some(Duration::from_millis(value));
    }
    headers
        .get("retry-after")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map(Duration::from_secs)
}

const CAPTURE_LIMIT: usize = 256 * 1024;

fn append_capture(buffer: &mut Vec<u8>, bytes: &[u8]) {
    if buffer.len() >= CAPTURE_LIMIT {
        return;
    }
    let take = (CAPTURE_LIMIT - buffer.len()).min(bytes.len());
    buffer.extend_from_slice(&bytes[..take]);
}

fn capture_text(seen: &[u8], header_hint: &str) -> String {
    if seen.is_empty() {
        format!("(no response body received; upstream headers: {header_hint})")
    } else {
        String::from_utf8_lossy(seen).into_owned()
    }
}

/// Read a non-streaming response body chunk by chunk so an error or idle
/// timeout keeps the partial body for diagnostics and `log_io_on_failure`.
async fn read_body_to_end(
    response: &mut reqwest::Response,
    idle: Duration,
) -> Result<Bytes, (String, bool, Bytes)> {
    let mut collected: Vec<u8> = Vec::new();
    loop {
        match tokio::time::timeout(idle, response.chunk()).await {
            Err(_) => {
                return Err(("body idle timeout".into(), true, Bytes::from(collected)));
            }
            Ok(Err(error)) => {
                return Err((
                    error_chain(&error),
                    error.is_timeout(),
                    Bytes::from(collected),
                ));
            }
            Ok(Ok(Some(chunk))) => collected.extend_from_slice(&chunk),
            Ok(Ok(None)) => return Ok(Bytes::from(collected)),
        }
    }
}

fn response_headers(response: &reqwest::Response) -> HeaderMap {
    let mut headers = HeaderMap::new();
    for (name, value) in response.headers() {
        if name == "content-length" || name == "transfer-encoding" || name == "connection" {
            continue;
        }
        headers.append(name.clone(), value.clone());
    }
    headers
}

fn provider_injects_usage(config: &Config, provider: &Provider) -> bool {
    provider
        .inject_stream_usage
        .unwrap_or(config.server.inject_stream_usage)
}

fn is_transfer_status(config: &Config, code: u16) -> bool {
    if config.failover.status.contains(&code) {
        return true;
    }
    matches!(code, 401 | 403) && config.failover.transfer_on_401_403
}

fn truncate(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

/// Everything the streaming pump needs to finish the request log row.
struct CommitInfo {
    ctx: RequestContext,
    attempts: Vec<AttemptLog>,
    status: i32,
    provider: String,
    model: String,
    first_token_ms: Option<i64>,
    started: i64,
    writer: LogWriter,
    capture_io: bool,
    request_body: Option<String>,
    response_headers: String,
}

/// Deliver the buffered events, then the rest of the upstream stream.
fn spawn_stream_pump(
    commit: StreamCommit,
    mut info: CommitInfo,
    protocol: Protocol,
    idle_timeout_ms: u64,
    circuits: Arc<Mutex<Circuits>>,
    circuit_key: TargetKey,
) -> tokio::sync::mpsc::Receiver<Result<Bytes, std::io::Error>> {
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Bytes, std::io::Error>>(64);
    tokio::spawn(async move {
        let StreamCommit {
            buffered,
            trailing,
            mut upstream,
            ..
        } = commit;
        let mut usage = Usage::default();
        let mut failure: Option<(&'static str, String)> = None;
        let mut synthetic_error = false;
        // Raw SSE bytes delivered so far; only stored if this stream fails
        // after the commit point and the target has log_io_on_failure.
        let mut response_capture: Vec<u8> = Vec::new();
        let mut terminal_seen = false;
        let mut upstream_error: Option<String> = None;
        let mut splitter = SseSplitter::new();
        for event in &buffered {
            observe_sse_event(
                protocol,
                event,
                &mut usage,
                &mut terminal_seen,
                &mut upstream_error,
            );
            let bytes = render_event(event);
            append_capture(&mut response_capture, &bytes);
            if tx.send(Ok(bytes)).await.is_err() {
                failure = Some(("cancelled", "client disconnected".into()));
                break;
            }
        }
        if failure.is_none() && !trailing.is_empty() {
            append_capture(&mut response_capture, &trailing);
            // The commit chunk can contain events after the first content
            // event (for example `[DONE]`), and can end mid-event. Deliver
            // only complete events; the rest stays buffered until its bytes
            // arrive, so a keepalive ping never lands inside a half event.
            for event in splitter.push(&trailing) {
                observe_sse_event(
                    protocol,
                    &event,
                    &mut usage,
                    &mut terminal_seen,
                    &mut upstream_error,
                );
                if tx.send(Ok(render_event(&event))).await.is_err() {
                    failure = Some(("cancelled", "client disconnected".into()));
                    break;
                }
            }
        }
        if failure.is_none()
            && let Some(message) = upstream_error.take()
        {
            failure = Some(("http_status", message));
        }
        let idle = Duration::from_millis(idle_timeout_ms.max(1));
        // Emit protocol-safe keepalives while the upstream is silent (long
        // reasoning phases), well inside the idle timeout, so clients with
        // their own stream watchdogs don't abort a healthy stream.
        let ping_interval = Duration::from_millis(10_000)
            .min(idle / 2)
            .max(Duration::from_millis(1));
        let mut last_data = Instant::now();
        let mut next_ping = last_data + ping_interval;
        while failure.is_none() {
            let idle_at = last_data + idle;
            let wake_at = next_ping.min(idle_at);
            let deadline = tokio::time::Instant::from_std(wake_at);
            match tokio::time::timeout_at(deadline, upstream.chunk()).await {
                Ok(Ok(Some(chunk))) => {
                    last_data = Instant::now();
                    next_ping = last_data + ping_interval;
                    append_capture(&mut response_capture, &chunk);
                    // Forward only complete SSE events. A chunk can end in
                    // the middle of an event (upstream segmentation, or a
                    // long thinking pause); forwarding those bytes as-is
                    // would let a keepalive ping land inside the event and
                    // corrupt the stream for strict clients.
                    for event in splitter.push(&chunk) {
                        observe_sse_event(
                            protocol,
                            &event,
                            &mut usage,
                            &mut terminal_seen,
                            &mut upstream_error,
                        );
                        if tx.send(Ok(render_event(&event))).await.is_err() {
                            failure = Some(("cancelled", "client disconnected".into()));
                            break;
                        }
                    }
                    if failure.is_some() {
                        break;
                    }
                    // The upstream error event was already forwarded in this
                    // chunk; record the failure instead of a clean finish.
                    if let Some(message) = upstream_error.take() {
                        failure = Some(("http_status", message));
                        break;
                    }
                }
                Ok(Ok(None)) => {
                    if !terminal_seen {
                        failure = Some((
                            "truncated",
                            "upstream stream ended before a terminal event".into(),
                        ));
                        synthetic_error = true;
                    }
                    break;
                }
                Ok(Err(error)) => {
                    failure = Some((
                        "transport",
                        format!(
                            "{} (upstream {}, headers: {})",
                            error_chain(&error),
                            info.status,
                            info.response_headers
                        ),
                    ));
                    synthetic_error = true;
                    break;
                }
                Err(_) => {
                    if Instant::now() >= idle_at {
                        failure = Some(("timeout", "stream idle timeout".into()));
                        synthetic_error = true;
                        break;
                    }
                    if tx.send(Ok(keepalive_event(protocol))).await.is_err() {
                        failure = Some(("cancelled", "client disconnected".into()));
                        break;
                    }
                    next_ping = Instant::now() + ping_interval;
                }
            }
        }
        // End the SSE stream with a protocol-shaped error event instead of
        // abruptly resetting the client connection after a broken upstream.
        if synthetic_error && let Some((_, message)) = &failure {
            let _ = tx.send(Ok(sse_error_event(protocol, message))).await;
        }
        drop(tx);
        // A committed stream still has to settle its circuit entry: clean
        // completion counts as success, mid-stream failures count as failures.
        match failure.as_ref().map(|(outcome, _)| *outcome) {
            None => circuits
                .lock()
                .unwrap()
                .record_success(&circuit_key, Instant::now()),
            Some("cancelled") => circuits.lock().unwrap().release_probe(&circuit_key),
            Some(_) => circuits.lock().unwrap().record_failure_with_retry(
                &circuit_key,
                Instant::now(),
                failure.as_ref().map(|(_, message)| message.clone()),
                None,
            ),
        }
        // An attempt that already committed can still end in a post-commit
        // stream error: reflect that on its attempt row and capture I/O.
        let error_message = failure.as_ref().map(|(_, message)| message.clone());
        if let Some((outcome, message)) = failure
            && let Some(attempt) = info.attempts.last_mut()
        {
            attempt.outcome = outcome;
            attempt.error_message = Some(message);
            attempt.duration_ms = now_ms() - info.started;
            if info.capture_io {
                attempt.request_body = info.request_body.clone();
                attempt.response_body =
                    Some(capture_text(&response_capture, &info.response_headers));
            }
        }
        let usage = (!usage.is_empty()).then_some(usage);
        log_attempts(&info.writer, &info.ctx, &info.attempts);
        write_request(
            &info.writer,
            &info.ctx,
            info.status,
            Some(&info.provider),
            Some(&info.model),
            &info.attempts,
            error_message.as_deref(),
            usage.as_ref(),
            info.first_token_ms,
            now_ms() - info.started,
        );
    });
    rx
}

fn observe_sse_event(
    protocol: Protocol,
    event: &SseEvent,
    usage: &mut Usage,
    terminal_seen: &mut bool,
    upstream_error: &mut Option<String>,
) {
    match sse::classify(protocol, event.event.as_deref(), &event.data) {
        SseClass::Error(message) => {
            if upstream_error.is_none() {
                *upstream_error = Some(message);
            }
        }
        _ => {}
    }
    if sse::is_terminal(protocol, event.event.as_deref(), &event.data) {
        *terminal_seen = true;
    }
    if let Ok(json) = serde_json::from_str::<Value>(&event.data)
        && let Some(event_usage) = sse::extract_usage(protocol, &json)
    {
        usage.merge(event_usage);
    }
}

/// Keepalive bytes while waiting on a silent upstream. Anthropic has a native
/// ping event; SSE comments are ignored by every other protocol's parser.
fn keepalive_event(protocol: Protocol) -> Bytes {
    match protocol {
        Protocol::Messages => Bytes::from_static(b"event: ping\ndata: {\"type\":\"ping\"}\n\n"),
        _ => Bytes::from_static(b": keep-alive\n\n"),
    }
}

/// Protocol-shaped terminal error event for a stream that failed after commit.
fn sse_error_event(protocol: Protocol, message: &str) -> Bytes {
    let text = match protocol {
        Protocol::Messages => {
            let json = serde_json::json!({
                "type": "error",
                "error": {"type": "api_error", "message": message}
            });
            format!("event: error\ndata: {json}\n\n")
        }
        Protocol::Responses => {
            let json = serde_json::json!({
                "type": "error",
                "code": "server_error",
                "message": message
            });
            format!("event: error\ndata: {json}\n\n")
        }
        Protocol::Chat => {
            let json = serde_json::json!({
                "error": {"type": "server_error", "code": "stream_error", "message": message}
            });
            format!("data: {json}\n\ndata: [DONE]\n\n")
        }
        Protocol::Gemini => {
            let json = serde_json::json!({
                "error": {"code": 500, "message": message, "status": "INTERNAL"}
            });
            format!("data: {json}\n\n")
        }
    };
    Bytes::from(text)
}

fn render_event(event: &SseEvent) -> Bytes {
    let mut text = String::new();
    if let Some(name) = &event.event {
        text.push_str("event: ");
        text.push_str(name);
        text.push('\n');
    }
    for line in event.data.split('\n') {
        text.push_str("data: ");
        text.push_str(line);
        text.push('\n');
    }
    text.push('\n');
    Bytes::from(text)
}

fn log_attempts(writer: &LogWriter, ctx: &RequestContext, attempts: &[AttemptLog]) {
    for attempt in attempts {
        writer.attempt(&AttemptRecord {
            request_id: ctx.request_id.clone(),
            attempt: attempt.attempt,
            provider: attempt.provider.clone(),
            model: attempt.model.clone(),
            status_code: attempt.status_code,
            outcome: attempt.outcome.to_string(),
            error_message: attempt.error_message.clone(),
            first_token_ms: attempt.first_token_ms,
            duration_ms: attempt.duration_ms,
            request_body: attempt.request_body.clone(),
            response_body: attempt.response_body.clone(),
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn write_request(
    writer: &LogWriter,
    ctx: &RequestContext,
    status: i32,
    provider: Option<&str>,
    model: Option<&str>,
    attempts: &[AttemptLog],
    error: Option<&str>,
    usage: Option<&Usage>,
    first_token_ms: Option<i64>,
    duration_ms: i64,
) {
    // Circuit-open rows explain a skipped target; they are not upstream
    // attempts and must not inflate attempts/failover statistics.
    let real_attempts = attempts
        .iter()
        .filter(|attempt| attempt.outcome != "circuit_open")
        .count();
    writer.request(&RequestRecord {
        request_id: ctx.request_id.clone(),
        started_at_ms: ctx.started_at_ms,
        protocol: ctx.protocol,
        external_model: ctx.external_model.clone(),
        stream: ctx.stream,
        status_code: status,
        final_provider: provider.map(str::to_string),
        final_model: model.map(str::to_string),
        attempts: real_attempts as u32,
        failover: real_attempts > 1,
        input_tokens: usage.and_then(|u| u.input_tokens),
        output_tokens: usage.and_then(|u| u.output_tokens),
        cache_read_tokens: usage.and_then(|u| u.cache_read_tokens),
        cache_creation_tokens: usage.and_then(|u| u.cache_creation_tokens),
        reasoning_tokens: usage.and_then(|u| u.reasoning_tokens),
        latency_ms: first_token_ms,
        first_token_ms,
        duration_ms,
        error_message: error.map(str::to_string),
        client: ctx.client.clone(),
        session_id: ctx.session_id.clone(),
        harness: ctx.harness.map(|kind| kind.key().to_string()),
        config_name: ctx.config_name.clone(),
    });
}

/// Shared circuit state.
pub type SharedCircuits = Arc<Mutex<Circuits>>;

/// Shared script state.
pub type SharedScripts = Arc<arc_swap::ArcSwap<Scripts>>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_retry_after_seconds_and_milliseconds() {
        let mut headers = HeaderMap::new();
        assert_eq!(parse_retry_after(&headers), None);
        headers.insert("retry-after", "90".parse().unwrap());
        assert_eq!(parse_retry_after(&headers), Some(Duration::from_secs(90)));
        headers.remove("retry-after");
        headers.insert("retry-after-ms", "1500".parse().unwrap());
        assert_eq!(
            parse_retry_after(&headers),
            Some(Duration::from_millis(1500))
        );
    }

    #[test]
    fn identifies_all_supported_clients_and_opencode_sessions() {
        for (agent, client, session) in [
            ("codex/1.0", "codex", None),
            ("claude-code/2.0", "claude", None),
            ("dsh/0.2", "dsh", None),
            ("opencode/1.2", "opencode", Some("ses_123")),
            ("openclaw/2026.3", "openclaw", None),
            ("hermes/0.4", "hermes", None),
            ("pi-coding-agent/1.0", "pi", None),
        ] {
            let mut headers = HeaderMap::new();
            headers.insert("user-agent", agent.parse().unwrap());
            if let Some(session) = session {
                headers.insert("x-opencode-session", session.parse().unwrap());
            }
            let context = RequestContext::new(Protocol::Chat, "m".into(), true, &headers);
            assert_eq!(context.client.as_deref(), Some(client));
            assert_eq!(context.session_id.as_deref(), session);
        }
    }
}
