//! Authenticated read-write catalog administration, script validation, and dry-run endpoints.

use std::collections::BTreeMap;

use axum::extract::rejection::QueryRejection;
use axum::extract::{Extension, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use crate::auth::session::AdminSession;
use crate::catalog::postgres::PgCatalogProvider;
use crate::catalog::postgres::catalog_status;
use crate::catalog::read::{self, Filters, Resource};
use crate::catalog::secrets::CatalogSecrets;
use crate::catalog::sync;
use crate::models::ScriptItem;
use crate::script_engine::compiler::ScriptScope;
use crate::script_engine::pipeline::{StageOutcome, prepare_attempt_context, run_routing_stages};
use crate::state::AppState;
use crate::web::api_error::ApiError;
use crate::web::auth_api;

/// Registers catalog read-write endpoints (protected by admin session middleware).
pub(super) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/catalog/status", get(status))
        .route("/api/v1/catalog/scripts/validate", post(validate_scripts))
        .route("/api/v1/catalog/dry-run", post(dry_run))
        .route(
            "/api/v1/catalog/{resource}",
            get(list).post(create).put(update).delete(remove),
        )
        .route("/api/v1/catalog/{resource}/detail", get(detail))
        .route("/api/v1/catalog/{resource}/reorder", post(reorder))
}

/// Query parameters for lists, details, and deletes.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct Parameters {
    /// Exact entry short-hash ID, required for detail/delete queries.
    #[serde(default)]
    pub id: Option<String>,
    /// Search substring.
    #[serde(default)]
    pub q: Option<String>,
    /// One-indexed page.
    #[serde(default)]
    pub page: Option<i64>,
    /// Number of rows before the next-page probe.
    #[serde(default, alias = "pageSize")]
    pub page_size: Option<i64>,
    /// Provider short-hash scope for upstream models.
    #[serde(default, alias = "providerId")]
    pub provider_id: Option<String>,
    /// Project short-hash scope for project models or routing.
    #[serde(default, alias = "projectId")]
    pub project_id: Option<String>,
    /// Owner type filter (`provider`, `provider_model`, `project`, `project_model`, `route`) for scripts.
    #[serde(default, alias = "ownerType")]
    pub owner_type: Option<String>,
    /// Owner short-hash ID filter for scripts.
    #[serde(default, alias = "ownerId")]
    pub owner_id: Option<String>,
    /// Exported hook filter for scripts.
    #[serde(default)]
    pub hook: Option<String>,
    /// Whether to include soft-deleted entries in list queries.
    #[serde(default, alias = "includeDeleted")]
    pub include_deleted: Option<bool>,
    /// Optional expected revision for optimistic concurrency on delete.
    #[serde(default, alias = "expectedRevision")]
    pub expected_revision: Option<i64>,
}

impl Parameters {
    /// Rejects malformed ranges, missing detail scope, and NUL strings before touching PostgreSQL.
    fn validate(&self, _resource: Resource, is_detail: bool) -> bool {
        let text = [
            &self.id,
            &self.q,
            &self.provider_id,
            &self.project_id,
            &self.owner_type,
            &self.owner_id,
            &self.hook,
        ];
        text.into_iter()
            .flatten()
            .all(|value| !value.contains('\0'))
            && self.q.as_ref().is_none_or(|q| q.chars().count() <= 200)
            && self.page.is_none_or(|p| (1..=100_000).contains(&p))
            && self.page_size.is_none_or(|n| (1..=100).contains(&n))
            && (!is_detail || nonempty(self.id.as_deref()))
    }

    /// Translates request parameters to explicitly scoped database filters.
    fn filters(&self, is_detail: bool, page: i64, size: i64) -> Filters<'_> {
        Filters {
            id: if is_detail { self.id.as_deref() } else { None },
            search: if is_detail {
                None
            } else {
                self.q.as_deref().map(str::trim).filter(|q| !q.is_empty())
            },
            provider: self.provider_id.as_deref().filter(|s| !s.is_empty()),
            project: self.project_id.as_deref().filter(|s| !s.is_empty()),
            owner_type: self.owner_type.as_deref().filter(|s| !s.is_empty()),
            owner_id: self.owner_id.as_deref().filter(|s| !s.is_empty()),
            hook: self.hook.as_deref().filter(|s| !s.is_empty()),
            include_deleted: self.include_deleted.unwrap_or(false),
            limit: if is_detail { 1 } else { size + 1 },
            offset: if is_detail { 0 } else { (page - 1) * size },
        }
    }
}

/// Request payload for `POST /api/v1/catalog/{resource}/reorder`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReorderInput {
    /// Optional parent ID (`provider_id` or `project_id`) for scoped model tables.
    pub parent_id: Option<String>,
    /// Complete ordered list of IDs.
    pub ordered_ids: Vec<String>,
    /// Optional optimistic concurrency revision.
    pub expected_revision: Option<i64>,
}

/// Request payload for `POST /api/v1/catalog/scripts/validate`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ValidateScriptsInput {
    /// Script chain to compile and inspect.
    pub scripts: Vec<ScriptItem>,
    /// Catalog object type that owns this chain.
    pub scope: ScriptScope,
}

/// Request payload for `POST /api/v1/catalog/dry-run`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DryRunInput {
    /// Project ID to simulate.
    pub project_id: String,
    /// Requested model ID.
    pub model: String,
    /// Optional stream flag.
    #[serde(default)]
    pub stream: bool,
    /// Optional custom JSON body fields.
    #[serde(default)]
    pub body: Option<Map<String, Value>>,
}

/// Parses `{resource}` path segment into `Resource`.
fn parse_resource(resource: &str) -> Option<Resource> {
    match resource {
        "providers" => Some(Resource::Providers),
        "provider-models" => Some(Resource::ProviderModels),
        "projects" => Some(Resource::Projects),
        "project-models" => Some(Resource::ProjectModels),
        "routes" => Some(Resource::Routes),
        "scripts" => Some(Resource::Scripts),
        _ => None,
    }
}

/// Constructs a `PgCatalogProvider` from `AppState`.
fn build_pg_provider(state: &AppState) -> Result<PgCatalogProvider, ApiError> {
    let Some(pool) = state.db_pool.as_ref() else {
        return Err(unavailable_err());
    };
    let secrets = CatalogSecrets::from_env().map_err(|err| {
        ApiError::with_message(
            StatusCode::INTERNAL_SERVER_ERROR,
            "secrets_error",
            err.to_string(),
        )
    })?;
    Ok(PgCatalogProvider::new(
        pool.clone(),
        secrets,
        state.engine.clone(),
    ))
}

/// Computes `/api/v1/catalog/status` payload for HTTP and WebSocket channels.
pub(crate) async fn query_catalog_status_value(state: &AppState) -> Result<Value, ApiError> {
    let Some(pool) = &state.db_pool else {
        return Err(unavailable_err());
    };
    match catalog_status(pool).await {
        Ok(status) => {
            let loaded = state.catalog.load().revision();
            let mut body = json!(status);
            body["loadedRevision"] = json!(loaded);
            Ok(body)
        }
        Err(err) => Err(database_api_error(&err)),
    }
}

/// Computes `/api/v1/catalog/{resource}` list payload for HTTP and WebSocket channels.
pub(crate) async fn query_catalog_list_value(
    state: &AppState,
    resource: &str,
    parameters: &Parameters,
) -> Result<Value, ApiError> {
    let Some(pool) = &state.db_pool else {
        return Err(unavailable_err());
    };
    fetch_value(pool, resource, parameters, false).await
}

/// Computes `/api/v1/catalog/{resource}/detail` payload for HTTP and WebSocket channels.
pub(crate) async fn query_catalog_detail_value(
    state: &AppState,
    resource: &str,
    parameters: &Parameters,
) -> Result<Value, ApiError> {
    let Some(pool) = &state.db_pool else {
        return Err(unavailable_err());
    };
    fetch_value(pool, resource, parameters, true).await
}

/// Creates a catalog resource entry for HTTP and WebSocket channels.
pub(crate) async fn create_catalog_value(
    state: &AppState,
    resource: &str,
    payload: Value,
) -> Result<Value, ApiError> {
    let Some(resource) = parse_resource(resource) else {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "not_found"));
    };
    let store = build_pg_provider(state)?;

    let res = match resource {
        Resource::Providers => store.create_provider(parse_json(payload)?).await,
        Resource::ProviderModels => store.create_provider_model(parse_json(payload)?).await,
        Resource::Projects => store.create_project(parse_json(payload)?).await,
        Resource::ProjectModels => store.create_project_model(parse_json(payload)?).await,
        Resource::Routes => store.create_route(parse_json(payload)?).await,
        Resource::Scripts => {
            return Err(ApiError::with_message(
                StatusCode::BAD_REQUEST,
                "invalid_operation",
                "scripts must be created through their owning entity",
            ));
        }
    };

    let (rev, created_id) = res.map_err(|err| write_api_error(&err))?;
    Ok(refresh_runtime_after_write(state, &store, rev, Some(created_id)).await)
}

/// Updates an existing catalog resource entry for HTTP and WebSocket channels.
pub(crate) async fn update_catalog_value(
    state: &AppState,
    resource: &str,
    payload: Value,
) -> Result<Value, ApiError> {
    let Some(resource) = parse_resource(resource) else {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "not_found"));
    };
    let store = build_pg_provider(state)?;

    let res = match resource {
        Resource::Providers => store.update_provider(parse_json(payload)?).await,
        Resource::ProviderModels => store.update_provider_model(parse_json(payload)?).await,
        Resource::Projects => store.update_project(parse_json(payload)?).await,
        Resource::ProjectModels => store.update_project_model(parse_json(payload)?).await,
        Resource::Routes => store.update_route(parse_json(payload)?).await,
        Resource::Scripts => {
            return Err(ApiError::with_message(
                StatusCode::BAD_REQUEST,
                "invalid_operation",
                "scripts must be updated through their owning entity",
            ));
        }
    };

    let rev = res.map_err(|err| write_api_error(&err))?;
    Ok(refresh_runtime_after_write(state, &store, rev, None).await)
}

/// Soft-deletes a catalog resource entry for HTTP and WebSocket channels.
pub(crate) async fn delete_catalog_value(
    state: &AppState,
    resource: &str,
    parameters: &Parameters,
) -> Result<Value, ApiError> {
    let Some(resource) = parse_resource(resource) else {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "not_found"));
    };
    if !parameters.validate(resource, true) {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, "invalid_query"));
    }
    let Some(id) = parameters.id.as_deref() else {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, "invalid_query"));
    };
    let store = build_pg_provider(state)?;
    let rev = store
        .delete_resource(resource, id, parameters.expected_revision)
        .await
        .map_err(|err| write_api_error(&err))?;
    Ok(refresh_runtime_after_write(state, &store, rev, None).await)
}

/// Reorders entries in a catalog resource table for HTTP and WebSocket channels.
pub(crate) async fn reorder_catalog_value(
    state: &AppState,
    resource: &str,
    input: &ReorderInput,
) -> Result<Value, ApiError> {
    let Some(resource) = parse_resource(resource) else {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "not_found"));
    };
    let store = build_pg_provider(state)?;
    let rev = store
        .reorder_resource(
            resource,
            input.parent_id.as_deref(),
            &input.ordered_ids,
            input.expected_revision,
        )
        .await
        .map_err(|err| write_api_error(&err))?;
    Ok(refresh_runtime_after_write(state, &store, rev, None).await)
}

/// Compiles and validates a candidate `scripts[]` chain for HTTP and WebSocket channels.
pub(crate) fn validate_scripts_value(
    state: &AppState,
    input: &ValidateScriptsInput,
) -> Result<Value, ApiError> {
    match state.engine.compile_chain(&input.scripts, input.scope) {
        Ok(chain) => Ok(json!({
            "ok": true,
            "contractVersion": crate::script_engine::compiler::SCRIPT_CONTRACT_VERSION,
            "tags": chain.tags,
            "meta": chain.meta,
            "hooks": chain.hooks,
        })),
        Err(err) => Err(ApiError::with_message(
            StatusCode::BAD_REQUEST,
            "script_compile_failed",
            err.to_string(),
        )),
    }
}

/// Simulates Stages ①..⑤ for HTTP and WebSocket channels without sending upstream HTTP traffic.
pub(crate) async fn dry_run_value(
    state: &AppState,
    input: &DryRunInput,
) -> Result<Value, ApiError> {
    let catalog = state.catalog.load_full();
    let mut body = input.body.clone().unwrap_or_default();
    body.entry("model".to_string())
        .or_insert_with(|| Value::String(input.model.clone()));
    body.entry("stream".to_string())
        .or_insert_with(|| Value::Bool(input.stream));
    body.entry("messages".to_string())
        .or_insert_with(|| json!([{ "role": "user", "content": "dry-run" }]));

    let outcome = run_routing_stages(
        &catalog,
        &state.metrics,
        &state.engine,
        Uuid::new_v4(),
        &input.project_id,
        &input.model,
        body,
        BTreeMap::new(),
    )
    .await
    .map_err(|err| {
        ApiError::with_message(StatusCode::BAD_REQUEST, "dry_run_failed", err.to_string())
    })?;

    match outcome {
        StageOutcome::Rejected(rej) => Ok(json!({
            "status": "rejected",
            "statusCode": rej.status_code,
            "message": rej.message,
        })),
        StageOutcome::Ready(plan) => {
            let mut candidates = Vec::new();
            for (idx, ep) in plan.endpoints.iter().enumerate() {
                let Some((prov, pm)) = catalog.find_model(&ep.provider_id, &ep.model_id) else {
                    candidates.push(json!({
                        "providerId": ep.provider_id,
                        "modelId": ep.model_id,
                        "status": "missing_in_catalog",
                    }));
                    continue;
                };
                let attempt = u16::try_from(idx + 1).unwrap_or(u16::MAX);
                match prepare_attempt_context(
                    &catalog,
                    &plan.snapshot_ctx,
                    attempt,
                    prov,
                    pm,
                    &state.engine,
                )
                .await
                {
                    Ok(StageOutcome::Ready(ctx)) => candidates.push(json!({
                        "providerId": ep.provider_id,
                        "modelId": ep.model_id,
                        "status": "ready",
                        "url": ctx.request.url,
                        "body": ctx.request.body,
                        "state": ctx.state,
                    })),
                    Ok(StageOutcome::Rejected(rej)) => candidates.push(json!({
                        "providerId": ep.provider_id,
                        "modelId": ep.model_id,
                        "status": "rejected",
                        "statusCode": rej.status_code,
                        "message": rej.message,
                    })),
                    Err(err) => candidates.push(json!({
                        "providerId": ep.provider_id,
                        "modelId": ep.model_id,
                        "status": "error",
                        "error": err.to_string(),
                    })),
                }
            }
            Ok(json!({
                "status": "ready",
                "routeRuleId": plan.snapshot_ctx.route.rule_id,
                "candidates": candidates,
            }))
        }
    }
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
    if !auth_api::verify_csrf(&session, &headers) {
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
    if !auth_api::verify_csrf(&session, &headers) {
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
    if !auth_api::verify_csrf(&session, &headers) {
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
    if !auth_api::verify_csrf(&session, &headers) {
        return ApiError::new(StatusCode::FORBIDDEN, "csrf_mismatch").into_response();
    }
    value_or_error_response(reorder_catalog_value(&state, &resource, &input).await)
}

/// Compiles and validates a candidate `scripts[]` chain without saving it.
async fn validate_scripts(
    State(state): State<AppState>,
    Extension(session): Extension<AdminSession>,
    headers: HeaderMap,
    Json(input): Json<ValidateScriptsInput>,
) -> Response {
    if !auth_api::verify_csrf(&session, &headers) {
        return ApiError::new(StatusCode::FORBIDDEN, "csrf_mismatch").into_response();
    }
    value_or_error_response(validate_scripts_value(&state, &input))
}

/// Simulates Stages ①..⑤ for a project/model request without sending upstream HTTP traffic.
async fn dry_run(
    State(state): State<AppState>,
    Extension(session): Extension<AdminSession>,
    headers: HeaderMap,
    Json(input): Json<DryRunInput>,
) -> Response {
    if !auth_api::verify_csrf(&session, &headers) {
        return ApiError::new(StatusCode::FORBIDDEN, "csrf_mismatch").into_response();
    }
    value_or_error_response(dry_run_value(&state, &input).await)
}

/// Reloads the runtime catalog and FX rates after a successful DB write.
async fn refresh_runtime_after_write(
    state: &AppState,
    store: &PgCatalogProvider,
    committed_rev: i64,
    created_id: Option<String>,
) -> Value {
    let loaded = match sync::reload_now(store, &state.catalog).await {
        Ok(rev) => rev,
        Err(err) => {
            tracing::warn!(error = %err, "catalog write succeeded but runtime reload failed");
            committed_rev
        }
    };
    if let Some(redis) = &state.redis
        && redis.pubsub_enabled()
        && let Err(err) = redis
            .publish(&sync::catalog_rev_channel(redis), &loaded.to_string())
            .await
    {
        tracing::warn!(error = %err, "failed to publish catalog revision to Redis Pub/Sub");
    }
    crate::billing::fx::refresh_after_catalog_change(state);
    state
        .realtime
        .emit(crate::realtime::RealtimeSignal::CatalogChanged { revision: loaded });
    if let Some(id) = created_id {
        json!({ "ok": true, "revision": loaded, "id": id })
    } else {
        json!({ "ok": true, "revision": loaded })
    }
}

/// Deserializes a JSON value into a typed write payload or returns 400.
fn parse_json<T: serde::de::DeserializeOwned>(payload: Value) -> Result<T, ApiError> {
    serde_json::from_value(payload).map_err(|err| {
        ApiError::with_message(StatusCode::BAD_REQUEST, "invalid_payload", err.to_string())
    })
}

/// Validates query and selects the appropriate list or detail envelope.
async fn fetch_value(
    pool: &PgPool,
    resource: &str,
    parameters: &Parameters,
    is_detail: bool,
) -> Result<Value, ApiError> {
    let Some(resource) = parse_resource(resource) else {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "not_found"));
    };
    if !parameters.validate(resource, is_detail) {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, "invalid_query"));
    }
    let page = parameters.page.unwrap_or(1);
    let size = parameters.page_size.unwrap_or(25);
    match read::fetch(pool, resource, &parameters.filters(is_detail, page, size)).await {
        Ok((revision, mut items)) if is_detail => items.pop().map_or_else(
            || Err(ApiError::new(StatusCode::NOT_FOUND, "not_found")),
            |item| Ok(json!({ "revision": revision, "item": item })),
        ),
        Ok((revision, mut items)) => {
            let has_next = i64::try_from(items.len()).is_ok_and(|n| n > size);
            if has_next {
                items.pop();
            }
            Ok(
                json!({ "revision": revision, "items": items, "page": page, "pageSize": size, "hasNext": has_next }),
            )
        }
        Err(err) => Err(database_api_error(&err)),
    }
}

/// Tests whether a required ID was provided.
fn nonempty(value: Option<&str>) -> bool {
    value.is_some_and(|s| !s.is_empty())
}

/// Maps write/validation errors to `ApiError`.
fn write_api_error(err: &anyhow::Error) -> ApiError {
    let msg = err.to_string();
    if msg.contains("revision_conflict") {
        ApiError::with_message(StatusCode::CONFLICT, "revision_conflict", msg)
    } else if msg.contains("not_found") {
        ApiError::with_message(StatusCode::NOT_FOUND, "not_found", msg)
    } else if msg.contains("has_children") {
        ApiError::with_message(StatusCode::CONFLICT, "has_children", msg)
    } else {
        ApiError::with_message(StatusCode::BAD_REQUEST, "catalog_write_failed", msg)
    }
}

/// Keeps internal errors out of HTTP/WS responses.
fn database_api_error(err: &sqlx::Error) -> ApiError {
    tracing::warn!(error = %err, "catalog read failed");
    match err {
        sqlx::Error::Io(_)
        | sqlx::Error::Tls(_)
        | sqlx::Error::PoolClosed
        | sqlx::Error::PoolTimedOut => unavailable_err(),
        sqlx::Error::Database(err)
            if err.code().is_some_and(|code| {
                code.starts_with("08")
                    || matches!(code.as_ref(), "57P01" | "57P02" | "57P03" | "53300")
            }) =>
        {
            unavailable_err()
        }
        _ => ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "catalog_query_failed"),
    }
}

/// Returns the catalog-specific unavailable error.
fn unavailable_err() -> ApiError {
    ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "catalog_unavailable")
}
