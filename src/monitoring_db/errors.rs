//! Errors monitoring queries.

use super::{
    DateTime, ErrorBucket, ErrorDetailRow, ErrorEntityStat, ErrorsMonitoringResponse,
    ErrorsSummary, HashMap, MonitoringFilter, NaiveDateTime, NamedCount, PgPool, Result, Row,
    RuntimeCatalog, UiConfig, Utc, build_meta, resolve_entity_name, resolve_window,
};

/// Queries the `errors` (异常) monitoring dimension.
///
/// # Errors
/// Returns an error if any PostgreSQL query fails.
#[allow(clippy::too_many_lines)]
pub async fn query_errors_monitoring(
    pool: &PgPool,
    catalog: &RuntimeCatalog,
    ui_cfg: &UiConfig,
    filter: &MonitoringFilter<'_>,
) -> Result<ErrorsMonitoringResponse> {
    let win = resolve_window(
        filter.range,
        filter.granularity,
        filter.start_time,
        filter.end_time,
        &ui_cfg.timezone,
    );
    let meta = build_meta(catalog, ui_cfg, filter);

    let rows = sqlx::query(
        r"
        SELECT
            date_trunc($1, created_at AT TIME ZONE 'UTC' + make_interval(secs => $2::int)) AS bucket,
            COUNT(*)::BIGINT AS total_requests,
            COUNT(*) FILTER (WHERE status_code >= 400 OR status_code < 200)::BIGINT AS error_count,
            COUNT(*) FILTER (WHERE status_code = 429)::BIGINT AS status_429,
            COUNT(*) FILTER (WHERE status_code >= 400 AND status_code < 500 AND status_code <> 429)::BIGINT AS status_4xx_other,
            COUNT(*) FILTER (WHERE status_code = 502)::BIGINT AS status_502,
            COUNT(*) FILTER (WHERE (status_code >= 500 AND status_code <> 502) OR status_code < 200)::BIGINT AS status_5xx_other,
            COALESCE(AVG(total_duration_ms) FILTER (WHERE status_code >= 400 OR status_code < 200), 0)::DOUBLE PRECISION AS avg_error_duration_ms,
            COUNT(*) FILTER (WHERE attempt_index > 1 AND status_code >= 200 AND status_code < 400)::BIGINT AS retry_recovered,
            COUNT(*) FILTER (WHERE status_code >= 400 OR status_code < 200)::BIGINT AS final_error,
            COUNT(*) FILTER (WHERE is_stream AND (status_code >= 400 OR token_source = 'fallback_estimated'))::BIGINT AS sse_interrupted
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

    let mut total_requests = 0i64;
    let mut total_errors = 0i64;
    let mut rate_limit_count = 0i64;
    let mut timeout_or_5xx_count = 0i64;
    let mut sse_interrupted_count = 0i64;
    let mut sum_4xx_other = 0i64;
    let mut sum_502 = 0i64;
    let mut sum_5xx_other = 0i64;

    let mut map: HashMap<NaiveDateTime, ErrorBucket> = HashMap::with_capacity(rows.len());
    for row in rows {
        let dt: NaiveDateTime = row.try_get("bucket")?;
        let tot: i64 = row.try_get("total_requests")?;
        let err: i64 = row.try_get("error_count")?;
        let s429: i64 = row.try_get("status_429")?;
        let s4o: i64 = row.try_get("status_4xx_other")?;
        let s502: i64 = row.try_get("status_502")?;
        let s5o: i64 = row.try_get("status_5xx_other")?;
        let sse_int: i64 = row.try_get("sse_interrupted")?;

        total_requests += tot;
        total_errors += err;
        rate_limit_count += s429;
        timeout_or_5xx_count += s502 + s5o;
        sse_interrupted_count += sse_int;
        sum_4xx_other += s4o;
        sum_502 += s502;
        sum_5xx_other += s5o;

        #[allow(clippy::cast_precision_loss)]
        let error_rate = if tot > 0 {
            (err as f64) * 100.0 / (tot as f64)
        } else {
            0.0
        };

        map.insert(
            dt,
            ErrorBucket {
                label: String::new(),
                total_requests: tot,
                error_count: err,
                error_rate,
                status_429: s429,
                status_4xx_other: s4o,
                status_502: s502,
                status_5xx_other: s5o,
                avg_error_duration_ms: row.try_get("avg_error_duration_ms")?,
                retry_recovered: row.try_get("retry_recovered")?,
                final_error: row.try_get("final_error")?,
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
            None => ErrorBucket {
                label,
                total_requests: 0,
                error_count: 0,
                error_rate: 0.0,
                status_429: 0,
                status_4xx_other: 0,
                status_502: 0,
                status_5xx_other: 0,
                avg_error_duration_ms: 0.0,
                retry_recovered: 0,
                final_error: 0,
            },
        })
        .collect();

    #[allow(clippy::cast_precision_loss)]
    let summary = ErrorsSummary {
        total_requests,
        total_errors,
        error_rate: if total_requests > 0 {
            (total_errors as f64) * 100.0 / (total_requests as f64)
        } else {
            0.0
        },
        rate_limit_count,
        rate_limit_rate: if total_requests > 0 {
            (rate_limit_count as f64) * 100.0 / (total_requests as f64)
        } else {
            0.0
        },
        timeout_or_5xx_count,
        timeout_or_5xx_rate: if total_requests > 0 {
            (timeout_or_5xx_count as f64) * 100.0 / (total_requests as f64)
        } else {
            0.0
        },
        sse_interrupted_count,
    };

    let detail_rows = sqlx::query(
        r"
        SELECT
            r.provider_id,
            r.model_id,
            r.route_rule_id,
            r.status_code,
            COALESCE(NULLIF(LEFT(TRIM(p.error_message), 160), ''), 'HTTP ' || r.status_code::text) AS error_snippet,
            COUNT(*)::BIGINT AS cnt,
            MAX(r.created_at) AS last_seen
        FROM business_request_logs r
        LEFT JOIN request_payloads p ON p.request_log_id = r.id
        WHERE r.created_at >= $1
          AND ($2::TIMESTAMPTZ IS NULL OR r.created_at < $2)
          AND (r.status_code >= 400 OR r.status_code < 200)
          AND ($3::TEXT IS NULL OR r.project_id = $3)
          AND ($4::TEXT IS NULL OR r.provider_id = $4)
          AND ($5::TEXT IS NULL OR r.model_id = $5)
          AND ($6::TEXT IS NULL OR r.model_type = $6)
        GROUP BY r.provider_id, r.model_id, r.route_rule_id, r.status_code, error_snippet
        ORDER BY cnt DESC
        LIMIT 30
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

    let mut error_details = Vec::with_capacity(detail_rows.len());
    for row in detail_rows {
        let provider_id: String = row.try_get("provider_id")?;
        let model_id: String = row.try_get("model_id")?;
        let raw_rule_id: Option<String> = row.try_get("route_rule_id")?;
        let provider_name = catalog.directory.provider_display(&provider_id).1;
        let model_name = catalog.directory.model_display(&provider_id, &model_id).1;
        let route_rule_id = catalog
            .directory
            .route_display(raw_rule_id.as_deref())
            .map_or_else(|| "—".to_string(), |(_, name, _)| name);
        let cnt: i64 = row.try_get("cnt")?;
        let last_seen: DateTime<Utc> = row.try_get("last_seen")?;
        #[allow(clippy::cast_precision_loss)]
        error_details.push(ErrorDetailRow {
            provider_id,
            provider_name,
            model_id,
            model_name,
            route_rule_id,
            status_code: row.try_get("status_code")?,
            error_snippet: row.try_get("error_snippet")?,
            count: cnt,
            share_percent: if total_errors > 0 {
                (cnt as f64) * 100.0 / (total_errors as f64)
            } else {
                0.0
            },
            last_seen: last_seen.to_rfc3339(),
        });
    }

    let by_provider = query_error_entity_stats(
        pool,
        catalog,
        "provider_id",
        win.start_utc,
        win.end_utc,
        filter,
    )
    .await?;
    let by_model = query_error_entity_stats(
        pool,
        catalog,
        "model_id",
        win.start_utc,
        win.end_utc,
        filter,
    )
    .await?;
    let by_project = query_error_entity_stats(
        pool,
        catalog,
        "project_id",
        win.start_utc,
        win.end_utc,
        filter,
    )
    .await?;

    let status_breakdown = vec![
        NamedCount {
            name: "429 限流".to_string(),
            count: rate_limit_count,
        },
        NamedCount {
            name: "其他 4xx".to_string(),
            count: sum_4xx_other,
        },
        NamedCount {
            name: "502 网关/建连".to_string(),
            count: sum_502,
        },
        NamedCount {
            name: "其他 5xx".to_string(),
            count: sum_5xx_other,
        },
    ];

    Ok(ErrorsMonitoringResponse {
        meta,
        summary,
        buckets,
        error_details,
        by_provider,
        by_model,
        by_project,
        status_breakdown,
    })
}

/// Shared helper querying per-entity error counts and rates.
async fn query_error_entity_stats(
    pool: &PgPool,
    catalog: &RuntimeCatalog,
    id_col: &str,
    start_utc: DateTime<Utc>,
    end_utc: Option<DateTime<Utc>>,
    filter: &MonitoringFilter<'_>,
) -> Result<Vec<ErrorEntityStat>> {
    let sql = format!(
        r"
        SELECT
            {id_col} AS id,
            COUNT(*)::BIGINT AS total_requests,
            COUNT(*) FILTER (WHERE status_code >= 400 OR status_code < 200)::BIGINT AS error_count
        FROM business_request_logs
        WHERE created_at >= $1
          AND ($2::TIMESTAMPTZ IS NULL OR created_at < $2)
          AND ($3::TEXT IS NULL OR project_id = $3)
          AND ($4::TEXT IS NULL OR provider_id = $4)
          AND ($5::TEXT IS NULL OR model_id = $5)
          AND ($6::TEXT IS NULL OR model_type = $6)
        GROUP BY {id_col}
        HAVING COUNT(*) FILTER (WHERE status_code >= 400 OR status_code < 200) > 0
        ORDER BY error_count DESC
        LIMIT 10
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
        let tot: i64 = row.try_get("total_requests")?;
        let err: i64 = row.try_get("error_count")?;
        #[allow(clippy::cast_precision_loss)]
        let error_rate = if tot > 0 {
            (err as f64) * 100.0 / (tot as f64)
        } else {
            0.0
        };
        out.push(ErrorEntityStat {
            id,
            name,
            total_requests: tot,
            error_count: err,
            error_rate,
        });
    }
    Ok(out)
}
