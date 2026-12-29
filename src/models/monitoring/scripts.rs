//! DTOs for the `scripts` (脚本) monitoring dimension.

use std::collections::BTreeMap;

use serde::Serialize;

use super::{MonitoringMeta, NamedCount};

/// Aggregate KPI metrics for the `scripts` monitoring dimension.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptsSummary {
    /// Total script invocations in window.
    pub total_executions: i64,
    /// Completed script invocations.
    pub completed_count: i64,
    /// Failed script invocations.
    pub failed_count: i64,
    /// Completion rate percentage (`0..=100`).
    pub success_rate: f64,
    /// Distinct script IDs executed in window.
    pub active_scripts: i64,
    /// Average execution duration (ms).
    pub avg_duration_ms: f64,
    /// P50 execution duration (ms).
    pub duration_p50: f64,
    /// P90 execution duration (ms).
    pub duration_p90: f64,
    /// P99 execution duration (ms).
    pub duration_p99: f64,
    /// Process-lifetime outbound `linguist.http` call count.
    pub http_calls: u64,
    /// Process-lifetime outbound `linguist.http` cache hit count.
    pub http_cache_hits: u64,
    /// Process-lifetime SSRF-blocked request count.
    pub http_ssrf_blocked: u64,
    /// Process-lifetime `linguist.http` error count.
    pub http_errors: u64,
    /// Process-lifetime script admission rejections.
    pub admission_rejected: u64,
}

/// Time-bucketed script execution and latency metrics.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptBucket {
    /// Display bucket label.
    pub label: String,
    /// Total invocations in bucket.
    pub executions: i64,
    /// Completed invocations in bucket.
    pub completed: i64,
    /// Failed invocations in bucket.
    pub failed: i64,
    /// Failure percentage in bucket (`0..=100`).
    pub error_rate: Option<f64>,
    /// Invocation counts per hook name in bucket.
    pub hook_counts: BTreeMap<String, i64>,
    /// Mean execution duration (ms).
    pub avg_duration_ms: Option<f64>,
    /// P50 execution duration (ms).
    pub duration_p50: Option<f64>,
    /// P90 execution duration (ms).
    pub duration_p90: Option<f64>,
    /// P99 execution duration (ms).
    pub duration_p99: Option<f64>,
}

/// Per-script invocation and latency summary row.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptRankItem {
    /// Stable script identifier.
    pub script_id: String,
    /// Script display name.
    pub script_name: String,
    /// Script filename slug.
    pub script_slug: String,
    /// Owning resource type (`provider`, `project`, `route`, `provider_model`, etc.).
    pub owner_type: String,
    /// Owning resource identifier.
    pub owner_id: String,
    /// Owning resource display name.
    pub owner_name: String,
    /// Owning resource slug.
    pub owner_slug: String,
    /// Owning resource icon slug.
    pub owner_icon: String,
    /// Optional parent resource identifier.
    pub parent_id: Option<String>,
    /// Optional parent resource display name.
    pub parent_name: Option<String>,
    /// Optional parent resource icon slug.
    pub parent_icon: Option<String>,
    /// Total executions in window.
    pub executions: i64,
    /// Failed executions in window.
    pub failed_count: i64,
    /// Success percentage (`0..=100`).
    pub success_rate: f64,
    /// Mean execution duration (ms).
    pub avg_duration_ms: f64,
    /// P90 execution duration (ms).
    pub p90_duration_ms: f64,
    /// Most frequent hook executed by this script.
    pub primary_hook: String,
}

/// Response payload for `GET /api/v1/stats/monitoring/scripts`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptsMonitoringResponse {
    /// Shared query metadata and catalog entities.
    pub meta: MonitoringMeta,
    /// Summary KPI values.
    pub summary: ScriptsSummary,
    /// Ordered hook keys present across buckets.
    pub hook_series_keys: Vec<String>,
    /// Continuous time-bucketed metrics.
    pub buckets: Vec<ScriptBucket>,
    /// Execution counts grouped by hook name.
    pub by_hook: Vec<NamedCount>,
    /// Execution counts grouped by owner resource type.
    pub by_owner_type: Vec<NamedCount>,
    /// Execution counts grouped by probe/script decision.
    pub decisions: Vec<NamedCount>,
    /// Failed execution counts grouped by error category.
    pub error_categories: Vec<NamedCount>,
    /// Latency distribution buckets (`<1ms`, `1-5ms`, `5-20ms`, `20-100ms`, `>100ms`).
    pub duration_histogram: Vec<NamedCount>,
    /// Top scripts by execution count.
    pub top_scripts: Vec<ScriptRankItem>,
    /// Top scripts by mean execution latency.
    pub slowest_scripts: Vec<ScriptRankItem>,
}
