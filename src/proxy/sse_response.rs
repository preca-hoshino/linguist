//! SSE response buffering and lifecycle event transforms.

use std::collections::VecDeque;

use futures::StreamExt;
use futures::stream::{self, BoxStream};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::models::{CompiledScriptUnit, ScriptContext};
use crate::state::AppState;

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
    let mut framer = crate::proxy::stream_inspector::SseEventFramer::new(max_bytes);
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
enum StreamEventDecision {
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
    framer: crate::proxy::stream_inspector::SseEventFramer,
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
            framer: crate::proxy::stream_inspector::SseEventFramer::new(1024 * 1024),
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
