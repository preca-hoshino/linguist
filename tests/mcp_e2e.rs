//! API MCP (Streamable HTTP, temporary token auth, Code Mode `search`/`execute`,
//! Boa sandbox limits, and admin info/rotation) E2E tests.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use arc_swap::ArcSwap;
use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use serde_json::{Value, json};
use tower::ServiceExt;

use linguist::auth::oidc::OidcClient;
use linguist::catalog::RuntimeCatalog;
use linguist::config::{
    AppConfig, McpConfig, MetricsConfig, ScriptEngineConfig, ValidatedOidcConfig,
};
use linguist::mcp::McpRuntime;
use linguist::metrics_cache::MetricsCache;
use linguist::script_engine::ScriptEngine;
use linguist::state::AppState;
use linguist::web;

const TEST_TOKEN: &str = "lmcp_test_token_0123456789abcdef0123456789";

fn dummy_oidc() -> OidcClient {
    OidcClient::new(ValidatedOidcConfig {
        issuer: "https://idp.example.test/oidc".into(),
        client_id: "linguist-test".into(),
        client_secret: "secret".into(),
        redirect_uri: "http://127.0.0.1:9527/auth/callback".into(),
        admin_sub: "admin-sub".into(),
        secure_cookies: false,
    })
    .unwrap()
}

fn build_mcp_router(mcp_cfg: McpConfig) -> Router {
    let cfg = AppConfig {
        mcp: mcp_cfg.clone(),
        ..AppConfig::default()
    };
    let base_state = AppState::new(
        cfg,
        Arc::new(ArcSwap::from_pointee(RuntimeCatalog::new(
            vec![],
            vec![],
            vec![],
        ))),
        MetricsCache::new(&MetricsConfig::default()),
        ScriptEngine::new(ScriptEngineConfig::default()),
        None,
        None,
    )
    .unwrap()
    .with_oidc(dummy_oidc());

    let runtime = McpRuntime::new_for_test(
        mcp_cfg,
        TEST_TOKEN.to_string(),
        &base_state,
        &tokio::runtime::Handle::current(),
    );
    let state = base_state.with_mcp(Some(Arc::new(runtime)));
    web::build_router(state)
}

async fn post_mcp(
    app: &Router,
    uri: &str,
    bearer: Option<&str>,
    body: Value,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(tok) = bearer {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {tok}"));
    }
    let resp = app
        .clone()
        .oneshot(builder.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let val = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    };
    (status, val)
}

#[tokio::test]
async fn mcp_temp_token_auth_and_cors_preflight() {
    let app = build_mcp_router(McpConfig::default());

    let (status, body) = post_mcp(
        &app,
        "/mcp",
        None,
        json!({"jsonrpc":"2.0","id":1,"method":"ping"}),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["error"], "unauthorized");

    let (status, _) = post_mcp(
        &app,
        "/mcp?token=wrong_token",
        None,
        json!({"jsonrpc":"2.0","id":1,"method":"ping"}),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, body) = post_mcp(
        &app,
        &format!("/mcp?token={TEST_TOKEN}"),
        None,
        json!({"jsonrpc":"2.0","id":1,"method":"ping"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["result"], json!({}));

    let (status, body) = post_mcp(
        &app,
        "/mcp",
        Some(TEST_TOKEN),
        json!({"jsonrpc":"2.0","id":2,"method":"ping"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["id"], 2);

    let preflight = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::OPTIONS)
                .uri("/mcp")
                .header(header::ORIGIN, "http://localhost:5173")
                .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(preflight.status(), StatusCode::OK);

    let admin_unauth = app
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/mcp/info")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(admin_unauth.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn mcp_protocol_initialize_tools_and_resources() {
    let app = build_mcp_router(McpConfig::default());

    let (status, init) = post_mcp(
        &app,
        "/mcp",
        Some(TEST_TOKEN),
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2025-03-26" }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(init["result"]["serverInfo"]["name"], "linguist-api-mcp");
    let instructions = init["result"]["instructions"].as_str().unwrap();
    assert!(instructions.contains("do not search first"));
    assert!(instructions.contains("{ok,data}"));

    let (status, _) = post_mcp(
        &app,
        "/mcp",
        Some(TEST_TOKEN),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);

    let (status, tools) = post_mcp(
        &app,
        "/mcp",
        Some(TEST_TOKEN),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let tool_names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(tool_names, vec!["search", "execute"]);

    // PR 0 legacy contract fixture: preserve the actual tool schemas, transport versions,
    // and resource names before any future compact-profile or task-operation changes.
    let frozen: Value =
        serde_json::from_str(include_str!("../scripts/bench/mcp/legacy-contract.json")).unwrap();
    assert_eq!(frozen["schemaVersion"], 1);
    assert_eq!(frozen["endpoint"], "POST /mcp");
    assert_eq!(frozen["serverName"], "linguist-api-mcp");
    assert_eq!(tool_names, vec!["search", "execute"]);
    assert_eq!(
        frozen["tools"].as_object().unwrap().len(),
        tool_names.len(),
        "all listed tools must exist in the frozen contract"
    );
    for tool in tools["result"]["tools"].as_array().unwrap() {
        let expected = &frozen["tools"][tool["name"].as_str().unwrap()];
        let schema = &tool["inputSchema"];
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["properties"]["code"]["type"], "string");
        for (property, property_type) in expected["propertyTypes"].as_object().unwrap() {
            assert_eq!(schema["properties"][property]["type"], *property_type);
        }
        if tool["name"] == "search" {
            assert_eq!(schema["properties"]["q"]["type"], "string");
            assert_eq!(schema["properties"]["detail"]["type"], "boolean");
            assert_eq!(schema["properties"]["limit"]["type"], "integer");
            assert_eq!(schema["anyOf"][0]["required"], json!(["q"]));
            assert_eq!(schema["anyOf"][1]["required"], json!(["code"]));
        } else {
            for (property, property_type) in [
                ("op", "string"),
                ("args", "object"),
                ("view", "string"),
                ("fields", "array"),
            ] {
                assert_eq!(schema["properties"][property]["type"], property_type);
            }
            assert_eq!(schema["anyOf"][0]["required"], json!(["op"]));
            assert_eq!(schema["anyOf"][1]["required"], json!(["code"]));
        }
        assert_eq!(
            schema["additionalProperties"],
            expected["additionalProperties"]
        );
        for hint in [
            "readOnlyHint",
            "destructiveHint",
            "idempotentHint",
            "openWorldHint",
        ] {
            let expected_value = expected[hint].as_bool().unwrap();
            assert_eq!(
                tool["annotations"][hint], expected_value,
                "{}:{hint}",
                tool["name"]
            );
        }
    }
    for protocol_version in frozen["protocolVersions"].as_array().unwrap() {
        let (_, negotiated) = post_mcp(
            &app,
            "/mcp",
            Some(TEST_TOKEN),
            json!({
                "jsonrpc": "2.0",
                "id": 20,
                "method": "initialize",
                "params": { "protocolVersion": protocol_version }
            }),
        )
        .await;
        assert_eq!(
            negotiated["result"]["protocolVersion"],
            protocol_version.as_str().unwrap()
        );
    }
    let (_, resources) = post_mcp(
        &app,
        "/mcp",
        Some(TEST_TOKEN),
        json!({"jsonrpc":"2.0","id":21,"method":"resources/list"}),
    )
    .await;
    for (uri, mime) in frozen["resourceMimeTypes"].as_object().unwrap() {
        assert!(
            resources["result"]["resources"]
                .as_array()
                .unwrap()
                .iter()
                .any(|resource| resource["uri"] == *uri && resource["mimeType"] == *mime),
            "missing legacy resource {uri}"
        );
    }

    let (status, res_read) = post_mcp(
        &app,
        "/mcp",
        Some(TEST_TOKEN),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "resources/read",
            "params": { "uri": "linguist://contract/linguist.d.ts" }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let dts_text = res_read["result"]["contents"][0]["text"].as_str().unwrap();
    assert!(dts_text.contains("interface IngressContext"));

    let get_resp = app
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/mcp")
                .header(header::AUTHORIZATION, format!("Bearer {TEST_TOKEN}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(get_resp.status(), StatusCode::METHOD_NOT_ALLOWED);
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn mcp_search_and_execute_codemode_and_guardrails() {
    let app = build_mcp_router(McpConfig {
        max_api_calls: 2,
        loop_iteration_limit: 5_000,
        ..McpConfig::default()
    });

    // 1. search() with TypeScript annotation stripping
    let (status, search_resp) = post_mcp(
        &app,
        "/mcp",
        Some(TEST_TOKEN),
        json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": {
                "name": "search",
                "arguments": {
                    "code": "async (): Promise<string[]> => Object.keys(spec.paths).filter((p: string) => p.includes('/catalog/providers'))"
                }
            }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(search_resp["result"]["isError"], false);
    let search_text = search_resp["result"]["content"][0]["text"]
        .as_str()
        .unwrap();
    let search_envelope: Value = serde_json::from_str(search_text).unwrap();
    assert_eq!(search_envelope["ok"], true);
    assert!(
        search_envelope["data"]
            .to_string()
            .contains("/api/v1/catalog/providers")
    );
    assert_eq!(search_resp["result"]["structuredContent"], search_envelope);

    // 2. execute() chaining /healthz + /api/v1/catalog/scripts/validate + console.log
    let (status, exec_resp) = post_mcp(
        &app,
        "/mcp",
        Some(TEST_TOKEN),
        json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": {
                "name": "execute",
                "arguments": {
                    "code": r#"
                        async () => {
                            const h = await linguist.request({ method: "GET", path: "/healthz" });
                            const v = await linguist.request({
                                method: "POST",
                                path: "/api/v1/catalog/scripts/validate",
                                body: {
                                    scope: "project",
                                    scripts: [{
                                        id: "scr_00000001",
                                        slug: "demo",
                                        name: "Demo",
                                        enabled: true,
                                        code: "export const tags = ['mcp']; export async function onIngress() { return { kind: 'continue' }; }"
                                    }]
                                }
                            });
                            console.log("validated", v.ok);
                            return { health: h.status, valid: v.ok, tags: v.tags };
                        }
                    "#
                }
            }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(exec_resp["result"]["isError"], false);
    let exec_text = exec_resp["result"]["content"][0]["text"].as_str().unwrap();
    let parsed: Value = serde_json::from_str(exec_text).unwrap();
    assert_eq!(parsed["ok"], true);
    assert_eq!(parsed["data"]["result"]["health"], "ok");
    assert_eq!(parsed["data"]["result"]["valid"], true);
    assert_eq!(parsed["data"]["logs"][0], "validated true");
    assert_eq!(exec_resp["result"]["structuredContent"], parsed);

    // 3. Exceeding max_api_calls (limit = 2)
    let (_, limit_resp) = post_mcp(
        &app,
        "/mcp",
        Some(TEST_TOKEN),
        json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "tools/call",
            "params": {
                "name": "execute",
                "arguments": {
                    "code": r#"
                        async () => {
                            await linguist.request({ method: "GET", path: "/healthz" });
                            await linguist.request({ method: "GET", path: "/healthz" });
                            await linguist.request({ method: "GET", path: "/healthz" });
                        }
                    "#
                }
            }
        }),
    )
    .await;
    assert_eq!(limit_resp["result"]["isError"], true);
    assert!(
        limit_resp["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("api_call_limit_exceeded")
    );

    // 4. Infinite loop trapped by loop_iteration_limit
    let (_, loop_resp) = post_mcp(
        &app,
        "/mcp",
        Some(TEST_TOKEN),
        json!({
            "jsonrpc": "2.0",
            "id": 13,
            "method": "tools/call",
            "params": {
                "name": "execute",
                "arguments": { "code": "() => { while (true) {} }" }
            }
        }),
    )
    .await;
    assert_eq!(loop_resp["result"]["isError"], true);

    // 5. Exact user reproducer: stats/overview with optional chaining and nullish coalescing
    let (status, overview_resp) = post_mcp(
        &app,
        "/mcp",
        Some(TEST_TOKEN),
        json!({
            "jsonrpc": "2.0",
            "id": 14,
            "method": "tools/call",
            "params": {
                "name": "execute",
                "arguments": {
                    "code": "async () => {\n  const r = await linguist.request({ method: \"GET\", path: \"/api/v1/stats/overview\", throwOnError: false });\n  return { ok: r?.ok ?? true, status: r?.status, hasDays: Array.isArray(r?.days) ? r.days.length : null, keys: Object.keys(r ?? {}) };\n}"
                }
            }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(overview_resp["result"]["isError"], false);
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn mcp_legacy_config_allows_catalog_mutations_and_typed_reads() {
    let config = toml::from_str::<McpConfig>("read_only = true").unwrap();
    let app = build_mcp_router(config);

    let (_, resp) = post_mcp(
        &app,
        "/mcp",
        Some(TEST_TOKEN),
        json!({
            "jsonrpc": "2.0",
            "id": 20,
            "method": "tools/call",
            "params": {
                "name": "execute",
                "arguments": {
                    "code": r#"
                        async () => {
                            return await linguist.request({
                                method: "POST",
                                path: "/api/v1/catalog/providers",
                                body: { slug: "test", name: "Test" },
                                throwOnError: false
                            });
                        }
                    "#
                }
            }
        }),
    )
    .await;
    assert_eq!(resp["result"]["isError"], false);
    let parsed: Value =
        serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(parsed["ok"], true);
    assert_eq!(parsed["data"]["ok"], false);
    // The request reaches the write service, but this fixture has no database.
    assert_eq!(parsed["data"]["status"], 503);
    assert_eq!(parsed["data"]["error"]["error"], "catalog_unavailable");

    let (_, spec_search) = post_mcp(
        &app,
        "/mcp",
        Some(TEST_TOKEN),
        json!({"jsonrpc":"2.0","id":31,"method":"tools/call","params":{"name":"search","arguments":{"code":"async () => Object.entries(spec.paths).flatMap(([path, operations]) => Object.entries(operations).map(([method, operation]) => ({ method, path, operationId: operation.operationId })))"}}}),
    ).await;
    assert_eq!(spec_search["result"]["isError"], false);
    let searched: Value = serde_json::from_str(
        spec_search["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    let advertised = searched["data"].as_array().unwrap();
    assert!(
        advertised.iter().any(|route| {
            route["method"] == "get" && route["path"] == "/api/v1/catalog/providers"
        })
    );
    assert!(advertised.iter().any(|route| {
        route["method"] == "post" && route["path"] == "/api/v1/catalog/providers"
    }));
    assert!(advertised.iter().any(|route| {
        route["method"] == "post" && route["path"] == "/api/v1/catalog/scripts/validate"
    }));

    let (_, summary_resource) = post_mcp(
        &app,
        "/mcp",
        Some(TEST_TOKEN),
        json!({"jsonrpc":"2.0","id":32,"method":"resources/read","params":{"uri":"linguist://openapi/summary"}}),
    ).await;
    let summary: Value = serde_json::from_str(
        summary_resource["result"]["contents"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert!(
        summary["operations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|route| route["method"] == "POST" && route["path"] == "/api/v1/catalog/providers")
    );

    let (_, direct) = post_mcp(
        &app,
        "/mcp",
        Some(TEST_TOKEN),
        json!({"jsonrpc":"2.0","id":21,"method":"tools/call","params":{"name":"execute","arguments":{"op":"system.health"}}}),
    ).await;
    assert_eq!(direct["result"]["isError"], false);
    assert_eq!(direct["result"]["structuredContent"]["ok"], true);
    assert_eq!(
        direct["result"]["structuredContent"]["data"]["status"],
        "ok"
    );
    assert_eq!(
        direct["result"]["structuredContent"]["data"]["database"],
        "disabled"
    );

    let (_, recent) = post_mcp(
        &app,
        "/mcp",
        Some(TEST_TOKEN),
        json!({"jsonrpc":"2.0","id":22,"method":"tools/call","params":{"name":"execute","arguments":{"op":"logs.recent","args":{"page":2,"limit":2}}}}),
    ).await;
    assert_eq!(
        recent["result"]["isError"], false,
        "recent operation result: {recent}"
    );
    assert_eq!(recent["result"]["structuredContent"]["data"]["page"], 2);
    assert_eq!(recent["result"]["structuredContent"]["data"]["pageSize"], 2);
    assert_eq!(
        recent["result"]["structuredContent"]["data"]["items"],
        json!([])
    );

    let (_, invalid_status) = post_mcp(
        &app,
        "/mcp",
        Some(TEST_TOKEN),
        json!({"jsonrpc":"2.0","id":23,"method":"tools/call","params":{"name":"execute","arguments":{"op":"logs.recent","args":{"status":"erro"}}}}),
    ).await;
    assert_eq!(invalid_status["result"]["isError"], true);
    assert_eq!(
        invalid_status["result"]["structuredContent"]["error"]["code"],
        "invalid_operation"
    );

    let (_, unavailable_billing) = post_mcp(
        &app,
        "/mcp",
        Some(TEST_TOKEN),
        json!({"jsonrpc":"2.0","id":24,"method":"tools/call","params":{"name":"execute","arguments":{"op":"billing.attempts","args":{"requestUid":"00000000-0000-0000-0000-000000000001"}}}}),
    ).await;
    assert_eq!(unavailable_billing["result"]["isError"], true);
    assert_eq!(
        unavailable_billing["result"]["structuredContent"]["error"]["code"],
        "billing_unavailable"
    );
    assert_eq!(
        unavailable_billing["result"]["structuredContent"]["error"]["retryable"],
        true
    );
    assert!(
        unavailable_billing["result"]["structuredContent"]["error"]["message"]
            .as_str()
            .unwrap()
            .contains("could not be completed")
    );

    let (_, invalid_fields) = post_mcp(
        &app,
        "/mcp",
        Some(TEST_TOKEN),
        json!({"jsonrpc":"2.0","id":25,"method":"tools/call","params":{"name":"execute","arguments":{"op":"system.health","fields":["databasePassword"]}}}),
    ).await;
    assert_eq!(invalid_fields["result"]["isError"], true);
    assert_eq!(
        invalid_fields["result"]["structuredContent"]["error"]["code"],
        "invalid_operation"
    );
    assert!(
        invalid_fields["result"]["structuredContent"]["error"]["hint"]
            .as_str()
            .is_some()
    );

    let (_, discovered) = post_mcp(
        &app,
        "/mcp",
        Some(TEST_TOKEN),
        json!({"jsonrpc":"2.0","id":26,"method":"tools/call","params":{"name":"search","arguments":{"q":"system.health","detail":true}}}),
    ).await;
    assert_eq!(
        discovered["result"]["structuredContent"]["data"]["operations"][0]["op"],
        "system.health"
    );

    let (_, cjk_discovered) = post_mcp(
        &app,
        "/mcp",
        Some(TEST_TOKEN),
        json!({"jsonrpc":"2.0","id":27,"method":"tools/call","params":{"name":"search","arguments":{"q":"最近请求日志"}}}),
    ).await;
    assert_eq!(
        cjk_discovered["result"]["structuredContent"]["data"]["operations"][0]["op"],
        "logs.recent"
    );

    let (_, no_match) = post_mcp(
        &app,
        "/mcp",
        Some(TEST_TOKEN),
        json!({"jsonrpc":"2.0","id":28,"method":"tools/call","params":{"name":"search","arguments":{"q":"utterly-unknown-task"}}}),
    ).await;
    assert_eq!(
        no_match["result"]["structuredContent"]["data"]["operations"],
        json!([])
    );
    assert!(
        no_match["result"]["structuredContent"]["data"]["suggestions"]
            .as_array()
            .is_some_and(|items| !items.is_empty())
    );

    let (_, empty_resolve) = post_mcp(
        &app,
        "/mcp",
        Some(TEST_TOKEN),
        json!({"jsonrpc":"2.0","id":29,"method":"tools/call","params":{"name":"execute","arguments":{"op":"catalog.resolve","args":{"id":"missing"}}}}),
    ).await;
    assert_eq!(empty_resolve["result"]["isError"], false);
    assert_eq!(
        empty_resolve["result"]["structuredContent"]["data"]["items"],
        json!([])
    );

    let (_, tools) = post_mcp(
        &app,
        "/mcp",
        Some(TEST_TOKEN),
        json!({"jsonrpc":"2.0","id":30,"method":"tools/list"}),
    )
    .await;
    let execute_tool = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "execute")
        .unwrap();
    assert_eq!(execute_tool["annotations"]["readOnlyHint"], false);
    assert_eq!(execute_tool["annotations"]["destructiveHint"], true);
}

#[tokio::test]
async fn mcp_catalog_discovery_and_failure_receipts() {
    let app = build_mcp_router(McpConfig::default());
    let (_, search) = post_mcp(
        &app,
        "/mcp",
        Some(TEST_TOKEN),
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"search","arguments":{"q":"updateProviderModels","detail":true}}}),
    ).await;
    let operation = &search["result"]["structuredContent"]["data"]["operations"][0];
    assert_eq!(operation["op"], "updateProviderModels");
    assert_eq!(operation["method"], "PUT");
    assert_eq!(
        operation["bodySchema"]["properties"]["scripts"]["type"],
        "array"
    );

    let (_, direct) = post_mcp(
        &app,
        "/mcp",
        Some(TEST_TOKEN),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"execute","arguments":{"op":"updateProviderModels","args":{"body":{"id":"mdl_01234567","providerId":"prv_01234567","slug":"test","name":"Test","scripts":[]}}}}}),
    ).await;
    let error = &direct["result"]["structuredContent"]["error"];
    assert_eq!(error["status"], 503);
    assert_eq!(error["body"]["error"], "catalog_unavailable");

    let (_, code) = post_mcp(
        &app,
        "/mcp",
        Some(TEST_TOKEN),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"execute","arguments":{"code":r"async () => {
            await linguist.request({method: 'GET', path: '/healthz'});
            await linguist.request({method: 'POST', path: '/api/v1/catalog/scripts/validate', body: {
                scope: 'model', scripts: [{id: '', slug: 'test', name: 'Test', enabled: true, code: 123}]
            }});
        }"}}}),
    ).await;
    assert_eq!(code["result"]["isError"], true);
    let items = &code["result"]["structuredContent"]["receipts"]["items"];
    assert_eq!(items[0]["outcome"], "succeeded");
    assert_eq!(items[1]["status"], 400);
    assert_eq!(items[1]["error"]["error"], "invalid_payload");
    assert!(
        items[1]["error"]["message"]
            .as_str()
            .unwrap()
            .contains("scripts[0].code")
    );
}
