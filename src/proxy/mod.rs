//! OpenAI-compatible HTTP gateway endpoints (`/model/{project_id}/v1/...`), project
//! authentication, fallback execution, and zero-hook streaming.

pub mod stream_inspector;

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Json;
use axum::Router;
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use chrono::Utc;
use futures::StreamExt;
use futures::stream::{self, BoxStream};
use reqwest::header::CONTENT_TYPE;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use tracing::{info, warn};
use uuid::Uuid;

use crate::catalog::RuntimeCatalog;
use crate::metrics_cache::MetricSample;
use crate::models::{CompiledScriptUnit, RequestLogRecord, ScriptContext};
use crate::proxy::stream_inspector::{
    CompletionCallback, InspectedByteStream, InspectionMetadata, StreamTelemetryTracker,
};
use crate::script_engine::pipeline::{
    RoutingPlan, StageOutcome, prepare_attempt_context, run_routing_stages,
};
use crate::state::AppState;

/// Registers project-scoped OpenAI-compatible proxy endpoints and `/healthz` on the Axum router.
///
/// The only model endpoints are `/model/{project_id}/v1/models` and
/// `/model/{project_id}/v1/chat/completions`. Request bodies are unbounded, so deploy behind
/// a trusted reverse proxy and account for the associated memory-exhaustion risk.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/healthz", get(healthz_handler))
        .route(
            "/model/{project_id}/v1/chat/completions",
            post(project_chat_completions).layer(DefaultBodyLimit::disable()),
        )
        .route("/model/{project_id}/v1/models", get(project_list_models))
}

/// Computes service, database, and Redis readiness payload for `/healthz` and MCP.
pub(crate) async fn query_healthz_value(state: &AppState) -> (StatusCode, Value) {
    let (db_ok, db_label) = if let Some(pool) = &state.db_pool {
        match sqlx::query("SELECT 1").execute(pool).await {
            Ok(_) => (true, "ok".to_string()),
            Err(err) => (false, format!("error: {err}")),
        }
    } else {
        (true, "disabled".to_string())
    };

    let (redis_ok, redis_label) = if let Some(redis) = &state.redis {
        match redis.ping().await {
            Ok(_) => (true, "ok".to_string()),
            Err(err) => (redis.fail_open(), format!("degraded: {err}")),
        }
    } else {
        (true, "disabled".to_string())
    };

    let overall_ok = db_ok && redis_ok;
    let status_code = if overall_ok {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    let status_str = if overall_ok && !redis_label.starts_with("degraded") {
        "ok"
    } else {
        "degraded"
    };

    (
        status_code,
        json!({
            "status": status_str,
            "service": "linguist",
            "database": db_label,
            "redis": redis_label,
        }),
    )
}

/// Service, database, and Redis readiness endpoint used by deployments and monitoring.
async fn healthz_handler(State(state): State<AppState>) -> Response {
    let (status_code, body) = query_healthz_value(&state).await;
    (status_code, Json(body)).into_response()
}

/// Project-scoped `/model/{project_id}/v1/models` handler.
async fn project_list_models(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let catalog = state.catalog.load_full();
    if let Some(err_resp) = verify_project_auth(&catalog, &project_id, &headers) {
        return err_resp;
    }
    let models = catalog.list_openai_models(&project_id);
    Json(json!({ "object": "list", "data": models })).into_response()
}

/// Project-scoped `/model/{project_id}/v1/chat/completions` entrypoint.
async fn project_chat_completions(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let t_ingress = Instant::now();
    let catalog = state.catalog.load_full();
    if let Some(err_resp) = verify_project_auth(&catalog, &project_id, &headers) {
        return err_resp;
    }
    handle_routed_chat(state, catalog, &project_id, body, t_ingress, headers).await
}

/// Sub-millisecond gateway processing timings (in milliseconds) captured prior to upstream transmission.
#[derive(Debug, Clone, Copy, Default)]
#[allow(clippy::struct_field_names)]
struct AttemptTimings {
    /// Total gateway overhead before upstream `send()` (`routing_ms + attempt_prep_ms`).
    gateway_overhead_ms: f64,
    /// Stages ①..③ routing & auth/parse duration in ms.
    routing_ms: f64,
    /// Stages ④..⑤ attempt preparation & payload serialization duration in ms.
    attempt_prep_ms: f64,
    /// Upstream HTTP response header establishment latency in ms.
    upstream_header_ms: f64,
}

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

/// Marks a request failed if its handler is cancelled before the response body takes over.
struct PendingRequestGuard {
    /// Live request registry.
    hub: Arc<crate::realtime::RealtimeHub>,
    /// Root request identifier.
    id: Uuid,
    /// Whether response-body finalization has taken responsibility.
    handed_off: bool,
}

impl Drop for PendingRequestGuard {
    fn drop(&mut self) {
        if !self.handed_off {
            self.hub.update_request(self.id, |item| {
                item.phase = "failed".into();
                item.error_category = Some("cancelled".into());
            });
        }
    }
}

/// Shared Stages ①..③ + upstream dispatch pipeline for `/model/{project_id}/v1/...`.
#[allow(clippy::too_many_lines)]
async fn handle_routed_chat(
    state: AppState,
    catalog: Arc<RuntimeCatalog>,
    project_id: &str,
    body: Value,
    t_ingress: Instant,
    incoming_headers: HeaderMap,
) -> Response {
    let Value::Object(body_map) = body else {
        return openai_error(
            StatusCode::BAD_REQUEST,
            "Request body must be a JSON object",
            "invalid_request_error",
        );
    };
    let Some(requested_model) = body_map
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
    else {
        return openai_error(
            StatusCode::BAD_REQUEST,
            "Missing required 'model' string field",
            "invalid_request_error",
        );
    };

    let parent_uid = Uuid::new_v4();
    let now = Utc::now();
    let project = catalog.find_project_by_slug(project_id);
    let call_model = catalog
        .resolve_project_and_call_model(project_id, &requested_model)
        .map(|(_, model)| model);
    state.realtime.start_request(crate::realtime::LiveRequest {
        request_uid: parent_uid,
        attempt_uid: None,
        version: 1,
        phase: "received".into(),
        created_at: now,
        updated_at: now,
        project_id: project.map_or_else(|| project_id.to_string(), |p| p.id.clone()),
        project_slug: project.map_or_else(|| project_id.to_string(), |p| p.slug.clone()),
        project_name: project.map_or_else(|| project_id.to_string(), |p| p.name.clone()),
        project_icon: project.map_or_else(String::new, |p| p.icon.clone()),
        call_model_id: call_model.map_or_else(String::new, |m| m.id.clone()),
        call_model_slug: call_model.map_or_else(String::new, |m| m.slug.clone()),
        call_model_name: call_model.map_or_else(String::new, |m| m.name.clone()),
        call_model_icon: call_model.map_or_else(String::new, |m| m.icon.clone()),
        provider_id: String::new(),
        provider_slug: String::new(),
        provider_name: String::new(),
        provider_icon: String::new(),
        model_id: String::new(),
        model_slug: String::new(),
        model_name: String::new(),
        model_icon: String::new(),
        attempt_index: 0,
        status_code: None,
        error_category: None,
        is_stream: body_map
            .get("stream")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    });
    let mut pending_guard = PendingRequestGuard {
        hub: Arc::clone(&state.realtime),
        id: parent_uid,
        handed_off: false,
    };
    let response = match run_routing_stages(
        &catalog,
        &state.metrics,
        &state.engine,
        parent_uid,
        project_id,
        &requested_model,
        body_map,
        script_visible_headers(&incoming_headers),
    )
    .await
    {
        Ok(StageOutcome::Ready(plan)) => {
            let routing_ms = t_ingress.elapsed().as_secs_f64() * 1000.0;
            dispatch_plan(&state, &catalog, parent_uid, plan, routing_ms).await
        }
        Ok(StageOutcome::Rejected(reject)) => {
            let status =
                StatusCode::from_u16(reject.status_code).unwrap_or(StatusCode::BAD_REQUEST);
            state.realtime.update_request(parent_uid, |item| {
                item.phase = "failed".into();
                item.status_code = Some(status.as_u16());
                item.error_category = Some("routing_rejected".into());
            });
            openai_error(status, &reject.message, "script_rejected")
        }
        Err(err) => {
            state.realtime.update_request(parent_uid, |item| {
                item.phase = "failed".into();
                item.status_code = Some(500);
                item.error_category = Some("routing_error".into());
            });
            warn!(error = %err, "routing script stage failed");
            openai_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("Routing script execution error: {err}"),
                "script_error",
            )
        }
    };
    pending_guard.handed_off = true;
    response
}

/// Upstream status and classification attached to an attempt response.
#[derive(Debug, Clone)]
struct UpstreamSummary {
    /// HTTP status observed from the upstream service, if headers arrived.
    status_code: Option<u16>,
    /// Stable upstream result classification.
    outcome: &'static str,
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
enum AttemptOutcome {
    /// Final HTTP response ready for downstream client.
    Respond(Response),
    /// Retryable failure before first byte, optionally preserving upstream error body.
    Retry(Option<(StatusCode, Vec<u8>, Option<String>)>),
}

/// Executes Stages ④ & ⑤ for each target in `plan.endpoints` with automatic pre-first-byte
/// fallback on transport error or configured HTTP fallback status codes.
async fn dispatch_plan(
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
    finalize_response_body(
        response,
        state.clone(),
        Arc::clone(catalog),
        finalize_ctx,
        attempts,
        upstream_status,
        upstream_outcome,
        downstream_status,
    )
}

/// Per-body stream wrapper that invokes `onFinalize` once delivery completes or disconnects.
struct FinalizeBodyState {
    /// Underlying response body byte stream.
    source: BoxStream<'static, Result<bytes::Bytes, std::io::Error>>,
    /// Shared gateway application state.
    state: AppState,
    /// Catalog snapshot captured for this request.
    catalog: Arc<RuntimeCatalog>,
    /// Frozen request context snapshot.
    ctx: ScriptContext,
    /// Number of upstream attempts executed.
    attempt_count: usize,
    /// Final upstream HTTP status code, if any.
    upstream_status: Option<u16>,
    /// Final upstream outcome classification.
    upstream_outcome: String,
    /// Downstream HTTP status code returned to caller.
    downstream_status: u16,
    /// Guards against running `onFinalize` more than once.
    finalized: bool,
}

impl FinalizeBodyState {
    /// Runs `onFinalize` once with the observed `downstream_outcome`.
    async fn finalize(&mut self, downstream_outcome: &str) {
        if self.finalized {
            return;
        }
        self.finalized = true;
        let status = self.downstream_status;
        if let Ok(id) = Uuid::parse_str(&self.ctx.request.uid) {
            self.state.realtime.update_request(id, |item| {
                item.phase = if downstream_outcome == "delivered" && status < 400 {
                    "completed"
                } else {
                    "failed"
                }
                .into();
                item.status_code = Some(status);
                if item.phase == "failed" {
                    item.error_category = Some(
                        if downstream_outcome == "disconnected" {
                            "disconnected"
                        } else {
                            "request_failed"
                        }
                        .into(),
                    );
                }
            });
        }
        match run_finalize_hooks(
            &self.state,
            &self.catalog,
            &self.ctx,
            self.attempt_count,
            self.upstream_status,
            &self.upstream_outcome,
            self.downstream_status,
            downstream_outcome,
        )
        .await
        {
            Ok(audit) => schedule_finalize_audit(&self.state, &self.ctx, &audit),
            Err(err) => {
                warn!(request_id = %self.ctx.request.uid, error = %err, "onFinalize script failed");
            }
        }
    }
}

impl Drop for FinalizeBodyState {
    fn drop(&mut self) {
        if self.finalized {
            return;
        }
        self.finalized = true;
        if let Ok(id) = Uuid::parse_str(&self.ctx.request.uid) {
            self.state.realtime.update_request(id, |item| {
                item.phase = "failed".into();
                item.status_code = Some(self.downstream_status);
                item.error_category = Some("disconnected".into());
            });
        }
        let state = self.state.clone();
        let catalog = Arc::clone(&self.catalog);
        let ctx = self.ctx.clone();
        let attempt_count = self.attempt_count;
        let upstream_status = self.upstream_status;
        let upstream_outcome = self.upstream_outcome.clone();
        let downstream_status = self.downstream_status;
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                match run_finalize_hooks(
                    &state,
                    &catalog,
                    &ctx,
                    attempt_count,
                    upstream_status,
                    &upstream_outcome,
                    downstream_status,
                    "disconnected",
                )
                .await
                {
                    Ok(audit) => schedule_finalize_audit(&state, &ctx, &audit),
                    Err(err) => warn!(request_id = %ctx.request.uid, error = %err, "onFinalize script failed after client disconnect"),
                }
            });
        }
    }
}

/// Wraps the response body stream so `onFinalize` fires on normal completion or client disconnect.
#[allow(clippy::too_many_arguments)]
fn finalize_response_body(
    response: Response,
    state: AppState,
    catalog: Arc<RuntimeCatalog>,
    ctx: ScriptContext,
    attempt_count: usize,
    upstream_status: Option<u16>,
    upstream_outcome: &str,
    downstream_status: u16,
) -> Response {
    let (parts, body) = response.into_parts();
    let source: BoxStream<'static, Result<bytes::Bytes, std::io::Error>> = Box::pin(
        body.into_data_stream()
            .map(|item| item.map_err(std::io::Error::other)),
    );
    let wrapped = stream::unfold(
        FinalizeBodyState {
            source,
            state,
            catalog,
            ctx,
            attempt_count,
            upstream_status,
            upstream_outcome: upstream_outcome.to_string(),
            downstream_status,
            finalized: false,
        },
        |mut wrapped| async move {
            match wrapped.source.next().await {
                Some(Ok(bytes)) => Some((Ok(bytes), wrapped)),
                Some(Err(err)) => {
                    wrapped.finalize("disconnected").await;
                    Some((Err(err), wrapped))
                }
                None => {
                    let outcome = if (200..300).contains(&wrapped.downstream_status) {
                        "delivered"
                    } else {
                        "rejected"
                    };
                    wrapped.finalize(outcome).await;
                    None
                }
            }
        },
    );
    Response::from_parts(parts, Body::from_stream(wrapped))
}

/// Dispatches a frozen plan and reports the number of endpoints actually attempted.
async fn dispatch_plan_inner(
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
#[allow(clippy::too_many_arguments)]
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
        warn!(
            provider_id = %endpoint.provider_id,
            model_id = %endpoint.model_id,
            "route selected missing provider/model endpoint"
        );
        return AttemptOutcome::Retry(None);
    };

    let attempt_uid = if idx == 0 { parent_uid } else { Uuid::new_v4() };
    state.realtime.update_request(parent_uid, |item| {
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
            warn!(attempt = attempt_num, provider = %provider.id, model = %model.id, error = %err, "stage ④/⑤ script failed");
            return AttemptOutcome::Respond(openai_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("Upstream attempt script error: {err}"),
                "script_error",
            ));
        }
    };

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

/// Sends one prepared HTTP request upstream and maps fallback statuses or streaming responses.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
async fn send_upstream_attempt(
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
    if outbound_body.get("stream").and_then(Value::as_bool) != Some(true) {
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
    let keep_error_payload =
        state.config.database.log_full_payload || state.config.database.log_error_payload;
    let saved_headers = keep_error_payload.then_some(outbound_headers);
    let saved_body = keep_error_payload.then_some(outbound_body);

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
                    warn!(attempt = attempt_num, provider = %provider_id, model = %model_id, error = %err, "upstream connection failed; falling back");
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

/// Handles a terminal HTTP error response and consults `onUpstreamError` before retry.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
async fn handle_upstream_http_error(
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
    let error_context = json!({
        "category": "http",
        "message": error_message,
        "statusCode": status_u16,
        "code": body.pointer("/error/code").cloned().unwrap_or(Value::Null),
        "type": body.pointer("/error/type").cloned().unwrap_or(Value::Null),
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
                Some(body.clone()),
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
        Some(body),
        reasoning_effort,
        outbound_headers,
        outbound_body,
        started_at,
        timings,
    );
    outcome
}

/// Decision returned by `onFinalize` lifecycle hooks.
#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum FinalizeDecision {
    /// Continue without extra audit fields or with an optional audit map.
    Continue {
        /// Optional audit fields.
        #[serde(default)]
        audit: Map<String, Value>,
    },
    /// Record explicit audit fields in system logs.
    Audit {
        /// Audit fields map.
        fields: Map<String, Value>,
    },
}

/// Schedules bounded finalization audit fields for asynchronous persistence.
fn schedule_finalize_audit(state: &AppState, ctx: &ScriptContext, audit: &[Value]) {
    if audit.is_empty() {
        return;
    }
    let Some(pool) = state.db_pool.clone() else {
        warn!(request_id = %ctx.request.uid, "onFinalize audit fields were not persisted: database is unavailable");
        return;
    };
    let details = json!({
        "requestId": ctx.request.uid,
        "routeId": ctx.route.rule_id,
        "audits": audit,
    });
    tokio::spawn(async move {
        crate::db::log_system_event(
            &pool,
            "script_finalize_audit",
            "info",
            "Script lifecycle audit fields",
            details,
        )
        .await;
    });
}

/// Executes terminal route, call-model, and project hooks with a compact final outcome summary.
#[allow(clippy::too_many_arguments)]
async fn run_finalize_hooks(
    state: &AppState,
    catalog: &RuntimeCatalog,
    ctx: &ScriptContext,
    attempt_count: usize,
    upstream_status: Option<u16>,
    upstream_outcome: &str,
    downstream_status: u16,
    downstream_outcome: &str,
) -> anyhow::Result<Vec<Value>> {
    let mut units = finalize_hook_units(catalog, ctx)?;
    let request = json!({
        "requestId": ctx.request.uid,
        "attempt": ctx.request.attempt,
        "isStream": ctx.request.signals.is_stream,
        "project": &ctx.project,
        "callModel": &ctx.call_model,
    });
    let final_context = json!({
        "request": request,
        "route": { "ruleId": ctx.route.rule_id, "attempts": attempt_count },
        "upstream": { "statusCode": upstream_status, "outcome": upstream_outcome },
        "downstream": { "statusCode": downstream_status, "outcome": downstream_outcome },
        "state": &ctx.state,
    });
    let mut audits = Vec::new();
    let mut audit_field_count = 0usize;
    for unit in units.drain(..) {
        let output = state
            .engine
            .execute_lifecycle_hook(unit, "onFinalize", &final_context)
            .await
            .map_err(|err| {
                anyhow::anyhow!(
                    "script '{}' ('{}'), hook onFinalize failed: {err:#}",
                    unit.name,
                    unit.id
                )
            })?;
        let Some(output) = output else { continue };
        let decision: FinalizeDecision = serde_json::from_value(output).map_err(|err| {
            anyhow::anyhow!(
                "script '{}' ('{}'), hook onFinalize returned invalid action: {err}",
                unit.name,
                unit.id
            )
        })?;
        let fields = match decision {
            FinalizeDecision::Continue { audit } => audit,
            FinalizeDecision::Audit { fields } => fields,
        };
        audit_field_count = audit_field_count.saturating_add(fields.len());
        if audit_field_count > 64 {
            anyhow::bail!("onFinalize chain returned more than 64 audit fields");
        }
        if !fields.is_empty() {
            audits.push(json!({ "scriptId": unit.id, "scriptName": unit.name, "fields": fields }));
        }
    }
    if serde_json::to_vec(&audits)?.len() > 16 * 1024 {
        anyhow::bail!("onFinalize chain audit output exceeded 16 KiB");
    }
    Ok(audits)
}

/// Resolves the ordered route, call-model, and project finalize hooks.
fn finalize_hook_units<'a>(
    catalog: &'a RuntimeCatalog,
    ctx: &ScriptContext,
) -> anyhow::Result<Vec<&'a CompiledScriptUnit>> {
    let project = catalog.find_project(&ctx.project.id).ok_or_else(|| {
        anyhow::anyhow!(
            "finalize project '{}' is missing from catalog",
            ctx.project.id
        )
    })?;
    let call_model = project
        .call_models
        .iter()
        .find(|item| item.id == ctx.call_model.id)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "finalize call model '{}/{}' is missing from catalog",
                ctx.project.id,
                ctx.call_model.id
            )
        })?;
    let route_id = ctx.route.rule_id.as_deref();
    let route = route_id.and_then(|id| catalog.routes.iter().find(|item| item.id == id));
    if route_id.is_some() && route.is_none() {
        anyhow::bail!(
            "finalize route '{}' is missing from catalog",
            route_id.unwrap_or_default()
        );
    }
    let mut units = Vec::new();
    if let Some(route) = route {
        units.extend(
            route
                .compiled
                .units
                .iter()
                .filter(|unit| unit.hooks.iter().any(|hook| hook == "onFinalize")),
        );
    }
    units.extend(
        call_model
            .compiled
            .units
            .iter()
            .filter(|unit| unit.hooks.iter().any(|hook| hook == "onFinalize")),
    );
    units.extend(
        project
            .compiled
            .units
            .iter()
            .filter(|unit| unit.hooks.iter().any(|hook| hook == "onFinalize")),
    );
    Ok(units)
}

/// Builds final outbound headers (with provider bearer fallback) and body (`stream_options`)
/// by moving `body` and `headers` out of `attempt_ctx` without deep cloning.
fn prepare_outbound_payload(
    attempt_ctx: &mut ScriptContext,
    api_key: &str,
) -> (BTreeMap<String, String>, Map<String, Value>) {
    let mut outbound_body = std::mem::take(&mut attempt_ctx.request.body);
    if attempt_ctx.request.signals.is_stream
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

/// Streams SSE bytes through `InspectedByteStream` with zero buffering delay.
#[allow(clippy::too_many_lines)]
async fn stream_sse_response(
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
            warn!(request_uid = %record.request_uid, provider = %record.provider_id, model = %record.model_id, attempt = record.attempt_index, error = %error, "SSE request interrupted");
        } else {
            info!(request_uid = %record.request_uid, provider = %record.provider_id, model = %record.model_id, attempt = record.attempt_index, ttft_ms = record.ttft_ms, decode_tps = record.decode_tps, tokens = record.total_tokens, "completed SSE request");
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
    (
        status,
        response_headers,
        Body::from_stream(inspected_stream),
    )
        .into_response()
}

/// Buffers transformed SSE bytes through the first complete event, then resumes streaming the tail.
async fn stage_sse_prefix(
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
async fn collect_bounded_sse(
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
fn transform_sse_events(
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

/// Structured action returned by an upstream failure hook before downstream commitment.
#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum UpstreamErrorDecision {
    /// Proceed with default gateway error handling / configured retry codes.
    Continue,
    /// Pass the upstream error through without retrying fallback candidates.
    PassThrough,
    /// Advance to the next planned fallback candidate if one remains.
    NextCandidate,
    /// Return a normalized JSON error response to the caller.
    NormalizeError {
        /// HTTP status code (`400..=599`).
        status_code: u16,
        /// JSON error payload.
        body: Value,
    },
    /// Return a valid empty completion to conclude the caller's turn.
    EmptyCompletion,
}

/// Executes scoped upstream-error hooks and validates their structured terminal action.
async fn run_upstream_error_hooks(
    state: &AppState,
    catalog: &RuntimeCatalog,
    ctx: &ScriptContext,
    error: Value,
) -> anyhow::Result<Option<UpstreamErrorDecision>> {
    let units = response_hook_units(catalog, ctx, "onUpstreamError")?;
    for unit in units {
        let input = json!({
            "request": {
                "requestId": ctx.request.uid,
                "attemptId": format!("{}:{}", ctx.request.uid, ctx.request.attempt),
                "attempt": ctx.request.attempt,
                "isStream": ctx.request.signals.is_stream,
                "project": &ctx.project,
                "callModel": &ctx.call_model,
            },
            "error": error,
            "downstream": { "committed": false, "statusCode": null },
        });
        let output = state
            .engine
            .execute_lifecycle_hook(unit, "onUpstreamError", &input)
            .await
            .map_err(|err| {
                anyhow::anyhow!(
                    "script '{}' ('{}'), hook onUpstreamError failed: {err:#}",
                    unit.name,
                    unit.id
                )
            })?;
        let Some(output) = output else { continue };
        let decision: UpstreamErrorDecision = serde_json::from_value(output).map_err(|err| {
            anyhow::anyhow!(
                "script '{}' ('{}'), hook onUpstreamError returned invalid action: {err}",
                unit.name,
                unit.id
            )
        })?;
        if let UpstreamErrorDecision::NormalizeError { status_code, .. } = &decision
            && !(400..=599).contains(status_code)
        {
            anyhow::bail!(
                "script '{}' ('{}'), hook onUpstreamError normalizeError statusCode must be 400..=599",
                unit.name,
                unit.id
            );
        }
        return Ok(Some(decision));
    }
    Ok(None)
}

/// Formats a valid empty `OpenAI` completion requested by an upstream-error action.
fn empty_completion_response(ctx: &ScriptContext) -> Response {
    if ctx.request.signals.is_stream {
        let body = format!(
            "data: {{\"id\":\"{}\",\"object\":\"chat.completion.chunk\",\"model\":{},\"choices\":[{{\"index\":0,\"delta\":{{}},\"finish_reason\":\"stop\"}}]}}\n\ndata: [DONE]\n\n",
            ctx.request.uid,
            serde_json::to_string(&ctx.call_model.id).unwrap_or_else(|_| "\"unknown\"".to_string())
        );
        let mut headers = HeaderMap::new();
        headers.insert(
            CONTENT_TYPE,
            HeaderValue::from_static("text/event-stream; charset=utf-8"),
        );
        return (StatusCode::OK, headers, body).into_response();
    }
    Json(json!({
        "id": ctx.request.uid.clone(),
        "object": "chat.completion",
        "model": ctx.call_model.id,
        "choices": [{ "index": 0, "message": { "role": "assistant", "content": "" }, "finish_reason": "stop" }],
        "usage": { "prompt_tokens": 0, "completion_tokens": 0, "total_tokens": 0 }
    })).into_response()
}

/// Structured response-header action returned before downstream commitment.
#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum ResponseHeadersDecision {
    /// Continue with default pass-through buffering.
    Continue {
        /// Optional per-attempt response state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
    },
    /// Configure permitted response headers and buffering mode.
    ConfigureResponse {
        /// Header additions/removals (`null` removes a header).
        #[serde(default)]
        headers: BTreeMap<String, Option<String>>,
        /// Buffering mode (`none`, `prefix`, or `whole`).
        buffer: String,
        /// Optional per-attempt response state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
    },
}

/// Validates sync response-header actions and collects permitted header edits and state.
async fn apply_response_headers(
    state: &AppState,
    ctx: &ScriptContext,
    upstream: &Value,
    units: Vec<&CompiledScriptUnit>,
    mut headers: HeaderMap,
) -> anyhow::Result<(HeaderMap, Map<String, Value>, String)> {
    let mut response_state = Map::new();
    let mut buffer_mode = "none".to_string();
    for unit in units {
        let input = json!({
            "request": {
                "requestId": ctx.request.uid,
                "attemptId": format!("{}:{}", ctx.request.uid, ctx.request.attempt),
                "attempt": ctx.request.attempt,
                "isStream": ctx.request.signals.is_stream,
                "project": &ctx.project,
                "callModel": &ctx.call_model,
            },
            "upstream": upstream,
            "state": &response_state,
        });
        let output = state
            .engine
            .execute_lifecycle_hook(unit, "onResponseHeaders", &input)
            .await
            .map_err(|err| {
                anyhow::anyhow!(
                    "script '{}' ('{}'), hook onResponseHeaders failed: {err:#}",
                    unit.name,
                    unit.id
                )
            })?;
        let Some(output) = output else { continue };
        let decision: ResponseHeadersDecision = serde_json::from_value(output).map_err(|err| {
            anyhow::anyhow!(
                "script '{}' ('{}'), hook onResponseHeaders returned an invalid action: {err}",
                unit.name,
                unit.id
            )
        })?;
        match decision {
            ResponseHeadersDecision::Continue { state_patch } => {
                if let Some(patch) = state_patch {
                    response_state.extend(patch);
                }
            }
            ResponseHeadersDecision::ConfigureResponse {
                headers: patch,
                buffer,
                state_patch,
            } => {
                if buffer == "whole" || (buffer == "prefix" && buffer_mode == "none") {
                    buffer_mode.clone_from(&buffer);
                }
                if !matches!(buffer.as_str(), "none" | "prefix" | "whole") {
                    anyhow::bail!(
                        "script '{}' ('{}'), hook onResponseHeaders returned unknown buffer mode '{buffer}'",
                        unit.name,
                        unit.id
                    );
                }
                for (name, value) in patch {
                    let header_name = HeaderName::try_from(name.as_str())
                        .map_err(|err| anyhow::anyhow!("script '{}' ('{}'), hook onResponseHeaders supplied invalid header name: {err}", unit.name, unit.id))?;
                    if is_protected_response_header(&header_name) {
                        anyhow::bail!(
                            "script '{}' ('{}'), hook onResponseHeaders cannot modify protected header '{}'",
                            unit.name,
                            unit.id,
                            header_name
                        );
                    }
                    match value {
                        Some(value) => {
                            let header_value = HeaderValue::from_str(&value)
                                .map_err(|err| anyhow::anyhow!("script '{}' ('{}'), hook onResponseHeaders supplied invalid value for '{}': {err}", unit.name, unit.id, header_name))?;
                            headers.insert(header_name, header_value);
                        }
                        None => {
                            headers.remove(header_name);
                        }
                    }
                }
                if let Some(patch) = state_patch {
                    response_state.extend(patch);
                }
            }
        }
    }
    Ok((headers, response_state, buffer_mode))
}

/// Structured JSON response transformation action.
#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum ResponseDecision {
    /// Keep the JSON response unchanged, optionally updating response state.
    Continue {
        /// Optional per-attempt response state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
    },
    /// Replace the non-streaming JSON response payload.
    ReplaceJson {
        /// Replacement JSON response body.
        body: Value,
        /// Optional per-attempt response state patch.
        #[serde(default)]
        state_patch: Option<Map<String, Value>>,
    },
}

/// Executes the response body stage after the complete upstream JSON body has been buffered.
async fn apply_response_hooks(
    state: &AppState,
    ctx: &ScriptContext,
    upstream: &Value,
    original_json: Value,
    mut response_state: Map<String, Value>,
    units: Vec<&CompiledScriptUnit>,
) -> anyhow::Result<Value> {
    let mut body = original_json;
    for unit in units {
        let input = json!({
            "request": {
                "requestId": ctx.request.uid,
                "attemptId": format!("{}:{}", ctx.request.uid, ctx.request.attempt),
                "attempt": ctx.request.attempt,
                "isStream": ctx.request.signals.is_stream,
                "project": &ctx.project,
                "callModel": &ctx.call_model,
            },
            "upstream": upstream,
            "originalJson": &body,
            "responseState": &response_state,
        });
        let output = state
            .engine
            .execute_lifecycle_hook(unit, "onResponse", &input)
            .await
            .map_err(|err| {
                anyhow::anyhow!(
                    "script '{}' ('{}'), hook onResponse failed: {err:#}",
                    unit.name,
                    unit.id
                )
            })?;
        let Some(output) = output else { continue };
        let decision: ResponseDecision = serde_json::from_value(output).map_err(|err| {
            anyhow::anyhow!(
                "script '{}' ('{}'), hook onResponse returned an invalid action: {err}",
                unit.name,
                unit.id
            )
        })?;
        match decision {
            ResponseDecision::Continue { state_patch } => {
                if let Some(patch) = state_patch {
                    response_state.extend(patch);
                }
            }
            ResponseDecision::ReplaceJson {
                body: replacement,
                state_patch,
            } => {
                body = replacement;
                if let Some(patch) = state_patch {
                    response_state.extend(patch);
                }
            }
        }
    }
    Ok(body)
}

/// Resolves hooks in the required provider, supply model, route, call-model, project order.
fn response_hook_units<'a>(
    catalog: &'a RuntimeCatalog,
    ctx: &ScriptContext,
    hook_name: &str,
) -> anyhow::Result<Vec<&'a CompiledScriptUnit>> {
    let mut units = Vec::new();
    let Some(provider) = ctx.provider.as_ref() else {
        anyhow::bail!("response hook context is missing provider")
    };
    let Some(model) = ctx.model.as_ref() else {
        anyhow::bail!("response hook context is missing model")
    };
    let provider_cfg = catalog.find_provider(&provider.id).ok_or_else(|| {
        anyhow::anyhow!(
            "response provider '{}' is missing from catalog",
            provider.id
        )
    })?;
    let (_, model_cfg) = catalog.find_model(&provider.id, &model.id).ok_or_else(|| {
        anyhow::anyhow!(
            "response model '{}/{}' is missing from catalog",
            provider.id,
            model.id
        )
    })?;
    let project = catalog.find_project(&ctx.project.id).ok_or_else(|| {
        anyhow::anyhow!(
            "response project '{}' is missing from catalog",
            ctx.project.id
        )
    })?;
    let call_model = project
        .call_models
        .iter()
        .find(|item| item.id == ctx.call_model.id)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "response call model '{}/{}' is missing from catalog",
                ctx.project.id,
                ctx.call_model.id
            )
        })?;
    let route = catalog
        .routes
        .iter()
        .find(|item| item.id == ctx.route.rule_id.as_deref().unwrap_or_default())
        .ok_or_else(|| anyhow::anyhow!("selected response route is missing from catalog"))?;
    for chain in [
        &provider_cfg.compiled,
        &model_cfg.compiled,
        &route.compiled,
        &call_model.compiled,
        &project.compiled,
    ] {
        units.extend(
            chain
                .units
                .iter()
                .filter(|unit| unit.hooks.iter().any(|hook| hook == hook_name)),
        );
    }
    Ok(units)
}

/// Reads upstream response metadata while filtering credentials and cookies.
fn sanitized_upstream_context(
    status: StatusCode,
    content_type: Option<&str>,
    headers: &HeaderMap,
) -> Value {
    let safe_headers: BTreeMap<_, _> = headers
        .iter()
        .filter_map(|(name, value)| {
            let key = name.as_str().to_ascii_lowercase();
            if matches!(
                key.as_str(),
                "authorization"
                    | "cookie"
                    | "set-cookie"
                    | "proxy-authorization"
                    | "www-authenticate"
                    | "proxy-authenticate"
                    | "x-api-key"
            ) {
                return None;
            }
            value.to_str().ok().map(|value| (key, value.to_string()))
        })
        .collect();
    json!({
        "statusCode": status.as_u16(),
        "protocol": "http",
        "headers": safe_headers,
        "contentType": content_type,
    })
}

/// Authenticated response to upstream service failures must remain distinct from script failures.
/// Buffers and inspects a complete non-streaming upstream response.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
async fn buffer_json_response(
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

/// Finalizes inspection and writes failure telemetry before returning a gateway script error.
fn finalize_response_error(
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

/// Filters authorization and cookie headers from the inbound lifecycle context.
fn script_visible_headers(headers: &HeaderMap) -> BTreeMap<String, String> {
    headers
        .iter()
        .filter_map(|(name, value)| {
            let lower = name.as_str().to_ascii_lowercase();
            if matches!(
                lower.as_str(),
                "authorization" | "cookie" | "set-cookie" | "proxy-authorization" | "x-api-key"
            ) {
                return None;
            }
            value.to_str().ok().map(|value| (lower, value.to_string()))
        })
        .collect()
}

/// Returns whether a response header is reserved for gateway protocol control.
fn is_protected_response_header(name: &HeaderName) -> bool {
    matches!(
        name.as_str(),
        "connection"
            | "transfer-encoding"
            | "content-length"
            | "set-cookie"
            | "www-authenticate"
            | "proxy-authenticate"
    )
}

/// Verifies the request's `Authorization: Bearer <token>` against the path project's `apiKey`.
///
/// Unknown projects, projects without a configured key, and wrong/missing tokens all produce the
/// same `401` response so project IDs cannot be enumerated.
fn verify_project_auth(
    catalog: &crate::catalog::RuntimeCatalog,
    project_id: &str,
    headers: &HeaderMap,
) -> Option<Response> {
    let authorized = extract_bearer_token(headers)
        .is_some_and(|token| catalog.verify_project_key(project_id, token));

    if authorized {
        None
    } else {
        Some(openai_error(
            StatusCode::UNAUTHORIZED,
            "Invalid or missing project Bearer API key",
            "authentication_error",
        ))
    }
}

/// Extracts Bearer token from `Authorization` header.
fn extract_bearer_token(headers: &HeaderMap) -> Option<&str> {
    let auth = headers.get("authorization")?.to_str().ok()?.trim();
    auth.strip_prefix("Bearer ")
        .or_else(|| auth.strip_prefix("bearer "))
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Injects `authorization: Bearer <api_key>` unless Stage ⑤ already defined an authorization header.
fn inject_provider_auth_if_absent(headers: &mut BTreeMap<String, String>, api_key: &str) {
    if api_key.trim().is_empty() {
        return;
    }
    let has_auth = headers
        .keys()
        .any(|k| k.eq_ignore_ascii_case("authorization"));
    if !has_auth {
        headers.insert("authorization".to_string(), format!("Bearer {api_key}"));
    }
}

/// Applies script-prepared outbound headers while ensuring `Content-Type` is sent at most once.
///
/// Stage ① seeds `"content-type": "application/json"`, and scripts may override or remove it.
/// Because `reqwest::RequestBuilder::header` appends rather than replaces, always calling
/// `.header(CONTENT_TYPE, "application/json")` afterward emits duplicate `content-type` headers
/// that strict upstreams (such as `DeepSeek`) reject with HTTP 415.
fn apply_outbound_headers(
    mut req_builder: reqwest::RequestBuilder,
    outbound_headers: &BTreeMap<String, String>,
) -> reqwest::RequestBuilder {
    let mut has_content_type = false;
    for (k, v) in outbound_headers {
        if k.eq_ignore_ascii_case("content-type") {
            if has_content_type {
                continue;
            }
            has_content_type = true;
        }
        req_builder = req_builder.header(k, v);
    }
    if !has_content_type {
        req_builder = req_builder.header(CONTENT_TYPE, "application/json");
    }
    req_builder
}

/// Redacts sensitive authorization headers before storing debug payload snapshots.
fn redact_headers_json(headers: &BTreeMap<String, String>) -> Value {
    let mut map = Map::new();
    for (k, v) in headers {
        if k.eq_ignore_ascii_case("authorization") || k.eq_ignore_ascii_case("x-api-key") {
            map.insert(k.clone(), Value::String("***REDACTED***".to_string()));
        } else {
            map.insert(k.clone(), Value::String(v.clone()));
        }
    }
    Value::Object(map)
}

/// Builds `InspectionMetadata` from a prepared Stage ⑤ `ScriptContext`.
#[allow(clippy::too_many_arguments)]
fn build_inspection_metadata(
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
fn record_failed_attempt(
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

/// Formats a standard `OpenAI` JSON error response.
fn openai_error(status: StatusCode, message: &str, err_type: &str) -> Response {
    (
        status,
        Json(json!({
            "error": {
                "message": message,
                "type": err_type,
                "code": status.as_u16()
            }
        })),
    )
        .into_response()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn prefix_buffer_stages_first_complete_event_and_preserves_remainder() {
        let source = stream::iter([
            Ok::<_, std::io::Error>(bytes::Bytes::from_static(b"data: first\n\n")),
            Ok(bytes::Bytes::from_static(b"data: tail")),
        ])
        .boxed();
        let result = stage_sse_prefix(source, 128).await;
        let (prefix, remainder) = match result {
            Ok(result) => result,
            Err(error) => panic!("prefix staging failed: {error}"),
        };
        assert_eq!(prefix, bytes::Bytes::from_static(b"data: first\n\n"));
        let tail = remainder.collect::<Vec<_>>().await;
        assert_eq!(tail.len(), 1);
        let tail_bytes = match &tail[0] {
            Ok(bytes) => bytes.as_ref(),
            Err(error) => panic!("unexpected tail stream error: {error}"),
        };
        assert_eq!(tail_bytes, b"data: tail");
    }

    #[tokio::test]
    async fn whole_buffering_enforces_byte_limit_before_returning_a_body() {
        let source = stream::iter([
            Ok::<_, std::io::Error>(bytes::Bytes::from_static(b"1234")),
            Ok(bytes::Bytes::from_static(b"5678")),
        ])
        .boxed();
        assert!(collect_bounded_sse(source, 7).await.is_err());

        let source = stream::iter([Ok::<_, std::io::Error>(bytes::Bytes::from_static(
            b"data: complete\n\n",
        ))])
        .boxed();
        assert_eq!(
            collect_bounded_sse(source, 64).await,
            Ok(bytes::Bytes::from_static(b"data: complete\n\n"))
        );
    }

    #[tokio::test]
    async fn chat_route_disables_axum_default_body_limit() {
        use axum::http::Request;
        use tower::ServiceExt;

        let state = AppState::new(
            crate::config::AppConfig::default(),
            Arc::new(arc_swap::ArcSwap::from_pointee(RuntimeCatalog::default())),
            crate::metrics_cache::MetricsCache::new(&crate::config::MetricsConfig::default()),
            crate::script_engine::ScriptEngine::new(crate::config::ScriptEngineConfig::default()),
            None,
            None,
        )
        .unwrap();
        let app = router().with_state(state);

        // This body exceeds both Axum's 2 MiB default and the previous 32 MiB cap;
        // it reaches the handler's 401 response instead of being rejected as 413.
        let payload = format!("{{\"padding\":\"{}\"}}", "a".repeat(33 * 1024 * 1024));
        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/model/test/v1/chat/completions")
                    .header(CONTENT_TYPE, "application/json")
                    .body(Body::from(payload))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }

    #[test]
    fn apply_outbound_headers_does_not_duplicate_content_type() {
        let client = reqwest::Client::new();

        let mut seeded = BTreeMap::new();
        seeded.insert("content-type".to_string(), "application/json".to_string());
        seeded.insert("authorization".to_string(), "Bearer sk-test".to_string());
        let req = apply_outbound_headers(client.post("https://api.example.com"), &seeded)
            .build()
            .unwrap();
        let cts: Vec<&str> = req
            .headers()
            .get_all(CONTENT_TYPE)
            .iter()
            .map(|v| v.to_str().unwrap())
            .collect();
        assert_eq!(cts, vec!["application/json"]);

        let empty = BTreeMap::new();
        let req_default = apply_outbound_headers(client.post("https://api.example.com"), &empty)
            .build()
            .unwrap();
        let default_cts: Vec<&str> = req_default
            .headers()
            .get_all(CONTENT_TYPE)
            .iter()
            .map(|v| v.to_str().unwrap())
            .collect();
        assert_eq!(default_cts, vec!["application/json"]);

        let mut mixed_case = BTreeMap::new();
        mixed_case.insert(
            "Content-Type".to_string(),
            "application/json; charset=utf-8".to_string(),
        );
        mixed_case.insert("content-type".to_string(), "application/json".to_string());
        let req_override =
            apply_outbound_headers(client.post("https://api.example.com"), &mixed_case)
                .build()
                .unwrap();
        let override_cts: Vec<&str> = req_override
            .headers()
            .get_all(CONTENT_TYPE)
            .iter()
            .map(|v| v.to_str().unwrap())
            .collect();
        assert_eq!(override_cts, vec!["application/json; charset=utf-8"]);
    }
}
