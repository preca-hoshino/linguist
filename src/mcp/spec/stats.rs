//! Stats API specification paths.

use super::param_query;
use serde_json::{Map, Value, json};

/// Adds this domain's paths to the shared specification.
#[allow(clippy::too_many_lines)]
pub(super) fn add_paths(paths: &mut Map<String, Value>) {
    // 0. Batched read endpoint (read-only POST, safe for read-only policies)
    paths.insert(
        "/api/v1/batch:read".to_string(),
        json!({
            "post": {
                "tags": ["stats"],
                "operationId": "batchRead",
                "summary": "Execute 1..12 allowlisted read operations in one request, optionally streaming NDJSON results",
                "responses": {
                    "200": { "description": "Buffered responses array or newline-delimited per-operation results" },
                    "400": { "description": "Invalid batch envelope" }
                }
            }
        }),
    );
    // 4. Stats endpoints
    paths.insert(
        "/api/v1/stats/overview".to_string(),
        json!({
            "get": {
                "tags": ["stats"],
                "operationId": "getStatsOverview",
                "summary": "Get overview KPIs, active streak, and daily token heatmap",
                "parameters": [
                    param_query("projectId", "Optional project ID filter", "string"),
                    param_query("providerId", "Optional provider ID filter", "string"),
                    param_query("days", "Calendar days to include (default 365)", "integer"),
                ],
                "responses": { "200": { "description": "Overview statistics" } }
            }
        }),
    );
    paths.insert(
        "/api/v1/stats/leaderboard".to_string(),
        json!({
            "get": {
                "tags": ["stats"],
                "operationId": "getStatsLeaderboard",
                "summary": "Get model decode speed and TTFT leaderboard",
                "parameters": [
                    param_query("projectId", "Optional project ID filter", "string"),
                    param_query("providerId", "Optional provider ID filter", "string"),
                    param_query("days", "Time window in days (0 = all time)", "integer"),
                    param_query("sort", "Sort key: avg_decode_tps | p50_decode_tps | p90_decode_tps | avg_ttft_ms", "string"),
                ],
                "responses": { "200": { "description": "Leaderboard rows" } }
            }
        }),
    );
    paths.insert(
        "/api/v1/stats/daily-models".to_string(),
        json!({
            "get": {
                "tags": ["stats"],
                "operationId": "getStatsDailyModels",
                "summary": "Get daily per-model token usage series",
                "parameters": [
                    param_query("projectId", "Optional project ID filter", "string"),
                    param_query("providerId", "Optional provider ID filter", "string"),
                    param_query("days", "Number of days (e.g. 7, 14, 30, 90)", "integer"),
                ],
                "responses": { "200": { "description": "Daily model breakdown" } }
            }
        }),
    );
    paths.insert(
        "/api/v1/stats/recent-requests".to_string(),
        json!({
            "get": {
                "tags": ["stats"],
                "operationId": "getRecentRequests",
                "summary": "Get paginated request logs with latency, tokens, and billing status",
                "parameters": [
                    param_query("projectId", "Optional project ID filter", "string"),
                    param_query("providerId", "Optional provider ID filter", "string"),
                    param_query("modelId", "Optional model ID filter", "string"),
                    param_query("status", "Status filter: all | success | error", "string"),
                    param_query("startTime", "Inclusive RFC 3339 timestamp", "string"),
                    param_query("endTime", "Exclusive RFC 3339 timestamp", "string"),
                    param_query("page", "1-based page index (default 1)", "integer"),
                    param_query("pageSize", "Page size (1..100, default 20)", "integer"),
                ],
                "responses": { "200": { "description": "Paginated request logs" } }
            }
        }),
    );
    paths.insert(
        "/api/v1/stats/overview/mcp".to_string(),
        json!({
            "get": {
                "tags": ["stats"],
                "operationId": "getMcpOverview",
                "summary": "Get MCP gateway overview KPIs, 53-week daily calls, and cost totals",
                "parameters": [
                    param_query("days", "Calendar days to include (1..371, default 365)", "integer"),
                ],
                "responses": { "200": { "description": "MCP overview statistics" } }
            }
        }),
    );
    paths.insert(
        "/api/v1/stats/mcp-leaderboard".to_string(),
        json!({
            "get": {
                "tags": ["stats"],
                "operationId": "getMcpLeaderboard",
                "summary": "Get top upstream MCP servers and tools by call volume and duration",
                "parameters": [
                    param_query("days", "Window days (1..365, default 30)", "integer"),
                ],
                "responses": { "200": { "description": "MCP leaderboard rows" } }
            }
        }),
    );
    paths.insert(
        "/api/v1/stats/daily-mcp".to_string(),
        json!({
            "get": {
                "tags": ["stats"],
                "operationId": "getDailyMcpStats",
                "summary": "Get daily MCP call counts stacked by upstream server",
                "parameters": [
                    param_query("days", "Number of days (1..365, default 30)", "integer"),
                ],
                "responses": { "200": { "description": "Daily MCP server breakdown" } }
            }
        }),
    );
    paths.insert(
        "/api/v1/stats/mcp-recent-requests".to_string(),
        json!({
            "get": {
                "tags": ["stats"],
                "operationId": "getMcpRecentRequests",
                "summary": "Get paginated MCP call logs with transport, error layer, duration, and billing",
                "parameters": [
                    param_query("endpointId", "Optional MCP endpoint ID filter", "string"),
                    param_query("serverId", "Optional MCP server ID filter", "string"),
                    param_query("errorLayer", "Filter: ok | error | transport | jsonrpc | tool", "string"),
                    param_query("includeProtocol", "Legacy: include protocol & health probe frames if callKind is omitted", "boolean"),
                    param_query("callKind", "Filter: business (default) | protocol | probe | all", "string"),
                    param_query("rpcMethod", "Exact JSON-RPC method filter, e.g. tools/call", "string"),
                    param_query("startTime", "Inclusive RFC 3339 timestamp", "string"),
                    param_query("endTime", "Inclusive RFC 3339 timestamp", "string"),
                    param_query("page", "1-based page index (default 1)", "integer"),
                    param_query("pageSize", "Page size (1..100, default 20)", "integer"),
                ],
                "responses": { "200": { "description": "Paginated MCP call logs" } }
            }
        }),
    );
    paths.insert(
        "/api/v1/stats/reliability".to_string(),
        json!({
            "get": {
                "tags": ["health"],
                "operationId": "getReliabilityHistory",
                "summary": "Get 60-bucket reliability history and circuit breaker status for providers, projects, mcp-servers, or mcp-endpoints",
                "parameters": [
                    super::param_query_required("resource", "Resource kind: providers | projects | mcp-servers | mcp-endpoints", "string"),
                    super::param_query_required("ids", "Comma-separated entity IDs (max 100)", "string"),
                    super::param_query_required("hours", "Window hours: 1 | 24 | 168 | 720", "integer"),
                ],
                "responses": { "200": { "description": "Bucketed reliability samples and circuit state" } }
            }
        }),
    );
}
