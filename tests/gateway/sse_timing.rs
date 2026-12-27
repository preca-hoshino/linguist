//! HTTP-level checks that stream hooks preserve incremental delivery.

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{StatusCode, header};
use axum::routing::post;
use bytes::Bytes;
use futures::{Stream, StreamExt, stream};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use tokio::time::timeout;

use super::{
    compile_code, e2e_projects, e2e_providers, e2e_routes, post_chat, spawn_gateway_with_catalog,
};
use linguist::catalog::RuntimeCatalog;
use linguist::config::ScriptEngineConfig;
use linguist::script_engine::{ScriptEngine, compiler::ScriptScope};

async fn read_event<S>(source: &mut S, pending: &mut Vec<u8>) -> String
where
    S: Stream<Item = Result<Bytes, reqwest::Error>> + Unpin,
{
    loop {
        if let Some(at) = pending.windows(2).position(|pair| pair == b"\n\n") {
            return String::from_utf8(pending.drain(..at + 2).collect()).unwrap();
        }
        let chunk = source
            .next()
            .await
            .expect("expected another SSE event")
            .unwrap();
        pending.extend_from_slice(&chunk);
    }
}

#[tokio::test]
async fn transformed_sse_delivers_first_event_before_upstream_continues() {
    let release = Arc::new(Notify::new());
    let gate = Arc::clone(&release);
    let upstream = Router::new().route("/primary/v1/chat/completions", post(move || {
        let gate = Arc::clone(&gate);
        async move {
            let first = stream::iter([Ok::<_, std::io::Error>(Bytes::from_static(
                b"data: {\"choices\":[{\"delta\":{\"content\":\"first\"}}]}\n\n",
            ))]);
            let rest = stream::once(async move {
                gate.notified().await;
                Ok(Bytes::from_static(b"data: {\"choices\":[{\"delta\":{\"content\":\"second\"}}]}\n\ndata: [DONE]\n\n"))
            });
            ([(header::CONTENT_TYPE, "text/event-stream")], Body::from_stream(first.chain(rest)))
        }
    }));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_url = format!("http://{}", listener.local_addr().unwrap());
    let upstream_task = tokio::spawn(async move { axum::serve(listener, upstream).await.unwrap() });
    let engine = ScriptEngine::new(ScriptEngineConfig::default());
    let mut providers = e2e_providers(&engine, &upstream_url);
    let (scripts, compiled) = compile_code(
        &engine,
        "incremental-stream-hook",
        r"
        export function onStreamEvent(ctx) {
            const n = (ctx.responseState.seen || 0) + 1;
            const content = JSON.parse(ctx.event.data).choices[0].delta.content;
            return { kind: 'replaceDelta', delta: n + ':' + content, statePatch: { seen: n } };
        }
    ",
        ScriptScope::Provider,
    );
    providers[0].scripts.extend(scripts);
    providers[0].compiled.units.extend(compiled.units);
    providers[0].compiled.hooks.extend(compiled.hooks);
    let catalog = RuntimeCatalog::new(providers, e2e_projects(&engine), e2e_routes(&engine));
    let gateway = spawn_gateway_with_catalog(catalog).await;

    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let deadline = Duration::from_secs(4);
    let response = timeout(
        deadline,
        post_chat(
            &client,
            format!("{gateway}/model/coding/v1/chat/completions"),
            Some("lin-proj-coding-secret"),
            "smart-coder",
            true,
        ),
    )
    .await
    .expect("gateway should establish the stream before upstream is released");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["x-response-hook"], "applied");
    let mut source = response.bytes_stream();
    let mut pending = Vec::new();
    let first = timeout(deadline, read_event(&mut source, &mut pending))
        .await
        .expect("first transformed event must arrive while the upstream tail is gated");
    assert!(first.contains(r#""content":"1:first""#), "{first:?}");

    release.notify_one();
    timeout(deadline, async {
        let second = read_event(&mut source, &mut pending).await;
        assert!(second.contains(r#""content":"2:second""#), "{second:?}");
        assert_eq!(
            read_event(&mut source, &mut pending).await,
            "data: [DONE]\n\n"
        );
        assert_eq!(pending, [] as [u8; 0]);
        assert!(source.next().await.is_none());
    })
    .await
    .expect("stream must finish once the upstream tail is released");
    upstream_task.abort();
}

#[tokio::test]
#[allow(clippy::too_many_lines)]
async fn provider_script_restores_thinking_tags_in_stream_and_json() {
    use axum::Json;
    use axum::response::IntoResponse;
    use axum::routing::post;
    use serde_json::{Value, json};

    let upstream = Router::new().route(
        "/primary/v1/chat/completions",
        post(move |Json(body): Json<Value>| async move {
            let stream = body
                .get("stream")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let plain = body["messages"][0]["content"]
                .as_str()
                .is_some_and(|text| text.contains("plain"));
            if stream {
                let chunks = if plain {
                    vec![
                        Ok::<_, std::io::Error>(Bytes::from_static(
                            b"data: {\"id\":\"t\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hello \"},\"finish_reason\":null}]}\n\n",
                        )),
                        Ok(Bytes::from_static(
                            b"data: {\"id\":\"t\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"<\"},\"finish_reason\":null}]}\n\n",
                        )),
                        Ok(Bytes::from_static(
                            b"data: {\"id\":\"t\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
                        )),
                        Ok(Bytes::from_static(b"data: [DONE]\n\n")),
                    ]
                } else {
                    vec![
                        Ok::<_, std::io::Error>(Bytes::from_static(
                            b"data: {\"id\":\"t\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"<thi\"},\"finish_reason\":null}]}\n\n",
                        )),
                        Ok(Bytes::from_static(
                            b"data: {\"id\":\"t\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"nking>plan\"},\"finish_reason\":null}]}\n\n",
                        )),
                        Ok(Bytes::from_static(
                            b"data: {\"id\":\"t\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"</thinking>answer\"},\"finish_reason\":null}]}\n\n",
                        )),
                        Ok(Bytes::from_static(
                            b"data: {\"id\":\"t\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"!\"},\"finish_reason\":\"stop\"}]}\n\n",
                        )),
                        Ok(Bytes::from_static(b"data: [DONE]\n\n")),
                    ]
                };
                let mut headers = axum::http::HeaderMap::new();
                headers.insert(
                    axum::http::header::CONTENT_TYPE,
                    axum::http::HeaderValue::from_static("text/event-stream"),
                );
                (
                    StatusCode::OK,
                    headers,
                    Body::from_stream(futures::stream::iter(chunks)),
                )
                    .into_response()
            } else {
                (
                    StatusCode::OK,
                    Json(json!({
                        "id": "json-1",
                        "object": "chat.completion",
                        "model": "m-primary",
                        "choices": [{
                            "index": 0,
                            "message": {
                                "role": "assistant",
                                "content": if plain {
                                    "Use <thinking> for tags"
                                } else {
                                    "<thinking>plan</thinking>answer"
                                }
                            },
                            "finish_reason": "stop"
                        }]
                    })),
                )
                    .into_response()
            }
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_url = format!("http://{}", listener.local_addr().unwrap());
    let upstream_task = tokio::spawn(async move { axum::serve(listener, upstream).await.unwrap() });
    let engine = ScriptEngine::new(ScriptEngineConfig::default());
    let mut providers = e2e_providers(&engine, &upstream_url);
    let (scripts, compiled) = compile_code(
        &engine,
        "restore-thinking-tags",
        include_str!("../../scripts/restore-thinking-tags.js"),
        ScriptScope::Provider,
    );
    providers[0].scripts = scripts;
    providers[0].compiled = compiled;
    let catalog = RuntimeCatalog::new(providers, e2e_projects(&engine), e2e_routes(&engine));
    let gateway = spawn_gateway_with_catalog(catalog).await;
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let url = format!("{gateway}/model/coding/v1/chat/completions");

    let response = post_chat(
        &client,
        url.clone(),
        Some("lin-proj-coding-secret"),
        "smart-coder",
        true,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.text().await.unwrap();
    assert!(body.contains(r#""reasoning_content":"plan""#), "{body:?}");
    assert!(body.contains(r#""content":"answer""#), "{body:?}");
    assert!(body.contains(r#""content":"!""#), "{body:?}");
    assert!(!body.contains("thinking>"), "{body:?}");

    let response = post_chat(
        &client,
        url.clone(),
        Some("lin-proj-coding-secret"),
        "smart-coder",
        false,
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let json: Value = response.json().await.unwrap();
    assert_eq!(json["choices"][0]["message"]["content"], json!("answer"));
    assert_eq!(
        json["choices"][0]["message"]["reasoning_content"],
        json!("plan")
    );

    let plain_stream = client
        .post(&url)
        .bearer_auth("lin-proj-coding-secret")
        .json(&json!({
            "model": "smart-coder",
            "stream": true,
            "messages": [{"role": "user", "content": "plain"}]
        }))
        .send()
        .await
        .unwrap();
    let plain_body = plain_stream.text().await.unwrap();
    assert!(!plain_body.contains("reasoning_content"), "{plain_body:?}");
    let mut plain_text = String::new();
    for line in plain_body.lines() {
        if let Some(payload) = line.strip_prefix("data: ")
            && payload != "[DONE]"
        {
            let value: Value = serde_json::from_str(payload).unwrap();
            if let Some(content) = value["choices"][0]["delta"]["content"].as_str() {
                plain_text.push_str(content);
            }
        }
    }
    assert_eq!(plain_text, "hello <", "{plain_body:?}");

    let plain_json = client
        .post(&url)
        .bearer_auth("lin-proj-coding-secret")
        .json(&json!({
            "model": "smart-coder",
            "stream": false,
            "messages": [{"role": "user", "content": "plain"}]
        }))
        .send()
        .await
        .unwrap();
    let plain_json: Value = plain_json.json().await.unwrap();
    assert_eq!(
        plain_json["choices"][0]["message"]["content"],
        json!("Use <thinking> for tags")
    );
    assert!(
        plain_json["choices"][0]["message"]
            .get("reasoning_content")
            .is_none()
    );
    upstream_task.abort();
}
