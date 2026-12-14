//! Runtime snapshot and HTTP channel response projection.

use std::sync::atomic::Ordering;

use chrono::{DateTime, Duration, Utc};

use crate::state::AppState;

use super::process::{aggregate_coarse_samples, probe_process_metrics};
use super::sampler::ProcessMetrics;
use super::{
    COARSE_STRIDE, FINE_INTERVAL_SECS, HttpChannelRow, RouteGroup, RuntimeMetrics,
    RuntimeMonitoringResponse, RuntimeSample, RuntimeSnapshot,
};

impl RuntimeMetrics {
    /// Builds the full `/api/v1/stats/monitoring/runtime` response for `window`.
    #[must_use]
    pub fn build_response(&self, state: &AppState, window: &str) -> RuntimeMonitoringResponse {
        self.build_response_for_query(state, Some(window), None, None)
    }

    /// Builds the full `/api/v1/stats/monitoring/runtime` response for preset or custom ranges.
    #[allow(clippy::too_many_lines)]
    #[must_use]
    pub fn build_response_for_query(
        &self,
        state: &AppState,
        range_or_window: Option<&str>,
        start_time: Option<DateTime<Utc>>,
        end_time: Option<DateTime<Utc>>,
    ) -> RuntimeMonitoringResponse {
        let (window_key, interval_secs, retained_since, clamped, samples, proc_metrics) = {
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
            let retained_since = guard
                .coarse
                .front()
                .or_else(|| guard.fine.front())
                .map(|s| s.timestamp);

            if start_time.is_some() || end_time.is_some() {
                let now_utc = Utc::now();
                let eff_end = end_time.unwrap_or(now_utc);
                let eff_start = start_time.unwrap_or_else(|| eff_end - Duration::hours(24));
                let span_secs = (eff_end - eff_start).num_seconds().max(0);
                let use_fine = span_secs <= 3_600
                    && guard
                        .fine
                        .front()
                        .is_some_and(|first| eff_end >= first.timestamp);
                let (source, iv) = if use_fine || guard.coarse.is_empty() {
                    (&guard.fine, FINE_INTERVAL_SECS)
                } else {
                    (&guard.coarse, FINE_INTERVAL_SECS * COARSE_STRIDE as u64)
                };
                let filtered: Vec<_> = source
                    .iter()
                    .filter(|s| {
                        start_time.is_none_or(|st| s.timestamp >= st)
                            && end_time.is_none_or(|et| s.timestamp < et)
                    })
                    .cloned()
                    .collect();
                let clamped = start_time.is_some_and(|st| {
                    retained_since.map_or_else(
                        || st < now_utc - Duration::hours(24),
                        |earliest| st < earliest - Duration::minutes(2),
                    )
                });
                (
                    "custom".to_string(),
                    iv,
                    retained_since,
                    clamped,
                    filtered,
                    proc_copy,
                )
            } else {
                match range_or_window.unwrap_or("15m") {
                    "5m" => {
                        let take = 60usize;
                        let start = guard.fine.len().saturating_sub(take);
                        (
                            "5m".to_string(),
                            FINE_INTERVAL_SECS,
                            retained_since,
                            false,
                            guard.fine.iter().skip(start).cloned().collect::<Vec<_>>(),
                            proc_copy,
                        )
                    }
                    "1h" => (
                        "1h".to_string(),
                        FINE_INTERVAL_SECS,
                        retained_since,
                        false,
                        guard.fine.iter().cloned().collect::<Vec<_>>(),
                        proc_copy,
                    ),
                    "6h" => {
                        if guard.coarse.is_empty() {
                            (
                                "6h".to_string(),
                                FINE_INTERVAL_SECS,
                                retained_since,
                                false,
                                guard.fine.iter().cloned().collect::<Vec<_>>(),
                                proc_copy,
                            )
                        } else {
                            let take = 360usize;
                            let start = guard.coarse.len().saturating_sub(take);
                            (
                                "6h".to_string(),
                                FINE_INTERVAL_SECS * COARSE_STRIDE as u64,
                                retained_since,
                                false,
                                guard.coarse.iter().skip(start).cloned().collect::<Vec<_>>(),
                                proc_copy,
                            )
                        }
                    }
                    "24h" => {
                        if guard.coarse.is_empty() {
                            (
                                "24h".to_string(),
                                FINE_INTERVAL_SECS,
                                retained_since,
                                false,
                                guard.fine.iter().cloned().collect::<Vec<_>>(),
                                proc_copy,
                            )
                        } else {
                            (
                                "24h".to_string(),
                                FINE_INTERVAL_SECS * COARSE_STRIDE as u64,
                                retained_since,
                                false,
                                guard.coarse.iter().cloned().collect::<Vec<_>>(),
                                proc_copy,
                            )
                        }
                    }
                    key @ ("7d" | "30d" | "90d") => {
                        if guard.coarse.is_empty() {
                            (
                                key.to_string(),
                                FINE_INTERVAL_SECS,
                                retained_since,
                                true,
                                guard.fine.iter().cloned().collect::<Vec<_>>(),
                                proc_copy,
                            )
                        } else {
                            (
                                key.to_string(),
                                FINE_INTERVAL_SECS * COARSE_STRIDE as u64,
                                retained_since,
                                true,
                                guard.coarse.iter().cloned().collect::<Vec<_>>(),
                                proc_copy,
                            )
                        }
                    }
                    _ => {
                        let take = 180usize;
                        let start = guard.fine.len().saturating_sub(take);
                        (
                            "15m".to_string(),
                            FINE_INTERVAL_SECS,
                            retained_since,
                            false,
                            guard.fine.iter().skip(start).cloned().collect::<Vec<_>>(),
                            proc_copy,
                        )
                    }
                }
            }
        };

        let live_latest = {
            let guard = self
                .buffer
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.fine.back().or_else(|| guard.coarse.back()).cloned()
        };
        let (snapshot, channels) = self.build_snapshot_and_channels_inner(
            state,
            &proc_metrics,
            live_latest.as_ref().or_else(|| samples.last()),
        );

        RuntimeMonitoringResponse {
            window: window_key,
            interval_secs,
            retained_since,
            clamped,
            snapshot,
            channels,
            samples,
        }
    }

    /// Returns `(completed_coarse_samples, pending_partial_minute_aggregate, latest_fine_sample)`.
    #[must_use]
    pub fn in_memory_tail(
        &self,
    ) -> (
        Vec<RuntimeSample>,
        Option<RuntimeSample>,
        Option<RuntimeSample>,
    ) {
        let guard = self
            .buffer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let coarse = guard.coarse.iter().cloned().collect();
        let pending =
            (!guard.coarse_acc.is_empty()).then(|| aggregate_coarse_samples(&guard.coarse_acc));
        let latest = guard.fine.back().or_else(|| guard.coarse.back()).cloned();
        (coarse, pending, latest)
    }

    /// Builds the instantaneous [`RuntimeSnapshot`] and [`HttpChannelRow`] list.
    #[must_use]
    pub fn build_snapshot_and_channels(
        &self,
        state: &AppState,
        latest_sample: Option<&RuntimeSample>,
    ) -> (RuntimeSnapshot, Vec<HttpChannelRow>) {
        let (proc_metrics, live_latest) = {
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
            let live = guard.fine.back().or_else(|| guard.coarse.back()).cloned();
            (guard.last_proc.clone(), live)
        };
        self.build_snapshot_and_channels_inner(
            state,
            &proc_metrics,
            live_latest.as_ref().or(latest_sample),
        )
    }

    /// Shared constructor for [`RuntimeSnapshot`] and [`HttpChannelRow`] tables.
    #[allow(clippy::too_many_lines)]
    fn build_snapshot_and_channels_inner(
        &self,
        state: &AppState,
        proc_metrics: &ProcessMetrics,
        latest: Option<&RuntimeSample>,
    ) -> (RuntimeSnapshot, Vec<HttpChannelRow>) {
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
            script_admission_total_capacity: script_stats.admission_total_capacity,
            script_admission_foreground_capacity: script_stats.admission_foreground_capacity,
            script_admission_billing_capacity: script_stats.admission_billing_capacity,
            script_admission_admitted: script_stats.admission_admitted,
            script_admission_active_foreground: script_stats.admission_active_foreground,
            script_admission_active_billing: script_stats.admission_active_billing,
            script_admission_active_total: script_stats.admission_active_total,
            script_admission_active_estimated_bytes: script_stats.admission_active_estimated_bytes,
            script_admission_estimated_byte_capacity: script_stats
                .admission_estimated_byte_capacity,
            script_admission_rejected: script_stats.admission_rejected,
            script_admission_last_wait_us: script_stats.admission_last_wait_us,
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

        (snapshot, channels)
    }
}
