//! Cost monitoring response DTOs.

use std::collections::BTreeMap;

use super::MonitoringMeta;
use super::NamedCount;
use serde::Serialize;

/// Series metadata for stacked cost chart.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CostSeriesMeta {
    /// Series key (`provider/model` or `other`).
    pub key: String,
    /// Display label.
    pub name: String,
}

/// One time-bucketed point for the `cost` monitoring dimension.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CostBucket {
    /// Formatted bucket timestamp label.
    pub label: String,
    /// Total converted cost in display currency.
    pub total_amount: f64,
    /// Number of unpriced requests in this bucket.
    pub unpriced_count: i64,
    /// Number of billing script errors in this bucket.
    pub script_error_count: i64,
    /// Cost breakdown by top models + `"other"`.
    pub by_model: BTreeMap<String, f64>,
    /// Cost breakdown by top projects + `"other"`.
    pub by_project: BTreeMap<String, f64>,
    /// Input token cost component.
    pub input_amount: f64,
    /// Output token cost component.
    pub output_amount: f64,
    /// Cache read cost component.
    pub cache_read_amount: f64,
    /// Cache write cost component.
    pub cache_write_amount: f64,
    /// Other/storage/flat cost component.
    pub other_amount: f64,
    /// Effective unit cost per 1M total tokens.
    pub cost_per_1m_tokens: Option<f64>,
    /// Average cost per priced request.
    pub avg_cost_per_request: Option<f64>,
}

/// Ranked project, provider, or model cost summary item.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CostRankItem {
    /// Project, provider, or model identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Converted total cost.
    pub amount: f64,
    /// Unpriced requests for this entity.
    pub unpriced_count: i64,
    /// Total requests for this entity.
    pub request_count: i64,
}

/// Detailed cost breakdown row for the `cost` main accounting table.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CostDetailRow {
    /// Grouping dimension (`"model"`, `"project"`, or `"provider"`).
    pub group_by: String,
    /// Entity ID.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Total converted cost.
    pub total_amount: f64,
    /// Share of dimension total percentage.
    pub share_percent: f64,
    /// Input cost component.
    pub input_amount: f64,
    /// Output cost component.
    pub output_amount: f64,
    /// Cache read + write cost component.
    pub cache_amount: f64,
    /// Other/storage cost component.
    pub other_amount: f64,
    /// Effective cost per 1M total tokens.
    pub cost_per_1m_tokens: f64,
    /// Total requests.
    pub request_count: i64,
    /// Unpriced requests.
    pub unpriced_count: i64,
}

/// Raw currency total item.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CurrencyTotal {
    /// 3-letter currency code.
    pub currency: String,
    /// Sum in original currency.
    pub amount: f64,
}

/// Summary KPIs for the `cost` tab.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CostSummary {
    /// Total converted spend, absent when any required exchange rate is missing.
    pub total_amount: Option<f64>,
    /// Overall unit cost per 1M tokens, absent when conversion is incomplete.
    pub cost_per_1m_tokens: Option<f64>,
    /// Overall average cost per priced request, absent when conversion is incomplete.
    pub avg_cost_per_request: Option<f64>,
    /// Total priced requests.
    pub priced_count: i64,
    /// Total unpriced requests.
    pub unpriced_count: i64,
    /// Total billing script error count.
    pub script_error_count: i64,
    /// Pricing coverage percentage (`0.0..=100.0`).
    pub coverage_rate: f64,
    /// Per-currency raw totals.
    pub currency_totals: Vec<CurrencyTotal>,
}

/// Aggregated 5-bucket cost components over the active window.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CostComponentTotals {
    /// Input cost sum.
    pub input_amount: f64,
    /// Output cost sum.
    pub output_amount: f64,
    /// Cache read cost sum.
    pub cache_read_amount: f64,
    /// Cache write cost sum.
    pub cache_write_amount: f64,
    /// Other/storage cost sum.
    pub other_amount: f64,
}

/// Response payload for `GET /api/v1/stats/monitoring/cost`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CostMonitoringResponse {
    /// Shared metadata and filters.
    pub meta: MonitoringMeta,
    /// Target currency code used for chart values (if convertible).
    pub currency: Option<String>,
    /// Whether every priced currency/day could be converted.
    pub fx_complete: bool,
    /// Original currency amounts excluded due to missing historical rates.
    pub fx_missing: Vec<CurrencyTotal>,
    /// Window cost summary KPIs.
    pub summary: CostSummary,
    /// Window component totals, absent when conversion is incomplete.
    pub component_totals: Option<CostComponentTotals>,
    /// Ordered series keys for stacked model cost chart.
    pub series_keys: Vec<CostSeriesMeta>,
    /// Ordered series keys for stacked project cost chart.
    pub project_series_keys: Vec<CostSeriesMeta>,
    /// Time-series cost, component breakdown, and unit efficiency buckets.
    pub buckets: Vec<CostBucket>,
    /// Top-10 projects by spend.
    pub rank_by_project: Vec<CostRankItem>,
    /// Top-10 models by spend.
    pub rank_by_model: Vec<CostRankItem>,
    /// Top-10 providers by spend.
    pub rank_by_provider: Vec<CostRankItem>,
    /// Billing status counts (`priced`, `unpriced`, `script_error`, etc.).
    pub billing_status_counts: Vec<NamedCount>,
    /// Full accounting breakdown rows across models, projects, and providers.
    pub detail_rows: Vec<CostDetailRow>,
}
