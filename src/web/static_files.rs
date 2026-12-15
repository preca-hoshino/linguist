//! Embedded static React frontend (`rust-embed`), `LobeHub` SVG serving, and SPA fallback.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Router, body::Body};
use serde_json::json;

use crate::assets::FrontendDist;
use crate::icons;
use crate::state::AppState;

/// Registers the public SVG icon route.
pub(super) fn router() -> Router<AppState> {
    Router::new().route("/icons/{icon_name}", get(serve_icon_handler))
}

/// Serves embedded bundled SVG icons from memory.
async fn serve_icon_handler(
    State(state): State<AppState>,
    Path(icon_name): Path<String>,
) -> Response {
    if let Some(id) = icon_name
        .strip_prefix("custom:")
        .and_then(|name| name.strip_suffix(".webp"))
    {
        if !crate::service::custom_icons::valid_id(id) {
            return (StatusCode::NOT_FOUND, "Icon not found").into_response();
        }
        let Some(pool) = state.db_pool.as_ref() else {
            return (StatusCode::SERVICE_UNAVAILABLE, "Database unavailable").into_response();
        };
        return match sqlx::query_scalar::<_, Vec<u8>>(
            "SELECT content FROM catalog_custom_icons WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(pool)
        .await
        {
            Ok(Some(data)) => (
                [
                    ("content-type", "image/webp"),
                    ("cache-control", "public, max-age=604800, immutable"),
                    ("x-content-type-options", "nosniff"),
                ],
                Body::from(data),
            )
                .into_response(),
            Ok(None) => (StatusCode::NOT_FOUND, "Icon not found").into_response(),
            Err(_) => (StatusCode::SERVICE_UNAVAILABLE, "Icon unavailable").into_response(),
        };
    }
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
    (StatusCode::OK, headers, Body::from(svg)).into_response()
}

/// Serves embedded `frontend/dist` files and falls back to `index.html` for SPA routes.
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

    if let Some(asset) = FrontendDist::get(lookup) {
        return asset_response(lookup, asset.data);
    }

    if let Some(index) = FrontendDist::get("index.html") {
        return asset_response("index.html", index.data);
    }

    (StatusCode::NOT_FOUND, "Frontend bundle missing").into_response()
}

/// Converts embedded file bytes into a response with inferred MIME `Content-Type`.
fn asset_response(path: &str, bytes: std::borrow::Cow<'static, [u8]>) -> Response {
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    let mut headers = HeaderMap::new();
    if let Ok(val) = HeaderValue::from_str(mime.as_ref()) {
        headers.insert(HeaderName::from_static("content-type"), val);
    }
    (StatusCode::OK, headers, Body::from(bytes)).into_response()
}

/// Installs the embedded frontend SPA fallback after all API routes are registered.
pub(super) fn install_fallback(router: Router<AppState>) -> Router<AppState> {
    router.fallback(spa_fallback_handler)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[tokio::test]
    async fn spa_fallback_serves_root_and_client_side_routes() {
        let root = spa_fallback_handler(Uri::from_static("/")).await;
        assert_eq!(root.status(), StatusCode::OK);
        assert!(
            root.headers()
                .get("content-type")
                .unwrap()
                .to_str()
                .unwrap()
                .contains("text/html")
        );

        let client_route = spa_fallback_handler(Uri::from_static("/dashboard/logs")).await;
        assert_eq!(client_route.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn spa_fallback_keeps_api_misses_and_removed_routes_as_404() {
        let api_miss = spa_fallback_handler(Uri::from_static("/api/v1/not-a-route")).await;
        assert_eq!(api_miss.status(), StatusCode::NOT_FOUND);

        let legacy = spa_fallback_handler(Uri::from_static("/v1/chat/completions")).await;
        assert_eq!(legacy.status(), StatusCode::NOT_FOUND);
        assert!(
            legacy
                .headers()
                .get("content-type")
                .unwrap()
                .to_str()
                .unwrap()
                .contains("application/json")
        );

        let mcp_miss = spa_fallback_handler(Uri::from_static("/mcp/missing")).await;
        assert_eq!(mcp_miss.status(), StatusCode::NOT_FOUND);
    }
}
