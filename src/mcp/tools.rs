//! MCP `search` and `execute` tool definitions, parameter validation, and output truncation.

use std::time::Instant;

use serde_json::{Value, json};
use tracing::info;

use crate::mcp::McpRuntime;
use crate::mcp::auth::McpAccessPolicy;
use crate::mcp::sandbox::SandboxOutput;

/// JSON-RPC `-32602 Invalid params` error payload returned for malformed `tools/call` arguments.
#[derive(Debug, Clone)]
pub struct ToolParamError {
    /// Human-readable diagnostic message.
    pub message: String,
}

/// Returns the `tools/list` payload for Linguist's Code Mode MCP server.
#[must_use]
pub fn list_tools_value(read_only: bool) -> Value {
    let execute_desc = if read_only {
        "Execute JavaScript/TypeScript in an isolated sandbox to call Linguist read-only telemetry, billing, monitoring, and catalog query APIs (server is currently in READ-ONLY mode).\n\nAvailable globals:\n- `linguist.request(options)`: Async function invoking Linguist's internal REST API.\n  ```ts\n  interface LinguistRequestOptions {\n    method: \"GET\" | \"POST\";\n    path: string; // e.g. \"/api/v1/catalog/providers\" or \"/api/v1/stats/overview\"\n    query?: Record<string, string | number | boolean | null | undefined>;\n    body?: unknown;\n    throwOnError?: boolean; // default true; when false returns { ok, status, data?: unknown, error?: unknown }\n  }\n  ```\n- `console`: `{ log, warn, error }` captured as diagnostics.\n\nNotes:\n- Always use `search` first to confirm exact paths, query parameters, and schemas.\n- Filter and aggregate large payloads in JavaScript before returning to keep output concise."
    } else {
        "Execute JavaScript/TypeScript in an isolated sandbox to call Linguist management, telemetry, billing, and catalog APIs.\n\nAvailable globals:\n- `linguist.request(options)`: Async function invoking Linguist's internal REST API.\n  ```ts\n  interface LinguistRequestOptions {\n    method: \"GET\" | \"POST\" | \"PUT\" | \"DELETE\";\n    path: string; // e.g. \"/api/v1/catalog/providers\" or \"/api/v1/stats/overview\"\n    query?: Record<string, string | number | boolean | null | undefined>;\n    body?: unknown;\n    throwOnError?: boolean; // default true; when false returns { ok, status, error }\n  }\n  ```\n  When `throwOnError` is true (default), 2xx returns the parsed JSON body directly and non-2xx throws an Error.\n- `console`: `{ log, warn, error }` captured as diagnostics.\n\nNotes:\n- Always use `search` first to confirm exact paths, query parameters, and request schemas.\n- Filter and aggregate large payloads in JavaScript before returning to keep output concise.\n- Before saving catalog `scripts[]`, validate them with `POST /api/v1/catalog/scripts/validate`."
    };

    json!({
        "tools": [
            {
                "name": "search",
                "description": "Search Linguist's pre-resolved OpenAPI 3.1 specification by running read-only JavaScript against the global `spec` object.\n\nAvailable globals:\n- `spec`: Pre-resolved OpenAPI 3.1 object (`spec.info`, `spec.tags`, `spec.paths`, `spec.components.schemas`). All `$ref` pointers are already dereferenced.\n- `console`: `{ log, warn, error }` captured as diagnostics.\n\nPass an async or sync arrow function returning the filtered data.\nExample:\nasync () => Object.entries(spec.paths).flatMap(([path, ops]) => Object.entries(ops).map(([method, op]) => ({ method: method.toUpperCase(), path, summary: op.summary, tags: op.tags })))",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "code": {
                            "type": "string",
                            "description": "JavaScript/TypeScript arrow function to query `spec` (e.g. `async () => { ... }`)."
                        }
                    },
                    "required": ["code"],
                    "additionalProperties": false
                },
                "annotations": {
                    "title": "Search Linguist OpenAPI Spec",
                    "readOnlyHint": true,
                    "destructiveHint": false,
                    "idempotentHint": true,
                    "openWorldHint": false
                }
            },
            {
                "name": "execute",
                "description": execute_desc,
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "code": {
                            "type": "string",
                            "description": "JavaScript/TypeScript async arrow function using `linguist.request(...)` (e.g. `async () => { ... }`)."
                        }
                    },
                    "required": ["code"],
                    "additionalProperties": false
                },
                "annotations": {
                    "title": "Execute Linguist API Code",
                    "readOnlyHint": read_only,
                    "destructiveHint": !read_only,
                    "idempotentHint": false,
                    "openWorldHint": false
                }
            }
        ]
    })
}

/// Validates and executes a `tools/call` invocation (`search` or `execute`).
///
/// # Errors
/// Returns [`ToolParamError`] when `name` is unknown or `arguments.code` is missing/invalid.
pub async fn call_tool(
    mcp: &McpRuntime,
    policy: McpAccessPolicy,
    name: &str,
    arguments: &Value,
) -> Result<Value, ToolParamError> {
    if name != "search" && name != "execute" {
        return Err(ToolParamError {
            message: format!("Unknown tool '{name}'"),
        });
    }

    let code = arguments
        .as_object()
        .and_then(|obj| obj.get("code"))
        .and_then(Value::as_str)
        .ok_or_else(|| ToolParamError {
            message: "Missing required string argument 'code'".to_string(),
        })?
        .to_string();

    let started = Instant::now();
    let res = if name == "search" {
        mcp.sandbox().run_search(code).await
    } else {
        mcp.sandbox().run_execute(code, policy).await
    };
    let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);

    match res {
        Ok(output) => {
            let api_calls = output.api_calls;
            let (text, truncated) = format_output(output, mcp.config().max_output_chars);
            info!(
                tool = name,
                duration_ms,
                api_calls,
                truncated,
                is_error = false,
                "MCP tool call completed"
            );
            Ok(json!({
                "content": [{ "type": "text", "text": text }],
                "isError": false
            }))
        }
        Err(err) => {
            let err_text = truncate_text(&err.to_string(), mcp.config().max_output_chars).0;
            info!(
                tool = name,
                duration_ms,
                api_calls = 0,
                truncated = false,
                is_error = true,
                error = %err_text,
                "MCP tool call failed"
            );
            Ok(json!({
                "content": [{ "type": "text", "text": err_text }],
                "isError": true
            }))
        }
    }
}

/// Formats sandbox output to JSON text and enforces `max_output_chars` truncation.
fn format_output(output: SandboxOutput, max_chars: usize) -> (String, bool) {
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

    let raw = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| "null".to_string());
    truncate_text(&raw, max_chars)
}

/// Truncates oversized text into a valid JSON envelope with a bounded preview.
fn truncate_text(text: &str, max_chars: usize) -> (String, bool) {
    let limit = max_chars.max(500);
    let total_chars = text.chars().count();
    if total_chars <= limit {
        return (text.to_string(), false);
    }

    let mut boundaries = text.char_indices().map(|(idx, _)| idx).collect::<Vec<_>>();
    boundaries.push(text.len());
    let mut low = 0;
    let mut high = total_chars;
    let mut best = json!({
        "truncated": true,
        "originalChars": total_chars,
        "preview": "",
        "hint": "Filter fields or paginate before returning large results.",
    });
    while low <= high {
        let middle = low + (high - low) / 2;
        let preview = text[..boundaries[middle]].to_string();
        let candidate = json!({
            "truncated": true,
            "originalChars": total_chars,
            "preview": preview,
            "hint": "Filter fields or paginate before returning large results.",
        });
        let encoded = serde_json::to_string(&candidate).unwrap_or_else(|_| "{}".to_string());
        if encoded.chars().count() <= limit {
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
    use super::truncate_text;
    use serde_json::Value;

    #[test]
    fn output_below_limit_is_unchanged() {
        let (output, truncated) = truncate_text("{\"ok\":true}", 500);
        assert!(!truncated);
        assert_eq!(output, "{\"ok\":true}");
    }

    #[test]
    fn tiny_configured_limit_keeps_the_existing_minimum_envelope_budget() {
        let source = "x".repeat(1000);
        let (output, truncated) = truncate_text(&source, 1);
        assert!(truncated);
        assert!(output.chars().count() <= 500);
        assert!(serde_json::from_str::<Value>(&output).is_ok());
    }

    #[test]
    fn oversized_output_is_a_bounded_valid_json_envelope() {
        let source = format!("{{\"message\":\"{}\"}}", "line\nbreak 🗺️ ".repeat(200));
        let (output, truncated) = truncate_text(&source, 500);
        assert!(truncated);
        assert!(output.chars().count() <= 500);
        let parsed = serde_json::from_str::<Value>(&output);
        assert!(parsed.is_ok());
        if let Ok(envelope) = parsed {
            assert_eq!(envelope["truncated"], true);
            assert_eq!(envelope["originalChars"], source.chars().count());
            assert!(envelope["preview"].as_str().is_some());
            assert!(envelope["hint"].as_str().is_some());
        }
    }
}
