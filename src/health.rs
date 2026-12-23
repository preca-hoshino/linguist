//! Provider probe scheduler and circuit decisions.
#![allow(clippy::missing_docs_in_private_items)]

use crate::{
    models::{McpRequestLogRecord, McpServerConfig, RequestLogRecord},
    state::AppState,
};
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

#[derive(Deserialize, Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub(crate) struct McpSettings {
    pub enabled: bool,
    pub interval_secs: i32,
    pub degraded_ms: i32,
    pub timeout_ms: i32,
    pub probe_mode: String,
}
impl McpSettings {
    pub(crate) async fn get(pool: &PgPool) -> Result<Self, sqlx::Error> {
        sqlx::query_as("SELECT * FROM mcp_health_settings")
            .fetch_one(pool)
            .await
    }
    pub(crate) fn valid(&self) -> bool {
        (60..=3600).contains(&self.interval_secs)
            && self.degraded_ms > 0
            && self.timeout_ms > self.degraded_ms
            && self.timeout_ms <= 120_000
            && matches!(self.probe_mode.as_str(), "server" | "ping" | "list_tools")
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

#[derive(FromRow)]
struct McpJob {
    mcp_server_id: String,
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

/// Syncs active MCP server circuit flags and latest probe snapshots into lock-free memory.
pub(crate) async fn refresh_mcp(state: &AppState, pool: &PgPool) -> Result<()> {
    let rows = sqlx::query_as::<_, (String, bool, Value)>(
        "SELECT mcp_server_id,suspended_at IS NOT NULL,\
         CASE WHEN COALESCE((snapshot->>'checkedAt')::timestamptz,(snapshot->>'checked_at')::timestamptz)>now()-2*interval_secs*interval '1 second' \
         THEN COALESCE(snapshot->'health','{}'::jsonb) ELSE '{}'::jsonb END \
         FROM mcp_server_health CROSS JOIN mcp_health_settings WHERE enabled",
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
    state.metrics.mcp_health.store(Arc::new(dir));
    Ok(())
}

async fn claim_provider_job(pool: &PgPool, revision: i64) -> Result<Option<Job>, sqlx::Error> {
    sqlx::query_as::<_, Job>(
        r"WITH due AS (
            SELECT h.provider_id,s.interval_secs,s.timeout_ms,p.health_model_id
            FROM provider_health h JOIN catalog_providers p ON p.id=h.provider_id
            JOIN catalog_provider_models m ON m.id=p.health_model_id AND m.provider_id=p.id
            CROSS JOIN health_settings s CROSS JOIN catalog_state c
            WHERE c.revision=$1 AND s.enabled AND p.enabled AND p.health_enabled AND NOT p.is_deleted
              AND m.enabled AND NOT m.is_deleted AND m.model_type='chat' AND h.next_at<=now() AND (h.lease_until IS NULL OR h.lease_until<now())
            ORDER BY h.next_at LIMIT 1 FOR UPDATE OF h SKIP LOCKED)
        UPDATE provider_health h SET lease=$2,lease_until=now()+((due.timeout_ms/1000)+60)*interval '1 second',
        next_at=now()+due.interval_secs*interval '1 second' FROM due WHERE h.provider_id=due.provider_id
        RETURNING h.*,due.health_model_id AS model_id",
    )
    .bind(revision)
    .bind(Uuid::new_v4())
    .fetch_optional(pool)
    .await
}

async fn claim_mcp_job(pool: &PgPool, revision: i64) -> Result<Option<McpJob>, sqlx::Error> {
    sqlx::query_as::<_, McpJob>(
        r"WITH due AS (
            SELECT h.mcp_server_id,ms.interval_secs,ms.timeout_ms
            FROM mcp_server_health h JOIN catalog_mcp_servers s ON s.id=h.mcp_server_id
            CROSS JOIN mcp_health_settings ms CROSS JOIN catalog_state c
            WHERE c.revision=$1 AND ms.enabled AND s.enabled AND s.health_enabled AND NOT s.is_deleted AND NOT s.is_system
              AND h.next_at<=now() AND (h.lease_until IS NULL OR h.lease_until<now())
            ORDER BY h.next_at LIMIT 1 FOR UPDATE OF h SKIP LOCKED)
        UPDATE mcp_server_health h SET lease=$2,lease_until=now()+((due.timeout_ms/1000)+60)*interval '1 second',
        next_at=now()+due.interval_secs*interval '1 second' FROM due WHERE h.mcp_server_id=due.mcp_server_id
        RETURNING h.*",
    )
    .bind(revision)
    .bind(Uuid::new_v4())
    .fetch_optional(pool)
    .await
}

pub(crate) async fn start(state: &AppState) -> Result<tokio::task::JoinHandle<()>> {
    let pool = state
        .db_pool
        .clone()
        .context("probe database unavailable")?;
    refresh(state, &pool).await?;
    refresh_mcp(state, &pool).await?;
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
            if let Err(err) = refresh_mcp(&state, &pool).await {
                tracing::warn!(%err,"mcp health sync failed");
                continue;
            }
            if tasks.len() >= 5 {
                continue;
            }
            let catalog = state.catalog.load_full();
            let revision = catalog.revision();
            match claim_provider_job(&pool, revision).await {
                Ok(Some(job)) => {
                    let state = state.clone();
                    let pool = pool.clone();
                    let catalog = catalog.clone();
                    tasks.spawn(async move {
                        if let Err(err) = check(&state, &pool, &catalog, &job).await {
                            tracing::warn!(%err,provider=job.provider_id,"probe failed");
                        }
                    });
                }
                Err(err) => tracing::warn!(%err,"probe claim failed"),
                Ok(None) => {}
            }
            if tasks.len() < 5 {
                match claim_mcp_job(&pool, revision).await {
                    Ok(Some(job)) => {
                        let state = state.clone();
                        let pool = pool.clone();
                        tasks.spawn(async move {
                            if let Err(err) = check_mcp(&state, &pool, &catalog, &job).await {
                                tracing::warn!(%err,server=job.mcp_server_id,"mcp probe failed");
                            }
                        });
                    }
                    Err(err) => tracing::warn!(%err,"mcp probe claim failed"),
                    Ok(None) => {}
                }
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

fn build_mcp_probe_spec(
    server: &McpServerConfig,
    global_mode: &str,
) -> (&'static str, &'static str, Option<String>, Value) {
    let effective = match global_mode {
        "ping" => "ping",
        "list_tools" => "list_tools",
        _ => server.health_mode.as_str(),
    };
    match effective {
        "list_tools" => (
            "list_tools",
            "tools/list",
            None,
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }),
        ),
        "call_tool" => {
            if let Some(tool_name) = server
                .health_tool_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let args = server
                    .health_tool_args
                    .clone()
                    .filter(Value::is_object)
                    .unwrap_or_else(|| json!({}));
                (
                    "call_tool",
                    "tools/call",
                    Some(tool_name.to_string()),
                    json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": tool_name, "arguments": args } }),
                )
            } else {
                (
                    "list_tools",
                    "tools/list",
                    None,
                    json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} }),
                )
            }
        }
        _ => (
            "ping",
            "ping",
            None,
            json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }),
        ),
    }
}

struct McpProbeOutcome {
    status: &'static str,
    reasons: Vec<&'static str>,
    status_code: i32,
    upstream_status_code: Option<i32>,
    rpc_error_code: Option<i32>,
    tool_is_error: bool,
    error_layer: Option<String>,
    upstream_outcome: String,
    is_stream: bool,
    stream_event_count: i32,
    protocol_version: Option<String>,
    mcp_session_id: Option<String>,
    response_bytes: i64,
    first_byte_ms: f64,
    stderr_excerpt: Option<String>,
    error_message: Option<String>,
}

impl McpProbeOutcome {
    fn from_upstream(up: &crate::mcp_gateway::transport::UpstreamMcpResponse) -> Self {
        let response_bytes =
            i64::try_from(serde_json::to_vec(&up.body).map_or(0, |v| v.len())).unwrap_or(0);
        Self {
            status: "healthy",
            reasons: Vec::new(),
            status_code: 200,
            upstream_status_code: up.upstream_status_code,
            rpc_error_code: None,
            tool_is_error: false,
            error_layer: None,
            upstream_outcome: "success".into(),
            is_stream: up.is_stream,
            stream_event_count: up.stream_event_count,
            protocol_version: up.protocol_version.clone(),
            mcp_session_id: up.upstream_session_id.clone(),
            response_bytes,
            first_byte_ms: up.first_byte_ms,
            stderr_excerpt: up.stderr_excerpt.clone(),
            error_message: None,
        }
    }

    fn transport_failure(
        status_code: i32,
        reason: &'static str,
        outcome: &str,
        duration_ms: f64,
        error_message: String,
    ) -> Self {
        Self {
            status: "error",
            reasons: vec![reason],
            status_code,
            upstream_status_code: None,
            rpc_error_code: None,
            tool_is_error: false,
            error_layer: Some("transport".into()),
            upstream_outcome: outcome.into(),
            is_stream: false,
            stream_event_count: 0,
            protocol_version: None,
            mcp_session_id: None,
            response_bytes: 0,
            first_byte_ms: duration_ms,
            stderr_excerpt: None,
            error_message: Some(error_message),
        }
    }
}

fn evaluate_mcp_probe(
    res: &std::result::Result<
        Result<crate::mcp_gateway::transport::UpstreamMcpResponse>,
        tokio::time::error::Elapsed,
    >,
    mode: &str,
    duration_ms: f64,
    degraded_ms: i32,
) -> McpProbeOutcome {
    match res {
        Err(_) => McpProbeOutcome::transport_failure(
            504,
            "timeout",
            "timeout",
            duration_ms,
            "MCP health probe timed out".into(),
        ),
        Ok(Err(err)) => McpProbeOutcome::transport_failure(
            502,
            "network",
            "transport_error",
            duration_ms,
            format!("{err:#}"),
        ),
        Ok(Ok(up)) => {
            let mut out = McpProbeOutcome::from_upstream(up);
            if let Some(code) = up.upstream_status_code.filter(|&c| c >= 400) {
                out.status = "error";
                out.reasons = vec!["http"];
                out.status_code = code;
                out.error_layer = Some("transport".into());
                out.upstream_outcome = "http_error".into();
                out.error_message = Some(format!("HTTP {code}"));
            } else if let Some(rpc_code) = up
                .body
                .pointer("/error/code")
                .and_then(Value::as_i64)
                .and_then(|c| i32::try_from(c).ok())
            {
                out.status = "error";
                out.reasons = vec!["jsonrpc"];
                out.rpc_error_code = Some(rpc_code);
                out.error_layer = Some("jsonrpc".into());
                out.upstream_outcome = "rpc_error".into();
                out.error_message = up
                    .body
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .map(str::to_string);
            } else if up
                .body
                .pointer("/result/isError")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                out.status = "error";
                out.reasons = vec!["tool"];
                out.tool_is_error = true;
                out.error_layer = Some("tool".into());
                out.upstream_outcome = "tool_error".into();
                out.error_message = Some("MCP health tool returned isError=true".into());
            } else if mode == "list_tools"
                && !up
                    .body
                    .pointer("/result/tools")
                    .is_some_and(Value::is_array)
            {
                out.status = "error";
                out.reasons = vec!["protocol"];
                out.error_layer = Some("jsonrpc".into());
                out.upstream_outcome = "protocol_error".into();
                out.error_message = Some("tools/list response missing result.tools array".into());
            } else if duration_ms > f64::from(degraded_ms) {
                out.status = "degraded";
                out.reasons = vec!["slow"];
            }
            out
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn build_mcp_probe_log(
    request_uid: Uuid,
    started_at: DateTime<Utc>,
    checked_at: DateTime<Utc>,
    server: &McpServerConfig,
    rpc_method: &str,
    tool_name: Option<String>,
    request_bytes: i64,
    total_duration_ms: f64,
    out: McpProbeOutcome,
    probe_result: &Value,
) -> McpRequestLogRecord {
    McpRequestLogRecord {
        request_uid,
        parent_request_uid: None,
        attempt_index: 1,
        is_fallback: false,
        started_at,
        created_at: checked_at,
        mcp_endpoint_id: None,
        mcp_route_id: None,
        mcp_server_id: server.id.clone(),
        mcp_tool_id: None,
        call_kind: "probe".to_string(),
        transport_type: server.transport_type.as_str().to_string(),
        is_stream: out.is_stream,
        mcp_session_id: out.mcp_session_id,
        protocol_version: out.protocol_version,
        jsonrpc_id: Some("1".to_string()),
        rpc_method: rpc_method.to_string(),
        tool_name: tool_name.clone(),
        upstream_tool_name: tool_name,
        resource_uri: None,
        prompt_name: None,
        status_code: out.status_code,
        upstream_status_code: out.upstream_status_code,
        rpc_error_code: out.rpc_error_code,
        tool_is_error: out.tool_is_error,
        error_layer: out.error_layer,
        upstream_outcome: Some(out.upstream_outcome),
        downstream_status_code: None,
        downstream_outcome: None,
        request_bytes,
        response_bytes: out.response_bytes,
        stream_event_count: out.stream_event_count,
        total_duration_ms,
        gateway_overhead_ms: 0.0,
        binding_ms: 0.0,
        attempt_prep_ms: 0.0,
        session_init_ms: 0.0,
        upstream_first_byte_ms: out.first_byte_ms,
        script_state: json!({ "healthProbe": probe_result }),
        error_message: out.error_message,
        request_headers: None,
        request_body: None,
        response_body: None,
        stderr_excerpt: out.stderr_excerpt,
        truncated: false,
        billing_amount: None,
        billing_currency: None,
        billing_status: None,
        billing_details: None,
    }
}

async fn check_mcp(
    state: &AppState,
    pool: &PgPool,
    catalog: &Arc<crate::catalog::RuntimeCatalog>,
    job: &McpJob,
) -> Result<()> {
    let settings = McpSettings::get(pool).await?;
    if !settings.enabled || !settings.valid() {
        return Ok(());
    }
    let server = catalog
        .find_mcp_server(&job.mcp_server_id)
        .context("mcp probe target missing")?
        .clone();
    let (mode, rpc_method, tool_name, payload) =
        build_mcp_probe_spec(&server, &settings.probe_mode);
    let request_bytes =
        i64::try_from(serde_json::to_vec(&payload).map_or(0, |v| v.len())).unwrap_or(0);
    let started_at = Utc::now();
    let t_start = std::time::Instant::now();
    let timeout_u64 = u64::try_from(settings.timeout_ms)?;
    let probe_res = tokio::time::timeout(
        Duration::from_millis(timeout_u64),
        crate::mcp_gateway::pipeline::probe_server_with_hooks(
            state,
            &server,
            payload,
            rpc_method,
            timeout_u64,
        ),
    )
    .await;
    let total_duration_ms = t_start.elapsed().as_secs_f64() * 1000.0;
    let checked_at = Utc::now();
    let out = evaluate_mcp_probe(&probe_res, mode, total_duration_ms, settings.degraded_ms);
    let request_uid = Uuid::new_v4();
    let mut probe_result = json!({
        "status": out.status,
        "reasons": out.reasons,
        "mode": mode,
        "rpcMethod": rpc_method,
        "checkedAt": checked_at,
        "durationMs": total_duration_ms,
        "statusCode": out.upstream_status_code,
    });

    let counts = streak(&job.snapshot["streak"], out.status);
    let history_stats =
        load_mcp_probe_stats(pool, &server.id, out.status, total_duration_ms).await?;
    let mut action = run_mcp_health_hook(
        state,
        &server,
        job,
        request_uid,
        &probe_result,
        &counts,
        &history_stats,
    )
    .await;
    let snapshot = json!({
        "status": out.status,
        "checkedAt": checked_at,
        "streak": counts,
        "health": {
            "status": out.status,
            "durationMs": total_duration_ms,
            "checkedAt": checked_at,
            "healthyRate1h": history_stats[0]["healthyRate"],
            "healthyRate24h": history_stats[1]["healthyRate"],
            "consecutiveErrors": counts["error"],
            "probeMode": mode,
        }
    });
    let updated = update_mcp_health_row(
        pool,
        &server.id,
        job.lease,
        &snapshot,
        &action,
        catalog.revision(),
    )
    .await?;
    action["applied"] = json!(updated == 1);
    probe_result["decision"] = action;

    if let Some(writer) = &state.mcp_log_writer {
        writer.try_send(build_mcp_probe_log(
            request_uid,
            started_at,
            checked_at,
            &server,
            rpc_method,
            tool_name,
            request_bytes,
            total_duration_ms,
            out,
            &probe_result,
        ));
    }
    refresh_mcp(state, pool).await
}

async fn update_mcp_health_row(
    pool: &PgPool,
    server_id: &str,
    lease: Uuid,
    snapshot: &Value,
    action: &Value,
    revision: i64,
) -> Result<u64, sqlx::Error> {
    let res = sqlx::query(
        r"UPDATE mcp_server_health SET snapshot=$3,lease=NULL,lease_until=NULL,
          suspended_at=CASE $4::text WHEN 'suspend' THEN COALESCE(suspended_at,now()) WHEN 'resume' THEN NULL ELSE suspended_at END,
          reason=CASE $4 WHEN 'suspend' THEN $5 WHEN 'resume' THEN NULL ELSE reason END,
          script_id=CASE $4 WHEN 'suspend' THEN $6 WHEN 'resume' THEN NULL ELSE script_id END,
          script_name=CASE $4 WHEN 'suspend' THEN $7 WHEN 'resume' THEN NULL ELSE script_name END
          WHERE mcp_server_id=$1 AND lease=$2 AND lease_until>now() AND (SELECT revision FROM catalog_state)=$8",
    )
    .bind(server_id)
    .bind(lease)
    .bind(snapshot)
    .bind(action["kind"].as_str())
    .bind(action["reason"].as_str())
    .bind(action["scriptId"].as_str())
    .bind(action["scriptName"].as_str())
    .bind(revision)
    .execute(pool)
    .await?;
    Ok(res.rows_affected())
}

async fn load_mcp_probe_stats(
    pool: &PgPool,
    server_id: &str,
    status: &str,
    duration_ms: f64,
) -> Result<Vec<Value>, sqlx::Error> {
    sqlx::query_scalar(
        r"WITH samples AS (
            SELECT created_at,script_state->'healthProbe'->>'status' AS status,total_duration_ms AS duration
            FROM mcp_request_logs
            WHERE mcp_endpoint_id IS NULL AND mcp_server_id=$1 AND created_at>=now()-interval '24 hours'
            UNION ALL SELECT now(),$2,$3::float8)
          SELECT jsonb_build_object('total',count(*),'healthy',count(*) FILTER(WHERE status='healthy'),
            'degraded',count(*) FILTER(WHERE status='degraded'),'error',count(*) FILTER(WHERE status='error'),
            'healthyRate',avg((status='healthy')::int),'availabilityRate',avg((status<>'error')::int),'avgDurationMs',avg(duration))
          FROM samples CROSS JOIN (VALUES (1),(24)) t(hours)
          WHERE created_at>=now()-hours*interval '1 hour' GROUP BY hours ORDER BY hours",
    )
    .bind(server_id)
    .bind(status)
    .bind(duration_ms)
    .fetch_all(pool)
    .await
}

async fn run_mcp_health_hook(
    state: &AppState,
    server: &McpServerConfig,
    job: &McpJob,
    request_uid: Uuid,
    result: &Value,
    counts: &Value,
    history_stats: &[Value],
) -> Value {
    let ctx = json!({
        "request": { "requestId": request_uid },
        "server": server.to_entity_info(),
        "probe": result,
        "result": result,
        "previousStatus": job.snapshot["status"],
        "streak": counts,
        "stats": { "lastHour": history_stats[0], "last24Hours": history_stats[1] },
        "availability": {
            "suspended": job.suspended_at.is_some(),
            "suspendedAt": job.suspended_at,
            "reason": job.reason,
        },
    });
    let mut action = json!({ "kind": "continue" });
    for unit in server
        .compiled
        .units
        .iter()
        .filter(|u| u.hooks.iter().any(|h| h == "onMcpHealthCheck"))
    {
        match state
            .engine
            .execute_lifecycle_hook(unit, "onMcpHealthCheck", &ctx)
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
                action = json!({
                    "kind": v["kind"],
                    "reason": reason,
                    "scriptId": unit.id,
                    "scriptName": unit.name,
                });
                break;
            }
            Err(_) => {
                action["failed"] = json!(true);
                break;
            }
            _ => {}
        }
    }
    action
}
