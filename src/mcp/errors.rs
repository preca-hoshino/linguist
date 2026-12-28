//! Error sanitization, request correlation, and transport classification helpers.

use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;

/// Monotonic counter used to build short request correlation IDs.
static NEXT_REQUEST_ID: AtomicU64 = AtomicU64::new(1);

/// Returns a short correlation identifier for one MCP tool call.
pub(super) fn request_id() -> String {
    let sequence = NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed);
    format!("mcp-{sequence:06}")
}

/// Sanitizes free-form diagnostic text before exposing it to a model.
///
/// Removes common secret shapes and bounds the text length while keeping the actionable
/// beginning intact.
pub(super) fn sanitize_diagnostic(text: &str, max_chars: usize) -> String {
    let mut scrubbed = String::with_capacity(text.len().min(max_chars.saturating_mul(2)));
    for (index, line) in text.lines().take(32).enumerate() {
        if index > 0 {
            scrubbed.push('\n');
        }
        scrubbed.push_str(&redact_secrets_in_line(line));
    }
    let limit = max_chars.max(8);
    let mut chars = scrubbed.chars();
    let mut truncated = chars
        .by_ref()
        .take(limit.saturating_sub(1))
        .collect::<String>();
    if chars.next().is_some() {
        truncated.push('…');
    }
    truncated
}

/// Redacts common credential shapes from one line of diagnostic text.
fn redact_secrets_in_line(line: &str) -> String {
    let mut text = line.to_string();
    text = redact_prefix_tokens(&text, "Bearer ", char::is_whitespace);
    for key in [
        "\"apiKey\":\"",
        "\"apiKey\": \"",
        "\"api_key\":\"",
        "\"token\":\"",
        "\"token\": \"",
        "\"password\":\"",
        "\"password\": \"",
        "\"authorization\":\"",
        "\"authorization\": \"",
        "'apiKey':'",
        "'token':'",
    ] {
        text = redact_json_value(&text, key);
    }
    text
}

/// Replaces the token following `prefix` up to a stopping character.
fn redact_prefix_tokens(line: &str, prefix: &str, stop: impl Fn(char) -> bool) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(index) = rest.find(prefix) {
        let split = index + prefix.len();
        out.push_str(&rest[..split]);
        let tail = &rest[split..];
        let end = tail
            .char_indices()
            .find(|(_, ch)| stop(*ch) || matches!(ch, '"' | '\'' | ',' | '}' | ')'))
            .map_or(tail.len(), |(idx, _)| idx);
        if end > 0 {
            out.push_str("[REDACTED]");
        }
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

/// Replaces the quoted value immediately after a JSON-like key prefix.
fn redact_json_value(text: &str, key_with_open: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(index) = rest.find(key_with_open) {
        let split = index + key_with_open.len();
        out.push_str(&rest[..split]);
        let tail = &rest[split..];
        let end = tail.find('"').unwrap_or(tail.len());
        if end > 0 {
            out.push_str("[REDACTED]");
        }
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

/// Recursively redacts secret-looking values in a response/error body.
pub(super) fn sanitize_json_value(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, child) in map.iter_mut() {
                let lower = key.to_ascii_lowercase();
                let sensitive = lower.contains("apikey")
                    || lower.contains("api_key")
                    || lower.contains("authorization")
                    || lower.contains("password")
                    || lower.contains("secret")
                    || (lower.contains("token")
                        && !lower.contains("tokens")
                        && !lower.contains("tokenCount"));
                if sensitive && child.is_string() {
                    *child = Value::String("[REDACTED]".to_string());
                } else {
                    sanitize_json_value(child);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                sanitize_json_value(item);
            }
        }
        Value::String(text) => {
            *text = redact_secrets_in_line(text);
        }
        _ => {}
    }
}

/// Classifies an HTTP-equivalent status into a stable error code and retryability.
pub(super) fn classify_http_status(status: u16) -> (&'static str, bool) {
    match status {
        400 | 422 => ("invalid_arguments", false),
        401 => ("unauthorized", false),
        403 => ("forbidden", false),
        404 => ("not_found", false),
        408 | 425 | 429 => ("retryable_error", true),
        409 => ("conflict", false),
        413 => ("result_too_large", false),
        502 | 504 | 525 => ("transport_unavailable", true),
        500..=599 => ("operation_failed", true),
        _ => ("operation_failed", false),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::{classify_http_status, request_id, sanitize_diagnostic, sanitize_json_value};
    use serde_json::json;

    #[test]
    fn diagnostics_redact_tokens_and_apikeys() {
        let text = r#"failed Authorization: Bearer abc.def {"apiKey":"sk-secret12345678"} end"#;
        let sanitized = sanitize_diagnostic(text, 500);
        assert!(!sanitized.contains("abc.def"));
        assert!(!sanitized.contains("sk-secret12345678"));
        assert!(sanitized.contains("REDACTED"));
    }

    #[test]
    fn json_sanitization_redacts_secret_keys_recursively() {
        let mut value = json!({
            "apiKey": "sk-1234567890",
            "nested": [{"token": "secret-token"}, {"hasApiKey": true, "name": "ok"}]
        });
        sanitize_json_value(&mut value);
        assert_eq!(value["apiKey"], "[REDACTED]");
        assert_eq!(value["nested"][0]["token"], "[REDACTED]");
        assert_eq!(value["nested"][1]["hasApiKey"], true);
    }

    #[test]
    fn transport_and_retry_statuses_are_classified() {
        assert_eq!(classify_http_status(525), ("transport_unavailable", true));
        assert_eq!(classify_http_status(503), ("operation_failed", true));
        assert_eq!(classify_http_status(400), ("invalid_arguments", false));
        assert_eq!(classify_http_status(429), ("retryable_error", true));
    }

    #[test]
    fn request_ids_are_unique() {
        assert_ne!(request_id(), request_id());
    }
}
