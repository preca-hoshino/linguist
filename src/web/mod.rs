//! Embedded static React frontend (`rust-embed`), `LobeHub` SVG serving, SPA fallback,
//! and combined Axum HTTP router construction.

pub(crate) mod api_error;
pub(crate) mod auth_api;
pub(crate) mod billing_api;
pub(crate) mod catalog_api;
pub mod stats_api;
mod ws_api;

use axum::Json;
use axum::Router;
use axum::extract::Path;
use axum::http::{HeaderMap, HeaderName, HeaderValue, Request, StatusCode, Uri};
use axum::middleware::from_fn_with_state;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde_json::json;
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;

use crate::icons;
use crate::proxy;
use crate::state::AppState;

/// Inner module containing the `RustEmbed` derive so generated items do not violate
/// strict `missing_docs` or Clippy pedantic lints.
#[allow(
    missing_docs,
    clippy::all,
    clippy::pedantic,
    clippy::missing_docs_in_private_items
)]
pub(crate) mod embedded_assets {
    use rust_embed::RustEmbed;

    /// Embedded `frontend/dist` bundle.
    #[derive(RustEmbed)]
    #[folder = "frontend/dist"]
    pub(super) struct FrontendDist;

    /// Official LobeHub SVG icon assets bundled with the executable.
    #[derive(RustEmbed)]
    #[folder = "icons/lobe"]
    #[include = "*.svg"]
    pub(crate) struct LobeIcons;
}

/// Builds the full Linguist HTTP router combining proxy endpoints, admin-protected
/// stats/catalog/billing APIs, OIDC auth routes, `/icons/*` SVG assets, and embedded SPA static files.
pub fn build_router(state: AppState) -> Router {
    let public = proxy::router()
        .route("/icons/{icon_name}", get(serve_icon_handler))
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
        // Log only `uri.path()` so temporary `?token=` query parameters never enter HTTP logs.
        tracing::info_span!(
            "http_request",
            method = %request.method(),
            path = %request.uri().path(),
            version = ?request.version(),
        )
    });

    router
        .fallback(spa_fallback_handler)
        .layer(from_fn_with_state(
            state.clone(),
            crate::runtime_metrics::inbound_http_middleware,
        ))
        .layer(trace_layer)
        .with_state(state)
}

/// Serves built-in fallback `LobeHub` SVG icons from memory.
async fn serve_icon_handler(Path(icon_name): Path<String>) -> Response {
    let Some(svg) = icons::resolve_icon_svg(&icon_name) else {
        return (StatusCode::NOT_FOUND, "Icon not found").into_response();
    };

    let mut headers = HeaderMap::new();
    headers.insert(
        HeaderName::from_static("content-type"),
        HeaderValue::from_static("image/svg+xml; charset=utf-8"),
    );
    headers.insert(
        HeaderName::from_static("cache-control"),
        HeaderValue::from_static("public, max-age=604800, stale-while-revalidate=86400"),
    );
    (StatusCode::OK, headers, axum::body::Body::from(svg)).into_response()
}

/// Serves embedded `frontend/dist` files and falls back to `index.html` for SPA routes,
/// returning HTTP 404 for unmatched `/api`, `/model`, or `/icons` paths. The removed legacy
/// endpoints (`/v1`, `/g`, `/p`) return a JSON 404 pointing at `/model/{project_id}/v1`.
async fn spa_fallback_handler(uri: Uri) -> Response {
    let raw_path = uri.path().trim_start_matches('/');

    if raw_path.starts_with("v1/") || raw_path.starts_with("g/") || raw_path.starts_with("p/") {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({
                "error": {
                    "code": 404,
                    "message": "Endpoint removed. Use /model/{project_id}/v1/chat/completions \
                                or /model/{project_id}/v1/models",
                    "type": "not_found_error"
                }
            })),
        )
            .into_response();
    }

    if raw_path.starts_with("api/")
        || raw_path.starts_with("auth/")
        || raw_path.starts_with("model/")
        || raw_path.starts_with("icons/")
        || raw_path == "mcp"
        || raw_path.starts_with("mcp/")
    {
        return (StatusCode::NOT_FOUND, "Not Found").into_response();
    }

    let lookup = if raw_path.is_empty() {
        "index.html"
    } else {
        raw_path
    };

    if let Some(asset) = embedded_assets::FrontendDist::get(lookup) {
        return asset_response(lookup, asset.data);
    }

    if let Some(index) = embedded_assets::FrontendDist::get("index.html") {
        return asset_response("index.html", index.data);
    }

    (StatusCode::NOT_FOUND, "Frontend bundle missing").into_response()
}

/// Converts embedded file bytes into an HTTP response with inferred MIME `Content-Type`.
fn asset_response(path: &str, bytes: std::borrow::Cow<'static, [u8]>) -> Response {
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    let mut headers = HeaderMap::new();
    if let Ok(val) = HeaderValue::from_str(mime.as_ref()) {
        headers.insert(HeaderName::from_static("content-type"), val);
    }
    (StatusCode::OK, headers, axum::body::Body::from(bytes)).into_response()
}
