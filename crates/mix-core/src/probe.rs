//! Provider capability probing: which protocols it serves and which models it offers.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::config::Provider;
use crate::protocol::Protocol;

const PROBE_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelInfo {
    pub id: String,
    pub display_name: Option<String>,
    pub context_window: Option<u64>,
    /// Protocols the provider says this model serves, when it declares them.
    pub protocols: Option<BTreeSet<Protocol>>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ProbeReport {
    pub protocols: BTreeSet<Protocol>,
    pub models: Vec<ModelInfo>,
    pub models_error: Option<String>,
    /// Usage/limits the provider exposes, when it has a usage endpoint.
    pub usage: Option<UsageReport>,
}

/// A provider's own usage/limits reading, normalized.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UsageReport {
    /// One line per window the provider reports (e.g. "rolling 0% (resets …)").
    pub lines: Vec<String>,
    /// When the provider says the earliest window resets (unix ms).
    pub resets_at_ms: Option<i64>,
    /// Structured coding-plan windows (5h / weekly / monthly) when known.
    #[serde(default)]
    pub tiers: Vec<UsageTier>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UsageTier {
    pub label: String,
    pub used_percent: Option<f64>,
    pub remaining_percent: Option<f64>,
    pub resets_at_ms: Option<i64>,
    pub used: Option<f64>,
    pub total: Option<f64>,
    pub unit: Option<String>,
}

impl UsageReport {
    /// One line per reported window (5h / weekly / monthly ...), so a detail
    /// panel can show each window on its own row.
    pub fn summary_lines(&self) -> Vec<String> {
        if self.tiers.is_empty() {
            return self.lines.clone();
        }
        self.tiers.iter().map(tier_line).collect()
    }

    /// A single-line summary for status messages.
    pub fn summary(&self) -> String {
        self.summary_lines().join(" · ")
    }
}

fn tier_line(tier: &UsageTier) -> String {
    let mut text = tier.label.clone();
    if let Some(percent) = tier.used_percent {
        text.push_str(&format!(" 已用 {percent:.0}%"));
    }
    if let (Some(used), Some(total)) = (tier.used, tier.total) {
        text.push_str(&format!(
            " ({}{:.2}/{}{:.2})",
            tier.unit.as_deref().unwrap_or(""),
            used,
            tier.unit.as_deref().unwrap_or(""),
            total
        ));
    }
    if let Some(reset) = tier.resets_at_ms {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|time| time.as_millis() as i64)
            .unwrap_or(0);
        if reset > now {
            text.push_str(&format!(" · {}", reset_countdown(reset - now)));
        }
    }
    text
}

fn reset_countdown(remaining_ms: i64) -> String {
    let minutes = remaining_ms / 60_000;
    if minutes < 60 {
        format!("{}分钟后重置", minutes.max(1))
    } else if minutes < 24 * 60 {
        format!("{}小时后重置", minutes / 60)
    } else {
        format!("{}天后重置", minutes / (24 * 60))
    }
}

/// Paths providers are known to expose usage on; first answer wins.
const USAGE_PATHS: &[&str] = &["/usage", "/v1/usage", "/limits"];

/// Probe a provider's usage endpoint, if it has one.
pub async fn probe_usage(p: &Provider, client: &reqwest::Client) -> Option<UsageReport> {
    let base = provider_base(p, Protocol::Chat);
    if let Some(report) = probe_command_code_usage(p, client, base).await {
        return Some(report);
    }
    if let Some(report) = probe_opencode_go_usage(p, client, base).await {
        return Some(report);
    }
    if let Some(report) = probe_r4_usage(p, client, base).await {
        return Some(report);
    }
    for path in USAGE_PATHS {
        let url = format!("{base}{path}");
        let mut request = client.get(&url).timeout(PROBE_TIMEOUT);
        for (name, value) in auth_headers(p, Protocol::Messages) {
            request = request.header(name, value);
        }
        for (name, value) in auth_headers(p, Protocol::Chat) {
            request = request.header(name, value);
        }
        request = apply_custom_headers(request, p);
        let Ok(response) = request.send().await else {
            continue;
        };
        if !response.status().is_success() {
            continue;
        }
        let Ok(json) = response.json::<serde_json::Value>().await else {
            continue;
        };
        if let Some(report) = normalize_usage(&json) {
            return Some(report);
        }
    }
    None
}

async fn probe_opencode_go_usage(
    p: &Provider,
    client: &reqwest::Client,
    base: &str,
) -> Option<UsageReport> {
    if !base.contains("opencode.ai/zen/go") && !base.contains("opencode.ai/inference/go") {
        return None;
    }
    let request = client
        .get("https://opencode.ai/zen/go/v1/usage")
        .timeout(PROBE_TIMEOUT)
        .header("authorization", format!("Bearer {}", p.api_key))
        .header("accept", "application/json")
        .header("user-agent", user_agent());
    let response = apply_custom_headers(request, p).send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    let body = response.json::<serde_json::Value>().await.ok()?;
    parse_opencode_go_usage(&body)
}

fn parse_opencode_go_usage(body: &serde_json::Value) -> Option<UsageReport> {
    let usage = body.get("usage")?;
    let mut tiers = Vec::new();
    for (key, label) in [
        ("rolling", "5小时"),
        ("weekly", "本周"),
        ("monthly", "本月"),
    ] {
        let Some(window) = usage.get(key) else {
            continue;
        };
        let Some(percent) = numeric(window.get("percent")) else {
            continue;
        };
        let reset = window.get("resetsAt").and_then(extract_reset);
        tiers.push(UsageTier {
            label: label.into(),
            used_percent: Some(percent),
            remaining_percent: Some((100.0 - percent).max(0.0)),
            resets_at_ms: reset,
            used: None,
            total: None,
            unit: None,
        });
    }
    usage_report_from_tiers(tiers)
}

async fn probe_command_code_usage(
    p: &Provider,
    client: &reqwest::Client,
    base: &str,
) -> Option<UsageReport> {
    if !base.contains("api.commandcode.ai/provider") {
        return None;
    }
    const ROOT: &str = "https://api.commandcode.ai";
    let whoami = command_code_get(
        p,
        client,
        ROOT,
        "/alpha/whoami",
        &[("limits", "1")],
        &p.api_key,
    )
    .await
    .ok()?;
    let org = whoami
        .get("org")
        .and_then(|org| org.get("id"))
        .and_then(|id| id.as_str());
    let org_params: Vec<(&str, &str)> = org.map(|org| vec![("orgId", org)]).unwrap_or_default();
    let credits = command_code_get(
        p,
        client,
        ROOT,
        "/alpha/billing/credits",
        &org_params,
        &p.api_key,
    )
    .await
    .ok()?;
    let subscription = command_code_get(
        p,
        client,
        ROOT,
        "/alpha/billing/subscriptions",
        &org_params,
        &p.api_key,
    )
    .await
    .ok();
    let period_start = subscription
        .as_ref()
        .and_then(|body| body.pointer("/data/currentPeriodStart"))
        .and_then(|value| value.as_str());
    let mut summary_params: Vec<(&str, &str)> = Vec::new();
    if let Some(start) = period_start {
        summary_params.push(("since", start));
    }
    if let Some(org) = org {
        summary_params.push(("orgId", org));
    }
    let summary = command_code_get(
        p,
        client,
        ROOT,
        "/alpha/usage/summary",
        &summary_params,
        &p.api_key,
    )
    .await
    .ok()?;

    parse_command_code_usage(&credits, subscription.as_ref(), &summary)
}

fn parse_command_code_usage(
    credits_response: &serde_json::Value,
    subscription: Option<&serde_json::Value>,
    summary: &serde_json::Value,
) -> Option<UsageReport> {
    let mut tiers = Vec::new();
    if let Some(limits) = credits_response.get("windowLimits")
        && limits
            .get("limited")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
    {
        for (key, label) in [("fiveHour", "5小时"), ("weekly", "本周")] {
            let Some(window) = limits.get(key) else {
                continue;
            };
            let (Some(used), Some(cap)) = (numeric(window.get("used")), numeric(window.get("cap")))
            else {
                continue;
            };
            if cap <= 0.0 {
                continue;
            }
            let percent = used / cap * 100.0;
            tiers.push(UsageTier {
                label: label.into(),
                used_percent: Some(percent),
                remaining_percent: Some((100.0 - percent).max(0.0)),
                resets_at_ms: window.get("resetAt").and_then(extract_reset),
                used: Some(used),
                total: Some(cap),
                unit: Some("$".into()),
            });
        }
    }
    let credits = credits_response.get("credits")?;
    let remaining = ["monthlyCredits", "purchasedCredits", "freeCredits"]
        .iter()
        .filter_map(|key| numeric(credits.get(*key)))
        .map(|value| value.max(0.0))
        .sum::<f64>();
    let spent = numeric(summary.get("totalCost"))?.max(0.0);
    let total = spent + remaining;
    let percent = if total > 0.0 {
        spent / total * 100.0
    } else {
        100.0
    };
    tiers.push(UsageTier {
        label: "本月".into(),
        used_percent: Some(percent),
        remaining_percent: Some((100.0 - percent).max(0.0)),
        resets_at_ms: subscription
            .and_then(|body| body.pointer("/data/currentPeriodEnd"))
            .and_then(extract_reset),
        used: Some(spent),
        total: Some(total),
        unit: Some("$".into()),
    });
    usage_report_from_tiers(tiers)
}

async fn command_code_get(
    p: &Provider,
    client: &reqwest::Client,
    root: &str,
    path: &str,
    params: &[(&str, &str)],
    api_key: &str,
) -> Result<serde_json::Value, reqwest::Error> {
    let request = client
        .get(format!("{root}{path}"))
        .query(params)
        .timeout(PROBE_TIMEOUT)
        .header("authorization", format!("Bearer {api_key}"))
        .header("accept", "application/json")
        .header("user-agent", user_agent());
    apply_custom_headers(request, p)
        .send()
        .await?
        .error_for_status()?
        .json::<serde_json::Value>()
        .await
}

/// r4 exposes `GET /cli/usage` (relative to the provider base, e.g.
/// `https://api.r4.codes/v1/cli/usage`): today's spend plus a trailing daily
/// series and per-model breakdown. The key is scoped to the r4 gateway, so the
/// request goes to the endpoint only and never leaks to other hosts.
async fn probe_r4_usage(p: &Provider, client: &reqwest::Client, base: &str) -> Option<UsageReport> {
    if !r4_base(base) {
        return None;
    }
    let root = if base.ends_with("/v1") {
        base.to_string()
    } else {
        format!("{base}/v1")
    };
    let request = client
        .get(format!("{root}/cli/usage"))
        .timeout(PROBE_TIMEOUT)
        .header("authorization", format!("Bearer {}", p.api_key))
        .header("accept", "application/json")
        .header("user-agent", user_agent());
    let response = apply_custom_headers(request, p).send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    let body = response.json::<serde_json::Value>().await.ok()?;
    parse_r4_usage(&body)
}

fn parse_r4_usage(body: &serde_json::Value) -> Option<UsageReport> {
    let today = body.get("today")?;
    let spent = numeric(today.get("charged_usd_total"))?;
    let requests = numeric(today.get("request_count"));
    let tokens = numeric(today.get("prompt_tokens_total"))
        .zip(numeric(today.get("completion_tokens_total")))
        .map(|(prompt, completion)| prompt + completion);
    let resets_at_ms = body
        .get("refresh_after_ms")
        .and_then(|value| value.as_i64())
        .filter(|ms| *ms > 0)
        .and_then(|ms| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .ok()
                .map(|now| now.as_millis() as i64 + ms)
        });
    let mut detail = format!("今日 ${spent:.4}");
    if let Some(requests) = requests {
        detail.push_str(&format!(" · {requests:.0} 次请求"));
    }
    if let Some(tokens) = tokens {
        detail.push_str(&format!(" · {tokens:.0} tokens"));
    }
    let mut tiers = vec![UsageTier {
        label: detail,
        resets_at_ms,
        ..UsageTier::default()
    }];
    let series = body
        .get("series")
        .and_then(|value| value.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|point| {
                    let bucket = point.get("bucket")?.as_str()?;
                    let dollars = numeric(point.get("charged_usd_total"))?;
                    Some((bucket.to_string(), dollars))
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if series.len() >= 2 {
        let week: f64 = series.iter().map(|(_, dollars)| *dollars).sum();
        tiers.push(UsageTier {
            label: format!("近{}天 ${week:.2}", series.len()),
            ..UsageTier::default()
        });
    }
    usage_report_from_tiers(tiers)
}

fn r4_base(base: &str) -> bool {
    let authority = base
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(base)
        .split('/')
        .next()
        .unwrap_or("");
    authority.eq_ignore_ascii_case("api.r4.codes")
}

fn usage_report_from_tiers(tiers: Vec<UsageTier>) -> Option<UsageReport> {
    if tiers.is_empty() {
        return None;
    }
    let resets_at_ms = tiers.iter().filter_map(|tier| tier.resets_at_ms).min();
    Some(UsageReport {
        lines: Vec::new(),
        resets_at_ms,
        tiers,
    })
}

fn numeric(value: Option<&serde_json::Value>) -> Option<f64> {
    match value? {
        serde_json::Value::Number(value) => value.as_f64(),
        serde_json::Value::String(value) => value.parse().ok(),
        _ => None,
    }
}

fn extract_reset(value: &serde_json::Value) -> Option<i64> {
    if let Some(ms) = value.as_i64() {
        return (ms > 0).then_some(if ms < 10_000_000_000 { ms * 1000 } else { ms });
    }
    value.as_str().and_then(parse_iso_ms)
}

fn user_agent() -> String {
    format!("mix-llm-proxy/{}", env!("CARGO_PKG_VERSION"))
}

/// Turn a provider's usage JSON into display lines. Understands the
/// `{usage: {window: {percent, resetsAt}}}` shape and falls back to listing
/// numeric leaves.
fn normalize_usage(json: &serde_json::Value) -> Option<UsageReport> {
    let mut lines = Vec::new();
    let mut resets_at_ms = None;
    let root = json.get("usage").unwrap_or(json);
    if let Some(map) = root.as_object() {
        for (window, value) in map {
            let Some(fields) = value.as_object() else {
                continue;
            };
            let percent = fields.get("percent").and_then(|v| v.as_f64());
            let status = fields.get("status").and_then(|v| v.as_str());
            let resets = fields.get("resetsAt").and_then(|v| v.as_str());
            if percent.is_none() && status.is_none() && resets.is_none() {
                continue;
            }
            let mut line = window.clone();
            if let Some(percent) = percent {
                line.push_str(&format!(" {percent:.0}%"));
            }
            if let Some(status) = status {
                line.push_str(&format!(" [{status}]"));
            }
            if let Some(resets) = resets {
                line.push_str(&format!(" resets {resets}"));
                if let Some(ms) = parse_iso_ms(resets) {
                    resets_at_ms = Some(resets_at_ms.map_or(ms, |curr: i64| curr.min(ms)));
                }
            }
            lines.push(line);
        }
    }
    if lines.is_empty() {
        return None;
    }
    Some(UsageReport {
        lines,
        resets_at_ms,
        tiers: Vec::new(),
    })
}

/// Parse an RFC 3339 timestamp into unix ms (no chrono dependency).
fn parse_iso_ms(text: &str) -> Option<i64> {
    // 2026-12-13T02:43:25.305Z
    let bytes = text.as_bytes();
    if bytes.len() < 20 {
        return None;
    }
    let year: i64 = text.get(0..4)?.parse().ok()?;
    let month: i64 = text.get(5..7)?.parse().ok()?;
    let day: i64 = text.get(8..10)?.parse().ok()?;
    let hour: i64 = text.get(11..13)?.parse().ok()?;
    let minute: i64 = text.get(14..16)?.parse().ok()?;
    let second: i64 = text.get(17..19)?.parse().ok()?;
    // Days since the unix epoch (civil-from-days, Howard Hinnant's algorithm).
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let millis: i64 = text
        .get(20..23)
        .and_then(|fraction| fraction.parse().ok())
        .unwrap_or(0);
    Some((days * 86_400 + hour * 3_600 + minute * 60 + second) * 1000 + millis)
}

/// A reusable, disposable cache of probe reports (stored in the database).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ProbeCache(pub BTreeMap<String, ProbeReport>);

impl ProbeCache {
    /// Read every cached report out of the database.
    pub fn load(connection: &rusqlite::Connection) -> Self {
        let mut cache = ProbeCache::default();
        if let Ok(entries) = crate::logstore::load_probe_cache(connection) {
            for (provider, text) in entries {
                if let Ok(report) = serde_json::from_str(&text) {
                    cache.0.insert(provider, report);
                }
            }
        }
        cache
    }

    /// Write one provider's report (called after each successful probe).
    pub fn store(&self, connection: &rusqlite::Connection, provider: &str) {
        if let Some(report) = self.0.get(provider)
            && let Ok(text) = serde_json::to_string(report)
        {
            let _ = crate::logstore::save_probe_entry(connection, provider, &text);
        }
    }

    pub fn get(&self, provider: &str) -> Option<&ProbeReport> {
        self.0.get(provider)
    }
}

/// The base URL for `protocol`, honouring per-protocol overrides, without a trailing slash.
pub fn provider_base(p: &Provider, protocol: Protocol) -> &str {
    p.base_url_overrides
        .get(protocol.key())
        .map(String::as_str)
        .unwrap_or(&p.base_url)
        .trim_end_matches('/')
}

/// Apply a provider's custom headers last, overriding any earlier value.
fn apply_custom_headers(request: reqwest::RequestBuilder, p: &Provider) -> reqwest::RequestBuilder {
    let mut overrides = reqwest::header::HeaderMap::new();
    for (name, value) in &p.headers {
        if let (Ok(name), Ok(value)) = (
            reqwest::header::HeaderName::from_bytes(name.as_bytes()),
            reqwest::header::HeaderValue::from_str(value),
        ) {
            overrides.insert(name, value);
        }
    }
    if overrides.is_empty() {
        request
    } else {
        // `headers()` merges with replacement semantics, unlike `header()`
        // which appends a second value for an existing name.
        request.headers(overrides)
    }
}

/// Credential headers for `protocol`, honouring a provider override.
pub fn auth_headers(p: &Provider, protocol: Protocol) -> Vec<(&'static str, String)> {
    if let Some(header) = &p.auth_header {
        let name = match header.trim().to_ascii_lowercase().as_str() {
            "x-api-key" => "x-api-key",
            _ => "authorization",
        };
        let value = if name == "authorization" {
            format!("Bearer {}", p.api_key)
        } else {
            p.api_key.clone()
        };
        return vec![(name, value)];
    }
    match protocol.auth_style() {
        crate::protocol::AuthStyle::Bearer => {
            vec![("authorization", format!("Bearer {}", p.api_key))]
        }
        crate::protocol::AuthStyle::XApiKey => vec![
            ("x-api-key", p.api_key.clone()),
            ("anthropic-version", "2023-06-01".to_string()),
        ],
        crate::protocol::AuthStyle::XGoogApiKey => {
            vec![("x-goog-api-key", p.api_key.clone())]
        }
    }
}

/// Probe `p`: an empty POST per protocol (404 = unsupported) and `GET /models`.
///
/// Only a 404 proves a protocol missing. Rate limits (429), auth errors
/// (401/403), server errors (5xx), malformed-request errors (400/415/422) and
/// transport/timeout failures all mean the endpoint exists but the empty probe
/// could not complete, so the protocol is kept.
pub async fn probe_provider(p: &Provider, client: &reqwest::Client) -> ProbeReport {
    let mut report = ProbeReport::default();
    // Probe the three endpoint families concurrently: some gateways take
    // several seconds to answer a single empty POST, and sequential probes
    // can stack into a minute or more.
    let (messages, responses, chat) = tokio::join!(
        probe_protocol(p, client, Protocol::Messages),
        probe_protocol(p, client, Protocol::Responses),
        probe_protocol(p, client, Protocol::Chat),
    );
    for (protocol, supported) in [
        (Protocol::Messages, messages),
        (Protocol::Responses, responses),
        (Protocol::Chat, chat),
    ] {
        if supported {
            report.protocols.insert(protocol);
        }
    }
    match fetch_models(p, client).await {
        Ok((models, gemini_shape)) => {
            report.models = models;
            if gemini_shape {
                report.protocols.insert(Protocol::Gemini);
            }
        }
        Err(error) => report.models_error = Some(error),
    }
    report.usage = probe_usage(p, client).await;
    report
}

/// Whether one endpoint family exists, judged from an empty POST. Only 404
/// proves it absent; every other response or transport failure keeps it.
async fn probe_protocol(p: &Provider, client: &reqwest::Client, protocol: Protocol) -> bool {
    let url = format!("{}{}", provider_base(p, protocol), protocol.suffix());
    let mut request = client
        .post(&url)
        .timeout(PROBE_TIMEOUT)
        .header("content-type", "application/json")
        .body("{}");
    for (name, value) in auth_headers(p, protocol) {
        request = request.header(name, value);
    }
    request = apply_custom_headers(request, p);
    match request.send().await {
        Ok(response) => response.status() != reqwest::StatusCode::NOT_FOUND,
        Err(_) => true,
    }
}

async fn fetch_models(
    p: &Provider,
    client: &reqwest::Client,
) -> Result<(Vec<ModelInfo>, bool), String> {
    let protocol = Protocol::Chat;
    let url = format!("{}/models", provider_base(p, protocol));
    let mut request = client.get(&url).timeout(PROBE_TIMEOUT);
    for (name, value) in auth_headers(p, Protocol::Messages) {
        request = request.header(name, value);
    }
    for (name, value) in auth_headers(p, protocol) {
        request = request.header(name, value);
    }
    for (name, value) in auth_headers(p, Protocol::Gemini) {
        request = request.header(name, value);
    }
    request = apply_custom_headers(request, p);
    let response = request.send().await.map_err(|e| e.to_string())?;
    if !response.status().is_success() {
        return Err(format!("models endpoint returned {}", response.status()));
    }
    let body: serde_json::Value = response.json().await.map_err(|e| e.to_string())?;
    if let Some(items) = body.get("data").and_then(|d| d.as_array()) {
        let models = items
            .iter()
            .filter_map(|item| {
                let id = item.get("id")?.as_str()?.to_string();
                let display_name = item
                    .get("display_name")
                    .or_else(|| item.get("name"))
                    .and_then(|v| v.as_str())
                    .map(str::to_string);
                let context_window = item
                    .get("context_window")
                    .or_else(|| item.get("context_length"))
                    .and_then(|v| v.as_u64());
                let protocols = item
                    .get("supported_endpoints")
                    .and_then(|v| v.as_array())
                    .map(|endpoints| {
                        endpoints
                            .iter()
                            .filter_map(|e| e.as_str())
                            .filter_map(|e| match e {
                                "/messages" => Some(Protocol::Messages),
                                "/responses" => Some(Protocol::Responses),
                                "/chat/completions" => Some(Protocol::Chat),
                                _ => None,
                            })
                            .collect::<BTreeSet<_>>()
                    });
                Some(ModelInfo {
                    id,
                    display_name,
                    context_window,
                    protocols,
                })
            })
            .collect();
        return Ok((models, false));
    }
    if let Some(items) = body.get("models").and_then(|d| d.as_array()) {
        let models = items
            .iter()
            .filter_map(|item| {
                let id = item
                    .get("name")
                    .and_then(|v| v.as_str())?
                    .strip_prefix("models/")
                    .unwrap_or_else(|| item.get("name").and_then(|v| v.as_str()).unwrap_or(""));
                if id.is_empty() {
                    return None;
                }
                Some(ModelInfo {
                    id: id.to_string(),
                    display_name: item
                        .get("displayName")
                        .and_then(|v| v.as_str())
                        .map(str::to_string),
                    context_window: item.get("inputTokenLimit").and_then(|v| v.as_u64()),
                    protocols: Some([Protocol::Gemini].into()),
                })
            })
            .collect();
        return Ok((models, true));
    }
    Err("models response has neither data nor models array".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_opencode_three_windows() {
        let body = serde_json::json!({
            "usage": {
                "rolling": {"status": "ok", "percent": 12, "resetsAt": "2026-12-13T22:24:06.488Z"},
                "weekly": {"status": "ok", "percent": 34, "resetsAt": "2026-12-14T00:00:00.000Z"},
                "monthly": {"status": "rate-limited", "percent": 100, "resetsAt": "2026-12-14T03:02:08.000Z"}
            }
        });
        let report = parse_opencode_go_usage(&body).unwrap();
        assert_eq!(report.tiers.len(), 3);
        assert_eq!(report.tiers[0].label, "5小时");
        assert_eq!(report.tiers[0].used_percent, Some(12.0));
        assert_eq!(report.tiers[1].used_percent, Some(34.0));
        assert_eq!(report.tiers[2].used_percent, Some(100.0));
        assert!(report.summary().contains("本月 已用 100%"));
    }

    #[test]
    fn parses_command_code_five_hour_weekly_and_monthly() {
        let credits = serde_json::json!({
            "credits": {"monthlyCredits": 2.0, "purchasedCredits": 1.0, "freeCredits": 0.0},
            "windowLimits": {
                "limited": true,
                "fiveHour": {"used": 1.0, "cap": 10.0, "resetAt": 1797194386650_i64},
                "weekly": {"used": 4.0, "cap": 20.0, "resetAt": 1797750052915_i64}
            }
        });
        let subscription = serde_json::json!({
            "data": {"currentPeriodEnd": "2026-12-22T05:49:19.000Z"}
        });
        let summary = serde_json::json!({"totalCost": 7.0});
        let report = parse_command_code_usage(&credits, Some(&subscription), &summary).unwrap();
        assert_eq!(report.tiers.len(), 3);
        assert_eq!(report.tiers[0].label, "5小时");
        assert_eq!(report.tiers[0].used_percent, Some(10.0));
        assert_eq!(report.tiers[1].used_percent, Some(20.0));
        assert_eq!(report.tiers[2].used_percent, Some(70.0));
        assert_eq!(report.tiers[2].used, Some(7.0));
        assert_eq!(report.tiers[2].total, Some(10.0));
    }

    #[test]
    fn parses_r4_today_and_series() {
        let body = serde_json::json!({
            "day": "2026-12-19",
            "refresh_after_ms": 59_570_803,
            "today": {
                "request_count": 2975,
                "charged_usd_total": "0.594461",
                "prompt_tokens_total": 382_821_155,
                "completion_tokens_total": 1_963_149
            },
            "series": [
                {"bucket": "2026-12-18", "charged_usd_total": "0.694420"},
                {"bucket": "2026-12-19", "charged_usd_total": "0.594461"}
            ]
        });
        let report = parse_r4_usage(&body).unwrap();
        assert_eq!(report.tiers.len(), 2);
        assert!(
            report.tiers[0].label.starts_with("今日 $0.5945"),
            "{}",
            report.tiers[0].label
        );
        assert!(report.tiers[0].label.contains("2975 次请求"));
        assert_eq!(report.tiers[1].label, "近2天 $1.29");
        assert!(report.resets_at_ms.is_some());
        let summary = report.summary();
        assert!(summary.contains("今日 $0.5945"), "{summary}");
        assert!(summary.contains("近2天 $1.29"), "{summary}");
    }

    #[test]
    fn r4_probe_only_targets_the_r4_gateway() {
        assert!(r4_base("https://api.r4.codes/v1"));
        assert!(r4_base("https://API.R4.CODES/v1/"));
        assert!(!r4_base("https://api.r4.codes.evil.example/v1"));
        assert!(!r4_base("https://opencode.ai/zen/go"));
    }
}
