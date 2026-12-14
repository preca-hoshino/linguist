//! Monitoring API specification paths.

use super::{capitalize_ascii, param_query};
use serde_json::{Map, Value, json};

/// Adds this domain's paths to the shared specification.
#[allow(clippy::too_many_lines)]
pub(super) fn add_paths(paths: &mut Map<String, Value>) {
    // 5. Monitoring endpoints
    let monitoring_params = json!([
        param_query(
            "range",
            "Time range: 1h | 6h | 24h | 7d | 30d | 90d",
            "string"
        ),
        param_query(
            "granularity",
            "Bucket granularity: auto | minute | hour | day",
            "string"
        ),
        param_query(
            "startTime",
            "Optional inclusive RFC 3339 start boundary",
            "string"
        ),
        param_query(
            "endTime",
            "Optional exclusive RFC 3339 end boundary",
            "string"
        ),
        param_query("projectId", "Optional project ID filter", "string"),
        param_query("providerId", "Optional provider ID filter", "string"),
        param_query("modelId", "Optional model ID filter", "string"),
        param_query(
            "streamMode",
            "Stream filter (performance): all | stream | non_stream",
            "string"
        ),
    ]);

    for (kind, summary) in [
        (
            "traffic",
            "Get traffic volume, token breakdown, and RPM/TPM monitoring",
        ),
        (
            "performance",
            "Get TTFT, decode TPS, and gateway overhead percentiles",
        ),
        (
            "routing",
            "Get route hit rates, fallback chains, and candidate distribution",
        ),
        (
            "errors",
            "Get error rates, HTTP status breakdown, and top error details",
        ),
        (
            "cost",
            "Get cost monitoring series, component totals, and rankings",
        ),
    ] {
        paths.insert(
            format!("/api/v1/stats/monitoring/{kind}"),
            json!({
                "get": {
                    "tags": ["monitoring"],
                    "operationId": format!("getMonitoring{}", capitalize_ascii(kind)),
                    "summary": summary,
                    "parameters": monitoring_params,
                    "responses": { "200": { "description": "Monitoring metrics payload" } }
                }
            }),
        );
    }

    paths.insert(
        "/api/v1/stats/monitoring/runtime".to_string(),
        json!({
            "get": {
                "tags": ["monitoring"],
                "operationId": "getMonitoringRuntime",
                "summary": "Get runtime telemetry metrics (CPU, RSS, PG pool, Redis, WS, Boa)",
                "parameters": [
                    param_query("window", "Legacy live window: 5m | 15m (or 1h | 6h | 24h)", "string"),
                    param_query("range", "Unified time range: 1h | 6h | 24h | 7d | 30d | 90d", "string"),
                    param_query("granularity", "Bucket granularity: auto | minute | hour | day", "string"),
                    param_query("startTime", "Optional inclusive RFC 3339 start boundary", "string"),
                    param_query("endTime", "Optional exclusive RFC 3339 end boundary", "string"),
                ],
                "responses": { "200": { "description": "Runtime snapshot and samples" } }
            }
        }),
    );

    paths.insert(
        "/api/v1/stats/monitoring/scripts".to_string(),
        json!({
            "get": {
                "tags": ["monitoring"],
                "operationId": "getMonitoringScripts",
                "summary": "Get v2 script engine hook latency, invocation counts, and failure breakdown",
                "parameters": monitoring_params,
                "responses": { "200": { "description": "Script monitoring metrics" } }
            }
        }),
    );

    let dual_range_params = json!([
        param_query(
            "range",
            "Time range: 1h | 6h | 24h | 7d | 30d | 90d",
            "string"
        ),
        param_query(
            "startTime",
            "Optional inclusive RFC 3339 start boundary",
            "string"
        ),
        param_query(
            "endTime",
            "Optional exclusive RFC 3339 end boundary",
            "string"
        ),
    ]);

    for (path, op_id, summary) in [
        (
            "/api/v1/stats/monitoring/core/usage",
            "getCoreMonitoringUsage",
            "Get cross-domain Core request/call volume and overhead",
        ),
        (
            "/api/v1/stats/monitoring/core/cost",
            "getCoreMonitoringCost",
            "Get cross-domain Core cost breakdown between Model and MCP",
        ),
        (
            "/api/v1/stats/monitoring/core/errors",
            "getCoreMonitoringErrors",
            "Get cross-domain Core error count and error rate comparison",
        ),
        (
            "/api/v1/stats/monitoring/mcp/usage",
            "getMcpMonitoringUsage",
            "Get MCP usage, protocol distribution, hot tools, and bytes",
        ),
        (
            "/api/v1/stats/monitoring/mcp/performance",
            "getMcpMonitoringPerformance",
            "Get MCP latency percentiles and upstream breakdown",
        ),
        (
            "/api/v1/stats/monitoring/mcp/forwarding",
            "getMcpMonitoringForwarding",
            "Get MCP endpoint-to-server forwarding matrix and fallbacks",
        ),
        (
            "/api/v1/stats/monitoring/mcp/errors",
            "getMcpMonitoringErrors",
            "Get MCP three-layer error model (transport / jsonrpc / tool)",
        ),
        (
            "/api/v1/stats/monitoring/mcp/cost",
            "getMcpMonitoringCost",
            "Get MCP cost breakdown by day and endpoint",
        ),
        (
            "/api/v1/stats/monitoring/mcp/sessions",
            "getMcpMonitoringSessions",
            "Get MCP capability sync status and active inflight calls",
        ),
    ] {
        paths.insert(
            path.to_string(),
            json!({
                "get": {
                    "tags": ["monitoring"],
                    "operationId": op_id,
                    "summary": summary,
                    "parameters": dual_range_params,
                    "responses": { "200": { "description": "Monitoring metrics payload" } }
                }
            }),
        );
    }
}
