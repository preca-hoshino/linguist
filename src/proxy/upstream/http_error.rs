//! Upstream HTTP error responses, script decisions, and fallback payloads.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use axum::Json;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::IntoResponse;
use chrono::Utc;
use reqwest::header::CONTENT_TYPE;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use crate::catalog::RuntimeCatalog;
use crate::models::ScriptContext;
use crate::proxy::routing::stages::RoutingPlan;
use crate::state::AppState;

use super::{AttemptOutcome, AttemptTimings, openai_error};
use crate::proxy::response_hooks::{
    UpstreamErrorDecision, empty_completion_response, run_upstream_error_hooks,
    sanitized_upstream_context,
};
use crate::proxy::telemetry::record_failed_attempt;

/// Handles a terminal HTTP error response and consults `onUpstreamError` before retry.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(super) async fn handle_upstream_http_error(
    state: &AppState,
    catalog: &Arc<RuntimeCatalog>,
    plan: &RoutingPlan,
    ctx: &ScriptContext,
    provider_name: &str,
    model_name: &str,
    attempt_uid: Uuid,
    parent_uid: Uuid,
    attempt_num: u16,
    upstream_res: reqwest::Response,
    status: StatusCode,
    content_type: Option<String>,
    reasoning_effort: Option<String>,
    outbound_headers: Option<&BTreeMap<String, String>>,
    outbound_body: Option<Map<String, Value>>,
    t_start: Instant,
    started_at: chrono::DateTime<Utc>,
    retryable: bool,
    has_more: bool,
    timings: AttemptTimings,
) -> AttemptOutcome {
    let status_u16 = status.as_u16();
    let elapsed_ms = t_start.elapsed().as_secs_f64() * 1000.0;
    let upstream_meta =
        sanitized_upstream_context(status, content_type.as_deref(), upstream_res.headers());
    let bytes = match upstream_res.bytes().await {
        Ok(bytes) => bytes,
        Err(err) => {
            record_failed_attempt(
                state,
                catalog,
                ctx,
                plan,
                provider_name.to_string(),
                model_name.to_string(),
                attempt_uid,
                parent_uid,
                attempt_num,
                502,
                Some(i32::from(status_u16)),
                "http_error",
                Some(502),
                "error",
                elapsed_ms,
                format!("upstream error response read failed: {err}"),
                None,
                reasoning_effort,
                outbound_headers,
                outbound_body,
                started_at,
                timings,
            );
            return AttemptOutcome::Respond(openai_error(
                StatusCode::BAD_GATEWAY,
                "Failed to read upstream error response",
                "upstream_read_error",
            ));
        }
    };
    state.runtime.counters.outbound_resp_bytes.fetch_add(
        u64::try_from(bytes.len()).unwrap_or(0),
        std::sync::atomic::Ordering::Relaxed,
    );
    let body: Value = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| json!({ "message": String::from_utf8_lossy(&bytes).to_string() }));
    let error_message = body
        .pointer("/error/message")
        .or_else(|| body.get("message"))
        .and_then(Value::as_str)
        .unwrap_or("upstream HTTP error")
        .to_string();
    let raw_body_preview: String = String::from_utf8_lossy(&bytes).chars().take(8192).collect();
    let error_context = json!({
        "category": "http",
        "message": error_message,
        "statusCode": status_u16,
        "code": body.pointer("/error/code").cloned().unwrap_or(Value::Null),
        "type": body.pointer("/error/type").cloned().unwrap_or(Value::Null),
        "rawBody": raw_body_preview,
        "upstreamHeaders": upstream_meta.get("headers").cloned().unwrap_or(Value::Null),
    });
    let decision = match run_upstream_error_hooks(state, catalog, ctx, error_context).await {
        Ok(decision) => decision,
        Err(err) => {
            record_failed_attempt(
                state,
                catalog,
                ctx,
                plan,
                provider_name.to_string(),
                model_name.to_string(),
                attempt_uid,
                parent_uid,
                attempt_num,
                i32::from(status_u16),
                Some(i32::from(status_u16)),
                "http_error",
                Some(500),
                "script_error",
                elapsed_ms,
                format!("HTTP {status_u16}: {error_message}"),
                Some(&body),
                reasoning_effort,
                outbound_headers,
                outbound_body,
                started_at,
                timings,
            );
            return AttemptOutcome::Respond(openai_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("Upstream error script failed: {err}"),
                "script_error",
            ));
        }
    };
    let (downstream_status, downstream_outcome, outcome) = match decision {
        Some(UpstreamErrorDecision::NormalizeError {
            status_code,
            body: normalized_body,
        }) => {
            let normalized = StatusCode::from_u16(status_code).unwrap_or(StatusCode::BAD_GATEWAY);
            (
                Some(i32::from(normalized.as_u16())),
                "normalized_error",
                AttemptOutcome::Respond((normalized, Json(normalized_body)).into_response()),
            )
        }
        Some(UpstreamErrorDecision::EmptyCompletion) => (
            Some(200),
            "empty_completion",
            AttemptOutcome::Respond(empty_completion_response(ctx)),
        ),
        Some(UpstreamErrorDecision::NextCandidate) if has_more => {
            (None, "fallback_retry", AttemptOutcome::Retry(None))
        }
        Some(UpstreamErrorDecision::NextCandidate) => (
            Some(502),
            "error",
            AttemptOutcome::Respond(openai_error(
                StatusCode::BAD_GATEWAY,
                "No planned fallback candidates remain",
                "no_available_upstream",
            )),
        ),
        Some(UpstreamErrorDecision::PassThrough) => {
            let mut headers = HeaderMap::new();
            headers.insert(
                CONTENT_TYPE,
                HeaderValue::from_str(content_type.as_deref().unwrap_or("application/json"))
                    .unwrap_or_else(|_| HeaderValue::from_static("application/json")),
            );
            (
                Some(i32::from(status_u16)),
                "error",
                AttemptOutcome::Respond((status, headers, bytes).into_response()),
            )
        }
        Some(UpstreamErrorDecision::Continue) | None if retryable && has_more => (
            None,
            "fallback_retry",
            AttemptOutcome::Retry(Some((status, bytes.to_vec(), content_type))),
        ),
        Some(UpstreamErrorDecision::Continue) | None => {
            let mut headers = HeaderMap::new();
            headers.insert(
                CONTENT_TYPE,
                HeaderValue::from_str(content_type.as_deref().unwrap_or("application/json"))
                    .unwrap_or_else(|_| HeaderValue::from_static("application/json")),
            );
            (
                Some(i32::from(status_u16)),
                "error",
                AttemptOutcome::Respond((status, headers, bytes).into_response()),
            )
        }
    };
    record_failed_attempt(
        state,
        catalog,
        ctx,
        plan,
        provider_name.to_string(),
        model_name.to_string(),
        attempt_uid,
        parent_uid,
        attempt_num,
        i32::from(status_u16),
        Some(i32::from(status_u16)),
        "http_error",
        downstream_status,
        downstream_outcome,
        elapsed_ms,
        format!("HTTP {status_u16}: {error_message}"),
        Some(&body),
        reasoning_effort,
        outbound_headers,
        outbound_body,
        started_at,
        timings,
    );
    outcome
}
