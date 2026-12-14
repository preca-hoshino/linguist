//! Strongly-typed MCP gateway script decisions and scoped lifecycle hook runners.

use std::collections::BTreeMap;
use std::str::FromStr;

use anyhow::{Context as _, Result, anyhow, bail};
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::catalog::RuntimeCatalog;
use crate::models::{
    CompiledScriptUnit, McpEndpointConfig, McpRouteConfig, McpServerConfig, McpToolOverrideConfig,
};
use crate::state::AppState;

use super::transport::{UpstreamMcpResponse, UpstreamRequestOverrides};

/// Outbound MCP request patch returned by `onMcpIngress` or `onMcpPrepareAttempt`.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct McpRequestPatch {
    /// HTTP header overrides (`null` deletes a header, `string` replaces case-insensitively).
    #[serde(default)]
    pub headers: Option<BTreeMap<String, Option<String>>>,
    /// URL query parameter overrides (`null` deletes a param).
    #[serde(default)]
    pub query: Option<BTreeMap<String, Option<String>>>,
    /// Stdio child process environment variable overrides (`null` removes an env var).
    #[serde(default)]
    pub env: Option<BTreeMap<String, Option<String>>>,
    /// JSON-RPC body field patch (`null` deletes a key, object deep-merges, scalar replaces).
    #[serde(default)]
    pub body: Option<Map<String, Value>>,
    /// Tightened upstream timeout in milliseconds.
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    /// Selected slot ID from the server's encrypted credential pool (`authType: "pool"`).
    #[serde(default)]
    pub credential_slot: Option<String>,
}

/// Decision returned by `onMcpIngress`.
#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum McpIngressDecision {
    /// Continue forwarding with optional request/state/timeout patches.
    Continue {
        /// Optional request mutation patch.
        #[serde(default)]
        request: Option<Box<McpRequestPatch>>,
        /// Alias for `request` patch.
        #[serde(default)]
        patch: Option<Box<McpRequestPatch>>,
        /// Optional request state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
        /// Optional tightened upstream timeout in milliseconds.
        #[serde(default)]
        timeout_ms: Option<u64>,
    },
    /// Reject the JSON-RPC call before hitting upstream.
    Reject {
        /// Optional HTTP status code (`400..=599`).
        #[serde(default)]
        status_code: Option<u16>,
        /// Optional JSON-RPC error code.
        #[serde(default)]
        rpc_error_code: Option<i32>,
        /// Error message returned to the caller.
        message: String,
    },
    /// Return a synthetic JSON-RPC result locally without hitting upstream.
    RespondLocal {
        /// JSON-RPC `result` object (defaults to `body` or `{}`).
        #[serde(default)]
        result: Option<Value>,
        /// Alternate JSON response object.
        #[serde(default)]
        body: Option<Value>,
    },
}

/// Decision returned by `onMcpListTools`.
#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum McpListToolsDecision {
    /// Continue evaluating subsequent scripts and routes.
    Continue {
        /// Optional request state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
    },
    /// Skip remaining scripts in this route rule and advance to the next route rule.
    Skip {
        /// Optional request state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
    },
    /// Replace the aggregated tools list returned to the MCP client.
    ReplaceTools {
        /// Replacement tools array.
        tools: Vec<Value>,
        /// Optional request state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
    },
    /// Reject the `tools/list` request.
    Reject {
        /// Optional HTTP status code (`400..=599`).
        #[serde(default)]
        status_code: Option<u16>,
        /// Optional JSON-RPC error code.
        #[serde(default)]
        rpc_error_code: Option<i32>,
        /// Error message returned to the caller.
        message: String,
    },
}

/// Decision returned by `onMcpRoute`.
#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum McpRouteDecision {
    /// Continue evaluating subsequent scripts and routes.
    Continue {
        /// Optional request state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
    },
    /// Skip remaining scripts in this route rule and advance to the next route rule.
    Skip {
        /// Optional request state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
    },
    /// Dynamically select the primary upstream MCP server and optional fallbacks.
    SelectRoute {
        /// Primary upstream MCP server short ID (`msv_...`) or slug.
        server: String,
        /// Optional ordered fallback MCP server IDs or slugs.
        #[serde(default)]
        fallbacks: Vec<String>,
        /// Optional upstream tool name override.
        #[serde(default)]
        upstream_tool_name: Option<String>,
        /// Optional read-only enforcement override.
        #[serde(default)]
        read_only_only: Option<bool>,
        /// Optional request state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
    },
    /// Reject the request during MCP routing.
    Reject {
        /// Optional HTTP status code (`400..=599`).
        #[serde(default)]
        status_code: Option<u16>,
        /// Optional JSON-RPC error code.
        #[serde(default)]
        rpc_error_code: Option<i32>,
        /// Error message returned to the caller.
        message: String,
    },
}

/// Outcome of executing `onMcpListTools` hooks across enabled MCP routes.
pub(crate) enum McpListToolsExit {
    /// Final tools array to return to the client.
    Tools(Vec<Value>),
    /// Rejected by a route hook.
    Rejected(McpRejectExit),
}

/// Dynamic routing selection produced by `onMcpRoute`.
#[derive(Debug, Clone)]
pub(crate) struct DynamicMcpRouteSelection {
    /// Matched MCP route ID (`mrt_...`).
    pub route_id: String,
    /// Selected primary upstream MCP server.
    pub primary_server: McpServerConfig,
    /// Selected ordered fallback upstream MCP servers.
    pub fallback_servers: Vec<McpServerConfig>,
    /// Optional upstream tool name override.
    pub upstream_tool_name: Option<String>,
    /// Optional read-only enforcement override.
    pub read_only_only: Option<bool>,
}

/// Outcome of executing `onMcpRoute` hooks across enabled MCP routes.
pub(crate) enum McpRouteExit {
    /// No route hook selected a target; fall back to static declarative binding match.
    Continue,
    /// A route hook selected a target server and optional fallbacks.
    Selected(Box<DynamicMcpRouteSelection>),
    /// A route hook rejected the request.
    Rejected(McpRejectExit),
}

/// Decision returned by `onMcpPrepareAttempt`.
#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum McpPrepareAttemptDecision {
    /// Continue with optional request and state patches.
    Continue {
        /// Optional request mutation patch.
        #[serde(default)]
        request: Option<McpRequestPatch>,
        /// Optional request state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
    },
    /// Apply explicit request mutation patch and optional state patch.
    PatchRequest {
        /// Request mutation patch.
        patch: McpRequestPatch,
        /// Optional request state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
    },
    /// Reject this attempt before upstream dispatch.
    Reject {
        /// Optional HTTP status code (`400..=599`).
        #[serde(default)]
        status_code: Option<u16>,
        /// Optional JSON-RPC error code.
        #[serde(default)]
        rpc_error_code: Option<i32>,
        /// Rejection error message.
        message: String,
    },
}

/// Decision returned by `onMcpStreamEvent`.
#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum McpStreamEventDecision {
    /// Forward SSE event unmodified.
    Continue {
        /// Optional request state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
    },
    /// Replace SSE JSON event payload.
    ReplaceDelta {
        /// Replacement JSON-RPC event payload or JSON string.
        delta: Value,
        /// Optional request state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
    },
    /// Drop this SSE event from the stream.
    DropDelta {
        /// Optional request state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
    },
}

/// Decision returned by `onMcpResponse`.
#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum McpResponseDecision {
    /// Keep upstream JSON-RPC response unmodified.
    Continue {
        /// Optional request state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
    },
    /// Replace JSON-RPC response body.
    ReplaceJson {
        /// Replacement JSON-RPC response payload.
        body: Value,
        /// Optional request state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
    },
}

/// Decision returned by `onMcpUpstreamError`.
#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum McpUpstreamErrorDecision {
    /// Follow default gateway handling (retry fallback on transport error; pass through HTTP/RPC).
    Continue {
        /// Optional request state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
    },
    /// Return the error immediately without trying fallback servers.
    PassThrough {
        /// Optional request state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
    },
    /// Re-run `onMcpPrepareAttempt` on the SAME server (e.g. pick another API key from pool).
    RetryAttempt {
        /// Optional request state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
    },
    /// Advance to the next fallback server candidate if configured.
    NextCandidate {
        /// Optional request state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
    },
    /// Normalize into a structured HTTP + JSON-RPC error response.
    NormalizeError {
        /// HTTP status code (`400..=599`).
        status_code: u16,
        /// Optional JSON-RPC error code.
        #[serde(default)]
        rpc_error_code: Option<i32>,
        /// Optional error message.
        #[serde(default)]
        message: Option<String>,
        /// Optional complete JSON body override.
        #[serde(default)]
        body: Option<Value>,
    },
}

/// Decision returned by `onMcpFinalize`.
#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum McpFinalizeDecision {
    /// Complete without extra audit fields.
    Continue {
        /// Optional audit metadata merged into `script_state`.
        #[serde(default)]
        audit: Option<Map<String, Value>>,
    },
    /// Merge structured audit fields into `script_state`.
    Audit {
        /// Audit fields.
        fields: Map<String, Value>,
    },
}

/// Raw JSON billing return shape from `onMcpBilling`.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawMcpBillingResult {
    /// Billing status (`priced`, `estimated`, `free`, `unpriced`).
    #[serde(default)]
    status: Option<String>,
    /// Currency code (`CNY`, `USD`, ...).
    #[serde(default)]
    currency: Option<String>,
    /// Total amount (`string` or `number`).
    #[serde(default)]
    amount: Option<Value>,
    /// Optional line items / metadata.
    #[serde(default)]
    items: Option<Vec<Value>>,
    /// Optional extra metadata.
    #[serde(default)]
    details: Option<Value>,
}

/// Normalized billing result attached to an MCP request log record.
#[derive(Debug, Clone)]
pub(crate) struct McpBillingOutput {
    /// Monetary amount (`>= 0`).
    pub amount: Option<Decimal>,
    /// Currency code.
    pub currency: Option<String>,
    /// Status string.
    pub status: String,
    /// Structured details JSON.
    pub details: Value,
}

impl Default for McpBillingOutput {
    fn default() -> Self {
        Self {
            amount: None,
            currency: None,
            status: "unpriced".to_string(),
            details: json!({}),
        }
    }
}

/// Merges a `statePatch` JSON map into `script_state`.
pub(crate) fn merge_state_patch(script_state: &mut Value, patch: Option<Map<String, Value>>) {
    let Some(patch) = patch else { return };
    if let Some(obj) = script_state.as_object_mut() {
        for (k, v) in patch {
            if v.is_null() {
                obj.remove(&k);
            } else {
                obj.insert(k, v);
            }
        }
    }
}

/// Applies an [`McpRequestPatch`] onto outgoing transport overrides, JSON-RPC body, and timeout.
pub(crate) fn apply_mcp_request_patch(
    overrides: &mut UpstreamRequestOverrides,
    body: &mut Value,
    timeout_ms: &mut u64,
    patch: McpRequestPatch,
) {
    if let Some(headers) = patch.headers {
        for (k, v) in headers {
            let key = k.trim();
            if !key.is_empty() {
                overrides.headers.insert(key.to_string(), v);
            }
        }
    }
    if let Some(query) = patch.query {
        for (k, v) in query {
            let key = k.trim();
            if !key.is_empty() {
                overrides.query.insert(key.to_string(), v);
            }
        }
    }
    if let Some(env) = patch.env {
        for (k, v) in env {
            let key = k.trim();
            if !key.is_empty() {
                overrides.env.insert(key.to_string(), v);
            }
        }
    }
    if let Some(slot) = patch.credential_slot {
        let trimmed = slot.trim();
        if !trimmed.is_empty() {
            overrides.credential_slot = Some(trimmed.to_string());
        }
    }
    if let Some(body_patch) = patch.body {
        patch_json_object(body, body_patch);
    }
    if let Some(t) = patch.timeout_ms {
        *timeout_ms = (*timeout_ms).min(t.clamp(100, 300_000));
    }
}

/// Deep-merges `patch` into a JSON object (`Null` removes keys).
fn patch_json_object(target: &mut Value, patch: Map<String, Value>) {
    let Some(obj) = target.as_object_mut() else {
        return;
    };
    for (k, v) in patch {
        if v.is_null() {
            obj.remove(&k);
        } else if let Some(sub_patch) = v.as_object().cloned()
            && obj.get(&k).is_some_and(Value::is_object)
            && let Some(existing) = obj.get_mut(&k)
        {
            patch_json_object(existing, sub_patch);
        } else {
            obj.insert(k, v);
        }
    }
}

/// Reject action emitted before upstream execution.
pub(crate) struct McpRejectExit {
    /// HTTP status code (`400..=599`).
    pub status_code: u16,
    /// JSON-RPC error code.
    pub rpc_error_code: i32,
    /// Error message.
    pub message: String,
}

/// Outcome of running `onMcpPrepareAttempt` (`mcpTool` -> `mcpServer`).
pub(crate) enum McpPrepareExit {
    /// Proceed with upstream call using mutated overrides, body, and timeout.
    Continue,
    /// Reject attempt immediately.
    Rejected(McpRejectExit),
}

/// Executes `onMcpPrepareAttempt` hooks (`mcpTool` -> `mcpServer`) for one attempt.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(crate) async fn run_mcp_prepare_attempt_hooks(
    state: &AppState,
    server: &McpServerConfig,
    tool_override: Option<&McpToolOverrideConfig>,
    parent_uid: uuid::Uuid,
    attempt_uid: uuid::Uuid,
    attempt_index: i16,
    method: &str,
    call_kind: &str,
    tool_name: Option<&str>,
    upstream_tool_name: Option<&str>,
    body: &mut Value,
    overrides: &mut UpstreamRequestOverrides,
    timeout_ms: &mut u64,
    script_state: &mut Value,
) -> Result<McpPrepareExit> {
    let mut chain: Vec<(&'static str, &CompiledScriptUnit)> = Vec::new();
    if let Some(tool) = tool_override {
        for u in &tool.compiled.units {
            if u.hooks.iter().any(|h| h == "onMcpPrepareAttempt") {
                chain.push(("mcpTool", u));
            }
        }
    }
    for u in &server.compiled.units {
        if u.hooks.iter().any(|h| h == "onMcpPrepareAttempt") {
            chain.push(("mcpServer", u));
        }
    }

    let slots = server.credential_slots();
    for (scope, unit) in chain {
        let ctx = json!({
            "request": {
                "requestId": parent_uid.to_string(),
                "attemptId": attempt_uid.to_string(),
                "attempt": attempt_index,
                "method": method,
                "callKind": call_kind,
                "toolName": tool_name,
                "upstreamToolName": upstream_tool_name,
                "body": body,
                "headers": overrides.headers,
                "query": overrides.query,
                "env": overrides.env,
            },
            "server": {
                "id": server.id,
                "slug": server.slug,
                "name": server.name,
                "icon": server.icon,
                "tags": server.compiled.tags,
                "meta": server.compiled.meta,
                "transportType": server.transport_type.as_str(),
                "credentialRef": server.id,
                "credentialSlots": slots,
            },
            "tool": tool_override.map(McpToolOverrideConfig::to_entity_info),
            "state": script_state,
        });

        let output = state
            .engine
            .execute_lifecycle_hook(unit, "onMcpPrepareAttempt", &ctx)
            .await
            .with_context(|| {
                format!(
                    "{scope} '{}' script '{}' ('{}') hook onMcpPrepareAttempt failed",
                    server.id, unit.name, unit.id
                )
            })?;
        let Some(output) = output else { continue };
        let decision: McpPrepareAttemptDecision =
            serde_json::from_value(output).with_context(|| {
                format!(
                    "{scope} script '{}' ('{}') hook onMcpPrepareAttempt returned invalid action",
                    unit.name, unit.id
                )
            })?;
        match decision {
            McpPrepareAttemptDecision::Continue {
                request,
                state_patch,
            } => {
                if let Some(patch) = request {
                    apply_mcp_request_patch(overrides, body, timeout_ms, patch);
                }
                merge_state_patch(script_state, state_patch);
            }
            McpPrepareAttemptDecision::PatchRequest { patch, state_patch } => {
                apply_mcp_request_patch(overrides, body, timeout_ms, patch);
                merge_state_patch(script_state, state_patch);
            }
            McpPrepareAttemptDecision::Reject {
                status_code,
                rpc_error_code,
                message,
            } => {
                let code = status_code.unwrap_or(403);
                if !(400..=599).contains(&code) {
                    bail!(
                        "{scope} script '{}' ('{}') reject statusCode {code} must be 400..=599",
                        unit.name,
                        unit.id
                    );
                }
                return Ok(McpPrepareExit::Rejected(McpRejectExit {
                    status_code: code,
                    rpc_error_code: rpc_error_code.unwrap_or(-32003),
                    message,
                }));
            }
        }
    }

    Ok(McpPrepareExit::Continue)
}

/// Builds the sanitized active MCP server candidate list passed to `onMcpListTools` and `onMcpRoute`.
fn build_mcp_server_candidates(state: &AppState, catalog: &RuntimeCatalog) -> Vec<Value> {
    let mcp_health = state.metrics.mcp_health.load_full();
    catalog
        .mcp_servers
        .iter()
        .filter(|s| s.enabled)
        .map(|s| {
            let h = mcp_health.get(&s.id);
            json!({
                "id": s.id,
                "slug": s.slug,
                "name": s.name,
                "icon": s.icon,
                "transportType": s.transport_type.as_str(),
                "tags": s.compiled.tags,
                "meta": s.compiled.meta,
                "health": {
                    "status": h
                        .and_then(|e| e.health.get("status").and_then(Value::as_str))
                        .unwrap_or("unknown"),
                    "suspended": h.is_some_and(|e| e.suspended),
                }
            })
        })
        .collect()
}

/// Runs `onMcpListTools` hooks across enabled `catalog.mcp_routes` in `position` order.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_mcp_list_tools_hooks(
    state: &AppState,
    catalog: &RuntimeCatalog,
    ep: &McpEndpointConfig,
    request_headers: &BTreeMap<String, String>,
    mut tools: Vec<Value>,
    script_state: &mut Value,
) -> Result<McpListToolsExit> {
    let request_id = uuid::Uuid::new_v4().to_string();
    let server_candidates = build_mcp_server_candidates(state, catalog);

    for route in catalog.mcp_routes.iter().filter(|r| r.enabled) {
        for unit in route
            .compiled
            .units
            .iter()
            .filter(|u| u.hooks.iter().any(|h| h == "onMcpListTools"))
        {
            let ctx = json!({
                "request": {
                    "requestId": request_id,
                    "endpoint": ep.to_entity_info(),
                    "headers": request_headers,
                },
                "route": route.to_entity_info(),
                "tools": tools,
                "servers": server_candidates,
                "state": script_state,
            });
            let output = state
                .engine
                .execute_lifecycle_hook(unit, "onMcpListTools", &ctx)
                .await
                .with_context(|| {
                    format!(
                        "mcpRoute '{}' ('{}'), script '{}' ('{}'), hook onMcpListTools failed",
                        route.name, route.id, unit.name, unit.id
                    )
                })?;
            let Some(output) = output else { continue };
            let decision: McpListToolsDecision =
                serde_json::from_value(output).with_context(|| {
                    format!(
                        "mcpRoute '{}' ('{}'), script '{}' ('{}'), hook onMcpListTools returned invalid action",
                        route.name, route.id, unit.name, unit.id
                    )
                })?;
            match decision {
                McpListToolsDecision::Continue { state_patch } => {
                    merge_state_patch(script_state, state_patch);
                }
                McpListToolsDecision::Skip { state_patch } => {
                    merge_state_patch(script_state, state_patch);
                    break;
                }
                McpListToolsDecision::ReplaceTools {
                    tools: next_tools,
                    state_patch,
                } => {
                    merge_state_patch(script_state, state_patch);
                    tools = next_tools;
                }
                McpListToolsDecision::Reject {
                    status_code,
                    rpc_error_code,
                    message,
                } => {
                    let code = status_code.unwrap_or(403);
                    if !(400..=599).contains(&code) {
                        bail!(
                            "mcpRoute '{}' ('{}'), script '{}' ('{}') reject statusCode {code} must be 400..=599",
                            route.name,
                            route.id,
                            unit.name,
                            unit.id
                        );
                    }
                    return Ok(McpListToolsExit::Rejected(McpRejectExit {
                        status_code: code,
                        rpc_error_code: rpc_error_code.unwrap_or(-32003),
                        message,
                    }));
                }
            }
        }
    }

    Ok(McpListToolsExit::Tools(tools))
}

/// Runs `onMcpRoute` hooks across enabled `catalog.mcp_routes` in `position` order.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(crate) async fn run_mcp_route_hooks(
    state: &AppState,
    catalog: &RuntimeCatalog,
    ep: &McpEndpointConfig,
    request_headers: &BTreeMap<String, String>,
    body: &Value,
    parent_uid: uuid::Uuid,
    method: &str,
    call_kind: &str,
    tool_name: Option<&str>,
    matched_summary: Option<Value>,
    script_state: &mut Value,
) -> Result<McpRouteExit> {
    let has_any_hook = catalog.mcp_routes.iter().any(|r| {
        r.enabled
            && r.compiled
                .units
                .iter()
                .any(|u| u.hooks.iter().any(|h| h == "onMcpRoute"))
    });
    if !has_any_hook {
        return Ok(McpRouteExit::Continue);
    }

    let server_candidates = build_mcp_server_candidates(state, catalog);

    for route in catalog.mcp_routes.iter().filter(|r| r.enabled) {
        for unit in route
            .compiled
            .units
            .iter()
            .filter(|u| u.hooks.iter().any(|h| h == "onMcpRoute"))
        {
            let ctx = json!({
                "request": {
                    "requestId": parent_uid.to_string(),
                    "method": method,
                    "callKind": call_kind,
                    "toolName": tool_name,
                    "endpoint": ep.to_entity_info(),
                    "body": body,
                    "headers": request_headers,
                },
                "route": route.to_entity_info(),
                "matched": matched_summary,
                "servers": server_candidates,
                "state": script_state,
            });
            let output = state
                .engine
                .execute_lifecycle_hook(unit, "onMcpRoute", &ctx)
                .await
                .with_context(|| {
                    format!(
                        "mcpRoute '{}' ('{}'), script '{}' ('{}'), hook onMcpRoute failed",
                        route.name, route.id, unit.name, unit.id
                    )
                })?;
            let Some(output) = output else { continue };
            let decision: McpRouteDecision = serde_json::from_value(output).with_context(|| {
                format!(
                    "mcpRoute '{}' ('{}'), script '{}' ('{}'), hook onMcpRoute returned invalid action",
                    route.name, route.id, unit.name, unit.id
                )
            })?;
            match decision {
                McpRouteDecision::Continue { state_patch } => {
                    merge_state_patch(script_state, state_patch);
                }
                McpRouteDecision::Skip { state_patch } => {
                    merge_state_patch(script_state, state_patch);
                    break;
                }
                McpRouteDecision::SelectRoute {
                    server,
                    fallbacks,
                    upstream_tool_name,
                    read_only_only,
                    state_patch,
                } => {
                    merge_state_patch(script_state, state_patch);
                    let Some(primary_server) = catalog
                        .resolve_mcp_server(server.trim())
                        .filter(|s| s.enabled)
                        .cloned()
                    else {
                        bail!(
                            "mcpRoute '{}' ('{}'), script '{}' ('{}'), hook onMcpRoute selected unknown or disabled MCP server '{}'",
                            route.name,
                            route.id,
                            unit.name,
                            unit.id,
                            server
                        );
                    };
                    let mut fallback_servers = Vec::new();
                    for fb in fallbacks {
                        if let Some(srv) = catalog
                            .resolve_mcp_server(fb.trim())
                            .filter(|s| s.enabled && s.id != primary_server.id)
                            && !fallback_servers
                                .iter()
                                .any(|existing: &McpServerConfig| existing.id == srv.id)
                        {
                            fallback_servers.push(srv.clone());
                        }
                    }
                    return Ok(McpRouteExit::Selected(Box::new(DynamicMcpRouteSelection {
                        route_id: route.id.clone(),
                        primary_server,
                        fallback_servers,
                        upstream_tool_name,
                        read_only_only,
                    })));
                }
                McpRouteDecision::Reject {
                    status_code,
                    rpc_error_code,
                    message,
                } => {
                    let code = status_code.unwrap_or(403);
                    if !(400..=599).contains(&code) {
                        bail!(
                            "mcpRoute '{}' ('{}'), script '{}' ('{}') reject statusCode {code} must be 400..=599",
                            route.name,
                            route.id,
                            unit.name,
                            unit.id
                        );
                    }
                    return Ok(McpRouteExit::Rejected(McpRejectExit {
                        status_code: code,
                        rpc_error_code: rpc_error_code.unwrap_or(-32003),
                        message,
                    }));
                }
            }
        }
    }

    Ok(McpRouteExit::Continue)
}

/// Runs synchronous `onMcpStreamEvent` hooks (`mcpServer` -> `mcpTool` -> `mcpRoute` -> `mcpEndpoint`)
/// over captured SSE events, returning the filtered/transformed stream and final JSON payload.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_mcp_stream_event_hooks(
    state: &AppState,
    ep: &McpEndpointConfig,
    route: Option<&McpRouteConfig>,
    server: &McpServerConfig,
    tool_override: Option<&McpToolOverrideConfig>,
    parent_uid: uuid::Uuid,
    attempt_index: i16,
    method: &str,
    tool_name: Option<&str>,
    upstream_status_code: Option<i32>,
    events: Vec<Value>,
    script_state: &mut Value,
) -> Result<(Vec<Value>, Option<Value>)> {
    let units = collect_scoped_units(server, tool_override, route, ep, "onMcpStreamEvent");
    if units.is_empty() {
        let last = events.last().cloned();
        return Ok((events, last));
    }

    let mut out = Vec::with_capacity(events.len());
    for ev in events {
        let mut current = ev;
        let mut dropped = false;
        for (scope, unit) in &units {
            let data_str = serde_json::to_string(&current).unwrap_or_default();
            let ctx = json!({
                "request": {
                    "requestId": parent_uid.to_string(),
                    "attempt": attempt_index,
                    "method": method,
                    "toolName": tool_name,
                },
                "upstream": {
                    "statusCode": upstream_status_code.unwrap_or(200),
                    "protocol": server.transport_type.as_str(),
                },
                "event": {
                    "event": Value::Null,
                    "data": data_str,
                    "json": current,
                },
                "responseState": script_state,
                "state": script_state,
            });
            let output = state
                .engine
                .execute_lifecycle_hook(unit, "onMcpStreamEvent", &ctx)
                .await
                .with_context(|| {
                    format!(
                        "{scope} script '{}' ('{}') hook onMcpStreamEvent failed",
                        unit.name, unit.id
                    )
                })?;
            let Some(output) = output else { continue };
            let decision: McpStreamEventDecision =
                serde_json::from_value(output).with_context(|| {
                    format!(
                        "{scope} script '{}' ('{}') hook onMcpStreamEvent returned invalid action",
                        unit.name, unit.id
                    )
                })?;
            match decision {
                McpStreamEventDecision::Continue { state_patch } => {
                    merge_state_patch(script_state, state_patch);
                }
                McpStreamEventDecision::ReplaceDelta { delta, state_patch } => {
                    merge_state_patch(script_state, state_patch);
                    current = if let Some(s) = delta.as_str() {
                        serde_json::from_str::<Value>(s).unwrap_or(delta)
                    } else {
                        delta
                    };
                }
                McpStreamEventDecision::DropDelta { state_patch } => {
                    merge_state_patch(script_state, state_patch);
                    dropped = true;
                    break;
                }
            }
        }
        if !dropped {
            out.push(current);
        }
    }
    let last = out.last().cloned();
    Ok((out, last))
}

/// Runs synchronous `onMcpResponse` hooks (`mcpServer` -> `mcpTool` -> `mcpRoute` -> `mcpEndpoint`) on JSON output.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_mcp_response_hooks(
    state: &AppState,
    ep: &McpEndpointConfig,
    route: Option<&McpRouteConfig>,
    server: &McpServerConfig,
    tool_override: Option<&McpToolOverrideConfig>,
    parent_uid: uuid::Uuid,
    attempt_index: i16,
    method: &str,
    tool_name: Option<&str>,
    up: &UpstreamMcpResponse,
    mut final_body: Value,
    script_state: &mut Value,
) -> Result<Value> {
    let units = collect_scoped_units(server, tool_override, route, ep, "onMcpResponse");
    for (scope, unit) in units {
        let ctx = json!({
            "request": {
                "requestId": parent_uid.to_string(),
                "attempt": attempt_index,
                "method": method,
                "toolName": tool_name,
            },
            "upstream": {
                "statusCode": up.upstream_status_code.unwrap_or(200),
                "protocol": server.transport_type.as_str(),
                "isStream": up.is_stream,
            },
            "originalJson": final_body,
            "responseState": script_state,
            "state": script_state,
        });
        let output = state
            .engine
            .execute_lifecycle_hook(unit, "onMcpResponse", &ctx)
            .await
            .with_context(|| {
                format!(
                    "{scope} script '{}' ('{}') hook onMcpResponse failed",
                    unit.name, unit.id
                )
            })?;
        let Some(output) = output else { continue };
        let decision: McpResponseDecision = serde_json::from_value(output).with_context(|| {
            format!(
                "{scope} script '{}' ('{}') hook onMcpResponse returned invalid action",
                unit.name, unit.id
            )
        })?;
        match decision {
            McpResponseDecision::Continue { state_patch } => {
                merge_state_patch(script_state, state_patch);
            }
            McpResponseDecision::ReplaceJson { body, state_patch } => {
                merge_state_patch(script_state, state_patch);
                final_body = body;
            }
        }
    }
    Ok(final_body)
}

/// Runs `onMcpUpstreamError` hooks (`mcpTool` -> `mcpServer` -> `mcpRoute` -> `mcpEndpoint`) on upstream errors.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_mcp_upstream_error_hooks(
    state: &AppState,
    ep: &McpEndpointConfig,
    route: Option<&McpRouteConfig>,
    server: &McpServerConfig,
    tool_override: Option<&McpToolOverrideConfig>,
    parent_uid: uuid::Uuid,
    attempt_uid: uuid::Uuid,
    attempt_index: i16,
    method: &str,
    tool_name: Option<&str>,
    error_payload: Value,
    script_state: &mut Value,
) -> Result<Option<McpUpstreamErrorDecision>> {
    let mut chain = Vec::new();
    if let Some(tool) = tool_override {
        for u in &tool.compiled.units {
            if u.hooks.iter().any(|h| h == "onMcpUpstreamError") {
                chain.push(("mcpTool", u));
            }
        }
    }
    for u in &server.compiled.units {
        if u.hooks.iter().any(|h| h == "onMcpUpstreamError") {
            chain.push(("mcpServer", u));
        }
    }
    if let Some(r) = route {
        for u in &r.compiled.units {
            if u.hooks.iter().any(|h| h == "onMcpUpstreamError") {
                chain.push(("mcpRoute", u));
            }
        }
    }
    for u in &ep.compiled.units {
        if u.hooks.iter().any(|h| h == "onMcpUpstreamError") {
            chain.push(("mcpEndpoint", u));
        }
    }

    let slots = server.credential_slots();
    for (scope, unit) in chain {
        let ctx = json!({
            "request": {
                "requestId": parent_uid.to_string(),
                "attemptId": attempt_uid.to_string(),
                "attempt": attempt_index,
                "method": method,
                "toolName": tool_name,
            },
            "server": {
                "id": server.id,
                "slug": server.slug,
                "name": server.name,
                "transportType": server.transport_type.as_str(),
                "credentialSlots": slots,
            },
            "error": error_payload,
            "state": script_state,
        });
        let output = state
            .engine
            .execute_lifecycle_hook(unit, "onMcpUpstreamError", &ctx)
            .await
            .with_context(|| {
                format!(
                    "{scope} script '{}' ('{}') hook onMcpUpstreamError failed",
                    unit.name, unit.id
                )
            })?;
        let Some(output) = output else { continue };
        let decision: McpUpstreamErrorDecision =
            serde_json::from_value(output).with_context(|| {
                format!(
                    "{scope} script '{}' ('{}') hook onMcpUpstreamError returned invalid action",
                    unit.name, unit.id
                )
            })?;
        if let McpUpstreamErrorDecision::NormalizeError { status_code, .. } = &decision
            && !(400..=599).contains(status_code)
        {
            bail!(
                "{scope} script '{}' ('{}') normalizeError statusCode {status_code} must be 400..=599",
                unit.name,
                unit.id
            );
        }
        return Ok(Some(decision));
    }
    Ok(None)
}

/// Runs `onMcpBilling` hooks (`mcpServer` -> `mcpTool`) and returns normalized pricing metadata.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_mcp_billing_hooks(
    state: &AppState,
    ep: &McpEndpointConfig,
    server: &McpServerConfig,
    tool_override: Option<&McpToolOverrideConfig>,
    parent_uid: uuid::Uuid,
    attempt_index: i16,
    method: &str,
    tool_name: Option<&str>,
    status_code: i32,
    error_layer: Option<&str>,
    duration_ms: f64,
    request_bytes: i64,
    response_bytes: i64,
    script_state: &Value,
) -> McpBillingOutput {
    let mut chain = Vec::new();
    for u in &server.compiled.units {
        if u.hooks.iter().any(|h| h == "onMcpBilling") {
            chain.push(("mcpServer", u));
        }
    }
    if let Some(tool) = tool_override {
        for u in &tool.compiled.units {
            if u.hooks.iter().any(|h| h == "onMcpBilling") {
                chain.push(("mcpTool", u));
            }
        }
    }
    if chain.is_empty() {
        return McpBillingOutput::default();
    }

    let mut out = McpBillingOutput::default();
    for (_scope, unit) in chain {
        let ctx = json!({
            "request": {
                "requestId": parent_uid.to_string(),
                "attempt": attempt_index,
                "method": method,
                "toolName": tool_name,
            },
            "endpoint": ep.to_entity_info(),
            "server": server.to_provider_info(),
            "tool": tool_override.map(McpToolOverrideConfig::to_entity_info),
            "statusCode": status_code,
            "errorLayer": error_layer,
            "durationMs": duration_ms,
            "requestBytes": request_bytes,
            "responseBytes": response_bytes,
            "state": script_state,
        });
        let Ok(Some(val)) = state
            .engine
            .execute_lifecycle_hook(unit, "onMcpBilling", &ctx)
            .await
        else {
            continue;
        };
        let Ok(raw) = serde_json::from_value::<RawMcpBillingResult>(val) else {
            continue;
        };
        if let Some(st) = raw.status.as_deref()
            && matches!(st, "priced" | "estimated" | "free" | "unpriced")
        {
            out.status = st.to_string();
        }
        if let Some(curr) = raw
            .currency
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty())
        {
            out.currency = Some(curr.to_ascii_uppercase());
        }
        if let Some(amt_val) = raw.amount {
            let amt_str = amt_val
                .as_str()
                .map_or_else(|| amt_val.to_string(), str::to_string);
            if let Ok(d) = Decimal::from_str(amt_str.trim())
                && d >= Decimal::ZERO
            {
                out.amount = Some(d);
                if out.status == "unpriced" {
                    out.status = "priced".to_string();
                }
            }
        }
        if raw.items.is_some() || raw.details.is_some() {
            out.details = json!({
                "items": raw.items.unwrap_or_default(),
                "details": raw.details,
            });
        }
    }
    out
}

/// Runs `onMcpFinalize` hooks (`mcpRoute` -> `mcpEndpoint`) and merges returned audit fields into `script_state`.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_mcp_finalize_hooks(
    state: &AppState,
    ep: &McpEndpointConfig,
    route: Option<&McpRouteConfig>,
    server: Option<&McpServerConfig>,
    parent_uid: uuid::Uuid,
    attempts: i16,
    method: &str,
    tool_name: Option<&str>,
    status_code: i32,
    upstream_outcome: &str,
    downstream_outcome: &str,
    script_state: &mut Value,
) {
    let mut units = Vec::new();
    if let Some(r) = route {
        for u in &r.compiled.units {
            if u.hooks.iter().any(|h| h == "onMcpFinalize") {
                units.push(u);
            }
        }
    }
    for u in &ep.compiled.units {
        if u.hooks.iter().any(|h| h == "onMcpFinalize") {
            units.push(u);
        }
    }
    for unit in units {
        let ctx = json!({
            "request": {
                "requestId": parent_uid.to_string(),
                "attempts": attempts,
                "method": method,
                "toolName": tool_name,
            },
            "route": {
                "ruleId": route.map(|r| r.id.as_str()),
                "attempts": attempts,
            },
            "endpoint": ep.to_entity_info(),
            "server": server.map(McpServerConfig::to_entity_info),
            "upstream": { "statusCode": status_code, "outcome": upstream_outcome },
            "downstream": { "statusCode": status_code, "outcome": downstream_outcome },
            "state": script_state,
        });
        let Ok(Some(val)) = state
            .engine
            .execute_lifecycle_hook(unit, "onMcpFinalize", &ctx)
            .await
        else {
            continue;
        };
        if let Ok(decision) = serde_json::from_value::<McpFinalizeDecision>(val) {
            match decision {
                McpFinalizeDecision::Continue { audit } => merge_state_patch(script_state, audit),
                McpFinalizeDecision::Audit { fields } => {
                    merge_state_patch(script_state, Some(fields));
                }
            }
        }
    }
}

/// Collects compiled script units matching `hook` in `mcpServer -> mcpTool -> mcpRoute -> mcpEndpoint` order.
fn collect_scoped_units<'a>(
    server: &'a McpServerConfig,
    tool_override: Option<&'a McpToolOverrideConfig>,
    route: Option<&'a McpRouteConfig>,
    ep: &'a McpEndpointConfig,
    hook: &str,
) -> Vec<(&'static str, &'a CompiledScriptUnit)> {
    let mut out = Vec::new();
    for u in &server.compiled.units {
        if u.hooks.iter().any(|h| h == hook) {
            out.push(("mcpServer", u));
        }
    }
    if let Some(tool) = tool_override {
        for u in &tool.compiled.units {
            if u.hooks.iter().any(|h| h == hook) {
                out.push(("mcpTool", u));
            }
        }
    }
    if let Some(r) = route {
        for u in &r.compiled.units {
            if u.hooks.iter().any(|h| h == hook) {
                out.push(("mcpRoute", u));
            }
        }
    }
    for u in &ep.compiled.units {
        if u.hooks.iter().any(|h| h == hook) {
            out.push(("mcpEndpoint", u));
        }
    }
    out
}

/// Converts a hook execution failure into a clean error log message and JSON-RPC error code.
pub(crate) fn format_hook_error(err: &anyhow::Error) -> String {
    format!("{err:#}")
}

/// Validates a `Compile` or `Probe` decision result cleanly.
#[allow(dead_code)]
fn _require_non_empty(s: &str) -> Result<&str> {
    let t = s.trim();
    if t.is_empty() {
        Err(anyhow!("empty string"))
    } else {
        Ok(t)
    }
}
