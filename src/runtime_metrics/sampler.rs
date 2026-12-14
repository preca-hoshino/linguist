//! Runtime metrics collector and sampling state.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::time::Instant;

use sysinfo::System;
use tokio::sync::mpsc;

use super::{COARSE_CAPACITY, COARSE_STRIDE, FINE_CAPACITY, RuntimeCounters, RuntimeSample};

/// Process memory/CPU/FD snapshot read from `sysinfo` and Linux procfs/cgroup.
#[derive(Debug, Clone, Default)]
pub(super) struct ProcessMetrics {
    /// Current process resident set size in bytes.
    pub(super) rss_bytes: u64,
    /// Peak observed RSS in bytes.
    pub(super) peak_rss_bytes: u64,
    /// Process virtual memory size in bytes.
    pub(super) virtual_bytes: u64,
    /// Process CPU usage percentage.
    pub(super) cpu_percent: f64,
    /// System total memory in bytes.
    pub(super) system_total_bytes: u64,
    /// System used memory in bytes.
    pub(super) system_used_bytes: u64,
    /// Linux cgroup current memory usage in bytes, if available.
    pub(super) cgroup_memory_bytes: Option<u64>,
    /// Linux cgroup memory limit in bytes, if finite.
    pub(super) cgroup_limit_bytes: Option<u64>,
    /// Open file descriptors count (Linux `/proc/self/fd`).
    pub(super) open_fds: Option<u64>,
    /// Process thread count.
    pub(super) threads: Option<u64>,
}

/// Previous atomic counter totals used to compute per-interval rates.
#[derive(Debug, Clone, Default)]
pub(super) struct PrevSnapshot {
    /// Previous inbound total requests.
    pub(super) inbound_total: u64,
    /// Previous inbound proxy requests.
    pub(super) inbound_proxy: u64,
    /// Previous inbound API/auth requests.
    pub(super) inbound_api: u64,
    /// Previous inbound other requests.
    pub(super) inbound_other: u64,
    /// Previous inbound 2xx count.
    pub(super) inbound_2xx: u64,
    /// Previous inbound 3xx count.
    pub(super) inbound_3xx: u64,
    /// Previous inbound 4xx count.
    pub(super) inbound_4xx: u64,
    /// Previous inbound 5xx count.
    pub(super) inbound_5xx: u64,
    /// Previous inbound request bytes.
    pub(super) inbound_req_bytes: u64,
    /// Previous inbound response bytes.
    pub(super) inbound_resp_bytes: u64,
    /// Previous outbound total requests.
    pub(super) outbound_total: u64,
    /// Previous outbound 2xx count.
    pub(super) outbound_2xx: u64,
    /// Previous outbound 429 count.
    pub(super) outbound_429: u64,
    /// Previous outbound 4xx/5xx error count.
    pub(super) outbound_err: u64,
    /// Previous outbound connection error count.
    pub(super) outbound_conn_err: u64,
    /// Previous outbound SSE interruption count.
    pub(super) outbound_sse_interrupted: u64,
    /// Previous outbound request bytes.
    pub(super) outbound_req_bytes: u64,
    /// Previous outbound response bytes.
    pub(super) outbound_resp_bytes: u64,
    /// Previous routing duration sum in microseconds.
    pub(super) routing_us_sum: u64,
    /// Previous routing duration count.
    pub(super) routing_count: u64,
    /// Previous attempt prep duration sum in microseconds.
    pub(super) prep_us_sum: u64,
    /// Previous attempt prep duration count.
    pub(super) prep_count: u64,
    /// Previous script call count.
    pub(super) script_calls: u64,
    /// Previous script error count.
    pub(super) script_errors: u64,
    /// Previous persisted log count.
    pub(super) log_persisted: u64,
    /// Previous Redis hits count.
    pub(super) redis_hits: u64,
    /// Previous Redis misses count.
    pub(super) redis_misses: u64,
    /// Previous Redis writes count.
    pub(super) redis_writes: u64,
    /// Previous Redis errors count.
    pub(super) redis_errors: u64,
    /// Previous Redis latency sum in microseconds.
    pub(super) redis_latency_us_sum: u64,
    /// Previous Redis latency sample count.
    pub(super) redis_latency_count: u64,
}

/// Dual-tier ring buffer state guarded by `Mutex`.
#[derive(Debug)]
pub(super) struct SamplerBuffer {
    /// Fine-grained 5-second sample buffer (1h).
    pub(super) fine: VecDeque<RuntimeSample>,
    /// Coarse-grained 60-second sample buffer (24h).
    pub(super) coarse: VecDeque<RuntimeSample>,
    /// Accumulator of fine samples pending coarse aggregation.
    pub(super) coarse_acc: Vec<RuntimeSample>,
    /// Previous counter snapshot for interval deltas.
    pub(super) prev: PrevSnapshot,
    /// Latest probed process metrics.
    pub(super) last_proc: ProcessMetrics,
    /// `sysinfo` system probe handle.
    pub(super) sys: Option<System>,
    /// Peak observed RSS memory in bytes.
    pub(super) peak_rss: u64,
}

impl Default for SamplerBuffer {
    fn default() -> Self {
        let mut sys = System::new().ok();
        if let Some(s) = sys.as_mut() {
            s.refresh_memory();
        }
        Self {
            fine: VecDeque::with_capacity(FINE_CAPACITY),
            coarse: VecDeque::with_capacity(COARSE_CAPACITY),
            coarse_acc: Vec::with_capacity(COARSE_STRIDE),
            prev: PrevSnapshot::default(),
            last_proc: ProcessMetrics::default(),
            sys,
            peak_rss: 0,
        }
    }
}

/// Shared runtime telemetry collector stored in `AppState`.
#[derive(Debug)]
pub struct RuntimeMetrics {
    /// Gateway process start instant.
    pub started_at: Instant,
    /// Atomic counters updated on request/response hot paths.
    pub counters: RuntimeCounters,
    /// Ring buffers and `sysinfo::System` handle.
    pub(super) buffer: Mutex<SamplerBuffer>,
    /// Optional sender forwarding completed 60s coarse samples for PostgreSQL persistence.
    pub(super) persist_tx: Mutex<Option<mpsc::Sender<RuntimeSample>>>,
}

impl Default for RuntimeMetrics {
    fn default() -> Self {
        Self::new()
    }
}

impl RuntimeMetrics {
    /// Creates a new `RuntimeMetrics` collector.
    #[must_use]
    pub fn new() -> Self {
        Self {
            started_at: Instant::now(),
            counters: RuntimeCounters::default(),
            buffer: Mutex::new(SamplerBuffer::default()),
            persist_tx: Mutex::new(None),
        }
    }

    /// Registers the background PostgreSQL persistence channel.
    pub(super) fn set_persister(&self, tx: mpsc::Sender<RuntimeSample>) {
        if let Ok(mut guard) = self.persist_tx.lock() {
            *guard = Some(tx);
        }
    }

    /// Records a completed outbound upstream attempt duration and status code.
    pub fn record_outbound_status(&self, status: u16, duration_us: u64) {
        self.counters
            .outbound_duration_us_sum
            .fetch_add(duration_us, Ordering::Relaxed);
        self.counters
            .outbound_completed_count
            .fetch_add(1, Ordering::Relaxed);
        if (200..300).contains(&status) {
            self.counters.outbound_2xx.fetch_add(1, Ordering::Relaxed);
        } else if status == 429 {
            self.counters.outbound_429.fetch_add(1, Ordering::Relaxed);
        } else if (400..500).contains(&status) {
            self.counters.outbound_4xx.fetch_add(1, Ordering::Relaxed);
        } else {
            self.counters.outbound_5xx.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Records an outbound transport/connection error before HTTP status.
    pub fn record_outbound_conn_error(&self, duration_us: u64) {
        self.counters
            .outbound_duration_us_sum
            .fetch_add(duration_us, Ordering::Relaxed);
        self.counters
            .outbound_completed_count
            .fetch_add(1, Ordering::Relaxed);
        self.counters
            .outbound_conn_err
            .fetch_add(1, Ordering::Relaxed);
    }

    /// Records gateway routing and prep durations in microseconds.
    pub fn record_gateway_timings(&self, routing_ms: f64, prep_ms: f64) {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let r_us = (routing_ms.max(0.0) * 1000.0) as u64;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let p_us = (prep_ms.max(0.0) * 1000.0) as u64;
        self.counters
            .routing_us_sum
            .fetch_add(r_us, Ordering::Relaxed);
        self.counters.routing_count.fetch_add(1, Ordering::Relaxed);
        self.counters.prep_us_sum.fetch_add(p_us, Ordering::Relaxed);
        self.counters.prep_count.fetch_add(1, Ordering::Relaxed);
    }
}
