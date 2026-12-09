//! Gateway telemetry projection and failed-attempt persistence.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use chrono::Utc;
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::catalog::RuntimeCatalog;
use crate::metrics_cache::MetricSample;
use crate::models::{RequestLogRecord, ScriptContext};
use crate::proxy::headers::redact_headers_json;
use crate::proxy::stream_inspector::{InspectionMetadata, StreamTelemetryTracker};
use crate::script_engine::pipeline::RoutingPlan;
use crate::state::AppState;

use super::AttemptTimings;

/// Finalizes inspection and writes failure telemetry before returning a gateway script error.
pub(super) fn finalize_response_error(
    state: &AppState,
    tracker: &mut StreamTelemetryTracker,
    error_message: String,
) {
    if let Some((metrics, record)) = tracker.finalize(Some(error_message), None) {
        state.metrics.record(
            &record.provider_id,
            &record.model_id,
            MetricSample {
                timestamp: record.created_at,
                decode_tps: metrics.decode_tps,
                ttft_ms: metrics.ttft_ms,
                is_error: true,
            },
        );
        state.emit_log(record);
    }
}

/// Builds `InspectionMetadata` from a prepared Stage ⑤ `ScriptContext`.
#[allow(clippy::too_many_arguments)]
pub(super) fn build_inspection_metadata(
    state: &AppState,
    catalog: &Arc<RuntimeCatalog>,
    ctx: &ScriptContext,
    _plan: &RoutingPlan,
    headers: Option<&BTreeMap<String, String>>,
    body: Option<Map<String, Value>>,
    reasoning_effort: Option<String>,
    _provider_name: String,
    _model_name: String,
    request_uid: Uuid,
    parent_request_uid: Uuid,
    attempt_num: u16,
    status_code: i32,
    is_stream: bool,
    t_start: Instant,
    started_at: chrono::DateTime<Utc>,
    timings: AttemptTimings,
) -> InspectionMetadata {
    let keep_req_payload = state.config.database.log_full_payload
        || (state.config.database.log_error_payload && status_code >= 400);

    let provider_id = ctx
        .provider
        .as_ref()
        .map_or_else(String::new, |p| p.id.clone());
    let model_id = ctx
        .model
        .as_ref()
        .map_or_else(String::new, |m| m.id.clone());

    InspectionMetadata {
        request_uid,
        parent_request_uid,
        attempt_index: i16::try_from(attempt_num).unwrap_or(i16::MAX),
        project_id: ctx.project.id.clone(),
        call_model_id: ctx.call_model.id.clone(),
        call_model_slug: ctx.call_model.slug.clone(),
        provider_id,
        model_id,
        route_rule_id: ctx.route.rule_id.clone(),
        status_code,
        is_stream,
        rewrite_response_model: ctx.route.rewrite_response_model,
        estimated_input_chars: ctx.request.signals.estimated_input_chars,
        reasoning_effort,
        script_state: Value::Object(ctx.state.clone()),
        request_headers: keep_req_payload
            .then(|| headers.map(redact_headers_json))
            .flatten(),
        request_body: if keep_req_payload {
            body.map(Value::Object)
        } else {
            None
        },
        t_start,
        started_at,
        catalog_snapshot: Some(Arc::clone(catalog)),
        gateway_overhead_ms: timings.gateway_overhead_ms,
        routing_ms: timings.routing_ms,
        attempt_prep_ms: timings.attempt_prep_ms,
        upstream_header_ms: timings.upstream_header_ms,
        runtime_metrics: Some(Arc::clone(&state.runtime)),
    }
}

/// Records telemetry and updates `MetricsCache` for a failed/retried upstream attempt.
#[allow(clippy::too_many_arguments)]
pub(super) fn record_failed_attempt(
    state: &AppState,
    catalog: &Arc<RuntimeCatalog>,
    ctx: &ScriptContext,
    _plan: &RoutingPlan,
    _provider_name: String,
    _model_name: String,
    request_uid: Uuid,
    parent_request_uid: Uuid,
    attempt_num: u16,
    status_code: i32,
    upstream_status_code: Option<i32>,
    upstream_outcome: &str,
    downstream_status_code: Option<i32>,
    downstream_outcome: &str,
    elapsed_ms: f64,
    error_message: String,
    response_body: Option<Value>,
    reasoning_effort: Option<String>,
    outbound_headers: Option<&BTreeMap<String, String>>,
    outbound_body: Option<Map<String, Value>>,
    started_at: chrono::DateTime<Utc>,
    timings: AttemptTimings,
) {
    let provider_id = ctx
        .provider
        .as_ref()
        .map_or_else(String::new, |p| p.id.clone());
    let model_id = ctx
        .model
        .as_ref()
        .map_or_else(String::new, |m| m.id.clone());

    let now = Utc::now();
    state.metrics.record(
        &provider_id,
        &model_id,
        MetricSample {
            timestamp: now,
            decode_tps: 0.0,
            ttft_ms: elapsed_ms,
            is_error: true,
        },
    );

    let keep_payload =
        state.config.database.log_full_payload || state.config.database.log_error_payload;
    state.emit_log(RequestLogRecord {
        request_uid,
        parent_request_uid: Some(parent_request_uid),
        attempt_index: i16::try_from(attempt_num).unwrap_or(i16::MAX),
        created_at: now,
        started_at,
        interrupted: false,
        raw_usage: response_body.as_ref().and_then(|v| v.get("usage")).cloned(),
        catalog_snapshot: Some(Arc::clone(catalog)),
        project_id: ctx.project.id.clone(),
        call_model_id: ctx.call_model.id.clone(),
        provider_id,
        model_id,
        route_rule_id: ctx.route.rule_id.clone(),
        is_stream: ctx.request.signals.is_stream,
        status_code,
        upstream_status_code,
        upstream_outcome: Some(upstream_outcome.to_string()),
        downstream_status_code,
        downstream_outcome: Some(downstream_outcome.to_string()),
        input_tokens: 0,
        output_tokens: 0,
        cache_read_tokens: 0,
        cache_read_reported: None,
        cache_creation_tokens: 0,
        reasoning_tokens: 0,
        extra_tokens: BTreeMap::new(),
        total_tokens: 0,
        ttft_ms: elapsed_ms,
        first_token_observed: Some(false),
        total_duration_ms: elapsed_ms,
        generation_duration_ms: 0.0,
        decode_tps: 0.0,
        e2e_tps: 0.0,
        gateway_overhead_ms: timings.gateway_overhead_ms,
        routing_ms: timings.routing_ms,
        attempt_prep_ms: timings.attempt_prep_ms,
        upstream_header_ms: timings.upstream_header_ms,
        finish_reason: None,
        reasoning_effort,
        token_source: "upstream_error".to_string(),
        script_state: Value::Object(ctx.state.clone()),
        error_message: keep_payload.then_some(error_message),
        request_headers: keep_payload
            .then(|| outbound_headers.map(redact_headers_json))
            .flatten(),
        request_body: if keep_payload {
            outbound_body.map(Value::Object)
        } else {
            None
        },
        response_body: keep_payload.then_some(response_body).flatten(),
    });
}
