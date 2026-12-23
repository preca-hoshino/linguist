//! Administrator-only script invocation history and live snapshots.

use axum::{
    Json, Router,
    extract::{Query, State},
    routing::get,
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use crate::models::{ScriptOwner, ScriptOwnerEntity};
use crate::script_logs::ScriptLog;
use crate::state::AppState;
use crate::web::api_error::ApiError;

/// Validated filters for script invocation history.
#[derive(Debug, Default, Deserialize)]
#[allow(clippy::missing_docs_in_private_items)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QueryParams {
    q: Option<String>,
    status: Option<String>,
    hook: Option<String>,
    owner: Option<String>,
    start_time: Option<DateTime<Utc>>,
    end_time: Option<DateTime<Utc>>,
    page: Option<i64>,
    page_size: Option<i64>,
}

/// Persisted non-sensitive snapshot columns.
#[derive(FromRow)]
#[allow(clippy::missing_docs_in_private_items)]
struct Row {
    invocation_id: Uuid,
    started_at: DateTime<Utc>,
    completed_at: DateTime<Utc>,
    status: String,
    duration_ms: Option<f64>,
    script_id: String,
    script_name: String,
    script_slug: String,
    owner_type: String,
    owner_id: String,
    owner_name: String,
    owner_slug: String,
    owner_icon: String,
    parent_id: Option<String>,
    parent_name: Option<String>,
    parent_slug: Option<String>,
    parent_icon: Option<String>,
    hook: String,
    domain: String,
    decision: Option<String>,
    request_uid: Option<Uuid>,
    error_category: Option<String>,
    error_message: Option<String>,
}

impl From<Row> for ScriptLog {
    fn from(r: Row) -> Self {
        let parent = r.parent_id.map(|id| ScriptOwnerEntity {
            id,
            name: r.parent_name.unwrap_or_default(),
            slug: r.parent_slug.unwrap_or_default(),
            icon: r.parent_icon.unwrap_or_default(),
        });
        let domain = if r.owner_type.starts_with("mcp") || r.hook.starts_with("onMcp") {
            "mcp".to_string()
        } else {
            r.domain
        };
        Self {
            invocation_id: r.invocation_id,
            started_at: r.started_at,
            execution_started_at: None,
            completed_at: Some(r.completed_at),
            status: r.status,
            duration_ms: r.duration_ms,
            script_id: r.script_id,
            script_name: r.script_name,
            script_slug: r.script_slug,
            owner: ScriptOwner {
                kind: r.owner_type,
                entity: ScriptOwnerEntity {
                    id: r.owner_id,
                    name: r.owner_name,
                    slug: r.owner_slug,
                    icon: r.owner_icon,
                },
                parent,
            },
            hook: r.hook,
            domain,
            decision: r.decision,
            request_uid: r.request_uid,
            error_detail_suppressed: matches!(
                r.error_category.as_deref(),
                Some("runtime_error" | "script_error" | "network_error")
            ),
            error_category: r.error_category,
            error_message: r.error_message,
        }
    }
}

/// Registers the session-protected read endpoint.
pub(super) fn router() -> Router<AppState> {
    Router::new().route("/api/v1/stats/script-logs", get(handler))
}

/// Queries history and a bounded live snapshot without exposing credentials or source.
async fn handler(
    State(state): State<AppState>,
    Query(q): Query<QueryParams>,
) -> Result<Json<Value>, ApiError> {
    query_value(&state, &q).await.map(Json)
}

/// Shared bounded script log read used by HTTP and MCP.
pub(crate) async fn query_value(state: &AppState, q: &QueryParams) -> Result<Value, ApiError> {
    if q.q.as_ref().is_some_and(|v| v.chars().count() > 120)
        || q.hook.as_ref().is_some_and(|v| v.len() > 40)
        || q.owner.as_ref().is_some_and(|v| {
            !matches!(
                v.as_str(),
                "provider"
                    | "model"
                    | "project"
                    | "callModel"
                    | "route"
                    | "mcpServer"
                    | "mcpTool"
                    | "mcpEndpoint"
                    | "mcpRoute"
            )
        })
        || q.status.as_ref().is_some_and(|v| {
            !matches!(
                v.as_str(),
                "received" | "sending" | "waiting" | "transferring" | "completed" | "failed"
            )
        })
    {
        return Err(ApiError::new(
            axum::http::StatusCode::BAD_REQUEST,
            "invalid_query",
        ));
    }
    let page_size = q.page_size.unwrap_or(20).clamp(1, 100);
    let page = q.page.unwrap_or(1).clamp(1, 100_000);
    let pool = state.db_pool.as_ref().ok_or_else(|| {
        ApiError::new(
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "database_unavailable",
        )
    })?;
    let only_live = q
        .status
        .as_deref()
        .is_some_and(|s| matches!(s, "received" | "sending" | "waiting" | "transferring"));
    let (items, total) = if only_live {
        (vec![], 0)
    } else {
        history(pool, q, page, page_size).await.map_err(|err| {
            tracing::warn!(error = %err, "script log query failed");
            ApiError::new(
                axum::http::StatusCode::SERVICE_UNAVAILABLE,
                "script_logs_unavailable",
            )
        })?
    };
    let catalog = state.catalog.load();
    let directory = &catalog.directory;
    let available = json!({
        "provider": directory.providers.values().filter(|v| !v.is_deleted).map(|v| &v.id).collect::<Vec<_>>(),
        "model": directory.models.values().filter(|v| !v.is_deleted).map(|v| &v.id).collect::<Vec<_>>(),
        "project": directory.projects.values().filter(|v| !v.is_deleted).map(|v| &v.id).collect::<Vec<_>>(),
        "callModel": directory.call_models.values().filter(|v| !v.is_deleted).map(|v| &v.id).collect::<Vec<_>>(),
        "route": directory.routes.values().filter(|v| !v.is_deleted).map(|v| &v.id).collect::<Vec<_>>(),
        "mcpServer": directory.mcp_servers.values().filter(|v| !v.is_deleted).map(|v| &v.id).collect::<Vec<_>>(),
        "mcpTool": directory.mcp_tools.values().filter(|v| !v.is_deleted).map(|v| &v.id).collect::<Vec<_>>(),
        "mcpEndpoint": directory.mcp_endpoints.values().filter(|v| !v.is_deleted).map(|v| &v.id).collect::<Vec<_>>(),
        "mcpRoute": directory.mcp_routes.values().filter(|v| !v.is_deleted).map(|v| &v.id).collect::<Vec<_>>(),
        "scripts": catalog.providers.iter().flat_map(|p| p.scripts.iter().chain(p.models.iter().flat_map(|m| m.scripts.iter())))
            .chain(catalog.projects.iter().flat_map(|p| p.scripts.iter().chain(p.call_models.iter().flat_map(|m| m.scripts.iter()))))
            .chain(catalog.routes.iter().flat_map(|r| r.scripts.iter()))
            .chain(catalog.mcp_servers.iter().flat_map(|s| s.scripts.iter().chain(s.tool_overrides.iter().flat_map(|t| t.scripts.iter()))))
            .chain(catalog.mcp_endpoints.iter().flat_map(|e| e.scripts.iter()))
            .chain(catalog.mcp_routes.iter().flat_map(|r| r.scripts.iter()))
            .map(|s| &s.id).collect::<Vec<_>>(),
    });
    let live = state
        .engine
        .script_logs()
        .map_or_else(Vec::new, crate::script_logs::ScriptLogSink::snapshot);
    let dropped = state
        .engine
        .script_logs()
        .map_or(0, crate::script_logs::ScriptLogSink::dropped);
    Ok(
        json!({"items": items, "liveItems": live, "available": available, "dropped": dropped, "page": page, "pageSize": page_size, "total": total, "totalPages": (total + page_size - 1) / page_size}),
    )
}

/// Queries a stable, bounded page and total count.
async fn history(
    pool: &PgPool,
    q: &QueryParams,
    page: i64,
    limit: i64,
) -> Result<(Vec<ScriptLog>, i64), sqlx::Error> {
    let search = q.q.as_ref().map(|v| format!("%{}%", v.trim()));
    let sql = " FROM script_execution_logs WHERE ($1::text IS NULL OR script_name ILIKE $1 OR script_slug ILIKE $1) AND ($2::text IS NULL OR status = $2) AND ($3::text IS NULL OR hook = $3) AND ($4::timestamptz IS NULL OR started_at >= $4) AND ($5::timestamptz IS NULL OR started_at < $5) AND ($6::text IS NULL OR owner_type = $6)";
    let count_sql = format!("SELECT count(*){sql}");
    let total: i64 = sqlx::query_scalar(&count_sql)
        .bind(&search)
        .bind(&q.status)
        .bind(&q.hook)
        .bind(q.start_time)
        .bind(q.end_time)
        .bind(&q.owner)
        .fetch_one(pool)
        .await?;
    let rows_sql =
        format!("SELECT *{sql} ORDER BY started_at DESC, invocation_id DESC LIMIT $7 OFFSET $8");
    let rows = sqlx::query_as::<_, Row>(&rows_sql)
        .bind(&search)
        .bind(&q.status)
        .bind(&q.hook)
        .bind(q.start_time)
        .bind(q.end_time)
        .bind(&q.owner)
        .bind(limit)
        .bind((page - 1) * limit)
        .fetch_all(pool)
        .await?;
    Ok((rows.into_iter().map(ScriptLog::from).collect(), total))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::config::ScriptEngineConfig;
    use crate::models::{ScriptItem, ScriptOwner, ScriptOwnerEntity};
    use crate::realtime::RealtimeHub;
    use crate::script_engine::{ScriptEngine, compiler::ScriptScope};

    #[sqlx::test(migrations = "./migrations")]
    #[ignore = "requires a disposable PostgreSQL server via DATABASE_URL"]
    async fn script_logs_record_each_hook_and_owner_filter(pool: PgPool) {
        let sink = crate::script_logs::ScriptLogSink::spawn(pool.clone(), RealtimeHub::new());
        let engine =
            ScriptEngine::new(ScriptEngineConfig::default()).with_script_logs(sink.clone());
        let mut chain = engine.compile_chain(&[ScriptItem {
            id: "scr_00000001".into(), slug: "policy.ts".into(), name: "Policy".into(), enabled: true,
            code: "export async function onIngress(ctx) { return {kind:'continue'}; } export async function onFinalize(ctx) { return {kind:'continue'}; }".into(),
            ..ScriptItem::default()
        }], ScriptScope::Project).unwrap();
        chain.units[0].owner = Some(ScriptOwner {
            kind: "project".into(),
            entity: ScriptOwnerEntity {
                id: "prj_00000001".into(),
                name: "Project".into(),
                slug: "project".into(),
                icon: "openai".into(),
            },
            parent: None,
        });
        let uid = Uuid::new_v4();
        for hook in ["onIngress", "onFinalize"] {
            engine
                .execute_lifecycle_hook(
                    &chain.units[0],
                    hook,
                    &json!({"request":{"requestId":uid}}),
                )
                .await
                .unwrap();
        }
        sink.flush_and_shutdown(std::time::Duration::from_secs(5))
            .await;
        let q = QueryParams {
            owner: Some("project".into()),
            ..QueryParams::default()
        };
        let (rows, total) = history(&pool, &q, 1, 20).await.unwrap();
        assert_eq!(total, 2);
        assert_ne!(rows[0].invocation_id, rows[1].invocation_id);
        assert!(rows.iter().all(|row| row.status == "completed"
            && row.owner.kind == "project"
            && row.request_uid == Some(uid)
            && row.duration_ms.is_some()));
        assert!(rows.iter().any(|row| row.hook == "onIngress"));
        assert!(rows.iter().any(|row| row.hook == "onFinalize"));
    }

    #[sqlx::test(migrations = "./migrations")]
    #[ignore = "requires a disposable PostgreSQL server via DATABASE_URL"]
    async fn script_logs_record_mcp_owners_and_filter(pool: PgPool) {
        let sink = crate::script_logs::ScriptLogSink::spawn(pool.clone(), RealtimeHub::new());
        let engine =
            ScriptEngine::new(ScriptEngineConfig::default()).with_script_logs(sink.clone());

        let cases = [
            (
                "mcpServer",
                "msv_00000001",
                ScriptScope::McpServer,
                "onMcpPrepareAttempt",
                "export async function onMcpPrepareAttempt(ctx) { return {kind:'continue'}; }",
                None,
            ),
            (
                "mcpEndpoint",
                "mep_00000001",
                ScriptScope::McpEndpoint,
                "onMcpIngress",
                "export async function onMcpIngress(ctx) { return {kind:'continue'}; }",
                None,
            ),
            (
                "mcpRoute",
                "mrt_00000001",
                ScriptScope::McpRoute,
                "onMcpRoute",
                "export async function onMcpRoute(ctx) { return {kind:'continue'}; }",
                None,
            ),
            (
                "mcpTool",
                "mtl_00000001",
                ScriptScope::McpTool,
                "onMcpPrepareAttempt",
                "export async function onMcpPrepareAttempt(ctx) { return {kind:'continue'}; }",
                Some(ScriptOwnerEntity {
                    id: "msv_00000001".into(),
                    name: "Server".into(),
                    slug: "server".into(),
                    icon: "mcp".into(),
                }),
            ),
        ];

        for (idx, (kind, entity_id, scope, hook, code, parent)) in cases.into_iter().enumerate() {
            let mut chain = engine
                .compile_chain(
                    &[ScriptItem {
                        id: format!("scr_mcp0000{idx}"),
                        slug: format!("{kind}.ts"),
                        name: kind.into(),
                        enabled: true,
                        code: code.into(),
                        ..ScriptItem::default()
                    }],
                    scope,
                )
                .unwrap();
            chain.units[0].owner = Some(ScriptOwner {
                kind: kind.into(),
                entity: ScriptOwnerEntity {
                    id: entity_id.into(),
                    name: kind.into(),
                    slug: kind.into(),
                    icon: "mcp".into(),
                },
                parent,
            });
            engine
                .execute_lifecycle_hook(
                    &chain.units[0],
                    hook,
                    &json!({"request":{"requestId":Uuid::new_v4()}}),
                )
                .await
                .unwrap();
        }
        sink.flush_and_shutdown(std::time::Duration::from_secs(5))
            .await;

        for kind in ["mcpServer", "mcpEndpoint", "mcpRoute", "mcpTool"] {
            let q = QueryParams {
                owner: Some(kind.into()),
                ..QueryParams::default()
            };
            let (rows, total) = history(&pool, &q, 1, 20).await.unwrap();
            assert_eq!(total, 1, "expected 1 log for {kind}");
            assert_eq!(rows[0].owner.kind, kind);
            assert_eq!(rows[0].domain, "mcp");
            assert_eq!(rows[0].status, "completed");
        }
    }
}
