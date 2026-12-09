//! Timezone conversion helpers used by database aggregation and telemetry.

use chrono::{DateTime, FixedOffset, NaiveDate, Utc};

/// Resolves display timezone offset seconds (`Asia/Shanghai` -> `+08:00`, fallback UTC `0`).
#[must_use]
pub fn timezone_offset_secs(timezone: &str) -> i32 {
    match timezone.trim() {
        "Asia/Shanghai" | "Asia/Hong_Kong" | "Asia/Taipei" | "Asia/Singapore" => 8 * 3600,
        "Asia/Tokyo" => 9 * 3600,
        _ => 0,
    }
}

/// Converts a UTC timestamp into a calendar `NaiveDate` in the configured display offset.
#[must_use]
pub fn local_stat_date(ts: DateTime<Utc>, offset_secs: i32) -> NaiveDate {
    let offset = FixedOffset::east_opt(offset_secs)
        .unwrap_or_else(|| FixedOffset::east_opt(0).unwrap_or_else(unreachable_fallback_offset));
    ts.with_timezone(&offset).date_naive()
}

/// Pure const fallback offset (+00:00) without `.unwrap()` / `.expect()`.
const fn unreachable_fallback_offset() -> FixedOffset {
    match FixedOffset::east_opt(0) {
        Some(off) => off,
        None => unreachable!(),
    }
}
