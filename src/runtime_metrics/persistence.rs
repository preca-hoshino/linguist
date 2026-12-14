//! Asynchronous PostgreSQL persistence and retention cleanup for coarse runtime samples.

use std::time::Duration;

use anyhow::Result;
use sqlx::PgPool;
use tokio::sync::mpsc;
use tracing::warn;

use super::RuntimeSample;

/// Bounded queue capacity for pending coarse samples (~1 hour of 60s samples).
const PERSIST_QUEUE_CAPACITY: usize = 64;

/// Retention pruning interval (1 hour).
const RETENTION_CLEANUP_INTERVAL_SECS: u64 = 3600;

/// Retention period in PostgreSQL (`95 days`, covering up to `90d` preset queries).
const RETENTION_DAYS: &str = "95 days";

/// Converts an unsigned 64-bit integer cleanly to `BIGINT` (`i64`).
fn u64_to_i64(val: u64) -> i64 {
    i64::try_from(val).unwrap_or(i64::MAX)
}

/// Inserts a single coarse 60-second [`RuntimeSample`] into `runtime_metrics_samples`.
pub(crate) async fn insert_runtime_sample(pool: &PgPool, s: &RuntimeSample) -> Result<()> {
    sqlx::query(
        r"
        INSERT INTO runtime_metrics_samples (
            sampled_at, rss_mb, peak_rss_mb, cgroup_mb, cpu_percent,
            open_fds, threads, inbound_inflight, active_sse_streams, outbound_inflight,
            inbound_rps, inbound_proxy_rps, inbound_api_rps, inbound_other_rps,
            inbound_2xx, inbound_3xx, inbound_4xx, inbound_5xx,
            inbound_rx_bps, inbound_tx_bps, outbound_rps,
            outbound_2xx, outbound_429, outbound_err, outbound_conn_err, outbound_sse_interrupted,
            outbound_tx_bps, outbound_rx_bps, avg_routing_ms, avg_prep_ms,
            pg_active, pg_idle, log_queue_depth, log_persisted_rps,
            script_calls_rps, script_errors,
            redis_hits_rps, redis_misses_rps, redis_writes_rps, redis_errors, redis_avg_latency_ms
        ) VALUES (
            $1, $2, $3, $4, $5,
            $6, $7, $8, $9, $10,
            $11, $12, $13, $14,
            $15, $16, $17, $18,
            $19, $20, $21,
            $22, $23, $24, $25, $26,
            $27, $28, $29, $30,
            $31, $32, $33, $34,
            $35, $36,
            $37, $38, $39, $40, $41
        )
        ",
    )
    .bind(s.timestamp)
    .bind(s.rss_mb)
    .bind(s.peak_rss_mb)
    .bind(s.cgroup_mb)
    .bind(s.cpu_percent)
    .bind(s.open_fds.map(u64_to_i64))
    .bind(s.threads.map(u64_to_i64))
    .bind(u64_to_i64(s.inbound_inflight))
    .bind(u64_to_i64(s.active_sse_streams))
    .bind(u64_to_i64(s.outbound_inflight))
    .bind(s.inbound_rps)
    .bind(s.inbound_proxy_rps)
    .bind(s.inbound_api_rps)
    .bind(s.inbound_other_rps)
    .bind(u64_to_i64(s.inbound_2xx))
    .bind(u64_to_i64(s.inbound_3xx))
    .bind(u64_to_i64(s.inbound_4xx))
    .bind(u64_to_i64(s.inbound_5xx))
    .bind(s.inbound_rx_bps)
    .bind(s.inbound_tx_bps)
    .bind(s.outbound_rps)
    .bind(u64_to_i64(s.outbound_2xx))
    .bind(u64_to_i64(s.outbound_429))
    .bind(u64_to_i64(s.outbound_err))
    .bind(u64_to_i64(s.outbound_conn_err))
    .bind(u64_to_i64(s.outbound_sse_interrupted))
    .bind(s.outbound_tx_bps)
    .bind(s.outbound_rx_bps)
    .bind(s.avg_routing_ms)
    .bind(s.avg_prep_ms)
    .bind(i32::try_from(s.pg_active).unwrap_or(i32::MAX))
    .bind(i32::try_from(s.pg_idle).unwrap_or(i32::MAX))
    .bind(u64_to_i64(s.log_queue_depth))
    .bind(s.log_persisted_rps)
    .bind(s.script_calls_rps)
    .bind(u64_to_i64(s.script_errors))
    .bind(s.redis_hits_rps)
    .bind(s.redis_misses_rps)
    .bind(s.redis_writes_rps)
    .bind(u64_to_i64(s.redis_errors))
    .bind(s.redis_avg_latency_ms)
    .execute(pool)
    .await?;
    Ok(())
}

/// Deletes persisted runtime samples older than the retention window.
async fn prune_expired_samples(pool: &PgPool) -> Result<()> {
    sqlx::query("DELETE FROM runtime_metrics_samples WHERE sampled_at < now() - $1::interval")
        .bind(RETENTION_DAYS)
        .execute(pool)
        .await?;
    Ok(())
}

/// Spawns the background runtime sample persistence and hourly pruning task.
pub(super) fn spawn_persister(pool: PgPool) -> mpsc::Sender<RuntimeSample> {
    let (tx, mut rx) = mpsc::channel::<RuntimeSample>(PERSIST_QUEUE_CAPACITY);
    tokio::spawn(async move {
        let mut cleanup =
            tokio::time::interval(Duration::from_secs(RETENTION_CLEANUP_INTERVAL_SECS));
        cleanup.tick().await;
        loop {
            tokio::select! {
                maybe_sample = rx.recv() => {
                    let Some(sample) = maybe_sample else {
                        break;
                    };
                    if let Err(err) = insert_runtime_sample(&pool, &sample).await {
                        warn!(error = %err, "failed to persist coarse runtime sample");
                    }
                }
                _ = cleanup.tick() => {
                    if let Err(err) = prune_expired_samples(&pool).await {
                        warn!(error = %err, "runtime metrics retention cleanup failed");
                    }
                }
            }
        }
    });
    tx
}
