//! Non-streaming upstream delivery and response hooks.

use std::sync::Arc;

use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::Value;

use crate::catalog::RuntimeCatalog;
use crate::metrics_cache::MetricSample;
use crate::models::ScriptContext;
use crate::state::AppState;

use super::openai_error;
use super::response_hooks::{
    apply_response_headers, apply_response_hooks, response_hook_units, sanitized_upstream_context,
};
use super::stream_inspector::{InspectionMetadata, StreamTelemetryTracker};
use super::telemetry::finalize_response_error;

/// Authenticated response to upstream service failures must remain distinct from script failures.
/// Buffers and inspects a complete non-streaming upstream response.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(super) async fn buffer_json_response(
    state: &AppState,
    catalog: &Arc<RuntimeCatalog>,
    ctx: &ScriptContext,
    upstream_res: reqwest::Response,
    status: StatusCode,
    content_type: Option<&str>,
    meta: InspectionMetadata,
) -> Response {
    let upstream_context = sanitized_upstream_context(status, content_type, upstream_res.headers());
    let mut tracker = StreamTelemetryTracker::new(meta);
    let mut response_headers = HeaderMap::new();
    let initial_content_type = content_type
        .and_then(|value| HeaderValue::from_str(value).ok())
        .unwrap_or_else(|| HeaderValue::from_static("application/json"));
    response_headers.insert(
        HeaderName::from_static("content-type"),
        initial_content_type,
    );
    let header_units = match response_hook_units(catalog, ctx, "onResponseHeaders") {
        Ok(units) => units,
        Err(err) => {
            finalize_response_error(
                state,
                &mut tracker,
                format!("response header hook setup failed: {err:#}"),
            );
            return openai_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("Response header script setup failed: {err}"),
                "script_error",
            );
        }
    };
    let (response_headers, response_state, _buffer_mode) = match apply_response_headers(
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
            finalize_response_error(
                state,
                &mut tracker,
                format!("response header script error: {err:#}"),
            );
            return openai_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("Response header script failed: {err}"),
                "script_error",
            );
        }
    };
    let body_bytes = match upstream_res.bytes().await {
        Ok(b) => {
            state.runtime.counters.outbound_resp_bytes.fetch_add(
                u64::try_from(b.len()).unwrap_or(0),
                std::sync::atomic::Ordering::Relaxed,
            );
            b
        }
        Err(err) => {
            finalize_response_error(
                state,
                &mut tracker,
                format!("upstream response read failed: {err}"),
            );
            return openai_error(
                StatusCode::BAD_GATEWAY,
                &format!("Failed to read upstream body: {err}"),
                "upstream_read_error",
            );
        }
    };

    let rewritten = tracker.process_json_response(&body_bytes);
    let mut delivered_bytes = rewritten.to_vec();
    if status.is_success()
        && content_type.is_some_and(|value| value.to_ascii_lowercase().contains("application/json"))
    {
        let response_units = match response_hook_units(catalog, ctx, "onResponse") {
            Ok(units) => units,
            Err(err) => {
                finalize_response_error(
                    state,
                    &mut tracker,
                    format!("response hook setup failed: {err:#}"),
                );
                return openai_error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &format!("Response script setup failed: {err}"),
                    "script_error",
                );
            }
        };
        if !response_units.is_empty() {
            let original: Value = match serde_json::from_slice(&body_bytes) {
                Ok(value) => value,
                Err(err) => {
                    finalize_response_error(
                        state,
                        &mut tracker,
                        format!("onResponse requires valid JSON: {err}"),
                    );
                    return openai_error(
                        StatusCode::BAD_GATEWAY,
                        "Upstream returned invalid JSON for a configured response hook",
                        "script_error",
                    );
                }
            };
            match apply_response_hooks(
                state,
                ctx,
                &upstream_context,
                original,
                response_state,
                response_units,
            )
            .await
            {
                Ok(value) => {
                    let mut value = value;
                    if ctx.route.rewrite_response_model
                        && let Some(object) = value.as_object_mut()
                        && object.contains_key("model")
                    {
                        object.insert(
                            "model".to_string(),
                            Value::String(ctx.call_model.slug.clone()),
                        );
                    }
                    match serde_json::to_vec(&value) {
                        Ok(bytes) => delivered_bytes = bytes,
                        Err(err) => {
                            finalize_response_error(
                                state,
                                &mut tracker,
                                format!("onResponse result serialization failed: {err}"),
                            );
                            return openai_error(
                                StatusCode::INTERNAL_SERVER_ERROR,
                                "Script response action could not be serialized",
                                "script_error",
                            );
                        }
                    }
                }
                Err(err) => {
                    finalize_response_error(
                        state,
                        &mut tracker,
                        format!("response script error: {err:#}"),
                    );
                    return openai_error(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        &format!("Response script failed: {err}"),
                        "script_error",
                    );
                }
            }
        }
    }
    let resp_json: Option<Value> = if status.is_success() {
        state
            .config
            .database
            .log_full_payload
            .then(|| serde_json::from_slice(&delivered_bytes).ok())
            .flatten()
    } else {
        serde_json::from_slice(&body_bytes).ok()
    };
    let err_msg = (!status.is_success()).then(|| {
        format!(
            "HTTP {}: {}",
            status.as_u16(),
            String::from_utf8_lossy(&body_bytes)
        )
    });

    if let Some((metrics, record)) = tracker.finalize(err_msg, resp_json) {
        state.metrics.record(
            &record.provider_id,
            &record.model_id,
            MetricSample {
                timestamp: record.created_at,
                decode_tps: metrics.decode_tps,
                ttft_ms: metrics.ttft_ms,
                is_error: !status.is_success(),
            },
        );
        state.emit_log(record);
    }

    (status, response_headers, delivered_bytes).into_response()
}
