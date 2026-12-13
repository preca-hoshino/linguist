//! Scripts monitoring queries (`script_execution_logs`).

use super::{
    BTreeMap, BTreeSet, HashMap, MonitoringFilter, NaiveDateTime, NamedCount, PgPool, Result, Row,
    RuntimeCatalog, ScriptBucket, ScriptRankItem, ScriptsMonitoringResponse, ScriptsSummary,
    UiConfig, build_meta, resolve_window,
};

/// Engine-level script HTTP and admission counters attached to `ScriptsSummary`.
#[derive(Debug, Clone, Copy, Default)]
pub struct ScriptRuntimeExtras {
    /// Outbound `linguist.http` call count.
    pub http_calls: u64,
    /// Outbound `linguist.http` cache hits.
    pub http_cache_hits: u64,
    /// Blocked SSRF attempts.
    pub http_ssrf_blocked: u64,
    /// Outbound `linguist.http` errors.
    pub http_errors: u64,
    /// Script admission queue rejections.
    pub admission_rejected: u64,
}

/// Queries the `scripts` (脚本) monitoring dimension.
///
/// # Errors
/// Returns an error if any PostgreSQL query fails.
#[allow(clippy::too_many_lines, clippy::cast_precision_loss)]
pub async fn query_scripts_monitoring(
    pool: &PgPool,
    catalog: &RuntimeCatalog,
    ui_cfg: &UiConfig,
    filter: &MonitoringFilter<'_>,
    extras: ScriptRuntimeExtras,
) -> Result<ScriptsMonitoringResponse> {
    let win = resolve_window(
        filter.range,
        filter.granularity,
        filter.start_time,
        filter.end_time,
        &ui_cfg.timezone,
    );
    let meta = build_meta(catalog, ui_cfg, filter);

    let bucket_rows = sqlx::query(
        r"
        SELECT
            date_trunc($1, started_at AT TIME ZONE 'UTC' + make_interval(secs => $2::int)) AS bucket,
            COUNT(*)::BIGINT AS executions,
            COUNT(*) FILTER (WHERE status = 'completed')::BIGINT AS completed,
            COUNT(*) FILTER (WHERE status = 'failed')::BIGINT AS failed,
            COALESCE(AVG(duration_ms) FILTER (WHERE duration_ms IS NOT NULL), 0)::DOUBLE PRECISION AS avg_duration_ms,
            COALESCE(PERCENTILE_CONT(0.50) WITHIN GROUP (ORDER BY duration_ms) FILTER (WHERE duration_ms IS NOT NULL), 0)::DOUBLE PRECISION AS duration_p50,
            COALESCE(PERCENTILE_CONT(0.90) WITHIN GROUP (ORDER BY duration_ms) FILTER (WHERE duration_ms IS NOT NULL), 0)::DOUBLE PRECISION AS duration_p90,
            COALESCE(PERCENTILE_CONT(0.99) WITHIN GROUP (ORDER BY duration_ms) FILTER (WHERE duration_ms IS NOT NULL), 0)::DOUBLE PRECISION AS duration_p99
        FROM script_execution_logs
        WHERE started_at >= $3
          AND ($4::TIMESTAMPTZ IS NULL OR started_at < $4)
        GROUP BY bucket
        ORDER BY bucket ASC
        ",
    )
    .bind(win.pg_unit)
    .bind(win.offset_secs)
    .bind(win.start_utc)
    .bind(win.end_utc)
    .fetch_all(pool)
    .await?;

    let mut bucket_map: HashMap<NaiveDateTime, ScriptBucket> =
        HashMap::with_capacity(bucket_rows.len());
    for row in bucket_rows {
        let dt: NaiveDateTime = row.try_get("bucket")?;
        let executions: i64 = row.try_get("executions")?;
        let completed: i64 = row.try_get("completed")?;
        let failed: i64 = row.try_get("failed")?;
        let error_rate = if executions > 0 {
            (failed as f64) * 100.0 / (executions as f64)
        } else {
            0.0
        };
        bucket_map.insert(
            dt,
            ScriptBucket {
                label: String::new(),
                executions,
                completed,
                failed,
                error_rate,
                hook_counts: BTreeMap::new(),
                avg_duration_ms: row.try_get("avg_duration_ms")?,
                duration_p50: row.try_get("duration_p50")?,
                duration_p90: row.try_get("duration_p90")?,
                duration_p99: row.try_get("duration_p99")?,
            },
        );
    }

    let hook_bucket_rows = sqlx::query(
        r"
        SELECT
            date_trunc($1, started_at AT TIME ZONE 'UTC' + make_interval(secs => $2::int)) AS bucket,
            hook,
            COUNT(*)::BIGINT AS cnt
        FROM script_execution_logs
        WHERE started_at >= $3
          AND ($4::TIMESTAMPTZ IS NULL OR started_at < $4)
        GROUP BY bucket, hook
        ",
    )
    .bind(win.pg_unit)
    .bind(win.offset_secs)
    .bind(win.start_utc)
    .bind(win.end_utc)
    .fetch_all(pool)
    .await?;

    let mut hook_totals: HashMap<String, i64> = HashMap::new();
    for row in hook_bucket_rows {
        let dt: NaiveDateTime = row.try_get("bucket")?;
        let hook: String = row.try_get("hook")?;
        let cnt: i64 = row.try_get("cnt")?;
        *hook_totals.entry(hook.clone()).or_insert(0) += cnt;
        if let Some(entry) = bucket_map.get_mut(&dt) {
            *entry.hook_counts.entry(hook).or_insert(0) += cnt;
        }
    }

    let mut hook_series_keys: Vec<(String, i64)> = hook_totals.into_iter().collect();
    hook_series_keys.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let hook_series_keys: Vec<String> = hook_series_keys.into_iter().map(|(k, _)| k).collect();

    let buckets = win
        .buckets
        .iter()
        .map(|(dt, label)| {
            let mut item = bucket_map.remove(dt).unwrap_or_default();
            item.label.clone_from(label);
            item
        })
        .collect();

    let summary_row = sqlx::query(
        r"
        SELECT
            COUNT(*)::BIGINT AS total_executions,
            COUNT(*) FILTER (WHERE status = 'completed')::BIGINT AS completed_count,
            COUNT(*) FILTER (WHERE status = 'failed')::BIGINT AS failed_count,
            COUNT(DISTINCT script_id)::BIGINT AS active_scripts,
            COALESCE(AVG(duration_ms) FILTER (WHERE duration_ms IS NOT NULL), 0)::DOUBLE PRECISION AS avg_duration_ms,
            COALESCE(PERCENTILE_CONT(0.50) WITHIN GROUP (ORDER BY duration_ms) FILTER (WHERE duration_ms IS NOT NULL), 0)::DOUBLE PRECISION AS duration_p50,
            COALESCE(PERCENTILE_CONT(0.90) WITHIN GROUP (ORDER BY duration_ms) FILTER (WHERE duration_ms IS NOT NULL), 0)::DOUBLE PRECISION AS duration_p90,
            COALESCE(PERCENTILE_CONT(0.99) WITHIN GROUP (ORDER BY duration_ms) FILTER (WHERE duration_ms IS NOT NULL), 0)::DOUBLE PRECISION AS duration_p99
        FROM script_execution_logs
        WHERE started_at >= $1
          AND ($2::TIMESTAMPTZ IS NULL OR started_at < $2)
        ",
    )
    .bind(win.start_utc)
    .bind(win.end_utc)
    .fetch_one(pool)
    .await?;

    let total_executions: i64 = summary_row.try_get("total_executions")?;
    let completed_count: i64 = summary_row.try_get("completed_count")?;
    let failed_count: i64 = summary_row.try_get("failed_count")?;
    let success_rate = if total_executions > 0 {
        (completed_count as f64) * 100.0 / (total_executions as f64)
    } else {
        0.0
    };

    let summary = ScriptsSummary {
        total_executions,
        completed_count,
        failed_count,
        success_rate,
        active_scripts: summary_row.try_get("active_scripts")?,
        avg_duration_ms: summary_row.try_get("avg_duration_ms")?,
        duration_p50: summary_row.try_get("duration_p50")?,
        duration_p90: summary_row.try_get("duration_p90")?,
        duration_p99: summary_row.try_get("duration_p99")?,
        http_calls: extras.http_calls,
        http_cache_hits: extras.http_cache_hits,
        http_ssrf_blocked: extras.http_ssrf_blocked,
        http_errors: extras.http_errors,
        admission_rejected: extras.admission_rejected,
    };

    let by_hook = query_named_counts(
        pool,
        "SELECT hook AS name, COUNT(*)::BIGINT AS cnt FROM script_execution_logs WHERE started_at >= $1 AND ($2::TIMESTAMPTZ IS NULL OR started_at < $2) GROUP BY hook ORDER BY cnt DESC",
        win.start_utc,
        win.end_utc,
    )
    .await?;

    let by_owner_type = query_named_counts(
        pool,
        "SELECT owner_type AS name, COUNT(*)::BIGINT AS cnt FROM script_execution_logs WHERE started_at >= $1 AND ($2::TIMESTAMPTZ IS NULL OR started_at < $2) GROUP BY owner_type ORDER BY cnt DESC",
        win.start_utc,
        win.end_utc,
    )
    .await?;

    let decisions = query_named_counts(
        pool,
        "SELECT COALESCE(NULLIF(decision, ''), 'none') AS name, COUNT(*)::BIGINT AS cnt FROM script_execution_logs WHERE started_at >= $1 AND ($2::TIMESTAMPTZ IS NULL OR started_at < $2) GROUP BY 1 ORDER BY cnt DESC",
        win.start_utc,
        win.end_utc,
    )
    .await?;

    let error_categories = query_named_counts(
        pool,
        "SELECT COALESCE(NULLIF(error_category, ''), 'unknown') AS name, COUNT(*)::BIGINT AS cnt FROM script_execution_logs WHERE status = 'failed' AND started_at >= $1 AND ($2::TIMESTAMPTZ IS NULL OR started_at < $2) GROUP BY 1 ORDER BY cnt DESC",
        win.start_utc,
        win.end_utc,
    )
    .await?;

    let hist_row = sqlx::query(
        r"
        SELECT
            COUNT(*) FILTER (WHERE duration_ms < 1.0)::BIGINT AS b0,
            COUNT(*) FILTER (WHERE duration_ms >= 1.0 AND duration_ms < 5.0)::BIGINT AS b1,
            COUNT(*) FILTER (WHERE duration_ms >= 5.0 AND duration_ms < 20.0)::BIGINT AS b2,
            COUNT(*) FILTER (WHERE duration_ms >= 20.0 AND duration_ms < 100.0)::BIGINT AS b3,
            COUNT(*) FILTER (WHERE duration_ms >= 100.0)::BIGINT AS b4
        FROM script_execution_logs
        WHERE duration_ms IS NOT NULL
          AND started_at >= $1
          AND ($2::TIMESTAMPTZ IS NULL OR started_at < $2)
        ",
    )
    .bind(win.start_utc)
    .bind(win.end_utc)
    .fetch_one(pool)
    .await?;

    let duration_histogram = vec![
        NamedCount {
            name: "< 1ms".to_string(),
            count: hist_row.try_get("b0")?,
        },
        NamedCount {
            name: "1–5ms".to_string(),
            count: hist_row.try_get("b1")?,
        },
        NamedCount {
            name: "5–20ms".to_string(),
            count: hist_row.try_get("b2")?,
        },
        NamedCount {
            name: "20–100ms".to_string(),
            count: hist_row.try_get("b3")?,
        },
        NamedCount {
            name: "100ms+".to_string(),
            count: hist_row.try_get("b4")?,
        },
    ];

    let rank_rows = sqlx::query(
        r"
        SELECT
            script_id,
            MAX(script_name) AS script_name,
            MAX(script_slug) AS script_slug,
            MAX(owner_type) AS owner_type,
            MAX(owner_id) AS owner_id,
            MAX(owner_name) AS owner_name,
            MAX(owner_slug) AS owner_slug,
            MAX(owner_icon) AS owner_icon,
            MAX(parent_id) AS parent_id,
            MAX(parent_name) AS parent_name,
            MAX(parent_icon) AS parent_icon,
            MODE() WITHIN GROUP (ORDER BY hook) AS primary_hook,
            COUNT(*)::BIGINT AS executions,
            COUNT(*) FILTER (WHERE status = 'failed')::BIGINT AS failed_count,
            COALESCE(AVG(duration_ms) FILTER (WHERE duration_ms IS NOT NULL), 0)::DOUBLE PRECISION AS avg_duration_ms,
            COALESCE(PERCENTILE_CONT(0.90) WITHIN GROUP (ORDER BY duration_ms) FILTER (WHERE duration_ms IS NOT NULL), 0)::DOUBLE PRECISION AS p90_duration_ms
        FROM script_execution_logs
        WHERE started_at >= $1
          AND ($2::TIMESTAMPTZ IS NULL OR started_at < $2)
        GROUP BY script_id
        ORDER BY executions DESC, avg_duration_ms DESC
        ",
    )
    .bind(win.start_utc)
    .bind(win.end_utc)
    .fetch_all(pool)
    .await?;

    let mut all_scripts = Vec::with_capacity(rank_rows.len());
    let mut seen_scripts = BTreeSet::new();
    for row in rank_rows {
        let script_id: String = row.try_get("script_id")?;
        let executions: i64 = row.try_get("executions")?;
        let failed_count: i64 = row.try_get("failed_count")?;
        let success_rate = if executions > 0 {
            ((executions - failed_count).max(0) as f64) * 100.0 / (executions as f64)
        } else {
            0.0
        };
        if seen_scripts.insert(script_id.clone()) {
            all_scripts.push(ScriptRankItem {
                script_id,
                script_name: row.try_get("script_name")?,
                script_slug: row.try_get("script_slug")?,
                owner_type: row.try_get("owner_type")?,
                owner_id: row.try_get("owner_id")?,
                owner_name: row.try_get("owner_name")?,
                owner_slug: row.try_get("owner_slug")?,
                owner_icon: row.try_get("owner_icon")?,
                parent_id: row.try_get("parent_id")?,
                parent_name: row.try_get("parent_name")?,
                parent_icon: row.try_get("parent_icon")?,
                executions,
                failed_count,
                success_rate,
                avg_duration_ms: row.try_get("avg_duration_ms")?,
                p90_duration_ms: row.try_get("p90_duration_ms")?,
                primary_hook: row.try_get("primary_hook")?,
            });
        }
    }

    let mut top_scripts = all_scripts.clone();
    top_scripts.truncate(10);

    let mut slowest_scripts = all_scripts;
    slowest_scripts.sort_by(|a, b| {
        b.avg_duration_ms
            .total_cmp(&a.avg_duration_ms)
            .then_with(|| b.executions.cmp(&a.executions))
    });
    slowest_scripts.truncate(10);

    Ok(ScriptsMonitoringResponse {
        meta,
        summary,
        hook_series_keys,
        buckets,
        by_hook,
        by_owner_type,
        decisions,
        error_categories,
        duration_histogram,
        top_scripts,
        slowest_scripts,
    })
}

/// Runs a category `COUNT(*)` query returning `NamedCount` pairs.
async fn query_named_counts(
    pool: &PgPool,
    sql: &str,
    start_utc: chrono::DateTime<chrono::Utc>,
    end_utc: Option<chrono::DateTime<chrono::Utc>>,
) -> Result<Vec<NamedCount>> {
    let rows = sqlx::query(sql)
        .bind(start_utc)
        .bind(end_utc)
        .fetch_all(pool)
        .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push(NamedCount {
            name: row.try_get("name")?,
            count: row.try_get("cnt")?,
        });
    }
    Ok(out)
}
