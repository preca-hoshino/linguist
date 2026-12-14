//! MCP tool input dispatch, typed operations, and legacy Code Mode execution.

use std::sync::Arc;
use std::time::Instant;

use serde_json::{Value, json};
use tracing::info;

use crate::mcp::McpRuntime;
use crate::mcp::auth::McpAccessPolicy;
use crate::mcp::operations::catalog_api::catalog_operations;
use crate::mcp::operations::discover::{discover_operations, parse_search_limit};
use crate::mcp::operations::execute::execute_operation;
use crate::mcp::sandbox::receipts::Receipts;

use super::ToolParamError;
use super::output::{
    MAX_TOOL_RESULT_BYTES, MAX_TYPED_RESULT_BYTES, bounded_json_text, format_output,
    result_too_large_envelope, tool_result, truncate_text_with_budget,
};

/// Validates and executes a `tools/call` invocation (`search` or `execute`).
///
/// # Errors
/// Returns [`ToolParamError`] when the tool name or its input shape is invalid.
pub async fn call_tool(
    mcp: &McpRuntime,
    policy: McpAccessPolicy,
    name: &str,
    arguments: &Value,
) -> Result<Value, ToolParamError> {
    let started = Instant::now();
    match name {
        "search" => {
            let args = arguments.as_object().ok_or_else(|| ToolParamError {
                message: "Search arguments must be an object".to_string(),
            })?;
            if args.contains_key("q") {
                search_operations_tool(mcp, policy, args, started)
            } else {
                run_code_tool(mcp, policy, name, args, started).await
            }
        }
        "execute" => {
            let args = arguments.as_object().ok_or_else(|| ToolParamError {
                message: "Execute arguments must be an object".to_string(),
            })?;
            if args.contains_key("op") {
                execute_typed_tool(mcp, policy, args, started).await
            } else {
                run_code_tool(mcp, policy, name, args, started).await
            }
        }
        _ => Err(ToolParamError {
            message: format!("Unknown tool '{name}'"),
        }),
    }
}

/// Executes query-based operation discovery without creating a Boa VM.
fn search_operations_tool(
    mcp: &McpRuntime,
    policy: McpAccessPolicy,
    args: &serde_json::Map<String, Value>,
    started: Instant,
) -> Result<Value, ToolParamError> {
    reject_tool_arguments(args, &["q", "detail", "limit"], "search")?;
    let query = args
        .get("q")
        .and_then(Value::as_str)
        .ok_or_else(|| ToolParamError {
            message: "Search argument 'q' must be a string".to_string(),
        })?;
    let detail = match args.get("detail") {
        None => false,
        Some(Value::Bool(value)) => *value,
        Some(_) => {
            return Err(ToolParamError {
                message: "Search argument 'detail' must be a boolean".to_string(),
            });
        }
    };
    let limit = parse_search_limit(args.get("limit")).map_err(|error| ToolParamError {
        message: error.to_string(),
    })?;
    let (envelope, is_error) = match discover_operations(policy, query, detail, limit) {
        Ok(data) => (json!({ "ok": true, "data": data }), false),
        Err(error) => (
            json!({ "ok": false, "error": { "code": "invalid_search", "message": error.to_string(), "retryable": false } }),
            true,
        ),
    };
    let serialized = bounded_json_text(&envelope, MAX_TYPED_RESULT_BYTES)
        .unwrap_or_else(result_too_large_envelope);
    let (text, truncated) = truncate_text_with_budget(
        &serialized,
        mcp.config().max_output_chars,
        MAX_TYPED_RESULT_BYTES,
    );
    let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    info!(
        tool = "search",
        duration_ms,
        api_calls = 0,
        truncated,
        is_error = is_error || truncated,
        "MCP operation search completed"
    );
    Ok(tool_result(
        &text,
        is_error || truncated,
        MAX_TOOL_RESULT_BYTES,
    ))
}

/// Executes legacy Code Mode using the existing sandbox and a bounded compact envelope.
async fn run_code_tool(
    mcp: &McpRuntime,
    policy: McpAccessPolicy,
    name: &str,
    args: &serde_json::Map<String, Value>,
    started: Instant,
) -> Result<Value, ToolParamError> {
    if !policy.allow_code_mode {
        return Err(ToolParamError {
            message: "Code Mode sandbox is disabled by Admin MCP permissions; use search {q} and execute {op} instead".to_string(),
        });
    }
    reject_tool_arguments(args, &["code"], name)?;
    let code = args
        .get("code")
        .and_then(Value::as_str)
        .ok_or_else(|| ToolParamError {
            message: "Missing required string argument 'code'".to_string(),
        })?
        .to_string();
    let receipts = Arc::<Receipts>::default();
    let output = if name == "search" {
        mcp.sandbox().run_search(code, policy).await
    } else {
        mcp.sandbox()
            .run_execute(code, policy, Arc::clone(&receipts))
            .await
    };
    let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let (completed_calls, receipts) = receipts.close();
    match output {
        Ok(output) => {
            let api_calls = output.api_calls;
            let (text, truncated) = format_output(output, mcp.config().max_output_chars);
            info!(
                tool = name,
                duration_ms,
                api_calls,
                truncated,
                is_error = truncated,
                "MCP tool call completed"
            );
            Ok(tool_result(&text, truncated, 64 * 1024))
        }
        Err(error) => {
            let (code, retryable) = stable_sandbox_error(&error);
            let mut envelope = json!({ "ok": false, "error": { "code": code, "message": "Sandbox execution failed; inspect any request receipts before retrying.", "retryable": retryable && completed_calls == 0 } });
            if let Some(receipts) = receipts {
                envelope["receipts"] = receipts;
            }
            let serialized =
                bounded_json_text(&envelope, 64 * 1024).unwrap_or_else(result_too_large_envelope);
            let (text, truncated) =
                truncate_text_with_budget(&serialized, mcp.config().max_output_chars, 64 * 1024);
            info!(
                tool = name,
                duration_ms,
                api_calls = completed_calls,
                truncated,
                is_error = true,
                "MCP tool call failed"
            );
            Ok(tool_result(&text, true, 64 * 1024))
        }
    }
}

/// Rejects unknown top-level tool arguments so code and op forms cannot be mixed.
fn reject_tool_arguments(
    args: &serde_json::Map<String, Value>,
    allowed: &[&str],
    tool: &str,
) -> Result<(), ToolParamError> {
    if let Some(unknown) = args.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(ToolParamError {
            message: format!("Unknown {tool} argument '{unknown}'"),
        });
    }
    Ok(())
}

/// Failure while acquiring capacity or running one typed MCP operation.
#[derive(Debug)]
enum TypedOperationFailure {
    /// Shared operation concurrency could not be acquired in time.
    Capacity,
    /// The typed handler rejected its operation or arguments.
    Execution(anyhow::Error),
}

/// Executes a direct typed operation under the same concurrency and wall-clock budget as code mode.
async fn execute_typed_tool(
    mcp: &McpRuntime,
    policy: McpAccessPolicy,
    args: &serde_json::Map<String, Value>,
    started: Instant,
) -> Result<Value, ToolParamError> {
    let operation = validate_typed_tool_args(args)?;
    let wall_limit = std::time::Duration::from_millis(mcp.config().wall_timeout_ms.max(100));
    let remaining = wall_limit.saturating_sub(started.elapsed());
    let result =
        tokio::time::timeout(remaining, run_typed_operation(mcp, policy, operation, args)).await;
    let catalog = catalog_operations().any(|route| route.id == operation);
    let (envelope, is_error) = typed_operation_envelope(result, catalog);
    let full_text = bounded_json_text(&envelope, MAX_TYPED_RESULT_BYTES)
        .unwrap_or_else(result_too_large_envelope);
    let (text, truncated) = truncate_text_with_budget(
        &full_text,
        mcp.config().max_output_chars,
        MAX_TYPED_RESULT_BYTES,
    );
    let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    info!(
        tool = "execute",
        operation,
        duration_ms,
        api_calls = 0,
        truncated,
        is_error,
        "MCP typed operation completed"
    );
    Ok(tool_result(
        &text,
        is_error || truncated,
        MAX_TOOL_RESULT_BYTES,
    ))
}

/// Validates the flat execute tool shape and returns its operation ID.
fn validate_typed_tool_args(args: &serde_json::Map<String, Value>) -> Result<&str, ToolParamError> {
    reject_tool_arguments(args, &["op", "args", "view", "fields"], "execute")?;
    let operation = args
        .get("op")
        .and_then(Value::as_str)
        .ok_or_else(|| ToolParamError {
            message: "Missing required string argument 'op'".to_string(),
        })?;
    if !operation
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
    {
        return Err(ToolParamError {
            message: "Operation ID contains unsupported characters".to_string(),
        });
    }
    if args.get("view").is_some_and(|value| !value.is_string()) {
        return Err(ToolParamError {
            message: "'view' must be a string".to_string(),
        });
    }
    if args.get("fields").is_some_and(|value| {
        value
            .as_array()
            .is_none_or(|fields| fields.iter().any(|field| !field.is_string()))
    }) {
        return Err(ToolParamError {
            message: "'fields' must be an array of strings".to_string(),
        });
    }
    if args.get("args").is_some_and(|value| !value.is_object()) {
        return Err(ToolParamError {
            message: "'args' must be an object".to_string(),
        });
    }
    Ok(operation)
}

/// Acquires operation capacity and executes its handler within the caller's timeout.
async fn run_typed_operation(
    mcp: &McpRuntime,
    policy: McpAccessPolicy,
    operation: &str,
    args: &serde_json::Map<String, Value>,
) -> Result<crate::mcp::dispatcher::McpApiResponse, TypedOperationFailure> {
    let permit = mcp
        .acquire_operation_permit()
        .await
        .map_err(|_| TypedOperationFailure::Capacity)?;
    let result = execute_operation(
        mcp.app_state(),
        policy,
        operation,
        args.get("args"),
        args.get("view").and_then(Value::as_str),
        args.get("fields"),
    )
    .await
    .map_err(TypedOperationFailure::Execution);
    drop(permit);
    result
}

/// Maps an operation result or timeout to the stable MCP result envelope.
fn typed_operation_envelope(
    result: Result<
        Result<crate::mcp::dispatcher::McpApiResponse, TypedOperationFailure>,
        tokio::time::error::Elapsed,
    >,
    catalog: bool,
) -> (Value, bool) {
    match result {
        Ok(Ok(response)) if response.is_ok() => {
            (json!({ "ok": true, "data": response.body }), false)
        }
        Ok(Ok(response)) if catalog => (
            json!({ "ok": false, "error": {
                "code": response.body["error"], "status": response.status, "body": response.body, "retryable": false
            }}),
            true,
        ),
        Ok(Ok(response)) => (
            json!({ "ok": false, "error": {
                "code": stable_operation_error_code(&response.body),
                "message": "The operation could not be completed; check its arguments or try again later.",
                "retryable": response.status == 429 || response.status >= 500
            }}),
            true,
        ),
        Ok(Err(TypedOperationFailure::Capacity)) => (
            json!({ "ok": false, "error": { "code": "operation_busy", "message": "MCP operation capacity is saturated; retry shortly.", "retryable": true } }),
            true,
        ),
        Ok(Err(TypedOperationFailure::Execution(_error))) => (
            json!({ "ok": false, "error": { "code": "invalid_operation", "message": "Operation or arguments are invalid or unavailable.", "hint": "Example: {\"op\":\"system.health\"}; search for other operation IDs." } }),
            true,
        ),
        Err(_) => (
            json!({ "ok": false, "error": { "code": "operation_timeout", "message": "Operation exceeded the configured wall-clock limit", "retryable": !catalog } }),
            true,
        ),
    }
}

/// Maps bounded sandbox failure messages to stable public codes without exposing diagnostics.
fn stable_sandbox_error(error: &anyhow::Error) -> (&'static str, bool) {
    let message = error.to_string();
    if message.contains("api_call_limit_exceeded") {
        ("api_call_limit_exceeded", false)
    } else if message.contains("mcp_read_only") {
        ("mcp_read_only", false)
    } else if message.contains("billing_unavailable") {
        ("billing_unavailable", true)
    } else if message.contains("request_not_found") {
        ("request_not_found", false)
    } else if message.contains("invalid_query") {
        ("invalid_query", false)
    } else if message.contains("wall-clock timeout")
        || message.contains("MCP script exceeded")
        || message.contains("MCP execution exceeded")
    {
        ("operation_timeout", true)
    } else if message.contains("busy (concurrency limit reached)") {
        ("operation_busy", true)
    } else {
        ("execution_failed", false)
    }
}

/// Maps known service failures to stable public codes without exposing diagnostics.
fn stable_operation_error_code(body: &Value) -> &'static str {
    match body.get("error").and_then(Value::as_str) {
        Some("invalid_query") => "invalid_query",
        Some("billing_unavailable") => "billing_unavailable",
        Some("request_not_found") => "request_not_found",
        Some("unauthorized") => "unauthorized",
        _ => "operation_failed",
    }
}
