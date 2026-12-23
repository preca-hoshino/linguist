//! PostgreSQL warmup for the in-memory metrics cache.

use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use sqlx::{PgPool, Row};

use crate::metrics_cache::{MetricSample, MetricsCache};

/// Loads recent historical samples from PostgreSQL to warm up `MetricsCache` on startup.
///
/// # Errors
/// Returns an error if the database query fails.
pub async fn warmup_metrics_cache(
    pool: &PgPool,
    cache: &MetricsCache,
    warmup_days: u32,
) -> Result<usize> {
    let days = i64::from(warmup_days.max(1));
    let cutoff = Utc::now() - Duration::days(days);

    let rows = sqlx::query(
        r"
        SELECT provider_id, model_id, created_at, decode_tps, ttft_ms, total_duration_ms, status_code
        FROM business_request_logs
        WHERE created_at >= $1
        ORDER BY created_at DESC
        LIMIT 5000
        ",
    )
    .bind(cutoff)
    .fetch_all(pool)
    .await?;

    let mut samples = Vec::with_capacity(rows.len());
    for row in rows {
        let provider_id: String = row.try_get("provider_id")?;
        let model_id: String = row.try_get("model_id")?;
        let created_at: DateTime<Utc> = row.try_get("created_at")?;
        let decode_tps: f64 = row.try_get("decode_tps")?;
        let ttft_ms: f64 = row.try_get("ttft_ms")?;
        let total_duration_ms: f64 = row.try_get("total_duration_ms")?;
        let status_code: i32 = row.try_get("status_code")?;
        samples.push((
            provider_id,
            model_id,
            MetricSample {
                timestamp: created_at,
                decode_tps,
                ttft_ms,
                total_duration_ms,
                is_error: status_code >= 400 || status_code == 0,
            },
        ));
    }

    let count = samples.len();
    cache.warmup(samples);
    Ok(count)
}
