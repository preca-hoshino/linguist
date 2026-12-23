//! Routing monitoring queries.

use super::{
    BTreeMap, BTreeSet, CallModelMappingStat, HashMap, MonitoringFilter, NaiveDateTime, NamedCount,
    PgPool, ProviderRoutingStat, Result, RouteRuleStat, RoutingBucket, RoutingMonitoringResponse,
    RoutingSummary, Row, RuntimeCatalog, StreamSplit, UiConfig, build_meta, resolve_window,
};

mod types;
use types::StatusBucketCounts;

/// Queries the `routing` monitoring dimension.
///
/// # Errors
/// Returns an error if any PostgreSQL query fails.
#[allow(clippy::too_many_lines)]
pub async fn query_routing_monitoring(
    pool: &PgPool,
    catalog: &RuntimeCatalog,
    ui_cfg: &UiConfig,
    filter: &MonitoringFilter<'_>,
) -> Result<RoutingMonitoringResponse> {
    let win = resolve_window(
        filter.range,
        filter.granularity,
        filter.start_time,
        filter.end_time,
        &ui_cfg.timezone,
    );
    let meta = build_meta(catalog, ui_cfg, filter);

    let rule_rows = sqlx::query(
        r"
        SELECT
            date_trunc($1, created_at AT TIME ZONE 'UTC' + make_interval(secs => $2::int)) AS bucket,
            route_rule_id,
            COUNT(*)::BIGINT AS cnt
        FROM business_request_logs
        WHERE created_at >= $3
          AND ($4::TIMESTAMPTZ IS NULL OR created_at < $4)
          AND ($5::TEXT IS NULL OR project_id = $5)
          AND ($6::TEXT IS NULL OR provider_id = $6)
          AND ($7::TEXT IS NULL OR model_id = $7)
          AND ($8::TEXT IS NULL OR model_type = $8)
        GROUP BY bucket, route_rule_id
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

    let mut rule_totals: HashMap<String, i64> = HashMap::new();
    let mut bucket_rule_raw: HashMap<NaiveDateTime, Vec<(String, i64)>> = HashMap::new();
    for row in rule_rows {
        let dt: NaiveDateTime = row.try_get("bucket")?;
        let raw_rule_id: Option<String> = row.try_get("route_rule_id")?;
        let rule_label = catalog
            .directory
            .route_display(raw_rule_id.as_deref())
            .map_or_else(|| "direct".to_string(), |(_, name, _)| name);
        let cnt: i64 = row.try_get("cnt")?;
        *rule_totals.entry(rule_label.clone()).or_insert(0) += cnt;
        bucket_rule_raw
            .entry(dt)
            .or_default()
            .push((rule_label, cnt));
    }

    let mut sorted_rules: Vec<(String, i64)> = rule_totals.into_iter().collect();
    sorted_rules.sort_by_key(|a| std::cmp::Reverse(a.1));
    let top_rules: BTreeSet<String> = sorted_rules
        .iter()
        .take(5)
        .map(|(k, _)| k.clone())
        .collect();
    let has_other_rules = sorted_rules.len() > 5;
    let mut rule_series_keys: Vec<String> =
        sorted_rules.into_iter().take(5).map(|(k, _)| k).collect();
    if has_other_rules {
        rule_series_keys.push("其他".to_string());
    }

    let status_rows = sqlx::query(
        r"
        SELECT
            date_trunc($1, created_at AT TIME ZONE 'UTC' + make_interval(secs => $2::int)) AS bucket,
            COUNT(*) FILTER (WHERE attempt_index = 1 AND status_code >= 200 AND status_code < 300)::BIGINT AS first_try_success,
            COUNT(*) FILTER (WHERE attempt_index > 1 AND status_code >= 200 AND status_code < 300)::BIGINT AS retry_success,
            COUNT(*) FILTER (WHERE status_code >= 400 OR status_code < 200)::BIGINT AS final_error,
            COUNT(*) FILTER (WHERE status_code >= 200 AND status_code < 300)::BIGINT AS status_2xx,
            COUNT(*) FILTER (WHERE status_code >= 400 AND status_code < 500)::BIGINT AS status_4xx,
            COUNT(*) FILTER (WHERE status_code >= 500)::BIGINT AS status_5xx,
            COUNT(*) FILTER (WHERE status_code < 200 OR (status_code >= 300 AND status_code < 400))::BIGINT AS status_other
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

    let mut status_map: HashMap<NaiveDateTime, StatusBucketCounts> =
        HashMap::with_capacity(status_rows.len());
    for row in status_rows {
        let dt: NaiveDateTime = row.try_get("bucket")?;
        status_map.insert(
            dt,
            StatusBucketCounts {
                first_try_success: row.try_get("first_try_success")?,
                retry_success: row.try_get("retry_success")?,
                final_error: row.try_get("final_error")?,
                status_2xx: row.try_get("status_2xx")?,
                status_4xx: row.try_get("status_4xx")?,
                status_5xx: row.try_get("status_5xx")?,
                status_other: row.try_get("status_other")?,
            },
        );
    }

    let buckets = win
        .buckets
        .into_iter()
        .map(|(dt, label)| {
            let mut rule_counts = BTreeMap::new();
            if let Some(entries) = bucket_rule_raw.remove(&dt) {
                for (rule_id, cnt) in entries {
                    let key = if top_rules.contains(&rule_id) {
                        rule_id
                    } else {
                        "其他".to_string()
                    };
                    *rule_counts.entry(key).or_insert(0) += cnt;
                }
            }
            let counts = status_map.remove(&dt).unwrap_or_default();
            RoutingBucket {
                label,
                rule_counts,
                first_try_success: counts.first_try_success,
                retry_success: counts.retry_success,
                final_error: counts.final_error,
                status_2xx: counts.status_2xx,
                status_4xx: counts.status_4xx,
                status_5xx: counts.status_5xx,
                status_other: counts.status_other,
            }
        })
        .collect();

    let provider_rows = sqlx::query(
        r"
        SELECT
            provider_id,
            COUNT(*)::BIGINT AS request_count,
            COUNT(*) FILTER (WHERE status_code >= 200 AND status_code < 400)::BIGINT AS ok_count,
            COUNT(*) FILTER (WHERE status_code >= 400 OR status_code < 200)::BIGINT AS error_count
        FROM business_request_logs
        WHERE created_at >= $1
          AND ($2::TIMESTAMPTZ IS NULL OR created_at < $2)
          AND ($3::TEXT IS NULL OR project_id = $3)
          AND ($4::TEXT IS NULL OR provider_id = $4)
          AND ($5::TEXT IS NULL OR model_id = $5)
          AND ($6::TEXT IS NULL OR model_type = $6)
        GROUP BY provider_id
        ORDER BY request_count DESC
        LIMIT 12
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

    let mut provider_stats = Vec::with_capacity(provider_rows.len());
    for row in provider_rows {
        let provider_id: String = row.try_get("provider_id")?;
        let provider_name = catalog.directory.provider_display(&provider_id).1;
        let req_count: i64 = row.try_get("request_count")?;
        let ok_count: i64 = row.try_get("ok_count")?;
        #[allow(clippy::cast_precision_loss)]
        let success_rate = if req_count > 0 {
            (ok_count as f64) * 100.0 / (req_count as f64)
        } else {
            0.0
        };
        provider_stats.push(ProviderRoutingStat {
            provider_id,
            provider_name,
            request_count: req_count,
            success_rate,
            error_count: row.try_get("error_count")?,
        });
    }

    let reason_rows = sqlx::query(
        r"
        SELECT
            COALESCE(NULLIF(LOWER(TRIM(finish_reason)), ''), 'other') AS reason,
            COUNT(*)::BIGINT AS cnt
        FROM business_request_logs
        WHERE created_at >= $1
          AND ($2::TIMESTAMPTZ IS NULL OR created_at < $2)
          AND ($3::TEXT IS NULL OR project_id = $3)
          AND ($4::TEXT IS NULL OR provider_id = $4)
          AND ($5::TEXT IS NULL OR model_id = $5)
          AND ($6::TEXT IS NULL OR model_type = $6)
        GROUP BY reason
        ORDER BY cnt DESC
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

    let mut finish_map: BTreeMap<String, i64> = BTreeMap::new();
    for row in reason_rows {
        let raw: String = row.try_get("reason")?;
        let cnt: i64 = row.try_get("cnt")?;
        let bucket = match raw.as_str() {
            "stop" | "length" | "tool_calls" | "error" => raw,
            _ => "other".to_string(),
        };
        *finish_map.entry(bucket).or_insert(0) += cnt;
    }
    let finish_reasons = finish_map
        .into_iter()
        .map(|(name, count)| NamedCount { name, count })
        .collect();

    let stream_row = sqlx::query(
        r"
        SELECT
            COUNT(*) FILTER (WHERE is_stream)::BIGINT AS stream_count,
            COUNT(*) FILTER (WHERE NOT is_stream)::BIGINT AS non_stream_count
        FROM business_request_logs
        WHERE created_at >= $1
          AND ($2::TIMESTAMPTZ IS NULL OR created_at < $2)
          AND ($3::TEXT IS NULL OR project_id = $3)
          AND ($4::TEXT IS NULL OR provider_id = $4)
          AND ($5::TEXT IS NULL OR model_id = $5)
          AND ($6::TEXT IS NULL OR model_type = $6)
        ",
    )
    .bind(win.start_utc)
    .bind(win.end_utc)
    .bind(filter.project_id)
    .bind(filter.provider_id)
    .bind(filter.model_id)
    .bind(filter.model_type)
    .fetch_one(pool)
    .await?;

    let stream_split = StreamSplit {
        stream_count: stream_row.try_get("stream_count")?,
        non_stream_count: stream_row.try_get("non_stream_count")?,
    };

    let rule_stat_rows = sqlx::query(
        r"
        SELECT
            route_rule_id,
            COUNT(*)::BIGINT AS request_count,
            COUNT(DISTINCT provider_id || '/' || model_id)::BIGINT AS endpoint_count,
            COUNT(*) FILTER (WHERE attempt_index = 1 AND status_code >= 200 AND status_code < 400)::BIGINT AS first_try_ok,
            COUNT(*) FILTER (WHERE attempt_index > 1)::BIGINT AS fallback_cnt,
            COALESCE(AVG(routing_ms) FILTER (WHERE routing_ms > 0), 0)::DOUBLE PRECISION AS avg_routing_ms,
            COALESCE(AVG(total_duration_ms), 0)::DOUBLE PRECISION AS avg_duration_ms
        FROM business_request_logs
        WHERE created_at >= $1
          AND ($2::TIMESTAMPTZ IS NULL OR created_at < $2)
          AND ($3::TEXT IS NULL OR project_id = $3)
          AND ($4::TEXT IS NULL OR provider_id = $4)
          AND ($5::TEXT IS NULL OR model_id = $5)
          AND ($6::TEXT IS NULL OR model_type = $6)
        GROUP BY route_rule_id
        ORDER BY request_count DESC
        LIMIT 25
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

    let sum_row = sqlx::query(
        r"
        SELECT
            COUNT(*)::BIGINT AS total_requests,
            COUNT(*) FILTER (WHERE attempt_index = 1 AND status_code >= 200 AND status_code < 400)::BIGINT AS first_try_ok,
            COUNT(*) FILTER (WHERE attempt_index > 1 AND status_code >= 200 AND status_code < 400)::BIGINT AS retry_ok,
            COUNT(*) FILTER (WHERE attempt_index > 1)::BIGINT AS retry_total
        FROM business_request_logs
        WHERE created_at >= $1
          AND ($2::TIMESTAMPTZ IS NULL OR created_at < $2)
          AND ($3::TEXT IS NULL OR project_id = $3)
          AND ($4::TEXT IS NULL OR provider_id = $4)
          AND ($5::TEXT IS NULL OR model_id = $5)
          AND ($6::TEXT IS NULL OR model_type = $6)
        ",
    )
    .bind(win.start_utc)
    .bind(win.end_utc)
    .bind(filter.project_id)
    .bind(filter.provider_id)
    .bind(filter.model_id)
    .bind(filter.model_type)
    .fetch_one(pool)
    .await?;

    let total_reqs: i64 = sum_row.try_get("total_requests")?;
    let first_try_ok: i64 = sum_row.try_get("first_try_ok")?;
    let retry_ok: i64 = sum_row.try_get("retry_ok")?;
    let retry_total: i64 = sum_row.try_get("retry_total")?;
    let stream_tot = stream_split.stream_count + stream_split.non_stream_count;

    #[allow(clippy::cast_precision_loss)]
    let summary = RoutingSummary {
        active_rules: i64::try_from(rule_stat_rows.len()).unwrap_or(0),
        first_try_success_rate: if total_reqs > 0 {
            (first_try_ok as f64) * 100.0 / (total_reqs as f64)
        } else {
            0.0
        },
        retry_success_count: retry_ok,
        retry_recovery_rate: if retry_total > 0 {
            (retry_ok as f64) * 100.0 / (retry_total as f64)
        } else {
            0.0
        },
        stream_rate: if stream_tot > 0 {
            (stream_split.stream_count as f64) * 100.0 / (stream_tot as f64)
        } else {
            0.0
        },
    };

    let mut rule_stats = Vec::with_capacity(rule_stat_rows.len());
    for row in rule_stat_rows {
        let raw_rule_id: Option<String> = row.try_get("route_rule_id")?;
        let rule_label = catalog
            .directory
            .route_display(raw_rule_id.as_deref())
            .map_or_else(|| "direct".to_string(), |(_, name, _)| name);
        let reqs: i64 = row.try_get("request_count")?;
        let f_ok: i64 = row.try_get("first_try_ok")?;
        let fb_cnt: i64 = row.try_get("fallback_cnt")?;
        #[allow(clippy::cast_precision_loss)]
        rule_stats.push(RouteRuleStat {
            rule_id: rule_label,
            request_count: reqs,
            share_percent: if total_reqs > 0 {
                (reqs as f64) * 100.0 / (total_reqs as f64)
            } else {
                0.0
            },
            endpoint_count: row.try_get("endpoint_count")?,
            first_try_rate: if reqs > 0 {
                (f_ok as f64) * 100.0 / (reqs as f64)
            } else {
                0.0
            },
            fallback_rate: if reqs > 0 {
                (fb_cnt as f64) * 100.0 / (reqs as f64)
            } else {
                0.0
            },
            avg_routing_ms: row.try_get("avg_routing_ms")?,
            avg_duration_ms: row.try_get("avg_duration_ms")?,
        });
    }

    let attempt_row = sqlx::query(
        r"
        SELECT
            COUNT(*) FILTER (WHERE attempt_index <= 1)::BIGINT AS a1,
            COUNT(*) FILTER (WHERE attempt_index = 2)::BIGINT AS a2,
            COUNT(*) FILTER (WHERE attempt_index >= 3)::BIGINT AS a3
        FROM business_request_logs
        WHERE created_at >= $1
          AND ($2::TIMESTAMPTZ IS NULL OR created_at < $2)
          AND ($3::TEXT IS NULL OR project_id = $3)
          AND ($4::TEXT IS NULL OR provider_id = $4)
          AND ($5::TEXT IS NULL OR model_id = $5)
          AND ($6::TEXT IS NULL OR model_type = $6)
        ",
    )
    .bind(win.start_utc)
    .bind(win.end_utc)
    .bind(filter.project_id)
    .bind(filter.provider_id)
    .bind(filter.model_id)
    .bind(filter.model_type)
    .fetch_one(pool)
    .await?;

    let attempt_distribution = vec![
        NamedCount {
            name: "1次直连".to_string(),
            count: attempt_row.try_get("a1")?,
        },
        NamedCount {
            name: "2次尝试".to_string(),
            count: attempt_row.try_get("a2")?,
        },
        NamedCount {
            name: "3次+".to_string(),
            count: attempt_row.try_get("a3")?,
        },
    ];

    let mapping_rows = sqlx::query(
        r"
        SELECT
            call_model_id,
            provider_id,
            model_id,
            COUNT(*)::BIGINT AS request_count
        FROM business_request_logs
        WHERE created_at >= $1
          AND ($2::TIMESTAMPTZ IS NULL OR created_at < $2)
          AND ($3::TEXT IS NULL OR project_id = $3)
          AND ($4::TEXT IS NULL OR provider_id = $4)
          AND ($5::TEXT IS NULL OR model_id = $5)
          AND ($6::TEXT IS NULL OR model_type = $6)
        GROUP BY call_model_id, provider_id, model_id
        ORDER BY request_count DESC
        LIMIT 10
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

    let mut call_model_mappings = Vec::with_capacity(mapping_rows.len());
    for row in mapping_rows {
        let call_model_id: String = row.try_get("call_model_id")?;
        let provider_id: String = row.try_get("provider_id")?;
        let model_id: String = row.try_get("model_id")?;
        let call_model_slug = catalog.directory.call_model_display(&call_model_id).0;
        let model_name = catalog.directory.model_display(&provider_id, &model_id).1;
        call_model_mappings.push(CallModelMappingStat {
            call_model_id: call_model_slug,
            provider_id,
            model_id,
            model_name,
            request_count: row.try_get("request_count")?,
        });
    }

    let source_rows = sqlx::query(
        r"
        SELECT token_source AS name, COUNT(*)::BIGINT AS count
        FROM business_request_logs
        WHERE created_at >= $1
          AND ($2::TIMESTAMPTZ IS NULL OR created_at < $2)
          AND ($3::TEXT IS NULL OR project_id = $3)
          AND ($4::TEXT IS NULL OR provider_id = $4)
          AND ($5::TEXT IS NULL OR model_id = $5)
          AND ($6::TEXT IS NULL OR model_type = $6)
        GROUP BY token_source
        ORDER BY count DESC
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

    let mut token_sources = Vec::with_capacity(source_rows.len());
    for row in source_rows {
        token_sources.push(NamedCount {
            name: row.try_get("name")?,
            count: row.try_get("count")?,
        });
    }

    Ok(RoutingMonitoringResponse {
        meta,
        summary,
        rule_series_keys,
        buckets,
        rule_stats,
        provider_stats,
        finish_reasons,
        stream_split,
        attempt_distribution,
        call_model_mappings,
        token_sources,
    })
}
