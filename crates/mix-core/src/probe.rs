//! Provider capability probing: which protocols it serves and which models it offers.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::config::Provider;
use crate::protocol::Protocol;

const PROBE_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelInfo {
    pub id: String,
    pub display_name: Option<String>,
    pub context_window: Option<u64>,
    /// Protocols the provider says this model serves, when it declares them.
    pub protocols: Option<BTreeSet<Protocol>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeReport {
    pub protocols: BTreeSet<Protocol>,
    pub models: Vec<ModelInfo>,
    pub models_error: Option<String>,
    /// Usage/limits the provider exposes, when it has a usage endpoint.
    pub usage: Option<UsageReport>,
}

/// A provider's own usage/limits reading, normalized.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageReport {
    /// One line per window the provider reports (e.g. "rolling 0% (resets …)").
    pub lines: Vec<String>,
    /// When the provider says the earliest window resets (unix ms).
    pub resets_at_ms: Option<i64>,
}

/// Paths providers are known to expose usage on; first answer wins.
const USAGE_PATHS: &[&str] = &["/usage", "/v1/usage", "/limits"];

/// Probe a provider's usage endpoint, if it has one.
pub async fn probe_usage(p: &Provider, client: &reqwest::Client) -> Option<UsageReport> {
    for path in USAGE_PATHS {
        let url = format!("{}{path}", provider_base(p, Protocol::Chat));
        let mut request = client.get(&url).timeout(PROBE_TIMEOUT);
        for (name, value) in auth_headers(p, Protocol::Messages) {
            request = request.header(name, value);
        }
        for (name, value) in auth_headers(p, Protocol::Chat) {
            request = request.header(name, value);
        }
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
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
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
    pub fn store(
        &self,
        connection: &rusqlite::Connection,
        provider: &str,
    ) {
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
    }
}

/// Probe `p`: an empty POST per protocol (404 = unsupported) and `GET /models`.
pub async fn probe_provider(p: &Provider, client: &reqwest::Client) -> ProbeReport {
    let mut report = ProbeReport::default();
    for protocol in [Protocol::Messages, Protocol::Responses, Protocol::Chat] {
        let url = format!("{}{}", provider_base(p, protocol), protocol.suffix());
        let mut request = client
            .post(&url)
            .timeout(PROBE_TIMEOUT)
            .header("content-type", "application/json")
            .body("{}");
        for (name, value) in auth_headers(p, protocol) {
            request = request.header(name, value);
        }
        match request.send().await {
            Ok(response) if response.status() != reqwest::StatusCode::NOT_FOUND => {
                report.protocols.insert(protocol);
            }
            _ => {}
        }
    }
    match fetch_models(p, client).await {
        Ok(models) => report.models = models,
        Err(error) => report.models_error = Some(error),
    }
    report.usage = probe_usage(p, client).await;
    report
}

async fn fetch_models(p: &Provider, client: &reqwest::Client) -> Result<Vec<ModelInfo>, String> {
    let protocol = Protocol::Chat;
    let url = format!("{}/models", provider_base(p, protocol));
    let mut request = client.get(&url).timeout(PROBE_TIMEOUT);
    for (name, value) in auth_headers(p, Protocol::Messages) {
        request = request.header(name, value);
    }
    for (name, value) in auth_headers(p, protocol) {
        request = request.header(name, value);
    }
    let response = request.send().await.map_err(|e| e.to_string())?;
    if !response.status().is_success() {
        return Err(format!("models endpoint returned {}", response.status()));
    }
    let body: serde_json::Value = response.json().await.map_err(|e| e.to_string())?;
    let items = body
        .get("data")
        .and_then(|d| d.as_array())
        .ok_or_else(|| "models response has no data array".to_string())?;
    Ok(items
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
        .collect())
}
