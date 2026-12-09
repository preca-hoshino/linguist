//! Stats API specification paths.

use super::param_query;
use serde_json::{Map, Value, json};

/// Adds this domain's paths to the shared specification.
#[allow(clippy::too_many_lines)]
pub(super) fn add_paths(paths: &mut Map<String, Value>) {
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
}
