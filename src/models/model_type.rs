//! First-class multi-model classification (`1 ModelType = 1 canonical OpenAI-format URL path`),
//! declarative zero-VM route rules, and `OpenAI` endpoint URL normalization.

use std::fmt;

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Canonical model category enforcing a strict `1 ModelType = 1 URL path` `OpenAI`-compatible contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelType {
    /// Conversational / reasoning LLM (`POST /model/{p}/v1/chat/completions`).
    #[default]
    Chat,
    /// Document / passage reranker (`POST /model/{p}/v1/rerank`).
    Rerank,
    /// Vector embeddings model (`POST /model/{p}/v1/embeddings`).
    Embedding,
    /// Classification / scoring / guardrail decision model (`POST /model/{p}/v1/decisions`).
    Decision,
    /// Image generation model (`POST /model/{p}/v1/images/generations`).
    Image,
}

impl ModelType {
    /// Complete ordered list of all supported model types.
    pub const ALL: [Self; 5] = [
        Self::Chat,
        Self::Rerank,
        Self::Embedding,
        Self::Decision,
        Self::Image,
    ];

    /// Parses a persisted or wire `model_type` string.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "chat" => Some(Self::Chat),
            "rerank" => Some(Self::Rerank),
            "embedding" => Some(Self::Embedding),
            "decision" => Some(Self::Decision),
            "image" => Some(Self::Image),
            _ => None,
        }
    }

    /// Canonical `snake_case` database/API string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::Rerank => "rerank",
            Self::Embedding => "embedding",
            Self::Decision => "decision",
            Self::Image => "image",
        }
    }

    /// Unique `OpenAI`-compatible downstream URL suffix under `/model/{project_slug}`.
    #[must_use]
    pub const fn endpoint_suffix(self) -> &'static str {
        match self {
            Self::Chat => "/v1/chat/completions",
            Self::Rerank => "/v1/rerank",
            Self::Embedding => "/v1/embeddings",
            Self::Decision => "/v1/decisions",
            Self::Image => "/v1/images/generations",
        }
    }

    /// Default upstream `OpenAI`-format path suffix appended to a provider `baseUrl`.
    #[must_use]
    pub const fn default_upstream_suffix(self) -> &'static str {
        match self {
            Self::Chat => "/chat/completions",
            Self::Rerank => "/rerank",
            Self::Embedding => "/embeddings",
            Self::Decision => "/decisions",
            Self::Image => "/images/generations",
        }
    }

    /// Whether downstream responses may stream incrementally (SSE for chat).
    #[must_use]
    pub const fn allows_streaming(self) -> bool {
        matches!(self, Self::Chat)
    }

    /// Whether the gateway should auto-inject `stream_options.include_usage` for `OpenAI` streaming calls.
    #[must_use]
    pub const fn auto_inject_stream_options(self) -> bool {
        matches!(self, Self::Chat)
    }

    /// Performs lightweight structural ingress validation for this model type's JSON request body.
    ///
    /// # Errors
    /// Returns a static client-facing validation message when required fields are absent.
    pub fn validate_ingress_body(self, body: &Map<String, Value>) -> Result<(), &'static str> {
        match self {
            Self::Chat => {
                let has_messages = body
                    .get("messages")
                    .and_then(Value::as_array)
                    .is_some_and(|arr| !arr.is_empty());
                if !has_messages {
                    return Err("Missing or empty required 'messages' array");
                }
            }
            Self::Rerank => {
                let has_query = body
                    .get("query")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.trim().is_empty());
                let has_docs = body
                    .get("documents")
                    .and_then(Value::as_array)
                    .is_some_and(|arr| !arr.is_empty());
                if !has_query || !has_docs {
                    return Err("Rerank request requires non-empty 'query' and 'documents'");
                }
            }
            Self::Embedding => {
                if !body.contains_key("input") || body.get("input").is_some_and(Value::is_null) {
                    return Err("Embeddings request requires an 'input' field");
                }
            }
            Self::Decision => {
                let has_input = body.get("input").is_some_and(|v| !v.is_null());
                let has_pairs = body.get("pairs").and_then(Value::as_array).is_some();
                if !has_input && !has_pairs {
                    return Err("Decision request requires 'input' or 'pairs'");
                }
            }
            Self::Image => {
                let has_prompt = body
                    .get("prompt")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.trim().is_empty());
                if !has_prompt {
                    return Err("Image generation request requires a non-empty 'prompt' string");
                }
            }
        }
        Ok(())
    }
}

impl fmt::Display for ModelType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Declarative route matching criteria evaluated without entering Boa.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeclarativeRouteMatch {
    /// Project IDs, slugs, or `"*"` for any project (empty also matches any project).
    #[serde(default)]
    pub projects: Vec<String>,
    /// Call-model IDs, slugs, trailing-`*` prefixes, or `"*"` (empty matches any call model).
    #[serde(default)]
    pub call_models: Vec<String>,
    /// Optional required tags on candidate supply models.
    #[serde(default)]
    pub require_model_tags: Vec<String>,
    /// Optional streaming filter (`Some(true)` = stream only, `Some(false)` = non-stream only).
    #[serde(default)]
    pub only_when_stream: Option<bool>,
}

/// Zero-VM native candidate selection strategy for declarative routes.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum DeclarativeRouteStrategy {
    /// Follow the explicit `targets` list order (`primary -> fallback1 -> ...`).
    #[default]
    Priority,
    /// Prefer lowest sliding-window end-to-end latency (`avg` or `p95`).
    LowestLatency {
        /// Latency statistic (`"avg"` default or `"p95"`).
        #[serde(default)]
        metric: Option<String>,
    },
    /// Prefer highest sliding-window decode tokens per second (ideal for Chat).
    FastestTps,
    /// Prefer lowest sliding-window error rate.
    LowestErrorRate,
    /// Weighted selection across targets, using remaining targets as ordered fallbacks.
    Weighted,
}

/// One candidate endpoint configured inside a declarative route rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeclarativeRouteTarget {
    /// Upstream provider short-hash ID (`prv_...`).
    pub provider_id: String,
    /// Upstream model short-hash ID (`mdl_...`).
    pub model_id: String,
    /// Maximum attempts for this endpoint (`1..=5`, default `1`).
    #[serde(default = "default_one_u8")]
    pub max_attempts: u8,
    /// Optional per-endpoint upstream timeout override in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    /// Optional per-endpoint HTTP status codes triggering fallback.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_status_codes: Option<Vec<u16>>,
    /// Relative traffic weight when using `Weighted` strategy (default `100`).
    #[serde(default = "default_weight")]
    pub weight: u32,
}

/// Structured declarative route specification persisted on `catalog_route_rules.route_config`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeclarativeRouteConfig {
    /// Match predicates (all specified criteria must hold).
    #[serde(default, rename = "match")]
    pub match_rule: DeclarativeRouteMatch,
    /// Native routing strategy.
    #[serde(default)]
    pub strategy: DeclarativeRouteStrategy,
    /// Optional explicit candidate targets; when empty, draws from all matching pool candidates.
    #[serde(default)]
    pub targets: Vec<DeclarativeRouteTarget>,
    /// Maximum number of fallback candidates attached after primary (default `3`).
    #[serde(default)]
    pub max_fallbacks: Option<u8>,
    /// Whether response `model` field is rewritten back to `callModel.slug` (default `true`).
    #[serde(default = "default_true")]
    pub rewrite_response_model: bool,
}

/// Helper default returning `1`.
const fn default_one_u8() -> u8 {
    1
}

/// Helper default returning `100`.
const fn default_weight() -> u32 {
    100
}

/// Helper default returning `true`.
const fn default_true() -> bool {
    true
}

/// Validates a `DeclarativeRouteConfig` payload before persisting to PostgreSQL.
///
/// # Errors
/// Returns an error if target retry counts, timeouts, or weights are out of range.
pub fn validate_declarative_route_config(cfg: &DeclarativeRouteConfig) -> Result<()> {
    for (idx, target) in cfg.targets.iter().enumerate() {
        ensure!(
            !target.provider_id.trim().is_empty() && !target.model_id.trim().is_empty(),
            "routeConfig.targets[{idx}] requires non-empty providerId and modelId"
        );
        ensure!(
            (1..=5).contains(&target.max_attempts),
            "routeConfig.targets[{idx}].maxAttempts must be between 1 and 5"
        );
        if let Some(ms) = target.timeout_ms {
            ensure!(
                (100..=600_000).contains(&ms),
                "routeConfig.targets[{idx}].timeoutMs must be between 100 and 600000"
            );
        }
        ensure!(
            target.weight <= 10_000,
            "routeConfig.targets[{idx}].weight must be <= 10000"
        );
    }
    if let Some(max_fb) = cfg.max_fallbacks {
        ensure!(max_fb <= 10, "routeConfig.maxFallbacks must be <= 10");
    }
    Ok(())
}

/// Checks if a URL ends with `/v<digits>` (e.g., `/v1`, `/api/v3`, `/api/paas/v4`).
pub(crate) fn has_version_segment_suffix(url: &str) -> bool {
    let Some((_, last)) = url.rsplit_once('/') else {
        return false;
    };
    let Some(digits) = last.strip_prefix('v') else {
        return false;
    };
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

/// Applies path-only `OpenAI` endpoint normalization without duplicating `/vN`.
fn normalize_endpoint_path(path: &str, model_type: ModelType) -> String {
    let trimmed = path.trim_end_matches('/');
    let suffix = model_type.default_upstream_suffix();
    if trimmed.ends_with(suffix) {
        trimmed.to_string()
    } else if has_version_segment_suffix(trimmed) {
        format!("{trimmed}{suffix}")
    } else {
        format!("{trimmed}/v1{suffix}")
    }
}

/// Normalizes an upstream `OpenAI`-compatible base URL for a given [`ModelType`] without
/// duplicating `/vN`, preserving any `?query` parameters or `#fragment`.
#[must_use]
pub fn normalize_model_endpoint_url(base_url: &str, model_type: ModelType) -> String {
    let trimmed = base_url.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Ok(mut parsed) = reqwest::Url::parse(trimmed) {
        let new_path = normalize_endpoint_path(parsed.path(), model_type);
        parsed.set_path(&new_path);
        return parsed.into();
    }
    let split_idx = trimmed.find(['?', '#']).unwrap_or(trimmed.len());
    let (path_part, rest) = trimmed.split_at(split_idx);
    let normalized = normalize_endpoint_path(path_part, model_type);
    format!("{normalized}{rest}")
}
