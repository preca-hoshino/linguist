//! Script lifecycle context and routing value types.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::model_type::ModelType;

/// Returns the default `true` value for serde-managed script fields.
const fn default_true() -> bool {
    true
}

/// Five unidirectional script execution stages matching `linguist.d.ts`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ScriptStage {
    /// ① Project-level outbound script chain.
    Project,
    /// ② Call-model-level outbound script chain.
    CallModel,
    /// ③ Route selection outbound script chain.
    Route,
    /// ④ Supply model outbound script chain.
    Model,
    /// ⑤ Supply provider outbound script chain.
    Provider,
}

impl fmt::Display for ScriptStage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self {
            Self::Project => "project",
            Self::CallModel => "callModel",
            Self::Route => "route",
            Self::Model => "model",
            Self::Provider => "provider",
        };
        f.write_str(label)
    }
}

/// Unified entity descriptor exposed to scripts across all 5 dimensions (`EntityInfo`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EntityInfo {
    /// Immutable short-hash entity ID.
    pub id: String,
    /// Editable business slug.
    pub slug: String,
    /// Entity display name.
    pub name: String,
    /// Gateway-managed `LobeHub` icon slug.
    pub icon: String,
    /// Merged `export const tags` declared by the entity's scripts.
    pub tags: Vec<String>,
    /// Merged `export const meta` declared by the entity's scripts.
    pub meta: Map<String, Value>,
    /// Canonical model type when this entity is a provider model or project call model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_type: Option<ModelType>,
}

/// Supply-side provider descriptor exposed to lifecycle hooks without credential material.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInfo {
    /// Immutable short-hash provider ID.
    pub id: String,
    /// Editable provider slug.
    pub slug: String,
    /// Provider display name.
    pub name: String,
    /// Gateway-managed `LobeHub` icon slug.
    pub icon: String,
    /// Merged `export const tags` declared by the provider's scripts.
    pub tags: Vec<String>,
    /// Merged `export const meta` declared by the provider's scripts.
    pub meta: Map<String, Value>,
    /// Host-bound reference to the credential selected for this provider.
    pub credential_ref: String,
}

/// Route state exposed as `ctx.route`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteState {
    /// Matched rule ID once a route selects a target (`null` prior to selection).
    pub rule_id: Option<String>,
    /// Candidate pool (filterable in stages ①/②/③).
    pub candidates: Vec<CandidateItem>,
    /// Selected primary target.
    pub target: Option<RouteEndpoint>,
    /// Ordered fallback targets.
    pub fallbacks: Vec<RouteEndpoint>,
    /// Whether subsequent routes may continue executing even after `target` is set.
    #[serde(rename = "continue", default)]
    pub continue_routing: bool,
    /// Whether response `model` should be rewritten to `callModel.id`.
    pub rewrite_response_model: bool,
    /// Optional human-readable decision reason recorded by declarative or script routing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Target endpoint pair (`providerId`, `modelId`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RouteEndpoint {
    /// Target provider ID.
    pub provider_id: String,
    /// Target model ID.
    pub model_id: String,
    /// Maximum attempts for this endpoint, including the initial request (1 through 5).
    #[serde(
        default = "default_max_attempts",
        deserialize_with = "deserialize_max_attempts"
    )]
    pub max_attempts: u8,
    /// Optional per-endpoint upstream timeout override in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    /// Optional per-endpoint HTTP status codes triggering fallback.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_status_codes: Option<Vec<u16>>,
}

/// Default to a single attempt for existing route endpoints.
const fn default_max_attempts() -> u8 {
    1
}

/// Reject invalid retry counts in script-generated endpoints.
fn deserialize_max_attempts<'de, D>(deserializer: D) -> Result<u8, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let attempts = u8::deserialize(deserializer)?;
    if (1..=5).contains(&attempts) {
        Ok(attempts)
    } else {
        Err(serde::de::Error::custom(
            "maxAttempts must be between 1 and 5",
        ))
    }
}

/// Candidate entry inside `ctx.route.candidates`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CandidateItem {
    /// Health of the provider's configured probe target.
    #[serde(default)]
    pub health: Value,
    /// Supply-side provider descriptor.
    pub provider: EntityInfo,
    /// Supply-side model descriptor.
    pub model: EntityInfo,
    /// Live sliding-window telemetry metrics.
    pub metrics: CandidateMetrics,
}

/// Real-time sliding-window speed & health metrics for routing decisions.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CandidateMetrics {
    /// Average decode tokens per second.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avg_decode_tps: Option<f64>,
    /// Median decode tokens per second.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub p50_decode_tps: Option<f64>,
    /// Average time-to-first-token in milliseconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avg_ttft_ms: Option<f64>,
    /// Ratio of failed attempts in the active sliding window (`0.0..=1.0`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_rate: Option<f64>,
    /// Average total end-to-end latency in milliseconds (core metric for non-chat models).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avg_latency_ms: Option<f64>,
    /// P95 total end-to-end latency in milliseconds over the sliding window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub p95_latency_ms: Option<f64>,
    /// Total observed sample count in the active window.
    #[serde(default)]
    pub sample_count: usize,
    /// Trailing consecutive error count for this `(provider, model)` endpoint.
    #[serde(default)]
    pub consecutive_errors: usize,
}

/// Outbound HTTP request state exposed as `ctx.request`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestState {
    /// Unique request/attempt UUID string (read-only).
    pub uid: String,
    /// 1-based attempt number (read-only).
    pub attempt: u16,
    /// Canonical model category for this request.
    #[serde(default)]
    pub model_type: ModelType,
    /// Outbound HTTP URL (pre-populated before stage ④).
    pub url: String,
    /// Mutable outbound request headers.
    pub headers: BTreeMap<String, String>,
    /// Mutable JSON body sent upstream.
    pub body: Map<String, Value>,
    /// Whether the gateway injects `stream_options.include_usage = true` for streaming calls.
    #[serde(default = "default_true")]
    pub inject_stream_options: bool,
    /// Optional per-request upstream timeout override in milliseconds (scripts may only tighten it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    /// Optional per-request list of HTTP status codes triggering fallback.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_status_codes: Option<Vec<u16>>,
    /// Read-only derived signals extracted from the incoming payload.
    pub signals: RequestSignals,
}

/// Pre-computed request signals exposed as `ctx.request.signals`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RequestSignals {
    /// Whether `stream === true`.
    pub is_stream: bool,
    /// Whether any message part includes image content.
    pub has_vision_images: bool,
    /// Whether `tools` array is non-empty.
    pub has_tools: bool,
    /// Number of messages in `body.messages`.
    pub message_count: usize,
    /// Estimated total character length across primary text input.
    pub estimated_input_chars: usize,
    /// Type-specific structured request signals (`documentCount`, `inputCount`, `imageCount`, `inputChars`, ...).
    #[serde(default)]
    pub details: Map<String, Value>,
}

/// Script rejection directive triggering an immediate HTTP error response.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RejectDirective {
    /// HTTP status code returned to caller.
    pub status_code: u16,
    /// Error message returned in JSON error payload.
    pub message: String,
}

/// Unified context passed to and mutated by scripts across stages ①..⑤.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScriptContext {
    /// 1. Current execution stage (read-only).
    pub stage: ScriptStage,
    /// 2. Consume-side project descriptor (read-only).
    pub project: EntityInfo,
    /// 3. Consume-side call model descriptor (read-only).
    pub call_model: EntityInfo,
    /// 4. Active route rule descriptor in stage ③ (read-only).
    pub route_info: Option<EntityInfo>,
    /// 5. Supply-side provider descriptor (read-only, populated for stages ④ and ⑤).
    pub provider: Option<ProviderInfo>,
    /// 6. Supply-side model descriptor (read-only, populated for stages ④ and ⑤).
    pub model: Option<EntityInfo>,
    /// 7. Route control state.
    pub route: RouteState,
    /// 8. Mutable outbound HTTP request state.
    pub request: RequestState,
    /// 9. Cross-stage shared key-value bag.
    pub state: Map<String, Value>,
    /// 10. Immediate request rejection directive.
    pub reject: Option<RejectDirective>,
}
