//! E2E tests for the 5-type pure-OpenAI multi-model gateway (`rerank`, `embedding`, `decision`, `image`),
//! query-preserving URL normalization, safe response header passthrough, and TTS removal guards.

use std::sync::{Arc, Mutex};

use axum::Json;
use axum::Router;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use reqwest::Client;
use serde_json::{Value, json};
use tokio::net::TcpListener;

use linguist::catalog::RuntimeCatalog;
use linguist::config::ScriptEngineConfig;
use linguist::models::{
    CallModelConfig, CompiledScriptChain, ModelConfig, ModelType, ProjectConfig, ProviderConfig,
    RouteRuleConfig,
};
use linguist::script_engine::ScriptEngine;
use linguist::script_engine::compiler::ScriptScope;

use super::{compile_code, spawn_gateway_with_catalog};

#[derive(Debug, Clone)]
struct MultiModelMockCall {
    path: String,
    query: Option<String>,
    body: Value,
}

#[derive(Debug, Clone, Default)]
struct MultiModelMockState {
    calls: Arc<Mutex<Vec<MultiModelMockCall>>>,
    rerank_primary_calls: Arc<Mutex<u32>>,
}

async fn handle_rerank_primary(
    State(state): State<MultiModelMockState>,
    Query(q): Query<std::collections::HashMap<String, String>>,
    Json(body): Json<Value>,
) -> Response {
    let mut count = state.rerank_primary_calls.lock().unwrap();
    *count += 1;
    state.calls.lock().unwrap().push(MultiModelMockCall {
        path: "/primary/v1/rerank".into(),
        query: q.get("api-version").map(|v| format!("api-version={v}")),
        body,
    });
    (
        StatusCode::TOO_MANY_REQUESTS,
        Json(json!({ "error": { "message": "rate limited" } })),
    )
        .into_response()
}

async fn handle_rerank_fallback(
    State(state): State<MultiModelMockState>,
    Json(body): Json<Value>,
) -> Response {
    state.calls.lock().unwrap().push(MultiModelMockCall {
        path: "/fallback/v1/rerank".into(),
        query: None,
        body: body.clone(),
    });
    let mut headers = HeaderMap::new();
    headers.insert("x-request-id", HeaderValue::from_static("req-rerank-42"));
    headers.insert(
        "x-ratelimit-remaining-requests",
        HeaderValue::from_static("99"),
    );
    headers.insert("set-cookie", HeaderValue::from_static("session=secret"));
    (
        StatusCode::OK,
        headers,
        Json(json!({
            "model": body["model"].as_str().unwrap_or("upstream-rerank"),
            "results": [
                { "index": 1, "relevance_score": 0.94 },
                { "index": 0, "relevance_score": 0.12 }
            ],
            "meta": { "tokens": { "input_tokens": 35, "output_tokens": 0 }, "billed_units": { "search_units": 1 } }
        })),
    )
        .into_response()
}

async fn handle_embeddings(
    State(state): State<MultiModelMockState>,
    uri: axum::http::Uri,
    Json(body): Json<Value>,
) -> Response {
    state.calls.lock().unwrap().push(MultiModelMockCall {
        path: uri.path().to_string(),
        query: uri.query().map(str::to_string),
        body: body.clone(),
    });
    (
        StatusCode::OK,
        Json(json!({
            "object": "list",
            "model": body["model"].as_str().unwrap_or("upstream-embed"),
            "data": [{ "object": "embedding", "index": 0, "embedding": [0.1, 0.2, 0.3] }],
            "usage": { "total_tokens": 12 }
        })),
    )
        .into_response()
}

async fn handle_decisions(
    State(state): State<MultiModelMockState>,
    Json(body): Json<Value>,
) -> Response {
    state.calls.lock().unwrap().push(MultiModelMockCall {
        path: "/primary/v1/decisions".into(),
        query: None,
        body,
    });
    (
        StatusCode::OK,
        Json(json!({
            "object": "list",
            "data": [{ "index": 0, "label": "allow", "score": 0.98 }],
            "usage": { "prompt_tokens": 8, "completion_tokens": 0, "total_tokens": 8 }
        })),
    )
        .into_response()
}

async fn handle_images(
    State(state): State<MultiModelMockState>,
    Json(body): Json<Value>,
) -> Response {
    state.calls.lock().unwrap().push(MultiModelMockCall {
        path: "/primary/v1/images/generations".into(),
        query: None,
        body,
    });
    let big_b64 = "A".repeat(2 * 1024 * 1024);
    (
        StatusCode::OK,
        Json(json!({
            "created": 1_700_000_000,
            "data": [{ "b64_json": big_b64 }]
        })),
    )
        .into_response()
}

async fn spawn_multi_model_mock() -> (String, MultiModelMockState) {
    let state = MultiModelMockState::default();
    let app = Router::new()
        .route("/primary/v1/rerank", post(handle_rerank_primary))
        .route("/fallback/v1/rerank", post(handle_rerank_fallback))
        .route("/primary/v1/embeddings", post(handle_embeddings))
        .route("/primary/v1/decisions", post(handle_decisions))
        .route("/primary/v1/images/generations", post(handle_images))
        .with_state(state.clone());

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}"), state)
}

fn mm_model(
    engine: &ScriptEngine,
    id: &str,
    provider_id: &str,
    model_type: ModelType,
    url: &str,
) -> ModelConfig {
    let (scripts, compiled) = compile_code(
        engine,
        &format!("scr-{id}"),
        &format!("export const meta = {{ url: '{url}' }};"),
        ScriptScope::Model,
    );
    ModelConfig {
        id: id.into(),
        provider_id: provider_id.into(),
        slug: id.into(),
        name: id.into(),
        icon: "openai".into(),
        model_type,
        enabled: true,
        scripts,
        compiled,
    }
}

fn mm_call_model(id: &str, project_id: &str, model_type: ModelType) -> CallModelConfig {
    CallModelConfig {
        id: id.into(),
        project_id: project_id.into(),
        slug: id.into(),
        name: id.into(),
        icon: "openai".into(),
        model_type,
        enabled: true,
        scripts: vec![],
        compiled: CompiledScriptChain::default(),
    }
}

fn mm_route(
    engine: &ScriptEngine,
    id: &str,
    position: i64,
    model_type: ModelType,
    targets: Vec<(&str, &str)>,
) -> RouteRuleConfig {
    let mut target_iter = targets.into_iter().map(|(provider_id, model_id)| {
        json!({
            "providerId": provider_id,
            "modelId": model_id,
            "maxAttempts": 1,
        })
    });
    let primary = target_iter.next().expect("primary route target");
    let fallbacks: Vec<Value> = target_iter.collect();
    let code = format!(
        "export async function onRoute(ctx) {{ \
            if (ctx.request.project.slug !== 'mm') return {{ kind: 'skip' }}; \
            return {{ kind: 'selectRoute', target: {primary}, fallbacks: {}, rewriteResponseModel: true }}; \
        }}",
        serde_json::to_string(&fallbacks).unwrap(),
    );
    let (scripts, compiled) = compile_code(engine, &format!("scr-{id}"), &code, ScriptScope::Route);
    RouteRuleConfig {
        id: id.into(),
        slug: id.into(),
        name: id.into(),
        icon: "route".into(),
        model_type: Some(model_type),
        enabled: true,
        position,
        scripts,
        compiled,
    }
}

#[allow(clippy::too_many_lines)]
fn build_mm_catalog(mock_url: &str) -> RuntimeCatalog {
    let engine = ScriptEngine::new(ScriptEngineConfig::default());
    let providers = vec![
        ProviderConfig {
            id: "prv-mm-1".into(),
            slug: "prv-mm-1".into(),
            name: "MM Primary".into(),
            icon: "openai".into(),
            enabled: true,
            api_key: "sk-mm-1".into(),
            scripts: vec![],
            compiled: CompiledScriptChain::default(),
            models: vec![
                mm_model(
                    &engine,
                    "mdl-chat",
                    "prv-mm-1",
                    ModelType::Chat,
                    &format!("{mock_url}/primary"),
                ),
                mm_model(
                    &engine,
                    "mdl-rerank-1",
                    "prv-mm-1",
                    ModelType::Rerank,
                    &format!("{mock_url}/primary"),
                ),
                mm_model(
                    &engine,
                    "mdl-embed",
                    "prv-mm-1",
                    ModelType::Embedding,
                    &format!("{mock_url}/primary?api-version=2024-10-21"),
                ),
                mm_model(
                    &engine,
                    "mdl-decision",
                    "prv-mm-1",
                    ModelType::Decision,
                    &format!("{mock_url}/primary"),
                ),
                mm_model(
                    &engine,
                    "mdl-image",
                    "prv-mm-1",
                    ModelType::Image,
                    &format!("{mock_url}/primary"),
                ),
            ],
        },
        ProviderConfig {
            id: "prv-mm-2".into(),
            slug: "prv-mm-2".into(),
            name: "MM Fallback".into(),
            icon: "qwen-color".into(),
            enabled: true,
            api_key: "sk-mm-2".into(),
            scripts: vec![],
            compiled: CompiledScriptChain::default(),
            models: vec![mm_model(
                &engine,
                "mdl-rerank-2",
                "prv-mm-2",
                ModelType::Rerank,
                &format!("{mock_url}/fallback"),
            )],
        },
    ];

    let projects = vec![
        ProjectConfig {
            id: "mm".into(),
            slug: "mm".into(),
            name: "Multi-Model".into(),
            icon: "openai".into(),
            allowed_model_types: vec![],
            enabled: true,
            api_key: "lin-proj-mm-secret".into(),
            previous_api_key: None,
            previous_api_key_expires_at: None,
            scripts: vec![],
            compiled: CompiledScriptChain::default(),
            call_models: vec![
                mm_call_model("cm-chat", "mm", ModelType::Chat),
                mm_call_model("cm-rerank", "mm", ModelType::Rerank),
                mm_call_model("cm-embed", "mm", ModelType::Embedding),
                mm_call_model("cm-decision", "mm", ModelType::Decision),
                mm_call_model("cm-image", "mm", ModelType::Image),
            ],
        },
        ProjectConfig {
            id: "restricted".into(),
            slug: "restricted".into(),
            name: "Restricted".into(),
            icon: "openai".into(),
            allowed_model_types: vec![ModelType::Chat],
            enabled: true,
            api_key: "lin-proj-restricted-secret".into(),
            previous_api_key: None,
            previous_api_key_expires_at: None,
            scripts: vec![],
            compiled: CompiledScriptChain::default(),
            call_models: vec![mm_call_model(
                "cm-embed-blocked",
                "restricted",
                ModelType::Embedding,
            )],
        },
    ];

    let routes = vec![
        mm_route(
            &engine,
            "rte-rerank",
            1,
            ModelType::Rerank,
            vec![("prv-mm-1", "mdl-rerank-1"), ("prv-mm-2", "mdl-rerank-2")],
        ),
        mm_route(
            &engine,
            "rte-embed",
            2,
            ModelType::Embedding,
            vec![("prv-mm-1", "mdl-embed")],
        ),
        mm_route(
            &engine,
            "rte-decision",
            3,
            ModelType::Decision,
            vec![("prv-mm-1", "mdl-decision")],
        ),
        mm_route(
            &engine,
            "rte-image",
            4,
            ModelType::Image,
            vec![("prv-mm-1", "mdl-image")],
        ),
    ];

    RuntimeCatalog::new(providers, projects, routes)
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn multi_model_gateway_forwards_all_non_chat_types_headers_query_and_guards() {
    let (mock_url, mock_state) = spawn_multi_model_mock().await;
    let gw_url = spawn_gateway_with_catalog(build_mm_catalog(&mock_url)).await;
    let client = Client::new();
    let auth = "Bearer lin-proj-mm-secret";

    // 1. Rerank script failover (429 -> fallback 200) + safe header passthrough + model rewrite
    let rerank_resp = client
        .post(format!("{gw_url}/model/mm/v1/rerank"))
        .header("Authorization", auth)
        .json(&json!({
            "model": "cm-rerank",
            "query": "rust gateway",
            "documents": ["doc a", "doc b"]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(rerank_resp.status(), StatusCode::OK);
    assert_eq!(
        rerank_resp
            .headers()
            .get("x-request-id")
            .and_then(|v| v.to_str().ok()),
        Some("req-rerank-42")
    );
    assert_eq!(
        rerank_resp
            .headers()
            .get("x-ratelimit-remaining-requests")
            .and_then(|v| v.to_str().ok()),
        Some("99")
    );
    assert!(rerank_resp.headers().get("set-cookie").is_none());
    let rerank_body: Value = rerank_resp.json().await.unwrap();
    assert_eq!(rerank_body["model"], "cm-rerank");
    assert_eq!(rerank_body["results"].as_array().unwrap().len(), 2);
    assert_eq!(*mock_state.rerank_primary_calls.lock().unwrap(), 1);

    // 2. Embeddings with ?api-version=2024-10-21 preserved on normalized upstream URL
    let embed_resp = client
        .post(format!("{gw_url}/model/mm/v1/embeddings"))
        .header("Authorization", auth)
        .json(&json!({
            "model": "cm-embed",
            "input": "hello world"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(embed_resp.status(), StatusCode::OK);
    let embed_body: Value = embed_resp.json().await.unwrap();
    assert_eq!(embed_body["model"], "cm-embed");
    {
        let calls = mock_state.calls.lock().unwrap();
        let embed_call = calls
            .iter()
            .find(|c| c.path == "/primary/v1/embeddings")
            .expect("embedding upstream call recorded");
        assert_eq!(embed_call.query.as_deref(), Some("api-version=2024-10-21"));
        assert_eq!(embed_call.body["model"], "mdl-embed");
    }

    // 3. Decisions
    let dec_resp = client
        .post(format!("{gw_url}/model/mm/v1/decisions"))
        .header("Authorization", auth)
        .json(&json!({
            "model": "cm-decision",
            "input": "allow this request?",
            "labels": ["allow", "deny"]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(dec_resp.status(), StatusCode::OK);
    let dec_body: Value = dec_resp.json().await.unwrap();
    assert_eq!(dec_body["data"][0]["label"], "allow");

    // 4. Image generation with 2 MiB b64_json lossless passthrough
    let img_resp = client
        .post(format!("{gw_url}/model/mm/v1/images/generations"))
        .header("Authorization", auth)
        .json(&json!({
            "model": "cm-image",
            "prompt": "a minimal geometric square",
            "n": 1
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(img_resp.status(), StatusCode::OK);
    let img_body: Value = img_resp.json().await.unwrap();
    assert_eq!(
        img_body["data"][0]["b64_json"].as_str().unwrap().len(),
        2 * 1024 * 1024
    );

    // 5. Discovery filter + TTS removal guards
    let models_rerank: Value = client
        .get(format!("{gw_url}/model/mm/v1/models?model_type=rerank"))
        .header("Authorization", auth)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(models_rerank["data"].as_array().unwrap().len(), 1);
    assert_eq!(models_rerank["data"][0]["id"], "cm-rerank");

    let models_audio = client
        .get(format!("{gw_url}/model/mm/v1/models?model_type=audio"))
        .header("Authorization", auth)
        .send()
        .await
        .unwrap();
    assert_eq!(models_audio.status(), StatusCode::BAD_REQUEST);

    let tts_resp = client
        .post(format!("{gw_url}/model/mm/v1/audio/speech"))
        .header("Authorization", auth)
        .json(&json!({ "model": "cm-chat", "input": "hello" }))
        .send()
        .await
        .unwrap();
    assert_eq!(tts_resp.status(), StatusCode::NOT_FOUND);

    // 6. Cross-type guard, missing required body fields, and allowed_model_types 403
    let cross_type = client
        .post(format!("{gw_url}/model/mm/v1/embeddings"))
        .header("Authorization", auth)
        .json(&json!({ "model": "cm-chat", "input": "hello" }))
        .send()
        .await
        .unwrap();
    assert_eq!(cross_type.status(), StatusCode::BAD_REQUEST);

    let missing_prompt = client
        .post(format!("{gw_url}/model/mm/v1/images/generations"))
        .header("Authorization", auth)
        .json(&json!({ "model": "cm-image" }))
        .send()
        .await
        .unwrap();
    assert_eq!(missing_prompt.status(), StatusCode::BAD_REQUEST);

    let forbidden = client
        .post(format!("{gw_url}/model/restricted/v1/embeddings"))
        .header("Authorization", "Bearer lin-proj-restricted-secret")
        .json(&json!({ "model": "cm-embed-blocked", "input": "hello" }))
        .send()
        .await
        .unwrap();
    assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);
}
