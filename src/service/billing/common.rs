//! Shared billing-service error mapping.

use axum::http::StatusCode;

use crate::service::api_error::ApiError;

/// Converts an internal database failure to a safe billing error.
pub(super) fn database_api_error(error: &anyhow::Error) -> ApiError {
    tracing::warn!(%error, "billing request failed");
    ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "billing_unavailable")
}
