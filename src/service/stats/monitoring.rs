//! Traffic, performance, routing, error, cost, and runtime monitoring query services.

use serde::Deserialize;
use serde_json::Value;

use crate::models::{
    CostComponentTotals, CostMonitoringResponse, CostSummary, ErrorBucket,
    ErrorsMonitoringResponse, ErrorsSummary, PerformanceMonitoringResponse, PerformanceSummary,
    RoutingMonitoringResponse, RoutingSummary, StreamSplit, TrafficMonitoringResponse,
    TrafficSummaryTotals,
};
use crate::monitoring_db::{self, MonitoringFilter};
use crate::service::api_error::ApiError;
use crate::state::AppState;

use super::common::{cached_stats_value, clean_opt, monitoring_cache_ttl, to_api_value};

/// Query parameters for `/api/v1/stats/monitoring/*`.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct MonitoringQuery {
    /// Time range (`1h`, `6h`, `24h`, `7d`, `30d`, `90d`).
    #[serde(default)]
    pub range: Option<String>,
    /// Bucket granularity (`auto`, `minute`, `hour`, `day`).
    #[serde(default)]
    pub granularity: Option<String>,
    /// Optional project filter.
    #[serde(default, alias = "projectId")]
    pub project_id: Option<String>,
    /// Optional provider filter.
    #[serde(default, alias = "providerId")]
    pub provider_id: Option<String>,
    /// Optional model filter.
    #[serde(default, alias = "modelId")]
    pub model_id: Option<String>,
    /// Optional stream filter (`all`, `stream`, `non_stream`) for performance queries.
    #[serde(default, alias = "streamMode")]
    pub stream_mode: Option<String>,
}

/// Builds a normalized Redis cache subkey for `/api/v1/stats/monitoring/*`.
fn monitoring_cache_key(
    kind: &str,
    filter: &MonitoringFilter<'_>,
    timezone: &str,
    extra: &str,
) -> String {
    format!(
        "mon:{kind}:{}:{}:{}:{}:{}:{}:{timezone}:{extra}",
        filter.range,
        filter.granularity,
        filter.project_id.unwrap_or(""),
        filter.provider_id.unwrap_or(""),
        filter.model_id.unwrap_or(""),
        filter.stream_mode.unwrap_or("")
    )
}

/// Normalizes `MonitoringQuery` into a `MonitoringFilter`.
fn as_monitoring_filter(query: &MonitoringQuery) -> MonitoringFilter<'_> {
    MonitoringFilter {
        range: clean_opt(query.range.as_deref()).unwrap_or("24h"),
        granularity: clean_opt(query.granularity.as_deref()).unwrap_or("auto"),
        project_id: clean_opt(query.project_id.as_deref()),
        provider_id: clean_opt(query.provider_id.as_deref()),
        model_id: clean_opt(query.model_id.as_deref()),
        stream_mode: clean_opt(query.stream_mode.as_deref()),
    }
}

/// Computes `/api/v1/stats/monitoring/traffic` payload for HTTP and WebSocket channels.
pub(crate) async fn query_monitoring_traffic_value(
    state: &AppState,
    query: &MonitoringQuery,
    bypass_cache: bool,
) -> Result<Value, ApiError> {
    let catalog = state.catalog.load();
    let filter = as_monitoring_filter(query);
    let Some(pool) = &state.db_pool else {
        return to_api_value(TrafficMonitoringResponse {
            meta: monitoring_db::build_meta(
                &catalog,
                &state.config.ui,
                filter.range,
                filter.granularity,
            ),
            totals: TrafficSummaryTotals::default(),
            buckets: Vec::new(),
            distribution_by_model: Vec::new(),
            distribution_by_project: Vec::new(),
            distribution_by_provider: Vec::new(),
            distribution_by_call_model: Vec::new(),
        });
    };
    let cache_key = monitoring_cache_key("traffic", &filter, &state.config.ui.timezone, "");
    let ttl = monitoring_cache_ttl(filter.range);
    cached_stats_value(state, &cache_key, ttl, bypass_cache, || {
        monitoring_db::query_traffic_monitoring(pool, &catalog, &state.config.ui, &filter)
    })
    .await
}

/// Computes `/api/v1/stats/monitoring/performance` payload for HTTP and WebSocket channels.
pub(crate) async fn query_monitoring_performance_value(
    state: &AppState,
    query: &MonitoringQuery,
    bypass_cache: bool,
) -> Result<Value, ApiError> {
    let catalog = state.catalog.load();
    let filter = as_monitoring_filter(query);
    let Some(pool) = &state.db_pool else {
        return to_api_value(PerformanceMonitoringResponse {
            meta: monitoring_db::build_meta(
                &catalog,
                &state.config.ui,
                filter.range,
                filter.granularity,
            ),
            summary: PerformanceSummary::default(),
            buckets: Vec::new(),
            model_quadrant: Vec::new(),
            ttft_histogram: Vec::new(),
            provider_benchmarks: Vec::new(),
            stream_comparison: Vec::new(),
        });
    };
    let cache_key = monitoring_cache_key("performance", &filter, &state.config.ui.timezone, "");
    let ttl = monitoring_cache_ttl(filter.range);
    cached_stats_value(state, &cache_key, ttl, bypass_cache, || {
        monitoring_db::query_performance_monitoring(pool, &catalog, &state.config.ui, &filter)
    })
    .await
}

/// Computes `/api/v1/stats/monitoring/routing` payload for HTTP and WebSocket channels.
pub(crate) async fn query_monitoring_routing_value(
    state: &AppState,
    query: &MonitoringQuery,
    bypass_cache: bool,
) -> Result<Value, ApiError> {
    let catalog = state.catalog.load();
    let filter = as_monitoring_filter(query);
    let Some(pool) = &state.db_pool else {
        return to_api_value(RoutingMonitoringResponse {
            meta: monitoring_db::build_meta(
                &catalog,
                &state.config.ui,
                filter.range,
                filter.granularity,
            ),
            summary: RoutingSummary::default(),
            rule_series_keys: Vec::new(),
            buckets: Vec::new(),
            rule_stats: Vec::new(),
            provider_stats: Vec::new(),
            finish_reasons: Vec::new(),
            stream_split: StreamSplit {
                stream_count: 0,
                non_stream_count: 0,
            },
            attempt_distribution: Vec::new(),
            call_model_mappings: Vec::new(),
            token_sources: Vec::new(),
        });
    };
    let cache_key = monitoring_cache_key("routing", &filter, &state.config.ui.timezone, "");
    let ttl = monitoring_cache_ttl(filter.range);
    cached_stats_value(state, &cache_key, ttl, bypass_cache, || {
        monitoring_db::query_routing_monitoring(pool, &catalog, &state.config.ui, &filter)
    })
    .await
}

/// Computes `/api/v1/stats/monitoring/errors` payload for HTTP and WebSocket channels.
pub(crate) async fn query_monitoring_errors_value(
    state: &AppState,
    query: &MonitoringQuery,
    bypass_cache: bool,
) -> Result<Value, ApiError> {
    let catalog = state.catalog.load();
    let filter = as_monitoring_filter(query);
    let Some(pool) = &state.db_pool else {
        return to_api_value(ErrorsMonitoringResponse {
            meta: monitoring_db::build_meta(
                &catalog,
                &state.config.ui,
                filter.range,
                filter.granularity,
            ),
            summary: ErrorsSummary::default(),
            buckets: Vec::<ErrorBucket>::new(),
            error_details: Vec::new(),
            by_provider: Vec::new(),
            by_model: Vec::new(),
            by_project: Vec::new(),
            status_breakdown: Vec::new(),
        });
    };
    let cache_key = monitoring_cache_key("errors", &filter, &state.config.ui.timezone, "");
    let ttl = monitoring_cache_ttl(filter.range);
    cached_stats_value(state, &cache_key, ttl, bypass_cache, || {
        monitoring_db::query_errors_monitoring(pool, &catalog, &state.config.ui, &filter)
    })
    .await
}

/// Computes `/api/v1/stats/monitoring/cost` payload for HTTP and WebSocket channels.
pub(crate) async fn query_monitoring_cost_value(
    state: &AppState,
    query: &MonitoringQuery,
    bypass_cache: bool,
) -> Result<Value, ApiError> {
    let catalog = state.catalog.load();
    let filter = as_monitoring_filter(query);
    let Some(pool) = &state.db_pool else {
        return to_api_value(CostMonitoringResponse {
            meta: monitoring_db::build_meta(
                &catalog,
                &state.config.ui,
                filter.range,
                filter.granularity,
            ),
            currency: state.config.billing.display_currency.clone(),
            summary: CostSummary::default(),
            component_totals: CostComponentTotals::default(),
            series_keys: Vec::new(),
            project_series_keys: Vec::new(),
            buckets: Vec::new(),
            rank_by_project: Vec::new(),
            rank_by_model: Vec::new(),
            rank_by_provider: Vec::new(),
            billing_status_counts: Vec::new(),
            detail_rows: Vec::new(),
        });
    };
    let display = state
        .config
        .billing
        .display_currency
        .as_deref()
        .unwrap_or("");
    let cache_key = monitoring_cache_key("cost", &filter, &state.config.ui.timezone, display);
    let ttl = monitoring_cache_ttl(filter.range);
    cached_stats_value(state, &cache_key, ttl, bypass_cache, || {
        monitoring_db::query_cost_monitoring(
            pool,
            &catalog,
            &state.config.ui,
            &state.config.billing,
            &filter,
        )
    })
    .await
}

/// Query parameters for `/api/v1/stats/monitoring/runtime`.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct RuntimeMonitoringQuery {
    /// Time window (`5m`, `15m`, `1h`, `6h`, `24h`).
    #[serde(default)]
    pub window: Option<String>,
}

/// Computes `/api/v1/stats/monitoring/runtime` payload for HTTP and WebSocket channels.
pub(crate) fn query_monitoring_runtime_value(
    state: &AppState,
    query: &RuntimeMonitoringQuery,
) -> Result<Value, ApiError> {
    let window = clean_opt(query.window.as_deref()).unwrap_or("15m");
    to_api_value(state.runtime.build_response(state, window))
}
