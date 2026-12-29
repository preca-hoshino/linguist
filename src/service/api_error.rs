//! Shared structured error type for both HTTP REST endpoints and WebSocket RPCs.
//!
//! Wire shape follows the Stripe error conventions (`type`, `code`, `message`, `param`)
//! with Google AIP-193 style `details` entries, while keeping the legacy top-level
//! `error` string alias so existing clients keep working during the transition.

use axum::Json;
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};
use uuid::Uuid;

/// Header carrying the per-request correlation identifier.
pub(crate) const REQUEST_ID_HEADER: &str = "x-request-id";

/// Generates a new opaque request correlation identifier.
#[must_use]
pub(crate) fn new_request_id() -> String {
    format!("req_{}", Uuid::new_v4().simple())
}

/// Field-level error detail carried in the `details` array.
#[derive(Debug, Clone)]
pub struct ErrorDetail {
    /// Machine-readable reason code (AIP-193 `reason`).
    pub reason: String,
    /// Optional parameter or field name the detail refers to.
    pub field: Option<String>,
    /// Optional human-readable explanation.
    pub message: Option<String>,
}

impl ErrorDetail {
    /// Creates a detail entry with a reason code.
    #[must_use]
    pub fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            field: None,
            message: None,
        }
    }

    /// Attaches the offending field/parameter name.
    #[must_use]
    pub fn with_field(mut self, field: impl Into<String>) -> Self {
        self.field = Some(field.into());
        self
    }

    /// Attaches a human-readable explanation.
    #[must_use]
    pub fn with_message(mut self, message: impl Into<String>) -> Self {
        self.message = Some(message.into());
        self
    }

    /// Serializes this detail into its wire representation.
    fn to_json(&self) -> Value {
        let mut obj = serde_json::Map::new();
        obj.insert("reason".to_string(), json!(self.reason));
        if let Some(field) = &self.field {
            obj.insert("field".to_string(), json!(field));
        }
        if let Some(message) = &self.message {
            obj.insert("message".to_string(), json!(message));
        }
        Value::Object(obj)
    }
}

/// Structured API error shared between HTTP handlers and WebSocket RPC dispatchers.
#[derive(Debug, Clone)]
pub struct ApiError {
    /// HTTP-equivalent status code (used for HTTP responses and WS `error.status`).
    pub status: StatusCode,
    /// Machine-readable error code (e.g. `unauthorized`, `csrf_mismatch`, `invalid_query`).
    pub code: String,
    /// Optional human-readable error message.
    pub message: Option<String>,
    /// Optional offending request parameter or field name.
    pub param: Option<String>,
    /// Optional field-level error details.
    pub details: Vec<ErrorDetail>,
}

/// Maps an HTTP status to a Stripe-style error `type` string.
#[must_use]
pub(crate) fn error_type(status: StatusCode) -> &'static str {
    match status.as_u16() {
        401 => "authentication_error",
        403 => "permission_error",
        404 => "not_found_error",
        409 => "conflict_error",
        429 => "rate_limit_error",
        400..=499 => "invalid_request_error",
        _ => "api_error",
    }
}

impl ApiError {
    /// Creates an `ApiError` with a static error code and no extra message.
    #[must_use]
    pub fn new(status: StatusCode, code: impl Into<String>) -> Self {
        Self {
            status,
            code: code.into(),
            message: None,
            param: None,
            details: Vec::new(),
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
            param: None,
            details: Vec::new(),
        }
    }

    /// Attaches the offending request parameter or field name.
    #[must_use]
    pub fn with_param(mut self, param: impl Into<String>) -> Self {
        self.param = Some(param.into());
        self
    }

    /// Appends a field-level error detail.
    #[must_use]
    pub fn with_detail(mut self, detail: ErrorDetail) -> Self {
        self.details.push(detail);
        self
    }

    /// Builds the standardized JSON error body including the correlation ID.
    #[must_use]
    pub(crate) fn to_body(&self, request_id: &str) -> Value {
        let mut body = json!({
            "error": self.code,
            "code": self.code,
            "type": error_type(self.status),
            "status": self.status.as_u16(),
            "requestId": request_id,
        });
        if let Some(message) = &self.message {
            body["message"] = json!(message);
        }
        if let Some(param) = &self.param {
            body["param"] = json!(param);
        }
        if !self.details.is_empty() {
            body["details"] = Value::Array(self.details.iter().map(ErrorDetail::to_json).collect());
        }
        body
    }

    /// Builds a standardized JSON error body using a freshly generated request ID.
    #[must_use]
    pub(crate) fn error_body(&self) -> (String, Value) {
        let request_id = new_request_id();
        let body = self.to_body(&request_id);
        (request_id, body)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (request_id, body) = self.error_body();
        let mut resp = (self.status, Json(body)).into_response();
        if let Ok(value) = HeaderValue::from_str(&request_id) {
            resp.headers_mut()
                .insert(HeaderName::from_static(REQUEST_ID_HEADER), value);
        }
        resp
    }
}

/// Convenience for handlers that need to attach a request ID header to success responses.
#[must_use]
pub(crate) fn request_id_header_value(request_id: &str) -> Option<HeaderValue> {
    HeaderValue::from_str(request_id).ok()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[test]
    fn error_body_contains_standard_fields_and_legacy_alias() {
        let err = ApiError::with_message(
            StatusCode::BAD_REQUEST,
            "invalid_query",
            "start_time must be before end_time",
        )
        .with_param("start_time")
        .with_detail(ErrorDetail::new("must_be_before").with_field("start_time"));
        let (request_id, body) = err.error_body();
        assert!(request_id.starts_with("req_"));
        assert_eq!(body["error"], "invalid_query");
        assert_eq!(body["code"], "invalid_query");
        assert_eq!(body["type"], "invalid_request_error");
        assert_eq!(body["status"], 400);
        assert_eq!(body["param"], "start_time");
        assert_eq!(body["requestId"], request_id);
        assert_eq!(body["details"][0]["reason"], "must_be_before");
        assert_eq!(body["details"][0]["field"], "start_time");
    }

    #[test]
    fn error_type_maps_status_families() {
        assert_eq!(error_type(StatusCode::UNAUTHORIZED), "authentication_error");
        assert_eq!(error_type(StatusCode::FORBIDDEN), "permission_error");
        assert_eq!(error_type(StatusCode::NOT_FOUND), "not_found_error");
        assert_eq!(error_type(StatusCode::CONFLICT), "conflict_error");
        assert_eq!(
            error_type(StatusCode::TOO_MANY_REQUESTS),
            "rate_limit_error"
        );
        assert_eq!(error_type(StatusCode::INTERNAL_SERVER_ERROR), "api_error");
    }
}
