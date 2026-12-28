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

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn mcp_gateway_key_pool_rotation_kv_cooldown_and_lifecycle_hooks() {
    use axum::response::IntoResponse;
    use futures::StreamExt;
    use linguist::models::{
        McpEndpointBindingConfig, McpEndpointConfig, McpServerConfig, McpTransportType, ScriptItem,
        ScriptOwner, ScriptOwnerEntity,
    };
    use linguist::realtime::RealtimeSignal;
    use linguist::script_engine::compiler::ScriptScope;
    use std::time::Duration;
    use tokio::sync::Notify;

    let seen_auth = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let seen_auth_srv = Arc::clone(&seen_auth);
    let finish_stream = Arc::new(Notify::new());
    let finish_stream_srv = Arc::clone(&finish_stream);

    let mock_upstream = Router::new().route(
        "/mcp",
        axum::routing::post(move |hdrs: axum::http::HeaderMap, body: String| {
            let seen = Arc::clone(&seen_auth_srv);
            let finish_stream = Arc::clone(&finish_stream_srv);
            async move {
                let auth = hdrs
                    .get(axum::http::header::AUTHORIZATION)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                let auth_count = hdrs
                    .get_all(axum::http::header::AUTHORIZATION)
                    .iter()
                    .count();
                assert_eq!(auth_count, 1, "Authorization header must not be duplicated");
                seen.lock().unwrap().push(auth.clone());

                let req: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                let id = req.get("id").cloned().unwrap_or(json!(1));
                if auth == "Bearer pool-secret-1" {
                    return (
                        StatusCode::TOO_MANY_REQUESTS,
                        axum::Json(json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": { "code": -32029, "message": "rate limited key 1" }
                        })),
                    )
                        .into_response();
                }
                let result = json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "ok": true, "usedAuth": auth }
                });
                if id != json!(7) {
                    return axum::Json(result).into_response();
                }
                let stream =
                    futures::stream::iter([Ok::<_, std::io::Error>(bytes::Bytes::from_static(
                        b"data: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\"}\n\n",
                    ))])
                    .chain(futures::stream::once(async move {
                        finish_stream.notified().await;
                        Ok(bytes::Bytes::from(format!("data: {result}\n\n")))
                    }));
                (
                    [(header::CONTENT_TYPE, "text/event-stream")],
                    Body::from_stream(stream),
                )
                    .into_response()
            }
        }),
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, mock_upstream).await;
    });

    let engine = ScriptEngine::new(ScriptEngineConfig::default());
    let server_script = r#"
        export async function onMcpPrepareAttempt(ctx) {
            const slots = ctx.server.credentialSlots.filter(
                (s) => s.enabled && !linguist.kv.get("cooldown:" + s.id)
            );
            const chosen = slots[0];
            if (!chosen) return { kind: "continue" };
            return {
                kind: "patchRequest",
                patch: { credentialSlot: chosen.id },
                statePatch: { selectedSlot: chosen.id }
            };
        }
        export async function onMcpUpstreamError(ctx) {
            const slot = typeof ctx.state.selectedSlot === "string" ? ctx.state.selectedSlot : null;
            if (slot && ctx.error.statusCode === 429) {
                linguist.kv.set("cooldown:" + slot, true, 60);
                return { kind: "retryAttempt", statePatch: { failedSlot: slot } };
            }
            return { kind: "continue" };
        }
        export function onMcpResponse(ctx) {
            const orig = ctx.originalJson;
            return {
                kind: "replaceJson",
                body: {
                    ...orig,
                    result: {
                        ...(orig.result || {}),
                        selectedSlot: ctx.state.selectedSlot || null,
                        failedSlot: ctx.state.failedSlot || null
                    }
                }
            };
        }
    "#;
    let mut compiled = engine
        .compile_chain(
            &[ScriptItem {
                id: "scr_pool0001".into(),
                slug: "pool.ts".into(),
                name: "Key Pool Hook".into(),
                enabled: true,
                code: server_script.into(),
                ..ScriptItem::default()
            }],
            ScriptScope::McpServer,
        )
        .unwrap();
    let owner = ScriptOwner {
        kind: "mcpServer".into(),
        entity: ScriptOwnerEntity {
            id: "msv_pool0001".into(),
            slug: "pool-srv".into(),
            name: "Pool Server".into(),
            icon: "mcp".into(),
        },
        parent: None,
    };
    for u in &mut compiled.units {
        u.owner = Some(owner.clone());
    }

    let server = McpServerConfig {
        id: "msv_pool0001".into(),
        slug: "pool-srv".into(),
        name: "Pool Server".into(),
        icon: "mcp".into(),
        enabled: true,
        is_system: false,
        transport_type: McpTransportType::StreamableHttp,
        transport_config: json!({ "url": format!("http://{addr}/mcp") }),
        credentials: json!({
            "authType": "pool",
            "headerName": "Authorization",
            "valuePrefix": "Bearer ",
            "slots": [
                { "id": "k1", "secret": "pool-secret-1", "enabled": true },
                { "id": "k2", "secret": "pool-secret-2", "enabled": true }
            ]
        }),
        health_enabled: true,
        health_mode: "ping".to_string(),
        health_tool_name: None,
        health_tool_args: None,
        scripts: vec![],
        compiled,
        tool_overrides: vec![],
    };

    let endpoint = McpEndpointConfig {
        id: "mep_pool0001".into(),
        slug: "pool-ep".into(),
        name: "Pool Endpoint".into(),
        icon: "webhook".into(),
        enabled: true,
        is_system: false,
        api_key: "lmcp_ep_key".into(),
        previous_api_key: None,
        previous_api_key_expires_at: None,
        allow_query_token: false,
        bindings: vec![McpEndpointBindingConfig {
            id: "meb_pool0001".into(),
            endpoint_id: "mep_pool0001".into(),
            mcp_server_id: "msv_pool0001".into(),
            fallback_server_id: None,
            position: 0,
            enabled: true,
            namespace_prefix: String::new(),
            allow_tools: None,
            deny_tools: vec![],
            read_only_only: false,
        }],
        scripts: vec![],
        compiled: linguist::models::CompiledScriptChain::default(),
    };

    let catalog =
        RuntimeCatalog::new(vec![], vec![], vec![]).with_mcp(vec![server], vec![endpoint], vec![]);
    let cfg = AppConfig::default();
    let base_state = AppState::new(
        cfg,
        Arc::new(ArcSwap::from_pointee(catalog)),
        MetricsCache::new(&MetricsConfig::default()),
        engine,
        None,
        None,
    )
    .unwrap()
    .with_oidc(dummy_oidc());
    let realtime = Arc::clone(&base_state.realtime);
    let mut lifecycle = realtime.subscribe();
    let app = web::build_router(base_state);
    let streaming_app = app.clone();
    let call = tokio::spawn(async move {
        post_mcp(
            &streaming_app,
            "/mcp/pool-ep",
            Some("lmcp_ep_key"),
            json!({
                "jsonrpc": "2.0",
                "id": 7,
                "method": "tools/call",
                "params": { "name": "search", "arguments": {} }
            }),
        )
        .await
    });
    let (phases, transferring) = tokio::time::timeout(Duration::from_secs(10), async {
        let mut phases = Vec::new();
        loop {
            if let RealtimeSignal::McpRequestLifecycle { item } = lifecycle.recv().await.unwrap() {
                phases.push(item.phase.clone());
                if item.phase == "transferring" {
                    break (phases, item);
                }
            }
        }
    })
    .await
    .expect("the first SSE event must be visible before the stream finishes");
    assert_eq!(
        phases,
        [
            "received",
            "sending",
            "waiting",
            "sending",
            "waiting",
            "transferring"
        ]
    );
    assert_eq!(transferring.attempt_index, 2);
    assert!(transferring.is_stream);
    assert!(!call.is_finished());
    finish_stream.notify_one();
    let (status, resp1) = tokio::time::timeout(Duration::from_secs(10), call)
        .await
        .unwrap()
        .unwrap();
    let snapshot = realtime.mcp_request_snapshot();
    assert_eq!(snapshot.len(), 1);
    assert_eq!(snapshot[0].request_uid, transferring.request_uid);
    assert_eq!(snapshot[0].attempt_uid, transferring.attempt_uid);
    assert_eq!(snapshot[0].phase, "completed");
    assert!(snapshot[0].version > transferring.version);
    assert_eq!(status, StatusCode::OK);
    assert_eq!(resp1["result"]["ok"], true);
    assert_eq!(resp1["result"]["usedAuth"], "Bearer pool-secret-2");
    assert_eq!(resp1["result"]["selectedSlot"], "k2");
    assert_eq!(resp1["result"]["failedSlot"], "k1");

    let (status2, resp2) = post_mcp(
        &app,
        "/mcp/pool-ep",
        Some("lmcp_ep_key"),
        json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "tools/call",
            "params": { "name": "search", "arguments": {} }
        }),
    )
    .await;
    assert_eq!(status2, StatusCode::OK);
    assert_eq!(resp2["result"]["usedAuth"], "Bearer pool-secret-2");

    let recorded = seen_auth.lock().unwrap().clone();
    assert_eq!(
        recorded,
        vec![
            "Bearer pool-secret-1",
            "Bearer pool-secret-2",
            "Bearer pool-secret-2"
        ]
    );
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn mcp_route_script_bindings_list_tools_and_dynamic_route_work_end_to_end() {
    use axum::routing::post;
    use tokio::net::TcpListener;

    fn mock_srv(label: &'static str, body: &Value) -> axum::Json<Value> {
        let method = body.get("method").and_then(Value::as_str).unwrap_or("");
        if method == "tools/list" {
            return axum::Json(json!({
                "jsonrpc": "2.0",
                "id": body.get("id").cloned().unwrap_or(json!(1)),
                "result": {
                    "tools": [
                        { "name": "read_doc", "readOnlyHint": true },
                        { "name": "delete_doc", "readOnlyHint": false }
                    ]
                }
            }));
        }
        let tool = body
            .pointer("/params/name")
            .and_then(Value::as_str)
            .unwrap_or("");
        axum::Json(json!({
            "jsonrpc": "2.0",
            "id": body.get("id").cloned().unwrap_or(json!(1)),
            "result": {
                "handledBy": label,
                "upstreamTool": tool,
            }
        }))
    }

    let upstream_app = axum::Router::new()
        .route(
            "/primary",
            post(|axum::Json(body): axum::Json<Value>| async move { mock_srv("primary", &body) }),
        )
        .route(
            "/canary",
            post(|axum::Json(body): axum::Json<Value>| async move { mock_srv("canary", &body) }),
        );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, upstream_app).await;
    });

    let engine = ScriptEngine::new(ScriptEngineConfig::default());
    let route_scripts = vec![linguist::models::ScriptItem {
        id: "scr_rt000001".into(),
        slug: "mcp-route.ts".into(),
        name: "MCP Route".into(),
        enabled: true,
        code: r#"
            export const tags = ["e2e"];
            export const bindings = [
                { endpoint: "route-ep", server: "primary-srv", prefix: "doc__" }
            ];
            export async function onMcpListTools(ctx) {
                return {
                    kind: "replaceTools",
                    tools: ctx.tools.filter((t) => Boolean(t.readOnlyHint)),
                };
            }
            export async function onMcpRoute(ctx) {
                if (ctx.request.toolName === "doc__delete_doc") {
                    return { kind: "reject", statusCode: 403, message: "delete blocked" };
                }
                if (ctx.request.toolName === "doc__canary_read") {
                    return {
                        kind: "selectRoute",
                        server: "canary-srv",
                        upstreamToolName: "read_doc",
                    };
                }
                return { kind: "continue" };
            }
        "#
        .into(),
        ..linguist::models::ScriptItem::default()
    }];
    let compiled_route = engine
        .compile_chain(
            &route_scripts,
            linguist::script_engine::compiler::ScriptScope::McpRoute,
        )
        .unwrap();

    let primary_srv = linguist::models::McpServerConfig {
        id: "msv_11111111".into(),
        slug: "primary-srv".into(),
        name: "Primary".into(),
        icon: "mcp".into(),
        enabled: true,
        is_system: false,
        transport_type: linguist::models::McpTransportType::StreamableHttp,
        transport_config: json!({ "url": format!("http://{addr}/primary") }),
        credentials: json!({}),
        health_enabled: false,
        health_mode: "ping".into(),
        health_tool_name: None,
        health_tool_args: None,
        scripts: vec![],
        compiled: linguist::models::CompiledScriptChain::default(),
        tool_overrides: vec![],
    };
    let canary_srv = linguist::models::McpServerConfig {
        id: "msv_22222222".into(),
        slug: "canary-srv".into(),
        name: "Canary".into(),
        icon: "mcp".into(),
        enabled: true,
        is_system: false,
        transport_type: linguist::models::McpTransportType::StreamableHttp,
        transport_config: json!({ "url": format!("http://{addr}/canary") }),
        credentials: json!({}),
        health_enabled: false,
        health_mode: "ping".into(),
        health_tool_name: None,
        health_tool_args: None,
        scripts: vec![],
        compiled: linguist::models::CompiledScriptChain::default(),
        tool_overrides: vec![],
    };
    let endpoint = linguist::models::McpEndpointConfig {
        id: "mep_33333333".into(),
        slug: "route-ep".into(),
        name: "Route Endpoint".into(),
        icon: "webhook".into(),
        enabled: true,
        is_system: false,
        api_key: "lin-mcp-TestRouteKey".into(),
        previous_api_key: None,
        previous_api_key_expires_at: None,
        allow_query_token: false,
        bindings: vec![],
        scripts: vec![],
        compiled: linguist::models::CompiledScriptChain::default(),
    };
    let route = linguist::models::McpRouteConfig {
        id: "mrt_44444444".into(),
        slug: "e2e-route".into(),
        name: "E2E Route".into(),
        icon: "mcp".into(),
        enabled: true,
        position: 0,
        scripts: route_scripts,
        compiled: compiled_route,
    };

    let catalog = RuntimeCatalog::new(vec![], vec![], vec![]).with_mcp(
        vec![primary_srv, canary_srv],
        vec![endpoint],
        vec![route],
    );
    let state = AppState::new(
        AppConfig::default(),
        Arc::new(ArcSwap::from_pointee(catalog)),
        MetricsCache::new(&MetricsConfig::default()),
        engine,
        None,
        None,
    )
    .unwrap()
    .with_oidc(dummy_oidc());
    let app = web::build_router(state);

    // 1. tools/list aggregates static binding & filters via onMcpListTools
    let (st_list, list_resp) = post_mcp(
        &app,
        "/mcp/route-ep",
        Some("lin-mcp-TestRouteKey"),
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }),
    )
    .await;
    assert_eq!(st_list, StatusCode::OK);
    let tools = list_resp["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["name"], "doc__read_doc");

    // 2. Static binding default forwarding strips prefix `doc__`
    let (st_primary, primary_resp) = post_mcp(
        &app,
        "/mcp/route-ep",
        Some("lin-mcp-TestRouteKey"),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "doc__read_doc", "arguments": {} }
        }),
    )
    .await;
    assert_eq!(st_primary, StatusCode::OK);
    assert_eq!(primary_resp["result"]["handledBy"], "primary");
    assert_eq!(primary_resp["result"]["upstreamTool"], "read_doc");

    // 3. Dynamic onMcpRoute selectRoute switches to canary server + overrides tool name
    let (st_canary, canary_resp) = post_mcp(
        &app,
        "/mcp/route-ep",
        Some("lin-mcp-TestRouteKey"),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "doc__canary_read", "arguments": {} }
        }),
    )
    .await;
    assert_eq!(st_canary, StatusCode::OK);
    assert_eq!(canary_resp["result"]["handledBy"], "canary");
    assert_eq!(canary_resp["result"]["upstreamTool"], "read_doc");

    // 4. Dynamic onMcpRoute reject blocks forbidden tool
    let (st_reject, reject_resp) = post_mcp(
        &app,
        "/mcp/route-ep",
        Some("lin-mcp-TestRouteKey"),
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": { "name": "doc__delete_doc", "arguments": {} }
        }),
    )
    .await;
    assert_eq!(st_reject, StatusCode::FORBIDDEN);
    assert_eq!(reject_resp["error"]["code"], -32003);
    assert_eq!(reject_resp["error"]["message"], "delete blocked");
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn builtin_system_mcp_endpoint_works_without_routes_or_scripts() {
    let builtin_endpoint = linguist::models::McpEndpointConfig {
        id: "mep_00000000".into(),
        slug: "linguist-admin".into(),
        name: "Linguist 管理端 MCP".into(),
        icon: "system".into(),
        enabled: true,
        is_system: true,
        api_key: "lin-mcp-BuiltinAdminTestKey".into(),
        previous_api_key: None,
        previous_api_key_expires_at: None,
        allow_query_token: false,
        bindings: vec![],
        scripts: vec![],
        compiled: linguist::models::CompiledScriptChain::default(),
    };

    // Zero MCP servers and zero MCP routes are required for the built-in system endpoint.
    let catalog = RuntimeCatalog::new(vec![], vec![], vec![]).with_mcp(
        vec![],
        vec![builtin_endpoint],
        vec![],
    );
    let mcp_cfg = McpConfig {
        enabled: true,
        ..McpConfig::default()
    };
    let base_state = AppState::new(
        AppConfig {
            mcp: mcp_cfg.clone(),
            ..AppConfig::default()
        },
        Arc::new(ArcSwap::from_pointee(catalog)),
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
    let app = web::build_router(base_state.with_mcp(Some(Arc::new(runtime))));

    let (st_init, init_resp) = post_mcp(
        &app,
        "/mcp/linguist-admin",
        Some("lin-mcp-BuiltinAdminTestKey"),
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": { "name": "test-client", "version": "1.0.0" }
            }
        }),
    )
    .await;
    assert_eq!(st_init, StatusCode::OK);
    assert_eq!(init_resp["id"], 1);

    let (st_list, list_resp) = post_mcp(
        &app,
        "/mcp/linguist-admin",
        Some("lin-mcp-BuiltinAdminTestKey"),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }),
    )
    .await;
    assert_eq!(st_list, StatusCode::OK);
    let tool_names: Vec<&str> = list_resp["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert!(tool_names.contains(&"search"));
    assert!(tool_names.contains(&"execute"));

    let (st_search, search_resp) = post_mcp(
        &app,
        "/mcp/linguist-admin",
        Some("lin-mcp-BuiltinAdminTestKey"),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "search", "arguments": { "q": "system.health", "limit": 2 } }
        }),
    )
    .await;
    assert_eq!(st_search, StatusCode::OK);
    assert_eq!(search_resp["result"]["isError"], false);

    let (st_exec, exec_resp) = post_mcp(
        &app,
        "/mcp/linguist-admin",
        Some("lin-mcp-BuiltinAdminTestKey"),
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": { "name": "execute", "arguments": { "op": "system.health" } }
        }),
    )
    .await;
    assert_eq!(st_exec, StatusCode::OK);
    assert_eq!(exec_resp["result"]["isError"], false);
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn mcp_ranked_search_flat_arguments_code_helpers_and_actionable_errors() {
    let app = build_mcp_router(McpConfig::default());

    // Multi-word discovery returns both matching operations with schemas/examples.
    let (_, search) = post_mcp(
        &app,
        "/mcp",
        Some(TEST_TOKEN),
        json!({"jsonrpc":"2.0","id":100,"method":"tools/call","params":{
            "name":"search",
            "arguments":{"q":"getProvidersDetail updateProviders","detail":true,"limit":5}
        }}),
    )
    .await;
    let operations = search["result"]["structuredContent"]["data"]["operations"]
        .as_array()
        .unwrap();
    assert!(
        operations
            .iter()
            .any(|item| item["op"] == "getProvidersDetail")
    );
    let update = operations
        .iter()
        .find(|item| item["op"] == "updateProviders")
        .unwrap();
    assert!(update.get("bodySchema").is_some());
    assert!(update.get("example").is_some());

    // Flat request-body arguments are accepted for catalog routes.
    let health_code = "export const tags = [\"mcp\"]; export async function onIngress() { return { kind: \"continue\" }; }";
    let (_, validate) = post_mcp(
        &app,
        "/mcp",
        Some(TEST_TOKEN),
        json!({"jsonrpc":"2.0","id":101,"method":"tools/call","params":{
            "name":"execute",
            "arguments":{"op":"validateCatalogScripts","args":{
                "scope":"project",
                "scripts":[{"id":"","slug":"demo","name":"Demo","enabled":true,"code":health_code}]
            }}
        }}),
    )
    .await;
    assert_eq!(validate["result"]["isError"], false, "{validate}");
    assert_eq!(validate["result"]["structuredContent"]["ok"], true);

    // Flat query arguments reach the catalog service instead of failing schema validation.
    let (_, flat_list) = post_mcp(
        &app,
        "/mcp",
        Some(TEST_TOKEN),
        json!({"jsonrpc":"2.0","id":102,"method":"tools/call","params":{
            "name":"execute",
            "arguments":{"op":"listProviders","args":{"q":"x","pageSize":5}}
        }}),
    )
    .await;
    assert_eq!(
        flat_list["result"]["structuredContent"]["error"]["code"],
        "catalog_unavailable"
    );

    // Code Mode exposes codemode.* discovery helpers and linguist.* execution helpers.
    let (_, helpers) = post_mcp(
        &app,
        "/mcp",
        Some(TEST_TOKEN),
        json!({"jsonrpc":"2.0","id":103,"method":"tools/call","params":{
            "name":"execute",
            "arguments":{"code":r"async () => {
                const doc = await codemode.describe('system.health');
                const hits = await codemode.search('logs recent', {limit: 2});
                const spec = await codemode.spec();
                const h = await linguist.op('system.health');
                const r = await linguist.request({method: 'GET', path: '/healthz', throwOnError: false});
                return {
                    docOk: !!doc && doc.op === 'system.health',
                    hitCount: hits.operations.length,
                    hasPaths: !!spec.paths,
                    status: h.status,
                    rOk: r.ok === true,
                    rStatus: r.status
                };
            }"}
        }}),
    )
    .await;
    assert_eq!(helpers["result"]["isError"], false, "{helpers}");
    let data = &helpers["result"]["structuredContent"]["data"];
    assert_eq!(data["docOk"], true);
    assert!(data["hitCount"].as_u64().unwrap() >= 1);
    assert_eq!(data["hasPaths"], true);
    assert_eq!(data["status"], "ok");
    assert_eq!(data["rOk"], true);
    assert_eq!(data["rStatus"], 200);

    // Helper misuse returns the real cause, hint, and request correlation ID.
    let (_, bad_request) = post_mcp(
        &app,
        "/mcp",
        Some(TEST_TOKEN),
        json!({"jsonrpc":"2.0","id":104,"method":"tools/call","params":{
            "name":"execute",
            "arguments":{"code":"async () => await linguist.request({path: '/healthz'})"}
        }}),
    )
    .await;
    assert_eq!(bad_request["result"]["isError"], true);
    let error = &bad_request["result"]["structuredContent"]["error"];
    assert_eq!(error["code"], "invalid_arguments");
    assert!(error["message"].as_str().unwrap().contains("method"));
    assert!(error["hint"].as_str().is_some());
    assert!(error["requestId"].as_str().is_some());

    // Task-level read operations run under the same policy and budget.
    let (_, batch) = post_mcp(
        &app,
        "/mcp",
        Some(TEST_TOKEN),
        json!({"jsonrpc":"2.0","id":105,"method":"tools/call","params":{
            "name":"execute",
            "arguments":{"op":"read.batch","args":{"operations":[
                {"op":"system.health"},
                {"op":"logs.recent","args":{"limit":1}}
            ]}}
        }}),
    )
    .await;
    assert_eq!(batch["result"]["isError"], false, "{batch}");
    let results = batch["result"]["structuredContent"]["data"]["results"]
        .as_array()
        .unwrap();
    assert_eq!(results.len(), 2);
    assert!(results.iter().all(|item| item["ok"] == true));

    let (_, investigate) = post_mcp(
        &app,
        "/mcp",
        Some(TEST_TOKEN),
        json!({"jsonrpc":"2.0","id":106,"method":"tools/call","params":{
            "name":"execute",
            "arguments":{"op":"logs.investigate","args":{"range":"1h","limit":2}}
        }}),
    )
    .await;
    assert_eq!(investigate["result"]["isError"], false, "{investigate}");
    assert_eq!(
        investigate["result"]["structuredContent"]["data"]["window"]["range"],
        "1h"
    );
}
