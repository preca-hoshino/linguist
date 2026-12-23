//! Stages ④–⑤: prepare each candidate and dispatch attempts in fallback order.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use axum::Json;
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use reqwest::header::CONTENT_TYPE;
use serde_json::{Map, Value, json};
use tracing::warn;
use uuid::Uuid;

use crate::catalog::RuntimeCatalog;
use crate::models::{ModelType, ScriptContext};
use crate::proxy::routing::stages::{RoutingPlan, StageOutcome, prepare_attempt_context};
use crate::state::AppState;

use super::finalize::finalize_response_body;
use super::headers::{inject_provider_auth_if_absent, is_protected_response_header};
use super::stream_inspector::SseCompletedFlag;
use super::upstream::{AttemptOutcome, UpstreamSummary, send_upstream_attempt};
use super::{AttemptTimings, openai_error};

/// Executes Stages ④ & ⑤ for each target in `plan.endpoints` with automatic pre-first-byte
/// fallback on transport error or configured HTTP fallback status codes.
pub(super) async fn dispatch_plan(
    state: &AppState,
    catalog: &Arc<RuntimeCatalog>,
    parent_uid: Uuid,
    plan: RoutingPlan,
    routing_ms: f64,
) -> Response {
    let finalize_ctx = plan.snapshot_ctx.clone();
    let (response, attempts) =
        dispatch_plan_inner(state, catalog, parent_uid, plan, routing_ms).await;
    let upstream = response.extensions().get::<UpstreamSummary>().cloned();
    let sse_completed = response.extensions().get::<SseCompletedFlag>().cloned();
    let upstream_status = upstream.as_ref().and_then(|summary| summary.status_code);
    let upstream_outcome = upstream.as_ref().map_or_else(
        || {
            if attempts == 0 {
                "not_attempted"
            } else {
                "not_recorded"
            }
        },
        |summary| summary.outcome,
    );
    let downstream_status = response.status().as_u16();
    if upstream.is_none() && downstream_status >= 400 {
        crate::health::record_outcome(state, parent_uid, &finalize_ctx.project.id, "error");
    }
    finalize_response_body(
        response,
        state.clone(),
        Arc::clone(catalog),
        finalize_ctx,
        attempts,
        upstream_status,
        upstream_outcome,
        downstream_status,
        sse_completed,
    )
}

/// Dispatches the frozen plan and counts attempted endpoints.
pub(super) async fn dispatch_plan_inner(
    state: &AppState,
    catalog: &Arc<RuntimeCatalog>,
    parent_uid: Uuid,
    plan: RoutingPlan,
    routing_ms: f64,
) -> (Response, usize) {
    if let Some(local) = &plan.local_response {
        let status =
            StatusCode::from_u16(local.status_code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let mut headers = HeaderMap::new();
        for (name, value) in &local.headers {
            let Ok(name) = HeaderName::try_from(name.as_str()) else {
                continue;
            };
            if is_protected_response_header(&name) {
                continue;
            }
            if let Ok(value) = HeaderValue::from_str(value) {
                headers.insert(name, value);
            }
        }
        headers
            .entry(CONTENT_TYPE)
            .or_insert(HeaderValue::from_static("application/json"));
        return (
            (status, headers, Json(local.body.clone())).into_response(),
            0,
        );
    }
    let total = plan.endpoints.len();
    let mut attempts = 0;
    let mut last_error_response: Option<(StatusCode, Vec<u8>, Option<String>)> = None;

    for (idx, endpoint) in plan.endpoints.iter().enumerate() {
        if state.probe_record.is_none()
            && state
                .metrics
                .health
                .load()
                .get(&endpoint.provider_id)
                .is_some_and(|p| p.suspended)
        {
            continue;
        }
        let has_more = idx + 1 < total;
        attempts += 1;
        match try_single_endpoint(
            state, catalog, parent_uid, &plan, idx, endpoint, has_more, routing_ms,
        )
        .await
        {
            AttemptOutcome::Respond(resp) => return (resp, attempts),
            AttemptOutcome::Retry(err_payload) => {
                if err_payload.is_some() {
                    last_error_response = err_payload;
                }
            }
        }
    }

    if let Some((status, err_bytes, ct)) = last_error_response {
        let mut resp_headers = HeaderMap::new();
        let ct_val = ct
            .as_deref()
            .and_then(|s| HeaderValue::from_str(s).ok())
            .unwrap_or_else(|| HeaderValue::from_static("application/json"));
        resp_headers.insert(HeaderName::from_static("content-type"), ct_val);
        return ((status, resp_headers, err_bytes).into_response(), attempts);
    }

    (
        openai_error(
            StatusCode::BAD_GATEWAY,
            "All upstream route candidates failed or were unavailable",
            "no_available_upstream",
        ),
        attempts,
    )
}

/// Attempts Stages ④ & ⑤ preparation and upstream HTTP execution for one endpoint.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
async fn try_single_endpoint(
    state: &AppState,
    catalog: &Arc<RuntimeCatalog>,
    parent_uid: Uuid,
    plan: &RoutingPlan,
    idx: usize,
    endpoint: &crate::models::RouteEndpoint,
    has_more: bool,
    routing_ms: f64,
) -> AttemptOutcome {
    let t_attempt = Instant::now();
    let attempt_num = u16::try_from(idx + 1).unwrap_or(u16::MAX);
    let Some((provider, model)) = catalog.find_model(&endpoint.provider_id, &endpoint.model_id)
    else {
        warn!(target: "linguist::proxy",
            provider_id = %endpoint.provider_id,
            model_id = %endpoint.model_id,
            "route selected missing provider/model endpoint"
        );
        return AttemptOutcome::Retry(None);
    };

    let attempt_uid = if idx == 0 { parent_uid } else { Uuid::new_v4() };
    state.realtime.update_request(parent_uid, |item| {
        if let Some(id) = &plan.snapshot_ctx.route.rule_id {
            item.route_rule_id = Some(id.clone());
            if let Some(route) = catalog.directory.routes.get(id) {
                item.route_rule_name = Some(route.name.clone());
                item.route_rule_icon = Some(route.icon.clone());
            }
        }
        item.attempt_uid = Some(attempt_uid);
        item.attempt_index = attempt_num;
        item.provider_id.clone_from(&provider.id);
        item.provider_slug.clone_from(&provider.slug);
        item.provider_name.clone_from(&provider.name);
        item.provider_icon.clone_from(&provider.icon);
        item.model_id.clone_from(&model.id);
        item.model_slug.clone_from(&model.slug);
        item.model_name.clone_from(&model.name);
        item.model_icon.clone_from(&model.icon);
    });
    let mut attempt_ctx = match prepare_attempt_context(
        catalog,
        &plan.snapshot_ctx,
        attempt_num,
        provider,
        model,
        &state.engine,
    )
    .await
    {
        Ok(StageOutcome::Ready(ctx)) => ctx,
        Ok(StageOutcome::Rejected(reject)) => {
            let status =
                StatusCode::from_u16(reject.status_code).unwrap_or(StatusCode::BAD_REQUEST);
            return AttemptOutcome::Respond(openai_error(
                status,
                &reject.message,
                "script_rejected",
            ));
        }
        Err(err) => {
            warn!(target: "linguist::proxy", attempt = attempt_num, provider = %provider.id, model = %model.id, error = %err, "stage ④/⑤ script failed");
            return AttemptOutcome::Respond(openai_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("Upstream attempt script error: {err}"),
                "script_error",
            ));
        }
    };

    if let Some(ep_timeout) = endpoint.timeout_ms
        && ep_timeout > 0
    {
        attempt_ctx.request.timeout_ms = Some(
            attempt_ctx
                .request
                .timeout_ms
                .map_or(ep_timeout, |cur| cur.min(ep_timeout)),
        );
    }
    if let Some(ref ep_codes) = endpoint.retry_status_codes
        && !ep_codes.is_empty()
    {
        attempt_ctx.request.retry_status_codes = Some(ep_codes.clone());
    }

    if state.probe_record.is_some() && model.model_type == ModelType::Chat {
        attempt_ctx
            .request
            .body
            .insert("stream".into(), json!(false));
    }
    let (outbound_headers, outbound_body) =
        prepare_outbound_payload(&mut attempt_ctx, &provider.api_key);
    let attempt_prep_ms = t_attempt.elapsed().as_secs_f64() * 1000.0;
    let timings = AttemptTimings {
        gateway_overhead_ms: routing_ms + attempt_prep_ms,
        routing_ms,
        attempt_prep_ms,
        upstream_header_ms: 0.0,
    };
    send_upstream_attempt(
        state,
        catalog,
        plan,
        &attempt_ctx,
        &provider.id,
        &provider.name,
        &model.id,
        &model.name,
        attempt_uid,
        parent_uid,
        attempt_num,
        outbound_headers,
        outbound_body,
        has_more,
        timings,
    )
    .await
}

/// Builds final outbound headers (with provider Bearer auth) and body (`stream_options`)
/// by moving `body` and `headers` out of `attempt_ctx` without deep cloning.
fn prepare_outbound_payload(
    attempt_ctx: &mut ScriptContext,
    api_key: &str,
) -> (BTreeMap<String, String>, Map<String, Value>) {
    let mut outbound_body = std::mem::take(&mut attempt_ctx.request.body);
    if attempt_ctx.request.model_type.auto_inject_stream_options()
        && attempt_ctx.request.signals.is_stream
        && attempt_ctx.request.inject_stream_options
        && !outbound_body.contains_key("stream_options")
    {
        outbound_body.insert(
            "stream_options".to_string(),
            json!({ "include_usage": true }),
        );
    }
    let mut outbound_headers = std::mem::take(&mut attempt_ctx.request.headers);
    inject_provider_auth_if_absent(&mut outbound_headers, api_key);
    (outbound_headers, outbound_body)
}
