//! L2 HTTP end-to-end integration tests for the Linguist `OpenAI` gateway.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use arc_swap::ArcSwap;
use axum::Json;
use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use futures::StreamExt;
use serde_json::{Value, json};
use tokio::net::TcpListener;

use linguist::catalog::RuntimeCatalog;
use linguist::config::{AppConfig, MetricsConfig, ScriptEngineConfig};
use linguist::db::LogWriterHandle;
use linguist::metrics_cache::MetricsCache;
use linguist::models::{
    CallModelConfig, CompiledScriptChain, ModelConfig, ProjectConfig, ProviderConfig,
    RouteRuleConfig, ScriptItem,
};
use linguist::script_engine::ScriptEngine;
use linguist::script_engine::compiler::ScriptScope;
use linguist::state::AppState;
use linguist::web;

#[path = "gateway/multi_model_e2e.rs"]
mod multi_model_e2e;
#[path = "gateway/sse_timing.rs"]
mod sse_timing;

/// Captured upstream HTTP request inspected by tests.
#[derive(Debug, Clone)]
struct RecordedUpstreamCall {
    /// Lowercase header map sent to mock upstream.
    headers: BTreeMap<String, String>,
    /// All raw `content-type` header values sent to mock upstream.
    content_type_values: Vec<String>,
    /// JSON body sent to mock upstream.
    body: Value,
}

/// Shared mock upstream server state.
#[derive(Debug, Clone, Default)]
struct MockUpstreamState {
    /// Captured calls hitting `/primary/...`.
    primary_calls: Arc<Mutex<Vec<RecordedUpstreamCall>>>,
    /// Captured calls hitting `/fallback/...`.
    fallback_calls: Arc<Mutex<Vec<RecordedUpstreamCall>>>,
    /// Configured primary responses, defaulting to HTTP 429 when exhausted.
    primary_statuses: Arc<Mutex<VecDeque<StatusCode>>>,
}

/// Captures request headers and JSON body into a `RecordedUpstreamCall`.
fn capture_call(headers: &HeaderMap, body: Value) -> RecordedUpstreamCall {
    let mut map = BTreeMap::new();
    for (k, v) in headers {
        if let Ok(val) = v.to_str() {
            map.insert(k.as_str().to_ascii_lowercase(), val.to_string());
        }
    }
    let content_type_values = headers
        .get_all(axum::http::header::CONTENT_TYPE)
        .iter()
        .filter_map(|v| v.to_str().ok().map(str::to_string))
        .collect();
    RecordedUpstreamCall {
        headers: map,
        content_type_values,
        body,
    }
}

/// Mock primary upstream endpoint returning configured statuses or HTTP 429.
async fn mock_primary(
    State(state): State<MockUpstreamState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    state
        .primary_calls
        .lock()
        .unwrap()
        .push(capture_call(&headers, body.clone()));
    let status = state
        .primary_statuses
        .lock()
        .unwrap()
        .pop_front()
        .unwrap_or(StatusCode::TOO_MANY_REQUESTS);
    if status.is_success() {
        mock_chat_response(&body)
    } else {
        (
            status,
            Json(json!({ "error": { "message": "mock failure" } })),
        )
            .into_response()
    }
}

/// Mock fallback upstream endpoint supporting both streaming SSE and JSON chat responses.
async fn mock_fallback_ok(
    State(state): State<MockUpstreamState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    state
        .fallback_calls
        .lock()
        .unwrap()
        .push(capture_call(&headers, body.clone()));
    mock_chat_response(&body)
}

/// Builds a mock streaming or JSON completion.
fn mock_chat_response(body: &Value) -> Response {
    let is_stream = body.get("stream").and_then(Value::as_bool).unwrap_or(false);
    let model = body
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();

    if is_stream {
        let chunks = vec![
            Ok::<_, std::io::Error>(bytes::Bytes::from(format!(
                "data: {{\"id\":\"chatcmpl-1\",\"model\":\"{model}\",\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"Hello \"}}}}]}}\n\n"
            ))),
            Ok(bytes::Bytes::from(format!(
                "data: {{\"id\":\"chatcmpl-1\",\"model\":\"{model}\",\"choices\":[{{\"index\":0,\"delta\":{{\"content\":\"Linguist!\"}},\"finish_reason\":\"stop\"}}],\"usage\":{{\"prompt_tokens\":12,\"completion_tokens\":2,\"total_tokens\":14}}}}\n\n"
            ))),
            Ok(bytes::Bytes::from("data: [DONE]\n\n")),
        ];
        let stream = futures::stream::iter(chunks);
        let mut resp_headers = HeaderMap::new();
        resp_headers.insert(
            axum::http::header::CONTENT_TYPE,
            axum::http::HeaderValue::from_static("text/event-stream"),
        );
        (StatusCode::OK, resp_headers, Body::from_stream(stream)).into_response()
    } else {
        (
            StatusCode::OK,
            Json(json!({
                "id": "chatcmpl-json",
                "object": "chat.completion",
                "model": model,
                "choices": [{
                    "index": 0,
                    "message": { "role": "assistant", "content": "ok" },
                    "finish_reason": "stop"
                }],
                "usage": { "prompt_tokens": 10, "completion_tokens": 1, "total_tokens": 11 }
            })),
        )
            .into_response()
    }
}

/// Spawns an in-process mock upstream `OpenAI` server and returns `(base_url, state)`.
async fn spawn_mock_upstream() -> (String, MockUpstreamState) {
    let state = MockUpstreamState::default();
    let app = Router::new()
        .route("/primary/v1/chat/completions", post(mock_primary))
        .route("/fallback/v1/chat/completions", post(mock_fallback_ok))
        .with_state(state.clone());

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}"), state)
}

/// Compiles a single-unit `CompiledScriptChain` from TypeScript/JavaScript source.
fn compile_code(
    engine: &ScriptEngine,
    id: &str,
    code: &str,
    scope: ScriptScope,
) -> (Vec<ScriptItem>, CompiledScriptChain) {
    let items = vec![ScriptItem {
        id: format!("scr_{:08x}", id.len()),
        slug: id.to_string(),
        name: id.to_string(),
        enabled: true,
        code: code.to_string(),
        ..ScriptItem::default()
    }];
    let compiled = engine.compile_chain(&items, scope).unwrap();
    (items, compiled)
}

/// Builds mock supply-side providers wired to `mock_base_url`.
#[allow(clippy::too_many_lines)]
fn e2e_providers(engine: &ScriptEngine, mock_base_url: &str) -> Vec<ProviderConfig> {
    let (provider_hook_scripts, provider_hook_compiled) = compile_code(
        engine,
        "p1-response",
        "export function onResponseHeaders() { return { kind: 'configureResponse', headers: { 'x-response-hook': 'applied' }, buffer: 'none' }; } export function onResponse(ctx) { return { kind: 'replaceJson', body: { ...ctx.originalJson, choices: [{ index: 0, message: { role: 'assistant', content: 'sanitized' }, finish_reason: 'stop' }] } }; }",
        ScriptScope::Provider,
    );
    let (p1_s, p1_c) = compile_code(
        engine,
        "p1",
        "export async function onPrepareAttempt() { return { kind: 'continue', request: { headers: { 'x-prov-tag': 'primary' } } }; }",
        ScriptScope::Provider,
    );
    let (p1_error_scripts, p1_error_compiled) = compile_code(
        engine,
        "p1-upstream-error",
        "export async function onUpstreamError(ctx) { if ([401, 403, 429].includes(ctx.error.statusCode)) return { kind: 'nextCandidate' }; return { kind: 'passThrough' }; }",
        ScriptScope::Provider,
    );
    let mut p1_s = p1_s;
    p1_s.extend(provider_hook_scripts);
    p1_s.extend(p1_error_scripts);
    let mut p1_c = p1_c;
    p1_c.units.extend(provider_hook_compiled.units);
    p1_c.units.extend(p1_error_compiled.units);
    p1_c.hooks.extend(provider_hook_compiled.hooks);
    p1_c.hooks.extend(p1_error_compiled.hooks);
    let (m1_s, m1_c) = compile_code(
        engine,
        "m1",
        &format!(
            "export const meta = {{ url: '{mock_base_url}/primary', supportsReasoningEffort: ['xhigh'], toolCalling: true, vision: true, thinking: true, streaming: true, maxInputTokens: 128000, maxOutputTokens: 16000 }};\n\
             export async function onPrepareAttempt() {{ return {{ kind: 'patchRequest', patch: {{ body: {{ reasoning_effort: 'xhigh' }} }} }}; }}"
        ),
        ScriptScope::Model,
    );
    let (p2_event_scripts, p2_event_compiled) = compile_code(
        engine,
        "p2-stream-event",
        "export function onResponseHeaders() { return { kind: 'configureResponse', headers: { 'x-response-hook': 'applied' }, buffer: 'whole' }; } export function onStreamEvent(ctx) { if (ctx.event.data.includes('Hello ')) return { kind: 'dropDelta' }; if (ctx.event.data.includes('Linguist!')) return { kind: 'replaceDelta', delta: 'filtered' }; return { kind: 'continue' }; }",
        ScriptScope::Provider,
    );
    let (p2_s, p2_c) = compile_code(
        engine,
        "p2",
        "export async function onPrepareAttempt() { return { kind: 'continue', request: { headers: { 'x-prov-tag': 'fallback-clean' } } }; }",
        ScriptScope::Provider,
    );
    let mut p2_s = p2_s;
    p2_s.extend(p2_event_scripts);
    let mut p2_c = p2_c;
    p2_c.units.extend(p2_event_compiled.units);
    p2_c.hooks.extend(p2_event_compiled.hooks);
    let (m2_s, m2_c) = compile_code(
        engine,
        "m2",
        &format!(
            "export const meta = {{ url: '{mock_base_url}/fallback', supportsReasoningEffort: ['high'], toolCalling: true, vision: true, thinking: true, streaming: true, maxInputTokens: 128000, maxOutputTokens: 16000 }};"
        ),
        ScriptScope::Model,
    );
    vec![
        ProviderConfig {
            id: "primary-prov".to_string(),
            slug: "primary-prov".to_string(),
            name: "Primary".to_string(),
            icon: "openai".to_string(),
            enabled: true,
            api_key: "sk-primary".to_string(),
            scripts: p1_s,
            compiled: p1_c,
            models: vec![ModelConfig {
                id: "m-primary".to_string(),
                provider_id: "primary-prov".to_string(),
                slug: "m-primary".to_string(),
                name: "Primary Model".to_string(),
                icon: "openai".to_string(),
                model_type: linguist::models::ModelType::Chat,
                enabled: true,
                scripts: m1_s,
                compiled: m1_c,
            }],
        },
        ProviderConfig {
            id: "fallback-prov".to_string(),
            slug: "fallback-prov".to_string(),
            name: "Fallback".to_string(),
            icon: "qwen-color".to_string(),
            enabled: true,
            api_key: "sk-fallback".to_string(),
            scripts: p2_s,
            compiled: p2_c,
            models: vec![ModelConfig {
                id: "m-fallback".to_string(),
                provider_id: "fallback-prov".to_string(),
                slug: "m-fallback".to_string(),
                name: "Fallback Model".to_string(),
                icon: "qwen-color".to_string(),
                model_type: linguist::models::ModelType::Chat,
                enabled: true,
                scripts: m2_s,
                compiled: m2_c,
            }],
        },
    ]
}

/// Builds test projects for E2E verification.
fn e2e_projects(engine: &ScriptEngine) -> Vec<ProjectConfig> {
    let (cm1_s, cm1_c) = compile_code(
        engine,
        "cm1",
        "export const meta = { defaultEffort: 'high' };\n\
         export async function onIngress() { return { kind: 'continue', request: { body: { reasoning_effort: 'high' } } }; }",
        ScriptScope::CallModel,
    );
    vec![
        ProjectConfig {
            id: "default".to_string(),
            slug: "default".to_string(),
            name: "Default".to_string(),
            api_key: "lin-proj-default-secret".to_string(),
            previous_api_key: None,
            previous_api_key_expires_at: None,
            icon: "copilot-color".to_string(),
            allowed_model_types: Vec::new(),
            enabled: true,
            scripts: vec![],
            compiled: CompiledScriptChain::default(),
            call_models: vec![CallModelConfig {
                id: "m-fallback".to_string(),
                project_id: "default".to_string(),
                slug: "m-fallback".to_string(),
                name: "Fallback Passthrough".to_string(),
                icon: "codex-color".to_string(),
                model_type: linguist::models::ModelType::Chat,
                enabled: true,
                scripts: vec![],
                compiled: CompiledScriptChain::default(),
            }],
        },
        ProjectConfig {
            id: "coding".to_string(),
            slug: "coding".to_string(),
            name: "VS Code Coding".to_string(),
            api_key: "lin-proj-coding-secret".to_string(),
            previous_api_key: None,
            previous_api_key_expires_at: None,
            icon: "githubcopilot".to_string(),
            allowed_model_types: Vec::new(),
            enabled: true,
            scripts: vec![],
            compiled: CompiledScriptChain::default(),
            call_models: vec![CallModelConfig {
                id: "smart-coder".to_string(),
                project_id: "coding".to_string(),
                slug: "smart-coder".to_string(),
                name: "Smart Coder".to_string(),
                icon: "cursor".to_string(),
                model_type: linguist::models::ModelType::Chat,
                enabled: true,
                scripts: cm1_s,
                compiled: cm1_c,
            }],
        },
    ]
}

/// Builds test routing rules for E2E verification.
fn e2e_routes(engine: &ScriptEngine) -> Vec<RouteRuleConfig> {
    let (r1_s, r1_c) = compile_code(
        engine,
        "r1",
        "export async function onRoute(ctx) { if (ctx.request.project.id === 'coding' && ctx.request.callModel.id === 'smart-coder') return { kind: 'selectRoute', target: { providerId: 'primary-prov', modelId: 'm-primary' }, fallbacks: [{ providerId: 'fallback-prov', modelId: 'm-fallback' }] }; return undefined; }",
        ScriptScope::Route,
    );
    let (r2_s, r2_c) = compile_code(
        engine,
        "r2",
        "export async function onRoute(ctx) { const match = ctx.candidates.find(c => c.model.id === ctx.request.callModel.id); if (!match) return { kind: 'reject', statusCode: 404, message: 'Not found' }; return { kind: 'selectRoute', target: { providerId: match.provider.id, modelId: match.model.id } }; }",
        ScriptScope::Route,
    );
    vec![
        RouteRuleConfig {
            id: "coding-smart".to_string(),
            slug: "coding-smart".to_string(),
            name: "Coding Smart".to_string(),
            icon: "route".to_string(),
            model_type: None,
            route_config: None,
            enabled: true,
            position: 1,
            scripts: r1_s,
            compiled: r1_c,
        },
        RouteRuleConfig {
            id: "default-pass".to_string(),
            slug: "default-pass".to_string(),
            name: "Default Pass".to_string(),
            icon: "route".to_string(),
            model_type: None,
            route_config: None,
            enabled: true,
            position: 2,
            scripts: r2_s,
            compiled: r2_c,
        },
    ]
}

/// Builds the test `RuntimeCatalog` wired to `mock_base_url`.
fn build_e2e_catalog(mock_base_url: &str) -> RuntimeCatalog {
    let engine = ScriptEngine::new(ScriptEngineConfig::default());
    RuntimeCatalog::new(
        e2e_providers(&engine, mock_base_url),
        e2e_projects(&engine),
        e2e_routes(&engine),
    )
}

/// Spawns an in-process Linguist gateway wired to the mock upstream and returns `base_url`.
async fn spawn_gateway(mock_base_url: &str) -> String {
    spawn_gateway_with_catalog(build_e2e_catalog(mock_base_url)).await
}

/// Spawns a gateway using a caller-supplied catalog.
async fn spawn_gateway_with_catalog(catalog: RuntimeCatalog) -> String {
    spawn_gateway_with_config(catalog, AppConfig::default()).await
}

/// Spawns a gateway with a caller-supplied catalog and configuration.
async fn spawn_gateway_with_config(catalog: RuntimeCatalog, cfg: AppConfig) -> String {
    let catalog = Arc::new(ArcSwap::from_pointee(catalog));
    let metrics = MetricsCache::new(&MetricsConfig::default());
    let engine = ScriptEngine::new(ScriptEngineConfig::default());
    let state = AppState::new(cfg, catalog, metrics, engine, None, None).unwrap();
    let app = web::build_router(state);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{addr}")
}

/// Verifies that lifecycle snapshots follow a real fallback request without leaking its body.
#[tokio::test]
async fn live_request_tracks_fallback_and_completion() {
    let (mock_url, _) = spawn_mock_upstream().await;
    let engine = ScriptEngine::new(ScriptEngineConfig::default());
    let state = AppState::new(
        AppConfig::default(),
        Arc::new(ArcSwap::from_pointee(build_e2e_catalog(&mock_url))),
        MetricsCache::new(&MetricsConfig::default()),
        engine,
        None,
        None,
    )
    .unwrap();
    let mut signals = state.realtime.subscribe();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = web::build_router(state.clone());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let response = post_chat(
        &reqwest::Client::new(),
        format!("http://{addr}/model/coding/v1/chat/completions"),
        Some("lin-proj-coding-secret"),
        "smart-coder",
        false,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let _ = response.bytes().await.unwrap();
    let mut phases = Vec::new();
    let mut targets = Vec::new();
    while let Ok(signal) = signals.try_recv() {
        if let linguist::realtime::RealtimeSignal::RequestLifecycle { item } = signal {
            phases.push(item.phase.clone());
            targets.push((item.attempt_index, item.provider_id.clone()));
            let serialized = serde_json::to_string(&item).unwrap();
            assert!(!serialized.contains("lin-proj-coding-secret"));
            assert!(!serialized.contains("messages"));
        }
    }
    assert_eq!(phases.first().map(String::as_str), Some("received"));
    assert!(phases.iter().any(|p| p == "sending"));
    assert!(phases.iter().any(|p| p == "waiting"));
    assert_eq!(phases.last().map(String::as_str), Some("completed"));
    assert!(
        targets
            .iter()
            .any(|(attempt, provider)| *attempt == 1 && provider == "primary-prov")
    );
    assert!(
        targets
            .iter()
            .any(|(attempt, provider)| *attempt == 2 && provider == "fallback-prov")
    );
    let snapshots = state.realtime.live_requests();
    assert_eq!(snapshots.len(), 1);
    assert_eq!(snapshots[0].phase, "completed");
    server.abort();
}

/// A streaming request reports transmission only when bytes reach the response body.
#[tokio::test]
async fn live_request_tracks_stream_and_disconnect() {
    let app = Router::new().route("/primary/v1/chat/completions", post(mock_slow_response));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_url = format!("http://{}", listener.local_addr().unwrap());
    let upstream = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let engine = ScriptEngine::new(ScriptEngineConfig::default());
    let state = AppState::new(
        AppConfig::default(),
        Arc::new(ArcSwap::from_pointee(build_e2e_catalog(&mock_url))),
        MetricsCache::new(&MetricsConfig::default()),
        engine,
        None,
        None,
    )
    .unwrap();
    let mut signals = state.realtime.subscribe();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let gateway = tokio::spawn(async move {
        axum::serve(listener, web::build_router(state))
            .await
            .unwrap();
    });
    let response = post_chat(
        &reqwest::Client::new(),
        format!("http://{addr}/model/coding/v1/chat/completions"),
        Some("lin-proj-coding-secret"),
        "smart-coder",
        true,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let mut stream = response.bytes_stream();
    assert!(stream.next().await.unwrap().is_ok());
    drop(stream);
    let mut phases = Vec::new();
    tokio::time::timeout(Duration::from_secs(4), async {
        loop {
            if let linguist::realtime::RealtimeSignal::RequestLifecycle { item } =
                signals.recv().await.unwrap()
            {
                phases.push(item.phase.clone());
                if item.phase == "failed" {
                    break;
                }
            }
        }
    })
    .await
    .unwrap();
    assert!(
        phases.iter().any(|p| p == "transferring"),
        "phases: {phases:?}"
    );
    assert!(
        !phases.iter().any(|p| p == "completed"),
        "phases: {phases:?}"
    );
    gateway.abort();
    upstream.abort();
}

/// Size of each large JSON fixture segment; five segments exceed 1 MiB in total.
const SLOW_JSON_SEGMENT_BYTES: usize = 256 * 1024;

/// Sends active or stalled SSE, or JSON bodies with a paced delivery schedule.
async fn mock_slow_response(Json(body): Json<Value>) -> Response {
    let scenario = body["test_scenario"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    if scenario == "headers" {
        tokio::time::sleep(Duration::from_secs(6)).await;
    }
    let json_body = matches!(scenario.as_str(), "json" | "large-json");
    let content_type = if json_body {
        "application/json"
    } else {
        "text/event-stream"
    };
    let stream = futures::stream::unfold((0_u8, scenario), |(index, scenario)| async move {
        if index > 6 {
            return None;
        }
        if index > 0 {
            let delay = match scenario.as_str() {
                "stalled" => Duration::from_secs(6),
                "large-json" => Duration::from_millis(40),
                _ => Duration::from_secs(1),
            };
            tokio::time::sleep(delay).await;
        }
        if scenario == "large-json" && (1..6).contains(&index) {
            let chunk = bytes::Bytes::from(vec![b'a' + index; SLOW_JSON_SEGMENT_BYTES]);
            return Some((Ok::<_, std::io::Error>(chunk), (index + 1, scenario)));
        }
        let chunk = if matches!(scenario.as_str(), "json" | "large-json") {
            if index == 0 {
                "{\"content\":\""
            } else if index == 6 {
                "\"}"
            } else {
                "x"
            }
        } else if index == 6 || (scenario == "stalled" && index == 1) {
            "data: [DONE]\n\n"
        } else {
            "data: {\"choices\":[{\"delta\":{\"content\":\"x\"}}]}\n\n"
        };
        Some((
            Ok::<_, std::io::Error>(bytes::Bytes::from_static(chunk.as_bytes())),
            (index + 1, scenario),
        ))
    });
    (
        StatusCode::OK,
        [(axum::http::header::CONTENT_TYPE, content_type)],
        Body::from_stream(stream),
    )
        .into_response()
}

#[tokio::test]
async fn streaming_timeout_tracks_inactivity_not_total_duration() {
    let app = Router::new().route("/primary/v1/chat/completions", post(mock_slow_response));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mock_url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let mut config = AppConfig::default();
    config.server.upstream_timeout_secs = 5;
    let engine = ScriptEngine::new(ScriptEngineConfig::default());
    let mut routes = e2e_routes(&engine);
    let (r_s, r_c) = compile_code(
        &engine,
        "r1",
        "export async function onRoute() { return { kind: 'selectRoute', target: { providerId: 'primary-prov', modelId: 'm-primary' } }; }",
        ScriptScope::Route,
    );
    routes[0].scripts = r_s;
    routes[0].compiled = r_c;
    let catalog = RuntimeCatalog::new(
        e2e_providers(&engine, &mock_url),
        e2e_projects(&engine),
        routes,
    );
    let gateway = spawn_gateway_with_config(catalog, config).await;
    let url = format!("{gateway}/model/coding/v1/chat/completions");
    let client = reqwest::Client::new();

    let run = |scenario: &'static str, stream: bool| {
        let client = &client;
        let url = &url;
        async move {
            let response = client
                .post(url)
                .bearer_auth("lin-proj-coding-secret")
                .json(&json!({
                    "model": "smart-coder",
                    "stream": stream,
                    "messages": [{"role": "user", "content": "hi"}],
                    "test_scenario": scenario
                }))
                .send()
                .await
                .unwrap();
            let status = response.status();
            (status, response.bytes().await)
        }
    };

    let (active, stalled, json, headers, large_json) = tokio::join!(
        run("active", true),
        run("stalled", true),
        run("json", false),
        run("headers", true),
        run("large-json", false),
    );
    assert_eq!(active.0, StatusCode::OK);
    let active = active
        .1
        .expect("active SSE must remain open beyond the total timeout");
    let active = String::from_utf8_lossy(&active);
    assert_eq!(active.matches("\"content\":\"x\"").count(), 6);
    assert!(active.contains("data: [DONE]"));
    assert_eq!(stalled.0, StatusCode::OK);
    assert!(stalled.1.is_err(), "stalled SSE must time out");
    // The gateway returns a 502 JSON response when a non-streaming body exceeds the deadline.
    assert_eq!(json.0, StatusCode::BAD_GATEWAY);
    let json = json
        .1
        .expect("gateway should return a non-streaming timeout error response");
    assert!(String::from_utf8_lossy(&json).contains("upstream_read_error"));
    assert_eq!(headers.0, StatusCode::BAD_GATEWAY);
    let headers = headers
        .1
        .expect("gateway should return a header timeout error response");
    assert!(String::from_utf8_lossy(&headers).contains("upstream_connection_error"));

    // Unlike script-host HTTP fetches, gateway JSON responses are not limited to 1 MiB.
    assert_eq!(large_json.0, StatusCode::OK);
    let body: Value = serde_json::from_slice(&large_json.1.unwrap()).unwrap();
    let content = body["content"].as_str().unwrap().as_bytes();
    assert_eq!(content.len(), 5 * SLOW_JSON_SEGMENT_BYTES);
    assert!(content.iter().enumerate().all(|(offset, byte)| {
        *byte == b'b' + u8::try_from(offset / SLOW_JSON_SEGMENT_BYTES).unwrap()
    }));
    assert_eq!(body["choices"][0]["message"]["content"], "sanitized");
}

#[tokio::test]
async fn endpoint_retries_are_bounded_and_start_over_for_each_request() {
    let (mock_url, mock_state) = spawn_mock_upstream().await;
    mock_state.primary_statuses.lock().unwrap().extend([
        StatusCode::TOO_MANY_REQUESTS,
        StatusCode::TOO_MANY_REQUESTS,
        StatusCode::TOO_MANY_REQUESTS,
        StatusCode::OK,
        StatusCode::BAD_REQUEST,
    ]);
    let engine = ScriptEngine::new(ScriptEngineConfig::default());
    let mut routes = e2e_routes(&engine);
    let (r_s, r_c) = compile_code(
        &engine,
        "r1",
        "export async function onRoute() { return { kind: 'selectRoute', target: { providerId: 'primary-prov', modelId: 'm-primary', maxAttempts: 2 }, fallbacks: [{ providerId: 'fallback-prov', modelId: 'm-fallback' }] }; }",
        ScriptScope::Route,
    );
    routes[0].scripts = r_s;
    routes[0].compiled = r_c;
    let mut providers = e2e_providers(&engine, &mock_url);
    for provider in &mut providers {
        let (p_s, p_c) = compile_code(
            &engine,
            "attempt",
            "export async function onPrepareAttempt(ctx) { return { kind: 'continue', request: { headers: { 'x-attempt': String(ctx.request.attempt) } } }; }",
            ScriptScope::Provider,
        );
        provider.scripts = p_s;
        provider.compiled = p_c;
    }
    let catalog = RuntimeCatalog::new(providers, e2e_projects(&engine), routes);
    let gw_url = spawn_gateway_with_catalog(catalog).await;
    let client = reqwest::Client::new();
    let coding = format!("{gw_url}/model/coding/v1/chat/completions");

    let first = post_chat(
        &client,
        coding.clone(),
        Some("lin-proj-coding-secret"),
        "smart-coder",
        false,
    )
    .await;
    assert_eq!(first.status(), StatusCode::OK);
    {
        let primaries = mock_state.primary_calls.lock().unwrap();
        let fallbacks = mock_state.fallback_calls.lock().unwrap();
        assert_eq!(primaries.len(), 2);
        assert_eq!(primaries[0].headers["x-attempt"], "1");
        assert_eq!(primaries[1].headers["x-attempt"], "2");
        assert_eq!(fallbacks.len(), 1);
        assert_eq!(fallbacks[0].headers["x-attempt"], "3");
        assert_eq!(fallbacks[0].body["reasoning_effort"], json!("high"));
    }

    let second = post_chat(
        &client,
        coding.clone(),
        Some("lin-proj-coding-secret"),
        "smart-coder",
        false,
    )
    .await;
    assert_eq!(second.status(), StatusCode::OK);
    assert_eq!(mock_state.primary_calls.lock().unwrap().len(), 4);
    assert_eq!(mock_state.fallback_calls.lock().unwrap().len(), 1);

    let third = post_chat(
        &client,
        coding,
        Some("lin-proj-coding-secret"),
        "smart-coder",
        false,
    )
    .await;
    assert_eq!(third.status(), StatusCode::BAD_REQUEST);
    assert_eq!(mock_state.primary_calls.lock().unwrap().len(), 5);
    assert_eq!(mock_state.fallback_calls.lock().unwrap().len(), 1);
}

/// Sends a chat request to `path` with an optional Bearer key and returns the HTTP response.
async fn post_chat(
    client: &reqwest::Client,
    url: String,
    key: Option<&str>,
    model: &str,
    stream: bool,
) -> reqwest::Response {
    let mut req = client.post(url).json(&json!({
        "model": model,
        "stream": stream,
        "messages": [{"role": "user", "content": "hi"}]
    }));
    if let Some(key) = key {
        req = req.bearer_auth(key);
    }
    req.send().await.unwrap()
}

/// Blocks the first fallback after it reaches the upstream, until the test swaps the catalog.
async fn spawn_billing_upstream() -> (String, Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>) {
    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let fallback = {
        let entered = Arc::clone(&entered);
        let release = Arc::clone(&release);
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        move |Json(body): Json<Value>| {
            let entered = Arc::clone(&entered);
            let release = Arc::clone(&release);
            let calls = Arc::clone(&calls);
            async move {
                if calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 0 {
                    entered.notify_one();
                    release.notified().await;
                }
                mock_chat_response(&body)
            }
        }
    };
    let app = Router::new()
        .route(
            "/primary/v1/chat/completions",
            post(|| async {
                (
                    StatusCode::TOO_MANY_REQUESTS,
                    Json(json!({"error":{"message":"mock failure"}})),
                )
            }),
        )
        .route("/fallback/v1/chat/completions", post(fallback));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}"), entered, release)
}

fn fallback_price(
    engine: &ScriptEngine,
    mock_url: &str,
    input: u32,
    output: u32,
) -> (Vec<ScriptItem>, CompiledScriptChain) {
    compile_code(
        engine,
        "m2-billing",
        &format!(
            "export const meta = {{ url: '{mock_url}/fallback', currencies: ['USD'] }};\n\
             export async function onBilling(b) {{\n\
               const spec = {{ currency: 'USD', tiers: [{{ minInputTokens: 0, inputPrice: '{input}', outputPrice: '{output}', cacheWriteMode: 'input' }}] }};\n\
               linguist.tierBilling(b, spec);\n\
             }}"
        ),
        ScriptScope::Model,
    )
}

/// Persists each attempt across a catalog swap without repricing an in-flight request.
#[sqlx::test(migrations = "./migrations", fixtures("gateway_billing_catalog"))]
#[ignore = "requires a disposable PostgreSQL server via DATABASE_URL"]
async fn gateway_prices_each_attempt_from_its_captured_price(pool: sqlx::PgPool) {
    let (mock_url, entered, release) = spawn_billing_upstream().await;
    let engine = ScriptEngine::new(ScriptEngineConfig::default());
    let mut providers = e2e_providers(&engine, &mock_url);
    let (m2_s, m2_c) = fallback_price(&engine, &mock_url, 2, 8);
    providers[0].id = "prv_11111111".to_string();
    providers[0].models[0].id = "mdl_11111111".to_string();
    providers[0].models[0].provider_id = providers[0].id.clone();
    providers[1].id = "prv_22222222".to_string();
    providers[1].models[0].id = "mdl_22222222".to_string();
    providers[1].models[0].provider_id = providers[1].id.clone();
    providers[1].models[0].scripts = m2_s;
    providers[1].models[0].compiled = m2_c;
    let mut project = e2e_projects(&engine).remove(1);
    project.id = "prj_11111111".to_string();
    project.call_models[0].id = "cml_11111111".to_string();
    project.call_models[0].project_id = project.id.clone();
    let (route_scripts, route_compiled) = compile_code(
        &engine,
        "billing-route",
        "export async function onRoute() {
            return {
                kind: 'selectRoute',
                target: { providerId: 'prv_11111111', modelId: 'mdl_11111111' },
                fallbacks: [{ providerId: 'prv_22222222', modelId: 'mdl_22222222' }],
            };
        }",
        ScriptScope::Route,
    );
    let route = RouteRuleConfig {
        id: "rte_11111111".to_string(),
        slug: "coding-smart".to_string(),
        name: "Coding Smart".to_string(),
        icon: "route".to_string(),
        model_type: None,
        route_config: None,
        enabled: true,
        position: 0,
        scripts: route_scripts,
        compiled: route_compiled,
    };
    let catalog = RuntimeCatalog::new(providers, vec![project], vec![route]).with_revision(1);
    let mut updated = catalog.clone().with_revision(2);
    let (scripts, compiled) = fallback_price(&engine, &mock_url, 4, 16);
    updated.providers[1].models[0].scripts = scripts;
    updated.providers[1].models[0].compiled = compiled;
    let active = Arc::new(ArcSwap::from_pointee(catalog));
    let cfg = AppConfig::default();
    let writer = LogWriterHandle::spawn(pool.clone(), cfg.database.clone(), 0, engine.clone());
    let state = AppState::new(
        cfg,
        Arc::clone(&active),
        MetricsCache::new(&MetricsConfig::default()),
        engine,
        Some(pool.clone()),
        Some(writer.clone()),
    )
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, web::build_router(state)).await;
    });
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let request = || {
        post_chat(
            &client,
            format!("http://{addr}/model/coding/v1/chat/completions"),
            Some("lin-proj-coding-secret"),
            "smart-coder",
            false,
        )
    };
    let swap = async {
        tokio::time::timeout(Duration::from_secs(5), entered.notified())
            .await
            .expect("first fallback must reach the upstream before the swap");
        active.store(Arc::new(updated));
        release.notify_one();
        request().await
    };
    let (old, new) = tokio::join!(request(), swap);
    assert_eq!(old.status(), StatusCode::OK);
    assert_eq!(new.status(), StatusCode::OK);
    writer.flush_and_shutdown(Duration::from_secs(10)).await;
    assert_billing_after_catalog_swap(&pool).await;
}

async fn assert_billing_after_catalog_swap(pool: &sqlx::PgPool) {
    // The first primary failure is enqueued before the first fallback reaches the gate.
    // Order by insertion, not by billed amount, to distinguish the two roots.
    type AttemptGroup = (Vec<i16>, Vec<String>, Vec<String>, Vec<String>);
    let groups: Vec<AttemptGroup> = sqlx::query_as(
        "SELECT array_agg(attempt_index ORDER BY attempt_index),
                array_agg(provider_id ORDER BY attempt_index),
                array_agg(COALESCE(billing_status, '') ORDER BY attempt_index),
                array_agg(COALESCE(billing_amount::text || ' ' || billing_currency, '') ORDER BY attempt_index)
         FROM request_logs GROUP BY parent_request_uid ORDER BY min(id)",
    )
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(groups.len(), 2);
    for ((indices, providers, statuses, amounts), priced) in
        groups.into_iter().zip(["0.000028 USD", "0.000056 USD"])
    {
        assert_eq!(indices, [1, 2]);
        assert_eq!(providers, ["prv_11111111", "prv_22222222"]);
        assert_eq!(statuses, ["unbilled_error", "priced"]);
        assert_eq!(amounts, ["", priced]);
    }
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn gateway_e2e_project_scoped_auth_fallback_snapshot_and_rewrite() {
    let (mock_url, mock_state) = spawn_mock_upstream().await;
    let gw_url = spawn_gateway(&mock_url).await;
    let client = reqwest::Client::new();
    let coding = format!("{gw_url}/model/coding/v1/chat/completions");

    // 1. Auth enforcement on `/model/{project_id}/v1/chat/completions`.
    let unauth = post_chat(&client, coding.clone(), None, "smart-coder", false).await;
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    let wrong = post_chat(&client, coding.clone(), Some("nope"), "smart-coder", false).await;
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);

    // A key from another project must not unlock this project's path.
    let cross = post_chat(
        &client,
        coding.clone(),
        Some("lin-proj-default-secret"),
        "smart-coder",
        false,
    )
    .await;
    assert_eq!(cross.status(), StatusCode::UNAUTHORIZED);

    // Unknown projects look exactly like bad keys (no project enumeration).
    let unknown = post_chat(
        &client,
        format!("{gw_url}/model/nonexistent/v1/chat/completions"),
        Some("lin-proj-coding-secret"),
        "smart-coder",
        false,
    )
    .await;
    assert_eq!(unknown.status(), StatusCode::UNAUTHORIZED);

    // 2. Streaming request:
    //    - Primary gets 429 (with reasoning_effort='xhigh' from Stage ④)
    //    - Fallback rolls back to Stage ③ snapshot (`reasoning_effort='high'`), receives Stage ⑤ header
    //    - Response SSE `model` is rewritten back to `smart-coder`.
    let sse_resp = post_chat(
        &client,
        coding.clone(),
        Some("lin-proj-coding-secret"),
        "smart-coder",
        true,
    )
    .await;
    assert_eq!(sse_resp.status(), StatusCode::OK);
    assert_eq!(sse_resp.headers()["x-accel-buffering"], "no");

    let mut stream = sse_resp.bytes_stream();
    let mut full_sse = String::new();
    while let Some(chunk) = stream.next().await {
        let bytes = chunk.unwrap();
        full_sse.push_str(&String::from_utf8_lossy(&bytes));
    }
    assert!(full_sse.contains("\"model\":\"smart-coder\""));
    assert!(!full_sse.contains("\"model\":\"m-fallback\""));
    assert!(full_sse.contains("filtered"));
    assert!(!full_sse.contains("Hello "));
    assert!(!full_sse.contains("Linguist!"));
    assert!(full_sse.contains("\"finish_reason\":\"stop\""));
    assert!(full_sse.contains("\"usage\":{"));
    assert!(full_sse.contains("data: [DONE]"));

    {
        let primaries = mock_state.primary_calls.lock().unwrap();
        assert_eq!(primaries.len(), 1);
        assert_eq!(primaries[0].body["reasoning_effort"], json!("xhigh"));
        assert_eq!(
            primaries[0].content_type_values,
            vec!["application/json".to_string()]
        );

        let fallbacks = mock_state.fallback_calls.lock().unwrap();
        assert_eq!(fallbacks.len(), 1);
        assert_eq!(fallbacks[0].body["reasoning_effort"], json!("high"));
        assert_eq!(fallbacks[0].body["model"], json!("m-fallback"));
        assert_eq!(
            fallbacks[0].content_type_values,
            vec!["application/json".to_string()]
        );
        assert_eq!(
            fallbacks[0].headers.get("x-prov-tag").map(String::as_str),
            Some("fallback-clean")
        );
        assert_eq!(
            fallbacks[0]
                .headers
                .get("authorization")
                .map(String::as_str),
            Some("Bearer sk-fallback")
        );
    }

    // 3. Same-name routing project `default`: only declared callModels are reachable.
    let passthrough = post_chat(
        &client,
        format!("{gw_url}/model/default/v1/chat/completions"),
        Some("lin-proj-default-secret"),
        "m-fallback",
        false,
    )
    .await;
    assert_eq!(passthrough.status(), StatusCode::OK);
    let passthrough_json: Value = passthrough.json().await.unwrap();
    assert_eq!(passthrough_json["model"], json!("m-fallback"));

    // A provider-scoped synchronous response transform executes only after the selected route
    // succeeds, and does not affect the non-selected fallback provider.
    mock_state
        .primary_statuses
        .lock()
        .unwrap()
        .push_back(StatusCode::OK);
    let transformed = post_chat(
        &client,
        coding.clone(),
        Some("lin-proj-coding-secret"),
        "smart-coder",
        false,
    )
    .await;
    assert_eq!(transformed.status(), StatusCode::OK);
    assert_eq!(transformed.headers()["x-response-hook"], "applied");
    let transformed_json: Value = transformed.json().await.unwrap();
    assert_eq!(
        transformed_json["choices"][0]["message"]["content"],
        json!("sanitized")
    );

    // 401 from primary triggers `onUpstreamError` -> `nextCandidate` fallback even though
    // 401 is not in the default `fallback_status_codes`.
    mock_state
        .primary_statuses
        .lock()
        .unwrap()
        .push_back(StatusCode::UNAUTHORIZED);
    let auth_fallback = post_chat(
        &client,
        coding.clone(),
        Some("lin-proj-coding-secret"),
        "smart-coder",
        false,
    )
    .await;
    assert_eq!(auth_fallback.status(), StatusCode::OK);
    let auth_fallback_json: Value = auth_fallback.json().await.unwrap();
    assert_eq!(auth_fallback_json["model"], json!("smart-coder"));
    assert_eq!(
        auth_fallback_json["choices"][0]["message"]["content"],
        json!("ok")
    );

    // An upstream model that exists but is not declared as a callModel must not be callable,
    // neither by bare id nor by `provider/model`.
    for undeclared in ["m-primary", "fallback-prov/m-fallback", "*"] {
        let resp = post_chat(
            &client,
            format!("{gw_url}/model/default/v1/chat/completions"),
            Some("lin-proj-default-secret"),
            undeclared,
            false,
        )
        .await;
        assert_eq!(resp.status(), StatusCode::NOT_FOUND, "{undeclared}");
    }

    // 4. `/models` lists exactly the project's declared callModels.
    let coding_models: Value = client
        .get(format!("{gw_url}/model/coding/v1/models"))
        .bearer_auth("lin-proj-coding-secret")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let coding_ids: Vec<&str> = coding_models["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["id"].as_str())
        .collect();
    assert_eq!(coding_ids, vec!["smart-coder"]);

    let default_models: Value = client
        .get(format!("{gw_url}/model/default/v1/models"))
        .bearer_auth("lin-proj-default-secret")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let default_ids: Vec<&str> = default_models["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["id"].as_str())
        .collect();
    assert_eq!(default_ids, vec!["m-fallback"]);

    let models_unauth = client
        .get(format!("{gw_url}/model/coding/v1/models"))
        .send()
        .await
        .unwrap();
    assert_eq!(models_unauth.status(), StatusCode::UNAUTHORIZED);

    // 5. Removed legacy endpoints answer 404 (even with valid keys and the old project header).
    for legacy in [
        "/v1/chat/completions",
        "/g/default/v1/chat/completions",
        "/p/fallback-prov/v1/chat/completions",
    ] {
        let resp = client
            .post(format!("{gw_url}{legacy}"))
            .bearer_auth("lin-proj-default-secret")
            .header("x-linguist-project", "default")
            .json(&json!({"model": "m-fallback", "messages": []}))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND, "{legacy}");
        let body: Value = resp.json().await.unwrap();
        assert!(
            body["error"]["message"]
                .as_str()
                .unwrap()
                .contains("/model/{project_id}/v1"),
            "{legacy}"
        );
    }
    let legacy_models = client
        .get(format!("{gw_url}/v1/models"))
        .bearer_auth("lin-proj-default-secret")
        .send()
        .await
        .unwrap();
    assert_eq!(legacy_models.status(), StatusCode::NOT_FOUND);

    // 6. Health check `/healthz` and built-in read-only icon fallback `/icons/*`
    let health = client
        .get(format!("{gw_url}/healthz"))
        .send()
        .await
        .unwrap();
    assert_eq!(health.status(), StatusCode::OK);

    let builtin_icon = client
        .get(format!("{gw_url}/icons/deepseek-color.svg"))
        .send()
        .await
        .unwrap();
    assert_eq!(builtin_icon.status(), StatusCode::OK);
    let icon_body = builtin_icon.text().await.unwrap();
    assert!(icon_body.contains("<svg"));

    let openai_icon = client
        .get(format!("{gw_url}/icons/openai.svg"))
        .send()
        .await
        .unwrap();
    assert_eq!(openai_icon.status(), StatusCode::OK);
    let openai_body = openai_icon.text().await.unwrap();
    assert!(openai_body.contains("currentColor"));
    assert!(openai_body.contains("<path"));

    let doubao_icon = client
        .get(format!("{gw_url}/icons/doubao-color.svg"))
        .send()
        .await
        .unwrap();
    assert_eq!(doubao_icon.status(), StatusCode::OK);
    assert!(doubao_icon.text().await.unwrap().contains("Doubao"));

    let monochrome_icon = client
        .get(format!("{gw_url}/icons/lobehub.svg"))
        .send()
        .await
        .unwrap();
    assert_eq!(monochrome_icon.status(), StatusCode::OK);

    let missing_icon = client
        .get(format!("{gw_url}/icons/nonexistent-custom.svg"))
        .send()
        .await
        .unwrap();
    assert_eq!(missing_icon.status(), StatusCode::NOT_FOUND);
}
