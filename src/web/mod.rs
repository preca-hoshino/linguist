//! HTTP and WebSocket protocol adapters for the gateway and administrative dashboard.

pub(crate) mod api_error;
pub(crate) mod auth_api;
pub(crate) mod billing_api;
pub(crate) mod catalog_api;
mod static_files;
pub mod stats_api;
mod ws_api;

use axum::Router;
use axum::extract::Request;
use axum::middleware::from_fn_with_state;
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;

use crate::proxy;
use crate::state::AppState;

/// Builds the full Linguist router from public, administrative, MCP and frontend adapters.
pub fn build_router(state: AppState) -> Router {
    let public = proxy::router()
        .merge(static_files::router())
        .layer(CorsLayer::permissive());

    let admin_protected = stats_api::router()
        .merge(billing_api::stats_router())
        .merge(catalog_api::router())
        .merge(billing_api::router())
        .merge(crate::mcp::admin_router())
        .merge(auth_api::protected_router())
        .merge(ws_api::router())
        .route_layer(from_fn_with_state(
            state.clone(),
            auth_api::require_admin_session,
        ));

    let mut router = public
        .merge(auth_api::public_router())
        .merge(admin_protected);

    if state.mcp.is_some() {
        router = router.merge(crate::mcp::mcp_router(state.clone(), &state.config.mcp));
    }

    let trace_layer = TraceLayer::new_for_http().make_span_with(|request: &Request<_>| {
        // Log only the path so temporary query-token credentials never enter HTTP logs.
        tracing::info_span!(
            "http_request",
            method = %request.method(),
            path = %request.uri().path(),
            version = ?request.version(),
        )
    });

    static_files::install_fallback(router)
        .layer(from_fn_with_state(
            state.clone(),
            crate::runtime_metrics::inbound_http_middleware,
        ))
        .layer(trace_layer)
        .with_state(state)
}
