//! Request-log records captured by the gateway and persisted asynchronously.

use std::collections::BTreeMap;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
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
    /// Canonical model category (`chat`, `rerank`, `embedding`, `decision`, `image`).
    pub model_type: String,
    /// Optional human-readable route decision reason.
    pub route_reason: Option<String>,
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

/// Completed MCP gateway request log record persisted asynchronously to PostgreSQL.
#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)]
pub struct McpRequestLogRecord {
    /// Unique UID for this attempt.
    pub request_uid: Uuid,
    /// Root request UID shared across primary + fallback attempts.
    pub parent_request_uid: Option<Uuid>,
    /// 1-based attempt index.
    pub attempt_index: i16,
    /// Whether this attempt used the binding's fallback server.
    pub is_fallback: bool,
    /// Timestamp when the request started.
    pub started_at: DateTime<Utc>,
    /// Timestamp when the request completed.
    pub created_at: DateTime<Utc>,
    /// Downstream MCP endpoint short-hash ID (`None` for background probes).
    pub mcp_endpoint_id: Option<String>,
    /// Matched MCP route rule short-hash ID (`None` for background probes or legacy bindings).
    pub mcp_route_id: Option<String>,
    /// Upstream MCP server short-hash ID.
    pub mcp_server_id: String,
    /// Optional MCP tool override short-hash ID.
    pub mcp_tool_id: Option<String>,
    /// Traffic classification (`business`, `protocol`, `probe`).
    pub call_kind: String,
    /// Upstream transport protocol (`streamable_http`, `sse`, `stdio`, `builtin`).
    pub transport_type: String,
    /// Whether the response used SSE streaming.
    pub is_stream: bool,
    /// Downstream or upstream MCP session identifier.
    pub mcp_session_id: Option<String>,
    /// Negotiated MCP protocol version.
    pub protocol_version: Option<String>,
    /// Downstream JSON-RPC request ID as string.
    pub jsonrpc_id: Option<String>,
    /// JSON-RPC method name (e.g. `tools/call`, `tools/list`, `initialize`).
    pub rpc_method: String,
    /// Downstream tool name (including namespace prefix if aggregated).
    pub tool_name: Option<String>,
    /// Upstream tool name (after stripping namespace prefix).
    pub upstream_tool_name: Option<String>,
    /// Resource URI for `resources/read`.
    pub resource_uri: Option<String>,
    /// Prompt name for `prompts/get`.
    pub prompt_name: Option<String>,
    /// Composite HTTP-equivalent status code.
    pub status_code: i32,
    /// Upstream HTTP status code if applicable.
    pub upstream_status_code: Option<i32>,
    /// JSON-RPC `error.code` if an RPC error occurred.
    pub rpc_error_code: Option<i32>,
    /// Whether the MCP tool returned `result.isError == true`.
    pub tool_is_error: bool,
    /// Three-layer error classification (`transport`, `jsonrpc`, `tool`, `gateway`).
    pub error_layer: Option<String>,
    /// Upstream outcome classification.
    pub upstream_outcome: Option<String>,
    /// Downstream HTTP status code.
    pub downstream_status_code: Option<i32>,
    /// Downstream delivery outcome.
    pub downstream_outcome: Option<String>,
    /// Inbound request payload bytes.
    pub request_bytes: i64,
    /// Outbound response payload bytes.
    pub response_bytes: i64,
    /// Number of SSE events forwarded.
    pub stream_event_count: i32,
    /// Total elapsed duration in milliseconds.
    pub total_duration_ms: f64,
    /// Gateway internal pre-send overhead in milliseconds.
    pub gateway_overhead_ms: f64,
    /// Binding resolution + ingress duration in milliseconds.
    pub binding_ms: f64,
    /// Upstream attempt preparation duration in milliseconds.
    pub attempt_prep_ms: f64,
    /// Lazy upstream session initialization latency in milliseconds.
    pub session_init_ms: f64,
    /// Upstream first-byte latency in milliseconds.
    pub upstream_first_byte_ms: f64,
    /// Cross-stage script state snapshot.
    pub script_state: Value,
    /// Optional error message for `mcp_request_payloads`.
    pub error_message: Option<String>,
    /// Optional sanitized request headers JSON.
    pub request_headers: Option<Value>,
    /// Optional request body JSON.
    pub request_body: Option<Value>,
    /// Optional response body JSON.
    pub response_body: Option<Value>,
    /// Optional captured stderr tail for `stdio` failures.
    pub stderr_excerpt: Option<String>,
    /// Whether request/response payloads were truncated.
    pub truncated: bool,
    /// Optional computed billing amount.
    pub billing_amount: Option<Decimal>,
    /// Optional billing currency code.
    pub billing_currency: Option<String>,
    /// Billing outcome status (`priced`, `estimated`, `free`, `unpriced`).
    pub billing_status: Option<String>,
    /// Structured billing line-item details JSON.
    pub billing_details: Option<Value>,
}
