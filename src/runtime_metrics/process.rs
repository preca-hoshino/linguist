//! Process probes and sampler aggregation helpers.

use chrono::Utc;
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};

use super::RuntimeSample;
use super::sampler::ProcessMetrics;

/// Aggregates 12 fine samples into a single 60-second coarse sample.
pub(super) fn aggregate_coarse_samples(slice: &[RuntimeSample]) -> RuntimeSample {
    let n = slice.len().max(1);
    #[allow(clippy::cast_precision_loss)]
    let nf = n as f64;
    let last = slice.last().cloned().unwrap_or_else(|| RuntimeSample {
        timestamp: Utc::now(),
        label: String::new(),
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
    });
    let label = last.label.get(..5).unwrap_or(&last.label).to_string();

    RuntimeSample {
        timestamp: last.timestamp,
        label,
        has_data: true,
        rss_mb: slice.iter().map(|s| s.rss_mb).sum::<f64>() / nf,
        peak_rss_mb: slice.iter().map(|s| s.peak_rss_mb).fold(0.0, f64::max),
        cgroup_mb: last.cgroup_mb,
        cpu_percent: slice.iter().map(|s| s.cpu_percent).sum::<f64>() / nf,
        open_fds: slice.iter().filter_map(|s| s.open_fds).max(),
        threads: last.threads,
        inbound_inflight: slice.iter().map(|s| s.inbound_inflight).max().unwrap_or(0),
        active_sse_streams: slice
            .iter()
            .map(|s| s.active_sse_streams)
            .max()
            .unwrap_or(0),
        outbound_inflight: slice.iter().map(|s| s.outbound_inflight).max().unwrap_or(0),
        inbound_rps: slice.iter().map(|s| s.inbound_rps).sum::<f64>() / nf,
        inbound_proxy_rps: slice.iter().map(|s| s.inbound_proxy_rps).sum::<f64>() / nf,
        inbound_api_rps: slice.iter().map(|s| s.inbound_api_rps).sum::<f64>() / nf,
        inbound_other_rps: slice.iter().map(|s| s.inbound_other_rps).sum::<f64>() / nf,
        inbound_2xx: slice.iter().map(|s| s.inbound_2xx).sum(),
        inbound_3xx: slice.iter().map(|s| s.inbound_3xx).sum(),
        inbound_4xx: slice.iter().map(|s| s.inbound_4xx).sum(),
        inbound_5xx: slice.iter().map(|s| s.inbound_5xx).sum(),
        inbound_rx_bps: slice.iter().map(|s| s.inbound_rx_bps).sum::<f64>() / nf,
        inbound_tx_bps: slice.iter().map(|s| s.inbound_tx_bps).sum::<f64>() / nf,
        outbound_rps: slice.iter().map(|s| s.outbound_rps).sum::<f64>() / nf,
        outbound_2xx: slice.iter().map(|s| s.outbound_2xx).sum(),
        outbound_429: slice.iter().map(|s| s.outbound_429).sum(),
        outbound_err: slice.iter().map(|s| s.outbound_err).sum(),
        outbound_conn_err: slice.iter().map(|s| s.outbound_conn_err).sum(),
        outbound_sse_interrupted: slice.iter().map(|s| s.outbound_sse_interrupted).sum(),
        outbound_tx_bps: slice.iter().map(|s| s.outbound_tx_bps).sum::<f64>() / nf,
        outbound_rx_bps: slice.iter().map(|s| s.outbound_rx_bps).sum::<f64>() / nf,
        avg_routing_ms: slice.iter().map(|s| s.avg_routing_ms).sum::<f64>() / nf,
        avg_prep_ms: slice.iter().map(|s| s.avg_prep_ms).sum::<f64>() / nf,
        pg_active: last.pg_active,
        pg_idle: last.pg_idle,
        log_queue_depth: slice.iter().map(|s| s.log_queue_depth).max().unwrap_or(0),
        log_persisted_rps: slice.iter().map(|s| s.log_persisted_rps).sum::<f64>() / nf,
        script_calls_rps: slice.iter().map(|s| s.script_calls_rps).sum::<f64>() / nf,
        script_errors: slice.iter().map(|s| s.script_errors).sum(),
        redis_hits_rps: slice.iter().map(|s| s.redis_hits_rps).sum::<f64>() / nf,
        redis_misses_rps: slice.iter().map(|s| s.redis_misses_rps).sum::<f64>() / nf,
        redis_writes_rps: slice.iter().map(|s| s.redis_writes_rps).sum::<f64>() / nf,
        redis_errors: slice.iter().map(|s| s.redis_errors).sum(),
        redis_avg_latency_ms: slice.iter().map(|s| s.redis_avg_latency_ms).sum::<f64>() / nf,
    }
}

/// Probes current process memory, CPU, cgroup limits, and open FDs.
pub(super) fn probe_process_metrics(
    sys: Option<&mut System>,
    peak_rss: &mut u64,
) -> ProcessMetrics {
    let mut rss_bytes = 0u64;
    let mut virtual_bytes = 0u64;
    let mut cpu_percent = 0.0f64;
    let mut system_total_bytes = 0u64;
    let mut system_used_bytes = 0u64;

    if let Some(sys) = sys {
        sys.refresh_memory();
        system_total_bytes = sys.total_memory();
        system_used_bytes = sys.used_memory();
        if let Ok(pid) = sysinfo::get_current_pid() {
            sys.refresh_processes_specifics(
                ProcessesToUpdate::Some(&[pid]),
                true,
                ProcessRefreshKind::nothing().with_memory().with_cpu(),
            );
            if let Some(proc_info) = sys.process(pid) {
                rss_bytes = proc_info.memory();
                virtual_bytes = proc_info.virtual_memory();
                cpu_percent = f64::from(proc_info.cpu_usage());
            }
        }
    }

    *peak_rss = (*peak_rss).max(rss_bytes);

    let linux = probe_linux_procfs();
    if let Some(hwm) = linux.vm_hwm {
        *peak_rss = (*peak_rss).max(hwm);
    }

    ProcessMetrics {
        rss_bytes,
        peak_rss_bytes: *peak_rss,
        virtual_bytes,
        cpu_percent,
        system_total_bytes,
        system_used_bytes,
        cgroup_memory_bytes: linux.cgroup_cur,
        cgroup_limit_bytes: linux.cgroup_max,
        open_fds: linux.open_fds,
        threads: linux.threads,
    }
}

/// Supplemental Linux procfs/cgroup metrics.
#[derive(Debug, Default)]
struct LinuxProcfsStats {
    /// Current cgroup memory usage in bytes.
    cgroup_cur: Option<u64>,
    /// Finite cgroup memory limit in bytes.
    cgroup_max: Option<u64>,
    /// Open file descriptors in `/proc/self/fd`.
    open_fds: Option<u64>,
    /// Thread count from `/proc/self/status`.
    threads: Option<u64>,
    /// Peak RSS (`VmHWM`) from `/proc/self/status`.
    vm_hwm: Option<u64>,
}

/// Reads Linux container cgroup memory, open FD count, thread count, and `VmHWM` without `unsafe`.
#[cfg(target_os = "linux")]
fn probe_linux_procfs() -> LinuxProcfsStats {
    let cgroup_cur = read_u64_file("/sys/fs/cgroup/memory.current")
        .or_else(|| read_u64_file("/sys/fs/cgroup/memory/memory.usage_in_bytes"));
    let cgroup_max = read_u64_file("/sys/fs/cgroup/memory.max")
        .or_else(|| read_u64_file("/sys/fs/cgroup/memory/memory.limit_in_bytes"))
        .filter(|&v| v > 0 && v < (1u64 << 60));

    let open_fds = std::fs::read_dir("/proc/self/fd")
        .ok()
        .and_then(|rd| u64::try_from(rd.count()).ok());

    let mut threads = None;
    let mut vm_hwm = None;
    if let Ok(status_text) = std::fs::read_to_string("/proc/self/status") {
        for line in status_text.lines() {
            if let Some(rest) = line.strip_prefix("Threads:") {
                threads = rest.trim().parse::<u64>().ok();
            } else if let Some(rest) = line.strip_prefix("VmHWM:")
                && let Some(kb) = rest
                    .split_whitespace()
                    .next()
                    .and_then(|s| s.parse::<u64>().ok())
            {
                vm_hwm = Some(kb.saturating_mul(1024));
            }
        }
    }

    LinuxProcfsStats {
        cgroup_cur,
        cgroup_max,
        open_fds,
        threads,
        vm_hwm,
    }
}

/// Fallback for non-Linux targets (Windows/macOS).
#[cfg(not(target_os = "linux"))]
fn probe_linux_procfs() -> LinuxProcfsStats {
    LinuxProcfsStats::default()
}

/// Helper to read an unsigned 64-bit integer from a single-line sysfs or procfs file.
#[cfg(target_os = "linux")]
fn read_u64_file(path: &str) -> Option<u64> {
    std::fs::read_to_string(path)
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()
}
