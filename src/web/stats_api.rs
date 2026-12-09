//! Read-only telemetry HTTP API endpoints (`/api/v1/stats/...`).

use axum::Json;
use axum::Router;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde::Serialize;
use serde_json::{Value, json};
use tracing::warn;

use crate::db;
use crate::models::{
    CostComponentTotals, CostMonitoringResponse, CostSummary, ErrorBucket,
    ErrorsMonitoringResponse, ErrorsSummary, FilterEntityItem, OverviewResponse, OverviewSummary,
    PerformanceMonitoringResponse, PerformanceSummary, RecentRequestsResponse,
    RoutingMonitoringResponse, RoutingSummary, StreamSplit, TrafficMonitoringResponse,
    TrafficSummaryTotals,
};
use crate::monitoring_db::{self, MonitoringFilter};
use crate::state::AppState;
use crate::web::api_error::ApiError;

/// Registers read-only telemetry API routes.
pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/stats/overview", get(overview_handler))
        .route("/api/v1/stats/leaderboard", get(leaderboard_handler))
        .route("/api/v1/stats/daily-models", get(daily_models_handler))
        .route(
            "/api/v1/stats/recent-requests",
            get(recent_requests_handler),
        )
        .route(
            "/api/v1/stats/monitoring/traffic",
            get(monitoring_traffic_handler),
        )
        .route(
            "/api/v1/stats/monitoring/performance",
            get(monitoring_performance_handler),
        )
        .route(
            "/api/v1/stats/monitoring/routing",
            get(monitoring_routing_handler),
        )
        .route(
            "/api/v1/stats/monitoring/errors",
            get(monitoring_errors_handler),
        )
        .route(
            "/api/v1/stats/monitoring/cost",
            get(monitoring_cost_handler),
        )
        .route(
            "/api/v1/stats/monitoring/runtime",
            get(monitoring_runtime_handler),
        )
}

/// Query parameters for `/api/v1/stats/overview`.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct OverviewQuery {
    /// Optional project filter.
    #[serde(default, alias = "projectId")]
    pub project_id: Option<String>,
    /// Optional provider filter.
    #[serde(default, alias = "providerId")]
    pub provider_id: Option<String>,
    /// Number of calendar days to include (default 365 for 53-week wall).
    #[serde(default)]
    pub days: Option<u32>,
}

/// Query parameters for `/api/v1/stats/leaderboard`.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct LeaderboardQuery {
    /// Optional project filter.
    #[serde(default, alias = "projectId")]
    pub project_id: Option<String>,
    /// Optional provider filter.
    #[serde(default, alias = "providerId")]
    pub provider_id: Option<String>,
    /// Time window in days (`None` or `0` = all time).
    #[serde(default)]
    pub days: Option<u32>,
    /// Sort column (`avg_decode_tps`, `p50_decode_tps`, `p90_decode_tps`, `avg_ttft_ms`).
    #[serde(default)]
    pub sort: Option<String>,
}

/// Query parameters for `/api/v1/stats/daily-models`.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct DailyModelsQuery {
    /// Optional project filter.
    #[serde(default, alias = "projectId")]
    pub project_id: Option<String>,
    /// Optional provider filter.
    #[serde(default, alias = "providerId")]
    pub provider_id: Option<String>,
    /// Number of days to return (7, 14, 30, 90).
    #[serde(default)]
    pub days: Option<u32>,
}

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

/// Normalizes empty strings to `None`.
fn clean_opt(val: Option<&str>) -> Option<&str> {
    val.map(str::trim).filter(|s| !s.is_empty())
}

/// Parses a user-supplied log boundary without assuming a server timezone.
fn parse_log_time(raw: Option<&str>, field: &str) -> Result<Option<DateTime<Utc>>, ApiError> {
    let Some(value) = clean_opt(raw) else {
        return Ok(None);
    };
    DateTime::parse_from_rfc3339(value)
        .map(|date| Some(date.with_timezone(&Utc)))
        .map_err(|_| {
            ApiError::with_message(
                StatusCode::BAD_REQUEST,
                "invalid_query",
                format!("{field} must be an RFC 3339 timestamp"),
            )
        })
}

/// Computes a short-TTL cache duration in seconds based on monitoring range.
fn monitoring_cache_ttl(range: &str) -> u64 {
    match range {
        "1h" => 10,
        "6h" | "24h" => 30,
        _ => 60,
    }
}

/// Reads a cached JSON response from Redis when enabled (unless `bypass_cache`),
/// or computes, caches, and returns it as `serde_json::Value`.
async fn cached_stats_value<T, F, Fut>(
    state: &AppState,
    subkey: &str,
    ttl_secs: u64,
    bypass_cache: bool,
    compute: F,
) -> Result<Value, ApiError>
where
    T: Serialize,
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = anyhow::Result<T>>,
{
    let cache_key = state
        .redis
        .as_ref()
        .map(|r| r.key(&format!("sys:stats:{subkey}")));
    if !bypass_cache && let (Some(redis), Some(key)) = (&state.redis, &cache_key) {
        match redis.get_json::<Value>(key).await {
            Ok(Some(cached)) => return Ok(cached),
            Ok(None) => {}
            Err(err) => warn!(error = %err, "Redis stats cache read failed; querying PostgreSQL"),
        }
    }

    match compute().await {
        Ok(resp) => {
            let val = serde_json::to_value(&resp).map_err(|err| {
                ApiError::with_message(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "serialization_error",
                    err.to_string(),
                )
            })?;
            if let (Some(redis), Some(key)) = (&state.redis, &cache_key)
                && let Err(err) = redis.set_json_ex(key, &val, ttl_secs).await
            {
                warn!(error = %err, "Redis stats cache write failed");
            }
            Ok(val)
        }
        Err(err) => Err(db_api_error(&err)),
    }
}

/// Converts a `Result<Value, ApiError>` into an Axum HTTP response.
fn value_or_error_response(res: Result<Value, ApiError>) -> Response {
    match res {
        Ok(val) => Json(val).into_response(),
        Err(err) => err.into_response(),
    }
}

/// Computes `/api/v1/stats/overview` payload for HTTP and WebSocket channels.
pub(crate) async fn query_overview_value(
    state: &AppState,
    query: &OverviewQuery,
    bypass_cache: bool,
) -> Result<Value, ApiError> {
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
        "overview:{}:{}:{}:{}",
        days,
        project_id.unwrap_or(""),
        provider_id.unwrap_or(""),
        state.config.ui.timezone
    );
    cached_stats_value(state, &cache_key, 30, bypass_cache, || {
        db::query_overview(
            pool,
            &catalog,
            &state.config.ui,
            project_id,
            provider_id,
            days,
        )
    })
    .await
}

/// `GET /api/v1/stats/overview` handler.
async fn overview_handler(
    State(state): State<AppState>,
    Query(query): Query<OverviewQuery>,
) -> Response {
    value_or_error_response(query_overview_value(&state, &query, false).await)
}

/// Computes `/api/v1/stats/leaderboard` payload for HTTP and WebSocket channels.
pub(crate) async fn query_leaderboard_value(
    state: &AppState,
    query: &LeaderboardQuery,
    bypass_cache: bool,
) -> Result<Value, ApiError> {
    let Some(pool) = &state.db_pool else {
        return Ok(json!([]));
    };
    let catalog = state.catalog.load();
    let days = query.days.filter(|&d| d > 0);
    let sort = query.sort.as_deref().unwrap_or("p50_decode_tps");
    let project_id = clean_opt(query.project_id.as_deref());
    let provider_id = clean_opt(query.provider_id.as_deref());
    let cache_key = format!(
        "leaderboard:{}:{}:{}:{}:{}",
        days.unwrap_or(0),
        sort,
        project_id.unwrap_or(""),
        provider_id.unwrap_or(""),
        state.config.ui.leaderboard_min_requests
    );

    cached_stats_value(state, &cache_key, 30, bypass_cache, || {
        db::query_leaderboard(
            pool,
            &catalog,
            project_id,
            provider_id,
            days,
            sort,
            state.config.ui.leaderboard_min_requests,
        )
    })
    .await
}

/// `GET /api/v1/stats/leaderboard` handler.
async fn leaderboard_handler(
    State(state): State<AppState>,
    Query(query): Query<LeaderboardQuery>,
) -> Response {
    value_or_error_response(query_leaderboard_value(&state, &query, false).await)
}

/// Computes `/api/v1/stats/daily-models` payload for HTTP and WebSocket channels.
pub(crate) async fn query_daily_models_value(
    state: &AppState,
    query: &DailyModelsQuery,
    bypass_cache: bool,
) -> Result<Value, ApiError> {
    let Some(pool) = &state.db_pool else {
        return Ok(json!([]));
    };
    let days = query.days.unwrap_or(state.config.ui.default_days_range);
    let project_id = clean_opt(query.project_id.as_deref());
    let provider_id = clean_opt(query.provider_id.as_deref());
    let cache_key = format!(
        "daily_models:{}:{}:{}:{}",
        days,
        project_id.unwrap_or(""),
        provider_id.unwrap_or(""),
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
            days,
        )
    })
    .await
}

/// `GET /api/v1/stats/daily-models` handler.
async fn daily_models_handler(
    State(state): State<AppState>,
    Query(query): Query<DailyModelsQuery>,
) -> Response {
    value_or_error_response(query_daily_models_value(&state, &query, false).await)
}

/// Computes `/api/v1/stats/recent-requests` payload for HTTP and WebSocket channels.
pub(crate) async fn query_recent_requests_value(
    state: &AppState,
    query: &RecentRequestsQuery,
) -> Result<Value, ApiError> {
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
        clean_opt(query.project_id.as_deref()),
        clean_opt(query.provider_id.as_deref()),
        clean_opt(query.model_id.as_deref()),
        clean_opt(query.status.as_deref()),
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

/// `GET /api/v1/stats/recent-requests` handler.
async fn recent_requests_handler(
    State(state): State<AppState>,
    Query(query): Query<RecentRequestsQuery>,
) -> Response {
    value_or_error_response(query_recent_requests_value(&state, &query).await)
}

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

/// `GET /api/v1/stats/monitoring/traffic` handler.
async fn monitoring_traffic_handler(
    State(state): State<AppState>,
    Query(query): Query<MonitoringQuery>,
) -> Response {
    value_or_error_response(query_monitoring_traffic_value(&state, &query, false).await)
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

/// `GET /api/v1/stats/monitoring/performance` handler.
async fn monitoring_performance_handler(
    State(state): State<AppState>,
    Query(query): Query<MonitoringQuery>,
) -> Response {
    value_or_error_response(query_monitoring_performance_value(&state, &query, false).await)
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

/// `GET /api/v1/stats/monitoring/routing` handler.
async fn monitoring_routing_handler(
    State(state): State<AppState>,
    Query(query): Query<MonitoringQuery>,
) -> Response {
    value_or_error_response(query_monitoring_routing_value(&state, &query, false).await)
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

/// `GET /api/v1/stats/monitoring/errors` handler.
async fn monitoring_errors_handler(
    State(state): State<AppState>,
    Query(query): Query<MonitoringQuery>,
) -> Response {
    value_or_error_response(query_monitoring_errors_value(&state, &query, false).await)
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

/// `GET /api/v1/stats/monitoring/cost` handler.
async fn monitoring_cost_handler(
    State(state): State<AppState>,
    Query(query): Query<MonitoringQuery>,
) -> Response {
    value_or_error_response(query_monitoring_cost_value(&state, &query, false).await)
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

/// `GET /api/v1/stats/monitoring/runtime` handler.
async fn monitoring_runtime_handler(
    State(state): State<AppState>,
    Query(query): Query<RuntimeMonitoringQuery>,
) -> Response {
    value_or_error_response(query_monitoring_runtime_value(&state, &query))
}

/// Serializes any response DTO into `serde_json::Value`.
fn to_api_value<T: Serialize>(resp: T) -> Result<Value, ApiError> {
    serde_json::to_value(resp).map_err(|err| {
        ApiError::with_message(
            StatusCode::INTERNAL_SERVER_ERROR,
            "serialization_error",
            err.to_string(),
        )
    })
}

/// Formats a database query error as an `ApiError` (HTTP 500).
fn db_api_error(err: &anyhow::Error) -> ApiError {
    ApiError::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        format!("database query error: {err}"),
    )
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
