//! Shared authorization checks consumed by web, WS, and MCP adapters.

use axum::http::HeaderMap;

use crate::auth::session::AdminSession;
use crate::catalog::secrets::tokens_equal;

/// Verifies `X-CSRF-Token` against the authenticated admin session.
#[must_use]
pub(crate) fn verify_csrf(session: &AdminSession, headers: &HeaderMap) -> bool {
    let provided = headers
        .get("x-csrf-token")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    verify_csrf_token(session, Some(provided))
}

/// Compares an optional protocol CSRF token against the authenticated session.
#[must_use]
pub(crate) fn verify_csrf_token(session: &AdminSession, provided: Option<&str>) -> bool {
    let provided = provided.unwrap_or("");
    tokens_equal(session.csrf_token.as_bytes(), provided.as_bytes())
}
