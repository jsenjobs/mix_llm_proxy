//! SSE framing, event classification and usage extraction.

use serde_json::Value;

use crate::protocol::Protocol;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SseClass {
    /// A content-bearing event: receiving one commits the response.
    Content,
    /// Metadata (start/stop/usage-only/[DONE]).
    Meta,
    /// An upstream error event.
    Error(String),
    /// Nothing that matters to the gateway.
    Ignore,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub cache_read_tokens: Option<i64>,
    pub cache_creation_tokens: Option<i64>,
    pub reasoning_tokens: Option<i64>,
}

impl Usage {
    pub fn merge(&mut self, other: Usage) {
        merge(&mut self.input_tokens, other.input_tokens);
        merge(&mut self.output_tokens, other.output_tokens);
        merge(&mut self.cache_read_tokens, other.cache_read_tokens);
        merge(&mut self.cache_creation_tokens, other.cache_creation_tokens);
        merge(&mut self.reasoning_tokens, other.reasoning_tokens);
    }

    pub fn is_empty(&self) -> bool {
        self.input_tokens.is_none()
            && self.output_tokens.is_none()
            && self.cache_read_tokens.is_none()
            && self.cache_creation_tokens.is_none()
            && self.reasoning_tokens.is_none()
    }
}

fn merge(slot: &mut Option<i64>, value: Option<i64>) {
    if let Some(value) = value {
        *slot = Some(value);
    }
}

/// Classify one SSE event of `protocol`.
pub fn classify(protocol: Protocol, event: Option<&str>, data: &str) -> SseClass {
    match protocol {
        Protocol::Messages => classify_messages(event, data),
        Protocol::Responses => classify_responses(event, data),
        Protocol::Chat => classify_chat(data),
        Protocol::Gemini => classify_gemini(data),
    }
}

fn classify_messages(event: Option<&str>, data: &str) -> SseClass {
    match event {
        Some("error") => SseClass::Error(
            extract_error_message(Protocol::Messages, &parse(data))
                .unwrap_or_else(|| "upstream error".into()),
        ),
        Some("content_block_delta") => {
            let json = parse(data);
            let kind = json
                .get("delta")
                .and_then(|d| d.get("type"))
                .and_then(Value::as_str)
                .unwrap_or("");
            match kind {
                "text_delta" | "thinking_delta" | "input_json_delta" => SseClass::Content,
                _ => SseClass::Ignore,
            }
        }
        Some("content_block_start") => SseClass::Meta,
        Some("message_start" | "message_delta" | "message_stop" | "ping") => SseClass::Meta,
        _ => SseClass::Ignore,
    }
}

fn classify_responses(event: Option<&str>, data: &str) -> SseClass {
    match event {
        Some(
            "response.output_text.delta"
            | "response.function_call_arguments.delta"
            | "response.reasoning_summary_text.delta"
            | "response.reasoning_text.delta",
        ) => SseClass::Content,
        Some("response.failed" | "error") => SseClass::Error(
            extract_error_message(Protocol::Responses, &parse(data))
                .unwrap_or_else(|| "upstream error".into()),
        ),
        Some(
            "response.completed"
            | "response.created"
            | "response.in_progress"
            | "response.output_item.added",
        ) => SseClass::Meta,
        _ => SseClass::Ignore,
    }
}

fn classify_chat(data: &str) -> SseClass {
    if data.trim() == "[DONE]" {
        return SseClass::Meta;
    }
    let json = parse(data);
    if json.get("error").is_some_and(|e| !e.is_null()) {
        return SseClass::Error(
            extract_error_message(Protocol::Chat, &json).unwrap_or_else(|| "upstream error".into()),
        );
    }
    if let Some(delta) = json
        .get("choices")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("delta"))
    {
        for key in ["content", "reasoning_content", "reasoning", "tool_calls"] {
            if let Some(value) = delta.get(key)
                && !value.is_null()
                && value.as_str() != Some("")
            {
                return SseClass::Content;
            }
        }
    }
    SseClass::Meta
}

fn classify_gemini(data: &str) -> SseClass {
    if data.trim() == "[DONE]" {
        return SseClass::Meta;
    }
    let json = parse(data);
    if json.get("error").is_some_and(|error| !error.is_null()) {
        return SseClass::Error(
            extract_error_message(Protocol::Gemini, &json)
                .unwrap_or_else(|| "upstream error".into()),
        );
    }
    if let Some(candidates) = json.get("candidates").and_then(Value::as_array) {
        for candidate in candidates {
            if let Some(parts) = candidate
                .get("content")
                .and_then(|content| content.get("parts"))
                .and_then(Value::as_array)
                && parts.iter().any(|part| {
                    [
                        "text",
                        "functionCall",
                        "executableCode",
                        "codeExecutionResult",
                    ]
                    .iter()
                    .any(|key| {
                        part.get(*key)
                            .is_some_and(|value| !value.is_null() && value.as_str() != Some(""))
                    })
                })
            {
                return SseClass::Content;
            }
        }
        return SseClass::Meta;
    }
    if json.get("usageMetadata").is_some() {
        SseClass::Meta
    } else {
        SseClass::Ignore
    }
}

/// True when this SSE event cleanly terminates the protocol's stream.
pub fn is_terminal(protocol: Protocol, event: Option<&str>, data: &str) -> bool {
    match protocol {
        Protocol::Messages => event == Some("message_stop"),
        Protocol::Responses => matches!(event, Some("response.completed" | "response.incomplete")),
        Protocol::Chat => {
            if data.trim() == "[DONE]" {
                return true;
            }
            parse(data)
                .get("choices")
                .and_then(|choices| choices.get(0))
                .and_then(|choice| choice.get("finish_reason"))
                .is_some_and(|reason| !reason.is_null())
        }
        Protocol::Gemini => parse(data)
            .get("candidates")
            .and_then(Value::as_array)
            .is_some_and(|candidates| {
                candidates
                    .iter()
                    .any(|candidate| candidate.get("finishReason").is_some_and(|v| !v.is_null()))
            }),
    }
}

fn parse(data: &str) -> Value {
    serde_json::from_str(data).unwrap_or(Value::Null)
}

/// Pull a human-readable error message out of a JSON error body.
pub fn extract_error_message(protocol: Protocol, json: &Value) -> Option<String> {
    let error = json.get("error").or_else(|| {
        // Responses/Chat sometimes carry the error at the top level of `response`.
        json.get("response").and_then(|r| r.get("error"))
    });
    match error {
        Some(Value::String(text)) => Some(text.clone()),
        Some(Value::Object(map)) => map
            .get("message")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| map.get("type").and_then(Value::as_str).map(str::to_string)),
        Some(Value::Null) | None => json
            .get("message")
            .and_then(Value::as_str)
            .map(str::to_string),
        _ => {
            let _ = protocol;
            None
        }
    }
}

/// Usage carried by one SSE JSON payload or a non-streaming response body.
pub fn extract_usage(protocol: Protocol, json: &Value) -> Option<Usage> {
    let usage = match protocol {
        Protocol::Messages => json
            .get("message")
            .and_then(|m| m.get("usage"))
            .or_else(|| json.get("usage"))?,
        Protocol::Responses => json
            .get("response")
            .and_then(|r| r.get("usage"))
            .or_else(|| json.get("usage"))?,
        Protocol::Chat => json.get("usage")?,
        Protocol::Gemini => json.get("usageMetadata")?,
    };
    if usage.is_null() {
        return None;
    }
    let mut result = Usage {
        input_tokens: field(
            usage,
            &["input_tokens", "prompt_tokens", "promptTokenCount"],
        ),
        output_tokens: field(
            usage,
            &["output_tokens", "completion_tokens", "candidatesTokenCount"],
        ),
        cache_read_tokens: field(usage, &["cache_read_input_tokens"]),
        cache_creation_tokens: usage
            .get("cache_creation_input_tokens")
            .and_then(Value::as_i64),
        reasoning_tokens: field(usage, &["reasoning_output_tokens", "thoughtsTokenCount"]),
    };
    if protocol == Protocol::Gemini {
        result.cache_read_tokens = field(usage, &["cachedContentTokenCount"]);
    }
    if let Some(details) = usage.get("prompt_tokens_details")
        && let Some(cached) = details.get("cached_tokens").and_then(Value::as_i64)
    {
        result.cache_read_tokens = Some(cached);
    }
    if let Some(details) = usage.get("input_tokens_details")
        && let Some(cached) = details.get("cached_tokens").and_then(Value::as_i64)
    {
        result.cache_read_tokens = Some(cached);
    }
    for details in [
        usage.get("completion_tokens_details"),
        usage.get("output_tokens_details"),
    ]
    .into_iter()
    .flatten()
    {
        if let Some(reasoning) = details.get("reasoning_tokens").and_then(Value::as_i64) {
            result.reasoning_tokens = Some(reasoning);
        }
    }
    Some(result)
}

fn field(value: &Value, names: &[&str]) -> Option<i64> {
    names
        .iter()
        .find_map(|name| value.get(*name).and_then(Value::as_i64))
}

/// Splits a byte stream into SSE events on blank lines, tolerating `\r\n`.
#[derive(Default)]
pub struct SseSplitter {
    buffer: Vec<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SseEvent {
    pub event: Option<String>,
    pub data: String,
}

impl SseSplitter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed bytes; returns every complete event they closed.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<SseEvent> {
        self.push_with_offsets(bytes)
            .into_iter()
            .map(|(event, _)| event)
            .collect()
    }

    /// Like [`SseSplitter::push`], and for each event the offset in `bytes`
    /// just past the event's terminating blank line (the caller's stream
    /// position after that event), so bytes past a chosen event can be kept.
    pub fn push_with_offsets(&mut self, bytes: &[u8]) -> Vec<(SseEvent, usize)> {
        let base = self.buffer.len(); // offset of `bytes` inside the buffer
        self.buffer.extend_from_slice(bytes);
        let mut events = Vec::new();
        let mut cursor = 0usize; // start of the next event in the buffer
        while let Some(relative) = find_event_end(&self.buffer[cursor..]) {
            let end = cursor + relative.0;
            let delim = relative.1;
            let raw = &self.buffer[cursor..end];
            let text = String::from_utf8_lossy(raw).to_string();
            events.push((parse_event(&text), end + delim));
            cursor = end + delim;
        }
        // Everything consumed has already been reported; keep the rest.
        self.buffer.drain(..cursor);
        // Offsets reported are relative to the buffer; map them to `bytes`.
        events
            .into_iter()
            .map(|(event, offset)| {
                let in_bytes = offset as isize - base as isize;
                (event, in_bytes.max(0) as usize)
            })
            .collect()
    }
}

fn find_event_end(buffer: &[u8]) -> Option<(usize, usize)> {
    let mut index = 0;
    while index < buffer.len() {
        if buffer[index] == b'\n' {
            if buffer.get(index + 1) == Some(&b'\n') {
                return Some((index, 2));
            }
            if buffer.get(index + 1) == Some(&b'\r') && buffer.get(index + 2) == Some(&b'\n') {
                return Some((index, 3));
            }
        }
        index += 1;
    }
    None
}

fn parse_event(text: &str) -> SseEvent {
    let mut event = None;
    let mut data = String::new();
    for line in text.lines() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if let Some(rest) = line.strip_prefix("event:") {
            event = Some(rest.trim_start().to_string());
        } else if let Some(rest) = line.strip_prefix("data:") {
            if !data.is_empty() {
                data.push('\n');
            }
            data.push_str(rest.strip_prefix(' ').unwrap_or(rest));
        }
    }
    SseEvent { event, data }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_classification() {
        assert_eq!(
            classify(
                Protocol::Messages,
                Some("content_block_delta"),
                r#"{"delta":{"type":"text_delta","text":"hi"}}"#
            ),
            SseClass::Content
        );
        assert_eq!(
            classify(
                Protocol::Messages,
                Some("content_block_delta"),
                r#"{"delta":{"type":"thinking_delta"}}"#
            ),
            SseClass::Content
        );
        assert_eq!(
            classify(
                Protocol::Messages,
                Some("error"),
                r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#
            ),
            SseClass::Error("Overloaded".into())
        );
        assert_eq!(
            classify(Protocol::Messages, Some("message_start"), "{}"),
            SseClass::Meta
        );
    }

    #[test]
    fn responses_classification() {
        assert_eq!(
            classify(
                Protocol::Responses,
                Some("response.output_text.delta"),
                r#"{"delta":"hi"}"#
            ),
            SseClass::Content
        );
        assert_eq!(
            classify(
                Protocol::Responses,
                Some("response.failed"),
                r#"{"response":{"error":{"message":"boom"}}}"#
            ),
            SseClass::Error("boom".into())
        );
        assert_eq!(
            classify(Protocol::Responses, Some("response.completed"), "{}"),
            SseClass::Meta
        );
    }

    #[test]
    fn chat_classification() {
        assert_eq!(
            classify(
                Protocol::Chat,
                None,
                r#"{"choices":[{"delta":{"content":"hi"}}]}"#
            ),
            SseClass::Content
        );
        assert_eq!(classify(Protocol::Chat, None, "[DONE]"), SseClass::Meta);
        assert_eq!(
            classify(Protocol::Chat, None, r#"{"error":{"message":"nope"}}"#),
            SseClass::Error("nope".into())
        );
        assert_eq!(
            classify(
                Protocol::Gemini,
                None,
                r#"{"candidates":[{"content":{"parts":[{"text":"hi"}]}}]}"#
            ),
            SseClass::Content
        );
        assert_eq!(
            classify(
                Protocol::Gemini,
                None,
                r#"{"candidates":[{"content":{"parts":[]},"finishReason":"STOP"}],"usageMetadata":{"candidatesTokenCount":1}}"#
            ),
            SseClass::Meta
        );
        assert_eq!(
            classify(Protocol::Gemini, None, r#"{"error":{"message":"nope"}}"#),
            SseClass::Error("nope".into())
        );
    }

    #[test]
    fn usage_extraction_all_protocols() {
        let messages = parse(
            r#"{"message":{"usage":{"input_tokens":10,"output_tokens":2,"cache_read_input_tokens":7}}}"#,
        );
        let usage = extract_usage(Protocol::Messages, &messages).unwrap();
        assert_eq!(usage.input_tokens, Some(10));
        assert_eq!(usage.cache_read_tokens, Some(7));
        let responses = parse(
            r#"{"response":{"usage":{"input_tokens":11,"output_tokens":3,"input_tokens_details":{"cached_tokens":8},"output_tokens_details":{"reasoning_tokens":2}}}}"#,
        );
        let usage = extract_usage(Protocol::Responses, &responses).unwrap();
        assert_eq!(usage.input_tokens, Some(11));
        assert_eq!(usage.cache_read_tokens, Some(8));
        assert_eq!(usage.reasoning_tokens, Some(2));
        let chat = parse(
            r#"{"usage":{"prompt_tokens":12,"completion_tokens":4,"prompt_tokens_details":{"cached_tokens":9},"completion_tokens_details":{"reasoning_tokens":3}}}"#,
        );
        let usage = extract_usage(Protocol::Chat, &chat).unwrap();
        assert_eq!(usage.input_tokens, Some(12));
        assert_eq!(usage.output_tokens, Some(4));
        assert_eq!(usage.cache_read_tokens, Some(9));
        assert_eq!(usage.reasoning_tokens, Some(3));
        let gemini = parse(
            r#"{"usageMetadata":{"promptTokenCount":13,"candidatesTokenCount":5,"cachedContentTokenCount":7,"thoughtsTokenCount":2}}"#,
        );
        let usage = extract_usage(Protocol::Gemini, &gemini).unwrap();
        assert_eq!(usage.input_tokens, Some(13));
        assert_eq!(usage.output_tokens, Some(5));
        assert_eq!(usage.cache_read_tokens, Some(7));
        assert_eq!(usage.reasoning_tokens, Some(2));
    }

    #[test]
    fn splitter_handles_fragments_and_crlf() {
        let mut splitter = SseSplitter::new();
        assert!(splitter.push(b"event: a\nda").is_empty());
        let events = splitter.push(b"ta: 1\n\n");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event.as_deref(), Some("a"));
        assert_eq!(events[0].data, "1");
        let events = splitter.push(b"data: x\r\n\r\n");
        assert_eq!(events[0].data, "x");
        assert_eq!(events[0].event, None);
    }

    #[test]
    fn usage_from_non_json_is_none() {
        assert!(extract_usage(Protocol::Chat, &Value::Null).is_none());
        assert!(extract_usage(Protocol::Messages, &parse("<html>")).is_none());
    }
}
