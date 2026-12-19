//! The three wire protocols the gateway speaks.

use serde::{Deserialize, Serialize};

/// A wire protocol. Routing never crosses protocols.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    /// Anthropic Messages (`/v1/messages`).
    #[default]
    Messages,
    /// OpenAI Responses (`/v1/responses`).
    Responses,
    /// OpenAI Chat Completions (`/v1/chat/completions`).
    Chat,
    /// Google Gemini native (`/v1beta/models/{model}:generateContent`).
    Gemini,
}

/// How a provider expects its credential.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthStyle {
    /// `authorization: Bearer <key>`.
    Bearer,
    /// `x-api-key: <key>` plus `anthropic-version`.
    XApiKey,
    /// `x-goog-api-key: <key>` (Gemini native).
    XGoogApiKey,
}

impl Protocol {
    pub const ALL: [Self; 4] = [Self::Messages, Self::Responses, Self::Chat, Self::Gemini];

    /// Stable key used in configuration and probe caches.
    pub fn key(self) -> &'static str {
        match self {
            Protocol::Messages => "messages",
            Protocol::Responses => "responses",
            Protocol::Chat => "chat",
            Protocol::Gemini => "gemini",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Protocol::Messages => "Messages",
            Protocol::Responses => "Responses",
            Protocol::Chat => "Chat",
            Protocol::Gemini => "Gemini",
        }
    }

    /// The endpoint suffix under a provider base URL.
    pub fn suffix(self) -> &'static str {
        match self {
            Protocol::Messages => "/messages",
            Protocol::Responses => "/responses",
            Protocol::Chat => "/chat/completions",
            Protocol::Gemini => "/models",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "messages" => Some(Protocol::Messages),
            "responses" => Some(Protocol::Responses),
            "chat" => Some(Protocol::Chat),
            "gemini" => Some(Protocol::Gemini),
            _ => None,
        }
    }

    /// Default credential style when a provider does not override it.
    pub fn auth_style(self) -> AuthStyle {
        match self {
            Protocol::Messages => AuthStyle::XApiKey,
            Protocol::Gemini => AuthStyle::XGoogApiKey,
            _ => AuthStyle::Bearer,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_roundtrip() {
        for p in Protocol::ALL {
            assert_eq!(Protocol::from_key(p.key()), Some(p));
            assert_eq!(Protocol::from_key(p.key()), Some(p));
        }
        assert_eq!(Protocol::from_key("bogus"), None);
        assert_eq!(Protocol::Messages.auth_style(), AuthStyle::XApiKey);
        assert_eq!(Protocol::Chat.auth_style(), AuthStyle::Bearer);
        assert_eq!(Protocol::Gemini.auth_style(), AuthStyle::XGoogApiKey);
    }
}
