//! Contract and behavior tests for shared models.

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
    assert_eq!(
        normalize_model_endpoint_url(
            "https://my-resource.openai.azure.com/openai/deployments/gpt-4o?api-version=2024-10-21",
            ModelType::Chat
        ),
        "https://my-resource.openai.azure.com/openai/deployments/gpt-4o/v1/chat/completions?api-version=2024-10-21"
    );
    assert_eq!(
        normalize_model_endpoint_url(
            "https://my-resource.openai.azure.com/openai/deployments/gpt-4o/chat/completions?api-version=2024-10-21#top",
            ModelType::Chat
        ),
        "https://my-resource.openai.azure.com/openai/deployments/gpt-4o/chat/completions?api-version=2024-10-21#top"
    );
    assert_eq!(
        normalize_model_endpoint_url(
            "https://api.example.com/v1/?api-version=2024-10-21",
            ModelType::Embedding
        ),
        "https://api.example.com/v1/embeddings?api-version=2024-10-21"
    );
    assert_eq!(
        normalize_model_endpoint_url("https://api.example.com/v2?token=abc", ModelType::Rerank),
        "https://api.example.com/v2/rerank?token=abc"
    );
    assert_eq!(
        normalize_model_endpoint_url("https://api.example.com?k=1", ModelType::Decision),
        "https://api.example.com/v1/decisions?k=1"
    );
    assert_eq!(
        normalize_model_endpoint_url("https://api.example.com/#frag", ModelType::Image),
        "https://api.example.com/v1/images/generations#frag"
    );
    assert_eq!(
        normalize_model_endpoint_url("/relative/v1?api-version=1", ModelType::Embedding),
        "/relative/v1/embeddings?api-version=1"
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
        allowed_model_types: Vec::new(),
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
