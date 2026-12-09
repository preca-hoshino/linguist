//! Domain models, PostgreSQL catalog structs, `ScriptContext` contracts, and telemetry DTOs.

use serde_json::{Map, Value};

mod catalog;
mod monitoring;
mod request_log;
mod script_context;
mod stats;
pub use catalog::*;
pub use monitoring::*;
pub use request_log::RequestLogRecord;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_normalization_handles_version_variants() {
        assert_eq!(
            normalize_chat_completions_url("https://api.deepseek.com"),
            "https://api.deepseek.com/v1/chat/completions"
        );
        assert_eq!(
            normalize_chat_completions_url("https://api.deepseek.com/"),
            "https://api.deepseek.com/v1/chat/completions"
        );
        assert_eq!(
            normalize_chat_completions_url("https://opencode.ai/zen/go/v1"),
            "https://opencode.ai/zen/go/v1/chat/completions"
        );
        assert_eq!(
            normalize_chat_completions_url("https://ark.cn-beijing.volces.com/api/v3"),
            "https://ark.cn-beijing.volces.com/api/v3/chat/completions"
        );
        assert_eq!(
            normalize_chat_completions_url("https://open.bigmodel.cn/api/paas/v4/"),
            "https://open.bigmodel.cn/api/paas/v4/chat/completions"
        );
        assert_eq!(
            normalize_chat_completions_url("http://127.0.0.1:8317/v1/chat/completions"),
            "http://127.0.0.1:8317/v1/chat/completions"
        );
    }

    #[test]
    fn provider_slug_and_icon_derivation_work() {
        assert_eq!(derive_provider_slug("深度求索"), "deepseek");
        assert_eq!(derive_provider_slug("阿里云百炼"), "bailian");
        assert_eq!(derive_provider_slug("Opencode"), "opencode");

        assert_eq!(
            infer_provider_icon("deepseek", "深度求索"),
            "deepseek-color"
        );
        assert_eq!(
            infer_model_icon("qwen3.8-max", "Qwen3.8 Max", "opencode"),
            "qwen-color"
        );
        assert_eq!(
            infer_model_icon("gpt-6.1-sol", "GPT 6.1 Sol", "codex"),
            "openai"
        );
    }

    #[test]
    fn script_context_strips_project_key_and_provider_sanitized_info() {
        let project = ProjectConfig {
            id: "prj_11111111".to_string(),
            slug: "coding".to_string(),
            name: "Coding".to_string(),
            icon: "githubcopilot".to_string(),
            enabled: true,
            api_key: "secret-project-key".to_string(),
            previous_api_key: None,
            previous_api_key_expires_at: None,
            scripts: Vec::new(),
            compiled: CompiledScriptChain::default(),
            call_models: Vec::new(),
        };
        let meta_json = serde_json::to_string(&project.to_entity_info()).unwrap_or_default();
        assert!(!meta_json.contains("secret-project-key"));

        let provider = ProviderConfig {
            id: "prv_22222222".to_string(),
            slug: "deepseek".to_string(),
            name: "DeepSeek".to_string(),
            icon: "deepseek-color".to_string(),
            enabled: true,
            api_key: "sk-secret-provider".to_string(),
            scripts: Vec::new(),
            compiled: CompiledScriptChain::default(),
            models: Vec::new(),
        };
        let sanitized = serde_json::to_string(&provider.to_entity_info()).unwrap_or_default();
        assert!(!sanitized.contains("sk-secret-provider"));

        let full = serde_json::to_string(&provider.to_provider_info()).unwrap_or_default();
        assert!(!full.contains("sk-secret-provider"));
        assert!(full.contains("deepseek"));
    }
}
