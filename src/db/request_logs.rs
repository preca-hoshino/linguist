//! Asynchronous request log writing and transactional batch persistence.

use std::collections::{BTreeMap, HashMap};

use anyhow::Result;
use chrono::NaiveDate;
use sqlx::{PgPool, Row};
use tokio::sync::mpsc;
use tracing::{error, warn};
use uuid::Uuid;

use crate::config::DatabaseConfig;
use crate::db::local_stat_date;
use crate::models::RequestLogRecord;

/// Message sent to the background telemetry log writer task.
#[derive(Debug)]
enum LogWriterMsg {
    /// Persist one completed request telemetry record.
    Record(Box<RequestLogRecord>),
    /// Flush all prior records and acknowledge completion.
    Flush(tokio::sync::oneshot::Sender<()>),
}

/// Snapshot of `LogWriterHandle` channel depth and cumulative persistence counts.
#[derive(Debug, Clone, Copy, Default)]
pub struct LogWriterStats {
    /// Current queued items waiting in the bounded MPSC channel.
    pub queue_depth: u64,
    /// Configured channel capacity.
    pub queue_capacity: u64,
    /// Total records enqueued.
    pub enqueued: u64,
    /// Total records persisted to PostgreSQL.
    pub persisted: u64,
    /// Total retry attempts after transient DB errors.
    pub retries: u64,
    /// Total records dropped because the channel was full or closed.
    pub dropped: u64,
}

/// Atomic counters shared by `LogWriterHandle` and its background worker task.
#[derive(Debug, Default)]
struct LogWriterCounters {
    /// Total records enqueued.
    enqueued: std::sync::atomic::AtomicU64,
    /// Total records persisted to PostgreSQL.
    persisted: std::sync::atomic::AtomicU64,
    /// Total retry attempts.
    retries: std::sync::atomic::AtomicU64,
    /// Total records dropped.
    dropped: std::sync::atomic::AtomicU64,
}

/// Async handle used by the proxy gateway to enqueue completed request telemetry
/// without blocking HTTP response delivery.
#[derive(Debug, Clone)]
pub struct LogWriterHandle {
    /// Bounded MPSC sender feeding the background DB writer task.
    tx: mpsc::Sender<LogWriterMsg>,
    /// Atomic persistence counters.
    counters: std::sync::Arc<LogWriterCounters>,
}

impl LogWriterHandle {
    /// Spawns the background log writer task and returns a cloneable handle.
    #[must_use]
    pub fn spawn(
        pool: PgPool,
        config: DatabaseConfig,
        tz_offset_secs: i32,
        engine: crate::script_engine::ScriptEngine,
    ) -> Self {
        Self::spawn_with_realtime(pool, config, tz_offset_secs, engine, None)
    }

    /// Spawns the background log writer task with an optional [`crate::realtime::RealtimeHub`]
    /// to broadcast `LogsPersisted` events after each committed batch.
    #[must_use]
    pub fn spawn_with_realtime(
        pool: PgPool,
        config: DatabaseConfig,
        tz_offset_secs: i32,
        engine: crate::script_engine::ScriptEngine,
        realtime: Option<std::sync::Arc<crate::realtime::RealtimeHub>>,
    ) -> Self {
        let (tx, mut rx) = mpsc::channel::<LogWriterMsg>(1024);
        let counters = std::sync::Arc::new(LogWriterCounters::default());
        let worker_counters = std::sync::Arc::clone(&counters);
        tokio::spawn(async move {
            run_log_writer_loop(
                pool,
                config,
                tz_offset_secs,
                engine,
                &mut rx,
                &worker_counters,
                realtime.as_ref(),
            )
            .await;
        });
        Self { tx, counters }
    }

    /// Enqueues a request log record for asynchronous database insertion.
    pub fn send(&self, record: RequestLogRecord) {
        if let Err(err) = self.tx.try_send(LogWriterMsg::Record(Box::new(record))) {
            self.counters
                .dropped
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            warn!(error = %err, "telemetry log channel full or closed; dropping record");
        } else {
            self.counters
                .enqueued
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// Returns a snapshot of channel depth and cumulative persistence counts.
    #[must_use]
    pub fn stats(&self) -> LogWriterStats {
        let cap = self.tx.max_capacity();
        let avail = self.tx.capacity();
        LogWriterStats {
            queue_depth: u64::try_from(cap.saturating_sub(avail)).unwrap_or(0),
            queue_capacity: u64::try_from(cap).unwrap_or(1024),
            enqueued: self
                .counters
                .enqueued
                .load(std::sync::atomic::Ordering::Relaxed),
            persisted: self
                .counters
                .persisted
                .load(std::sync::atomic::Ordering::Relaxed),
            retries: self
                .counters
                .retries
                .load(std::sync::atomic::Ordering::Relaxed),
            dropped: self
                .counters
                .dropped
                .load(std::sync::atomic::Ordering::Relaxed),
        }
    }

    /// Waits for all previously enqueued telemetry records to flush to PostgreSQL.
    pub async fn flush_and_shutdown(&self, timeout: std::time::Duration) {
        let (ack_tx, ack_rx) = tokio::sync::oneshot::channel();
        if self.tx.send(LogWriterMsg::Flush(ack_tx)).await.is_ok() {
            let _ = tokio::time::timeout(timeout, ack_rx).await;
        }
    }
}

/// Maximum number of log records coalesced into one PostgreSQL transaction.
const LOG_BATCH_MAX_SIZE: usize = 64;
/// Maximum time to wait for additional records after the first record enters a batch.
const LOG_BATCH_MAX_WAIT: std::time::Duration = std::time::Duration::from_millis(200);

/// Background micro-batching loop for `LogWriterHandle`.
async fn run_log_writer_loop(
    pool: PgPool,
    config: DatabaseConfig,
    tz_offset_secs: i32,
    engine: crate::script_engine::ScriptEngine,
    rx: &mut mpsc::Receiver<LogWriterMsg>,
    counters: &LogWriterCounters,
    realtime: Option<&std::sync::Arc<crate::realtime::RealtimeHub>>,
) {
    let mut batch: Vec<RequestLogRecord> = Vec::with_capacity(LOG_BATCH_MAX_SIZE);

    while let Some(msg) = rx.recv().await {
        match msg {
            LogWriterMsg::Record(rec) => batch.push(*rec),
            LogWriterMsg::Flush(ack) => {
                let _ = ack.send(());
                continue;
            }
        }

        let deadline = tokio::time::Instant::now() + LOG_BATCH_MAX_WAIT;
        let mut pending_acks: Vec<tokio::sync::oneshot::Sender<()>> = Vec::new();
        let mut channel_closed = false;

        while batch.len() < LOG_BATCH_MAX_SIZE {
            tokio::select! {
                biased;
                maybe_msg = rx.recv() => match maybe_msg {
                    Some(LogWriterMsg::Record(rec)) => batch.push(*rec),
                    Some(LogWriterMsg::Flush(ack)) => {
                        pending_acks.push(ack);
                        break;
                    }
                    None => {
                        channel_closed = true;
                        break;
                    }
                },
                () = tokio::time::sleep_until(deadline) => break,
            }
        }

        flush_log_batch(
            &pool,
            &config,
            tz_offset_secs,
            &engine,
            &mut batch,
            counters,
            realtime,
        )
        .await;
        for ack in pending_acks {
            let _ = ack.send(());
        }
        if channel_closed {
            break;
        }
    }
}

/// Evaluates billing concurrently and persists `batch` with up to 3 retry attempts.
async fn flush_log_batch(
    pool: &PgPool,
    config: &DatabaseConfig,
    tz_offset_secs: i32,
    engine: &crate::script_engine::ScriptEngine,
    batch: &mut Vec<RequestLogRecord>,
    counters: &LogWriterCounters,
    realtime: Option<&std::sync::Arc<crate::realtime::RealtimeHub>>,
) {
    if batch.is_empty() {
        return;
    }

    let billings = futures::future::join_all(
        batch
            .iter_mut()
            .map(|rec| crate::billing::evaluate_record_billing(engine, rec)),
    )
    .await;

    for attempt in 1..=3 {
        match persist_request_log_batch(pool, config, tz_offset_secs, batch, &billings).await {
            Ok(()) => {
                let count = u64::try_from(batch.len()).unwrap_or(0);
                counters
                    .persisted
                    .fetch_add(count, std::sync::atomic::Ordering::Relaxed);
                if let Some(hub) = realtime
                    && count > 0
                {
                    hub.emit(crate::realtime::RealtimeSignal::LogsPersisted { count });
                }
                break;
            }
            Err(err) => {
                counters
                    .retries
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                error!(
                    batch_size = batch.len(),
                    attempt,
                    error = %err,
                    "failed to persist request telemetry batch to PostgreSQL"
                );
                if attempt < 3 {
                    tokio::time::sleep(std::time::Duration::from_secs(attempt)).await;
                }
            }
        }
    }
    batch.clear();
}

/// In-memory accumulator for `daily_model_stats` batch upserts.
#[derive(Default)]
struct DailyStatAgg {
    /// Number of requests in this bucket.
    request_count: i64,
    /// Number of 2xx requests in this bucket.
    success_count: i64,
    /// Sum of input tokens.
    input_tokens: i64,
    /// Sum of output tokens.
    output_tokens: i64,
    /// Sum of cache read tokens.
    cache_read_tokens: i64,
    /// Sum of cache creation tokens.
    cache_creation_tokens: i64,
    /// Sum of reasoning tokens.
    reasoning_tokens: i64,
    /// Sum of total tokens.
    total_tokens: i64,
    /// Sum of TTFT (ms).
    sum_ttft_ms: f64,
    /// Sum of generation duration (ms).
    sum_generation_duration_ms: f64,
}

/// Persists a single request log record (convenience wrapper used by tests).
#[cfg(test)]
pub(super) async fn persist_request_log(
    pool: &PgPool,
    config: &DatabaseConfig,
    tz_offset_secs: i32,
    engine: &crate::script_engine::ScriptEngine,
    rec: &mut RequestLogRecord,
) -> Result<()> {
    let billing = crate::billing::evaluate_record_billing(engine, rec).await;
    persist_request_log_batch(
        pool,
        config,
        tz_offset_secs,
        std::slice::from_ref(rec),
        &[billing],
    )
    .await
}

/// Inserts a batch of request logs, optional payloads, and pre-aggregated `daily_model_stats`
/// inside a single PostgreSQL transaction.
pub(super) async fn persist_request_log_batch(
    pool: &PgPool,
    config: &DatabaseConfig,
    tz_offset_secs: i32,
    batch: &[RequestLogRecord],
    billings: &[crate::billing::BillingResult],
) -> Result<()> {
    let mut tx = pool.begin().await?;
    let inserted_ids = insert_request_log_rows_batch(&mut tx, batch, billings).await?;
    if inserted_ids.is_empty() {
        tx.commit().await?;
        return Ok(());
    }

    insert_request_payload_rows_batch(&mut tx, config, batch, &inserted_ids).await?;
    upsert_daily_stats_batch(&mut tx, tz_offset_secs, batch, &inserted_ids).await?;

    tx.commit().await?;
    Ok(())
}

/// Bulk-inserts `request_logs` rows and returns a map of newly inserted `request_uid -> id`.
pub(super) async fn insert_request_log_rows_batch(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    batch: &[RequestLogRecord],
    billings: &[crate::billing::BillingResult],
) -> Result<std::collections::HashMap<Uuid, i64>> {
    let mut extra_tokens_json = Vec::with_capacity(batch.len());
    for rec in batch {
        extra_tokens_json.push(serde_json::to_value(&rec.extra_tokens)?);
    }

    let mut qb: sqlx::QueryBuilder<'_, sqlx::Postgres> = sqlx::QueryBuilder::new(
        "INSERT INTO request_logs ( \
            request_uid, parent_request_uid, attempt_index, created_at, \
            project_id, call_model_id, provider_id, model_id, route_rule_id, \
            is_stream, status_code, input_tokens, output_tokens, \
            cache_read_tokens, cache_read_reported, cache_creation_tokens, reasoning_tokens, total_tokens, \
            ttft_ms, first_token_observed, total_duration_ms, generation_duration_ms, decode_tps, e2e_tps, \
            finish_reason, reasoning_effort, token_source, script_state, \
            billing_amount, billing_currency, billing_status, billing_details, extra_tokens, \
            gateway_overhead_ms, routing_ms, attempt_prep_ms, upstream_header_ms, \
            upstream_status_code, upstream_outcome, downstream_status_code, downstream_outcome \
        ) ",
    );

    qb.push_values(
        batch
            .iter()
            .zip(billings.iter())
            .zip(extra_tokens_json.iter()),
        |mut b, ((rec, billing), extra)| {
            b.push_bind(rec.request_uid)
                .push_bind(rec.parent_request_uid)
                .push_bind(rec.attempt_index)
                .push_bind(rec.created_at)
                .push_bind(&rec.project_id)
                .push_bind(&rec.call_model_id)
                .push_bind(&rec.provider_id)
                .push_bind(&rec.model_id)
                .push_bind(&rec.route_rule_id)
                .push_bind(rec.is_stream)
                .push_bind(rec.status_code)
                .push_bind(rec.input_tokens)
                .push_bind(rec.output_tokens)
                .push_bind(rec.cache_read_tokens)
                .push_bind(rec.cache_read_reported)
                .push_bind(rec.cache_creation_tokens)
                .push_bind(rec.reasoning_tokens)
                .push_bind(rec.total_tokens)
                .push_bind(rec.ttft_ms)
                .push_bind(rec.first_token_observed)
                .push_bind(rec.total_duration_ms)
                .push_bind(rec.generation_duration_ms)
                .push_bind(rec.decode_tps)
                .push_bind(rec.e2e_tps)
                .push_bind(&rec.finish_reason)
                .push_bind(&rec.reasoning_effort)
                .push_bind(&rec.token_source)
                .push_bind(&rec.script_state)
                .push_bind(billing.amount)
                .push_bind(&billing.currency)
                .push_bind(&billing.status)
                .push_bind(&billing.details)
                .push_bind(extra)
                .push_bind(rec.gateway_overhead_ms)
                .push_bind(rec.routing_ms)
                .push_bind(rec.attempt_prep_ms)
                .push_bind(rec.upstream_header_ms)
                .push_bind(rec.upstream_status_code)
                .push_bind(&rec.upstream_outcome)
                .push_bind(rec.downstream_status_code)
                .push_bind(&rec.downstream_outcome);
        },
    );
    qb.push(" ON CONFLICT (request_uid) DO NOTHING RETURNING request_uid, id");

    let rows = qb.build().fetch_all(&mut **tx).await?;
    let mut inserted = HashMap::with_capacity(rows.len());
    for row in rows {
        let uid: Uuid = row.try_get("request_uid")?;
        let id: i64 = row.try_get("id")?;
        inserted.insert(uid, id);
    }
    Ok(inserted)
}

/// Bulk-inserts eligible `request_payloads` rows for newly inserted `request_logs` records.
async fn insert_request_payload_rows_batch(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    config: &DatabaseConfig,
    batch: &[RequestLogRecord],
    inserted_ids: &std::collections::HashMap<Uuid, i64>,
) -> Result<()> {
    let payload_rows: Vec<(i64, &RequestLogRecord)> = batch
        .iter()
        .filter_map(|rec| {
            let log_id = inserted_ids.get(&rec.request_uid).copied()?;
            let should_log =
                config.log_full_payload || (config.log_error_payload && rec.status_code >= 400);
            let has_any = rec.error_message.is_some()
                || rec.request_headers.is_some()
                || rec.request_body.is_some()
                || rec.response_body.is_some();
            (should_log && has_any).then_some((log_id, rec))
        })
        .collect();

    if payload_rows.is_empty() {
        return Ok(());
    }

    let mut qb: sqlx::QueryBuilder<'_, sqlx::Postgres> = sqlx::QueryBuilder::new(
        "INSERT INTO request_payloads ( \
            request_log_id, error_message, request_headers, request_body, response_body, created_at \
        ) ",
    );
    qb.push_values(payload_rows, |mut b, (log_id, rec)| {
        b.push_bind(log_id)
            .push_bind(&rec.error_message)
            .push_bind(&rec.request_headers)
            .push_bind(&rec.request_body)
            .push_bind(&rec.response_body)
            .push_bind(rec.created_at);
    });
    qb.build().execute(&mut **tx).await?;
    Ok(())
}

/// Pre-aggregates and bulk-upserts `daily_model_stats` in deterministic key order.
pub(super) async fn upsert_daily_stats_batch(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    tz_offset_secs: i32,
    batch: &[RequestLogRecord],
    inserted_ids: &std::collections::HashMap<Uuid, i64>,
) -> Result<()> {
    let mut aggs: BTreeMap<(NaiveDate, &str, &str, &str), DailyStatAgg> =
        std::collections::BTreeMap::new();

    for rec in batch {
        if !inserted_ids.contains_key(&rec.request_uid) {
            continue;
        }
        let stat_date = local_stat_date(rec.created_at, tz_offset_secs);
        let key = (
            stat_date,
            rec.project_id.as_str(),
            rec.provider_id.as_str(),
            rec.model_id.as_str(),
        );
        let is_success = i64::from((200..300).contains(&rec.status_code));
        aggs.entry(key)
            .and_modify(|agg| {
                agg.request_count += 1;
                agg.success_count += is_success;
                agg.input_tokens += rec.input_tokens;
                agg.output_tokens += rec.output_tokens;
                agg.cache_read_tokens += rec.cache_read_tokens;
                agg.cache_creation_tokens += rec.cache_creation_tokens;
                agg.reasoning_tokens += rec.reasoning_tokens;
                agg.total_tokens += rec.total_tokens;
                agg.sum_ttft_ms += rec.ttft_ms;
                agg.sum_generation_duration_ms += rec.generation_duration_ms;
            })
            .or_insert_with(|| DailyStatAgg {
                request_count: 1,
                success_count: is_success,
                input_tokens: rec.input_tokens,
                output_tokens: rec.output_tokens,
                cache_read_tokens: rec.cache_read_tokens,
                cache_creation_tokens: rec.cache_creation_tokens,
                reasoning_tokens: rec.reasoning_tokens,
                total_tokens: rec.total_tokens,
                sum_ttft_ms: rec.ttft_ms,
                sum_generation_duration_ms: rec.generation_duration_ms,
            });
    }

    if aggs.is_empty() {
        return Ok(());
    }

    let mut qb: sqlx::QueryBuilder<'_, sqlx::Postgres> = sqlx::QueryBuilder::new(
        "INSERT INTO daily_model_stats ( \
            stat_date, project_id, provider_id, model_id, \
            request_count, success_count, input_tokens, output_tokens, \
            cache_read_tokens, cache_creation_tokens, reasoning_tokens, total_tokens, \
            sum_ttft_ms, sum_generation_duration_ms, updated_at \
        ) ",
    );
    qb.push_values(aggs, |mut b, ((stat_date, pid, provid, mid), agg)| {
        b.push_bind(stat_date)
            .push_bind(pid)
            .push_bind(provid)
            .push_bind(mid)
            .push_bind(agg.request_count)
            .push_bind(agg.success_count)
            .push_bind(agg.input_tokens)
            .push_bind(agg.output_tokens)
            .push_bind(agg.cache_read_tokens)
            .push_bind(agg.cache_creation_tokens)
            .push_bind(agg.reasoning_tokens)
            .push_bind(agg.total_tokens)
            .push_bind(agg.sum_ttft_ms)
            .push_bind(agg.sum_generation_duration_ms)
            .push("NOW()");
    });
    qb.push(
        " ON CONFLICT (stat_date, project_id, provider_id, model_id) \
        DO UPDATE SET \
            request_count = daily_model_stats.request_count + EXCLUDED.request_count, \
            success_count = daily_model_stats.success_count + EXCLUDED.success_count, \
            input_tokens = daily_model_stats.input_tokens + EXCLUDED.input_tokens, \
            output_tokens = daily_model_stats.output_tokens + EXCLUDED.output_tokens, \
            cache_read_tokens = daily_model_stats.cache_read_tokens + EXCLUDED.cache_read_tokens, \
            cache_creation_tokens = daily_model_stats.cache_creation_tokens + EXCLUDED.cache_creation_tokens, \
            reasoning_tokens = daily_model_stats.reasoning_tokens + EXCLUDED.reasoning_tokens, \
            total_tokens = daily_model_stats.total_tokens + EXCLUDED.total_tokens, \
            sum_ttft_ms = daily_model_stats.sum_ttft_ms + EXCLUDED.sum_ttft_ms, \
            sum_generation_duration_ms = daily_model_stats.sum_generation_duration_ms + EXCLUDED.sum_generation_duration_ms, \
            updated_at = NOW()",
    );
    qb.build().execute(&mut **tx).await?;
    Ok(())
}
