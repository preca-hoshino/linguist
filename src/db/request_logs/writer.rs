//! Background telemetry writer task and public enqueue handle.

use futures::{StreamExt, stream::FuturesUnordered};
use sqlx::PgPool;
use tokio::sync::mpsc;
use tracing::{error, warn};

use crate::billing::{BillingResult, evaluate_record_billing};
use crate::config::DatabaseConfig;
use crate::models::RequestLogRecord;
use crate::script_engine::ScriptEngine;

use super::persist::persist_request_log_batch;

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
        engine: ScriptEngine,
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
        engine: ScriptEngine,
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
/// Maximum number of records evaluating billing at once in the writer.
const LOG_BATCH_BILLING_CONCURRENCY: usize = 4;
/// Maximum time to wait for additional records after the first record enters a batch.
const LOG_BATCH_MAX_WAIT: std::time::Duration = std::time::Duration::from_millis(200);

/// Background micro-batching loop for `LogWriterHandle`.
async fn run_log_writer_loop(
    pool: PgPool,
    config: DatabaseConfig,
    tz_offset_secs: i32,
    engine: ScriptEngine,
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
    engine: &ScriptEngine,
    batch: &mut Vec<RequestLogRecord>,
    counters: &LogWriterCounters,
    realtime: Option<&std::sync::Arc<crate::realtime::RealtimeHub>>,
) {
    if batch.is_empty() {
        return;
    }

    let billings = evaluate_batch_billing(engine, batch).await;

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

/// Evaluates records with a bounded number of in-flight futures and restores input order.
async fn evaluate_batch_billing(
    engine: &ScriptEngine,
    batch: &mut [RequestLogRecord],
) -> Vec<BillingResult> {
    let mut evaluated = Vec::with_capacity(batch.len());
    let mut remaining = batch.iter_mut().enumerate();
    let mut pending = FuturesUnordered::new();
    for (index, record) in remaining.by_ref().take(LOG_BATCH_BILLING_CONCURRENCY) {
        pending.push(evaluate_indexed_record(engine, index, record));
    }
    while let Some(result) = pending.next().await {
        evaluated.push(result);
        if let Some((index, record)) = remaining.next() {
            pending.push(evaluate_indexed_record(engine, index, record));
        }
    }
    // SQL persistence zips billing results with the input records, not completion order.
    evaluated.sort_unstable_by_key(|(index, _)| *index);
    evaluated.into_iter().map(|(_, billing)| billing).collect()
}

/// Pairs each completed billing evaluation with the record it belongs to.
async fn evaluate_indexed_record(
    engine: &ScriptEngine,
    index: usize,
    record: &mut RequestLogRecord,
) -> (usize, BillingResult) {
    (index, evaluate_record_billing(engine, record).await)
}
