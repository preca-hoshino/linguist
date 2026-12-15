//! Price publication and expense reporting HTTP endpoints.

use axum::extract::{Query, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::Value;

use crate::service::api_error::ApiError;
pub(crate) use crate::service::billing::{
    AttemptsQuery, DashboardQuery, FxHistoryQuery, FxQuery, ReportQuery,
    query_billing_attempts_value, query_billing_dashboard_value, query_billing_report_value,
    query_fx_history_value, query_fx_value,
};
use crate::state::AppState;

/// Registers billing endpoints (all protected by the admin session middleware).
pub(super) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/billing/fx", get(exchange_rate))
        .route("/api/v1/billing/fx/history", get(exchange_history))
        .route("/api/v1/billing/report", get(report))
        .route("/api/v1/billing/attempts", get(attempts))
}

/// Registers dashboard billing endpoints under `/api/v1/stats/*` (protected by admin session).
pub(super) fn stats_router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/stats/billing", post(dashboard))
        .route("/api/v1/stats/billing/attempts", get(attempts))
}

/// Returns the cached reference rate without contacting the provider in the request path.
async fn exchange_rate(State(state): State<AppState>, Query(query): Query<FxQuery>) -> Response {
    billing_http_response(query_fx_value(&state, &query).await)
}

/// Returns historical reference rates for a currency pair.
async fn exchange_history(
    State(state): State<AppState>,
    Query(query): Query<FxHistoryQuery>,
) -> Response {
    billing_http_response(query_fx_history_value(&state, &query).await)
}

/// Returns cost data for the existing public telemetry dashboard.
async fn dashboard(State(state): State<AppState>, Json(query): Json<DashboardQuery>) -> Response {
    billing_http_response(query_billing_dashboard_value(&state, &query).await)
}

/// Generates original-currency summaries and one page of attempts.
async fn report(State(state): State<AppState>, Query(query): Query<ReportQuery>) -> Response {
    billing_http_response(query_billing_report_value(&state, &query).await)
}

/// Lists the complete retry chain, including attempts outside the report filters.
async fn attempts(State(state): State<AppState>, Query(query): Query<AttemptsQuery>) -> Response {
    billing_http_response(query_billing_attempts_value(&state, &query).await)
}

/// Converts a billing `Result<Value, ApiError>` into an HTTP response with `no-store` on error.
fn billing_http_response(res: Result<Value, ApiError>) -> Response {
    match res {
        Ok(val) => Json(val).into_response(),
        Err(err) => {
            let mut resp = err.into_response();
            resp.headers_mut().insert(
                header::CACHE_CONTROL,
                axum::http::HeaderValue::from_static("no-store"),
            );
            resp
        }
    }
}
