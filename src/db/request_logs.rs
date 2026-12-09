//! Request-log persistence and asynchronous writer facade.

mod persist;
mod writer;

#[cfg(test)]
pub(super) use persist::persist_request_log;
pub(super) use persist::{insert_request_log_rows_batch, upsert_daily_stats_batch};
pub use writer::{LogWriterHandle, LogWriterStats};
