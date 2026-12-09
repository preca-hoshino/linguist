//! DTO facade for monitoring API response types.

mod cost;
mod errors;
mod performance;
mod routing;
mod traffic;

pub use cost::*;
pub use errors::*;
pub use performance::*;
pub use routing::*;
pub use traffic::*;

use serde::Serialize;

use super::FilterEntityItem;

/// Shared metadata and filter options returned by monitoring endpoints.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitoringMeta {
    /// Active time range key (`1h`, `6h`, `24h`, `7d`, `30d`, `90d`).
    pub range: String,
    /// Resolved time bucket granularity (`minute`, `hour`, `day`).
    pub granularity: String,
    /// Configured display timezone.
    pub timezone: String,
    /// Available project filters.
    pub projects: Vec<FilterEntityItem>,
    /// Available provider filters.
    pub providers: Vec<FilterEntityItem>,
    /// Available model filters (`provider_id/model_id` or `model_id`).
    pub models: Vec<FilterEntityItem>,
}

/// Named counter item for categorical distributions (e.g., `finish_reason`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NamedCount {
    /// Category name.
    pub name: String,
    /// Count in window.
    pub count: i64,
}
