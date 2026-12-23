//! Model leaderboard query service.

use serde::Deserialize;
use serde_json::{Value, json};

use crate::db;
use crate::service::api_error::ApiError;
use crate::state::AppState;

use super::common::{cached_stats_value, clean_opt, parse_model_type_filter};

/// Query parameters for `/api/v1/stats/leaderboard`.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct LeaderboardQuery {
    /// Optional project filter.
    #[serde(default, alias = "projectId")]
    pub project_id: Option<String>,
    /// Optional provider filter.
    #[serde(default, alias = "providerId")]
    pub provider_id: Option<String>,
    /// Optional model type filter (`all`, `chat`, `rerank`, `embedding`, `decision`, `image`).
    #[serde(default, alias = "modelType")]
    pub model_type: Option<String>,
    /// Time window in days (`None` or `0` = all time).
    #[serde(default)]
    pub days: Option<u32>,
    /// Sort column (`avg_decode_tps`, `p50_decode_tps`, `p90_decode_tps`, `avg_ttft_ms`, `avg_total_duration_ms`).
    #[serde(default)]
    pub sort: Option<String>,
}

/// Computes `/api/v1/stats/leaderboard` payload for HTTP and WebSocket channels.
pub(crate) async fn query_leaderboard_value(
    state: &AppState,
    query: &LeaderboardQuery,
    bypass_cache: bool,
) -> Result<Value, ApiError> {
    let model_type = parse_model_type_filter(query.model_type.as_deref())?;
    let Some(pool) = &state.db_pool else {
        return Ok(json!([]));
    };
    let catalog = state.catalog.load();
    let days = query.days.filter(|&d| d > 0);
    let sort = query.sort.as_deref().unwrap_or("p50_decode_tps");
    let project_id = clean_opt(query.project_id.as_deref());
    let provider_id = clean_opt(query.provider_id.as_deref());
    let cache_key = format!(
        "leaderboard:{}:{}:{}:{}:{}:{}",
        days.unwrap_or(0),
        sort,
        project_id.unwrap_or(""),
        provider_id.unwrap_or(""),
        model_type.unwrap_or(""),
        state.config.ui.leaderboard_min_requests
    );

    cached_stats_value(state, &cache_key, 30, bypass_cache, || {
        db::query_leaderboard(
            pool,
            &catalog,
            project_id,
            provider_id,
            model_type,
            days,
            sort,
            state.config.ui.leaderboard_min_requests,
        )
    })
    .await
}
