//! Overview KPIs, top-model, and recent-rate queries.

use std::collections::HashSet;

use anyhow::Result;
use chrono::{Duration, NaiveDate, Utc};
use sqlx::{PgPool, Row};

use crate::catalog::RuntimeCatalog;
use crate::config::UiConfig;
use crate::db::{local_stat_date, timezone_offset_secs};
use crate::models::{
    ContributionDayCell, FilterEntityItem, OverviewResponse, OverviewSummary, TopModelSummary,
};

/// Counts consecutive active days ending on `today` (or `today - 1` if today has no traffic yet).
fn compute_streak_days(active_dates: &HashSet<NaiveDate>, today: NaiveDate) -> i64 {
    let mut cursor = if active_dates.contains(&today) {
        today
    } else if active_dates.contains(&(today - Duration::days(1))) {
        today - Duration::days(1)
    } else {
        return 0;
    };

    let mut streak = 0i64;
    while active_dates.contains(&cursor) {
        streak += 1;
        cursor -= Duration::days(1);
    }
    streak
}

/// Queries the highest-volume model for `OverviewSummary`.
async fn query_top_model(
    pool: &PgPool,
    catalog: &RuntimeCatalog,
    start_date: NaiveDate,
    project_id: Option<&str>,
    provider_id: Option<&str>,
    model_type: Option<&str>,
) -> Result<Option<TopModelSummary>> {
    let top_row = sqlx::query(
        r"
        SELECT
            provider_id,
            model_id,
            COALESCE(SUM(total_tokens), 0)::BIGINT AS total_tokens
        FROM daily_model_stats
        WHERE stat_date >= $1
          AND ($2::TEXT IS NULL OR project_id = $2)
          AND ($3::TEXT IS NULL OR provider_id = $3)
          AND ($4::TEXT IS NULL OR model_type = $4)
        GROUP BY provider_id, model_id
        ORDER BY total_tokens DESC
        LIMIT 1
        ",
    )
    .bind(start_date)
    .bind(project_id)
    .bind(provider_id)
    .bind(model_type)
    .fetch_optional(pool)
    .await?;

    let Some(row) = top_row else {
        return Ok(None);
    };

    let pid: String = row.try_get("provider_id")?;
    let mid: String = row.try_get("model_id")?;
    let total_tokens: i64 = row.try_get("total_tokens")?;
    let (model_slug, model_name, model_icon, _) = catalog.directory.model_display(&pid, &mid);

    Ok(Some(TopModelSummary {
        model_id: mid,
        model_slug,
        model_name,
        model_icon,
        total_tokens,
    }))
}

/// Queries rolling 5-minute request and token rates for `OverviewSummary`.
async fn query_recent_rates(
    pool: &PgPool,
    project_id: Option<&str>,
    provider_id: Option<&str>,
    model_type: Option<&str>,
) -> Result<(f64, f64)> {
    let row = sqlx::query(
        r"
        SELECT
            COUNT(*)::BIGINT AS recent_requests,
            COALESCE(SUM(total_tokens), 0)::BIGINT AS recent_tokens
        FROM business_request_logs
        WHERE created_at >= NOW() - INTERVAL '5 minutes'
          AND ($1::TEXT IS NULL OR project_id = $1)
          AND ($2::TEXT IS NULL OR provider_id = $2)
          AND ($3::TEXT IS NULL OR model_type = $3)
        ",
    )
    .bind(project_id)
    .bind(provider_id)
    .bind(model_type)
    .fetch_one(pool)
    .await?;
    let req_count: i64 = row.try_get("recent_requests")?;
    let tok_sum: i64 = row.try_get("recent_tokens")?;
    #[allow(clippy::cast_precision_loss)]
    let req_per_min = (req_count as f64) / 5.0;
    #[allow(clippy::cast_precision_loss)]
    let tok_per_min = (tok_sum as f64) / 5.0;
    Ok((req_per_min, tok_per_min))
}

/// Intermediate daily aggregates for `query_overview`.
struct OverviewDayAggregates {
    /// Per-day contribution cells.
    days: Vec<ContributionDayCell>,
    /// Set of dates with at least one request.
    active_dates: HashSet<NaiveDate>,
    /// Accumulated total tokens.
    sum_total: i64,
    /// Accumulated input tokens.
    sum_input: i64,
    /// Accumulated output tokens.
    sum_output: i64,
    /// Accumulated cache-read tokens.
    sum_cache: i64,
    /// Accumulated total requests.
    sum_requests: i64,
    /// Accumulated 2xx requests.
    sum_success: i64,
    /// Accumulated TTFT sum in milliseconds.
    sum_ttft_ms: f64,
    /// Number of observations contributing to `sum_ttft_ms`.
    ttft_count: i64,
    /// Accumulated generation duration sum in milliseconds.
    sum_gen_ms: f64,
    /// Accumulated total request duration sum in milliseconds.
    sum_total_duration_ms: f64,
}

/// Fetches daily model stats rows and accumulates totals for `query_overview`.
async fn query_overview_day_aggregates(
    pool: &PgPool,
    start_date: NaiveDate,
    project_id: Option<&str>,
    provider_id: Option<&str>,
    model_type: Option<&str>,
) -> Result<OverviewDayAggregates> {
    let day_rows = sqlx::query(
        r"
        SELECT
            stat_date,
            COALESCE(SUM(total_tokens), 0)::BIGINT AS total_tokens,
            COALESCE(SUM(input_tokens), 0)::BIGINT AS input_tokens,
            COALESCE(SUM(output_tokens), 0)::BIGINT AS output_tokens,
            COALESCE(SUM(cache_read_tokens), 0)::BIGINT AS cache_read_tokens,
            COALESCE(SUM(request_count), 0)::BIGINT AS request_count,
            COALESCE(SUM(success_count), 0)::BIGINT AS success_count,
            COALESCE(SUM(sum_ttft_ms), 0)::DOUBLE PRECISION AS sum_ttft_ms,
            COALESCE(SUM(ttft_count), 0)::BIGINT AS ttft_count,
            COALESCE(SUM(sum_generation_duration_ms), 0)::DOUBLE PRECISION AS sum_generation_duration_ms,
            COALESCE(SUM(sum_total_duration_ms), 0)::DOUBLE PRECISION AS sum_total_duration_ms
        FROM daily_model_stats
        WHERE stat_date >= $1
          AND ($2::TEXT IS NULL OR project_id = $2)
          AND ($3::TEXT IS NULL OR provider_id = $3)
          AND ($4::TEXT IS NULL OR model_type = $4)
        GROUP BY stat_date
        ORDER BY stat_date ASC
        ",
    )
    .bind(start_date)
    .bind(project_id)
    .bind(provider_id)
    .bind(model_type)
    .fetch_all(pool)
    .await?;

    let mut agg = OverviewDayAggregates {
        days: Vec::with_capacity(day_rows.len()),
        active_dates: HashSet::new(),
        sum_total: 0,
        sum_input: 0,
        sum_output: 0,
        sum_cache: 0,
        sum_requests: 0,
        sum_success: 0,
        sum_ttft_ms: 0.0,
        ttft_count: 0,
        sum_gen_ms: 0.0,
        sum_total_duration_ms: 0.0,
    };

    for row in day_rows {
        let row_success: i64 = row.try_get("success_count")?;
        let cell = ContributionDayCell {
            date: row.try_get("stat_date")?,
            total_tokens: row.try_get("total_tokens")?,
            input_tokens: row.try_get("input_tokens")?,
            output_tokens: row.try_get("output_tokens")?,
            cache_read_tokens: row.try_get("cache_read_tokens")?,
            request_count: row.try_get("request_count")?,
            success_count: row_success,
        };
        let row_ttft_ms: f64 = row.try_get("sum_ttft_ms")?;
        let row_ttft_count: i64 = row.try_get("ttft_count")?;
        let row_gen_ms: f64 = row.try_get("sum_generation_duration_ms")?;
        let row_total_dur_ms: f64 = row.try_get("sum_total_duration_ms")?;
        if cell.request_count > 0 {
            agg.active_dates.insert(cell.date);
        }
        agg.sum_total += cell.total_tokens;
        agg.sum_input += cell.input_tokens;
        agg.sum_output += cell.output_tokens;
        agg.sum_cache += cell.cache_read_tokens;
        agg.sum_requests += cell.request_count;
        agg.sum_success += row_success;
        agg.sum_ttft_ms += row_ttft_ms;
        agg.ttft_count += row_ttft_count;
        agg.sum_gen_ms += row_gen_ms;
        agg.sum_total_duration_ms += row_total_dur_ms;
        agg.days.push(cell);
    }

    Ok(agg)
}

/// Queries overview KPIs, filter entities, and daily contribution wall data.
///
/// # Errors
/// Returns an error if any database query fails.
pub async fn query_overview(
    pool: &PgPool,
    catalog: &RuntimeCatalog,
    ui_cfg: &UiConfig,
    project_id: Option<&str>,
    provider_id: Option<&str>,
    model_type: Option<&str>,
    days: u32,
) -> Result<OverviewResponse> {
    let offset_secs = timezone_offset_secs(&ui_cfg.timezone);
    let today = local_stat_date(Utc::now(), offset_secs);
    let clamped_days = i64::from(days.clamp(7, 371));
    let start_date = today - Duration::days(clamped_days - 1);

    let agg = query_overview_day_aggregates(pool, start_date, project_id, provider_id, model_type)
        .await?;
    let active_streak_days = compute_streak_days(&agg.active_dates, today);
    #[allow(clippy::cast_precision_loss)]
    let cache_hit_rate = if agg.sum_input > 0 {
        ((agg.sum_cache as f64) * 100.0 / (agg.sum_input as f64)).min(100.0)
    } else {
        0.0
    };
    let error_requests = (agg.sum_requests - agg.sum_success).max(0);
    let today_requests = agg
        .days
        .iter()
        .find(|c| c.date == today)
        .map_or(0, |c| c.request_count);
    #[allow(clippy::cast_precision_loss)]
    let avg_ttft_ms = if agg.ttft_count > 0 && agg.sum_ttft_ms > 0.0 {
        Some(agg.sum_ttft_ms / (agg.ttft_count as f64))
    } else {
        None
    };
    #[allow(clippy::cast_precision_loss)]
    let avg_decode_tps = if agg.sum_gen_ms > 0.0 && agg.sum_output > 0 {
        Some((agg.sum_output as f64) * 1000.0 / agg.sum_gen_ms)
    } else {
        None
    };
    #[allow(clippy::cast_precision_loss)]
    let avg_total_duration_ms = if agg.sum_requests > 0 && agg.sum_total_duration_ms > 0.0 {
        Some(agg.sum_total_duration_ms / (agg.sum_requests as f64))
    } else {
        None
    };

    let (req_per_min, tok_per_min) =
        query_recent_rates(pool, project_id, provider_id, model_type).await?;
    let top_model = query_top_model(
        pool,
        catalog,
        start_date,
        project_id,
        provider_id,
        model_type,
    )
    .await?;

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

    Ok(OverviewResponse {
        title: ui_cfg.title.clone(),
        timezone: ui_cfg.timezone.clone(),
        projects,
        providers,
        summary: OverviewSummary {
            total_tokens: agg.sum_total,
            input_tokens: agg.sum_input,
            output_tokens: agg.sum_output,
            cache_read_tokens: agg.sum_cache,
            cache_hit_rate,
            total_requests: agg.sum_requests,
            today_requests,
            error_requests,
            avg_ttft_ms,
            avg_decode_tps,
            avg_total_duration_ms,
            avg_gateway_overhead_ms: None,
            current_rpm: req_per_min,
            current_tpm: tok_per_min,
            active_streak_days,
            top_model,
        },
        days: agg.days,
    })
}
