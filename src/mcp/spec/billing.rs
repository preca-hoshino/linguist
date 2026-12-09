//! Billing API specification paths.

use super::{param_query, param_query_required};
use serde_json::{Map, Value, json};

/// Adds this domain's paths to the shared specification.
#[allow(clippy::too_many_lines)]
pub(super) fn add_paths(paths: &mut Map<String, Value>) {
    // 6. Billing endpoints
    paths.insert(
        "/api/v1/billing/fx".to_string(),
        json!({
            "get": {
                "tags": ["billing"],
                "operationId": "getBillingFx",
                "summary": "Get cached FX conversion rate from source currency to configured display currency",
                "parameters": [
                    param_query_required("currency", "3-letter uppercase ISO currency code (e.g. USD)", "string"),
                ],
                "responses": { "200": { "description": "Cached FX rate" } }
            }
        }),
    );
    paths.insert(
        "/api/v1/billing/report".to_string(),
        json!({
            "get": {
                "tags": ["billing"],
                "operationId": "getBillingReport",
                "summary": "Get bounded date-range billing report and paginated attempts",
                "parameters": [
                    param_query_required("from", "Inclusive start date (YYYY-MM-DD)", "string"),
                    param_query_required("to", "Inclusive end date (YYYY-MM-DD, span < 366 days)", "string"),
                    param_query("projectId", "Optional project ID filter", "string"),
                    param_query("providerId", "Optional provider ID filter", "string"),
                    param_query("modelId", "Optional model ID filter", "string"),
                    param_query("page", "1-based page index (1..100000)", "integer"),
                ],
                "responses": { "200": { "description": "Billing report" } }
            }
        }),
    );
    paths.insert(
        "/api/v1/billing/attempts".to_string(),
        json!({
            "get": {
                "tags": ["billing"],
                "operationId": "getBillingAttempts",
                "summary": "Get all upstream retry attempts and billing details for a requestUid",
                "parameters": [
                    param_query_required("requestUid", "UUID of any attempt in the request group", "string"),
                    param_query("page", "1-based page index", "integer"),
                ],
                "responses": { "200": { "description": "Retry chain attempts and totals" } }
            }
        }),
    );
    paths.insert(
        "/api/v1/stats/billing".to_string(),
        json!({
            "post": {
                "tags": ["billing"],
                "operationId": "queryBillingDashboard",
                "summary": "Query 365-day billing totals and per-request cost rows (read-only)",
                "requestBody": {
                    "required": true,
                    "content": {
                        "application/json": {
                            "schema": { "$ref": "#/components/schemas/DashboardQuery" },
                            "example": {
                                "displayCurrency": "CNY",
                                "requestUids": []
                            }
                        }
                    }
                },
                "responses": { "200": { "description": "Dashboard billing summary" } }
            }
        }),
    );
    paths.insert(
        "/api/v1/stats/billing/attempts".to_string(),
        json!({
            "get": {
                "tags": ["billing"],
                "operationId": "getStatsBillingAttempts",
                "summary": "Alias of GET /api/v1/billing/attempts",
                "parameters": [
                    param_query_required("requestUid", "UUID of any attempt in the request group", "string"),
                    param_query("page", "1-based page index", "integer"),
                ],
                "responses": { "200": { "description": "Retry chain attempts and totals" } }
            }
        }),
    );
}
