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

/// One content or reasoning delta emitted by an `onStreamEvent` script.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct StreamDeltaEmit {
    /// Ordinary assistant content text.
    #[serde(default)]
    pub(crate) content: Option<String>,
    /// Reasoning/thinking text mapped to `delta.reasoning_content`.
    #[serde(default, alias = "reasoning_content")]
    pub(crate) reasoning_content: Option<String>,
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
    /// Replace the event with one or more content/reasoning delta chunks.
    EmitDeltas {
        /// Ordered delta payloads cloned from the original event metadata.
        deltas: Vec<StreamDeltaEmit>,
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
                            Ok(frames) => {
                                for frame in frames {
                                    if !frame.is_empty() {
                                        state.pending.push_back(frame);
                                    }
                                }
                            }
                            Err(error) => return Some((Err(error), state)),
                        }
                        continue;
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
                                    Ok(frames) => {
                                        for frame in frames {
                                            if !frame.is_empty() {
                                                state.pending.push_back(frame);
                                            }
                                        }
                                    }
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

/// Returns whether one parsed SSE value is eligible for `onStreamEvent` transforms.
fn stream_event_eligible(value: &Value, response_state: &Map<String, Value>) -> bool {
    let Some(choices) = value.get("choices").and_then(Value::as_array) else {
        return false;
    };
    if choices.len() != 1 {
        return false;
    }
    let Some(choice) = choices.first() else {
        return false;
    };
    let Some(delta) = choice.get("delta").and_then(Value::as_object) else {
        return false;
    };
    if delta.contains_key("tool_calls") || delta.contains_key("function_call") {
        return false;
    }
    delta.get("content").is_some_and(Value::is_string)
        || (choice.get("finish_reason").is_some_and(Value::is_string) && !response_state.is_empty())
}

/// Expands one script `emitDeltas` action into cloned SSE event values.
fn expand_emitted_deltas(
    original: &Value,
    deltas: &[StreamDeltaEmit],
) -> Result<Vec<Value>, std::io::Error> {
    const MAX_EMITTED_DELTAS: usize = 64;
    const MAX_EMITTED_BYTES: usize = 4 * 1024 * 1024;
    if deltas.is_empty() || deltas.len() > MAX_EMITTED_DELTAS {
        return Err(std::io::Error::other(format!(
            "emitDeltas must contain 1..={MAX_EMITTED_DELTAS} deltas"
        )));
    }
    let original_delta = original
        .get("choices")
        .and_then(|choices| choices.get(0))
        .and_then(|choice| choice.get("delta"))
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut total_bytes = 0usize;
    let mut emitted = Vec::with_capacity(deltas.len());
    for (index, item) in deltas.iter().enumerate() {
        if item.content.is_none() && item.reasoning_content.is_none() {
            return Err(std::io::Error::other(
                "emitDeltas entry must include content or reasoningContent",
            ));
        }
        total_bytes = total_bytes
            .saturating_add(item.content.as_ref().map_or(0, String::len))
            .saturating_add(item.reasoning_content.as_ref().map_or(0, String::len));
        if total_bytes > MAX_EMITTED_BYTES {
            return Err(std::io::Error::other(
                "emitDeltas total replacement exceeds 4 MiB",
            ));
        }
        let mut event = original.clone();
        let mut delta = original_delta.clone();
        if index > 0 {
            delta.remove("role");
        }
        delta.remove("reasoning_content");
        if let Some(content) = &item.content {
            delta.insert("content".to_string(), Value::String(content.clone()));
        } else {
            delta.insert("content".to_string(), Value::Null);
        }
        if let Some(reasoning) = &item.reasoning_content {
            delta.insert(
                "reasoning_content".to_string(),
                Value::String(reasoning.clone()),
            );
        }
        let Some(choices) = event.get_mut("choices").and_then(Value::as_array_mut) else {
            return Err(std::io::Error::other("emitDeltas requires choices"));
        };
        let Some(choice) = choices.first_mut() else {
            return Err(std::io::Error::other("emitDeltas requires choices[0]"));
        };
        choice["delta"] = Value::Object(delta);
        if index + 1 < deltas.len() {
            choice["finish_reason"] = Value::Null;
            if let Some(object) = event.as_object_mut() {
                object.remove("usage");
            }
        }
        emitted.push(event);
    }
    Ok(emitted)
}

/// Renders one transformed JSON event using the original frame's SSE line layout.
fn render_sse_frame(frame_text: &str, value: &Value) -> Result<bytes::Bytes, std::io::Error> {
    let serialized = serde_json::to_string(value).map_err(std::io::Error::other)?;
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

/// Applies lifecycle transforms to one complete bounded SSE event.
#[allow(clippy::too_many_lines)]
async fn transform_sse_frame(
    state: &AppState,
    ctx: &ScriptContext,
    upstream: &Value,
    response_state: &mut Map<String, Value>,
    units: &[CompiledScriptUnit],
    frame: bytes::Bytes,
) -> Result<Vec<bytes::Bytes>, std::io::Error> {
    let Ok(frame_text) = std::str::from_utf8(&frame) else {
        return Ok(vec![frame]);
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
        return Ok(vec![frame]);
    }
    let payload = data_lines.join("\n");
    let Ok(parsed) = serde_json::from_str::<Value>(&payload) else {
        return Ok(vec![frame]);
    };
    if payload.trim() == "[DONE]" || parsed.get("error").is_some() {
        return Ok(vec![frame]);
    }
    if !stream_event_eligible(&parsed, response_state) {
        return Ok(vec![frame]);
    }
    let mut items: Vec<(Value, bool)> = vec![(parsed, false)];
    for unit in units {
        let mut next_items = Vec::new();
        for (mut value, touched) in items {
            if !stream_event_eligible(&value, response_state) {
                next_items.push((value, touched));
                continue;
            }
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
            let Some(output) = output else {
                next_items.push((value, touched));
                continue;
            };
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
                    next_items.push((value, touched));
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
                    next_items.push((value, true));
                }
                StreamEventDecision::EmitDeltas {
                    deltas,
                    state_patch,
                } => {
                    let expanded = expand_emitted_deltas(&value, &deltas).map_err(|err| {
                        std::io::Error::other(format!(
                            "script '{}' ('{}'), hook onStreamEvent emitDeltas failed: {err}",
                            unit.name, unit.id
                        ))
                    })?;
                    if let Some(patch) = state_patch {
                        response_state.extend(patch);
                    }
                    for event in expanded {
                        next_items.push((event, true));
                    }
                }
                StreamEventDecision::DropDelta { state_patch } => {
                    if let Some(patch) = state_patch {
                        response_state.extend(patch);
                    }
                    // Drop the complete SSE event so no empty chunk or event metadata leaks.
                }
            }
        }
        items = next_items;
        if items.is_empty() {
            return Ok(Vec::new());
        }
    }
    let mut output = Vec::with_capacity(items.len());
    for (value, touched) in items {
        if touched {
            output.push(render_sse_frame(frame_text, &value)?);
        } else {
            output.push(frame.clone());
        }
    }
    Ok(output)
}
