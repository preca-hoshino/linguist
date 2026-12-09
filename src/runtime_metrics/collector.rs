//! Sample collection and runtime response projection.

use chrono::Utc;
use std::sync::atomic::Ordering;

use crate::state::AppState;

use super::process::{aggregate_coarse_samples, probe_process_metrics};
use super::sampler::PrevSnapshot;
use super::{
    COARSE_CAPACITY, COARSE_STRIDE, FINE_CAPACITY, FINE_INTERVAL_SECS, HttpChannelRow, RouteGroup,
    RuntimeMetrics, RuntimeMonitoringResponse, RuntimeSample, RuntimeSnapshot,
};

impl RuntimeMetrics {
    /// Samples current process, pool, cache, and counter deltas into the ring buffer.
    #[allow(clippy::too_many_lines)]
    pub fn collect_sample(&self, state: &AppState) {
        let log_stats = state
            .log_writer
            .as_ref()
            .map_or_default(crate::db::LogWriterHandle::stats);
        let script_stats = state.engine.runtime_stats();
        let redis_stats = state
            .redis
            .as_ref()
            .map_or_default(crate::redis_store::RedisStore::stats);
        let (pg_size, pg_idle) = state.db_pool.as_ref().map_or((0, 0), |p| {
            (p.size(), u32::try_from(p.num_idle()).unwrap_or(0))
        });
        let pg_active = pg_size.saturating_sub(pg_idle);

        let Ok(mut guard) = self.buffer.lock() else {
            return;
        };

        let proc_metrics = {
            let buf = &mut *guard;
            probe_process_metrics(buf.sys.as_mut(), &mut buf.peak_rss)
        };
        guard.last_proc = proc_metrics.clone();

        let cur_total = self.counters.inbound_total.load(Ordering::Relaxed);
        let cur_proxy = self.counters.groups[RouteGroup::ProxyChat as usize]
            .total
            .load(Ordering::Relaxed)
            + self.counters.groups[RouteGroup::ProxyModels as usize]
                .total
                .load(Ordering::Relaxed);
        let cur_api = self.counters.groups[RouteGroup::StatsApi as usize]
            .total
            .load(Ordering::Relaxed)
            + self.counters.groups[RouteGroup::AdminApi as usize]
                .total
                .load(Ordering::Relaxed)
            + self.counters.groups[RouteGroup::Auth as usize]
                .total
                .load(Ordering::Relaxed);
        let cur_other = self.counters.groups[RouteGroup::Healthz as usize]
            .total
            .load(Ordering::Relaxed)
            + self.counters.groups[RouteGroup::Static as usize]
                .total
                .load(Ordering::Relaxed);

        let cur_2xx = self.counters.inbound_2xx.load(Ordering::Relaxed);
        let cur_3xx = self.counters.inbound_3xx.load(Ordering::Relaxed);
        let cur_4xx = self.counters.inbound_4xx.load(Ordering::Relaxed);
        let cur_5xx = self.counters.inbound_5xx.load(Ordering::Relaxed);
        let cur_in_rx = self.counters.inbound_req_bytes.load(Ordering::Relaxed);
        let cur_in_tx = self.counters.inbound_resp_bytes.load(Ordering::Relaxed);

        let cur_out_total = self.counters.outbound_total.load(Ordering::Relaxed);
        let cur_out_2xx = self.counters.outbound_2xx.load(Ordering::Relaxed);
        let cur_out_429 = self.counters.outbound_429.load(Ordering::Relaxed);
        let cur_out_err = self.counters.outbound_4xx.load(Ordering::Relaxed)
            + self.counters.outbound_5xx.load(Ordering::Relaxed);
        let cur_out_conn_err = self.counters.outbound_conn_err.load(Ordering::Relaxed);
        let cur_out_sse_int = self
            .counters
            .outbound_sse_interrupted
            .load(Ordering::Relaxed);
        let cur_out_tx = self.counters.outbound_req_bytes.load(Ordering::Relaxed);
        let cur_out_rx = self.counters.outbound_resp_bytes.load(Ordering::Relaxed);

        let routing_us_total = self.counters.routing_us_sum.load(Ordering::Relaxed);
        let routing_cnt_total = self.counters.routing_count.load(Ordering::Relaxed);
        let prep_us_total = self.counters.prep_us_sum.load(Ordering::Relaxed);
        let prep_cnt_total = self.counters.prep_count.load(Ordering::Relaxed);

        let cur_script_calls = script_stats.lifecycle_calls + script_stats.on_billing_calls;
        let cur_script_errs = script_stats.lifecycle_errors + script_stats.on_billing_errors;
        let cur_redis_hits = redis_stats.hits;
        let cur_redis_misses = redis_stats.misses;
        let cur_redis_writes = redis_stats.writes;
        let cur_redis_errors = redis_stats.errors;
        let cur_redis_lat_sum = redis_stats.latency_us_sum;
        let cur_redis_lat_cnt = redis_stats.latency_count;

        #[allow(clippy::cast_precision_loss)]
        let dt = FINE_INTERVAL_SECS as f64;
        let p = &guard.prev;

        let delta_redis_lat_cnt = cur_redis_lat_cnt.saturating_sub(p.redis_latency_count);
        #[allow(clippy::cast_precision_loss)]
        let redis_avg_latency_ms = if delta_redis_lat_cnt > 0 {
            cur_redis_lat_sum.saturating_sub(p.redis_latency_us_sum) as f64
                / (delta_redis_lat_cnt as f64 * 1000.0)
        } else {
            0.0
        };

        let delta_routing_cnt = routing_cnt_total.saturating_sub(p.routing_count);
        let delta_prep_cnt = prep_cnt_total.saturating_sub(p.prep_count);
        #[allow(clippy::cast_precision_loss)]
        let avg_routing_ms = if delta_routing_cnt > 0 {
            routing_us_total.saturating_sub(p.routing_us_sum) as f64
                / (delta_routing_cnt as f64 * 1000.0)
        } else {
            0.0
        };
        #[allow(clippy::cast_precision_loss)]
        let avg_prep_ms = if delta_prep_cnt > 0 {
            prep_us_total.saturating_sub(p.prep_us_sum) as f64 / (delta_prep_cnt as f64 * 1000.0)
        } else {
            0.0
        };

        let tz_offset = crate::db::timezone_offset_secs(&state.config.ui.timezone);
        let local_label = (Utc::now() + chrono::Duration::seconds(i64::from(tz_offset)))
            .format("%H:%M:%S")
            .to_string();

        #[allow(clippy::cast_precision_loss)]
        let sample = RuntimeSample {
            label: local_label,
            rss_mb: proc_metrics.rss_bytes as f64 / (1024.0 * 1024.0),
            peak_rss_mb: proc_metrics.peak_rss_bytes as f64 / (1024.0 * 1024.0),
            cgroup_mb: proc_metrics
                .cgroup_memory_bytes
                .map(|b| b as f64 / (1024.0 * 1024.0)),
            cpu_percent: proc_metrics.cpu_percent,
            open_fds: proc_metrics.open_fds,
            threads: proc_metrics.threads,
            inbound_inflight: self.counters.inbound_inflight.load(Ordering::Relaxed),
            active_sse_streams: self.counters.active_sse_streams.load(Ordering::Relaxed),
            outbound_inflight: self.counters.outbound_inflight.load(Ordering::Relaxed),
            inbound_rps: cur_total.saturating_sub(p.inbound_total) as f64 / dt,
            inbound_proxy_rps: cur_proxy.saturating_sub(p.inbound_proxy) as f64 / dt,
            inbound_api_rps: cur_api.saturating_sub(p.inbound_api) as f64 / dt,
            inbound_other_rps: cur_other.saturating_sub(p.inbound_other) as f64 / dt,
            inbound_2xx: cur_2xx.saturating_sub(p.inbound_2xx),
            inbound_3xx: cur_3xx.saturating_sub(p.inbound_3xx),
            inbound_4xx: cur_4xx.saturating_sub(p.inbound_4xx),
            inbound_5xx: cur_5xx.saturating_sub(p.inbound_5xx),
            inbound_rx_bps: cur_in_rx.saturating_sub(p.inbound_req_bytes) as f64 / dt,
            inbound_tx_bps: cur_in_tx.saturating_sub(p.inbound_resp_bytes) as f64 / dt,
            outbound_rps: cur_out_total.saturating_sub(p.outbound_total) as f64 / dt,
            outbound_2xx: cur_out_2xx.saturating_sub(p.outbound_2xx),
            outbound_429: cur_out_429.saturating_sub(p.outbound_429),
            outbound_err: cur_out_err.saturating_sub(p.outbound_err),
            outbound_conn_err: cur_out_conn_err.saturating_sub(p.outbound_conn_err),
            outbound_sse_interrupted: cur_out_sse_int.saturating_sub(p.outbound_sse_interrupted),
            outbound_tx_bps: cur_out_tx.saturating_sub(p.outbound_req_bytes) as f64 / dt,
            outbound_rx_bps: cur_out_rx.saturating_sub(p.outbound_resp_bytes) as f64 / dt,
            avg_routing_ms,
            avg_prep_ms,
            pg_active,
            pg_idle,
            log_queue_depth: log_stats.queue_depth,
            log_persisted_rps: log_stats.persisted.saturating_sub(p.log_persisted) as f64 / dt,
            script_calls_rps: cur_script_calls.saturating_sub(p.script_calls) as f64 / dt,
            script_errors: cur_script_errs.saturating_sub(p.script_errors),
            redis_hits_rps: cur_redis_hits.saturating_sub(p.redis_hits) as f64 / dt,
            redis_misses_rps: cur_redis_misses.saturating_sub(p.redis_misses) as f64 / dt,
            redis_writes_rps: cur_redis_writes.saturating_sub(p.redis_writes) as f64 / dt,
            redis_errors: cur_redis_errors.saturating_sub(p.redis_errors),
            redis_avg_latency_ms,
        };

        guard.prev = PrevSnapshot {
            inbound_total: cur_total,
            inbound_proxy: cur_proxy,
            inbound_api: cur_api,
            inbound_other: cur_other,
            inbound_2xx: cur_2xx,
            inbound_3xx: cur_3xx,
            inbound_4xx: cur_4xx,
            inbound_5xx: cur_5xx,
            inbound_req_bytes: cur_in_rx,
            inbound_resp_bytes: cur_in_tx,
            outbound_total: cur_out_total,
            outbound_2xx: cur_out_2xx,
            outbound_429: cur_out_429,
            outbound_err: cur_out_err,
            outbound_conn_err: cur_out_conn_err,
            outbound_sse_interrupted: cur_out_sse_int,
            outbound_req_bytes: cur_out_tx,
            outbound_resp_bytes: cur_out_rx,
            routing_us_sum: routing_us_total,
            routing_count: routing_cnt_total,
            prep_us_sum: prep_us_total,
            prep_count: prep_cnt_total,
            script_calls: cur_script_calls,
            script_errors: cur_script_errs,
            log_persisted: log_stats.persisted,
            redis_hits: cur_redis_hits,
            redis_misses: cur_redis_misses,
            redis_writes: cur_redis_writes,
            redis_errors: cur_redis_errors,
            redis_latency_us_sum: cur_redis_lat_sum,
            redis_latency_count: cur_redis_lat_cnt,
        };

        if guard.fine.len() >= FINE_CAPACITY {
            guard.fine.pop_front();
        }
        guard.fine.push_back(sample.clone());

        guard.coarse_acc.push(sample);
        if guard.coarse_acc.len() >= COARSE_STRIDE {
            let agg = aggregate_coarse_samples(&guard.coarse_acc);
            guard.coarse_acc.clear();
            if guard.coarse.len() >= COARSE_CAPACITY {
                guard.coarse.pop_front();
            }
            guard.coarse.push_back(agg);
        }
        drop(guard);
        state
            .realtime
            .emit(crate::realtime::RealtimeSignal::RuntimeSampled);
    }

    /// Builds the full `/api/v1/stats/monitoring/runtime` response for `window`.
    #[allow(clippy::too_many_lines)]
    #[must_use]
    pub fn build_response(&self, state: &AppState, window: &str) -> RuntimeMonitoringResponse {
        let (window_key, interval_secs, samples, proc_metrics) = {
            let mut guard = self
                .buffer
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if guard.last_proc.rss_bytes == 0 {
                let fresh = {
                    let buf = &mut *guard;
                    probe_process_metrics(buf.sys.as_mut(), &mut buf.peak_rss)
                };
                guard.last_proc = fresh;
            }
            let proc_copy = guard.last_proc.clone();
            match window {
                "5m" => {
                    let take = 60usize;
                    let start = guard.fine.len().saturating_sub(take);
                    (
                        "5m".to_string(),
                        FINE_INTERVAL_SECS,
                        guard.fine.iter().skip(start).cloned().collect::<Vec<_>>(),
                        proc_copy,
                    )
                }
                "1h" => (
                    "1h".to_string(),
                    FINE_INTERVAL_SECS,
                    guard.fine.iter().cloned().collect::<Vec<_>>(),
                    proc_copy,
                ),
                "6h" => {
                    let take = 360usize;
                    let start = guard.coarse.len().saturating_sub(take);
                    (
                        "6h".to_string(),
                        FINE_INTERVAL_SECS * COARSE_STRIDE as u64,
                        guard.coarse.iter().skip(start).cloned().collect::<Vec<_>>(),
                        proc_copy,
                    )
                }
                "24h" => (
                    "24h".to_string(),
                    FINE_INTERVAL_SECS * COARSE_STRIDE as u64,
                    guard.coarse.iter().cloned().collect::<Vec<_>>(),
                    proc_copy,
                ),
                _ => {
                    let take = 180usize;
                    let start = guard.fine.len().saturating_sub(take);
                    (
                        "15m".to_string(),
                        FINE_INTERVAL_SECS,
                        guard.fine.iter().skip(start).cloned().collect::<Vec<_>>(),
                        proc_copy,
                    )
                }
            }
        };

        let latest = samples.last();
        let log_stats = state
            .log_writer
            .as_ref()
            .map_or_default(crate::db::LogWriterHandle::stats);
        let script_stats = state.engine.runtime_stats();
        let redis_stats = state
            .redis
            .as_ref()
            .map_or_default(crate::redis_store::RedisStore::stats);
        let redis_reads = redis_stats.hits + redis_stats.misses;
        #[allow(clippy::cast_precision_loss)]
        let redis_hit_rate = if redis_reads > 0 {
            (redis_stats.hits as f64) * 100.0 / (redis_reads as f64)
        } else {
            0.0
        };
        #[allow(clippy::cast_precision_loss)]
        let redis_last_latency_ms = redis_stats.last_latency_us as f64 / 1000.0;
        let (mc_endpoints, mc_samples) = state.metrics.stats();
        let (pg_size, pg_idle) = state.db_pool.as_ref().map_or((0, 0), |p| {
            (p.size(), u32::try_from(p.num_idle()).unwrap_or(0))
        });
        let catalog_revision = state.catalog.load().revision();

        let snapshot = RuntimeSnapshot {
            uptime_secs: self.started_at.elapsed().as_secs(),
            os: std::env::consts::OS,
            rss_bytes: proc_metrics.rss_bytes,
            peak_rss_bytes: proc_metrics.peak_rss_bytes,
            virtual_bytes: proc_metrics.virtual_bytes,
            system_total_bytes: proc_metrics.system_total_bytes,
            system_used_bytes: proc_metrics.system_used_bytes,
            cgroup_memory_bytes: proc_metrics.cgroup_memory_bytes,
            cgroup_limit_bytes: proc_metrics.cgroup_limit_bytes,
            cpu_percent: proc_metrics.cpu_percent,
            open_fds: proc_metrics.open_fds,
            threads: proc_metrics.threads,
            inbound_inflight: self.counters.inbound_inflight.load(Ordering::Relaxed),
            active_sse_streams: self.counters.active_sse_streams.load(Ordering::Relaxed),
            outbound_inflight: self.counters.outbound_inflight.load(Ordering::Relaxed),
            current_inbound_rps: latest.map_or(0.0, |s| s.inbound_rps),
            current_outbound_rps: latest.map_or(0.0, |s| s.outbound_rps),
            current_inbound_rx_bps: latest.map_or(0.0, |s| s.inbound_rx_bps),
            current_inbound_tx_bps: latest.map_or(0.0, |s| s.inbound_tx_bps),
            current_outbound_tx_bps: latest.map_or(0.0, |s| s.outbound_tx_bps),
            current_outbound_rx_bps: latest.map_or(0.0, |s| s.outbound_rx_bps),
            pg_pool_size: pg_size,
            pg_pool_idle: pg_idle,
            pg_pool_max: state.config.database.max_connections,
            log_queue_depth: log_stats.queue_depth,
            log_queue_capacity: log_stats.queue_capacity,
            log_enqueued: log_stats.enqueued,
            log_persisted: log_stats.persisted,
            log_retries: log_stats.retries,
            log_dropped: log_stats.dropped,
            metrics_cache_endpoints: mc_endpoints,
            metrics_cache_samples: mc_samples,
            catalog_revision,
            script_lifecycle_calls: script_stats.lifecycle_calls,
            script_lifecycle_errors: script_stats.lifecycle_errors,
            script_on_billing_calls: script_stats.on_billing_calls,
            script_on_billing_errors: script_stats.on_billing_errors,
            script_http_calls: script_stats.http_calls,
            script_http_cache_hits: script_stats.http_cache_hits,
            script_http_singleflight: script_stats.http_singleflight_coalesced,
            script_http_ssrf_blocked: script_stats.http_ssrf_blocked,
            script_http_errors: script_stats.http_errors,
            script_http_cache_entries: script_stats.http_cache_entries,
            redis_enabled: state.redis.is_some(),
            redis_connected: redis_stats.connected,
            redis_ops_total: redis_stats.ops_total,
            redis_hits: redis_stats.hits,
            redis_misses: redis_stats.misses,
            redis_writes: redis_stats.writes,
            redis_errors: redis_stats.errors,
            redis_last_latency_ms,
            redis_hit_rate,
            active_ws_connections: self.counters.active_ws_connections.load(Ordering::Relaxed),
            ws_messages_in: self.counters.ws_messages_in.load(Ordering::Relaxed),
            ws_messages_out: self.counters.ws_messages_out.load(Ordering::Relaxed),
        };

        let mut channels = Vec::with_capacity(RouteGroup::COUNT + 2);
        for grp in RouteGroup::all() {
            let (key, label) = grp.meta();
            let c = &self.counters.groups[grp as usize];
            let completed = c.completed_count.load(Ordering::Relaxed);
            #[allow(clippy::cast_precision_loss)]
            let avg_duration_ms = if completed > 0 {
                c.duration_us_sum.load(Ordering::Relaxed) as f64 / (completed as f64 * 1000.0)
            } else {
                0.0
            };
            let (inflight, rx_bytes, tx_bytes) = if grp == RouteGroup::WebSocket {
                (
                    self.counters.active_ws_connections.load(Ordering::Relaxed),
                    c.req_bytes.load(Ordering::Relaxed)
                        + self.counters.ws_bytes_in.load(Ordering::Relaxed),
                    c.resp_bytes.load(Ordering::Relaxed)
                        + self.counters.ws_bytes_out.load(Ordering::Relaxed),
                )
            } else {
                (
                    c.inflight.load(Ordering::Relaxed),
                    c.req_bytes.load(Ordering::Relaxed),
                    c.resp_bytes.load(Ordering::Relaxed),
                )
            };
            channels.push(HttpChannelRow {
                key: key.to_string(),
                label: label.to_string(),
                direction: "inbound",
                total_requests: c.total.load(Ordering::Relaxed),
                inflight,
                s2xx: c.s2xx.load(Ordering::Relaxed),
                s4xx: c.s4xx.load(Ordering::Relaxed),
                s5xx_or_err: c.s5xx.load(Ordering::Relaxed),
                avg_duration_ms,
                rx_bytes,
                tx_bytes,
            });
        }

        let out_completed = self
            .counters
            .outbound_completed_count
            .load(Ordering::Relaxed);
        #[allow(clippy::cast_precision_loss)]
        let out_avg_ms = if out_completed > 0 {
            self.counters
                .outbound_duration_us_sum
                .load(Ordering::Relaxed) as f64
                / (out_completed as f64 * 1000.0)
        } else {
            0.0
        };
        channels.push(HttpChannelRow {
            key: "proxy_outbound".to_string(),
            label: "上游模型转发 (Proxy Outbound)".to_string(),
            direction: "outbound",
            total_requests: self.counters.outbound_total.load(Ordering::Relaxed),
            inflight: self.counters.outbound_inflight.load(Ordering::Relaxed),
            s2xx: self.counters.outbound_2xx.load(Ordering::Relaxed),
            s4xx: self.counters.outbound_429.load(Ordering::Relaxed)
                + self.counters.outbound_4xx.load(Ordering::Relaxed),
            s5xx_or_err: self.counters.outbound_5xx.load(Ordering::Relaxed)
                + self.counters.outbound_conn_err.load(Ordering::Relaxed),
            avg_duration_ms: out_avg_ms,
            rx_bytes: self.counters.outbound_resp_bytes.load(Ordering::Relaxed),
            tx_bytes: self.counters.outbound_req_bytes.load(Ordering::Relaxed),
        });
        channels.push(HttpChannelRow {
            key: "script_http".to_string(),
            label: "脚本外部联网 (linguist.http)".to_string(),
            direction: "outbound",
            total_requests: script_stats.http_calls,
            inflight: 0,
            s2xx: script_stats
                .http_calls
                .saturating_sub(script_stats.http_errors),
            s4xx: script_stats.http_ssrf_blocked,
            s5xx_or_err: script_stats.http_errors,
            avg_duration_ms: 0.0,
            rx_bytes: 0,
            tx_bytes: 0,
        });

        RuntimeMonitoringResponse {
            window: window_key,
            interval_secs,
            snapshot,
            channels,
            samples,
        }
    }
}
