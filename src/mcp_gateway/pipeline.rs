//! Downstream HTTP MCP gateway handlers, binding resolution, and `onMcp*` script pipeline.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::catalog::RuntimeCatalog;
use crate::models::{
    McpEndpointBindingConfig, McpEndpointConfig, McpRequestLogRecord, McpServerConfig,
};
use crate::realtime::LiveMcpRequest;
use crate::state::AppState;

use super::transport::{UpstreamMcpResponse, call_upstream};

/// Optional `?token=` query parameter for legacy MCP clients.
#[derive(Debug, Default, Deserialize)]
pub struct TokenQuery {
    /// Optional token when `allow_query_token` is enabled on the endpoint.
    #[serde(default)]
    pub token: Option<String>,
}

/// Extracts bearer token from `Authorization` header or optional `?token=`.
fn extract_endpoint_token(
    headers: &HeaderMap,
    query: &TokenQuery,
    allow_query: bool,
) -> Option<String> {
    if let Some(auth) = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    {
        let trimmed = auth.trim();
        if let Some(token) = trimmed
            .strip_prefix("Bearer ")
            .or_else(|| trimmed.strip_prefix("bearer "))
        {
            let t = token.trim();
            if !t.is_empty() {
                return Some(t.to_string());
            }
        }
    }
    if allow_query
        && let Some(t) = query
            .token
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        return Some(t.to_string());
    }
    None
}

/// Verifies endpoint auth and returns the active `McpEndpointConfig`.
#[allow(clippy::result_large_err)]
fn authenticate_endpoint<'a>(
    catalog: &'a RuntimeCatalog,
    slug: &str,
    headers: &HeaderMap,
    query: &TokenQuery,
) -> Result<&'a McpEndpointConfig, Response> {
    let Some(ep) = catalog.find_mcp_endpoint_by_slug(slug) else {
        return Err(jsonrpc_http_error(
            StatusCode::UNAUTHORIZED,
            None,
            -32001,
            "Invalid MCP endpoint or credentials",
        ));
    };
    let Some(token) = extract_endpoint_token(headers, query, ep.allow_query_token) else {
        return Err(jsonrpc_http_error(
            StatusCode::UNAUTHORIZED,
            None,
            -32001,
            "Missing MCP endpoint bearer token",
        ));
    };
    if !catalog.verify_mcp_endpoint_key(slug, &token) {
        return Err(jsonrpc_http_error(
            StatusCode::UNAUTHORIZED,
            None,
            -32001,
            "Invalid MCP endpoint credentials",
        ));
    }
    Ok(ep)
}

/// Handles `POST /mcp/{endpoint_slug}` (JSON-RPC 2.0 Streamable HTTP entrypoint).
#[allow(clippy::too_many_lines)]
pub async fn handle_mcp_post(
    State(state): State<AppState>,
    Path(endpoint_slug): Path<String>,
    Query(query): Query<TokenQuery>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let t_start = Instant::now();
    let catalog = state.catalog.load_full();
    let ep = match authenticate_endpoint(&catalog, &endpoint_slug, &headers, &query) {
        Ok(ep) => ep.clone(),
        Err(resp) => return resp,
    };

    let req_bytes = i64::try_from(serde_json::to_vec(&body).map_or(0, |v| v.len())).unwrap_or(0);
    let rpc_id = body.get("id").cloned();
    let method = body
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if method.is_empty() {
        return jsonrpc_http_error(
            StatusCode::BAD_REQUEST,
            rpc_id,
            -32600,
            "Missing JSON-RPC 'method'",
        );
    }

    let call_kind = classify_call_kind(&method);
    let tool_name = if method == "tools/call" {
        body.pointer("/params/name")
            .and_then(Value::as_str)
            .map(str::to_string)
    } else {
        None
    };

    if method == "initialize" {
        return handle_initialize(&ep, rpc_id);
    }

    if method == "notifications/initialized" || method.starts_with("notifications/") {
        return StatusCode::ACCEPTED.into_response();
    }

    if method == "ping" {
        return Json(json!({ "jsonrpc": "2.0", "id": rpc_id, "result": {} })).into_response();
    }

    if method == "tools/list" {
        return handle_tools_list(&state, &catalog, &ep, rpc_id).await;
    }

    // Resolve target binding & upstream tool name
    let Some((binding, primary_server, upstream_tool_name)) =
        resolve_binding_for_request(&catalog, &ep, tool_name.as_deref())
    else {
        return jsonrpc_http_error(
            StatusCode::NOT_FOUND,
            rpc_id,
            -32601,
            "No enabled MCP upstream binding matched this request",
        );
    };

    // Enforce allow/deny tool filters
    if let Some(ref t_name) = upstream_tool_name
        && !is_tool_allowed(&binding, t_name)
    {
        return jsonrpc_http_error(
            StatusCode::FORBIDDEN,
            rpc_id,
            -32003,
            &format!("Tool '{t_name}' is not permitted on this MCP endpoint"),
        );
    }

    execute_forwarded_rpc(
        &state,
        &catalog,
        &ep,
        &binding,
        &primary_server,
        body,
        rpc_id,
        &method,
        call_kind,
        tool_name,
        upstream_tool_name,
        req_bytes,
        t_start,
    )
    .await
}

/// Handles `GET /mcp/{endpoint_slug}` (Streamable HTTP optional SSE notification stream).
pub async fn handle_mcp_get(
    State(state): State<AppState>,
    Path(endpoint_slug): Path<String>,
    Query(query): Query<TokenQuery>,
    headers: HeaderMap,
) -> Response {
    let catalog = state.catalog.load_full();
    if let Err(resp) = authenticate_endpoint(&catalog, &endpoint_slug, &headers, &query) {
        return resp;
    }
    (
        StatusCode::METHOD_NOT_ALLOWED,
        Json(json!({ "error": "GET SSE stream is not opened on stateless endpoint" })),
    )
        .into_response()
}

/// Handles `DELETE /mcp/{endpoint_slug}` (Streamable HTTP session termination).
pub async fn handle_mcp_delete(
    State(state): State<AppState>,
    Path(endpoint_slug): Path<String>,
    Query(query): Query<TokenQuery>,
    headers: HeaderMap,
) -> Response {
    let catalog = state.catalog.load_full();
    if let Err(resp) = authenticate_endpoint(&catalog, &endpoint_slug, &headers, &query) {
        return resp;
    }
    StatusCode::NO_CONTENT.into_response()
}

/// Handles `GET /mcp/{endpoint_slug}/tools` (convenient REST tool discovery).
pub async fn handle_rest_list_tools(
    State(state): State<AppState>,
    Path(endpoint_slug): Path<String>,
    Query(query): Query<TokenQuery>,
    headers: HeaderMap,
) -> Response {
    let catalog = state.catalog.load_full();
    let ep = match authenticate_endpoint(&catalog, &endpoint_slug, &headers, &query) {
        Ok(ep) => ep.clone(),
        Err(resp) => return resp,
    };
    handle_tools_list(&state, &catalog, &ep, Some(Value::from(1))).await
}

/// Handles `POST /mcp/{endpoint_slug}/tools/{tool_name}` (convenient REST tool call).
pub async fn handle_rest_call_tool(
    State(state): State<AppState>,
    Path((endpoint_slug, tool_name)): Path<(String, String)>,
    Query(query): Query<TokenQuery>,
    headers: HeaderMap,
    Json(arguments): Json<Value>,
) -> Response {
    let wrapped = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {
            "name": tool_name,
            "arguments": arguments,
        }
    });
    handle_mcp_post(
        State(state),
        Path(endpoint_slug),
        Query(query),
        headers,
        Json(wrapped),
    )
    .await
}

/// Responds to `initialize` with unified gateway capabilities.
#[allow(clippy::needless_pass_by_value)]
fn handle_initialize(ep: &McpEndpointConfig, rpc_id: Option<Value>) -> Response {
    let session_id = format!("gw_mcp_{}", Uuid::new_v4().simple());
    let result = json!({
        "jsonrpc": "2.0",
        "id": rpc_id,
        "result": {
            "protocolVersion": "2025-11-25",
            "capabilities": {
                "tools": { "listChanged": false }
            },
            "serverInfo": {
                "name": format!("linguist-mcp-{}", ep.slug),
                "version": env!("CARGO_PKG_VERSION"),
            }
        }
    });
    let mut resp = Json(result).into_response();
    if let Ok(val) = axum::http::HeaderValue::from_str(&session_id) {
        resp.headers_mut().insert("mcp-session-id", val);
    }
    resp.headers_mut().insert(
        "mcp-protocol-version",
        axum::http::HeaderValue::from_static("2025-11-25"),
    );
    resp
}

/// Aggregates `tools/list` across all enabled bindings on `ep`.
async fn handle_tools_list(
    state: &AppState,
    catalog: &RuntimeCatalog,
    ep: &McpEndpointConfig,
    rpc_id: Option<Value>,
) -> Response {
    let mut tools = Vec::new();
    for binding in &ep.bindings {
        if !binding.enabled {
            continue;
        }
        let Some(server) = catalog.find_mcp_server(&binding.mcp_server_id) else {
            continue;
        };
        if !server.enabled {
            continue;
        }

        let cached_tools = if let Some(pool) = state.db_pool.as_ref() {
            sqlx::query_scalar::<_, Value>(
                "SELECT tools_json FROM mcp_server_capabilities WHERE mcp_server_id = $1",
            )
            .bind(&server.id)
            .fetch_optional(pool)
            .await
            .ok()
            .flatten()
        } else {
            None
        };

        let mut server_tools = cached_tools
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default();

        if server_tools.is_empty() {
            let probe_req =
                json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} });
            if let Ok(up) = call_upstream(state, server, &probe_req, &HashMap::new(), 10_000).await
                && let Some(arr) = up.body.pointer("/result/tools").and_then(Value::as_array)
            {
                server_tools.clone_from(arr);
            }
        }

        for mut tool in server_tools {
            let Some(orig_name) = tool.get("name").and_then(Value::as_str).map(str::to_string)
            else {
                continue;
            };
            if !is_tool_allowed(binding, &orig_name) {
                continue;
            }
            if binding.read_only_only
                && !tool
                    .pointer("/annotations/readOnlyHint")
                    .or_else(|| tool.get("readOnlyHint"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
            {
                continue;
            }
            if !binding.namespace_prefix.is_empty()
                && let Some(obj) = tool.as_object_mut()
            {
                obj.insert(
                    "name".to_string(),
                    Value::String(format!("{}{orig_name}", binding.namespace_prefix)),
                );
            }
            tools.push(tool);
        }
    }

    Json(json!({
        "jsonrpc": "2.0",
        "id": rpc_id,
        "result": { "tools": tools }
    }))
    .into_response()
}

/// Executes a forwarded JSON-RPC request through the `onMcp*` script pipeline and upstream transport.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
async fn execute_forwarded_rpc(
    state: &AppState,
    catalog: &Arc<RuntimeCatalog>,
    ep: &McpEndpointConfig,
    binding: &McpEndpointBindingConfig,
    primary_server: &McpServerConfig,
    mut body: Value,
    rpc_id: Option<Value>,
    method: &str,
    call_kind: &'static str,
    tool_name: Option<String>,
    upstream_tool_name: Option<String>,
    req_bytes: i64,
    t_start: Instant,
) -> Response {
    let parent_uid = Uuid::new_v4();
    let started_at = Utc::now();
    let jsonrpc_id_str = rpc_id
        .as_ref()
        .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string));

    state.realtime.start_mcp_request(LiveMcpRequest {
        request_uid: parent_uid,
        attempt_uid: None,
        version: 1,
        phase: "received".into(),
        created_at: started_at,
        updated_at: started_at,
        mcp_endpoint_id: ep.id.clone(),
        mcp_endpoint_slug: ep.slug.clone(),
        mcp_endpoint_name: ep.name.clone(),
        mcp_endpoint_icon: ep.icon.clone(),
        mcp_server_id: primary_server.id.clone(),
        mcp_server_slug: primary_server.slug.clone(),
        mcp_server_name: primary_server.name.clone(),
        mcp_server_icon: primary_server.icon.clone(),
        transport_type: primary_server.transport_type.as_str().to_string(),
        rpc_method: method.to_string(),
        tool_name: tool_name.clone(),
        attempt_index: 1,
        status_code: None,
        error_layer: None,
        is_stream: false,
    });

    // Strip namespace prefix before sending upstream
    if let Some(ref up_tool) = upstream_tool_name
        && let Some(params) = body.get_mut("params").and_then(Value::as_object_mut)
    {
        params.insert("name".to_string(), Value::String(up_tool.clone()));
    }

    let mut script_state = json!({});
    let mut timeout_ms = 30_000u64;

    // 1. onMcpIngress
    for unit in ep
        .compiled
        .units
        .iter()
        .filter(|u| u.hooks.iter().any(|h| h == "onMcpIngress"))
    {
        let ctx = json!({
            "request": {
                "requestId": parent_uid.to_string(),
                "attempt": 1,
                "method": method,
                "callKind": call_kind,
                "toolName": tool_name,
                "upstreamToolName": upstream_tool_name,
                "endpoint": ep.to_entity_info(),
                "server": primary_server.to_entity_info(),
                "body": body,
            },
            "state": script_state,
        });
        if let Ok(Some(decision)) = state
            .engine
            .execute_lifecycle_hook(unit, "onMcpIngress", &ctx)
            .await
        {
            match decision.get("kind").and_then(Value::as_str) {
                Some("reject") => {
                    let msg = decision
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("Rejected by onMcpIngress");
                    let code = decision
                        .get("rpcErrorCode")
                        .and_then(Value::as_i64)
                        .and_then(|c| i32::try_from(c).ok())
                        .unwrap_or(-32003);
                    state.realtime.update_mcp_request(parent_uid, |item| {
                        item.phase = "failed".into();
                        item.status_code = Some(403);
                        item.error_layer = Some("gateway".into());
                    });
                    return jsonrpc_http_error(StatusCode::FORBIDDEN, rpc_id, code, msg);
                }
                Some("respondLocal") => {
                    let result = decision.get("result").cloned().unwrap_or_else(|| json!({}));
                    let resp_body = json!({ "jsonrpc": "2.0", "id": rpc_id, "result": result });
                    state.realtime.update_mcp_request(parent_uid, |item| {
                        item.phase = "completed".into();
                        item.status_code = Some(200);
                    });
                    return Json(resp_body).into_response();
                }
                Some("continue") => {
                    if let Some(t) = decision.get("timeoutMs").and_then(Value::as_u64) {
                        timeout_ms = timeout_ms.min(t.max(100));
                    }
                    if let Some(patch) = decision.get("statePatch").and_then(Value::as_object)
                        && let Some(obj) = script_state.as_object_mut()
                    {
                        for (k, v) in patch {
                            obj.insert(k.clone(), v.clone());
                        }
                    }
                }
                _ => {}
            }
        }
    }

    let binding_ms = t_start.elapsed().as_secs_f64() * 1000.0;
    let mut candidates: Vec<(McpServerConfig, bool)> = vec![(primary_server.clone(), false)];
    if let Some(ref fb_id) = binding.fallback_server_id
        && let Some(fb) = catalog.find_mcp_server(fb_id)
        && fb.enabled
    {
        candidates.push((fb.clone(), true));
    }

    for (idx, (server, is_fallback)) in candidates.iter().enumerate() {
        let attempt_index = i16::try_from(idx + 1).unwrap_or(1);
        let attempt_uid = Uuid::new_v4();
        let attempt_start = Instant::now();
        let mut extra_headers = HashMap::new();

        // 2. onMcpPrepareAttempt
        for unit in server
            .compiled
            .units
            .iter()
            .filter(|u| u.hooks.iter().any(|h| h == "onMcpPrepareAttempt"))
        {
            let ctx = json!({
                "request": {
                    "requestId": parent_uid.to_string(),
                    "attemptId": attempt_uid.to_string(),
                    "attempt": attempt_index,
                    "method": method,
                    "toolName": tool_name,
                    "upstreamToolName": upstream_tool_name,
                    "body": body,
                },
                "server": server.to_provider_info(),
                "state": script_state,
            });
            if let Ok(Some(decision)) = state
                .engine
                .execute_lifecycle_hook(unit, "onMcpPrepareAttempt", &ctx)
                .await
                && let Some(hdrs) = decision
                    .pointer("/patch/headers")
                    .or_else(|| decision.pointer("/request/headers"))
                    .and_then(Value::as_object)
            {
                for (k, v) in hdrs {
                    if let Some(s) = v.as_str() {
                        extra_headers.insert(k.clone(), s.to_string());
                    }
                }
            }
        }
        let attempt_prep_ms = attempt_start.elapsed().as_secs_f64() * 1000.0;

        state.realtime.update_mcp_request(parent_uid, |item| {
            item.phase = "invoking".into();
            item.attempt_uid = Some(attempt_uid);
            item.attempt_index = u16::try_from(attempt_index).unwrap_or(1);
            item.mcp_server_id.clone_from(&server.id);
            item.mcp_server_slug.clone_from(&server.slug);
            item.mcp_server_name.clone_from(&server.name);
            item.mcp_server_icon.clone_from(&server.icon);
            item.transport_type = server.transport_type.as_str().to_string();
        });

        match call_upstream(state, server, &body, &extra_headers, timeout_ms).await {
            Ok(up) => {
                let final_body = restore_rpc_id(up.body.clone(), rpc_id.clone());
                let (rpc_error_code, tool_is_error, error_layer, status_code, upstream_outcome) =
                    classify_mcp_response(&up, &final_body);

                let total_duration_ms = t_start.elapsed().as_secs_f64() * 1000.0;
                let resp_bytes =
                    i64::try_from(serde_json::to_vec(&final_body).map_or(0, |v| v.len()))
                        .unwrap_or(0);

                state.realtime.update_mcp_request(parent_uid, |item| {
                    item.phase = if error_layer.is_some() {
                        "failed".into()
                    } else {
                        "completed".into()
                    };
                    item.status_code = Some(u16::try_from(status_code).unwrap_or(200));
                    item.error_layer.clone_from(&error_layer);
                    item.is_stream = up.is_stream;
                });

                emit_mcp_log(
                    state,
                    McpRequestLogRecord {
                        request_uid: attempt_uid,
                        parent_request_uid: Some(parent_uid),
                        attempt_index,
                        is_fallback: *is_fallback,
                        started_at,
                        created_at: Utc::now(),
                        mcp_endpoint_id: Some(ep.id.clone()),
                        mcp_server_id: server.id.clone(),
                        mcp_tool_id: upstream_tool_name
                            .as_deref()
                            .and_then(|t| server.tool_overrides.iter().find(|o| o.slug == t))
                            .map(|o| o.id.clone()),
                        call_kind: call_kind.to_string(),
                        transport_type: server.transport_type.as_str().to_string(),
                        is_stream: up.is_stream,
                        mcp_session_id: up.upstream_session_id,
                        protocol_version: up.protocol_version,
                        jsonrpc_id: jsonrpc_id_str.clone(),
                        rpc_method: method.to_string(),
                        tool_name: tool_name.clone(),
                        upstream_tool_name: upstream_tool_name.clone(),
                        resource_uri: body
                            .pointer("/params/uri")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                        prompt_name: body
                            .pointer("/params/name")
                            .and_then(Value::as_str)
                            .filter(|_| method == "prompts/get")
                            .map(str::to_string),
                        status_code,
                        upstream_status_code: up.upstream_status_code,
                        rpc_error_code,
                        tool_is_error,
                        error_layer,
                        upstream_outcome: Some(upstream_outcome),
                        downstream_status_code: Some(status_code),
                        downstream_outcome: Some("delivered".to_string()),
                        request_bytes: req_bytes,
                        response_bytes: resp_bytes,
                        stream_event_count: up.stream_event_count,
                        total_duration_ms,
                        gateway_overhead_ms: binding_ms + attempt_prep_ms,
                        binding_ms,
                        attempt_prep_ms,
                        session_init_ms: 0.0,
                        upstream_first_byte_ms: up.first_byte_ms,
                        script_state: script_state.clone(),
                        error_message: None,
                        request_headers: None,
                        request_body: Some(body),
                        response_body: Some(final_body.clone()),
                        stderr_excerpt: up.stderr_excerpt,
                        truncated: false,
                    },
                );

                return Json(final_body).into_response();
            }
            Err(err) => {
                let err_msg = format!("{err:#}");
                let has_next = idx + 1 < candidates.len();
                let total_duration_ms = t_start.elapsed().as_secs_f64() * 1000.0;
                emit_mcp_log(
                    state,
                    McpRequestLogRecord {
                        request_uid: attempt_uid,
                        parent_request_uid: Some(parent_uid),
                        attempt_index,
                        is_fallback: *is_fallback,
                        started_at,
                        created_at: Utc::now(),
                        mcp_endpoint_id: Some(ep.id.clone()),
                        mcp_server_id: server.id.clone(),
                        mcp_tool_id: None,
                        call_kind: call_kind.to_string(),
                        transport_type: server.transport_type.as_str().to_string(),
                        is_stream: false,
                        mcp_session_id: None,
                        protocol_version: None,
                        jsonrpc_id: jsonrpc_id_str.clone(),
                        rpc_method: method.to_string(),
                        tool_name: tool_name.clone(),
                        upstream_tool_name: upstream_tool_name.clone(),
                        resource_uri: None,
                        prompt_name: None,
                        status_code: 502,
                        upstream_status_code: None,
                        rpc_error_code: None,
                        tool_is_error: false,
                        error_layer: Some("transport".to_string()),
                        upstream_outcome: Some("transport_error".to_string()),
                        downstream_status_code: Some(if has_next { 200 } else { 502 }),
                        downstream_outcome: Some(if has_next {
                            "fallback_retry".to_string()
                        } else {
                            "error".to_string()
                        }),
                        request_bytes: req_bytes,
                        response_bytes: 0,
                        stream_event_count: 0,
                        total_duration_ms,
                        gateway_overhead_ms: binding_ms + attempt_prep_ms,
                        binding_ms,
                        attempt_prep_ms,
                        session_init_ms: 0.0,
                        upstream_first_byte_ms: 0.0,
                        script_state: script_state.clone(),
                        error_message: Some(err_msg.clone()),
                        request_headers: None,
                        request_body: Some(body.clone()),
                        response_body: None,
                        stderr_excerpt: None,
                        truncated: false,
                    },
                );
                if has_next {
                    continue;
                }
                state.realtime.update_mcp_request(parent_uid, |item| {
                    item.phase = "failed".into();
                    item.status_code = Some(502);
                    item.error_layer = Some("transport".into());
                });
                return jsonrpc_http_error(StatusCode::BAD_GATEWAY, rpc_id, -32000, &err_msg);
            }
        }
    }

    jsonrpc_http_error(
        StatusCode::BAD_GATEWAY,
        rpc_id,
        -32000,
        "All upstream MCP servers failed",
    )
}

/// Emits a finalized MCP request log record to the async writer if active.
fn emit_mcp_log(state: &AppState, rec: McpRequestLogRecord) {
    if let Some(writer) = &state.mcp_log_writer {
        writer.try_send(rec);
    }
}

/// Classifies JSON-RPC method into `business` or `protocol`.
fn classify_call_kind(method: &str) -> &'static str {
    match method {
        "tools/call" | "resources/read" | "prompts/get" | "completion/complete" => "business",
        _ => "protocol",
    }
}

/// Resolves which binding & upstream server handles the incoming request.
fn resolve_binding_for_request(
    catalog: &RuntimeCatalog,
    ep: &McpEndpointConfig,
    tool_name: Option<&str>,
) -> Option<(McpEndpointBindingConfig, McpServerConfig, Option<String>)> {
    let mut best: Option<(
        usize,
        McpEndpointBindingConfig,
        McpServerConfig,
        Option<String>,
    )> = None;
    for b in &ep.bindings {
        if !b.enabled {
            continue;
        }
        let Some(server) = catalog.find_mcp_server(&b.mcp_server_id) else {
            continue;
        };
        if !server.enabled {
            continue;
        }
        if let Some(t) = tool_name {
            if !b.namespace_prefix.is_empty() {
                if let Some(stripped) = t.strip_prefix(&b.namespace_prefix) {
                    let prefix_len = b.namespace_prefix.len();
                    if best
                        .as_ref()
                        .is_none_or(|(best_len, _, _, _)| prefix_len > *best_len)
                    {
                        best = Some((
                            prefix_len,
                            b.clone(),
                            server.clone(),
                            Some(stripped.to_string()),
                        ));
                    }
                }
            } else if best.is_none() {
                best = Some((0, b.clone(), server.clone(), Some(t.to_string())));
            }
        } else if best.is_none() {
            best = Some((0, b.clone(), server.clone(), None));
        }
    }
    best.map(|(_, b, s, t)| (b, s, t))
}

/// Checks binding-level `allow_tools` and `deny_tools`.
fn is_tool_allowed(binding: &McpEndpointBindingConfig, tool_name: &str) -> bool {
    if binding
        .deny_tools
        .iter()
        .any(|pat| glob_match(pat, tool_name))
    {
        return false;
    }
    match &binding.allow_tools {
        Some(list) if !list.is_empty() => list.iter().any(|pat| glob_match(pat, tool_name)),
        _ => true,
    }
}

/// Simple wildcard matcher (`*` suffix or exact).
fn glob_match(pattern: &str, value: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    if let Some(prefix) = pattern.strip_suffix('*') {
        value.starts_with(prefix)
    } else {
        pattern == value
    }
}

/// Restores the downstream JSON-RPC `id` in the returned payload.
fn restore_rpc_id(mut body: Value, id: Option<Value>) -> Value {
    if let Some(obj) = body.as_object_mut()
        && let Some(id_val) = id
    {
        obj.insert("id".to_string(), id_val);
    }
    body
}

/// Classifies three-layer MCP response semantics (`transport`, `jsonrpc`, `tool`).
fn classify_mcp_response(
    up: &UpstreamMcpResponse,
    body: &Value,
) -> (Option<i32>, bool, Option<String>, i32, String) {
    if let Some(code) = up.upstream_status_code
        && code >= 400
    {
        return (
            None,
            false,
            Some("transport".into()),
            code,
            "http_error".into(),
        );
    }
    if let Some(rpc_code) = body
        .pointer("/error/code")
        .and_then(Value::as_i64)
        .and_then(|c| i32::try_from(c).ok())
    {
        return (
            Some(rpc_code),
            false,
            Some("jsonrpc".into()),
            200,
            "rpc_error".into(),
        );
    }
    let tool_is_error = body
        .pointer("/result/isError")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if tool_is_error {
        return (None, true, Some("tool".into()), 200, "tool_error".into());
    }
    (None, false, None, 200, "success".into())
}

/// Formats a JSON-RPC 2.0 error over HTTP.
#[allow(clippy::needless_pass_by_value)]
fn jsonrpc_http_error(status: StatusCode, id: Option<Value>, code: i32, message: &str) -> Response {
    (
        status,
        Json(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {
                "code": code,
                "message": message
            }
        })),
    )
        .into_response()
}
