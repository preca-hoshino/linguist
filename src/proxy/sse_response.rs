//! SSE response buffering and lifecycle event transforms.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};

use futures::StreamExt;
use futures::stream::{self, BoxStream};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use tracing::{info, warn};

use crate::catalog::RuntimeCatalog;
use crate::models::{CompiledScriptUnit, ScriptContext};
use crate::state::AppState;

use super::headers::seed_passthrough_response_headers;
use super::openai_error;
use super::response_hooks::{
    apply_response_headers, response_hook_units, sanitized_upstream_context,
};
use super::sse_framing::SseEventFramer;
use super::stream_inspector::{CompletionCallback, InspectedByteStream, InspectionMetadata};

/// Streams SSE bytes through `InspectedByteStream` with zero buffering delay.
#[allow(clippy::too_many_lines)]
pub(super) async fn stream_sse_response(
    state: &AppState,
    catalog: &Arc<RuntimeCatalog>,
    ctx: &ScriptContext,
    upstream_res: reqwest::Response,
    status: StatusCode,
    meta: InspectionMetadata,
) -> Response {
    let upstream_context =
        sanitized_upstream_context(status, Some("text/event-stream"), upstream_res.headers());
    let mut response_headers = HeaderMap::new();
    response_headers.insert(
        HeaderName::from_static("content-type"),
        HeaderValue::from_static("text/event-stream; charset=utf-8"),
    );
    response_headers.insert(
        HeaderName::from_static("cache-control"),
        HeaderValue::from_static("no-cache"),
    );
    response_headers.insert(
        HeaderName::from_static("x-accel-buffering"),
        HeaderValue::from_static("no"),
    );
    seed_passthrough_response_headers(upstream_res.headers(), &mut response_headers);
    let header_units = match response_hook_units(catalog, ctx, "onResponseHeaders") {
        Ok(units) => units,
        Err(err) => {
            return openai_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("Response header script setup failed: {err}"),
                "script_error",
            );
        }
    };
    let (mut response_headers, response_state, buffer_mode) = match apply_response_headers(
        state,
        ctx,
        &upstream_context,
        header_units,
        response_headers,
    )
    .await
    {
        Ok(result) => result,
        Err(err) => {
            return openai_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("Response header script failed: {err}"),
                "script_error",
            );
        }
    };
    let event_units = match response_hook_units(catalog, ctx, "onStreamEvent") {
        Ok(units) => units.into_iter().cloned().collect::<Vec<_>>(),
        Err(err) => {
            return openai_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("Stream event script setup failed: {err}"),
                "script_error",
            );
        }
    };
    response_headers.insert(
        HeaderName::from_static("content-type"),
        HeaderValue::from_static("text/event-stream; charset=utf-8"),
    );
    let state_clone = state.clone();
    let on_complete: CompletionCallback = Arc::new(move |record| {
        if let Some(error) = &record.error_message {
            warn!(target: "linguist::proxy", request_uid = %record.request_uid, provider = %record.provider_id, model = %record.model_id, attempt = record.attempt_index, error = %error, "SSE request interrupted");
        } else {
            info!(target: "linguist::proxy", request_uid = %record.request_uid, provider = %record.provider_id, model = %record.model_id, attempt = record.attempt_index, ttft_ms = record.ttft_ms, decode_tps = record.decode_tps, tokens = record.total_tokens, "completed SSE request");
        }
        state_clone.emit_log(record);
    });
    let upstream_stream: BoxStream<'static, Result<bytes::Bytes, std::io::Error>> = Box::pin(
        upstream_res
            .bytes_stream()
            .map(|item| item.map_err(std::io::Error::other)),
    );
    let transformed_stream = transform_sse_events(
        upstream_stream,
        state.clone(),
        ctx.clone(),
        upstream_context,
        response_state,
        event_units,
    );
    let transformed_stream = match buffer_mode.as_str() {
        "none" => transformed_stream,
        "prefix" => match stage_sse_prefix(transformed_stream, 1024 * 1024).await {
            Ok((prefix, remainder)) => {
                let prefix_stream = if prefix.is_empty() {
                    stream::empty().boxed()
                } else {
                    stream::once(async move { Ok(prefix) }).boxed()
                };
                prefix_stream.chain(remainder).boxed()
            }
            Err(err) => {
                return openai_error(
                    StatusCode::BAD_GATEWAY,
                    &format!("SSE prefix buffering failed: {err}"),
                    "response_buffer_error",
                );
            }
        },
        "whole" => match tokio::time::timeout(
            Duration::from_secs(120),
            collect_bounded_sse(transformed_stream, 8 * 1024 * 1024),
        )
        .await
        {
            Ok(Ok(body)) => stream::once(async move { Ok(body) }).boxed(),
            Ok(Err(err)) => {
                return openai_error(
                    StatusCode::BAD_GATEWAY,
                    &format!("SSE whole-response buffering failed: {err}"),
                    "response_buffer_error",
                );
            }
            Err(_) => {
                return openai_error(
                    StatusCode::GATEWAY_TIMEOUT,
                    "SSE whole-response buffering exceeded its 120-second limit",
                    "response_buffer_timeout",
                );
            }
        },
        other => {
            return openai_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("Unknown SSE response buffering mode '{other}'"),
                "script_error",
            );
        }
    };
    let live_uid = meta.parent_request_uid;
    let live_hub = Arc::clone(&state.realtime);
    let mut started_transferring = false;
    let transformed_stream = transformed_stream.map(move |chunk| {
        if !started_transferring && chunk.as_ref().is_ok_and(|bytes| !bytes.is_empty()) {
            started_transferring = true;
            live_hub.update_request(live_uid, |item| item.phase = "transferring".into());
        }
        chunk
    });
    let inspected_stream =
        InspectedByteStream::new(transformed_stream, meta, state.metrics.clone(), on_complete);
    let completed_flag = inspected_stream.completed_flag();
    let mut response = (
        status,
        response_headers,
        Body::from_stream(inspected_stream),
    )
        .into_response();
    response.extensions_mut().insert(completed_flag);
    response
}

/// Buffers transformed SSE bytes through the first complete event, then resumes streaming the tail.
pub(super) async fn stage_sse_prefix(
    mut source: BoxStream<'static, Result<bytes::Bytes, std::io::Error>>,
    max_bytes: usize,
) -> Result<
    (
        bytes::Bytes,
        BoxStream<'static, Result<bytes::Bytes, std::io::Error>>,
    ),
    String,
> {
    let mut framer = SseEventFramer::new(max_bytes);
    let mut prefix = Vec::new();
    loop {
        let Some(item) = source.next().await else {
            if let Some(tail) = framer.finish() {
                prefix.extend_from_slice(&tail);
            }
            return Ok((bytes::Bytes::from(prefix), stream::empty().boxed()));
        };
        let chunk = item.map_err(|error| error.to_string())?;
        let complete_frames = framer.push(&chunk).map_err(str::to_string)?;
        if complete_frames.is_empty() {
            continue;
        }
        for frame in complete_frames {
            prefix.extend_from_slice(&frame);
        }
        if prefix.len() > max_bytes {
            return Err("SSE prefix exceeds configured byte limit".to_string());
        }
        let tail = framer.take_buffered();
        if tail.is_empty() {
            return Ok((bytes::Bytes::from(prefix), source));
        }
        let tail_stream =
            stream::once(async move { Ok::<_, std::io::Error>(bytes::Bytes::from(tail)) });
        return Ok((
            bytes::Bytes::from(prefix),
            tail_stream.chain(source).boxed(),
        ));
    }
}

/// Collects an SSE body up to a hard byte limit before committing downstream headers.
pub(super) async fn collect_bounded_sse(
    mut source: BoxStream<'static, Result<bytes::Bytes, std::io::Error>>,
    max_bytes: usize,
) -> Result<bytes::Bytes, String> {
    let mut body = Vec::new();
    while let Some(item) = source.next().await {
        let chunk = item.map_err(|error| error.to_string())?;
        if body.len().saturating_add(chunk.len()) > max_bytes {
            return Err(format!("SSE body exceeds {max_bytes} byte limit"));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(bytes::Bytes::from(body))
}

/// Structured SSE delta action returned by `onStreamEvent`.
#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum StreamEventDecision {
    /// Forward the event unchanged, optionally updating response state.
    Continue {
        /// Optional per-attempt response state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
    },
    /// Replace the choice content delta text.
    ReplaceDelta {
        /// Replacement delta content string.
        delta: String,
        /// Optional per-attempt response state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
    },
    /// Drop this delta event from the downstream SSE stream.
    DropDelta {
        /// Optional per-attempt response state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
    },
}

/// State held while complete bounded SSE events are passed through lifecycle hooks.
struct SseTransformState {
    /// Upstream byte stream.
    source: BoxStream<'static, Result<bytes::Bytes, std::io::Error>>,
    /// Queued transformed frames ready to emit.
    pending: VecDeque<bytes::Bytes>,
    /// SSE event framer.
    framer: SseEventFramer,
    /// Shared gateway application state.
    state: AppState,
    /// Attempt script context.
    ctx: ScriptContext,
    /// Upstream response metadata passed to hooks.
    upstream: Value,
    /// Shared per-attempt response state.
    response_state: Map<String, Value>,
    /// Ordered `onStreamEvent` script units.
    units: Vec<CompiledScriptUnit>,
    /// Whether the upstream stream has ended.
    ended: bool,
}

/// Buffers complete bounded SSE events only, preserving original event bytes when unchanged.
pub(super) fn transform_sse_events(
    source: BoxStream<'static, Result<bytes::Bytes, std::io::Error>>,
    state: AppState,
    ctx: ScriptContext,
    upstream: Value,
    response_state: Map<String, Value>,
    units: Vec<CompiledScriptUnit>,
) -> BoxStream<'static, Result<bytes::Bytes, std::io::Error>> {
    if units.is_empty() {
        return source;
    }
    Box::pin(stream::unfold(
        SseTransformState {
            source,
            pending: VecDeque::new(),
            framer: SseEventFramer::new(1024 * 1024),
            state,
            ctx,
            upstream,
            response_state,
            units,
            ended: false,
        },
        |mut state| async move {
            loop {
                if let Some(frame) = state.pending.pop_front() {
                    return Some((Ok(frame), state));
                }
                if state.ended {
                    if let Some(frame) = state.framer.finish() {
                        let result = transform_sse_frame(
                            &state.state,
                            &state.ctx,
                            &state.upstream,
                            &mut state.response_state,
                            &state.units,
                            bytes::Bytes::from(frame),
                        )
                        .await;
                        return Some((result, state));
                    }
                    return None;
                }
                match state.source.next().await {
                    Some(Ok(chunk)) => match state.framer.push(&chunk) {
                        Ok(frames) => {
                            for frame in frames {
                                match transform_sse_frame(
                                    &state.state,
                                    &state.ctx,
                                    &state.upstream,
                                    &mut state.response_state,
                                    &state.units,
                                    bytes::Bytes::from(frame),
                                )
                                .await
                                {
                                    Ok(bytes) if !bytes.is_empty() => {
                                        state.pending.push_back(bytes);
                                    }
                                    Ok(_) => {}
                                    Err(error) => return Some((Err(error), state)),
                                }
                            }
                        }
                        Err(error) => return Some((Err(std::io::Error::other(error)), state)),
                    },
                    Some(Err(error)) => {
                        state.ended = true;
                        return Some((Err(error), state));
                    }
                    None => state.ended = true,
                }
            }
        },
    ))
}

/// Applies lifecycle transforms to one complete bounded SSE event.
#[allow(clippy::too_many_lines)]
async fn transform_sse_frame(
    state: &AppState,
    ctx: &ScriptContext,
    upstream: &Value,
    response_state: &mut Map<String, Value>,
    units: &[CompiledScriptUnit],
    frame: bytes::Bytes,
) -> Result<bytes::Bytes, std::io::Error> {
    let Ok(frame_text) = std::str::from_utf8(&frame) else {
        return Ok(frame);
    };
    let mut event_name = None;
    let mut data_lines = Vec::new();
    for line in frame_text.split_inclusive(['\r', '\n']) {
        if let Some(value) = line.strip_prefix("event:") {
            event_name = Some(value.trim());
        }
        if let Some(value) = line.strip_prefix("data:") {
            data_lines.push(value.strip_prefix(' ').unwrap_or(value));
        }
    }
    if data_lines.is_empty() {
        return Ok(frame);
    }
    let payload = data_lines.join("\n");
    let Ok(mut value) = serde_json::from_str::<Value>(&payload) else {
        return Ok(frame);
    };
    if payload.trim() == "[DONE]" || value.get("error").is_some() {
        return Ok(frame);
    }
    let Some(choices) = value.get_mut("choices").and_then(Value::as_array_mut) else {
        return Ok(frame);
    };
    if choices.len() != 1 {
        return Ok(frame);
    }
    let Some(delta) = choices[0].get_mut("delta").and_then(Value::as_object_mut) else {
        return Ok(frame);
    };
    if delta.contains_key("tool_calls")
        || delta.contains_key("function_call")
        || !delta.get("content").is_some_and(Value::is_string)
    {
        return Ok(frame);
    }
    let mut touched = false;
    for unit in units {
        let event_data = serde_json::to_string(&value).unwrap_or_default();
        let input = json!({
            "request": { "requestId": ctx.request.uid, "attemptId": format!("{}:{}", ctx.request.uid, ctx.request.attempt), "attempt": ctx.request.attempt, "isStream": true, "project": &ctx.project, "callModel": &ctx.call_model },
            "upstream": upstream,
            "event": { "event": event_name, "data": event_data },
            "responseState": &*response_state,
        });
        let output = state
            .engine
            .execute_lifecycle_hook(unit, "onStreamEvent", &input)
            .await
            .map_err(|err| {
                std::io::Error::other(format!(
                    "script '{}' ('{}'), hook onStreamEvent failed: {err:#}",
                    unit.name, unit.id
                ))
            })?;
        let Some(output) = output else { continue };
        let decision: StreamEventDecision = serde_json::from_value(output).map_err(|err| {
            std::io::Error::other(format!(
                "script '{}' ('{}'), hook onStreamEvent returned invalid action: {err}",
                unit.name, unit.id
            ))
        })?;
        match decision {
            StreamEventDecision::Continue { state_patch } => {
                if let Some(patch) = state_patch {
                    response_state.extend(patch);
                }
            }
            StreamEventDecision::ReplaceDelta {
                delta: replacement,
                state_patch,
            } => {
                if replacement.len() > 1_048_576 {
                    return Err(std::io::Error::other(format!(
                        "script '{}' ('{}'), hook onStreamEvent replacement exceeds 1 MiB",
                        unit.name, unit.id
                    )));
                }
                value["choices"][0]["delta"]["content"] = Value::String(replacement);
                if let Some(patch) = state_patch {
                    response_state.extend(patch);
                }
                touched = true;
            }
            StreamEventDecision::DropDelta { state_patch } => {
                if let Some(patch) = state_patch {
                    response_state.extend(patch);
                }
                // This hook is offered only ordinary content deltas. Drop the complete SSE
                // event so no empty chunk or event metadata leaks as a substitute delta.
                return Ok(bytes::Bytes::new());
            }
        }
    }
    if !touched {
        return Ok(frame);
    }
    let serialized = serde_json::to_string(&value).map_err(std::io::Error::other)?;
    let mut output = String::new();
    let mut inserted_data = false;
    for line in frame_text.split_inclusive(['\r', '\n']) {
        let ending_start = line.find(['\r', '\n']).unwrap_or(line.len());
        let content = &line[..ending_start];
        let ending = &line[ending_start..];
        if content.starts_with("data:") {
            if !inserted_data {
                output.push_str("data: ");
                output.push_str(&serialized);
                output.push_str(ending);
                inserted_data = true;
            }
        } else {
            output.push_str(line);
        }
    }
    Ok(bytes::Bytes::from(output))
}
