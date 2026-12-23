//! Traffic, performance, routing, error, cost, and runtime monitoring query services.

use axum::http::StatusCode;
use chrono::{DateTime, Duration, Utc};
use serde::Deserialize;
use serde_json::Value;

use crate::models::{
    CostComponentTotals, CostMonitoringResponse, CostSummary, ErrorBucket,
    ErrorsMonitoringResponse, ErrorsSummary, PerformanceMonitoringResponse, PerformanceSummary,
    RoutingMonitoringResponse, RoutingSummary, ScriptsMonitoringResponse, ScriptsSummary,
    StreamSplit, TrafficMonitoringResponse, TrafficSummaryTotals,
};
use crate::monitoring_db::{self, MonitoringFilter, ScriptRuntimeExtras};
use crate::service::api_error::ApiError;
use crate::state::AppState;

use super::common::{
    cached_stats_value, clean_opt, db_api_error, monitoring_cache_ttl, parse_log_time,
    parse_model_type_filter, to_api_value,
};

/// Maximum supported custom monitoring query span in days.
const MAX_CUSTOM_RANGE_DAYS: i64 = 366;

/// Query parameters for `/api/v1/stats/monitoring/*`.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct MonitoringQuery {
    /// Time range (`1h`, `6h`, `24h`, `7d`, `30d`, `90d`).
    #[serde(default)]
    pub range: Option<String>,
    /// Bucket granularity (`auto`, `minute`, `hour`, `day`).
    #[serde(default)]
    pub granularity: Option<String>,
    /// Optional inclusive custom start boundary (RFC 3339).
    #[serde(default, alias = "startTime")]
    pub start_time: Option<String>,
    /// Optional exclusive custom end boundary (RFC 3339).
    #[serde(default, alias = "endTime")]
    pub end_time: Option<String>,
    /// Optional project filter.
    #[serde(default, alias = "projectId")]
    pub project_id: Option<String>,
    /// Optional provider filter.
    #[serde(default, alias = "providerId")]
    pub provider_id: Option<String>,
    /// Optional model filter.
    #[serde(default, alias = "modelId")]
    pub model_id: Option<String>,
    /// Optional model type filter (`all`, `chat`, `rerank`, `embedding`, `decision`, `image`).
    #[serde(default, alias = "modelType")]
    pub model_type: Option<String>,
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
    let st = filter
        .start_time
        .map_or_else(String::new, |dt| dt.to_rfc3339());
    let et = filter
        .end_time
        .map_or_else(String::new, |dt| dt.to_rfc3339());
    format!(
        "mon:{kind}:{}:{}:{st}:{et}:{}:{}:{}:{}:{}:{timezone}:{extra}",
        filter.range,
        filter.granularity,
        filter.project_id.unwrap_or(""),
        filter.provider_id.unwrap_or(""),
        filter.model_id.unwrap_or(""),
        filter.model_type.unwrap_or(""),
        filter.stream_mode.unwrap_or("")
    )
}

/// Computes effective Redis TTL, caching closed historical windows longer.
fn effective_monitoring_ttl(filter: &MonitoringFilter<'_>) -> u64 {
    if filter.end_time.is_some_and(|end| end <= Utc::now()) {
        120
    } else {
        monitoring_cache_ttl(filter.range)
    }
}

/// Validates and normalizes `MonitoringQuery` into a `MonitoringFilter`.
fn parse_monitoring_filter(query: &MonitoringQuery) -> Result<MonitoringFilter<'_>, ApiError> {
    let start_time = parse_log_time(query.start_time.as_deref(), "start_time")?;
    let end_time = parse_log_time(query.end_time.as_deref(), "end_time")?;
    if let (Some(st), Some(et)) = (start_time, end_time) {
        if st >= et {
            return Err(ApiError::with_message(
                StatusCode::BAD_REQUEST,
                "invalid_query",
                "start_time must be strictly earlier than end_time",
            ));
        }
        if et - st > Duration::days(MAX_CUSTOM_RANGE_DAYS) {
            return Err(ApiError::with_message(
                StatusCode::BAD_REQUEST,
                "invalid_query",
                format!("custom time range cannot exceed {MAX_CUSTOM_RANGE_DAYS} days"),
            ));
        }
    }
    let model_type = parse_model_type_filter(query.model_type.as_deref())?;
    Ok(MonitoringFilter {
        range: clean_opt(query.range.as_deref()).unwrap_or("24h"),
        granularity: clean_opt(query.granularity.as_deref()).unwrap_or("auto"),
        start_time,
        end_time,
        project_id: clean_opt(query.project_id.as_deref()),
        provider_id: clean_opt(query.provider_id.as_deref()),
        model_id: clean_opt(query.model_id.as_deref()),
        model_type,
        stream_mode: clean_opt(query.stream_mode.as_deref()),
    })
}

/// Computes `/api/v1/stats/monitoring/traffic` payload for HTTP and WebSocket channels.
pub(crate) async fn query_monitoring_traffic_value(
    state: &AppState,
    query: &MonitoringQuery,
    bypass_cache: bool,
) -> Result<Value, ApiError> {
    let catalog = state.catalog.load();
    let filter = parse_monitoring_filter(query)?;
    let Some(pool) = &state.db_pool else {
        return to_api_value(TrafficMonitoringResponse {
            meta: monitoring_db::build_meta(&catalog, &state.config.ui, &filter),
            totals: TrafficSummaryTotals::default(),
            buckets: Vec::new(),
            distribution_by_model: Vec::new(),
            distribution_by_project: Vec::new(),
            distribution_by_provider: Vec::new(),
            distribution_by_call_model: Vec::new(),
        });
    };
    let cache_key = monitoring_cache_key("traffic", &filter, &state.config.ui.timezone, "");
    let ttl = effective_monitoring_ttl(&filter);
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
    let filter = parse_monitoring_filter(query)?;
    let Some(pool) = &state.db_pool else {
        return to_api_value(PerformanceMonitoringResponse {
            meta: monitoring_db::build_meta(&catalog, &state.config.ui, &filter),
            summary: PerformanceSummary::default(),
            buckets: Vec::new(),
            model_quadrant: Vec::new(),
            ttft_histogram: Vec::new(),
            provider_benchmarks: Vec::new(),
            stream_comparison: Vec::new(),
        });
    };
    let cache_key = monitoring_cache_key("performance", &filter, &state.config.ui.timezone, "");
    let ttl = effective_monitoring_ttl(&filter);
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
    let filter = parse_monitoring_filter(query)?;
    let Some(pool) = &state.db_pool else {
        return to_api_value(RoutingMonitoringResponse {
            meta: monitoring_db::build_meta(&catalog, &state.config.ui, &filter),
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
    let ttl = effective_monitoring_ttl(&filter);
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
    let filter = parse_monitoring_filter(query)?;
    let Some(pool) = &state.db_pool else {
        return to_api_value(ErrorsMonitoringResponse {
            meta: monitoring_db::build_meta(&catalog, &state.config.ui, &filter),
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
    let ttl = effective_monitoring_ttl(&filter);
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
    let filter = parse_monitoring_filter(query)?;
    let Some(pool) = &state.db_pool else {
        return to_api_value(CostMonitoringResponse {
            meta: monitoring_db::build_meta(&catalog, &state.config.ui, &filter),
            currency: state.config.billing.display_currency.clone(),
            fx_complete: true,
            fx_missing: Vec::new(),
            summary: CostSummary {
                total_amount: Some(0.0),
                cost_per_1m_tokens: Some(0.0),
                avg_cost_per_request: Some(0.0),
                ..CostSummary::default()
            },
            component_totals: Some(CostComponentTotals::default()),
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
    let ttl = effective_monitoring_ttl(&filter);
    let result = cached_stats_value(state, &cache_key, ttl, bypass_cache, || {
        monitoring_db::query_cost_monitoring(
            pool,
            &catalog,
            &state.config.ui,
            &state.config.billing,
            &filter,
        )
    })
    .await?;
    if result.get("fxComplete").and_then(Value::as_bool) == Some(false) {
        let today = chrono::Utc::now().date_naive();
        let start = filter
            .start_time
            .map_or(today - chrono::Duration::days(90), |date| date.date_naive());
        let end = filter
            .end_time
            .map_or(today, |date| date.date_naive())
            .min(today);
        if end >= start && (end - start).num_days() <= 370 {
            crate::billing::fx_history::backfill(
                state,
                start,
                end,
                state
                    .config
                    .billing
                    .display_currency
                    .iter()
                    .cloned()
                    .collect(),
            );
        }
    }
    Ok(result)
}

/// Computes `/api/v1/stats/monitoring/scripts` payload for HTTP and WebSocket channels.
pub(crate) async fn query_monitoring_scripts_value(
    state: &AppState,
    query: &MonitoringQuery,
    bypass_cache: bool,
) -> Result<Value, ApiError> {
    let catalog = state.catalog.load();
    let filter = parse_monitoring_filter(query)?;
    let runtime_stats = state.engine.runtime_stats();
    let extras = ScriptRuntimeExtras {
        http_calls: runtime_stats.http_calls,
        http_cache_hits: runtime_stats.http_cache_hits,
        http_ssrf_blocked: runtime_stats.http_ssrf_blocked,
        http_errors: runtime_stats.http_errors,
        admission_rejected: runtime_stats.admission_rejected,
    };
    let Some(pool) = &state.db_pool else {
        return to_api_value(ScriptsMonitoringResponse {
            meta: monitoring_db::build_meta(&catalog, &state.config.ui, &filter),
            summary: ScriptsSummary {
                http_calls: extras.http_calls,
                http_cache_hits: extras.http_cache_hits,
                http_ssrf_blocked: extras.http_ssrf_blocked,
                http_errors: extras.http_errors,
                admission_rejected: extras.admission_rejected,
                ..ScriptsSummary::default()
            },
            hook_series_keys: Vec::new(),
            buckets: Vec::new(),
            by_hook: Vec::new(),
            by_owner_type: Vec::new(),
            decisions: Vec::new(),
            error_categories: Vec::new(),
            duration_histogram: Vec::new(),
            top_scripts: Vec::new(),
            slowest_scripts: Vec::new(),
        });
    };
    let cache_key = monitoring_cache_key("scripts", &filter, &state.config.ui.timezone, "");
    let ttl = effective_monitoring_ttl(&filter);
    cached_stats_value(state, &cache_key, ttl, bypass_cache, || {
        monitoring_db::query_scripts_monitoring(pool, &catalog, &state.config.ui, &filter, extras)
    })
    .await
}

/// Query parameters for `/api/v1/stats/monitoring/runtime`.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct RuntimeMonitoringQuery {
    /// Legacy runtime window (`5m`, `15m`, `1h`, `6h`, `24h`).
    #[serde(default)]
    pub window: Option<String>,
    /// Unified time range (`1h`, `6h`, `24h`, `7d`, `30d`, `90d`).
    #[serde(default)]
    pub range: Option<String>,
    /// Bucket granularity (`auto`, `minute`, `hour`, `day`).
    #[serde(default)]
    pub granularity: Option<String>,
    /// Optional inclusive custom start boundary (RFC 3339).
    #[serde(default, alias = "startTime")]
    pub start_time: Option<String>,
    /// Optional exclusive custom end boundary (RFC 3339).
    #[serde(default, alias = "endTime")]
    pub end_time: Option<String>,
}

/// Normalized runtime query window and optional time bounds.
pub(crate) struct RuntimeBounds<'a> {
    /// Requested preset range or legacy runtime window.
    pub range_or_window: Option<&'a str>,
    /// Inclusive start timestamp.
    pub start_time: Option<DateTime<Utc>>,
    /// Exclusive end timestamp.
    pub end_time: Option<DateTime<Utc>>,
}

/// Returns `true` for legacy fine-grained 5s subscription windows (`5m`, `15m`).
pub(crate) fn is_legacy_runtime_window(query: &RuntimeMonitoringQuery) -> bool {
    clean_opt(query.range.as_deref()).is_none()
        && clean_opt(query.start_time.as_deref()).is_none()
        && clean_opt(query.end_time.as_deref()).is_none()
        && matches!(clean_opt(query.window.as_deref()), Some("5m" | "15m"))
}

/// Parses and validates `RuntimeMonitoringQuery` boundaries.
pub(crate) fn parse_runtime_bounds(
    query: &RuntimeMonitoringQuery,
) -> Result<RuntimeBounds<'_>, ApiError> {
    let start_time = parse_log_time(query.start_time.as_deref(), "start_time")?;
    let end_time = parse_log_time(query.end_time.as_deref(), "end_time")?;
    if let (Some(st), Some(et)) = (start_time, end_time) {
        if st >= et {
            return Err(ApiError::with_message(
                StatusCode::BAD_REQUEST,
                "invalid_query",
                "start_time must be strictly earlier than end_time",
            ));
        }
        if et - st > Duration::days(MAX_CUSTOM_RANGE_DAYS) {
            return Err(ApiError::with_message(
                StatusCode::BAD_REQUEST,
                "invalid_query",
                format!("custom time range cannot exceed {MAX_CUSTOM_RANGE_DAYS} days"),
            ));
        }
    }
    let range_or_window =
        clean_opt(query.range.as_deref()).or_else(|| clean_opt(query.window.as_deref()));
    Ok(RuntimeBounds {
        range_or_window,
        start_time,
        end_time,
    })
}

/// Computes the full `RuntimeMonitoringResponse` for unified DB-backed or legacy fine windows.
pub(crate) async fn compute_monitoring_runtime(
    state: &AppState,
    query: &RuntimeMonitoringQuery,
) -> Result<crate::runtime_metrics::RuntimeMonitoringResponse, ApiError> {
    let bounds = parse_runtime_bounds(query)?;
    if is_legacy_runtime_window(query) {
        return Ok(state.runtime.build_response_for_query(
            state,
            bounds.range_or_window,
            bounds.start_time,
            bounds.end_time,
        ));
    }
    let filter = MonitoringFilter {
        range: bounds.range_or_window.unwrap_or("24h"),
        granularity: clean_opt(query.granularity.as_deref()).unwrap_or("auto"),
        start_time: bounds.start_time,
        end_time: bounds.end_time,
        project_id: None,
        provider_id: None,
        model_id: None,
        model_type: None,
        stream_mode: None,
    };
    if let Some(pool) = &state.db_pool {
        monitoring_db::query_runtime_monitoring(pool, &state.config.ui, state, &filter)
            .await
            .map_err(|err| db_api_error(&err))
    } else {
        Ok(monitoring_db::query_runtime_monitoring_fallback(
            &state.config.ui,
            state,
            &filter,
        ))
    }
}

/// Computes `/api/v1/stats/monitoring/runtime` payload for HTTP and WebSocket channels.
pub(crate) async fn query_monitoring_runtime_value(
    state: &AppState,
    query: &RuntimeMonitoringQuery,
) -> Result<Value, ApiError> {
    let resp = compute_monitoring_runtime(state, query).await?;
    to_api_value(resp)
}

/// Computes live PostgreSQL, Redis, catalog sync, and persistence-queue storage telemetry.
pub(crate) async fn query_monitoring_storage_value(state: &AppState) -> Result<Value, ApiError> {
    let resp = monitoring_db::query_storage_monitoring(state.db_pool.as_ref(), state)
        .await
        .map_err(|err| db_api_error(&err))?;
    to_api_value(resp)
}
