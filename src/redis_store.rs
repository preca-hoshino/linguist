//! Optional Redis client wrapper with connection management, fail-open degradation,
//! namespace prefixing, and latency/hit-rate telemetry counters.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use redis::AsyncCommands;
use redis::aio::{ConnectionManager, ConnectionManagerConfig, PubSub};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::sync::RwLock;
use tracing::{info, warn};

use crate::config::RedisConfig;

/// Snapshot of Redis client connectivity, command throughput, hit rate, and latency.
#[derive(Debug, Clone, Copy, Default)]
pub struct RedisStats {
    /// Whether Redis is currently connected and healthy.
    pub connected: bool,
    /// Cumulative Redis commands executed.
    pub ops_total: u64,
    /// Cumulative cache/lookup hits.
    pub hits: u64,
    /// Cumulative cache/lookup misses.
    pub misses: u64,
    /// Cumulative write/delete/publish commands.
    pub writes: u64,
    /// Cumulative command/timeout errors.
    pub errors: u64,
    /// Cumulative command latency in microseconds.
    pub latency_us_sum: u64,
    /// Number of completed timed commands.
    pub latency_count: u64,
    /// Most recent command latency in microseconds.
    pub last_latency_us: u64,
}

/// One Redis command execution summary from `INFO commandstats`.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RedisCommandStat {
    /// Uppercased Redis command name (e.g. `GET`, `SETEX`, `PUBLISH`).
    pub command: String,
    /// Cumulative calls since server start or stats reset.
    pub calls: u64,
    /// Mean execution time per call in milliseconds.
    pub avg_latency_ms: f64,
    /// Cumulative failed calls.
    pub failed_calls: u64,
}

/// Live server-side Redis metrics parsed from `INFO`.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RedisInfoSummary {
    /// Redis server version string (`redis_version`).
    pub server_version: String,
    /// Redis server uptime in seconds (`uptime_in_seconds`).
    pub uptime_secs: u64,
    /// Connected client count (`connected_clients`).
    pub connected_clients: u64,
    /// Allocated memory in bytes (`used_memory`).
    pub used_memory_bytes: u64,
    /// Peak allocated memory in bytes (`used_memory_peak`).
    pub used_memory_peak_bytes: u64,
    /// Dataset payload memory in bytes (`used_memory_dataset`).
    pub used_memory_dataset_bytes: u64,
    /// Internal server overhead memory in bytes (`used_memory_overhead`).
    pub used_memory_overhead_bytes: u64,
    /// Lua engine memory in bytes (`used_memory_lua`).
    pub used_memory_lua_bytes: u64,
    /// Configured `maxmemory` limit in bytes (`0` when unlimited).
    pub max_memory_bytes: u64,
    /// Memory fragmentation ratio (`mem_fragmentation_ratio`).
    pub mem_fragmentation_ratio: f64,
    /// Instantaneous commands per second (`instantaneous_ops_per_sec`).
    pub instantaneous_ops_per_sec: u64,
    /// Total commands processed by Redis server (`total_commands_processed`).
    pub total_commands_processed: u64,
    /// Server-wide keyspace hits (`keyspace_hits`).
    pub keyspace_hits: u64,
    /// Server-wide keyspace misses (`keyspace_misses`).
    pub keyspace_misses: u64,
    /// Server-wide keyspace hit rate percentage (`0.0..=100.0`).
    pub server_hit_rate: f64,
    /// Total expired keys (`expired_keys`).
    pub expired_keys: u64,
    /// Total evicted keys (`evicted_keys`).
    pub evicted_keys: u64,
    /// Sum of keys across all logical DBs in `Keyspace`.
    pub total_keys: u64,
    /// Sum of keys with TTL across all logical DBs in `Keyspace`.
    pub expiring_keys: u64,
    /// Top 10 commands by call volume from `INFO commandstats`.
    pub top_commands: Vec<RedisCommandStat>,
}

/// Lock-free atomic counters for Redis operations.
#[derive(Debug, Default)]
struct RedisCounters {
    /// Current connection health state.
    connected: AtomicBool,
    /// Total commands attempted.
    ops_total: AtomicU64,
    /// Total read hits.
    hits: AtomicU64,
    /// Total read misses.
    misses: AtomicU64,
    /// Total write/delete/publish operations.
    writes: AtomicU64,
    /// Total command/connection errors.
    errors: AtomicU64,
    /// Sum of command latencies in microseconds.
    latency_us_sum: AtomicU64,
    /// Count of completed latency samples.
    latency_count: AtomicU64,
    /// Latest command latency in microseconds.
    last_latency_us: AtomicU64,
}

impl RedisCounters {
    /// Records a completed command latency and clears/sets error state.
    fn record_ok(&self, elapsed: Duration) {
        let us = u64::try_from(elapsed.as_micros()).unwrap_or(u64::MAX);
        self.connected.store(true, Ordering::Relaxed);
        self.ops_total.fetch_add(1, Ordering::Relaxed);
        self.latency_us_sum.fetch_add(us, Ordering::Relaxed);
        self.latency_count.fetch_add(1, Ordering::Relaxed);
        self.last_latency_us.store(us, Ordering::Relaxed);
    }

    /// Records a failed or timed-out command.
    fn record_err(&self, elapsed: Duration, mark_disconnected: bool) {
        let us = u64::try_from(elapsed.as_micros()).unwrap_or(u64::MAX);
        if mark_disconnected {
            self.connected.store(false, Ordering::Relaxed);
        }
        self.ops_total.fetch_add(1, Ordering::Relaxed);
        self.errors.fetch_add(1, Ordering::Relaxed);
        self.latency_us_sum.fetch_add(us, Ordering::Relaxed);
        self.latency_count.fetch_add(1, Ordering::Relaxed);
        self.last_latency_us.store(us, Ordering::Relaxed);
    }
}

/// Thread-safe, cloneable Redis store with automatic reconnect and fail-open degradation.
#[derive(Clone)]
pub struct RedisStore {
    /// Normalized configuration.
    config: RedisConfig,
    /// Underlying Redis client (used for initial connect and dedicated Pub/Sub).
    client: redis::Client,
    /// Multiplexed auto-reconnecting command connection.
    conn: Arc<RwLock<Option<ConnectionManager>>>,
    /// Telemetry counters.
    counters: Arc<RedisCounters>,
}

impl std::fmt::Debug for RedisStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RedisStore")
            .field("config", &self.config)
            .field(
                "connected",
                &self.counters.connected.load(Ordering::Relaxed),
            )
            .finish_non_exhaustive()
    }
}

impl RedisStore {
    /// Initializes a `RedisStore` if `config.enabled` is `true`, otherwise returns `Ok(None)`.
    ///
    /// When `config.fail_open` is `true`, initial connection failures log a warning and spawn
    /// a background reconnect task instead of aborting gateway startup.
    ///
    /// # Errors
    /// Returns an error if the Redis URL is invalid, or if initial connection fails when
    /// `config.fail_open` is `false`.
    pub async fn connect(config: &RedisConfig) -> Result<Option<Self>> {
        if !config.enabled {
            return Ok(None);
        }

        let client = redis::Client::open(config.url.as_str())
            .context("invalid [redis].url connection string")?;

        let store = Self {
            config: config.clone(),
            client,
            conn: Arc::new(RwLock::new(None)),
            counters: Arc::new(RedisCounters::default()),
        };

        match store.try_establish_connection().await {
            Ok(()) => {
                let _ = store.ping().await?;
                info!(key_prefix = %store.prefix(), "connected to Redis");
            }
            Err(err) if config.fail_open => {
                warn!(error = %err, "initial Redis connection failed; continuing in fail-open degraded mode");
            }
            Err(err) => {
                return Err(err).context("failed to connect to Redis (fail_open=false)");
            }
        }

        store.spawn_reconnect_loop();
        Ok(Some(store))
    }

    /// Builds a namespaced Redis key under `{key_prefix}:{subkey}`.
    #[must_use]
    pub fn key(&self, subkey: &str) -> String {
        format!("{}:{}", self.prefix(), subkey)
    }

    /// Returns the normalized non-empty key prefix.
    #[must_use]
    pub fn prefix(&self) -> &str {
        let trimmed = self.config.key_prefix.trim();
        if trimmed.is_empty() {
            "linguist"
        } else {
            trimmed
        }
    }

    /// Returns whether `fail_open` degradation is enabled.
    #[must_use]
    pub const fn fail_open(&self) -> bool {
        self.config.fail_open
    }

    /// Returns whether Redis Pub/Sub catalog sync is enabled.
    #[must_use]
    pub const fn pubsub_enabled(&self) -> bool {
        self.config.pubsub_enabled
    }

    /// Returns current Redis telemetry snapshot.
    #[must_use]
    pub fn stats(&self) -> RedisStats {
        RedisStats {
            connected: self.counters.connected.load(Ordering::Relaxed),
            ops_total: self.counters.ops_total.load(Ordering::Relaxed),
            hits: self.counters.hits.load(Ordering::Relaxed),
            misses: self.counters.misses.load(Ordering::Relaxed),
            writes: self.counters.writes.load(Ordering::Relaxed),
            errors: self.counters.errors.load(Ordering::Relaxed),
            latency_us_sum: self.counters.latency_us_sum.load(Ordering::Relaxed),
            latency_count: self.counters.latency_count.load(Ordering::Relaxed),
            last_latency_us: self.counters.last_latency_us.load(Ordering::Relaxed),
        }
    }

    /// Executes `PING` against Redis and returns round-trip latency in microseconds.
    ///
    /// # Errors
    /// Returns an error if disconnected or the command fails/times out.
    pub async fn ping(&self) -> Result<u64> {
        let mut conn = self.get_conn().await?;
        let t0 = Instant::now();
        let res = tokio::time::timeout(
            self.cmd_timeout(),
            redis::cmd("PING").query_async::<String>(&mut conn),
        )
        .await;
        let elapsed = t0.elapsed();
        match res {
            Ok(Ok(_pong)) => {
                self.counters.record_ok(elapsed);
                Ok(u64::try_from(elapsed.as_micros()).unwrap_or(u64::MAX))
            }
            Ok(Err(err)) => {
                self.counters.record_err(elapsed, true);
                Err(anyhow!("Redis PING failed: {err}"))
            }
            Err(_) => {
                self.counters.record_err(elapsed, true);
                Err(anyhow!("Redis PING timed out"))
            }
        }
    }

    /// Queries Redis `INFO` and parses server memory, throughput, keyspace, and client telemetry.
    ///
    /// # Errors
    /// Returns an error if disconnected or the command fails/times out.
    pub async fn info_summary(&self) -> Result<RedisInfoSummary> {
        let mut conn = self.get_conn().await?;
        let t0 = Instant::now();
        let res = tokio::time::timeout(
            self.cmd_timeout(),
            redis::cmd("INFO")
                .arg("all")
                .query_async::<String>(&mut conn),
        )
        .await;
        let elapsed = t0.elapsed();
        match res {
            Ok(Ok(raw)) => {
                self.counters.record_ok(elapsed);
                Ok(parse_redis_info(&raw))
            }
            Ok(Err(err)) => {
                self.counters.record_err(elapsed, is_connection_error(&err));
                Err(anyhow!("Redis INFO failed: {err}"))
            }
            Err(_) => {
                self.counters.record_err(elapsed, true);
                Err(anyhow!("Redis INFO timed out"))
            }
        }
    }

    /// Reads and deserializes a JSON value from `key`.
    ///
    /// # Errors
    /// Returns an error if Redis is unavailable, times out, or JSON decoding fails.
    pub async fn get_json<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        let mut conn = self.get_conn().await?;
        let t0 = Instant::now();
        let res =
            tokio::time::timeout(self.cmd_timeout(), conn.get::<_, Option<String>>(key)).await;
        let elapsed = t0.elapsed();
        match res {
            Ok(Ok(Some(raw))) => {
                self.counters.record_ok(elapsed);
                self.counters.hits.fetch_add(1, Ordering::Relaxed);
                let parsed: T = serde_json::from_str(&raw)
                    .with_context(|| format!("failed to decode Redis JSON for '{key}'"))?;
                Ok(Some(parsed))
            }
            Ok(Ok(None)) => {
                self.counters.record_ok(elapsed);
                self.counters.misses.fetch_add(1, Ordering::Relaxed);
                Ok(None)
            }
            Ok(Err(err)) => {
                self.counters.record_err(elapsed, is_connection_error(&err));
                Err(anyhow!("Redis GET '{key}' failed: {err}"))
            }
            Err(_) => {
                self.counters.record_err(elapsed, true);
                Err(anyhow!("Redis GET '{key}' timed out"))
            }
        }
    }

    /// Atomically reads and deletes a JSON value (`GETDEL`) for single-use tokens.
    ///
    /// # Errors
    /// Returns an error if Redis is unavailable, times out, or JSON decoding fails.
    pub async fn get_del_json<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        let mut conn = self.get_conn().await?;
        let t0 = Instant::now();
        let res = tokio::time::timeout(
            self.cmd_timeout(),
            redis::cmd("GETDEL")
                .arg(key)
                .query_async::<Option<String>>(&mut conn),
        )
        .await;
        let elapsed = t0.elapsed();
        match res {
            Ok(Ok(Some(raw))) => {
                self.counters.record_ok(elapsed);
                self.counters.hits.fetch_add(1, Ordering::Relaxed);
                let parsed: T = serde_json::from_str(&raw)
                    .with_context(|| format!("failed to decode Redis JSON for '{key}'"))?;
                Ok(Some(parsed))
            }
            Ok(Ok(None)) => {
                self.counters.record_ok(elapsed);
                self.counters.misses.fetch_add(1, Ordering::Relaxed);
                Ok(None)
            }
            Ok(Err(err)) => {
                self.counters.record_err(elapsed, is_connection_error(&err));
                Err(anyhow!("Redis GETDEL '{key}' failed: {err}"))
            }
            Err(_) => {
                self.counters.record_err(elapsed, true);
                Err(anyhow!("Redis GETDEL '{key}' timed out"))
            }
        }
    }

    /// Serializes `value` as JSON and writes it to `key` with expiration `ttl_secs`.
    ///
    /// # Errors
    /// Returns an error if serialization, Redis write, or timeout fails.
    pub async fn set_json_ex<T: Serialize>(
        &self,
        key: &str,
        value: &T,
        ttl_secs: u64,
    ) -> Result<()> {
        let raw = serde_json::to_string(value)
            .with_context(|| format!("failed to serialize Redis JSON for '{key}'"))?;
        let mut conn = self.get_conn().await?;
        let t0 = Instant::now();
        let ttl = ttl_secs.max(1);
        let res =
            tokio::time::timeout(self.cmd_timeout(), conn.set_ex::<_, _, ()>(key, raw, ttl)).await;
        let elapsed = t0.elapsed();
        match res {
            Ok(Ok(())) => {
                self.counters.record_ok(elapsed);
                self.counters.writes.fetch_add(1, Ordering::Relaxed);
                Ok(())
            }
            Ok(Err(err)) => {
                self.counters.record_err(elapsed, is_connection_error(&err));
                Err(anyhow!("Redis SETEX '{key}' failed: {err}"))
            }
            Err(_) => {
                self.counters.record_err(elapsed, true);
                Err(anyhow!("Redis SETEX '{key}' timed out"))
            }
        }
    }

    /// Deletes a key from Redis.
    ///
    /// # Errors
    /// Returns an error if Redis is unavailable or the command fails.
    pub async fn del(&self, key: &str) -> Result<()> {
        let mut conn = self.get_conn().await?;
        let t0 = Instant::now();
        let res = tokio::time::timeout(self.cmd_timeout(), conn.del::<_, ()>(key)).await;
        let elapsed = t0.elapsed();
        match res {
            Ok(Ok(())) => {
                self.counters.record_ok(elapsed);
                self.counters.writes.fetch_add(1, Ordering::Relaxed);
                Ok(())
            }
            Ok(Err(err)) => {
                self.counters.record_err(elapsed, is_connection_error(&err));
                Err(anyhow!("Redis DEL '{key}' failed: {err}"))
            }
            Err(_) => {
                self.counters.record_err(elapsed, true);
                Err(anyhow!("Redis DEL '{key}' timed out"))
            }
        }
    }

    /// Publishes a message to a Redis Pub/Sub channel.
    ///
    /// # Errors
    /// Returns an error if Redis is unavailable or the publish fails.
    pub async fn publish(&self, channel: &str, message: &str) -> Result<()> {
        let mut conn = self.get_conn().await?;
        let t0 = Instant::now();
        let res = tokio::time::timeout(
            self.cmd_timeout(),
            conn.publish::<_, _, i64>(channel, message),
        )
        .await;
        let elapsed = t0.elapsed();
        match res {
            Ok(Ok(_)) => {
                self.counters.record_ok(elapsed);
                self.counters.writes.fetch_add(1, Ordering::Relaxed);
                Ok(())
            }
            Ok(Err(err)) => {
                self.counters.record_err(elapsed, is_connection_error(&err));
                Err(anyhow!("Redis PUBLISH '{channel}' failed: {err}"))
            }
            Err(_) => {
                self.counters.record_err(elapsed, true);
                Err(anyhow!("Redis PUBLISH '{channel}' timed out"))
            }
        }
    }

    /// Opens a dedicated async Pub/Sub connection subscribed to `channel`.
    ///
    /// # Errors
    /// Returns an error if connecting or subscribing fails.
    pub async fn subscribe(&self, channel: &str) -> Result<PubSub> {
        let connect_dur = Duration::from_millis(self.config.connect_timeout_ms.max(100));
        let mut pubsub = tokio::time::timeout(connect_dur, self.client.get_async_pubsub())
            .await
            .map_err(|_| anyhow!("Redis PubSub connect timed out"))?
            .context("failed to open Redis PubSub connection")?;
        tokio::time::timeout(self.cmd_timeout(), pubsub.subscribe(channel))
            .await
            .map_err(|_| anyhow!("Redis SUBSCRIBE '{channel}' timed out"))?
            .with_context(|| format!("failed to subscribe to Redis channel '{channel}'"))?;
        Ok(pubsub)
    }

    /// Returns the configured per-command timeout.
    fn cmd_timeout(&self) -> Duration {
        Duration::from_millis(self.config.command_timeout_ms.max(20))
    }

    /// Returns a cloned `ConnectionManager` or an error if not yet connected.
    async fn get_conn(&self) -> Result<ConnectionManager> {
        let guard = self.conn.read().await;
        guard
            .clone()
            .ok_or_else(|| anyhow!("Redis connection is not established"))
    }

    /// Attempts to build and store a `ConnectionManager`.
    async fn try_establish_connection(&self) -> Result<()> {
        let connect_timeout = Duration::from_millis(self.config.connect_timeout_ms.max(100));
        let response_timeout = self.cmd_timeout();
        let mgr_cfg = ConnectionManagerConfig::new()
            .set_connection_timeout(Some(connect_timeout))
            .set_response_timeout(Some(response_timeout));

        let mgr = tokio::time::timeout(
            connect_timeout + Duration::from_millis(200),
            ConnectionManager::new_with_config(self.client.clone(), mgr_cfg),
        )
        .await
        .map_err(|_| anyhow!("Redis connection attempt timed out"))?
        .context("failed to establish Redis ConnectionManager")?;

        let mut guard = self.conn.write().await;
        *guard = Some(mgr);
        self.counters.connected.store(true, Ordering::Relaxed);
        Ok(())
    }

    /// Spawns a background task that establishes initial connection (if degraded) and
    /// periodically checks Redis health with `PING`.
    fn spawn_reconnect_loop(&self) {
        let store = self.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(10));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                ticker.tick().await;
                let has_conn = store.conn.read().await.is_some();
                if !has_conn {
                    if let Err(err) = store.try_establish_connection().await {
                        store.counters.connected.store(false, Ordering::Relaxed);
                        warn!(error = %err, "Redis reconnect attempt failed");
                    } else if store.ping().await.is_ok() {
                        info!("Redis connection restored");
                    }
                } else if !store.counters.connected.load(Ordering::Relaxed) {
                    let _ = store.ping().await;
                }
            }
        });
    }
}

/// Parses Redis `INFO` text output into a [`RedisInfoSummary`].
fn parse_redis_info(raw: &str) -> RedisInfoSummary {
    let mut out = RedisInfoSummary::default();
    for line in raw.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, val)) = line.split_once(':') else {
            continue;
        };
        match key {
            "redis_version" => out.server_version = val.to_string(),
            "uptime_in_seconds" => out.uptime_secs = val.parse().unwrap_or(0),
            "connected_clients" => out.connected_clients = val.parse().unwrap_or(0),
            "used_memory" => out.used_memory_bytes = val.parse().unwrap_or(0),
            "used_memory_peak" => out.used_memory_peak_bytes = val.parse().unwrap_or(0),
            "used_memory_dataset" => out.used_memory_dataset_bytes = val.parse().unwrap_or(0),
            "used_memory_overhead" => out.used_memory_overhead_bytes = val.parse().unwrap_or(0),
            "used_memory_lua" => out.used_memory_lua_bytes = val.parse().unwrap_or(0),
            "maxmemory" => out.max_memory_bytes = val.parse().unwrap_or(0),
            "mem_fragmentation_ratio" => {
                out.mem_fragmentation_ratio = val.parse().unwrap_or(0.0);
            }
            "instantaneous_ops_per_sec" => {
                out.instantaneous_ops_per_sec = val.parse().unwrap_or(0);
            }
            "total_commands_processed" => {
                out.total_commands_processed = val.parse().unwrap_or(0);
            }
            "keyspace_hits" => out.keyspace_hits = val.parse().unwrap_or(0),
            "keyspace_misses" => out.keyspace_misses = val.parse().unwrap_or(0),
            "expired_keys" => out.expired_keys = val.parse().unwrap_or(0),
            "evicted_keys" => out.evicted_keys = val.parse().unwrap_or(0),
            db if db.starts_with("db") && db[2..].chars().all(|c| c.is_ascii_digit()) => {
                for part in val.split(',') {
                    if let Some(n) = part.strip_prefix("keys=") {
                        out.total_keys += n.parse::<u64>().unwrap_or(0);
                    } else if let Some(n) = part.strip_prefix("expires=") {
                        out.expiring_keys += n.parse::<u64>().unwrap_or(0);
                    }
                }
            }
            cmd if cmd.starts_with("cmdstat_") => {
                let raw_name = &cmd["cmdstat_".len()..];
                let mut calls = 0_u64;
                let mut usec_per_call = 0.0_f64;
                let mut failed_calls = 0_u64;
                for part in val.split(',') {
                    if let Some(v) = part.strip_prefix("calls=") {
                        calls = v.parse().unwrap_or(0);
                    } else if let Some(v) = part.strip_prefix("usec_per_call=") {
                        usec_per_call = v.parse().unwrap_or(0.0);
                    } else if let Some(v) = part.strip_prefix("failed_calls=") {
                        failed_calls = v.parse().unwrap_or(0);
                    }
                }
                if calls > 0 {
                    out.top_commands.push(RedisCommandStat {
                        command: raw_name.replace('|', " ").to_ascii_uppercase(),
                        calls,
                        avg_latency_ms: usec_per_call / 1000.0,
                        failed_calls,
                    });
                }
            }
            _ => {}
        }
    }
    out.top_commands.sort_by(|a, b| {
        b.calls
            .cmp(&a.calls)
            .then_with(|| a.command.cmp(&b.command))
    });
    out.top_commands.truncate(10);
    let reads = out.keyspace_hits + out.keyspace_misses;
    #[allow(clippy::cast_precision_loss)]
    {
        out.server_hit_rate = if reads > 0 {
            (out.keyspace_hits as f64) * 100.0 / (reads as f64)
        } else {
            0.0
        };
    }
    out
}

/// Checks if a `redis::RedisError` represents a connection/IO failure.
fn is_connection_error(err: &redis::RedisError) -> bool {
    err.is_io_error() || err.is_connection_dropped() || err.is_connection_refusal()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn disabled_redis_returns_none() {
        let cfg = RedisConfig::default();
        let res = RedisStore::connect(&cfg).await;
        assert!(res.is_ok());
        assert!(matches!(res, Ok(None)));
    }

    #[test]
    fn parses_redis_info_payload() {
        let sample = "# Server\r\nredis_version:7.2.4\r\nuptime_in_seconds:86400\r\n\
# Clients\r\nconnected_clients:12\r\n\
# Memory\r\nused_memory:4194304\r\nused_memory_peak:8388608\r\nused_memory_dataset:1048576\r\nused_memory_overhead:3145728\r\nused_memory_lua:32768\r\nmaxmemory:67108864\r\nmem_fragmentation_ratio:1.25\r\n\
# Stats\r\ninstantaneous_ops_per_sec:340\r\ntotal_commands_processed:9000\r\nkeyspace_hits:800\r\nkeyspace_misses:200\r\nexpired_keys:15\r\nevicted_keys:1\r\n\
# Commandstats\r\ncmdstat_get:calls=500,usec=5000,usec_per_call=10.00,failed_calls=0\r\ncmdstat_setex:calls=120,usec=2400,usec_per_call=20.00,failed_calls=1\r\n\
# Keyspace\r\ndb0:keys=120,expires=40,avg_ttl=1000\r\ndb1:keys=30,expires=5,avg_ttl=500\r\n";
        let info = parse_redis_info(sample);
        assert_eq!(info.server_version, "7.2.4");
        assert_eq!(info.uptime_secs, 86400);
        assert_eq!(info.connected_clients, 12);
        assert_eq!(info.used_memory_bytes, 4_194_304);
        assert_eq!(info.used_memory_dataset_bytes, 1_048_576);
        assert_eq!(info.used_memory_overhead_bytes, 3_145_728);
        assert_eq!(info.used_memory_lua_bytes, 32_768);
        assert_eq!(info.max_memory_bytes, 67_108_864);
        assert!((info.mem_fragmentation_ratio - 1.25).abs() < f64::EPSILON);
        assert_eq!(info.instantaneous_ops_per_sec, 340);
        assert!((info.server_hit_rate - 80.0).abs() < f64::EPSILON);
        assert_eq!(info.total_keys, 150);
        assert_eq!(info.expiring_keys, 45);
        assert_eq!(info.evicted_keys, 1);
        assert_eq!(info.top_commands.len(), 2);
        assert_eq!(info.top_commands[0].command, "GET");
        assert_eq!(info.top_commands[0].calls, 500);
        assert_eq!(info.top_commands[1].command, "SETEX");
        assert_eq!(info.top_commands[1].failed_calls, 1);
    }

    #[tokio::test]
    #[ignore = "requires a Redis server via REDIS_URL"]
    async fn live_redis_ping_get_set_getdel_and_del() {
        let url =
            std::env::var("REDIS_URL").unwrap_or_else(|_| "redis://127.0.0.1:6379/0".to_string());
        let cfg = RedisConfig {
            enabled: true,
            url,
            key_prefix: "linguist_test".to_string(),
            fail_open: false,
            ..RedisConfig::default()
        };
        let store = RedisStore::connect(&cfg).await.ok().flatten();
        assert!(store.is_some());
        let Some(store) = store else { return };

        let ping_us = store.ping().await;
        assert!(ping_us.is_ok());

        let k = store.key(&format!("test:{}", uuid::Uuid::new_v4()));
        assert!(
            store
                .set_json_ex(&k, &serde_json::json!({ "ok": true }), 30)
                .await
                .is_ok()
        );
        let got = store.get_json::<serde_json::Value>(&k).await;
        assert!(matches!(got, Ok(Some(_))));

        let consumed = store.get_del_json::<serde_json::Value>(&k).await;
        assert!(matches!(consumed, Ok(Some(_))));
        let after = store.get_json::<serde_json::Value>(&k).await;
        assert!(matches!(after, Ok(None)));

        let stats = store.stats();
        assert!(stats.connected);
        assert!(stats.hits >= 2);
        assert!(stats.misses >= 1);
        assert!(stats.writes >= 1);
        assert_eq!(stats.errors, 0);
    }
}
