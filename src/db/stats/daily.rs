//! Daily model usage queries.

use std::collections::BTreeMap;

use anyhow::Result;
use chrono::{Duration, NaiveDate, Utc};
use sqlx::{PgPool, Row};

use crate::catalog::RuntimeCatalog;
use crate::config::UiConfig;
use crate::db::{local_stat_date, timezone_offset_secs};
use crate::models::{DailyModelDay, DailyModelSlice};

/// Queries per-day, per-model token consumption for `GET /api/v1/stats/daily-models`.
///
/// # Errors
/// Returns an error if the database query fails.
pub async fn query_daily_models(
    pool: &PgPool,
    catalog: &RuntimeCatalog,
    ui_cfg: &UiConfig,
    project_id: Option<&str>,
    provider_id: Option<&str>,
    model_type: Option<&str>,
    days: u32,
) -> Result<Vec<DailyModelDay>> {
    let offset_secs = timezone_offset_secs(&ui_cfg.timezone);
    let today = local_stat_date(Utc::now(), offset_secs);
    let clamped_days = i64::from(days.clamp(1, 365));
    let start_date = today - Duration::days(clamped_days - 1);

    let rows = sqlx::query(
        r"
        SELECT
            stat_date,
            provider_id,
            model_id,
            COALESCE(SUM(total_tokens), 0)::BIGINT AS total_tokens,
            COALESCE(SUM(input_tokens), 0)::BIGINT AS input_tokens,
            COALESCE(SUM(output_tokens), 0)::BIGINT AS output_tokens,
            COALESCE(SUM(cache_read_tokens), 0)::BIGINT AS cache_read_tokens
        FROM daily_model_stats
        WHERE stat_date >= $1
          AND ($2::TEXT IS NULL OR project_id = $2)
          AND ($3::TEXT IS NULL OR provider_id = $3)
          AND ($4::TEXT IS NULL OR model_type = $4)
        GROUP BY stat_date, provider_id, model_id
        ORDER BY stat_date ASC, total_tokens DESC
        ",
    )
    .bind(start_date)
    .bind(project_id)
    .bind(provider_id)
    .bind(model_type)
    .fetch_all(pool)
    .await?;

    let mut by_date: BTreeMap<NaiveDate, Vec<DailyModelSlice>> = BTreeMap::new();
    for offset in 0..clamped_days {
        let d = start_date + Duration::days(offset);
        by_date.insert(d, Vec::new());
    }

    for row in rows {
        let bucket_date: NaiveDate = row.try_get("stat_date")?;
        let pid: String = row.try_get("provider_id")?;
        let mid: String = row.try_get("model_id")?;
        let (_, provider_name, provider_icon, _) = catalog.directory.provider_display(&pid);
        let (model_slug, model_name, model_icon, _) = catalog.directory.model_display(&pid, &mid);
        let slice = DailyModelSlice {
            model_id: mid,
            model_slug,
            model_name,
            model_icon,
            provider_id: pid,
            provider_name,
            provider_icon,
            total_tokens: row.try_get("total_tokens")?,
            input_tokens: row.try_get("input_tokens")?,
            output_tokens: row.try_get("output_tokens")?,
            cache_read_tokens: row.try_get("cache_read_tokens")?,
        };
        by_date.entry(bucket_date).or_default().push(slice);
    }

    Ok(by_date
        .into_iter()
        .map(|(date, models)| DailyModelDay { date, models })
        .collect())
}
