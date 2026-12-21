//! Header rewriting: keep what the upstream needs, drop what would break it.

use axum::http::{HeaderMap, HeaderName, HeaderValue};

use mix_core::config::Provider;
use mix_core::probe::auth_headers;
use mix_core::protocol::Protocol;

/// Headers that describe the inbound connection, not the request.
const DROP: &[&str] = &[
    "host",
    "content-length",
    "authorization",
    "x-api-key",
    "x-goog-api-key",
    "connection",
    "transfer-encoding",
    "accept-encoding",
];

pub fn outbound_headers(
    provider: &Provider,
    protocol: Protocol,
    inbound: &HeaderMap,
    accept_encoding: &str,
) -> HeaderMap {
    let mut out = HeaderMap::new();
    for (name, value) in inbound {
        let name_str = name.as_str();
        if DROP.contains(&name_str) || name_str.starts_with("accept") {
            continue;
        }
        out.append(name.clone(), value.clone());
    }
    // Keep compression on for streaming efficiency; reqwest decodes it transparently.
    if let Ok(value) = HeaderValue::from_str(accept_encoding) {
        out.insert("accept-encoding", value);
    }
    let user_agent = inbound
        .get("user-agent")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
        .unwrap_or_else(|| "mix-llm-proxy".to_string());
    if let Ok(value) = HeaderValue::from_str(&format!(
        "{user_agent} mix-llm-proxy/{}",
        env!("CARGO_PKG_VERSION")
    )) {
        out.insert("user-agent", value);
    } else {
        out.remove("user-agent");
    }
    if !out.contains_key("content-type") {
        out.insert("content-type", HeaderValue::from_static("application/json"));
    }
    for (name, value) in auth_headers(provider, protocol) {
        if let Ok(value) = HeaderValue::from_str(&value) {
            out.insert(HeaderName::from_static(name), value);
        }
    }
    // Provider-specific overrides are applied last so they replace any header
    // already derived from the inbound request or auth style.
    for (name, value) in &provider.headers {
        if let (Ok(name), Ok(value)) = (
            HeaderName::from_bytes(name.as_bytes()),
            HeaderValue::from_str(value),
        ) {
            out.insert(name, value);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drops_hop_headers_and_keeps_vendor_headers() {
        let mut inbound = HeaderMap::new();
        inbound.insert("host", "127.0.0.1:15722".parse().unwrap());
        inbound.insert("content-length", "999".parse().unwrap());
        inbound.insert("authorization", "Bearer client".parse().unwrap());
        inbound.insert("anthropic-beta", "context-1m".parse().unwrap());
        inbound.insert("x-opencode-session", "s1".parse().unwrap());
        inbound.insert("user-agent", "codex/1.0".parse().unwrap());
        let provider = Provider {
            api_key: "sk-up".into(),
            ..Provider::default()
        };
        let out = outbound_headers(&provider, Protocol::Messages, &inbound, "identity");
        assert!(out.get("host").is_none());
        assert!(out.get("content-length").is_none());
        assert_eq!(out.get("anthropic-beta").unwrap(), "context-1m");
        assert_eq!(out.get("x-opencode-session").unwrap(), "s1");
        // The inbound credential is replaced with the provider's.
        assert_eq!(out.get("x-api-key").unwrap(), "sk-up");
        assert!(out.get("authorization").is_none());
        assert!(
            out.get("user-agent")
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("codex/1.0 mix-llm-proxy/")
        );
    }

    #[test]
    fn custom_provider_headers_override_forwarded_and_auth_headers() {
        let mut inbound = HeaderMap::new();
        inbound.insert("x-opencode-session", "s1".parse().unwrap());
        inbound.insert("user-agent", "codex/1.0".parse().unwrap());
        let mut provider = Provider {
            api_key: "sk-up".into(),
            ..Provider::default()
        };
        provider
            .headers
            .insert("x-api-key".into(), "override-key".into());
        provider.headers.insert("X-Custom".into(), "custom".into());
        provider
            .headers
            .insert("user-agent".into(), "custom-ua".into());
        provider
            .headers
            .insert("x-opencode-session".into(), "override".into());
        let out = outbound_headers(&provider, Protocol::Messages, &inbound, "identity");
        assert_eq!(out.get("x-api-key").unwrap(), "override-key");
        assert_eq!(out.get("x-custom").unwrap(), "custom");
        assert_eq!(out.get("user-agent").unwrap(), "custom-ua");
        assert_eq!(out.get("x-opencode-session").unwrap(), "override");
    }
}
