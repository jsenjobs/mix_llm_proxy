//! Inbound authentication: only enforced when `server.inbound_token` is set.

use axum::http::HeaderMap;

/// Whether the request may proceed.
pub fn authorized(expected: &str, headers: &HeaderMap) -> bool {
    if expected.is_empty() {
        return true;
    }
    if let Some(value) = headers.get("authorization").and_then(|v| v.to_str().ok())
        && let Some(token) = value.strip_prefix("Bearer ")
        && token == expected
    {
        return true;
    }
    headers
        .get("x-api-key")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|token| token == expected)
        || headers
            .get("x-goog-api-key")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|token| token == expected)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_token_accepts_everything() {
        assert!(authorized("", &HeaderMap::new()));
    }

    #[test]
    fn bearer_and_api_key_both_work() {
        let mut headers = HeaderMap::new();
        headers.insert("authorization", "Bearer secret".parse().unwrap());
        assert!(authorized("secret", &headers));
        assert!(!authorized("other", &headers));
        let mut headers = HeaderMap::new();
        headers.insert("x-api-key", "secret".parse().unwrap());
        assert!(authorized("secret", &headers));
        let mut headers = HeaderMap::new();
        headers.insert("x-goog-api-key", "secret".parse().unwrap());
        assert!(authorized("secret", &headers));
    }
}
