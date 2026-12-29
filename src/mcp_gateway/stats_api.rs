//! Dual-domain overview, Core 5-dim monitoring, and MCP 6-dim monitoring HTTP APIs.

use std::collections::{BTreeMap, HashMap};

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::Row;

use crate::db::{local_stat_date, timezone_offset_secs};
use crate::service::api_error::ApiError;
use crate::state::AppState;

/// Registers dual-domain overview, Core monitoring, and MCP monitoring routes.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/stats/overview/mcp", get(mcp_overview_handler))
        .route(
            "/api/v1/stats/mcp-leaderboard",
            get(mcp_leaderboard_handler),
        )
        .route("/api/v1/stats/daily-mcp", get(daily_mcp_handler))
        .route(
            "/api/v1/stats/monitoring/core/usage",
            get(core_usage_handler),
        )
        .route("/api/v1/stats/monitoring/core/cost", get(core_cost_handler))
        .route(
            "/api/v1/stats/monitoring/core/errors",
            get(core_errors_handler),
        )
        .route("/api/v1/stats/monitoring/mcp/usage", get(mcp_usage_handler))
        .route(
            "/api/v1/stats/monitoring/mcp/performance",
            get(mcp_performance_handler),
        )
        .route(
            "/api/v1/stats/monitoring/mcp/forwarding",
            get(mcp_forwarding_handler),
        )
        .route(
            "/api/v1/stats/monitoring/mcp/errors",
            get(mcp_errors_handler),
        )
        .route("/api/v1/stats/monitoring/mcp/cost", get(mcp_cost_handler))
        .route(
            "/api/v1/stats/monitoring/mcp/sessions",
            get(mcp_sessions_handler),
        )
}

/// Time range query parameters matching `TimeRangePicker`.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RangeQuery {
    /// Preset range (`1h`, `6h`, `24h`, `7d`, `30d`, `90d`).
    #[serde(default)]
    range: Option<String>,
    /// Custom window start (RFC 3339).
    #[serde(default)]
    start_time: Option<DateTime<Utc>>,
    /// Custom window end (RFC 3339).
    #[serde(default)]
    end_time: Option<DateTime<Utc>>,
    /// Days window for overview/daily charts.
    #[serde(default)]
    days: Option<i64>,
    /// Leaderboard sort key.
    #[serde(default)]
    sort: Option<String>,
}

/// Resolves `(start_utc, end_utc, pg_trunc_unit)` from `RangeQuery`.
fn resolve_bounds(q: &RangeQuery) -> (DateTime<Utc>, DateTime<Utc>, &'static str) {
    let now = Utc::now();
    if let (Some(s), Some(e)) = (q.start_time, q.end_time)
        && s < e
    {
        let secs = (e - s).num_seconds();
        let unit = if secs <= 6 * 3600 {
            "minute"
        } else if secs <= 14 * 86_400 {
            "hour"
        } else {
            "day"
        };
        return (s, e, unit);
    }
    let (secs, unit) = match q.range.as_deref() {
        Some("1h") => (3600, "minute"),
        Some("6h") => (6 * 3600, "hour"),
        Some("24h") => (86_400, "hour"),
        Some("7d") => (7 * 86_400, "hour"),
        Some("90d") => (90 * 86_400, "day"),
        _ => (30 * 86_400, "day"),
    };
    (now - Duration::seconds(secs), now, unit)
}

/// Converts a `Result<Value, ApiError>` into an HTTP JSON response.
fn to_resp(res: Result<Value, ApiError>) -> Response {
    match res {
        Ok(val) => Json(val).into_response(),
        Err(err) => err.into_response(),
    }
}

/// Internal error helper; logs details server-side and returns a safe generic message.
fn err_internal(msg: impl Into<String>) -> ApiError {
    tracing::error!(detail = %msg.into(), "mcp stats internal error");
    ApiError::with_message(
        StatusCode::INTERNAL_SERVER_ERROR,
        "internal_error",
        "Internal server error",
    )
}

/// Extracts the configured PostgreSQL pool or returns 503 `service_unavailable`.
fn require_pool(state: &AppState) -> Result<&sqlx::PgPool, ApiError> {
    state.db_pool.as_ref().ok_or_else(|| {
        ApiError::with_message(
            StatusCode::SERVICE_UNAVAILABLE,
            "service_unavailable",
            "PostgreSQL is not configured",
        )
    })
}

/// `GET /api/v1/stats/overview/mcp`: MCP summary KPIs, 53-week daily calls, and cost totals.
#[allow(clippy::too_many_lines)]
pub(crate) async fn query_mcp_overview(
    state: &AppState,
    q: &RangeQuery,
) -> Result<Value, ApiError> {
    let pool = require_pool(state)?;
    let tz_offset = timezone_offset_secs(&state.config.ui.timezone);
    let today = local_stat_date(Utc::now(), tz_offset);
    let days = q.days.unwrap_or(365).clamp(1, 371);
    let start_date = today - Duration::days(days - 1);

    let res: Result<Value, ApiError> = async {
        let sum_row = sqlx::query(
            "SELECT COALESCE(SUM(call_count), 0)::BIGINT AS total_calls, \
                    COALESCE(SUM(success_count), 0)::BIGINT AS success_calls, \
                    COALESCE(SUM(transport_error_count), 0)::BIGINT AS transport_errors, \
                    COALESCE(SUM(rpc_error_count), 0)::BIGINT AS rpc_errors, \
                    COALESCE(SUM(tool_error_count), 0)::BIGINT AS tool_errors, \
                    COALESCE(SUM(request_bytes + response_bytes), 0)::BIGINT AS total_bytes, \
                    COALESCE(SUM(sum_duration_ms), 0)::DOUBLE PRECISION AS sum_duration_ms \
             FROM daily_mcp_stats WHERE stat_date >= $1",
        )
        .bind(start_date)
        .fetch_one(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?;

        let today_calls: i64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(call_count), 0)::BIGINT FROM daily_mcp_stats WHERE stat_date = $1",
        )
        .bind(today)
        .fetch_one(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?;

        let recent_calls: i64 = sqlx::query_scalar(
            "SELECT COUNT(*)::BIGINT FROM business_mcp_request_logs WHERE created_at >= NOW() - INTERVAL '5 minutes'",
        )
        .fetch_one(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?;

        let cost_rows = sqlx::query(
            "SELECT currency, COALESCE(SUM(total_amount), 0)::DOUBLE PRECISION AS amount \
             FROM daily_mcp_cost_stats WHERE stat_date >= $1 GROUP BY currency ORDER BY amount DESC",
        )
        .bind(start_date)
        .fetch_all(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?;

        let daily_rows = sqlx::query(
            "SELECT stat_date, COALESCE(SUM(call_count), 0)::BIGINT AS calls, \
                    COALESCE(SUM(success_count), 0)::BIGINT AS success_calls \
             FROM daily_mcp_stats WHERE stat_date >= $1 GROUP BY stat_date ORDER BY stat_date ASC",
        )
        .bind(start_date)
        .fetch_all(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?;

        let total_calls: i64 = sum_row.get("total_calls");
        let success_calls: i64 = sum_row.get("success_calls");
        let sum_dur: f64 = sum_row.get("sum_duration_ms");
        #[allow(clippy::cast_precision_loss)]
        let avg_duration_ms = if total_calls > 0 {
            sum_dur / total_calls as f64
        } else {
            0.0
        };
        #[allow(clippy::cast_precision_loss)]
        let current_rpm = (recent_calls as f64) / 5.0;

        let cost_totals: Vec<Value> = cost_rows
            .into_iter()
            .map(|r| {
                json!({
                    "currency": r.get::<String, _>("currency"),
                    "amount": r.get::<f64, _>("amount"),
                })
            })
            .collect();

        let days_data: Vec<Value> = daily_rows
            .into_iter()
            .map(|r| {
                json!({
                    "date": r.get::<NaiveDate, _>("stat_date"),
                    "callCount": r.get::<i64, _>("calls"),
                    "successCount": r.get::<i64, _>("success_calls"),
                })
            })
            .collect();

        Ok(json!({
            "summary": {
                "totalCalls": total_calls,
                "todayCalls": today_calls,
                "successCalls": success_calls,
                "errorCalls": total_calls - success_calls,
                "transportErrors": sum_row.get::<i64, _>("transport_errors"),
                "rpcErrors": sum_row.get::<i64, _>("rpc_errors"),
                "toolErrors": sum_row.get::<i64, _>("tool_errors"),
                "totalBytes": sum_row.get::<i64, _>("total_bytes"),
                "avgDurationMs": avg_duration_ms,
                "currentRpm": current_rpm,
                "costTotals": cost_totals,
            },
            "days": days_data,
        }))
    }
    .await;
    res
}

/// HTTP handler for MCP overview metrics.
async fn mcp_overview_handler(
    State(state): State<AppState>,
    Query(q): Query<RangeQuery>,
) -> Response {
    to_resp(query_mcp_overview(&state, &q).await)
}

/// `GET /api/v1/stats/mcp-leaderboard`: Top MCP servers and tools.
pub(crate) async fn query_mcp_leaderboard(
    state: &AppState,
    q: &RangeQuery,
) -> Result<Value, ApiError> {
    let pool = require_pool(state)?;
    let catalog = state.catalog.load_full();
    let tz_offset = timezone_offset_secs(&state.config.ui.timezone);
    let today = local_stat_date(Utc::now(), tz_offset);
    let days = q.days.unwrap_or(30).clamp(1, 365);
    let start_date = today - Duration::days(days - 1);
    let order_by = match q.sort.as_deref() {
        Some("latency") => "avg_duration_ms ASC",
        Some("success_rate") => "success_rate DESC, call_count DESC",
        _ => "call_count DESC",
    };

    let res: Result<Value, ApiError> = async {
        let sql = format!(
            "SELECT mcp_server_id, tool_name, \
                    COALESCE(SUM(call_count), 0)::BIGINT AS call_count, \
                    COALESCE(SUM(success_count), 0)::BIGINT AS success_count, \
                    COALESCE(SUM(request_bytes + response_bytes), 0)::BIGINT AS total_bytes, \
                    CASE WHEN SUM(call_count) > 0 THEN SUM(sum_duration_ms) / SUM(call_count) ELSE 0 END AS avg_duration_ms, \
                    CASE WHEN SUM(call_count) > 0 THEN (SUM(success_count)::DOUBLE PRECISION * 100.0 / SUM(call_count)) ELSE 100.0 END AS success_rate \
             FROM daily_mcp_stats \
             WHERE stat_date >= $1 \
             GROUP BY mcp_server_id, tool_name \
             ORDER BY {order_by} \
             LIMIT 12"
        );
        let rows = sqlx::query(&sql)
            .bind(start_date)
            .fetch_all(pool)
            .await
            .map_err(|e| err_internal(e.to_string()))?;

        let items: Vec<Value> = rows
            .into_iter()
            .map(|r| {
                let srv_id = r.get::<String, _>("mcp_server_id");
                let (srv_slug, srv_name, srv_icon, _) = catalog.directory.mcp_server_display(&srv_id);
                json!({
                    "mcpServerId": srv_id,
                    "mcpServerSlug": srv_slug,
                    "mcpServerName": srv_name,
                    "mcpServerIcon": srv_icon,
                    "toolName": r.get::<String, _>("tool_name"),
                    "callCount": r.get::<i64, _>("call_count"),
                    "successCount": r.get::<i64, _>("success_count"),
                    "totalBytes": r.get::<i64, _>("total_bytes"),
                    "avgDurationMs": r.get::<f64, _>("avg_duration_ms"),
                    "successRate": r.get::<f64, _>("success_rate"),
                })
            })
            .collect();
        Ok(json!(items))
    }
    .await;
    res
}

/// HTTP handler for MCP leaderboard metrics.
async fn mcp_leaderboard_handler(
    State(state): State<AppState>,
    Query(q): Query<RangeQuery>,
) -> Response {
    to_resp(query_mcp_leaderboard(&state, &q).await)
}

/// `GET /api/v1/stats/daily-mcp`: Daily MCP call counts stacked by server.
pub(crate) async fn query_daily_mcp(state: &AppState, q: &RangeQuery) -> Result<Value, ApiError> {
    let pool = require_pool(state)?;
    let catalog = state.catalog.load_full();
    let tz_offset = timezone_offset_secs(&state.config.ui.timezone);
    let today = local_stat_date(Utc::now(), tz_offset);
    let days = q.days.unwrap_or(30).clamp(1, 365);
    let start_date = today - Duration::days(days - 1);

    let res: Result<Value, ApiError> = async {
        let rows = sqlx::query(
            "SELECT stat_date, mcp_server_id, COALESCE(SUM(call_count), 0)::BIGINT AS calls \
             FROM daily_mcp_stats WHERE stat_date >= $1 \
             GROUP BY stat_date, mcp_server_id ORDER BY stat_date ASC, calls DESC",
        )
        .bind(start_date)
        .fetch_all(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?;

        let mut by_date: HashMap<NaiveDate, Vec<Value>> = HashMap::new();
        for r in rows {
            let d = r.get::<NaiveDate, _>("stat_date");
            let srv_id = r.get::<String, _>("mcp_server_id");
            let (srv_slug, srv_name, srv_icon, _) = catalog.directory.mcp_server_display(&srv_id);
            by_date.entry(d).or_default().push(json!({
                "serverId": srv_id,
                "serverSlug": srv_slug,
                "serverName": srv_name,
                "serverIcon": srv_icon,
                "calls": r.get::<i64, _>("calls"),
            }));
        }

        let mut out = Vec::new();
        for offset in 0..days {
            let d = start_date + Duration::days(offset);
            let servers = by_date.remove(&d).unwrap_or_default();
            let total: i64 = servers
                .iter()
                .filter_map(|v| v.get("calls").and_then(Value::as_i64))
                .sum();
            out.push(json!({
                "date": d,
                "totalCalls": total,
                "servers": servers,
            }));
        }
        Ok(json!(out))
    }
    .await;
    res
}

/// HTTP handler for daily MCP metrics.
async fn daily_mcp_handler(State(state): State<AppState>, Query(q): Query<RangeQuery>) -> Response {
    to_resp(query_daily_mcp(&state, &q).await)
}

/// `GET /api/v1/stats/monitoring/core/usage`: Cross-domain Core traffic & gateway overhead.
#[allow(clippy::too_many_lines)]
pub(crate) async fn query_core_usage(state: &AppState, q: &RangeQuery) -> Result<Value, ApiError> {
    let pool = require_pool(state)?;
    let (start_utc, end_utc, unit) = resolve_bounds(q);
    let catalog = state.catalog.load_full();

    let res: Result<Value, ApiError> = async {
        let model_rows = sqlx::query(
            "SELECT date_trunc($1, created_at) AS bucket, COUNT(*)::BIGINT AS cnt, \
                    COALESCE(AVG(gateway_overhead_ms), 0)::DOUBLE PRECISION AS overhead \
             FROM business_request_logs WHERE created_at >= $2 AND created_at < $3 GROUP BY bucket ORDER BY bucket ASC",
        )
        .bind(unit)
        .bind(start_utc)
        .bind(end_utc)
        .fetch_all(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?;

        let mcp_rows = sqlx::query(
            "SELECT date_trunc($1, created_at) AS bucket, COUNT(*)::BIGINT AS cnt, \
                    COALESCE(AVG(gateway_overhead_ms), 0)::DOUBLE PRECISION AS overhead \
             FROM business_mcp_request_logs WHERE created_at >= $2 AND created_at < $3 GROUP BY bucket ORDER BY bucket ASC",
        )
        .bind(unit)
        .bind(start_utc)
        .bind(end_utc)
        .fetch_all(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?;

        let mut map: std::collections::BTreeMap<DateTime<Utc>, (i64, i64, f64, f64)> =
            std::collections::BTreeMap::new();
        let mut total_model = 0i64;
        let mut total_mcp = 0i64;
        for r in model_rows {
            let b: DateTime<Utc> = r.get("bucket");
            let c: i64 = r.get("cnt");
            let o: f64 = r.get("overhead");
            total_model += c;
            let entry = map.entry(b).or_insert((0, 0, 0.0, 0.0));
            entry.0 = c;
            entry.2 = o;
        }
        for r in mcp_rows {
            let b: DateTime<Utc> = r.get("bucket");
            let c: i64 = r.get("cnt");
            let o: f64 = r.get("overhead");
            total_mcp += c;
            let entry = map.entry(b).or_insert((0, 0, 0.0, 0.0));
            entry.1 = c;
            entry.3 = o;
        }

        let buckets: Vec<Value> = map
            .into_iter()
            .map(|(ts, (m, c, mo, co))| {
                json!({
                    "label": ts.format(if unit == "day" { "%m-%d" } else { "%m-%d %H:%M" }).to_string(),
                    "modelRequests": m,
                    "mcpCalls": c,
                    "totalRequests": m + c,
                    "modelOverheadMs": mo,
                    "mcpOverheadMs": co,
                })
            })
            .collect();

        let top_consumers_model = sqlx::query(
            "SELECT project_id AS id, COUNT(*)::BIGINT AS cnt FROM business_request_logs \
             WHERE created_at >= $1 AND created_at < $2 GROUP BY project_id ORDER BY cnt DESC LIMIT 6",
        )
        .bind(start_utc)
        .bind(end_utc)
        .fetch_all(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?;

        let top_consumers_mcp = sqlx::query(
            "SELECT mcp_endpoint_id AS id, COUNT(*)::BIGINT AS cnt FROM business_mcp_request_logs \
             WHERE created_at >= $1 AND created_at < $2 GROUP BY mcp_endpoint_id ORDER BY cnt DESC LIMIT 6",
        )
        .bind(start_utc)
        .bind(end_utc)
        .fetch_all(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?;

        let mut consumers = Vec::new();
        for r in top_consumers_model {
            let id: String = r.get("id");
            let (_, name, icon, _) = catalog.directory.project_display(&id);
            consumers.push(json!({
                "id": id, "name": name, "icon": icon, "domain": "model", "count": r.get::<i64, _>("cnt")
            }));
        }
        for r in top_consumers_mcp {
            let id: String = r.get("id");
            let (_, name, icon, _) = catalog.directory.mcp_endpoint_display(&id);
            consumers.push(json!({
                "id": id, "name": name, "icon": icon, "domain": "mcp", "count": r.get::<i64, _>("cnt")
            }));
        }
        consumers.sort_by(|a, b| {
            b.get("count")
                .and_then(Value::as_i64)
                .cmp(&a.get("count").and_then(Value::as_i64))
        });

        Ok(json!({
            "summary": {
                "totalRequests": total_model + total_mcp,
                "modelRequests": total_model,
                "mcpCalls": total_mcp,
            },
            "buckets": buckets,
            "topConsumers": consumers,
        }))
    }
    .await;
    res
}

/// HTTP handler for Core cross-domain usage metrics.
async fn core_usage_handler(
    State(state): State<AppState>,
    Query(q): Query<RangeQuery>,
) -> Response {
    to_resp(query_core_usage(&state, &q).await)
}

/// `GET /api/v1/stats/monitoring/core/cost`: Cross-domain Core cost breakdown.
pub(crate) async fn query_core_cost(state: &AppState, q: &RangeQuery) -> Result<Value, ApiError> {
    let pool = require_pool(state)?;
    let (start_utc, end_utc, _) = resolve_bounds(q);
    let tz_offset = timezone_offset_secs(&state.config.ui.timezone);
    let start_date = local_stat_date(start_utc, tz_offset);
    let end_date = local_stat_date(end_utc, tz_offset);

    let res: Result<Value, ApiError> = async {
        let rows = sqlx::query(
            "SELECT stat_date, domain, currency, COALESCE(SUM(total_amount), 0)::DOUBLE PRECISION AS amount \
             FROM daily_gateway_cost_v \
             WHERE stat_date >= $1 AND stat_date <= $2 \
             GROUP BY stat_date, domain, currency ORDER BY stat_date ASC",
        )
        .bind(start_date)
        .bind(end_date)
        .fetch_all(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?;

        let mut map: std::collections::BTreeMap<NaiveDate, (f64, f64)> =
            std::collections::BTreeMap::new();
        let mut total_model = 0.0f64;
        let mut total_mcp = 0.0f64;
        for r in rows {
            let d: NaiveDate = r.get("stat_date");
            let dom: String = r.get("domain");
            let amt: f64 = r.get("amount");
            let e = map.entry(d).or_insert((0.0, 0.0));
            if dom == "model" {
                e.0 += amt;
                total_model += amt;
            } else {
                e.1 += amt;
                total_mcp += amt;
            }
        }

        let buckets: Vec<Value> = map
            .into_iter()
            .map(|(d, (m, c))| {
                json!({
                    "label": d.format("%m-%d").to_string(),
                    "modelCost": m,
                    "mcpCost": c,
                    "totalCost": m + c,
                })
            })
            .collect();

        Ok(json!({
            "summary": {
                "totalCost": total_model + total_mcp,
                "modelCost": total_model,
                "mcpCost": total_mcp,
            },
            "buckets": buckets,
        }))
    }
    .await;
    res
}

/// HTTP handler for Core cross-domain cost metrics.
async fn core_cost_handler(State(state): State<AppState>, Query(q): Query<RangeQuery>) -> Response {
    to_resp(query_core_cost(&state, &q).await)
}

/// `GET /api/v1/stats/monitoring/core/errors`: Cross-domain Core error comparison.
pub(crate) async fn query_core_errors(state: &AppState, q: &RangeQuery) -> Result<Value, ApiError> {
    let pool = require_pool(state)?;
    let (start_utc, end_utc, unit) = resolve_bounds(q);

    let res: Result<Value, ApiError> = async {
        let model_rows = sqlx::query(
            "SELECT date_trunc($1, created_at) AS bucket, \
                    COUNT(*)::BIGINT AS total, \
                    COUNT(*) FILTER (WHERE status_code >= 400)::BIGINT AS errs \
             FROM business_request_logs WHERE created_at >= $2 AND created_at < $3 GROUP BY bucket ORDER BY bucket ASC",
        )
        .bind(unit)
        .bind(start_utc)
        .bind(end_utc)
        .fetch_all(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?;

        let mcp_rows = sqlx::query(
            "SELECT date_trunc($1, created_at) AS bucket, \
                    COUNT(*)::BIGINT AS total, \
                    COUNT(*) FILTER (WHERE error_layer IS NOT NULL)::BIGINT AS errs \
             FROM business_mcp_request_logs WHERE created_at >= $2 AND created_at < $3 GROUP BY bucket ORDER BY bucket ASC",
        )
        .bind(unit)
        .bind(start_utc)
        .bind(end_utc)
        .fetch_all(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?;

        let mut map: std::collections::BTreeMap<DateTime<Utc>, (i64, i64, i64, i64)> =
            std::collections::BTreeMap::new();
        let (mut m_tot, mut m_err, mut c_tot, mut c_err) = (0, 0, 0, 0);
        for r in model_rows {
            let b: DateTime<Utc> = r.get("bucket");
            let t: i64 = r.get("total");
            let e: i64 = r.get("errs");
            m_tot += t;
            m_err += e;
            let entry = map.entry(b).or_insert((0, 0, 0, 0));
            entry.0 = t;
            entry.1 = e;
        }
        for r in mcp_rows {
            let b: DateTime<Utc> = r.get("bucket");
            let t: i64 = r.get("total");
            let e: i64 = r.get("errs");
            c_tot += t;
            c_err += e;
            let entry = map.entry(b).or_insert((0, 0, 0, 0));
            entry.2 = t;
            entry.3 = e;
        }

        let buckets: Vec<Value> = map
            .into_iter()
            .map(|(ts, (_, me, _, ce))| {
                json!({
                    "label": ts.format(if unit == "day" { "%m-%d" } else { "%m-%d %H:%M" }).to_string(),
                    "modelErrors": me,
                    "mcpErrors": ce,
                    "totalErrors": me + ce,
                })
            })
            .collect();

        Ok(json!({
            "summary": {
                "totalRequests": m_tot + c_tot,
                "totalErrors": m_err + c_err,
                "modelErrors": m_err,
                "mcpErrors": c_err,
            },
            "buckets": buckets,
        }))
    }
    .await;
    res
}

/// HTTP handler for Core cross-domain error metrics.
async fn core_errors_handler(
    State(state): State<AppState>,
    Query(q): Query<RangeQuery>,
) -> Response {
    to_resp(query_core_errors(&state, &q).await)
}

/// `GET /api/v1/stats/monitoring/mcp/usage`: MCP Calls, Protocols, Hot Tools, and Payload Bytes.
#[allow(clippy::too_many_lines)]
pub(crate) async fn query_mcp_usage(state: &AppState, q: &RangeQuery) -> Result<Value, ApiError> {
    let pool = require_pool(state)?;
    let (start_utc, end_utc, unit) = resolve_bounds(q);
    let catalog = state.catalog.load_full();

    let res: Result<Value, ApiError> = async {
        let rows = sqlx::query(
            "SELECT date_trunc($1, created_at) AS bucket, \
                    COUNT(*) FILTER (WHERE call_kind = 'business')::BIGINT AS biz_calls, \
                    COUNT(*) FILTER (WHERE call_kind = 'protocol')::BIGINT AS proto_calls, \
                    COALESCE(SUM(request_bytes), 0)::BIGINT AS req_bytes, \
                    COALESCE(SUM(response_bytes), 0)::BIGINT AS resp_bytes \
             FROM mcp_request_logs \
             WHERE mcp_endpoint_id IS NOT NULL AND created_at >= $2 AND created_at < $3 \
             GROUP BY bucket ORDER BY bucket ASC",
        )
        .bind(unit)
        .bind(start_utc)
        .bind(end_utc)
        .fetch_all(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?;

        let mut total_biz = 0i64;
        let mut total_proto = 0i64;
        let mut total_bytes = 0i64;
        let buckets: Vec<Value> = rows
            .into_iter()
            .map(|r| {
                let ts: DateTime<Utc> = r.get("bucket");
                let biz: i64 = r.get("biz_calls");
                let proto: i64 = r.get("proto_calls");
                let rq: i64 = r.get("req_bytes");
                let rp: i64 = r.get("resp_bytes");
                total_biz += biz;
                total_proto += proto;
                total_bytes += rq + rp;
                json!({
                    "label": ts.format(if unit == "day" { "%m-%d" } else { "%m-%d %H:%M" }).to_string(),
                    "businessCalls": biz,
                    "protocolCalls": proto,
                    "requestBytes": rq,
                    "responseBytes": rp,
                })
            })
            .collect();

        let by_transport = sqlx::query(
            "SELECT transport_type AS name, COUNT(*)::BIGINT AS cnt FROM business_mcp_request_logs \
             WHERE created_at >= $1 AND created_at < $2 GROUP BY transport_type ORDER BY cnt DESC",
        )
        .bind(start_utc)
        .bind(end_utc)
        .fetch_all(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?
        .into_iter()
        .map(|r| json!({ "name": r.get::<String, _>("name"), "count": r.get::<i64, _>("cnt") }))
        .collect::<Vec<_>>();

        let by_method = sqlx::query(
            "SELECT rpc_method AS name, COUNT(*)::BIGINT AS cnt FROM mcp_request_logs \
             WHERE mcp_endpoint_id IS NOT NULL AND created_at >= $1 AND created_at < $2 GROUP BY rpc_method ORDER BY cnt DESC",
        )
        .bind(start_utc)
        .bind(end_utc)
        .fetch_all(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?
        .into_iter()
        .map(|r| json!({ "name": r.get::<String, _>("name"), "count": r.get::<i64, _>("cnt") }))
        .collect::<Vec<_>>();

        let top_tools = sqlx::query(
            "SELECT mcp_server_id, COALESCE(upstream_tool_name, rpc_method) AS tool, \
                    COUNT(*)::BIGINT AS cnt, COALESCE(AVG(response_bytes), 0)::DOUBLE PRECISION AS avg_resp_bytes \
             FROM business_mcp_request_logs \
             WHERE created_at >= $1 AND created_at < $2 \
             GROUP BY mcp_server_id, tool ORDER BY cnt DESC LIMIT 10",
        )
        .bind(start_utc)
        .bind(end_utc)
        .fetch_all(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?
        .into_iter()
        .map(|r| {
            let srv_id: String = r.get("mcp_server_id");
            let (srv_slug, srv_name, srv_icon, _) = catalog.directory.mcp_server_display(&srv_id);
            json!({
                "serverId": srv_id,
                "serverSlug": srv_slug,
                "serverName": srv_name,
                "serverIcon": srv_icon,
                "toolName": r.get::<String, _>("tool"),
                "count": r.get::<i64, _>("cnt"),
                "avgResponseBytes": r.get::<f64, _>("avg_resp_bytes"),
            })
        })
        .collect::<Vec<_>>();

        Ok(json!({
            "summary": {
                "businessCalls": total_biz,
                "protocolCalls": total_proto,
                "totalBytes": total_bytes,
            },
            "buckets": buckets,
            "byTransport": by_transport,
            "byMethod": by_method,
            "topTools": top_tools,
        }))
    }
    .await;
    res
}

/// HTTP handler for MCP usage monitoring metrics.
async fn mcp_usage_handler(State(state): State<AppState>, Query(q): Query<RangeQuery>) -> Response {
    to_resp(query_mcp_usage(&state, &q).await)
}

/// Floors a UTC timestamp to the start of its minute, hour, or day bucket.
fn floor_mcp_bucket(ts: DateTime<Utc>, unit: &str) -> DateTime<Utc> {
    let unit_secs = match unit {
        "minute" => 60,
        "hour" => 3_600,
        _ => 86_400,
    };
    let floored = ts.timestamp().div_euclid(unit_secs) * unit_secs;
    DateTime::from_timestamp(floored, 0).unwrap_or(ts)
}

/// Expands sparse MCP performance rows into continuous buckets with null gaps.
fn expand_mcp_performance_buckets(
    rows: Vec<sqlx::postgres::PgRow>,
    start_utc: DateTime<Utc>,
    end_utc: DateTime<Utc>,
    unit: &str,
) -> Vec<Value> {
    let mut observed: BTreeMap<DateTime<Utc>, Value> = BTreeMap::new();
    for r in rows {
        let ts = floor_mcp_bucket(r.get("bucket"), unit);
        observed.insert(
            ts,
            json!({
                "avgMs": r.get::<f64, _>("avg_ms"),
                "p50Ms": r.get::<f64, _>("p50"),
                "p90Ms": r.get::<f64, _>("p90"),
                "p95Ms": r.get::<f64, _>("p95"),
                "p99Ms": r.get::<f64, _>("p99"),
                "sessionInitMs": r.get::<f64, _>("init_ms"),
                "gatewayOverheadMs": r.get::<f64, _>("gw_ms"),
                "upstreamFirstByteMs": r.get::<f64, _>("fb_ms"),
            }),
        );
    }
    let step = match unit {
        "minute" => Duration::minutes(1),
        "hour" => Duration::hours(1),
        _ => Duration::days(1),
    };
    let mut buckets = Vec::new();
    let mut cursor = floor_mcp_bucket(start_utc, unit);
    let last = floor_mcp_bucket(end_utc, unit);
    while cursor <= last {
        let label = cursor
            .format(if unit == "day" {
                "%m-%d"
            } else {
                "%m-%d %H:%M"
            })
            .to_string();
        let mut point = observed.remove(&cursor).unwrap_or_else(|| {
            json!({
                "avgMs": null,
                "p50Ms": null,
                "p90Ms": null,
                "p95Ms": null,
                "p99Ms": null,
                "sessionInitMs": null,
                "gatewayOverheadMs": null,
                "upstreamFirstByteMs": null,
            })
        });
        if let Value::Object(map) = &mut point {
            map.insert("label".to_string(), Value::String(label));
        }
        buckets.push(point);
        cursor += step;
    }
    buckets
}

/// `GET /api/v1/stats/monitoring/mcp/performance`: Latency percentiles & stage breakdown.
pub(crate) async fn query_mcp_performance(
    state: &AppState,
    q: &RangeQuery,
) -> Result<Value, ApiError> {
    let pool = require_pool(state)?;
    let (start_utc, end_utc, unit) = resolve_bounds(q);
    let catalog = state.catalog.load_full();

    let res: Result<Value, ApiError> = async {
        let rows = sqlx::query(
            "SELECT date_trunc($1, created_at) AS bucket, \
                    COALESCE(AVG(total_duration_ms), 0)::DOUBLE PRECISION AS avg_ms, \
                    COALESCE(PERCENTILE_CONT(0.50) WITHIN GROUP (ORDER BY total_duration_ms), 0)::DOUBLE PRECISION AS p50, \
                    COALESCE(PERCENTILE_CONT(0.90) WITHIN GROUP (ORDER BY total_duration_ms), 0)::DOUBLE PRECISION AS p90, \
                    COALESCE(PERCENTILE_CONT(0.95) WITHIN GROUP (ORDER BY total_duration_ms), 0)::DOUBLE PRECISION AS p95, \
                    COALESCE(PERCENTILE_CONT(0.99) WITHIN GROUP (ORDER BY total_duration_ms), 0)::DOUBLE PRECISION AS p99, \
                    COALESCE(AVG(session_init_ms), 0)::DOUBLE PRECISION AS init_ms, \
                    COALESCE(AVG(gateway_overhead_ms), 0)::DOUBLE PRECISION AS gw_ms, \
                    COALESCE(AVG(upstream_first_byte_ms), 0)::DOUBLE PRECISION AS fb_ms \
             FROM business_mcp_request_logs WHERE created_at >= $2 AND created_at < $3 GROUP BY bucket ORDER BY bucket ASC",
        )
        .bind(unit)
        .bind(start_utc)
        .bind(end_utc)
        .fetch_all(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?;

        let buckets = expand_mcp_performance_buckets(rows, start_utc, end_utc, unit);

        let by_server = sqlx::query(
            "SELECT mcp_server_id, COUNT(*)::BIGINT AS cnt, \
                    COALESCE(AVG(total_duration_ms), 0)::DOUBLE PRECISION AS avg_ms, \
                    COALESCE(PERCENTILE_CONT(0.50) WITHIN GROUP (ORDER BY total_duration_ms), 0)::DOUBLE PRECISION AS p50, \
                    COALESCE(PERCENTILE_CONT(0.95) WITHIN GROUP (ORDER BY total_duration_ms), 0)::DOUBLE PRECISION AS p95 \
             FROM business_mcp_request_logs WHERE created_at >= $1 AND created_at < $2 GROUP BY mcp_server_id ORDER BY p95 DESC, cnt DESC",
        )
        .bind(start_utc)
        .bind(end_utc)
        .fetch_all(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?
        .into_iter()
        .map(|r| {
            let srv_id: String = r.get("mcp_server_id");
            let (slug, name, icon, _) = catalog.directory.mcp_server_display(&srv_id);
            json!({
                "serverId": srv_id,
                "serverSlug": slug,
                "serverName": name,
                "serverIcon": icon,
                "calls": r.get::<i64, _>("cnt"),
                "avgMs": r.get::<f64, _>("avg_ms"),
                "p50Ms": r.get::<f64, _>("p50"),
                "p95Ms": r.get::<f64, _>("p95"),
            })
        })
        .collect::<Vec<_>>();

        Ok(json!({ "buckets": buckets, "byServer": by_server }))
    }
    .await;
    res
}

/// HTTP handler for MCP performance monitoring metrics.
async fn mcp_performance_handler(
    State(state): State<AppState>,
    Query(q): Query<RangeQuery>,
) -> Response {
    to_resp(query_mcp_performance(&state, &q).await)
}

/// `GET /api/v1/stats/monitoring/mcp/forwarding`: Endpoint -> Server mappings & fallback stats.
pub(crate) async fn query_mcp_forwarding(
    state: &AppState,
    q: &RangeQuery,
) -> Result<Value, ApiError> {
    let pool = require_pool(state)?;
    let (start_utc, end_utc, _) = resolve_bounds(q);
    let catalog = state.catalog.load_full();

    let res: Result<Value, ApiError> = async {
        let rows = sqlx::query(
            "SELECT mcp_endpoint_id, mcp_server_id, COUNT(*)::BIGINT AS calls, \
                    COUNT(*) FILTER (WHERE is_fallback)::BIGINT AS fallbacks, \
                    COUNT(*) FILTER (WHERE error_layer IS NULL)::BIGINT AS successes \
             FROM business_mcp_request_logs \
             WHERE created_at >= $1 AND created_at < $2 \
             GROUP BY mcp_endpoint_id, mcp_server_id ORDER BY calls DESC",
        )
        .bind(start_utc)
        .bind(end_utc)
        .fetch_all(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?;

        let mut total_calls = 0i64;
        let mut total_fallbacks = 0i64;
        let mappings: Vec<Value> = rows
            .into_iter()
            .map(|r| {
                let ep_id: String = r.get("mcp_endpoint_id");
                let srv_id: String = r.get("mcp_server_id");
                let calls: i64 = r.get("calls");
                let fb: i64 = r.get("fallbacks");
                let ok: i64 = r.get("successes");
                total_calls += calls;
                total_fallbacks += fb;
                let (ep_slug, ep_name, ep_icon, _) = catalog.directory.mcp_endpoint_display(&ep_id);
                let (srv_slug, srv_name, srv_icon, _) = catalog.directory.mcp_server_display(&srv_id);
                json!({
                    "endpointId": ep_id, "endpointSlug": ep_slug, "endpointName": ep_name, "endpointIcon": ep_icon,
                    "serverId": srv_id, "serverSlug": srv_slug, "serverName": srv_name, "serverIcon": srv_icon,
                    "calls": calls, "fallbacks": fb, "successes": ok,
                })
            })
            .collect();

        let route_bindings: usize = catalog
            .mcp_routes
            .iter()
            .filter(|r| r.enabled)
            .map(|r| {
                r.compiled
                    .mcp_bindings
                    .iter()
                    .filter(|b| b.enabled)
                    .count()
            })
            .sum();
        let active_bindings = if route_bindings > 0 {
            route_bindings
        } else {
            catalog.mcp_endpoints.iter().map(|e| e.bindings.len()).sum()
        };

        Ok(json!({
            "summary": {
                "totalCalls": total_calls,
                "fallbackCalls": total_fallbacks,
                "activeBindings": active_bindings,
                "activeRoutes": catalog.mcp_routes.iter().filter(|r| r.enabled).count(),
            },
            "mappings": mappings,
        }))
    }
    .await;
    res
}

/// HTTP handler for MCP forwarding matrix metrics.
async fn mcp_forwarding_handler(
    State(state): State<AppState>,
    Query(q): Query<RangeQuery>,
) -> Response {
    to_resp(query_mcp_forwarding(&state, &q).await)
}

/// `GET /api/v1/stats/monitoring/mcp/errors`: Three-layer error model (transport / jsonrpc / tool).
pub(crate) async fn query_mcp_errors(state: &AppState, q: &RangeQuery) -> Result<Value, ApiError> {
    let pool = require_pool(state)?;
    let (start_utc, end_utc, unit) = resolve_bounds(q);
    let catalog = state.catalog.load_full();

    let res: Result<Value, ApiError> = async {
        let rows = sqlx::query(
            "SELECT date_trunc($1, created_at) AS bucket, \
                    COUNT(*) FILTER (WHERE error_layer IN ('transport', 'gateway'))::BIGINT AS transport_err, \
                    COUNT(*) FILTER (WHERE error_layer = 'jsonrpc')::BIGINT AS rpc_err, \
                    COUNT(*) FILTER (WHERE error_layer = 'tool')::BIGINT AS tool_err \
             FROM business_mcp_request_logs WHERE created_at >= $2 AND created_at < $3 GROUP BY bucket ORDER BY bucket ASC",
        )
        .bind(unit)
        .bind(start_utc)
        .bind(end_utc)
        .fetch_all(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?;

        let (mut tr_sum, mut rpc_sum, mut tool_sum) = (0i64, 0i64, 0i64);
        let buckets: Vec<Value> = rows
            .into_iter()
            .map(|r| {
                let ts: DateTime<Utc> = r.get("bucket");
                let tr: i64 = r.get("transport_err");
                let rpc: i64 = r.get("rpc_err");
                let tl: i64 = r.get("tool_err");
                tr_sum += tr;
                rpc_sum += rpc;
                tool_sum += tl;
                json!({
                    "label": ts.format(if unit == "day" { "%m-%d" } else { "%m-%d %H:%M" }).to_string(),
                    "transportErrors": tr,
                    "rpcErrors": rpc,
                    "toolErrors": tl,
                })
            })
            .collect();

        let top_failing_tools = sqlx::query(
            "SELECT mcp_server_id, COALESCE(upstream_tool_name, rpc_method) AS tool, error_layer, COUNT(*)::BIGINT AS cnt \
             FROM business_mcp_request_logs \
             WHERE error_layer IS NOT NULL AND created_at >= $1 AND created_at < $2 \
             GROUP BY mcp_server_id, tool, error_layer ORDER BY cnt DESC LIMIT 10",
        )
        .bind(start_utc)
        .bind(end_utc)
        .fetch_all(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?
        .into_iter()
        .map(|r| {
            let srv_id: String = r.get("mcp_server_id");
            let (srv_slug, srv_name, srv_icon, _) = catalog.directory.mcp_server_display(&srv_id);
            json!({
                "serverId": srv_id,
                "serverSlug": srv_slug,
                "serverName": srv_name,
                "serverIcon": srv_icon,
                "toolName": r.get::<String, _>("tool"),
                "errorLayer": r.get::<String, _>("error_layer"),
                "count": r.get::<i64, _>("cnt"),
            })
        })
        .collect::<Vec<_>>();

        Ok(json!({
            "summary": {
                "transportErrors": tr_sum,
                "rpcErrors": rpc_sum,
                "toolErrors": tool_sum,
                "totalErrors": tr_sum + rpc_sum + tool_sum,
            },
            "buckets": buckets,
            "topFailingTools": top_failing_tools,
        }))
    }
    .await;
    res
}

/// HTTP handler for MCP error monitoring metrics.
async fn mcp_errors_handler(
    State(state): State<AppState>,
    Query(q): Query<RangeQuery>,
) -> Response {
    to_resp(query_mcp_errors(&state, &q).await)
}

/// `GET /api/v1/stats/monitoring/mcp/cost`: MCP cost by day, server, and endpoint.
#[allow(clippy::too_many_lines)]
pub(crate) async fn query_mcp_cost(state: &AppState, q: &RangeQuery) -> Result<Value, ApiError> {
    let pool = require_pool(state)?;
    let (start_utc, end_utc, _) = resolve_bounds(q);
    let tz_offset = timezone_offset_secs(&state.config.ui.timezone);
    let start_date = local_stat_date(start_utc, tz_offset);
    let end_date = local_stat_date(end_utc, tz_offset);
    let catalog = state.catalog.load_full();

    let rows = sqlx::query(
        "SELECT (created_at AT TIME ZONE 'UTC' + make_interval(secs => $3::int))::date AS stat_date, \
         mcp_endpoint_id, billing_currency AS currency, SUM(billing_amount) AS amount \
         FROM business_mcp_request_logs WHERE created_at >= $1 AND created_at < $2 \
         AND mcp_endpoint_id IS NOT NULL AND billing_currency IS NOT NULL AND billing_amount IS NOT NULL \
         GROUP BY stat_date, mcp_endpoint_id, billing_currency ORDER BY stat_date ASC",
    )
    .bind(start_utc)
    .bind(end_utc)
    .bind(tz_offset)
    .fetch_all(pool)
    .await
    .map_err(|e| err_internal(e.to_string()))?;
    let currencies: std::collections::BTreeSet<String> =
        rows.iter().map(|row| row.get("currency")).collect();
    let target = state.config.billing.display_currency.clone().or_else(|| {
        (currencies.len() == 1)
            .then(|| currencies.iter().next().cloned())
            .flatten()
    });
    let history = crate::billing::fx_history::load(pool, start_date, end_date)
        .await
        .map_err(|e| err_internal(e.to_string()))?;
    let mut buckets = std::collections::BTreeMap::<NaiveDate, rust_decimal::Decimal>::new();
    let mut endpoints = std::collections::BTreeMap::<String, rust_decimal::Decimal>::new();
    let mut missing = std::collections::BTreeMap::<String, rust_decimal::Decimal>::new();
    let mut raw = std::collections::BTreeMap::<String, rust_decimal::Decimal>::new();
    for row in rows {
        let day: NaiveDate = row.get("stat_date");
        let endpoint: String = row.get("mcp_endpoint_id");
        let currency: String = row.get("currency");
        let amount: rust_decimal::Decimal = row.get("amount");
        let raw_total = raw.entry(currency.clone()).or_default();
        *raw_total = raw_total
            .checked_add(amount)
            .ok_or_else(|| err_internal("raw currency total overflow"))?;
        let rate = target.as_deref().and_then(|quote| {
            history
                .rate_for(&currency, quote, day)
                .map(|result| result.0)
        });
        if let Some(rate) = rate {
            let converted = amount
                .checked_mul(rate)
                .ok_or_else(|| err_internal("historical FX amount overflow"))?;
            let bucket = buckets.entry(day).or_default();
            *bucket = bucket
                .checked_add(converted)
                .ok_or_else(|| err_internal("historical FX bucket overflow"))?;
            let endpoint_total = endpoints.entry(endpoint).or_default();
            *endpoint_total = endpoint_total
                .checked_add(converted)
                .ok_or_else(|| err_internal("historical FX endpoint overflow"))?;
        } else if !amount.is_zero() {
            let missing_total = missing.entry(currency).or_default();
            *missing_total = missing_total
                .checked_add(amount)
                .ok_or_else(|| err_internal("missing FX amount overflow"))?;
        }
    }
    if !missing.is_empty() && end_date >= start_date && (end_date - start_date).num_days() <= 370 {
        crate::billing::fx_history::backfill(
            state,
            start_date,
            end_date.min(Utc::now().date_naive()),
            target.iter().cloned().collect(),
        );
    }
    let fx_complete = missing.is_empty();
    let total = buckets
        .values()
        .try_fold(rust_decimal::Decimal::ZERO, |sum, amount| {
            sum.checked_add(*amount)
        })
        .ok_or_else(|| err_internal("historical FX total overflow"))?;
    let to_amount = |amount: rust_decimal::Decimal| {
        rust_decimal::prelude::ToPrimitive::to_f64(&amount).unwrap_or(0.0)
    };
    let bucket_values: Vec<_> = buckets.into_iter().map(|(day, amount)| json!({
        "label": day.format("%m-%d").to_string(), "currency": target, "amount": to_amount(amount),
    })).collect();
    let mut endpoint_values: Vec<_> = endpoints.into_iter().map(|(id, amount)| {
        let (slug, name, icon, _) = catalog.directory.mcp_endpoint_display(&id);
        json!({ "endpointId": id, "endpointSlug": slug, "endpointName": name, "endpointIcon": icon,
            "currency": target, "amount": to_amount(amount) })
    }).collect();
    endpoint_values.sort_by(|a, b| {
        b["amount"]
            .as_f64()
            .unwrap_or(0.0)
            .total_cmp(&a["amount"].as_f64().unwrap_or(0.0))
    });
    endpoint_values.truncate(10);
    let missing_values: Vec<_> = missing
        .iter()
        .map(|(currency, amount)| json!({"currency": currency, "amount": to_amount(*amount)}))
        .collect();
    let raw_values: Vec<_> = raw
        .iter()
        .map(|(currency, amount)| json!({"currency": currency, "amount": to_amount(*amount)}))
        .collect();
    Ok(
        json!({ "summary": { "totalAmount": fx_complete.then(|| to_amount(total)) }, "currency": target,
        "fxComplete": fx_complete, "fxMissing": missing_values, "currencyTotals": raw_values,
        "buckets": if fx_complete { bucket_values } else { Vec::new() },
        "byEndpoint": if fx_complete { endpoint_values } else { Vec::new() } }),
    )
}

/// HTTP handler for MCP cost monitoring metrics.
async fn mcp_cost_handler(State(state): State<AppState>, Query(q): Query<RangeQuery>) -> Response {
    to_resp(query_mcp_cost(&state, &q).await)
}

/// `GET /api/v1/stats/monitoring/mcp/sessions`: MCP transport pools, live sessions, and capabilities.
pub(crate) async fn query_mcp_sessions(state: &AppState) -> Result<Value, ApiError> {
    let pool = require_pool(state)?;
    let catalog = state.catalog.load_full();
    let live_requests = state.realtime.mcp_request_snapshot();

    let res: Result<Value, ApiError> = async {
        let caps = sqlx::query(
            "SELECT mcp_server_id, protocol_version, COALESCE(jsonb_array_length(tools_json), 0) AS tool_count, synced_at, last_error \
             FROM mcp_server_capabilities ORDER BY synced_at DESC",
        )
        .fetch_all(pool)
        .await
        .map_err(|e| err_internal(e.to_string()))?
        .into_iter()
        .map(|r| {
            let srv_id: String = r.get("mcp_server_id");
            let (srv_slug, name, icon, _) = catalog.directory.mcp_server_display(&srv_id);
            json!({
                "serverId": srv_id,
                "serverSlug": srv_slug,
                "serverName": name,
                "serverIcon": icon,
                "protocolVersion": r.get::<Option<String>, _>("protocol_version"),
                "toolCount": r.get::<i32, _>("tool_count"),
                "syncedAt": r.get::<DateTime<Utc>, _>("synced_at"),
                "lastError": r.get::<Option<String>, _>("last_error"),
            })
        })
        .collect::<Vec<_>>();

        let active_sessions = live_requests
            .iter()
            .filter(|r| !matches!(r.phase.as_str(), "completed" | "failed"))
            .count();

        Ok(json!({
            "summary": {
                "totalServers": catalog.mcp_servers.iter().filter(|s| !s.is_system).count(),
                "totalEndpoints": catalog.mcp_endpoints.len(),
                "activeInflight": active_sessions,
                "cachedCapabilities": caps.len(),
            },
            "capabilities": caps,
        }))
    }
    .await;
    res
}

/// HTTP handler for MCP live sessions and capabilities.
async fn mcp_sessions_handler(
    State(state): State<AppState>,
    Query(_q): Query<RangeQuery>,
) -> Response {
    to_resp(query_mcp_sessions(&state).await)
}

#[cfg(test)]
mod fx_cost_tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;
    use crate::catalog::RuntimeCatalog;
    use crate::config::{AppConfig, MetricsConfig, ScriptEngineConfig};
    use crate::metrics_cache::MetricsCache;
    use crate::script_engine::ScriptEngine;
    use arc_swap::ArcSwap;
    use std::sync::Arc;

    #[sqlx::test(migrations = "./migrations")]
    #[ignore = "requires a disposable PostgreSQL server via DATABASE_URL"]
    async fn mcp_cost_converts_by_day_and_excludes_out_of_range(
        pool: sqlx::PgPool,
    ) -> anyhow::Result<()> {
        let mut config = AppConfig::default();
        config.ui.timezone = "UTC".into();
        config.billing.display_currency = Some("CNY".into());
        let state = AppState::new(
            config,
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
        sqlx::query("INSERT INTO billing_fx_daily (source, rate_date, base_currency, quote_currency, rate) VALUES ('frankfurter', '2026-01-09', 'USD', 'CNY', 7), ('frankfurter', '2026-01-12', 'USD', 'CNY', 8)").execute(&pool).await?;
        for (time, amount) in [
            ("2026-01-10T00:00:00Z", "2"),
            ("2026-01-12T00:00:00Z", "3"),
            ("2026-01-13T00:00:00Z", "99"),
        ] {
            sqlx::query("INSERT INTO mcp_request_logs (request_uid, created_at, mcp_endpoint_id, mcp_server_id, call_kind, transport_type, rpc_method, status_code, billing_currency, billing_amount) VALUES ($1, $2, 'mep_00000000', 'msv_00000000', 'business', 'builtin', 'tools/call', 200, 'USD', $3)")
                .bind(uuid::Uuid::new_v4()).bind(DateTime::parse_from_rfc3339(time)?.with_timezone(&Utc)).bind(amount.parse::<rust_decimal::Decimal>()?).execute(&pool).await?;
        }
        let query = RangeQuery {
            start_time: Some(
                DateTime::parse_from_rfc3339("2026-01-10T00:00:00Z")?.with_timezone(&Utc),
            ),
            end_time: Some(
                DateTime::parse_from_rfc3339("2026-01-13T00:00:00Z")?.with_timezone(&Utc),
            ),
            ..RangeQuery::default()
        };
        let report = query_mcp_cost(&state, &query)
            .await
            .map_err(|error| anyhow::anyhow!(error.code))?;
        assert_eq!(report["currency"], "CNY");
        assert_eq!(report["summary"]["totalAmount"], 38.0);
        assert_eq!(report["currencyTotals"][0]["amount"], 5.0);
        assert_eq!(report["buckets"].as_array().expect("buckets").len(), 2);
        sqlx::query("DELETE FROM billing_fx_daily WHERE rate_date = '2026-01-09'")
            .execute(&pool)
            .await?;
        let incomplete = query_mcp_cost(&state, &query)
            .await
            .map_err(|error| anyhow::anyhow!(error.code))?;
        assert_eq!(incomplete["fxComplete"], false);
        assert!(incomplete["summary"]["totalAmount"].is_null());
        assert_eq!(incomplete["fxMissing"][0]["amount"], 2.0);
        assert_eq!(incomplete["buckets"], json!([]));
        Ok(())
    }
}
