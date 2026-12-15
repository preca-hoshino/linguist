//! Downstream HTTP MCP gateway handlers, binding resolution, and `onMcp*` script pipeline.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use anyhow::Result;
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::Utc;
use serde::Deserialize;
use serde_json::{Value, json};
use tracing::warn;
use uuid::Uuid;

use crate::catalog::RuntimeCatalog;
use crate::models::{
    McpEndpointConfig, McpRequestLogRecord, McpRouteBindingDecl, McpServerConfig, McpTransportType,
};
use crate::realtime::LiveMcpRequest;
use crate::state::AppState;

use super::hooks::{
    McpIngressDecision, McpListToolsExit, McpPrepareExit, McpRouteExit, McpUpstreamErrorDecision,
    apply_mcp_request_patch, format_hook_error, merge_state_patch, run_mcp_billing_hooks,
    run_mcp_finalize_hooks, run_mcp_list_tools_hooks, run_mcp_prepare_attempt_hooks,
    run_mcp_response_hooks, run_mcp_route_hooks, run_mcp_stream_event_hooks,
    run_mcp_upstream_error_hooks,
};
use super::transport::{
    UpstreamMcpResponse, UpstreamRequestOverrides, call_builtin_admin, call_upstream,
};

/// Maximum per-server attempts (`1` initial + up to `4` same-server `retryAttempt` retries).
const MAX_ATTEMPTS_PER_SERVER: i16 = 5;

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
        return handle_tools_list(&state, &catalog, &ep, &headers, rpc_id).await;
    }

    execute_forwarded_rpc(
        &state, &catalog, &ep, &headers, body, rpc_id, &method, call_kind, tool_name, req_bytes,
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
    handle_tools_list(&state, &catalog, &ep, &headers, Some(Value::from(1))).await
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

/// Executes an upstream probe (`tools/list`, etc.) after running `onMcpPrepareAttempt` hooks.
pub(crate) async fn probe_server_with_hooks(
    state: &AppState,
    server: &McpServerConfig,
    payload: Value,
    method: &str,
    default_timeout_ms: u64,
) -> Result<UpstreamMcpResponse> {
    let probe_uid = Uuid::new_v4();
    let attempt_uid = Uuid::new_v4();
    let mut body = payload;
    let mut overrides = UpstreamRequestOverrides::default();
    let mut timeout_ms = default_timeout_ms;
    let mut script_state = json!({});
    match run_mcp_prepare_attempt_hooks(
        state,
        server,
        None,
        probe_uid,
        attempt_uid,
        1,
        method,
        "probe",
        None,
        None,
        &mut body,
        &mut overrides,
        &mut timeout_ms,
        &mut script_state,
    )
    .await?
    {
        McpPrepareExit::Continue => {
            call_upstream(state, server, &body, &overrides, timeout_ms).await
        }
        McpPrepareExit::Rejected(rej) => anyhow::bail!("probe rejected: {}", rej.message),
    }
}

/// Extracts sanitized lowercase inbound HTTP headers (stripping credentials) for MCP scripts.
fn extract_sanitized_headers(headers: &HeaderMap) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (name, val) in headers {
        let key = name.as_str().to_ascii_lowercase();
        if matches!(
            key.as_str(),
            "authorization" | "cookie" | "x-api-key" | "proxy-authorization"
        ) {
            continue;
        }
        if let Ok(v) = val.to_str() {
            out.insert(key, v.to_string());
        }
    }
    out
}

/// Normalized static binding entry resolved from either `catalog.mcp_routes` or legacy `ep.bindings`.
#[derive(Debug, Clone)]
struct EffectiveMcpBinding {
    /// Owning MCP route ID (`None` for legacy endpoint-embedded bindings).
    route_id: Option<String>,
    /// Primary upstream MCP server.
    primary_server: McpServerConfig,
    /// Ordered fallback upstream MCP servers.
    fallback_servers: Vec<McpServerConfig>,
    /// Optional tool-name namespace prefix.
    namespace_prefix: String,
    /// Optional allowlist patterns.
    allow_tools: Option<Vec<String>>,
    /// Denylist patterns.
    deny_tools: Vec<String>,
    /// Read-only restriction flag.
    read_only_only: bool,
}

/// Collects enabled static bindings for `ep`, prioritizing `catalog.mcp_routes` with legacy fallback.
fn collect_effective_bindings(
    catalog: &RuntimeCatalog,
    ep: &McpEndpointConfig,
) -> Vec<EffectiveMcpBinding> {
    let mut out = Vec::new();
    let route_bindings = catalog.mcp_route_bindings_for_endpoint(ep);
    for (route, decl) in route_bindings {
        if let Some(binding) = resolve_decl_binding(catalog, Some(route.id.clone()), decl) {
            out.push(binding);
        }
    }
    if out.is_empty() {
        for b in &ep.bindings {
            if !b.enabled {
                continue;
            }
            let Some(primary_server) = catalog
                .find_mcp_server(&b.mcp_server_id)
                .filter(|s| s.enabled)
                .cloned()
            else {
                continue;
            };
            let mut fallback_servers = Vec::new();
            if let Some(ref fb_id) = b.fallback_server_id
                && let Some(fb) = catalog
                    .find_mcp_server(fb_id)
                    .filter(|s| s.enabled && s.id != primary_server.id)
            {
                fallback_servers.push(fb.clone());
            }
            out.push(EffectiveMcpBinding {
                route_id: None,
                primary_server,
                fallback_servers,
                namespace_prefix: b.namespace_prefix.clone(),
                allow_tools: b.allow_tools.clone(),
                deny_tools: b.deny_tools.clone(),
                read_only_only: b.read_only_only,
            });
        }
    }
    out
}

/// Resolves a compiled [`McpRouteBindingDecl`] against active enabled servers in `catalog`.
fn resolve_decl_binding(
    catalog: &RuntimeCatalog,
    route_id: Option<String>,
    decl: &McpRouteBindingDecl,
) -> Option<EffectiveMcpBinding> {
    if !decl.enabled {
        return None;
    }
    let primary_server = catalog
        .resolve_mcp_server(&decl.server)
        .filter(|s| s.enabled)?
        .clone();
    let mut fallback_servers = Vec::new();
    for fb_ref in &decl.fallbacks {
        if let Some(fb) = catalog
            .resolve_mcp_server(fb_ref)
            .filter(|s| s.enabled && s.id != primary_server.id)
            && !fallback_servers
                .iter()
                .any(|existing: &McpServerConfig| existing.id == fb.id)
        {
            fallback_servers.push(fb.clone());
        }
    }
    Some(EffectiveMcpBinding {
        route_id,
        primary_server,
        fallback_servers,
        namespace_prefix: decl.namespace_prefix.clone(),
        allow_tools: decl.allow_tools.clone(),
        deny_tools: decl.deny_tools.clone(),
        read_only_only: decl.read_only_only,
    })
}

/// Aggregates `tools/list` across active MCP route bindings on `ep` and runs `onMcpListTools` hooks.
#[allow(clippy::too_many_lines)]
async fn handle_tools_list(
    state: &AppState,
    catalog: &RuntimeCatalog,
    ep: &McpEndpointConfig,
    headers: &HeaderMap,
    rpc_id: Option<Value>,
) -> Response {
    if ep.is_system {
        let probe_req = json!({
            "jsonrpc": "2.0",
            "id": rpc_id.clone().unwrap_or_else(|| Value::from(1)),
            "method": "tools/list",
            "params": {},
        });
        return match call_builtin_admin(state, false, &probe_req).await {
            Ok(up) => Json(restore_rpc_id(up.body, rpc_id)).into_response(),
            Err(err) => jsonrpc_http_error(StatusCode::FORBIDDEN, rpc_id, -32000, &err.to_string()),
        };
    }

    let bindings = collect_effective_bindings(catalog, ep);
    let mut tools = Vec::new();
    for binding in &bindings {
        let server = &binding.primary_server;
        let is_builtin = server.transport_type == McpTransportType::Builtin;
        let cached_tools = if !is_builtin && let Some(pool) = state.db_pool.as_ref() {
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
            let list_res = if is_builtin {
                let overrides = UpstreamRequestOverrides {
                    force_read_only: binding.read_only_only,
                    ..UpstreamRequestOverrides::default()
                };
                call_upstream(state, server, &probe_req, &overrides, 10_000).await
            } else {
                probe_server_with_hooks(state, server, probe_req, "tools/list", 10_000).await
            };
            if let Ok(up) = list_res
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
            if let Some(obj) = tool.as_object_mut() {
                if !binding.namespace_prefix.is_empty() {
                    obj.insert(
                        "name".to_string(),
                        Value::String(format!("{}{orig_name}", binding.namespace_prefix)),
                    );
                }
                obj.insert("_serverId".to_string(), Value::String(server.id.clone()));
                obj.insert(
                    "_serverSlug".to_string(),
                    Value::String(server.slug.clone()),
                );
                obj.insert("_upstreamName".to_string(), Value::String(orig_name));
            }
            tools.push(tool);
        }
    }

    let sanitized_headers = extract_sanitized_headers(headers);
    let mut script_state = json!({});
    let final_tools = match run_mcp_list_tools_hooks(
        state,
        catalog,
        ep,
        &sanitized_headers,
        tools,
        &mut script_state,
    )
    .await
    {
        Ok(McpListToolsExit::Tools(list)) => list,
        Ok(McpListToolsExit::Rejected(rej)) => {
            let http_status =
                StatusCode::from_u16(rej.status_code).unwrap_or(StatusCode::FORBIDDEN);
            return jsonrpc_http_error(http_status, rpc_id, rej.rpc_error_code, &rej.message);
        }
        Err(err) => {
            let msg = format_hook_error(&err);
            warn!(error = %msg, endpoint_id = %ep.id, "onMcpListTools hook failed");
            return jsonrpc_http_error(StatusCode::BAD_GATEWAY, rpc_id, -32000, &msg);
        }
    };

    let cleaned_tools: Vec<Value> = final_tools
        .into_iter()
        .map(|mut t| {
            if let Some(obj) = t.as_object_mut() {
                obj.remove("_serverId");
                obj.remove("_serverSlug");
                obj.remove("_upstreamName");
            }
            t
        })
        .collect();

    Json(json!({
        "jsonrpc": "2.0",
        "id": rpc_id,
        "result": { "tools": cleaned_tools }
    }))
    .into_response()
}

/// Directly executes an authenticated built-in Linguist Admin MCP RPC without routes or scripts.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
async fn execute_builtin_admin_rpc(
    state: &AppState,
    catalog: &RuntimeCatalog,
    ep: &McpEndpointConfig,
    body: Value,
    rpc_id: Option<Value>,
    method: &str,
    call_kind: &'static str,
    tool_name: Option<String>,
    req_bytes: i64,
    t_start: Instant,
) -> Response {
    let request_uid = Uuid::new_v4();
    let started_at = Utc::now();
    let jsonrpc_id_str = rpc_id
        .as_ref()
        .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string));

    let (srv_id, srv_slug, srv_name, srv_icon) =
        catalog.find_mcp_server("msv_00000000").map_or_else(
            || {
                (
                    "msv_00000000".to_string(),
                    "linguist-admin".to_string(),
                    "Linguist 管理端 MCP".to_string(),
                    "system".to_string(),
                )
            },
            |s| (s.id.clone(), s.slug.clone(), s.name.clone(), s.icon.clone()),
        );

    state.realtime.start_mcp_request(LiveMcpRequest {
        request_uid,
        attempt_uid: Some(request_uid),
        version: 1,
        phase: "received".into(),
        created_at: started_at,
        updated_at: started_at,
        mcp_endpoint_id: ep.id.clone(),
        mcp_endpoint_slug: ep.slug.clone(),
        mcp_endpoint_name: ep.name.clone(),
        mcp_endpoint_icon: ep.icon.clone(),
        mcp_server_id: srv_id.clone(),
        mcp_server_slug: srv_slug,
        mcp_server_name: srv_name,
        mcp_server_icon: srv_icon,
        transport_type: "builtin".to_string(),
        rpc_method: method.to_string(),
        call_kind: call_kind.to_string(),
        tool_name: tool_name.clone(),
        attempt_index: 1,
        is_fallback: false,
        status_code: None,
        error_layer: None,
        is_stream: false,
    });

    state.realtime.update_mcp_request(request_uid, |item| {
        item.phase = "waiting".into();
    });
    match call_builtin_admin(state, false, &body).await {
        Ok(up) => {
            let final_body = restore_rpc_id(up.body.clone(), rpc_id);
            let (rpc_error_code, tool_is_error, error_layer, status_code, upstream_outcome) =
                classify_mcp_response(&up, &final_body);
            let total_duration_ms = t_start.elapsed().as_secs_f64() * 1000.0;
            let resp_bytes =
                i64::try_from(serde_json::to_vec(&final_body).map_or(0, |v| v.len())).unwrap_or(0);

            state.realtime.update_mcp_request(request_uid, |item| {
                item.phase = if error_layer.is_some() {
                    "failed".into()
                } else {
                    "completed".into()
                };
                item.status_code = Some(u16::try_from(status_code).unwrap_or(200));
                item.error_layer.clone_from(&error_layer);
            });

            emit_mcp_log(
                state,
                McpRequestLogRecord {
                    request_uid,
                    parent_request_uid: Some(request_uid),
                    attempt_index: 1,
                    is_fallback: false,
                    started_at,
                    created_at: Utc::now(),
                    mcp_endpoint_id: Some(ep.id.clone()),
                    mcp_route_id: None,
                    mcp_server_id: srv_id,
                    mcp_tool_id: None,
                    call_kind: call_kind.to_string(),
                    transport_type: "builtin".to_string(),
                    is_stream: false,
                    mcp_session_id: None,
                    protocol_version: up.protocol_version,
                    jsonrpc_id: jsonrpc_id_str,
                    rpc_method: method.to_string(),
                    tool_name,
                    upstream_tool_name: None,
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
                    stream_event_count: 0,
                    total_duration_ms,
                    gateway_overhead_ms: (total_duration_ms - up.first_byte_ms).max(0.0),
                    binding_ms: 0.0,
                    attempt_prep_ms: 0.0,
                    session_init_ms: 0.0,
                    upstream_first_byte_ms: up.first_byte_ms,
                    script_state: json!({}),
                    error_message: None,
                    request_headers: None,
                    request_body: None,
                    response_body: None,
                    stderr_excerpt: None,
                    truncated: false,
                    billing_amount: None,
                    billing_currency: None,
                    billing_status: None,
                    billing_details: None,
                },
            );

            let out_status = StatusCode::from_u16(u16::try_from(status_code).unwrap_or(200))
                .unwrap_or(StatusCode::OK);
            (out_status, Json(final_body)).into_response()
        }
        Err(err) => {
            let err_msg = err.to_string();
            let total_duration_ms = t_start.elapsed().as_secs_f64() * 1000.0;
            state.realtime.update_mcp_request(request_uid, |item| {
                item.phase = "failed".into();
                item.status_code = Some(403);
                item.error_layer = Some("gateway".into());
            });
            emit_mcp_log(
                state,
                McpRequestLogRecord {
                    request_uid,
                    parent_request_uid: Some(request_uid),
                    attempt_index: 1,
                    is_fallback: false,
                    started_at,
                    created_at: Utc::now(),
                    mcp_endpoint_id: Some(ep.id.clone()),
                    mcp_route_id: None,
                    mcp_server_id: srv_id,
                    mcp_tool_id: None,
                    call_kind: call_kind.to_string(),
                    transport_type: "builtin".to_string(),
                    is_stream: false,
                    mcp_session_id: None,
                    protocol_version: None,
                    jsonrpc_id: jsonrpc_id_str,
                    rpc_method: method.to_string(),
                    tool_name,
                    upstream_tool_name: None,
                    resource_uri: None,
                    prompt_name: None,
                    status_code: 403,
                    upstream_status_code: None,
                    rpc_error_code: Some(-32000),
                    tool_is_error: false,
                    error_layer: Some("gateway".to_string()),
                    upstream_outcome: Some("builtin_disabled".to_string()),
                    downstream_status_code: Some(403),
                    downstream_outcome: Some("rejected".to_string()),
                    request_bytes: req_bytes,
                    response_bytes: 0,
                    stream_event_count: 0,
                    total_duration_ms,
                    gateway_overhead_ms: total_duration_ms,
                    binding_ms: 0.0,
                    attempt_prep_ms: 0.0,
                    session_init_ms: 0.0,
                    upstream_first_byte_ms: 0.0,
                    script_state: json!({}),
                    error_message: Some(err_msg.clone()),
                    request_headers: None,
                    request_body: None,
                    response_body: None,
                    stderr_excerpt: None,
                    truncated: false,
                    billing_amount: None,
                    billing_currency: None,
                    billing_status: None,
                    billing_details: None,
                },
            );
            jsonrpc_http_error(StatusCode::FORBIDDEN, rpc_id, -32000, &err_msg)
        }
    }
}

/// Executes a forwarded JSON-RPC request through `onMcpIngress -> onMcpRoute -> onMcpPrepareAttempt -> upstream -> response/billing/finalize`.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
async fn execute_forwarded_rpc(
    state: &AppState,
    catalog: &Arc<RuntimeCatalog>,
    ep: &McpEndpointConfig,
    headers: &HeaderMap,
    mut body: Value,
    rpc_id: Option<Value>,
    method: &str,
    call_kind: &'static str,
    tool_name: Option<String>,
    req_bytes: i64,
    t_start: Instant,
) -> Response {
    if ep.is_system {
        return execute_builtin_admin_rpc(
            state, catalog, ep, body, rpc_id, method, call_kind, tool_name, req_bytes, t_start,
        )
        .await;
    }
    let parent_uid = Uuid::new_v4();
    let started_at = Utc::now();
    let jsonrpc_id_str = rpc_id
        .as_ref()
        .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string));
    let sanitized_headers = extract_sanitized_headers(headers);

    // Pre-resolve static declarative route binding (used as default if onMcpRoute returns continue)
    let static_match = resolve_binding_for_request(catalog, ep, tool_name.as_deref());
    let static_upstream_tool = static_match.as_ref().and_then(|(_, t)| t.clone());

    let mut script_state = json!({});
    let mut timeout_ms = 30_000u64;
    let mut base_overrides = UpstreamRequestOverrides::default();

    // 1. onMcpIngress (`mcpEndpoint`)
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
                "upstreamToolName": static_upstream_tool,
                "endpoint": ep.to_entity_info(),
                "server": static_match.as_ref().map(|(b, _)| b.primary_server.to_entity_info()),
                "body": body,
                "headers": base_overrides.headers,
                "inboundHeaders": sanitized_headers,
                "query": base_overrides.query,
                "env": base_overrides.env,
            },
            "state": script_state,
        });
        let output = match state
            .engine
            .execute_lifecycle_hook(unit, "onMcpIngress", &ctx)
            .await
        {
            Ok(v) => v,
            Err(err) => {
                let msg = format_hook_error(&err);
                warn!(error = %msg, script_id = %unit.id, "onMcpIngress hook failed");
                return jsonrpc_http_error(StatusCode::BAD_GATEWAY, rpc_id, -32000, &msg);
            }
        };
        let Some(output) = output else { continue };
        let decision: McpIngressDecision = match serde_json::from_value(output) {
            Ok(d) => d,
            Err(err) => {
                let msg = format!("Invalid onMcpIngress action in '{}': {err}", unit.slug);
                return jsonrpc_http_error(StatusCode::BAD_GATEWAY, rpc_id, -32000, &msg);
            }
        };
        match decision {
            McpIngressDecision::Reject {
                status_code,
                rpc_error_code,
                message,
            } => {
                let http_status = StatusCode::from_u16(status_code.unwrap_or(403))
                    .unwrap_or(StatusCode::FORBIDDEN);
                return jsonrpc_http_error(
                    http_status,
                    rpc_id,
                    rpc_error_code.unwrap_or(-32003),
                    &message,
                );
            }
            McpIngressDecision::RespondLocal { result, body } => {
                let payload = result.or(body).unwrap_or_else(|| json!({}));
                let resp_body = json!({ "jsonrpc": "2.0", "id": rpc_id, "result": payload });
                let static_route = static_match
                    .as_ref()
                    .and_then(|(b, _)| b.route_id.as_deref())
                    .and_then(|id| catalog.find_mcp_route(id));
                let static_server = static_match.as_ref().map(|(b, _)| &b.primary_server);
                run_mcp_finalize_hooks(
                    state,
                    ep,
                    static_route,
                    static_server,
                    parent_uid,
                    0,
                    method,
                    tool_name.as_deref(),
                    200,
                    "local_response",
                    "delivered",
                    &mut script_state,
                )
                .await;
                return Json(resp_body).into_response();
            }
            McpIngressDecision::Continue {
                request,
                patch,
                state_patch,
                timeout_ms: t_ms,
            } => {
                if let Some(p) = request.or(patch) {
                    apply_mcp_request_patch(&mut base_overrides, &mut body, &mut timeout_ms, *p);
                }
                if let Some(t) = t_ms {
                    timeout_ms = timeout_ms.min(t.clamp(100, 300_000));
                }
                merge_state_patch(&mut script_state, state_patch);
            }
        }
    }

    // 2. onMcpRoute (`mcpRoute` chain in position order) or static declarative binding fallback
    let matched_summary = static_match.as_ref().map(|(b, up_tool)| {
        json!({
            "routeId": b.route_id,
            "serverId": b.primary_server.id,
            "serverSlug": b.primary_server.slug,
            "fallbacks": b.fallback_servers.iter().map(|s| s.slug.as_str()).collect::<Vec<_>>(),
            "namespacePrefix": b.namespace_prefix,
            "upstreamToolName": up_tool,
            "readOnlyOnly": b.read_only_only,
        })
    });

    let (matched_route_id, primary_server, fallback_servers, upstream_tool_name, read_only_only) =
        match run_mcp_route_hooks(
            state,
            catalog,
            ep,
            &sanitized_headers,
            &body,
            parent_uid,
            method,
            call_kind,
            tool_name.as_deref(),
            matched_summary,
            &mut script_state,
        )
        .await
        {
            Ok(McpRouteExit::Selected(sel)) => {
                let default_up = static_upstream_tool.or_else(|| tool_name.clone());
                let default_ro = static_match.as_ref().is_some_and(|(b, _)| b.read_only_only);
                (
                    Some(sel.route_id),
                    sel.primary_server,
                    sel.fallback_servers,
                    sel.upstream_tool_name.or(default_up),
                    sel.read_only_only.unwrap_or(default_ro),
                )
            }
            Ok(McpRouteExit::Rejected(rej)) => {
                let http_status =
                    StatusCode::from_u16(rej.status_code).unwrap_or(StatusCode::FORBIDDEN);
                return jsonrpc_http_error(http_status, rpc_id, rej.rpc_error_code, &rej.message);
            }
            Ok(McpRouteExit::Continue) => {
                let Some((binding, up_tool)) = static_match else {
                    return jsonrpc_http_error(
                        StatusCode::NOT_FOUND,
                        rpc_id,
                        -32601,
                        "No enabled MCP route matched this request",
                    );
                };
                if let Some(ref t_name) = up_tool
                    && !is_tool_allowed(&binding, t_name)
                {
                    return jsonrpc_http_error(
                        StatusCode::FORBIDDEN,
                        rpc_id,
                        -32003,
                        &format!("Tool '{t_name}' is not permitted on this MCP endpoint"),
                    );
                }
                (
                    binding.route_id,
                    binding.primary_server,
                    binding.fallback_servers,
                    up_tool,
                    binding.read_only_only,
                )
            }
            Err(err) => {
                let msg = format_hook_error(&err);
                warn!(error = %msg, endpoint_id = %ep.id, "onMcpRoute hook failed");
                return jsonrpc_http_error(StatusCode::BAD_GATEWAY, rpc_id, -32000, &msg);
            }
        };

    let matched_route = matched_route_id
        .as_deref()
        .and_then(|id| catalog.find_mcp_route(id));

    base_overrides.force_read_only = read_only_only;

    // Strip namespace prefix / apply upstreamToolName override before sending upstream
    if let Some(ref up_tool) = upstream_tool_name
        && let Some(params) = body.get_mut("params").and_then(Value::as_object_mut)
    {
        params.insert("name".to_string(), Value::String(up_tool.clone()));
    }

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
        call_kind: call_kind.to_string(),
        tool_name: tool_name.clone(),
        attempt_index: 1,
        is_fallback: false,
        status_code: None,
        error_layer: None,
        is_stream: false,
    });

    let binding_ms = t_start.elapsed().as_secs_f64() * 1000.0;
    let mcp_health = state.metrics.mcp_health.load_full();
    let is_suspended = |srv_id: &str| mcp_health.get(srv_id).is_some_and(|e| e.suspended);
    let mut candidates: Vec<(McpServerConfig, bool)> = Vec::new();
    if !is_suspended(&primary_server.id) {
        candidates.push((primary_server.clone(), false));
    }
    for fb in fallback_servers {
        if fb.enabled && !is_suspended(&fb.id) {
            candidates.push((fb, true));
        }
    }
    if candidates.is_empty() {
        state.realtime.update_mcp_request(parent_uid, |item| {
            item.phase = "failed".into();
            item.status_code = Some(503);
            item.error_layer = Some("gateway".into());
        });
        return jsonrpc_http_error(
            StatusCode::SERVICE_UNAVAILABLE,
            rpc_id,
            -32000,
            "Upstream MCP server temporarily suspended by health circuit",
        );
    }

    let mut total_attempt_index = 0i16;
    for (idx, (server, is_fallback)) in candidates.iter().enumerate() {
        let has_next_candidate = idx + 1 < candidates.len();
        let tool_override = upstream_tool_name
            .as_deref()
            .and_then(|t| server.tool_overrides.iter().find(|o| o.slug == t));
        let mut server_attempts = 0i16;

        'attempt_loop: loop {
            server_attempts = server_attempts.saturating_add(1);
            total_attempt_index = total_attempt_index.saturating_add(1);
            let attempt_index = total_attempt_index;
            let attempt_uid = Uuid::new_v4();
            state.realtime.update_mcp_request(parent_uid, |item| {
                item.phase = "sending".into();
                item.attempt_uid = Some(attempt_uid);
                item.attempt_index = u16::try_from(attempt_index).unwrap_or(1);
                item.is_fallback = *is_fallback;
                item.mcp_server_id.clone_from(&server.id);
                item.mcp_server_slug.clone_from(&server.slug);
                item.mcp_server_name.clone_from(&server.name);
                item.mcp_server_icon.clone_from(&server.icon);
                item.transport_type = server.transport_type.as_str().to_string();
            });
            let attempt_start = Instant::now();
            let mut attempt_overrides = base_overrides.clone();
            let mut attempt_body = body.clone();
            let mut attempt_timeout = timeout_ms;

            // 2. onMcpPrepareAttempt (`mcpTool` -> `mcpServer`)
            let prep_res = run_mcp_prepare_attempt_hooks(
                state,
                server,
                tool_override,
                parent_uid,
                attempt_uid,
                attempt_index,
                method,
                call_kind,
                tool_name.as_deref(),
                upstream_tool_name.as_deref(),
                &mut attempt_body,
                &mut attempt_overrides,
                &mut attempt_timeout,
                &mut script_state,
            )
            .await;

            match prep_res {
                Ok(McpPrepareExit::Continue) => {}
                Ok(McpPrepareExit::Rejected(rej)) => {
                    let http_status =
                        StatusCode::from_u16(rej.status_code).unwrap_or(StatusCode::FORBIDDEN);
                    state.realtime.update_mcp_request(parent_uid, |item| {
                        item.phase = "failed".into();
                        item.status_code = Some(http_status.as_u16());
                        item.error_layer = Some("gateway".into());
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
                            mcp_route_id: matched_route_id.clone(),
                            mcp_server_id: server.id.clone(),
                            mcp_tool_id: tool_override.map(|o| o.id.clone()),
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
                            status_code: i32::from(http_status.as_u16()),
                            upstream_status_code: None,
                            rpc_error_code: Some(rej.rpc_error_code),
                            tool_is_error: false,
                            error_layer: Some("gateway".to_string()),
                            upstream_outcome: Some("rejected".to_string()),
                            downstream_status_code: Some(i32::from(http_status.as_u16())),
                            downstream_outcome: Some("error".to_string()),
                            request_bytes: req_bytes,
                            response_bytes: 0,
                            stream_event_count: 0,
                            total_duration_ms: t_start.elapsed().as_secs_f64() * 1000.0,
                            gateway_overhead_ms: binding_ms
                                + attempt_start.elapsed().as_secs_f64() * 1000.0,
                            binding_ms,
                            attempt_prep_ms: attempt_start.elapsed().as_secs_f64() * 1000.0,
                            session_init_ms: 0.0,
                            upstream_first_byte_ms: 0.0,
                            script_state: script_state.clone(),
                            error_message: Some(rej.message.clone()),
                            request_headers: None,
                            request_body: None,
                            response_body: None,
                            stderr_excerpt: None,
                            truncated: false,
                            billing_amount: None,
                            billing_currency: None,
                            billing_status: None,
                            billing_details: None,
                        },
                    );
                    return jsonrpc_http_error(
                        http_status,
                        rpc_id,
                        rej.rpc_error_code,
                        &rej.message,
                    );
                }
                Err(err) => {
                    let msg = format_hook_error(&err);
                    warn!(error = %msg, server_id = %server.id, "onMcpPrepareAttempt hook failed");
                    state.realtime.update_mcp_request(parent_uid, |item| {
                        item.phase = "failed".into();
                        item.status_code = Some(502);
                        item.error_layer = Some("gateway".into());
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
                            mcp_route_id: matched_route_id.clone(),
                            mcp_server_id: server.id.clone(),
                            mcp_tool_id: tool_override.map(|o| o.id.clone()),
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
                            rpc_error_code: Some(-32000),
                            tool_is_error: false,
                            error_layer: Some("gateway".to_string()),
                            upstream_outcome: Some("script_error".to_string()),
                            downstream_status_code: Some(502),
                            downstream_outcome: Some("error".to_string()),
                            request_bytes: req_bytes,
                            response_bytes: 0,
                            stream_event_count: 0,
                            total_duration_ms: t_start.elapsed().as_secs_f64() * 1000.0,
                            gateway_overhead_ms: binding_ms
                                + attempt_start.elapsed().as_secs_f64() * 1000.0,
                            binding_ms,
                            attempt_prep_ms: attempt_start.elapsed().as_secs_f64() * 1000.0,
                            session_init_ms: 0.0,
                            upstream_first_byte_ms: 0.0,
                            script_state: script_state.clone(),
                            error_message: Some(msg.clone()),
                            request_headers: None,
                            request_body: None,
                            response_body: None,
                            stderr_excerpt: None,
                            truncated: false,
                            billing_amount: None,
                            billing_currency: None,
                            billing_status: None,
                            billing_details: None,
                        },
                    );
                    return jsonrpc_http_error(StatusCode::BAD_GATEWAY, rpc_id, -32000, &msg);
                }
            }
            let attempt_prep_ms = attempt_start.elapsed().as_secs_f64() * 1000.0;

            state.realtime.update_mcp_request(parent_uid, |item| {
                item.phase = "waiting".into();
                item.attempt_uid = Some(attempt_uid);
                item.attempt_index = u16::try_from(attempt_index).unwrap_or(1);
                item.mcp_server_id.clone_from(&server.id);
                item.mcp_server_slug.clone_from(&server.slug);
                item.mcp_server_name.clone_from(&server.name);
                item.mcp_server_icon.clone_from(&server.icon);
                item.transport_type = server.transport_type.as_str().to_string();
            });

            match call_upstream(
                state,
                server,
                &attempt_body,
                &attempt_overrides,
                attempt_timeout,
            )
            .await
            {
                Ok(mut up) => {
                    // 3a. onMcpStreamEvent
                    if up.is_stream && !up.stream_events.is_empty() {
                        match run_mcp_stream_event_hooks(
                            state,
                            ep,
                            matched_route,
                            server,
                            tool_override,
                            parent_uid,
                            attempt_index,
                            method,
                            tool_name.as_deref(),
                            up.upstream_status_code,
                            std::mem::take(&mut up.stream_events),
                            &mut script_state,
                        )
                        .await
                        {
                            Ok((events, maybe_last)) => {
                                up.stream_event_count =
                                    i32::try_from(events.len()).unwrap_or(i32::MAX);
                                up.stream_events = events;
                                if let Some(last) = maybe_last {
                                    up.body = last;
                                }
                            }
                            Err(err) => {
                                warn!(error = %err, "onMcpStreamEvent hook failed");
                            }
                        }
                    }

                    // 3b. onMcpResponse
                    let restored = restore_rpc_id(up.body.clone(), rpc_id.clone());
                    let final_body = match run_mcp_response_hooks(
                        state,
                        ep,
                        matched_route,
                        server,
                        tool_override,
                        parent_uid,
                        attempt_index,
                        method,
                        tool_name.as_deref(),
                        &up,
                        restored.clone(),
                        &mut script_state,
                    )
                    .await
                    {
                        Ok(b) => b,
                        Err(err) => {
                            warn!(error = %err, "onMcpResponse hook failed");
                            restored
                        }
                    };

                    let (rpc_error_code, tool_is_error, error_layer, status_code, upstream_outcome) =
                        classify_mcp_response(&up, &final_body);

                    // 3c. Allow onMcpUpstreamError on HTTP >= 400 or JSON-RPC error for key rotation / fallback
                    if up.upstream_status_code.is_some_and(|c| c >= 400) || rpc_error_code.is_some()
                    {
                        let err_ctx = json!({
                            "category": if up.upstream_status_code.is_some_and(|c| c >= 400) { "http" } else { "jsonrpc" },
                            "statusCode": up.upstream_status_code,
                            "rpcErrorCode": rpc_error_code,
                            "message": final_body
                                .pointer("/error/message")
                                .and_then(Value::as_str)
                                .unwrap_or("Upstream MCP error"),
                        });
                        if let Ok(Some(decision)) = run_mcp_upstream_error_hooks(
                            state,
                            ep,
                            matched_route,
                            server,
                            tool_override,
                            parent_uid,
                            attempt_uid,
                            attempt_index,
                            method,
                            tool_name.as_deref(),
                            err_ctx,
                            &mut script_state,
                        )
                        .await
                        {
                            match decision {
                                McpUpstreamErrorDecision::RetryAttempt { state_patch }
                                    if server_attempts < MAX_ATTEMPTS_PER_SERVER =>
                                {
                                    merge_state_patch(&mut script_state, state_patch);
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
                                            mcp_route_id: matched_route_id.clone(),
                                            mcp_server_id: server.id.clone(),
                                            mcp_tool_id: tool_override.map(|o| o.id.clone()),
                                            call_kind: call_kind.to_string(),
                                            transport_type: server
                                                .transport_type
                                                .as_str()
                                                .to_string(),
                                            is_stream: up.is_stream,
                                            mcp_session_id: up.upstream_session_id,
                                            protocol_version: up.protocol_version,
                                            jsonrpc_id: jsonrpc_id_str.clone(),
                                            rpc_method: method.to_string(),
                                            tool_name: tool_name.clone(),
                                            upstream_tool_name: upstream_tool_name.clone(),
                                            resource_uri: None,
                                            prompt_name: None,
                                            status_code,
                                            upstream_status_code: up.upstream_status_code,
                                            rpc_error_code,
                                            tool_is_error,
                                            error_layer,
                                            upstream_outcome: Some(upstream_outcome),
                                            downstream_status_code: Some(200),
                                            downstream_outcome: Some("key_retry".to_string()),
                                            request_bytes: req_bytes,
                                            response_bytes: 0,
                                            stream_event_count: up.stream_event_count,
                                            total_duration_ms: t_start.elapsed().as_secs_f64()
                                                * 1000.0,
                                            gateway_overhead_ms: binding_ms + attempt_prep_ms,
                                            binding_ms,
                                            attempt_prep_ms,
                                            session_init_ms: 0.0,
                                            upstream_first_byte_ms: up.first_byte_ms,
                                            script_state: script_state.clone(),
                                            error_message: None,
                                            request_headers: None,
                                            request_body: None,
                                            response_body: None,
                                            stderr_excerpt: up.stderr_excerpt,
                                            truncated: false,
                                            billing_amount: None,
                                            billing_currency: None,
                                            billing_status: None,
                                            billing_details: None,
                                        },
                                    );
                                    continue 'attempt_loop;
                                }
                                McpUpstreamErrorDecision::NextCandidate { state_patch }
                                    if has_next_candidate =>
                                {
                                    merge_state_patch(&mut script_state, state_patch);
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
                                            mcp_route_id: matched_route_id.clone(),
                                            mcp_server_id: server.id.clone(),
                                            mcp_tool_id: tool_override.map(|o| o.id.clone()),
                                            call_kind: call_kind.to_string(),
                                            transport_type: server
                                                .transport_type
                                                .as_str()
                                                .to_string(),
                                            is_stream: up.is_stream,
                                            mcp_session_id: up.upstream_session_id,
                                            protocol_version: up.protocol_version,
                                            jsonrpc_id: jsonrpc_id_str.clone(),
                                            rpc_method: method.to_string(),
                                            tool_name: tool_name.clone(),
                                            upstream_tool_name: upstream_tool_name.clone(),
                                            resource_uri: None,
                                            prompt_name: None,
                                            status_code,
                                            upstream_status_code: up.upstream_status_code,
                                            rpc_error_code,
                                            tool_is_error,
                                            error_layer,
                                            upstream_outcome: Some(upstream_outcome),
                                            downstream_status_code: Some(200),
                                            downstream_outcome: Some("fallback_retry".to_string()),
                                            request_bytes: req_bytes,
                                            response_bytes: 0,
                                            stream_event_count: up.stream_event_count,
                                            total_duration_ms: t_start.elapsed().as_secs_f64()
                                                * 1000.0,
                                            gateway_overhead_ms: binding_ms + attempt_prep_ms,
                                            binding_ms,
                                            attempt_prep_ms,
                                            session_init_ms: 0.0,
                                            upstream_first_byte_ms: up.first_byte_ms,
                                            script_state: script_state.clone(),
                                            error_message: None,
                                            request_headers: None,
                                            request_body: None,
                                            response_body: None,
                                            stderr_excerpt: up.stderr_excerpt,
                                            truncated: false,
                                            billing_amount: None,
                                            billing_currency: None,
                                            billing_status: None,
                                            billing_details: None,
                                        },
                                    );
                                    break 'attempt_loop;
                                }
                                McpUpstreamErrorDecision::NormalizeError {
                                    status_code: norm_status,
                                    rpc_error_code: norm_rpc,
                                    message,
                                    body: norm_body,
                                } => {
                                    let out_status = StatusCode::from_u16(norm_status)
                                        .unwrap_or(StatusCode::BAD_GATEWAY);
                                    let out_json = norm_body.unwrap_or_else(|| {
                                        json!({
                                            "jsonrpc": "2.0",
                                            "id": rpc_id,
                                            "error": {
                                                "code": norm_rpc.unwrap_or(-32000),
                                                "message": message.unwrap_or_else(|| "Normalized upstream MCP error".to_string()),
                                            }
                                        })
                                    });
                                    state.realtime.update_mcp_request(parent_uid, |item| {
                                        item.phase = "failed".into();
                                        item.status_code = Some(out_status.as_u16());
                                        item.error_layer.clone_from(&error_layer);
                                    });
                                    run_mcp_finalize_hooks(
                                        state,
                                        ep,
                                        matched_route,
                                        Some(server),
                                        parent_uid,
                                        attempt_index,
                                        method,
                                        tool_name.as_deref(),
                                        i32::from(out_status.as_u16()),
                                        &upstream_outcome,
                                        "normalized_error",
                                        &mut script_state,
                                    )
                                    .await;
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
                                            mcp_route_id: matched_route_id.clone(),
                                            mcp_server_id: server.id.clone(),
                                            mcp_tool_id: tool_override.map(|o| o.id.clone()),
                                            call_kind: call_kind.to_string(),
                                            transport_type: server
                                                .transport_type
                                                .as_str()
                                                .to_string(),
                                            is_stream: up.is_stream,
                                            mcp_session_id: up.upstream_session_id,
                                            protocol_version: up.protocol_version,
                                            jsonrpc_id: jsonrpc_id_str.clone(),
                                            rpc_method: method.to_string(),
                                            tool_name: tool_name.clone(),
                                            upstream_tool_name: upstream_tool_name.clone(),
                                            resource_uri: None,
                                            prompt_name: None,
                                            status_code: i32::from(out_status.as_u16()),
                                            upstream_status_code: up.upstream_status_code,
                                            rpc_error_code,
                                            tool_is_error,
                                            error_layer,
                                            upstream_outcome: Some(upstream_outcome),
                                            downstream_status_code: Some(i32::from(
                                                out_status.as_u16(),
                                            )),
                                            downstream_outcome: Some(
                                                "normalized_error".to_string(),
                                            ),
                                            request_bytes: req_bytes,
                                            response_bytes: 0,
                                            stream_event_count: up.stream_event_count,
                                            total_duration_ms: t_start.elapsed().as_secs_f64()
                                                * 1000.0,
                                            gateway_overhead_ms: binding_ms + attempt_prep_ms,
                                            binding_ms,
                                            attempt_prep_ms,
                                            session_init_ms: 0.0,
                                            upstream_first_byte_ms: up.first_byte_ms,
                                            script_state: script_state.clone(),
                                            error_message: None,
                                            request_headers: None,
                                            request_body: None,
                                            response_body: None,
                                            stderr_excerpt: up.stderr_excerpt,
                                            truncated: false,
                                            billing_amount: None,
                                            billing_currency: None,
                                            billing_status: None,
                                            billing_details: None,
                                        },
                                    );
                                    return (out_status, Json(out_json)).into_response();
                                }
                                McpUpstreamErrorDecision::Continue { state_patch }
                                | McpUpstreamErrorDecision::PassThrough { state_patch }
                                | McpUpstreamErrorDecision::RetryAttempt { state_patch }
                                | McpUpstreamErrorDecision::NextCandidate { state_patch } => {
                                    merge_state_patch(&mut script_state, state_patch);
                                }
                            }
                        }
                    }

                    let total_duration_ms = t_start.elapsed().as_secs_f64() * 1000.0;
                    let resp_bytes =
                        i64::try_from(serde_json::to_vec(&final_body).map_or(0, |v| v.len()))
                            .unwrap_or(0);

                    // 4. onMcpBilling
                    let billing = run_mcp_billing_hooks(
                        state,
                        ep,
                        server,
                        tool_override,
                        parent_uid,
                        attempt_index,
                        method,
                        tool_name.as_deref(),
                        status_code,
                        error_layer.as_deref(),
                        total_duration_ms,
                        req_bytes,
                        resp_bytes,
                        &script_state,
                    )
                    .await;

                    // 5. onMcpFinalize
                    run_mcp_finalize_hooks(
                        state,
                        ep,
                        matched_route,
                        Some(server),
                        parent_uid,
                        attempt_index,
                        method,
                        tool_name.as_deref(),
                        status_code,
                        &upstream_outcome,
                        "delivered",
                        &mut script_state,
                    )
                    .await;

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
                            mcp_route_id: matched_route_id.clone(),
                            mcp_server_id: server.id.clone(),
                            mcp_tool_id: tool_override.map(|o| o.id.clone()),
                            call_kind: call_kind.to_string(),
                            transport_type: server.transport_type.as_str().to_string(),
                            is_stream: up.is_stream,
                            mcp_session_id: up.upstream_session_id,
                            protocol_version: up.protocol_version,
                            jsonrpc_id: jsonrpc_id_str.clone(),
                            rpc_method: method.to_string(),
                            tool_name: tool_name.clone(),
                            upstream_tool_name: upstream_tool_name.clone(),
                            resource_uri: attempt_body
                                .pointer("/params/uri")
                                .and_then(Value::as_str)
                                .map(str::to_string),
                            prompt_name: attempt_body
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
                            request_body: None,
                            response_body: None,
                            stderr_excerpt: up.stderr_excerpt,
                            truncated: false,
                            billing_amount: billing.amount,
                            billing_currency: billing.currency,
                            billing_status: Some(billing.status),
                            billing_details: Some(billing.details),
                        },
                    );

                    let http_status = u16::try_from(status_code)
                        .ok()
                        .and_then(|c| StatusCode::from_u16(c).ok())
                        .unwrap_or(StatusCode::OK);
                    return (http_status, Json(final_body)).into_response();
                }
                Err(err) => {
                    let err_msg = format!("{err:#}");
                    let err_ctx = json!({
                        "category": "transport",
                        "statusCode": Value::Null,
                        "rpcErrorCode": Value::Null,
                        "message": err_msg,
                    });
                    let decision = run_mcp_upstream_error_hooks(
                        state,
                        ep,
                        matched_route,
                        server,
                        tool_override,
                        parent_uid,
                        attempt_uid,
                        attempt_index,
                        method,
                        tool_name.as_deref(),
                        err_ctx,
                        &mut script_state,
                    )
                    .await
                    .ok()
                    .flatten();

                    let total_duration_ms = t_start.elapsed().as_secs_f64() * 1000.0;
                    match decision {
                        Some(McpUpstreamErrorDecision::RetryAttempt { state_patch })
                            if server_attempts < MAX_ATTEMPTS_PER_SERVER =>
                        {
                            merge_state_patch(&mut script_state, state_patch);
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
                                    mcp_route_id: matched_route_id.clone(),
                                    mcp_server_id: server.id.clone(),
                                    mcp_tool_id: tool_override.map(|o| o.id.clone()),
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
                                    downstream_status_code: Some(200),
                                    downstream_outcome: Some("key_retry".to_string()),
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
                                    error_message: Some(err_msg),
                                    request_headers: None,
                                    request_body: None,
                                    response_body: None,
                                    stderr_excerpt: None,
                                    truncated: false,
                                    billing_amount: None,
                                    billing_currency: None,
                                    billing_status: None,
                                    billing_details: None,
                                },
                            );
                        }
                        Some(McpUpstreamErrorDecision::NormalizeError {
                            status_code: norm_status,
                            rpc_error_code: norm_rpc,
                            message,
                            body: norm_body,
                        }) => {
                            let out_status = StatusCode::from_u16(norm_status)
                                .unwrap_or(StatusCode::BAD_GATEWAY);
                            let out_json = norm_body.unwrap_or_else(|| {
                                json!({
                                    "jsonrpc": "2.0",
                                    "id": rpc_id,
                                    "error": {
                                        "code": norm_rpc.unwrap_or(-32000),
                                        "message": message.unwrap_or_else(|| err_msg.clone()),
                                    }
                                })
                            });
                            state.realtime.update_mcp_request(parent_uid, |item| {
                                item.phase = "failed".into();
                                item.status_code = Some(out_status.as_u16());
                                item.error_layer = Some("transport".into());
                            });
                            run_mcp_finalize_hooks(
                                state,
                                ep,
                                matched_route,
                                Some(server),
                                parent_uid,
                                attempt_index,
                                method,
                                tool_name.as_deref(),
                                i32::from(out_status.as_u16()),
                                "transport_error",
                                "normalized_error",
                                &mut script_state,
                            )
                            .await;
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
                                    mcp_route_id: matched_route_id.clone(),
                                    mcp_server_id: server.id.clone(),
                                    mcp_tool_id: tool_override.map(|o| o.id.clone()),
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
                                    status_code: i32::from(out_status.as_u16()),
                                    upstream_status_code: None,
                                    rpc_error_code: None,
                                    tool_is_error: false,
                                    error_layer: Some("transport".to_string()),
                                    upstream_outcome: Some("transport_error".to_string()),
                                    downstream_status_code: Some(i32::from(out_status.as_u16())),
                                    downstream_outcome: Some("normalized_error".to_string()),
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
                                    error_message: Some(err_msg),
                                    request_headers: None,
                                    request_body: None,
                                    response_body: None,
                                    stderr_excerpt: None,
                                    truncated: false,
                                    billing_amount: None,
                                    billing_currency: None,
                                    billing_status: None,
                                    billing_details: None,
                                },
                            );
                            return (out_status, Json(out_json)).into_response();
                        }
                        other => {
                            let pass_through =
                                matches!(other, Some(McpUpstreamErrorDecision::PassThrough { .. }));
                            if let Some(
                                McpUpstreamErrorDecision::Continue { state_patch }
                                | McpUpstreamErrorDecision::PassThrough { state_patch }
                                | McpUpstreamErrorDecision::NextCandidate { state_patch }
                                | McpUpstreamErrorDecision::RetryAttempt { state_patch },
                            ) = other
                            {
                                merge_state_patch(&mut script_state, state_patch);
                            }
                            let will_fallback = !pass_through && has_next_candidate;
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
                                    mcp_route_id: matched_route_id.clone(),
                                    mcp_server_id: server.id.clone(),
                                    mcp_tool_id: tool_override.map(|o| o.id.clone()),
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
                                    downstream_status_code: Some(if will_fallback {
                                        200
                                    } else {
                                        502
                                    }),
                                    downstream_outcome: Some(if will_fallback {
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
                                    request_body: None,
                                    response_body: None,
                                    stderr_excerpt: None,
                                    truncated: false,
                                    billing_amount: None,
                                    billing_currency: None,
                                    billing_status: None,
                                    billing_details: None,
                                },
                            );
                            if will_fallback {
                                break 'attempt_loop;
                            }
                            state.realtime.update_mcp_request(parent_uid, |item| {
                                item.phase = "failed".into();
                                item.status_code = Some(502);
                                item.error_layer = Some("transport".into());
                            });
                            run_mcp_finalize_hooks(
                                state,
                                ep,
                                matched_route,
                                Some(server),
                                parent_uid,
                                attempt_index,
                                method,
                                tool_name.as_deref(),
                                502,
                                "transport_error",
                                "error",
                                &mut script_state,
                            )
                            .await;
                            return jsonrpc_http_error(
                                StatusCode::BAD_GATEWAY,
                                rpc_id,
                                -32000,
                                &err_msg,
                            );
                        }
                    }
                }
            }
        }
    }

    state.realtime.update_mcp_request(parent_uid, |item| {
        item.phase = "failed".into();
        item.status_code = Some(502);
        item.error_layer = Some("transport".into());
    });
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

/// Resolves which static declarative binding handles the incoming request.
fn resolve_binding_for_request(
    catalog: &RuntimeCatalog,
    ep: &McpEndpointConfig,
    tool_name: Option<&str>,
) -> Option<(EffectiveMcpBinding, Option<String>)> {
    let bindings = collect_effective_bindings(catalog, ep);
    let mut best: Option<(usize, EffectiveMcpBinding, Option<String>)> = None;
    for b in bindings {
        if let Some(t) = tool_name {
            if !b.namespace_prefix.is_empty() {
                if let Some(stripped) = t.strip_prefix(&b.namespace_prefix) {
                    let prefix_len = b.namespace_prefix.len();
                    if best
                        .as_ref()
                        .is_none_or(|(best_len, _, _)| prefix_len > *best_len)
                    {
                        best = Some((prefix_len, b, Some(stripped.to_string())));
                    }
                }
            } else if best.is_none() {
                best = Some((0, b, Some(t.to_string())));
            }
        } else if best.is_none() {
            best = Some((0, b, None));
        }
    }
    best.map(|(_, b, t)| (b, t))
}

/// Checks binding-level `allow_tools` and `deny_tools`.
fn is_tool_allowed(binding: &EffectiveMcpBinding, tool_name: &str) -> bool {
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
