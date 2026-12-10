//! Gateway and streaming contract tests.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::body::Body;
use axum::http::StatusCode;
use futures::{StreamExt, stream};
use reqwest::header::CONTENT_TYPE;

use crate::catalog::RuntimeCatalog;
use crate::state::AppState;

use super::headers::apply_outbound_headers;
use super::router;
use super::sse_response::{collect_bounded_sse, stage_sse_prefix};

#[tokio::test]
async fn prefix_buffer_stages_first_complete_event_and_preserves_remainder() {
    let source = stream::iter([
        Ok::<_, std::io::Error>(bytes::Bytes::from_static(b"data: first\n\n")),
        Ok(bytes::Bytes::from_static(b"data: tail")),
    ])
    .boxed();
    let result = stage_sse_prefix(source, 128).await;
    let (prefix, remainder) = match result {
        Ok(result) => result,
        Err(error) => panic!("prefix staging failed: {error}"),
    };
    assert_eq!(prefix, bytes::Bytes::from_static(b"data: first\n\n"));
    let tail = remainder.collect::<Vec<_>>().await;
    assert_eq!(tail.len(), 1);
    let tail_bytes = match &tail[0] {
        Ok(bytes) => bytes.as_ref(),
        Err(error) => panic!("unexpected tail stream error: {error}"),
    };
    assert_eq!(tail_bytes, b"data: tail");
}

#[tokio::test]
async fn whole_buffering_enforces_byte_limit_before_returning_a_body() {
    let source = stream::iter([
        Ok::<_, std::io::Error>(bytes::Bytes::from_static(b"1234")),
        Ok(bytes::Bytes::from_static(b"5678")),
    ])
    .boxed();
    assert!(collect_bounded_sse(source, 7).await.is_err());

    let source = stream::iter([Ok::<_, std::io::Error>(bytes::Bytes::from_static(
        b"data: complete\n\n",
    ))])
    .boxed();
    assert_eq!(
        collect_bounded_sse(source, 64).await,
        Ok(bytes::Bytes::from_static(b"data: complete\n\n"))
    );
}

#[tokio::test]
async fn chat_route_disables_axum_default_body_limit() {
    use axum::http::Request;
    use tower::ServiceExt;

    let state = AppState::new(
        crate::config::AppConfig::default(),
        Arc::new(arc_swap::ArcSwap::from_pointee(RuntimeCatalog::default())),
        crate::metrics_cache::MetricsCache::new(&crate::config::MetricsConfig::default()),
        crate::script_engine::ScriptEngine::new(crate::config::ScriptEngineConfig::default()),
        None,
        None,
    )
    .unwrap();
    let app = router().with_state(state);

    // This body exceeds both Axum's 2 MiB default and the previous 32 MiB cap;
    // it reaches the handler's 401 response instead of being rejected as 413.
    let payload = format!("{{\"padding\":\"{}\"}}", "a".repeat(33 * 1024 * 1024));
    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/model/test/v1/chat/completions")
                .header(CONTENT_TYPE, "application/json")
                .body(Body::from(payload))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[test]
fn apply_outbound_headers_does_not_duplicate_content_type() {
    let client = reqwest::Client::new();

    let mut seeded = BTreeMap::new();
    seeded.insert("content-type".to_string(), "application/json".to_string());
    seeded.insert("authorization".to_string(), "Bearer sk-test".to_string());
    let req = apply_outbound_headers(client.post("https://api.example.com"), &seeded)
        .build()
        .unwrap();
    let cts: Vec<&str> = req
        .headers()
        .get_all(CONTENT_TYPE)
        .iter()
        .map(|v| v.to_str().unwrap())
        .collect();
    assert_eq!(cts, vec!["application/json"]);

    let empty = BTreeMap::new();
    let req_default = apply_outbound_headers(client.post("https://api.example.com"), &empty)
        .build()
        .unwrap();
    let default_cts: Vec<&str> = req_default
        .headers()
        .get_all(CONTENT_TYPE)
        .iter()
        .map(|v| v.to_str().unwrap())
        .collect();
    assert_eq!(default_cts, vec!["application/json"]);

    let mut mixed_case = BTreeMap::new();
    mixed_case.insert(
        "Content-Type".to_string(),
        "application/json; charset=utf-8".to_string(),
    );
    mixed_case.insert("content-type".to_string(), "application/json".to_string());
    let req_override = apply_outbound_headers(client.post("https://api.example.com"), &mixed_case)
        .build()
        .unwrap();
    let override_cts: Vec<&str> = req_override
        .headers()
        .get_all(CONTENT_TYPE)
        .iter()
        .map(|v| v.to_str().unwrap())
        .collect();
    assert_eq!(override_cts, vec!["application/json; charset=utf-8"]);
}
