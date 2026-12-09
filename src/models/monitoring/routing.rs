//! Routing monitoring response DTOs.

use super::MonitoringMeta;
use super::NamedCount;
use std::collections::BTreeMap;

use serde::Serialize;

/// One time-bucketed point for the `routing` monitoring dimension.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutingBucket {
    /// Formatted bucket timestamp label.
    pub label: String,
    /// Request counts keyed by rule ID (Top 5 + `"其他"`).
    pub rule_counts: BTreeMap<String, i64>,
    /// Requests succeeding on the first attempt (`attempt_index = 1` and `2xx`).
    pub first_try_success: i64,
    /// Requests succeeding after retry/fallback (`attempt_index > 1` and `2xx`).
    pub retry_success: i64,
    /// Requests failing (`status_code >= 400`).
    pub final_error: i64,
    /// HTTP 2xx count.
    pub status_2xx: i64,
    /// HTTP 4xx count.
    pub status_4xx: i64,
    /// HTTP 5xx count.
    pub status_5xx: i64,
    /// Other status codes (`< 200`, `3xx`, or `0`).
    pub status_other: i64,
}

/// Per-provider routing volume and success rate summary.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderRoutingStat {
    /// Provider identifier.
    pub provider_id: String,
    /// Provider display name.
    pub provider_name: String,
    /// Total attempts routed to this provider.
    pub request_count: i64,
    /// Success rate percentage (`0.0..=100.0`).
    pub success_rate: f64,
    /// Failed attempt count.
    pub error_count: i64,
}

/// Streaming vs non-streaming request split.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamSplit {
    /// Streaming request count.
    pub stream_count: i64,
    /// Non-streaming request count.
    pub non_stream_count: i64,
}

/// Summary KPIs for the `routing` tab.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutingSummary {
    /// Distinct matched route rule count.
    pub active_rules: i64,
    /// Percentage of requests succeeding on first attempt.
    pub first_try_success_rate: f64,
    /// Count of requests recovered via retry/fallback.
    pub retry_success_count: i64,
    /// Percentage of retried requests that succeeded.
    pub retry_recovery_rate: f64,
    /// Streaming request share percentage.
    pub stream_rate: f64,
}

/// Per-rule scheduling statistics for the `routing` main table.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteRuleStat {
    /// Route rule identifier.
    pub rule_id: String,
    /// Total matched attempts.
    pub request_count: i64,
    /// Traffic share percentage (`0.0..=100.0`).
    pub share_percent: f64,
    /// Distinct `(provider, model)` endpoints targeted by this rule.
    pub endpoint_count: i64,
    /// First-try success rate percentage.
    pub first_try_rate: f64,
    /// Fallback/retry trigger rate percentage.
    pub fallback_rate: f64,
    /// Mean routing script latency in milliseconds.
    pub avg_routing_ms: f64,
    /// Mean total request duration in milliseconds.
    pub avg_duration_ms: f64,
}

/// Call-model to target-model mapping frequency item.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CallModelMappingStat {
    /// Consume-side call model ID.
    pub call_model_id: String,
    /// Target provider ID.
    pub provider_id: String,
    /// Target model ID.
    pub model_id: String,
    /// Target model display name.
    pub model_name: String,
    /// Request count.
    pub request_count: i64,
}

/// Response payload for `GET /api/v1/stats/monitoring/routing`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutingMonitoringResponse {
    /// Shared metadata and filters.
    pub meta: MonitoringMeta,
    /// Window summary KPIs.
    pub summary: RoutingSummary,
    /// Ordered rule keys matching `RoutingBucket::rule_counts`.
    pub rule_series_keys: Vec<String>,
    /// Time-series routing, retry, and status buckets.
    pub buckets: Vec<RoutingBucket>,
    /// Per-rule scheduling statistics table.
    pub rule_stats: Vec<RouteRuleStat>,
    /// Per-provider volume and success rate comparison.
    pub provider_stats: Vec<ProviderRoutingStat>,
    /// Categorical `finish_reason` counts.
    pub finish_reasons: Vec<NamedCount>,
    /// Streaming vs non-streaming split.
    pub stream_split: StreamSplit,
    /// Attempt count distribution (`1次`, `2次`, `3次+`).
    pub attempt_distribution: Vec<NamedCount>,
    /// Call-model to target-model mapping top list.
    pub call_model_mappings: Vec<CallModelMappingStat>,
    /// Token accounting source distribution.
    pub token_sources: Vec<NamedCount>,
}
