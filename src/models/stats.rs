//! Statistics API response DTOs for overview, rankings, daily models, and recent requests.

use std::collections::BTreeMap;

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Default model type string for backward-compatible deserialization.
fn default_chat_model_type() -> String {
    "chat".to_string()
}

/// Filter metadata returned by `/api/v1/stats/overview`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilterEntityItem {
    /// Immutable short-hash entity ID.
    pub id: String,
    /// Editable slug.
    #[serde(default)]
    pub slug: String,
    /// Display name.
    pub name: String,
    /// Resolved icon slug.
    pub icon: String,
    /// Whether this entity is soft-deleted.
    #[serde(default)]
    pub is_deleted: bool,
}

/// Summary KPI strip returned by `/api/v1/stats/overview`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OverviewSummary {
    /// Total tokens across the active range.
    pub total_tokens: i64,
    /// Total input tokens.
    pub input_tokens: i64,
    /// Total output tokens.
    pub output_tokens: i64,
    /// Total cache-read tokens.
    pub cache_read_tokens: i64,
    /// Cache hit percentage (`0.0..=100.0`).
    pub cache_hit_rate: f64,
    /// Total request count.
    pub total_requests: i64,
    /// Today's request count in the configured timezone.
    #[serde(default)]
    pub today_requests: i64,
    /// Non-2xx / failed request count across the active range.
    #[serde(default)]
    pub error_requests: i64,
    /// Average time-to-first-token in milliseconds across the active range.
    #[serde(default)]
    pub avg_ttft_ms: Option<f64>,
    /// Average decode throughput in tokens/sec across the active range.
    #[serde(default)]
    pub avg_decode_tps: Option<f64>,
    /// Average total request duration in milliseconds across the active range.
    #[serde(default)]
    pub avg_total_duration_ms: Option<f64>,
    /// Average gateway overhead in milliseconds if available.
    #[serde(default)]
    pub avg_gateway_overhead_ms: Option<f64>,
    /// Rolling 5-minute requests per minute.
    #[serde(default)]
    pub current_rpm: f64,
    /// Rolling 5-minute tokens per minute.
    #[serde(default)]
    pub current_tpm: f64,
    /// Current consecutive active days streak.
    pub active_streak_days: i64,
    /// Most-used model summary if available.
    pub top_model: Option<TopModelSummary>,
}

/// Most-used model badge inside `OverviewSummary`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TopModelSummary {
    /// Model short-hash ID.
    pub model_id: String,
    /// Model slug.
    #[serde(default)]
    pub model_slug: String,
    /// Model display name.
    pub model_name: String,
    /// Model icon slug.
    pub model_icon: String,
    /// Total tokens consumed by this model.
    pub total_tokens: i64,
}

/// Daily cell inside the 53-week contribution wall.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContributionDayCell {
    /// Calendar date (`YYYY-MM-DD`).
    pub date: NaiveDate,
    /// Total tokens on that day.
    pub total_tokens: i64,
    /// Input tokens on that day.
    pub input_tokens: i64,
    /// Output tokens on that day.
    pub output_tokens: i64,
    /// Cache-read tokens on that day.
    pub cache_read_tokens: i64,
    /// Total requests on that day.
    pub request_count: i64,
    /// Successful (2xx) requests on that day.
    #[serde(default)]
    pub success_count: i64,
}

/// Full response DTO for `GET /api/v1/stats/overview`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OverviewResponse {
    /// UI page title from config.
    pub title: String,
    /// Configured display timezone.
    pub timezone: String,
    /// Known projects for header dropdown filtering.
    pub projects: Vec<FilterEntityItem>,
    /// Known providers for header dropdown filtering.
    pub providers: Vec<FilterEntityItem>,
    /// Aggregated KPI metrics.
    pub summary: OverviewSummary,
    /// Daily contribution wall records.
    pub days: Vec<ContributionDayCell>,
}

/// Ranked model speed entry for `GET /api/v1/stats/leaderboard`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LeaderboardItem {
    /// Upstream model short-hash ID.
    pub model_id: String,
    /// Upstream model slug.
    #[serde(default)]
    pub model_slug: String,
    /// Upstream model display name.
    pub model_name: String,
    /// Model icon slug.
    pub model_icon: String,
    /// Provider short-hash ID.
    pub provider_id: String,
    /// Provider slug.
    #[serde(default)]
    pub provider_slug: String,
    /// Provider display name.
    pub provider_name: String,
    /// Provider icon slug.
    pub provider_icon: String,
    /// Average decode tokens/s.
    pub avg_decode_tps: f64,
    /// Token-weighted average decode tokens/s (`SUM(output) / SUM(gen_s)`).
    #[serde(default)]
    pub weighted_decode_tps: f64,
    /// Median (P50) decode tokens/s.
    pub p50_decode_tps: f64,
    /// 90th-percentile decode tokens/s.
    pub p90_decode_tps: f64,
    /// End-to-end tokens/s (`SUM(output) / SUM(total_s)`).
    pub avg_e2e_tps: f64,
    /// Average TTFT in milliseconds.
    pub avg_ttft_ms: f64,
    /// Median (P50) TTFT in milliseconds.
    #[serde(default)]
    pub p50_ttft_ms: f64,
    /// 90th-percentile TTFT in milliseconds.
    #[serde(default)]
    pub p90_ttft_ms: f64,
    /// Average end-to-end request duration in milliseconds (useful for non-chat models).
    #[serde(default)]
    pub avg_total_duration_ms: f64,
    /// Delivered success rate percentage (`0..=100`, excluding `stream_error`).
    #[serde(default)]
    pub success_rate: f64,
    /// HTTP 2xx success rate percentage (`0..=100`).
    #[serde(default)]
    pub http_success_rate: f64,
    /// Valid speed sample count.
    pub request_count: i64,
    /// Total requests in window (including failures).
    #[serde(default)]
    pub total_requests: i64,
    /// Total tokens processed.
    pub total_tokens: i64,
}

/// Single model series slice for a given day in `GET /api/v1/stats/daily-models`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyModelSlice {
    /// Upstream model short-hash ID.
    pub model_id: String,
    /// Upstream model slug.
    #[serde(default)]
    pub model_slug: String,
    /// Model display name.
    pub model_name: String,
    /// Model icon slug.
    #[serde(default)]
    pub model_icon: String,
    /// Provider short-hash ID.
    pub provider_id: String,
    /// Provider display name.
    #[serde(default)]
    pub provider_name: String,
    /// Provider icon slug.
    #[serde(default)]
    pub provider_icon: String,
    /// Total tokens for this model on this day.
    pub total_tokens: i64,
    /// Input tokens.
    pub input_tokens: i64,
    /// Output tokens.
    pub output_tokens: i64,
    /// Cache-read tokens.
    pub cache_read_tokens: i64,
}

/// Daily bucket returned by `GET /api/v1/stats/daily-models`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyModelDay {
    /// Calendar date (`YYYY-MM-DD`).
    pub date: NaiveDate,
    /// Per-model token slices for this date.
    pub models: Vec<DailyModelSlice>,
}

/// Recent request row returned by `GET /api/v1/stats/recent-requests`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentRequestItem {
    /// Bounded system probe verdict, never the original response.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe: Option<serde_json::Value>,
    /// Unique request UID.
    pub request_uid: Uuid,
    /// Timestamp when logged.
    pub created_at: DateTime<Utc>,
    /// Project short-hash ID.
    pub project_id: String,
    /// Project slug.
    #[serde(default)]
    pub project_slug: String,
    /// Project display name.
    pub project_name: String,
    /// Project icon slug.
    #[serde(default)]
    pub project_icon: String,
    /// Consume-side call model short-hash ID.
    pub call_model_id: String,
    /// Consume-side call model slug.
    #[serde(default)]
    pub call_model_slug: String,
    /// Consume-side call model display name.
    pub call_model_name: String,
    /// Consume-side call model icon slug.
    #[serde(default)]
    pub call_model_icon: String,
    /// Provider short-hash ID.
    pub provider_id: String,
    /// Provider slug.
    #[serde(default)]
    pub provider_slug: String,
    /// Provider display name.
    pub provider_name: String,
    /// Provider `LobeHub` icon slug.
    pub provider_icon: String,
    /// Upstream model short-hash ID.
    pub model_id: String,
    /// Upstream model slug.
    #[serde(default)]
    pub model_slug: String,
    /// Upstream model display name.
    pub model_name: String,
    /// Model `LobeHub` icon slug.
    pub model_icon: String,
    /// Matched route rule short-hash ID (when routed).
    pub route_rule_id: Option<String>,
    /// Matched route rule display name.
    #[serde(default)]
    pub route_rule_name: Option<String>,
    /// Matched rule icon (including archived rules).
    #[serde(default)]
    pub route_rule_icon: Option<String>,
    /// Missing or deleted rules have no editor destination.
    #[serde(default)]
    pub route_rule_unavailable: bool,
    /// Attempt index (1 = primary, >1 = fallback).
    pub attempt_index: i16,
    /// Whether this request has a recorded retry, independent of the current filters.
    #[serde(default)]
    pub has_retries: bool,
    /// HTTP status code.
    pub status_code: i32,
    /// Upstream HTTP status, when response headers were received.
    #[serde(default)]
    pub upstream_status_code: Option<i32>,
    /// Downstream HTTP status, when known.
    #[serde(default)]
    pub downstream_status_code: Option<i32>,
    /// Upstream attempt outcome, if recorded.
    pub upstream_outcome: Option<String>,
    /// Downstream delivery outcome, if recorded.
    pub downstream_outcome: Option<String>,
    /// Source of the token counters.
    pub token_source: String,
    /// Cache-hit percentage when the input and reported cache counters are reliable.
    pub cache_hit_rate: Option<f64>,
    /// Canonical model type (`chat`, `rerank`, `embedding`, `decision`, `image`).
    #[serde(default = "default_chat_model_type")]
    pub model_type: String,
    /// Optional human-readable route selection reason.
    #[serde(default)]
    pub route_reason: Option<String>,
    /// Streaming request flag.
    pub is_stream: bool,
    /// Input tokens.
    pub input_tokens: i64,
    /// Output tokens.
    pub output_tokens: i64,
    /// Cache read tokens.
    pub cache_read_tokens: i64,
    /// Cache creation tokens.
    pub cache_creation_tokens: i64,
    /// Reasoning tokens.
    pub reasoning_tokens: i64,
    /// Total tokens.
    pub total_tokens: i64,
    /// Extra non-standard token counters.
    pub extra_tokens: BTreeMap<String, i64>,
    /// TTFT in milliseconds.
    pub ttft_ms: f64,
    /// Whether a first token was observed; null on historical rows.
    #[serde(default)]
    pub first_token_observed: Option<bool>,
    /// Total duration in milliseconds.
    pub total_duration_ms: f64,
    /// Net decode tokens per second.
    pub decode_tps: f64,
    /// End-to-end tokens per second.
    pub e2e_tps: f64,
    /// Recorded billing currency code, if available.
    pub billing_currency: Option<String>,
    /// Recorded billing amount string in `billing_currency`.
    pub billing_amount: Option<String>,
    /// Reference-converted billing amount string in `display_currency`.
    pub billing_converted_amount: Option<String>,
    /// Recorded billing status (`priced`, `unpriced`, `script_error`, `estimated`, etc.).
    pub billing_status: Option<String>,
}

/// Paginated response returned by `GET /api/v1/stats/recent-requests`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentRequestsResponse {
    /// Request log rows on the current page.
    pub items: Vec<RecentRequestItem>,
    /// Current one-based page number.
    pub page: u32,
    /// Active page size.
    pub page_size: u32,
    /// Total matching rows across all pages.
    pub total: i64,
    /// Total page count (at least `1`).
    pub total_pages: u32,
    /// Whether another page follows `page`.
    pub has_next: bool,
    /// Configured display currency for reference conversion.
    pub display_currency: Option<String>,
    /// Available project filter options from the active catalog.
    pub projects: Vec<FilterEntityItem>,
    /// Available provider filter options from the active catalog.
    pub providers: Vec<FilterEntityItem>,
    /// Available model filter options from the active catalog.
    pub models: Vec<FilterEntityItem>,
}
