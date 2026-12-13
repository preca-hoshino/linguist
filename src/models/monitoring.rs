//! DTO facade for monitoring API response types.

mod cost;
mod errors;
mod performance;
mod routing;
mod scripts;
mod traffic;

pub use cost::*;
pub use errors::*;
pub use performance::*;
pub use routing::*;
pub use scripts::*;
pub use traffic::*;

use std::collections::BTreeMap;

use serde::Serialize;

use super::FilterEntityItem;

/// Shared metadata and filter options returned by monitoring endpoints.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitoringMeta {
    /// Active time range key (`1h`, `6h`, `24h`, `7d`, `30d`, `90d`, `custom`).
    pub range: String,
    /// Resolved time bucket granularity (`minute`, `hour`, `day`).
    pub granularity: String,
    /// Configured display timezone.
    pub timezone: String,
    /// Resolved inclusive window start timestamp (RFC 3339).
    pub start_time: String,
    /// Resolved window end timestamp (RFC 3339).
    pub end_time: String,
    /// Available project filters.
    pub projects: Vec<FilterEntityItem>,
    /// Available provider filters.
    pub providers: Vec<FilterEntityItem>,
    /// Available model filters (`provider_id/model_id` or `model_id`).
    pub models: Vec<FilterEntityItem>,
    /// Available project call-model aliases.
    pub call_models: Vec<FilterEntityItem>,
    /// Available route rules.
    pub routes: Vec<FilterEntityItem>,
    /// Mapping from `model_id` to parent `provider_id`.
    pub model_providers: BTreeMap<String, String>,
    /// Mapping from `call_model_id` to parent `project_id`.
    pub call_model_projects: BTreeMap<String, String>,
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
