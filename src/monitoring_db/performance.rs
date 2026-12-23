//! Performance monitoring queries.

use super::{
    HashMap, ModelPerformancePoint, MonitoringFilter, NaiveDateTime, NamedCount, PerformanceBucket,
    PerformanceMonitoringResponse, PerformanceSummary, PgPool, ProviderPerfItem, Result, Row,
    RuntimeCatalog, StreamComparisonItem, UiConfig, build_meta, resolve_window,
};

/// Queries the `performance` (性能) monitoring dimension.
///
/// # Errors
/// Returns an error if any PostgreSQL query fails.
#[allow(clippy::too_many_lines)]
pub async fn query_performance_monitoring(
    pool: &PgPool,
    catalog: &RuntimeCatalog,
    ui_cfg: &UiConfig,
    filter: &MonitoringFilter<'_>,
) -> Result<PerformanceMonitoringResponse> {
    let win = resolve_window(
        filter.range,
        filter.granularity,
        filter.start_time,
        filter.end_time,
        &ui_cfg.timezone,
    );
    let meta = build_meta(catalog, ui_cfg, filter);
    let stream_flag: Option<bool> = match filter.stream_mode {
        Some("stream") => Some(true),
        Some("non_stream") => Some(false),
        _ => None,
    };

    let rows = sqlx::query(
        r"
        SELECT
            date_trunc($1, created_at AT TIME ZONE 'UTC' + make_interval(secs => $2::int)) AS bucket,
            COALESCE(PERCENTILE_CONT(0.5) WITHIN GROUP (ORDER BY ttft_ms) FILTER (WHERE first_token_observed IS TRUE OR (model_type = 'chat' AND ttft_ms > 0)), 0)::DOUBLE PRECISION AS ttft_p50,
            COALESCE(PERCENTILE_CONT(0.9) WITHIN GROUP (ORDER BY ttft_ms) FILTER (WHERE first_token_observed IS TRUE OR (model_type = 'chat' AND ttft_ms > 0)), 0)::DOUBLE PRECISION AS ttft_p90,
            COALESCE(PERCENTILE_CONT(0.99) WITHIN GROUP (ORDER BY ttft_ms) FILTER (WHERE first_token_observed IS TRUE OR (model_type = 'chat' AND ttft_ms > 0)), 0)::DOUBLE PRECISION AS ttft_p99,
            COALESCE(AVG(decode_tps) FILTER (WHERE is_stream AND decode_tps > 0 AND decode_tps <= 1500 AND generation_duration_ms >= 300), 0)::DOUBLE PRECISION AS decode_tps_avg,
            COALESCE(PERCENTILE_CONT(0.5) WITHIN GROUP (ORDER BY decode_tps) FILTER (WHERE is_stream AND decode_tps > 0 AND decode_tps <= 1500 AND generation_duration_ms >= 300), 0)::DOUBLE PRECISION AS decode_tps_p50,
            COALESCE(PERCENTILE_CONT(0.9) WITHIN GROUP (ORDER BY decode_tps) FILTER (WHERE decode_tps > 0), 0)::DOUBLE PRECISION AS decode_tps_p90,
            COALESCE(PERCENTILE_CONT(0.99) WITHIN GROUP (ORDER BY decode_tps) FILTER (WHERE is_stream AND decode_tps > 0 AND decode_tps <= 1500 AND generation_duration_ms >= 300), 0)::DOUBLE PRECISION AS decode_tps_p99,
            COALESCE(AVG(ttft_ms) FILTER (WHERE first_token_observed IS TRUE OR (model_type = 'chat' AND ttft_ms > 0)), 0)::DOUBLE PRECISION AS avg_ttft_ms,
            COALESCE(AVG(generation_duration_ms), 0)::DOUBLE PRECISION AS avg_generation_ms,
            COALESCE(AVG(total_duration_ms), 0)::DOUBLE PRECISION AS avg_total_duration_ms,
            COALESCE(PERCENTILE_CONT(0.5) WITHIN GROUP (ORDER BY total_duration_ms), 0)::DOUBLE PRECISION AS duration_p50,
            COALESCE(PERCENTILE_CONT(0.9) WITHIN GROUP (ORDER BY total_duration_ms), 0)::DOUBLE PRECISION AS duration_p90,
            COALESCE(PERCENTILE_CONT(0.99) WITHIN GROUP (ORDER BY total_duration_ms), 0)::DOUBLE PRECISION AS duration_p99,
            COALESCE(AVG(e2e_tps) FILTER (WHERE e2e_tps > 0), 0)::DOUBLE PRECISION AS avg_e2e_tps,
            COALESCE(PERCENTILE_CONT(0.5) WITHIN GROUP (ORDER BY e2e_tps) FILTER (WHERE e2e_tps > 0), 0)::DOUBLE PRECISION AS e2e_tps_p50,
            COALESCE(PERCENTILE_CONT(0.9) WITHIN GROUP (ORDER BY e2e_tps) FILTER (WHERE e2e_tps > 0), 0)::DOUBLE PRECISION AS e2e_tps_p90,
            COALESCE(PERCENTILE_CONT(0.99) WITHIN GROUP (ORDER BY e2e_tps) FILTER (WHERE e2e_tps > 0), 0)::DOUBLE PRECISION AS e2e_tps_p99,
            COALESCE(AVG(generation_duration_ms / output_tokens) FILTER (WHERE is_stream AND output_tokens > 0 AND generation_duration_ms > 0), 0)::DOUBLE PRECISION AS tpot_avg,
            COALESCE(PERCENTILE_CONT(0.5) WITHIN GROUP (ORDER BY generation_duration_ms / output_tokens) FILTER (WHERE is_stream AND output_tokens > 0 AND generation_duration_ms > 0), 0)::DOUBLE PRECISION AS tpot_p50,
            COALESCE(PERCENTILE_CONT(0.9) WITHIN GROUP (ORDER BY generation_duration_ms / output_tokens) FILTER (WHERE is_stream AND output_tokens > 0 AND generation_duration_ms > 0), 0)::DOUBLE PRECISION AS tpot_p90,
            COALESCE(PERCENTILE_CONT(0.99) WITHIN GROUP (ORDER BY generation_duration_ms / output_tokens) FILTER (WHERE is_stream AND output_tokens > 0 AND generation_duration_ms > 0), 0)::DOUBLE PRECISION AS tpot_p99,
            COALESCE(AVG(gateway_overhead_ms) FILTER (WHERE gateway_overhead_ms > 0), 0)::DOUBLE PRECISION AS avg_gateway_overhead_ms,
            COALESCE(PERCENTILE_CONT(0.5) WITHIN GROUP (ORDER BY gateway_overhead_ms) FILTER (WHERE gateway_overhead_ms > 0), 0)::DOUBLE PRECISION AS p50_gateway_overhead_ms,
            COALESCE(PERCENTILE_CONT(0.9) WITHIN GROUP (ORDER BY gateway_overhead_ms) FILTER (WHERE gateway_overhead_ms > 0), 0)::DOUBLE PRECISION AS p90_gateway_overhead_ms,
            COALESCE(PERCENTILE_CONT(0.99) WITHIN GROUP (ORDER BY gateway_overhead_ms) FILTER (WHERE gateway_overhead_ms > 0), 0)::DOUBLE PRECISION AS p99_gateway_overhead_ms,
            COALESCE(AVG(routing_ms) FILTER (WHERE routing_ms > 0), 0)::DOUBLE PRECISION AS avg_routing_ms,
            COALESCE(AVG(attempt_prep_ms) FILTER (WHERE attempt_prep_ms > 0), 0)::DOUBLE PRECISION AS avg_attempt_prep_ms,
            COALESCE(AVG(upstream_header_ms) FILTER (WHERE upstream_header_ms > 0), 0)::DOUBLE PRECISION AS avg_upstream_header_ms
        FROM business_request_logs
        WHERE created_at >= $3
          AND ($4::TIMESTAMPTZ IS NULL OR created_at < $4)
          AND status_code >= 200 AND status_code < 400
          AND ($5::TEXT IS NULL OR project_id = $5)
          AND ($6::TEXT IS NULL OR provider_id = $6)
          AND ($7::TEXT IS NULL OR model_id = $7)
          AND ($8::BOOLEAN IS NULL OR is_stream = $8)
          AND ($9::TEXT IS NULL OR model_type = $9)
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
    .bind(stream_flag)
    .bind(filter.model_type)
    .fetch_all(pool)
    .await?;

    let mut map: HashMap<NaiveDateTime, PerformanceBucket> = HashMap::with_capacity(rows.len());
    for row in rows {
        let bucket_dt: NaiveDateTime = row.try_get("bucket")?;
        map.insert(
            bucket_dt,
            PerformanceBucket {
                label: String::new(),
                ttft_p50: row.try_get("ttft_p50")?,
                ttft_p90: row.try_get("ttft_p90")?,
                ttft_p99: row.try_get("ttft_p99")?,
                decode_tps_avg: row.try_get("decode_tps_avg")?,
                decode_tps_p50: row.try_get("decode_tps_p50")?,
                decode_tps_p90: row.try_get("decode_tps_p90")?,
                decode_tps_p99: row.try_get("decode_tps_p99")?,
                avg_ttft_ms: row.try_get("avg_ttft_ms")?,
                avg_generation_ms: row.try_get("avg_generation_ms")?,
                avg_total_duration_ms: row.try_get("avg_total_duration_ms")?,
                duration_p50: row.try_get("duration_p50")?,
                duration_p90: row.try_get("duration_p90")?,
                duration_p99: row.try_get("duration_p99")?,
                avg_e2e_tps: row.try_get("avg_e2e_tps")?,
                e2e_tps_p50: row.try_get("e2e_tps_p50")?,
                e2e_tps_p90: row.try_get("e2e_tps_p90")?,
                e2e_tps_p99: row.try_get("e2e_tps_p99")?,
                tpot_avg: row.try_get("tpot_avg")?,
                tpot_p50: row.try_get("tpot_p50")?,
                tpot_p90: row.try_get("tpot_p90")?,
                tpot_p99: row.try_get("tpot_p99")?,
                avg_gateway_overhead_ms: row.try_get("avg_gateway_overhead_ms")?,
                p50_gateway_overhead_ms: row.try_get("p50_gateway_overhead_ms")?,
                p90_gateway_overhead_ms: row.try_get("p90_gateway_overhead_ms")?,
                p99_gateway_overhead_ms: row.try_get("p99_gateway_overhead_ms")?,
                avg_routing_ms: row.try_get("avg_routing_ms")?,
                avg_attempt_prep_ms: row.try_get("avg_attempt_prep_ms")?,
                avg_upstream_header_ms: row.try_get("avg_upstream_header_ms")?,
            },
        );
    }

    let buckets = win
        .buckets
        .into_iter()
        .map(|(dt, label)| match map.remove(&dt) {
            Some(mut item) => {
                item.label = label;
                item
            }
            None => PerformanceBucket {
                label,
                ttft_p50: 0.0,
                ttft_p90: 0.0,
                ttft_p99: 0.0,
                decode_tps_avg: 0.0,
                decode_tps_p50: 0.0,
                decode_tps_p90: 0.0,
                decode_tps_p99: 0.0,
                avg_ttft_ms: 0.0,
                avg_generation_ms: 0.0,
                avg_total_duration_ms: 0.0,
                duration_p50: 0.0,
                duration_p90: 0.0,
                duration_p99: 0.0,
                avg_e2e_tps: 0.0,
                e2e_tps_p50: 0.0,
                e2e_tps_p90: 0.0,
                e2e_tps_p99: 0.0,
                tpot_avg: 0.0,
                tpot_p50: 0.0,
                tpot_p90: 0.0,
                tpot_p99: 0.0,
                avg_gateway_overhead_ms: 0.0,
                p50_gateway_overhead_ms: 0.0,
                p90_gateway_overhead_ms: 0.0,
                p99_gateway_overhead_ms: 0.0,
                avg_routing_ms: 0.0,
                avg_attempt_prep_ms: 0.0,
                avg_upstream_header_ms: 0.0,
            },
        })
        .collect();

    let sum_row = sqlx::query(
        r"
        SELECT
            COALESCE(AVG(gateway_overhead_ms) FILTER (WHERE gateway_overhead_ms > 0), 0)::DOUBLE PRECISION AS avg_gateway_overhead_ms,
            COALESCE(PERCENTILE_CONT(0.5) WITHIN GROUP (ORDER BY ttft_ms) FILTER (WHERE first_token_observed IS TRUE OR (model_type = 'chat' AND ttft_ms > 0)), 0)::DOUBLE PRECISION AS ttft_p50,
            COALESCE(PERCENTILE_CONT(0.9) WITHIN GROUP (ORDER BY ttft_ms) FILTER (WHERE first_token_observed IS TRUE OR (model_type = 'chat' AND ttft_ms > 0)), 0)::DOUBLE PRECISION AS ttft_p90,
            COALESCE(PERCENTILE_CONT(0.5) WITHIN GROUP (ORDER BY generation_duration_ms / output_tokens) FILTER (WHERE is_stream AND output_tokens > 0 AND generation_duration_ms > 0), 0)::DOUBLE PRECISION AS tpot_p50,
            COALESCE(AVG(decode_tps) FILTER (WHERE is_stream AND decode_tps > 0 AND decode_tps <= 1500 AND generation_duration_ms >= 300), 0)::DOUBLE PRECISION AS decode_tps_avg,
            COALESCE(PERCENTILE_CONT(0.5) WITHIN GROUP (ORDER BY decode_tps) FILTER (WHERE is_stream AND decode_tps > 0 AND decode_tps <= 1500 AND generation_duration_ms >= 300), 0)::DOUBLE PRECISION AS decode_tps_p50,
            COALESCE(PERCENTILE_CONT(0.5) WITHIN GROUP (ORDER BY total_duration_ms), 0)::DOUBLE PRECISION AS duration_p50,
            COALESCE(PERCENTILE_CONT(0.9) WITHIN GROUP (ORDER BY total_duration_ms), 0)::DOUBLE PRECISION AS duration_p90
        FROM business_request_logs
        WHERE created_at >= $1
          AND ($2::TIMESTAMPTZ IS NULL OR created_at < $2)
          AND status_code >= 200 AND status_code < 400
          AND ($3::TEXT IS NULL OR project_id = $3)
          AND ($4::TEXT IS NULL OR provider_id = $4)
          AND ($5::TEXT IS NULL OR model_id = $5)
          AND ($6::BOOLEAN IS NULL OR is_stream = $6)
          AND ($7::TEXT IS NULL OR model_type = $7)
        ",
    )
    .bind(win.start_utc)
    .bind(win.end_utc)
    .bind(filter.project_id)
    .bind(filter.provider_id)
    .bind(filter.model_id)
    .bind(stream_flag)
    .bind(filter.model_type)
    .fetch_one(pool)
    .await?;

    let summary = PerformanceSummary {
        avg_gateway_overhead_ms: sum_row.try_get("avg_gateway_overhead_ms")?,
        ttft_p50: sum_row.try_get("ttft_p50")?,
        ttft_p90: sum_row.try_get("ttft_p90")?,
        tpot_p50: sum_row.try_get("tpot_p50")?,
        decode_tps_avg: sum_row.try_get("decode_tps_avg")?,
        decode_tps_p50: sum_row.try_get("decode_tps_p50")?,
        duration_p50: sum_row.try_get("duration_p50")?,
        duration_p90: sum_row.try_get("duration_p90")?,
    };

    let quad_rows = sqlx::query(
        r"
        SELECT
            provider_id,
            model_id,
            COALESCE(AVG(ttft_ms) FILTER (WHERE first_token_observed IS TRUE OR (model_type = 'chat' AND ttft_ms > 0)), 0)::DOUBLE PRECISION AS avg_ttft_ms,
            COALESCE(AVG(decode_tps) FILTER (WHERE is_stream AND decode_tps > 0 AND decode_tps <= 1500 AND generation_duration_ms >= 300), 0)::DOUBLE PRECISION AS avg_decode_tps,
            COUNT(*)::BIGINT AS request_count,
            COALESCE(SUM(total_tokens), 0)::BIGINT AS total_tokens
        FROM business_request_logs
        WHERE created_at >= $1
          AND ($2::TIMESTAMPTZ IS NULL OR created_at < $2)
          AND status_code >= 200 AND status_code < 400
          AND ($3::TEXT IS NULL OR project_id = $3)
          AND ($4::TEXT IS NULL OR provider_id = $4)
          AND ($5::TEXT IS NULL OR model_id = $5)
          AND ($6::BOOLEAN IS NULL OR is_stream = $6)
          AND ($7::TEXT IS NULL OR model_type = $7)
        GROUP BY provider_id, model_id
        ORDER BY request_count DESC
        LIMIT 10
        ",
    )
    .bind(win.start_utc)
    .bind(win.end_utc)
    .bind(filter.project_id)
    .bind(filter.provider_id)
    .bind(filter.model_id)
    .bind(stream_flag)
    .bind(filter.model_type)
    .fetch_all(pool)
    .await?;

    let mut model_quadrant = Vec::with_capacity(quad_rows.len());
    for row in quad_rows {
        let provider_id: String = row.try_get("provider_id")?;
        let model_id: String = row.try_get("model_id")?;
        let provider_name = catalog.directory.provider_display(&provider_id).1;
        let model_name = catalog.directory.model_display(&provider_id, &model_id).1;
        model_quadrant.push(ModelPerformancePoint {
            provider_id,
            provider_name,
            model_id,
            model_name,
            avg_ttft_ms: row.try_get("avg_ttft_ms")?,
            avg_decode_tps: row.try_get("avg_decode_tps")?,
            request_count: row.try_get("request_count")?,
            total_tokens: row.try_get("total_tokens")?,
        });
    }

    let hist_row = sqlx::query(
        r"
        SELECT
            COUNT(*) FILTER (WHERE ttft_ms < 200)::BIGINT AS b0,
            COUNT(*) FILTER (WHERE ttft_ms >= 200 AND ttft_ms < 500)::BIGINT AS b1,
            COUNT(*) FILTER (WHERE ttft_ms >= 500 AND ttft_ms < 1000)::BIGINT AS b2,
            COUNT(*) FILTER (WHERE ttft_ms >= 1000 AND ttft_ms < 3000)::BIGINT AS b3,
            COUNT(*) FILTER (WHERE ttft_ms >= 3000 AND ttft_ms < 10000)::BIGINT AS b4,
            COUNT(*) FILTER (WHERE ttft_ms >= 10000)::BIGINT AS b5
        FROM business_request_logs
        WHERE created_at >= $1
          AND ($2::TIMESTAMPTZ IS NULL OR created_at < $2)
          AND status_code >= 200 AND status_code < 400
          AND (first_token_observed IS TRUE OR (model_type = 'chat' AND ttft_ms > 0))
          AND ($3::TEXT IS NULL OR project_id = $3)
          AND ($4::TEXT IS NULL OR provider_id = $4)
          AND ($5::TEXT IS NULL OR model_id = $5)
          AND ($6::BOOLEAN IS NULL OR is_stream = $6)
          AND ($7::TEXT IS NULL OR model_type = $7)
        ",
    )
    .bind(win.start_utc)
    .bind(win.end_utc)
    .bind(filter.project_id)
    .bind(filter.provider_id)
    .bind(filter.model_id)
    .bind(stream_flag)
    .bind(filter.model_type)
    .fetch_one(pool)
    .await?;

    let ttft_histogram = vec![
        NamedCount {
            name: "<200ms".to_string(),
            count: hist_row.try_get("b0")?,
        },
        NamedCount {
            name: "200~500ms".to_string(),
            count: hist_row.try_get("b1")?,
        },
        NamedCount {
            name: "0.5~1s".to_string(),
            count: hist_row.try_get("b2")?,
        },
        NamedCount {
            name: "1~3s".to_string(),
            count: hist_row.try_get("b3")?,
        },
        NamedCount {
            name: "3~10s".to_string(),
            count: hist_row.try_get("b4")?,
        },
        NamedCount {
            name: ">10s".to_string(),
            count: hist_row.try_get("b5")?,
        },
    ];

    let prov_rows = sqlx::query(
        r"
        SELECT
            provider_id,
            COALESCE(AVG(ttft_ms) FILTER (WHERE first_token_observed IS TRUE OR (model_type = 'chat' AND ttft_ms > 0)), 0)::DOUBLE PRECISION AS avg_ttft_ms,
            COALESCE(AVG(decode_tps) FILTER (WHERE is_stream AND decode_tps > 0 AND decode_tps <= 1500 AND generation_duration_ms >= 300), 0)::DOUBLE PRECISION AS avg_decode_tps,
            COALESCE(AVG(generation_duration_ms / output_tokens) FILTER (WHERE is_stream AND output_tokens > 0 AND generation_duration_ms >= 300 AND decode_tps <= 1500), 0)::DOUBLE PRECISION AS avg_tpot_ms,
            COUNT(*)::BIGINT AS request_count
        FROM business_request_logs
        WHERE created_at >= $1
          AND ($2::TIMESTAMPTZ IS NULL OR created_at < $2)
          AND status_code >= 200 AND status_code < 400
          AND ($3::TEXT IS NULL OR project_id = $3)
          AND ($4::TEXT IS NULL OR provider_id = $4)
          AND ($5::TEXT IS NULL OR model_id = $5)
          AND ($6::BOOLEAN IS NULL OR is_stream = $6)
          AND ($7::TEXT IS NULL OR model_type = $7)
        GROUP BY provider_id
        ORDER BY request_count DESC
        LIMIT 10
        ",
    )
    .bind(win.start_utc)
    .bind(win.end_utc)
    .bind(filter.project_id)
    .bind(filter.provider_id)
    .bind(filter.model_id)
    .bind(stream_flag)
    .bind(filter.model_type)
    .fetch_all(pool)
    .await?;

    let mut provider_benchmarks = Vec::with_capacity(prov_rows.len());
    for row in prov_rows {
        let provider_id: String = row.try_get("provider_id")?;
        let provider_name = catalog.directory.provider_display(&provider_id).1;
        provider_benchmarks.push(ProviderPerfItem {
            provider_id,
            provider_name,
            avg_ttft_ms: row.try_get("avg_ttft_ms")?,
            avg_decode_tps: row.try_get("avg_decode_tps")?,
            avg_tpot_ms: row.try_get("avg_tpot_ms")?,
            request_count: row.try_get("request_count")?,
        });
    }

    let stream_rows = sqlx::query(
        r"
        SELECT
            is_stream,
            COUNT(*)::BIGINT AS request_count,
            COALESCE(AVG(ttft_ms) FILTER (WHERE first_token_observed IS TRUE OR (model_type = 'chat' AND ttft_ms > 0)), 0)::DOUBLE PRECISION AS avg_ttft_ms,
            COALESCE(AVG(total_duration_ms), 0)::DOUBLE PRECISION AS avg_total_duration_ms,
            COALESCE(AVG(decode_tps) FILTER (WHERE decode_tps > 0), 0)::DOUBLE PRECISION AS avg_decode_tps
        FROM business_request_logs
        WHERE created_at >= $1
          AND ($2::TIMESTAMPTZ IS NULL OR created_at < $2)
          AND status_code >= 200 AND status_code < 400
          AND ($3::TEXT IS NULL OR project_id = $3)
          AND ($4::TEXT IS NULL OR provider_id = $4)
          AND ($5::TEXT IS NULL OR model_id = $5)
          AND ($6::TEXT IS NULL OR model_type = $6)
        GROUP BY is_stream
        ORDER BY is_stream DESC
        ",
    )
    .bind(win.start_utc)
    .bind(win.end_utc)
    .bind(filter.project_id)
    .bind(filter.provider_id)
    .bind(filter.model_id)
    .bind(filter.model_type)
    .fetch_all(pool)
    .await?;

    let mut stream_comparison = Vec::with_capacity(stream_rows.len());
    for row in stream_rows {
        let is_stream: bool = row.try_get("is_stream")?;
        stream_comparison.push(StreamComparisonItem {
            mode: if is_stream { "stream" } else { "non_stream" }.to_string(),
            request_count: row.try_get("request_count")?,
            avg_ttft_ms: row.try_get("avg_ttft_ms")?,
            avg_total_duration_ms: row.try_get("avg_total_duration_ms")?,
            avg_decode_tps: row.try_get("avg_decode_tps")?,
        });
    }

    Ok(PerformanceMonitoringResponse {
        meta,
        summary,
        buckets,
        model_quadrant,
        ttft_histogram,
        provider_benchmarks,
        stream_comparison,
    })
}
