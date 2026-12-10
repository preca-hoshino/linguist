//! Bounded MCP output serialization, compatibility envelope and truncation.

use serde_json::{Value, json};

use crate::mcp::sandbox::SandboxOutput;

/// Maximum serialized logical result size for one typed `op` invocation.
pub(super) const MAX_TYPED_RESULT_BYTES: usize = 8 * 1024;
/// Maximum encoded MCP result, including text and structured-content copies.
pub(super) const MAX_TOOL_RESULT_BYTES: usize = 64 * 1024;

/// Returns a compact standards-compliant error when JSON serialization exceeds its byte budget.
pub(super) fn result_too_large_envelope() -> String {
    "{\"ok\":false,\"error\":{\"code\":\"result_too_large\",\"message\":\"Result exceeded the configured byte budget; reduce the query scope.\",\"retryable\":false}}".to_string()
}

/// Serializes one JSON value while preventing an unbounded temporary string allocation.
pub(super) fn bounded_json_text(value: &Value, max_bytes: usize) -> Option<String> {
    use std::io::Write;

    struct LimitedBuffer {
        bytes: Vec<u8>,
        max_bytes: usize,
    }

    impl Write for LimitedBuffer {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if self.bytes.len().saturating_add(bytes.len()) > self.max_bytes {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::WriteZero,
                    "JSON output byte budget exceeded",
                ));
            }
            self.bytes.extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let mut buffer = LimitedBuffer {
        bytes: Vec::with_capacity(max_bytes.min(8 * 1024)),
        max_bytes,
    };
    serde_json::to_writer(&mut buffer, value).ok()?;
    String::from_utf8(buffer.bytes).ok()
}

/// Builds compatible text and structured MCP content within the total serialized result budget.
pub(super) fn tool_result(text: &str, is_error: bool, max_bytes: usize) -> Value {
    let structured = serde_json::from_str::<Value>(text)
        .unwrap_or_else(|_| json!({ "ok": false, "error": { "code": "invalid_result" } }));
    let result = json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": structured,
        "isError": is_error
    });
    if serde_json::to_vec(&result).is_ok_and(|serialized| serialized.len() <= max_bytes) {
        return result;
    }

    let preview_chars = (max_bytes / 3).max(500);
    let preview_bytes = (max_bytes / 3).max(1024);
    let (reduced, _) = truncate_text_with_budget(text, preview_chars, preview_bytes);
    let structured = serde_json::from_str::<Value>(&reduced)
        .unwrap_or_else(|_| json!({ "ok": false, "error": { "code": "result_too_large" } }));
    let reduced_result = json!({
        "content": [{ "type": "text", "text": reduced }],
        "structuredContent": structured,
        "isError": true
    });
    if serde_json::to_vec(&reduced_result).is_ok_and(|serialized| serialized.len() <= max_bytes) {
        reduced_result
    } else {
        let fallback = result_too_large_envelope();
        let structured = serde_json::from_str::<Value>(&fallback).unwrap_or(Value::Null);
        json!({
            "content": [{ "type": "text", "text": fallback }],
            "structuredContent": structured,
            "isError": true
        })
    }
}

/// Formats sandbox output as a compact success envelope with bounded text and structured output.
pub(super) fn format_output(output: SandboxOutput, max_chars: usize) -> (String, bool) {
    let payload = if output.logs.is_empty() && output.truncated_logs == 0 {
        output.value
    } else {
        let mut obj = json!({
            "result": output.value,
            "logs": output.logs,
        });
        if output.truncated_logs > 0 {
            obj["truncatedLogs"] = json!(output.truncated_logs);
        }
        obj
    };

    let envelope = json!({ "ok": true, "data": payload });
    let Some(raw) = bounded_json_text(&envelope, 64 * 1024) else {
        return (result_too_large_envelope(), true);
    };
    truncate_text_with_budget(&raw, max_chars, 64 * 1024)
}

/// Enforces character and UTF-8 byte limits without returning malformed JSON.
pub(super) fn truncate_text_with_budget(
    text: &str,
    max_chars: usize,
    max_bytes: usize,
) -> (String, bool) {
    let limit = max_chars.max(500);
    let byte_limit = max_bytes.max(1024);
    let total_chars = text.chars().count();
    if total_chars <= limit && text.len() <= byte_limit {
        return (text.to_string(), false);
    }

    let mut boundaries = text.char_indices().map(|(idx, _)| idx).collect::<Vec<_>>();
    boundaries.push(text.len());
    let mut low = 0;
    let mut high = total_chars;
    let mut best = json!({
        "ok": false,
        "error": {
            "code": "result_too_large",
            "message": "Result exceeded the configured output budget.",
            "originalChars": total_chars,
            "preview": "",
            "hint": "Filter fields or paginate before returning large results."
        }
    });
    while low <= high {
        let middle = low + (high - low) / 2;
        let preview = text[..boundaries[middle]].to_string();
        let candidate = json!({
            "ok": false,
            "error": {
                "code": "result_too_large",
                "message": "Result exceeded the configured output budget.",
                "originalChars": total_chars,
                "preview": preview,
                "hint": "Filter fields or paginate before returning large results."
            }
        });
        let encoded = serde_json::to_string(&candidate).unwrap_or_else(|_| "{}".to_string());
        if encoded.chars().count() <= limit && encoded.len() <= byte_limit {
            best = candidate;
            low = middle.saturating_add(1);
        } else if middle == 0 {
            break;
        } else {
            high = middle - 1;
        }
    }

    (
        serde_json::to_string(&best).unwrap_or_else(|_| "{}".to_string()),
        true,
    )
}

#[cfg(test)]
mod tests {
    use super::{tool_result, truncate_text_with_budget};
    use serde_json::Value;

    #[test]
    fn output_below_limit_is_unchanged() {
        let (output, truncated) = truncate_text_with_budget("{\"ok\":true}", 500, 64 * 1024);
        assert!(!truncated);
        assert_eq!(output, "{\"ok\":true}");
    }

    #[test]
    fn tiny_configured_limit_keeps_the_existing_minimum_envelope_budget() {
        let source = "x".repeat(1000);
        let (output, truncated) = truncate_text_with_budget(&source, 1, 64 * 1024);
        assert!(truncated);
        assert!(output.chars().count() <= 500);
        assert!(serde_json::from_str::<Value>(&output).is_ok());
    }

    #[test]
    fn structured_result_duplication_stays_within_the_total_budget() {
        let text = format!("{{\"ok\":true,\"data\":\"{}\"}}", "x".repeat(5_000));
        let result = tool_result(&text, false, 8 * 1024);
        let encoded = serde_json::to_vec(&result);
        assert!(encoded.as_ref().is_ok_and(|bytes| bytes.len() <= 8 * 1024));
        assert_eq!(result["isError"], true);
        assert_eq!(
            result["structuredContent"]["error"]["code"],
            "result_too_large"
        );
    }

    #[test]
    fn oversized_output_is_a_bounded_valid_json_envelope() {
        let source = format!("{{\"message\":\"{}\"}}", "line\nbreak 🗺️ ".repeat(200));
        let (output, truncated) = truncate_text_with_budget(&source, 500, 64 * 1024);
        assert!(truncated);
        assert!(output.chars().count() <= 500);
        let parsed = serde_json::from_str::<Value>(&output);
        assert!(parsed.is_ok());
        if let Ok(envelope) = parsed {
            assert_eq!(envelope["ok"], false);
            assert_eq!(envelope["error"]["code"], "result_too_large");
            assert_eq!(envelope["error"]["originalChars"], source.chars().count());
            assert!(envelope["error"]["preview"].as_str().is_some());
            assert!(envelope["error"]["hint"].as_str().is_some());
        }
    }
}
