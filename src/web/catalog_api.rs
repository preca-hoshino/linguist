//! Authenticated catalog administration HTTP adapter.

use axum::extract::rejection::QueryRejection;
use axum::extract::{Extension, Path, Query, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::Value;

use crate::auth::session::AdminSession;
use crate::service::api_error::ApiError;
pub(crate) use crate::service::catalog::{
    BatchInput, Parameters, ReorderInput, SimulateRouteInput, ValidateScriptsInput,
    batch_catalog_value, create_catalog_value, delete_catalog_value, query_catalog_detail_value,
    query_catalog_list_value, query_catalog_status_value, reorder_catalog_value,
    simulate_route_value, update_catalog_value, validate_scripts_value,
};
use crate::service::script_inspector::{
    EntityOptionsQuery, InspectorEventInput, InspectorRequestInput,
    query_entity_picker_options_value, run_inspector_event_value, run_inspector_init_value,
    run_inspector_render_value,
};
use crate::state::AppState;

/// Registers catalog read-write endpoints (protected by admin session middleware).
pub(super) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/catalog/status", get(status))
        .route("/api/v1/catalog/icons", get(list_icons))
        .route(
            "/api/v1/catalog/icons/custom/{id}",
            post(upload_custom_icon).layer(axum::extract::DefaultBodyLimit::max(65_536)),
        )
        .route("/api/v1/catalog/scripts/validate", post(validate_scripts))
        .route("/api/v1/catalog/routes/simulate", post(simulate_route))
        .route(
            "/api/v1/catalog/scripts/inspector/init",
            post(inspector_init),
        )
        .route(
            "/api/v1/catalog/scripts/inspector/render",
            post(inspector_render),
        )
        .route(
            "/api/v1/catalog/scripts/inspector/event",
            post(inspector_event),
        )
        .route(
            "/api/v1/catalog/scripts/inspector/entity-options",
            get(inspector_entity_options),
        )
        .route(
            "/api/v1/catalog/{resource}",
            get(list).post(create).put(update).delete(remove),
        )
        .route("/api/v1/catalog/{resource}/detail", get(detail))
        .route("/api/v1/catalog/{resource}/reorder", post(reorder))
        .route("/api/v1/catalog/{resource}/batch", post(batch))
}

/// Converts a `Result<Value, ApiError>` into an Axum HTTP response.
fn value_or_error_response(res: Result<Value, ApiError>) -> Response {
    match res {
        Ok(val) => Json(val).into_response(),
        Err(err) => err.into_response(),
    }
}

/// Returns committed revision and this instance's loaded revision.
async fn status(State(state): State<AppState>) -> Response {
    value_or_error_response(query_catalog_status_value(&state).await)
}

/// Returns available icon packs and embedded `LobeHub` icon metadata.
async fn list_icons(State(state): State<AppState>) -> Response {
    let mut headers = HeaderMap::new();
    headers.insert(
        HeaderName::from_static("cache-control"),
        HeaderValue::from_static("private, max-age=3600"),
    );
    match crate::service::custom_icons::catalog(state.db_pool.as_ref()).await {
        Ok(data) => (StatusCode::OK, headers, Json(data)).into_response(),
        Err(err) => err.into_response(),
    }
}

/// Uploads one immutable, validated WebP custom icon.
async fn upload_custom_icon(
    State(state): State<AppState>,
    Extension(session): Extension<AdminSession>,
    headers: HeaderMap,
    Path(id): Path<String>,
    bytes: bytes::Bytes,
) -> Response {
    if !crate::service::auth::verify_csrf(&session, &headers) {
        return ApiError::new(StatusCode::FORBIDDEN, "csrf_mismatch").into_response();
    }
    let Some(pool) = state.db_pool.as_ref() else {
        return ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "database_unavailable")
            .into_response();
    };
    match crate::service::custom_icons::create(pool, &id, &bytes).await {
        Ok(()) => (
            StatusCode::CREATED,
            Json(serde_json::json!({"id": format!("custom:{id}")})),
        )
            .into_response(),
        Err(err) => err.into_response(),
    }
}

/// Returns a page of entries for the requested resource.
async fn list(
    State(state): State<AppState>,
    Path(resource): Path<String>,
    query: Result<Query<Parameters>, QueryRejection>,
) -> Response {
    let Ok(Query(parameters)) = query else {
        return ApiError::new(StatusCode::BAD_REQUEST, "invalid_query").into_response();
    };
    value_or_error_response(query_catalog_list_value(&state, &resource, &parameters).await)
}

/// Returns the selected resource's full editable fields.
async fn detail(
    State(state): State<AppState>,
    Path(resource): Path<String>,
    query: Result<Query<Parameters>, QueryRejection>,
) -> Response {
    let Ok(Query(parameters)) = query else {
        return ApiError::new(StatusCode::BAD_REQUEST, "invalid_query").into_response();
    };
    value_or_error_response(query_catalog_detail_value(&state, &resource, &parameters).await)
}

/// Creates a new catalog resource entry.
async fn create(
    State(state): State<AppState>,
    Extension(session): Extension<AdminSession>,
    headers: HeaderMap,
    Path(resource): Path<String>,
    Json(payload): Json<Value>,
) -> Response {
    if !crate::service::auth::verify_csrf(&session, &headers) {
        return ApiError::new(StatusCode::FORBIDDEN, "csrf_mismatch").into_response();
    }
    value_or_error_response(create_catalog_value(&state, &resource, payload).await)
}

/// Updates an existing catalog resource entry.
async fn update(
    State(state): State<AppState>,
    Extension(session): Extension<AdminSession>,
    headers: HeaderMap,
    Path(resource): Path<String>,
    Json(payload): Json<Value>,
) -> Response {
    if !crate::service::auth::verify_csrf(&session, &headers) {
        return ApiError::new(StatusCode::FORBIDDEN, "csrf_mismatch").into_response();
    }
    value_or_error_response(update_catalog_value(&state, &resource, payload).await)
}

/// Soft-deletes a catalog resource entry by immutable short-hash `id`.
async fn remove(
    State(state): State<AppState>,
    Extension(session): Extension<AdminSession>,
    headers: HeaderMap,
    Path(resource): Path<String>,
    query: Result<Query<Parameters>, QueryRejection>,
) -> Response {
    if !crate::service::auth::verify_csrf(&session, &headers) {
        return ApiError::new(StatusCode::FORBIDDEN, "csrf_mismatch").into_response();
    }
    let Ok(Query(parameters)) = query else {
        return ApiError::new(StatusCode::BAD_REQUEST, "invalid_query").into_response();
    };
    value_or_error_response(delete_catalog_value(&state, &resource, &parameters).await)
}

/// Reorders entries in a catalog resource table.
async fn reorder(
    State(state): State<AppState>,
    Extension(session): Extension<AdminSession>,
    headers: HeaderMap,
    Path(resource): Path<String>,
    Json(input): Json<ReorderInput>,
) -> Response {
    if !crate::service::auth::verify_csrf(&session, &headers) {
        return ApiError::new(StatusCode::FORBIDDEN, "csrf_mismatch").into_response();
    }
    value_or_error_response(reorder_catalog_value(&state, &resource, &input).await)
}

/// Batch-updates or deletes selected entries in a catalog resource table.
async fn batch(
    State(state): State<AppState>,
    Extension(session): Extension<AdminSession>,
    headers: HeaderMap,
    Path(resource): Path<String>,
    Json(input): Json<BatchInput>,
) -> Response {
    if !crate::service::auth::verify_csrf(&session, &headers) {
        return ApiError::new(StatusCode::FORBIDDEN, "csrf_mismatch").into_response();
    }
    value_or_error_response(batch_catalog_value(&state, &resource, &input).await)
}

/// Dry-runs routing for a sample request without sending upstream traffic.
async fn simulate_route(
    State(state): State<AppState>,
    Extension(session): Extension<AdminSession>,
    headers: HeaderMap,
    Json(input): Json<SimulateRouteInput>,
) -> Response {
    if !crate::service::auth::verify_csrf(&session, &headers) {
        return ApiError::new(StatusCode::FORBIDDEN, "csrf_mismatch").into_response();
    }
    value_or_error_response(simulate_route_value(&state, &input).await)
}

/// Compiles and validates a candidate `scripts[]` chain without saving it.
async fn validate_scripts(
    State(state): State<AppState>,
    Extension(session): Extension<AdminSession>,
    headers: HeaderMap,
    Json(input): Json<ValidateScriptsInput>,
) -> Response {
    if !crate::service::auth::verify_csrf(&session, &headers) {
        return ApiError::new(StatusCode::FORBIDDEN, "csrf_mismatch").into_response();
    }
    value_or_error_response(validate_scripts_value(&state, &input))
}

/// Initializes a script Inspector session (`onInspectorInit` + `onInspector`).
async fn inspector_init(
    State(state): State<AppState>,
    Extension(session): Extension<AdminSession>,
    headers: HeaderMap,
    Json(input): Json<InspectorRequestInput>,
) -> Response {
    if !crate::service::auth::verify_csrf(&session, &headers) {
        return ApiError::new(StatusCode::FORBIDDEN, "csrf_mismatch").into_response();
    }
    value_or_error_response(run_inspector_init_value(&state, input).await)
}

/// Renders a script Inspector UI tree (`onInspector`).
async fn inspector_render(
    State(state): State<AppState>,
    Extension(session): Extension<AdminSession>,
    headers: HeaderMap,
    Json(input): Json<InspectorRequestInput>,
) -> Response {
    if !crate::service::auth::verify_csrf(&session, &headers) {
        return ApiError::new(StatusCode::FORBIDDEN, "csrf_mismatch").into_response();
    }
    value_or_error_response(run_inspector_render_value(&state, input).await)
}

/// Dispatches an Inspector UI event (`change`, `click`, `reset`, `validate`).
async fn inspector_event(
    State(state): State<AppState>,
    Extension(session): Extension<AdminSession>,
    headers: HeaderMap,
    Json(input): Json<InspectorEventInput>,
) -> Response {
    if !crate::service::auth::verify_csrf(&session, &headers) {
        return ApiError::new(StatusCode::FORBIDDEN, "csrf_mismatch").into_response();
    }
    value_or_error_response(run_inspector_event_value(&state, input).await)
}

/// Lists lightweight catalog entity choices for `entityPicker` controls.
async fn inspector_entity_options(
    State(state): State<AppState>,
    query: Result<Query<EntityOptionsQuery>, QueryRejection>,
) -> Response {
    let Ok(Query(params)) = query else {
        return ApiError::new(StatusCode::BAD_REQUEST, "invalid_query").into_response();
    };
    value_or_error_response(query_entity_picker_options_value(&state, &params))
}
