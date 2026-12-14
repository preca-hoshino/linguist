//! Business MCP Gateway (`/mcp/{endpoint_slug}`), upstream transports, and async MCP telemetry.

pub mod admin_api;
pub(crate) mod hooks;
pub mod pipeline;
pub mod seed;
pub mod stats_api;
pub mod transport;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::routing::{get, post};
use chrono::NaiveDate;
use serde_json::json;
use sqlx::{PgPool, Row};
use tokio::sync::{mpsc, oneshot};
use tracing::warn;
use uuid::Uuid;

use crate::config::DatabaseConfig;
use crate::db::local_stat_date;
use crate::models::McpRequestLogRecord;
use crate::realtime::{RealtimeHub, RealtimeSignal};
use crate::state::AppState;

/// Registers downstream MCP HTTP gateway routes (`/mcp/{endpoint_slug}`).
pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/mcp/{endpoint_slug}",
            post(pipeline::handle_mcp_post)
                .get(pipeline::handle_mcp_get)
                .delete(pipeline::handle_mcp_delete)
                .layer(DefaultBodyLimit::disable()),
        )
        .route(
            "/mcp/{endpoint_slug}/tools",
            get(pipeline::handle_rest_list_tools),
        )
        .route(
            "/mcp/{endpoint_slug}/tools/{tool_name}",
            post(pipeline::handle_rest_call_tool).layer(DefaultBodyLimit::disable()),
        )
}

/// Registers admin routes for MCP servers, endpoints, builtin admin settings, and MCP logs.
pub fn admin_router() -> Router<AppState> {
    admin_api::router().merge(stats_api::router())
}

/// Nonblocking handle to the background MCP log batch writer.
#[derive(Debug, Clone)]
pub struct McpLogWriterHandle {
    /// Bounded queue of completed MCP request records.
    tx: mpsc::Sender<McpRequestLogRecord>,
    /// Graceful shutdown trigger.
    shutdown: Arc<Mutex<Option<oneshot::Sender<oneshot::Sender<()>>>>>,
}

impl McpLogWriterHandle {
    /// Spawns the background MCP log writer task.
    #[must_use]
    pub fn spawn(
        pool: PgPool,
        db_cfg: DatabaseConfig,
        tz_offset_secs: i32,
        realtime: Arc<RealtimeHub>,
    ) -> Self {
        let (tx, mut rx) = mpsc::channel::<McpRequestLogRecord>(1024);
        let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<oneshot::Sender<()>>();

        tokio::spawn(async move {
            loop {
                let first = tokio::select! {
                    biased;
                    ack = &mut shutdown_rx => {
                        rx.close();
                        let mut rest = Vec::with_capacity(64);
                        while let Ok(rec) = rx.try_recv() {
                            rest.push(rec);
                            if rest.len() == 64 {
                                persist_mcp_batch(&pool, &db_cfg, tz_offset_secs, &rest, &realtime).await;
                                rest.clear();
                            }
                        }
                        if !rest.is_empty() {
                            persist_mcp_batch(&pool, &db_cfg, tz_offset_secs, &rest, &realtime).await;
                        }
                        if let Ok(done) = ack {
                            let _ = done.send(());
                        }
                        break;
                    }
                    Some(rec) = rx.recv() => rec,
                    else => break,
                };

                let mut batch = vec![first];
                while batch.len() < 64 {
                    if let Ok(next) = rx.try_recv() {
                        batch.push(next);
                    } else {
                        break;
                    }
                }
                persist_mcp_batch(&pool, &db_cfg, tz_offset_secs, &batch, &realtime).await;
            }
        });

        Self {
            tx,
            shutdown: Arc::new(Mutex::new(Some(shutdown_tx))),
        }
    }

    /// Enqueues an MCP log record without blocking the request path.
    pub fn try_send(&self, rec: McpRequestLogRecord) {
        if let Err(err) = self.tx.try_send(rec) {
            warn!(error = %err, "dropped MCP request log because writer queue is full");
        }
    }

    /// Flushes remaining queued MCP logs during graceful shutdown.
    pub async fn flush_and_shutdown(&self, timeout: Duration) {
        let sender = self.shutdown.lock().ok().and_then(|mut slot| slot.take());
        if let Some(tx) = sender {
            let (done_tx, done_rx) = oneshot::channel();
            if tx.send(done_tx).is_ok() {
                let _ = tokio::time::timeout(timeout, done_rx).await;
            }
        }
    }
}

/// Persists a batch of MCP request logs, payloads, and daily aggregates in one transaction.
async fn persist_mcp_batch(
    pool: &PgPool,
    db_cfg: &DatabaseConfig,
    tz_offset_secs: i32,
    batch: &[McpRequestLogRecord],
    realtime: &Arc<RealtimeHub>,
) {
    if batch.is_empty() {
        return;
    }
    match insert_mcp_batch_tx(pool, db_cfg, tz_offset_secs, batch).await {
        Ok(count) if count > 0 => {
            realtime.emit(RealtimeSignal::McpLogsPersisted { count });
        }
        Ok(_) => {}
        Err(err) => {
            warn!(error = %err, count = batch.len(), "failed to persist MCP request log batch");
        }
    }
}

/// Transactional insert for `mcp_request_logs`, `mcp_request_payloads`, and `daily_mcp_stats`.
///
/// # Errors
/// Returns an error if any PostgreSQL statement or transaction fails.
#[allow(clippy::too_many_lines)]
pub async fn insert_mcp_batch_tx(
    pool: &PgPool,
    db_cfg: &DatabaseConfig,
    tz_offset_secs: i32,
    batch: &[McpRequestLogRecord],
) -> anyhow::Result<u64> {
    let mut tx = pool.begin().await?;
    let mut inserted_ids: HashMap<Uuid, i64> = HashMap::with_capacity(batch.len());

    for rec in batch {
        let row = sqlx::query(
            "INSERT INTO mcp_request_logs ( \
                request_uid, parent_request_uid, attempt_index, is_fallback, created_at, \
                mcp_endpoint_id, mcp_route_id, mcp_server_id, mcp_tool_id, call_kind, transport_type, \
                is_stream, mcp_session_id, protocol_version, jsonrpc_id, rpc_method, \
                tool_name, upstream_tool_name, resource_uri, prompt_name, status_code, \
                upstream_status_code, rpc_error_code, tool_is_error, error_layer, upstream_outcome, \
                downstream_status_code, downstream_outcome, request_bytes, response_bytes, stream_event_count, \
                total_duration_ms, gateway_overhead_ms, binding_ms, attempt_prep_ms, session_init_ms, \
                upstream_first_byte_ms, script_state, billing_amount, billing_currency, billing_status, billing_details \
             ) VALUES ( \
                $1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20, \
                $21,$22,$23,$24,$25,$26,$27,$28,$29,$30,$31,$32,$33,$34,$35,$36,$37,$38,$39,$40,$41,$42 \
             ) ON CONFLICT (request_uid) DO NOTHING RETURNING id",
        )
        .bind(rec.request_uid)
        .bind(rec.parent_request_uid)
        .bind(rec.attempt_index)
        .bind(rec.is_fallback)
        .bind(rec.created_at)
        .bind(&rec.mcp_endpoint_id)
        .bind(&rec.mcp_route_id)
        .bind(&rec.mcp_server_id)
        .bind(&rec.mcp_tool_id)
        .bind(&rec.call_kind)
        .bind(&rec.transport_type)
        .bind(rec.is_stream)
        .bind(&rec.mcp_session_id)
        .bind(&rec.protocol_version)
        .bind(&rec.jsonrpc_id)
        .bind(&rec.rpc_method)
        .bind(&rec.tool_name)
        .bind(&rec.upstream_tool_name)
        .bind(&rec.resource_uri)
        .bind(&rec.prompt_name)
        .bind(rec.status_code)
        .bind(rec.upstream_status_code)
        .bind(rec.rpc_error_code)
        .bind(rec.tool_is_error)
        .bind(&rec.error_layer)
        .bind(&rec.upstream_outcome)
        .bind(rec.downstream_status_code)
        .bind(&rec.downstream_outcome)
        .bind(rec.request_bytes)
        .bind(rec.response_bytes)
        .bind(rec.stream_event_count)
        .bind(rec.total_duration_ms)
        .bind(rec.gateway_overhead_ms)
        .bind(rec.binding_ms)
        .bind(rec.attempt_prep_ms)
        .bind(rec.session_init_ms)
        .bind(rec.upstream_first_byte_ms)
        .bind(&rec.script_state)
        .bind(rec.billing_amount)
        .bind(&rec.billing_currency)
        .bind(rec.billing_status.as_deref().unwrap_or("unpriced"))
        .bind(rec.billing_details.clone().unwrap_or_else(|| json!({})))
        .fetch_optional(&mut *tx)
        .await?;

        if let Some(r) = row {
            inserted_ids.insert(rec.request_uid, r.get::<i64, _>("id"));
        }
    }

    for rec in batch {
        let Some(&log_id) = inserted_ids.get(&rec.request_uid) else {
            continue;
        };
        let should_store_payload =
            (db_cfg.log_full_payload || (db_cfg.log_error_payload && rec.error_layer.is_some()))
                && (rec.error_message.is_some() || rec.stderr_excerpt.is_some());
        if should_store_payload {
            sqlx::query(
                "INSERT INTO mcp_request_payloads \
                 (request_log_id, error_message, stderr_excerpt, truncated, created_at) \
                 VALUES ($1, $2, $3, $4, $5) ON CONFLICT DO NOTHING",
            )
            .bind(log_id)
            .bind(&rec.error_message)
            .bind(&rec.stderr_excerpt)
            .bind(rec.truncated)
            .bind(rec.created_at)
            .execute(&mut *tx)
            .await?;
        }

        if rec.call_kind == "business"
            && let Some(ref ep_id) = rec.mcp_endpoint_id
        {
            let stat_date: NaiveDate = local_stat_date(rec.created_at, tz_offset_secs);
            let t_key = rec
                .upstream_tool_name
                .as_deref()
                .unwrap_or(rec.rpc_method.as_str());
            let is_ok = i64::from(rec.error_layer.is_none());
            let is_tr = i64::from(matches!(
                rec.error_layer.as_deref(),
                Some("transport" | "gateway")
            ));
            let is_rpc = i64::from(rec.error_layer.as_deref() == Some("jsonrpc"));
            let is_tool = i64::from(rec.tool_is_error);

            sqlx::query(
                "INSERT INTO daily_mcp_stats \
                 (stat_date, mcp_endpoint_id, mcp_server_id, tool_name, call_count, success_count, \
                  transport_error_count, rpc_error_count, tool_error_count, request_bytes, response_bytes, \
                  sum_duration_ms, sum_session_init_ms, updated_at) \
                 VALUES ($1,$2,$3,$4,1,$5,$6,$7,$8,$9,$10,$11,$12,NOW()) \
                 ON CONFLICT (stat_date, mcp_endpoint_id, mcp_server_id, tool_name) DO UPDATE SET \
                 call_count = daily_mcp_stats.call_count + 1, \
                 success_count = daily_mcp_stats.success_count + EXCLUDED.success_count, \
                 transport_error_count = daily_mcp_stats.transport_error_count + EXCLUDED.transport_error_count, \
                 rpc_error_count = daily_mcp_stats.rpc_error_count + EXCLUDED.rpc_error_count, \
                 tool_error_count = daily_mcp_stats.tool_error_count + EXCLUDED.tool_error_count, \
                 request_bytes = daily_mcp_stats.request_bytes + EXCLUDED.request_bytes, \
                 response_bytes = daily_mcp_stats.response_bytes + EXCLUDED.response_bytes, \
                 sum_duration_ms = daily_mcp_stats.sum_duration_ms + EXCLUDED.sum_duration_ms, \
                 sum_session_init_ms = daily_mcp_stats.sum_session_init_ms + EXCLUDED.sum_session_init_ms, \
                 updated_at = NOW()",
            )
            .bind(stat_date)
            .bind(ep_id)
            .bind(&rec.mcp_server_id)
            .bind(t_key)
            .bind(is_ok)
            .bind(is_tr)
            .bind(is_rpc)
            .bind(is_tool)
            .bind(rec.request_bytes)
            .bind(rec.response_bytes)
            .bind(rec.total_duration_ms)
            .bind(rec.session_init_ms)
            .execute(&mut *tx)
            .await?;

            if let (Some(amount), Some(currency)) =
                (rec.billing_amount, rec.billing_currency.as_deref())
            {
                sqlx::query(
                    "INSERT INTO daily_mcp_cost_stats \
                     (stat_date, mcp_endpoint_id, currency, total_amount, priced_count, unpriced_count, updated_at) \
                     VALUES ($1, $2, $3, $4, 1, 0, NOW()) \
                     ON CONFLICT (stat_date, mcp_endpoint_id, currency) DO UPDATE SET \
                     total_amount = daily_mcp_cost_stats.total_amount + EXCLUDED.total_amount, \
                     priced_count = daily_mcp_cost_stats.priced_count + 1, \
                     updated_at = NOW()",
                )
                .bind(stat_date)
                .bind(ep_id)
                .bind(currency)
                .bind(amount)
                .execute(&mut *tx)
                .await?;
            }
        }
    }

    tx.commit().await?;
    Ok(u64::try_from(inserted_ids.len()).unwrap_or(0))
}
