//! Protocol-shaped error bodies.

use axum::Json;
use axum::http::StatusCode;
use serde_json::{Value, json};

use mix_core::protocol::Protocol;

/// An error body in the shape `protocol`'s clients parse.
pub fn protocol_error(
    protocol: Protocol,
    status: StatusCode,
    code: &str,
    message: &str,
) -> (StatusCode, Json<Value>) {
    let body = match protocol {
        Protocol::Messages => json!({
            "type": "error",
            "error": {"type": error_type(code), "message": message, "code": code}
        }),
        Protocol::Responses | Protocol::Chat => json!({
            "error": {"type": error_type(code), "message": message, "code": code}
        }),
        Protocol::Gemini => json!({
            "error": {
                "code": status.as_u16(),
                "message": message,
                "status": gemini_status(code),
            }
        }),
    };
    (status, Json(body))
}

fn gemini_status(code: &str) -> &'static str {
    match code {
        "invalid_model" => "INVALID_ARGUMENT",
        "auth" => "UNAUTHENTICATED",
        "overloaded" => "RESOURCE_EXHAUSTED",
        "wrong_protocol" | "harness_not_found" => "NOT_FOUND",
        _ => "INTERNAL",
    }
}

fn error_type(code: &str) -> &'static str {
    match code {
        "invalid_model" => "invalid_request_error",
        "auth" => "authentication_error",
        "overloaded" => "overloaded_error",
        _ => "api_error",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_errors_are_wrapped_in_type_error() {
        let (status, Json(body)) = protocol_error(
            Protocol::Messages,
            StatusCode::BAD_REQUEST,
            "invalid_model",
            "nope",
        );
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["type"], "error");
        assert_eq!(body["error"]["code"], "invalid_model");
        let (_, Json(body)) = protocol_error(
            Protocol::Chat,
            StatusCode::BAD_REQUEST,
            "invalid_model",
            "nope",
        );
        assert_eq!(body["error"]["code"], "invalid_model");
        assert!(body.get("type").is_none());
    }
}
