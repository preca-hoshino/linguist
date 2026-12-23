//! Billing and runtime DTOs shared with the script engine and billing host.

use std::collections::BTreeMap;

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::models::{EntityInfo, ProviderInfo};

/// Cost breakdown bucket category aligned with `monitoring_db` and `DataMonitoringPage`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum CostItemKind {
    /// Prompt/input token cost.
    Input,
    /// Completion/output token cost.
    Output,
    /// Cache read token cost.
    CacheRead,
    /// Cache write/creation token cost.
    CacheWrite,
    /// Storage, per-request, flat total, or miscellaneous cost.
    #[default]
    Other,
}

impl CostItemKind {
    /// Parses a string kind from JS (`"input"`, `"output"`, `"cache_read"`, `"cache_write"`, `"other"`).
    pub(super) fn from_js_str(raw: &str) -> Self {
        match raw.trim() {
            "input" => Self::Input,
            "output" => Self::Output,
            "cache_read" | "cacheRead" => Self::CacheRead,
            "cache_write" | "cacheWrite" => Self::CacheWrite,
            _ => Self::Other,
        }
    }
}

/// Single line item emitted into `b.draft` by `onBilling` scripts.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BillingLineItem {
    /// Human-readable item description.
    pub label: String,
    /// Exact decimal amount string.
    pub amount: String,
    /// Cost bucket classification.
    pub kind: CostItemKind,
    /// Optional quantity label (e.g. `"1200 tok"`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quantity: Option<String>,
    /// Optional unit price label.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit_price: Option<String>,
}

/// Optional Token usage overrides submitted via `b.draft.overrideUsage(...)`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageOverride {
    /// Overridden input tokens.
    pub input_tokens: Option<i64>,
    /// Overridden output tokens (triggers automatic `decode_tps` / `e2e_tps` recalculation).
    pub output_tokens: Option<i64>,
    /// Overridden cache read tokens.
    pub cache_read_tokens: Option<i64>,
    /// Overridden cache creation tokens.
    pub cache_creation_tokens: Option<i64>,
    /// Overridden reasoning tokens.
    pub reasoning_tokens: Option<i64>,
    /// Additional or overridden extra token counters.
    pub extra_tokens: Option<BTreeMap<String, i64>>,
}

/// Mutable draft state mutated sequentially across `Provider` -> `Model` `onBilling` scripts.
#[derive(Debug, Clone, Default)]
pub(crate) struct DraftBuffer {
    /// Target currency code (3 uppercase ASCII letters).
    pub(crate) currency: Option<String>,
    /// Explicit billing status (`"priced"`, `"estimated"`, `"free"`, `"unpriced"`).
    pub(crate) status: Option<String>,
    /// Whether `b.draft.freeze()` was called.
    pub(crate) frozen: bool,
    /// Ordered line items.
    pub(crate) items: Vec<BillingLineItem>,
    /// Custom metadata map.
    pub(crate) meta: Map<String, Value>,
    /// Optional token overrides.
    pub(crate) usage_override: Option<UsageOverride>,
}

/// Input payload serialized into `BillingContext` for `onBilling` scripts.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BillingInput {
    /// Request start timestamp (ISO 8601 UTC).
    pub request_started_at_utc: String,
    /// Request completion timestamp (ISO 8601 UTC).
    pub completed_at_utc: String,
    /// 1-based attempt number.
    pub attempt: i16,
    /// Canonical model category (`chat`, `rerank`, `embedding`, `decision`, `image`).
    pub model_type: String,
    /// Upstream HTTP status code.
    pub status_code: i32,
    /// Whether the request was streaming.
    pub is_stream: bool,
    /// Whether the stream was interrupted early.
    pub interrupted: bool,
    /// Consume-side project descriptor.
    pub project: EntityInfo,
    /// Consume-side call model descriptor.
    pub call_model: EntityInfo,
    /// Supply-side provider descriptor (host-bound credential reference only; no secret material).
    pub provider: ProviderInfo,
    /// Supply-side model descriptor.
    pub model: EntityInfo,
    /// Cross-stage `ctx.state` snapshot.
    pub state: Value,
    /// Measured request timings.
    pub timings: BillingTimings,
    /// Extracted token counters.
    pub tokens: BillingTokens,
    /// Full raw upstream `usage` object if present.
    pub raw_usage: Option<Value>,
}

/// Timing summary exposed as `b.timings`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BillingTimings {
    /// Time to first token in ms.
    pub ttft_ms: f64,
    /// Total duration in ms.
    pub total_duration_ms: f64,
    /// Net decode generation duration in ms.
    pub generation_duration_ms: f64,
    /// Net decode tokens per second.
    pub decode_tps: f64,
}

/// Token summary exposed as `b.tokens`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BillingTokens {
    /// Input tokens.
    pub input: i64,
    /// Output tokens.
    pub output: i64,
    /// Cache read tokens.
    pub cache_read: i64,
    /// Cache creation tokens.
    pub cache_creation: i64,
    /// Reasoning tokens.
    pub reasoning: i64,
    /// Total tokens.
    pub total: i64,
    /// Extra token counters.
    pub extra: BTreeMap<String, i64>,
    /// `"upstream_usage"` or `"fallback_estimated"`.
    pub source: String,
}

/// Finalized result returned by `execute_billing_chain`.
#[derive(Debug, Clone)]
pub struct BillingExecutionOutput {
    /// Exact original-currency total amount.
    pub amount: Option<Decimal>,
    /// Original 3-letter currency code.
    pub currency: Option<String>,
    /// Billing status (`"priced"`, `"estimated"`, `"free"`, `"unpriced"`, `"script_error"`).
    pub status: String,
    /// Structured JSONB details (`items`, `meta`, and 5 bucket totals).
    pub details: Value,
    /// Optional token overrides requested by script.
    pub usage_override: Option<UsageOverride>,
}

/// Snapshot of script engine lifecycle execution and `linguist.http` cache metrics.
#[derive(Debug, Clone, Copy, Default)]
pub struct ScriptRuntimeStats {
    /// Total lifecycle hook invocations, excluding `onBilling`.
    pub lifecycle_calls: u64,
    /// Total lifecycle hook failures/timeouts, excluding `onBilling`.
    pub lifecycle_errors: u64,
    /// Total `onBilling` chain invocations.
    pub on_billing_calls: u64,
    /// Total `onBilling` chain failures/timeouts.
    pub on_billing_errors: u64,
    /// Total `linguist.http` requests initiated.
    pub http_calls: u64,
    /// Total `linguist.http` TTL cache hits.
    pub http_cache_hits: u64,
    /// Total `linguist.http` singleflight coalesced waits.
    pub http_singleflight_coalesced: u64,
    /// Total `linguist.http` requests blocked by SSRF guard.
    pub http_ssrf_blocked: u64,
    /// Total `linguist.http` network/timeout errors.
    pub http_errors: u64,
    /// Current number of cached `linguist.http` entries.
    pub http_cache_entries: usize,
    /// Maximum total jobs admitted across queued and running work.
    pub admission_total_capacity: usize,
    /// Foreground lifecycle job capacity.
    pub admission_foreground_capacity: usize,
    /// Background billing job capacity.
    pub admission_billing_capacity: usize,
    /// Total jobs admitted since process start.
    pub admission_admitted: u64,
    /// Foreground lifecycle jobs currently queued or executing.
    pub admission_active_foreground: usize,
    /// Background billing jobs currently queued or executing.
    pub admission_active_billing: usize,
    /// Total jobs currently queued or executing.
    pub admission_active_total: usize,
    /// Jobs rejected after the bounded admission wait.
    pub admission_rejected: u64,
    /// Estimated bytes reserved for queued and executing runtime jobs.
    pub admission_active_estimated_bytes: usize,
    /// Maximum estimated payload bytes admitted across queued and running jobs.
    pub admission_estimated_byte_capacity: usize,
    /// Duration of the most recent successful admission wait in microseconds.
    pub admission_last_wait_us: u64,
}
