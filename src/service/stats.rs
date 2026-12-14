//! Shared statistics application-service facade.

mod common;
mod daily;
mod leaderboard;
mod monitoring;
mod overview;
mod recent;

pub(crate) use daily::{DailyModelsQuery, query_daily_models_value};
pub(crate) use leaderboard::{LeaderboardQuery, query_leaderboard_value};
pub(crate) use monitoring::{
    MonitoringQuery, RuntimeMonitoringQuery, compute_monitoring_runtime, is_legacy_runtime_window,
    query_monitoring_cost_value, query_monitoring_errors_value, query_monitoring_performance_value,
    query_monitoring_routing_value, query_monitoring_runtime_value, query_monitoring_scripts_value,
    query_monitoring_storage_value, query_monitoring_traffic_value,
};
pub(crate) use overview::{OverviewQuery, query_overview_value};
pub(crate) use recent::{RecentRequestsQuery, query_recent_requests_value};
