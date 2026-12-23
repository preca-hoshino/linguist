//! Upstream HTTP transmission, transport failures, and response dispatch for one attempt.

mod http_error;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use chrono::Utc;
use reqwest::header::CONTENT_TYPE;
use serde_json::{Map, Value, json};
use tracing::warn;
use uuid::Uuid;

use crate::catalog::RuntimeCatalog;
use crate::models::ScriptContext;
use crate::proxy::routing::stages::RoutingPlan;
use crate::state::AppState;

use super::buffered_response::buffer_json_response;
use super::headers::apply_outbound_headers;
use super::response_hooks::{
    UpstreamErrorDecision, empty_completion_response, run_upstream_error_hooks,
};
use super::sse_response::stream_sse_response;
use super::telemetry::{build_inspection_metadata, record_failed_attempt};
use super::{AttemptTimings, openai_error};
use crate::models::ModelType;
use http_error::handle_upstream_http_error;

/// RAII guard decrementing `outbound_inflight` when an upstream HTTP attempt exits.
struct OutboundInflightGuard<'a> {
    /// Shared runtime telemetry collector.
    runtime: &'a crate::runtime_metrics::RuntimeMetrics,
}

impl Drop for OutboundInflightGuard<'_> {
    fn drop(&mut self) {
        self.runtime
            .counters
            .outbound_inflight
            .fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Upstream status and classification attached to an attempt response.
#[derive(Debug, Clone)]
pub(super) struct UpstreamSummary {
    /// HTTP status observed from the upstream service, if headers arrived.
    pub(super) status_code: Option<u16>,
    /// Stable upstream result classification.
    pub(super) outcome: &'static str,
}

/// Wraps an attempt response with upstream-only information for finalization.
fn annotate_upstream_response(
    mut response: Response,
    status_code: Option<u16>,
    outcome: &'static str,
) -> Response {
    response.extensions_mut().insert(UpstreamSummary {
        status_code,
        outcome,
    });
    response
}

/// Outcome of trying a single upstream endpoint.
pub(super) enum AttemptOutcome {
    /// Final HTTP response ready for downstream client.
    Respond(Response),
    /// Retryable failure before first byte, optionally preserving upstream error body.
    Retry(Option<(StatusCode, Vec<u8>, Option<String>)>),
}

/// Sends one prepared HTTP request upstream and maps fallback statuses or streaming responses.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(super) async fn send_upstream_attempt(
    state: &AppState,
    catalog: &Arc<RuntimeCatalog>,
    plan: &RoutingPlan,
    attempt_ctx: &ScriptContext,
    provider_id: &str,
    provider_name: &str,
    model_id: &str,
    model_name: &str,
    attempt_uid: Uuid,
    parent_uid: Uuid,
    attempt_num: u16,
    outbound_headers: BTreeMap<String, String>,
    outbound_body: Map<String, Value>,
    has_more: bool,
    mut timings: AttemptTimings,
) -> AttemptOutcome {
    let t_start = Instant::now();
    let started_at = Utc::now();
    state
        .runtime
        .record_gateway_timings(timings.routing_ms, timings.attempt_prep_ms);
    if attempt_num > 1 {
        state
            .runtime
            .counters
            .outbound_retry_count
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
    state
        .runtime
        .counters
        .outbound_total
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    state
        .runtime
        .counters
        .outbound_inflight
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let _outbound_guard = OutboundInflightGuard {
        runtime: &state.runtime,
    };

    let mut req_builder = apply_outbound_headers(
        state.http_client.post(&attempt_ctx.request.url),
        &outbound_headers,
    );
    let is_chat_stream = attempt_ctx.request.model_type == ModelType::Chat
        && outbound_body.get("stream").and_then(Value::as_bool) == Some(true);
    if !is_chat_stream {
        let timeout_ms = attempt_ctx.request.timeout_ms.map_or(
            state
                .config
                .server
                .upstream_timeout_secs
                .saturating_mul(1000),
            |limit| {
                limit.min(
                    state
                        .config
                        .server
                        .upstream_timeout_secs
                        .saturating_mul(1000),
                )
            },
        );
        req_builder = req_builder.timeout(Duration::from_millis(timeout_ms.max(1)));
    }
    let body_bytes = serde_json::to_vec(&outbound_body).unwrap_or_default();
    state.runtime.counters.outbound_req_bytes.fetch_add(
        u64::try_from(body_bytes.len()).unwrap_or(0),
        std::sync::atomic::Ordering::Relaxed,
    );

    let reasoning_effort = outbound_body
        .get("reasoning_effort")
        .and_then(Value::as_str)
        .map(str::to_string);
    let saved_headers: Option<std::collections::BTreeMap<String, String>> = None;
    let saved_body: Option<Map<String, Value>> = None;

    state
        .realtime
        .update_request(parent_uid, |item| item.phase = "sending".into());
    state
        .realtime
        .update_request(parent_uid, |item| item.phase = "waiting".into());
    let upstream_res = match req_builder.body(body_bytes).send().await {
        Ok(resp) => {
            timings.upstream_header_ms = t_start.elapsed().as_secs_f64() * 1000.0;
            resp
        }
        Err(err) => {
            let elapsed_ms = t_start.elapsed().as_secs_f64() * 1000.0;
            let conn_micros = u64::try_from(t_start.elapsed().as_micros()).unwrap_or(u64::MAX);
            state.runtime.record_outbound_conn_error(conn_micros);
            timings.upstream_header_ms = elapsed_ms;
            let error_decision = match run_upstream_error_hooks(
                state,
                catalog,
                attempt_ctx,
                json!({
                    "category": if err.is_timeout() { "timeout" } else { "connection" },
                    "message": err.to_string(),
                    "statusCode": Value::Null,
                    "code": Value::Null,
                    "type": Value::Null,
                }),
            )
            .await
            {
                Ok(action) => action,
                Err(script_err) => {
                    record_failed_attempt(
                        state,
                        catalog,
                        attempt_ctx,
                        plan,
                        provider_name.to_string(),
                        model_name.to_string(),
                        attempt_uid,
                        parent_uid,
                        attempt_num,
                        500,
                        None,
                        "transport_error",
                        Some(500),
                        "script_error",
                        elapsed_ms,
                        format!("onUpstreamError script error: {script_err}"),
                        None,
                        reasoning_effort.clone(),
                        saved_headers.as_ref(),
                        saved_body.clone(),
                        started_at,
                        timings,
                    );
                    return AttemptOutcome::Respond(openai_error(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        &format!("Upstream error script failed: {script_err}"),
                        "script_error",
                    ));
                }
            };
            match error_decision {
                Some(UpstreamErrorDecision::NormalizeError { status_code, body }) => {
                    let status =
                        StatusCode::from_u16(status_code).unwrap_or(StatusCode::BAD_GATEWAY);
                    record_failed_attempt(
                        state,
                        catalog,
                        attempt_ctx,
                        plan,
                        provider_name.to_string(),
                        model_name.to_string(),
                        attempt_uid,
                        parent_uid,
                        attempt_num,
                        i32::from(status.as_u16()),
                        None,
                        "transport_error",
                        Some(i32::from(status.as_u16())),
                        "normalized_error",
                        elapsed_ms,
                        "upstream connection error normalized by script".to_string(),
                        None,
                        reasoning_effort.clone(),
                        saved_headers.as_ref(),
                        saved_body.clone(),
                        started_at,
                        timings,
                    );
                    return AttemptOutcome::Respond((status, Json(body)).into_response());
                }
                Some(UpstreamErrorDecision::EmptyCompletion) => {
                    record_failed_attempt(
                        state,
                        catalog,
                        attempt_ctx,
                        plan,
                        provider_name.to_string(),
                        model_name.to_string(),
                        attempt_uid,
                        parent_uid,
                        attempt_num,
                        502,
                        None,
                        "transport_error",
                        Some(200),
                        "empty_completion",
                        elapsed_ms,
                        "upstream connection error returned empty completion".to_string(),
                        None,
                        reasoning_effort.clone(),
                        saved_headers.as_ref(),
                        saved_body.clone(),
                        started_at,
                        timings,
                    );
                    return AttemptOutcome::Respond(empty_completion_response(attempt_ctx));
                }
                Some(UpstreamErrorDecision::NextCandidate | UpstreamErrorDecision::Continue)
                | None
                    if has_more =>
                {
                    record_failed_attempt(
                        state,
                        catalog,
                        attempt_ctx,
                        plan,
                        provider_name.to_string(),
                        model_name.to_string(),
                        attempt_uid,
                        parent_uid,
                        attempt_num,
                        502,
                        None,
                        "transport_error",
                        None,
                        "fallback_retry",
                        elapsed_ms,
                        format!("upstream request error: {err}"),
                        None,
                        reasoning_effort.clone(),
                        saved_headers.as_ref(),
                        saved_body.clone(),
                        started_at,
                        timings,
                    );
                    warn!(target: "linguist::proxy", attempt = attempt_num, provider = %provider_id, model = %model_id, error = %err, "upstream connection failed; falling back");
                    return AttemptOutcome::Retry(None);
                }
                Some(UpstreamErrorDecision::NextCandidate) => {
                    record_failed_attempt(
                        state,
                        catalog,
                        attempt_ctx,
                        plan,
                        provider_name.to_string(),
                        model_name.to_string(),
                        attempt_uid,
                        parent_uid,
                        attempt_num,
                        502,
                        None,
                        "transport_error",
                        Some(502),
                        "error",
                        elapsed_ms,
                        format!("upstream request error: {err}"),
                        None,
                        reasoning_effort.clone(),
                        saved_headers.as_ref(),
                        saved_body.clone(),
                        started_at,
                        timings,
                    );
                    return AttemptOutcome::Respond(openai_error(
                        StatusCode::BAD_GATEWAY,
                        "No planned fallback candidates remain",
                        "no_available_upstream",
                    ));
                }
                Some(UpstreamErrorDecision::PassThrough | UpstreamErrorDecision::Continue)
                | None => {
                    record_failed_attempt(
                        state,
                        catalog,
                        attempt_ctx,
                        plan,
                        provider_name.to_string(),
                        model_name.to_string(),
                        attempt_uid,
                        parent_uid,
                        attempt_num,
                        502,
                        None,
                        "transport_error",
                        Some(502),
                        "error",
                        elapsed_ms,
                        format!("upstream request error: {err}"),
                        None,
                        reasoning_effort.clone(),
                        saved_headers.as_ref(),
                        saved_body.clone(),
                        started_at,
                        timings,
                    );
                    return AttemptOutcome::Respond(openai_error(
                        StatusCode::BAD_GATEWAY,
                        &format!("Upstream request failed: {err}"),
                        "upstream_connection_error",
                    ));
                }
            }
        }
    };

    let status = upstream_res.status();
    let status_u16 = status.as_u16();
    let header_us = u64::try_from(t_start.elapsed().as_micros()).unwrap_or(u64::MAX);
    state.runtime.record_outbound_status(status_u16, header_us);
    let content_type = upstream_res
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);

    let fallback_codes = attempt_ctx
        .request
        .retry_status_codes
        .as_deref()
        .unwrap_or(&state.config.script_engine.fallback_status_codes);
    if !status.is_success() {
        let mut outcome = handle_upstream_http_error(
            state,
            catalog,
            plan,
            attempt_ctx,
            provider_name,
            model_name,
            attempt_uid,
            parent_uid,
            attempt_num,
            upstream_res,
            status,
            content_type,
            reasoning_effort,
            saved_headers.as_ref(),
            saved_body,
            t_start,
            started_at,
            fallback_codes.contains(&status_u16),
            has_more,
            timings,
        )
        .await;
        if let AttemptOutcome::Respond(response) = &mut outcome {
            response.extensions_mut().insert(UpstreamSummary {
                status_code: Some(status_u16),
                outcome: "http_error",
            });
        }
        return outcome;
    }

    let is_sse = status.is_success()
        && attempt_ctx.request.model_type == ModelType::Chat
        && content_type
            .as_deref()
            .is_some_and(|ct| ct.to_ascii_lowercase().contains("text/event-stream"));

    let meta = build_inspection_metadata(
        state,
        catalog,
        attempt_ctx,
        plan,
        saved_headers.as_ref(),
        saved_body,
        reasoning_effort,
        provider_name.to_string(),
        model_name.to_string(),
        attempt_uid,
        parent_uid,
        attempt_num,
        i32::from(status_u16),
        is_sse,
        t_start,
        started_at,
        timings,
    );

    if is_sse && state.probe_record.is_some() {
        let mut tracker = crate::proxy::stream_inspector::StreamTelemetryTracker::new(meta);
        super::telemetry::finalize_response_error(
            state,
            &mut tracker,
            "unexpected SSE for non-streaming probe".into(),
        );
        return AttemptOutcome::Respond(openai_error(
            StatusCode::BAD_GATEWAY,
            "Expected JSON",
            "protocol_error",
        ));
    }
    if is_sse {
        let response =
            stream_sse_response(state, catalog, attempt_ctx, upstream_res, status, meta).await;
        AttemptOutcome::Respond(annotate_upstream_response(
            response,
            Some(status_u16),
            "success",
        ))
    } else {
        let response = buffer_json_response(
            state,
            catalog,
            attempt_ctx,
            upstream_res,
            status,
            content_type.as_deref(),
            meta,
        )
        .await;
        AttemptOutcome::Respond(annotate_upstream_response(
            response,
            Some(status_u16),
            "success",
        ))
    }
}
