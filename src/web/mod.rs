//! HTTP and WebSocket protocol adapters for the gateway and administrative dashboard.

mod admin_routes;
pub(crate) mod api_error;
pub(crate) mod auth_api;
pub(crate) mod batch_api;
pub(crate) mod billing_api;
pub(crate) mod catalog_api;
pub(crate) mod health_api;
pub(crate) mod script_logs_api;
mod static_files;
pub mod stats_api;
mod ws_api;

use axum::Router;
use axum::extract::Request;
use axum::http::HeaderName;
use axum::middleware::{Next, from_fn, from_fn_with_state};
use axum::response::Response;
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;

use crate::proxy;
use crate::service::api_error::{REQUEST_ID_HEADER, new_request_id, request_id_header_value};
use crate::state::AppState;

/// Ensures every HTTP response carries an `x-request-id` correlation header.
async fn request_id_middleware(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let name = HeaderName::from_static(REQUEST_ID_HEADER);
    if !response.headers().contains_key(&name)
        && let Some(value) = request_id_header_value(&new_request_id())
    {
        response.headers_mut().insert(name, value);
    }
    response
}

/// Builds the full Linguist router from public, administrative, MCP and frontend adapters.
pub fn build_router(state: AppState) -> Router {
    let public = proxy::router()
        .merge(crate::mcp_gateway::router())
        .merge(static_files::router())
        .layer(CorsLayer::permissive());

    let mut router = public
        .merge(auth_api::public_router())
        .merge(admin_routes::router(&state));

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
        .layer(from_fn(request_id_middleware))
        .layer(trace_layer)
        .with_state(state)
}
