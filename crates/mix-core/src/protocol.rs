//! The three wire protocols the gateway speaks.

use serde::{Deserialize, Serialize};

/// A wire protocol. Routing never crosses protocols.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    /// Anthropic Messages (`/v1/messages`).
    #[default]
    Messages,
    /// OpenAI Responses (`/v1/responses`).
    Responses,
    /// OpenAI Chat Completions (`/v1/chat/completions`).
    Chat,
}

/// How a provider expects its credential.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthStyle {
    /// `authorization: Bearer <key>`.
    Bearer,
    /// `x-api-key: <key>` plus `anthropic-version`.
    XApiKey,
}

impl Protocol {
    /// Stable key used in configuration and probe caches.
    pub fn key(self) -> &'static str {
        match self {
            Protocol::Messages => "messages",
            Protocol::Responses => "responses",
            Protocol::Chat => "chat",
        }
    }

    /// The endpoint suffix under a provider base URL.
    pub fn suffix(self) -> &'static str {
        match self {
            Protocol::Messages => "/messages",
            Protocol::Responses => "/responses",
            Protocol::Chat => "/chat/completions",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "messages" => Some(Protocol::Messages),
            "responses" => Some(Protocol::Responses),
            "chat" => Some(Protocol::Chat),
            _ => None,
        }
    }

    /// The protocol an inbound request path names, e.g. `/v1/messages`.
    pub fn from_request_path(path: &str) -> Option<Self> {
        let path = path.trim_end_matches('/');
        match path {
            "/v1/messages" => Some(Protocol::Messages),
            "/v1/responses" => Some(Protocol::Responses),
            "/v1/chat/completions" => Some(Protocol::Chat),
            _ => None,
        }
    }

    /// Default credential style when a provider does not override it.
    pub fn auth_style(self) -> AuthStyle {
        match self {
            Protocol::Messages => AuthStyle::XApiKey,
            _ => AuthStyle::Bearer,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_roundtrip() {
        for p in [Protocol::Messages, Protocol::Responses, Protocol::Chat] {
            assert_eq!(Protocol::from_key(p.key()), Some(p));
            assert_eq!(
                Protocol::from_request_path(&format!("/v1{}", p.suffix())),
                Some(p)
            );
        }
        assert_eq!(Protocol::from_key("bogus"), None);
        assert_eq!(Protocol::from_request_path("/v1/bogus"), None);
        assert_eq!(Protocol::Messages.auth_style(), AuthStyle::XApiKey);
        assert_eq!(Protocol::Chat.auth_style(), AuthStyle::Bearer);
    }
}
