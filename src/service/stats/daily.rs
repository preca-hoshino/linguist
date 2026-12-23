//! Daily model statistics query service.

use serde::Deserialize;
use serde_json::{Value, json};

use crate::db;
use crate::service::api_error::ApiError;
use crate::state::AppState;

use super::common::{cached_stats_value, clean_opt, parse_model_type_filter};

/// Query parameters for `/api/v1/stats/daily-models`.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct DailyModelsQuery {
    /// Optional project filter.
    #[serde(default, alias = "projectId")]
    pub project_id: Option<String>,
    /// Optional provider filter.
    #[serde(default, alias = "providerId")]
    pub provider_id: Option<String>,
    /// Optional model type filter (`all`, `chat`, `rerank`, `embedding`, `decision`, `image`).
    #[serde(default, alias = "modelType")]
    pub model_type: Option<String>,
    /// Number of days to return (7, 14, 30, 90).
    #[serde(default)]
    pub days: Option<u32>,
}

/// Computes `/api/v1/stats/daily-models` payload for HTTP and WebSocket channels.
pub(crate) async fn query_daily_models_value(
    state: &AppState,
    query: &DailyModelsQuery,
    bypass_cache: bool,
) -> Result<Value, ApiError> {
    let model_type = parse_model_type_filter(query.model_type.as_deref())?;
    let Some(pool) = &state.db_pool else {
        return Ok(json!([]));
    };
    let days = query.days.unwrap_or(state.config.ui.default_days_range);
    let project_id = clean_opt(query.project_id.as_deref());
    let provider_id = clean_opt(query.provider_id.as_deref());
    let cache_key = format!(
        "daily_models:{}:{}:{}:{}:{}",
        days,
        project_id.unwrap_or(""),
        provider_id.unwrap_or(""),
        model_type.unwrap_or(""),
        state.config.ui.timezone
    );

    let catalog = state.catalog.load();
    cached_stats_value(state, &cache_key, 30, bypass_cache, || {
        db::query_daily_models(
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
