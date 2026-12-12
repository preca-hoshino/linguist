//! Authenticated probe settings, runtime controls and batch history reads.
use crate::{
    auth::session::AdminSession,
    health::{self, Settings},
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
        .route("/api/v1/health/providers/{id}/resume", post(resume))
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
async fn settings(State(state): State<AppState>) -> Reply {
    let pool = pool(&state)?;
    let config = Settings::get(pool).await.map_err(db_error)?;
    let (targets, suspended): (i64, i64) =
        sqlx::query_as("SELECT count(*),count(suspended_at) FROM provider_health")
            .fetch_one(pool)
            .await
            .map_err(db_error)?;
    Ok(Json(
        json!({"config":config,"targets":targets,"suspended":suspended}),
    ))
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
    if !s.valid() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "invalid_health_settings",
        ));
    }
    let pool = pool(&state)?;
    let mut tx = pool.begin().await.map_err(db_error)?;
    sqlx::query("UPDATE health_settings SET enabled=$1,interval_secs=$2,degraded_ms=$3,timeout_ms=$4,prompt=$5,expected=$6")
        .bind(s.enabled).bind(s.interval_secs).bind(s.degraded_ms).bind(s.timeout_ms).bind(s.prompt).bind(s.expected).execute(&mut *tx).await.map_err(db_error)?;
    sqlx::query("UPDATE provider_health SET suspended_at=CASE WHEN $1 THEN suspended_at END, reason=CASE WHEN $1 THEN reason END,script_id=CASE WHEN $1 THEN script_id END,script_name=CASE WHEN $1 THEN script_name END,snapshot='{}',lease=NULL,next_at=now()+random()*interval '10 seconds'")
        .bind(s.enabled).execute(&mut *tx).await.map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    health::refresh(&state, pool).await.map_err(db_error)?;
    settings(State(state)).await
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
    let pool = pool(&state)?;
    let result=sqlx::query("UPDATE provider_health SET suspended_at=NULL,reason=NULL,script_id=NULL,script_name=NULL,lease=NULL,snapshot=snapshot-'streak' WHERE provider_id=$1 AND suspended_at IS NOT NULL")
        .bind(&id).execute(pool).await.map_err(db_error)?;
    health::refresh(&state, pool).await.map_err(db_error)?;
    Ok(Json(json!({"resumed":result.rows_affected()==1})))
}
#[derive(Deserialize)]
struct Window {
    resource: String,
    ids: String,
    hours: i64,
}

async fn history(State(state): State<AppState>, Query(q): Query<Window>) -> Reply {
    let pool = pool(&state)?;
    let ids: Vec<_> = q.ids.split(',').collect();
    if ids.len() > 100
        || !matches!(q.resource.as_str(), "providers" | "projects")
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
    let samples = if q.resource == "providers" {
        let rows:Vec<(String,Value)>=sqlx::query_as(r"SELECT p.id,jsonb_build_object('suspendedAt',h.suspended_at,'reason',h.reason,'scriptName',h.script_name,'modelId',p.health_model_id,'configured',p.health_enabled,'active',p.enabled AND p.health_enabled AND s.enabled,'current',CASE WHEN (h.snapshot->>'checkedAt')::timestamptz>now()-s.interval_secs*interval '2 seconds' THEN h.snapshot->>'status' END) FROM catalog_providers p CROSS JOIN health_settings s LEFT JOIN provider_health h ON h.provider_id=p.id WHERE p.id=ANY($1)").bind(&ids).fetch_all(pool).await.map_err(db_error)?;
        for (id, entry) in rows {
            items[&id]["circuit"] = entry;
        }
        r"SELECT provider_id AS id,created_at,script_state->'healthProbe'->>'status' AS status,total_duration_ms duration,model_id FROM request_logs WHERE project_id IS NULL AND provider_id=ANY($1) AND created_at>=$2 AND created_at<$3 AND script_state ? 'healthProbe'"
    } else {
        // Last attempt wins. Override only for terminal outcomes with no corresponding attempt or disconnects.
        r"WITH attempts AS (
            SELECT DISTINCT ON (coalesce(parent_request_uid,request_uid)) coalesce(parent_request_uid,request_uid) root,project_id,created_at,downstream_outcome,upstream_outcome,coalesce(downstream_status_code,status_code) code
            FROM business_request_logs WHERE project_id=ANY($1) AND created_at>=$2 AND created_at<$3
            ORDER BY coalesce(parent_request_uid,request_uid),attempt_index DESC,id DESC)
        SELECT project_id id,created_at,CASE WHEN code BETWEEN 200 AND 299 AND coalesce(downstream_outcome,'delivered')='delivered' AND coalesce(upstream_outcome,'success')='success' THEN 'healthy' ELSE 'error' END status,NULL::float8 duration,NULL::text model_id
        FROM attempts WHERE coalesce(downstream_outcome,'') NOT IN ('disconnected','fallback_retry') AND NOT EXISTS(SELECT FROM project_outcomes WHERE request_uid=root)
        UNION ALL SELECT project_id,created_at,CASE WHEN outcome='delivered' THEN 'healthy' ELSE 'error' END,NULL,NULL FROM project_outcomes WHERE project_id=ANY($1) AND created_at>=$2 AND created_at<$3 AND outcome<>'disconnected'"
    };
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
    Ok(Json(json!({"start":start,"seconds":seconds,"items":items})))
}
