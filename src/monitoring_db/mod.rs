//! Time-series monitoring aggregation queries.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::str::FromStr;

use anyhow::Result;
use chrono::{DateTime, Duration, FixedOffset, NaiveDateTime, Timelike, Utc};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use sqlx::{PgPool, Row};

use crate::catalog::RuntimeCatalog;
use crate::config::{BillingConfig, UiConfig};
use crate::db::timezone_offset_secs;
use crate::models::{
    CallModelMappingStat, CostBucket, CostComponentTotals, CostDetailRow, CostMonitoringResponse,
    CostRankItem, CostSeriesMeta, CostSummary, CurrencyTotal, ErrorBucket, ErrorDetailRow,
    ErrorEntityStat, ErrorsMonitoringResponse, ErrorsSummary, FilterEntityItem,
    ModelPerformancePoint, MonitoringMeta, NamedCount, PerformanceBucket,
    PerformanceMonitoringResponse, PerformanceSummary, ProviderPerfItem, ProviderRoutingStat,
    RouteRuleStat, RoutingBucket, RoutingMonitoringResponse, RoutingSummary, ScriptBucket,
    ScriptRankItem, ScriptsMonitoringResponse, ScriptsSummary, StreamComparisonItem, StreamSplit,
    TrafficBucket, TrafficMonitoringResponse, TrafficSummaryTotals, UsageSlice,
};

mod cost;
mod errors;
mod performance;
mod routing;
mod runtime;
mod scripts;
mod storage;
mod traffic;

pub use cost::query_cost_monitoring;
pub use errors::query_errors_monitoring;
pub use performance::query_performance_monitoring;
pub use routing::query_routing_monitoring;
pub use runtime::{query_runtime_monitoring, query_runtime_monitoring_fallback};
pub use scripts::{ScriptRuntimeExtras, query_scripts_monitoring};
pub use storage::query_storage_monitoring;
pub use traffic::query_traffic_monitoring;

/// Normalized monitoring query parameters.
#[derive(Debug, Clone)]
pub struct MonitoringFilter<'a> {
    /// Range key (`1h`, `6h`, `24h`, `7d`, `30d`, `90d`, `custom`).
    pub range: &'a str,
    /// Requested granularity (`auto`, `minute`, `hour`, `day`).
    pub granularity: &'a str,
    /// Optional custom inclusive start boundary (UTC).
    pub start_time: Option<DateTime<Utc>>,
    /// Optional custom exclusive end boundary (UTC).
    pub end_time: Option<DateTime<Utc>>,
    /// Optional project filter.
    pub project_id: Option<&'a str>,
    /// Optional provider filter.
    pub provider_id: Option<&'a str>,
    /// Optional model filter.
    pub model_id: Option<&'a str>,
    /// Optional canonical model type filter (`chat`, `rerank`, `embedding`, `decision`, `image`).
    pub model_type: Option<&'a str>,
    /// Optional stream mode filter (`all`, `stream`, `non_stream`).
    pub stream_mode: Option<&'a str>,
}

/// Resolved time window and bucket stepping parameters.
#[derive(Debug, Clone)]
struct TimeWindow {
    /// Canonical range string.
    range_key: String,
    /// Canonical granularity (`minute`, `hour`, `day`).
    granularity: &'static str,
    /// PostgreSQL `date_trunc` unit.
    pg_unit: &'static str,
    /// UTC start timestamp (inclusive).
    start_utc: DateTime<Utc>,
    /// Optional UTC end timestamp (exclusive).
    end_utc: Option<DateTime<Utc>>,
    /// Display timezone offset in seconds.
    offset_secs: i32,
    /// Duration of one bucket in minutes (`1.0`, `60.0`, `1440.0`).
    bucket_minutes: f64,
    /// Ordered local bucket keys and formatted labels.
    buckets: Vec<(NaiveDateTime, String)>,
}

/// Resolves a `FixedOffset` from seconds without panicking.
fn fixed_offset(offset_secs: i32) -> FixedOffset {
    FixedOffset::east_opt(offset_secs).unwrap_or_else(|| {
        FixedOffset::east_opt(0)
            .unwrap_or(FixedOffset::west_opt(0).unwrap_or_else(|| unreachable!()))
    })
}

/// Resolves time window, granularity, and continuous bucket keys.
#[allow(clippy::too_many_lines)]
fn resolve_window(
    range: &str,
    granularity: &str,
    start_time: Option<DateTime<Utc>>,
    end_time: Option<DateTime<Utc>>,
    timezone: &str,
) -> TimeWindow {
    let offset_secs = timezone_offset_secs(timezone);
    let tz = fixed_offset(offset_secs);

    if start_time.is_some() || end_time.is_some() {
        let now_utc = Utc::now();
        let effective_end_utc = end_time.unwrap_or(now_utc);
        let effective_start_utc =
            start_time.unwrap_or_else(|| effective_end_utc - Duration::hours(24));
        let span_secs = (effective_end_utc - effective_start_utc)
            .num_seconds()
            .max(60);

        let default_gran = if span_secs <= 6 * 3_600 {
            "minute"
        } else if span_secs <= 3 * 86_400 {
            "hour"
        } else {
            "day"
        };
        let resolved_gran = match granularity {
            "minute" if span_secs <= 12 * 3_600 => "minute",
            "hour" if span_secs <= 31 * 86_400 => "hour",
            "day" => "day",
            _ => default_gran,
        };

        let start_local = effective_start_utc.with_timezone(&tz).naive_local();
        let last_inclusive_utc = if end_time.is_some() {
            effective_end_utc - Duration::milliseconds(1)
        } else {
            effective_end_utc
        };
        let end_local = last_inclusive_utc
            .with_timezone(&tz)
            .naive_local()
            .max(start_local);

        let (step, pg_unit, start_bucket, end_bucket) = match resolved_gran {
            "minute" => (
                Duration::minutes(1),
                "minute",
                truncate_minute(start_local),
                truncate_minute(end_local),
            ),
            "hour" => (
                Duration::hours(1),
                "hour",
                truncate_hour(start_local),
                truncate_hour(end_local),
            ),
            _ => (
                Duration::days(1),
                "day",
                truncate_day(start_local),
                truncate_day(end_local),
            ),
        };

        let mut buckets = Vec::new();
        let mut cursor = start_bucket;
        while cursor <= end_bucket {
            let label = match resolved_gran {
                "minute" if start_bucket.date() == end_bucket.date() => {
                    cursor.format("%H:%M").to_string()
                }
                "minute" => cursor.format("%m-%d %H:%M").to_string(),
                "hour" if span_secs <= 86_400 => cursor.format("%m-%d %H:00").to_string(),
                "hour" => cursor.format("%m-%d %Hh").to_string(),
                _ if span_secs > 180 * 86_400 => cursor.format("%Y-%m-%d").to_string(),
                _ => cursor.format("%m-%d").to_string(),
            };
            buckets.push((cursor, label));
            cursor += step;
        }

        let bucket_minutes = match resolved_gran {
            "minute" => 1.0,
            "hour" => 60.0,
            _ => 1440.0,
        };

        return TimeWindow {
            range_key: "custom".to_string(),
            granularity: resolved_gran,
            pg_unit,
            start_utc: effective_start_utc,
            end_utc: end_time,
            offset_secs,
            bucket_minutes,
            buckets,
        };
    }

    let (range_key, total_secs, default_gran) = match range {
        "1h" => ("1h", 3_600_i64, "minute"),
        "6h" => ("6h", 6 * 3_600, "hour"),
        "7d" => ("7d", 7 * 86_400, "hour"),
        "30d" => ("30d", 30 * 86_400, "day"),
        "90d" => ("90d", 90 * 86_400, "day"),
        _ => ("24h", 86_400, "hour"),
    };

    let resolved_gran = match granularity {
        "minute" if total_secs <= 6 * 3_600 => "minute",
        "hour" if total_secs <= 30 * 86_400 => "hour",
        "day" => "day",
        _ => default_gran,
    };

    let now_local = Utc::now().with_timezone(&tz).naive_local();

    let (step, pg_unit, end_bucket, start_bucket) = match resolved_gran {
        "minute" => {
            let end_b = truncate_minute(now_local);
            let count = (total_secs / 60).max(1) - 1;
            (
                Duration::minutes(1),
                "minute",
                end_b,
                end_b - Duration::minutes(count),
            )
        }
        "hour" => {
            let end_b = truncate_hour(now_local);
            let count = (total_secs / 3_600).max(1) - 1;
            (
                Duration::hours(1),
                "hour",
                end_b,
                end_b - Duration::hours(count),
            )
        }
        _ => {
            let end_b = truncate_day(now_local);
            let count = (total_secs / 86_400).max(1) - 1;
            (
                Duration::days(1),
                "day",
                end_b,
                end_b - Duration::days(count),
            )
        }
    };

    let mut buckets = Vec::new();
    let mut cursor = start_bucket;
    while cursor <= end_bucket {
        let label = match resolved_gran {
            "minute" => cursor.format("%H:%M").to_string(),
            "hour" if total_secs <= 86_400 => cursor.format("%m-%d %H:00").to_string(),
            "hour" => cursor.format("%m-%d %Hh").to_string(),
            _ => cursor.format("%m-%d").to_string(),
        };
        buckets.push((cursor, label));
        cursor += step;
    }

    let start_utc = start_bucket.and_local_timezone(tz).single().map_or_else(
        || Utc::now() - Duration::seconds(total_secs),
        |dt| dt.to_utc(),
    );

    let bucket_minutes = match resolved_gran {
        "minute" => 1.0,
        "hour" => 60.0,
        _ => 1440.0,
    };

    TimeWindow {
        range_key: range_key.to_string(),
        granularity: resolved_gran,
        pg_unit,
        start_utc,
        end_utc: None,
        offset_secs,
        bucket_minutes,
        buckets,
    }
}

/// Truncates a naive timestamp to minute precision.
fn truncate_minute(dt: NaiveDateTime) -> NaiveDateTime {
    dt.date()
        .and_hms_opt(dt.hour(), dt.minute(), 0)
        .unwrap_or(dt)
}

/// Truncates a naive timestamp to hour precision.
fn truncate_hour(dt: NaiveDateTime) -> NaiveDateTime {
    dt.date().and_hms_opt(dt.hour(), 0, 0).unwrap_or(dt)
}

/// Truncates a naive timestamp to day precision.
fn truncate_day(dt: NaiveDateTime) -> NaiveDateTime {
    dt.date().and_hms_opt(0, 0, 0).unwrap_or(dt)
}

/// Builds `MonitoringMeta` with catalog filter options.
#[must_use]
pub fn build_meta(
    catalog: &RuntimeCatalog,
    ui_cfg: &UiConfig,
    filter: &MonitoringFilter<'_>,
) -> MonitoringMeta {
    let win = resolve_window(
        filter.range,
        filter.granularity,
        filter.start_time,
        filter.end_time,
        &ui_cfg.timezone,
    );
    let projects = catalog
        .projects
        .iter()
        .map(|p| FilterEntityItem {
            id: p.id.clone(),
            slug: p.slug.clone(),
            name: p.name.clone(),
            icon: p.icon.clone(),
            is_deleted: false,
        })
        .collect();
    let providers = catalog
        .providers
        .iter()
        .map(|p| FilterEntityItem {
            id: p.id.clone(),
            slug: p.slug.clone(),
            name: p.name.clone(),
            icon: p.icon.clone(),
            is_deleted: false,
        })
        .collect();
    let mut seen_models = BTreeSet::new();
    let mut models = Vec::new();
    let mut model_providers = BTreeMap::new();
    for provider in &catalog.providers {
        for model in &provider.models {
            model_providers
                .entry(model.id.clone())
                .or_insert_with(|| provider.id.clone());
            if seen_models.insert(model.id.clone()) {
                models.push(FilterEntityItem {
                    id: model.id.clone(),
                    slug: model.slug.clone(),
                    name: model.name.clone(),
                    icon: model.icon.clone(),
                    is_deleted: false,
                });
            }
        }
    }
    let mut call_models = Vec::new();
    let mut call_model_projects = BTreeMap::new();
    for project in &catalog.projects {
        for cm in &project.call_models {
            call_model_projects
                .entry(cm.id.clone())
                .or_insert_with(|| project.id.clone());
            call_models.push(FilterEntityItem {
                id: cm.id.clone(),
                slug: cm.slug.clone(),
                name: cm.name.clone(),
                icon: cm.icon.clone(),
                is_deleted: false,
            });
        }
    }
    let routes = catalog
        .routes
        .iter()
        .map(|r| FilterEntityItem {
            id: r.id.clone(),
            slug: r.slug.clone(),
            name: r.name.clone(),
            icon: r.icon.clone(),
            is_deleted: false,
        })
        .collect();
    MonitoringMeta {
        range: win.range_key,
        granularity: win.granularity.to_string(),
        timezone: ui_cfg.timezone.clone(),
        start_time: win.start_utc.to_rfc3339(),
        end_time: win.end_utc.unwrap_or_else(Utc::now).to_rfc3339(),
        projects,
        providers,
        models,
        call_models,
        routes,
        model_providers,
        call_model_projects,
    }
}

/// Resolves a human-readable entity name from `EntityDirectory` by dimension column.
fn resolve_entity_name(catalog: &RuntimeCatalog, id_col: &str, id: &str) -> String {
    match id_col {
        "provider_id" => catalog.directory.provider_display(id).1,
        "model_id" => catalog.directory.model_display("", id).1,
        "project_id" => catalog.directory.project_display(id).1,
        "call_model_id" => catalog.directory.call_model_display(id).1,
        _ => id.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_window_fills_expected_bucket_counts() {
        let win_1h = resolve_window("1h", "auto", None, None, "Asia/Shanghai");
        assert_eq!(win_1h.granularity, "minute");
        assert_eq!(win_1h.buckets.len(), 60);

        let win_24h = resolve_window("24h", "auto", None, None, "Asia/Shanghai");
        assert_eq!(win_24h.granularity, "hour");
        assert_eq!(win_24h.buckets.len(), 24);

        let month_win = resolve_window("30d", "auto", None, None, "Asia/Shanghai");
        assert_eq!(month_win.granularity, "day");
        assert_eq!(month_win.buckets.len(), 30);
    }

    #[test]
    fn resolve_window_supports_custom_date_range() {
        let start = DateTime::parse_from_rfc3339("2026-12-01T16:00:00Z")
            .map(|dt| dt.with_timezone(&Utc))
            .ok();
        let end = DateTime::parse_from_rfc3339("2026-12-02T16:00:00Z")
            .map(|dt| dt.with_timezone(&Utc))
            .ok();
        assert!(start.is_some() && end.is_some());
        let single_day = resolve_window("24h", "auto", start, end, "Asia/Shanghai");
        assert_eq!(single_day.range_key, "custom");
        assert_eq!(single_day.granularity, "hour");
        assert_eq!(single_day.buckets.len(), 24);
        assert_eq!(single_day.buckets[0].1, "12-02 00:00");
        assert_eq!(single_day.buckets[23].1, "12-02 23:00");

        let end_10d = DateTime::parse_from_rfc3339("2026-12-11T16:00:00Z")
            .map(|dt| dt.with_timezone(&Utc))
            .ok();
        assert!(end_10d.is_some());
        let multi_day = resolve_window("24h", "auto", start, end_10d, "Asia/Shanghai");
        assert_eq!(multi_day.granularity, "day");
        assert_eq!(multi_day.buckets.len(), 10);
        assert_eq!(multi_day.buckets[0].1, "12-02");
        assert_eq!(multi_day.buckets[9].1, "12-11");
    }

    #[test]
    fn top_n_slices_merges_tail_into_other() {
        let slices: Vec<UsageSlice> = (1..=8)
            .map(|i| UsageSlice {
                id: format!("m{i}"),
                name: format!("Model {i}"),
                total_tokens: i * 100,
                request_count: i,
            })
            .collect();
        let grouped = traffic::top_n_slices(slices, 6);
        assert_eq!(grouped.len(), 7);
        assert_eq!(grouped[0].id, "m8");
        assert_eq!(grouped[6].id, "__other__");
        assert_eq!(grouped[6].total_tokens, 300);
        assert_eq!(grouped[6].request_count, 3);
    }
}
