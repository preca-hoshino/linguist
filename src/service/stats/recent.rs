//! Recent request log query service.

use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::Value;
#[cfg(test)]
use serde_json::json;

use crate::db;
use crate::models::RecentRequestsResponse;
use crate::service::api_error::ApiError;
use crate::state::AppState;

use super::common::{
    clean_opt, db_api_error, parse_log_time, parse_model_type_filter, to_api_value,
};

/// Query parameters for `/api/v1/stats/recent-requests`.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct RecentRequestsQuery {
    /// Optional project filter.
    #[serde(default, alias = "projectId")]
    pub project_id: Option<String>,
    /// Optional provider filter.
    #[serde(default, alias = "providerId")]
    pub provider_id: Option<String>,
    /// Optional model filter.
    #[serde(default, alias = "modelId")]
    pub model_id: Option<String>,
    /// Optional status filter (`all`, `success`, `error`).
    #[serde(default)]
    pub status: Option<String>,
    /// Optional model type filter (`all`, `chat`, `rerank`, `embedding`, `decision`, `image`).
    #[serde(default, alias = "modelType")]
    pub model_type: Option<String>,
    /// Inclusive start timestamp (RFC 3339).
    #[serde(default, alias = "startTime")]
    pub start_time: Option<String>,
    /// Exclusive end timestamp (RFC 3339).
    #[serde(default, alias = "endTime")]
    pub end_time: Option<String>,
    /// One-based page index (default 1).
    #[serde(default)]
    pub page: Option<u32>,
    /// Page size (default 20, max 100).
    #[serde(default, alias = "pageSize")]
    pub page_size: Option<u32>,
    /// Legacy alias for `page_size`.
    #[serde(default)]
    pub limit: Option<u32>,
}

/// Computes `/api/v1/stats/recent-requests` payload for HTTP and WebSocket channels.
pub(crate) async fn query_recent_requests_value(
    state: &AppState,
    query: &RecentRequestsQuery,
) -> Result<Value, ApiError> {
    let model_type = parse_model_type_filter(query.model_type.as_deref())?;
    let start_time = parse_log_time(query.start_time.as_deref(), "start_time")?;
    let end_time = parse_log_time(query.end_time.as_deref(), "end_time")?;
    if matches!((start_time, end_time), (Some(start), Some(end)) if start >= end) {
        return Err(ApiError::with_message(
            StatusCode::BAD_REQUEST,
            "invalid_query",
            "start_time must be before end_time",
        ));
    }
    let catalog = state.catalog.load();
    let page = query.page.unwrap_or(1).max(1);
    let page_size = query.page_size.or(query.limit).unwrap_or(20).clamp(1, 100);
    let display_currency = state.config.billing.display_currency.as_deref();
    let Some(pool) = &state.db_pool else {
        let (projects, providers, models) = db::catalog_filter_options(&catalog);
        return to_api_value(RecentRequestsResponse {
            items: Vec::new(),
            page,
            page_size,
            total: 0,
            total_pages: 1,
            has_next: false,
            display_currency: display_currency.map(str::to_string),
            projects,
            providers,
            models,
        });
    };

    match db::query_recent_requests(
        pool,
        &catalog,
        display_currency,
        db::timezone_offset_secs(&state.config.ui.timezone),
        clean_opt(query.project_id.as_deref()),
        clean_opt(query.provider_id.as_deref()),
        clean_opt(query.model_id.as_deref()),
        clean_opt(query.status.as_deref()),
        model_type,
        start_time,
        end_time,
        page,
        page_size,
    )
    .await
    {
        Ok(resp) => to_api_value(resp),
        Err(err) => Err(db_api_error(&err)),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod log_time_tests {
    use super::*;

    #[test]
    fn parses_optional_rfc3339_log_bounds() {
        assert_eq!(parse_log_time(None, "start_time").unwrap(), None);
        assert_eq!(parse_log_time(Some("  "), "start_time").unwrap(), None);
        let utc = parse_log_time(Some("2026-12-09T08:00:00Z"), "start_time").unwrap();
        let offset = parse_log_time(Some("2026-12-09T16:00:00+08:00"), "start_time").unwrap();
        assert_eq!(utc, offset);
        assert_eq!(
            parse_log_time(Some("2026-12-09"), "start_time")
                .unwrap_err()
                .status,
            StatusCode::BAD_REQUEST
        );
        let query: RecentRequestsQuery = serde_json::from_value(
            json!({"startTime": "2026-12-09T08:00:00Z", "endTime": "2026-12-10T08:00:00Z"}),
        )
        .unwrap();
        assert!(query.start_time.is_some() && query.end_time.is_some());
    }
}
