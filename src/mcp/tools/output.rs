//! Bounded MCP output serialization and compatible text/structured tool results.

use serde_json::{Value, json};

use crate::mcp::sandbox::SandboxOutput;

use super::truncate::{bounded_success_envelope, compact_char_len, truncate_envelope};

/// Maximum encoded MCP result, including text and structured-content copies.
pub(super) const MAX_TOOL_RESULT_BYTES: usize = 128 * 1024;

/// Serializes one envelope after structurally truncating it to `max_chars`.
pub(super) fn serialize_envelope(mut envelope: Value, max_chars: usize) -> (String, bool) {
    let original_chars = compact_char_len(&envelope);
    let truncated = truncate_envelope(&mut envelope, max_chars.max(512), original_chars);
    let text = serde_json::to_string(&envelope).unwrap_or_else(|_| {
        "{\"ok\":false,\"error\":{\"code\":\"invalid_result\",\"message\":\"Result could not be serialized.\",\"retryable\":false}}"
            .to_string()
    });
    (text, truncated)
}

/// Builds compatible text and structured MCP content, never turning a success into a failure.
pub(super) fn tool_result(text: &str, is_error: bool, max_bytes: usize) -> Value {
    let structured = serde_json::from_str::<Value>(text).unwrap_or_else(|_| {
        json!({ "ok": false, "error": { "code": "invalid_result", "message": "Result was not valid JSON." } })
    });
    let result = build_result(text, &structured, is_error);
    if serde_json::to_vec(&result).is_ok_and(|serialized| serialized.len() <= max_bytes) {
        return result;
    }

    let original_chars = compact_char_len(&structured);
    let mut target = text.chars().count().saturating_mul(8) / 10;
    for _ in 0..8 {
        let mut candidate = structured.clone();
        let mut value = candidate.take();
        truncate_envelope(&mut value, target, original_chars);
        let candidate_text = serde_json::to_string(&value).unwrap_or_default();
        let candidate_result = build_result(&candidate_text, &value, is_error);
        if serde_json::to_vec(&candidate_result)
            .is_ok_and(|serialized| serialized.len() <= max_bytes)
        {
            return candidate_result;
        }
        target = target.saturating_mul(7) / 10;
        if target < 256 {
            break;
        }
    }
    let fallback = json!({
        "ok": false,
        "error": {
            "code": "result_too_large",
            "message": "Result exceeded the configured output budget.",
            "retryable": false,
            "hint": "Use fields, a smaller limit, or pagination."
        }
    });
    let fallback_text = serde_json::to_string(&fallback).unwrap_or_default();
    build_result(&fallback_text, &fallback, true)
}

/// Builds one MCP `CallToolResult` from serialized text and its parsed value.
fn build_result(text: &str, structured: &Value, is_error: bool) -> Value {
    json!({
        "content": [{ "type": "text", "text": text }],
        "structuredContent": structured,
        "isError": is_error
    })
}

/// Formats sandbox output as a compact success envelope with bounded text and structured output.
pub(super) fn format_output(output: SandboxOutput, max_chars: usize) -> (String, bool) {
    let logs = (!output.logs.is_empty() || output.truncated_logs > 0).then_some(output.logs);
    let (envelope, _truncated) =
        bounded_success_envelope(output.value, logs, output.truncated_logs, max_chars);
    serialize_envelope(envelope, max_chars)
}

/// Formats sandbox output including captured console lines when execution failed.
pub(super) fn format_failed_output(
    envelope: Value,
    logs: &[String],
    truncated_logs: usize,
    max_chars: usize,
) -> (String, bool) {
    let mut envelope = envelope;
    if (!logs.is_empty() || truncated_logs > 0)
        && let Some(obj) = envelope.as_object_mut()
    {
        obj.insert("console".to_string(), json!(logs));
        if truncated_logs > 0 {
            obj.insert("truncatedLogs".to_string(), json!(truncated_logs));
        }
    }
    serialize_envelope(envelope, max_chars)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::{MAX_TOOL_RESULT_BYTES, serialize_envelope, tool_result};
    use serde_json::{Value, json};

    #[test]
    fn output_below_limit_is_unchanged() {
        let (output, truncated) = serialize_envelope(json!({"ok": true, "data": {"a": 1}}), 500);
        assert!(!truncated);
        assert_eq!(output, "{\"data\":{\"a\":1},\"ok\":true}");
    }

    #[test]
    fn oversized_success_stays_success_with_meta() {
        let (output, truncated) = serialize_envelope(
            json!({"ok": true, "data": {"items": (0..200).map(|i| json!({"i": i, "text": "x".repeat(20)})).collect::<Vec<_>>() }}),
            1000,
        );
        assert!(truncated);
        let parsed: Value = serde_json::from_str(&output).unwrap();
        assert_eq!(parsed["ok"], true);
        assert_eq!(parsed["meta"]["truncated"], true);
        assert!(output.chars().count() <= 1000);
    }

    #[test]
    fn tool_result_fits_duplicated_budget_without_failing() {
        let text = format!("{{\"ok\":true,\"data\":\"{}\"}}", "x".repeat(5000));
        let result = tool_result(&text, false, 8 * 1024);
        let encoded = serde_json::to_vec(&result).unwrap();
        assert!(encoded.len() <= 8 * 1024);
        assert_eq!(result["isError"], false);
        assert_eq!(result["structuredContent"]["ok"], true);
    }

    #[test]
    fn large_tool_result_stays_bounded() {
        let text = format!(
            "{{\"ok\":true,\"data\":{{\"items\":[{}]}}}}",
            (0..500)
                .map(|i| format!("{{\"i\":{i},\"t\":\"{}\"}}", "z".repeat(40)))
                .collect::<Vec<_>>()
                .join(",")
        );
        let result = tool_result(&text, false, MAX_TOOL_RESULT_BYTES);
        let encoded = serde_json::to_vec(&result).unwrap();
        assert!(encoded.len() <= MAX_TOOL_RESULT_BYTES);
        assert_eq!(result["isError"], false);
    }
}
