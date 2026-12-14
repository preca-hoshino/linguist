//! Live PostgreSQL, Redis, catalog sync, and persistence-queue storage telemetry.

use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::{PgPool, Row};

use crate::db::catalog::catalog_status;
use crate::redis_store::RedisInfoSummary;
use crate::state::AppState;

/// Storage statistics for one PostgreSQL user table.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PostgresTableStat {
    /// Unqualified PostgreSQL table name.
    pub table_name: String,
    /// Total relation disk usage including table heap, TOAST, and indexes (bytes).
    pub total_bytes: u64,
    /// Core table heap + TOAST disk usage (bytes).
    pub table_bytes: u64,
    /// Index disk usage (bytes).
    pub index_bytes: u64,
    /// Estimated live tuple count from `pg_stat_user_tables`.
    pub row_estimate: u64,
}

/// Write activity and scan counters for one PostgreSQL user table.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PostgresWriteTableStat {
    /// Unqualified PostgreSQL table name.
    pub table_name: String,
    /// Total write tuples (`inserts + updates + deletes`).
    pub total_writes: u64,
    /// Cumulative inserted rows (`n_tup_ins`).
    pub inserts: u64,
    /// Cumulative updated rows (`n_tup_upd`).
    pub updates: u64,
    /// Cumulative deleted rows (`n_tup_del`).
    pub deletes: u64,
    /// Estimated dead tuples awaiting vacuum (`n_dead_tup`).
    pub dead_tuples: u64,
    /// Sequential table scans (`seq_scan`).
    pub seq_scans: u64,
    /// Index scans (`idx_scan`).
    pub idx_scans: u64,
}

/// Live PostgreSQL server, pool, buffer-cache, transaction, and table-size telemetry.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PostgresStorageStats {
    /// Whether PostgreSQL is configured and reachable.
    pub connected: bool,
    /// PostgreSQL server version (`current_setting('server_version')`).
    pub version: String,
    /// Active database name (`current_database()`).
    pub database_name: String,
    /// Total size of the active database in bytes (`pg_database_size`).
    pub database_size_bytes: u64,
    /// Gateway `SQLx` pool current open connections.
    pub pool_size: u32,
    /// Gateway `SQLx` pool idle connections.
    pub pool_idle: u32,
    /// Gateway `SQLx` configured maximum connections.
    pub pool_max: u32,
    /// Active server backends connected to this database (`pg_stat_activity`).
    pub active_connections: u64,
    /// Idle server backends connected to this database (`pg_stat_activity`).
    pub idle_connections: u64,
    /// Idle-in-transaction server backends (`pg_stat_activity`).
    pub idle_in_tx_connections: u64,
    /// Other/background server backends connected to this database.
    pub other_connections: u64,
    /// Total server backends connected to this database.
    pub total_connections: u64,
    /// Server-wide `max_connections` setting.
    pub max_connections: u64,
    /// Total user table heap + TOAST disk usage across all user tables (bytes).
    pub total_table_bytes: u64,
    /// Total index disk usage across all user tables (bytes).
    pub total_index_bytes: u64,
    /// Cumulative sequential scans across all user tables.
    pub total_seq_scans: u64,
    /// Cumulative index scans across all user tables.
    pub total_idx_scans: u64,
    /// Shared buffer cache hit ratio (`0.0..=100.0`).
    pub cache_hit_ratio: f64,
    /// Committed transactions (`xact_commit`).
    pub tx_committed: u64,
    /// Rolled-back transactions (`xact_rollback`).
    pub tx_rolled_back: u64,
    /// Deadlocks detected (`deadlocks`).
    pub deadlocks: u64,
    /// Sequential/index rows returned (`tup_returned`).
    pub tup_returned: u64,
    /// Index/bitmap rows fetched (`tup_fetched`).
    pub tup_fetched: u64,
    /// Total rows inserted (`tup_inserted`).
    pub tup_inserted: u64,
    /// Total rows updated (`tup_updated`).
    pub tup_updated: u64,
    /// Total rows deleted (`tup_deleted`).
    pub tup_deleted: u64,
    /// Total user tables discovered in `pg_stat_user_tables`.
    pub total_tables: usize,
    /// Top 10 largest user tables by total relation size.
    pub top_tables: Vec<PostgresTableStat>,
    /// Top 10 most write-active user tables by tuple write volume.
    pub top_write_tables: Vec<PostgresWriteTableStat>,
}

/// Combined client-side and server-side Redis telemetry.
#[derive(Debug, Clone, Default, Serialize)]
#[allow(clippy::struct_excessive_bools)]
#[serde(rename_all = "camelCase")]
pub struct RedisStorageStats {
    /// Whether Redis is enabled in configuration.
    pub enabled: bool,
    /// Whether the gateway Redis client is currently healthy.
    pub connected: bool,
    /// Configured key namespace prefix.
    pub key_prefix: String,
    /// Whether Redis Pub/Sub catalog invalidation is enabled.
    pub pubsub_enabled: bool,
    /// Whether fail-open degradation is enabled.
    pub fail_open: bool,
    /// Cumulative Redis commands executed by this gateway instance.
    pub ops_total: u64,
    /// Cumulative gateway Redis read hits.
    pub hits: u64,
    /// Cumulative gateway Redis read misses.
    pub misses: u64,
    /// Cumulative gateway Redis write/delete/publish commands.
    pub writes: u64,
    /// Cumulative gateway Redis errors.
    pub errors: u64,
    /// Most recent gateway Redis command latency (ms).
    pub last_latency_ms: f64,
    /// Gateway client Redis hit rate percentage (`0.0..=100.0`).
    pub hit_rate: f64,
    /// Live server-side `INFO` metrics when reachable.
    pub server: Option<RedisInfoSummary>,
}

/// Runtime catalog revision synchronization status.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogStorageStatus {
    /// Committed database catalog revision.
    pub revision: i64,
    /// In-memory loaded runtime catalog revision.
    pub loaded_revision: i64,
    /// Whether the runtime snapshot matches the committed DB revision.
    pub synced: bool,
    /// Persistence backend mode (`"postgres"`).
    pub write_mode: String,
    /// Last committed catalog mutation timestamp.
    pub updated_at: Option<DateTime<Utc>>,
}

/// Asynchronous database log-writer queue snapshot.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogQueueStorageStats {
    /// Current queued items awaiting flush.
    pub queue_depth: u64,
    /// Bounded channel capacity.
    pub queue_capacity: u64,
    /// Total items enqueued since startup.
    pub enqueued: u64,
    /// Total items persisted to PostgreSQL.
    pub persisted: u64,
    /// Total transient write retries.
    pub retries: u64,
    /// Total items dropped due to full queue.
    pub dropped: u64,
}

/// Combined live infrastructure telemetry response for `/api/v1/stats/monitoring/storage`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageMonitoringResponse {
    /// PostgreSQL server, pool, cache, transaction, and table metrics.
    pub postgres: PostgresStorageStats,
    /// Redis client and server metrics.
    pub redis: RedisStorageStats,
    /// Catalog revision sync state.
    pub catalog: CatalogStorageStatus,
    /// Async log-writer queue telemetry.
    pub log_queue: LogQueueStorageStats,
}

/// Converts a non-negative `i64` SQL counter/size to `u64`.
fn non_neg_u64(v: Option<i64>) -> u64 {
    v.and_then(|n| u64::try_from(n).ok()).unwrap_or(0)
}

/// Queries PostgreSQL server, pool, cache, transaction, and top-table storage statistics.
async fn query_postgres_storage_stats(
    pool: Option<&PgPool>,
    state: &AppState,
    catalog: &mut CatalogStorageStatus,
    loaded_revision: i64,
) -> Result<PostgresStorageStats> {
    let (pool_size, pool_idle) = state.db_pool.as_ref().map_or((0, 0), |p| {
        (p.size(), u32::try_from(p.num_idle()).unwrap_or(0))
    });
    let mut postgres = PostgresStorageStats {
        pool_size,
        pool_idle,
        pool_max: state.config.database.max_connections,
        ..PostgresStorageStats::default()
    };

    let Some(pool) = pool else {
        return Ok(postgres);
    };

    if let Ok(status) = catalog_status(pool).await {
        catalog.revision = status.revision;
        catalog.synced = status.revision == loaded_revision;
        catalog.updated_at = status.updated_at;
    }

    let summary_row = sqlx::query(
        r"
        SELECT
            current_setting('server_version') AS version,
            current_database() AS database_name,
            pg_database_size(current_database())::BIGINT AS db_size,
            COALESCE(NULLIF(current_setting('max_connections'), '')::BIGINT, 0) AS max_conn,
            (SELECT COUNT(*)::BIGINT FROM pg_stat_activity WHERE datname = current_database() AND state = 'active') AS active_conn,
            (SELECT COUNT(*)::BIGINT FROM pg_stat_activity WHERE datname = current_database() AND state = 'idle') AS idle_conn,
            (SELECT COUNT(*)::BIGINT FROM pg_stat_activity WHERE datname = current_database() AND state = 'idle in transaction') AS idle_in_tx_conn,
            (SELECT COUNT(*)::BIGINT FROM pg_stat_activity WHERE datname = current_database() AND (state IS NULL OR state NOT IN ('active', 'idle', 'idle in transaction'))) AS other_conn,
            (SELECT COUNT(*)::BIGINT FROM pg_stat_activity WHERE datname = current_database()) AS total_conn,
            (SELECT COUNT(*)::BIGINT FROM pg_stat_user_tables) AS total_tables,
            (SELECT COALESCE(SUM(pg_table_size(relid)), 0)::BIGINT FROM pg_stat_user_tables) AS total_table_bytes,
            (SELECT COALESCE(SUM(pg_indexes_size(relid)), 0)::BIGINT FROM pg_stat_user_tables) AS total_index_bytes,
            (SELECT COALESCE(SUM(seq_scan), 0)::BIGINT FROM pg_stat_user_tables) AS total_seq_scans,
            (SELECT COALESCE(SUM(idx_scan), 0)::BIGINT FROM pg_stat_user_tables) AS total_idx_scans,
            d.xact_commit::BIGINT AS tx_committed,
            d.xact_rollback::BIGINT AS tx_rolled_back,
            d.deadlocks::BIGINT AS deadlocks,
            d.tup_returned::BIGINT AS tup_returned,
            d.tup_fetched::BIGINT AS tup_fetched,
            d.tup_inserted::BIGINT AS tup_inserted,
            d.tup_updated::BIGINT AS tup_updated,
            d.tup_deleted::BIGINT AS tup_deleted,
            CASE
                WHEN (d.blks_hit + d.blks_read) > 0
                    THEN (d.blks_hit::DOUBLE PRECISION * 100.0) / (d.blks_hit + d.blks_read)::DOUBLE PRECISION
                ELSE 100.0
            END AS cache_hit_ratio
        FROM pg_stat_database d
        WHERE d.datname = current_database()
        ",
    )
    .fetch_optional(pool)
    .await?;

    if let Some(row) = summary_row {
        postgres.connected = true;
        postgres.version = row.try_get("version")?;
        postgres.database_name = row.try_get("database_name")?;
        postgres.database_size_bytes = non_neg_u64(row.try_get("db_size")?);
        postgres.max_connections = non_neg_u64(row.try_get("max_conn")?);
        postgres.active_connections = non_neg_u64(row.try_get("active_conn")?);
        postgres.idle_connections = non_neg_u64(row.try_get("idle_conn")?);
        postgres.idle_in_tx_connections = non_neg_u64(row.try_get("idle_in_tx_conn")?);
        postgres.other_connections = non_neg_u64(row.try_get("other_conn")?);
        postgres.total_connections = non_neg_u64(row.try_get("total_conn")?);
        postgres.total_table_bytes = non_neg_u64(row.try_get("total_table_bytes")?);
        postgres.total_index_bytes = non_neg_u64(row.try_get("total_index_bytes")?);
        postgres.total_seq_scans = non_neg_u64(row.try_get("total_seq_scans")?);
        postgres.total_idx_scans = non_neg_u64(row.try_get("total_idx_scans")?);
        postgres.total_tables = usize::try_from(
            non_neg_u64(row.try_get("total_tables")?),
        )
        .unwrap_or(0);
        postgres.tx_committed = non_neg_u64(row.try_get("tx_committed")?);
        postgres.tx_rolled_back = non_neg_u64(row.try_get("tx_rolled_back")?);
        postgres.deadlocks = non_neg_u64(row.try_get("deadlocks")?);
        postgres.tup_returned = non_neg_u64(row.try_get("tup_returned")?);
        postgres.tup_fetched = non_neg_u64(row.try_get("tup_fetched")?);
        postgres.tup_inserted = non_neg_u64(row.try_get("tup_inserted")?);
        postgres.tup_updated = non_neg_u64(row.try_get("tup_updated")?);
        postgres.tup_deleted = non_neg_u64(row.try_get("tup_deleted")?);
        postgres.cache_hit_ratio = row.try_get("cache_hit_ratio")?;
    }

    let (top_tables, top_write_tables) = query_postgres_top_tables(pool).await?;
    postgres.top_tables = top_tables;
    postgres.top_write_tables = top_write_tables;

    Ok(postgres)
}

/// Queries top-10 tables by disk usage and top-10 tables by tuple write volume.
async fn query_postgres_top_tables(
    pool: &PgPool,
) -> Result<(Vec<PostgresTableStat>, Vec<PostgresWriteTableStat>)> {
    let table_rows = sqlx::query(
        r"
        SELECT
            relname AS table_name,
            pg_total_relation_size(relid)::BIGINT AS total_bytes,
            pg_table_size(relid)::BIGINT AS table_bytes,
            pg_indexes_size(relid)::BIGINT AS index_bytes,
            GREATEST(n_live_tup, 0)::BIGINT AS row_estimate
        FROM pg_stat_user_tables
        ORDER BY pg_total_relation_size(relid) DESC, relname ASC
        LIMIT 10
        ",
    )
    .fetch_all(pool)
    .await?;

    let top_tables = table_rows
        .into_iter()
        .map(|r| -> Result<PostgresTableStat> {
            Ok(PostgresTableStat {
                table_name: r.try_get("table_name")?,
                total_bytes: non_neg_u64(r.try_get("total_bytes")?),
                table_bytes: non_neg_u64(r.try_get("table_bytes")?),
                index_bytes: non_neg_u64(r.try_get("index_bytes")?),
                row_estimate: non_neg_u64(r.try_get("row_estimate")?),
            })
        })
        .collect::<Result<Vec<_>>>()?;

    let write_rows = sqlx::query(
        r"
        SELECT
            relname AS table_name,
            GREATEST(n_tup_ins + n_tup_upd + n_tup_del, 0)::BIGINT AS total_writes,
            GREATEST(n_tup_ins, 0)::BIGINT AS inserts,
            GREATEST(n_tup_upd, 0)::BIGINT AS updates,
            GREATEST(n_tup_del, 0)::BIGINT AS deletes,
            GREATEST(n_dead_tup, 0)::BIGINT AS dead_tuples,
            GREATEST(COALESCE(seq_scan, 0), 0)::BIGINT AS seq_scans,
            GREATEST(COALESCE(idx_scan, 0), 0)::BIGINT AS idx_scans
        FROM pg_stat_user_tables
        WHERE (n_tup_ins + n_tup_upd + n_tup_del) > 0
        ORDER BY (n_tup_ins + n_tup_upd + n_tup_del) DESC, relname ASC
        LIMIT 10
        ",
    )
    .fetch_all(pool)
    .await?;

    let top_write_tables = write_rows
        .into_iter()
        .map(|r| -> Result<PostgresWriteTableStat> {
            Ok(PostgresWriteTableStat {
                table_name: r.try_get("table_name")?,
                total_writes: non_neg_u64(r.try_get("total_writes")?),
                inserts: non_neg_u64(r.try_get("inserts")?),
                updates: non_neg_u64(r.try_get("updates")?),
                deletes: non_neg_u64(r.try_get("deletes")?),
                dead_tuples: non_neg_u64(r.try_get("dead_tuples")?),
                seq_scans: non_neg_u64(r.try_get("seq_scans")?),
                idx_scans: non_neg_u64(r.try_get("idx_scans")?),
            })
        })
        .collect::<Result<Vec<_>>>()?;

    Ok((top_tables, top_write_tables))
}

/// Collects client-side and server-side Redis telemetry when Redis is enabled.
async fn query_redis_storage_stats(state: &AppState) -> RedisStorageStats {
    let Some(store) = &state.redis else {
        return RedisStorageStats::default();
    };
    let server = store.info_summary().await.ok();
    let st = store.stats();
    let reads = st.hits + st.misses;
    #[allow(clippy::cast_precision_loss)]
    let hit_rate = if reads > 0 {
        (st.hits as f64) * 100.0 / (reads as f64)
    } else {
        0.0
    };
    #[allow(clippy::cast_precision_loss)]
    let last_latency_ms = st.last_latency_us as f64 / 1000.0;
    RedisStorageStats {
        enabled: true,
        connected: st.connected,
        key_prefix: store.prefix().to_string(),
        pubsub_enabled: store.pubsub_enabled(),
        fail_open: store.fail_open(),
        ops_total: st.ops_total,
        hits: st.hits,
        misses: st.misses,
        writes: st.writes,
        errors: st.errors,
        last_latency_ms,
        hit_rate,
        server,
    }
}

/// Queries live PostgreSQL, Redis, catalog sync, and log-writer storage telemetry.
///
/// # Errors
/// Returns an error if PostgreSQL system catalog queries fail unexpectedly.
pub async fn query_storage_monitoring(
    pool: Option<&PgPool>,
    state: &AppState,
) -> Result<StorageMonitoringResponse> {
    let loaded_revision = state.catalog.load().revision();
    let mut catalog = CatalogStorageStatus {
        revision: loaded_revision,
        loaded_revision,
        synced: true,
        write_mode: "postgres".to_string(),
        updated_at: None,
    };

    let postgres = query_postgres_storage_stats(pool, state, &mut catalog, loaded_revision).await?;
    let redis = query_redis_storage_stats(state).await;

    let lw = state
        .log_writer
        .as_ref()
        .map_or_default(crate::db::LogWriterHandle::stats);
    let log_queue = LogQueueStorageStats {
        queue_depth: lw.queue_depth,
        queue_capacity: lw.queue_capacity,
        enqueued: lw.enqueued,
        persisted: lw.persisted,
        retries: lw.retries,
        dropped: lw.dropped,
    };

    Ok(StorageMonitoringResponse {
        postgres,
        redis,
        catalog,
        log_queue,
    })
}
