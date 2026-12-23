//! Shared catalog query, validation, and write application operations.

use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::catalog::postgres::write::BatchAction;
use crate::catalog::read::{self, Filters, Resource};
use crate::catalog::secrets::CatalogSecrets;
use crate::catalog::sync;
use crate::db::catalog::{PgCatalogProvider, catalog_status};
use crate::models::ScriptItem;
use crate::script_engine::compiler::ScriptScope;
use crate::service::api_error::ApiError;
use crate::state::AppState;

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
    /// Optional enabled status filter (`true` or `false`).
    #[serde(default)]
    pub enabled: Option<bool>,
    /// Optional model type filter (`chat`, `rerank`, `embedding`, `decision`, `image`, or `global` on routes).
    #[serde(default, alias = "modelType")]
    pub model_type: Option<String>,
    /// Optional expected revision for optimistic concurrency on delete.
    #[serde(default, alias = "expectedRevision")]
    pub expected_revision: Option<i64>,
}

impl Parameters {
    /// Rejects malformed ranges, missing detail scope, and NUL strings before touching PostgreSQL.
    fn validate(&self, resource: Resource, is_detail: bool) -> bool {
        let text = [
            &self.id,
            &self.q,
            &self.provider_id,
            &self.project_id,
            &self.model_type,
        ];
        let valid_model_type = self.model_type.as_deref().map(str::trim).is_none_or(|raw| {
            raw.is_empty()
                || crate::models::ModelType::parse(raw).is_some()
                || (matches!(resource, Resource::Routes) && raw.eq_ignore_ascii_case("global"))
        });
        text.into_iter()
            .flatten()
            .all(|value| !value.contains('\0'))
            && valid_model_type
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
            enabled: self.enabled,
            model_type: if is_detail {
                None
            } else {
                self.model_type
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            },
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

/// Request payload for `POST /api/v1/catalog/routes/simulate`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SimulateRouteInput {
    /// Target project ID or slug.
    pub project_id: String,
    /// Target project call-model ID or slug.
    pub call_model_id: String,
    /// Optional explicit model type override (defaults to the call model's type).
    #[serde(default)]
    pub model_type: Option<String>,
    /// Sample JSON request body to feed through `onIngress`, `onRoute`, and `onPrepareAttempt`.
    #[serde(default)]
    pub body: serde_json::Map<String, Value>,
    /// Optional sample inbound HTTP headers.
    #[serde(default)]
    pub headers: std::collections::BTreeMap<String, String>,
}

/// Request payload for `POST /api/v1/catalog/{resource}/batch`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BatchInput {
    /// Selected entity IDs.
    pub ids: Vec<String>,
    /// Batch action (`enable`, `disable`, `delete`).
    pub action: BatchAction,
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

/// Parses `{resource}` path segment into `Resource`.
fn parse_resource(resource: &str) -> Option<Resource> {
    match resource {
        "providers" => Some(Resource::Providers),
        "provider-models" => Some(Resource::ProviderModels),
        "projects" => Some(Resource::Projects),
        "project-models" => Some(Resource::ProjectModels),
        "routes" => Some(Resource::Routes),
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

/// Computes `/api/v1/catalog/icons` payload for HTTP and WebSocket channels.
#[must_use]
pub(crate) fn query_catalog_icons_value() -> Value {
    json!({
        "packs": [
            {
                "id": "lobehub",
                "label": "LobeHub",
                "icons": crate::icons::list_lobe_icons(),
            },
            {
                "id": "simpleicons",
                "label": "Simple Icons",
                "icons": crate::icons::list_pack_icons("simpleicons"),
            },
            {
                "id": "svglogos",
                "label": "SVG Logos",
                "icons": crate::icons::list_pack_icons("svglogos"),
            }
        ]
    })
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
    let mut value = fetch_value(pool, resource, parameters, true).await?;
    if resource == "providers"
        && let Some(item) = value.get_mut("item").and_then(Value::as_object_mut)
        && let Some(id) = item.get("id").and_then(Value::as_str).map(str::to_string)
    {
        let encrypted: Option<Option<Vec<u8>>> = sqlx::query_scalar(
            "SELECT encrypted_key FROM catalog_providers WHERE id = $1 AND NOT is_deleted",
        )
        .bind(&id)
        .fetch_optional(pool)
        .await
        .map_err(|err| database_api_error(&err))?;

        let decrypted = match encrypted.flatten() {
            Some(blob) => {
                let secrets = CatalogSecrets::from_env().map_err(|err| {
                    ApiError::with_message(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "secrets_error",
                        err.to_string(),
                    )
                })?;
                secrets.open_provider(&id, Some(blob)).map_err(|err| {
                    ApiError::with_message(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "secrets_error",
                        err.to_string(),
                    )
                })?
            }
            None => String::new(),
        };
        item.insert("apiKey".to_string(), json!(decrypted));
    }
    if let Some(scripts_arr) = value
        .pointer_mut("/item/scripts")
        .and_then(Value::as_array_mut)
        && !scripts_arr.is_empty()
        && let Ok(secrets) = CatalogSecrets::from_env()
    {
        let script_ids: Vec<String> = scripts_arr
            .iter()
            .filter_map(|s| s.get("id").and_then(Value::as_str).map(str::to_string))
            .collect();
        if !script_ids.is_empty()
            && let Ok(rows) = sqlx::query_as::<_, (String, Option<Vec<u8>>)>(
                "SELECT id, encrypted_secret_config FROM catalog_scripts \
                 WHERE id = ANY($1) AND NOT is_deleted AND encrypted_secret_config IS NOT NULL",
            )
            .bind(&script_ids)
            .fetch_all(pool)
            .await
        {
            let key_map: std::collections::HashMap<String, Vec<String>> = rows
                .into_iter()
                .filter_map(|(sid, blob)| {
                    let keys: Vec<String> = secrets
                        .open_script_secrets(&sid, blob)
                        .ok()?
                        .into_keys()
                        .collect();
                    Some((sid, keys))
                })
                .collect();
            for entry in scripts_arr.iter_mut() {
                if let Some(obj) = entry.as_object_mut()
                    && let Some(sid) = obj.get("id").and_then(Value::as_str)
                    && let Some(keys) = key_map.get(sid)
                {
                    obj.insert("secretKeys".to_string(), json!(keys));
                }
            }
        }
    }
    Ok(value)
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

/// Executes a batch enable, disable, or delete operation across selected catalog entries.
pub(crate) async fn batch_catalog_value(
    state: &AppState,
    resource: &str,
    input: &BatchInput,
) -> Result<Value, ApiError> {
    let Some(resource) = parse_resource(resource) else {
        return Err(ApiError::new(StatusCode::NOT_FOUND, "not_found"));
    };
    let store = build_pg_provider(state)?;
    let (rev, affected) = store
        .batch_resource(resource, &input.ids, input.action, input.expected_revision)
        .await
        .map_err(|err| write_api_error(&err))?;
    let mut response = refresh_runtime_after_write(state, &store, rev, None).await;
    response["affectedCount"] = json!(affected);
    Ok(response)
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
            "bindings": chain.mcp_bindings,
            "hasInspector": chain.has_inspector,
            "configVersion": chain.config_version,
            "secretKeys": chain.declared_secret_keys,
            "warnings": chain.config_warnings,
        })),
        Err(err) => Err(ApiError::with_message(
            StatusCode::BAD_REQUEST,
            "script_compile_failed",
            format!("{err:#}"),
        )),
    }
}

/// Reloads the runtime catalog and FX rates after a successful DB write.
async fn refresh_runtime_after_write(
    state: &AppState,
    store: &PgCatalogProvider,
    committed_rev: i64,
    created_id: Option<String>,
) -> Value {
    let prev_catalog = state.catalog.load_full();
    let loaded = match sync::reload_now(store, &state.catalog).await {
        Ok(rev) => rev,
        Err(err) => {
            tracing::warn!(error = %err, "catalog write succeeded but runtime reload failed");
            committed_rev
        }
    };
    let next_catalog = state.catalog.load_full();
    crate::service::script_inspector::dispatch_script_lifecycle_transitions(
        state.engine.clone(),
        &prev_catalog,
        &next_catalog,
    );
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
    serde_path_to_error::deserialize(payload).map_err(|err| {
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
        Ok(mut fetched) if is_detail => fetched.items.pop().map_or_else(
            || Err(ApiError::new(StatusCode::NOT_FOUND, "not_found")),
            |item| Ok(json!({ "revision": fetched.revision, "item": item })),
        ),
        Ok(mut fetched) => {
            let has_next = i64::try_from(fetched.items.len()).is_ok_and(|n| n > size);
            if has_next {
                fetched.items.pop();
            }
            let mut body = json!({
                "revision": fetched.revision,
                "items": fetched.items,
                "page": page,
                "pageSize": size,
                "total": fetched.total,
                "hasNext": has_next,
            });
            if let Some(counts) = fetched.type_counts {
                body["typeCounts"] = Value::Object(counts);
            }
            Ok(body)
        }
        Err(err) => Err(database_api_error(&err)),
    }
}

/// Dry-runs routing and attempt preparation for a simulated request without contacting upstreams.
pub(crate) async fn simulate_route_value(
    state: &AppState,
    input: &SimulateRouteInput,
) -> Result<Value, ApiError> {
    let model_type = match input.model_type.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(raw) => Some(crate::models::ModelType::parse(raw).ok_or_else(|| {
            ApiError::with_message(
                StatusCode::BAD_REQUEST,
                "invalid_model_type",
                format!("unsupported modelType '{raw}'"),
            )
        })?),
    };
    let catalog = state.catalog.load_full();
    crate::proxy::routing::stages::simulate_routing(
        &catalog,
        &state.metrics,
        &state.engine,
        input.project_id.trim(),
        input.call_model_id.trim(),
        model_type,
        input.body.clone(),
        input.headers.clone(),
    )
    .await
    .map_err(|err| {
        ApiError::with_message(
            StatusCode::INTERNAL_SERVER_ERROR,
            "route_simulation_failed",
            err.to_string(),
        )
    })
}

/// Tests whether a required ID was provided.
fn nonempty(value: Option<&str>) -> bool {
    value.is_some_and(|s| !s.is_empty())
}

/// Maps write/validation errors to `ApiError`.
fn write_api_error(err: &anyhow::Error) -> ApiError {
    if let Some(error) = err.downcast_ref::<sqlx::Error>() {
        return database_api_error(error);
    }
    let msg = err.to_string();
    if let Some(diagnostic) = msg.strip_prefix("script_compile_failed: ") {
        ApiError::with_message(StatusCode::BAD_REQUEST, "script_compile_failed", diagnostic)
    } else if msg.contains("revision_conflict") {
        ApiError::with_message(StatusCode::CONFLICT, "revision_conflict", msg)
    } else if msg.contains("not_found") {
        ApiError::with_message(StatusCode::NOT_FOUND, "not_found", msg)
    } else if msg.contains("has_children") {
        ApiError::with_message(StatusCode::CONFLICT, "has_children", msg)
    } else if msg.contains("invalid_model_type") {
        ApiError::with_message(StatusCode::BAD_REQUEST, "invalid_model_type", msg)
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
