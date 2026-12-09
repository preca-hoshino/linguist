//! Shared structured error type for both HTTP REST endpoints and WebSocket RPCs.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::json;

/// Structured API error shared between HTTP handlers and WebSocket RPC dispatchers.
#[derive(Debug, Clone)]
pub struct ApiError {
    /// HTTP-equivalent status code (used for HTTP responses and WS `error.status`).
    pub status: StatusCode,
    /// Machine-readable error code (e.g. `unauthorized`, `csrf_mismatch`, `invalid_query`).
    pub code: String,
    /// Optional human-readable error message.
    pub message: Option<String>,
}

impl ApiError {
    /// Creates an `ApiError` with a static error code and no extra message.
    #[must_use]
    pub fn new(status: StatusCode, code: impl Into<String>) -> Self {
        Self {
            status,
            code: code.into(),
            message: None,
        }
    }

    /// Creates an `ApiError` with a machine-readable code and a human-readable message.
    #[must_use]
    pub fn with_message(
        status: StatusCode,
        code: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            status,
            code: code.into(),
            message: Some(message.into()),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = match self.message {
            Some(msg) => json!({ "error": self.code, "message": msg }),
            None => json!({ "error": self.code }),
        };
        (self.status, Json(body)).into_response()
    }
}
