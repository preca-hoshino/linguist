//! First-class multi-model classification (`1 ModelType = 1 canonical OpenAI-format URL path`)
//! and `OpenAI` endpoint URL normalization.

use std::fmt;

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
