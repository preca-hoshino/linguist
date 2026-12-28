//! Stateless MCP Streamable HTTP transport (`POST /mcp`) and JSON-RPC 2.0 router.

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Extension, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::mcp::auth::{McpAccessPolicy, McpRequestContext};
use crate::mcp::spec::{LINGUIST_DTS, openapi_summary_json_for_policy};
use crate::mcp::tools::{call_tool, list_tools_value};
use crate::state::AppState;

/// Supported MCP protocol versions (newest preferred).
const SUPPORTED_PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

/// Resource URI for the `linguist.d.ts` script authoring contract.
const RESOURCE_DTS_URI: &str = "linguist://contract/linguist.d.ts";

/// Resource URI for compact `OpenAPI` endpoint summary.
const RESOURCE_SUMMARY_URI: &str = "linguist://openapi/summary";

/// Inbound JSON-RPC 2.0 message envelope.
#[derive(Debug, Deserialize)]
struct JsonRpcRequest {
    /// JSON-RPC protocol version (must be `"2.0"`).
    jsonrpc: String,
    /// Request identifier (`None` for notifications).
    #[serde(default)]
    id: Option<Value>,
    /// JSON-RPC method name.
    method: String,
    /// Optional method parameters.
    #[serde(default)]
    params: Option<Value>,
}

/// Handles `POST /mcp` Streamable HTTP JSON-RPC requests and batches.
pub(super) async fn post_handler(
    State(state): State<AppState>,
    Extension(ctx): Extension<McpRequestContext>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if let Some(proto_ver) = headers
        .get("mcp-protocol-version")
        .and_then(|v| v.to_str().ok())
    {
        let trimmed = proto_ver.trim();
        if !trimmed.is_empty() && !SUPPORTED_PROTOCOL_VERSIONS.contains(&trimmed) {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": {
                        "code": -32600,
                        "message": format!("Unsupported MCP-Protocol-Version '{trimmed}'")
                    }
                })),
            )
                .into_response();
        }
    }

    let Some(mcp) = state.mcp.as_ref() else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "mcp_disabled" })),
        )
            .into_response();
    };

    let parsed: Value = match serde_json::from_slice(&body) {
        Ok(val) => val,
        Err(err) => {
            return json_rpc_http_response(
                StatusCode::OK,
                json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": {
                        "code": -32700,
                        "message": format!("Parse error: {err}")
                    }
                }),
            );
        }
    };

    if let Some(batch) = parsed.as_array() {
        if batch.is_empty() {
            return json_rpc_http_response(
                StatusCode::OK,
                json_rpc_error(&Value::Null, -32600, "Invalid Request: empty batch"),
            );
        }
        let mut responses = Vec::new();
        for item in batch {
            if let Some(resp) = handle_single_message(mcp, ctx.policy, item.clone()).await {
                responses.push(resp);
            }
        }
        if responses.is_empty() {
            return accepted_response();
        }
        return json_rpc_http_response(StatusCode::OK, Value::Array(responses));
    }

    match handle_single_message(mcp, ctx.policy, parsed).await {
        Some(resp) => json_rpc_http_response(StatusCode::OK, resp),
        None => accepted_response(),
    }
}

/// Handles `GET /mcp` and `DELETE /mcp` (not used in stateless Streamable HTTP).
pub(super) async fn method_not_allowed_handler() -> Response {
    let mut resp = (
        StatusCode::METHOD_NOT_ALLOWED,
        Json(json!({
            "error": "method_not_allowed",
            "message": "Stateless Streamable HTTP MCP accepts POST requests on this endpoint"
        })),
    )
        .into_response();
    resp.headers_mut()
        .insert(header::ALLOW, HeaderValue::from_static("POST, OPTIONS"));
    resp
}

/// Processes a single JSON-RPC 2.0 request or notification; returns `None` for notifications.
pub(crate) async fn handle_single_message(
    mcp: &crate::mcp::McpRuntime,
    policy: McpAccessPolicy,
    raw: Value,
) -> Option<Value> {
    let req: JsonRpcRequest = match serde_json::from_value(raw) {
        Ok(r) => r,
        Err(err) => {
            return Some(json_rpc_error(
                &Value::Null,
                -32600,
                format!("Invalid Request: {err}"),
            ));
        }
    };

    if req.jsonrpc != "2.0" {
        return req
            .id
            .map(|id| json_rpc_error(&id, -32600, "Invalid Request: jsonrpc must be '2.0'"));
    }

    let is_notification = req.id.is_none();
    if is_notification {
        // Standard MCP notifications (`notifications/initialized`, `notifications/cancelled`, etc.)
        return None;
    }

    let id = req.id.unwrap_or(Value::Null);
    let params = req.params.unwrap_or_else(|| json!({}));

    let result = match req.method.as_str() {
        "initialize" => Ok(handle_initialize(&params)),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(list_tools_value(policy)),
        "tools/call" => handle_tools_call(mcp, policy, &params).await,
        "resources/list" => Ok(handle_resources_list()),
        "resources/read" => handle_resources_read(&params, policy),
        other => Err((-32601, format!("Method not found: '{other}'"))),
    };

    Some(match result {
        Ok(res) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": res
        }),
        Err((code, message)) => json_rpc_error(&id, code, message),
    })
}

/// Negotiates MCP protocol version and returns server capabilities and Code Mode instructions.
fn handle_initialize(params: &Value) -> Value {
    let requested = params
        .get("protocolVersion")
        .and_then(Value::as_str)
        .unwrap_or("");
    let negotiated = if SUPPORTED_PROTOCOL_VERSIONS.contains(&requested) {
        requested
    } else {
        SUPPORTED_PROTOCOL_VERSIONS[0]
    };

    json!({
        "protocolVersion": negotiated,
        "capabilities": {
            "tools": { "listChanged": false },
            "resources": { "subscribe": false, "listChanged": false }
        },
        "serverInfo": {
            "name": "linguist-api-mcp",
            "version": env!("CARGO_PKG_VERSION")
        },
        "instructions": "For common reads, call `execute` directly with `{op:'system.health'}`, `{op:'core.runtime'}`, `{op:'logs.recent',args:{...}}`, `{op:'logs.investigate',args:{range:'24h'}}`, `{op:'mcp.logs.recent',args:{...}}`, `{op:'billing.attempts',args:{requestUid:'...'}}`, `{op:'billing.compare',args:{...}}`, `{op:'catalog.resolve',args:{id:'...'}}`, or `{op:'read.batch',args:{operations:[...]}}`; do not search first. Use `search({q,detail:true,limit?})` when the operation ID or query shape is unknown. Execute accepts flat catalog query/body fields or `{query?,body?}`; `fields` supports dotted paths; `view:'summary'` trims heavy fields. Code Mode `{code}` may be enabled/disabled per Admin MCP permissions and provides `codemode.spec()/search()/describe()/run()` plus `linguist.request()/op()`; both search and execute snippets can discover operations inside the script. Typed results use `{ok,data}` with optional `meta` or `{ok:false,error:{code,message,hint?,retryable?,requestId?}}`. Catalog script writes must still be validated via POST /api/v1/catalog/scripts/validate; read resource `linguist://contract/linguist.d.ts` for script authoring types."
    })
}

/// Dispatches `tools/call` to [`call_tool`].
async fn handle_tools_call(
    mcp: &crate::mcp::McpRuntime,
    policy: McpAccessPolicy,
    params: &Value,
) -> Result<Value, (i32, String)> {
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return Err((
            -32602,
            "Missing required string parameter 'name'".to_string(),
        ));
    };
    let arguments = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));

    call_tool(mcp, policy, name, &arguments)
        .await
        .map_err(|err| (-32602, err.message))
}

/// Returns available MCP resources (`linguist.d.ts` and `OpenAPI` summary).
fn handle_resources_list() -> Value {
    json!({
        "resources": [
            {
                "uri": RESOURCE_DTS_URI,
                "name": "linguist.d.ts",
                "description": "Linguist TypeScript/JavaScript lifecycle hook and billing authoring contract",
                "mimeType": "text/typescript"
            },
            {
                "uri": RESOURCE_SUMMARY_URI,
                "name": "openapi-summary.json",
                "description": "Compact index of all MCP-accessible Linguist control-plane API endpoints",
                "mimeType": "application/json"
            }
        ]
    })
}

/// Reads the requested MCP resource by `uri`.
fn handle_resources_read(params: &Value, policy: McpAccessPolicy) -> Result<Value, (i32, String)> {
    let Some(uri) = params.get("uri").and_then(Value::as_str) else {
        return Err((
            -32602,
            "Missing required string parameter 'uri'".to_string(),
        ));
    };

    match uri {
        RESOURCE_DTS_URI => Ok(json!({
            "contents": [{
                "uri": RESOURCE_DTS_URI,
                "mimeType": "text/typescript",
                "text": LINGUIST_DTS
            }]
        })),
        RESOURCE_SUMMARY_URI => Ok(json!({
            "contents": [{
                "uri": RESOURCE_SUMMARY_URI,
                "mimeType": "application/json",
                "text": openapi_summary_json_for_policy(policy)
            }]
        })),
        _ => Err((-32602, format!("Unknown resource URI '{uri}'"))),
    }
}

/// Builds a JSON-RPC 2.0 error envelope.
fn json_rpc_error(id: &Value, code: i32, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message.into()
        }
    })
}

/// Builds a `200 OK` `application/json` response with `Cache-Control: no-store`.
fn json_rpc_http_response(status: StatusCode, body: Value) -> Response {
    let mut resp = (status, Json(body)).into_response();
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

/// Builds a `202 Accepted` empty response for JSON-RPC notifications.
fn accepted_response() -> Response {
    let mut resp = StatusCode::ACCEPTED.into_response();
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}
