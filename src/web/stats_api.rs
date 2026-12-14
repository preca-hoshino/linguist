//! Read-only telemetry HTTP API endpoints (`/api/v1/stats/...`).

use axum::Json;
use axum::Router;
use axum::extract::{Query, State};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde_json::Value;

use crate::service::api_error::ApiError;
use crate::state::AppState;

pub(crate) use crate::service::stats::{
    DailyModelsQuery, LeaderboardQuery, MonitoringQuery, OverviewQuery, RecentRequestsQuery,
    RuntimeMonitoringQuery, query_daily_models_value, query_leaderboard_value,
    query_monitoring_cost_value, query_monitoring_errors_value, query_monitoring_performance_value,
    query_monitoring_routing_value, query_monitoring_runtime_value, query_monitoring_scripts_value,
    query_monitoring_storage_value, query_monitoring_traffic_value, query_overview_value,
    query_recent_requests_value,
};

/// Registers read-only telemetry API routes.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/stats/overview", get(overview_handler))
        .route("/api/v1/stats/leaderboard", get(leaderboard_handler))
        .route("/api/v1/stats/daily-models", get(daily_models_handler))
        .route(
            "/api/v1/stats/recent-requests",
            get(recent_requests_handler),
        )
        .route(
            "/api/v1/stats/monitoring/traffic",
            get(monitoring_traffic_handler),
        )
        .route(
            "/api/v1/stats/monitoring/performance",
            get(monitoring_performance_handler),
        )
        .route(
            "/api/v1/stats/monitoring/routing",
            get(monitoring_routing_handler),
        )
        .route(
            "/api/v1/stats/monitoring/errors",
            get(monitoring_errors_handler),
        )
        .route(
            "/api/v1/stats/monitoring/cost",
            get(monitoring_cost_handler),
        )
        .route(
            "/api/v1/stats/monitoring/scripts",
            get(monitoring_scripts_handler),
        )
        .route(
            "/api/v1/stats/monitoring/runtime",
            get(monitoring_runtime_handler),
        )
        .route(
            "/api/v1/stats/monitoring/storage",
            get(monitoring_storage_handler),
        )
}

/// Converts a `Result<Value, ApiError>` into an Axum HTTP response.
fn value_or_error_response(res: Result<Value, ApiError>) -> Response {
    match res {
        Ok(val) => Json(val).into_response(),
        Err(err) => err.into_response(),
    }
}

/// `GET /api/v1/stats/overview` handler.
async fn overview_handler(
    State(state): State<AppState>,
    Query(query): Query<OverviewQuery>,
) -> Response {
    value_or_error_response(query_overview_value(&state, &query, false).await)
}

/// `GET /api/v1/stats/leaderboard` handler.
async fn leaderboard_handler(
    State(state): State<AppState>,
    Query(query): Query<LeaderboardQuery>,
) -> Response {
    value_or_error_response(query_leaderboard_value(&state, &query, false).await)
}

/// `GET /api/v1/stats/daily-models` handler.
async fn daily_models_handler(
    State(state): State<AppState>,
    Query(query): Query<DailyModelsQuery>,
) -> Response {
    value_or_error_response(query_daily_models_value(&state, &query, false).await)
}

/// `GET /api/v1/stats/recent-requests` handler.
async fn recent_requests_handler(
    State(state): State<AppState>,
    Query(query): Query<RecentRequestsQuery>,
) -> Response {
    value_or_error_response(query_recent_requests_value(&state, &query).await)
}

/// `GET /api/v1/stats/monitoring/traffic` handler.
async fn monitoring_traffic_handler(
    State(state): State<AppState>,
    Query(query): Query<MonitoringQuery>,
) -> Response {
    value_or_error_response(query_monitoring_traffic_value(&state, &query, false).await)
}

/// `GET /api/v1/stats/monitoring/performance` handler.
async fn monitoring_performance_handler(
    State(state): State<AppState>,
    Query(query): Query<MonitoringQuery>,
) -> Response {
    value_or_error_response(query_monitoring_performance_value(&state, &query, false).await)
}

/// `GET /api/v1/stats/monitoring/routing` handler.
async fn monitoring_routing_handler(
    State(state): State<AppState>,
    Query(query): Query<MonitoringQuery>,
) -> Response {
    value_or_error_response(query_monitoring_routing_value(&state, &query, false).await)
}

/// `GET /api/v1/stats/monitoring/errors` handler.
async fn monitoring_errors_handler(
    State(state): State<AppState>,
    Query(query): Query<MonitoringQuery>,
) -> Response {
    value_or_error_response(query_monitoring_errors_value(&state, &query, false).await)
}

/// `GET /api/v1/stats/monitoring/cost` handler.
async fn monitoring_cost_handler(
    State(state): State<AppState>,
    Query(query): Query<MonitoringQuery>,
) -> Response {
    value_or_error_response(query_monitoring_cost_value(&state, &query, false).await)
}

/// `GET /api/v1/stats/monitoring/scripts` handler.
async fn monitoring_scripts_handler(
    State(state): State<AppState>,
    Query(query): Query<MonitoringQuery>,
) -> Response {
    value_or_error_response(query_monitoring_scripts_value(&state, &query, false).await)
}

/// `GET /api/v1/stats/monitoring/runtime` handler.
async fn monitoring_runtime_handler(
    State(state): State<AppState>,
    Query(query): Query<RuntimeMonitoringQuery>,
) -> Response {
    value_or_error_response(query_monitoring_runtime_value(&state, &query).await)
}

/// `GET /api/v1/stats/monitoring/storage` handler.
async fn monitoring_storage_handler(State(state): State<AppState>) -> Response {
    value_or_error_response(query_monitoring_storage_value(&state).await)
}
