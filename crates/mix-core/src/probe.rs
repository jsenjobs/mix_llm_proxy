//! Provider capability probing: which protocols it serves and which models it offers.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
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
}

/// A reusable, disposable cache of probe reports (`capabilities.json`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeCache(pub BTreeMap<String, ProbeReport>);

impl ProbeCache {
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path, text);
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
