//! Composition of session-protected administrative HTTP and WebSocket routes.

use axum::Router;
use axum::middleware::from_fn_with_state;

use crate::state::AppState;
use crate::web::{auth_api, batch_api, billing_api, catalog_api, stats_api, ws_api};

/// Builds the admin route group and applies the existing session middleware uniformly.
pub(super) fn router(state: &AppState) -> Router<AppState> {
    stats_api::router()
        .merge(batch_api::router())
        .merge(super::health_api::router())
        .merge(billing_api::stats_router())
        .merge(super::script_logs_api::router())
        .merge(catalog_api::router())
        .merge(billing_api::router())
        .merge(crate::mcp::admin_router())
        .merge(crate::mcp_gateway::admin_router())
        .merge(auth_api::protected_router())
        .merge(ws_api::router())
        .route_layer(from_fn_with_state(
            state.clone(),
            auth_api::require_admin_session,
        ))
}
