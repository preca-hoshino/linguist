//! In-process REST API dispatcher for MCP `execute` (`linguist.request`).
//!
//! Calls existing `pub(crate)` application functions from `catalog_api`, `stats_api`,
//! `billing_api`, and `service::health` directly in-process, avoiding
//! loopback HTTP overhead and SSRF surface.

use std::collections::BTreeMap;

use axum::http::StatusCode;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use crate::health::{McpSettings, Settings as HealthSettings};
use crate::mcp::auth::{McpAccessPolicy, McpScope};
use crate::mcp::operations::{SideEffect, lookup as lookup_operation};
use crate::mcp_gateway::admin_api::{
    EndpointWriteInput, ListParams as McpListParams, McpLogsQuery, McpRouteReorderInput,
    McpRouteWriteInput, ServerWriteInput, create_endpoint_value, create_mcp_route_value,
    create_server_value, delete_endpoint_value, delete_mcp_route_value, delete_server_value,
    query_endpoint_detail, query_endpoints_list, query_mcp_route_detail, query_mcp_routes_list,
    query_recent_mcp_logs_value, query_server_detail, query_servers_list, reorder_mcp_routes_value,
    rotate_endpoint_key_value, test_server_value, update_endpoint_value, update_mcp_route_value,
    update_server_value,
};
use crate::mcp_gateway::stats_api::{
    RangeQuery as McpRangeQuery, query_core_cost, query_core_errors, query_core_usage,
    query_daily_mcp, query_mcp_cost, query_mcp_errors, query_mcp_forwarding, query_mcp_leaderboard,
    query_mcp_overview, query_mcp_performance, query_mcp_sessions, query_mcp_usage,
};
use crate::service::api_error::ApiError;
use crate::service::billing::{
    AttemptsQuery, DashboardQuery, FxQuery, ReportQuery, query_billing_attempts_value,
    query_billing_dashboard_value, query_billing_report_value, query_fx_value,
};
use crate::service::catalog::{
    BatchInput, Parameters as CatalogParameters, ReorderInput, ValidateScriptsInput,
    batch_catalog_value, create_catalog_value, delete_catalog_value, query_catalog_detail_value,
    query_catalog_list_value, query_catalog_status_value, reorder_catalog_value,
    update_catalog_value, validate_scripts_value,
};
use crate::service::health::query_healthz_value;
use crate::service::stats::{
    DailyModelsQuery, LeaderboardQuery, MonitoringQuery, OverviewQuery, RecentRequestsQuery,
    RuntimeMonitoringQuery, query_daily_models_value, query_leaderboard_value,
    query_monitoring_cost_value, query_monitoring_errors_value, query_monitoring_performance_value,
    query_monitoring_routing_value, query_monitoring_runtime_value, query_monitoring_scripts_value,
    query_monitoring_traffic_value, query_overview_value, query_recent_requests_value,
};
use crate::state::AppState;
use crate::web::health_api::{
    Window as ReliabilityWindow, query_health_settings, query_mcp_health_settings,
    query_reliability_value, resume_mcp_server_value, resume_provider_value,
    update_health_settings, update_mcp_health_settings,
};

/// Normalized request payload passed from the Boa sandbox's `linguist.request()`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpApiRequest {
    /// HTTP method (`GET`, `POST`, `PUT`, `DELETE`).
    pub method: String,
    /// Request path (may include `?query=string`).
    pub path: String,
    /// Optional structured query parameters (overrides URL query parameters on conflict).
    #[serde(default)]
    pub query: Option<Map<String, Value>>,
    /// Optional JSON request body.
    #[serde(default)]
    pub body: Option<Value>,
}

/// Structured result returned from [`dispatch_api_request`].
#[derive(Debug, Clone)]
pub struct McpApiResponse {
    /// HTTP-equivalent status code.
    pub status: u16,
    /// JSON response body (or error envelope `{ error, message }`).
    pub body: Value,
}

impl McpApiResponse {
    /// Returns `true` when the status code is in `200..300`.
    #[must_use]
    pub const fn is_ok(&self) -> bool {
        self.status >= 200 && self.status < 300
    }
}

/// Dispatches an internal Linguist API call in-process while enforcing `policy`.
pub async fn dispatch_api_request(
    state: &AppState,
    policy: McpAccessPolicy,
    req: McpApiRequest,
) -> McpApiResponse {
    let method = req.method.trim().to_ascii_uppercase();
    let (normalized_path, url_query) = match normalize_path_and_query(&req.path) {
        Ok(parts) => parts,
        Err(err) => return api_error_response(err),
    };

    let merged_query = merge_query_maps(url_query, req.query);
    let body = req.body.unwrap_or(Value::Null);

    if let Some(op) = lookup_operation(&method, &normalized_path)
        && !policy.allows_operation(&op)
    {
        if !policy.scopes.allows_any_mask(op.scope_mask) {
            return api_error_response(ApiError::with_message(
                StatusCode::FORBIDDEN,
                "mcp_scope_denied",
                format!(
                    "Access to route '{method} {normalized_path}' is disabled by Admin MCP permissions"
                ),
            ));
        }
        if op.side_effect == SideEffect::Destructive && !policy.allow_destructive {
            return api_error_response(ApiError::with_message(
                StatusCode::FORBIDDEN,
                "mcp_destructive_denied",
                "Destructive delete operations are disabled in Admin MCP permissions",
            ));
        }
        return api_error_response(ApiError::with_message(
            StatusCode::FORBIDDEN,
            "mcp_read_only",
            "MCP server is running in read-only mode",
        ));
    }

    if policy.read_only && is_write_operation(&method, &normalized_path) {
        return api_error_response(ApiError::with_message(
            StatusCode::FORBIDDEN,
            "mcp_read_only",
            "MCP server is running in read-only mode",
        ));
    }

    if let Some(scope) = sensitive_write_scope(&method, &normalized_path, &body)
        && !policy.secret_write_scopes.allows(scope)
    {
        return api_error_response(ApiError::with_message(
            StatusCode::FORBIDDEN,
            "mcp_secret_write_denied",
            "Sensitive API key write operations are disabled for this domain in Admin MCP permissions",
        ));
    }

    let mut resp = route_dispatch(state, &method, &normalized_path, merged_query, body).await;
    if resp.is_ok() && policy.redacts_secrets_for_path(&normalized_path) {
        redact_sensitive_fields(&normalized_path, &mut resp.body);
    }
    resp
}

/// Returns the domain whose sensitive API key / credentials a write request would modify.
fn sensitive_write_scope(method: &str, path: &str, body: &Value) -> Option<McpScope> {
    let is_write = matches!(method, "POST" | "PUT");
    let obj = body.as_object();
    let has_nonempty_str = |key: &str| {
        obj.and_then(|map| map.get(key))
            .and_then(Value::as_str)
            .is_some_and(|value| !value.trim().is_empty())
    };
    let flag_true = |key: &str| {
        obj.and_then(|map| map.get(key))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    };

    if is_write
        && (path == "/api/v1/catalog/providers" || path == "/api/v1/catalog/projects")
        && (has_nonempty_str("apiKey") || flag_true("clearApiKey"))
    {
        return Some(McpScope::ModelCatalog);
    }

    if method == "POST"
        && path.starts_with("/api/v1/mcp/endpoints/")
        && path.ends_with("/rotate-key")
    {
        return Some(McpScope::McpCatalog);
    }

    if is_write && path == "/api/v1/mcp/endpoints" && has_nonempty_str("apiKey") {
        return Some(McpScope::McpCatalog);
    }

    if is_write && path == "/api/v1/mcp/servers" {
        let has_credentials = obj
            .and_then(|map| map.get("credentials"))
            .is_some_and(|value| {
                if value.is_null() {
                    false
                } else if let Some(text) = value.as_str() {
                    !text.trim().is_empty()
                } else if let Some(map) = value.as_object() {
                    !map.is_empty()
                } else {
                    true
                }
            });
        if has_credentials || flag_true("clearCredentials") {
            return Some(McpScope::McpCatalog);
        }
    }

    None
}

/// Returns `true` if `(method, path)` corresponds to a supported MCP-accessible route.
#[must_use]
pub fn is_supported_route(method: &str, path: &str) -> bool {
    lookup_operation(method, path).is_some()
}

/// Dispatches a normalized `(method, path)` to the underlying `pub(crate)` service function.
#[allow(clippy::too_many_lines)]
async fn route_dispatch(
    state: &AppState,
    method: &str,
    path: &str,
    query: Map<String, Value>,
    body: Value,
) -> McpApiResponse {
    match (method, path) {
        ("GET", "/healthz") => {
            let (status, val) = query_healthz_value(state).await;
            McpApiResponse {
                status: status.as_u16(),
                body: val,
            }
        }
        ("GET", "/api/v1/catalog/status") => {
            result_to_response(query_catalog_status_value(state).await)
        }
        ("GET", "/api/v1/catalog/icons") => {
            result_to_response(crate::service::custom_icons::catalog(state.db_pool.as_ref()).await)
        }
        ("POST", "/api/v1/catalog/scripts/validate") => {
            let input: ValidateScriptsInput = match parse_value(body, "invalid_payload") {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(validate_scripts_value(state, &input))
        }
        ("POST", "/api/v1/batch:read") => {
            result_to_response(crate::service::batch::execute_batch_rpc(state, body).await)
        }
        ("GET", "/api/v1/stats/overview") => {
            let q: OverviewQuery = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_overview_value(state, &q, false).await)
        }
        ("GET", "/api/v1/stats/leaderboard") => {
            let q: LeaderboardQuery = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_leaderboard_value(state, &q, false).await)
        }
        ("GET", "/api/v1/stats/daily-models") => {
            let q: DailyModelsQuery = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_daily_models_value(state, &q, false).await)
        }
        ("GET", "/api/v1/stats/recent-requests") => {
            let q: RecentRequestsQuery = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_recent_requests_value(state, &q).await)
        }
        ("GET", "/api/v1/stats/monitoring/traffic") => {
            let q: MonitoringQuery = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_monitoring_traffic_value(state, &q, false).await)
        }
        ("GET", "/api/v1/stats/monitoring/performance") => {
            let q: MonitoringQuery = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_monitoring_performance_value(state, &q, false).await)
        }
        ("GET", "/api/v1/stats/monitoring/routing") => {
            let q: MonitoringQuery = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_monitoring_routing_value(state, &q, false).await)
        }
        ("GET", "/api/v1/stats/monitoring/errors") => {
            let q: MonitoringQuery = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_monitoring_errors_value(state, &q, false).await)
        }
        ("GET", "/api/v1/stats/monitoring/cost") => {
            let q: MonitoringQuery = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_monitoring_cost_value(state, &q, false).await)
        }
        ("GET", "/api/v1/stats/monitoring/scripts") => {
            let q: MonitoringQuery = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_monitoring_scripts_value(state, &q, false).await)
        }
        ("GET", "/api/v1/stats/monitoring/runtime") => {
            let q: RuntimeMonitoringQuery = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_monitoring_runtime_value(state, &q).await)
        }
        ("GET", "/api/v1/billing/fx") => {
            let q: FxQuery = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_fx_value(state, &q).await)
        }
        ("GET", "/api/v1/billing/report") => {
            let q: ReportQuery = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_billing_report_value(state, &q).await)
        }
        ("GET", "/api/v1/billing/attempts" | "/api/v1/stats/billing/attempts") => {
            let q: AttemptsQuery = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_billing_attempts_value(state, &q).await)
        }
        ("POST", "/api/v1/stats/billing") => {
            let normalized_body = if body.is_null() { json!({}) } else { body };
            let q: DashboardQuery = match parse_value(normalized_body, "invalid_query") {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_billing_dashboard_value(state, &q).await)
        }
        ("GET", "/api/v1/stats/overview/mcp") => {
            let q: McpRangeQuery = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_mcp_overview(state, &q).await)
        }
        ("GET", "/api/v1/stats/mcp-leaderboard") => {
            let q: McpRangeQuery = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_mcp_leaderboard(state, &q).await)
        }
        ("GET", "/api/v1/stats/daily-mcp") => {
            let q: McpRangeQuery = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_daily_mcp(state, &q).await)
        }
        ("GET", "/api/v1/stats/mcp-recent-requests") => {
            let q: McpLogsQuery = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_recent_mcp_logs_value(state, &q).await)
        }
        ("GET", "/api/v1/stats/monitoring/core/usage") => {
            let q: McpRangeQuery = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_core_usage(state, &q).await)
        }
        ("GET", "/api/v1/stats/monitoring/core/cost") => {
            let q: McpRangeQuery = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_core_cost(state, &q).await)
        }
        ("GET", "/api/v1/stats/monitoring/core/errors") => {
            let q: McpRangeQuery = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_core_errors(state, &q).await)
        }
        ("GET", "/api/v1/stats/monitoring/mcp/usage") => {
            let q: McpRangeQuery = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_mcp_usage(state, &q).await)
        }
        ("GET", "/api/v1/stats/monitoring/mcp/performance") => {
            let q: McpRangeQuery = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_mcp_performance(state, &q).await)
        }
        ("GET", "/api/v1/stats/monitoring/mcp/forwarding") => {
            let q: McpRangeQuery = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_mcp_forwarding(state, &q).await)
        }
        ("GET", "/api/v1/stats/monitoring/mcp/errors") => {
            let q: McpRangeQuery = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_mcp_errors(state, &q).await)
        }
        ("GET", "/api/v1/stats/monitoring/mcp/cost") => {
            let q: McpRangeQuery = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_mcp_cost(state, &q).await)
        }
        ("GET", "/api/v1/stats/monitoring/mcp/sessions") => {
            result_to_response(query_mcp_sessions(state).await)
        }
        ("GET", "/api/v1/stats/reliability") => {
            let q: ReliabilityWindow = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_reliability_value(state, &q).await)
        }
        ("GET", "/api/v1/health/settings") => {
            result_to_response(query_health_settings(state).await)
        }
        ("PUT", "/api/v1/health/settings") => {
            let input: HealthSettings = match parse_value(body, "invalid_health_settings") {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(update_health_settings(state, input).await)
        }
        ("GET", "/api/v1/health/mcp/settings") => {
            result_to_response(query_mcp_health_settings(state).await)
        }
        ("PUT", "/api/v1/health/mcp/settings") => {
            let input: McpSettings = match parse_value(body, "invalid_health_settings") {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(update_mcp_health_settings(state, input).await)
        }
        ("GET", "/api/v1/mcp/servers") => {
            let p: McpListParams = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_servers_list(state, &p).await)
        }
        ("GET", "/api/v1/mcp/servers/detail") => {
            let p: McpListParams = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_server_detail(state, p.id.as_deref().unwrap_or("")).await)
        }
        ("POST", "/api/v1/mcp/servers") => {
            let input: ServerWriteInput = match parse_value(body, "invalid_payload") {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(create_server_value(state, input).await)
        }
        ("PUT", "/api/v1/mcp/servers") => {
            let input: ServerWriteInput = match parse_value(body, "invalid_payload") {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(update_server_value(state, input).await)
        }
        ("DELETE", "/api/v1/mcp/servers") => {
            let p: McpListParams = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(delete_server_value(state, p.id.as_deref().unwrap_or("")).await)
        }
        ("GET", "/api/v1/mcp/endpoints") => {
            let p: McpListParams = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_endpoints_list(state, &p).await)
        }
        ("GET", "/api/v1/mcp/endpoints/detail") => {
            let p: McpListParams = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_endpoint_detail(state, p.id.as_deref().unwrap_or("")).await)
        }
        ("POST", "/api/v1/mcp/endpoints") => {
            let input: EndpointWriteInput = match parse_value(body, "invalid_payload") {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(create_endpoint_value(state, input).await)
        }
        ("PUT", "/api/v1/mcp/endpoints") => {
            let input: EndpointWriteInput = match parse_value(body, "invalid_payload") {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(update_endpoint_value(state, input).await)
        }
        ("DELETE", "/api/v1/mcp/endpoints") => {
            let p: McpListParams = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(delete_endpoint_value(state, p.id.as_deref().unwrap_or("")).await)
        }
        ("GET", "/api/v1/mcp/routes") => {
            let p: McpListParams = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_mcp_routes_list(state, &p).await)
        }
        ("GET", "/api/v1/mcp/routes/detail") => {
            let p: McpListParams = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_mcp_route_detail(state, p.id.as_deref().unwrap_or("")).await)
        }
        ("POST", "/api/v1/mcp/routes") => {
            let input: McpRouteWriteInput = match parse_value(body, "invalid_payload") {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(create_mcp_route_value(state, input).await)
        }
        ("PUT", "/api/v1/mcp/routes") => {
            let input: McpRouteWriteInput = match parse_value(body, "invalid_payload") {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(update_mcp_route_value(state, input).await)
        }
        ("DELETE", "/api/v1/mcp/routes") => {
            let p: McpListParams = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(delete_mcp_route_value(state, p.id.as_deref().unwrap_or("")).await)
        }
        ("POST", "/api/v1/mcp/routes/reorder") => {
            let input: McpRouteReorderInput = match parse_value(body, "invalid_payload") {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(reorder_mcp_routes_value(state, &input).await)
        }
        ("POST", _) => {
            if let Some(id) = path
                .strip_prefix("/api/v1/mcp/servers/")
                .and_then(|s| s.strip_suffix("/test"))
                && !id.is_empty()
                && !id.contains('/')
            {
                return result_to_response(test_server_value(state, id).await);
            }
            if let Some(id) = path
                .strip_prefix("/api/v1/mcp/endpoints/")
                .and_then(|s| s.strip_suffix("/rotate-key"))
                && !id.is_empty()
                && !id.contains('/')
            {
                return result_to_response(rotate_endpoint_key_value(state, id).await);
            }
            if let Some(id) = path
                .strip_prefix("/api/v1/health/providers/")
                .and_then(|s| s.strip_suffix("/resume"))
                && !id.is_empty()
                && !id.contains('/')
            {
                return result_to_response(resume_provider_value(state, id).await);
            }
            if let Some(id) = path
                .strip_prefix("/api/v1/health/mcp-servers/")
                .and_then(|s| s.strip_suffix("/resume"))
                && !id.is_empty()
                && !id.contains('/')
            {
                return result_to_response(resume_mcp_server_value(state, id).await);
            }
            dispatch_catalog_route(state, method, path, query, body).await
        }
        _ => dispatch_catalog_route(state, method, path, query, body).await,
    }
}

/// Catalog route action parsed from `/api/v1/catalog/{resource}[/action]`.
enum CatalogRoute<'a> {
    /// Paginated list (`GET /api/v1/catalog/{resource}`).
    List(&'a str),
    /// Single-item detail (`GET /api/v1/catalog/{resource}/detail`).
    Detail(&'a str),
    /// Create entry (`POST /api/v1/catalog/{resource}`).
    Create(&'a str),
    /// Update entry (`PUT /api/v1/catalog/{resource}`).
    Update(&'a str),
    /// Soft-delete entry (`DELETE /api/v1/catalog/{resource}`).
    Delete(&'a str),
    /// Reorder entries (`POST /api/v1/catalog/{resource}/reorder`).
    Reorder(&'a str),
    /// Batch action (`POST /api/v1/catalog/{resource}/batch`).
    Batch(&'a str),
}

/// Parses a catalog resource route if `resource` is one of the 5 catalog tables.
fn parse_catalog_route<'a>(method: &str, path: &'a str) -> Option<CatalogRoute<'a>> {
    let rest = path.strip_prefix("/api/v1/catalog/")?;
    let is_valid_resource = |r: &str| {
        matches!(
            r,
            "providers" | "provider-models" | "projects" | "project-models" | "routes"
        )
    };
    if let Some((resource, action)) = rest.split_once('/') {
        if !is_valid_resource(resource) {
            return None;
        }
        match (method, action) {
            ("GET", "detail") => Some(CatalogRoute::Detail(resource)),
            ("POST", "reorder") => Some(CatalogRoute::Reorder(resource)),
            ("POST", "batch") => Some(CatalogRoute::Batch(resource)),
            _ => None,
        }
    } else if is_valid_resource(rest) {
        match method {
            "GET" => Some(CatalogRoute::List(rest)),
            "POST" => Some(CatalogRoute::Create(rest)),
            "PUT" => Some(CatalogRoute::Update(rest)),
            "DELETE" => Some(CatalogRoute::Delete(rest)),
            _ => None,
        }
    } else {
        None
    }
}

/// Dispatches catalog CRUD/reorder/batch routes.
async fn dispatch_catalog_route(
    state: &AppState,
    method: &str,
    path: &str,
    query: Map<String, Value>,
    body: Value,
) -> McpApiResponse {
    let Some(route) = parse_catalog_route(method, path) else {
        return api_error_response(ApiError::with_message(
            StatusCode::NOT_FOUND,
            "not_found",
            format!("Unknown or unsupported Linguist API route: {method} {path}"),
        ));
    };

    match route {
        CatalogRoute::List(resource) => {
            let params: CatalogParameters = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_catalog_list_value(state, resource, &params).await)
        }
        CatalogRoute::Detail(resource) => {
            let params: CatalogParameters = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(query_catalog_detail_value(state, resource, &params).await)
        }
        CatalogRoute::Create(resource) => {
            result_to_response(create_catalog_value(state, resource, body).await)
        }
        CatalogRoute::Update(resource) => {
            result_to_response(update_catalog_value(state, resource, body).await)
        }
        CatalogRoute::Delete(resource) => {
            let params: CatalogParameters = match parse_query_map(query) {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(delete_catalog_value(state, resource, &params).await)
        }
        CatalogRoute::Reorder(resource) => {
            let input: ReorderInput = match parse_value(body, "invalid_payload") {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(reorder_catalog_value(state, resource, &input).await)
        }
        CatalogRoute::Batch(resource) => {
            let input: BatchInput = match parse_value(body, "invalid_payload") {
                Ok(v) => v,
                Err(err) => return api_error_response(err),
            };
            result_to_response(batch_catalog_value(state, resource, &input).await)
        }
    }
}

/// Returns `true` when `(method, path)` mutates persistent catalog state.
fn is_write_operation(method: &str, path: &str) -> bool {
    lookup_operation(method, path).map_or_else(
        || method != "GET",
        |operation| {
            !matches!(
                operation.side_effect,
                SideEffect::Read | SideEffect::Validate
            )
        },
    )
}

/// Redacts plaintext secrets in Model & MCP catalog responses when enabled.
fn redact_sensitive_fields(path: &str, body: &mut Value) {
    if !path.starts_with("/api/v1/catalog/") && !path.starts_with("/api/v1/mcp/") {
        return;
    }
    if let Some(root) = body.as_object_mut() {
        redact_item_object(root);
    }
    if let Some(item) = body.get_mut("item").and_then(Value::as_object_mut) {
        redact_item_object(item);
    }
    if let Some(items) = body.get_mut("items").and_then(Value::as_array_mut) {
        for entry in items {
            if let Some(obj) = entry.as_object_mut() {
                redact_item_object(obj);
            }
        }
    }
}

/// Masks `apiKey`, `previousApiKey`, `credentials`, and transport secret maps inside a catalog item.
fn redact_item_object(obj: &mut Map<String, Value>) {
    if let Some(api_key) = obj.get("apiKey").and_then(Value::as_str) {
        let has_key = !api_key.is_empty();
        obj.insert("hasApiKey".to_string(), Value::Bool(has_key));
        if has_key {
            obj.insert(
                "apiKey".to_string(),
                Value::String("[REDACTED]".to_string()),
            );
        }
    }
    if let Some(prev) = obj.get("previousApiKey").and_then(Value::as_str)
        && !prev.is_empty()
    {
        obj.insert(
            "previousApiKey".to_string(),
            Value::String("[REDACTED]".to_string()),
        );
    }
    if obj.get("credentials").is_some_and(|v| !v.is_null()) {
        obj.insert(
            "credentials".to_string(),
            Value::String("[REDACTED]".to_string()),
        );
    }
    if let Some(cfg) = obj
        .get_mut("transportConfig")
        .and_then(Value::as_object_mut)
    {
        for secret_map_key in ["headers", "env"] {
            if let Some(map) = cfg.get_mut(secret_map_key).and_then(Value::as_object_mut) {
                for val in map.values_mut() {
                    if !val.is_null() {
                        *val = Value::String("[REDACTED]".to_string());
                    }
                }
            }
        }
    }
}

/// Validates and splits `raw_path` into a normalized path and parsed URL query map.
fn normalize_path_and_query(raw_path: &str) -> Result<(String, BTreeMap<String, Value>), ApiError> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err(ApiError::with_message(
            StatusCode::BAD_REQUEST,
            "invalid_path",
            "Path must be non-empty",
        ));
    }

    let (path_part, query_part) = trimmed.split_once('?').unwrap_or((trimmed, ""));
    let with_leading = if path_part.starts_with('/') {
        path_part.to_string()
    } else {
        format!("/{path_part}")
    };
    if with_leading.split('/').any(|seg| seg == "..") {
        return Err(ApiError::with_message(
            StatusCode::BAD_REQUEST,
            "invalid_path",
            "Path traversal is not allowed",
        ));
    }
    let normalized = with_leading.trim_end_matches('/');
    let normalized = if normalized.is_empty() {
        "/".to_string()
    } else {
        normalized.to_string()
    };

    let mut url_query = BTreeMap::new();
    if !query_part.is_empty() {
        for pair in query_part.split('&') {
            if pair.is_empty() {
                continue;
            }
            let (raw_k, raw_v) = pair.split_once('=').unwrap_or((pair, ""));
            let k = percent_decode(raw_k);
            let v = percent_decode(raw_v);
            url_query.insert(k.clone(), coerce_url_query_value(&k, v));
        }
    }

    Ok((normalized, url_query))
}

/// Coerces URL query string values for known integer/boolean query fields while keeping
/// string fields (like `q`, `id`, `projectId`) as strings.
fn coerce_url_query_value(key: &str, val: String) -> Value {
    match key {
        "page" | "pageSize" | "page_size" | "limit" | "days" | "hours" | "expectedRevision"
        | "expected_revision" => val
            .parse::<i64>()
            .map_or(Value::String(val), |n| Value::Number(n.into())),
        "enabled" | "includeProtocol" | "include_protocol" => match val.as_str() {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            _ => Value::String(val),
        },
        _ => Value::String(val),
    }
}

/// Merges URL query parameters and explicit `query` object (`query` takes precedence).
fn merge_query_maps(
    url_query: BTreeMap<String, Value>,
    explicit: Option<Map<String, Value>>,
) -> Map<String, Value> {
    let mut merged = Map::new();
    for (k, v) in url_query {
        merged.insert(k, v);
    }
    if let Some(map) = explicit {
        for (k, v) in map {
            if !v.is_null() {
                merged.insert(k, v);
            }
        }
    }
    merged
}

/// Deserializes merged query parameters into `T`.
fn parse_query_map<T: DeserializeOwned>(query: Map<String, Value>) -> Result<T, ApiError> {
    serde_json::from_value(Value::Object(query)).map_err(|err| {
        ApiError::with_message(StatusCode::BAD_REQUEST, "invalid_query", err.to_string())
    })
}

/// Deserializes a JSON body into `T`.
fn parse_value<T: DeserializeOwned>(value: Value, code: &str) -> Result<T, ApiError> {
    serde_path_to_error::deserialize(value)
        .map_err(|err| ApiError::with_message(StatusCode::BAD_REQUEST, code, err.to_string()))
}

/// Converts a service `Result<Value, ApiError>` into [`McpApiResponse`].
fn result_to_response(res: Result<Value, ApiError>) -> McpApiResponse {
    match res {
        Ok(val) => McpApiResponse {
            status: StatusCode::OK.as_u16(),
            body: val,
        },
        Err(err) => api_error_response(err),
    }
}

/// Converts an [`ApiError`] into [`McpApiResponse`] using the shared error envelope.
#[allow(clippy::needless_pass_by_value)]
fn api_error_response(err: ApiError) -> McpApiResponse {
    let (_, body) = err.error_body();
    McpApiResponse {
        status: err.status.as_u16(),
        body,
    }
}

/// Minimal URL percent-decoder for query parameters inside `linguist.request({ path })`.
fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (from_hex(bytes[i + 1]), from_hex(bytes[i + 2]))
        {
            out.push((h << 4) | l);
            i += 3;
            continue;
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Decodes one ASCII hex digit.
const fn from_hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::spec::resolved_openapi_spec;

    #[test]
    fn openapi_spec_routes_match_dispatcher_and_exclude_auth_and_mcp() {
        let spec = resolved_openapi_spec();
        let paths = spec.get("paths").and_then(Value::as_object);
        assert!(paths.is_some());
        if let Some(paths) = paths {
            assert!(!paths.is_empty());
            for (path, methods) in paths {
                if let Some(method_map) = methods.as_object() {
                    for method in method_map.keys() {
                        assert!(
                            is_supported_route(method, path),
                            "OpenAPI route {method} {path} is not handled by McpApiDispatcher"
                        );
                    }
                }
            }
        }

        assert!(!is_supported_route("GET", "/api/v1/mcp/info"));
        assert!(!is_supported_route("POST", "/api/v1/mcp/token/rotate"));
        assert!(!is_supported_route("GET", "/auth/login"));
        assert!(!is_supported_route("GET", "/api/auth/me"));
    }

    #[test]
    fn openapi_write_operations_match_the_mcp_read_only_policy() {
        let spec = resolved_openapi_spec();
        let Some(paths) = spec.get("paths").and_then(Value::as_object) else {
            return;
        };
        for (path, methods) in paths {
            let Some(methods) = methods.as_object() else {
                continue;
            };
            for method in methods.keys() {
                let is_safe_post = method.eq_ignore_ascii_case("post")
                    && matches!(
                        path.as_str(),
                        "/api/v1/catalog/scripts/validate"
                            | "/api/v1/stats/billing"
                            | "/api/v1/batch:read"
                    );
                let expected_write = !method.eq_ignore_ascii_case("get") && !is_safe_post;
                let actual_write = is_write_operation(&method.to_ascii_uppercase(), path);
                assert_eq!(
                    actual_write, expected_write,
                    "read-only policy mismatch for {method} {path}"
                );
            }
        }
    }

    #[test]
    fn redact_sensitive_fields_masks_provider_and_project_keys() {
        let mut detail = json!({
            "revision": 3,
            "item": {
                "id": "prv_12345678",
                "apiKey": "lin-model-secret-value"
            }
        });
        redact_sensitive_fields("/api/v1/catalog/providers/detail", &mut detail);
        assert_eq!(detail["item"]["apiKey"], "[REDACTED]");
        assert_eq!(detail["item"]["hasApiKey"], true);

        let mut mcp_ep = json!({
            "item": {
                "id": "mep_12345678",
                "apiKey": "lin-mcp-secret-value"
            }
        });
        redact_sensitive_fields("/api/v1/mcp/endpoints/detail", &mut mcp_ep);
        assert_eq!(mcp_ep["item"]["apiKey"], "[REDACTED]");
        assert_eq!(mcp_ep["item"]["hasApiKey"], true);

        let mut mcp_srv = json!({
            "item": {
                "id": "msv_12345678",
                "credentials": { "bearerToken": "tok_secret" },
                "transportConfig": {
                    "url": "https://example.com/mcp",
                    "headers": { "Authorization": "Bearer abc" },
                    "env": { "TOKEN": "xyz" }
                }
            }
        });
        redact_sensitive_fields("/api/v1/mcp/servers/detail", &mut mcp_srv);
        assert_eq!(mcp_srv["item"]["credentials"], "[REDACTED]");
        assert_eq!(
            mcp_srv["item"]["transportConfig"]["headers"]["Authorization"],
            "[REDACTED]"
        );
        assert_eq!(
            mcp_srv["item"]["transportConfig"]["env"]["TOKEN"],
            "[REDACTED]"
        );
        assert_eq!(
            mcp_srv["item"]["transportConfig"]["url"],
            "https://example.com/mcp"
        );
    }
}
