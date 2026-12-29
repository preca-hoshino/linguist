//! Administrative HTTP APIs for MCP Servers, MCP Endpoints, Builtin Admin Settings, and MCP Logs.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{FromRow, PgPool, Row};

use crate::catalog::secrets::CatalogSecrets;
use crate::catalog::short_id::{EntityKind, generate_random};
use crate::catalog::sync;
use crate::models::ScriptItem;
use crate::script_engine::compiler::ScriptScope;
use crate::service::api_error::ApiError;
use crate::state::AppState;

use super::pipeline::probe_server_with_hooks;

/// Registers admin routes for MCP Gateway management and MCP logs.
pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/v1/mcp/servers",
            get(list_servers)
                .post(create_server)
                .put(update_server)
                .delete(delete_server),
        )
        .route("/api/v1/mcp/servers/detail", get(detail_server))
        .route("/api/v1/mcp/servers/{id}/test", post(test_server))
        .route(
            "/api/v1/mcp/endpoints",
            get(list_endpoints)
                .post(create_endpoint)
                .put(update_endpoint)
                .delete(delete_endpoint),
        )
        .route("/api/v1/mcp/endpoints/detail", get(detail_endpoint))
        .route(
            "/api/v1/mcp/endpoints/{id}/rotate-key",
            post(rotate_endpoint_key),
        )
        .route(
            "/api/v1/mcp/routes",
            get(list_mcp_routes)
                .post(create_mcp_route)
                .put(update_mcp_route)
                .delete(delete_mcp_route),
        )
        .route("/api/v1/mcp/routes/detail", get(detail_mcp_route))
        .route("/api/v1/mcp/routes/reorder", post(reorder_mcp_routes))
        .route(
            "/api/v1/mcp-admin/settings",
            get(get_admin_settings).put(update_admin_settings),
        )
        .route("/api/v1/stats/mcp-recent-requests", get(recent_mcp_logs))
}

/// Converts a `Result<Value, ApiError>` to an Axum JSON response.
fn to_resp(res: Result<Value, ApiError>) -> Response {
    match res {
        Ok(val) => Json(val).into_response(),
        Err(err) => err.into_response(),
    }
}

/// Internal server error helper; logs details server-side and returns a safe generic message.
fn err_internal(msg: impl Into<String>) -> ApiError {
    tracing::error!(detail = %msg.into(), "mcp gateway internal error");
    ApiError::with_message(
        StatusCode::INTERNAL_SERVER_ERROR,
        "internal_error",
        "Internal server error",
    )
}

/// Bad request error helper.
fn err_bad_request(msg: impl Into<String>) -> ApiError {
    ApiError::with_message(StatusCode::BAD_REQUEST, "bad_request", msg)
}

/// Not found error helper.
fn err_not_found(msg: impl Into<String>) -> ApiError {
    ApiError::with_message(StatusCode::NOT_FOUND, "not_found", msg)
}

/// Service unavailable error helper.
fn err_unavailable(msg: impl Into<String>) -> ApiError {
    ApiError::with_message(StatusCode::SERVICE_UNAVAILABLE, "service_unavailable", msg)
}

/// Query params for list/detail/delete.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ListParams {
    /// Entity ID.
    #[serde(default)]
    pub id: Option<String>,
    /// Search substring.
    #[serde(default)]
    pub q: Option<String>,
    /// 1-based page.
    #[serde(default)]
    pub page: Option<i64>,
    /// Page size.
    #[serde(default)]
    pub page_size: Option<i64>,
}

/// Input payload for creating or updating an MCP server.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ServerWriteInput {
    /// Required on update.
    #[serde(default)]
    id: Option<String>,
    /// Unique slug.
    slug: String,
    /// Display name.
    name: String,
    /// Icon slug.
    #[serde(default = "default_server_icon")]
    icon: String,
    /// Enabled flag.
    #[serde(default = "default_true")]
    enabled: bool,
    /// Transport protocol (`streamable_http`, `sse`, `stdio`, `builtin`).
    transport_type: String,
    /// Non-sensitive transport config JSON object.
    #[serde(default)]
    transport_config: Value,
    /// Optional structured credentials JSON (omitted on edit keeps existing).
    #[serde(default)]
    credentials: Option<Value>,
    /// Explicitly clears stored upstream credentials when true.
    #[serde(default)]
    clear_credentials: bool,
    /// Health check enabled flag.
    #[serde(default)]
    health_enabled: bool,
    /// Health check mode (`ping`, `list_tools`, `call_tool`).
    #[serde(default = "default_health_mode")]
    health_mode: String,
    /// Optional tool name when `health_mode == "call_tool"`.
    #[serde(default)]
    health_tool_name: Option<String>,
    /// Optional tool arguments JSON when `health_mode == "call_tool"`.
    #[serde(default)]
    health_tool_args: Option<Value>,
    /// Optional script units (`None` on update preserves existing scripts & derived metadata).
    #[serde(default)]
    scripts: Option<Vec<ScriptItem>>,
}

/// Input payload for creating or updating an MCP endpoint binding.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BindingWriteInput {
    /// Primary upstream server ID.
    mcp_server_id: String,
    /// Optional fallback server ID.
    #[serde(default)]
    fallback_server_id: Option<String>,
    /// Enabled flag.
    #[serde(default = "default_true")]
    enabled: bool,
    /// Optional namespace prefix.
    #[serde(default)]
    namespace_prefix: String,
    /// Optional allowlist patterns.
    #[serde(default)]
    allow_tools: Option<Vec<String>>,
    /// Optional denylist patterns.
    #[serde(default)]
    deny_tools: Vec<String>,
    /// Read-only tools filter.
    #[serde(default)]
    read_only_only: bool,
}

/// Input payload for creating or updating an MCP endpoint.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct EndpointWriteInput {
    /// Required on update.
    #[serde(default)]
    id: Option<String>,
    /// URL path slug (`/mcp/{slug}`).
    slug: String,
    /// Display name.
    name: String,
    /// Icon slug.
    #[serde(default = "default_endpoint_icon")]
    icon: String,
    /// Enabled flag.
    #[serde(default = "default_true")]
    enabled: bool,
    /// Optional explicit API key on create/update.
    #[serde(default)]
    api_key: Option<String>,
    /// Whether `?token=` query auth is accepted.
    #[serde(default)]
    allow_query_token: bool,
    /// Optional legacy forwarding bindings (`None` leaves bindings untouched; routing is managed by MCP routes).
    #[serde(default)]
    bindings: Option<Vec<BindingWriteInput>>,
    /// Optional script units (`None` on update preserves existing scripts & derived metadata).
    #[serde(default)]
    scripts: Option<Vec<ScriptItem>>,
}

/// Input payload for creating or updating an ordered MCP route rule.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct McpRouteWriteInput {
    /// Required on update.
    #[serde(default)]
    id: Option<String>,
    /// Unique MCP route slug.
    slug: String,
    /// Display name.
    name: String,
    /// Icon slug.
    #[serde(default = "default_route_icon")]
    icon: String,
    /// Enabled flag.
    #[serde(default = "default_true")]
    enabled: bool,
    /// Optional script units (`None` on update preserves existing scripts & derived metadata).
    #[serde(default)]
    scripts: Option<Vec<ScriptItem>>,
}

/// Input payload for reordering active MCP routes (`position = 0..ids.len()`).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct McpRouteReorderInput {
    /// Ordered list of active MCP route IDs.
    ids: Vec<String>,
    /// Optional catalog revision for optimistic concurrency.
    #[serde(default)]
    expected_revision: Option<i64>,
}

/// Default icon for MCP routes.
fn default_route_icon() -> String {
    "mcp".to_string()
}

/// Default icon for MCP servers.
fn default_server_icon() -> String {
    "plug".to_string()
}

/// Default icon for MCP endpoints.
fn default_endpoint_icon() -> String {
    "webhook".to_string()
}

/// Default health probe mode.
fn default_health_mode() -> String {
    "ping".to_string()
}

/// Default true helper.
const fn default_true() -> bool {
    true
}

/// Lists MCP servers with capability counts and script counts.
pub(crate) async fn query_servers_list(
    state: &AppState,
    p: &ListParams,
) -> Result<Value, ApiError> {
    let Some(pool) = state.db_pool.as_ref() else {
        return Err(err_unavailable("PostgreSQL is not configured"));
    };
    let page = p.page.unwrap_or(1).max(1);
    let size = p.page_size.unwrap_or(20).clamp(1, 100);
    let offset = (page - 1) * size;
    let search = p.q.as_deref().map(str::trim).filter(|s| !s.is_empty());

    let revision: i64 = sqlx::query_scalar("SELECT revision FROM catalog_state WHERE singleton")
        .fetch_one(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?;
    let total: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM catalog_mcp_servers WHERE NOT is_deleted AND NOT is_system \
         AND ($1::text IS NULL OR strpos(lower(id), lower($1)) > 0 OR strpos(lower(slug), lower($1)) > 0 OR strpos(lower(name), lower($1)) > 0)",
    )
    .bind(search)
    .fetch_one(pool)
    .await
    .map_err(|e| err_internal(e.to_string()))?;

    let rows = sqlx::query(
        "SELECT s.id, s.slug, s.name, s.icon, s.enabled, s.position, s.is_system, \
                s.transport_type, s.transport_config, s.health_enabled, s.health_mode, \
                s.health_tool_name, s.health_tool_args, \
                s.encrypted_credentials IS NOT NULL AS has_credentials, \
                s.derived_tags, s.derived_hooks, \
                COALESCE(jsonb_array_length(c.tools_json), 0) AS tool_count, \
                c.synced_at, c.last_error, \
                (SELECT count(*) FROM catalog_scripts cs WHERE cs.mcp_server_id = s.id AND NOT cs.is_deleted) AS script_count, \
                COALESCE((SELECT jsonb_agg(jsonb_build_object('id', cs.id, 'slug', cs.slug, 'name', cs.name, 'enabled', cs.enabled) ORDER BY cs.position ASC, cs.id ASC) FROM catalog_scripts cs WHERE cs.mcp_server_id = s.id AND NOT cs.is_deleted), '[]'::jsonb) AS scripts_summary \
         FROM catalog_mcp_servers s \
         LEFT JOIN mcp_server_capabilities c ON c.mcp_server_id = s.id \
         WHERE NOT s.is_deleted AND NOT s.is_system \
           AND ($1::text IS NULL OR strpos(lower(s.id), lower($1)) > 0 OR strpos(lower(s.slug), lower($1)) > 0 OR strpos(lower(s.name), lower($1)) > 0) \
         ORDER BY s.position ASC NULLS LAST, s.id ASC \
         LIMIT $2 OFFSET $3",
    )
    .bind(search)
    .bind(size + 1)
    .bind(offset)
    .fetch_all(pool)
    .await
    .map_err(|e| err_internal(e.to_string()))?;

    let has_next = rows.len() > usize::try_from(size).unwrap_or(20);
    let items: Vec<Value> = rows
        .into_iter()
        .take(usize::try_from(size).unwrap_or(20))
        .map(|r| {
            json!({
                "id": r.get::<String, _>("id"),
                "slug": r.get::<String, _>("slug"),
                "name": r.get::<String, _>("name"),
                "icon": r.get::<String, _>("icon"),
                "enabled": r.get::<bool, _>("enabled"),
                "position": r.get::<Option<i64>, _>("position"),
                "isSystem": r.get::<bool, _>("is_system"),
                "transportType": r.get::<String, _>("transport_type"),
                "transportConfig": r.get::<Value, _>("transport_config"),
                "healthEnabled": r.get::<bool, _>("health_enabled"),
                "healthMode": r.get::<String, _>("health_mode"),
                "healthToolName": r.get::<Option<String>, _>("health_tool_name"),
                "healthToolArgs": r.get::<Option<Value>, _>("health_tool_args"),
                "hasCredentials": r.get::<bool, _>("has_credentials"),
                "derivedTags": r.get::<Vec<String>, _>("derived_tags"),
                "derivedHooks": r.get::<Vec<String>, _>("derived_hooks"),
                "toolCount": r.get::<i32, _>("tool_count"),
                "syncedAt": r.get::<Option<DateTime<Utc>>, _>("synced_at"),
                "lastError": r.get::<Option<String>, _>("last_error"),
                "scriptCount": r.get::<i64, _>("script_count"),
                "scriptsSummary": r.get::<Value, _>("scripts_summary"),
            })
        })
        .collect();

    Ok(json!({
        "items": items,
        "page": page,
        "pageSize": size,
        "total": total,
        "hasNext": has_next,
        "revision": revision,
    }))
}

/// HTTP handler for listing MCP servers.
async fn list_servers(State(state): State<AppState>, Query(p): Query<ListParams>) -> Response {
    to_resp(query_servers_list(&state, &p).await)
}

/// Fetches full detail for one MCP server (capabilities, tools, scripts, bound endpoints).
pub(crate) async fn query_server_detail(state: &AppState, id: &str) -> Result<Value, ApiError> {
    let Some(pool) = state.db_pool.as_ref() else {
        return Err(err_unavailable("PostgreSQL is not configured"));
    };
    let id = id.trim();
    if id.is_empty() {
        return Err(err_bad_request("Missing 'id' parameter"));
    }

    let row = sqlx::query(
        "SELECT s.id, s.slug, s.name, s.icon, s.enabled, s.position, s.is_system, \
                s.transport_type, s.transport_config, s.health_enabled, s.health_mode, \
                s.health_tool_name, s.health_tool_args, \
                s.encrypted_credentials, \
                s.encrypted_credentials IS NOT NULL AS has_credentials, \
                s.derived_tags, s.derived_hooks, \
                c.tools_json, c.resources_json, c.prompts_json, c.protocol_version, c.server_info, c.synced_at, c.last_error \
         FROM catalog_mcp_servers s \
         LEFT JOIN mcp_server_capabilities c ON c.mcp_server_id = s.id \
         WHERE s.id = $1 AND NOT s.is_deleted",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(|e| err_internal(e.to_string()))?
    .ok_or_else(|| err_not_found("MCP server not found"))?;

    let decrypted_credentials: Value = match row.get::<Option<Vec<u8>>, _>("encrypted_credentials")
    {
        Some(blob) => CatalogSecrets::from_env()
            .ok()
            .and_then(|secrets| secrets.open_provider(id, Some(blob)).ok())
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .unwrap_or(Value::Null),
        None => Value::Null,
    };

    let scripts = load_mcp_owner_scripts(pool, "mcp_server_id", id).await?;

    let revision: i64 = sqlx::query_scalar("SELECT revision FROM catalog_state WHERE singleton")
        .fetch_one(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?;

    Ok(json!({
        "revision": revision,
        "item": {
            "id": row.get::<String, _>("id"),
            "slug": row.get::<String, _>("slug"),
            "name": row.get::<String, _>("name"),
            "icon": row.get::<String, _>("icon"),
            "enabled": row.get::<bool, _>("enabled"),
            "position": row.get::<Option<i64>, _>("position"),
            "isSystem": row.get::<bool, _>("is_system"),
            "transportType": row.get::<String, _>("transport_type"),
            "transportConfig": row.get::<Value, _>("transport_config"),
            "healthEnabled": row.get::<bool, _>("health_enabled"),
            "healthMode": row.get::<String, _>("health_mode"),
            "healthToolName": row.get::<Option<String>, _>("health_tool_name"),
            "healthToolArgs": row.get::<Option<Value>, _>("health_tool_args"),
            "hasCredentials": row.get::<bool, _>("has_credentials"),
            "credentials": decrypted_credentials,
            "derivedTags": row.get::<Vec<String>, _>("derived_tags"),
            "derivedHooks": row.get::<Vec<String>, _>("derived_hooks"),
            "tools": row.get::<Option<Value>, _>("tools_json").unwrap_or_else(|| json!([])),
            "resources": row.get::<Option<Value>, _>("resources_json").unwrap_or_else(|| json!([])),
            "prompts": row.get::<Option<Value>, _>("prompts_json").unwrap_or_else(|| json!([])),
            "protocolVersion": row.get::<Option<String>, _>("protocol_version"),
            "serverInfo": row.get::<Option<Value>, _>("server_info"),
            "syncedAt": row.get::<Option<DateTime<Utc>>, _>("synced_at"),
            "lastError": row.get::<Option<String>, _>("last_error"),
            "scripts": scripts,
        }
    }))
}

/// HTTP handler for fetching MCP server details.
async fn detail_server(State(state): State<AppState>, Query(p): Query<ListParams>) -> Response {
    let Some(id) = p.id.as_deref() else {
        return err_bad_request("Missing 'id' parameter").into_response();
    };
    to_resp(query_server_detail(&state, id).await)
}

/// Creates a new MCP server.
pub(crate) async fn create_server_value(
    state: &AppState,
    input: ServerWriteInput,
) -> Result<Value, ApiError> {
    let Some(pool) = state.db_pool.as_ref() else {
        return Err(err_unavailable("PostgreSQL is not configured"));
    };
    if input.transport_type == "builtin" {
        return Err(err_bad_request("Cannot manually create builtin MCP server"));
    }
    let scripts = input.scripts.unwrap_or_default();
    let compiled = state
        .engine
        .compile_chain(&scripts, ScriptScope::McpServer)
        .map_err(|e| err_bad_request(e.to_string()))?;
    let id = generate_random(EntityKind::McpServer).map_err(|e| err_internal(e.to_string()))?;
    let secrets = CatalogSecrets::from_env().map_err(|e| err_internal(e.to_string()))?;
    let enc_creds = if let Some(creds) = input.credentials {
        let s = serde_json::to_string(&creds).map_err(|e| err_bad_request(e.to_string()))?;
        secrets
            .seal_provider(&id, &s)
            .map_err(|e| err_internal(e.to_string()))?
    } else {
        None
    };

    let mut tx = pool
        .begin()
        .await
        .map_err(|e| err_internal(e.to_string()))?;
    let pos: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(position), -1) + 1 FROM catalog_mcp_servers WHERE NOT is_deleted",
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| err_internal(e.to_string()))?;

    sqlx::query(
        "INSERT INTO catalog_mcp_servers \
         (id, slug, position, name, icon, enabled, is_system, transport_type, transport_config, encrypted_credentials, health_enabled, health_mode, health_tool_name, health_tool_args, derived_tags, derived_meta, derived_hooks) \
         VALUES ($1, $2, $3, $4, $5, $6, FALSE, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16)",
    )
    .bind(&id)
    .bind(input.slug.trim())
    .bind(pos)
    .bind(input.name.trim())
    .bind(input.icon.trim())
    .bind(input.enabled)
    .bind(&input.transport_type)
    .bind(&input.transport_config)
    .bind(enc_creds)
    .bind(input.health_enabled)
    .bind(&input.health_mode)
    .bind(input.health_tool_name.as_deref().map(str::trim).filter(|s| !s.is_empty()))
    .bind(&input.health_tool_args)
    .bind(&compiled.tags)
    .bind(Value::Object(compiled.meta))
    .bind(&compiled.hooks)
    .execute(&mut *tx)
    .await
    .map_err(|e| err_bad_request(e.to_string()))?;

    replace_scripts(
        &mut tx,
        &state.engine,
        ScriptScope::McpServer,
        "mcp_server",
        "mcp_server_id",
        &id,
        &scripts,
    )
    .await
    .map_err(|e| err_internal(e.to_string()))?;
    let revision = bump_revision(&mut tx)
        .await
        .map_err(|e| err_internal(e.to_string()))?;
    tx.commit().await.map_err(|e| err_internal(e.to_string()))?;

    notify_catalog_changed(state, revision).await;
    Ok(json!({ "id": id, "revision": revision }))
}

/// HTTP handler for creating an MCP server.
async fn create_server(
    State(state): State<AppState>,
    Json(input): Json<ServerWriteInput>,
) -> Response {
    to_resp(create_server_value(&state, input).await)
}

/// Updates an existing MCP server (preserving system protection for `msv_00000000`).
#[allow(clippy::too_many_lines)]
pub(crate) async fn update_server_value(
    state: &AppState,
    input: ServerWriteInput,
) -> Result<Value, ApiError> {
    let Some(pool) = state.db_pool.as_ref() else {
        return Err(err_unavailable("PostgreSQL is not configured"));
    };
    let Some(id) = input.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
        return Err(err_bad_request("Missing 'id'"));
    };
    let id = id.to_string();

    let compiled = match input.scripts.as_deref() {
        Some(scripts) => Some(
            state
                .engine
                .compile_chain(scripts, ScriptScope::McpServer)
                .map_err(|e| err_bad_request(e.to_string()))?,
        ),
        None => None,
    };
    let is_system: bool = sqlx::query_scalar(
        "SELECT is_system FROM catalog_mcp_servers WHERE id = $1 AND NOT is_deleted",
    )
    .bind(&id)
    .fetch_optional(pool)
    .await
    .map_err(|e| err_internal(e.to_string()))?
    .ok_or_else(|| err_not_found("MCP server not found"))?;
    if is_system {
        return Err(err_bad_request(
            "Built-in Linguist Admin MCP is managed via MCP Endpoints & Admin Settings",
        ));
    }

    let secrets = CatalogSecrets::from_env().map_err(|e| err_internal(e.to_string()))?;
    let enc_creds = if let Some(creds) = input.credentials {
        let s = serde_json::to_string(&creds).map_err(|e| err_bad_request(e.to_string()))?;
        Some(
            secrets
                .seal_provider(&id, &s)
                .map_err(|e| err_internal(e.to_string()))?,
        )
    } else {
        None
    };

    let mut tx = pool
        .begin()
        .await
        .map_err(|e| err_internal(e.to_string()))?;
    if is_system {
        if let Some(ref c) = compiled {
            sqlx::query(
                "UPDATE catalog_mcp_servers SET name = $2, icon = $3, enabled = $4, \
                 health_enabled = $5, health_mode = $6, health_tool_name = $7, health_tool_args = $8, \
                 derived_tags = $9, derived_meta = $10, derived_hooks = $11, updated_at = NOW() \
                 WHERE id = $1",
            )
            .bind(&id)
            .bind(input.name.trim())
            .bind(input.icon.trim())
            .bind(input.enabled)
            .bind(input.health_enabled)
            .bind(&input.health_mode)
            .bind(input.health_tool_name.as_deref().map(str::trim).filter(|s| !s.is_empty()))
            .bind(&input.health_tool_args)
            .bind(&c.tags)
            .bind(Value::Object(c.meta.clone()))
            .bind(&c.hooks)
            .execute(&mut *tx)
            .await
            .map_err(|e| err_bad_request(e.to_string()))?;
        } else {
            sqlx::query(
                "UPDATE catalog_mcp_servers SET name = $2, icon = $3, enabled = $4, \
                 health_enabled = $5, health_mode = $6, health_tool_name = $7, health_tool_args = $8, updated_at = NOW() \
                 WHERE id = $1",
            )
            .bind(&id)
            .bind(input.name.trim())
            .bind(input.icon.trim())
            .bind(input.enabled)
            .bind(input.health_enabled)
            .bind(&input.health_mode)
            .bind(input.health_tool_name.as_deref().map(str::trim).filter(|s| !s.is_empty()))
            .bind(&input.health_tool_args)
            .execute(&mut *tx)
            .await
            .map_err(|e| err_bad_request(e.to_string()))?;
        }
    } else {
        if let Some(ref c) = compiled {
            sqlx::query(
                "UPDATE catalog_mcp_servers SET slug = $2, name = $3, icon = $4, enabled = $5, \
                 transport_type = $6, transport_config = $7, health_enabled = $8, health_mode = $9, \
                 health_tool_name = $10, health_tool_args = $11, \
                 derived_tags = $12, derived_meta = $13, derived_hooks = $14, updated_at = NOW() \
                 WHERE id = $1",
            )
            .bind(&id)
            .bind(input.slug.trim())
            .bind(input.name.trim())
            .bind(input.icon.trim())
            .bind(input.enabled)
            .bind(&input.transport_type)
            .bind(&input.transport_config)
            .bind(input.health_enabled)
            .bind(&input.health_mode)
            .bind(input.health_tool_name.as_deref().map(str::trim).filter(|s| !s.is_empty()))
            .bind(&input.health_tool_args)
            .bind(&c.tags)
            .bind(Value::Object(c.meta.clone()))
            .bind(&c.hooks)
            .execute(&mut *tx)
            .await
            .map_err(|e| err_bad_request(e.to_string()))?;
        } else {
            sqlx::query(
                "UPDATE catalog_mcp_servers SET slug = $2, name = $3, icon = $4, enabled = $5, \
                 transport_type = $6, transport_config = $7, health_enabled = $8, health_mode = $9, \
                 health_tool_name = $10, health_tool_args = $11, updated_at = NOW() \
                 WHERE id = $1",
            )
            .bind(&id)
            .bind(input.slug.trim())
            .bind(input.name.trim())
            .bind(input.icon.trim())
            .bind(input.enabled)
            .bind(&input.transport_type)
            .bind(&input.transport_config)
            .bind(input.health_enabled)
            .bind(&input.health_mode)
            .bind(input.health_tool_name.as_deref().map(str::trim).filter(|s| !s.is_empty()))
            .bind(&input.health_tool_args)
            .execute(&mut *tx)
            .await
            .map_err(|e| err_bad_request(e.to_string()))?;
        }

        if input.clear_credentials {
            sqlx::query(
                "UPDATE catalog_mcp_servers SET encrypted_credentials = NULL WHERE id = $1",
            )
            .bind(&id)
            .execute(&mut *tx)
            .await
            .map_err(|e| err_internal(e.to_string()))?;
        } else if let Some(creds_opt) = enc_creds {
            sqlx::query("UPDATE catalog_mcp_servers SET encrypted_credentials = $2 WHERE id = $1")
                .bind(&id)
                .bind(creds_opt)
                .execute(&mut *tx)
                .await
                .map_err(|e| err_internal(e.to_string()))?;
        }
    }

    if let Some(scripts) = input.scripts.as_deref() {
        replace_scripts(
            &mut tx,
            &state.engine,
            ScriptScope::McpServer,
            "mcp_server",
            "mcp_server_id",
            &id,
            scripts,
        )
        .await
        .map_err(|e| err_internal(e.to_string()))?;
    }
    let revision = bump_revision(&mut tx)
        .await
        .map_err(|e| err_internal(e.to_string()))?;
    tx.commit().await.map_err(|e| err_internal(e.to_string()))?;

    notify_catalog_changed(state, revision).await;
    Ok(json!({ "id": id, "revision": revision }))
}

/// HTTP handler for updating an MCP server.
async fn update_server(
    State(state): State<AppState>,
    Json(input): Json<ServerWriteInput>,
) -> Response {
    to_resp(update_server_value(&state, input).await)
}

/// Soft-deletes a non-system MCP server.
pub(crate) async fn delete_server_value(state: &AppState, id: &str) -> Result<Value, ApiError> {
    let Some(pool) = state.db_pool.as_ref() else {
        return Err(err_unavailable("PostgreSQL is not configured"));
    };
    let id = id.trim();
    if id.is_empty() {
        return Err(err_bad_request("Missing 'id'"));
    }
    let is_system: bool = sqlx::query_scalar(
        "SELECT is_system FROM catalog_mcp_servers WHERE id = $1 AND NOT is_deleted",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(|e| err_internal(e.to_string()))?
    .ok_or_else(|| err_not_found("MCP server not found"))?;
    if is_system {
        return Err(err_bad_request(
            "System built-in Linguist Admin MCP cannot be deleted",
        ));
    }
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| err_internal(e.to_string()))?;
    sqlx::query("DELETE FROM catalog_mcp_endpoint_bindings WHERE mcp_server_id = $1 OR fallback_server_id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|e| err_internal(e.to_string()))?;
    sqlx::query(
        "UPDATE catalog_mcp_servers SET is_deleted = TRUE, deleted_at = NOW(), position = NULL, updated_at = NOW() WHERE id = $1",
    )
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(|e| err_internal(e.to_string()))?;
    let revision = bump_revision(&mut tx)
        .await
        .map_err(|e| err_internal(e.to_string()))?;
    tx.commit().await.map_err(|e| err_internal(e.to_string()))?;
    notify_catalog_changed(state, revision).await;
    Ok(json!({ "ok": true, "revision": revision }))
}

/// HTTP handler for soft-deleting an MCP server.
async fn delete_server(State(state): State<AppState>, Query(p): Query<ListParams>) -> Response {
    let Some(id) = p.id.as_deref() else {
        return err_bad_request("Missing 'id'").into_response();
    };
    to_resp(delete_server_value(&state, id).await)
}

/// Tests connectivity to an MCP server and syncs its discovered tools into `mcp_server_capabilities`.
pub(crate) async fn test_server_value(state: &AppState, id: &str) -> Result<Value, ApiError> {
    let Some(pool) = state.db_pool.as_ref() else {
        return Err(err_unavailable("PostgreSQL is not configured"));
    };
    let catalog = state.catalog.load_full();
    let Some(server) = catalog.find_mcp_server(id).cloned() else {
        return Err(err_not_found("MCP server not found in active catalog"));
    };

    let req = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} });
    match Box::pin(probe_server_with_hooks(
        state,
        &server,
        req,
        "tools/list",
        15_000,
    ))
    .await
    {
        Ok(up) => {
            let tools = up
                .body
                .pointer("/result/tools")
                .cloned()
                .unwrap_or_else(|| json!([]));
            let count = tools.as_array().map_or(0, Vec::len);
            let _ = sqlx::query(
                "INSERT INTO mcp_server_capabilities (mcp_server_id, protocol_version, tools_json, synced_at, last_error) \
                 VALUES ($1, $2, $3, NOW(), NULL) \
                 ON CONFLICT (mcp_server_id) DO UPDATE SET \
                 protocol_version = COALESCE(EXCLUDED.protocol_version, mcp_server_capabilities.protocol_version), \
                 tools_json = EXCLUDED.tools_json, synced_at = NOW(), last_error = NULL",
            )
            .bind(id)
            .bind(&up.protocol_version)
            .bind(&tools)
            .execute(pool)
            .await;

            Ok(json!({
                "ok": true,
                "protocolVersion": up.protocol_version,
                "latencyMs": up.first_byte_ms,
                "toolCount": count,
                "tools": tools,
            }))
        }
        Err(err) => {
            let msg = format!("{err:#}");
            let _ = sqlx::query(
                "INSERT INTO mcp_server_capabilities (mcp_server_id, synced_at, last_error) \
                 VALUES ($1, NOW(), $2) \
                 ON CONFLICT (mcp_server_id) DO UPDATE SET synced_at = NOW(), last_error = EXCLUDED.last_error",
            )
            .bind(id)
            .bind(&msg)
            .execute(pool)
            .await;
            Err(ApiError::with_message(
                StatusCode::BAD_GATEWAY,
                "mcp_probe_failed",
                msg,
            ))
        }
    }
}

/// HTTP handler for testing an MCP server and syncing tools.
async fn test_server(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match test_server_value(&state, &id).await {
        Ok(val) => Json(val).into_response(),
        Err(err) if err.code == "mcp_probe_failed" => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "ok": false, "error": err.message.unwrap_or_default() })),
        )
            .into_response(),
        Err(err) => err.into_response(),
    }
}

/// Lists MCP endpoints with binding summaries.
pub(crate) async fn query_endpoints_list(
    state: &AppState,
    p: &ListParams,
) -> Result<Value, ApiError> {
    let Some(pool) = state.db_pool.as_ref() else {
        return Err(err_unavailable("PostgreSQL is not configured"));
    };
    let page = p.page.unwrap_or(1).max(1);
    let size = p.page_size.unwrap_or(20).clamp(1, 100);
    let offset = (page - 1) * size;
    let search = p.q.as_deref().map(str::trim).filter(|s| !s.is_empty());

    let revision: i64 = sqlx::query_scalar("SELECT revision FROM catalog_state WHERE singleton")
        .fetch_one(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?;
    let total: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM catalog_mcp_endpoints WHERE NOT is_deleted \
         AND ($1::text IS NULL OR strpos(lower(id), lower($1)) > 0 OR strpos(lower(slug), lower($1)) > 0 OR strpos(lower(name), lower($1)) > 0)",
    )
    .bind(search)
    .fetch_one(pool)
    .await
    .map_err(|e| err_internal(e.to_string()))?;

    let rows = sqlx::query(
        "SELECT e.id, e.slug, e.name, e.icon, e.enabled, e.is_system, e.position, e.allow_query_token, \
                e.derived_tags, e.derived_hooks, \
                (SELECT count(*) FROM catalog_mcp_endpoint_bindings b WHERE b.endpoint_id = e.id) AS binding_count, \
                (SELECT count(*) FROM catalog_scripts cs WHERE cs.mcp_endpoint_id = e.id AND NOT cs.is_deleted) AS script_count, \
                COALESCE((SELECT jsonb_agg(jsonb_build_object('id', cs.id, 'slug', cs.slug, 'name', cs.name, 'enabled', cs.enabled) ORDER BY cs.position ASC, cs.id ASC) FROM catalog_scripts cs WHERE cs.mcp_endpoint_id = e.id AND NOT cs.is_deleted), '[]'::jsonb) AS scripts_summary \
         FROM catalog_mcp_endpoints e \
         WHERE NOT e.is_deleted \
           AND ($1::text IS NULL OR strpos(lower(e.id), lower($1)) > 0 OR strpos(lower(e.slug), lower($1)) > 0 OR strpos(lower(e.name), lower($1)) > 0) \
         ORDER BY e.is_system DESC, e.position ASC NULLS LAST, e.id ASC \
         LIMIT $2 OFFSET $3",
    )
    .bind(search)
    .bind(size + 1)
    .bind(offset)
    .fetch_all(pool)
    .await
    .map_err(|e| err_internal(e.to_string()))?;

    let catalog = state.catalog.load_full();
    let has_next = rows.len() > usize::try_from(size).unwrap_or(20);
    let items: Vec<Value> = rows
        .into_iter()
        .take(usize::try_from(size).unwrap_or(20))
        .map(|r| {
            let id = r.get::<String, _>("id");
            let slug = r.get::<String, _>("slug");
            let is_system = r.get::<bool, _>("is_system");
            let legacy_binding_count = r.get::<i64, _>("binding_count");
            let mut matched_route_ids = std::collections::BTreeSet::new();
            let mut route_binding_count = 0i64;
            if !is_system {
                for route in catalog.mcp_routes.iter().filter(|rt| rt.enabled) {
                    for b in &route.compiled.mcp_bindings {
                        if b.enabled
                            && b.endpoints
                                .iter()
                                .any(|t| t == "*" || t == &id || t == &slug)
                        {
                            matched_route_ids.insert(route.id.as_str());
                            route_binding_count += 1;
                        }
                    }
                }
            }
            let effective_binding_count = if is_system {
                0
            } else if route_binding_count > 0 {
                route_binding_count
            } else {
                legacy_binding_count
            };
            json!({
                "id": id,
                "slug": slug,
                "name": r.get::<String, _>("name"),
                "icon": r.get::<String, _>("icon"),
                "enabled": r.get::<bool, _>("enabled"),
                "isSystem": is_system,
                "position": r.get::<Option<i64>, _>("position"),
                "allowQueryToken": r.get::<bool, _>("allow_query_token"),
                "derivedTags": if is_system { Vec::<String>::new() } else { r.get::<Vec<String>, _>("derived_tags") },
                "derivedHooks": if is_system { Vec::<String>::new() } else { r.get::<Vec<String>, _>("derived_hooks") },
                "bindingCount": effective_binding_count,
                "routeCount": matched_route_ids.len(),
                "scriptCount": if is_system { 0 } else { r.get::<i64, _>("script_count") },
                "scriptsSummary": if is_system { json!([]) } else { r.get::<Value, _>("scripts_summary") },
            })
        })
        .collect();

    Ok(json!({
        "items": items,
        "page": page,
        "pageSize": size,
        "total": total,
        "hasNext": has_next,
        "revision": revision,
    }))
}

/// HTTP handler for listing MCP endpoints.
async fn list_endpoints(State(state): State<AppState>, Query(p): Query<ListParams>) -> Response {
    to_resp(query_endpoints_list(&state, &p).await)
}

/// Fetches full detail for one MCP endpoint (API key, bindings, scripts).
pub(crate) async fn query_endpoint_detail(state: &AppState, id: &str) -> Result<Value, ApiError> {
    let Some(pool) = state.db_pool.as_ref() else {
        return Err(err_unavailable("PostgreSQL is not configured"));
    };
    let id = id.trim();
    if id.is_empty() {
        return Err(err_bad_request("Missing 'id'"));
    }

    let row = sqlx::query(
        "SELECT id, slug, name, icon, enabled, is_system, position, api_key, previous_api_key_expires_at, allow_query_token, derived_tags, derived_hooks \
         FROM catalog_mcp_endpoints WHERE id = $1 AND NOT is_deleted",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(|e| err_internal(e.to_string()))?
    .ok_or_else(|| err_not_found("MCP endpoint not found"))?;
    let is_system = row.get::<bool, _>("is_system");

    let bindings = sqlx::query(
        "SELECT b.id, b.mcp_server_id, s.slug AS server_slug, s.name AS server_name, s.icon AS server_icon, s.transport_type, \
                b.fallback_server_id, b.position, b.enabled, b.namespace_prefix, b.allow_tools, b.deny_tools, b.read_only_only \
         FROM catalog_mcp_endpoint_bindings b \
         JOIN catalog_mcp_servers s ON s.id = b.mcp_server_id \
         WHERE b.endpoint_id = $1 ORDER BY b.position ASC",
    )
    .bind(id)
    .fetch_all(pool)
    .await
    .map_err(|e| err_internal(e.to_string()))?
    .into_iter()
    .map(|b| {
        json!({
            "id": b.get::<String, _>("id"),
            "mcpServerId": b.get::<String, _>("mcp_server_id"),
            "serverSlug": b.get::<String, _>("server_slug"),
            "serverName": b.get::<String, _>("server_name"),
            "serverIcon": b.get::<String, _>("server_icon"),
            "transportType": b.get::<String, _>("transport_type"),
            "fallbackServerId": b.get::<Option<String>, _>("fallback_server_id"),
            "position": b.get::<i64, _>("position"),
            "enabled": b.get::<bool, _>("enabled"),
            "namespacePrefix": b.get::<String, _>("namespace_prefix"),
            "allowTools": b.get::<Option<Vec<String>>, _>("allow_tools"),
            "denyTools": b.get::<Vec<String>, _>("deny_tools"),
            "readOnlyOnly": b.get::<bool, _>("read_only_only"),
        })
    })
    .collect::<Vec<_>>();

    let scripts = load_mcp_owner_scripts(pool, "mcp_endpoint_id", id).await?;

    let revision: i64 = sqlx::query_scalar("SELECT revision FROM catalog_state WHERE singleton")
        .fetch_one(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?;

    Ok(json!({
        "revision": revision,
        "item": {
            "id": row.get::<String, _>("id"),
            "slug": row.get::<String, _>("slug"),
            "name": row.get::<String, _>("name"),
            "icon": row.get::<String, _>("icon"),
            "enabled": row.get::<bool, _>("enabled"),
            "isSystem": is_system,
            "position": row.get::<Option<i64>, _>("position"),
            "apiKey": row.get::<Option<String>, _>("api_key").unwrap_or_default(),
            "previousApiKeyExpiresAt": row.get::<Option<DateTime<Utc>>, _>("previous_api_key_expires_at"),
            "allowQueryToken": row.get::<bool, _>("allow_query_token"),
            "derivedTags": if is_system { Vec::<String>::new() } else { row.get::<Vec<String>, _>("derived_tags") },
            "derivedHooks": if is_system { Vec::<String>::new() } else { row.get::<Vec<String>, _>("derived_hooks") },
            "bindings": if is_system { Vec::new() } else { bindings },
            "scripts": if is_system { Vec::new() } else { scripts },
        }
    }))
}

/// HTTP handler for fetching MCP endpoint details.
async fn detail_endpoint(State(state): State<AppState>, Query(p): Query<ListParams>) -> Response {
    let Some(id) = p.id.as_deref() else {
        return err_bad_request("Missing 'id'").into_response();
    };
    to_resp(query_endpoint_detail(&state, id).await)
}

/// Creates a new MCP endpoint with generated API key and forwarding bindings.
pub(crate) async fn create_endpoint_value(
    state: &AppState,
    input: EndpointWriteInput,
) -> Result<Value, ApiError> {
    let Some(pool) = state.db_pool.as_ref() else {
        return Err(err_unavailable("PostgreSQL is not configured"));
    };
    let scripts = input.scripts.unwrap_or_default();
    let compiled = state
        .engine
        .compile_chain(&scripts, ScriptScope::McpEndpoint)
        .map_err(|e| err_bad_request(e.to_string()))?;
    let id = generate_random(EntityKind::McpEndpoint).map_err(|e| err_internal(e.to_string()))?;
    let api_key = match input
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(k) => k.to_string(),
        None => generate_mcp_api_key().map_err(|e| err_internal(e.to_string()))?,
    };

    let mut tx = pool
        .begin()
        .await
        .map_err(|e| err_internal(e.to_string()))?;
    let pos: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(position), -1) + 1 FROM catalog_mcp_endpoints WHERE NOT is_deleted",
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| err_internal(e.to_string()))?;

    sqlx::query(
        "INSERT INTO catalog_mcp_endpoints \
         (id, slug, position, name, icon, enabled, api_key, allow_query_token, derived_tags, derived_meta, derived_hooks) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
    )
    .bind(&id)
    .bind(input.slug.trim())
    .bind(pos)
    .bind(input.name.trim())
    .bind(input.icon.trim())
    .bind(input.enabled)
    .bind(&api_key)
    .bind(input.allow_query_token)
    .bind(&compiled.tags)
    .bind(Value::Object(compiled.meta))
    .bind(&compiled.hooks)
    .execute(&mut *tx)
    .await
    .map_err(|e| err_bad_request(e.to_string()))?;

    if let Some(ref bindings) = input.bindings {
        replace_bindings(&mut tx, &id, bindings)
            .await
            .map_err(|e| err_bad_request(e.to_string()))?;
    }
    replace_scripts(
        &mut tx,
        &state.engine,
        ScriptScope::McpEndpoint,
        "mcp_endpoint",
        "mcp_endpoint_id",
        &id,
        &scripts,
    )
    .await
    .map_err(|e| err_internal(e.to_string()))?;
    let revision = bump_revision(&mut tx)
        .await
        .map_err(|e| err_internal(e.to_string()))?;
    tx.commit().await.map_err(|e| err_internal(e.to_string()))?;

    notify_catalog_changed(state, revision).await;
    Ok(json!({ "id": id, "apiKey": api_key, "revision": revision }))
}

/// HTTP handler for creating an MCP endpoint.
async fn create_endpoint(
    State(state): State<AppState>,
    Json(input): Json<EndpointWriteInput>,
) -> Response {
    to_resp(create_endpoint_value(&state, input).await)
}

/// Updates an MCP endpoint, its bindings, and scripts.
#[allow(clippy::too_many_lines)]
pub(crate) async fn update_endpoint_value(
    state: &AppState,
    input: EndpointWriteInput,
) -> Result<Value, ApiError> {
    let Some(pool) = state.db_pool.as_ref() else {
        return Err(err_unavailable("PostgreSQL is not configured"));
    };
    let Some(id) = input.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
        return Err(err_bad_request("Missing 'id'"));
    };
    let id = id.to_string();

    let existing = sqlx::query_as::<_, (bool, String)>(
        "SELECT is_system, slug FROM catalog_mcp_endpoints WHERE id = $1 AND NOT is_deleted",
    )
    .bind(&id)
    .fetch_optional(pool)
    .await
    .map_err(|e| err_internal(e.to_string()))?
    .ok_or_else(|| err_not_found("MCP endpoint not found"))?;
    let (is_system, current_slug) = existing;

    if is_system {
        if input.scripts.as_ref().is_some_and(|s| !s.is_empty()) {
            return Err(err_bad_request(
                "Built-in Linguist Admin MCP endpoint does not support scripts",
            ));
        }
        let req_slug = input.slug.trim();
        if !req_slug.is_empty() && req_slug != current_slug {
            return Err(err_bad_request(
                "Built-in Linguist Admin MCP endpoint slug cannot be changed",
            ));
        }
    }

    let compiled = if is_system {
        None
    } else {
        match input.scripts.as_deref() {
            Some(scripts) => Some(
                state
                    .engine
                    .compile_chain(scripts, ScriptScope::McpEndpoint)
                    .map_err(|e| err_bad_request(e.to_string()))?,
            ),
            None => None,
        }
    };
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| err_internal(e.to_string()))?;
    let updated = if is_system {
        sqlx::query(
            "UPDATE catalog_mcp_endpoints SET name = $2, icon = $3, enabled = $4, \
             allow_query_token = $5, derived_tags = '{}'::text[], derived_meta = '{}'::jsonb, derived_hooks = '{}'::text[], updated_at = NOW() \
             WHERE id = $1 AND NOT is_deleted",
        )
        .bind(&id)
        .bind(input.name.trim())
        .bind(input.icon.trim())
        .bind(input.enabled)
        .bind(input.allow_query_token)
        .execute(&mut *tx)
        .await
        .map_err(|e| err_bad_request(e.to_string()))?
    } else if let Some(ref c) = compiled {
        sqlx::query(
            "UPDATE catalog_mcp_endpoints SET slug = $2, name = $3, icon = $4, enabled = $5, \
             allow_query_token = $6, derived_tags = $7, derived_meta = $8, derived_hooks = $9, updated_at = NOW() \
             WHERE id = $1 AND NOT is_deleted",
        )
        .bind(&id)
        .bind(input.slug.trim())
        .bind(input.name.trim())
        .bind(input.icon.trim())
        .bind(input.enabled)
        .bind(input.allow_query_token)
        .bind(&c.tags)
        .bind(Value::Object(c.meta.clone()))
        .bind(&c.hooks)
        .execute(&mut *tx)
        .await
        .map_err(|e| err_bad_request(e.to_string()))?
    } else {
        sqlx::query(
            "UPDATE catalog_mcp_endpoints SET slug = $2, name = $3, icon = $4, enabled = $5, \
             allow_query_token = $6, updated_at = NOW() \
             WHERE id = $1 AND NOT is_deleted",
        )
        .bind(&id)
        .bind(input.slug.trim())
        .bind(input.name.trim())
        .bind(input.icon.trim())
        .bind(input.enabled)
        .bind(input.allow_query_token)
        .execute(&mut *tx)
        .await
        .map_err(|e| err_bad_request(e.to_string()))?
    };
    if updated.rows_affected() == 0 {
        return Err(err_not_found("MCP endpoint not found"));
    }

    if let Some(new_key) = input
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        sqlx::query("UPDATE catalog_mcp_endpoints SET api_key = $2 WHERE id = $1")
            .bind(&id)
            .bind(new_key)
            .execute(&mut *tx)
            .await
            .map_err(|e| err_internal(e.to_string()))?;
    }

    if !is_system {
        if let Some(ref bindings) = input.bindings {
            replace_bindings(&mut tx, &id, bindings)
                .await
                .map_err(|e| err_bad_request(e.to_string()))?;
        }
        if let Some(scripts) = input.scripts.as_deref() {
            replace_scripts(
                &mut tx,
                &state.engine,
                ScriptScope::McpEndpoint,
                "mcp_endpoint",
                "mcp_endpoint_id",
                &id,
                scripts,
            )
            .await
            .map_err(|e| err_internal(e.to_string()))?;
        }
    }
    let revision = bump_revision(&mut tx)
        .await
        .map_err(|e| err_internal(e.to_string()))?;
    tx.commit().await.map_err(|e| err_internal(e.to_string()))?;

    notify_catalog_changed(state, revision).await;
    Ok(json!({ "id": id, "revision": revision }))
}

/// HTTP handler for updating an MCP endpoint.
async fn update_endpoint(
    State(state): State<AppState>,
    Json(input): Json<EndpointWriteInput>,
) -> Response {
    to_resp(update_endpoint_value(&state, input).await)
}

/// Soft-deletes an MCP endpoint.
pub(crate) async fn delete_endpoint_value(state: &AppState, id: &str) -> Result<Value, ApiError> {
    let Some(pool) = state.db_pool.as_ref() else {
        return Err(err_unavailable("PostgreSQL is not configured"));
    };
    let id = id.trim();
    if id.is_empty() {
        return Err(err_bad_request("Missing 'id'"));
    }
    let is_system: bool = sqlx::query_scalar(
        "SELECT is_system FROM catalog_mcp_endpoints WHERE id = $1 AND NOT is_deleted",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(|e| err_internal(e.to_string()))?
    .ok_or_else(|| err_not_found("MCP endpoint not found"))?;
    if is_system {
        return Err(err_bad_request(
            "Built-in Linguist Admin MCP endpoint cannot be deleted",
        ));
    }
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| err_internal(e.to_string()))?;
    sqlx::query("DELETE FROM catalog_mcp_endpoint_bindings WHERE endpoint_id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(|e| err_internal(e.to_string()))?;
    sqlx::query(
        "UPDATE catalog_mcp_endpoints SET is_deleted = TRUE, deleted_at = NOW(), position = NULL, updated_at = NOW() WHERE id = $1",
    )
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(|e| err_internal(e.to_string()))?;
    let revision = bump_revision(&mut tx)
        .await
        .map_err(|e| err_internal(e.to_string()))?;
    tx.commit().await.map_err(|e| err_internal(e.to_string()))?;
    notify_catalog_changed(state, revision).await;
    Ok(json!({ "ok": true, "revision": revision }))
}

/// HTTP handler for soft-deleting an MCP endpoint.
async fn delete_endpoint(State(state): State<AppState>, Query(p): Query<ListParams>) -> Response {
    let Some(id) = p.id.as_deref() else {
        return err_bad_request("Missing 'id'").into_response();
    };
    to_resp(delete_endpoint_value(&state, id).await)
}

/// Rotates an MCP endpoint's API key with a 10-minute grace window for the previous key.
pub(crate) async fn rotate_endpoint_key_value(
    state: &AppState,
    id: &str,
) -> Result<Value, ApiError> {
    let Some(pool) = state.db_pool.as_ref() else {
        return Err(err_unavailable("PostgreSQL is not configured"));
    };
    let new_key = generate_mcp_api_key().map_err(|e| err_internal(e.to_string()))?;
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| err_internal(e.to_string()))?;
    let row = sqlx::query(
        "UPDATE catalog_mcp_endpoints \
         SET previous_api_key = api_key, previous_api_key_expires_at = NOW() + interval '10 minutes', \
             api_key = $2, updated_at = NOW() \
         WHERE id = $1 AND NOT is_deleted \
         RETURNING previous_api_key_expires_at",
    )
    .bind(id)
    .bind(&new_key)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| err_internal(e.to_string()))?
    .ok_or_else(|| err_not_found("MCP endpoint not found"))?;
    let revision = bump_revision(&mut tx)
        .await
        .map_err(|e| err_internal(e.to_string()))?;
    tx.commit().await.map_err(|e| err_internal(e.to_string()))?;
    notify_catalog_changed(state, revision).await;
    Ok(json!({
        "apiKey": new_key,
        "previousApiKeyExpiresAt": row.get::<Option<DateTime<Utc>>, _>("previous_api_key_expires_at"),
        "revision": revision,
    }))
}

/// HTTP handler for rotating an MCP endpoint API key.
async fn rotate_endpoint_key(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    to_resp(rotate_endpoint_key_value(&state, &id).await)
}

/// Built-in Linguist Admin MCP sandbox & security settings DTO.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub(crate) struct McpAdminSettingsDto {
    /// Global enabled switch.
    pub enabled: bool,
    /// Allow destructive delete operations when writes are enabled.
    #[serde(default = "default_true")]
    pub allow_destructive_operations: bool,
    /// Allow Boa sandbox Code Mode (`search({code})` / `execute({code})`).
    #[serde(default = "default_true")]
    pub allow_code_mode: bool,
    /// Access level for the model catalog domain (`off`, `read`, or `write`).
    #[serde(default = "default_write_access")]
    pub model_catalog_access: String,
    /// Access level for the MCP catalog domain (`off`, `read`, or `write`).
    #[serde(default = "default_write_access")]
    pub mcp_catalog_access: String,
    /// Access level for the model telemetry domain (`off`, `read`, or `write`).
    #[serde(default = "default_write_access")]
    pub model_telemetry_access: String,
    /// Access level for the MCP telemetry domain (`off`, `read`, or `write`).
    #[serde(default = "default_write_access")]
    pub mcp_telemetry_access: String,
    /// Access level for the core monitoring domain (`off`, `read`, or `write`).
    #[serde(default = "default_write_access")]
    pub core_monitoring_access: String,
    /// Access level for the billing domain (`off`, `read`, or `write`).
    #[serde(default = "default_write_access")]
    pub billing_access: String,
    /// Allow reading plaintext provider/project API keys through the model catalog domain.
    #[serde(default)]
    pub model_secret_read: bool,
    /// Allow writing/rotating provider/project API keys through the model catalog domain.
    #[serde(default = "default_true")]
    pub model_secret_write: bool,
    /// Allow reading plaintext MCP endpoint keys and server credentials through the MCP catalog domain.
    #[serde(default)]
    pub mcp_secret_read: bool,
    /// Allow writing/rotating MCP endpoint keys and server credentials through the MCP catalog domain.
    #[serde(default = "default_true")]
    pub mcp_secret_write: bool,
    /// Max concurrency.
    pub max_concurrency: i32,
    /// CPU timeout in ms.
    pub cpu_timeout_ms: i32,
    /// Wall timeout in ms.
    pub wall_timeout_ms: i32,
    /// Memory limit in MiB.
    pub memory_limit_mb: i32,
    /// Loop iteration limit.
    pub loop_iteration_limit: i32,
    /// Max API calls per execution.
    pub max_api_calls: i32,
    /// Max output chars.
    pub max_output_chars: i32,
}

/// Default access level for a domain permission column.
fn default_write_access() -> String {
    "write".to_string()
}

/// Maps a stored domain access level to a known value, defaulting to `write`.
fn normalize_access_level(value: &str) -> &'static str {
    match value {
        "off" => "off",
        "read" => "read",
        _ => "write",
    }
}

/// Loads the singleton built-in Admin MCP settings row.
pub(crate) async fn load_admin_settings_dto(
    pool: &PgPool,
) -> Result<McpAdminSettingsDto, sqlx::Error> {
    sqlx::query_as(
        "SELECT enabled, allow_destructive_operations, allow_code_mode, \
                model_catalog_access, mcp_catalog_access, model_telemetry_access, \
                mcp_telemetry_access, core_monitoring_access, billing_access, \
                model_secret_read, model_secret_write, mcp_secret_read, mcp_secret_write, \
                max_concurrency, cpu_timeout_ms, wall_timeout_ms, memory_limit_mb, \
                loop_iteration_limit, max_api_calls, max_output_chars \
         FROM mcp_admin_settings WHERE singleton",
    )
    .fetch_one(pool)
    .await
}

/// Returns built-in Admin MCP settings and all bound downstream MCP endpoints.
async fn get_admin_settings(State(state): State<AppState>) -> Response {
    let Some(pool) = state.db_pool.as_ref() else {
        return err_unavailable("PostgreSQL is not configured").into_response();
    };
    let res: Result<Value, ApiError> = async {
        let settings = load_admin_settings_dto(pool)
            .await
            .map_err(|e| err_internal(e.to_string()))?;

        let builtin_endpoint = sqlx::query(
            "SELECT id, slug, name, icon, enabled, allow_query_token \
             FROM catalog_mcp_endpoints WHERE is_system AND NOT is_deleted LIMIT 1",
        )
        .fetch_optional(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?
        .map(|r| {
            json!({
                "id": r.get::<String, _>("id"),
                "slug": r.get::<String, _>("slug"),
                "name": r.get::<String, _>("name"),
                "icon": r.get::<String, _>("icon"),
                "enabled": r.get::<bool, _>("enabled"),
                "allowQueryToken": r.get::<bool, _>("allow_query_token"),
            })
        });

        let catalog = state.catalog.load_full();
        let mut bound_endpoints: Vec<Value> = Vec::new();
        let mut seen_ep_ids = std::collections::HashSet::new();
        for route in catalog.mcp_routes.iter().filter(|r| r.enabled) {
            for decl in &route.compiled.mcp_bindings {
                if !decl.enabled {
                    continue;
                }
                let targets_admin = decl.server == "msv_00000000"
                    || decl.server == "linguist-admin"
                    || catalog
                        .resolve_mcp_server(&decl.server)
                        .is_some_and(|s| s.id == "msv_00000000");
                if !targets_admin {
                    continue;
                }
                for ep in catalog.mcp_endpoints.iter().filter(|ep| !ep.is_system) {
                    if decl
                        .endpoints
                        .iter()
                        .any(|t| t == "*" || t == &ep.id || t == &ep.slug)
                        && seen_ep_ids.insert(ep.id.clone())
                    {
                        bound_endpoints.push(json!({
                            "id": ep.id,
                            "slug": ep.slug,
                            "name": ep.name,
                            "icon": ep.icon,
                            "enabled": ep.enabled,
                            "allowTools": decl.allow_tools,
                            "readOnlyOnly": decl.read_only_only,
                            "routeId": route.id,
                            "routeName": route.name,
                        }));
                    }
                }
            }
        }
        if bound_endpoints.is_empty() {
            bound_endpoints = sqlx::query(
                "SELECT e.id, e.slug, e.name, e.icon, e.enabled, b.allow_tools, b.read_only_only \
                 FROM catalog_mcp_endpoint_bindings b \
                 JOIN catalog_mcp_endpoints e ON e.id = b.endpoint_id \
                 WHERE b.mcp_server_id = 'msv_00000000' AND NOT e.is_deleted AND NOT e.is_system \
                 ORDER BY e.position ASC",
            )
            .fetch_all(pool)
            .await
            .map_err(|e| err_internal(e.to_string()))?
            .into_iter()
            .map(|r| {
                json!({
                    "id": r.get::<String, _>("id"),
                    "slug": r.get::<String, _>("slug"),
                    "name": r.get::<String, _>("name"),
                    "icon": r.get::<String, _>("icon"),
                    "enabled": r.get::<bool, _>("enabled"),
                    "allowTools": r.get::<Option<Vec<String>>, _>("allow_tools"),
                    "readOnlyOnly": r.get::<bool, _>("read_only_only"),
                })
            })
            .collect();
        }

        Ok(json!({
            "settings": settings,
            "builtinEndpoint": builtin_endpoint,
            "boundEndpoints": bound_endpoints,
        }))
    }
    .await;
    to_resp(res)
}

/// Updates built-in Admin MCP settings.
async fn update_admin_settings(
    State(state): State<AppState>,
    Json(input): Json<McpAdminSettingsDto>,
) -> Response {
    let Some(pool) = state.db_pool.as_ref() else {
        return err_unavailable("PostgreSQL is not configured").into_response();
    };
    let res: Result<Value, ApiError> = async {
        sqlx::query(
            "UPDATE mcp_admin_settings SET enabled = $1, allow_destructive_operations = $2, \
             allow_code_mode = $3, model_catalog_access = $4, mcp_catalog_access = $5, \
             model_telemetry_access = $6, mcp_telemetry_access = $7, core_monitoring_access = $8, \
             billing_access = $9, model_secret_read = $10, model_secret_write = $11, \
             mcp_secret_read = $12, mcp_secret_write = $13, \
             max_concurrency = $14, cpu_timeout_ms = $15, wall_timeout_ms = $16, memory_limit_mb = $17, \
             loop_iteration_limit = $18, max_api_calls = $19, max_output_chars = $20, updated_at = NOW() \
             WHERE singleton",
        )
        .bind(input.enabled)
        .bind(input.allow_destructive_operations)
        .bind(input.allow_code_mode)
        .bind(normalize_access_level(&input.model_catalog_access))
        .bind(normalize_access_level(&input.mcp_catalog_access))
        .bind(normalize_access_level(&input.model_telemetry_access))
        .bind(normalize_access_level(&input.mcp_telemetry_access))
        .bind(normalize_access_level(&input.core_monitoring_access))
        .bind(normalize_access_level(&input.billing_access))
        .bind(input.model_secret_read)
        .bind(input.model_secret_write)
        .bind(input.mcp_secret_read)
        .bind(input.mcp_secret_write)
        .bind(input.max_concurrency.clamp(1, 64))
        .bind(input.cpu_timeout_ms.clamp(50, 30_000))
        .bind(input.wall_timeout_ms.clamp(500, 120_000))
        .bind(input.memory_limit_mb.clamp(8, 512))
        .bind(input.loop_iteration_limit.max(1000))
        .bind(input.max_api_calls.clamp(1, 500))
        .bind(input.max_output_chars.clamp(1024, 500_000))
        .execute(pool)
        .await
        .map_err(|e| err_bad_request(e.to_string()))?;
        Ok(json!({ "ok": true, "settings": input }))
    }
    .await;
    to_resp(res)
}

/// Query params for `GET /api/v1/stats/mcp-recent-requests`.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct McpLogsQuery {
    /// Filter by endpoint ID.
    #[serde(default)]
    pub endpoint_id: Option<String>,
    /// Filter by server ID.
    #[serde(default)]
    pub server_id: Option<String>,
    /// Filter by error layer (`transport`, `jsonrpc`, `tool`) or `ok` / `error`.
    #[serde(default)]
    pub error_layer: Option<String>,
    /// Optional ISO-8601 start time bound (inclusive).
    #[serde(default)]
    pub start_time: Option<String>,
    /// Optional ISO-8601 end time bound (exclusive).
    #[serde(default)]
    pub end_time: Option<String>,
    /// Include protocol frames (`initialize`, `tools/list`, `ping`).
    #[serde(default)]
    pub include_protocol: Option<bool>,
    /// Exact call kind, or `all` to include every kind. Overrides `include_protocol`.
    #[serde(default)]
    pub call_kind: Option<McpLogCallKind>,
    /// Exact JSON-RPC method filter, e.g. `tools/call`.
    #[serde(default)]
    pub rpc_method: Option<String>,
    /// 1-based page.
    #[serde(default)]
    pub page: Option<i64>,
    /// Page size.
    #[serde(default)]
    pub page_size: Option<i64>,
}

/// Call types available in the MCP log filter.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum McpLogCallKind {
    /// Business tool calls.
    Business,
    /// Protocol exchanges such as initialization and tool discovery.
    Protocol,
    /// Health probes.
    Probe,
    /// All call types.
    All,
}

/// Returns paginated MCP request logs plus entity filter metadata.
#[allow(clippy::too_many_lines)]
pub(crate) async fn query_recent_mcp_logs_value(
    state: &AppState,
    q: &McpLogsQuery,
) -> Result<Value, ApiError> {
    let Some(pool) = state.db_pool.as_ref() else {
        return Err(err_unavailable("PostgreSQL is not configured"));
    };
    let catalog = state.catalog.load_full();
    let page = q.page.unwrap_or(1).max(1);
    let size = q.page_size.unwrap_or(20).clamp(1, 100);
    let offset = (page - 1) * size;
    let endpoint_id = q
        .endpoint_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let server_id = q
        .server_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let error_layer = q
        .error_layer
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let start_dt = q
        .start_time
        .as_deref()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|d| d.with_timezone(&Utc));
    let end_dt = q
        .end_time
        .as_deref()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|d| d.with_timezone(&Utc));
    let rpc_method = q
        .rpc_method
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let call_kind = match q.call_kind {
        Some(McpLogCallKind::Protocol) => Some("protocol"),
        Some(McpLogCallKind::Probe) => Some("probe"),
        Some(McpLogCallKind::All) => None,
        None if q.include_protocol.unwrap_or(false) => None,
        Some(McpLogCallKind::Business) | None => Some("business"),
    };

    let total: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM mcp_request_logs \
         WHERE (mcp_endpoint_id IS NOT NULL OR call_kind = 'probe') \
           AND ($1::text IS NULL OR call_kind = $1) \
           AND ($2::text IS NULL OR mcp_endpoint_id = $2) \
           AND ($3::text IS NULL OR mcp_server_id = $3) \
           AND ($4::text IS NULL \
                OR ($4 = 'ok' AND error_layer IS NULL AND status_code < 400 AND NOT tool_is_error) \
                OR ($4 = 'error' AND (error_layer IS NOT NULL OR status_code >= 400 OR tool_is_error)) \
                OR ($4 = 'tool' AND tool_is_error) \
                OR error_layer = $4) \
           AND ($5::timestamptz IS NULL OR created_at >= $5) \
           AND ($6::timestamptz IS NULL OR created_at < $6) \
           AND ($7::text IS NULL OR rpc_method = $7)",
    )
    .bind(call_kind)
    .bind(endpoint_id)
    .bind(server_id)
    .bind(error_layer)
    .bind(start_dt)
    .bind(end_dt)
    .bind(rpc_method)
    .fetch_one(pool)
    .await
    .map_err(|e| err_internal(e.to_string()))?;

    let rows = sqlx::query(
        "SELECT request_uid, parent_request_uid, attempt_index, is_fallback, created_at, \
                mcp_endpoint_id, mcp_route_id, mcp_server_id, call_kind, transport_type, is_stream, \
                rpc_method, tool_name, upstream_tool_name, status_code, rpc_error_code, \
                tool_is_error, error_layer, request_bytes, response_bytes, total_duration_ms, \
                gateway_overhead_ms, session_init_ms, billing_amount::DOUBLE PRECISION AS billing_amount, \
                billing_currency, billing_status \
         FROM mcp_request_logs \
         WHERE (mcp_endpoint_id IS NOT NULL OR call_kind = 'probe') \
           AND ($1::text IS NULL OR call_kind = $1) \
           AND ($2::text IS NULL OR mcp_endpoint_id = $2) \
           AND ($3::text IS NULL OR mcp_server_id = $3) \
           AND ($4::text IS NULL \
                OR ($4 = 'ok' AND error_layer IS NULL AND status_code < 400 AND NOT tool_is_error) \
                OR ($4 = 'error' AND (error_layer IS NOT NULL OR status_code >= 400 OR tool_is_error)) \
                OR ($4 = 'tool' AND tool_is_error) \
                OR error_layer = $4) \
           AND ($5::timestamptz IS NULL OR created_at >= $5) \
           AND ($6::timestamptz IS NULL OR created_at < $6) \
           AND ($7::text IS NULL OR rpc_method = $7) \
         ORDER BY created_at DESC, id DESC \
         LIMIT $8 OFFSET $9",
    )
    .bind(call_kind)
    .bind(endpoint_id)
    .bind(server_id)
    .bind(error_layer)
    .bind(start_dt)
    .bind(end_dt)
    .bind(rpc_method)
    .bind(size)
    .bind(offset)
    .fetch_all(pool)
    .await
    .map_err(|e| err_internal(e.to_string()))?;

    let items: Vec<Value> = rows
        .into_iter()
        .map(|r| {
            let ep_id_opt = r.get::<Option<String>, _>("mcp_endpoint_id");
            let ep_id = ep_id_opt.as_deref().unwrap_or_default().to_string();
            let srv_id = r.get::<String, _>("mcp_server_id");
            let (ep_slug, ep_name, ep_icon) = if ep_id.is_empty() {
                (
                    "system".to_string(),
                    "System".to_string(),
                    "system".to_string(),
                )
            } else {
                let (s, n, i, _) = catalog.directory.mcp_endpoint_display(&ep_id);
                (s, n, i)
            };
            let route_id = r.get::<Option<String>, _>("mcp_route_id");
            let (srv_slug, srv_name, srv_icon, _) = catalog.directory.mcp_server_display(&srv_id);
            let (route_slug, route_name, route_icon, route_deleted) = route_id
                .as_deref()
                .map_or_default(|id| catalog.directory.mcp_route_display(id));
            json!({
                "requestUid": r.get::<uuid::Uuid, _>("request_uid"),
                "parentRequestUid": r.get::<Option<uuid::Uuid>, _>("parent_request_uid"),
                "attemptIndex": r.get::<i16, _>("attempt_index"),
                "isFallback": r.get::<bool, _>("is_fallback"),
                "createdAt": r.get::<DateTime<Utc>, _>("created_at"),
                "mcpEndpointId": ep_id,
                "mcpEndpointSlug": ep_slug,
                "mcpEndpointName": ep_name,
                "mcpEndpointIcon": ep_icon,
                "mcpServerId": srv_id,
                "mcpRouteId": route_id,
                "mcpRouteSlug": route_slug,
                "mcpRouteName": route_name,
                "mcpRouteIcon": route_icon,
                "mcpRouteDeleted": route_deleted,
                "mcpServerSlug": srv_slug,
                "mcpServerName": srv_name,
                "mcpServerIcon": srv_icon,
                "callKind": r.get::<String, _>("call_kind"),
                "transportType": r.get::<String, _>("transport_type"),
                "isStream": r.get::<bool, _>("is_stream"),
                "rpcMethod": r.get::<String, _>("rpc_method"),
                "toolName": r.get::<Option<String>, _>("tool_name"),
                "upstreamToolName": r.get::<Option<String>, _>("upstream_tool_name"),
                "statusCode": r.get::<i32, _>("status_code"),
                "rpcErrorCode": r.get::<Option<i32>, _>("rpc_error_code"),
                "toolIsError": r.get::<bool, _>("tool_is_error"),
                "errorLayer": r.get::<Option<String>, _>("error_layer"),
                "requestBytes": r.get::<i64, _>("request_bytes"),
                "responseBytes": r.get::<i64, _>("response_bytes"),
                "totalDurationMs": r.get::<f64, _>("total_duration_ms"),
                "gatewayOverheadMs": r.get::<f64, _>("gateway_overhead_ms"),
                "sessionInitMs": r.get::<f64, _>("session_init_ms"),
                "billingAmount": r.get::<Option<f64>, _>("billing_amount"),
                "billingCurrency": r.get::<Option<String>, _>("billing_currency"),
                "billingStatus": r.get::<Option<String>, _>("billing_status"),
            })
        })
        .collect();

    let endpoints: Vec<Value> = catalog
        .mcp_endpoints
        .iter()
        .map(|e| json!({ "id": e.id, "slug": e.slug, "name": e.name, "icon": e.icon }))
        .collect();
    let servers: Vec<Value> = catalog
        .mcp_servers
        .iter()
        .map(|s| json!({ "id": s.id, "slug": s.slug, "name": s.name, "icon": s.icon }))
        .collect();

    Ok(json!({
        "items": items,
        "page": page,
        "pageSize": size,
        "total": total,
        "hasNext": offset + size < total,
        "endpoints": endpoints,
        "servers": servers,
    }))
}

/// HTTP handler for listing recent MCP call logs.
async fn recent_mcp_logs(State(state): State<AppState>, Query(q): Query<McpLogsQuery>) -> Response {
    to_resp(query_recent_mcp_logs_value(&state, &q).await)
}

/// Lists active MCP routes ordered by `position ASC`.
pub(crate) async fn query_mcp_routes_list(
    state: &AppState,
    p: &ListParams,
) -> Result<Value, ApiError> {
    let Some(pool) = state.db_pool.as_ref() else {
        return Err(err_unavailable("PostgreSQL is not configured"));
    };
    let page = p.page.unwrap_or(1).max(1);
    let size = p.page_size.unwrap_or(50).clamp(1, 100);
    let offset = (page - 1) * size;
    let search = p.q.as_deref().map(str::trim).filter(|s| !s.is_empty());

    let revision: i64 = sqlx::query_scalar("SELECT revision FROM catalog_state WHERE singleton")
        .fetch_one(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?;
    let total: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM catalog_mcp_routes WHERE NOT is_deleted \
         AND ($1::text IS NULL OR strpos(lower(id), lower($1)) > 0 OR strpos(lower(slug), lower($1)) > 0 OR strpos(lower(name), lower($1)) > 0)",
    )
    .bind(search)
    .fetch_one(pool)
    .await
    .map_err(|e| err_internal(e.to_string()))?;

    let rows = sqlx::query(
        "SELECT r.id, r.slug, r.name, r.icon, r.enabled, r.position, \
                r.derived_tags, r.derived_hooks, r.derived_bindings, \
                (SELECT count(*) FROM catalog_scripts cs WHERE cs.mcp_route_id = r.id AND NOT cs.is_deleted) AS script_count, \
                COALESCE((SELECT jsonb_agg(jsonb_build_object('id', cs.id, 'slug', cs.slug, 'name', cs.name, 'enabled', cs.enabled) ORDER BY cs.position ASC, cs.id ASC) FROM catalog_scripts cs WHERE cs.mcp_route_id = r.id AND NOT cs.is_deleted), '[]'::jsonb) AS scripts_summary \
         FROM catalog_mcp_routes r \
         WHERE NOT r.is_deleted \
           AND ($1::text IS NULL OR strpos(lower(r.id), lower($1)) > 0 OR strpos(lower(r.slug), lower($1)) > 0 OR strpos(lower(r.name), lower($1)) > 0) \
         ORDER BY r.position ASC NULLS LAST, r.id ASC \
         LIMIT $2 OFFSET $3",
    )
    .bind(search)
    .bind(size + 1)
    .bind(offset)
    .fetch_all(pool)
    .await
    .map_err(|e| err_internal(e.to_string()))?;

    let has_next = rows.len() > usize::try_from(size).unwrap_or(50);
    let items: Vec<Value> = rows
        .into_iter()
        .take(usize::try_from(size).unwrap_or(50))
        .map(|r| {
            let derived_bindings: Value = r.get("derived_bindings");
            let binding_count = derived_bindings.as_array().map_or(0, Vec::len);
            json!({
                "id": r.get::<String, _>("id"),
                "slug": r.get::<String, _>("slug"),
                "name": r.get::<String, _>("name"),
                "icon": r.get::<String, _>("icon"),
                "enabled": r.get::<bool, _>("enabled"),
                "position": r.get::<Option<i64>, _>("position"),
                "derivedTags": r.get::<Vec<String>, _>("derived_tags"),
                "derivedHooks": r.get::<Vec<String>, _>("derived_hooks"),
                "derivedBindings": derived_bindings,
                "bindingCount": binding_count,
                "scriptCount": r.get::<i64, _>("script_count"),
                "scriptsSummary": r.get::<Value, _>("scripts_summary"),
            })
        })
        .collect();

    Ok(json!({
        "items": items,
        "page": page,
        "pageSize": size,
        "total": total,
        "hasNext": has_next,
        "revision": revision,
    }))
}

/// HTTP handler for listing MCP routes.
async fn list_mcp_routes(State(state): State<AppState>, Query(p): Query<ListParams>) -> Response {
    to_resp(query_mcp_routes_list(&state, &p).await)
}

/// Fetches full detail for one MCP route including scripts and compiled bindings.
pub(crate) async fn query_mcp_route_detail(state: &AppState, id: &str) -> Result<Value, ApiError> {
    let Some(pool) = state.db_pool.as_ref() else {
        return Err(err_unavailable("PostgreSQL is not configured"));
    };
    let id = id.trim();
    if id.is_empty() {
        return Err(err_bad_request("Missing 'id'"));
    }

    let row = sqlx::query(
        "SELECT id, slug, name, icon, enabled, position, derived_tags, derived_hooks, derived_bindings \
         FROM catalog_mcp_routes WHERE id = $1 AND NOT is_deleted",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .map_err(|e| err_internal(e.to_string()))?
    .ok_or_else(|| err_not_found("MCP route not found"))?;

    let scripts = load_mcp_owner_scripts(pool, "mcp_route_id", id).await?;

    let revision: i64 = sqlx::query_scalar("SELECT revision FROM catalog_state WHERE singleton")
        .fetch_one(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?;

    Ok(json!({
        "revision": revision,
        "item": {
            "id": row.get::<String, _>("id"),
            "slug": row.get::<String, _>("slug"),
            "name": row.get::<String, _>("name"),
            "icon": row.get::<String, _>("icon"),
            "enabled": row.get::<bool, _>("enabled"),
            "position": row.get::<Option<i64>, _>("position"),
            "derivedTags": row.get::<Vec<String>, _>("derived_tags"),
            "derivedHooks": row.get::<Vec<String>, _>("derived_hooks"),
            "derivedBindings": row.get::<Value, _>("derived_bindings"),
            "scripts": scripts,
        }
    }))
}

/// HTTP handler for fetching MCP route details.
async fn detail_mcp_route(State(state): State<AppState>, Query(p): Query<ListParams>) -> Response {
    let Some(id) = p.id.as_deref() else {
        return err_bad_request("Missing 'id'").into_response();
    };
    to_resp(query_mcp_route_detail(&state, id).await)
}

/// Creates a new MCP route with compiled declarative bindings and lifecycle hooks.
pub(crate) async fn create_mcp_route_value(
    state: &AppState,
    input: McpRouteWriteInput,
) -> Result<Value, ApiError> {
    let Some(pool) = state.db_pool.as_ref() else {
        return Err(err_unavailable("PostgreSQL is not configured"));
    };
    let slug = input.slug.trim();
    let name = input.name.trim();
    if slug.is_empty() || name.is_empty() {
        return Err(err_bad_request("MCP route slug and name must not be blank"));
    }
    let scripts = input.scripts.unwrap_or_default();
    let compiled = state
        .engine
        .compile_chain(&scripts, ScriptScope::McpRoute)
        .map_err(|e| err_bad_request(e.to_string()))?;
    let derived_bindings =
        serde_json::to_value(&compiled.mcp_bindings).map_err(|e| err_internal(e.to_string()))?;
    let id = generate_random(EntityKind::McpRoute).map_err(|e| err_internal(e.to_string()))?;

    let mut tx = pool
        .begin()
        .await
        .map_err(|e| err_internal(e.to_string()))?;
    lock_catalog_revision(&mut tx).await?;
    let pos: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(position), -1) + 1 FROM catalog_mcp_routes WHERE NOT is_deleted",
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| err_internal(e.to_string()))?;

    sqlx::query(
        "INSERT INTO catalog_mcp_routes \
         (id, slug, position, name, icon, enabled, derived_tags, derived_meta, derived_hooks, derived_bindings) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
    )
    .bind(&id)
    .bind(slug)
    .bind(pos)
    .bind(name)
    .bind(input.icon.trim())
    .bind(input.enabled)
    .bind(&compiled.tags)
    .bind(Value::Object(compiled.meta))
    .bind(&compiled.hooks)
    .bind(&derived_bindings)
    .execute(&mut *tx)
    .await
    .map_err(|e| err_bad_request(e.to_string()))?;

    replace_scripts(
        &mut tx,
        &state.engine,
        ScriptScope::McpRoute,
        "mcp_route",
        "mcp_route_id",
        &id,
        &scripts,
    )
    .await
    .map_err(|e| err_internal(e.to_string()))?;
    let revision = bump_revision(&mut tx)
        .await
        .map_err(|e| err_internal(e.to_string()))?;
    tx.commit().await.map_err(|e| err_internal(e.to_string()))?;

    notify_catalog_changed(state, revision).await;
    Ok(json!({ "id": id, "revision": revision }))
}

/// HTTP handler for creating an MCP route.
async fn create_mcp_route(
    State(state): State<AppState>,
    Json(input): Json<McpRouteWriteInput>,
) -> Response {
    to_resp(create_mcp_route_value(&state, input).await)
}

/// Updates an existing MCP route and optionally recompiles its script chain.
pub(crate) async fn update_mcp_route_value(
    state: &AppState,
    input: McpRouteWriteInput,
) -> Result<Value, ApiError> {
    let Some(pool) = state.db_pool.as_ref() else {
        return Err(err_unavailable("PostgreSQL is not configured"));
    };
    let Some(id) = input.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
        return Err(err_bad_request("Missing 'id'"));
    };
    let slug = input.slug.trim();
    let name = input.name.trim();
    if slug.is_empty() || name.is_empty() {
        return Err(err_bad_request("MCP route slug and name must not be blank"));
    }
    let id = id.to_string();

    let compiled = match input.scripts.as_deref() {
        Some(scripts) => Some(
            state
                .engine
                .compile_chain(scripts, ScriptScope::McpRoute)
                .map_err(|e| err_bad_request(e.to_string()))?,
        ),
        None => None,
    };

    let mut tx = pool
        .begin()
        .await
        .map_err(|e| err_internal(e.to_string()))?;
    lock_catalog_revision(&mut tx).await?;
    let updated = if let Some(ref c) = compiled {
        let derived_bindings =
            serde_json::to_value(&c.mcp_bindings).map_err(|e| err_internal(e.to_string()))?;
        sqlx::query(
            "UPDATE catalog_mcp_routes SET slug = $2, name = $3, icon = $4, enabled = $5, \
             derived_tags = $6, derived_meta = $7, derived_hooks = $8, derived_bindings = $9, updated_at = NOW() \
             WHERE id = $1 AND NOT is_deleted",
        )
        .bind(&id)
        .bind(slug)
        .bind(name)
        .bind(input.icon.trim())
        .bind(input.enabled)
        .bind(&c.tags)
        .bind(Value::Object(c.meta.clone()))
        .bind(&c.hooks)
        .bind(&derived_bindings)
        .execute(&mut *tx)
        .await
        .map_err(|e| err_bad_request(e.to_string()))?
    } else {
        sqlx::query(
            "UPDATE catalog_mcp_routes SET slug = $2, name = $3, icon = $4, enabled = $5, updated_at = NOW() \
             WHERE id = $1 AND NOT is_deleted",
        )
        .bind(&id)
        .bind(slug)
        .bind(name)
        .bind(input.icon.trim())
        .bind(input.enabled)
        .execute(&mut *tx)
        .await
        .map_err(|e| err_bad_request(e.to_string()))?
    };

    if updated.rows_affected() == 0 {
        return Err(err_not_found("MCP route not found"));
    }

    if let Some(scripts) = input.scripts.as_deref() {
        replace_scripts(
            &mut tx,
            &state.engine,
            ScriptScope::McpRoute,
            "mcp_route",
            "mcp_route_id",
            &id,
            scripts,
        )
        .await
        .map_err(|e| err_internal(e.to_string()))?;
    }
    let revision = bump_revision(&mut tx)
        .await
        .map_err(|e| err_internal(e.to_string()))?;
    tx.commit().await.map_err(|e| err_internal(e.to_string()))?;

    notify_catalog_changed(state, revision).await;
    Ok(json!({ "id": id, "revision": revision }))
}

/// HTTP handler for updating an MCP route.
async fn update_mcp_route(
    State(state): State<AppState>,
    Json(input): Json<McpRouteWriteInput>,
) -> Response {
    to_resp(update_mcp_route_value(&state, input).await)
}

/// Soft-deletes an MCP route rule.
pub(crate) async fn delete_mcp_route_value(state: &AppState, id: &str) -> Result<Value, ApiError> {
    let Some(pool) = state.db_pool.as_ref() else {
        return Err(err_unavailable("PostgreSQL is not configured"));
    };
    let id = id.trim();
    if id.is_empty() {
        return Err(err_bad_request("Missing 'id'"));
    }
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| err_internal(e.to_string()))?;
    lock_catalog_revision(&mut tx).await?;
    sqlx::query(
        "UPDATE catalog_scripts SET is_deleted = TRUE, deleted_at = NOW(), position = NULL, updated_at = NOW() \
         WHERE mcp_route_id = $1 AND NOT is_deleted",
    )
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(|e| err_internal(e.to_string()))?;
    let res = sqlx::query(
        "UPDATE catalog_mcp_routes SET is_deleted = TRUE, deleted_at = NOW(), position = NULL, updated_at = NOW() \
         WHERE id = $1 AND NOT is_deleted",
    )
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(|e| err_internal(e.to_string()))?;
    if res.rows_affected() == 0 {
        return Err(err_not_found("MCP route not found"));
    }
    let revision = bump_revision(&mut tx)
        .await
        .map_err(|e| err_internal(e.to_string()))?;
    tx.commit().await.map_err(|e| err_internal(e.to_string()))?;

    notify_catalog_changed(state, revision).await;
    Ok(json!({ "ok": true, "revision": revision }))
}

/// HTTP handler for soft-deleting an MCP route.
async fn delete_mcp_route(State(state): State<AppState>, Query(p): Query<ListParams>) -> Response {
    let Some(id) = p.id.as_deref() else {
        return err_bad_request("Missing 'id'").into_response();
    };
    to_resp(delete_mcp_route_value(&state, id).await)
}

/// Reorders active MCP routes by assigning sequential `position` values matching `input.ids`.
pub(crate) async fn reorder_mcp_routes_value(
    state: &AppState,
    input: &McpRouteReorderInput,
) -> Result<Value, ApiError> {
    let Some(pool) = state.db_pool.as_ref() else {
        return Err(err_unavailable("PostgreSQL is not configured"));
    };
    if input.ids.is_empty() {
        return Err(err_bad_request("ids must not be empty"));
    }
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| err_internal(e.to_string()))?;
    let revision = lock_catalog_revision(&mut tx).await?;
    if input
        .expected_revision
        .is_some_and(|expected| expected != revision)
    {
        return Err(ApiError::with_message(
            StatusCode::CONFLICT,
            "revision_conflict",
            "Catalog changed while reordering; reload and try again",
        ));
    }
    let active_ids: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM catalog_mcp_routes WHERE NOT is_deleted ORDER BY position ASC, id ASC",
    )
    .fetch_all(&mut *tx)
    .await
    .map_err(|e| err_internal(e.to_string()))?;

    let mut ordered: Vec<String> = Vec::with_capacity(active_ids.len());
    let mut seen = std::collections::HashSet::new();
    for id in &input.ids {
        if active_ids.contains(id) && seen.insert(id.clone()) {
            ordered.push(id.clone());
        }
    }
    for id in active_ids {
        if seen.insert(id.clone()) {
            ordered.push(id);
        }
    }

    // Use positions above both the current and final ranges, so even sparse or
    // previously high position values cannot collide with temporary assignments.
    let current_max: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(position), -1) FROM catalog_mcp_routes WHERE NOT is_deleted",
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| err_internal(e.to_string()))?;
    let count = i64::try_from(ordered.len()).map_err(|_| err_internal("Too many MCP routes"))?;
    let temporary_start = current_max
        .checked_add(1)
        .map(|next| next.max(count))
        .and_then(|start| start.checked_add(count.saturating_sub(1)).map(|_| start))
        .ok_or_else(|| err_internal("MCP route positions exceed supported range"))?;
    for (idx, id) in ordered.iter().enumerate() {
        let tmp_pos = temporary_start
            + i64::try_from(idx).map_err(|_| err_internal("Too many MCP routes"))?;
        sqlx::query("UPDATE catalog_mcp_routes SET position = $2 WHERE id = $1 AND NOT is_deleted")
            .bind(id)
            .bind(tmp_pos)
            .execute(&mut *tx)
            .await
            .map_err(|e| err_internal(e.to_string()))?;
    }
    for (idx, id) in ordered.iter().enumerate() {
        let final_pos = i64::try_from(idx).unwrap_or(0);
        sqlx::query(
            "UPDATE catalog_mcp_routes SET position = $2, updated_at = NOW() WHERE id = $1 AND NOT is_deleted",
        )
        .bind(id)
        .bind(final_pos)
        .execute(&mut *tx)
        .await
        .map_err(|e| err_internal(e.to_string()))?;
    }

    let revision = bump_revision(&mut tx)
        .await
        .map_err(|e| err_internal(e.to_string()))?;
    tx.commit().await.map_err(|e| err_internal(e.to_string()))?;

    notify_catalog_changed(state, revision).await;
    Ok(json!({ "ok": true, "revision": revision }))
}

/// HTTP handler for reordering MCP routes.
async fn reorder_mcp_routes(
    State(state): State<AppState>,
    Json(input): Json<McpRouteReorderInput>,
) -> Response {
    to_resp(reorder_mcp_routes_value(&state, &input).await)
}

/// Generates a random `lin-mcp-<base64url>` endpoint API key (256-bit CSPRNG entropy).
fn generate_mcp_api_key() -> anyhow::Result<String> {
    let suffix = crate::auth::jwt::random_token_b64(32)?;
    Ok(format!("lin-mcp-{suffix}"))
}

/// Replaces all bindings for an MCP endpoint inside a transaction.
async fn replace_bindings(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    endpoint_id: &str,
    bindings: &[BindingWriteInput],
) -> anyhow::Result<()> {
    sqlx::query("DELETE FROM catalog_mcp_endpoint_bindings WHERE endpoint_id = $1")
        .bind(endpoint_id)
        .execute(&mut **tx)
        .await?;
    for (idx, b) in bindings.iter().enumerate() {
        let id = generate_random(EntityKind::McpEndpointBinding)?;
        let pos = i64::try_from(idx).unwrap_or(0);
        sqlx::query(
            "INSERT INTO catalog_mcp_endpoint_bindings \
             (id, endpoint_id, mcp_server_id, fallback_server_id, position, enabled, namespace_prefix, allow_tools, deny_tools, read_only_only) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        )
        .bind(&id)
        .bind(endpoint_id)
        .bind(&b.mcp_server_id)
        .bind(b.fallback_server_id.as_deref().filter(|s| !s.is_empty()))
        .bind(pos)
        .bind(b.enabled)
        .bind(b.namespace_prefix.trim())
        .bind(&b.allow_tools)
        .bind(&b.deny_tools)
        .bind(b.read_only_only)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

/// Loads active scripts for one MCP owner including Inspector config and redacted `secret_keys`.
async fn load_mcp_owner_scripts(
    pool: &PgPool,
    fk_col: &str,
    owner_id: &str,
) -> Result<Vec<ScriptItem>, ApiError> {
    type McpScriptRow = (
        String,
        String,
        String,
        bool,
        String,
        Value,
        i32,
        Option<Vec<u8>>,
        bool,
    );
    let secrets = CatalogSecrets::from_env().ok();
    let sql = format!(
        "SELECT id, slug, name, enabled, code, config, config_version, encrypted_secret_config, has_inspector \
         FROM catalog_scripts \
         WHERE {fk_col} = $1 AND NOT is_deleted ORDER BY position ASC"
    );
    let rows: Vec<McpScriptRow> = sqlx::query_as(&sql)
        .bind(owner_id)
        .fetch_all(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?;

    Ok(rows
        .into_iter()
        .map(
            |(
                sid,
                slug,
                name,
                enabled,
                code,
                config,
                config_version,
                enc_secrets,
                has_inspector,
            )| {
                let secret_keys = secrets
                    .as_ref()
                    .and_then(|sec| sec.open_script_secrets(&sid, enc_secrets).ok())
                    .map_or_else(Vec::new, |m| m.into_keys().collect());
                ScriptItem {
                    id: sid,
                    slug,
                    name,
                    enabled,
                    code,
                    config: config.as_object().cloned().unwrap_or_default(),
                    config_version: config_version.max(1),
                    secret_values: None,
                    secret_keys,
                    has_inspector,
                    resolved_secrets: crate::models::ScriptSecretMap::default(),
                }
            },
        )
        .collect())
}

/// Replaces scripts for an MCP entity inside a transaction, persisting Inspector config, encrypted secrets, and derived metadata.
async fn replace_scripts(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    engine: &crate::script_engine::ScriptEngine,
    scope: ScriptScope,
    owner_type: &str,
    fk_col: &str,
    owner_id: &str,
    scripts: &[ScriptItem],
) -> anyhow::Result<()> {
    let existing_sql = format!(
        "SELECT id, encrypted_secret_config FROM catalog_scripts WHERE {fk_col} = $1 AND NOT is_deleted"
    );
    let existing_rows: Vec<(String, Option<Vec<u8>>)> = sqlx::query_as(&existing_sql)
        .bind(owner_id)
        .fetch_all(&mut **tx)
        .await?;
    let mut existing_secrets: std::collections::BTreeMap<String, Option<Vec<u8>>> =
        existing_rows.into_iter().collect();
    let secrets = CatalogSecrets::from_env().ok();

    let del_sql = format!("DELETE FROM catalog_scripts WHERE {fk_col} = $1");
    sqlx::query(&del_sql)
        .bind(owner_id)
        .execute(&mut **tx)
        .await?;
    for (idx, s) in scripts.iter().enumerate() {
        let sid = if s.id.trim().is_empty() {
            generate_random(EntityKind::Script)?
        } else {
            s.id.clone()
        };
        let slug = if s.slug.trim().is_empty() {
            format!("script-{}", idx + 1)
        } else {
            s.slug.trim().to_string()
        };
        let unit_compiled = engine.compile_chain(std::slice::from_ref(s), scope)?;
        let (persisted_config, persisted_version, has_inspector) = if s.enabled {
            (
                &unit_compiled.normalized_config,
                unit_compiled.config_version.max(1),
                unit_compiled.has_inspector,
            )
        } else {
            (&s.config, s.config_version.max(1), s.has_inspector)
        };
        let existing_blob = existing_secrets.remove(&sid).flatten();
        let sealed_secrets = if let (Some(updates), Some(sec)) = (&s.secret_values, &secrets) {
            let mut merged = sec.open_script_secrets(&sid, existing_blob)?;
            for (k, v) in updates {
                match v {
                    Some(val) if !val.is_empty() => {
                        merged.insert(k.clone(), val.clone());
                    }
                    _ => {
                        merged.remove(k);
                    }
                }
            }
            sec.seal_script_secrets(&sid, &merged)?
        } else {
            existing_blob
        };

        let pos = i64::try_from(idx).unwrap_or(0);
        let ins_sql = format!(
            "INSERT INTO catalog_scripts (id, owner_type, {fk_col}, slug, position, name, enabled, code, derived_tags, derived_meta, derived_hooks, config, config_version, encrypted_secret_config, has_inspector, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, NOW())"
        );
        sqlx::query(&ins_sql)
            .bind(&sid)
            .bind(owner_type)
            .bind(owner_id)
            .bind(&slug)
            .bind(pos)
            .bind(s.name.trim())
            .bind(s.enabled)
            .bind(&s.code)
            .bind(&unit_compiled.tags)
            .bind(Value::Object(unit_compiled.meta))
            .bind(&unit_compiled.hooks)
            .bind(sqlx::types::Json(persisted_config))
            .bind(persisted_version)
            .bind(sealed_secrets)
            .bind(has_inspector)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

/// Serializes MCP route changes before taking route or script row locks.
async fn lock_catalog_revision(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
) -> Result<i64, ApiError> {
    sqlx::query_scalar("SELECT revision FROM catalog_state WHERE singleton FOR UPDATE")
        .fetch_one(&mut **tx)
        .await
        .map_err(|e| err_internal(e.to_string()))
}

/// Increments `catalog_state.revision` and returns the new revision.
async fn bump_revision(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "UPDATE catalog_state SET revision = revision + 1, updated_at = NOW() WHERE singleton RETURNING revision",
    )
    .fetch_one(&mut **tx)
    .await
}

/// Refreshes the in-memory `RuntimeCatalog`, dispatches script lifecycle transitions, and broadcasts `CatalogChanged`.
async fn notify_catalog_changed(state: &AppState, revision: i64) {
    let prev_catalog = state.catalog.load_full();
    if let Some(pool) = state.db_pool.as_ref()
        && let Ok(secrets) = CatalogSecrets::from_env()
    {
        let provider =
            crate::db::catalog::PgCatalogProvider::new(pool.clone(), secrets, state.engine.clone());
        let _ = sync::reload_now(&provider, &state.catalog).await;
    }
    let next_catalog = state.catalog.load_full();
    crate::service::script_inspector::dispatch_script_lifecycle_transitions(
        state.engine.clone(),
        &prev_catalog,
        &next_catalog,
    );
    state
        .realtime
        .emit(crate::realtime::RealtimeSignal::CatalogChanged { revision });
}

/// Unused helper guard so `PgPool` import stays clean.
#[allow(dead_code)]
fn _pool_marker(_: &PgPool) {}

#[cfg(test)]
mod route_order_tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::catalog::RuntimeCatalog;
    use crate::config::{AppConfig, MetricsConfig, ScriptEngineConfig};
    use crate::metrics_cache::MetricsCache;
    use crate::script_engine::ScriptEngine;
    use arc_swap::ArcSwap;
    use std::sync::Arc;
    use std::time::Duration;

    #[sqlx::test(migrations = "./migrations")]
    #[ignore = "requires a disposable PostgreSQL server via DATABASE_URL"]
    async fn reorder_mcp_routes_handles_sparse_positions_and_stale_revisions(
        pool: PgPool,
    ) -> anyhow::Result<()> {
        sqlx::query("INSERT INTO catalog_mcp_routes (id, slug, name, position) VALUES ('mrt_00000001', 'first', 'First', 0), ('mrt_00000002', 'second', 'Second', 1000000), ('mrt_00000003', 'third', 'Third', 1000001)").execute(&pool).await?;
        let state = AppState::new(
            AppConfig::default(),
            Arc::new(ArcSwap::from_pointee(RuntimeCatalog::new(
                vec![],
                vec![],
                vec![],
            ))),
            MetricsCache::new(&MetricsConfig::default()),
            ScriptEngine::new(ScriptEngineConfig::default()),
            Some(pool.clone()),
            None,
        )?;
        let rev: i64 = sqlx::query_scalar("SELECT revision FROM catalog_state WHERE singleton")
            .fetch_one(&pool)
            .await?;
        let input = McpRouteReorderInput {
            ids: vec!["mrt_00000002".into(), "mrt_00000001".into()],
            expected_revision: Some(rev),
        };
        let result = reorder_mcp_routes_value(&state, &input)
            .await
            .map_err(|err| anyhow::anyhow!("{err:?}"))?;
        assert_eq!(result["revision"].as_i64(), Some(rev + 1));
        let rows: Vec<(String, i64)> = sqlx::query_as(
            "SELECT id, position FROM catalog_mcp_routes WHERE NOT is_deleted ORDER BY position",
        )
        .fetch_all(&pool)
        .await?;
        assert_eq!(
            rows,
            vec![
                ("mrt_00000002".into(), 0),
                ("mrt_00000001".into(), 1),
                ("mrt_00000003".into(), 2)
            ]
        );
        let error = reorder_mcp_routes_value(&state, &input).await.unwrap_err();
        assert_eq!(error.status, StatusCode::CONFLICT);
        assert_eq!(error.code, "revision_conflict");
        let unchanged: Vec<(String, i64)> = sqlx::query_as(
            "SELECT id, position FROM catalog_mcp_routes WHERE NOT is_deleted ORDER BY position",
        )
        .fetch_all(&pool)
        .await?;
        assert_eq!(unchanged, rows);

        // Both paths acquire the revision lock first; racing them cannot deadlock.
        let update = McpRouteWriteInput {
            id: Some("mrt_00000001".into()),
            slug: "first".into(),
            name: "Updated".into(),
            icon: "mcp".into(),
            enabled: true,
            scripts: None,
        };
        let reorder = McpRouteReorderInput {
            ids: vec![
                "mrt_00000003".into(),
                "mrt_00000002".into(),
                "mrt_00000001".into(),
            ],
            expected_revision: Some(rev + 1),
        };
        let (edited, reordered) = tokio::time::timeout(Duration::from_secs(10), async {
            tokio::join!(
                update_mcp_route_value(&state, update),
                reorder_mcp_routes_value(&state, &reorder)
            )
        })
        .await?;
        assert!(edited.is_ok(), "update failed: {edited:?}");
        if let Err(error) = reordered {
            assert_eq!(error.status, StatusCode::CONFLICT);
        }
        let positions: Vec<i64> = sqlx::query_scalar(
            "SELECT position FROM catalog_mcp_routes WHERE NOT is_deleted ORDER BY position",
        )
        .fetch_all(&pool)
        .await?;
        assert_eq!(positions, vec![0, 1, 2]);
        Ok(())
    }
}
