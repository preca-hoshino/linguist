//! Overview statistics query service.

use serde::Deserialize;
use serde_json::Value;

use crate::db;
use crate::models::{FilterEntityItem, OverviewResponse, OverviewSummary};
use crate::service::api_error::ApiError;
use crate::state::AppState;

use super::common::{cached_stats_value, clean_opt, parse_model_type_filter, to_api_value};

/// Query parameters for `/api/v1/stats/overview`.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct OverviewQuery {
    /// Optional project filter.
    #[serde(default, alias = "projectId")]
    pub project_id: Option<String>,
    /// Optional provider filter.
    #[serde(default, alias = "providerId")]
    pub provider_id: Option<String>,
    /// Optional model type filter (`all`, `chat`, `rerank`, `embedding`, `decision`, `image`).
    #[serde(default, alias = "modelType")]
    pub model_type: Option<String>,
    /// Number of calendar days to include (default 365 for 53-week wall).
    #[serde(default)]
    pub days: Option<u32>,
}

/// Computes `/api/v1/stats/overview` payload for HTTP and WebSocket channels.
pub(crate) async fn query_overview_value(
    state: &AppState,
    query: &OverviewQuery,
    bypass_cache: bool,
) -> Result<Value, ApiError> {
    let model_type = parse_model_type_filter(query.model_type.as_deref())?;
    let catalog = state.catalog.load();
    let Some(pool) = &state.db_pool else {
        return to_api_value(OverviewResponse {
            title: state.config.ui.title.clone(),
            timezone: state.config.ui.timezone.clone(),
            projects: catalog
                .projects
                .iter()
                .map(|p| FilterEntityItem {
                    id: p.id.clone(),
                    slug: p.slug.clone(),
                    name: p.name.clone(),
                    icon: p.icon.clone(),
                    is_deleted: false,
                })
                .collect(),
            providers: catalog
                .providers
                .iter()
                .map(|p| FilterEntityItem {
                    id: p.id.clone(),
                    slug: p.slug.clone(),
                    name: p.name.clone(),
                    icon: p.icon.clone(),
                    is_deleted: false,
                })
                .collect(),
            summary: OverviewSummary {
                total_tokens: 0,
                input_tokens: 0,
                output_tokens: 0,
                cache_read_tokens: 0,
                cache_hit_rate: 0.0,
                total_requests: 0,
                today_requests: 0,
                error_requests: 0,
                avg_ttft_ms: None,
                avg_decode_tps: None,
                avg_total_duration_ms: None,
                avg_gateway_overhead_ms: None,
                current_rpm: 0.0,
                current_tpm: 0.0,
                active_streak_days: 0,
                top_model: None,
            },
            days: Vec::new(),
        });
    };

    let days = query.days.unwrap_or(365);
    let project_id = clean_opt(query.project_id.as_deref());
    let provider_id = clean_opt(query.provider_id.as_deref());
    let cache_key = format!(
        "overview:{}:{}:{}:{}:{}",
        days,
        project_id.unwrap_or(""),
        provider_id.unwrap_or(""),
        model_type.unwrap_or(""),
        state.config.ui.timezone
    );
    cached_stats_value(state, &cache_key, 30, bypass_cache, || {
        db::query_overview(
            pool,
            &catalog,
            &state.config.ui,
            project_id,
            provider_id,
            model_type,
            days,
        )
    })
    .await
}
