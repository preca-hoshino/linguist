//! Compatibility facade for PostgreSQL request logging, statistics, and telemetry reads.

mod cache;
pub mod catalog;
mod demo;
mod events;
mod pool;
mod recent;
mod request_logs;
mod stats;
mod time;

pub use cache::warmup_metrics_cache;
pub use demo::seed_demo;
pub use events::log_system_event;
pub use pool::init_db_pool;
pub use recent::query_recent_requests;
pub use request_logs::{LogWriterHandle, LogWriterStats};
pub use stats::{
    catalog_filter_options, normalize_pagination, query_daily_models, query_leaderboard,
    query_overview,
};
pub use time::{local_stat_date, timezone_offset_secs};

#[cfg(test)]
mod tests;
