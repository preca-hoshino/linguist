//! Traffic monitoring queries.

use super::{
    DateTime, HashMap, MonitoringFilter, NaiveDateTime, PgPool, Result, Row, RuntimeCatalog,
    TrafficBucket, TrafficMonitoringResponse, TrafficSummaryTotals, UiConfig, UsageSlice, Utc,
    build_meta, resolve_entity_name, resolve_window,
};

/// Groups items into Top N plus an aggregated `"其他"` bucket when needed.
pub(super) fn top_n_slices(mut items: Vec<UsageSlice>, limit: usize) -> Vec<UsageSlice> {
    items.sort_by_key(|a| std::cmp::Reverse(a.total_tokens));
    if items.len() <= limit {
        return items;
    }
    let rest = items.split_off(limit);
    let other_tokens: i64 = rest.iter().map(|s| s.total_tokens).sum();
    let other_reqs: i64 = rest.iter().map(|s| s.request_count).sum();
    if other_tokens > 0 || other_reqs > 0 {
        items.push(UsageSlice {
            id: "__other__".to_string(),
            name: "其他".to_string(),
            total_tokens: other_tokens,
            request_count: other_reqs,
        });
    }
    items
}

/// Queries the `traffic` (用量) monitoring dimension.
///
/// # Errors
/// Returns an error if any PostgreSQL query fails.
#[allow(clippy::too_many_lines)]
pub async fn query_traffic_monitoring(
    pool: &PgPool,
    catalog: &RuntimeCatalog,
    ui_cfg: &UiConfig,
    filter: &MonitoringFilter<'_>,
) -> Result<TrafficMonitoringResponse> {
    let win = resolve_window(
        filter.range,
        filter.granularity,
        filter.start_time,
        filter.end_time,
        &ui_cfg.timezone,
    );
    let meta = build_meta(catalog, ui_cfg, filter);
    let bmin = win.bucket_minutes.max(1.0);

    let rows = sqlx::query(
        r"
        SELECT
            date_trunc($1, created_at AT TIME ZONE 'UTC' + make_interval(secs => $2::int)) AS bucket,
            COUNT(*)::BIGINT AS total_requests,
            COUNT(*) FILTER (WHERE status_code >= 200 AND status_code < 400)::BIGINT AS success_requests,
            COUNT(*) FILTER (WHERE status_code >= 400 OR status_code < 200)::BIGINT AS error_requests,
            COALESCE(SUM(input_tokens), 0)::BIGINT AS input_tokens,
            COALESCE(SUM(output_tokens), 0)::BIGINT AS output_tokens,
            COALESCE(SUM(cache_read_tokens), 0)::BIGINT AS cache_read_tokens,
            COALESCE(SUM(input_tokens) FILTER (
                WHERE (cache_read_reported IS TRUE OR (cache_read_reported IS NULL AND cache_read_tokens > 0))
                  AND input_tokens > 0
                  AND cache_read_tokens >= 0
                  AND cache_read_tokens <= input_tokens
            ), 0)::BIGINT AS cache_reported_input_tokens,
            COALESCE(SUM(cache_read_tokens) FILTER (
                WHERE (cache_read_reported IS TRUE OR (cache_read_reported IS NULL AND cache_read_tokens > 0))
                  AND input_tokens > 0
                  AND cache_read_tokens >= 0
                  AND cache_read_tokens <= input_tokens
            ), 0)::BIGINT AS cache_reported_read_tokens,
            COALESCE(SUM(cache_creation_tokens), 0)::BIGINT AS cache_creation_tokens,
            COALESCE(SUM(reasoning_tokens), 0)::BIGINT AS reasoning_tokens,
            COALESCE(SUM((SELECT COALESCE(SUM(val::BIGINT), 0) FROM jsonb_each_text(extra_tokens) AS kv(k, val) WHERE k NOT IN ('images', 'results', 'embeddings', 'decisions', 'search_units'))), 0)::BIGINT AS extra_tokens_total,
            COALESCE(AVG(input_tokens), 0)::DOUBLE PRECISION AS avg_input_tokens,
            COALESCE(PERCENTILE_CONT(0.5) WITHIN GROUP (ORDER BY input_tokens), 0)::DOUBLE PRECISION AS p50_input_tokens,
            COALESCE(PERCENTILE_CONT(0.9) WITHIN GROUP (ORDER BY input_tokens), 0)::DOUBLE PRECISION AS p90_input_tokens,
            COALESCE(PERCENTILE_CONT(0.99) WITHIN GROUP (ORDER BY input_tokens), 0)::DOUBLE PRECISION AS p99_input_tokens,
            COALESCE(AVG(output_tokens), 0)::DOUBLE PRECISION AS avg_output_tokens,
            COALESCE(PERCENTILE_CONT(0.5) WITHIN GROUP (ORDER BY output_tokens), 0)::DOUBLE PRECISION AS p50_output_tokens,
            COALESCE(PERCENTILE_CONT(0.9) WITHIN GROUP (ORDER BY output_tokens), 0)::DOUBLE PRECISION AS p90_output_tokens,
            COALESCE(PERCENTILE_CONT(0.99) WITHIN GROUP (ORDER BY output_tokens), 0)::DOUBLE PRECISION AS p99_output_tokens,
            COUNT(*) FILTER (WHERE input_tokens < 32000)::BIGINT AS req_0_32k,
            COUNT(*) FILTER (WHERE input_tokens >= 32000 AND input_tokens < 128000)::BIGINT AS req_32k_128k,
            COUNT(*) FILTER (WHERE input_tokens >= 128000)::BIGINT AS req_128k_plus,
            COALESCE(SUM(total_tokens) FILTER (WHERE input_tokens < 32000), 0)::BIGINT AS tok_0_32k,
            COALESCE(SUM(total_tokens) FILTER (WHERE input_tokens >= 32000 AND input_tokens < 128000), 0)::BIGINT AS tok_32k_128k,
            COALESCE(SUM(total_tokens) FILTER (WHERE input_tokens >= 128000), 0)::BIGINT AS tok_128k_plus
        FROM business_request_logs
        WHERE created_at >= $3
          AND ($4::TIMESTAMPTZ IS NULL OR created_at < $4)
          AND ($5::TEXT IS NULL OR project_id = $5)
          AND ($6::TEXT IS NULL OR provider_id = $6)
          AND ($7::TEXT IS NULL OR model_id = $7)
          AND ($8::TEXT IS NULL OR model_type = $8)
        GROUP BY bucket
        ORDER BY bucket ASC
        ",
    )
    .bind(win.pg_unit)
    .bind(win.offset_secs)
    .bind(win.start_utc)
    .bind(win.end_utc)
    .bind(filter.project_id)
    .bind(filter.provider_id)
    .bind(filter.model_id)
    .bind(filter.model_type)
    .fetch_all(pool)
    .await?;

    let mut totals = TrafficSummaryTotals::default();
    let mut cache_reported_input_total = 0_i64;
    let mut cache_reported_read_total = 0_i64;
    let mut map: HashMap<NaiveDateTime, TrafficBucket> = HashMap::with_capacity(rows.len());
    for row in rows {
        let bucket_dt: NaiveDateTime = row.try_get("bucket")?;
        let total_requests: i64 = row.try_get("total_requests")?;
        let error_requests: i64 = row.try_get("error_requests")?;
        let input_tokens: i64 = row.try_get("input_tokens")?;
        let output_tokens: i64 = row.try_get("output_tokens")?;
        let cache_read_tokens: i64 = row.try_get("cache_read_tokens")?;
        let cache_reported_input_tokens: i64 = row.try_get("cache_reported_input_tokens")?;
        let cache_reported_read_tokens: i64 = row.try_get("cache_reported_read_tokens")?;
        let cache_creation_tokens: i64 = row.try_get("cache_creation_tokens")?;
        let reasoning_tokens: i64 = row.try_get("reasoning_tokens")?;
        let extra_tokens_total: i64 = row.try_get("extra_tokens_total")?;

        totals.total_requests += total_requests;
        totals.input_tokens += input_tokens;
        totals.output_tokens += output_tokens;
        totals.cache_read_tokens += cache_read_tokens;
        cache_reported_input_total += cache_reported_input_tokens;
        cache_reported_read_total += cache_reported_read_tokens;
        totals.cache_creation_tokens += cache_creation_tokens;
        totals.reasoning_tokens += reasoning_tokens;
        totals.extra_tokens += extra_tokens_total;
        totals.total_tokens += input_tokens + output_tokens;

        let cache_hit_rate =
            cache_hit_rate_percent(cache_reported_input_tokens, cache_reported_read_tokens);
        #[allow(clippy::cast_precision_loss)]
        let error_rate = if total_requests > 0 {
            (error_requests as f64) * 100.0 / (total_requests as f64)
        } else {
            0.0
        };

        let req_0_32k: i64 = row.try_get("req_0_32k")?;
        let req_32k_128k: i64 = row.try_get("req_32k_128k")?;
        let req_128k_plus: i64 = row.try_get("req_128k_plus")?;
        let tok_0_32k: i64 = row.try_get("tok_0_32k")?;
        let tok_32k_128k: i64 = row.try_get("tok_32k_128k")?;
        let tok_128k_plus: i64 = row.try_get("tok_128k_plus")?;

        #[allow(clippy::cast_precision_loss)]
        map.insert(
            bucket_dt,
            TrafficBucket {
                label: String::new(),
                has_data: true,
                total_requests,
                success_requests: row.try_get("success_requests")?,
                error_requests,
                rpm: total_requests as f64 / bmin,
                error_rate,
                input_tokens,
                output_tokens,
                cache_read_tokens,
                cache_creation_tokens,
                reasoning_tokens,
                extra_tokens_total,
                cache_hit_rate,
                avg_input_tokens: row.try_get("avg_input_tokens")?,
                p50_input_tokens: row.try_get("p50_input_tokens")?,
                p90_input_tokens: row.try_get("p90_input_tokens")?,
                p99_input_tokens: row.try_get("p99_input_tokens")?,
                avg_output_tokens: row.try_get("avg_output_tokens")?,
                p50_output_tokens: row.try_get("p50_output_tokens")?,
                p90_output_tokens: row.try_get("p90_output_tokens")?,
                p99_output_tokens: row.try_get("p99_output_tokens")?,
                tpm_in: input_tokens as f64 / bmin,
                tpm_out: output_tokens as f64 / bmin,
                tpm_total: (input_tokens + output_tokens) as f64 / bmin,
                rpm_0_32k: req_0_32k as f64 / bmin,
                rpm_32k_128k: req_32k_128k as f64 / bmin,
                rpm_128k_plus: req_128k_plus as f64 / bmin,
                tpm_0_32k: tok_0_32k as f64 / bmin,
                tpm_32k_128k: tok_32k_128k as f64 / bmin,
                tpm_128k_plus: tok_128k_plus as f64 / bmin,
            },
        );
    }

    #[allow(clippy::cast_precision_loss)]
    let total_window_mins = (win.buckets.len().max(1) as f64) * bmin;
    #[allow(clippy::cast_precision_loss)]
    {
        totals.avg_rpm = totals.total_requests as f64 / total_window_mins;
        totals.cache_hit_rate =
            cache_hit_rate_percent(cache_reported_input_total, cache_reported_read_total);
    }

    let buckets = win
        .buckets
        .into_iter()
        .map(|(dt, label)| match map.remove(&dt) {
            Some(mut item) => {
                item.label = label;
                item
            }
            None => TrafficBucket {
                label,
                has_data: false,
                total_requests: 0,
                success_requests: 0,
                error_requests: 0,
                rpm: 0.0,
                error_rate: 0.0,
                input_tokens: 0,
                output_tokens: 0,
                cache_read_tokens: 0,
                cache_creation_tokens: 0,
                reasoning_tokens: 0,
                extra_tokens_total: 0,
                cache_hit_rate: None,
                avg_input_tokens: 0.0,
                p50_input_tokens: 0.0,
                p90_input_tokens: 0.0,
                p99_input_tokens: 0.0,
                avg_output_tokens: 0.0,
                p50_output_tokens: 0.0,
                p90_output_tokens: 0.0,
                p99_output_tokens: 0.0,
                tpm_in: 0.0,
                tpm_out: 0.0,
                tpm_total: 0.0,
                rpm_0_32k: 0.0,
                rpm_32k_128k: 0.0,
                rpm_128k_plus: 0.0,
                tpm_0_32k: 0.0,
                tpm_32k_128k: 0.0,
                tpm_128k_plus: 0.0,
            },
        })
        .collect();

    let by_model = query_usage_slices(
        pool,
        catalog,
        "model_id",
        win.start_utc,
        win.end_utc,
        filter,
    )
    .await?;
    let by_project = query_usage_slices(
        pool,
        catalog,
        "project_id",
        win.start_utc,
        win.end_utc,
        filter,
    )
    .await?;
    let by_provider = query_usage_slices(
        pool,
        catalog,
        "provider_id",
        win.start_utc,
        win.end_utc,
        filter,
    )
    .await?;
    let by_call_model = query_usage_slices(
        pool,
        catalog,
        "call_model_id",
        win.start_utc,
        win.end_utc,
        filter,
    )
    .await?;

    Ok(TrafficMonitoringResponse {
        meta,
        totals,
        buckets,
        distribution_by_model: top_n_slices(by_model, 6),
        distribution_by_project: top_n_slices(by_project, 6),
        distribution_by_provider: top_n_slices(by_provider, 6),
        distribution_by_call_model: top_n_slices(by_call_model, 6),
    })
}

/// Computes cache-read percentage from prompt tokens that include cached tokens.
///
/// Returns `None` when no valid cache counters establish a denominator, or when
/// the cached count exceeds its inclusive prompt-token total.
#[allow(clippy::cast_precision_loss)]
pub(super) fn cache_hit_rate_percent(input_tokens: i64, cache_read_tokens: i64) -> Option<f64> {
    (input_tokens > 0 && cache_read_tokens >= 0 && cache_read_tokens <= input_tokens)
        .then_some((cache_read_tokens as f64) * 100.0 / (input_tokens as f64))
}

/// Shared helper querying `UsageSlice` breakdowns by an entity short-hash ID column.
async fn query_usage_slices(
    pool: &PgPool,
    catalog: &RuntimeCatalog,
    id_col: &str,
    start_utc: DateTime<Utc>,
    end_utc: Option<DateTime<Utc>>,
    filter: &MonitoringFilter<'_>,
) -> Result<Vec<UsageSlice>> {
    let sql = format!(
        r"
        SELECT
            {id_col} AS id,
            COALESCE(SUM(total_tokens), 0)::BIGINT AS total_tokens,
            COUNT(*)::BIGINT AS request_count
        FROM business_request_logs
        WHERE created_at >= $1
          AND ($2::TIMESTAMPTZ IS NULL OR created_at < $2)
          AND ($3::TEXT IS NULL OR project_id = $3)
          AND ($4::TEXT IS NULL OR provider_id = $4)
          AND ($5::TEXT IS NULL OR model_id = $5)
          AND ($6::TEXT IS NULL OR model_type = $6)
        GROUP BY {id_col}
        "
    );
    let rows = sqlx::query(&sql)
        .bind(start_utc)
        .bind(end_utc)
        .bind(filter.project_id)
        .bind(filter.provider_id)
        .bind(filter.model_id)
        .bind(filter.model_type)
        .fetch_all(pool)
        .await?;

    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let id: String = row.try_get("id")?;
        let name = resolve_entity_name(catalog, id_col, &id);
        out.push(UsageSlice {
            id,
            name,
            total_tokens: row.try_get("total_tokens")?,
            request_count: row.try_get("request_count")?,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    //! Unit tests for traffic monitoring helpers.

    use super::cache_hit_rate_percent;

    #[test]
    fn cache_hit_rate_uses_inclusive_prompt_tokens_without_double_counting() {
        assert_eq!(cache_hit_rate_percent(100, 80), Some(80.0));
        assert_eq!(cache_hit_rate_percent(100, 0), Some(0.0));
        assert_eq!(cache_hit_rate_percent(0, 0), None);
        assert_eq!(cache_hit_rate_percent(100, 101), None);
    }
}
