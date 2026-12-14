//! Administrative HTTP APIs for MCP Servers, MCP Endpoints, Builtin Admin Settings, and MCP Logs.

use std::collections::HashMap;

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

use super::transport::call_upstream;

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

/// Internal server error helper.
fn err_internal(msg: impl Into<String>) -> ApiError {
    ApiError::with_message(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", msg)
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
struct ListParams {
    /// Entity ID.
    #[serde(default)]
    id: Option<String>,
    /// Search substring.
    #[serde(default)]
    q: Option<String>,
    /// 1-based page.
    #[serde(default)]
    page: Option<i64>,
    /// Page size.
    #[serde(default)]
    page_size: Option<i64>,
}

/// Input payload for creating or updating an MCP server.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ServerWriteInput {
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
    /// Health check enabled flag.
    #[serde(default)]
    health_enabled: bool,
    /// Health check mode (`ping`, `list_tools`, `call_tool`).
    #[serde(default = "default_health_mode")]
    health_mode: String,
    /// Optional script units.
    #[serde(default)]
    scripts: Vec<ScriptItem>,
}

/// Input payload for creating or updating an MCP endpoint binding.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BindingWriteInput {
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
struct EndpointWriteInput {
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
    /// Ordered forwarding bindings.
    #[serde(default)]
    bindings: Vec<BindingWriteInput>,
    /// Optional script units.
    #[serde(default)]
    scripts: Vec<ScriptItem>,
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
async fn list_servers(State(state): State<AppState>, Query(p): Query<ListParams>) -> Response {
    let Some(pool) = state.db_pool.as_ref() else {
        return err_unavailable("PostgreSQL is not configured").into_response();
    };
    let page = p.page.unwrap_or(1).max(1);
    let size = p.page_size.unwrap_or(20).clamp(1, 100);
    let offset = (page - 1) * size;
    let search = p.q.as_deref().map(str::trim).filter(|s| !s.is_empty());

    let res: Result<Value, ApiError> = async {
        let revision: i64 = sqlx::query_scalar("SELECT revision FROM catalog_state WHERE singleton")
            .fetch_one(pool)
            .await
            .map_err(|e| err_internal(e.to_string()))?;
        let total: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM catalog_mcp_servers WHERE NOT is_deleted \
             AND ($1::text IS NULL OR strpos(lower(id), lower($1)) > 0 OR strpos(lower(slug), lower($1)) > 0 OR strpos(lower(name), lower($1)) > 0)",
        )
        .bind(search)
        .fetch_one(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?;

        let rows = sqlx::query(
            "SELECT s.id, s.slug, s.name, s.icon, s.enabled, s.position, s.is_system, \
                    s.transport_type, s.transport_config, s.health_enabled, s.health_mode, \
                    s.encrypted_credentials IS NOT NULL AS has_credentials, \
                    s.derived_tags, s.derived_hooks, \
                    COALESCE(jsonb_array_length(c.tools_json), 0) AS tool_count, \
                    c.synced_at, c.last_error, \
                    (SELECT count(*) FROM catalog_scripts cs WHERE cs.mcp_server_id = s.id AND NOT cs.is_deleted) AS script_count \
             FROM catalog_mcp_servers s \
             LEFT JOIN mcp_server_capabilities c ON c.mcp_server_id = s.id \
             WHERE NOT s.is_deleted \
               AND ($1::text IS NULL OR strpos(lower(s.id), lower($1)) > 0 OR strpos(lower(s.slug), lower($1)) > 0 OR strpos(lower(s.name), lower($1)) > 0) \
             ORDER BY s.is_system DESC, s.position ASC NULLS LAST, s.id ASC \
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
                    "hasCredentials": r.get::<bool, _>("has_credentials"),
                    "derivedTags": r.get::<Vec<String>, _>("derived_tags"),
                    "derivedHooks": r.get::<Vec<String>, _>("derived_hooks"),
                    "toolCount": r.get::<i32, _>("tool_count"),
                    "syncedAt": r.get::<Option<DateTime<Utc>>, _>("synced_at"),
                    "lastError": r.get::<Option<String>, _>("last_error"),
                    "scriptCount": r.get::<i64, _>("script_count"),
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
    .await;
    to_resp(res)
}

/// Fetches full detail for one MCP server (capabilities, tools, scripts, bound endpoints).
async fn detail_server(State(state): State<AppState>, Query(p): Query<ListParams>) -> Response {
    let Some(pool) = state.db_pool.as_ref() else {
        return err_unavailable("PostgreSQL is not configured").into_response();
    };
    let Some(id) = p.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
        return err_bad_request("Missing 'id' parameter").into_response();
    };

    let res: Result<Value, ApiError> = async {
        let row = sqlx::query(
            "SELECT s.id, s.slug, s.name, s.icon, s.enabled, s.position, s.is_system, \
                    s.transport_type, s.transport_config, s.health_enabled, s.health_mode, \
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

        let scripts: Vec<ScriptItem> = sqlx::query_as::<_, (String, String, String, bool, String)>(
            "SELECT id, slug, name, enabled, code FROM catalog_scripts \
             WHERE mcp_server_id = $1 AND NOT is_deleted ORDER BY position ASC",
        )
        .bind(id)
        .fetch_all(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?
        .into_iter()
        .map(|(sid, slug, name, enabled, code)| ScriptItem {
            id: sid,
            slug,
            name,
            enabled,
            code,
        })
        .collect();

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
                "hasCredentials": row.get::<bool, _>("has_credentials"),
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
    .await;
    to_resp(res)
}

/// Creates a new MCP server.
async fn create_server(
    State(state): State<AppState>,
    Json(input): Json<ServerWriteInput>,
) -> Response {
    let Some(pool) = state.db_pool.as_ref() else {
        return err_unavailable("PostgreSQL is not configured").into_response();
    };
    if input.transport_type == "builtin" {
        return err_bad_request("Cannot manually create builtin MCP server").into_response();
    }
    let res: Result<Value, ApiError> = async {
        let compiled = state
            .engine
            .compile_chain(&input.scripts, ScriptScope::McpServer)
            .map_err(|e| err_bad_request(e.to_string()))?;
        let id = generate_random(EntityKind::McpServer)
            .map_err(|e| err_internal(e.to_string()))?;
        let secrets =
            CatalogSecrets::from_env().map_err(|e| err_internal(e.to_string()))?;
        let enc_creds = if let Some(creds) = input.credentials {
            let s = serde_json::to_string(&creds).map_err(|e| err_bad_request(e.to_string()))?;
            secrets
                .seal_provider(&id, &s)
                .map_err(|e| err_internal(e.to_string()))?
        } else {
            None
        };

        let mut tx = pool.begin().await.map_err(|e| err_internal(e.to_string()))?;
        let pos: i64 = sqlx::query_scalar(
            "SELECT COALESCE(MAX(position), -1) + 1 FROM catalog_mcp_servers WHERE NOT is_deleted",
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| err_internal(e.to_string()))?;

        sqlx::query(
            "INSERT INTO catalog_mcp_servers \
             (id, slug, position, name, icon, enabled, is_system, transport_type, transport_config, encrypted_credentials, health_enabled, health_mode, derived_tags, derived_meta, derived_hooks) \
             VALUES ($1, $2, $3, $4, $5, $6, FALSE, $7, $8, $9, $10, $11, $12, $13, $14)",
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
        .bind(&compiled.tags)
        .bind(Value::Object(compiled.meta))
        .bind(&compiled.hooks)
        .execute(&mut *tx)
        .await
        .map_err(|e| err_bad_request(e.to_string()))?;

        replace_scripts(&mut tx, "mcp_server", "mcp_server_id", &id, &input.scripts)
            .await
            .map_err(|e| err_internal(e.to_string()))?;
        let revision = bump_revision(&mut tx)
            .await
            .map_err(|e| err_internal(e.to_string()))?;
        tx.commit().await.map_err(|e| err_internal(e.to_string()))?;

        notify_catalog_changed(&state, revision).await;
        Ok(json!({ "id": id, "revision": revision }))
    }
    .await;
    to_resp(res)
}

/// Updates an existing MCP server (preserving system protection for `msv_00000000`).
async fn update_server(
    State(state): State<AppState>,
    Json(input): Json<ServerWriteInput>,
) -> Response {
    let Some(pool) = state.db_pool.as_ref() else {
        return err_unavailable("PostgreSQL is not configured").into_response();
    };
    let Some(id) = input.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
        return err_bad_request("Missing 'id'").into_response();
    };
    let id = id.to_string();

    let res: Result<Value, ApiError> = async {
        let compiled = state
            .engine
            .compile_chain(&input.scripts, ScriptScope::McpServer)
            .map_err(|e| err_bad_request(e.to_string()))?;
        let is_system: bool = sqlx::query_scalar(
            "SELECT is_system FROM catalog_mcp_servers WHERE id = $1 AND NOT is_deleted",
        )
        .bind(&id)
        .fetch_optional(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?
        .ok_or_else(|| err_not_found("MCP server not found"))?;

        let secrets =
            CatalogSecrets::from_env().map_err(|e| err_internal(e.to_string()))?;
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

        let mut tx = pool.begin().await.map_err(|e| err_internal(e.to_string()))?;
        if is_system {
            sqlx::query(
                "UPDATE catalog_mcp_servers SET name = $2, icon = $3, enabled = $4, \
                 derived_tags = $5, derived_meta = $6, derived_hooks = $7, updated_at = NOW() \
                 WHERE id = $1",
            )
            .bind(&id)
            .bind(input.name.trim())
            .bind(input.icon.trim())
            .bind(input.enabled)
            .bind(&compiled.tags)
            .bind(Value::Object(compiled.meta))
            .bind(&compiled.hooks)
            .execute(&mut *tx)
            .await
            .map_err(|e| err_bad_request(e.to_string()))?;
        } else {
            sqlx::query(
                "UPDATE catalog_mcp_servers SET slug = $2, name = $3, icon = $4, enabled = $5, \
                 transport_type = $6, transport_config = $7, health_enabled = $8, health_mode = $9, \
                 derived_tags = $10, derived_meta = $11, derived_hooks = $12, updated_at = NOW() \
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
            .bind(&compiled.tags)
            .bind(Value::Object(compiled.meta))
            .bind(&compiled.hooks)
            .execute(&mut *tx)
            .await
            .map_err(|e| err_bad_request(e.to_string()))?;

            if let Some(creds_opt) = enc_creds {
                sqlx::query("UPDATE catalog_mcp_servers SET encrypted_credentials = $2 WHERE id = $1")
                    .bind(&id)
                    .bind(creds_opt)
                    .execute(&mut *tx)
                    .await
                    .map_err(|e| err_internal(e.to_string()))?;
            }
        }

        replace_scripts(&mut tx, "mcp_server", "mcp_server_id", &id, &input.scripts)
            .await
            .map_err(|e| err_internal(e.to_string()))?;
        let revision = bump_revision(&mut tx)
            .await
            .map_err(|e| err_internal(e.to_string()))?;
        tx.commit().await.map_err(|e| err_internal(e.to_string()))?;

        notify_catalog_changed(&state, revision).await;
        Ok(json!({ "id": id, "revision": revision }))
    }
    .await;
    to_resp(res)
}

/// Soft-deletes a non-system MCP server.
async fn delete_server(State(state): State<AppState>, Query(p): Query<ListParams>) -> Response {
    let Some(pool) = state.db_pool.as_ref() else {
        return err_unavailable("PostgreSQL is not configured").into_response();
    };
    let Some(id) = p.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
        return err_bad_request("Missing 'id'").into_response();
    };
    let res: Result<Value, ApiError> = async {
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
        let mut tx = pool.begin().await.map_err(|e| err_internal(e.to_string()))?;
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
        notify_catalog_changed(&state, revision).await;
        Ok(json!({ "ok": true, "revision": revision }))
    }
    .await;
    to_resp(res)
}

/// Tests connectivity to an MCP server and syncs its discovered tools into `mcp_server_capabilities`.
async fn test_server(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(pool) = state.db_pool.as_ref() else {
        return err_unavailable("PostgreSQL is not configured").into_response();
    };
    let catalog = state.catalog.load_full();
    let Some(server) = catalog.find_mcp_server(&id).cloned() else {
        return err_not_found("MCP server not found in active catalog").into_response();
    };

    let req = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} });
    match call_upstream(&state, &server, &req, &HashMap::new(), 15_000).await {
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
            .bind(&id)
            .bind(&up.protocol_version)
            .bind(&tools)
            .execute(pool)
            .await;

            Json(json!({
                "ok": true,
                "protocolVersion": up.protocol_version,
                "latencyMs": up.first_byte_ms,
                "toolCount": count,
                "tools": tools,
            }))
            .into_response()
        }
        Err(err) => {
            let msg = format!("{err:#}");
            let _ = sqlx::query(
                "INSERT INTO mcp_server_capabilities (mcp_server_id, synced_at, last_error) \
                 VALUES ($1, NOW(), $2) \
                 ON CONFLICT (mcp_server_id) DO UPDATE SET synced_at = NOW(), last_error = EXCLUDED.last_error",
            )
            .bind(&id)
            .bind(&msg)
            .execute(pool)
            .await;
            (
                StatusCode::BAD_GATEWAY,
                Json(json!({ "ok": false, "error": msg })),
            )
                .into_response()
        }
    }
}

/// Lists MCP endpoints with binding summaries.
async fn list_endpoints(State(state): State<AppState>, Query(p): Query<ListParams>) -> Response {
    let Some(pool) = state.db_pool.as_ref() else {
        return err_unavailable("PostgreSQL is not configured").into_response();
    };
    let page = p.page.unwrap_or(1).max(1);
    let size = p.page_size.unwrap_or(20).clamp(1, 100);
    let offset = (page - 1) * size;
    let search = p.q.as_deref().map(str::trim).filter(|s| !s.is_empty());

    let res: Result<Value, ApiError> = async {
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
            "SELECT e.id, e.slug, e.name, e.icon, e.enabled, e.position, e.allow_query_token, \
                    e.derived_tags, e.derived_hooks, \
                    (SELECT count(*) FROM catalog_mcp_endpoint_bindings b WHERE b.endpoint_id = e.id) AS binding_count, \
                    (SELECT count(*) FROM catalog_scripts cs WHERE cs.mcp_endpoint_id = e.id AND NOT cs.is_deleted) AS script_count \
             FROM catalog_mcp_endpoints e \
             WHERE NOT e.is_deleted \
               AND ($1::text IS NULL OR strpos(lower(e.id), lower($1)) > 0 OR strpos(lower(e.slug), lower($1)) > 0 OR strpos(lower(e.name), lower($1)) > 0) \
             ORDER BY e.position ASC NULLS LAST, e.id ASC \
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
                    "allowQueryToken": r.get::<bool, _>("allow_query_token"),
                    "derivedTags": r.get::<Vec<String>, _>("derived_tags"),
                    "derivedHooks": r.get::<Vec<String>, _>("derived_hooks"),
                    "bindingCount": r.get::<i64, _>("binding_count"),
                    "scriptCount": r.get::<i64, _>("script_count"),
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
    .await;
    to_resp(res)
}

/// Fetches full detail for one MCP endpoint (API key, bindings, scripts).
async fn detail_endpoint(State(state): State<AppState>, Query(p): Query<ListParams>) -> Response {
    let Some(pool) = state.db_pool.as_ref() else {
        return err_unavailable("PostgreSQL is not configured").into_response();
    };
    let Some(id) = p.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
        return err_bad_request("Missing 'id'").into_response();
    };

    let res: Result<Value, ApiError> = async {
        let row = sqlx::query(
            "SELECT id, slug, name, icon, enabled, position, api_key, previous_api_key_expires_at, allow_query_token, derived_tags, derived_hooks \
             FROM catalog_mcp_endpoints WHERE id = $1 AND NOT is_deleted",
        )
        .bind(id)
        .fetch_optional(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?
        .ok_or_else(|| err_not_found("MCP endpoint not found"))?;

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

        let scripts: Vec<ScriptItem> = sqlx::query_as::<_, (String, String, String, bool, String)>(
            "SELECT id, slug, name, enabled, code FROM catalog_scripts \
             WHERE mcp_endpoint_id = $1 AND NOT is_deleted ORDER BY position ASC",
        )
        .bind(id)
        .fetch_all(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?
        .into_iter()
        .map(|(sid, slug, name, enabled, code)| ScriptItem {
            id: sid,
            slug,
            name,
            enabled,
            code,
        })
        .collect();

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
                "apiKey": row.get::<Option<String>, _>("api_key").unwrap_or_default(),
                "previousApiKeyExpiresAt": row.get::<Option<DateTime<Utc>>, _>("previous_api_key_expires_at"),
                "allowQueryToken": row.get::<bool, _>("allow_query_token"),
                "derivedTags": row.get::<Vec<String>, _>("derived_tags"),
                "derivedHooks": row.get::<Vec<String>, _>("derived_hooks"),
                "bindings": bindings,
                "scripts": scripts,
            }
        }))
    }
    .await;
    to_resp(res)
}

/// Creates a new MCP endpoint with generated API key and forwarding bindings.
async fn create_endpoint(
    State(state): State<AppState>,
    Json(input): Json<EndpointWriteInput>,
) -> Response {
    let Some(pool) = state.db_pool.as_ref() else {
        return err_unavailable("PostgreSQL is not configured").into_response();
    };
    let res: Result<Value, ApiError> = async {
        let compiled = state
            .engine
            .compile_chain(&input.scripts, ScriptScope::McpEndpoint)
            .map_err(|e| err_bad_request(e.to_string()))?;
        let id = generate_random(EntityKind::McpEndpoint)
            .map_err(|e| err_internal(e.to_string()))?;
        let api_key = input
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map_or_else(generate_mcp_api_key, str::to_string);

        let mut tx = pool.begin().await.map_err(|e| err_internal(e.to_string()))?;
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

        replace_bindings(&mut tx, &id, &input.bindings)
            .await
            .map_err(|e| err_bad_request(e.to_string()))?;
        replace_scripts(&mut tx, "mcp_endpoint", "mcp_endpoint_id", &id, &input.scripts)
            .await
            .map_err(|e| err_internal(e.to_string()))?;
        let revision = bump_revision(&mut tx)
            .await
            .map_err(|e| err_internal(e.to_string()))?;
        tx.commit().await.map_err(|e| err_internal(e.to_string()))?;

        notify_catalog_changed(&state, revision).await;
        Ok(json!({ "id": id, "apiKey": api_key, "revision": revision }))
    }
    .await;
    to_resp(res)
}

/// Updates an MCP endpoint, its bindings, and scripts.
async fn update_endpoint(
    State(state): State<AppState>,
    Json(input): Json<EndpointWriteInput>,
) -> Response {
    let Some(pool) = state.db_pool.as_ref() else {
        return err_unavailable("PostgreSQL is not configured").into_response();
    };
    let Some(id) = input.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
        return err_bad_request("Missing 'id'").into_response();
    };
    let id = id.to_string();

    let res: Result<Value, ApiError> = async {
        let compiled = state
            .engine
            .compile_chain(&input.scripts, ScriptScope::McpEndpoint)
            .map_err(|e| err_bad_request(e.to_string()))?;
        let mut tx = pool.begin().await.map_err(|e| err_internal(e.to_string()))?;
        let updated = sqlx::query(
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
        .bind(&compiled.tags)
        .bind(Value::Object(compiled.meta))
        .bind(&compiled.hooks)
        .execute(&mut *tx)
        .await
        .map_err(|e| err_bad_request(e.to_string()))?;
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

        replace_bindings(&mut tx, &id, &input.bindings)
            .await
            .map_err(|e| err_bad_request(e.to_string()))?;
        replace_scripts(&mut tx, "mcp_endpoint", "mcp_endpoint_id", &id, &input.scripts)
            .await
            .map_err(|e| err_internal(e.to_string()))?;
        let revision = bump_revision(&mut tx)
            .await
            .map_err(|e| err_internal(e.to_string()))?;
        tx.commit().await.map_err(|e| err_internal(e.to_string()))?;

        notify_catalog_changed(&state, revision).await;
        Ok(json!({ "id": id, "revision": revision }))
    }
    .await;
    to_resp(res)
}

/// Soft-deletes an MCP endpoint.
async fn delete_endpoint(State(state): State<AppState>, Query(p): Query<ListParams>) -> Response {
    let Some(pool) = state.db_pool.as_ref() else {
        return err_unavailable("PostgreSQL is not configured").into_response();
    };
    let Some(id) = p.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
        return err_bad_request("Missing 'id'").into_response();
    };
    let res: Result<Value, ApiError> = async {
        let mut tx = pool.begin().await.map_err(|e| err_internal(e.to_string()))?;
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
        notify_catalog_changed(&state, revision).await;
        Ok(json!({ "ok": true, "revision": revision }))
    }
    .await;
    to_resp(res)
}

/// Rotates an MCP endpoint's API key with a 10-minute grace window for the previous key.
async fn rotate_endpoint_key(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let Some(pool) = state.db_pool.as_ref() else {
        return err_unavailable("PostgreSQL is not configured").into_response();
    };
    let res: Result<Value, ApiError> = async {
        let new_key = generate_mcp_api_key();
        let mut tx = pool.begin().await.map_err(|e| err_internal(e.to_string()))?;
        let row = sqlx::query(
            "UPDATE catalog_mcp_endpoints \
             SET previous_api_key = api_key, previous_api_key_expires_at = NOW() + interval '10 minutes', \
                 api_key = $2, updated_at = NOW() \
             WHERE id = $1 AND NOT is_deleted \
             RETURNING previous_api_key_expires_at",
        )
        .bind(&id)
        .bind(&new_key)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| err_internal(e.to_string()))?
        .ok_or_else(|| err_not_found("MCP endpoint not found"))?;
        let revision = bump_revision(&mut tx)
            .await
            .map_err(|e| err_internal(e.to_string()))?;
        tx.commit().await.map_err(|e| err_internal(e.to_string()))?;
        notify_catalog_changed(&state, revision).await;
        Ok(json!({
            "apiKey": new_key,
            "previousApiKeyExpiresAt": row.get::<Option<DateTime<Utc>>, _>("previous_api_key_expires_at"),
            "revision": revision,
        }))
    }
    .await;
    to_resp(res)
}

/// Built-in Linguist Admin MCP sandbox & security settings DTO.
#[derive(Debug, Serialize, Deserialize, FromRow)]
#[serde(rename_all = "camelCase")]
struct McpAdminSettingsDto {
    /// Global enabled switch.
    enabled: bool,
    /// Redact secrets in responses.
    redact_secrets: bool,
    /// Allow mutating operations.
    allow_write_operations: bool,
    /// Max concurrency.
    max_concurrency: i32,
    /// CPU timeout in ms.
    cpu_timeout_ms: i32,
    /// Wall timeout in ms.
    wall_timeout_ms: i32,
    /// Memory limit in MiB.
    memory_limit_mb: i32,
    /// Loop iteration limit.
    loop_iteration_limit: i32,
    /// Max API calls per execution.
    max_api_calls: i32,
    /// Max output chars.
    max_output_chars: i32,
}

/// Returns built-in Admin MCP settings and all bound downstream MCP endpoints.
async fn get_admin_settings(State(state): State<AppState>) -> Response {
    let Some(pool) = state.db_pool.as_ref() else {
        return err_unavailable("PostgreSQL is not configured").into_response();
    };
    let res: Result<Value, ApiError> = async {
        let settings: McpAdminSettingsDto = sqlx::query_as(
            "SELECT enabled, redact_secrets, allow_write_operations, max_concurrency, cpu_timeout_ms, \
                    wall_timeout_ms, memory_limit_mb, loop_iteration_limit, max_api_calls, max_output_chars \
             FROM mcp_admin_settings WHERE singleton",
        )
        .fetch_one(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?;

        let bound_endpoints: Vec<Value> = sqlx::query(
            "SELECT e.id, e.slug, e.name, e.icon, e.enabled, b.allow_tools, b.read_only_only \
             FROM catalog_mcp_endpoint_bindings b \
             JOIN catalog_mcp_endpoints e ON e.id = b.endpoint_id \
             WHERE b.mcp_server_id = 'msv_00000000' AND NOT e.is_deleted \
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

        Ok(json!({
            "settings": settings,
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
            "UPDATE mcp_admin_settings SET enabled = $1, redact_secrets = $2, allow_write_operations = $3, \
             max_concurrency = $4, cpu_timeout_ms = $5, wall_timeout_ms = $6, memory_limit_mb = $7, \
             loop_iteration_limit = $8, max_api_calls = $9, max_output_chars = $10, updated_at = NOW() \
             WHERE singleton",
        )
        .bind(input.enabled)
        .bind(input.redact_secrets)
        .bind(input.allow_write_operations)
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
struct McpLogsQuery {
    /// Filter by endpoint ID.
    #[serde(default)]
    endpoint_id: Option<String>,
    /// Filter by server ID.
    #[serde(default)]
    server_id: Option<String>,
    /// Filter by error layer (`transport`, `jsonrpc`, `tool`) or `ok` / `error`.
    #[serde(default)]
    error_layer: Option<String>,
    /// Optional ISO-8601 start time bound (inclusive).
    #[serde(default)]
    start_time: Option<String>,
    /// Optional ISO-8601 end time bound (exclusive/inclusive).
    #[serde(default)]
    end_time: Option<String>,
    /// Include protocol frames (`initialize`, `tools/list`, `ping`).
    #[serde(default)]
    include_protocol: Option<bool>,
    /// 1-based page.
    #[serde(default)]
    page: Option<i64>,
    /// Page size.
    #[serde(default)]
    page_size: Option<i64>,
}

/// Returns paginated MCP request logs plus entity filter metadata.
#[allow(clippy::too_many_lines)]
async fn recent_mcp_logs(State(state): State<AppState>, Query(q): Query<McpLogsQuery>) -> Response {
    let Some(pool) = state.db_pool.as_ref() else {
        return err_unavailable("PostgreSQL is not configured").into_response();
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
    let include_protocol = q.include_protocol.unwrap_or(false);

    let res: Result<Value, ApiError> = async {
        let total: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM mcp_request_logs \
             WHERE mcp_endpoint_id IS NOT NULL \
               AND ($1::boolean OR call_kind = 'business') \
               AND ($2::text IS NULL OR mcp_endpoint_id = $2) \
               AND ($3::text IS NULL OR mcp_server_id = $3) \
               AND ($4::text IS NULL \
                    OR ($4 = 'ok' AND error_layer IS NULL) \
                    OR ($4 = 'error' AND error_layer IS NOT NULL) \
                    OR error_layer = $4) \
               AND ($5::timestamptz IS NULL OR created_at >= $5) \
               AND ($6::timestamptz IS NULL OR created_at <= $6)",
        )
        .bind(include_protocol)
        .bind(endpoint_id)
        .bind(server_id)
        .bind(error_layer)
        .bind(start_dt)
        .bind(end_dt)
        .fetch_one(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?;

        let rows = sqlx::query(
            "SELECT request_uid, parent_request_uid, attempt_index, is_fallback, created_at, \
                    mcp_endpoint_id, mcp_server_id, call_kind, transport_type, is_stream, \
                    rpc_method, tool_name, upstream_tool_name, status_code, rpc_error_code, \
                    tool_is_error, error_layer, request_bytes, response_bytes, total_duration_ms, \
                    gateway_overhead_ms, session_init_ms, billing_amount::DOUBLE PRECISION AS billing_amount, \
                    billing_currency, billing_status \
             FROM mcp_request_logs \
             WHERE mcp_endpoint_id IS NOT NULL \
               AND ($1::boolean OR call_kind = 'business') \
               AND ($2::text IS NULL OR mcp_endpoint_id = $2) \
               AND ($3::text IS NULL OR mcp_server_id = $3) \
               AND ($4::text IS NULL \
                    OR ($4 = 'ok' AND error_layer IS NULL) \
                    OR ($4 = 'error' AND error_layer IS NOT NULL) \
                    OR error_layer = $4) \
               AND ($5::timestamptz IS NULL OR created_at >= $5) \
               AND ($6::timestamptz IS NULL OR created_at <= $6) \
             ORDER BY created_at DESC, id DESC \
             LIMIT $7 OFFSET $8",
        )
        .bind(include_protocol)
        .bind(endpoint_id)
        .bind(server_id)
        .bind(error_layer)
        .bind(start_dt)
        .bind(end_dt)
        .bind(size)
        .bind(offset)
        .fetch_all(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?;

        let items: Vec<Value> = rows
            .into_iter()
            .map(|r| {
                let ep_id = r.get::<Option<String>, _>("mcp_endpoint_id").unwrap_or_default();
                let srv_id = r.get::<String, _>("mcp_server_id");
                let (ep_slug, ep_name, ep_icon, _) = catalog.directory.mcp_endpoint_display(&ep_id);
                let (srv_slug, srv_name, srv_icon, _) = catalog.directory.mcp_server_display(&srv_id);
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
    .await;
    to_resp(res)
}

/// Generates a random `lmcp_<32hex>` endpoint API key.
fn generate_mcp_api_key() -> String {
    format!("lmcp_{}", uuid::Uuid::new_v4().simple())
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

/// Replaces scripts for an MCP entity inside a transaction.
async fn replace_scripts(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    owner_type: &str,
    fk_col: &str,
    owner_id: &str,
    scripts: &[ScriptItem],
) -> anyhow::Result<()> {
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
        let pos = i64::try_from(idx).unwrap_or(0);
        let ins_sql = format!(
            "INSERT INTO catalog_scripts (id, owner_type, {fk_col}, slug, position, name, enabled, code) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)"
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
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

/// Increments `catalog_state.revision` and returns the new revision.
async fn bump_revision(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "UPDATE catalog_state SET revision = revision + 1, updated_at = NOW() WHERE singleton RETURNING revision",
    )
    .fetch_one(&mut **tx)
    .await
}

/// Refreshes the in-memory `RuntimeCatalog` and broadcasts `CatalogChanged`.
async fn notify_catalog_changed(state: &AppState, revision: i64) {
    if let Some(pool) = state.db_pool.as_ref()
        && let Ok(secrets) = CatalogSecrets::from_env()
    {
        let provider =
            crate::db::catalog::PgCatalogProvider::new(pool.clone(), secrets, state.engine.clone());
        let _ = sync::reload_now(&provider, &state.catalog).await;
    }
    state
        .realtime
        .emit(crate::realtime::RealtimeSignal::CatalogChanged { revision });
}

/// Unused helper guard so `PgPool` import stays clean.
#[allow(dead_code)]
fn _pool_marker(_: &PgPool) {}
