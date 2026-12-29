//! PostgreSQL-backed runtime telemetry queries aligned with `resolve_window`.

use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, Duration, NaiveDateTime, Utc};
use sqlx::{PgPool, Row};

use crate::config::UiConfig;
use crate::runtime_metrics::{RuntimeMetrics, RuntimeMonitoringResponse, RuntimeSample};
use crate::state::AppState;

use super::{
    MonitoringFilter, Result, TimeWindow, fixed_offset, resolve_window, truncate_day,
    truncate_hour, truncate_minute,
};

/// Truncates a naive local timestamp to the resolved bucket boundary.
fn truncate_to_granularity(dt: NaiveDateTime, granularity: &str) -> NaiveDateTime {
    match granularity {
        "minute" => truncate_minute(dt),
        "hour" => truncate_hour(dt),
        _ => truncate_day(dt),
    }
}

/// Converts a signed SQL integer to `u64`, saturating negative values to zero.
fn i64_to_u64(val: i64) -> u64 {
    u64::try_from(val.max(0)).unwrap_or(0)
}

/// Converts a signed SQL integer to `u32`, saturating negative values to zero.
fn i32_to_u32(val: i32) -> u32 {
    u32::try_from(val.max(0)).unwrap_or(0)
}

/// Builds an empty zero-filled [`RuntimeSample`] for continuous X-axis alignment.
fn zero_runtime_sample(timestamp: DateTime<Utc>, label: String) -> RuntimeSample {
    RuntimeSample {
        timestamp,
        label,
        has_data: false,
        rss_mb: 0.0,
        peak_rss_mb: 0.0,
        cgroup_mb: None,
        cpu_percent: 0.0,
        open_fds: None,
        threads: None,
        inbound_inflight: 0,
        active_sse_streams: 0,
        outbound_inflight: 0,
        inbound_rps: 0.0,
        inbound_proxy_rps: 0.0,
        inbound_api_rps: 0.0,
        inbound_other_rps: 0.0,
        inbound_2xx: 0,
        inbound_3xx: 0,
        inbound_4xx: 0,
        inbound_5xx: 0,
        inbound_rx_bps: 0.0,
        inbound_tx_bps: 0.0,
        outbound_rps: 0.0,
        outbound_2xx: 0,
        outbound_429: 0,
        outbound_err: 0,
        outbound_conn_err: 0,
        outbound_sse_interrupted: 0,
        outbound_tx_bps: 0.0,
        outbound_rx_bps: 0.0,
        avg_routing_ms: 0.0,
        avg_prep_ms: 0.0,
        pg_active: 0,
        pg_idle: 0,
        log_queue_depth: 0,
        log_persisted_rps: 0.0,
        script_calls_rps: 0.0,
        script_errors: 0,
        redis_hits_rps: 0.0,
        redis_misses_rps: 0.0,
        redis_writes_rps: 0.0,
        redis_errors: 0,
        redis_avg_latency_ms: 0.0,
    }
}

/// Aggregates in-memory samples per bucket for buckets missing from PostgreSQL.
#[allow(clippy::cast_precision_loss)]
fn fold_in_memory_tail(
    map: &mut HashMap<NaiveDateTime, RuntimeSample>,
    win: &TimeWindow,
    samples: Vec<RuntimeSample>,
) {
    let mut grouped: BTreeMap<NaiveDateTime, Vec<RuntimeSample>> = BTreeMap::new();
    for s in samples {
        if s.timestamp < win.start_utc || win.end_utc.is_some_and(|et| s.timestamp >= et) {
            continue;
        }
        let local_dt = (s.timestamp + Duration::seconds(i64::from(win.offset_secs))).naive_utc();
        let bucket_dt = truncate_to_granularity(local_dt, win.granularity);
        if !map.contains_key(&bucket_dt) {
            grouped.entry(bucket_dt).or_default().push(s);
        }
    }

    for (bucket_dt, slice) in grouped {
        let n = slice.len().max(1) as f64;
        let Some(last) = slice.last() else {
            continue;
        };
        let cgroup_vals: Vec<f64> = slice.iter().filter_map(|s| s.cgroup_mb).collect();
        let cgroup_mb = (!cgroup_vals.is_empty())
            .then(|| cgroup_vals.iter().sum::<f64>() / cgroup_vals.len() as f64);
        let threads_vals: Vec<f64> = slice
            .iter()
            .filter_map(|s| s.threads.map(|v| v as f64))
            .collect();
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let threads = (!threads_vals.is_empty())
            .then(|| (threads_vals.iter().sum::<f64>() / threads_vals.len() as f64).round() as u64);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let pg_active =
            (slice.iter().map(|s| f64::from(s.pg_active)).sum::<f64>() / n).round() as u32;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let pg_idle = (slice.iter().map(|s| f64::from(s.pg_idle)).sum::<f64>() / n).round() as u32;

        map.insert(
            bucket_dt,
            RuntimeSample {
                timestamp: last.timestamp,
                label: String::new(),
                has_data: true,
                rss_mb: slice.iter().map(|s| s.rss_mb).sum::<f64>() / n,
                peak_rss_mb: slice.iter().map(|s| s.peak_rss_mb).fold(0.0, f64::max),
                cgroup_mb,
                cpu_percent: slice.iter().map(|s| s.cpu_percent).sum::<f64>() / n,
                open_fds: slice.iter().filter_map(|s| s.open_fds).max(),
                threads,
                inbound_inflight: slice.iter().map(|s| s.inbound_inflight).max().unwrap_or(0),
                active_sse_streams: slice
                    .iter()
                    .map(|s| s.active_sse_streams)
                    .max()
                    .unwrap_or(0),
                outbound_inflight: slice.iter().map(|s| s.outbound_inflight).max().unwrap_or(0),
                inbound_rps: slice.iter().map(|s| s.inbound_rps).sum::<f64>() / n,
                inbound_proxy_rps: slice.iter().map(|s| s.inbound_proxy_rps).sum::<f64>() / n,
                inbound_api_rps: slice.iter().map(|s| s.inbound_api_rps).sum::<f64>() / n,
                inbound_other_rps: slice.iter().map(|s| s.inbound_other_rps).sum::<f64>() / n,
                inbound_2xx: slice.iter().map(|s| s.inbound_2xx).sum(),
                inbound_3xx: slice.iter().map(|s| s.inbound_3xx).sum(),
                inbound_4xx: slice.iter().map(|s| s.inbound_4xx).sum(),
                inbound_5xx: slice.iter().map(|s| s.inbound_5xx).sum(),
                inbound_rx_bps: slice.iter().map(|s| s.inbound_rx_bps).sum::<f64>() / n,
                inbound_tx_bps: slice.iter().map(|s| s.inbound_tx_bps).sum::<f64>() / n,
                outbound_rps: slice.iter().map(|s| s.outbound_rps).sum::<f64>() / n,
                outbound_2xx: slice.iter().map(|s| s.outbound_2xx).sum(),
                outbound_429: slice.iter().map(|s| s.outbound_429).sum(),
                outbound_err: slice.iter().map(|s| s.outbound_err).sum(),
                outbound_conn_err: slice.iter().map(|s| s.outbound_conn_err).sum(),
                outbound_sse_interrupted: slice.iter().map(|s| s.outbound_sse_interrupted).sum(),
                outbound_tx_bps: slice.iter().map(|s| s.outbound_tx_bps).sum::<f64>() / n,
                outbound_rx_bps: slice.iter().map(|s| s.outbound_rx_bps).sum::<f64>() / n,
                avg_routing_ms: slice.iter().map(|s| s.avg_routing_ms).sum::<f64>() / n,
                avg_prep_ms: slice.iter().map(|s| s.avg_prep_ms).sum::<f64>() / n,
                pg_active,
                pg_idle,
                log_queue_depth: slice.iter().map(|s| s.log_queue_depth).max().unwrap_or(0),
                log_persisted_rps: slice.iter().map(|s| s.log_persisted_rps).sum::<f64>() / n,
                script_calls_rps: slice.iter().map(|s| s.script_calls_rps).sum::<f64>() / n,
                script_errors: slice.iter().map(|s| s.script_errors).sum(),
                redis_hits_rps: slice.iter().map(|s| s.redis_hits_rps).sum::<f64>() / n,
                redis_misses_rps: slice.iter().map(|s| s.redis_misses_rps).sum::<f64>() / n,
                redis_writes_rps: slice.iter().map(|s| s.redis_writes_rps).sum::<f64>() / n,
                redis_errors: slice.iter().map(|s| s.redis_errors).sum(),
                redis_avg_latency_ms: slice.iter().map(|s| s.redis_avg_latency_ms).sum::<f64>() / n,
            },
        );
    }
}

/// Projects `bucket_map` onto continuous `win.buckets` and constructs [`RuntimeMonitoringResponse`].
fn assemble_runtime_response(
    state: &AppState,
    runtime: &RuntimeMetrics,
    win: &TimeWindow,
    mut map: HashMap<NaiveDateTime, RuntimeSample>,
    retained_since: Option<DateTime<Utc>>,
    latest_live: Option<&RuntimeSample>,
) -> RuntimeMonitoringResponse {
    let tz = fixed_offset(win.offset_secs);
    let mut samples = Vec::with_capacity(win.buckets.len());
    for (bucket_dt, label) in &win.buckets {
        let bucket_utc = bucket_dt
            .and_local_timezone(tz)
            .single()
            .map_or_else(Utc::now, |dt| dt.to_utc());
        let mut entry = map
            .remove(bucket_dt)
            .unwrap_or_else(|| zero_runtime_sample(bucket_utc, label.clone()));
        entry.timestamp = bucket_utc;
        entry.label.clone_from(label);
        samples.push(entry);
    }

    let (snapshot, channels) = runtime.build_snapshot_and_channels(state, latest_live);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let interval_secs = (win.bucket_minutes * 60.0).max(60.0) as u64;

    RuntimeMonitoringResponse {
        window: win.range_key.clone(),
        interval_secs,
        retained_since,
        clamped: false,
        snapshot,
        channels,
        samples,
    }
}

/// Extracts in-memory coarse/pending samples, earliest in-memory timestamp, and latest live point.
fn collect_tail_samples(
    runtime: &RuntimeMetrics,
) -> (
    Vec<RuntimeSample>,
    Option<DateTime<Utc>>,
    Option<RuntimeSample>,
) {
    let (coarse_mem, pending_mem, latest_live) = runtime.in_memory_tail();
    let oldest_mem = coarse_mem
        .first()
        .or(pending_mem.as_ref())
        .map(|s| s.timestamp);
    let mut tail_samples = coarse_mem;
    if let Some(pending) = pending_mem {
        tail_samples.push(pending);
    }
    (tail_samples, oldest_mem, latest_live)
}

/// Queries time-bucketed aggregates and earliest sample timestamp from `runtime_metrics_samples`.
#[allow(clippy::too_many_lines)]
async fn query_persisted_buckets(
    pool: &PgPool,
    win: &TimeWindow,
) -> Result<(HashMap<NaiveDateTime, RuntimeSample>, Option<DateTime<Utc>>)> {
    let rows = sqlx::query(
        r"
        SELECT
            date_trunc($1, sampled_at AT TIME ZONE 'UTC' + make_interval(secs => $2::int)) AS bucket,
            AVG(rss_mb)::DOUBLE PRECISION AS rss_mb,
            MAX(peak_rss_mb)::DOUBLE PRECISION AS peak_rss_mb,
            AVG(cgroup_mb)::DOUBLE PRECISION AS cgroup_mb,
            AVG(cpu_percent)::DOUBLE PRECISION AS cpu_percent,
            MAX(open_fds)::BIGINT AS open_fds,
            ROUND(AVG(threads))::BIGINT AS threads,
            MAX(inbound_inflight)::BIGINT AS inbound_inflight,
            MAX(active_sse_streams)::BIGINT AS active_sse_streams,
            MAX(outbound_inflight)::BIGINT AS outbound_inflight,
            AVG(inbound_rps)::DOUBLE PRECISION AS inbound_rps,
            AVG(inbound_proxy_rps)::DOUBLE PRECISION AS inbound_proxy_rps,
            AVG(inbound_api_rps)::DOUBLE PRECISION AS inbound_api_rps,
            AVG(inbound_other_rps)::DOUBLE PRECISION AS inbound_other_rps,
            COALESCE(SUM(inbound_2xx), 0)::BIGINT AS inbound_2xx,
            COALESCE(SUM(inbound_3xx), 0)::BIGINT AS inbound_3xx,
            COALESCE(SUM(inbound_4xx), 0)::BIGINT AS inbound_4xx,
            COALESCE(SUM(inbound_5xx), 0)::BIGINT AS inbound_5xx,
            AVG(inbound_rx_bps)::DOUBLE PRECISION AS inbound_rx_bps,
            AVG(inbound_tx_bps)::DOUBLE PRECISION AS inbound_tx_bps,
            AVG(outbound_rps)::DOUBLE PRECISION AS outbound_rps,
            COALESCE(SUM(outbound_2xx), 0)::BIGINT AS outbound_2xx,
            COALESCE(SUM(outbound_429), 0)::BIGINT AS outbound_429,
            COALESCE(SUM(outbound_err), 0)::BIGINT AS outbound_err,
            COALESCE(SUM(outbound_conn_err), 0)::BIGINT AS outbound_conn_err,
            COALESCE(SUM(outbound_sse_interrupted), 0)::BIGINT AS outbound_sse_interrupted,
            AVG(outbound_tx_bps)::DOUBLE PRECISION AS outbound_tx_bps,
            AVG(outbound_rx_bps)::DOUBLE PRECISION AS outbound_rx_bps,
            AVG(avg_routing_ms)::DOUBLE PRECISION AS avg_routing_ms,
            AVG(avg_prep_ms)::DOUBLE PRECISION AS avg_prep_ms,
            ROUND(AVG(pg_active))::INTEGER AS pg_active,
            ROUND(AVG(pg_idle))::INTEGER AS pg_idle,
            MAX(log_queue_depth)::BIGINT AS log_queue_depth,
            AVG(log_persisted_rps)::DOUBLE PRECISION AS log_persisted_rps,
            AVG(script_calls_rps)::DOUBLE PRECISION AS script_calls_rps,
            COALESCE(SUM(script_errors), 0)::BIGINT AS script_errors,
            AVG(redis_hits_rps)::DOUBLE PRECISION AS redis_hits_rps,
            AVG(redis_misses_rps)::DOUBLE PRECISION AS redis_misses_rps,
            AVG(redis_writes_rps)::DOUBLE PRECISION AS redis_writes_rps,
            COALESCE(SUM(redis_errors), 0)::BIGINT AS redis_errors,
            AVG(redis_avg_latency_ms)::DOUBLE PRECISION AS redis_avg_latency_ms
        FROM runtime_metrics_samples
        WHERE sampled_at >= $3
          AND ($4::TIMESTAMPTZ IS NULL OR sampled_at < $4)
        GROUP BY bucket
        ORDER BY bucket ASC
        ",
    )
    .bind(win.pg_unit)
    .bind(win.offset_secs)
    .bind(win.start_utc)
    .bind(win.end_utc)
    .fetch_all(pool)
    .await?;

    let earliest_persisted: Option<DateTime<Utc>> =
        sqlx::query_scalar("SELECT MIN(sampled_at) FROM runtime_metrics_samples")
            .fetch_one(pool)
            .await?;

    let tz = fixed_offset(win.offset_secs);
    let mut map: HashMap<NaiveDateTime, RuntimeSample> = HashMap::with_capacity(rows.len());
    for row in rows {
        let bucket_dt: NaiveDateTime = row.try_get("bucket")?;
        let bucket_utc = bucket_dt
            .and_local_timezone(tz)
            .single()
            .map_or_else(Utc::now, |dt| dt.to_utc());
        let open_fds: Option<i64> = row.try_get("open_fds")?;
        let threads: Option<i64> = row.try_get("threads")?;
        map.insert(
            bucket_dt,
            RuntimeSample {
                timestamp: bucket_utc,
                label: String::new(),
                has_data: true,
                rss_mb: row.try_get("rss_mb")?,
                peak_rss_mb: row.try_get("peak_rss_mb")?,
                cgroup_mb: row.try_get("cgroup_mb")?,
                cpu_percent: row.try_get("cpu_percent")?,
                open_fds: open_fds.map(i64_to_u64),
                threads: threads.map(i64_to_u64),
                inbound_inflight: i64_to_u64(row.try_get("inbound_inflight")?),
                active_sse_streams: i64_to_u64(row.try_get("active_sse_streams")?),
                outbound_inflight: i64_to_u64(row.try_get("outbound_inflight")?),
                inbound_rps: row.try_get("inbound_rps")?,
                inbound_proxy_rps: row.try_get("inbound_proxy_rps")?,
                inbound_api_rps: row.try_get("inbound_api_rps")?,
                inbound_other_rps: row.try_get("inbound_other_rps")?,
                inbound_2xx: i64_to_u64(row.try_get("inbound_2xx")?),
                inbound_3xx: i64_to_u64(row.try_get("inbound_3xx")?),
                inbound_4xx: i64_to_u64(row.try_get("inbound_4xx")?),
                inbound_5xx: i64_to_u64(row.try_get("inbound_5xx")?),
                inbound_rx_bps: row.try_get("inbound_rx_bps")?,
                inbound_tx_bps: row.try_get("inbound_tx_bps")?,
                outbound_rps: row.try_get("outbound_rps")?,
                outbound_2xx: i64_to_u64(row.try_get("outbound_2xx")?),
                outbound_429: i64_to_u64(row.try_get("outbound_429")?),
                outbound_err: i64_to_u64(row.try_get("outbound_err")?),
                outbound_conn_err: i64_to_u64(row.try_get("outbound_conn_err")?),
                outbound_sse_interrupted: i64_to_u64(row.try_get("outbound_sse_interrupted")?),
                outbound_tx_bps: row.try_get("outbound_tx_bps")?,
                outbound_rx_bps: row.try_get("outbound_rx_bps")?,
                avg_routing_ms: row.try_get("avg_routing_ms")?,
                avg_prep_ms: row.try_get("avg_prep_ms")?,
                pg_active: i32_to_u32(row.try_get("pg_active")?),
                pg_idle: i32_to_u32(row.try_get("pg_idle")?),
                log_queue_depth: i64_to_u64(row.try_get("log_queue_depth")?),
                log_persisted_rps: row.try_get("log_persisted_rps")?,
                script_calls_rps: row.try_get("script_calls_rps")?,
                script_errors: i64_to_u64(row.try_get("script_errors")?),
                redis_hits_rps: row.try_get("redis_hits_rps")?,
                redis_misses_rps: row.try_get("redis_misses_rps")?,
                redis_writes_rps: row.try_get("redis_writes_rps")?,
                redis_errors: i64_to_u64(row.try_get("redis_errors")?),
                redis_avg_latency_ms: row.try_get("redis_avg_latency_ms")?,
            },
        );
    }

    Ok((map, earliest_persisted))
}

/// Queries PostgreSQL-persisted runtime metrics aligned with the monitoring `TimeWindow`.
///
/// # Errors
/// Returns an error if any PostgreSQL query fails.
pub async fn query_runtime_monitoring(
    pool: &PgPool,
    ui_cfg: &UiConfig,
    state: &AppState,
    filter: &MonitoringFilter<'_>,
) -> Result<RuntimeMonitoringResponse> {
    let win = resolve_window(
        filter.range,
        filter.granularity,
        filter.start_time,
        filter.end_time,
        &ui_cfg.timezone,
    );
    let (mut map, earliest_persisted) = query_persisted_buckets(pool, &win).await?;

    let (tail_samples, oldest_mem, latest_live) = collect_tail_samples(&state.runtime);
    fold_in_memory_tail(&mut map, &win, tail_samples);

    let retained_since = match (earliest_persisted, oldest_mem) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    };

    Ok(assemble_runtime_response(
        state,
        &state.runtime,
        &win,
        map,
        retained_since,
        latest_live.as_ref(),
    ))
}

/// In-memory fallback for unified `monitoring.runtime` queries when no database pool exists.
#[must_use]
pub fn query_runtime_monitoring_fallback(
    ui_cfg: &UiConfig,
    state: &AppState,
    filter: &MonitoringFilter<'_>,
) -> RuntimeMonitoringResponse {
    let win = resolve_window(
        filter.range,
        filter.granularity,
        filter.start_time,
        filter.end_time,
        &ui_cfg.timezone,
    );
    let (tail_samples, retained_since, latest_live) = collect_tail_samples(&state.runtime);
    let mut map = HashMap::new();
    fold_in_memory_tail(&mut map, &win, tail_samples);
    assemble_runtime_response(
        state,
        &state.runtime,
        &win,
        map,
        retained_since,
        latest_live.as_ref(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fold_in_memory_tail_skips_persisted_buckets_and_rolls_up_pending() {
        let start = DateTime::parse_from_rfc3339("2026-12-14T00:00:00Z")
            .ok()
            .map(|dt| dt.with_timezone(&Utc));
        let end = DateTime::parse_from_rfc3339("2026-12-14T02:00:00Z")
            .ok()
            .map(|dt| dt.with_timezone(&Utc));
        assert!(start.is_some() && end.is_some());
        let (Some(start), Some(end)) = (start, end) else {
            return;
        };
        let win = resolve_window("24h", "hour", Some(start), Some(end), "UTC");
        assert_eq!(win.buckets.len(), 2);

        let b0 = win.buckets[0].0;
        let b1 = win.buckets[1].0;

        let mut db_existing = zero_runtime_sample(start, String::new());
        db_existing.rss_mb = 42.0;
        db_existing.inbound_2xx = 100;

        let mut map = HashMap::new();
        map.insert(b0, db_existing);

        let mut mem_dup = zero_runtime_sample(start + Duration::minutes(10), String::new());
        mem_dup.rss_mb = 999.0;
        mem_dup.inbound_2xx = 500;

        let mut mem_a = zero_runtime_sample(
            start + Duration::hours(1) + Duration::minutes(5),
            String::new(),
        );
        mem_a.rss_mb = 50.0;
        mem_a.peak_rss_mb = 60.0;
        mem_a.inbound_2xx = 10;

        let mut mem_b = zero_runtime_sample(
            start + Duration::hours(1) + Duration::minutes(15),
            String::new(),
        );
        mem_b.rss_mb = 70.0;
        mem_b.peak_rss_mb = 80.0;
        mem_b.inbound_2xx = 25;

        fold_in_memory_tail(&mut map, &win, vec![mem_dup, mem_a, mem_b]);

        assert!((map[&b0].rss_mb - 42.0).abs() < f64::EPSILON);
        assert_eq!(map[&b0].inbound_2xx, 100);
        assert!((map[&b1].rss_mb - 60.0).abs() < f64::EPSILON);
        assert!((map[&b1].peak_rss_mb - 80.0).abs() < f64::EPSILON);
        assert_eq!(map[&b1].inbound_2xx, 35);
    }

    #[sqlx::test(migrations = "./migrations")]
    #[ignore = "requires a disposable PostgreSQL server via DATABASE_URL"]
    async fn pg_persisted_runtime_samples_aggregate_across_windows(pool: PgPool) {
        let start = DateTime::parse_from_rfc3339("2026-12-10T00:00:00Z")
            .ok()
            .map(|dt| dt.with_timezone(&Utc));
        let end = DateTime::parse_from_rfc3339("2026-12-12T00:00:00Z")
            .ok()
            .map(|dt| dt.with_timezone(&Utc));
        assert!(start.is_some() && end.is_some());
        let (Some(start), Some(end)) = (start, end) else {
            return;
        };

        let mut s1 = zero_runtime_sample(start + Duration::hours(1), String::new());
        s1.rss_mb = 120.0;
        s1.peak_rss_mb = 140.0;
        s1.cpu_percent = 12.0;
        s1.inbound_2xx = 200;
        s1.inbound_rps = 3.5;

        let mut s2 = zero_runtime_sample(start + Duration::hours(2), String::new());
        s2.rss_mb = 180.0;
        s2.peak_rss_mb = 210.0;
        s2.cpu_percent = 28.0;
        s2.inbound_2xx = 300;
        s2.inbound_rps = 6.5;

        assert!(
            crate::runtime_metrics::insert_runtime_sample(&pool, &s1)
                .await
                .is_ok()
        );
        assert!(
            crate::runtime_metrics::insert_runtime_sample(&pool, &s2)
                .await
                .is_ok()
        );

        let win = resolve_window("7d", "day", Some(start), Some(end), "UTC");
        assert_eq!(win.buckets.len(), 2);
        let res = query_persisted_buckets(&pool, &win).await;
        assert!(res.is_ok());
        if let Ok((map, earliest)) = res {
            assert_eq!(earliest, Some(s1.timestamp));
            let day0 = map.get(&win.buckets[0].0);
            assert!(day0.is_some());
            if let Some(d) = day0 {
                assert!((d.rss_mb - 150.0).abs() < 0.01);
                assert!((d.peak_rss_mb - 210.0).abs() < 0.01);
                assert!((d.cpu_percent - 20.0).abs() < 0.01);
                assert_eq!(d.inbound_2xx, 500);
                assert!((d.inbound_rps - 5.0).abs() < 0.01);
            }
        }
    }
}
