//! Zero-hook SSE and JSON response inspector measuring TTFT, `decode_tps`, `e2e_tps`,
//! token usage extraction, fallback estimation, and optional response `model` rewriting.

use std::collections::BTreeMap;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Instant;

use bytes::Bytes;
use chrono::Utc;
use futures::Stream;
use serde::Deserialize;
use serde_json::Value;
use serde_json::value::RawValue;
use uuid::Uuid;

use crate::metrics_cache::{MetricSample, MetricsCache};
use crate::models::RequestLogRecord;

/// Incrementally frames SSE events across arbitrary transport chunk boundaries.
#[derive(Debug, Default)]
pub struct SseEventFramer {
    /// Accumulated incomplete event bytes.
    buffer: Vec<u8>,
    /// Maximum allowed bytes per single event frame.
    max_event_bytes: usize,
}

impl SseEventFramer {
    /// Creates a framer with a bounded maximum event size.
    #[must_use]
    pub const fn new(max_event_bytes: usize) -> Self {
        Self {
            buffer: Vec::new(),
            max_event_bytes,
        }
    }

    /// Adds a transport chunk and returns complete event frames, including their original delimiters.
    ///
    /// # Errors
    /// Returns an error if any complete or incomplete event exceeds the configured limit.
    pub fn push(&mut self, chunk: &[u8]) -> Result<Vec<Vec<u8>>, &'static str> {
        self.buffer.extend_from_slice(chunk);
        let mut events = Vec::new();
        while let Some((end, delimiter_len)) = sse_event_boundary(&self.buffer) {
            let frame_end = end + delimiter_len;
            if frame_end > self.max_event_bytes {
                return Err("SSE event exceeds configured size limit");
            }
            let tail = self.buffer.split_off(frame_end);
            events.push(std::mem::replace(&mut self.buffer, tail));
        }
        if self.buffer.len() > self.max_event_bytes {
            return Err("incomplete SSE event exceeds configured size limit");
        }
        Ok(events)
    }

    /// Takes the buffered incomplete suffix so a staged response can resume framing later.
    #[must_use]
    pub fn take_buffered(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.buffer)
    }

    /// Returns a final unterminated event, if present, when the upstream stream closes.
    #[must_use]
    pub fn finish(&mut self) -> Option<Vec<u8>> {
        if self.buffer.is_empty() {
            None
        } else {
            Some(std::mem::take(&mut self.buffer))
        }
    }
}

/// Finds a blank SSE line separator and returns its start and byte length.
fn sse_event_boundary(bytes: &[u8]) -> Option<(usize, usize)> {
    let mut line_start = 0;
    let mut cursor = 0;
    while cursor < bytes.len() {
        let current = bytes[cursor];
        if current != b'\r' && current != b'\n' {
            cursor += 1;
            continue;
        }
        // A CR at a transport chunk's end may be followed by LF. Leave it buffered until
        // the next push so a split CRLF cannot be mistaken for a blank event line.
        if current == b'\r' && cursor + 1 == bytes.len() {
            return None;
        }
        let line_ending_len = if current == b'\r' && bytes.get(cursor + 1) == Some(&b'\n') {
            2
        } else {
            1
        };
        if cursor == line_start {
            return Some((cursor, line_ending_len));
        }
        cursor += line_ending_len;
        line_start = cursor;
    }
    None
}

/// Static context metadata passed to the inspector when finalizing telemetry.
#[derive(Debug, Clone)]
pub struct InspectionMetadata {
    /// Unique UID for this upstream attempt.
    pub request_uid: Uuid,
    /// Root request UID shared across primary + fallback attempts.
    pub parent_request_uid: Uuid,
    /// 1-based attempt index.
    pub attempt_index: i16,
    /// Project short-hash ID.
    pub project_id: String,
    /// Call model short-hash ID.
    pub call_model_id: String,
    /// Call model editable slug (used when rewriting response `model`).
    pub call_model_slug: String,
    /// Upstream provider short-hash ID.
    pub provider_id: String,
    /// Upstream model short-hash ID.
    pub model_id: String,
    /// Matched route rule short-hash ID.
    pub route_rule_id: Option<String>,
    /// Upstream HTTP status code.
    pub status_code: i32,
    /// Whether the response was streaming.
    pub is_stream: bool,
    /// Whether to rewrite `model` field back to `call_model_slug`.
    pub rewrite_response_model: bool,
    /// Estimated prompt char count from incoming request signals (for fallback estimation).
    pub estimated_input_chars: usize,
    /// Effective `reasoning_effort` parameter if supplied.
    pub reasoning_effort: Option<String>,
    /// Serialized Stage ⑤ `ctx.state` snapshot.
    pub script_state: Value,
    /// Optional serialized request headers for payload logging.
    pub request_headers: Option<Value>,
    /// Optional serialized request body for payload logging.
    pub request_body: Option<Value>,
    /// Timestamp when upstream HTTP call started.
    pub t_start: Instant,
    /// UTC timestamp when upstream HTTP call started.
    pub started_at: chrono::DateTime<chrono::Utc>,
    /// Catalog snapshot captured when the request started (used for async billing).
    pub catalog_snapshot: Option<Arc<crate::catalog::RuntimeCatalog>>,
    /// Gateway internal pre-send overhead in milliseconds.
    pub gateway_overhead_ms: f64,
    /// Stages ①..③ routing duration in milliseconds.
    pub routing_ms: f64,
    /// Stages ④..⑤ attempt preparation duration in milliseconds.
    pub attempt_prep_ms: f64,
    /// Upstream HTTP response header establishment latency in milliseconds.
    pub upstream_header_ms: f64,
    /// Optional in-process runtime metrics collector for outbound byte/SSE tracking.
    pub runtime_metrics: Option<Arc<crate::runtime_metrics::RuntimeMetrics>>,
}

/// Extracted token counters and timing results computed by the inspector.
#[derive(Debug, Clone, PartialEq)]
pub struct InspectedMetrics {
    /// Input/prompt tokens.
    pub input_tokens: i64,
    /// Output/completion tokens.
    pub output_tokens: i64,
    /// Cached prompt tokens read.
    pub cache_read_tokens: i64,
    /// Cached prompt tokens created.
    pub cache_creation_tokens: i64,
    /// Reasoning/thinking tokens.
    pub reasoning_tokens: i64,
    /// Total tokens (`input + output` or upstream `total_tokens`).
    pub total_tokens: i64,
    /// Time to first token in milliseconds.
    pub ttft_ms: f64,
    /// Total request elapsed duration in milliseconds.
    pub total_duration_ms: f64,
    /// Net decode generation duration in milliseconds (`total - ttft`).
    pub generation_duration_ms: f64,
    /// Net decode tokens per second (`output_tokens / generation_secs`).
    pub decode_tps: f64,
    /// End-to-end tokens per second (`output_tokens / total_secs`).
    pub e2e_tps: f64,
    /// Finish reason extracted from upstream choice.
    pub finish_reason: Option<String>,
    /// Accounting mode (`"upstream_usage"` or `"fallback_estimated"`).
    pub token_source: String,
}

/// Stateful incremental inspector processing raw SSE byte chunks or JSON responses.
#[derive(Debug)]
pub struct StreamTelemetryTracker {
    /// Immutable metadata for this attempt.
    meta: InspectionMetadata,
    /// Line buffer for partial SSE frames split across TCP chunks.
    line_buffer: Vec<u8>,
    /// Timestamp when the first non-empty token delta was observed.
    t_first_token: Option<Instant>,
    /// Timestamp when the last non-empty token delta was observed.
    t_last_token: Option<Instant>,
    /// Whether any streaming delta carried explicit reasoning text.
    saw_reasoning_delta: bool,
    /// Accumulated output character count (used for fallback estimation).
    output_chars: usize,
    /// Extracted finish reason.
    finish_reason: Option<String>,
    /// Extracted upstream usage fields when reported.
    usage: Option<ParsedUsage>,
    /// Full raw `usage` JSON object from the final upstream chunk/response.
    raw_usage: Option<Value>,
    /// Non-standard numeric token counters extracted from `usage.*_details`.
    extra_tokens: BTreeMap<String, i64>,
    /// Whether telemetry has already been finalized and emitted.
    finalized: bool,
}

/// Parsed `OpenAI` `usage` block.
#[derive(Debug, Clone, Default)]
struct ParsedUsage {
    /// Prompt tokens.
    prompt: i64,
    /// Completion tokens.
    completion: i64,
    /// Cached read tokens.
    cache_read: i64,
    /// Whether this usage object contained a cache-read counter.
    cache_read_reported: bool,
    /// Cache creation tokens.
    cache_creation: i64,
    /// Reasoning tokens.
    reasoning: i64,
    /// Combined total tokens.
    combined_total: i64,
}

impl StreamTelemetryTracker {
    /// Creates a new tracker for a single upstream request attempt.
    #[must_use]
    pub const fn new(meta: InspectionMetadata) -> Self {
        Self {
            meta,
            line_buffer: Vec::new(),
            t_first_token: None,
            t_last_token: None,
            saw_reasoning_delta: false,
            output_chars: 0,
            finish_reason: None,
            usage: None,
            raw_usage: None,
            extra_tokens: BTreeMap::new(),
            finalized: false,
        }
    }

    /// Processes an incoming SSE byte chunk, rewriting `"model"` inside `data: {...}`
    /// lines if `rewrite_response_model` is enabled, and returns transformed bytes
    /// ready to forward immediately downstream.
    pub fn process_sse_chunk(&mut self, chunk: &[u8]) -> Bytes {
        self.process_sse_bytes(Bytes::copy_from_slice(chunk))
    }

    /// Zero-copy-capable SSE processor taking ownership of `Bytes` chunks.
    ///
    /// When `rewrite_response_model` is `false`, returns `chunk` untouched without
    /// allocating an output buffer or copying bytes.
    pub fn process_sse_bytes(&mut self, chunk: Bytes) -> Bytes {
        let now = Instant::now();

        if !self.meta.rewrite_response_model {
            if self.line_buffer.is_empty() {
                let mut start = 0usize;
                for (i, &b) in chunk.iter().enumerate() {
                    if b == b'\n' || b == b'\r' {
                        if i > start
                            && let Ok(line_str) = std::str::from_utf8(&chunk[start..i])
                        {
                            self.inspect_sse_line_readonly(line_str, now);
                        }
                        start = i + 1;
                    }
                }
                if start < chunk.len() {
                    self.line_buffer.extend_from_slice(&chunk[start..]);
                }
                return chunk;
            }

            let mut buf = std::mem::take(&mut self.line_buffer);
            buf.extend_from_slice(&chunk);
            let mut cursor = 0usize;
            while let Some(rel) = buf[cursor..].iter().position(|&b| b == b'\n' || b == b'\r') {
                let end = cursor + rel;
                if end > cursor
                    && let Ok(line_str) = std::str::from_utf8(&buf[cursor..end])
                {
                    self.inspect_sse_line_readonly(line_str, now);
                }
                cursor = end + 1;
            }
            if cursor < buf.len() {
                buf.drain(..cursor);
                self.line_buffer = buf;
            }
            return chunk;
        }

        let mut buf = std::mem::take(&mut self.line_buffer);
        buf.extend_from_slice(&chunk);
        let mut output = Vec::with_capacity(chunk.len() + 64);
        let mut cursor = 0usize;

        while let Some(rel) = buf[cursor..].iter().position(|&b| b == b'\n' || b == b'\r') {
            let newline_pos = cursor + rel;
            let delimiter = buf[newline_pos];
            let line_slice = &buf[cursor..newline_pos];

            if let Ok(line_str) = std::str::from_utf8(line_slice)
                && let Some(rewritten) = self.inspect_sse_line_rewrite(line_str, now)
            {
                output.extend_from_slice(rewritten.as_bytes());
            } else {
                output.extend_from_slice(line_slice);
            }
            output.push(delimiter);
            cursor = newline_pos + 1;
        }
        if cursor < buf.len() {
            buf.drain(..cursor);
            self.line_buffer = buf;
        }

        Bytes::from(output)
    }

    /// Flushes any trailing incomplete SSE line when the upstream stream closes.
    pub fn finish_sse_tail(&mut self) -> Bytes {
        if self.line_buffer.is_empty() {
            return Bytes::new();
        }
        let now = Instant::now();
        let remaining = std::mem::take(&mut self.line_buffer);
        if let Ok(line_str) = std::str::from_utf8(&remaining) {
            if self.meta.rewrite_response_model {
                if let Some(rewritten) = self.inspect_sse_line_rewrite(line_str, now) {
                    return Bytes::from(rewritten.into_bytes());
                }
                return Bytes::from(remaining);
            }
            self.inspect_sse_line_readonly(line_str, now);
        }
        if self.meta.rewrite_response_model {
            Bytes::from(remaining)
        } else {
            Bytes::new()
        }
    }

    /// Inspects a complete non-streaming JSON response body, updates metrics, and
    /// rewrites `"model"` if configured.
    pub fn process_json_response(&mut self, raw_bytes: &[u8]) -> Bytes {
        let now = Instant::now();

        let Ok(mut val) = serde_json::from_slice::<Value>(raw_bytes) else {
            return Bytes::copy_from_slice(raw_bytes);
        };

        self.extract_from_json_value(&val, now, false);

        if self.meta.rewrite_response_model
            && let Some(obj) = val.as_object_mut()
            && obj.contains_key("model")
        {
            obj.insert(
                "model".to_string(),
                Value::String(self.meta.call_model_slug.clone()),
            );
            if let Ok(serialized) = serde_json::to_vec(&val) {
                return Bytes::from(serialized);
            }
        }

        Bytes::copy_from_slice(raw_bytes)
    }

    /// Finalizes timing and usage metrics and builds a `RequestLogRecord`.
    /// Returns `None` if already finalized.
    #[allow(clippy::too_many_lines)]
    pub fn finalize(
        &mut self,
        error_message: Option<String>,
        response_body: Option<Value>,
    ) -> Option<(InspectedMetrics, RequestLogRecord)> {
        if self.finalized {
            return None;
        }
        self.finalized = true;

        let t_end = Instant::now();
        let total_duration_ms = t_end
            .saturating_duration_since(self.meta.t_start)
            .as_secs_f64()
            * 1000.0;
        let (ttft_ms, generation_duration_ms) = self.compute_timings(t_end, total_duration_ms);
        let (input, output, cache_read, cache_creation, reasoning, total, token_source) =
            self.compute_token_accounting();

        let decode_output = if reasoning > 0 && !self.saw_reasoning_delta {
            output.saturating_sub(reasoning)
        } else {
            output
        };

        #[allow(clippy::cast_precision_loss)]
        let decode_tps =
            if self.meta.is_stream && generation_duration_ms >= 50.0 && decode_output >= 2 {
                (decode_output as f64) / (generation_duration_ms / 1000.0)
            } else {
                0.0
            };
        #[allow(clippy::cast_precision_loss)]
        let e2e_tps = if total_duration_ms > 0.1 && output > 0 {
            (output as f64) / (total_duration_ms / 1000.0)
        } else {
            0.0
        };

        let metrics = InspectedMetrics {
            input_tokens: input,
            output_tokens: output,
            cache_read_tokens: cache_read,
            cache_creation_tokens: cache_creation,
            reasoning_tokens: reasoning,
            total_tokens: total,
            ttft_ms,
            total_duration_ms,
            generation_duration_ms,
            decode_tps,
            e2e_tps,
            finish_reason: self.finish_reason.clone(),
            token_source: token_source.clone(),
        };

        let record = RequestLogRecord {
            request_uid: self.meta.request_uid,
            parent_request_uid: Some(self.meta.parent_request_uid),
            attempt_index: self.meta.attempt_index,
            started_at: self.meta.started_at,
            created_at: Utc::now(),
            interrupted: error_message.is_some(),
            raw_usage: self.raw_usage.clone(),
            catalog_snapshot: self.meta.catalog_snapshot.clone(),
            project_id: self.meta.project_id.clone(),
            call_model_id: self.meta.call_model_id.clone(),
            provider_id: self.meta.provider_id.clone(),
            model_id: self.meta.model_id.clone(),
            route_rule_id: self.meta.route_rule_id.clone(),
            is_stream: self.meta.is_stream,
            status_code: self.meta.status_code,
            upstream_status_code: Some(self.meta.status_code),
            upstream_outcome: Some(if error_message.is_some() {
                "stream_error".to_string()
            } else if (200..300).contains(&self.meta.status_code) {
                "success".to_string()
            } else {
                "http_error".to_string()
            }),
            downstream_status_code: Some(if error_message.is_some() {
                502
            } else {
                self.meta.status_code
            }),
            downstream_outcome: Some(if error_message.is_some() {
                "error".to_string()
            } else if (200..300).contains(&self.meta.status_code) {
                "delivered".to_string()
            } else {
                "error".to_string()
            }),
            input_tokens: input,
            output_tokens: output,
            cache_read_tokens: cache_read,
            cache_read_reported: self.usage.as_ref().map(|usage| usage.cache_read_reported),
            cache_creation_tokens: cache_creation,
            reasoning_tokens: reasoning,
            total_tokens: total,
            extra_tokens: self.extra_tokens.clone(),
            ttft_ms,
            first_token_observed: Some(self.t_first_token.is_some()),
            total_duration_ms,
            generation_duration_ms,
            decode_tps,
            e2e_tps,
            gateway_overhead_ms: self.meta.gateway_overhead_ms,
            routing_ms: self.meta.routing_ms,
            attempt_prep_ms: self.meta.attempt_prep_ms,
            upstream_header_ms: self.meta.upstream_header_ms,
            finish_reason: self.finish_reason.clone(),
            reasoning_effort: self.meta.reasoning_effort.clone(),
            token_source,
            script_state: self.meta.script_state.clone(),
            error_message,
            request_headers: self.meta.request_headers.clone(),
            request_body: self.meta.request_body.clone(),
            response_body,
        };

        Some((metrics, record))
    }

    /// Computes `(ttft_ms, generation_duration_ms)` from recorded instants.
    fn compute_timings(&self, _t_end: Instant, total_duration_ms: f64) -> (f64, f64) {
        if !self.meta.is_stream {
            return (0.0, 0.0);
        }
        if let Some(t_first) = self.t_first_token {
            let ttft = t_first
                .saturating_duration_since(self.meta.t_start)
                .as_secs_f64()
                * 1000.0;
            let gen_ms = self
                .t_last_token
                .filter(|&t_last| t_last > t_first)
                .map_or(0.0, |t_last| {
                    t_last.saturating_duration_since(t_first).as_secs_f64() * 1000.0
                });
            (ttft, gen_ms)
        } else {
            (total_duration_ms, 0.0)
        }
    }

    /// Resolves token counts from upstream `usage` or falls back to char-based estimation.
    fn compute_token_accounting(&self) -> (i64, i64, i64, i64, i64, i64, String) {
        if let Some(u) = &self.usage {
            let total = if u.combined_total > 0 {
                u.combined_total
            } else {
                u.prompt.saturating_add(u.completion)
            };
            return (
                u.prompt,
                u.completion,
                u.cache_read,
                u.cache_creation,
                u.reasoning,
                total,
                "upstream_usage".to_string(),
            );
        }

        let est_in = if self.meta.estimated_input_chars > 0 {
            i64::try_from((self.meta.estimated_input_chars / 4).max(1)).unwrap_or(1)
        } else {
            0
        };
        let est_out = if self.output_chars > 0 {
            i64::try_from((self.output_chars / 4).max(1)).unwrap_or(1)
        } else {
            0
        };
        (
            est_in,
            est_out,
            0,
            0,
            0,
            est_in + est_out,
            "fallback_estimated".to_string(),
        )
    }

    /// Inspects a single SSE line (`data: {...}`) without rewriting or allocating a full JSON DOM.
    fn inspect_sse_line_readonly(&mut self, line: &str, now: Instant) {
        let trimmed = line.trim();
        let Some(data_payload) = trimmed.strip_prefix("data:").map(str::trim_start) else {
            return;
        };
        if data_payload == "[DONE]" || data_payload.is_empty() {
            return;
        }
        if let Ok(probe) = serde_json::from_str::<SseChunkProbe<'_>>(data_payload) {
            self.extract_from_sse_probe(&probe, now);
        }
    }

    /// Inspects a single SSE line (`data: {...}`), returning a rewritten `data: ...` line
    /// when `rewrite_response_model` changed the payload.
    fn inspect_sse_line_rewrite(&mut self, line: &str, now: Instant) -> Option<String> {
        let trimmed = line.trim();
        let data_payload = trimmed.strip_prefix("data:").map(str::trim_start)?;

        if data_payload == "[DONE]" || data_payload.is_empty() {
            return None;
        }

        if let Ok(probe) = serde_json::from_str::<SseChunkProbe<'_>>(data_payload) {
            self.extract_from_sse_probe(&probe, now);
            if let Some(rewritten) =
                rewrite_top_level_model_json(data_payload, &self.meta.call_model_slug)
            {
                return Some(format!("data: {rewritten}"));
            }
            return None;
        }

        let mut val: Value = serde_json::from_str(data_payload).ok()?;
        self.extract_from_json_value(&val, now, true);

        if let Some(obj) = val.as_object_mut()
            && obj.contains_key("model")
        {
            obj.insert(
                "model".to_string(),
                Value::String(self.meta.call_model_slug.clone()),
            );
            if let Ok(encoded) = serde_json::to_string(&val) {
                return Some(format!("data: {encoded}"));
            }
        }
        None
    }

    /// Extracts telemetry from a lightweight borrowed `SseChunkProbe` without full DOM allocation.
    fn extract_from_sse_probe(&mut self, probe: &SseChunkProbe<'_>, now: Instant) {
        let mut all_have_finish_reason = true;
        if let Some(choices) = &probe.choices {
            for choice in choices {
                if let Some(reason) = choice.finish_reason.filter(|r| !r.is_empty()) {
                    self.finish_reason = Some(reason.to_string());
                } else {
                    all_have_finish_reason = false;
                }

                if let Some(delta) = &choice.delta {
                    if delta.reasoning_content.is_some_and(|s| !s.is_empty())
                        || delta.reasoning.is_some_and(|s| !s.is_empty())
                    {
                        self.saw_reasoning_delta = true;
                    }
                    let chars = count_probe_chars(delta);
                    if chars > 0 {
                        if self.t_first_token.is_none() {
                            self.t_first_token = Some(now);
                        }
                        self.t_last_token = Some(now);
                        self.output_chars = self.output_chars.saturating_add(chars);
                    }
                }
            }
        }

        if let Some(raw_usage) = probe.usage
            && let Ok(usage_val) = serde_json::from_str::<Value>(raw_usage.get())
            && let Some(usage) = usage_val.as_object()
        {
            let is_final = probe
                .choices
                .as_ref()
                .is_some_and(|choices| choices.is_empty() || all_have_finish_reason);
            if is_final {
                self.raw_usage = Some(Value::Object(usage.clone()));
            }
            self.record_usage_object(usage);
        }
    }

    /// Records `OpenAI` usage counters from a parsed `usage` JSON object.
    fn record_usage_object(&mut self, usage: &serde_json::Map<String, Value>) {
        let input_tokens = usage
            .get("prompt_tokens")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let output_tokens = usage
            .get("completion_tokens")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let total_tokens = usage
            .get("total_tokens")
            .and_then(Value::as_i64)
            .unwrap_or_else(|| input_tokens.saturating_add(output_tokens));

        let cache_read_tokens = usage
            .get("prompt_tokens_details")
            .and_then(|d| d.get("cached_tokens"))
            .and_then(Value::as_i64)
            .or_else(|| usage.get("prompt_cache_hit_tokens").and_then(Value::as_i64));

        let cache_creation_tokens = usage
            .get("prompt_tokens_details")
            .and_then(|d| {
                d.get("cache_write_tokens")
                    .or_else(|| d.get("cache_creation_tokens"))
            })
            .and_then(Value::as_i64)
            .unwrap_or(0);

        let reasoning_tokens = usage
            .get("completion_tokens_details")
            .and_then(|d| d.get("reasoning_tokens"))
            .and_then(Value::as_i64)
            .unwrap_or(0);

        for detail_key in ["prompt_tokens_details", "completion_tokens_details"] {
            if let Some(details) = usage.get(detail_key).and_then(Value::as_object) {
                for (k, v) in details {
                    if matches!(
                        k.as_str(),
                        "cached_tokens"
                            | "cache_write_tokens"
                            | "cache_creation_tokens"
                            | "reasoning_tokens"
                    ) {
                        continue;
                    }
                    if let Some(count) = v.as_i64()
                        && count > 0
                    {
                        self.extra_tokens.insert(k.clone(), count);
                    }
                }
            }
        }

        self.usage = Some(ParsedUsage {
            prompt: input_tokens,
            completion: output_tokens,
            cache_read: cache_read_tokens.unwrap_or(0),
            cache_read_reported: cache_read_tokens.is_some(),
            cache_creation: cache_creation_tokens,
            reasoning: reasoning_tokens,
            combined_total: total_tokens,
        });
    }

    /// Extracts delta content length, first-token timestamp, finish reason, and usage
    /// counters from a parsed `OpenAI` JSON payload.
    fn extract_from_json_value(&mut self, val: &Value, now: Instant, is_sse: bool) {
        if let Some(choices) = val.get("choices").and_then(Value::as_array) {
            for choice in choices {
                if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str)
                    && !reason.is_empty()
                {
                    self.finish_reason = Some(reason.to_string());
                }

                if is_sse {
                    if let Some(delta) = choice.get("delta") {
                        if delta
                            .get("reasoning_content")
                            .and_then(Value::as_str)
                            .is_some_and(|s| !s.is_empty())
                            || delta
                                .get("reasoning")
                                .and_then(Value::as_str)
                                .is_some_and(|s| !s.is_empty())
                        {
                            self.saw_reasoning_delta = true;
                        }
                        let chars = count_delta_chars(delta);
                        if chars > 0 {
                            if self.t_first_token.is_none() {
                                self.t_first_token = Some(now);
                            }
                            self.t_last_token = Some(now);
                            self.output_chars = self.output_chars.saturating_add(chars);
                        }
                    }
                } else if let Some(message) = choice.get("message") {
                    self.output_chars =
                        self.output_chars.saturating_add(count_delta_chars(message));
                }
            }
        }

        if let Some(usage) = val.get("usage").and_then(Value::as_object) {
            if !is_sse
                || val
                    .get("choices")
                    .and_then(Value::as_array)
                    .is_some_and(|choices| {
                        choices.is_empty()
                            || choices.iter().all(|choice| {
                                choice.get("finish_reason").is_some_and(Value::is_string)
                            })
                    })
            {
                self.raw_usage = Some(Value::Object(usage.clone()));
            }
            self.record_usage_object(usage);
        }
    }
}

/// Lightweight borrowed SSE chunk projection avoiding full `serde_json::Value` DOM allocation.
#[derive(Debug, Deserialize)]
struct SseChunkProbe<'a> {
    /// Optional `choices` array.
    #[serde(default, borrow)]
    choices: Option<Vec<SseChoiceProbe<'a>>>,
    /// Optional raw `usage` object.
    #[serde(default, borrow)]
    usage: Option<&'a RawValue>,
}

/// Lightweight borrowed SSE choice projection.
#[derive(Debug, Deserialize)]
struct SseChoiceProbe<'a> {
    /// Optional finish reason.
    #[serde(default, borrow)]
    finish_reason: Option<&'a str>,
    /// Optional delta payload.
    #[serde(default, borrow)]
    delta: Option<SseDeltaProbe<'a>>,
}

/// Lightweight borrowed SSE delta projection.
#[derive(Debug, Deserialize)]
struct SseDeltaProbe<'a> {
    /// Assistant content text.
    #[serde(default, borrow)]
    content: Option<&'a str>,
    /// Reasoning content text.
    #[serde(default, borrow)]
    reasoning_content: Option<&'a str>,
    /// Alternative reasoning text field.
    #[serde(default, borrow)]
    reasoning: Option<&'a str>,
    /// Optional raw `tool_calls` array.
    #[serde(default, borrow)]
    tool_calls: Option<Vec<&'a RawValue>>,
}

/// Counts emitted characters inside a borrowed `SseDeltaProbe`.
fn count_probe_chars(delta: &SseDeltaProbe<'_>) -> usize {
    let mut chars = 0usize;
    if let Some(c) = delta.content {
        chars = chars.saturating_add(c.chars().count());
    }
    if let Some(r) = delta.reasoning_content {
        chars = chars.saturating_add(r.chars().count());
    }
    if let Some(r) = delta.reasoning {
        chars = chars.saturating_add(r.chars().count());
    }
    if let Some(tc) = &delta.tool_calls
        && !tc.is_empty()
    {
        chars = chars.saturating_add(tc.iter().map(|v| v.get().chars().count()).sum::<usize>());
    }
    chars
}

/// Splices a new `"model"` string value at top-level JSON object depth without full DOM round-trip.
///
/// Returns `None` if `"model"` is absent at top level or not a JSON string/scalar, letting caller
/// skip or fall back cleanly.
fn rewrite_top_level_model_json(json_str: &str, new_model: &str) -> Option<String> {
    let bytes = json_str.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    while i < len && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if i >= len || bytes[i] != b'{' {
        return None;
    }
    i += 1;
    let mut depth = 1usize;

    while i < len {
        let b = bytes[i];
        if b == b'"' {
            let str_start = i;
            i += 1;
            let mut has_escape = false;
            while i < len {
                if bytes[i] == b'\\' {
                    has_escape = true;
                    i += 2;
                    continue;
                }
                if bytes[i] == b'"' {
                    break;
                }
                i += 1;
            }
            if i >= len {
                return None;
            }
            let str_end = i + 1;
            i = str_end;

            if depth == 1 && !has_escape && &json_str[str_start..str_end] == "\"model\"" {
                let mut k = i;
                while k < len && bytes[k].is_ascii_whitespace() {
                    k += 1;
                }
                if k < len && bytes[k] == b':' {
                    k += 1;
                    while k < len && bytes[k].is_ascii_whitespace() {
                        k += 1;
                    }
                    if k < len && bytes[k] == b'"' {
                        let val_start = k;
                        k += 1;
                        while k < len {
                            if bytes[k] == b'\\' {
                                k += 2;
                                continue;
                            }
                            if bytes[k] == b'"' {
                                break;
                            }
                            k += 1;
                        }
                        if k >= len {
                            return None;
                        }
                        let val_end = k + 1;
                        let encoded_model = serde_json::to_string(new_model).ok()?;
                        let mut out = String::with_capacity(
                            json_str.len() - (val_end - val_start) + encoded_model.len(),
                        );
                        out.push_str(&json_str[..val_start]);
                        out.push_str(&encoded_model);
                        out.push_str(&json_str[val_end..]);
                        return Some(out);
                    }
                }
            }
            continue;
        }
        match b {
            b'{' | b'[' => depth += 1,
            b'}' | b']' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    break;
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Counts emitted characters inside an `OpenAI` `delta` or `message` object for token estimation
/// and first-token detection.
fn count_delta_chars(obj: &Value) -> usize {
    let mut chars = 0usize;
    if let Some(c) = obj.get("content").and_then(Value::as_str) {
        chars = chars.saturating_add(c.chars().count());
    }
    if let Some(r) = obj.get("reasoning_content").and_then(Value::as_str) {
        chars = chars.saturating_add(r.chars().count());
    }
    if let Some(r) = obj.get("reasoning").and_then(Value::as_str) {
        chars = chars.saturating_add(r.chars().count());
    }
    if let Some(tc) = obj.get("tool_calls").and_then(Value::as_array)
        && !tc.is_empty()
    {
        chars = chars.saturating_add(
            tc.iter()
                .map(|v| v.to_string().chars().count())
                .sum::<usize>(),
        );
    }
    chars
}

/// Callback signature executed when a stream completes or drops early.
pub type CompletionCallback = Arc<dyn Fn(RequestLogRecord) + Send + Sync>;

/// `futures::Stream` wrapper transparently inspecting SSE byte chunks without buffering
/// the entire stream, finalizing telemetry and updating `MetricsCache` on completion/drop.
pub struct InspectedByteStream<S> {
    /// Upstream byte stream.
    inner: Pin<Box<S>>,
    /// Telemetry tracker.
    tracker: Arc<Mutex<StreamTelemetryTracker>>,
    /// Live metrics cache updated on completion.
    metrics_cache: MetricsCache,
    /// Callback invoked once with the finalized `RequestLogRecord`.
    on_complete: CompletionCallback,
    /// Emits trailing buffered line once when upstream stream ends.
    tail_flushed: bool,
}

impl<S> std::fmt::Debug for InspectedByteStream<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InspectedByteStream")
            .finish_non_exhaustive()
    }
}

impl<S> InspectedByteStream<S> {
    /// Wraps an upstream byte stream with zero-delay SSE telemetry inspection.
    #[must_use]
    pub fn new(
        inner: S,
        meta: InspectionMetadata,
        metrics_cache: MetricsCache,
        on_complete: CompletionCallback,
    ) -> Self {
        Self {
            inner: Box::pin(inner),
            tracker: Arc::new(Mutex::new(StreamTelemetryTracker::new(meta))),
            metrics_cache,
            on_complete,
            tail_flushed: false,
        }
    }

    /// Finalizes and dispatches telemetry once.
    fn emit_final(&self, error_message: Option<String>) {
        let Ok(mut guard) = self.tracker.lock() else {
            return;
        };
        let pid = guard.meta.provider_id.clone();
        let mid = guard.meta.model_id.clone();
        let status = guard.meta.status_code;
        if let Some((metrics, record)) = guard.finalize(error_message, None) {
            if let Some(rt) = &guard.meta.runtime_metrics
                && record.interrupted
            {
                rt.counters
                    .outbound_sse_interrupted
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            self.metrics_cache.record(
                &pid,
                &mid,
                MetricSample {
                    timestamp: record.created_at,
                    decode_tps: metrics.decode_tps,
                    ttft_ms: metrics.ttft_ms,
                    is_error: status >= 400,
                },
            );
            (self.on_complete)(record);
        }
    }
}

impl<S, E> Stream for InspectedByteStream<S>
where
    S: Stream<Item = Result<Bytes, E>>,
    E: std::error::Error + Send + Sync + 'static,
{
    type Item = Result<Bytes, std::io::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.tail_flushed {
            return Poll::Ready(None);
        }

        match self.inner.as_mut().poll_next(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Some(Ok(chunk))) => {
                let out = if let Ok(mut guard) = self.tracker.lock() {
                    if let Some(rt) = &guard.meta.runtime_metrics {
                        rt.counters.outbound_resp_bytes.fetch_add(
                            u64::try_from(chunk.len()).unwrap_or(0),
                            std::sync::atomic::Ordering::Relaxed,
                        );
                    }
                    guard.process_sse_bytes(chunk)
                } else {
                    chunk
                };
                Poll::Ready(Some(Ok(out)))
            }
            Poll::Ready(Some(Err(err))) => {
                let msg = format!("upstream stream interrupted: {:#}", anyhow::Error::new(err));
                self.emit_final(Some(msg.clone()));
                self.tail_flushed = true;
                Poll::Ready(Some(Err(std::io::Error::other(msg))))
            }
            Poll::Ready(None) => {
                let tail = if let Ok(mut guard) = self.tracker.lock() {
                    guard.finish_sse_tail()
                } else {
                    Bytes::new()
                };
                self.emit_final(None);
                self.tail_flushed = true;
                if tail.is_empty() {
                    Poll::Ready(None)
                } else {
                    Poll::Ready(Some(Ok(tail)))
                }
            }
        }
    }
}

impl<S> Drop for InspectedByteStream<S> {
    fn drop(&mut self) {
        // Ensure telemetry is recorded even if the downstream client disconnects mid-stream.
        self.emit_final(Some("client closed SSE stream early".to_string()));
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::assert_is_empty, clippy::similar_names)]
mod tests {
    use std::thread;
    use std::time::Duration;

    use futures::StreamExt;
    use serde_json::json;

    use super::*;
    use crate::config::MetricsConfig;

    fn test_meta(is_stream: bool, rewrite_model: bool) -> InspectionMetadata {
        InspectionMetadata {
            request_uid: Uuid::new_v4(),
            parent_request_uid: Uuid::new_v4(),
            attempt_index: 1,
            project_id: "prj_11111111".to_string(),
            call_model_id: "cml_11111111".to_string(),
            call_model_slug: "smart-coder".to_string(),
            provider_id: "prv_11111111".to_string(),
            model_id: "mdl_11111111".to_string(),
            route_rule_id: Some("rte_11111111".to_string()),
            status_code: 200,
            is_stream,
            rewrite_response_model: rewrite_model,
            estimated_input_chars: 120,
            reasoning_effort: Some("xhigh".to_string()),
            script_state: json!({}),
            request_headers: None,
            request_body: None,
            t_start: Instant::now(),
            started_at: Utc::now(),
            catalog_snapshot: None,
            gateway_overhead_ms: 0.0,
            routing_ms: 0.0,
            attempt_prep_ms: 0.0,
            upstream_header_ms: 0.0,
            runtime_metrics: None,
        }
    }

    #[test]
    fn sse_event_framer_handles_arbitrary_chunks_and_multiline_events() {
        let mut framer = SseEventFramer::new(128);
        assert!(framer.push(b"event: message\r").unwrap().is_empty());
        assert!(
            framer
                .push(b"\ndata: first\ndata: second\r\n")
                .unwrap()
                .is_empty()
        );
        let frames = framer.push(b"\r\ndata: [DONE]\n\n").unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!(
            frames[0],
            b"event: message\r\ndata: first\ndata: second\r\n\r\n"
        );
        assert_eq!(frames[1], b"data: [DONE]\n\n");
        assert!(framer.finish().is_none());
    }

    #[test]
    fn sse_event_framer_supports_lf_cr_and_unterminated_tail() {
        let mut framer = SseEventFramer::new(64);
        let frames = framer.push(b": keepalive\r\rdata: partial\n").unwrap();
        assert_eq!(frames, vec![b": keepalive\r\r".to_vec()]);
        assert_eq!(framer.finish(), Some(b"data: partial\n".to_vec()));
    }

    #[test]
    fn sse_event_framer_does_not_treat_split_crlf_as_an_empty_line() {
        let mut framer = SseEventFramer::new(64);
        assert!(framer.push(b"data: payload\r").unwrap().is_empty());
        assert!(framer.push(b"\n\r").unwrap().is_empty());
        let frames = framer.push(b"\n").unwrap();
        assert_eq!(frames, vec![b"data: payload\r\n\r\n".to_vec()]);
    }

    #[test]
    fn sse_event_framer_rejects_oversized_complete_and_partial_events() {
        let mut framer = SseEventFramer::new(8);
        assert!(framer.push(b"data: too long\n\n").is_err());
        let mut framer = SseEventFramer::new(8);
        assert!(framer.push(b"data: 1234").is_err());
    }

    #[test]
    fn cache_read_reporting_distinguishes_zero_from_missing() {
        for (usage, expected) in [
            (
                r#"{"prompt_tokens":10,"completion_tokens":2,"prompt_tokens_details":{"cached_tokens":0}}"#,
                Some(true),
            ),
            (r#"{"prompt_tokens":10,"completion_tokens":2}"#, Some(false)),
            (
                r#"{"prompt_tokens":10,"completion_tokens":2,"prompt_cache_hit_tokens":4}"#,
                Some(true),
            ),
        ] {
            let mut tracker = StreamTelemetryTracker::new(test_meta(true, false));
            let chunk = format!("data: {{\"choices\":[],\"usage\":{usage}}}\n\n");
            tracker.process_sse_chunk(chunk.as_bytes());
            let (_, record) = tracker.finalize(None, None).unwrap();
            assert_eq!(record.cache_read_reported, expected);
        }
        let mut tracker = StreamTelemetryTracker::new(test_meta(true, false));
        let (_, record) = tracker.finalize(None, None).unwrap();
        assert_eq!(record.cache_read_reported, None);
    }

    #[test]
    fn sse_inspector_tracks_ttft_decode_tps_usage_and_model_rewrite() {
        let mut tracker = StreamTelemetryTracker::new(test_meta(true, true));
        thread::sleep(Duration::from_millis(60));

        let c1 = tracker.process_sse_chunk(
            b"data: {\"id\":\"1\",\"model\":\"qwen3.8-max\",\"choices\":[{\"delta\":{\"content\":\"Hello \"}}]}\n\n",
        );
        let c1_str = String::from_utf8_lossy(&c1);
        assert!(c1_str.contains("\"model\":\"smart-coder\""));

        thread::sleep(Duration::from_millis(60));
        let _c2 = tracker.process_sse_chunk(
            b"data: {\"id\":\"1\",\"model\":\"qwen3.8-max\",\"choices\":[{\"delta\":{\"content\":\"world!\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":100,\"completion_tokens\":20,\"total_tokens\":120,\"prompt_tokens_details\":{\"cached_tokens\":40},\"completion_tokens_details\":{\"reasoning_tokens\":8}}}\n\ndata: [DONE]\n\n",
        );

        let finalized = tracker.finalize(None, None);
        assert!(finalized.is_some());
        if let Some((metrics, rec)) = finalized {
            assert_eq!(metrics.input_tokens, 100);
            assert_eq!(metrics.output_tokens, 20);
            assert_eq!(metrics.cache_read_tokens, 40);
            assert_eq!(metrics.reasoning_tokens, 8);
            assert_eq!(metrics.token_source, "upstream_usage");
            assert_eq!(metrics.finish_reason.as_deref(), Some("stop"));
            // TTFT >= 50ms, generation >= 50ms, hidden reasoning excluded from decode_tps
            assert!(metrics.ttft_ms >= 45.0);
            assert!(metrics.generation_duration_ms >= 50.0);
            assert!(metrics.decode_tps > 0.0);
            assert!(metrics.e2e_tps > 0.0);
            assert_eq!(rec.model_id, "mdl_11111111");
        }
    }

    #[test]
    fn sse_inspector_handles_hidden_vs_streamed_reasoning_and_short_bursts() {
        // Hidden reasoning: reasoning_tokens excluded from decode_tps, included in e2e_tps
        let mut hidden = StreamTelemetryTracker::new(test_meta(true, false));
        thread::sleep(Duration::from_millis(20));
        let _ =
            hidden.process_sse_chunk(b"data: {\"choices\":[{\"delta\":{\"content\":\"A\"}}]}\n\n");
        thread::sleep(Duration::from_millis(60));
        let _ = hidden.process_sse_chunk(
            b"data: {\"choices\":[{\"delta\":{\"content\":\"B\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":100,\"completion_tokens_details\":{\"reasoning_tokens\":80}}}\n\n",
        );
        let hidden_res = hidden.finalize(None, None);
        assert!(hidden_res.is_some());
        if let Some((hidden_m, _)) = hidden_res {
            let hidden_expected = 20.0 / (hidden_m.generation_duration_ms / 1000.0);
            assert!((hidden_m.decode_tps - hidden_expected).abs() < 1e-6);
        }

        // Streamed reasoning: all completion_tokens included in decode_tps
        let mut streamed = StreamTelemetryTracker::new(test_meta(true, false));
        thread::sleep(Duration::from_millis(20));
        let _ = streamed.process_sse_chunk(
            b"data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"think\"}}]}\n\n",
        );
        thread::sleep(Duration::from_millis(60));
        let _ = streamed.process_sse_chunk(
            b"data: {\"choices\":[{\"delta\":{\"content\":\"ans\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":100,\"completion_tokens_details\":{\"reasoning_tokens\":80}}}\n\n",
        );
        let streamed_res = streamed.finalize(None, None);
        assert!(streamed_res.is_some());
        if let Some((streamed_m, streamed_record)) = streamed_res {
            assert_eq!(streamed_record.first_token_observed, Some(true));
            let streamed_expected = 100.0 / (streamed_m.generation_duration_ms / 1000.0);
            assert!((streamed_m.decode_tps - streamed_expected).abs() < 1e-6);
        }

        // Single-chunk burst (< 50ms generation): decode_tps suppressed to 0.0
        let mut burst = StreamTelemetryTracker::new(test_meta(true, false));
        let _ = burst.process_sse_chunk(
            b"data: {\"choices\":[{\"delta\":{\"content\":\"instant\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":50}}\n\n",
        );
        let burst_res = burst.finalize(None, None);
        assert!(burst_res.is_some());
        if let Some((burst_m, _)) = burst_res {
            assert!(burst_m.decode_tps.abs() < f64::EPSILON);
        }

        // Non-streaming: ttft_ms and decode_tps stay 0.0, e2e_tps > 0.0
        let mut non_stream = StreamTelemetryTracker::new(test_meta(false, false));
        thread::sleep(Duration::from_millis(15));
        let _ = non_stream.process_json_response(
            br#"{"choices":[{"message":{"content":"ok"}}],"usage":{"prompt_tokens":10,"completion_tokens":20}}"#,
        );
        let ns_res = non_stream.finalize(None, None);
        assert!(ns_res.is_some());
        if let Some((ns_m, ns_record)) = ns_res {
            assert_eq!(ns_record.first_token_observed, Some(false));
            assert!(ns_m.ttft_ms.abs() < f64::EPSILON);
            assert!(ns_m.decode_tps.abs() < f64::EPSILON);
            assert!(ns_m.e2e_tps > 0.0);
        }
    }

    #[test]
    fn first_token_observed_is_not_inferred_from_usage() {
        let mut tracker = StreamTelemetryTracker::new(test_meta(true, false));
        tracker.process_sse_chunk(
            b"data: {\"choices\":[],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":20}}\n\n",
        );
        assert!(
            tracker
                .finalize(None, None)
                .is_some_and(|(_, record)| record.first_token_observed == Some(false))
        );

        let mut tracker = StreamTelemetryTracker::new(test_meta(true, false));
        tracker.process_sse_chunk(b"data: {\"choices\":[{\"delta\":{\"content\":\"x\"}}]}\n\n");
        assert!(
            tracker
                .finalize(Some("stream interrupted".into()), None)
                .is_some_and(|(_, record)| record.first_token_observed == Some(true))
        );
    }

    #[test]
    fn billing_uses_only_the_final_sse_usage_chunk() {
        let mut tracker = StreamTelemetryTracker::new(test_meta(true, false));
        tracker.process_sse_chunk(b"data: {\"choices\":[{\"delta\":{\"content\":\"x\"}}],\"usage\":{\"prompt_tokens\":9,\"completion_tokens\":1,\"prompt_tokens_details\":{\"cached_tokens\":0}}}\n\n");
        let partial = tracker.finalize(None, None);
        assert!(partial.is_some_and(|(_, record)| record.raw_usage.is_none()));

        let mut tracker = StreamTelemetryTracker::new(test_meta(true, false));
        tracker.process_sse_chunk(b"data: {\"choices\":[],\"usage\":{\"prompt_tokens\":9,\"completion_tokens\":1,\"prompt_tokens_details\":{\"cached_tokens\":2,\"cache_write_tokens\":3}}}\n\n");
        let final_record = tracker.finalize(None, None);
        assert!(final_record.is_some_and(|(_, record)| {
            record.raw_usage.is_some()
                && record.cache_read_tokens == 2
                && record.cache_creation_tokens == 3
        }));

        let mut tracker = StreamTelemetryTracker::new(test_meta(true, false));
        tracker.process_sse_chunk(b"data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":9,\"completion_tokens\":1,\"prompt_tokens_details\":{\"cached_tokens\":2}}}\n\n");
        let final_record = tracker.finalize(None, None);
        assert!(final_record.is_some_and(|(_, record)| {
            record.raw_usage.is_some() && record.cache_read_tokens == 2
        }));
    }

    #[test]
    fn oversized_upstream_usage_does_not_overflow_telemetry() {
        let mut tracker = StreamTelemetryTracker::new(test_meta(false, false));
        tracker.process_json_response(br#"{"choices":[],"usage":{"prompt_tokens":9223372036854775807,"completion_tokens":1}}"#);
        let result = tracker.finalize(None, None);
        assert!(result.is_some_and(|(metrics, _)| metrics.total_tokens == i64::MAX));
    }

    #[test]
    fn sse_inspector_forwards_cr_terminated_lines_without_waiting_for_lf() {
        let mut tracker = StreamTelemetryTracker::new(test_meta(true, true));
        let first = tracker.process_sse_chunk(
            b"data: {\"model\":\"upstream\",\"choices\":[{\"delta\":{\"content\":\"hello\"}}]}\r",
        );
        assert!(String::from_utf8_lossy(&first).contains("\"model\":\"smart-coder\""));
        assert!(first.ends_with(b"\r"));

        let second = tracker.process_sse_chunk(b"\n\rdata: [DONE]\r\r");
        assert_eq!(second.as_ref(), b"\n\rdata: [DONE]\r\r");
        assert!(tracker.finish_sse_tail().is_empty());
    }

    #[test]
    fn sse_inspector_passes_partial_lines_through_when_not_rewriting() {
        let mut tracker = StreamTelemetryTracker::new(test_meta(true, false));
        let first = b"data: {\"choices\":[{\"delta\":{\"content\":\"hello";
        let second = b" world\"}}]}\r\n\r\ndata: [DONE]";
        assert_eq!(tracker.process_sse_chunk(first).as_ref(), first);
        assert_eq!(tracker.process_sse_chunk(second).as_ref(), second);
        assert!(tracker.finish_sse_tail().is_empty());
        let finalized = tracker.finalize(None, None);
        assert!(finalized.is_some());
        if let Some((metrics, _)) = finalized {
            assert_eq!(metrics.output_tokens, 2);
        }
    }

    #[tokio::test]
    #[allow(clippy::unwrap_used)]
    async fn interrupted_sse_records_the_underlying_error_once() {
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let output = Arc::clone(&recorded);
        let callback: CompletionCallback = Arc::new(move |record| {
            output.lock().unwrap().push(record);
        });
        let error = std::io::Error::other(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "upstream read timed out",
        ));
        let input = futures::stream::iter([Err::<Bytes, _>(error)]);
        let mut stream = InspectedByteStream::new(
            input,
            test_meta(true, false),
            MetricsCache::new(&MetricsConfig::default()),
            callback,
        );
        assert!(stream.next().await.unwrap().is_err());
        assert!(stream.next().await.is_none());
        drop(stream);

        let records = recorded.lock().unwrap();
        assert_eq!(records.len(), 1);
        assert!(
            records[0]
                .error_message
                .as_deref()
                .unwrap()
                .contains("upstream read timed out")
        );
    }

    #[test]
    fn sse_inspector_falls_back_to_char_estimation_when_stream_cuts_early() {
        let mut tracker = StreamTelemetryTracker::new(test_meta(true, false));
        thread::sleep(Duration::from_millis(10));
        let _ = tracker.process_sse_chunk(
            b"data: {\"choices\":[{\"delta\":{\"content\":\"1234567890123456\"}}]}\n\n",
        );

        let finalized = tracker.finalize(Some("connection reset".to_string()), None);
        assert!(finalized.is_some());
        if let Some((metrics, _)) = finalized {
            assert_eq!(metrics.token_source, "fallback_estimated");
            assert_eq!(metrics.input_tokens, 30); // 120 / 4
            assert_eq!(metrics.output_tokens, 4); // 16 / 4
        }
    }
}
