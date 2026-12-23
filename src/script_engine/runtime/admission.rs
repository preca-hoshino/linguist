//! Count- and estimated-byte-bounded admission shared by foreground hooks and billing jobs.

#![allow(clippy::missing_docs_in_private_items)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Result, anyhow};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// Maximum time a foreground hook may wait before failing through its normal error path.
const ADMISSION_WAIT: Duration = Duration::from_millis(100);
/// Maximum time an editor Inspector hook may wait before timing out cleanly.
const EDITOR_ADMISSION_WAIT: Duration = Duration::from_millis(500);
/// Maximum admitted jobs, including queued and executing work.
pub(super) const TOTAL_CAPACITY: usize = 20;
/// Capacity reserved for latency-sensitive foreground hooks.
const FOREGROUND_CAPACITY: usize = 12;
/// Maximum concurrent background billing work.
const BILLING_CAPACITY: usize = 4;
/// Maximum concurrent admin Inspector UI jobs (isolated from production traffic).
const EDITOR_CAPACITY: usize = 4;
/// Granularity used to account estimated retained payload bytes.
const BYTE_PERMIT_GRANULARITY: usize = 64 * 1024;
/// Maximum estimated payload footprint across queued and executing runtime jobs.
const BYTE_CAPACITY: usize = 64 * 1024 * 1024;

/// Bounded admission for foreground hooks and background billing.
#[derive(Debug)]
pub(super) struct RuntimeAdmission {
    /// Shared total job count permit pool.
    total: Arc<Semaphore>,
    /// Foreground lifecycle count permit pool.
    foreground: Arc<Semaphore>,
    /// Background billing count permit pool.
    billing: Arc<Semaphore>,
    /// Isolated admin Inspector UI count permit pool.
    editor: Arc<Semaphore>,
    /// Estimated retained-byte permit pool.
    bytes: Arc<Semaphore>,
    /// Total task count limit.
    total_capacity: usize,
    /// Foreground task count limit.
    foreground_capacity: usize,
    /// Billing task count limit.
    billing_capacity: usize,
    /// Estimated retained-byte limit, rounded to permit granularity.
    byte_capacity: usize,
    /// Maximum foreground wait across all admission resources.
    foreground_wait: Duration,
    /// Low-cardinality admission counters.
    stats: RuntimeAdmissionStats,
}

impl RuntimeAdmission {
    /// Creates the production admission budgets.
    pub(super) fn new() -> Self {
        Self::with_capacities(
            TOTAL_CAPACITY,
            FOREGROUND_CAPACITY,
            BILLING_CAPACITY,
            BYTE_CAPACITY,
            ADMISSION_WAIT,
        )
    }

    /// Creates test-configurable admission budgets.
    pub(super) fn with_capacities(
        total_capacity: usize,
        foreground_capacity: usize,
        billing_capacity: usize,
        byte_capacity: usize,
        wait: Duration,
    ) -> Self {
        debug_assert!(foreground_capacity.saturating_add(billing_capacity) <= total_capacity);
        let byte_permits = byte_capacity.div_ceil(BYTE_PERMIT_GRANULARITY);
        let editor_cap = total_capacity
            .saturating_sub(foreground_capacity.saturating_add(billing_capacity))
            .clamp(1, EDITOR_CAPACITY);
        Self {
            total: Arc::new(Semaphore::new(total_capacity)),
            foreground: Arc::new(Semaphore::new(foreground_capacity)),
            billing: Arc::new(Semaphore::new(billing_capacity)),
            editor: Arc::new(Semaphore::new(editor_cap)),
            bytes: Arc::new(Semaphore::new(byte_permits)),
            total_capacity,
            foreground_capacity,
            billing_capacity,
            byte_capacity: byte_permits.saturating_mul(BYTE_PERMIT_GRANULARITY),
            foreground_wait: wait,
            stats: RuntimeAdmissionStats::default(),
        }
    }

    /// Acquires capacity before copying a foreground job's context.
    pub(super) async fn foreground(
        &self,
        estimated_bytes: usize,
    ) -> Result<RuntimeAdmissionPermit> {
        self.acquire(
            &self.foreground,
            "foreground",
            estimated_bytes,
            Some(self.foreground_wait),
        )
        .await
    }

    /// Backpressures the bounded billing batch (or sequential demo seeding) until capacity
    /// is available. Transient occupancy must not turn an accepted log into `script_error`.
    pub(super) async fn billing(&self, estimated_bytes: usize) -> Result<RuntimeAdmissionPermit> {
        self.acquire(&self.billing, "billing", estimated_bytes, None)
            .await
    }

    /// Acquires capacity in the isolated admin Inspector UI lane without starving live proxy traffic.
    pub(super) async fn editor(&self, estimated_bytes: usize) -> Result<RuntimeAdmissionPermit> {
        self.acquire(
            &self.editor,
            "editor",
            estimated_bytes,
            Some(EDITOR_ADMISSION_WAIT),
        )
        .await
    }

    #[cfg(test)]
    fn try_foreground(&self, estimated_bytes: usize) -> Option<RuntimeAdmissionPermit> {
        let units = estimated_bytes.div_ceil(BYTE_PERMIT_GRANULARITY).max(1);
        let units = u32::try_from(units).ok()?;
        let lane = Arc::clone(&self.foreground).try_acquire_owned().ok()?;
        let total = Arc::clone(&self.total).try_acquire_owned().ok()?;
        let bytes = Arc::clone(&self.bytes).try_acquire_many_owned(units).ok()?;
        Some(RuntimeAdmissionPermit {
            _lane: lane,
            _total: total,
            _bytes: bytes,
        })
    }

    /// Acquires lane, total-task, and estimated-byte permits under an optional deadline.
    async fn acquire(
        &self,
        lane: &Arc<Semaphore>,
        name: &'static str,
        estimated_bytes: usize,
        wait: Option<Duration>,
    ) -> Result<RuntimeAdmissionPermit> {
        let units = estimated_bytes.div_ceil(BYTE_PERMIT_GRANULARITY).max(1);
        let units = u32::try_from(units)
            .map_err(|_| anyhow!("script {name} estimated payload exceeds admission budget"))?;
        let max_units =
            u32::try_from(self.byte_capacity.div_ceil(BYTE_PERMIT_GRANULARITY)).unwrap_or(u32::MAX);
        if units > max_units {
            self.stats.rejected.fetch_add(1, Ordering::Relaxed);
            return Err(anyhow!(
                "script {name} estimated payload exceeds {} MiB admission budget",
                self.byte_capacity / (1024 * 1024)
            ));
        }

        let started = std::time::Instant::now();
        let reserve = async {
            let lane_permit = Arc::clone(lane)
                .acquire_owned()
                .await
                .map_err(|_| anyhow!("script {name} admission is closed"))?;
            let total_permit = Arc::clone(&self.total)
                .acquire_owned()
                .await
                .map_err(|_| anyhow!("script runtime admission is closed"))?;
            let byte_permit = Arc::clone(&self.bytes)
                .acquire_many_owned(units)
                .await
                .map_err(|_| anyhow!("script runtime byte admission is closed"))?;
            Ok::<_, anyhow::Error>((lane_permit, total_permit, byte_permit))
        };
        let result = if let Some(wait) = wait {
            match tokio::time::timeout(wait, reserve).await {
                Ok(result) => result,
                Err(_) => Err(anyhow!(
                    "script {name} admission timed out after {}ms",
                    wait.as_millis()
                )),
            }
        } else {
            reserve.await
        };
        match result {
            Ok((lane_permit, total_permit, byte_permit)) => {
                self.stats.admitted.fetch_add(1, Ordering::Relaxed);
                self.stats.last_wait_us.store(
                    u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX),
                    Ordering::Relaxed,
                );
                Ok(RuntimeAdmissionPermit {
                    _lane: lane_permit,
                    _total: total_permit,
                    _bytes: byte_permit,
                })
            }
            Err(error) => {
                self.stats.rejected.fetch_add(1, Ordering::Relaxed);
                Err(error)
            }
        }
    }

    /// Returns immutable capacity and cumulative admission counters.
    pub(super) fn stats(&self) -> RuntimeAdmissionSnapshot {
        RuntimeAdmissionSnapshot {
            total_capacity: self.total_capacity,
            foreground_capacity: self.foreground_capacity,
            billing_capacity: self.billing_capacity,
            byte_capacity: self.byte_capacity,
            active_total: self
                .total_capacity
                .saturating_sub(self.total.available_permits()),
            active_foreground: self
                .foreground_capacity
                .saturating_sub(self.foreground.available_permits()),
            active_billing: self
                .billing_capacity
                .saturating_sub(self.billing.available_permits()),
            active_estimated_bytes: self
                .byte_capacity
                .saturating_sub(self.bytes.available_permits() * BYTE_PERMIT_GRANULARITY),
            admitted: self.stats.admitted.load(Ordering::Relaxed),
            rejected: self.stats.rejected.load(Ordering::Relaxed),
            last_wait_us: self.stats.last_wait_us.load(Ordering::Relaxed),
        }
    }
}

/// Atomic low-cardinality admission telemetry.
#[derive(Debug, Default)]
pub(super) struct RuntimeAdmissionStats {
    /// Successful admission acquisitions.
    admitted: AtomicU64,
    /// Admission failures and timeouts.
    rejected: AtomicU64,
    /// Duration of the most recent successful admission wait.
    last_wait_us: AtomicU64,
}

/// RAII permits held through queueing, execution, and cleanup.
#[derive(Debug)]
pub(super) struct RuntimeAdmissionPermit {
    /// Preserves foreground or billing lane capacity.
    _lane: OwnedSemaphorePermit,
    /// Preserves global job capacity.
    _total: OwnedSemaphorePermit,
    /// Preserves estimated resident payload capacity.
    _bytes: OwnedSemaphorePermit,
}

/// Point-in-time snapshot of script admission limits and counters.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct RuntimeAdmissionSnapshot {
    pub(super) total_capacity: usize,
    pub(super) foreground_capacity: usize,
    pub(super) billing_capacity: usize,
    pub(super) byte_capacity: usize,
    pub(super) active_total: usize,
    pub(super) active_foreground: usize,
    pub(super) active_billing: usize,
    pub(super) active_estimated_bytes: usize,
    pub(super) admitted: u64,
    pub(super) rejected: u64,
    pub(super) last_wait_us: u64,
}

/// Conservative in-place estimate of the JSON tree's retained allocation footprint.
pub(super) fn estimate_json_bytes(value: &serde_json::Value) -> usize {
    use serde_json::Value;

    match value {
        Value::Null => 16,
        Value::Bool(_) | Value::Number(_) => 32,
        Value::String(value) => 32usize.saturating_add(value.len()),
        Value::Array(values) => values.iter().fold(24usize, |total, value| {
            total.saturating_add(estimate_json_bytes(value))
        }),
        Value::Object(values) => estimate_json_map_bytes(values),
    }
}

/// Estimates one JSON object in place without cloning its potentially large value tree.
pub(super) fn estimate_json_map_bytes(
    values: &serde_json::Map<String, serde_json::Value>,
) -> usize {
    values.iter().fold(24usize, |total, (key, value)| {
        total
            .saturating_add(64)
            .saturating_add(key.len())
            .saturating_add(estimate_json_bytes(value))
    })
}

#[cfg(test)]
mod tests;
