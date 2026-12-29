//! Batched read-only API operations with bounded concurrency and per-item budgets.
//!
//! The request/response envelope follows the Microsoft Graph JSON `$batch` model
//! (`requests[] -> responses[]`, each item carrying its own status) while operation
//! names and parameters reuse the existing WebSocket RPC naming.

use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;
use std::time::{Duration, Instant};

use axum::http::StatusCode;
use futures::{Stream, StreamExt};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::mcp_gateway::stats_api::{
    RangeQuery, query_core_cost, query_core_errors, query_core_usage, query_daily_mcp,
    query_mcp_cost, query_mcp_errors, query_mcp_forwarding, query_mcp_leaderboard,
    query_mcp_overview, query_mcp_performance, query_mcp_sessions, query_mcp_usage,
};
use crate::service::api_error::{ApiError, ErrorDetail, new_request_id};
use crate::service::billing::{
    AttemptsQuery, DashboardQuery, FxQuery, ReportQuery, query_billing_attempts_value,
    query_billing_dashboard_value, query_billing_report_value, query_fx_value,
};
use crate::service::catalog::query_catalog_status_value;
use crate::service::stats::{
    DailyModelsQuery, LeaderboardQuery, MonitoringQuery, OverviewQuery, RecentRequestsQuery,
    RuntimeMonitoringQuery, query_daily_models_value, query_leaderboard_value,
    query_monitoring_cost_value, query_monitoring_errors_value, query_monitoring_performance_value,
    query_monitoring_routing_value, query_monitoring_runtime_value, query_monitoring_scripts_value,
    query_monitoring_storage_value, query_monitoring_traffic_value, query_overview_value,
    query_recent_requests_value,
};
use crate::state::AppState;

/// Maximum number of operations accepted in one batch request.
pub(crate) const MAX_BATCH_REQUESTS: usize = 12;
/// Maximum number of operations executed concurrently.
pub(crate) const BATCH_CONCURRENCY: usize = 4;
/// Default per-operation timeout in milliseconds.
pub(crate) const DEFAULT_OP_TIMEOUT_MS: u64 = 8_000;
/// Default total batch deadline in milliseconds.
pub(crate) const DEFAULT_DEADLINE_MS: u64 = 15_000;
/// Lower bound for a caller-supplied batch deadline.
const MIN_DEADLINE_MS: u64 = 1_000;
/// Upper bound for a caller-supplied batch deadline.
const MAX_DEADLINE_MS: u64 = 60_000;

/// One read operation requested inside a batch.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BatchRequestItem {
    /// Client correlation ID echoed in the response.
    pub id: String,
    /// Read operation name (e.g. `stats.overview`, `monitoring.traffic`).
    pub op: String,
    /// Operation parameters object.
    #[serde(default)]
    pub params: Value,
}

/// Inbound batch read request envelope.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BatchReadRequest {
    /// Requested operations.
    #[serde(default)]
    pub requests: Vec<BatchRequestItem>,
    /// Response mode (`buffered` or `stream`).
    #[serde(default)]
    pub mode: Option<String>,
    /// Overall deadline in milliseconds.
    #[serde(default)]
    pub deadline_ms: Option<u64>,
}

/// One operation result inside a batch response.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct BatchResponseItem {
    /// Client correlation ID.
    pub id: String,
    /// HTTP-equivalent per-item status code.
    pub status: u16,
    /// Operation payload or standardized error body.
    pub body: Value,
}

/// Validates the batch envelope before any operation is executed.
pub(crate) fn validate_batch(request: &BatchReadRequest) -> Result<(), ApiError> {
    if request.requests.is_empty() || request.requests.len() > MAX_BATCH_REQUESTS {
        return Err(ApiError::with_message(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            format!("requests must contain 1 to {MAX_BATCH_REQUESTS} operations"),
        )
        .with_param("requests")
        .with_detail(
            ErrorDetail::new("invalid_count")
                .with_field("requests")
                .with_message(format!("expected 1..={MAX_BATCH_REQUESTS} operations")),
        ));
    }
    if let Some(mode) = request.mode.as_deref()
        && !matches!(mode, "buffered" | "stream")
    {
        return Err(ApiError::with_message(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "mode must be 'buffered' or 'stream'",
        )
        .with_param("mode"));
    }
    let mut seen = HashSet::with_capacity(request.requests.len());
    for (index, item) in request.requests.iter().enumerate() {
        if item.id.trim().is_empty() {
            return Err(ApiError::with_message(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "request id must not be empty",
            )
            .with_param(format!("requests[{index}].id")));
        }
        if !seen.insert(item.id.as_str()) {
            return Err(ApiError::with_message(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                format!("duplicate request id '{}'", item.id),
            )
            .with_param(format!("requests[{index}].id"))
            .with_detail(
                ErrorDetail::new("duplicate_id")
                    .with_field(format!("requests[{index}].id"))
                    .with_message("request ids must be unique within a batch"),
            ));
        }
        if item.op.trim().is_empty() {
            return Err(ApiError::with_message(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "request op must not be empty",
            )
            .with_param(format!("requests[{index}].op")));
        }
    }
    Ok(())
}

/// Deserializes one operation's parameters object into its typed query struct.
fn parse_params<T: DeserializeOwned>(params: &Value) -> Result<T, ApiError> {
    let normalized = if params.is_null() {
        json!({})
    } else {
        params.clone()
    };
    serde_json::from_value(normalized).map_err(|err| {
        ApiError::with_message(StatusCode::BAD_REQUEST, "invalid_params", err.to_string())
    })
}

/// Executes one allowlisted read-only operation.
#[allow(clippy::too_many_lines)]
async fn execute_op(state: &AppState, op: &str, params: &Value) -> Result<Value, ApiError> {
    match op {
        "stats.overview" => {
            let query: OverviewQuery = parse_params(params)?;
            query_overview_value(state, &query, false).await
        }
        "stats.leaderboard" => {
            let query: LeaderboardQuery = parse_params(params)?;
            query_leaderboard_value(state, &query, false).await
        }
        "stats.dailyModels" => {
            let query: DailyModelsQuery = parse_params(params)?;
            query_daily_models_value(state, &query, false).await
        }
        "stats.recentRequests" => {
            let query: RecentRequestsQuery = parse_params(params)?;
            query_recent_requests_value(state, &query).await
        }
        "stats.mcpOverview" => {
            let query: RangeQuery = parse_params(params)?;
            query_mcp_overview(state, &query).await
        }
        "stats.mcpLeaderboard" => {
            let query: RangeQuery = parse_params(params)?;
            query_mcp_leaderboard(state, &query).await
        }
        "stats.dailyMcp" => {
            let query: RangeQuery = parse_params(params)?;
            query_daily_mcp(state, &query).await
        }
        "monitoring.traffic" => {
            let query: MonitoringQuery = parse_params(params)?;
            query_monitoring_traffic_value(state, &query, false).await
        }
        "monitoring.performance" => {
            let query: MonitoringQuery = parse_params(params)?;
            query_monitoring_performance_value(state, &query, false).await
        }
        "monitoring.routing" => {
            let query: MonitoringQuery = parse_params(params)?;
            query_monitoring_routing_value(state, &query, false).await
        }
        "monitoring.errors" => {
            let query: MonitoringQuery = parse_params(params)?;
            query_monitoring_errors_value(state, &query, false).await
        }
        "monitoring.cost" => {
            let query: MonitoringQuery = parse_params(params)?;
            query_monitoring_cost_value(state, &query, false).await
        }
        "monitoring.scripts" => {
            let query: MonitoringQuery = parse_params(params)?;
            query_monitoring_scripts_value(state, &query, false).await
        }
        "monitoring.runtime" => {
            let query: RuntimeMonitoringQuery = parse_params(params)?;
            query_monitoring_runtime_value(state, &query).await
        }
        "monitoring.storage" => query_monitoring_storage_value(state).await,
        "monitoring.core.usage" => {
            let query: RangeQuery = parse_params(params)?;
            query_core_usage(state, &query).await
        }
        "monitoring.core.cost" => {
            let query: RangeQuery = parse_params(params)?;
            query_core_cost(state, &query).await
        }
        "monitoring.core.errors" => {
            let query: RangeQuery = parse_params(params)?;
            query_core_errors(state, &query).await
        }
        "monitoring.mcp.usage" => {
            let query: RangeQuery = parse_params(params)?;
            query_mcp_usage(state, &query).await
        }
        "monitoring.mcp.performance" => {
            let query: RangeQuery = parse_params(params)?;
            query_mcp_performance(state, &query).await
        }
        "monitoring.mcp.forwarding" => {
            let query: RangeQuery = parse_params(params)?;
            query_mcp_forwarding(state, &query).await
        }
        "monitoring.mcp.errors" => {
            let query: RangeQuery = parse_params(params)?;
            query_mcp_errors(state, &query).await
        }
        "monitoring.mcp.cost" => {
            let query: RangeQuery = parse_params(params)?;
            query_mcp_cost(state, &query).await
        }
        "monitoring.mcp.sessions" => query_mcp_sessions(state).await,
        "billing.fx" => {
            let query: FxQuery = parse_params(params)?;
            query_fx_value(state, &query).await
        }
        "billing.dashboard" => {
            let query: DashboardQuery = parse_params(params)?;
            query_billing_dashboard_value(state, &query).await
        }
        "billing.report" => {
            let query: ReportQuery = parse_params(params)?;
            query_billing_report_value(state, &query).await
        }
        "billing.attempts" => {
            let query: AttemptsQuery = parse_params(params)?;
            query_billing_attempts_value(state, &query).await
        }
        "catalog.status" => query_catalog_status_value(state).await,
        other => Err(ApiError::with_message(
            StatusCode::BAD_REQUEST,
            "unknown_operation",
            format!("unsupported batch operation '{other}'"),
        )),
    }
}

/// Executes one item under the remaining batch budget and returns a normalized result.
async fn execute_item(
    state: &AppState,
    item: &BatchRequestItem,
    deadline: Instant,
    request_id: &str,
) -> BatchResponseItem {
    let remaining = deadline.saturating_duration_since(Instant::now());
    let budget = remaining.min(Duration::from_millis(DEFAULT_OP_TIMEOUT_MS));
    let outcome = tokio::time::timeout(budget, execute_op(state, &item.op, &item.params)).await;
    match outcome {
        Ok(Ok(data)) => BatchResponseItem {
            id: item.id.clone(),
            status: 200,
            body: data,
        },
        Ok(Err(err)) => {
            let status = err.status.as_u16();
            BatchResponseItem {
                id: item.id.clone(),
                status,
                body: err.to_body(request_id),
            }
        }
        Err(_) => {
            let err = ApiError::with_message(
                StatusCode::GATEWAY_TIMEOUT,
                "timeout",
                format!("operation exceeded {}ms budget", budget.as_millis()),
            );
            BatchResponseItem {
                id: item.id.clone(),
                status: 504,
                body: err.to_body(request_id),
            }
        }
    }
}

/// Boxed future producing one indexed batch item.
type BatchItemFuture = Pin<Box<dyn Future<Output = (usize, BatchResponseItem)> + Send>>;

/// Streams batch items as they complete, tagged with their original request index.
pub(crate) fn execute_batch_stream(
    state: &AppState,
    requests: Vec<BatchRequestItem>,
    deadline: Instant,
    request_id: &str,
) -> impl Stream<Item = (usize, BatchResponseItem)> + Send + 'static {
    let futures: Vec<BatchItemFuture> = requests
        .into_iter()
        .enumerate()
        .map(|(index, item)| {
            let state = state.clone();
            let request_id = request_id.to_string();
            let future: BatchItemFuture = Box::pin(async move {
                let result = execute_item(&state, &item, deadline, &request_id).await;
                (index, result)
            });
            future
        })
        .collect();
    futures::stream::iter(futures).buffer_unordered(BATCH_CONCURRENCY)
}

/// Computes a buffered batch response in original request order.
pub(crate) async fn execute_batch_buffered(
    state: &AppState,
    request: BatchReadRequest,
    request_id: &str,
) -> Result<Value, ApiError> {
    let deadline_ms = request
        .deadline_ms
        .unwrap_or(DEFAULT_DEADLINE_MS)
        .clamp(MIN_DEADLINE_MS, MAX_DEADLINE_MS);
    let deadline = Instant::now() + Duration::from_millis(deadline_ms);
    let mut items: Vec<(usize, BatchResponseItem)> =
        execute_batch_stream(state, request.requests, deadline, request_id)
            .collect()
            .await;
    items.sort_by_key(|(index, _)| *index);
    let responses: Vec<BatchResponseItem> = items.into_iter().map(|(_, item)| item).collect();
    let partial = responses.iter().any(|item| item.status != 200);
    Ok(json!({
        "responses": responses,
        "partial": partial,
        "requestId": request_id,
    }))
}

/// Parses a JSON parameters value for the WebSocket `batch.read` RPC and returns a buffered result.
pub(crate) async fn execute_batch_rpc(state: &AppState, params: Value) -> Result<Value, ApiError> {
    let normalized = if params.is_null() { json!({}) } else { params };
    let request: BatchReadRequest = serde_json::from_value(normalized).map_err(|err| {
        ApiError::with_message(StatusCode::BAD_REQUEST, "invalid_params", err.to_string())
    })?;
    validate_batch(&request)?;
    let request_id = new_request_id();
    execute_batch_buffered(state, request, &request_id).await
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    fn item(id: &str, op: &str) -> BatchRequestItem {
        BatchRequestItem {
            id: id.to_string(),
            op: op.to_string(),
            params: json!({}),
        }
    }

    #[test]
    fn rejects_empty_and_oversized_batches() {
        let empty = BatchReadRequest {
            requests: Vec::new(),
            mode: None,
            deadline_ms: None,
        };
        assert_eq!(validate_batch(&empty).unwrap_err().code, "invalid_request");

        let oversized = BatchReadRequest {
            requests: (0..=MAX_BATCH_REQUESTS)
                .map(|index| item(&format!("r{index}"), "stats.overview"))
                .collect(),
            mode: None,
            deadline_ms: None,
        };
        assert_eq!(
            validate_batch(&oversized).unwrap_err().code,
            "invalid_request"
        );
    }

    #[test]
    fn rejects_duplicate_ids_and_bad_mode() {
        let duplicate = BatchReadRequest {
            requests: vec![
                item("same", "stats.overview"),
                item("same", "stats.leaderboard"),
            ],
            mode: None,
            deadline_ms: None,
        };
        assert_eq!(
            validate_batch(&duplicate).unwrap_err().code,
            "invalid_request"
        );

        let bad_mode = BatchReadRequest {
            requests: vec![item("one", "stats.overview")],
            mode: Some("firehose".to_string()),
            deadline_ms: None,
        };
        assert_eq!(
            validate_batch(&bad_mode).unwrap_err().code,
            "invalid_request"
        );
    }

    #[test]
    fn accepts_valid_batch_envelopes() {
        let request = BatchReadRequest {
            requests: vec![
                item("overview", "stats.overview"),
                item("traffic", "monitoring.traffic"),
            ],
            mode: Some("stream".to_string()),
            deadline_ms: Some(12_000),
        };
        assert!(validate_batch(&request).is_ok());
    }
}
