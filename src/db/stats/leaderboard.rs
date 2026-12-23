//! Per-model performance ranking queries.

use anyhow::Result;
use chrono::{DateTime, Duration, Utc};
use sqlx::{PgPool, Row};

use crate::catalog::RuntimeCatalog;
use crate::models::LeaderboardItem;

/// Maps leaderboard sort keys to SQL `ORDER BY` expressions.
fn leaderboard_order_clause(sort_by: &str) -> &'static str {
    match sort_by {
        "avg_decode_tps" => "avg_decode_tps DESC",
        "weighted_decode_tps" => "weighted_decode_tps DESC",
        "p90_decode_tps" => "p90_decode_tps DESC",
        "avg_e2e_tps" => "avg_e2e_tps DESC",
        "p50_ttft_ms" => "p50_ttft_ms ASC",
        "p90_ttft_ms" => "p90_ttft_ms ASC",
        "avg_ttft_ms" => "avg_ttft_ms ASC",
        "avg_total_duration_ms" => "avg_total_duration_ms ASC",
        "success_rate" => "success_rate DESC, total_requests DESC",
        "http_success_rate" => "http_success_rate DESC, total_requests DESC",
        _ => "p50_decode_tps DESC",
    }
}

/// Queries per-model speed rankings for `GET /api/v1/stats/leaderboard`.
///
/// # Errors
/// Returns an error if the database query fails.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub async fn query_leaderboard(
    pool: &PgPool,
    catalog: &RuntimeCatalog,
    project_id: Option<&str>,
    provider_id: Option<&str>,
    model_type: Option<&str>,
    days: Option<u32>,
    sort_by: &str,
    min_requests: u64,
) -> Result<Vec<LeaderboardItem>> {
    let cutoff: Option<DateTime<Utc>> =
        days.map(|d| Utc::now() - Duration::days(i64::from(d.max(1))));
    let is_non_chat = model_type.is_some_and(|mt| mt != "chat");
    let effective_sort = if is_non_chat
        && matches!(
            sort_by,
            "p50_decode_tps"
                | "avg_decode_tps"
                | "weighted_decode_tps"
                | "p90_decode_tps"
                | "avg_e2e_tps"
                | "p50_ttft_ms"
                | "p90_ttft_ms"
                | "avg_ttft_ms"
        ) {
        "avg_total_duration_ms"
    } else {
        sort_by
    };
    let order_clause = leaderboard_order_clause(effective_sort);
    let having_clause = if is_non_chat {
        "COUNT(*) >= $4"
    } else {
        "COUNT(*) FILTER (WHERE is_stream = TRUE AND status_code >= 200 AND status_code < 300 AND COALESCE(upstream_outcome, '') <> 'stream_error' AND generation_duration_ms >= 300 AND output_tokens >= 20 AND decode_tps > 0 AND decode_tps <= 1500 AND (generation_duration_ms / NULLIF(total_duration_ms, 0)) >= 0.03) >= $4"
    };

    let min_req_i64 = i64::try_from(min_requests.max(1)).unwrap_or(1);

    let speed_ok = "is_stream = TRUE AND status_code >= 200 AND status_code < 300 AND COALESCE(upstream_outcome, '') NOT IN ('stream_error', 'client_disconnected') AND generation_duration_ms >= 300 AND output_tokens >= 20 AND decode_tps > 0 AND decode_tps <= 1500 AND (generation_duration_ms / NULLIF(total_duration_ms, 0)) >= 0.03";

    let sql = format!(
        r"
        SELECT
            provider_id,
            model_id,
            COALESCE(AVG(decode_tps) FILTER (WHERE {speed_ok}), 0)::DOUBLE PRECISION AS avg_decode_tps,
            COALESCE(
                (SUM(output_tokens) FILTER (WHERE {speed_ok}))::DOUBLE PRECISION
                / NULLIF((SUM(generation_duration_ms) FILTER (WHERE {speed_ok})) / 1000.0, 0),
                0
            )::DOUBLE PRECISION AS weighted_decode_tps,
            COALESCE(PERCENTILE_CONT(0.5) WITHIN GROUP (ORDER BY decode_tps) FILTER (WHERE {speed_ok}), 0)::DOUBLE PRECISION AS p50_decode_tps,
            COALESCE(PERCENTILE_CONT(0.9) WITHIN GROUP (ORDER BY decode_tps) FILTER (WHERE {speed_ok}), 0)::DOUBLE PRECISION AS p90_decode_tps,
            COALESCE(
                (SUM(output_tokens) FILTER (WHERE {speed_ok}))::DOUBLE PRECISION
                / NULLIF((SUM(total_duration_ms) FILTER (WHERE {speed_ok})) / 1000.0, 0),
                0
            )::DOUBLE PRECISION AS avg_e2e_tps,
            COALESCE(AVG(ttft_ms) FILTER (WHERE {speed_ok}), 0)::DOUBLE PRECISION AS avg_ttft_ms,
            COALESCE(PERCENTILE_CONT(0.5) WITHIN GROUP (ORDER BY ttft_ms) FILTER (WHERE {speed_ok}), 0)::DOUBLE PRECISION AS p50_ttft_ms,
            COALESCE(PERCENTILE_CONT(0.9) WITHIN GROUP (ORDER BY ttft_ms) FILTER (WHERE {speed_ok}), 0)::DOUBLE PRECISION AS p90_ttft_ms,
            COALESCE(AVG(total_duration_ms) FILTER (WHERE status_code >= 200 AND status_code < 300), 0)::DOUBLE PRECISION AS avg_total_duration_ms,
            COALESCE(
                (COUNT(*) FILTER (WHERE status_code >= 200 AND status_code < 300 AND COALESCE(upstream_outcome, '') <> 'stream_error'))::DOUBLE PRECISION
                * 100.0 / NULLIF(COUNT(*), 0),
                0
            )::DOUBLE PRECISION AS success_rate,
            COALESCE(
                (COUNT(*) FILTER (WHERE status_code >= 200 AND status_code < 300))::DOUBLE PRECISION
                * 100.0 / NULLIF(COUNT(*), 0),
                0
            )::DOUBLE PRECISION AS http_success_rate,
            COUNT(*) FILTER (WHERE {speed_ok})::BIGINT AS request_count,
            COUNT(*)::BIGINT AS total_requests,
            COALESCE(SUM(total_tokens), 0)::BIGINT AS total_tokens
        FROM business_request_logs
        WHERE ($1::TIMESTAMPTZ IS NULL OR created_at >= $1)
          AND ($2::TEXT IS NULL OR project_id = $2)
          AND ($3::TEXT IS NULL OR provider_id = $3)
          AND ($5::TEXT IS NULL OR model_type = $5)
        GROUP BY provider_id, model_id
        HAVING {having_clause}
        ORDER BY {order_clause}, total_requests DESC
        LIMIT 50
        "
    );

    let rows = sqlx::query(&sql)
        .bind(cutoff)
        .bind(project_id)
        .bind(provider_id)
        .bind(min_req_i64)
        .bind(model_type)
        .fetch_all(pool)
        .await?;

    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let pid: String = row.try_get("provider_id")?;
        let mid: String = row.try_get("model_id")?;
        let (provider_slug, provider_name, provider_icon, _) =
            catalog.directory.provider_display(&pid);
        let (model_slug, model_name, model_icon, _) = catalog.directory.model_display(&pid, &mid);

        out.push(LeaderboardItem {
            model_id: mid,
            model_slug,
            model_name,
            model_icon,
            provider_id: pid,
            provider_slug,
            provider_name,
            provider_icon,
            avg_decode_tps: row.try_get("avg_decode_tps")?,
            weighted_decode_tps: row.try_get("weighted_decode_tps")?,
            p50_decode_tps: row.try_get("p50_decode_tps")?,
            p90_decode_tps: row.try_get("p90_decode_tps")?,
            avg_e2e_tps: row.try_get("avg_e2e_tps")?,
            avg_ttft_ms: row.try_get("avg_ttft_ms")?,
            p50_ttft_ms: row.try_get("p50_ttft_ms")?,
            p90_ttft_ms: row.try_get("p90_ttft_ms")?,
            avg_total_duration_ms: row.try_get("avg_total_duration_ms")?,
            success_rate: row.try_get("success_rate")?,
            http_success_rate: row.try_get("http_success_rate")?,
            request_count: row.try_get("request_count")?,
            total_requests: row.try_get("total_requests")?,
            total_tokens: row.try_get("total_tokens")?,
        });
    }

    Ok(out)
}
