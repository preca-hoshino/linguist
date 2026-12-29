//! Performance monitoring response DTOs.

use super::MonitoringMeta;
use super::NamedCount;
use serde::Serialize;

/// One time-bucketed point for the `performance` monitoring dimension.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PerformanceBucket {
    /// Formatted bucket timestamp label.
    pub label: String,
    /// Median TTFT in milliseconds.
    pub ttft_p50: Option<f64>,
    /// P90 TTFT in milliseconds.
    pub ttft_p90: Option<f64>,
    /// P99 TTFT in milliseconds.
    pub ttft_p99: Option<f64>,
    /// Mean decode throughput (tokens/sec).
    pub decode_tps_avg: Option<f64>,
    /// Median decode throughput (tokens/sec).
    pub decode_tps_p50: Option<f64>,
    /// P90 decode throughput (tokens/sec).
    pub decode_tps_p90: Option<f64>,
    /// P99 decode throughput (tokens/sec).
    pub decode_tps_p99: Option<f64>,
    /// Mean TTFT in milliseconds.
    pub avg_ttft_ms: Option<f64>,
    /// Mean generation duration in milliseconds.
    pub avg_generation_ms: Option<f64>,
    /// Mean total request duration in milliseconds.
    pub avg_total_duration_ms: Option<f64>,
    /// Median total request duration in milliseconds.
    pub duration_p50: Option<f64>,
    /// P90 total request duration in milliseconds.
    pub duration_p90: Option<f64>,
    /// P99 total request duration in milliseconds.
    pub duration_p99: Option<f64>,
    /// Mean end-to-end throughput (tokens/sec).
    pub avg_e2e_tps: Option<f64>,
    /// Median end-to-end throughput (tokens/sec).
    pub e2e_tps_p50: Option<f64>,
    /// P90 end-to-end throughput (tokens/sec).
    pub e2e_tps_p90: Option<f64>,
    /// P99 end-to-end throughput (tokens/sec).
    pub e2e_tps_p99: Option<f64>,
    /// Mean inter-token latency (TPOT, ms/token).
    pub tpot_avg: Option<f64>,
    /// Median TPOT (ms/token).
    pub tpot_p50: Option<f64>,
    /// P90 TPOT (ms/token).
    pub tpot_p90: Option<f64>,
    /// P99 TPOT (ms/token).
    pub tpot_p99: Option<f64>,
    /// Mean gateway internal pre-send overhead in milliseconds.
    pub avg_gateway_overhead_ms: Option<f64>,
    /// P50 gateway internal overhead in milliseconds.
    pub p50_gateway_overhead_ms: Option<f64>,
    /// P90 gateway internal overhead in milliseconds.
    pub p90_gateway_overhead_ms: Option<f64>,
    /// P99 gateway internal overhead in milliseconds.
    pub p99_gateway_overhead_ms: Option<f64>,
    /// Mean routing stage duration in milliseconds.
    pub avg_routing_ms: Option<f64>,
    /// Mean attempt preparation duration in milliseconds.
    pub avg_attempt_prep_ms: Option<f64>,
    /// Mean upstream HTTP response header latency in milliseconds.
    pub avg_upstream_header_ms: Option<f64>,
}

/// Summary KPIs for the `performance` tab.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PerformanceSummary {
    /// Mean gateway overhead in milliseconds.
    pub avg_gateway_overhead_ms: f64,
    /// Median TTFT in milliseconds.
    pub ttft_p50: f64,
    /// P90 TTFT in milliseconds.
    pub ttft_p90: f64,
    /// Median TPOT in ms/token.
    pub tpot_p50: f64,
    /// Mean decode TPS.
    pub decode_tps_avg: f64,
    /// Median decode TPS.
    pub decode_tps_p50: f64,
    /// Median total duration in milliseconds.
    pub duration_p50: f64,
    /// P90 total duration in milliseconds.
    pub duration_p90: f64,
}

/// Per-provider latency & speed benchmark item.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderPerfItem {
    /// Provider ID.
    pub provider_id: String,
    /// Provider display name.
    pub provider_name: String,
    /// Mean TTFT in milliseconds.
    pub avg_ttft_ms: f64,
    /// Mean decode TPS.
    pub avg_decode_tps: f64,
    /// Mean TPOT in ms/token.
    pub avg_tpot_ms: f64,
    /// Request count.
    pub request_count: i64,
}

/// Stream vs non-stream performance comparison item.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamComparisonItem {
    /// `"stream"` or `"non_stream"`.
    pub mode: String,
    /// Request count.
    pub request_count: i64,
    /// Mean TTFT in milliseconds.
    pub avg_ttft_ms: f64,
    /// Mean total duration in milliseconds.
    pub avg_total_duration_ms: f64,
    /// Mean decode TPS.
    pub avg_decode_tps: f64,
}

/// Scatter point comparing latency vs throughput for one provider/model pair.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelPerformancePoint {
    /// Provider identifier.
    pub provider_id: String,
    /// Provider display name.
    pub provider_name: String,
    /// Model identifier.
    pub model_id: String,
    /// Model display name.
    pub model_name: String,
    /// Mean TTFT in milliseconds.
    pub avg_ttft_ms: f64,
    /// Mean decode TPS.
    pub avg_decode_tps: f64,
    /// Number of requests in window.
    pub request_count: i64,
    /// Total tokens in window.
    pub total_tokens: i64,
}

/// Response payload for `GET /api/v1/stats/monitoring/performance`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PerformanceMonitoringResponse {
    /// Shared metadata and filters.
    pub meta: MonitoringMeta,
    /// Window performance summary KPIs.
    pub summary: PerformanceSummary,
    /// Time-series latency and throughput buckets.
    pub buckets: Vec<PerformanceBucket>,
    /// Top-10 provider/model performance scatter points.
    pub model_quadrant: Vec<ModelPerformancePoint>,
    /// TTFT latency distribution histogram buckets.
    pub ttft_histogram: Vec<NamedCount>,
    /// Per-provider latency & speed benchmarks.
    pub provider_benchmarks: Vec<ProviderPerfItem>,
    /// Stream vs non-stream performance comparison.
    pub stream_comparison: Vec<StreamComparisonItem>,
}
