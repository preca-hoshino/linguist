//! Sample collection and runtime response projection.

use chrono::Utc;
use std::sync::atomic::Ordering;

use crate::state::AppState;

use super::process::{aggregate_coarse_samples, probe_process_metrics};
use super::sampler::PrevSnapshot;
use super::{
    COARSE_CAPACITY, COARSE_STRIDE, FINE_CAPACITY, FINE_INTERVAL_SECS, RouteGroup, RuntimeMetrics,
    RuntimeSample,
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

        let now_utc = Utc::now();
        let tz_offset = crate::db::timezone_offset_secs(&state.config.ui.timezone);
        let local_label = (now_utc + chrono::Duration::seconds(i64::from(tz_offset)))
            .format("%H:%M:%S")
            .to_string();

        #[allow(clippy::cast_precision_loss)]
        let sample = RuntimeSample {
            timestamp: now_utc,
            label: local_label,
            has_data: true,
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

        let mut coarse_to_persist = None;
        guard.coarse_acc.push(sample);
        if guard.coarse_acc.len() >= COARSE_STRIDE {
            let agg = aggregate_coarse_samples(&guard.coarse_acc);
            guard.coarse_acc.clear();
            if guard.coarse.len() >= COARSE_CAPACITY {
                guard.coarse.pop_front();
            }
            guard.coarse.push_back(agg.clone());
            coarse_to_persist = Some(agg);
        }
        drop(guard);

        if let Some(coarse) = coarse_to_persist
            && let Some(tx) = self.persist_tx.lock().ok().and_then(|g| g.clone())
        {
            let _ = tx.try_send(coarse);
        }
        state
            .realtime
            .emit(crate::realtime::RealtimeSignal::RuntimeSampled);
    }
}
