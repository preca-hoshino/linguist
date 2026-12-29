//! Error monitoring response DTOs.

use super::MonitoringMeta;
use super::NamedCount;
use serde::Serialize;

/// Summary KPIs for the `errors` (异常) tab.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorsSummary {
    /// Total requests in window.
    pub total_requests: i64,
    /// Total error requests (`status >= 400` or `< 200`).
    pub total_errors: i64,
    /// Overall error rate percentage.
    pub error_rate: f64,
    /// HTTP 429 rate-limit count.
    pub rate_limit_count: i64,
    /// HTTP 429 rate-limit percentage.
    pub rate_limit_rate: f64,
    /// 5xx / 502 / connection timeout count.
    pub timeout_or_5xx_count: i64,
    /// 5xx / timeout percentage.
    pub timeout_or_5xx_rate: f64,
    /// Interrupted SSE stream count.
    pub sse_interrupted_count: i64,
}

/// Time-bucketed error telemetry point for `GET /api/v1/stats/monitoring/errors`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorBucket {
    /// Formatted bucket timestamp label.
    pub label: String,
    /// Total requests in bucket.
    pub total_requests: i64,
    /// Total failed requests.
    pub error_count: i64,
    /// Error rate percentage.
    pub error_rate: Option<f64>,
    /// HTTP 429 count.
    pub status_429: i64,
    /// Other 4xx count.
    pub status_4xx_other: i64,
    /// HTTP 502 count.
    pub status_502: i64,
    /// Other 5xx count.
    pub status_5xx_other: i64,
    /// Mean duration of failed requests in milliseconds.
    pub avg_error_duration_ms: Option<f64>,
    /// Fallback/retry recovered successes.
    pub retry_recovered: i64,
    /// Final failed requests.
    pub final_error: i64,
}

/// Aggregated error detail row joining `request_payloads.error_message`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorDetailRow {
    /// Provider ID.
    pub provider_id: String,
    /// Provider display name.
    pub provider_name: String,
    /// Model ID.
    pub model_id: String,
    /// Model display name.
    pub model_name: String,
    /// Matched route rule ID.
    pub route_rule_id: String,
    /// HTTP status code.
    pub status_code: i32,
    /// Truncated error message snippet.
    pub error_snippet: String,
    /// Occurrence count.
    pub count: i64,
    /// Share of total errors percentage.
    pub share_percent: f64,
    /// Last occurrence ISO timestamp.
    pub last_seen: String,
}

/// Per-entity error count and rate summary.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorEntityStat {
    /// Entity ID.
    pub id: String,
    /// Entity display name.
    pub name: String,
    /// Total requests.
    pub total_requests: i64,
    /// Error count.
    pub error_count: i64,
    /// Error rate percentage.
    pub error_rate: f64,
}

/// Response payload for `GET /api/v1/stats/monitoring/errors`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorsMonitoringResponse {
    /// Shared metadata and filters.
    pub meta: MonitoringMeta,
    /// Window error summary KPIs.
    pub summary: ErrorsSummary,
    /// Time-series error buckets.
    pub buckets: Vec<ErrorBucket>,
    /// Aggregated error details table.
    pub error_details: Vec<ErrorDetailRow>,
    /// Error counts by provider.
    pub by_provider: Vec<ErrorEntityStat>,
    /// Error counts by model.
    pub by_model: Vec<ErrorEntityStat>,
    /// Error counts by project.
    pub by_project: Vec<ErrorEntityStat>,
    /// Error status code category distribution.
    pub status_breakdown: Vec<NamedCount>,
}
