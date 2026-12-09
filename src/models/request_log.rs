//! Request-log records captured by the gateway and persisted asynchronously.

use std::collections::BTreeMap;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde_json::Value;
use uuid::Uuid;

/// Completed request log record sent asynchronously to PostgreSQL.
#[derive(Debug, Clone)]
pub struct RequestLogRecord {
    /// Unique UID for this attempt.
    pub request_uid: Uuid,
    /// Root request UID shared across primary + fallback attempts.
    pub parent_request_uid: Option<Uuid>,
    /// 1-based attempt index.
    pub attempt_index: i16,
    /// Timestamp when the upstream attempt started.
    pub started_at: DateTime<Utc>,
    /// Timestamp when the request finished.
    pub created_at: DateTime<Utc>,
    /// Whether the SSE stream terminated early due to client disconnect or upstream interruption.
    pub interrupted: bool,
    /// Full raw upstream `usage` object preserved for `onBilling` scripts.
    pub raw_usage: Option<Value>,
    /// Snapshot of the catalog active when the request entered the gateway.
    pub catalog_snapshot: Option<Arc<crate::catalog::RuntimeCatalog>>,
    /// Project short-hash ID.
    pub project_id: String,
    /// Call model short-hash ID.
    pub call_model_id: String,
    /// Provider short-hash ID.
    pub provider_id: String,
    /// Upstream model short-hash ID.
    pub model_id: String,
    /// Matched route rule short-hash ID (when routed).
    pub route_rule_id: Option<String>,
    /// Whether request was SSE streaming.
    pub is_stream: bool,
    /// HTTP status code from upstream or gateway rejection.
    pub status_code: i32,
    /// Upstream HTTP status code observed for this attempt, if headers were received.
    pub upstream_status_code: Option<i32>,
    /// Upstream result classification (`success`, `http_error`, `stream_error`, `transport_error`).
    pub upstream_outcome: Option<String>,
    /// Downstream HTTP status code delivered to the caller, if applicable.
    pub downstream_status_code: Option<i32>,
    /// Downstream delivery outcome (`delivered`, `empty_completion`, `normalized_error`, `fallback_retry`, `error`).
    pub downstream_outcome: Option<String>,
    /// Prompt tokens consumed.
    pub input_tokens: i64,
    /// Completion tokens generated.
    pub output_tokens: i64,
    /// Prompt cache read tokens.
    pub cache_read_tokens: i64,
    /// Whether the upstream explicitly reported a cache-read counter.
    pub cache_read_reported: Option<bool>,
    /// Prompt cache creation tokens.
    pub cache_creation_tokens: i64,
    /// Reasoning/thinking tokens.
    pub reasoning_tokens: i64,
    /// Total tokens (`input + output` or upstream `total_tokens`).
    pub total_tokens: i64,
    /// Extra non-standard token breakdown counters (`JSONB`).
    pub extra_tokens: BTreeMap<String, i64>,
    /// Time to first token in milliseconds.
    pub ttft_ms: f64,
    /// Whether the streaming inspector observed an actual first content token.
    pub first_token_observed: Option<bool>,
    /// Total elapsed duration in milliseconds.
    pub total_duration_ms: f64,
    /// Net decode generation duration in milliseconds (`total - ttft`).
    pub generation_duration_ms: f64,
    /// Net decode tokens per second.
    pub decode_tps: f64,
    /// End-to-end tokens per second.
    pub e2e_tps: f64,
    /// Gateway internal pre-send overhead in milliseconds (`routing_ms + attempt_prep_ms`).
    pub gateway_overhead_ms: f64,
    /// Stages ①..③ routing & request intake duration in milliseconds.
    pub routing_ms: f64,
    /// Stages ④..⑤ attempt context & payload preparation duration in milliseconds.
    pub attempt_prep_ms: f64,
    /// Upstream HTTP response header latency in milliseconds.
    pub upstream_header_ms: f64,
    /// Upstream finish reason (`stop`, `length`, `tool_calls`, etc.).
    pub finish_reason: Option<String>,
    /// Effective `reasoning_effort` value sent to upstream.
    pub reasoning_effort: Option<String>,
    /// Token accounting source (`upstream_usage` or `fallback_estimated`).
    pub token_source: String,
    /// Cross-stage script state snapshot.
    pub script_state: Value,
    /// Optional error text for `request_payloads`.
    pub error_message: Option<String>,
    /// Optional sanitized request headers JSON.
    pub request_headers: Option<Value>,
    /// Optional request body JSON.
    pub request_body: Option<Value>,
    /// Optional response body JSON.
    pub response_body: Option<Value>,
}
