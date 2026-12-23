//! WebSocket (`/api/v1/ws`) authentication, Origin check, RPC, and real-time push E2E tests.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;
use std::sync::atomic::Ordering;

use arc_swap::ArcSwap;
use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tower::ServiceExt;

use linguist::auth::jwt::{Audience, IdTokenClaims};
use linguist::auth::oidc::OidcClient;
use linguist::auth::session::{SESSION_COOKIE_NAME, upsert_identity_and_create_session};
use linguist::catalog::RuntimeCatalog;
use linguist::config::{AppConfig, MetricsConfig, ScriptEngineConfig, ValidatedOidcConfig};
use linguist::metrics_cache::MetricsCache;
use linguist::realtime::RealtimeSignal;
use linguist::script_engine::ScriptEngine;
use linguist::state::AppState;
use linguist::web;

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

fn build_test_state(pool: Option<PgPool>) -> AppState {
    let engine = ScriptEngine::new(ScriptEngineConfig::default());
    let catalog = RuntimeCatalog::new(vec![], vec![], vec![]);
    AppState::new(
        AppConfig::default(),
        Arc::new(ArcSwap::from_pointee(catalog)),
        MetricsCache::new(&MetricsConfig::default()),
        engine,
        pool,
        None,
    )
    .unwrap()
    .with_oidc(dummy_oidc())
}

#[tokio::test]
async fn ws_upgrade_requires_admin_session() {
    let app: Router = web::build_router(build_test_state(None));
    let resp = app
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/v1/ws")
                .header(header::CONNECTION, "upgrade")
                .header(header::UPGRADE, "websocket")
                .header("sec-websocket-version", "13")
                .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires a disposable PostgreSQL server via DATABASE_URL"]
async fn custom_icons_enforce_auth_csrf_validation_and_persist(pool: PgPool) {
    use std::io::Cursor;
    let state = build_test_state(Some(pool.clone()));
    let claims = IdTokenClaims {
        iss: "https://idp.example.test/oidc".into(),
        sub: "admin-sub".into(),
        aud: Audience::Single("linguist-test".into()),
        azp: None,
        exp: i64::MAX,
        nonce: None,
        email: None,
        name: None,
        preferred_username: None,
        picture: None,
    };
    let session =
        upsert_identity_and_create_session(&pool, None, &claims, "https://idp.example.test/oidc")
            .await
            .unwrap();
    let app = web::build_router(state);
    let cookie = format!("{SESSION_COOKIE_NAME}={}", session.raw_token);
    let mut output = Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(64, 32)
        .write_to(&mut output, image::ImageFormat::WebP)
        .unwrap();
    let valid = output.into_inner();
    let post = |id: &str, bytes: Vec<u8>, authenticated: bool, csrf: bool| {
        let mut request = Request::builder()
            .method(Method::POST)
            .uri(format!("/api/v1/catalog/icons/custom/{id}"))
            .header(header::CONTENT_TYPE, "image/webp");
        if authenticated {
            request = request.header(header::COOKIE, &cookie);
        }
        if csrf {
            request = request.header("x-csrf-token", &session.csrf_token);
        }
        request.body(Body::from(bytes)).unwrap()
    };
    let unauthorized = app
        .clone()
        .oneshot(post("provider", valid.clone(), false, false))
        .await
        .unwrap();
    assert!(!unauthorized.status().is_success());
    let forbidden = app
        .clone()
        .oneshot(post("provider", valid.clone(), true, false))
        .await
        .unwrap();
    assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);
    let bad = app
        .clone()
        .oneshot(post("bad", b"<svg onload='alert(1)'>".to_vec(), true, true))
        .await
        .unwrap();
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
    let invalid_id = app
        .clone()
        .oneshot(post("Upper", valid.clone(), true, true))
        .await
        .unwrap();
    assert_eq!(invalid_id.status(), StatusCode::BAD_REQUEST);
    let oversized = app
        .clone()
        .oneshot(post("huge", vec![0; 65_537], true, true))
        .await
        .unwrap();
    assert_eq!(oversized.status(), StatusCode::PAYLOAD_TOO_LARGE);
    let created = app
        .clone()
        .oneshot(post("provider", valid.clone(), true, true))
        .await
        .unwrap();
    assert_eq!(created.status(), StatusCode::CREATED);
    let duplicate = app
        .clone()
        .oneshot(post("provider", valid, true, true))
        .await
        .unwrap();
    assert_eq!(duplicate.status(), StatusCode::CONFLICT);
    let asset = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/icons/custom%3Aprovider.webp")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(asset.status(), StatusCode::OK);
    assert_eq!(
        asset.headers().get(header::CONTENT_TYPE).unwrap(),
        "image/webp"
    );
    assert_eq!(
        asset.headers().get("x-content-type-options").unwrap(),
        "nosniff"
    );
    let body = axum::body::to_bytes(asset.into_body(), 65_536)
        .await
        .unwrap();
    assert_eq!(&body[..4], b"RIFF");
    let list = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/catalog/icons")
                .header(header::COOKIE, &cookie)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(list.status(), StatusCode::OK);
    let body = axum::body::to_bytes(list.into_body(), 1_000_000)
        .await
        .unwrap();
    let value: Value = serde_json::from_slice(&body).unwrap();
    assert!(value["packs"].as_array().unwrap().iter().any(|pack| {
        pack["id"] == "custom"
            && pack["icons"]
                .as_array()
                .unwrap()
                .iter()
                .any(|icon| icon["slug"] == "custom:provider")
    }));
    let stored: i64 =
        sqlx::query_scalar("SELECT count(*) FROM catalog_custom_icons WHERE id = 'provider'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(stored, 1);
}

#[sqlx::test(migrations = "./migrations")]
#[ignore = "requires a disposable PostgreSQL server via DATABASE_URL"]
async fn ws_full_realtime_lifecycle_and_parallel_http(pool: PgPool) {
    let state = build_test_state(Some(pool.clone()));
    let claims = IdTokenClaims {
        iss: "https://idp.example.test/oidc".into(),
        sub: "admin-sub".into(),
        aud: Audience::Single("linguist-test".into()),
        azp: None,
        exp: i64::MAX,
        nonce: None,
        email: Some("admin@example.test".into()),
        name: Some("Admin".into()),
        preferred_username: Some("admin".into()),
        picture: None,
    };
    let created =
        upsert_identity_and_create_session(&pool, None, &claims, "https://idp.example.test/oidc")
            .await
            .unwrap();

    let app = web::build_router(state.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    // 1. Cross-origin WebSocket upgrade must be rejected with 403.
    let mut bad_origin_req = format!("ws://{addr}/api/v1/ws")
        .into_client_request()
        .unwrap();
    bad_origin_req.headers_mut().insert(
        header::COOKIE,
        format!("{SESSION_COOKIE_NAME}={}", created.raw_token)
            .parse()
            .unwrap(),
    );
    bad_origin_req
        .headers_mut()
        .insert(header::ORIGIN, "https://evil.example".parse().unwrap());
    let err = tokio_tungstenite::connect_async(bad_origin_req)
        .await
        .expect_err("cross-origin WS upgrade must be rejected");
    assert!(err.to_string().contains("403"));

    // 2. Same-origin authenticated WS connection succeeds and receives `hello`.
    let mut req = format!("ws://{addr}/api/v1/ws")
        .into_client_request()
        .unwrap();
    req.headers_mut().insert(
        header::COOKIE,
        format!("{SESSION_COOKIE_NAME}={}", created.raw_token)
            .parse()
            .unwrap(),
    );
    req.headers_mut()
        .insert(header::ORIGIN, format!("http://{addr}").parse().unwrap());
    let (mut ws, resp) = tokio_tungstenite::connect_async(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::SWITCHING_PROTOCOLS);
    assert_eq!(
        state.runtime.counters.inbound_5xx.load(Ordering::Relaxed),
        0,
        "101 Switching Protocols must not be counted as 5xx"
    );

    let hello_raw = ws.next().await.unwrap().unwrap();
    let hello: Value = serde_json::from_str(hello_raw.to_text().unwrap()).unwrap();
    assert_eq!(hello["type"], "hello");
    assert_eq!(hello["protocolVersion"], 1);

    // 3. Ping -> Pong.
    ws.send(Message::Text(
        json!({ "type": "ping", "ts": 12345 }).to_string().into(),
    ))
    .await
    .unwrap();
    let pong_raw = ws.next().await.unwrap().unwrap();
    let pong: Value = serde_json::from_str(pong_raw.to_text().unwrap()).unwrap();
    assert_eq!(pong["type"], "pong");
    assert_eq!(pong["ts"], 12345);

    // 4. Read RPC works and matches HTTP endpoint.
    ws.send(Message::Text(
        json!({ "type": "req", "id": "r1", "method": "stats.overview", "params": { "days": 30 } })
            .to_string()
            .into(),
    ))
    .await
    .unwrap();
    let res_raw = ws.next().await.unwrap().unwrap();
    let res: Value = serde_json::from_str(res_raw.to_text().unwrap()).unwrap();
    assert_eq!(res["type"], "res");
    assert_eq!(res["id"], "r1");
    assert_eq!(res["ok"], true);

    // 5. Subscribe to `monitoring.runtime`, receive initial snapshot, then delta on sample.
    ws.send(Message::Text(
        json!({ "type": "sub", "id": "s1", "subId": "rt1", "topic": "monitoring.runtime", "params": { "window": "15m" } })
            .to_string()
            .into(),
    ))
    .await
    .unwrap();
    let ack: Value =
        serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
    assert_eq!(ack["type"], "sub_ack");
    assert_eq!(ack["ok"], true);

    let snap: Value =
        serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
    assert_eq!(snap["type"], "push");
    assert_eq!(snap["mode"], "snapshot");

    state.runtime.collect_sample(&state);
    let delta: Value =
        serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
    assert_eq!(delta["type"], "push");
    assert_eq!(delta["mode"], "delta");

    // Lifecycle subscriptions provide a snapshot then versioned deltas without payload data.
    ws.send(Message::Text(
        json!({ "type": "sub", "id": "s-live", "subId": "live1", "topic": "stats.requestLifecycle", "params": {} })
            .to_string().into(),
    )).await.unwrap();
    let ack: Value =
        serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
    assert_eq!(ack["ok"], true);
    let snap: Value =
        serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
    assert_eq!(snap["mode"], "snapshot");
    assert_eq!(snap["data"]["items"], json!([]));
    let id = uuid::Uuid::new_v4();
    let now = chrono::Utc::now();
    state
        .realtime
        .start_request(linguist::realtime::LiveRequest {
            request_uid: id,
            attempt_uid: None,
            route_rule_id: None,
            route_rule_name: None,
            route_rule_icon: None,
            version: 1,
            phase: "received".into(),
            created_at: now,
            updated_at: now,
            project_id: "p".into(),
            project_slug: "project".into(),
            project_name: "Project".into(),
            project_icon: String::new(),
            call_model_id: "c".into(),
            call_model_slug: "model".into(),
            call_model_name: "Model".into(),
            call_model_icon: String::new(),
            provider_id: String::new(),
            provider_slug: String::new(),
            provider_name: String::new(),
            provider_icon: String::new(),
            model_id: String::new(),
            model_slug: String::new(),
            model_name: String::new(),
            model_icon: String::new(),
            attempt_index: 0,
            status_code: None,
            error_category: None,
            model_type: "chat".into(),
            is_stream: true,
        });
    let delta: Value =
        serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
    assert_eq!(delta["mode"], "delta");
    assert_eq!(delta["data"]["item"]["requestUid"], id.to_string());
    assert_eq!(delta["data"]["item"]["phase"], "received");
    state
        .realtime
        .update_request(id, |item| item.phase = "waiting".into());
    let next: Value =
        serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
    assert_eq!(next["data"]["item"]["phase"], "waiting");
    assert!(next["data"]["item"]["version"].as_u64() > delta["data"]["item"]["version"].as_u64());

    // MCP lifecycle uses the same snapshot/delta contract and contains no payloads.
    ws.send(Message::Text(
        json!({ "type": "sub", "id": "s-mcp-live", "subId": "mcp-live", "topic": "stats.mcpRequestLifecycle", "params": {} })
            .to_string().into(),
    )).await.unwrap();
    let ack: Value =
        serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
    assert_eq!(ack["ok"], true);
    let snapshot: Value =
        serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
    assert_eq!(snapshot["mode"], "snapshot");
    assert_eq!(snapshot["data"]["items"], json!([]));
    let mcp_id = uuid::Uuid::new_v4();
    state
        .realtime
        .start_mcp_request(linguist::realtime::LiveMcpRequest {
            request_uid: mcp_id,
            attempt_uid: None,
            version: 1,
            phase: "received".into(),
            created_at: now,
            updated_at: now,
            mcp_endpoint_id: "ep".into(),
            mcp_endpoint_slug: "endpoint".into(),
            mcp_endpoint_name: "Endpoint".into(),
            mcp_endpoint_icon: String::new(),
            mcp_server_id: "server".into(),
            mcp_server_slug: "upstream".into(),
            mcp_server_name: "Upstream".into(),
            mcp_server_icon: String::new(),
            transport_type: "streamable_http".into(),
            rpc_method: "tools/call".into(),
            call_kind: "business".into(),
            tool_name: Some("search".into()),
            attempt_index: 1,
            is_fallback: false,
            status_code: None,
            error_layer: None,
            is_stream: false,
        });
    let delta: Value =
        serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
    assert_eq!(delta["topic"], "stats.mcpRequestLifecycle");
    assert_eq!(delta["data"]["item"]["requestUid"], mcp_id.to_string());
    assert_eq!(delta["data"]["item"]["phase"], "received");
    assert!(delta["data"]["item"].get("arguments").is_none());
    state
        .realtime
        .update_mcp_request(mcp_id, |item| item.phase = "waiting".into());
    let next: Value =
        serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
    assert_eq!(next["data"]["item"]["phase"], "waiting");
    assert!(next["data"]["item"]["version"].as_u64() > delta["data"]["item"]["version"].as_u64());

    // 6. Write RPC without CSRF token is rejected with 403 csrf_mismatch.
    ws.send(Message::Text(
        json!({
            "type": "req",
            "id": "w1",
            "method": "catalog.scripts.validate",
            "params": { "scripts": [], "scope": "provider" }
        })
        .to_string()
        .into(),
    ))
    .await
    .unwrap();
    let w1: Value =
        serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
    assert_eq!(w1["ok"], false);
    assert_eq!(w1["error"]["status"], 403);
    assert_eq!(w1["error"]["code"], "csrf_mismatch");

    // 7. Emitting CatalogChanged delivers `catalog.changed` global event.
    state
        .realtime
        .emit(RealtimeSignal::CatalogChanged { revision: 42 });
    let evt: Value =
        serde_json::from_str(ws.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
    assert_eq!(evt["type"], "event");
    assert_eq!(evt["event"], "catalog.changed");
    assert_eq!(evt["data"]["revision"], 42);

    ws.close(None).await.unwrap();
    server.abort();
}
