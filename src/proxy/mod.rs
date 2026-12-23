//! OpenAI-compatible HTTP gateway endpoints (`/model/{project_id}/v1/...`), project
//! authentication, fallback execution, and zero-hook streaming.

pub mod stream_inspector;

mod buffered_response;
mod dispatch;
pub(crate) mod finalize;
mod headers;
pub(crate) mod probe;
pub(crate) mod response_hooks;
pub(crate) mod routing;
mod sse_framing;
pub(crate) mod sse_response;
mod telemetry;
mod upstream;

use std::time::Instant;

use axum::Json;
use axum::Router;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::models::ModelType;
use crate::state::AppState;

use headers::verify_project_auth;
use routing::handle_routed_request;

/// Query parameters for `GET /model/{project_id}/v1/models`.
#[derive(Debug, Default, Deserialize)]
struct ModelsListQuery {
    /// Optional `model_type` filter (`chat`, `rerank`, `embedding`, `decision`, `image`).
    #[serde(default, alias = "modelType")]
    model_type: Option<String>,
}

/// Registers project-scoped multi-model gateway endpoints (1 model type = 1 unique URL path)
/// and `/healthz` on the Axum router.
///
/// Request bodies are unbounded, so deploy behind a trusted reverse proxy and account for
/// the associated memory-exhaustion risk.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/healthz", get(healthz_handler))
        .route("/model/{project_id}/v1/models", get(project_list_models))
        .route(
            "/model/{project_id}/v1/chat/completions",
            post(project_chat_completions).layer(DefaultBodyLimit::disable()),
        )
        .route(
            "/model/{project_id}/v1/rerank",
            post(project_rerank).layer(DefaultBodyLimit::disable()),
        )
        .route(
            "/model/{project_id}/v1/embeddings",
            post(project_embeddings).layer(DefaultBodyLimit::disable()),
        )
        .route(
            "/model/{project_id}/v1/decisions",
            post(project_decisions).layer(DefaultBodyLimit::disable()),
        )
        .route(
            "/model/{project_id}/v1/images/generations",
            post(project_images_generations).layer(DefaultBodyLimit::disable()),
        )
}

/// Service, database, and Redis readiness endpoint used by deployments and monitoring.
async fn healthz_handler(State(state): State<AppState>) -> Response {
    let (status_code, body) = crate::service::health::query_healthz_value(&state).await;
    (status_code, Json(body)).into_response()
}

/// Project-scoped `/model/{project_id}/v1/models` handler.
async fn project_list_models(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    Query(query): Query<ModelsListQuery>,
    headers: HeaderMap,
) -> Response {
    let catalog = state.catalog.load_full();
    if let Some(err_resp) = verify_project_auth(&catalog, &project_id, &headers) {
        return err_resp;
    }
    let filter_type = match query.model_type.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(raw) => match ModelType::parse(raw) {
            Some(mt) => Some(mt),
            None => {
                return openai_error(
                    StatusCode::BAD_REQUEST,
                    &format!("Unsupported model_type filter '{raw}'"),
                    "invalid_request_error",
                );
            }
        },
    };
    let models = catalog.list_openai_models_filtered(&project_id, filter_type);
    Json(json!({ "object": "list", "data": models })).into_response()
}

/// Shared authenticated entry point dispatching one typed model endpoint.
async fn dispatch_typed_endpoint(
    state: AppState,
    project_id: String,
    model_type: ModelType,
    headers: HeaderMap,
    body: Value,
) -> Response {
    let t_ingress = Instant::now();
    let catalog = state.catalog.load_full();
    if let Some(err_resp) = verify_project_auth(&catalog, &project_id, &headers) {
        return err_resp;
    }
    Box::pin(handle_routed_request(
        state,
        catalog,
        &project_id,
        model_type,
        body,
        t_ingress,
        headers,
    ))
    .await
}

/// Project-scoped `/model/{project_id}/v1/chat/completions` entrypoint.
async fn project_chat_completions(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    dispatch_typed_endpoint(state, project_id, ModelType::Chat, headers, body).await
}

/// Project-scoped `/model/{project_id}/v1/rerank` entrypoint.
async fn project_rerank(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    dispatch_typed_endpoint(state, project_id, ModelType::Rerank, headers, body).await
}

/// Project-scoped `/model/{project_id}/v1/embeddings` entrypoint.
async fn project_embeddings(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    dispatch_typed_endpoint(state, project_id, ModelType::Embedding, headers, body).await
}

/// Project-scoped `/model/{project_id}/v1/decisions` entrypoint.
async fn project_decisions(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    dispatch_typed_endpoint(state, project_id, ModelType::Decision, headers, body).await
}

/// Project-scoped `/model/{project_id}/v1/images/generations` entrypoint.
async fn project_images_generations(
    State(state): State<AppState>,
    Path(project_id): Path<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    dispatch_typed_endpoint(state, project_id, ModelType::Image, headers, body).await
}

/// Sub-millisecond gateway processing timings (in milliseconds) captured prior to upstream transmission.
#[derive(Debug, Clone, Copy, Default)]
#[allow(clippy::struct_field_names)]
struct AttemptTimings {
    /// Total gateway overhead before upstream `send()` (`routing_ms + attempt_prep_ms`).
    gateway_overhead_ms: f64,
    /// Stages ①..③ routing & auth/parse duration in ms.
    routing_ms: f64,
    /// Stages ④..⑤ attempt preparation & payload serialization duration in ms.
    attempt_prep_ms: f64,
    /// Upstream HTTP response header establishment latency in ms.
    upstream_header_ms: f64,
}

/// Formats a standard `OpenAI` JSON error response.
fn openai_error(status: StatusCode, message: &str, err_type: &str) -> Response {
    (
        status,
        Json(json!({
            "error": {
                "message": message,
                "type": err_type,
                "code": status.as_u16()
            }
        })),
    )
        .into_response()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests;
