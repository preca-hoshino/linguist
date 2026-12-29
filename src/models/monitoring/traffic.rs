//! Traffic monitoring response DTOs.

use super::MonitoringMeta;
use serde::Serialize;

/// One time-bucketed point for the `traffic` monitoring dimension.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrafficBucket {
    /// Formatted bucket timestamp label.
    pub label: String,
    /// Whether at least one request was observed in this bucket.
    pub has_data: bool,
    /// Total requests in this bucket.
    pub total_requests: i64,
    /// Successful requests (`200..400`).
    pub success_requests: i64,
    /// Failed requests (`>= 400`).
    pub error_requests: i64,
    /// Requests per minute during this bucket.
    pub rpm: f64,
    /// Error percentage (`0.0..=100.0`).
    pub error_rate: f64,
    /// Input tokens consumed.
    pub input_tokens: i64,
    /// Output tokens generated.
    pub output_tokens: i64,
    /// Cache read tokens.
    pub cache_read_tokens: i64,
    /// Cache creation tokens.
    pub cache_creation_tokens: i64,
    /// Reasoning tokens.
    pub reasoning_tokens: i64,
    /// Sum of extra token counters.
    pub extra_tokens_total: i64,
    /// Cache hit rate percentage (`0.0..=100.0`), absent when no valid cache counters exist.
    pub cache_hit_rate: Option<f64>,
    /// Average input tokens per request.
    pub avg_input_tokens: f64,
    /// Median (P50) input tokens per request.
    pub p50_input_tokens: f64,
    /// P90 input tokens per request.
    pub p90_input_tokens: f64,
    /// P99 input tokens per request.
    pub p99_input_tokens: f64,
    /// Average output tokens per request.
    pub avg_output_tokens: f64,
    /// Median (P50) output tokens per request.
    pub p50_output_tokens: f64,
    /// P90 output tokens per request.
    pub p90_output_tokens: f64,
    /// P99 output tokens per request.
    pub p99_output_tokens: f64,
    /// Input tokens per minute.
    pub tpm_in: f64,
    /// Output tokens per minute.
    pub tpm_out: f64,
    /// Total tokens per minute.
    pub tpm_total: f64,
    /// RPM for requests with `0..32K` input tokens.
    pub rpm_0_32k: f64,
    /// RPM for requests with `32K..128K` input tokens.
    pub rpm_32k_128k: f64,
    /// RPM for requests with `>= 128K` input tokens.
    pub rpm_128k_plus: f64,
    /// TPM for requests with `0..32K` input tokens.
    pub tpm_0_32k: f64,
    /// TPM for requests with `32K..128K` input tokens.
    pub tpm_32k_128k: f64,
    /// TPM for requests with `>= 128K` input tokens.
    pub tpm_128k_plus: f64,
}

/// Summary totals for the `traffic` (用量) tab KPI strip.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrafficSummaryTotals {
    /// Total requests across the active window.
    pub total_requests: i64,
    /// Average RPM across the active window.
    pub avg_rpm: f64,
    /// Total tokens consumed.
    pub total_tokens: i64,
    /// Total input tokens.
    pub input_tokens: i64,
    /// Total output tokens.
    pub output_tokens: i64,
    /// Total cache read tokens.
    pub cache_read_tokens: i64,
    /// Total cache creation tokens.
    pub cache_creation_tokens: i64,
    /// Total reasoning tokens.
    pub reasoning_tokens: i64,
    /// Total extra tokens.
    pub extra_tokens: i64,
    /// Overall cache hit rate percentage, absent when no valid cache counters exist.
    pub cache_hit_rate: Option<f64>,
}

/// Aggregated usage slice for donut / bar distribution charts.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageSlice {
    /// Entity identifier.
    pub id: String,
    /// Human-readable display name.
    pub name: String,
    /// Total tokens consumed.
    pub total_tokens: i64,
    /// Total request count.
    pub request_count: i64,
}

/// Response payload for `GET /api/v1/stats/monitoring/traffic`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrafficMonitoringResponse {
    /// Shared metadata and filters.
    pub meta: MonitoringMeta,
    /// Window summary KPI totals.
    pub totals: TrafficSummaryTotals,
    /// Time-series traffic and token buckets.
    pub buckets: Vec<TrafficBucket>,
    /// Top models + "其他" distribution.
    pub distribution_by_model: Vec<UsageSlice>,
    /// Top projects + "其他" distribution.
    pub distribution_by_project: Vec<UsageSlice>,
    /// Top providers + "其他" distribution.
    pub distribution_by_provider: Vec<UsageSlice>,
    /// Top call models + "其他" distribution.
    pub distribution_by_call_model: Vec<UsageSlice>,
}
