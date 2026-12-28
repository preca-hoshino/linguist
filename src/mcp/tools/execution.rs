//! MCP tool input dispatch, typed operations, and Code Mode execution.

use std::sync::Arc;
use std::time::Instant;

use serde_json::{Value, json};
use tracing::info;

use crate::mcp::McpRuntime;
use crate::mcp::auth::McpAccessPolicy;
use crate::mcp::errors::{
    classify_http_status, request_id as next_request_id, sanitize_diagnostic, sanitize_json_value,
};
use crate::mcp::operations::catalog_api::catalog_operations;
use crate::mcp::operations::discover::{
    describe_operation, discover_operations, parse_search_limit, suggest_operation_ids,
};
use crate::mcp::operations::execute::execute_operation;
use crate::mcp::operations::{lookup_id, resolve_operation_name};
use crate::mcp::sandbox::receipts::Receipts;
use crate::mcp::sandbox::{SandboxFailure, SandboxFailureKind};

use super::ToolParamError;
use super::output::{
    MAX_TOOL_RESULT_BYTES, format_failed_output, format_output, serialize_envelope, tool_result,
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
    let outcome = dispatch_tool(mcp, policy, name, arguments).await;
    let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    match &outcome {
        Ok(result) => {
            let structured = &result["structuredContent"];
            let is_error = result["isError"].as_bool().unwrap_or(false);
            let text = result["content"][0]["text"].as_str().unwrap_or("");
            let truncated = structured
                .pointer("/meta/truncated")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let empty_search = name == "search"
                && structured
                    .pointer("/data/operations")
                    .and_then(Value::as_array)
                    .is_some_and(Vec::is_empty);
            let error_code = if is_error {
                structured.pointer("/error/code").and_then(Value::as_str)
            } else {
                None
            };
            let operation = arguments.get("op").and_then(Value::as_str);
            mcp.metrics().record(
                name,
                operation,
                duration_ms,
                is_error,
                empty_search,
                truncated,
                u64::try_from(text.len()).unwrap_or(u64::MAX),
                error_code,
            );
        }
        Err(_) => {
            mcp.metrics().record(
                name,
                None,
                duration_ms,
                true,
                false,
                false,
                0,
                Some("invalid_tool_call"),
            );
        }
    }
    outcome
}

/// Dispatches one tool call without recording metrics.
async fn dispatch_tool(
    mcp: &McpRuntime,
    policy: McpAccessPolicy,
    name: &str,
    arguments: &Value,
) -> Result<Value, ToolParamError> {
    let started = Instant::now();
    let request_id = next_request_id();
    let args = arguments.as_object().ok_or_else(|| ToolParamError {
        message: format!("{name} arguments must be an object"),
    })?;
    match name {
        "search" => {
            if args.contains_key("q") && args.contains_key("code") {
                return Ok(tool_error_result(
                    mcp,
                    "invalid_arguments",
                    "search accepts either q or code, not both",
                    "Use search({q:'listProviders',detail:true}) for operation discovery or search({code:'async () => codemode.spec()'}) to inspect the OpenAPI spec.",
                    false,
                    &request_id,
                ));
            }
            if args.contains_key("q") {
                search_operations_tool(mcp, policy, args, started, &request_id)
            } else if args.contains_key("code") {
                run_code_tool(mcp, policy, name, args, started, &request_id).await
            } else {
                Ok(tool_error_result(
                    mcp,
                    "invalid_arguments",
                    "search requires q or code",
                    "Example: {\"q\":\"listProviders\",\"detail\":true}",
                    false,
                    &request_id,
                ))
            }
        }
        "execute" => {
            if args.contains_key("op") && args.contains_key("code") {
                return Ok(tool_error_result(
                    mcp,
                    "invalid_arguments",
                    "execute accepts either op or code, not both",
                    "Use execute({op:'system.health'}) for a typed read or execute({code:'async () => ...'}) for a script.",
                    false,
                    &request_id,
                ));
            }
            if args.contains_key("op") {
                execute_typed_tool(mcp, policy, args, started, &request_id).await
            } else if args.contains_key("code") {
                run_code_tool(mcp, policy, name, args, started, &request_id).await
            } else {
                Ok(tool_error_result(
                    mcp,
                    "invalid_arguments",
                    "execute requires op or code",
                    "Example: {\"op\":\"system.health\"}",
                    false,
                    &request_id,
                ))
            }
        }
        _ => Err(ToolParamError {
            message: format!("Unknown tool '{name}'"),
        }),
    }
}

/// Builds a compact structured tool error result.
fn tool_error_result(
    mcp: &McpRuntime,
    code: &str,
    message: &str,
    hint: &str,
    retryable: bool,
    request_id: &str,
) -> Value {
    let envelope = json!({
        "ok": false,
        "error": {
            "code": code,
            "message": message,
            "hint": hint,
            "retryable": retryable,
            "requestId": request_id,
        }
    });
    let (text, _truncated) = serialize_envelope(envelope, mcp.config().max_output_chars);
    tool_result(&text, true, MAX_TOOL_RESULT_BYTES)
}

/// Executes query-based operation discovery without creating a Boa VM.
fn search_operations_tool(
    mcp: &McpRuntime,
    policy: McpAccessPolicy,
    args: &serde_json::Map<String, Value>,
    started: Instant,
    request_id: &str,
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
    let (mut envelope, is_error) = match discover_operations(policy, query, detail, limit) {
        Ok(data) => (json!({ "ok": true, "data": data }), false),
        Err(error) => (
            json!({
                "ok": false,
                "error": {
                    "code": "invalid_search",
                    "message": sanitize_diagnostic(&error.to_string(), 500),
                    "hint": "Use a short query with operation keywords or an exact operation ID.",
                    "retryable": false,
                    "requestId": request_id,
                }
            }),
            true,
        ),
    };
    if is_error && let Some(error) = envelope.get_mut("error").and_then(Value::as_object_mut) {
        error.insert("requestId".to_string(), json!(request_id));
    }
    let empty = !is_error
        && envelope
            .pointer("/data/operations")
            .and_then(Value::as_array)
            .is_none_or(Vec::is_empty);
    let (text, truncated) = serialize_envelope(envelope, mcp.config().max_output_chars);
    let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    info!(
        tool = "search",
        duration_ms,
        api_calls = 0,
        truncated,
        is_error,
        empty,
        request_id,
        "MCP operation search completed"
    );
    Ok(tool_result(&text, is_error, MAX_TOOL_RESULT_BYTES))
}

/// Executes Code Mode using the sandbox and a bounded compact envelope.
async fn run_code_tool(
    mcp: &McpRuntime,
    policy: McpAccessPolicy,
    name: &str,
    args: &serde_json::Map<String, Value>,
    started: Instant,
    request_id: &str,
) -> Result<Value, ToolParamError> {
    if !policy.allow_code_mode {
        return Ok(tool_error_result(
            mcp,
            "code_mode_disabled",
            "Code Mode sandbox is disabled by Admin MCP permissions",
            "Use search({q:'...'}) and execute({op:'...'}) instead.",
            false,
            request_id,
        ));
    }
    reject_tool_arguments(args, &["code"], name)?;
    let Some(code) = args.get("code").and_then(Value::as_str) else {
        return Ok(tool_error_result(
            mcp,
            "invalid_arguments",
            "Missing required string argument 'code'",
            "Example: {\"code\":\"async () => { return await codemode.search('health'); }\"}",
            false,
            request_id,
        ));
    };
    let code = code.to_string();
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
                is_error = false,
                request_id,
                "MCP tool call completed"
            );
            Ok(tool_result(&text, false, MAX_TOOL_RESULT_BYTES))
        }
        Err(failure) => {
            let (code, retryable) = classify_sandbox_failure(&failure);
            let message = sanitize_diagnostic(&failure.message, 800);
            let hint = sandbox_failure_hint(failure.kind);
            let mut envelope = json!({
                "ok": false,
                "error": {
                    "code": code,
                    "message": message,
                    "hint": hint,
                    "retryable": retryable && completed_calls == 0,
                    "requestId": request_id,
                }
            });
            if let Some(receipts) = receipts {
                envelope["receipts"] = receipts;
            }
            let (text, truncated) = format_failed_output(
                envelope,
                &failure.logs,
                failure.truncated_logs,
                mcp.config().max_output_chars,
            );
            info!(
                tool = name,
                duration_ms,
                api_calls = completed_calls,
                truncated,
                is_error = true,
                error_code = code,
                request_id,
                "MCP tool call failed"
            );
            Ok(tool_result(&text, true, MAX_TOOL_RESULT_BYTES))
        }
    }
}

/// Maps a sandbox failure to a stable public code and retryability.
fn classify_sandbox_failure(failure: &SandboxFailure) -> (&'static str, bool) {
    match failure.kind {
        SandboxFailureKind::Syntax => ("invalid_code", false),
        SandboxFailureKind::Runtime | SandboxFailureKind::Other => ("execution_failed", false),
        SandboxFailureKind::CpuLimit => ("cpu_limit_exceeded", false),
        SandboxFailureKind::WallTimeout => ("operation_timeout", true),
        SandboxFailureKind::Memory => ("memory_limit_exceeded", false),
        SandboxFailureKind::ApiCallLimit => ("api_call_limit_exceeded", false),
        SandboxFailureKind::Busy => ("operation_busy", true),
        SandboxFailureKind::ReadOnly => ("mcp_read_only", false),
        SandboxFailureKind::Transport => ("transport_unavailable", true),
        SandboxFailureKind::InvalidRequest => ("invalid_arguments", false),
    }
}

/// Returns one actionable hint for a sandbox failure category.
fn sandbox_failure_hint(kind: SandboxFailureKind) -> &'static str {
    match kind {
        SandboxFailureKind::Syntax => "Fix the JavaScript syntax at the reported line and column.",
        SandboxFailureKind::Runtime => {
            "Fix the JavaScript error shown above; codemode.search/describe expose available operations and schemas."
        }
        SandboxFailureKind::CpuLimit => {
            "Simplify loops or reduce the work performed by the script."
        }
        SandboxFailureKind::WallTimeout => {
            "Reduce awaited work or split the script into smaller calls."
        }
        SandboxFailureKind::Memory => {
            "Process fewer items at once instead of accumulating large arrays."
        }
        SandboxFailureKind::ApiCallLimit => {
            "Reduce linguist.request/linguist.op calls or combine reads with codemode.search."
        }
        SandboxFailureKind::Busy => "Retry shortly when MCP capacity is free.",
        SandboxFailureKind::ReadOnly => "This MCP token is read-only; use read operations.",
        SandboxFailureKind::Transport => {
            "Upstream transport is unavailable; retry idempotent reads and re-read before retrying writes."
        }
        SandboxFailureKind::InvalidRequest => "Check the helper signature and argument names.",
        SandboxFailureKind::Other => {
            "Check the error message and retry only idempotent operations."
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
    request_id: &str,
) -> Result<Value, ToolParamError> {
    let requested = validate_typed_tool_args(args)?;
    let canonical =
        resolve_operation_name(policy, requested).unwrap_or_else(|| requested.to_string());
    let wall_limit = std::time::Duration::from_millis(mcp.config().wall_timeout_ms.max(100));
    let remaining = wall_limit.saturating_sub(started.elapsed());
    let result = tokio::time::timeout(
        remaining,
        run_typed_operation(mcp, policy, &canonical, args),
    )
    .await;
    let catalog = catalog_operations().any(|route| route.id == canonical);
    let (mut envelope, is_error) =
        typed_operation_envelope(result, catalog, policy, requested, &canonical, request_id);
    if is_error && let Some(error) = envelope.get_mut("error").and_then(Value::as_object_mut) {
        error.insert("requestId".to_string(), json!(request_id));
    }
    let (text, truncated) = serialize_envelope(envelope, mcp.config().max_output_chars);
    let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    info!(
        tool = "execute",
        operation = canonical.as_str(),
        duration_ms,
        api_calls = 0,
        truncated,
        is_error,
        request_id,
        "MCP typed operation completed"
    );
    Ok(tool_result(&text, is_error, MAX_TOOL_RESULT_BYTES))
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

/// Builds a rich error object for a typed operation failure.
fn typed_failure_envelope(
    code: &str,
    message: &str,
    retryable: bool,
    hint: Option<String>,
    expected: Option<Value>,
    example: Option<Value>,
    suggestions: Option<Vec<String>>,
) -> Value {
    let mut error = json!({
        "code": code,
        "message": sanitize_diagnostic(message, 800),
        "retryable": retryable,
    });
    if let Some(hint) = hint {
        error["hint"] = json!(hint);
    }
    if let Some(expected) = expected {
        error["expected"] = expected;
    }
    if let Some(example) = example {
        error["example"] = example;
    }
    if let Some(suggestions) = suggestions {
        error["suggestions"] = json!(suggestions);
    }
    json!({ "ok": false, "error": error })
}

/// Maps an operation result or timeout to the stable MCP result envelope.
#[allow(clippy::too_many_lines)]
fn typed_operation_envelope(
    result: Result<
        Result<crate::mcp::dispatcher::McpApiResponse, TypedOperationFailure>,
        tokio::time::error::Elapsed,
    >,
    catalog: bool,
    policy: McpAccessPolicy,
    requested: &str,
    canonical: &str,
    _request_id: &str,
) -> (Value, bool) {
    match result {
        Ok(Ok(mut response)) if response.is_ok() => {
            sanitize_json_value(&mut response.body);
            (json!({ "ok": true, "data": response.body }), false)
        }
        Ok(Ok(mut response)) if catalog => {
            sanitize_json_value(&mut response.body);
            let (code, retryable) = classify_http_status(response.status);
            let body_code = response.body["error"].as_str().unwrap_or(code);
            let message = response.body["message"]
                .as_str()
                .unwrap_or("The catalog operation could not be completed.")
                .to_string();
            let hint = catalog_hint(canonical, &response.body);
            let mut error = json!({
                "code": body_code,
                "message": sanitize_diagnostic(&message, 800),
                "status": response.status,
                "body": response.body,
                "retryable": retryable,
            });
            if let Some(hint) = hint {
                error["hint"] = json!(hint);
            }
            (json!({ "ok": false, "error": error }), true)
        }
        Ok(Ok(mut response)) => {
            sanitize_json_value(&mut response.body);
            let (status_code, retryable) = classify_http_status(response.status);
            let code = stable_operation_error_code(&response.body).unwrap_or(status_code);
            let message = response.body["message"]
                .as_str()
                .unwrap_or(
                    "The operation could not be completed; check its arguments or try again later.",
                )
                .to_string();
            let expected = describe_operation(policy, canonical).and_then(|doc| {
                doc.get("signature")
                    .cloned()
                    .or_else(|| doc.get("arguments").cloned())
            });
            let example =
                describe_operation(policy, canonical).and_then(|doc| doc.get("example").cloned());
            let hint = expected
                .as_ref()
                .map(|_| "Check the operation signature and argument names.".to_string());
            (
                typed_failure_envelope(
                    code,
                    &message,
                    retryable || response.status == 429 || response.status >= 500,
                    hint,
                    expected,
                    example,
                    None,
                ),
                true,
            )
        }
        Ok(Err(TypedOperationFailure::Capacity)) => (
            json!({
                "ok": false,
                "error": {
                    "code": "operation_busy",
                    "message": "MCP operation capacity is saturated; retry shortly.",
                    "retryable": true
                }
            }),
            true,
        ),
        Ok(Err(TypedOperationFailure::Execution(error))) => {
            let message = error.to_string();
            let lower = message.to_ascii_lowercase();
            let described = describe_operation(policy, canonical);
            let expected = described.as_ref().and_then(|doc| {
                doc.get("signature")
                    .cloned()
                    .or_else(|| doc.get("arguments").cloned())
            });
            let example = described
                .as_ref()
                .and_then(|doc| doc.get("example").cloned())
                .or_else(|| lookup_id(canonical).map(|operation| json!(operation.example)));
            let suggestions = if lower.contains("unknown mcp operation") {
                Some(suggest_operation_ids(policy, requested, 3))
            } else {
                None
            };
            let hint = if suggestions.is_some() {
                Some(format!(
                    "Call search({{q:'{requested}',detail:true}}) or codemode.search('{requested}') for matching operations."
                ))
            } else if let Some(example) = &example {
                Some(format!("Example: {example}"))
            } else {
                Some("Call search({q:'...',detail:true}) or codemode.describe(op) for the argument schema.".to_string())
            };
            (
                typed_failure_envelope(
                    "invalid_operation",
                    &message,
                    false,
                    hint,
                    expected,
                    example,
                    suggestions,
                ),
                true,
            )
        }
        Err(_) => (
            json!({
                "ok": false,
                "error": {
                    "code": "operation_timeout",
                    "message": "Operation exceeded the configured wall-clock limit",
                    "retryable": !catalog
                }
            }),
            true,
        ),
    }
}

/// Builds a workflow hint for a failed catalog operation.
fn catalog_hint(operation: &str, body: &Value) -> Option<String> {
    let lower = operation.to_ascii_lowercase();
    if body["error"].as_str() == Some("invalid_payload")
        || body["error"].as_str() == Some("invalid_query")
    {
        return Some(format!(
            "Check argument names and types; use search({{q:'{operation}',detail:true}}) for the exact schema."
        ));
    }
    if lower.starts_with("update") {
        return Some(
            "Read the current entry with get*Detail for expectedRevision, then retry the update."
                .to_string(),
        );
    }
    None
}

/// Maps known service failures to stable public codes.
fn stable_operation_error_code(body: &Value) -> Option<&'static str> {
    match body.get("error").and_then(Value::as_str) {
        Some("invalid_query") => Some("invalid_query"),
        Some("billing_unavailable") => Some("billing_unavailable"),
        Some("request_not_found") => Some("request_not_found"),
        Some("unauthorized") => Some("unauthorized"),
        Some("mcp_read_only") => Some("mcp_read_only"),
        Some("mcp_scope_denied" | "mcp_destructive_denied") => Some("forbidden"),
        _ => None,
    }
}
