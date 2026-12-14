//! Authenticated probe settings, runtime controls and batch history reads.
#![allow(clippy::missing_docs_in_private_items)]
use crate::{
    auth::session::AdminSession,
    health::{self, McpSettings, Settings},
    service::{api_error::ApiError, auth::verify_csrf},
    state::AppState,
};
use axum::{
    Extension, Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use chrono::{Duration, Utc};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgPool;

pub(super) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/health/settings", get(settings).put(save))
        .route(
            "/api/v1/health/mcp/settings",
            get(mcp_settings).put(save_mcp),
        )
        .route("/api/v1/health/providers/{id}/resume", post(resume))
        .route(
            "/api/v1/health/mcp-servers/{id}/resume",
            post(resume_mcp_server),
        )
        .route("/api/v1/stats/reliability", get(history))
}
type Reply = Result<Json<Value>, ApiError>;
fn pool(state: &AppState) -> Result<&PgPool, ApiError> {
    state
        .db_pool
        .as_ref()
        .ok_or_else(|| ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "database_unavailable"))
}
fn db_error(err: impl std::fmt::Display) -> ApiError {
    tracing::error!(%err,"health query failed");
    ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "health_query_failed")
}
pub(crate) async fn query_health_settings(state: &AppState) -> Result<Value, ApiError> {
    let pool = pool(state)?;
    let config = Settings::get(pool).await.map_err(db_error)?;
    let suspended: i64 = sqlx::query_scalar("SELECT count(suspended_at) FROM provider_health")
        .fetch_one(pool)
        .await
        .map_err(db_error)?;
    Ok(json!({"config": config, "suspended": suspended}))
}
async fn settings(State(state): State<AppState>) -> Reply {
    Ok(Json(query_health_settings(&state).await?))
}
pub(crate) async fn update_health_settings(
    state: &AppState,
    s: Settings,
) -> Result<Value, ApiError> {
    if !s.valid() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_health_settings",
        ));
    }
    let pool = pool(state)?;
    let mut tx = pool.begin().await.map_err(db_error)?;
    sqlx::query("UPDATE health_settings SET enabled=$1,interval_secs=$2,degraded_ms=$3,timeout_ms=$4,prompt=$5,expected=$6")
        .bind(s.enabled).bind(s.interval_secs).bind(s.degraded_ms).bind(s.timeout_ms).bind(s.prompt).bind(s.expected).execute(&mut *tx).await.map_err(db_error)?;
    sqlx::query("UPDATE provider_health SET suspended_at=CASE WHEN $1 THEN suspended_at END, reason=CASE WHEN $1 THEN reason END,script_id=CASE WHEN $1 THEN script_id END,script_name=CASE WHEN $1 THEN script_name END,snapshot='{}',lease=NULL,next_at=now()+random()*interval '10 seconds'")
        .bind(s.enabled).execute(&mut *tx).await.map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    health::refresh(state, pool).await.map_err(db_error)?;
    query_health_settings(state).await
}
async fn save(
    State(state): State<AppState>,
    Extension(session): Extension<AdminSession>,
    headers: HeaderMap,
    Json(s): Json<Settings>,
) -> Reply {
    if !verify_csrf(&session, &headers) {
        return Err(ApiError::new(StatusCode::FORBIDDEN, "csrf_mismatch"));
    }
    Ok(Json(update_health_settings(&state, s).await?))
}
pub(crate) async fn query_mcp_health_settings(state: &AppState) -> Result<Value, ApiError> {
    let pool = pool(state)?;
    let config = McpSettings::get(pool).await.map_err(db_error)?;
    let suspended: i64 = sqlx::query_scalar("SELECT count(suspended_at) FROM mcp_server_health")
        .fetch_one(pool)
        .await
        .map_err(db_error)?;
    Ok(json!({ "config": config, "suspended": suspended }))
}
async fn mcp_settings(State(state): State<AppState>) -> Reply {
    Ok(Json(query_mcp_health_settings(&state).await?))
}
pub(crate) async fn update_mcp_health_settings(
    state: &AppState,
    s: McpSettings,
) -> Result<Value, ApiError> {
    if !s.valid() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_health_settings",
        ));
    }
    let pool = pool(state)?;
    let mut tx = pool.begin().await.map_err(db_error)?;
    sqlx::query(
        "UPDATE mcp_health_settings SET enabled=$1,interval_secs=$2,degraded_ms=$3,timeout_ms=$4,probe_mode=$5",
    )
    .bind(s.enabled)
    .bind(s.interval_secs)
    .bind(s.degraded_ms)
    .bind(s.timeout_ms)
    .bind(&s.probe_mode)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    sqlx::query(
        "UPDATE mcp_server_health SET suspended_at=CASE WHEN $1 THEN suspended_at END,\
         reason=CASE WHEN $1 THEN reason END,script_id=CASE WHEN $1 THEN script_id END,\
         script_name=CASE WHEN $1 THEN script_name END,snapshot='{}',lease=NULL,\
         next_at=now()+random()*interval '10 seconds'",
    )
    .bind(s.enabled)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    health::refresh_mcp(state, pool).await.map_err(db_error)?;
    query_mcp_health_settings(state).await
}
async fn save_mcp(
    State(state): State<AppState>,
    Extension(session): Extension<AdminSession>,
    headers: HeaderMap,
    Json(s): Json<McpSettings>,
) -> Reply {
    if !verify_csrf(&session, &headers) {
        return Err(ApiError::new(StatusCode::FORBIDDEN, "csrf_mismatch"));
    }
    Ok(Json(update_mcp_health_settings(&state, s).await?))
}
pub(crate) async fn resume_provider_value(state: &AppState, id: &str) -> Result<Value, ApiError> {
    let pool = pool(state)?;
    let result = sqlx::query("UPDATE provider_health SET suspended_at=NULL,reason=NULL,script_id=NULL,script_name=NULL,lease=NULL,snapshot=snapshot-'streak' WHERE provider_id=$1 AND suspended_at IS NOT NULL")
        .bind(id).execute(pool).await.map_err(db_error)?;
    health::refresh(state, pool).await.map_err(db_error)?;
    Ok(json!({"resumed": result.rows_affected() == 1}))
}
async fn resume(
    State(state): State<AppState>,
    Extension(session): Extension<AdminSession>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Reply {
    if !verify_csrf(&session, &headers) {
        return Err(ApiError::new(StatusCode::FORBIDDEN, "csrf_mismatch"));
    }
    Ok(Json(resume_provider_value(&state, &id).await?))
}
pub(crate) async fn resume_mcp_server_value(state: &AppState, id: &str) -> Result<Value, ApiError> {
    let pool = pool(state)?;
    let result = sqlx::query(
        "UPDATE mcp_server_health \
         SET suspended_at = NULL, reason = NULL, script_id = NULL, script_name = NULL, \
             lease = NULL, snapshot = snapshot - 'streak' \
         WHERE mcp_server_id = $1 AND suspended_at IS NOT NULL",
    )
    .bind(id)
    .execute(pool)
    .await
    .map_err(db_error)?;
    health::refresh_mcp(state, pool).await.map_err(db_error)?;
    Ok(json!({"resumed": result.rows_affected() == 1}))
}
async fn resume_mcp_server(
    State(state): State<AppState>,
    Extension(session): Extension<AdminSession>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Reply {
    if !verify_csrf(&session, &headers) {
        return Err(ApiError::new(StatusCode::FORBIDDEN, "csrf_mismatch"));
    }
    Ok(Json(resume_mcp_server_value(&state, &id).await?))
}
#[derive(Deserialize)]
pub(crate) struct Window {
    pub resource: String,
    pub ids: String,
    pub hours: i64,
}

fn reliability_samples_sql(resource: &str) -> &'static str {
    match resource {
        "providers" => {
            r"SELECT provider_id AS id,created_at,script_state->'healthProbe'->>'status' AS status,total_duration_ms duration,model_id FROM request_logs WHERE project_id IS NULL AND provider_id=ANY($1) AND created_at>=$2 AND created_at<$3 AND script_state ? 'healthProbe'"
        }
        "projects" => {
            // Last attempt wins. Override only for terminal outcomes with no corresponding attempt or disconnects.
            r"WITH attempts AS (
                SELECT DISTINCT ON (coalesce(parent_request_uid,request_uid)) coalesce(parent_request_uid,request_uid) root,project_id,created_at,downstream_outcome,upstream_outcome,coalesce(downstream_status_code,status_code) code
                FROM business_request_logs WHERE project_id=ANY($1) AND created_at>=$2 AND created_at<$3
                ORDER BY coalesce(parent_request_uid,request_uid),attempt_index DESC,id DESC)
            SELECT project_id id,created_at,CASE WHEN code BETWEEN 200 AND 299 AND coalesce(downstream_outcome,'delivered')='delivered' AND coalesce(upstream_outcome,'success')='success' THEN 'healthy' ELSE 'error' END status,NULL::float8 duration,NULL::text model_id
            FROM attempts WHERE coalesce(downstream_outcome,'') NOT IN ('disconnected','fallback_retry') AND NOT EXISTS(SELECT FROM project_outcomes WHERE request_uid=root)
            UNION ALL SELECT project_id,created_at,CASE WHEN outcome='delivered' THEN 'healthy' ELSE 'error' END,NULL,NULL FROM project_outcomes WHERE project_id=ANY($1) AND created_at>=$2 AND created_at<$3 AND outcome<>'disconnected'"
        }
        "mcp-servers" => {
            r"SELECT l.mcp_server_id AS id,l.created_at,
                CASE
                    WHEN l.error_layer IS NOT NULL OR l.tool_is_error OR l.status_code>=400 THEN 'error'
                    WHEN l.total_duration_ms>=hs.degraded_ms THEN 'degraded'
                    ELSE 'healthy'
                END AS status,
                l.total_duration_ms AS duration,
                COALESCE(NULLIF(l.tool_name,''),l.rpc_method) AS model_id
            FROM mcp_request_logs l
            CROSS JOIN mcp_health_settings hs
            WHERE l.mcp_server_id=ANY($1) AND l.created_at>=$2 AND l.created_at<$3"
        }
        _ => {
            // mcp-endpoints: last attempt wins, combined with terminal mcp_endpoint_outcomes.
            r"WITH attempts AS (
                SELECT DISTINCT ON (coalesce(parent_request_uid,request_uid))
                    coalesce(parent_request_uid,request_uid) root,
                    mcp_endpoint_id,
                    created_at,
                    error_layer,
                    tool_is_error,
                    coalesce(downstream_status_code,status_code) code,
                    downstream_outcome,
                    total_duration_ms
                FROM business_mcp_request_logs
                WHERE mcp_endpoint_id=ANY($1) AND created_at>=$2 AND created_at<$3
                ORDER BY coalesce(parent_request_uid,request_uid),attempt_index DESC,id DESC)
            SELECT mcp_endpoint_id AS id,created_at,
                CASE WHEN error_layer IS NULL AND NOT tool_is_error AND code BETWEEN 200 AND 299 AND coalesce(downstream_outcome,'delivered')='delivered' THEN 'healthy' ELSE 'error' END AS status,
                total_duration_ms AS duration,
                NULL::text AS model_id
            FROM attempts
            WHERE coalesce(downstream_outcome,'') NOT IN ('disconnected','fallback_retry')
              AND NOT EXISTS (SELECT FROM mcp_endpoint_outcomes WHERE request_uid=root)
            UNION ALL
            SELECT mcp_endpoint_id AS id,created_at,
                CASE WHEN outcome='delivered' THEN 'healthy' ELSE 'error' END AS status,
                NULL::float8 AS duration,
                NULL::text AS model_id
            FROM mcp_endpoint_outcomes
            WHERE mcp_endpoint_id=ANY($1) AND created_at>=$2 AND created_at<$3 AND outcome<>'disconnected'"
        }
    }
}

pub(crate) async fn query_reliability_value(
    state: &AppState,
    q: &Window,
) -> Result<Value, ApiError> {
    let pool = pool(state)?;
    let ids: Vec<_> = q.ids.split(',').filter(|s| !s.is_empty()).collect();
    if ids.len() > 100
        || !matches!(
            q.resource.as_str(),
            "providers" | "projects" | "mcp-servers" | "mcp-endpoints"
        )
        || !matches!(q.hours, 1 | 24 | 168 | 720)
    {
        return Err(ApiError::new(StatusCode::BAD_REQUEST, "invalid_window"));
    }
    let end = Utc::now();
    let start = end - Duration::hours(q.hours);
    let seconds = q.hours * 60;
    let mut items = json!({});
    for id in &ids {
        items[*id] = json!({"buckets":{}});
    }
    if q.resource == "providers" {
        let rows: Vec<(String, Value)> = sqlx::query_as(
            r"SELECT p.id,jsonb_build_object('suspendedAt',h.suspended_at,'reason',h.reason,'scriptName',h.script_name,'modelId',p.health_model_id,'configured',p.health_enabled,'active',p.enabled AND p.health_enabled AND s.enabled,'current',CASE WHEN (h.snapshot->>'checkedAt')::timestamptz>now()-s.interval_secs*interval '2 seconds' THEN h.snapshot->>'status' END) FROM catalog_providers p CROSS JOIN health_settings s LEFT JOIN provider_health h ON h.provider_id=p.id WHERE p.id=ANY($1)",
        )
        .bind(&ids)
        .fetch_all(pool)
        .await
        .map_err(db_error)?;
        for (id, entry) in rows {
            items[&id]["circuit"] = entry;
        }
    } else if q.resource == "mcp-servers" {
        let rows: Vec<(String, Value)> = sqlx::query_as(
            r"SELECT s.id,jsonb_build_object('suspendedAt',h.suspended_at,'reason',h.reason,'scriptName',h.script_name,'mode',s.health_mode,'configured',s.health_enabled,'active',s.enabled AND s.health_enabled AND ms.enabled,'current',CASE WHEN COALESCE((h.snapshot->>'checkedAt')::timestamptz,(h.snapshot->>'checked_at')::timestamptz)>now()-ms.interval_secs*interval '2 seconds' THEN h.snapshot->>'status' END)
            FROM catalog_mcp_servers s
            CROSS JOIN mcp_health_settings ms
            LEFT JOIN mcp_server_health h ON h.mcp_server_id=s.id
            WHERE s.id=ANY($1)",
        )
        .bind(&ids)
        .fetch_all(pool)
        .await
        .map_err(db_error)?;
        for (id, entry) in rows {
            items[&id]["circuit"] = entry;
        }
    }
    let samples = reliability_samples_sql(q.resource.as_str());
    let sql = format!(
        r"SELECT id,floor(extract(epoch FROM created_at-$2::timestamptz)/$4::integer)::integer bucket,
        jsonb_build_object('total',count(*),'healthy',count(*) FILTER(WHERE status='healthy'),'error',count(*) FILTER(WHERE status='error'),
        'ms',sum(duration),'models',array_agg(DISTINCT model_id) FILTER(WHERE model_id IS NOT NULL)) FROM ({samples}) samples GROUP BY id,bucket"
    );
    let rows: Vec<(String, i32, Value)> = sqlx::query_as(&sql)
        .bind(&ids)
        .bind(start)
        .bind(end)
        .bind(i32::try_from(seconds).map_err(db_error)?)
        .fetch_all(pool)
        .await
        .map_err(db_error)?;
    for (id, bucket, counts) in rows {
        items[&id]["buckets"][bucket.to_string()] = counts;
    }
    Ok(json!({"start":start,"seconds":seconds,"items":items}))
}
async fn history(State(state): State<AppState>, Query(q): Query<Window>) -> Reply {
    Ok(Json(query_reliability_value(&state, &q).await?))
}
