//! PostgreSQL connection lifecycle, automatic database/schema migration, async log writer,
//! demo telemetry seeder, and read-only aggregation queries.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::str::FromStr;

use anyhow::{Context, Result};
use chrono::{DateTime, Duration, FixedOffset, NaiveDate, Utc};
use rust_decimal::Decimal;
use rustls::RootCertStore;
use rustls::pki_types::CertificateDer;
use serde_json::{Value, json};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::{PgPool, Row};
use tokio::sync::mpsc;
use tracing::{debug, error, info, warn};
use uuid::Uuid;

use crate::billing::fx::{RateSnapshot, convert_totals};
use crate::catalog::RuntimeCatalog;
use crate::config::{DatabaseConfig, UiConfig};
use crate::metrics_cache::{MetricSample, MetricsCache};
use crate::models::{
    ContributionDayCell, DailyModelDay, DailyModelSlice, FilterEntityItem, LeaderboardItem,
    OverviewResponse, OverviewSummary, RecentRequestItem, RecentRequestsResponse, RequestLogRecord,
    TopModelSummary,
};

/// Embedded `SQLx` migrations from `./migrations`.
static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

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

/// Initializes the PostgreSQL connection pool, automatically creating the target
/// database if it does not yet exist, and executes embedded `SQLx` migrations.
///
/// # Errors
/// Returns an error if the URL is invalid, connection fails, database creation fails,
/// or migrations fail.
pub async fn init_db_pool(config: &DatabaseConfig) -> Result<PgPool> {
    let connect_opts = PgConnectOptions::from_str(&config.url)
        .with_context(|| format!("invalid PostgreSQL connection URL '{}'", config.url))?;
    let pg_ssl_root_cert = std::env::var_os("PGSSLROOTCERT")
        .and_then(|v| v.into_string().ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let connect_opts =
        apply_system_ca_roots(connect_opts, &config.url, pg_ssl_root_cert.as_deref());
    let target_db = connect_opts
        .get_database()
        .unwrap_or("linguist")
        .to_string();

    let pool = match PgPoolOptions::new()
        .max_connections(config.max_connections.max(1))
        .connect_with(connect_opts.clone())
        .await
    {
        Ok(pool) => pool,
        Err(first_err) => {
            // Note: on Windows non-UTF8 PostgreSQL locales, missing database errors arrive as
            // `sqlx::Error::Protocol` when ErrorResponse contains localized non-UTF8 text.
            if is_missing_database_error(&first_err)
                || matches!(first_err, sqlx::Error::Protocol(_))
            {
                let created = ensure_database_exists(&connect_opts, &target_db).await?;
                if !created {
                    return Err(first_err).with_context(|| {
                        format!("failed to connect to PostgreSQL database '{target_db}'")
                    });
                }
                PgPoolOptions::new()
                    .max_connections(config.max_connections.max(1))
                    .connect_with(connect_opts)
                    .await
                    .with_context(|| {
                        format!("failed to connect to newly created database '{target_db}'")
                    })?
            } else {
                return Err(first_err).with_context(|| {
                    format!("failed to connect to PostgreSQL database '{target_db}'")
                });
            }
        }
    };

    MIGRATOR
        .run(&pool)
        .await
        .context("failed to apply PostgreSQL migrations")?;

    Ok(pool)
}

/// Detects SQLSTATE `3D000` (`invalid_catalog_name` / database does not exist).
fn is_missing_database_error(err: &sqlx::Error) -> bool {
    if let sqlx::Error::Database(db_err) = err {
        return db_err.code().as_deref() == Some("3D000");
    }
    let msg = err.to_string();
    msg.contains("does not exist") || msg.contains("3D000")
}

/// Connects to the `postgres` maintenance database and creates `target_db` if absent.
/// Returns `Ok(true)` if the database was created, or `Ok(false)` if it already existed.
async fn ensure_database_exists(base_opts: &PgConnectOptions, target_db: &str) -> Result<bool> {
    let maint_opts = base_opts.clone().database("postgres");
    let maint_pool = PgPoolOptions::new()
        .max_connections(2)
        .connect_with(maint_opts)
        .await
        .context("failed to connect to 'postgres' maintenance database")?;

    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_database WHERE datname = $1)")
            .bind(target_db)
            .fetch_one(&maint_pool)
            .await
            .context("failed to query pg_database")?;

    if exists {
        maint_pool.close().await;
        return Ok(false);
    }

    info!(database = %target_db, "target PostgreSQL database missing; creating automatically");
    let escaped = target_db.replace('"', "\"\"");
    let sql = format!("CREATE DATABASE \"{escaped}\"");
    sqlx::query(&sql)
        .execute(&maint_pool)
        .await
        .with_context(|| format!("failed to create PostgreSQL database '{target_db}'"))?;

    maint_pool.close().await;
    Ok(true)
}

/// Base64 alphabet for encoding DER X.509 certificates as PEM blocks.
const B64_TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Checks whether a PostgreSQL connection URL explicitly sets a root CA query parameter.
fn url_has_ssl_root_cert(url: &str) -> bool {
    let Some((_, query_and_frag)) = url.split_once('?') else {
        return false;
    };
    let query = query_and_frag
        .split_once('#')
        .map_or(query_and_frag, |(q, _)| q);
    query.split('&').any(|pair| {
        let key = pair.split_once('=').map_or(pair, |(k, _)| k);
        matches!(
            key.to_ascii_lowercase().as_str(),
            "sslrootcert" | "ssl-root-cert" | "ssl-ca"
        )
    })
}

/// Applies `PGSSLROOTCERT` or OS/environment system CA certificates (`SSL_CERT_FILE`,
/// `SSL_CERT_DIR`, platform trust store) onto `connect_opts` when the URL does not
/// explicitly specify `sslrootcert`.
fn apply_system_ca_roots(
    connect_opts: PgConnectOptions,
    url: &str,
    pg_ssl_root_cert: Option<&str>,
) -> PgConnectOptions {
    if url_has_ssl_root_cert(url) {
        return connect_opts;
    }

    if let Some(pg_root) = pg_ssl_root_cert.map(str::trim).filter(|s| !s.is_empty()) {
        if pg_root.starts_with("-----BEGIN ") {
            return connect_opts.ssl_root_cert_from_pem(pg_root.as_bytes().to_vec());
        }
        return connect_opts.ssl_root_cert(pg_root);
    }

    let Some((pem, count)) = load_valid_native_certs_pem() else {
        return connect_opts;
    };
    debug!(count, "loaded system CA certificates for PostgreSQL TLS");
    connect_opts.ssl_root_cert_from_pem(pem)
}

/// Loads native system/env CA certificates, skips entries rejected by `rustls`, and
/// encodes valid certificates as PEM bytes for `PgConnectOptions::ssl_root_cert_from_pem`.
fn load_valid_native_certs_pem() -> Option<(Vec<u8>, usize)> {
    let load_results = rustls_native_certs::load_native_certs();
    for err in &load_results.errors {
        warn!(error = %err, "error loading system CA certificates");
    }

    let mut store = RootCertStore::empty();
    let mut valid_certs = Vec::new();
    for cert in load_results.certs {
        if store.add(cert.clone()).is_ok() {
            valid_certs.push(cert);
        }
    }

    if valid_certs.is_empty() {
        return None;
    }

    let count = valid_certs.len();
    Some((encode_certificates_pem(&valid_certs), count))
}

/// Encodes DER X.509 certificates as concatenated PEM certificate blocks.
fn encode_certificates_pem(certs: &[CertificateDer<'_>]) -> Vec<u8> {
    let mut pem = String::new();
    for cert in certs {
        pem.push_str("-----BEGIN CERTIFICATE-----\n");
        let mut col = 0usize;
        for chunk in cert.as_ref().chunks(3) {
            let b0 = usize::from(chunk[0]);
            let b1 = usize::from(chunk.get(1).copied().unwrap_or(0));
            let b2 = usize::from(chunk.get(2).copied().unwrap_or(0));
            let triple = (b0 << 16) | (b1 << 8) | b2;

            pem.push(char::from(B64_TABLE[(triple >> 18) & 0x3F]));
            pem.push(char::from(B64_TABLE[(triple >> 12) & 0x3F]));
            pem.push(if chunk.len() > 1 {
                char::from(B64_TABLE[(triple >> 6) & 0x3F])
            } else {
                '='
            });
            pem.push(if chunk.len() > 2 {
                char::from(B64_TABLE[triple & 0x3F])
            } else {
                '='
            });

            col += 4;
            if col >= 64 {
                pem.push('\n');
                col = 0;
            }
        }
        if col > 0 {
            pem.push('\n');
        }
        pem.push_str("-----END CERTIFICATE-----\n");
    }
    pem.into_bytes()
}

/// Records an operational lifecycle event into `system_events`.
pub async fn log_system_event(
    pool: &PgPool,
    event_type: &str,
    level: &str,
    message: &str,
    details: Value,
) {
    let res = sqlx::query(
        "INSERT INTO system_events (event_type, level, message, details) VALUES ($1, $2, $3, $4)",
    )
    .bind(event_type)
    .bind(level)
    .bind(message)
    .bind(details)
    .execute(pool)
    .await;

    if let Err(err) = res {
        warn!(event_type, error = %err, "failed to record system_events entry");
    }
}

/// Resolves display timezone offset seconds (`Asia/Shanghai` -> `+08:00`, fallback UTC `0`).
#[must_use]
pub fn timezone_offset_secs(timezone: &str) -> i32 {
    match timezone.trim() {
        "Asia/Shanghai" | "Asia/Hong_Kong" | "Asia/Taipei" | "Asia/Singapore" => 8 * 3600,
        "Asia/Tokyo" => 9 * 3600,
        _ => 0,
    }
}

/// Converts a UTC timestamp into a calendar `NaiveDate` in the configured display offset.
#[must_use]
pub fn local_stat_date(ts: DateTime<Utc>, offset_secs: i32) -> NaiveDate {
    let offset = FixedOffset::east_opt(offset_secs)
        .unwrap_or_else(|| FixedOffset::east_opt(0).unwrap_or_else(unreachable_fallback_offset));
    ts.with_timezone(&offset).date_naive()
}

/// Pure const fallback offset (+00:00) without `.unwrap()` / `.expect()`.
const fn unreachable_fallback_offset() -> FixedOffset {
    match FixedOffset::east_opt(0) {
        Some(off) => off,
        None => unreachable!(),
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
async fn persist_request_log(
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
async fn persist_request_log_batch(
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
async fn insert_request_log_rows_batch(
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
    let mut inserted = std::collections::HashMap::with_capacity(rows.len());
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
async fn upsert_daily_stats_batch(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    tz_offset_secs: i32,
    batch: &[RequestLogRecord],
    inserted_ids: &std::collections::HashMap<Uuid, i64>,
) -> Result<()> {
    let mut aggs: std::collections::BTreeMap<(NaiveDate, &str, &str, &str), DailyStatAgg> =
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

/// Loads recent historical samples from PostgreSQL to warm up `MetricsCache` on startup.
///
/// # Errors
/// Returns an error if the database query fails.
pub async fn warmup_metrics_cache(
    pool: &PgPool,
    cache: &MetricsCache,
    warmup_days: u32,
) -> Result<usize> {
    let days = i64::from(warmup_days.max(1));
    let cutoff = Utc::now() - Duration::days(days);

    let rows = sqlx::query(
        r"
        SELECT provider_id, model_id, created_at, decode_tps, ttft_ms, status_code
        FROM request_logs
        WHERE created_at >= $1
        ORDER BY created_at DESC
        LIMIT 5000
        ",
    )
    .bind(cutoff)
    .fetch_all(pool)
    .await?;

    let mut samples = Vec::with_capacity(rows.len());
    for row in rows {
        let provider_id: String = row.try_get("provider_id")?;
        let model_id: String = row.try_get("model_id")?;
        let created_at: DateTime<Utc> = row.try_get("created_at")?;
        let decode_tps: f64 = row.try_get("decode_tps")?;
        let ttft_ms: f64 = row.try_get("ttft_ms")?;
        let status_code: i32 = row.try_get("status_code")?;
        samples.push((
            provider_id,
            model_id,
            MetricSample {
                timestamp: created_at,
                decode_tps,
                ttft_ms,
                is_error: status_code >= 400 || status_code == 0,
            },
        ));
    }

    let count = samples.len();
    cache.warmup(samples);
    Ok(count)
}

/// Sample model profile used by `seed_demo`.
#[allow(clippy::missing_docs_in_private_items)]
struct DemoModelEntry<'a> {
    provider_id: &'a str,
    model_id: &'a str,
    project_id: &'a str,
    call_model_id: &'a str,
    route_rule_id: Option<&'a str>,
    base_tps: f64,
    base_ttft: f64,
}

/// Builds sample entries from real active catalog short-hash IDs so foreign keys are satisfied.
fn collect_demo_entries(catalog: &RuntimeCatalog) -> Vec<DemoModelEntry<'_>> {
    let Some(project) = catalog.projects.first() else {
        return Vec::new();
    };
    let Some(call_model) = project.call_models.first() else {
        return Vec::new();
    };
    let route_rule_id = catalog.routes.first().map(|r| r.id.as_str());
    let mut model_pool = Vec::new();
    for p in &catalog.providers {
        for m in p.models.iter().take(3) {
            let (base_tps, base_ttft) = match p.slug.as_str() {
                "deepseek" => (92.0, 380.0),
                "opencode" => (138.0, 260.0),
                "bailian" => (154.0, 210.0),
                "antigravity" => (168.0, 190.0),
                "codex" => (118.0, 310.0),
                _ => (108.0, 320.0),
            };
            model_pool.push(DemoModelEntry {
                provider_id: &p.id,
                model_id: &m.id,
                project_id: &project.id,
                call_model_id: &call_model.id,
                route_rule_id,
                base_tps,
                base_ttft,
            });
            if model_pool.len() >= 10 {
                return model_pool;
            }
        }
    }
    model_pool
}

/// Deterministic Xorshift64 helper for reproducible demo telemetry.
fn next_demo_rand(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

/// Synthesizes one realistic demo `RequestLogRecord` for `day_base`.
fn build_demo_record(
    entry: &DemoModelEntry<'_>,
    day_base: DateTime<Utc>,
    idx: u64,
    rng_state: &mut u64,
) -> RequestLogRecord {
    let base_tps = entry.base_tps;
    let base_ttft = entry.base_ttft;

    let jitter_secs = i64::try_from((next_demo_rand(rng_state) % 43_200) + idx * 17).unwrap_or(60);
    let ts = day_base - Duration::seconds(jitter_secs);

    let input_tokens = i64::try_from(1_400 + (next_demo_rand(rng_state) % 28_000)).unwrap_or(2_000);
    let output_tokens = i64::try_from(220 + (next_demo_rand(rng_state) % 2_600)).unwrap_or(500);
    let cache_read_tokens = if next_demo_rand(rng_state) % 10 < 7 {
        (input_tokens * i64::try_from(25 + (next_demo_rand(rng_state) % 55)).unwrap_or(40)) / 100
    } else {
        0
    };
    let reasoning_tokens = if next_demo_rand(rng_state).is_multiple_of(2) {
        output_tokens / 3
    } else {
        0
    };
    let total_tokens = input_tokens + output_tokens;

    #[allow(clippy::cast_precision_loss)]
    let tps_factor = 0.82 + ((next_demo_rand(rng_state) % 38) as f64) / 100.0;
    let decode_tps = (base_tps * tps_factor).max(12.0);

    #[allow(clippy::cast_precision_loss)]
    let ttft_factor = 0.78 + ((next_demo_rand(rng_state) % 52) as f64) / 100.0;
    let ttft_ms = (base_ttft * ttft_factor).max(75.0);

    #[allow(clippy::cast_precision_loss)]
    let generation_duration_ms = (output_tokens as f64 / decode_tps) * 1000.0;
    let total_duration_ms = ttft_ms + generation_duration_ms;
    #[allow(clippy::cast_precision_loss)]
    let e2e_tps = (output_tokens as f64 / (total_duration_ms / 1000.0)).max(1.0);
    let attempt_index: i16 = if next_demo_rand(rng_state).is_multiple_of(25) {
        2
    } else {
        1
    };
    let uid = Uuid::new_v4();

    RequestLogRecord {
        request_uid: uid,
        parent_request_uid: Some(uid),
        attempt_index,
        created_at: ts,
        started_at: ts,
        interrupted: false,
        raw_usage: None,
        catalog_snapshot: None,
        project_id: entry.project_id.to_string(),
        call_model_id: entry.call_model_id.to_string(),
        provider_id: entry.provider_id.to_string(),
        model_id: entry.model_id.to_string(),
        route_rule_id: entry.route_rule_id.map(str::to_string),
        is_stream: true,
        status_code: 200,
        upstream_status_code: Some(200),
        upstream_outcome: Some("success".to_string()),
        downstream_status_code: Some(200),
        downstream_outcome: Some("delivered".to_string()),
        input_tokens,
        output_tokens,
        cache_read_tokens,
        cache_read_reported: Some(true),
        cache_creation_tokens: 0,
        reasoning_tokens,
        extra_tokens: BTreeMap::new(),
        total_tokens,
        ttft_ms,
        first_token_observed: Some(true),
        total_duration_ms,
        generation_duration_ms,
        decode_tps,
        e2e_tps,
        gateway_overhead_ms: 4.5,
        routing_ms: 2.8,
        attempt_prep_ms: 1.7,
        upstream_header_ms: (ttft_ms * 0.45).max(12.0),
        finish_reason: Some("stop".to_string()),
        reasoning_effort: Some("high".to_string()),
        token_source: "upstream_usage".to_string(),
        script_state: json!({}),
        error_message: None,
        request_headers: None,
        request_body: None,
        response_body: None,
    }
}

/// Seeds `days` of realistic multi-model, multi-provider demo telemetry into PostgreSQL
/// so all 4 layers of the read-only telemetry dashboard display rich data immediately.
///
/// # Errors
/// Returns an error if database writes fail.
pub async fn seed_demo(
    pool: &PgPool,
    catalog: &RuntimeCatalog,
    engine: &crate::script_engine::ScriptEngine,
    tz_offset_secs: i32,
    days: u32,
) -> Result<usize> {
    let entries = collect_demo_entries(catalog);
    if entries.is_empty() {
        return Ok(0);
    }
    let now = Utc::now();
    let total_days = i64::from(days.max(1));
    let mut tx = pool.begin().await?;
    let mut inserted = 0usize;
    let mut rng_state: u64 = 0x5EED_CAFE_BABE_1234;

    for offset in (0..total_days).rev() {
        let activity_roll = next_demo_rand(&mut rng_state) % 10;
        if offset > 21 && activity_roll == 0 {
            continue;
        }

        let day_base = now - Duration::days(offset);
        let reqs_today = if offset < 7 {
            10 + (next_demo_rand(&mut rng_state) % 12)
        } else {
            4 + (next_demo_rand(&mut rng_state) % 14)
        };

        for idx in 0..reqs_today {
            let pick = usize::try_from(next_demo_rand(&mut rng_state)).unwrap_or(0) % entries.len();
            let mut rec = build_demo_record(&entries[pick], day_base, idx, &mut rng_state);
            let billing = crate::billing::evaluate_record_billing(engine, &mut rec).await;
            let single = std::slice::from_ref(&rec);
            let inserted_ids =
                insert_request_log_rows_batch(&mut tx, single, std::slice::from_ref(&billing))
                    .await?;
            upsert_daily_stats_batch(&mut tx, tz_offset_secs, single, &inserted_ids).await?;
            inserted += 1;
        }
    }

    sqlx::query(
        "INSERT INTO system_events (event_type, level, message, details) VALUES ($1, $2, $3, $4)",
    )
    .bind("demo_seeded")
    .bind("info")
    .bind(format!(
        "Seeded {inserted} demo requests across {total_days} days"
    ))
    .bind(json!({ "days": total_days, "requests": inserted }))
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(inserted)
}

/// Queries the highest-volume model for `OverviewSummary`.
async fn query_top_model(
    pool: &PgPool,
    catalog: &RuntimeCatalog,
    start_date: NaiveDate,
    project_id: Option<&str>,
    provider_id: Option<&str>,
) -> Result<Option<TopModelSummary>> {
    let top_row = sqlx::query(
        r"
        SELECT
            provider_id,
            model_id,
            COALESCE(SUM(total_tokens), 0)::BIGINT AS total_tokens
        FROM daily_model_stats
        WHERE stat_date >= $1
          AND ($2::TEXT IS NULL OR project_id = $2)
          AND ($3::TEXT IS NULL OR provider_id = $3)
        GROUP BY provider_id, model_id
        ORDER BY total_tokens DESC
        LIMIT 1
        ",
    )
    .bind(start_date)
    .bind(project_id)
    .bind(provider_id)
    .fetch_optional(pool)
    .await?;

    let Some(row) = top_row else {
        return Ok(None);
    };

    let pid: String = row.try_get("provider_id")?;
    let mid: String = row.try_get("model_id")?;
    let total_tokens: i64 = row.try_get("total_tokens")?;
    let (model_slug, model_name, model_icon, _) = catalog.directory.model_display(&pid, &mid);

    Ok(Some(TopModelSummary {
        model_id: mid,
        model_slug,
        model_name,
        model_icon,
        total_tokens,
    }))
}

/// Queries rolling 5-minute request and token rates for `OverviewSummary`.
async fn query_recent_rates(
    pool: &PgPool,
    project_id: Option<&str>,
    provider_id: Option<&str>,
) -> Result<(f64, f64)> {
    let row = sqlx::query(
        r"
        SELECT
            COUNT(*)::BIGINT AS recent_requests,
            COALESCE(SUM(total_tokens), 0)::BIGINT AS recent_tokens
        FROM request_logs
        WHERE created_at >= NOW() - INTERVAL '5 minutes'
          AND ($1::TEXT IS NULL OR project_id = $1)
          AND ($2::TEXT IS NULL OR provider_id = $2)
        ",
    )
    .bind(project_id)
    .bind(provider_id)
    .fetch_one(pool)
    .await?;
    let req_count: i64 = row.try_get("recent_requests")?;
    let tok_sum: i64 = row.try_get("recent_tokens")?;
    #[allow(clippy::cast_precision_loss)]
    let req_per_min = (req_count as f64) / 5.0;
    #[allow(clippy::cast_precision_loss)]
    let tok_per_min = (tok_sum as f64) / 5.0;
    Ok((req_per_min, tok_per_min))
}

/// Intermediate daily aggregates for `query_overview`.
struct OverviewDayAggregates {
    /// Per-day contribution cells.
    days: Vec<ContributionDayCell>,
    /// Set of dates with at least one request.
    active_dates: HashSet<NaiveDate>,
    /// Accumulated total tokens.
    sum_total: i64,
    /// Accumulated input tokens.
    sum_input: i64,
    /// Accumulated output tokens.
    sum_output: i64,
    /// Accumulated cache-read tokens.
    sum_cache: i64,
    /// Accumulated total requests.
    sum_requests: i64,
    /// Accumulated 2xx requests.
    sum_success: i64,
    /// Accumulated TTFT sum in milliseconds.
    sum_ttft_ms: f64,
    /// Accumulated generation duration sum in milliseconds.
    sum_gen_ms: f64,
}

/// Fetches daily model stats rows and accumulates totals for `query_overview`.
async fn query_overview_day_aggregates(
    pool: &PgPool,
    start_date: NaiveDate,
    project_id: Option<&str>,
    provider_id: Option<&str>,
) -> Result<OverviewDayAggregates> {
    let day_rows = sqlx::query(
        r"
        SELECT
            stat_date,
            COALESCE(SUM(total_tokens), 0)::BIGINT AS total_tokens,
            COALESCE(SUM(input_tokens), 0)::BIGINT AS input_tokens,
            COALESCE(SUM(output_tokens), 0)::BIGINT AS output_tokens,
            COALESCE(SUM(cache_read_tokens), 0)::BIGINT AS cache_read_tokens,
            COALESCE(SUM(request_count), 0)::BIGINT AS request_count,
            COALESCE(SUM(success_count), 0)::BIGINT AS success_count,
            COALESCE(SUM(sum_ttft_ms), 0)::DOUBLE PRECISION AS sum_ttft_ms,
            COALESCE(SUM(sum_generation_duration_ms), 0)::DOUBLE PRECISION AS sum_generation_duration_ms
        FROM daily_model_stats
        WHERE stat_date >= $1
          AND ($2::TEXT IS NULL OR project_id = $2)
          AND ($3::TEXT IS NULL OR provider_id = $3)
        GROUP BY stat_date
        ORDER BY stat_date ASC
        ",
    )
    .bind(start_date)
    .bind(project_id)
    .bind(provider_id)
    .fetch_all(pool)
    .await?;

    let mut agg = OverviewDayAggregates {
        days: Vec::with_capacity(day_rows.len()),
        active_dates: HashSet::new(),
        sum_total: 0,
        sum_input: 0,
        sum_output: 0,
        sum_cache: 0,
        sum_requests: 0,
        sum_success: 0,
        sum_ttft_ms: 0.0,
        sum_gen_ms: 0.0,
    };

    for row in day_rows {
        let row_success: i64 = row.try_get("success_count")?;
        let cell = ContributionDayCell {
            date: row.try_get("stat_date")?,
            total_tokens: row.try_get("total_tokens")?,
            input_tokens: row.try_get("input_tokens")?,
            output_tokens: row.try_get("output_tokens")?,
            cache_read_tokens: row.try_get("cache_read_tokens")?,
            request_count: row.try_get("request_count")?,
            success_count: row_success,
        };
        let row_ttft_ms: f64 = row.try_get("sum_ttft_ms")?;
        let row_gen_ms: f64 = row.try_get("sum_generation_duration_ms")?;
        if cell.request_count > 0 {
            agg.active_dates.insert(cell.date);
        }
        agg.sum_total += cell.total_tokens;
        agg.sum_input += cell.input_tokens;
        agg.sum_output += cell.output_tokens;
        agg.sum_cache += cell.cache_read_tokens;
        agg.sum_requests += cell.request_count;
        agg.sum_success += row_success;
        agg.sum_ttft_ms += row_ttft_ms;
        agg.sum_gen_ms += row_gen_ms;
        agg.days.push(cell);
    }

    Ok(agg)
}

/// Queries overview KPIs, filter entities, and daily contribution wall data.
///
/// # Errors
/// Returns an error if any database query fails.
pub async fn query_overview(
    pool: &PgPool,
    catalog: &RuntimeCatalog,
    ui_cfg: &UiConfig,
    project_id: Option<&str>,
    provider_id: Option<&str>,
    days: u32,
) -> Result<OverviewResponse> {
    let offset_secs = timezone_offset_secs(&ui_cfg.timezone);
    let today = local_stat_date(Utc::now(), offset_secs);
    let clamped_days = i64::from(days.clamp(7, 371));
    let start_date = today - Duration::days(clamped_days - 1);

    let agg = query_overview_day_aggregates(pool, start_date, project_id, provider_id).await?;
    let active_streak_days = compute_streak_days(&agg.active_dates, today);
    #[allow(clippy::cast_precision_loss)]
    let cache_hit_rate = if agg.sum_input > 0 {
        ((agg.sum_cache as f64) * 100.0 / (agg.sum_input as f64)).min(100.0)
    } else {
        0.0
    };
    let error_requests = (agg.sum_requests - agg.sum_success).max(0);
    let today_requests = agg
        .days
        .iter()
        .find(|c| c.date == today)
        .map_or(0, |c| c.request_count);
    #[allow(clippy::cast_precision_loss)]
    let avg_ttft_ms = if agg.sum_requests > 0 && agg.sum_ttft_ms > 0.0 {
        Some(agg.sum_ttft_ms / (agg.sum_requests as f64))
    } else {
        None
    };
    #[allow(clippy::cast_precision_loss)]
    let avg_decode_tps = if agg.sum_gen_ms > 0.0 && agg.sum_output > 0 {
        Some((agg.sum_output as f64) * 1000.0 / agg.sum_gen_ms)
    } else {
        None
    };

    let (req_per_min, tok_per_min) = query_recent_rates(pool, project_id, provider_id).await?;
    let top_model = query_top_model(pool, catalog, start_date, project_id, provider_id).await?;

    let projects = catalog
        .projects
        .iter()
        .map(|p| FilterEntityItem {
            id: p.id.clone(),
            slug: p.slug.clone(),
            name: p.name.clone(),
            icon: p.icon.clone(),
            is_deleted: false,
        })
        .collect();
    let providers = catalog
        .providers
        .iter()
        .map(|p| FilterEntityItem {
            id: p.id.clone(),
            slug: p.slug.clone(),
            name: p.name.clone(),
            icon: p.icon.clone(),
            is_deleted: false,
        })
        .collect();

    Ok(OverviewResponse {
        title: ui_cfg.title.clone(),
        timezone: ui_cfg.timezone.clone(),
        projects,
        providers,
        summary: OverviewSummary {
            total_tokens: agg.sum_total,
            input_tokens: agg.sum_input,
            output_tokens: agg.sum_output,
            cache_read_tokens: agg.sum_cache,
            cache_hit_rate,
            total_requests: agg.sum_requests,
            today_requests,
            error_requests,
            avg_ttft_ms,
            avg_decode_tps,
            avg_gateway_overhead_ms: None,
            current_rpm: req_per_min,
            current_tpm: tok_per_min,
            active_streak_days,
            top_model,
        },
        days: agg.days,
    })
}

/// Counts consecutive active days ending on `today` (or `today - 1` if today has no traffic yet).
fn compute_streak_days(active_dates: &HashSet<NaiveDate>, today: NaiveDate) -> i64 {
    let mut cursor = if active_dates.contains(&today) {
        today
    } else if active_dates.contains(&(today - Duration::days(1))) {
        today - Duration::days(1)
    } else {
        return 0;
    };

    let mut streak = 0i64;
    while active_dates.contains(&cursor) {
        streak += 1;
        cursor -= Duration::days(1);
    }
    streak
}

/// Maps leaderboard sort keys to SQL `ORDER BY` expressions.
fn leaderboard_order_clause(sort_by: &str) -> &'static str {
    match sort_by {
        "avg_decode_tps" => "avg_decode_tps DESC",
        "weighted_decode_tps" => "weighted_decode_tps DESC",
        "p90_decode_tps" => "p90_decode_tps DESC",
        "avg_e2e_tps" => "avg_e2e_tps DESC",
        "p50_ttft_ms" => "p50_ttft_ms ASC",
        "p90_ttft_ms" => "p90_ttft_ms ASC",
        "avg_ttft_ms" => "avg_ttft_ms ASC",
        "success_rate" => "success_rate DESC, total_requests DESC",
        "http_success_rate" => "http_success_rate DESC, total_requests DESC",
        _ => "p50_decode_tps DESC",
    }
}

/// Queries per-model speed rankings for `GET /api/v1/stats/leaderboard`.
///
/// # Errors
/// Returns an error if the database query fails.
pub async fn query_leaderboard(
    pool: &PgPool,
    catalog: &RuntimeCatalog,
    project_id: Option<&str>,
    provider_id: Option<&str>,
    days: Option<u32>,
    sort_by: &str,
    min_requests: u64,
) -> Result<Vec<LeaderboardItem>> {
    let cutoff: Option<DateTime<Utc>> =
        days.map(|d| Utc::now() - Duration::days(i64::from(d.max(1))));
    let order_clause = leaderboard_order_clause(sort_by);

    let min_req_i64 = i64::try_from(min_requests.max(1)).unwrap_or(1);

    let speed_ok = "is_stream = TRUE AND status_code >= 200 AND status_code < 300 AND COALESCE(upstream_outcome, '') <> 'stream_error' AND generation_duration_ms >= 300 AND output_tokens >= 20 AND decode_tps > 0 AND decode_tps <= 1500 AND (generation_duration_ms / NULLIF(total_duration_ms, 0)) >= 0.03";

    let sql = format!(
        r"
        SELECT
            provider_id,
            model_id,
            COALESCE(AVG(decode_tps) FILTER (WHERE {speed_ok}), 0)::DOUBLE PRECISION AS avg_decode_tps,
            COALESCE(
                (SUM(output_tokens) FILTER (WHERE {speed_ok}))::DOUBLE PRECISION
                / NULLIF((SUM(generation_duration_ms) FILTER (WHERE {speed_ok})) / 1000.0, 0),
                0
            )::DOUBLE PRECISION AS weighted_decode_tps,
            COALESCE(PERCENTILE_CONT(0.5) WITHIN GROUP (ORDER BY decode_tps) FILTER (WHERE {speed_ok}), 0)::DOUBLE PRECISION AS p50_decode_tps,
            COALESCE(PERCENTILE_CONT(0.9) WITHIN GROUP (ORDER BY decode_tps) FILTER (WHERE {speed_ok}), 0)::DOUBLE PRECISION AS p90_decode_tps,
            COALESCE(
                (SUM(output_tokens) FILTER (WHERE {speed_ok}))::DOUBLE PRECISION
                / NULLIF((SUM(total_duration_ms) FILTER (WHERE {speed_ok})) / 1000.0, 0),
                0
            )::DOUBLE PRECISION AS avg_e2e_tps,
            COALESCE(AVG(ttft_ms) FILTER (WHERE {speed_ok}), 0)::DOUBLE PRECISION AS avg_ttft_ms,
            COALESCE(PERCENTILE_CONT(0.5) WITHIN GROUP (ORDER BY ttft_ms) FILTER (WHERE {speed_ok}), 0)::DOUBLE PRECISION AS p50_ttft_ms,
            COALESCE(PERCENTILE_CONT(0.9) WITHIN GROUP (ORDER BY ttft_ms) FILTER (WHERE {speed_ok}), 0)::DOUBLE PRECISION AS p90_ttft_ms,
            COALESCE(
                (COUNT(*) FILTER (WHERE status_code >= 200 AND status_code < 300 AND COALESCE(upstream_outcome, '') <> 'stream_error'))::DOUBLE PRECISION
                * 100.0 / NULLIF(COUNT(*), 0),
                0
            )::DOUBLE PRECISION AS success_rate,
            COALESCE(
                (COUNT(*) FILTER (WHERE status_code >= 200 AND status_code < 300))::DOUBLE PRECISION
                * 100.0 / NULLIF(COUNT(*), 0),
                0
            )::DOUBLE PRECISION AS http_success_rate,
            COUNT(*) FILTER (WHERE {speed_ok})::BIGINT AS request_count,
            COUNT(*)::BIGINT AS total_requests,
            COALESCE(SUM(total_tokens), 0)::BIGINT AS total_tokens
        FROM request_logs
        WHERE ($1::TIMESTAMPTZ IS NULL OR created_at >= $1)
          AND ($2::TEXT IS NULL OR project_id = $2)
          AND ($3::TEXT IS NULL OR provider_id = $3)
        GROUP BY provider_id, model_id
        HAVING COUNT(*) FILTER (WHERE {speed_ok}) >= $4
        ORDER BY {order_clause}, request_count DESC
        LIMIT 50
        "
    );

    let rows = sqlx::query(&sql)
        .bind(cutoff)
        .bind(project_id)
        .bind(provider_id)
        .bind(min_req_i64)
        .fetch_all(pool)
        .await?;

    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let pid: String = row.try_get("provider_id")?;
        let mid: String = row.try_get("model_id")?;
        let (provider_slug, provider_name, provider_icon, _) =
            catalog.directory.provider_display(&pid);
        let (model_slug, model_name, model_icon, _) = catalog.directory.model_display(&pid, &mid);

        out.push(LeaderboardItem {
            model_id: mid,
            model_slug,
            model_name,
            model_icon,
            provider_id: pid,
            provider_slug,
            provider_name,
            provider_icon,
            avg_decode_tps: row.try_get("avg_decode_tps")?,
            weighted_decode_tps: row.try_get("weighted_decode_tps")?,
            p50_decode_tps: row.try_get("p50_decode_tps")?,
            p90_decode_tps: row.try_get("p90_decode_tps")?,
            avg_e2e_tps: row.try_get("avg_e2e_tps")?,
            avg_ttft_ms: row.try_get("avg_ttft_ms")?,
            p50_ttft_ms: row.try_get("p50_ttft_ms")?,
            p90_ttft_ms: row.try_get("p90_ttft_ms")?,
            success_rate: row.try_get("success_rate")?,
            http_success_rate: row.try_get("http_success_rate")?,
            request_count: row.try_get("request_count")?,
            total_requests: row.try_get("total_requests")?,
            total_tokens: row.try_get("total_tokens")?,
        });
    }

    Ok(out)
}

/// Queries per-day, per-model token consumption for `GET /api/v1/stats/daily-models`.
///
/// # Errors
/// Returns an error if the database query fails.
pub async fn query_daily_models(
    pool: &PgPool,
    catalog: &RuntimeCatalog,
    ui_cfg: &UiConfig,
    project_id: Option<&str>,
    provider_id: Option<&str>,
    days: u32,
) -> Result<Vec<DailyModelDay>> {
    let offset_secs = timezone_offset_secs(&ui_cfg.timezone);
    let today = local_stat_date(Utc::now(), offset_secs);
    let clamped_days = i64::from(days.clamp(1, 365));
    let start_date = today - Duration::days(clamped_days - 1);

    let rows = sqlx::query(
        r"
        SELECT
            stat_date,
            provider_id,
            model_id,
            COALESCE(SUM(total_tokens), 0)::BIGINT AS total_tokens,
            COALESCE(SUM(input_tokens), 0)::BIGINT AS input_tokens,
            COALESCE(SUM(output_tokens), 0)::BIGINT AS output_tokens,
            COALESCE(SUM(cache_read_tokens), 0)::BIGINT AS cache_read_tokens
        FROM daily_model_stats
        WHERE stat_date >= $1
          AND ($2::TEXT IS NULL OR project_id = $2)
          AND ($3::TEXT IS NULL OR provider_id = $3)
        GROUP BY stat_date, provider_id, model_id
        ORDER BY stat_date ASC, total_tokens DESC
        ",
    )
    .bind(start_date)
    .bind(project_id)
    .bind(provider_id)
    .fetch_all(pool)
    .await?;

    let mut by_date: BTreeMap<NaiveDate, Vec<DailyModelSlice>> = BTreeMap::new();
    for offset in 0..clamped_days {
        let d = start_date + Duration::days(offset);
        by_date.insert(d, Vec::new());
    }

    for row in rows {
        let bucket_date: NaiveDate = row.try_get("stat_date")?;
        let pid: String = row.try_get("provider_id")?;
        let mid: String = row.try_get("model_id")?;
        let (_, provider_name, provider_icon, _) = catalog.directory.provider_display(&pid);
        let (model_slug, model_name, model_icon, _) = catalog.directory.model_display(&pid, &mid);
        let slice = DailyModelSlice {
            model_id: mid,
            model_slug,
            model_name,
            model_icon,
            provider_id: pid,
            provider_name,
            provider_icon,
            total_tokens: row.try_get("total_tokens")?,
            input_tokens: row.try_get("input_tokens")?,
            output_tokens: row.try_get("output_tokens")?,
            cache_read_tokens: row.try_get("cache_read_tokens")?,
        };
        by_date.entry(bucket_date).or_default().push(slice);
    }

    Ok(by_date
        .into_iter()
        .map(|(date, models)| DailyModelDay { date, models })
        .collect())
}

/// Builds catalog filter options `(projects, providers, models)` for telemetry pages.
#[must_use]
pub fn catalog_filter_options(
    catalog: &RuntimeCatalog,
) -> (
    Vec<FilterEntityItem>,
    Vec<FilterEntityItem>,
    Vec<FilterEntityItem>,
) {
    let projects = catalog
        .projects
        .iter()
        .map(|p| FilterEntityItem {
            id: p.id.clone(),
            slug: p.slug.clone(),
            name: p.name.clone(),
            icon: p.icon.clone(),
            is_deleted: false,
        })
        .collect();
    let providers = catalog
        .providers
        .iter()
        .map(|p| FilterEntityItem {
            id: p.id.clone(),
            slug: p.slug.clone(),
            name: p.name.clone(),
            icon: p.icon.clone(),
            is_deleted: false,
        })
        .collect();
    let mut seen_models = BTreeSet::new();
    let mut models = Vec::new();
    for provider in &catalog.providers {
        for model in &provider.models {
            if seen_models.insert(model.id.clone()) {
                models.push(FilterEntityItem {
                    id: model.id.clone(),
                    slug: model.slug.clone(),
                    name: model.name.clone(),
                    icon: model.icon.clone(),
                    is_deleted: false,
                });
            }
        }
    }
    (projects, providers, models)
}

/// Computes `(page, page_size, total_pages)` with safe bounds.
#[must_use]
pub fn normalize_pagination(page: u32, page_size: u32, total: i64) -> (u32, u32, u32) {
    let clamped_size = page_size.clamp(1, 100);
    let safe_total = total.max(0);
    let pages_i64 = if safe_total == 0 {
        1
    } else {
        (safe_total - 1) / i64::from(clamped_size) + 1
    };
    let total_pages = u32::try_from(pages_i64).unwrap_or(u32::MAX);
    let clamped_page = page.max(1);
    (clamped_page, clamped_size, total_pages)
}

/// Queries paginated request logs for `GET /api/v1/stats/recent-requests`.
///
/// # Errors
/// Returns an error if the database query fails.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub async fn query_recent_requests(
    pool: &PgPool,
    catalog: &RuntimeCatalog,
    display_currency: Option<&str>,
    project_id: Option<&str>,
    provider_id: Option<&str>,
    model_id: Option<&str>,
    status: Option<&str>,
    start_time: Option<DateTime<Utc>>,
    end_time: Option<DateTime<Utc>>,
    page: u32,
    page_size: u32,
) -> Result<RecentRequestsResponse> {
    let status_filter = match status {
        Some("success" | "error") => status,
        _ => None,
    };
    let clamped_size = page_size.clamp(1, 100);
    let clamped_page = page.max(1);
    let offset = i64::from(clamped_page - 1) * i64::from(clamped_size);

    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;

    let total: i64 = sqlx::query_scalar(
        r"
        SELECT COUNT(*)
        FROM request_logs
        WHERE ($1::TEXT IS NULL OR project_id = $1)
          AND ($2::TEXT IS NULL OR provider_id = $2)
          AND ($3::TEXT IS NULL OR model_id = $3)
          AND (
              $4::TEXT IS NULL
              OR ($4 = 'success' AND status_code < 400 AND COALESCE(upstream_outcome, '') <> 'stream_error' AND COALESCE(downstream_outcome, '') NOT IN ('error', 'disconnected'))
              OR ($4 = 'error' AND (status_code >= 400 OR COALESCE(upstream_outcome, '') = 'stream_error' OR COALESCE(downstream_outcome, '') IN ('error', 'disconnected')))
          )
          AND ($5::TIMESTAMPTZ IS NULL OR created_at >= $5)
          AND ($6::TIMESTAMPTZ IS NULL OR created_at < $6)
        ",
    )
    .bind(project_id)
    .bind(provider_id)
    .bind(model_id)
    .bind(status_filter)
    .bind(start_time)
    .bind(end_time)
    .fetch_one(&mut *tx)
    .await?;

    let rows = sqlx::query(
        r"
        SELECT
            request_uid, created_at,
            project_id, call_model_id,
            provider_id, model_id,
            route_rule_id, attempt_index, status_code, is_stream,
            (attempt_index > 1 OR EXISTS (
                SELECT 1 FROM request_logs AS retry
                WHERE retry.parent_request_uid = COALESCE(log.parent_request_uid, log.request_uid)
                  AND retry.attempt_index > 1
            )) AS has_retries,
            upstream_status_code, downstream_status_code, upstream_outcome, downstream_outcome, token_source, cache_read_reported,
            input_tokens, output_tokens, cache_read_tokens, cache_creation_tokens,
            reasoning_tokens, extra_tokens, total_tokens,
            ttft_ms, first_token_observed, total_duration_ms, decode_tps, e2e_tps,
            billing_currency, billing_amount::text AS billing_amount, billing_status
        FROM request_logs AS log
        WHERE ($1::TEXT IS NULL OR project_id = $1)
          AND ($2::TEXT IS NULL OR provider_id = $2)
          AND ($3::TEXT IS NULL OR model_id = $3)
          AND (
              $4::TEXT IS NULL
              OR ($4 = 'success' AND status_code < 400 AND COALESCE(upstream_outcome, '') <> 'stream_error' AND COALESCE(downstream_outcome, '') NOT IN ('error', 'disconnected'))
              OR ($4 = 'error' AND (status_code >= 400 OR COALESCE(upstream_outcome, '') = 'stream_error' OR COALESCE(downstream_outcome, '') IN ('error', 'disconnected')))
          )
          AND ($5::TIMESTAMPTZ IS NULL OR created_at >= $5)
          AND ($6::TIMESTAMPTZ IS NULL OR created_at < $6)
        ORDER BY created_at DESC, id DESC
        LIMIT $7 OFFSET $8
        ",
    )
    .bind(project_id)
    .bind(provider_id)
    .bind(model_id)
    .bind(status_filter)
    .bind(start_time)
    .bind(end_time)
    .bind(i64::from(clamped_size))
    .bind(offset)
    .fetch_all(&mut *tx)
    .await?;

    let raw_fx: Option<Value> =
        sqlx::query_scalar("SELECT billing_fx_rates FROM catalog_state WHERE singleton")
            .fetch_one(&mut *tx)
            .await?;
    tx.commit().await?;

    let fx_snapshot: Option<RateSnapshot> = raw_fx.map(serde_json::from_value).transpose()?;
    let mut items = Vec::with_capacity(rows.len());

    for row in &rows {
        items.push(map_recent_request_row(
            row,
            catalog,
            display_currency,
            fx_snapshot.as_ref(),
        )?);
    }

    let (page, page_size, total_pages) = normalize_pagination(clamped_page, clamped_size, total);
    let has_next = page < total_pages;
    let (projects, providers, models) = catalog_filter_options(catalog);

    Ok(RecentRequestsResponse {
        items,
        page,
        page_size,
        total,
        total_pages,
        has_next,
        display_currency: display_currency.map(str::to_string),
        projects,
        providers,
        models,
    })
}

/// Calculates cache-read percentage only when the counters establish a valid denominator.
#[allow(clippy::cast_precision_loss)]
fn request_cache_hit_rate(input: i64, cache_read: i64, reported: Option<bool>) -> Option<f64> {
    ((reported == Some(true) || (reported.is_none() && cache_read > 0))
        && input > 0
        && cache_read >= 0
        && cache_read <= input)
        .then(|| (cache_read as f64) * 100.0 / (input as f64))
}

/// Maps one `request_logs` row into a `RecentRequestItem` with catalog directory resolution and FX conversion.
fn map_recent_request_row(
    row: &sqlx::postgres::PgRow,
    catalog: &RuntimeCatalog,
    display_currency: Option<&str>,
    fx_snapshot: Option<&RateSnapshot>,
) -> Result<RecentRequestItem> {
    let project_id: String = row.try_get("project_id")?;
    let call_model_id: String = row.try_get("call_model_id")?;
    let pid: String = row.try_get("provider_id")?;
    let mid: String = row.try_get("model_id")?;
    let route_rule_id: Option<String> = row.try_get("route_rule_id")?;

    let (project_slug, project_name, project_icon, _) =
        catalog.directory.project_display(&project_id);
    let (call_model_slug, call_model_name, call_model_icon, _) =
        catalog.directory.call_model_display(&call_model_id);
    let (provider_slug, provider_name, provider_icon, _) = catalog.directory.provider_display(&pid);
    let (model_slug, model_name, model_icon, _) = catalog.directory.model_display(&pid, &mid);
    let route_rule_name = catalog
        .directory
        .route_display(route_rule_id.as_deref())
        .map(|(_, name, _)| name);

    let billing_currency: Option<String> = row.try_get("billing_currency")?;
    let billing_amount: Option<String> = row.try_get("billing_amount")?;
    let billing_converted_amount = match (&billing_currency, &billing_amount, display_currency) {
        (Some(currency), Some(amount), Some(target)) => {
            Decimal::from_str(amount).ok().and_then(|dec| {
                let values = BTreeMap::from([(currency.clone(), dec)]);
                convert_totals(&values, target, fx_snapshot).map(|v| v.to_string())
            })
        }
        _ => None,
    };

    let input_tokens: i64 = row.try_get("input_tokens")?;
    let cache_read_tokens: i64 = row.try_get("cache_read_tokens")?;
    let cache_reported: Option<bool> = row.try_get("cache_read_reported")?;
    let cache_hit_rate = request_cache_hit_rate(input_tokens, cache_read_tokens, cache_reported);

    Ok(RecentRequestItem {
        request_uid: row.try_get("request_uid")?,
        created_at: row.try_get("created_at")?,
        project_id,
        project_slug,
        project_name,
        project_icon,
        call_model_id,
        call_model_slug,
        call_model_name,
        call_model_icon,
        provider_id: pid,
        provider_slug,
        provider_name,
        provider_icon,
        model_id: mid,
        model_slug,
        model_name,
        model_icon,
        route_rule_id,
        route_rule_name,
        attempt_index: row.try_get("attempt_index")?,
        has_retries: row.try_get("has_retries")?,
        status_code: row.try_get("status_code")?,
        upstream_status_code: row.try_get("upstream_status_code")?,
        downstream_status_code: row.try_get("downstream_status_code")?,
        upstream_outcome: row.try_get("upstream_outcome")?,
        downstream_outcome: row.try_get("downstream_outcome")?,
        token_source: row.try_get("token_source")?,
        cache_hit_rate,
        is_stream: row.try_get("is_stream")?,
        input_tokens,
        output_tokens: row.try_get("output_tokens")?,
        cache_read_tokens,
        cache_creation_tokens: row.try_get("cache_creation_tokens")?,
        reasoning_tokens: row.try_get("reasoning_tokens")?,
        extra_tokens: row
            .try_get::<Value, _>("extra_tokens")
            .ok()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default(),
        total_tokens: row.try_get("total_tokens")?,
        ttft_ms: row.try_get("ttft_ms")?,
        first_token_observed: row.try_get("first_token_observed")?,
        total_duration_ms: row.try_get("total_duration_ms")?,
        decode_tps: row.try_get("decode_tps")?,
        e2e_tps: row.try_get("e2e_tps")?,
        billing_currency,
        billing_amount,
        billing_converted_amount,
        billing_status: row.try_get("billing_status")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::pki_types::pem::PemObject;

    #[test]
    fn request_cache_rate_preserves_unknown_and_validates_input() {
        assert_eq!(request_cache_hit_rate(100, 80, Some(true)), Some(80.0));
        assert_eq!(request_cache_hit_rate(100, 0, Some(true)), Some(0.0));
        assert_eq!(request_cache_hit_rate(100, 0, None), None);
        assert_eq!(request_cache_hit_rate(100, 20, None), Some(20.0));
        assert_eq!(request_cache_hit_rate(100, 20, Some(false)), None);
        assert_eq!(request_cache_hit_rate(0, 0, Some(true)), None);
        assert_eq!(request_cache_hit_rate(100, 101, Some(true)), None);
    }

    #[test]
    fn pagination_bounds_and_total_pages() {
        assert_eq!(normalize_pagination(0, 0, 0), (1, 1, 1));
        assert_eq!(normalize_pagination(1, 20, 0), (1, 20, 1));
        assert_eq!(normalize_pagination(1, 20, 20), (1, 20, 1));
        assert_eq!(normalize_pagination(2, 20, 21), (2, 20, 2));
        assert_eq!(normalize_pagination(3, 500, 250), (3, 100, 3));
    }

    #[test]
    fn url_ssl_root_cert_detection_matches_sqlx_keys() {
        assert!(url_has_ssl_root_cert(
            "postgres://u:p@db:5432/linguist?sslmode=verify-full&sslrootcert=/config/ca.pem"
        ));
        assert!(url_has_ssl_root_cert(
            "postgres://u:p@db:5432/linguist?ssl-root-cert=/ca.pem"
        ));
        assert!(url_has_ssl_root_cert(
            "postgres://u:p@db:5432/linguist?SSL-CA=/ca.pem"
        ));
        assert!(!url_has_ssl_root_cert(
            "postgres://u:p@db:5432/linguist?sslmode=verify-full"
        ));
        assert!(!url_has_ssl_root_cert("postgres://u:p@db:5432/linguist"));
    }

    #[test]
    fn pem_encoding_roundtrips_der_certificates() {
        let sample_bytes: Vec<u8> = (0u8..=70).collect();
        let certs = [CertificateDer::from(sample_bytes.clone())];
        let pem = encode_certificates_pem(&certs);
        let decoded: Vec<CertificateDer<'static>> = CertificateDer::pem_slice_iter(&pem)
            .filter_map(Result::ok)
            .collect();
        assert_eq!(decoded.len(), 1);
        assert_eq!(decoded[0].as_ref(), sample_bytes.as_slice());
    }

    #[sqlx::test(migrations = "./migrations")]
    #[ignore = "requires a disposable PostgreSQL server via DATABASE_URL"]
    async fn recent_requests_filter_both_open_ends_and_count(pool: PgPool) -> Result<()> {
        sqlx::query("INSERT INTO catalog_providers (id, slug, position, name, icon) VALUES ('prv_11111111', 'provider', 0, 'Provider', 'openai')").execute(&pool).await?;
        sqlx::query("INSERT INTO catalog_provider_models (id, provider_id, slug, position, name, icon) VALUES ('mdl_11111111', 'prv_11111111', 'model', 0, 'Model', 'openai')").execute(&pool).await?;
        sqlx::query("INSERT INTO catalog_projects (id, slug, position, name, icon, api_key) VALUES ('prj_11111111', 'proj', 0, 'Proj', 'openai', 'test')").execute(&pool).await?;
        sqlx::query("INSERT INTO catalog_project_models (id, project_id, slug, position, name, icon) VALUES ('cml_11111111', 'prj_11111111', 'cm', 0, 'CM', 'openai')").execute(&pool).await?;
        let times = [
            "2026-12-01T00:00:00Z",
            "2026-12-02T00:00:00Z",
            "2026-12-03T00:00:00Z",
        ];
        for time in &times {
            sqlx::query("INSERT INTO request_logs (request_uid, created_at, project_id, call_model_id, provider_id, model_id, status_code, is_stream) VALUES ($1, $2, 'prj_11111111', 'cml_11111111', 'prv_11111111', 'mdl_11111111', 200, true)")
                .bind(Uuid::new_v4())
                .bind(DateTime::parse_from_rfc3339(time)?.with_timezone(&Utc))
                .execute(&pool).await?;
        }
        let catalog = RuntimeCatalog::new(vec![], vec![], vec![]);
        let start = DateTime::parse_from_rfc3339(times[1])?.with_timezone(&Utc);
        let end = DateTime::parse_from_rfc3339(times[2])?.with_timezone(&Utc);
        let query = |from, to| {
            query_recent_requests(
                &pool, &catalog, None, None, None, None, None, from, to, 1, 1,
            )
        };
        let both = query(Some(start), Some(end)).await?;
        assert_eq!(both.total, 1);
        assert_eq!(both.items[0].created_at, start);
        assert_eq!(query(None, Some(end)).await?.total, 2);
        assert_eq!(query(Some(start), None).await?.total, 2);
        assert_eq!(query(None, None).await?.total, 3);
        Ok(())
    }

    #[sqlx::test(migrations = "./migrations")]
    #[ignore = "requires a disposable PostgreSQL server via DATABASE_URL"]
    async fn billing_persists_unpriced_and_deduplicates_request_uid(pool: PgPool) -> Result<()> {
        sqlx::query("INSERT INTO catalog_providers (id, slug, position, name, icon) VALUES ('prv_11111111', 'provider', 0, 'Provider', 'openai')").execute(&pool).await?;
        sqlx::query("INSERT INTO catalog_provider_models (id, provider_id, slug, position, name, icon) VALUES ('mdl_11111111', 'prv_11111111', 'model', 0, 'Model', 'openai')").execute(&pool).await?;
        sqlx::query("INSERT INTO catalog_projects (id, slug, position, name, icon, api_key) VALUES ('prj_11111111', 'proj', 0, 'Proj', 'openai', 'k-test')").execute(&pool).await?;
        sqlx::query("INSERT INTO catalog_project_models (id, project_id, slug, position, name, icon) VALUES ('cml_11111111', 'prj_11111111', 'cm', 0, 'CM', 'openai')").execute(&pool).await?;
        sqlx::query("INSERT INTO catalog_route_rules (id, slug, position, name, icon) VALUES ('rte_11111111', 'r1', 0, 'R1', 'openrouter')").execute(&pool).await?;

        let now = Utc::now();
        let mut rng = 5;
        let entry = DemoModelEntry {
            provider_id: "prv_11111111",
            model_id: "mdl_11111111",
            project_id: "prj_11111111",
            call_model_id: "cml_11111111",
            route_rule_id: Some("rte_11111111"),
            base_tps: 10.0,
            base_ttft: 20.0,
        };
        let mut record = build_demo_record(&entry, now, 0, &mut rng);
        let config = DatabaseConfig::default();
        let engine =
            crate::script_engine::ScriptEngine::new(crate::config::ScriptEngineConfig::default());
        persist_request_log(&pool, &config, 0, &engine, &mut record).await?;
        persist_request_log(&pool, &config, 0, &engine, &mut record).await?;
        let status: String =
            sqlx::query_scalar("SELECT billing_status FROM request_logs WHERE request_uid=$1")
                .bind(record.request_uid)
                .fetch_one(&pool)
                .await?;
        assert_eq!(status, "unpriced");
        let count: i64 = sqlx::query_scalar(
            "SELECT request_count FROM daily_model_stats WHERE provider_id='prv_11111111'",
        )
        .fetch_one(&pool)
        .await?;
        assert_eq!(count, 1);
        Ok(())
    }
}
