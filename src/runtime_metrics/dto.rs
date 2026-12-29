//! Runtime monitoring response and time-series DTOs.

use chrono::{DateTime, Utc};
use serde::Serialize;

/// One time-bucketed point in the runtime monitoring time series.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeSample {
    /// Sample capture timestamp (UTC).
    pub timestamp: DateTime<Utc>,
    /// Formatted local/UTC time label (`HH:MM:SS` or `HH:MM`).
    pub label: String,
    /// Whether this bucket contains an actual sample rather than a gap placeholder.
    pub has_data: bool,
    /// Process RSS memory in MiB.
    pub rss_mb: f64,
    /// Peak RSS memory in MiB.
    pub peak_rss_mb: f64,
    /// Container cgroup memory in MiB (if running in cgroup).
    pub cgroup_mb: Option<f64>,
    /// Process CPU usage percent.
    pub cpu_percent: f64,
    /// Open file descriptors (if available).
    pub open_fds: Option<u64>,
    /// Process thread count (if available).
    pub threads: Option<u64>,
    /// Active inbound HTTP requests at sample instant.
    pub inbound_inflight: u64,
    /// Active SSE streams at sample instant.
    pub active_sse_streams: u64,
    /// Active outbound upstream requests at sample instant.
    pub outbound_inflight: u64,
    /// Inbound requests per second over interval.
    pub inbound_rps: f64,
    /// Inbound proxy (`/model/*`) requests per second.
    pub inbound_proxy_rps: f64,
    /// Inbound console/auth (`/api/*`, `/auth/*`) requests per second.
    pub inbound_api_rps: f64,
    /// Inbound other (`/healthz`, static) requests per second.
    pub inbound_other_rps: f64,
    /// Inbound 2xx responses in interval.
    pub inbound_2xx: u64,
    /// Inbound 3xx responses in interval.
    pub inbound_3xx: u64,
    /// Inbound 4xx responses in interval.
    pub inbound_4xx: u64,
    /// Inbound 5xx responses in interval.
    pub inbound_5xx: u64,
    /// Inbound request bytes/sec (RX).
    pub inbound_rx_bps: f64,
    /// Inbound response bytes/sec (TX).
    pub inbound_tx_bps: f64,
    /// Outbound upstream requests per second over interval.
    pub outbound_rps: f64,
    /// Outbound upstream 2xx in interval.
    pub outbound_2xx: u64,
    /// Outbound upstream 429 in interval.
    pub outbound_429: u64,
    /// Outbound upstream 4xx/5xx errors in interval.
    pub outbound_err: u64,
    /// Outbound connection/timeout errors in interval.
    pub outbound_conn_err: u64,
    /// Outbound SSE interruptions in interval.
    pub outbound_sse_interrupted: u64,
    /// Outbound request bytes/sec (TX).
    pub outbound_tx_bps: f64,
    /// Outbound response bytes/sec (RX).
    pub outbound_rx_bps: f64,
    /// Average gateway routing stage latency in ms during interval.
    pub avg_routing_ms: f64,
    /// Average gateway attempt prep latency in ms during interval.
    pub avg_prep_ms: f64,
    /// Active PG pool connections at sample instant.
    pub pg_active: u32,
    /// Idle PG pool connections at sample instant.
    pub pg_idle: u32,
    /// Pending `LogWriterHandle` queue depth at sample instant.
    pub log_queue_depth: u64,
    /// Logs persisted per second during interval.
    pub log_persisted_rps: f64,
    /// Script invocations per second during interval.
    pub script_calls_rps: f64,
    /// Script errors during interval.
    pub script_errors: u64,
    /// Redis read hits per second during interval.
    pub redis_hits_rps: f64,
    /// Redis read misses per second during interval.
    pub redis_misses_rps: f64,
    /// Redis write/publish ops per second during interval.
    pub redis_writes_rps: f64,
    /// Redis errors during interval.
    pub redis_errors: u64,
    /// Average Redis command latency in ms during interval.
    pub redis_avg_latency_ms: f64,
}

/// Real-time instantaneous snapshot of process, pool, cache, and HTTP totals.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeSnapshot {
    /// Process uptime in seconds.
    pub uptime_secs: u64,
    /// Operating system target (`linux`, `windows`, etc.).
    pub os: &'static str,
    /// Current RSS memory in bytes.
    pub rss_bytes: u64,
    /// Peak observed RSS memory in bytes.
    pub peak_rss_bytes: u64,
    /// Virtual memory in bytes.
    pub virtual_bytes: u64,
    /// System total memory in bytes.
    pub system_total_bytes: u64,
    /// System used memory in bytes.
    pub system_used_bytes: u64,
    /// Cgroup current memory in bytes.
    pub cgroup_memory_bytes: Option<u64>,
    /// Cgroup memory limit in bytes.
    pub cgroup_limit_bytes: Option<u64>,
    /// Process CPU usage %.
    pub cpu_percent: f64,
    /// Open FD count (Linux).
    pub open_fds: Option<u64>,
    /// Process thread count.
    pub threads: Option<u64>,
    /// Active inbound HTTP requests.
    pub inbound_inflight: u64,
    /// Active SSE streams.
    pub active_sse_streams: u64,
    /// Active outbound upstream requests.
    pub outbound_inflight: u64,
    /// Latest inbound RPS.
    pub current_inbound_rps: f64,
    /// Latest outbound RPS.
    pub current_outbound_rps: f64,
    /// Latest inbound RX bytes/s.
    pub current_inbound_rx_bps: f64,
    /// Latest inbound TX bytes/s.
    pub current_inbound_tx_bps: f64,
    /// Latest outbound TX bytes/s.
    pub current_outbound_tx_bps: f64,
    /// Latest outbound RX bytes/s.
    pub current_outbound_rx_bps: f64,
    /// PG pool total size.
    pub pg_pool_size: u32,
    /// PG pool idle connections.
    pub pg_pool_idle: u32,
    /// PG pool configured max connections.
    pub pg_pool_max: u32,
    /// `LogWriterHandle` current queue depth.
    pub log_queue_depth: u64,
    /// `LogWriterHandle` queue capacity.
    pub log_queue_capacity: u64,
    /// Total logs enqueued.
    pub log_enqueued: u64,
    /// Total logs persisted.
    pub log_persisted: u64,
    /// Total log persist retries.
    pub log_retries: u64,
    /// Total logs dropped due to full channel.
    pub log_dropped: u64,
    /// `MetricsCache` tracked endpoints.
    pub metrics_cache_endpoints: usize,
    /// `MetricsCache` total samples.
    pub metrics_cache_samples: usize,
    /// Active `RuntimeCatalog` revision.
    pub catalog_revision: i64,
    /// Total lifecycle hook executions.
    pub script_lifecycle_calls: u64,
    /// Total lifecycle hook errors.
    pub script_lifecycle_errors: u64,
    /// Total `onBilling` executions.
    pub script_on_billing_calls: u64,
    /// Total `onBilling` errors.
    pub script_on_billing_errors: u64,
    /// Total `linguist.http` calls.
    pub script_http_calls: u64,
    /// Total `linguist.http` cache hits.
    pub script_http_cache_hits: u64,
    /// Total `linguist.http` singleflight coalesced waits.
    pub script_http_singleflight: u64,
    /// Total `linguist.http` SSRF blocks.
    pub script_http_ssrf_blocked: u64,
    /// Total `linguist.http` errors.
    pub script_http_errors: u64,
    /// Current `linguist.http` cached entries.
    pub script_http_cache_entries: usize,
    /// Maximum jobs admitted across queued and executing runtime work.
    pub script_admission_total_capacity: usize,
    /// Foreground lifecycle admission capacity.
    pub script_admission_foreground_capacity: usize,
    /// Background billing admission capacity.
    pub script_admission_billing_capacity: usize,
    /// Jobs admitted since process start.
    pub script_admission_admitted: u64,
    /// Foreground lifecycle jobs queued or executing.
    pub script_admission_active_foreground: usize,
    /// Background billing jobs queued or executing.
    pub script_admission_active_billing: usize,
    /// Total runtime jobs queued or executing.
    pub script_admission_active_total: usize,
    /// Estimated payload bytes reserved for queued and executing jobs.
    pub script_admission_active_estimated_bytes: usize,
    /// Maximum estimated payload bytes admitted across queued and running jobs.
    pub script_admission_estimated_byte_capacity: usize,
    /// Jobs rejected after the bounded admission wait.
    pub script_admission_rejected: u64,
    /// Most recent successful admission wait, in microseconds.
    pub script_admission_last_wait_us: u64,
    /// Whether Redis is enabled in configuration.
    pub redis_enabled: bool,
    /// Whether Redis is currently connected.
    pub redis_connected: bool,
    /// Cumulative Redis commands executed.
    pub redis_ops_total: u64,
    /// Cumulative Redis cache/lookup hits.
    pub redis_hits: u64,
    /// Cumulative Redis cache/lookup misses.
    pub redis_misses: u64,
    /// Cumulative Redis write/delete/publish commands.
    pub redis_writes: u64,
    /// Cumulative Redis errors.
    pub redis_errors: u64,
    /// Latest Redis command latency in ms.
    pub redis_last_latency_ms: f64,
    /// Cumulative Redis hit rate percentage (`0.0..=100.0`).
    pub redis_hit_rate: f64,
    /// Active authenticated WebSocket connections.
    pub active_ws_connections: u64,
    /// Cumulative inbound WebSocket messages.
    pub ws_messages_in: u64,
    /// Cumulative outbound WebSocket messages.
    pub ws_messages_out: u64,
}

/// One row in the runtime HTTP channel breakdown table.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HttpChannelRow {
    /// Channel key.
    pub key: String,
    /// Display name.
    pub label: String,
    /// Traffic direction (`inbound` or `outbound`).
    pub direction: &'static str,
    /// Cumulative requests.
    pub total_requests: u64,
    /// Current inflight requests.
    pub inflight: u64,
    /// 2xx count.
    pub s2xx: u64,
    /// 4xx count.
    pub s4xx: u64,
    /// 5xx or transport error count.
    pub s5xx_or_err: u64,
    /// Average response duration in milliseconds.
    pub avg_duration_ms: f64,
    /// Received bytes (`RX`).
    pub rx_bytes: u64,
    /// Sent bytes (`TX`).
    pub tx_bytes: u64,
}

/// Full response DTO for `GET /api/v1/stats/monitoring/runtime`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeMonitoringResponse {
    /// Selected window or range key (`5m`, `15m`, `1h`, `6h`, `24h`, `7d`, `30d`, `90d`, `custom`).
    pub window: String,
    /// Sampling interval in seconds for returned `samples`.
    pub interval_secs: u64,
    /// Earliest timestamp retained in the in-memory ring buffer.
    pub retained_since: Option<DateTime<Utc>>,
    /// Whether the requested time window exceeded the 24h in-memory retention.
    pub clamped: bool,
    /// Instantaneous snapshot.
    pub snapshot: RuntimeSnapshot,
    /// Combined inbound & outbound HTTP channel breakdown table.
    pub channels: Vec<HttpChannelRow>,
    /// Ordered time-series samples.
    pub samples: Vec<RuntimeSample>,
}
