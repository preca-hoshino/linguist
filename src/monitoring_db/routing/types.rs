//! Internal routing bucket counters.

/// Per-bucket status and retry counts for the routing dimension.
#[derive(Default)]
pub(super) struct StatusBucketCounts {
    /// Requests succeeding on attempt 1.
    pub(super) first_try_success: i64,
    /// Requests succeeding after retry/fallback.
    pub(super) retry_success: i64,
    /// Requests ending in error.
    pub(super) final_error: i64,
    /// HTTP 2xx count.
    pub(super) status_2xx: i64,
    /// HTTP 4xx count.
    pub(super) status_4xx: i64,
    /// HTTP 5xx count.
    pub(super) status_5xx: i64,
    /// Other status codes.
    pub(super) status_other: i64,
}
