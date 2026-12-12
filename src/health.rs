//! Provider probe scheduler and circuit decisions.
#![allow(clippy::missing_docs_in_private_items)]

use crate::{models::RequestLogRecord, state::AppState};
use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{FromRow, PgPool};
use std::{collections::HashMap, sync::Arc, time::Duration};
use uuid::Uuid;

#[derive(Debug)]
pub(crate) struct Entry {
    pub suspended: bool,
    pub health: Value,
}
pub(crate) type Directory = HashMap<String, Entry>;

pub(crate) fn unknown() -> Value {
    json!({"status":"unknown","probeModelId":null,"checkedAt":null,"durationMs":null,"healthyRate1h":null,"healthyRate24h":null,"consecutiveErrors":0})
}

#[derive(Deserialize, Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Settings {
    pub enabled: bool,
    pub interval_secs: i32,
    pub degraded_ms: i32,
    pub timeout_ms: i32,
    pub prompt: String,
    pub expected: String,
}
impl Settings {
    pub(crate) async fn get(pool: &PgPool) -> Result<Self, sqlx::Error> {
        sqlx::query_as("SELECT * FROM health_settings")
            .fetch_one(pool)
            .await
    }
    pub(crate) fn valid(&self) -> bool {
        (60..=3600).contains(&self.interval_secs)
            && self.degraded_ms > 0
            && self.timeout_ms > self.degraded_ms
            && self.timeout_ms <= 120_000
            && !self.prompt.trim().is_empty()
            && !self.expected.trim().is_empty()
            && self.prompt.len() <= 4096
            && self.expected.len() <= 512
    }
}

/// Exceptional terminal deliveries have no matching successful upstream attempt.
pub(crate) fn record_outcome(state: &AppState, id: Uuid, project: &str, outcome: &'static str) {
    let (Some(pool), Ok(handle)) = (state.db_pool.clone(), tokio::runtime::Handle::try_current())
    else {
        return;
    };
    let project = project.to_owned();
    handle.spawn(async move {
        if let Err(err)=sqlx::query("INSERT INTO project_outcomes(request_uid,project_id,outcome) VALUES ($1,$2,$3) ON CONFLICT(request_uid) DO UPDATE SET outcome=excluded.outcome WHERE excluded.outcome='disconnected'")
            .bind(id).bind(project).bind(outcome).execute(&pool).await{tracing::warn!(%err,"cannot save terminal project outcome");}
    });
}

#[derive(FromRow)]
struct Job {
    provider_id: String,
    model_id: String,
    lease: Uuid,
    snapshot: Value,
    suspended_at: Option<DateTime<Utc>>,
    reason: Option<String>,
}

/// One shared, lock-free read for each route. Recover persisted circuits before binding traffic.
pub(crate) async fn refresh(state: &AppState, pool: &PgPool) -> Result<()> {
    let rows = sqlx::query_as::<_, (String, bool, Value)>(
        "SELECT provider_id,suspended_at IS NOT NULL,CASE WHEN (snapshot->>'checkedAt')::timestamptz>now()-2*interval_secs*interval '1 second' THEN snapshot->'health' ELSE '{}'::jsonb END FROM provider_health CROSS JOIN health_settings WHERE enabled",
    );
    let mut dir = Directory::new();
    for (id, suspended, health) in rows.fetch_all(pool).await? {
        dir.insert(
            id,
            Entry {
                suspended,
                health: if health["status"].is_string() {
                    health
                } else {
                    unknown()
                },
            },
        );
    }
    state.metrics.health.store(Arc::new(dir));
    Ok(())
}

pub(crate) async fn start(state: &AppState) -> Result<tokio::task::JoinHandle<()>> {
    let pool = state
        .db_pool
        .clone()
        .context("probe database unavailable")?;
    refresh(state, &pool).await?;
    let state = state.clone();
    Ok(tokio::spawn(async move {
        let mut tasks = tokio::task::JoinSet::new();
        let mut tick = tokio::time::interval(Duration::from_secs(2));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tick.tick().await;
            while let Some(result) = tasks.try_join_next() {
                if let Err(err) = result {
                    tracing::warn!(%err,"probe worker stopped");
                }
            }
            if let Err(err) = refresh(&state, &pool).await {
                tracing::warn!(%err,"health sync failed");
                continue;
            }
            if tasks.len() >= 5 {
                continue;
            }
            let catalog = state.catalog.load_full();
            // Claim a due row atomically; a crashed process loses its lease. Fence stale catalog versions.
            let job=sqlx::query_as::<_,Job>(r"WITH due AS (
                SELECT h.provider_id,s.interval_secs,s.timeout_ms,p.health_model_id
                FROM provider_health h JOIN catalog_providers p ON p.id=h.provider_id
                JOIN catalog_provider_models m ON m.id=p.health_model_id AND m.provider_id=p.id
                CROSS JOIN health_settings s CROSS JOIN catalog_state c
                WHERE c.revision=$1 AND s.enabled AND p.enabled AND p.health_enabled AND NOT p.is_deleted
                  AND m.enabled AND NOT m.is_deleted AND h.next_at<=now() AND (h.lease_until IS NULL OR h.lease_until<now())
                ORDER BY h.next_at LIMIT 1 FOR UPDATE OF h SKIP LOCKED)
                UPDATE provider_health h SET lease=$2,lease_until=now()+((due.timeout_ms/1000)+60)*interval '1 second',
                next_at=now()+due.interval_secs*interval '1 second' FROM due WHERE h.provider_id=due.provider_id
                RETURNING h.*,due.health_model_id AS model_id")
                .bind(catalog.revision()).bind(Uuid::new_v4()).fetch_optional(&pool).await;
            match job {
                Ok(Some(job)) => {
                    let state = state.clone();
                    let pool = pool.clone();
                    tasks.spawn(async move {
                        if let Err(err) = check(&state, &pool, &catalog, &job).await {
                            tracing::warn!(%err,provider=job.provider_id,"probe failed");
                        }
                    });
                }
                Err(err) => tracing::warn!(%err,"probe claim failed"),
                Ok(None) => {}
            }
        }
    }))
}

fn verdict(
    code: Option<i32>,
    outcome: Option<&str>,
    payload: &Value,
    duration: f64,
    s: &Settings,
) -> (&'static str, Vec<&'static str>) {
    if outcome != Some("success") || !code.is_some_and(|c| (200..300).contains(&c)) {
        return (
            "error",
            vec![match outcome {
                Some("timeout") => "timeout",
                Some("transport_error") => "network",
                Some("script_error") => "script",
                Some("http_error") => "http",
                _ => "protocol",
            }],
        );
    }
    let Some(message) = payload
        .pointer("/choices/0/message")
        .and_then(Value::as_object)
    else {
        return ("error", vec!["protocol"]);
    };
    let mut reasons = vec![];
    match message.get("content") {
        None | Some(Value::Null) => reasons.push("empty"),
        Some(Value::String(answer)) if answer.trim().is_empty() => reasons.push("empty"),
        Some(Value::String(answer)) if answer.trim() != s.expected.trim() => {
            reasons.push("wrong_answer");
        }
        Some(Value::String(_)) => {}
        _ => return ("error", vec!["protocol"]),
    }
    if duration > f64::from(s.degraded_ms) {
        reasons.push("slow");
    }
    (
        if reasons.is_empty() {
            "healthy"
        } else {
            "degraded"
        },
        reasons,
    )
}

fn streak(prev: &Value, status: &str) -> Value {
    let mut counts = json!({});
    for k in ["healthy", "degraded", "error", "unhealthy"] {
        counts[k] = json!(
            if k == status || (k == "unhealthy" && status != "healthy") {
                prev[k].as_u64().unwrap_or_default() + 1
            } else {
                0
            }
        );
    }
    counts
}

async fn check(
    state: &AppState,
    pool: &PgPool,
    catalog: &Arc<crate::catalog::RuntimeCatalog>,
    job: &Job,
) -> Result<()> {
    let settings = Settings::get(pool).await?;
    if !settings.enabled || !settings.valid() {
        return Ok(());
    }
    let (mut rec, payload) = crate::proxy::probe::run(
        state,
        catalog,
        &job.provider_id,
        &job.model_id,
        &settings.prompt,
        u64::try_from(settings.timeout_ms)?,
    )
    .await?;
    let (status, reasons) = verdict(
        rec.upstream_status_code,
        rec.upstream_outcome.as_deref(),
        &payload,
        rec.total_duration_ms,
        &settings,
    );
    let result = json!({"status":status,"reasons":reasons,"checkedAt":rec.created_at,"durationMs":rec.total_duration_ms,"statusCode":rec.upstream_status_code});
    rec.script_state["healthProbe"] = result.clone();
    let applied = decide(state, pool, catalog, job, &mut rec, status, result).await;
    state.emit_log(rec);
    applied?;
    refresh(state, pool).await
}

#[allow(clippy::similar_names)]
async fn decide(
    state: &AppState,
    pool: &PgPool,
    catalog: &crate::catalog::RuntimeCatalog,
    job: &Job,
    rec: &mut RequestLogRecord,
    status: &str,
    result: Value,
) -> Result<()> {
    let (provider, model) = catalog
        .find_model(&job.provider_id, &job.model_id)
        .context("probe target missing")?;
    let counts = streak(&job.snapshot["streak"], status);
    let stats:Vec<Value>=sqlx::query_scalar(r"WITH samples AS (
        SELECT created_at,script_state->'healthProbe'->>'status' status,total_duration_ms duration FROM request_logs
        WHERE project_id IS NULL AND provider_id=$1 AND model_id=$2 AND created_at>=now()-interval '24 hours'
        UNION ALL SELECT now(),$3,$4::float8)
        SELECT jsonb_build_object('total',count(*),'healthy',count(*) FILTER(WHERE status='healthy'),
          'degraded',count(*) FILTER(WHERE status='degraded'),'error',count(*) FILTER(WHERE status='error'),
          'healthyRate',avg((status='healthy')::int),'availabilityRate',avg((status<>'error')::int),'avgDurationMs',avg(duration))
        FROM samples CROSS JOIN (VALUES (1),(24)) t(hours) WHERE created_at>=now()-hours*interval '1 hour' GROUP BY hours ORDER BY hours")
        .bind(&job.provider_id).bind(&job.model_id).bind(status).bind(rec.total_duration_ms).fetch_all(pool).await?;
    let ctx = json!({"request":{"requestId":rec.request_uid},"provider":provider.to_entity_info(),"model":model.to_entity_info(),"result":result,
        "previousStatus":job.snapshot["status"],"streak":counts,"stats":{"lastHour":stats[0],"last24Hours":stats[1]},
        "availability":{"suspended":job.suspended_at.is_some(),"suspendedAt":job.suspended_at,"reason":job.reason}});
    let mut action = json!({"kind":"continue"});
    for unit in provider
        .compiled
        .units
        .iter()
        .filter(|u| u.hooks.iter().any(|h| h == "onHealthCheck"))
    {
        match state
            .engine
            .execute_lifecycle_hook(unit, "onHealthCheck", &ctx)
            .await
        {
            Ok(Some(v)) if v["kind"] != "continue" => {
                if v.get("reason").is_some_and(|r| !r.is_string()) {
                    break;
                }
                let reason = v["reason"].as_str().map(|s| {
                    s.chars()
                        .filter(|c| !c.is_control())
                        .take(240)
                        .collect::<String>()
                });
                action = json!({"kind":v["kind"],"reason":reason,"scriptId":unit.id,"scriptName":unit.name});
                break;
            }
            Err(_) => {
                action["failed"] = json!(true);
                break;
            }
            _ => {}
        }
    }
    let snapshot = json!({"status":status,"checkedAt":rec.created_at,"streak":counts,"health":{
        "status":status,"durationMs":rec.total_duration_ms,"checkedAt":rec.created_at,"healthyRate1h":stats[0]["healthyRate"],"healthyRate24h":stats[1]["healthyRate"],"consecutiveErrors":counts["error"],"probeModelId":model.id}});
    let updated=sqlx::query(r"UPDATE provider_health SET snapshot=$3,lease=NULL,lease_until=NULL,
      suspended_at=CASE $4::text WHEN 'suspend' THEN COALESCE(suspended_at,now()) WHEN 'resume' THEN NULL ELSE suspended_at END,
      reason=CASE $4 WHEN 'suspend' THEN $5 WHEN 'resume' THEN NULL ELSE reason END,
      script_id=CASE $4 WHEN 'suspend' THEN $6 WHEN 'resume' THEN NULL ELSE script_id END,
      script_name=CASE $4 WHEN 'suspend' THEN $7 WHEN 'resume' THEN NULL ELSE script_name END
      WHERE provider_id=$1 AND lease=$2 AND lease_until>now() AND (SELECT revision FROM catalog_state)=$8")
      .bind(&provider.id).bind(job.lease).bind(snapshot).bind(action["kind"].as_str()).bind(action["reason"].as_str()).bind(action["scriptId"].as_str()).bind(action["scriptName"].as_str()).bind(catalog.revision()).execute(pool).await?;
    action["applied"] = json!(updated.rows_affected() == 1);
    rec.script_state["healthProbe"]["decision"] = action;

    Ok(())
}
