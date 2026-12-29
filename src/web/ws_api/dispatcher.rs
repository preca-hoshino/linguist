//! WebSocket RPC method dispatcher and topic snapshot/delta evaluator.

use std::collections::HashMap;
use std::sync::{Arc, Mutex as StdMutex, OnceLock};
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::auth::session::AdminSession;
use crate::mcp_gateway::admin_api::{McpLogsQuery, query_recent_mcp_logs_value};
use crate::service::api_error::ApiError;
use crate::service::billing::{
    AttemptsQuery, DashboardQuery, FxQuery, ReportQuery, query_billing_attempts_value,
    query_billing_dashboard_value, query_billing_report_value, query_fx_value,
};
use crate::service::catalog::{
    BatchInput, Parameters as CatalogParameters, ReorderInput, SimulateRouteInput,
    ValidateScriptsInput, batch_catalog_value, create_catalog_value, delete_catalog_value,
    query_catalog_detail_value, query_catalog_list_value, query_catalog_status_value,
    reorder_catalog_value, simulate_route_value, update_catalog_value, validate_scripts_value,
};
use crate::service::script_inspector::{
    EntityOptionsQuery, InspectorEventInput, InspectorRequestInput,
    query_entity_picker_options_value, run_inspector_event_value, run_inspector_init_value,
    run_inspector_render_value,
};
use crate::service::stats::{
    DailyModelsQuery, LeaderboardQuery, MonitoringQuery, OverviewQuery, RecentRequestsQuery,
    RuntimeMonitoringQuery, compute_monitoring_runtime, is_legacy_runtime_window,
    query_daily_models_value, query_leaderboard_value, query_monitoring_cost_value,
    query_monitoring_errors_value, query_monitoring_performance_value,
    query_monitoring_routing_value, query_monitoring_runtime_value, query_monitoring_scripts_value,
    query_monitoring_traffic_value, query_overview_value, query_recent_requests_value,
};
use crate::state::AppState;
use crate::web::ws_api::protocol::{PushMode, WsErrorPayload};

/// Parameters wrapper for `catalog.*` methods requiring a `resource` path segment.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CatalogResourceParams {
    /// Catalog resource name (`providers`, `provider-models`, `projects`, `project-models`, `routes`).
    resource: String,
    /// Query parameters for list/detail/delete.
    #[serde(flatten)]
    query: CatalogParameters,
}

/// Parameters wrapper for `catalog.create` and `catalog.update`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CatalogWriteParams {
    /// Catalog resource name.
    resource: String,
    /// Resource payload object.
    payload: Value,
}

/// Parameters wrapper for `catalog.reorder`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CatalogReorderParams {
    /// Catalog resource name.
    resource: String,
    /// Reorder payload.
    #[serde(flatten)]
    input: ReorderInput,
}

/// Parameters wrapper for `catalog.batch`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CatalogBatchParams {
    /// Catalog resource name.
    resource: String,
    /// Batch payload.
    #[serde(flatten)]
    input: BatchInput,
}

/// Converts an [`ApiError`] into a wire [`WsErrorPayload`].
pub(super) fn to_ws_error(err: ApiError) -> WsErrorPayload {
    WsErrorPayload {
        status: err.status.as_u16(),
        code: err.code,
        message: err.message,
    }
}

/// Deserializes an optional JSON value (defaulting `Value::Null` to `{}`) into `T`.
fn parse_params<T: serde::de::DeserializeOwned>(params: Value) -> Result<T, ApiError> {
    let normalized = if params.is_null() { json!({}) } else { params };
    serde_json::from_value(normalized).map_err(|err| {
        ApiError::with_message(StatusCode::BAD_REQUEST, "invalid_params", err.to_string())
    })
}

/// Executes a one-shot WebSocket RPC method, enforcing CSRF on write operations.
pub(super) async fn dispatch_rpc(
    state: &AppState,
    session: &AdminSession,
    method: &str,
    params: Value,
    csrf_token: Option<&str>,
) -> Result<Value, ApiError> {
    if method == "auth.me" {
        return Ok(json!({
            "authenticated": true,
            "subject": session.subject,
            "email": session.email,
            "displayName": session.display_name,
            "csrfToken": session.csrf_token,
            "expiresAt": session.expires_at,
        }));
    }
    if let Some(res) = dispatch_read_rpc(state, method, &params).await {
        return res;
    }
    dispatch_write_rpc(state, session, method, params, csrf_token).await
}

/// Dispatches read-only telemetry, monitoring, billing, and catalog RPC methods.
async fn dispatch_read_rpc(
    state: &AppState,
    method: &str,
    params: &Value,
) -> Option<Result<Value, ApiError>> {
    match method {
        "stats.overview" => Some(match parse_params::<OverviewQuery>(params.clone()) {
            Ok(query) => query_overview_value(state, &query, false).await,
            Err(err) => Err(err),
        }),
        "stats.leaderboard" => Some(match parse_params::<LeaderboardQuery>(params.clone()) {
            Ok(query) => query_leaderboard_value(state, &query, false).await,
            Err(err) => Err(err),
        }),
        "stats.dailyModels" => Some(match parse_params::<DailyModelsQuery>(params.clone()) {
            Ok(query) => query_daily_models_value(state, &query, false).await,
            Err(err) => Err(err),
        }),
        "stats.recentRequests" => Some(match parse_params::<RecentRequestsQuery>(params.clone()) {
            Ok(query) => query_recent_requests_value(state, &query).await,
            Err(err) => Err(err),
        }),
        "monitoring.traffic" => Some(match parse_params::<MonitoringQuery>(params.clone()) {
            Ok(query) => query_monitoring_traffic_value(state, &query, false).await,
            Err(err) => Err(err),
        }),
        "monitoring.performance" => Some(match parse_params::<MonitoringQuery>(params.clone()) {
            Ok(query) => query_monitoring_performance_value(state, &query, false).await,
            Err(err) => Err(err),
        }),
        "monitoring.routing" => Some(match parse_params::<MonitoringQuery>(params.clone()) {
            Ok(query) => query_monitoring_routing_value(state, &query, false).await,
            Err(err) => Err(err),
        }),
        "monitoring.errors" => Some(match parse_params::<MonitoringQuery>(params.clone()) {
            Ok(query) => query_monitoring_errors_value(state, &query, false).await,
            Err(err) => Err(err),
        }),
        "monitoring.cost" => Some(match parse_params::<MonitoringQuery>(params.clone()) {
            Ok(query) => query_monitoring_cost_value(state, &query, false).await,
            Err(err) => Err(err),
        }),
        "monitoring.scripts" => Some(match parse_params::<MonitoringQuery>(params.clone()) {
            Ok(query) => query_monitoring_scripts_value(state, &query, false).await,
            Err(err) => Err(err),
        }),
        "monitoring.runtime" => Some(
            match parse_params::<RuntimeMonitoringQuery>(params.clone()) {
                Ok(query) => query_monitoring_runtime_value(state, &query).await,
                Err(err) => Err(err),
            },
        ),
        "billing.fx" => Some(match parse_params::<FxQuery>(params.clone()) {
            Ok(query) => query_fx_value(state, &query).await,
            Err(err) => Err(err),
        }),
        "billing.dashboard" => Some(match parse_params::<DashboardQuery>(params.clone()) {
            Ok(query) => query_billing_dashboard_value(state, &query).await,
            Err(err) => Err(err),
        }),
        "billing.report" => Some(match parse_params::<ReportQuery>(params.clone()) {
            Ok(query) => query_billing_report_value(state, &query).await,
            Err(err) => Err(err),
        }),
        "billing.attempts" => Some(match parse_params::<AttemptsQuery>(params.clone()) {
            Ok(query) => query_billing_attempts_value(state, &query).await,
            Err(err) => Err(err),
        }),
        "catalog.status" => Some(query_catalog_status_value(state).await),
        "catalog.icons" => {
            Some(crate::service::custom_icons::catalog(state.db_pool.as_ref()).await)
        }
        "catalog.list" => Some(
            match parse_params::<CatalogResourceParams>(params.clone()) {
                Ok(p) => query_catalog_list_value(state, &p.resource, &p.query).await,
                Err(err) => Err(err),
            },
        ),
        "catalog.detail" => Some(
            match parse_params::<CatalogResourceParams>(params.clone()) {
                Ok(p) => query_catalog_detail_value(state, &p.resource, &p.query).await,
                Err(err) => Err(err),
            },
        ),
        "catalog.scripts.inspector.entityOptions" => {
            Some(match parse_params::<EntityOptionsQuery>(params.clone()) {
                Ok(q) => query_entity_picker_options_value(state, &q),
                Err(err) => Err(err),
            })
        }
        "batch.read" => Some(crate::service::batch::execute_batch_rpc(state, params.clone()).await),
        "mcp.info" => Some(Ok(crate::mcp::query_mcp_info_value(state))),
        "mcp.metrics" => Some(Ok(crate::mcp::query_mcp_metrics_value(state))),
        _ => None,
    }
}

/// Dispatches CSRF-protected write RPC methods.
async fn dispatch_write_rpc(
    state: &AppState,
    session: &AdminSession,
    method: &str,
    params: Value,
    csrf_token: Option<&str>,
) -> Result<Value, ApiError> {
    match method {
        "catalog.create" => {
            if !crate::service::auth::verify_csrf_token(session, csrf_token) {
                return Err(ApiError::new(StatusCode::FORBIDDEN, "csrf_mismatch"));
            }
            let p: CatalogWriteParams = parse_params(params)?;
            create_catalog_value(state, &p.resource, p.payload).await
        }
        "catalog.update" => {
            if !crate::service::auth::verify_csrf_token(session, csrf_token) {
                return Err(ApiError::new(StatusCode::FORBIDDEN, "csrf_mismatch"));
            }
            let p: CatalogWriteParams = parse_params(params)?;
            update_catalog_value(state, &p.resource, p.payload).await
        }
        "catalog.delete" => {
            if !crate::service::auth::verify_csrf_token(session, csrf_token) {
                return Err(ApiError::new(StatusCode::FORBIDDEN, "csrf_mismatch"));
            }
            let p: CatalogResourceParams = parse_params(params)?;
            delete_catalog_value(state, &p.resource, &p.query).await
        }
        "catalog.reorder" => {
            if !crate::service::auth::verify_csrf_token(session, csrf_token) {
                return Err(ApiError::new(StatusCode::FORBIDDEN, "csrf_mismatch"));
            }
            let p: CatalogReorderParams = parse_params(params)?;
            reorder_catalog_value(state, &p.resource, &p.input).await
        }
        "catalog.batch" => {
            if !crate::service::auth::verify_csrf_token(session, csrf_token) {
                return Err(ApiError::new(StatusCode::FORBIDDEN, "csrf_mismatch"));
            }
            let p: CatalogBatchParams = parse_params(params)?;
            batch_catalog_value(state, &p.resource, &p.input).await
        }
        "catalog.routes.simulate" => {
            if !crate::service::auth::verify_csrf_token(session, csrf_token) {
                return Err(ApiError::new(StatusCode::FORBIDDEN, "csrf_mismatch"));
            }
            let input: SimulateRouteInput = parse_params(params)?;
            simulate_route_value(state, &input).await
        }
        "catalog.scripts.validate" => {
            if !crate::service::auth::verify_csrf_token(session, csrf_token) {
                return Err(ApiError::new(StatusCode::FORBIDDEN, "csrf_mismatch"));
            }
            let input: ValidateScriptsInput = parse_params(params)?;
            validate_scripts_value(state, &input)
        }
        "catalog.scripts.inspector.init" => {
            if !crate::service::auth::verify_csrf_token(session, csrf_token) {
                return Err(ApiError::new(StatusCode::FORBIDDEN, "csrf_mismatch"));
            }
            let input: InspectorRequestInput = parse_params(params)?;
            run_inspector_init_value(state, input).await
        }
        "catalog.scripts.inspector.render" => {
            if !crate::service::auth::verify_csrf_token(session, csrf_token) {
                return Err(ApiError::new(StatusCode::FORBIDDEN, "csrf_mismatch"));
            }
            let input: InspectorRequestInput = parse_params(params)?;
            run_inspector_render_value(state, input).await
        }
        "catalog.scripts.inspector.event" => {
            if !crate::service::auth::verify_csrf_token(session, csrf_token) {
                return Err(ApiError::new(StatusCode::FORBIDDEN, "csrf_mismatch"));
            }
            let input: InspectorEventInput = parse_params(params)?;
            run_inspector_event_value(state, input).await
        }
        "mcp.token.rotate" => {
            if !crate::service::auth::verify_csrf_token(session, csrf_token) {
                return Err(ApiError::new(StatusCode::FORBIDDEN, "csrf_mismatch"));
            }
            crate::mcp::rotate_mcp_token_value(state).await
        }
        _ => Err(ApiError::with_message(
            StatusCode::NOT_FOUND,
            "unknown_method",
            format!("unknown RPC method '{method}'"),
        )),
    }
}

/// Validates whether a topic name and its parameters are supported for subscriptions.
pub(super) fn validate_subscription(topic: &str, params: &Value) -> Result<(), ApiError> {
    match topic {
        "stats.overview" => {
            let _: OverviewQuery = parse_params(params.clone())?;
            Ok(())
        }
        "stats.leaderboard" => {
            let _: LeaderboardQuery = parse_params(params.clone())?;
            Ok(())
        }
        "stats.dailyModels" => {
            let _: DailyModelsQuery = parse_params(params.clone())?;
            Ok(())
        }
        "stats.recentRequests" => {
            let _: RecentRequestsQuery = parse_params(params.clone())?;
            Ok(())
        }
        "monitoring.traffic"
        | "monitoring.performance"
        | "monitoring.routing"
        | "monitoring.errors"
        | "monitoring.cost"
        | "monitoring.scripts" => {
            let _: MonitoringQuery = parse_params(params.clone())?;
            Ok(())
        }
        "monitoring.runtime" => {
            let _: RuntimeMonitoringQuery = parse_params(params.clone())?;
            Ok(())
        }
        "billing.dashboard" => {
            let _: DashboardQuery = parse_params(params.clone())?;
            Ok(())
        }
        "stats.requestLifecycle"
        | "stats.mcpRequestLifecycle"
        | "stats.scriptLogLifecycle"
        | "catalog.status" => Ok(()),
        "stats.mcpRecentRequests" => {
            let _: McpLogsQuery = parse_params(params.clone())?;
            Ok(())
        }
        "catalog.list" | "catalog.detail" => {
            let _: CatalogResourceParams = parse_params(params.clone())?;
            Ok(())
        }
        _ => Err(ApiError::with_message(
            StatusCode::NOT_FOUND,
            "unknown_topic",
            format!("unknown subscription topic '{topic}'"),
        )),
    }
}

/// Time window during which repeated subscription refreshes reuse one evaluation result.
const TOPIC_COALESCE_WINDOW: Duration = Duration::from_millis(1_000);

/// Cached topic evaluation used to coalesce frequent subscription refreshes.
#[derive(Clone)]
struct CoalescedTopicResult {
    /// Time the evaluation finished.
    produced_at: Instant,
    /// Serialized topic payload.
    data: Value,
}

/// Returns the per-`(topic, params)` async lock preventing duplicate concurrent evaluations.
fn topic_lock(key: &str) -> Arc<tokio::sync::Mutex<()>> {
    /// Registry of per-key locks.
    static LOCKS: OnceLock<StdMutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> =
        OnceLock::new();
    let map = LOCKS.get_or_init(|| StdMutex::new(HashMap::new()));
    let mut guard = map
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard
        .entry(key.to_string())
        .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
        .clone()
}

/// Short-lived process cache for non-initial subscription topic refreshes.
fn topic_cache() -> &'static StdMutex<HashMap<String, CoalescedTopicResult>> {
    /// Shared coalescing cache.
    static CACHE: OnceLock<StdMutex<HashMap<String, CoalescedTopicResult>>> = OnceLock::new();
    CACHE.get_or_init(|| StdMutex::new(HashMap::new()))
}

/// Evaluates a non-lifecycle subscription topic, coalescing refreshes across subscribers.
async fn evaluate_coalesced_topic(
    state: &AppState,
    topic: &str,
    params: &Value,
    is_initial: bool,
) -> Result<Value, ApiError> {
    if is_initial {
        return compute_topic_snapshot(state, topic, params, false).await;
    }
    let key = format!("{topic}:{params}");
    let lock = topic_lock(&key);
    let _guard = lock.lock().await;
    let cached = topic_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&key)
        .cloned();
    if let Some(cached) = cached
        && cached.produced_at.elapsed() < TOPIC_COALESCE_WINDOW
    {
        return Ok(cached.data);
    }
    let data = compute_topic_snapshot(state, topic, params, true).await?;
    topic_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(
            key,
            CoalescedTopicResult {
                produced_at: Instant::now(),
                data: data.clone(),
            },
        );
    Ok(data)
}

/// Computes the snapshot payload for a non-lifecycle subscription topic.
#[allow(clippy::too_many_lines)]
async fn compute_topic_snapshot(
    state: &AppState,
    topic: &str,
    params: &Value,
    bypass_cache: bool,
) -> Result<Value, ApiError> {
    let val = match topic {
        "stats.overview" => {
            let query: OverviewQuery = parse_params(params.clone())?;
            query_overview_value(state, &query, bypass_cache).await?
        }
        "stats.leaderboard" => {
            let query: LeaderboardQuery = parse_params(params.clone())?;
            query_leaderboard_value(state, &query, bypass_cache).await?
        }
        "stats.dailyModels" => {
            let query: DailyModelsQuery = parse_params(params.clone())?;
            query_daily_models_value(state, &query, bypass_cache).await?
        }
        "stats.mcpRecentRequests" => {
            let query: McpLogsQuery = parse_params(params.clone())?;
            query_recent_mcp_logs_value(state, &query).await?
        }
        "stats.recentRequests" => {
            let query: RecentRequestsQuery = parse_params(params.clone())?;
            query_recent_requests_value(state, &query).await?
        }
        "monitoring.traffic" => {
            let query: MonitoringQuery = parse_params(params.clone())?;
            query_monitoring_traffic_value(state, &query, bypass_cache).await?
        }
        "monitoring.performance" => {
            let query: MonitoringQuery = parse_params(params.clone())?;
            query_monitoring_performance_value(state, &query, bypass_cache).await?
        }
        "monitoring.routing" => {
            let query: MonitoringQuery = parse_params(params.clone())?;
            query_monitoring_routing_value(state, &query, bypass_cache).await?
        }
        "monitoring.errors" => {
            let query: MonitoringQuery = parse_params(params.clone())?;
            query_monitoring_errors_value(state, &query, bypass_cache).await?
        }
        "monitoring.cost" => {
            let query: MonitoringQuery = parse_params(params.clone())?;
            query_monitoring_cost_value(state, &query, bypass_cache).await?
        }
        "monitoring.scripts" => {
            let query: MonitoringQuery = parse_params(params.clone())?;
            query_monitoring_scripts_value(state, &query, bypass_cache).await?
        }
        "billing.dashboard" => {
            let query: DashboardQuery = parse_params(params.clone())?;
            query_billing_dashboard_value(state, &query).await?
        }
        "catalog.status" => query_catalog_status_value(state).await?,
        "catalog.list" => {
            let p: CatalogResourceParams = parse_params(params.clone())?;
            query_catalog_list_value(state, &p.resource, &p.query).await?
        }
        "catalog.detail" => {
            let p: CatalogResourceParams = parse_params(params.clone())?;
            query_catalog_detail_value(state, &p.resource, &p.query).await?
        }
        _ => return Err(ApiError::new(StatusCode::NOT_FOUND, "unknown_topic")),
    };
    Ok(val)
}

/// Computes a topic push payload (`snapshot` on initial subscribe, or `delta` for runtime updates).
pub(super) async fn evaluate_topic_push(
    state: &AppState,
    topic: &str,
    params: &Value,
    is_initial: bool,
) -> Result<(PushMode, Value), ApiError> {
    if topic == "monitoring.runtime" {
        return evaluate_runtime_topic(state, params, is_initial).await;
    }
    if topic == "stats.scriptLogLifecycle" {
        let items = state
            .engine
            .script_logs()
            .map_or_else(Vec::new, crate::script_logs::ScriptLogSink::snapshot);
        let dropped = state
            .engine
            .script_logs()
            .map_or(0, crate::script_logs::ScriptLogSink::dropped);
        return Ok((
            PushMode::Snapshot,
            json!({"items": items, "dropped": dropped}),
        ));
    }
    if topic == "stats.mcpRequestLifecycle" {
        return Ok((
            PushMode::Snapshot,
            json!({ "items": state.realtime.mcp_request_snapshot() }),
        ));
    }
    if topic == "stats.requestLifecycle" {
        return Ok((
            PushMode::Snapshot,
            json!({ "items": state.realtime.live_requests() }),
        ));
    }
    let val = evaluate_coalesced_topic(state, topic, params, is_initial).await?;
    Ok((PushMode::Snapshot, val))
}

/// Evaluates `monitoring.runtime` as a full `snapshot` (or legacy `delta` for `5m`/`15m`).
async fn evaluate_runtime_topic(
    state: &AppState,
    params: &Value,
    is_initial: bool,
) -> Result<(PushMode, Value), ApiError> {
    let query: RuntimeMonitoringQuery = parse_params(params.clone())?;
    let full = compute_monitoring_runtime(state, &query).await?;
    if !is_initial && is_legacy_runtime_window(&query) {
        let delta = json!({
            "window": full.window,
            "intervalSecs": full.interval_secs,
            "retainedSince": full.retained_since,
            "clamped": full.clamped,
            "snapshot": full.snapshot,
            "channels": full.channels,
            "sample": full.samples.last().cloned(),
        });
        Ok((PushMode::Delta, delta))
    } else {
        let val = serde_json::to_value(full).map_err(|err| {
            ApiError::with_message(
                StatusCode::INTERNAL_SERVER_ERROR,
                "serialization_error",
                err.to_string(),
            )
        })?;
        Ok((PushMode::Snapshot, val))
    }
}
