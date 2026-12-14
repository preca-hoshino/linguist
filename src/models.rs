//! Domain models, PostgreSQL catalog structs, `ScriptContext` contracts, and telemetry DTOs.

use serde_json::{Map, Value};

mod catalog;
mod monitoring;
mod request_log;
mod script_context;
mod stats;
pub use catalog::*;
pub use monitoring::*;
pub use request_log::{McpRequestLogRecord, RequestLogRecord};
pub use script_context::*;
pub use stats::*;

/// Derives a deterministic slug ID from a provider display name when `id` is omitted.
#[must_use]
pub fn derive_provider_slug(name: &str) -> String {
    let trimmed = name.trim();
    match trimmed {
        "深度求索" => return "deepseek".to_string(),
        "阿里云百炼" => return "bailian".to_string(),
        _ => {}
    }

    let mut out = String::new();
    let mut prev_dash = false;
    for ch in trimmed.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if (ch == '-' || ch == '_' || ch == ' ') && !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    let cleaned = out.trim_matches('-').to_string();
    if cleaned.is_empty() {
        // Stable deterministic hash fallback for non-ASCII provider names.
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for byte in trimmed.as_bytes() {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        format!("provider-{hash:08x}")
    } else {
        cleaned
    }
}

/// Infers a `LobeHub` SVG icon slug from provider ID/name when `icon` is omitted.
#[must_use]
pub fn infer_provider_icon(provider_id: &str, provider_name: &str) -> String {
    let probe = format!("{provider_id} {provider_name}").to_ascii_lowercase();
    if probe.contains("deepseek") || provider_name.contains("深度求索") {
        "deepseek-color".to_string()
    } else if probe.contains("opencode") {
        "opencode".to_string()
    } else if probe.contains("bailian")
        || probe.contains("aliyun")
        || probe.contains("alibaba")
        || provider_name.contains("百炼")
    {
        "alibabacloud-color".to_string()
    } else if probe.contains("antigravity") || probe.contains("gemini") {
        "gemini-color".to_string()
    } else if probe.contains("codex") || probe.contains("openai") {
        "openai".to_string()
    } else if probe.contains("oproxy") || probe.contains("claude") {
        "claude-color".to_string()
    } else if probe.contains("lonnet") {
        "qwen-color".to_string()
    } else {
        provider_id.to_ascii_lowercase()
    }
}

/// Infers a `LobeHub` SVG icon slug from model ID/name and fallback provider icon.
#[must_use]
pub fn infer_model_icon(model_id: &str, model_name: &str, fallback_icon: &str) -> String {
    let probe = format!("{model_id} {model_name}").to_ascii_lowercase();
    if probe.contains("deepseek") {
        "deepseek-color".to_string()
    } else if probe.contains("qwen") {
        "qwen-color".to_string()
    } else if probe.contains("kimi") {
        "kimi-color".to_string()
    } else if probe.contains("minimax") {
        "minimax-color".to_string()
    } else if probe.contains("glm") || probe.contains("zhipu") {
        "zhipu-color".to_string()
    } else if probe.contains("mimo") || probe.contains("xiaomi") {
        "xiaomi-color".to_string()
    } else if probe.starts_with("hy") || probe.contains(" hy") || probe.contains("hunyuan") {
        "hunyuan-color".to_string()
    } else if probe.contains("gpt") || probe.contains("codex") || probe.starts_with("o3") {
        "openai".to_string()
    } else if probe.contains("grok") {
        "grok".to_string()
    } else if probe.contains("gemini") {
        "gemini-color".to_string()
    } else if probe.contains("claude") {
        "claude-color".to_string()
    } else if probe.contains("longcat") {
        "longcat-color".to_string()
    } else {
        fallback_icon.to_string()
    }
}

/// Normalizes an upstream base URL into a `/chat/completions` endpoint without
/// duplicating `/v1` when an explicit `/vN` version suffix is already present.
#[must_use]
pub fn normalize_chat_completions_url(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.ends_with("/chat/completions") {
        trimmed.to_string()
    } else if has_version_segment_suffix(trimmed) {
        format!("{trimmed}/chat/completions")
    } else {
        format!("{trimmed}/v1/chat/completions")
    }
}

/// Checks if a URL ends with `/v<digits>` (e.g., `/v1`, `/api/v3`, `/api/paas/v4`).
fn has_version_segment_suffix(url: &str) -> bool {
    let Some((_, last)) = url.rsplit_once('/') else {
        return false;
    };
    let Some(digits) = last.strip_prefix('v') else {
        return false;
    };
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

/// Extracts pre-computed `RequestSignals` from an OpenAI-compatible JSON payload.
#[must_use]
pub fn extract_request_signals(body: &Map<String, Value>) -> RequestSignals {
    let is_stream = body.get("stream").and_then(Value::as_bool).unwrap_or(false);
    let has_tools = body
        .get("tools")
        .and_then(Value::as_array)
        .is_some_and(|arr| !arr.is_empty());

    let messages = body.get("messages").and_then(Value::as_array);
    let message_count = messages.map_or(0, Vec::len);

    let mut has_vision_images = false;
    let mut estimated_input_chars = 0usize;

    if let Some(items) = messages {
        for msg in items {
            if let Some(content) = msg.get("content") {
                inspect_content_value(content, &mut has_vision_images, &mut estimated_input_chars);
            }
            if let Some(tool_calls) = msg.get("tool_calls") {
                estimated_input_chars =
                    estimated_input_chars.saturating_add(tool_calls.to_string().len());
            }
        }
    }

    RequestSignals {
        is_stream,
        has_vision_images,
        has_tools,
        message_count,
        estimated_input_chars,
    }
}

/// Recursively traverses a message `content` field to count chars and detect vision image parts.
fn inspect_content_value(
    value: &Value,
    has_vision_images: &mut bool,
    estimated_input_chars: &mut usize,
) {
    match value {
        Value::String(text) => {
            *estimated_input_chars = estimated_input_chars.saturating_add(text.chars().count());
        }
        Value::Array(parts) => {
            for part in parts {
                if let Some(part_type) = part.get("type").and_then(Value::as_str)
                    && (part_type == "image_url" || part_type == "input_image")
                {
                    *has_vision_images = true;
                }
                if part.get("image_url").is_some() {
                    *has_vision_images = true;
                }
                if let Some(text) = part.get("text").and_then(Value::as_str) {
                    *estimated_input_chars =
                        estimated_input_chars.saturating_add(text.chars().count());
                }
            }
        }
        _ => {}
    }
}

impl ProviderConfig {
    /// Converts into sanitized `EntityInfo` (without `apiKey` or `scripts`) for stages ①..③ & candidates.
    #[must_use]
    pub fn to_entity_info(&self) -> EntityInfo {
        EntityInfo {
            id: self.id.clone(),
            slug: self.slug.clone(),
            name: self.name.clone(),
            icon: self.icon.clone(),
            tags: self.compiled.tags.clone(),
            meta: self.compiled.meta.clone(),
        }
    }

    /// Converts into a host-bound credential reference for prepare-attempt and billing hooks.
    #[must_use]
    pub fn to_provider_info(&self) -> ProviderInfo {
        ProviderInfo {
            id: self.id.clone(),
            slug: self.slug.clone(),
            name: self.name.clone(),
            icon: self.icon.clone(),
            tags: self.compiled.tags.clone(),
            meta: self.compiled.meta.clone(),
            credential_ref: self.id.clone(),
        }
    }
}

impl ModelConfig {
    /// Converts into `EntityInfo` for `ScriptContext`, `CandidateItem`, and `BillingContext`.
    #[must_use]
    pub fn to_entity_info(&self) -> EntityInfo {
        EntityInfo {
            id: self.id.clone(),
            slug: self.slug.clone(),
            name: self.name.clone(),
            icon: self.icon.clone(),
            tags: self.compiled.tags.clone(),
            meta: self.compiled.meta.clone(),
        }
    }
}

impl ProjectConfig {
    /// Converts into sanitized `EntityInfo` (without `apiKey` or `scripts`).
    #[must_use]
    pub fn to_entity_info(&self) -> EntityInfo {
        EntityInfo {
            id: self.id.clone(),
            slug: self.slug.clone(),
            name: self.name.clone(),
            icon: self.icon.clone(),
            tags: self.compiled.tags.clone(),
            meta: self.compiled.meta.clone(),
        }
    }
}

impl CallModelConfig {
    /// Converts into `EntityInfo` for `ScriptContext` and `BillingContext`.
    #[must_use]
    pub fn to_entity_info(&self) -> EntityInfo {
        EntityInfo {
            id: self.id.clone(),
            slug: self.slug.clone(),
            name: self.name.clone(),
            icon: self.icon.clone(),
            tags: self.compiled.tags.clone(),
            meta: self.compiled.meta.clone(),
        }
    }
}

impl RouteRuleConfig {
    /// Converts into `EntityInfo` for `ctx.routeInfo` during stage ③.
    #[must_use]
    pub fn to_entity_info(&self) -> EntityInfo {
        EntityInfo {
            id: self.id.clone(),
            slug: self.slug.clone(),
            name: self.name.clone(),
            icon: self.icon.clone(),
            tags: self.compiled.tags.clone(),
            meta: self.compiled.meta.clone(),
        }
    }
}

impl McpServerConfig {
    /// Converts into sanitized `EntityInfo` (never exposing credentials).
    #[must_use]
    pub fn to_entity_info(&self) -> EntityInfo {
        EntityInfo {
            id: self.id.clone(),
            slug: self.slug.clone(),
            name: self.name.clone(),
            icon: self.icon.clone(),
            tags: self.compiled.tags.clone(),
            meta: self.compiled.meta.clone(),
        }
    }

    /// Converts into a host-bound credential reference for prepare-attempt and billing hooks.
    #[must_use]
    pub fn to_provider_info(&self) -> ProviderInfo {
        ProviderInfo {
            id: self.id.clone(),
            slug: self.slug.clone(),
            name: self.name.clone(),
            icon: self.icon.clone(),
            tags: self.compiled.tags.clone(),
            meta: self.compiled.meta.clone(),
            credential_ref: self.id.clone(),
        }
    }

    /// Returns sanitized credential pool slot descriptors (`id`, `enabled`), never secrets.
    #[must_use]
    pub fn credential_slots(&self) -> Vec<serde_json::Value> {
        if self
            .credentials
            .get("authType")
            .and_then(serde_json::Value::as_str)
            != Some("pool")
        {
            return Vec::new();
        }
        self.credentials
            .get("slots")
            .and_then(serde_json::Value::as_array)
            .map(|slots| {
                slots
                    .iter()
                    .filter_map(|slot| {
                        let id = slot
                            .get("id")
                            .and_then(serde_json::Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())?;
                        let enabled = slot
                            .get("enabled")
                            .and_then(serde_json::Value::as_bool)
                            .unwrap_or(true);
                        Some(serde_json::json!({ "id": id, "enabled": enabled }))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}

impl McpToolOverrideConfig {
    /// Converts into `EntityInfo`.
    #[must_use]
    pub fn to_entity_info(&self) -> EntityInfo {
        EntityInfo {
            id: self.id.clone(),
            slug: self.slug.clone(),
            name: self.name.clone(),
            icon: self.icon.clone(),
            tags: self.compiled.tags.clone(),
            meta: self.compiled.meta.clone(),
        }
    }
}

impl McpEndpointConfig {
    /// Converts into sanitized `EntityInfo` (never exposing `api_key`).
    #[must_use]
    pub fn to_entity_info(&self) -> EntityInfo {
        EntityInfo {
            id: self.id.clone(),
            slug: self.slug.clone(),
            name: self.name.clone(),
            icon: self.icon.clone(),
            tags: self.compiled.tags.clone(),
            meta: self.compiled.meta.clone(),
        }
    }
}

impl McpRouteConfig {
    /// Converts into `EntityInfo`.
    #[must_use]
    pub fn to_entity_info(&self) -> EntityInfo {
        EntityInfo {
            id: self.id.clone(),
            slug: self.slug.clone(),
            name: self.name.clone(),
            icon: self.icon.clone(),
            tags: self.compiled.tags.clone(),
            meta: self.compiled.meta.clone(),
        }
    }
}

#[cfg(test)]
mod tests;
